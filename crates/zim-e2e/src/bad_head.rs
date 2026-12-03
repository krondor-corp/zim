//! Fixture: a web key resolves and corrects a bad head.
//!
//! Alice (a daemon) shares a vault with Bob's web key and with Mallory
//! (a daemon), through a hub. Alice then removes Mallory. Mallory
//! pushes the hub two things it cannot tell from a real head: a fork
//! from before her removal, and a head no member can open.
//!
//! The hub stores both, because it cannot judge either. Bob's web key
//! loads every tip, rejects both, lands on Alice's head, reads her
//! content and prunes; after that the hub serves Mallory's branches to
//! no one. Alice's daemon is offered the fork directly and ignores it.
//!
//! Mallory's daemon is stopped before Bob opens the vault. A hub does
//! not remember what it pruned, so a daemon that still holds a pruned
//! branch pushes it back on its next sweep; with Mallory online the
//! last assertion would race her.

use std::time::Duration;

use anyhow::{anyhow, Result};
use zim_core::linked_data::Link;
use zim_core::vault::VaultId;

use crate::harness::{until, Harness, Node};
use crate::hub::{Device, Hub};
use crate::web_key::WebKeyActor;

/// The daemon that plays Mallory. Booted with the dev peers.
pub const REMOVED_MEMBER: &str = "mallory";
const VAULT: &str = "ledger";
const ENTRY: &str = "/entry.md";
const AFTER_REMOVAL: &str = "alice, after mallory left";

fn daemon(node: &Node, bin: &std::path::Path) -> Result<Device> {
    Ok(Device {
        pubkey: node.id(bin)?,
        kem_key: node.kem_key()?,
        web: false,
    })
}

/// The node's head for vault `id`, as a manifest link.
fn head(node: &Node, bin: &std::path::Path, id: &str) -> Result<Link> {
    let out = node.cli(bin, &["vault", "head", id, "--plain"], None)?;
    let head: serde_json::Value = serde_json::from_str(&out)?;
    Ok(serde_json::from_value(head["link"].clone())?)
}

pub fn run(harness: &mut Harness, deadline: Duration) -> Result<()> {
    let bin = &harness.zim_bin.clone();
    scenario(harness, bin, deadline)
}

