//! `zim-e2e` — the end-to-end verdict tool.
//!
//! Boots a hermetic throwaway environment (real daemons on free ports
//! picked at boot, fresh homes under data/e2e/), wires peers
//! deterministically, applies `bin/dev_/fixtures.toml` through the real CLI, then verifies
//! cross-node sync convergence with poll-until-deadline assertions.
//! The last stages add a real hub and a web key (see `bad_head` and
//! `enroll_share`).
//! Exit code is the verdict.
//!
//! This deliberately does NOT touch the interactive dev environment
//! (`./bin/dev`) — the two can run side by side, as can several
//! worktrees' runs.
//!
//! Usage:
//!   zim-e2e [--keep] [--skip-fuse] [--deadline SECS]
//!
//! Env:
//!   ZIM_BIN   path to the zim binary (default target/debug/zim); the
//!             hub binaries are looked for beside it

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, Result};

mod apply;
mod bad_head;
mod enroll_share;
mod fixtures;
mod harness;
mod hub;
mod verify;
mod web_key;

use harness::Harness;
use hub::Hub;

struct Opts {
    keep: bool,
    skip_fuse: bool,
    deadline: Duration,
    /// `Some(rounds)` — run the tight concurrent-fork repro loop
    /// instead of the full suite.
    fork_rounds: Option<u32>,
}

fn parse_args() -> Result<Opts> {
    let mut opts = Opts {
        keep: false,
        skip_fuse: false,
        deadline: Duration::from_secs(60),
        fork_rounds: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--keep" => opts.keep = true,
            "--skip-fuse" => opts.skip_fuse = true,
            "--deadline" => {
                let secs: u64 = args
                    .next()
                    .ok_or_else(|| anyhow!("--deadline needs seconds"))?
                    .parse()?;
                opts.deadline = Duration::from_secs(secs);
            }
            "--fork-rounds" => {
                let n: u32 = args
                    .next()
                    .ok_or_else(|| anyhow!("--fork-rounds needs a count"))?
                    .parse()?;
                opts.fork_rounds = Some(n);
            }
            "--help" | "-h" => {
                println!("zim-e2e [--keep] [--skip-fuse] [--deadline SECS] [--fork-rounds N]");
                std::process::exit(0);
            }
            other => return Err(anyhow!("unknown arg: {other}")),
        }
    }
    Ok(opts)
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

/// Node nicks: the keys of confit.toml's `[dev.nodes]` — the single
/// source of truth for who the dev peers are. Read as plain TOML, so
/// the harness doesn't need confit; the values (this worktree's
/// interactive ports) are ignored, since the harness picks a free port
/// per nick at boot.
fn node_nicks(root: &std::path::Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(root.join("confit.toml"))?;
    let table: toml::Table = text.parse()?;
    let nicks: Vec<String> = table
        .get("dev")
        .and_then(|dev| dev.get("nodes"))
        .and_then(|nodes| nodes.as_table())
        .map(|nodes| nodes.keys().cloned().collect())
        .unwrap_or_default();
    if nicks.is_empty() {
        return Err(anyhow!("no nodes defined in confit.toml [dev.nodes]"));
    }
    Ok(nicks)
}

fn main() {
    match run() {
        Ok(()) => println!("\ne2e PASS"),
        Err(e) => {
            eprintln!("\ne2e FAIL — {e:#}");
            std::process::exit(1);
        }
    }
}

fn run() -> Result<()> {
    let opts = parse_args()?;
    let root = project_root();
    let zim_bin = std::env::var("ZIM_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("target/debug/zim"));
    if !zim_bin.exists() {
        return Err(anyhow!(
            "zim binary not found at {} — build it first (make e2e does)",
            zim_bin.display()
        ));
    }

    // The dev peers, plus one the bad-head fixture needs and the
    // interactive environment does not: a member who gets removed.
    let mut nicks = node_nicks(&root)?;
    nicks.push(bad_head::REMOVED_MEMBER.to_string());
    let fixtures = fixtures::load(&root.join("bin/dev_/fixtures.toml"))?;

    println!("[1/8] boot: {} daemons on free ports", nicks.len());
    let mut harness = Harness::boot(&zim_bin, &nicks, &root.join("data/e2e"), opts.keep)?;

    println!("[2/8] wire: address books + direct EndpointAddr introduction");
    harness.wire_peers()?;

    if let Some(rounds) = opts.fork_rounds {
        return verify::fork_loop(&harness, rounds, opts.deadline);
    }

    let fuse_ok = !opts.skip_fuse && harness.fuse_available();
    println!(
        "[3/8] fixtures ({} entries, FUSE: {})",
        fixtures.len(),
        if fuse_ok { "enabled" } else { "skipped" }
    );
    let applied = apply::apply(&harness, &fixtures, fuse_ok)?;
    println!("  {} fixtures applied", applied.ran);
    if applied.skipped_fuse > 0 {
        println!(
            "  ({} FUSE fixtures skipped — not a failure)",
            applied.skipped_fuse
        );
    }

    println!("[4/8] cross-node convergence + isolation");
    verify::convergence(&harness, opts.deadline)?;

    println!("[5/8] mutations: round-trip, deletion, concurrent forks");
    verify::mutations(&harness, opts.deadline)?;

    if fuse_ok {
        println!("[5b/8] FUSE across nodes (replica mount)");
        verify::fuse_cross_node(&harness, opts.deadline)?;
    }

    println!("[6/8] durability: restart survives + still syncs");
    verify::durability(&mut harness, opts.deadline)?;

    let hub = Hub::boot(&zim_bin, &harness.data_root, harness.keep)?;

    println!("[7/8] hub: a web key resolves and corrects a bad head");
    bad_head::run(&mut harness, &hub, opts.deadline)?;

    println!("[8/8] hub: a device enrolled late is given the browser's vaults");
    enroll_share::run(&harness, &hub, opts.deadline)?;

    if opts.keep {
        println!(
            "\n--keep: environment left running under {}",
            harness.data_root.display()
        );
    }
    Ok(())
}
