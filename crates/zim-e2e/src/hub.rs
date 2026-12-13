//! A real `zim-hub` for the run: its own home and port, the local
//! filesystem blob store (no container), dev-trust auth.
//!
//! Enrollment goes through `zim-hub-devseed`, which writes the rows a
//! sign-in and device approval would. Pairing a daemon is what
//! `zim hub login` leaves behind: the session file, the hub in the
//! address book, and (the hermetic part) each side handed the other's
//! sockets so no dial waits on discovery.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};

use crate::harness::{free_ports, Node, PID_FILE};

/// A device to enroll: its identity key (hex), its signed X-Wing key,
/// and whether it is the account's web key.
pub struct Device {
    pub pubkey: String,
    pub kem_key: String,
    pub web: bool,
}

pub struct Hub {
    port: u16,
    home: PathBuf,
    devseed: PathBuf,
    child: Option<Child>,
}

impl Hub {
    /// Spawn the hub built beside `zim_bin` under `data_root/hub`.
    pub fn boot(zim_bin: &Path, data_root: &Path, keep: bool) -> Result<Self> {
        let bins = zim_bin.parent().ok_or_else(|| anyhow!("zim has no dir"))?;
        let (hub_bin, devseed) = (bins.join("zim-hub"), bins.join("zim-hub-devseed"));
        for bin in [&hub_bin, &devseed] {
            if !bin.exists() {
                return Err(anyhow!(
                    "{} not found — build it first (make e2e does)",
                    bin.display()
                ));
            }
        }
        let port = free_ports(1)?[0];
        let home = data_root.join("hub");
        std::fs::create_dir_all(&home)?;
        let log = std::fs::File::create(home.join("hub.out"))?;
        let child = Command::new(&hub_bin)
            .env("ZIM_HUB_LISTEN", format!("127.0.0.1:{port}"))
            .env("ZIM_HUB_HOME", &home)
            .env("ZIM_HUB_HOST", format!("127.0.0.1%3A{port}"))
            .env("ZIM_HUB_AUTH", "dev-trust")
            .env("ZIM_HUB_LOG", "debug")
            .env_remove("ZIM_HUB_S3_ENDPOINT")
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log))
            .spawn()
            .context("spawn zim-hub")?;
        std::fs::write(home.join(PID_FILE), child.id().to_string())?;
        let hub = Self {
            port,
            home,
            devseed,
            child: (!keep).then_some(child),
        };
        hub.wait_healthy(Duration::from_secs(30))?;
        Ok(hub)
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The hub's `did:web` (port colon percent-encoded, per the spec).
    pub fn did(&self) -> String {
        format!("did:web:127.0.0.1%3A{}", self.port)
    }

    fn wait_healthy(&self, deadline: Duration) -> Result<()> {
        let start = Instant::now();
        let livez = format!("{}/_status/livez", self.url());
        while !reqwest::blocking::get(&livez)
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            if start.elapsed() > deadline {
                let out = std::fs::read_to_string(self.home.join("hub.out")).unwrap_or_default();
                let tail: Vec<_> = out.lines().rev().take(10).collect();
                return Err(anyhow!(
                    "hub never became healthy; output tail:\n{}",
                    tail.into_iter().rev().collect::<Vec<_>>().join("\n")
                ));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(())
    }

    /// The hub's node id: what a browser-made vault lists as a sync peer
    /// (the browser reads it off the hub's DID document; the dev route
    /// is quicker here).
    pub fn node_id(&self) -> Result<zim_crypto::PublicKey> {
        let addr: serde_json::Value =
            reqwest::blocking::get(format!("{}/_dev/peer/addr", self.url()))?
                .error_for_status()?
                .json()?;
        let id = addr["node_id"]
            .as_str()
            .ok_or_else(|| anyhow!("no node id in the hub's peer address"))?;
        zim_crypto::PublicKey::from_hex(id).map_err(|e| anyhow!("hub node id {id}: {e}"))
    }

    /// Give `email` an account holding `devices` (added to the account
    /// if it exists).
    pub fn enroll(&self, email: &str, devices: &[Device]) -> Result<()> {
        let args: Vec<String> = devices
            .iter()
            .map(|d| {
                let kind = if d.web { ",web" } else { "" };
                format!("{},{}{kind}", d.pubkey, d.kem_key)
            })
            .collect();
        let out = Command::new(&self.devseed)
            .env("ZIM_HUB_HOME", &self.home)
            .env("ZIM_DEV_SEED_EMAIL", email)
            .args(&args)
            .output()
            .context("run zim-hub-devseed")?;
        if !out.status.success() {
            return Err(anyhow!(
                "enroll {email}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    }

    /// Pair `node`'s daemon with this hub, as `zim hub login` would.
    pub fn pair(&self, node: &Node, zim_bin: &Path) -> Result<()> {
        let session = serde_json::json!({
            "hub_url": self.url(),
            "enrolled_pubkey": node.id(zim_bin)?,
            "enrolled_at": "2026-01-01T00:00:00Z",
        });
        std::fs::write(
            node.home.join("hub-session.json"),
            serde_json::to_vec_pretty(&session)?,
        )?;
        node.cli(zim_bin, &["peers", "add", "hub", &self.did()], None)?;

        // Each side gets the other's sockets.
        let client = reqwest::blocking::Client::new();
        let nodes_addr: serde_json::Value = client
            .post(node.api("/api/v0/peers/addr"))
            .json(&serde_json::json!({}))
            .send()?
            .json()?;
        client
            .post(format!("{}/_dev/peer/introduce", self.url()))
            .json(&nodes_addr)
            .send()?
            .error_for_status()
            .with_context(|| format!("introduce {} to the hub", node.nick))?;
        let hubs_addr: serde_json::Value = client
            .get(format!("{}/_dev/peer/addr", self.url()))
            .send()?
            .error_for_status()
            .context("the hub's peer address (is it a dev-login build?)")?
            .json()?;
        client
            .post(node.api("/api/v0/peers/introduce"))
            .json(&hubs_addr)
            .send()?
            .error_for_status()
            .with_context(|| format!("introduce the hub to {}", node.nick))?;
        Ok(())
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