fn scenario(harness: &mut Harness, bin: &std::path::Path, deadline: Duration) -> Result<()> {
    let alice = harness.node("alice")?;
    let mallory = harness.node(REMOVED_MEMBER)?;

    // -- The hub, and who is enrolled on it ---------------------------
    let hub = Hub::boot(bin, &harness.data_root, harness.keep)?;
    let bob = WebKeyActor::new(&hub.url())?;
    // Mallory's second device: enrolled, and no member of anything.
    let mallorys_browser = WebKeyActor::new(&hub.url())?;
    hub.enroll("alice@e2e.test", &[daemon(alice, bin)?])?;
    hub.enroll("bob@e2e.test", &[bob.device()])?;
    hub.enroll(
        "mallory@e2e.test",
        &[daemon(mallory, bin)?, mallorys_browser.device()],
    )?;
    hub.pair(alice, bin)?;
    hub.pair(mallory, bin)?;
    println!("  hub up at {}; alice, bob and mallory enrolled", hub.url());

    // -- Alice creates the vault and shares it ------------------------
    alice.cli(bin, &["vault", "create", VAULT], None)?;
    let id_hex = alice.vault_id(bin, VAULT)?;
    let id: VaultId = id_hex.parse().map_err(|_| anyhow!("bad vault id"))?;
    alice.cli(bin, &["vault", "add", VAULT, ENTRY], Some(b"alice's entry"))?;
    alice.cli(
        bin,
        &["vault", "shares", "add", VAULT, &mallory.id(bin)?],
        None,
    )?;
    // Bob has no daemon: Alice shares to his account, which puts the
    // hub on the vault's sync list and an invite in his inbox.
    alice.cli(bin, &["vault", "shares", "add", VAULT, &bob.did()?], None)?;
    let shared = head(alice, bin, &id_hex)?;

    until("mallory's daemon holds the vault", deadline, || {
        head(mallory, bin, &id_hex).is_ok_and(|h| h == shared)
    })?;
    until(
        "bob's web key finds the vault in its inbox",
        deadline,
        || {
            bob.vaults()
                .is_ok_and(|vaults| vaults.iter().any(|v| v.vault_id == id && v.label == VAULT))
        },
    )?;

    // -- Alice removes Mallory and writes on --------------------------
    alice.cli(
        bin,
        &["vault", "shares", "rm", VAULT, &mallory.id(bin)?],
        None,
    )?;
    alice.cli(
        bin,
        &["vault", "add", VAULT, ENTRY],
        Some(AFTER_REMOVAL.as_bytes()),
    )?;
    let alices_head = head(alice, bin, &id_hex)?;
    until("the hub holds alice's head", deadline, || {
        bob.tips(id).is_ok_and(|tips| tips.contains(&alices_head))
    })?;

    // -- Mallory pushes a fork and a head nobody can open -------------
    // (a) Her daemon never learned of the removal (it cannot read it),
    // so it writes on from the version before it, past Alice's height.
    for line in ["mallory was here", "and here", "and here again"] {
        mallory.cli(
            bin,
            &["vault", "add", &id_hex, ENTRY],
            Some(line.as_bytes()),
        )?;
    }
    let fork = head(mallory, bin, &id_hex)?;
    until("the hub stores mallory's fork", deadline, || {
        bob.tips(id).is_ok_and(|tips| tips.contains(&fork))
    })?;
    // (b) Her other device stacks an unreadable head on Alice's, which
    // takes Alice's head out of the hub's tips altogether.
    let junk = mallorys_browser.push_unreadable_head(id, &alices_head)?;

    let served = bob.tips(id)?;
    if !(served.contains(&fork) && served.contains(&junk)) || served.contains(&alices_head) {
        return Err(anyhow!(
            "the hub should serve mallory's fork and the unreadable head as its tips, got {served:?}"
        ));
    }
    println!("  ✓ the hub stored both of mallory's branches, unjudged");

    // -- Alice's daemon was offered the fork too ----------------------
    // Mallory's daemon announces to its roster, which still lists Alice.
    until("alice's daemon judges mallory's fork", deadline, || {
        rejected(alice, &fork)
    })?;
    if head(alice, bin, &id_hex)? != alices_head {
        return Err(anyhow!("alice's daemon moved off its own head"));
    }
    let read = alice.cli(bin, &["vault", "cat", VAULT, ENTRY], None)?;
    if read.trim_end() != AFTER_REMOVAL {
        return Err(anyhow!("alice's daemon now reads {read:?}"));
    }
    println!("  ✓ alice's daemon keeps its head");

    // Mallory goes offline: nothing pushes her fork from here on.
    harness.stop(REMOVED_MEMBER)?;

    // -- Bob's web key: first contact, with only bad tips on offer ----
    let vault = bob.open(id)?;
    if vault.manifest_link() != &alices_head {
        return Err(anyhow!(
            "bob's web key resolved {} instead of alice's head {alices_head}",
            vault.manifest_link()
        ));
    }
    let read = bob.cat(&vault, ENTRY)?;
    if read != AFTER_REMOVAL {
        return Err(anyhow!("bob's web key read {read:?}, not alice's entry"));
    }
    println!("  ✓ bob's web key rejects both and reads alice's entry");

    // -- The prune is for everyone ------------------------------------
    for (who, actor) in [("bob", &bob), ("mallory", &mallorys_browser)] {
        let tips = actor.tips(id)?;
        if tips != vec![alices_head.clone()] {
            return Err(anyhow!(
                "after bob's prune the hub should serve {who} only alice's head, got {tips:?}"
            ));
        }
    }
    println!("  ✓ after bob's prune the hub serves only alice's head, to anyone");

    Ok(())
}

/// Whether `node`'s daemon logged that it took nothing from the chain
/// ending at `offered`.
fn rejected(node: &Node, offered: &Link) -> bool {
    let log = std::fs::read_to_string(node.home.join("daemon.log")).unwrap_or_default();
    let needle = offered.to_string();
    log.lines()
        .any(|line| line.contains("only valid in part") && line.contains(&needle))
}
