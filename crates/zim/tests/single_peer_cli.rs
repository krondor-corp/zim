//! End-to-end CLI smoke against a single daemon.
//!
//! Spawns `zim daemon run` in a temp data dir with a known port
//! written into `config.toml`, polls until the HTTP port is up, then
//! runs the full CLI surface (`zim vault create`, `zim id`,
//! `zim vault head <target>`, etc.) as child processes and asserts
//! on stdout.
//!
//! The daemon is killed on test exit via a Drop guard.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use tempfile::TempDir;

struct DaemonGuard {
    child: Child,
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_zim")
}

fn write_config(home: &TempDir, port: u16) {
    let path = home.path().join("config.toml");
    let body = format!("api_port = {port}\nlog_level = \"info\"\n");
    std::fs::write(&path, body).expect("write config.toml");
}

fn spawn_daemon(home: &TempDir, port: u16) -> DaemonGuard {
    let child = Command::new(bin())
        .env("ZIM_HOME", home.path())
        .env("ZIM_LOG", "zim=info,zim_peer=info")
        .arg("daemon")
        .arg("run")
        .arg("--port")
        .arg(port.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn daemon");
    DaemonGuard { child }
}

fn wait_for_port(port: u16, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if std::net::TcpStream::connect_timeout(
            &format!("127.0.0.1:{port}").parse().unwrap(),
            Duration::from_millis(100),
        )
        .is_ok()
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("daemon never came up on port {port}");
}

fn run(home: &TempDir, args: &[&str]) -> (String, String) {
    let output = Command::new(bin())
        .env("ZIM_HOME", home.path())
        .env("ZIM_LOG", "warn")
        .arg("--plain")
        .args(args)
        .output()
        .expect("spawn cli");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "command failed: zim {args:?}\nstatus: {:?}\nstdout: {stdout}\nstderr: {stderr}",
        output.status
    );
    (stdout, stderr)
}

