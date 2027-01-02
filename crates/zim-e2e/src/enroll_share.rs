//! Fixture: a device enrolled late is given the browser's vaults.
//!
//! Carol's web key makes a vault and writes to it while it is her only
//! device. Then her laptop (the harness's `bob` daemon) signs in to the
//! hub. Genesis never sealed to the laptop, so it has nothing.
//!
//! Carol runs the web app's share wizard, with the wizard's own
//! decisions (`zim_wasm::device_share`): pick the laptop out of the
//! roster, see the vault is missing it, make it a member sealed to the
//! key agreement key it signed, save. The hub pushes that head to
//! Carol's daemons; the laptop adopts the vault and reads what was
//! written before it enrolled. A second run of the wizard does nothing.

use std::time::Duration;

use anyhow::{anyhow, Result};
use zim_api::hub::VaultItem;
use zim_wasm::device_share::{self, Held};

use crate::harness::{until, Harness};
use crate::hub::{Device, Hub};
use crate::web_key::WebKeyActor;

/// The daemon that plays Carol's laptop.
const LAPTOP: &str = "bob";
const CAROL: &str = "carol@e2e.test";
const VAULT: &str = "recipes";
const NOTE: &str = "/soup.md";
const WRITTEN_BEFORE: &str = "carol's soup, from before the laptop";

pub fn run(harness: &Harness, hub: &Hub, deadline: Duration) -> Result<()> {
    let bin = harness.zim_bin.as_path();
    let laptop = harness.node(LAPTOP)?;

    // -- Carol's browser, alone on her account, makes a vault ---------
    let carol = WebKeyActor::new(&hub.url())?;
    hub.enroll(CAROL, &[carol.device()])?;
    let vault = carol.create(VAULT, &[hub.node_id()?], NOTE, WRITTEN_BEFORE.as_bytes())?;
    let id = vault.id();
    println!("  carol's web key made {VAULT} before any other device");

    // -- Her laptop signs in ------------------------------------------
    let laptop_key = laptop.id(bin)?;
    hub.enroll(
        CAROL,
        &[Device {
            pubkey: laptop_key.clone(),
            kem_key: laptop.kem_key()?,
            web: false,
        }],
    )?;
    hub.pair(laptop, bin)?;
    if laptop
        .cli(bin, &["vault", "cat", &id.to_string(), NOTE], None)
        .is_ok()
    {
        return Err(anyhow!("the laptop holds {VAULT} before anyone shared it"));
    }
    println!("  ✓ the laptop enrolled and has nothing");

    // -- The wizard ----------------------------------------------------
    let roster = carol.devices()?;
    let device = device_share::select(&roster, &laptop_key)
        .ok_or_else(|| anyhow!("the laptop is not in carol's roster"))?;
    let carols_key = zim_crypto::PublicKey::from_hex(&carol.device().pubkey)?;
    if !device_share::offerable(device, &carols_key) {
        return Err(anyhow!("the wizard won't offer the laptop anything"));
    }
    let mut open = carol.open(id)?;
    let held = [Held {
        vault: VaultItem {
            vault_id: id,
            name: VAULT.to_string(),
            hub: None,
        },
        members: open.info().members,
    }];
    let missing = device_share::missing(&device.pubkey, &held);
    if missing.len() != 1 || missing[0].vault_id != id {
        return Err(anyhow!(
            "the wizard should offer {VAULT}, offers {missing:?}"
        ));
    }
    let member = device_share::member(device).map_err(|e| anyhow!(e))?;
    if !carol.grant(&mut open, member.clone())? {
        return Err(anyhow!("sharing {VAULT} with the laptop changed nothing"));
    }
    let shared = open.manifest_link().clone();
    println!("  ✓ carol's web key made the laptop a member");

    // -- The laptop pulls it on its own -------------------------------
    until("the laptop adopts carol's vault", deadline, || {
        laptop
            .cli(bin, &["vault", "cat", &id.to_string(), NOTE], None)
            .is_ok_and(|read| read.trim_end() == WRITTEN_BEFORE)
    })?;
    println!("  ✓ the laptop reads what carol wrote before it enrolled");

    // -- Running the wizard again is harmless --------------------------
    let mut again = carol.open(id)?;
    if again.manifest_link() != &shared {
        return Err(anyhow!("carol's vault moved after the share"));
    }
    if carol.grant(&mut again, member)? {
        return Err(anyhow!("a second run of the wizard wrote a new version"));
    }
    println!("  ✓ a second run of the wizard is a no-op");
    Ok(())
}
