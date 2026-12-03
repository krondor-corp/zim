//! Telling an account's web key that it was added to a vault.
//!
//! A web key has no endpoint to push to, and its hub serves no vault
//! list (the hub cannot tell whose a vault is). So after this daemon
//! adds members to a vault it drops each one an invite in the hub's
//! inbox: the vault id and this daemon's name for it, sealed to the
//! member's key agreement key. The web key reads its inbox and finds
//! the vault. See `docs/architecture/vaults/hub.md`.
//!
//! Best-effort throughout: the share already happened, and a member
//! that is a daemon learns of the vault by push. The hub answers 404
//! for a key that is not a web key enrolled there, which is every
//! daemon and every web key on some other hub.

use zim_api::hub::HubClient;
use zim_api::ApiError;
use zim_core::account::Invite;
use zim_core::fs::Member;
use zim_core::vault::VaultId;

use crate::context::HubSession;
use crate::ServiceState;

/// Drop an invite to `vault_id` for each of `members` in the inbox of
/// the hub this daemon is paired with. Does nothing when unpaired.
pub async fn invite(state: &ServiceState, vault_id: VaultId, label: &str, members: &[Member]) {
    if members.is_empty() {
        return;
    }
    let session = match HubSession::load(state.home()) {
        Ok(Some(session)) => session,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(%vault_id, "invites not sent: {e}");
            return;
        }
    };
    let client = match HubClient::new(&session.hub_url, state.peer().secret().clone()) {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(%vault_id, "invites not sent: {e}");
            return;
        }
    };
    let invite = Invite {
        vault_id,
        label: label.to_string(),
    };
    for member in members {
        let sealed = match invite.seal(&member.kem_pk) {
            Ok(sealed) => sealed,
            Err(e) => {
                tracing::warn!(%vault_id, "seal invite: {e}");
                continue;
            }
        };
        match client.invite(member.sign_id, &sealed).await {
            Ok(()) => tracing::info!(%vault_id, member = %member.sign_id.to_hex(), "invite sent"),
            // Not a web key on our hub: nothing to invite.
            Err(ApiError::HttpStatus(status, _)) if status.as_u16() == 404 => {}
            Err(e) => {
                tracing::warn!(%vault_id, member = %member.sign_id.to_hex(), "invite: {e}")
            }
        }
    }
}