/// Run a command that is expected to be refused; returns its stderr.
fn run_refused(home: &TempDir, args: &[&str]) -> String {
    let output = Command::new(bin())
        .env("ZIM_HOME", home.path())
        .env("ZIM_LOG", "warn")
        .arg("--plain")
        .args(args)
        .output()
        .expect("spawn cli");
    assert!(
        !output.status.success(),
        "command should have been refused: zim {args:?}"
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn run_with_stdin(home: &TempDir, args: &[&str], stdin: &[u8]) -> (String, String) {
    let mut child = Command::new(bin())
        .env("ZIM_HOME", home.path())
        .env("ZIM_LOG", "warn")
        .arg("--plain")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cli");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin)
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait cli");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "command failed: zim {args:?}\nstatus: {:?}\nstdout: {stdout}\nstderr: {stderr}",
        output.status
    );
    (stdout, stderr)
}

#[test]
fn single_peer_round_trip() {
    let home = tempfile::tempdir().expect("tempdir");
    let port = 17191;
    write_config(&home, port);
    let _daemon = spawn_daemon(&home, port);
    wait_for_port(port, Duration::from_secs(10));

    // Under `--plain`, every op emits JSON; assert against shape
    // rather than pretty text.

    // `zim id` returns a JSON string: "abc...def".
    let (id_out, _) = run(&home, &["id"]);
    let id_str: String = serde_json::from_str(id_out.trim()).expect("id json");
    assert_eq!(id_str.len(), 64, "pubkey hex");

    // Health dashboard with daemon up.
    let (health, _) = run(&home, &["health"]);
    let health_json: serde_json::Value = serde_json::from_str(health.trim()).expect("health json");
    assert_eq!(health_json["daemon_up"], true, "health: {health}");
    assert_eq!(
        health_json["peer_id"].as_str().map(str::len),
        Some(64),
        "health peer_id: {health}"
    );

    // `zim version` returns BuildInfo — has a `version` field.
    let (ver, _) = run(&home, &["version"]);
    let ver_json: serde_json::Value = serde_json::from_str(ver.trim()).expect("version json");
    assert!(
        ver_json.get("version").is_some(),
        "version missing field: {ver}"
    );

    // Empty registry → empty array.
    let (vaults_empty, _) = run(&home, &["vault", "list"]);
    let vaults0: Vec<serde_json::Value> =
        serde_json::from_str(vaults_empty.trim()).expect("vaults json");
    assert!(vaults0.is_empty(), "vaults: {vaults_empty}");

    // Create a vault — name comes back in the response.
    let (create, _) = run(&home, &["vault", "create", "demo"]);
    let created: serde_json::Value = serde_json::from_str(create.trim()).expect("create json");
    assert_eq!(created["name"], "demo", "create: {create}");

    // Registry now lists it.
    let (vaults_one, _) = run(&home, &["vault", "list"]);
    let vaults1: Vec<serde_json::Value> =
        serde_json::from_str(vaults_one.trim()).expect("vaults json");
    assert_eq!(vaults1.len(), 1, "vaults: {vaults_one}");
    assert_eq!(vaults1[0]["name"], "demo", "vaults: {vaults_one}");

    // Freshly-saved genesis — height 0.
    let (head, _) = run(&home, &["vault", "head", "demo"]);
    let head_json: serde_json::Value = serde_json::from_str(head.trim()).expect("head json");
    assert_eq!(head_json["height"], 0, "head: {head}");

    // Empty ls — items array empty.
    let (ls, _) = run(&home, &["vault", "ls", "demo", "/"]);
    let ls_json: serde_json::Value = serde_json::from_str(ls.trim()).expect("ls json");
    assert!(
        ls_json["items"].as_array().unwrap().is_empty(),
        "ls /: {ls}"
    );

    // mkdir.
    let (mkdir, _) = run(&home, &["vault", "mkdir", "demo", "/docs"]);
    let mkdir_json: serde_json::Value = serde_json::from_str(mkdir.trim()).expect("mkdir json");
    assert_eq!(mkdir_json["path"], "/docs", "mkdir: {mkdir}");

    // add from stdin.
    let (add, _) = run_with_stdin(
        &home,
        &["vault", "add", "demo", "/docs/readme.md"],
        b"hello zim\n",
    );
    let add_json: serde_json::Value = serde_json::from_str(add.trim()).expect("add json");
    assert_eq!(add_json["path"], "/docs/readme.md", "add: {add}");

    // ls shows the file.
    let (ls_docs, _) = run(&home, &["vault", "ls", "demo", "/docs"]);
    let ls_docs_json: serde_json::Value = serde_json::from_str(ls_docs.trim()).expect("ls json");
    let items = ls_docs_json["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "ls /docs: {ls_docs}");
    assert_eq!(items[0]["name"], "readme.md", "ls /docs: {ls_docs}");
    assert_eq!(items[0]["kind"], "file", "ls /docs: {ls_docs}");

    // cat — `Bytes` serializes as a JSON array of byte values.
    let (cat, _) = run(&home, &["vault", "cat", "demo", "/docs/readme.md"]);
    let cat_bytes: Vec<u8> = serde_json::from_str(cat.trim()).expect("cat json");
    assert_eq!(cat_bytes, b"hello zim\n", "cat: {cat}");

    // Head height advanced.
    let (head_after, _) = run(&home, &["vault", "head", "demo"]);
    let head_after_json: serde_json::Value =
        serde_json::from_str(head_after.trim()).expect("head json");
    assert!(
        head_after_json["height"].as_u64().unwrap() > 0,
        "head after mutations should advance: {head_after}"
    );

    // rm.
    let (rm, _) = run(&home, &["vault", "rm", "demo", "/docs/readme.md"]);
    let rm_json: serde_json::Value = serde_json::from_str(rm.trim()).expect("rm json");
    assert_eq!(rm_json["path"], "/docs/readme.md", "rm: {rm}");
    let (ls_after_rm, _) = run(&home, &["vault", "ls", "demo", "/docs"]);
    let ls_after_rm_json: serde_json::Value =
        serde_json::from_str(ls_after_rm.trim()).expect("ls json");
    assert!(
        ls_after_rm_json["items"].as_array().unwrap().is_empty(),
        "ls after rm: {ls_after_rm}"
    );

    // rename — the name is this daemon's own label, so renaming writes
    // no new version, and the vault answers to the new name at once.
    let (head_before, _) = run(&home, &["vault", "head", "demo"]);
    let (renamed, _) = run(&home, &["vault", "rename", "demo", "work notes"]);
    let renamed_json: serde_json::Value = serde_json::from_str(renamed.trim()).expect("rename");
    assert_eq!(renamed_json["previous"], "demo", "rename: {renamed}");
    assert_eq!(renamed_json["name"], "work notes", "rename: {renamed}");
    let (vaults_renamed, _) = run(&home, &["vault", "list"]);
    let listed: Vec<serde_json::Value> =
        serde_json::from_str(vaults_renamed.trim()).expect("vaults json");
    assert_eq!(listed[0]["name"], "work notes", "vaults: {vaults_renamed}");
    let (head_renamed, _) = run(&home, &["vault", "head", "work notes"]);
    assert_eq!(head_renamed, head_before, "a rename is not a new version");
}

/// The DIDs a vault is sealed to, from `zim vault shares list` JSON.
fn share_dids(home: &TempDir, vault: &str) -> Vec<String> {
    let (out, _) = run(home, &["vault", "shares", "list", vault]);
    let json: serde_json::Value = serde_json::from_str(out.trim()).expect("shares json");
    json["shares"]
        .as_array()
        .unwrap_or_else(|| panic!("shares: {out}"))
        .iter()
        .map(|s| s["peer"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn an_unpaired_daemon_seals_new_vaults_to_itself_only() {
    let home = tempfile::tempdir().expect("tempdir");
    let port = 17192;
    write_config(&home, port);
    let _daemon = spawn_daemon(&home, port);
    wait_for_port(port, Duration::from_secs(10));

    // Alice's daemon trusts her laptop, but has never paired with a hub —
    // there's no account roster to seal to, and trusted contacts aren't
    // a standing grant.
    // The laptop is offline, so its KEM key comes pasted with the contact.
    let laptop = zim_crypto::PrivateKey::generate();
    let laptop_did = zim_did::Did::from_key(&laptop.public()).to_string();
    let laptop_kem_key = laptop.signed_kem_key().to_string();
    run(
        &home,
        &[
            "peers",
            "add",
            "laptop",
            &laptop_did,
            "--trust",
            "--kem-key",
            &laptop_kem_key,
        ],
    );

    let (create, _) = run(&home, &["vault", "create", "notes"]);
    let created: serde_json::Value = serde_json::from_str(create.trim()).expect("create json");
    assert_eq!(created["devices"], 0, "create: {create}");
    assert_eq!(share_dids(&home, "notes").len(), 1);

    // `--private` is accepted either way.
    run(&home, &["vault", "create", "diary", "--private"]);
    assert_eq!(share_dids(&home, "diary").len(), 1);
}

#[test]
fn alice_shares_with_carols_daemon_only_once_they_are_paired() {
    let home = tempfile::tempdir().expect("tempdir");
    let port = 17197;
    write_config(&home, port);
    let _daemon = spawn_daemon(&home, port);
    wait_for_port(port, Duration::from_secs(10));
    run(&home, &["vault", "create", "notes", "--private"]);

    // Carol sends Alice her daemon's did:key and nothing else.
    let carol = zim_crypto::PrivateKey::generate();
    let carols_did = zim_did::Did::from_key(&carol.public()).to_string();

    // A bare did:key carries no key agreement key, so there is nothing
    // to seal a share to: Alice is told to pair first.
    let refused = run_refused(&home, &["vault", "shares", "add", "notes", &carols_did]);
    assert!(refused.contains("pair with this peer first"), "{refused}");
    assert_eq!(share_dids(&home, "notes").len(), 1);

    // Alice tries to pair while Carol's daemon is offline. Its key
    // cannot be fetched, and a device contact without one does not
    // exist: nothing is stored.
    let refused = run_refused(&home, &["peers", "add", "carol", &carols_did]);
    assert!(refused.contains("could not get the KEM key"), "{refused}");
    let (peers, _) = run(&home, &["peers", "list"]);
    assert!(!peers.contains(&carols_did), "{peers}");

    // Carol sends the signed key along, Alice pairs with it, and the
    // share by contact goes through.
    let carols_kem_key = carol.signed_kem_key().to_string();
    run(
        &home,
        &[
            "peers",
            "add",
            "carol",
            &carols_did,
            "--kem-key",
            &carols_kem_key,
        ],
    );
    run(&home, &["vault", "shares", "add", "notes", "carol"]);
    let shares = share_dids(&home, "notes");
    assert_eq!(shares.len(), 2);
    assert!(shares.contains(&carols_did), "{shares:?}");
}

/// Alice's daemon with a `notes` vault holding `/todo.md` at three
/// versions: heights 1 ("monday"), 2 ("tuesday"), 3 ("wednesday").
fn alice_with_a_rewritten_note(home: &TempDir, port: u16) -> DaemonGuard {
    write_config(home, port);
    let daemon = spawn_daemon(home, port);
    wait_for_port(port, Duration::from_secs(10));
    run(home, &["vault", "create", "notes"]);
    for day in ["monday", "tuesday", "wednesday"] {
        run_with_stdin(home, &["vault", "add", "notes", "/todo.md"], day.as_bytes());
    }
    daemon
}

#[test]
fn alice_reads_yesterdays_note_after_overwriting_it() {
    let home = tempfile::tempdir().expect("tempdir");
    let _daemon = alice_with_a_rewritten_note(&home, 17193);

    // The head holds the latest text.
    let (now, _) = run(&home, &["vault", "cat", "notes", "/todo.md"]);
    let now: Vec<u8> = serde_json::from_str(now.trim()).expect("cat json");
    assert_eq!(now, b"wednesday");

    // `--at` reads the same path as of an earlier height.
    let (then, _) = run(&home, &["vault", "cat", "notes", "/todo.md", "--at", "2"]);
    let then: Vec<u8> = serde_json::from_str(then.trim()).expect("cat json");
    assert_eq!(then, b"tuesday");

    // Before the note existed, the tree was empty.
    let (genesis, _) = run(&home, &["vault", "ls", "notes", "/", "--at", "0"]);
    let genesis: serde_json::Value = serde_json::from_str(genesis.trim()).expect("ls json");
    assert!(genesis["items"].as_array().unwrap().is_empty());
    let (v1, _) = run(&home, &["vault", "ls", "notes", "/", "--at", "1"]);
    let v1: serde_json::Value = serde_json::from_str(v1.trim()).expect("ls json");
    assert_eq!(v1["items"][0]["name"], "todo.md");
}

#[test]
fn reading_a_height_the_vault_never_reached_is_not_found() {
    let home = tempfile::tempdir().expect("tempdir");
    let _daemon = alice_with_a_rewritten_note(&home, 17194);

    let output = Command::new(bin())
        .env("ZIM_HOME", home.path())
        .env("ZIM_LOG", "warn")
        .arg("--plain")
        .args(["vault", "cat", "notes", "/todo.md", "--at", "99"])
        .output()
        .expect("spawn cli");
    assert!(!output.status.success());
}

#[test]
fn log_pages_newest_first() {
    let home = tempfile::tempdir().expect("tempdir");
    let _daemon = alice_with_a_rewritten_note(&home, 17195);
    let me: String = serde_json::from_str(run(&home, &["id"]).0.trim()).expect("id json");

    let heights = |out: &str| -> Vec<u64> {
        let json: serde_json::Value = serde_json::from_str(out.trim()).expect("log json");
        json["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["height"].as_u64().unwrap())
            .collect()
    };

    // Whole chain, newest first, each version signed by Alice's device.
    let (all, _) = run(&home, &["vault", "log", "notes"]);
    assert_eq!(heights(&all), [3, 2, 1, 0]);
    let json: serde_json::Value = serde_json::from_str(all.trim()).unwrap();
    assert_eq!(json["entries"][0]["author"], me.as_str(), "log: {all}");

    // A page of two, then the next page picks up where it stopped.
    let (page1, _) = run(&home, &["vault", "log", "notes", "--limit", "2"]);
    assert_eq!(heights(&page1), [3, 2]);
    let (page2, _) = run(
        &home,
        &["vault", "log", "notes", "--from", "1", "--limit", "2"],
    );
    assert_eq!(heights(&page2), [1, 0]);
}

#[test]
fn alice_adds_a_file_bigger_than_two_megabytes() {
    // axum's extractors default to a 2 MB body limit, which used to win
    // over the daemon's own upload cap and refuse the upload with 413.
    let home = tempfile::tempdir().expect("tempdir");
    let port = 17196;
    write_config(&home, port);
    let _daemon = spawn_daemon(&home, port);
    wait_for_port(port, Duration::from_secs(10));
    run(&home, &["vault", "create", "media"]);

    // Alice adds a 3 MB recording.
    let recording: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let (add, _) = run_with_stdin(
        &home,
        &["vault", "add", "media", "/recording.bin"],
        &recording,
    );
    let add_json: serde_json::Value = serde_json::from_str(add.trim()).expect("add json");
    assert_eq!(add_json["path"], "/recording.bin", "add: {add}");

    // It reads back byte for byte.
    let (cat, _) = run(&home, &["vault", "cat", "media", "/recording.bin"]);
    let cat_bytes: Vec<u8> = serde_json::from_str(cat.trim()).expect("cat json");
    assert!(
        cat_bytes == recording,
        "read back {} bytes",
        cat_bytes.len()
    );
}
