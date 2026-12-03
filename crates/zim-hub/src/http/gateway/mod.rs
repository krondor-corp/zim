//! `GET /gw/{vault_id}/{path}` — the public gateway: published vaults,
//! decrypted, for anyone with the link.
//!
//! The hub reads a vault here only through a publish grant (see
//! [`VaultMirror`]): a share sealed to the hub's key agreement key and
//! kept off the manifest and off the roster. Publishing is out of band
//! of the sync protocol — the hub is never a member. A grant counts
//! while its user still owns a member key in the head's decrypted
//! roster; the first grant that opens the head wins. A revocation
//! re-seeds the vault's root lineage, so earlier grants stop opening it
//! and the vault reads as unpublished until someone publishes again.
//!
//! A file is served with its mime type. A folder serves its `index.html`
//! when it has one, else a listing. Published content is not the hub's,
//! so every response is sandboxed into an opaque origin: a published
//! page's scripts can't reach the hub's session cookie, API, or the
//! browser keys stored for the hub's origin.

use askama::Template;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use zim_core::fs::{AbsPath, Entry};
use zim_core::vault::{Vault, VaultId};
use zim_crypto::SealedShare;
use zim_peer::{BlobsProvider, SqliteVaultLog, VaultLog};

use crate::database::models::{UserPeer, VaultMirror};
use crate::state::AppState;

/// Scripts may run, but in an opaque origin with no claim on the hub's.
const SANDBOX: &str = "sandbox allow-scripts allow-forms allow-popups allow-downloads";

type Published = Vault<BlobsProvider, SqliteVaultLog>;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/:vault_id", get(vault_root))
        .route("/:vault_id/", get(root))
        .route("/:vault_id/*path", get(at_path))
        .with_state(state)
}

/// `/gw/{id}` → `/gw/{id}/`, so a listing's relative links resolve.
async fn vault_root(Path(vault_id): Path<VaultId>) -> Redirect {
    Redirect::permanent(&format!("/gw/{vault_id}/"))
}

async fn root(State(state): State<AppState>, Path(vault_id): Path<VaultId>) -> Response {
    serve(&state, vault_id, "").await
}

async fn at_path(
    State(state): State<AppState>,
    Path((vault_id, path)): Path<(VaultId, String)>,
) -> Response {
    serve(&state, vault_id, &path).await
}

async fn serve(state: &AppState, vault_id: VaultId, path: &str) -> Response {
    let Some(vault) = open_published(state, vault_id).await else {
        return not_found();
    };
    let wants_dir = path.is_empty() || path.ends_with('/');
    let Some(at) = AbsPath::new(format!("/{}", path.trim_end_matches('/'))) else {
        return not_found();
    };
    let entry = if path.is_empty() {
        None
    } else {
        match vault.fs().get_entry_at_path(&at).await {
            Ok(Some(entry)) => Some(entry),
            Ok(None) => return not_found(),
            Err(e) => {
                tracing::warn!(%vault_id, path, "gateway lookup: {e}");
                return not_found();
            }
        }
    };
    match entry {
        Some(entry) if entry.is_file() => file(&vault, &at, &entry).await,
        // A folder without the trailing slash: redirect, so relative links
        // inside it resolve against the folder.
        Some(_) if !wants_dir => {
            Redirect::permanent(&format!("/gw/{vault_id}/{path}/")).into_response()
        }
        _ => folder(&vault, vault_id, &at).await,
    }
}

/// Open the head through the first grant whose user is still a member.
async fn open_published(state: &AppState, vault_id: VaultId) -> Option<Published> {
    let grants = match VaultMirror::for_vault(vault_id, &state.db).await {
        Ok(grants) => grants,
        Err(e) => {
            tracing::warn!(%vault_id, "gateway grants: {e}");
            return None;
        }
    };
    for grant in grants {
        if let Some(vault) = open_grant(state, vault_id, grant.user_id, &grant.share).await {
            return Some(vault);
        }
    }
    None
}

/// Open `vault_id`'s head through `share`, a grant from `user_id` — or
/// nothing, when the hub does not hold the vault, the share does not
/// open the head (most likely a revocation re-seeded it since), or the
/// publisher is no longer in the roster the share decrypts.
pub(crate) async fn open_grant(
    state: &AppState,
    vault_id: VaultId,
    user_id: uuid::Uuid,
    share: &SealedShare,
) -> Option<Published> {
    let coord = state.peer.coord();
    let head = coord.log().head(vault_id, None).await.ok()?;
    let vault = match Vault::open_with_share(
        vault_id,
        head.link,
        coord.blobs().clone(),
        coord.log().clone(),
        state.peer.secret(),
        share,
    )
    .await
    {
        Ok(vault) => vault,
        Err(e) => {
            tracing::debug!(%vault_id, "gateway grant does not open the head: {e}");
            return None;
        }
    };
    let members: Vec<_> = vault.roster().member_ids().copied().collect();
    for member in &members {
        if UserPeer::user_owns_pubkey(user_id, member, &state.db)
            .await
            .unwrap_or(false)
        {
            return Some(vault);
        }
    }
    tracing::debug!(%vault_id, "gateway grant's publisher is no longer a member");
    None
}

async fn file(vault: &Published, at: &AbsPath, entry: &Entry) -> Response {
    let bytes = match vault.fs().cat(at).await {
        Ok(bytes) => bytes,
        Err(e) => {
            tracing::warn!(vault_id = %vault.id(), "gateway cat: {e}");
            return not_found();
        }
    };
    let mime = entry.mime().map(|m| m.to_string()).unwrap_or_else(|| {
        mime_guess::from_path(at.relative())
            .first_or_octet_stream()
            .to_string()
    });
    sandboxed(([(header::CONTENT_TYPE, mime)], bytes).into_response())
}

async fn folder(vault: &Published, vault_id: VaultId, at: &AbsPath) -> Response {
    let index = at.join("index.html");
    if let Ok(Some(entry)) = vault.fs().get_entry_at_path(&index).await {
        if entry.is_file() {
            return file(vault, &index, &entry).await;
        }
    }
    let listing = match vault.fs().ls(at).await {
        Ok(listing) => listing,
        Err(e) => {
            tracing::warn!(%vault_id, "gateway ls: {e}");
            return not_found();
        }
    };
    let rows = listing
        .iter()
        .filter_map(|(path, entry)| {
            let name = path.file_name()?.to_str()?.to_string();
            let slash = if entry.is_dir() { "/" } else { "" };
            Some(Row {
                href: format!("{}{slash}", urlencoding::encode(&name)),
                name: format!("{name}{slash}"),
            })
        })
        .collect();
    let page = Listing {
        vault: vault.label(),
        path: at.to_string(),
        rows,
    };
    match page.render() {
        Ok(body) => sandboxed(Html(body).into_response()),
        Err(e) => {
            tracing::error!(%vault_id, "render gateway listing: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn sandboxed(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SANDBOX),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found").into_response()
}

struct Row {
    href: String,
    name: String,
}

#[derive(Template)]
#[template(path = "gateway/listing.html")]
struct Listing<'a> {
    vault: &'a str,
    path: String,
    rows: Vec<Row>,
}
