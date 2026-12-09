//! The shim suite (U66, D25): every test drives the real binary with
//! no subcommand — the shape every existing client config names —
//! over raw stdio, so the full shim→daemon path is what runs: the
//! connect phase, the preamble, the byte proxy, and the degraded
//! failure mode. The suite's pins are the task's
//! acceptance: a session answers through the spawned daemon with the
//! `--repo` flag reaching it as the per-connection default; the
//! daemon absent → the retry window → the degraded handshake
//! (byte-compared against a daemon-backed session's, so a client
//! cannot tell the modes apart) and every `tools/call` answering
//! §6.1's `io` carrier; the daemon spawned when absent and attached
//! to (never duplicated) when present; the daemon killed after the
//! connect window reaped while the shim still lives (U121 — the
//! spawned handle is carried, not dropped at connect success); the
//! daemon killed during the degraded serve reaped (U122 — the
//! degraded arm reaps on a ticker while the failure mode waits); the
//! daemon killed inside the degraded mode's initialize window reaped
//! too (U123 — the ticker runs beside the serve future, before the
//! client's handshake); the degraded fixture's cleanup running on the
//! unwind path too (U124 — a panicking fixture scope leaves no shim or
//! daemon behind); and the abnormal end — the daemon lost
//! mid-session beyond the reconnect's recovery, exiting 1 without
//! waiting for the client's still-open stdin (the binary's bounded
//! teardown, pinned by a test that hung on the pre-fix code; the
//! reconnect's success path is the update suite's, U67).
//!
//! Where a test must let the real [`RETRY_WINDOW`] expire — the
//! absent-daemon carrier and the degraded reap — it pays the honest
//! cost. The fixture is the daemon suite's
//! shape: bare registered repos (the `repo_show` answers need only
//! the repo node), two distinct slugs so the per-connection default
//! has a real choice, every store handle dropped before the binary
//! spawns (the advisory lock is per process). The daemon cleanup is
//! the common drive's own rule and, in the degraded window's tests
//! (8 and 9), the fixture guard's drop; the attach test drives
//! manually so the mid-session daemon census can run while the
//! session is live.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::indexing_slicing
    )
)]

mod common;

mod shim {
    use std::fs::File;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
    use std::str::FromStr;
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::Value;
    use tempfile::TempDir;
    use todo_domain::{Repo, RepoSlug, Timestamp};
    use todo_mcp::shim::RETRY_WINDOW;
    use todo_store::DataRoot;

    use super::common::{assert_carrier, call, daemon_pids, drive_with, stop_daemon};

    /// The fixture repo's slug.
    const FIXTURE: &str = "fixture";
    /// The second repo's slug — a different default for a different
    /// connection.
    const ALPHA: &str = "alpha";
    /// How long a manual session's reads wait before failing the
    /// assertion instead of hanging the suite.
    const READ_TIMEOUT: Duration = Duration::from_secs(20);
    /// How long the lost-daemon test waits for the shim's exit: the
    /// bounded teardown answers within milliseconds of the loss, so
    /// the bound exists to catch the unbounded wait (the pre-fix
    /// hang), not to tolerate one.
    const EXIT_BOUND: Duration = Duration::from_secs(10);

    /// A fixed canonical timestamp.
    fn ts(value: &str) -> Timestamp {
        Timestamp::parse(value).expect("a fixed canonical timestamp")
    }

    /// Registers one bare repo — the repo node is all a session's
    /// `repo_show` needs — dropping the store handle before the
    /// binary spawns (the advisory lock is per process).
    fn register_repo(root: &DataRoot, slug: &str, path: &str, instant: &str) {
        let store = root
            .register(Repo {
                slug: RepoSlug::from_str(slug).expect("a valid slug"),
                name: slug.to_owned(),
                path: path.to_owned(),
                registered_at: ts(instant),
            })
            .expect("the repo registers");
        drop(store);
    }

    /// A temp root with two bare repos registered — two distinct
    /// slugs so the per-connection default has a real choice. The
    /// registered paths are placeholders the test's cwd never
    /// matches.
    fn shim_root() -> TempDir {
        let root = TempDir::new().expect("a fresh temp root");
        let data_root = DataRoot::new(root.path());
        register_repo(
            &data_root,
            FIXTURE,
            "/repos/fixture",
            "2026-10-13T08:00:00Z",
        );
        register_repo(&data_root, ALPHA, "/repos/alpha", "2026-10-13T09:00:00Z");
        root
    }

    /// The fixture slug, parsed.
    fn fixture_slug() -> RepoSlug {
        RepoSlug::from_str(FIXTURE).expect("a valid slug")
    }

    /// The repo slug of one `repo_show` response's structured
    /// payload.
    fn slug_of(response: &str) -> String {
        let value: Value = serde_json::from_str(response).expect("the response is JSON");
        value["result"]["structuredContent"]["slug"]
            .as_str()
            .expect("the repo slug")
            .to_owned()
    }

    /// One response line by its JSON-RPC id — never by position: rmcp
    /// dispatches each request in its own task (§6.3), so arrivals
    /// can reorder under a write-everything drive (the wire suite's
    /// rapid-fire rule).
    fn response_of(id: u64, lines: &[String]) -> &str {
        let prefix = format!(r#"{{"jsonrpc":"2.0","id":{id},""#);
        lines
            .iter()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("the id-{id} response is missing: {lines:?}"))
    }

    /// The initialize request every session opens with — protocol
    /// 2025-11-25, the version this server declares.
    const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"u66","version":"0"}}}"#;

    /// The handshake-completion notification — no response.
    const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;

    /// A `tools/list` request with a fixed id.
    const TOOLS_LIST: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

    /// 1. A shim's session answers through the daemon: the relaxed
    ///    `repo_show` (absent repo parameter) answers the `--repo`
    ///    flag's default — the per-connection default the preamble
    ///    carried — and an explicit parameter still wins (D8's
    ///    order). The session cannot answer otherwise: D25's
    ///    no-fallback means every byte came through the daemon the
    ///    shim spawned.
    #[test]
    fn a_shims_session_answers_through_the_daemon() {
        let root = shim_root();
        let driven = drive_with(
            root.path(),
            Some(&fixture_slug()),
            &[
                call(2, "repo_show", "{}"),
                call(3, "repo_show", &format!(r#"{{"repo":"{ALPHA}"}}"#)),
            ],
        );
        assert!(
            driven.status.success(),
            "a completed session ends 0; stderr: {}",
            driven.stderr
        );
        assert_eq!(slug_of(&driven.responses[0]), FIXTURE);
        assert_eq!(slug_of(&driven.responses[1]), ALPHA);
    }

    /// 2. The daemon absent → the retry window → the degraded
    ///    failure mode. The root's socket path is occupied by a
    ///    directory — the connect fails, the spawned daemon's ensure
    ///    cannot remove it and exits — so the shim waits out the real
    ///    window (the honest cost where it must genuinely expire) and then
    ///    serves degraded: the initialize handshake and `tools/list`
    ///    byte-identical to a daemon-backed session's (a client
    ///    cannot tell the modes apart), every `tools/call` answering
    ///    §6.1's `io` carrier naming the daemon unreachable and the
    ///    window expired, and the client's close ending the process
    ///    0 — the session completed, degraded or not.
    #[test]
    fn the_daemon_absent_answers_the_io_carrier_after_the_window() {
        // The healthy root: a daemon-backed session, for the
        // byte-comparison.
        let healthy = shim_root();
        let healthy_lines = drive_lines(
            healthy.path(),
            &[
                INITIALIZE.to_owned(),
                INITIALIZED.to_owned(),
                TOOLS_LIST.to_owned(),
            ],
        );
        assert_eq!(healthy_lines.len(), 2, "the handshake and the list");

        // The broken root: the socket path occupied by a directory —
        // neither connectable nor removable, so the spawned daemon's
        // ensure fails and it exits, and no daemon can ever bind.
        let broken = shim_root();
        std::fs::create_dir(broken.path().join("serve.sock")).expect("the socket path is occupied");
        let started = Instant::now();
        let broken_lines = drive_lines(
            broken.path(),
            &[
                INITIALIZE.to_owned(),
                INITIALIZED.to_owned(),
                TOOLS_LIST.to_owned(),
                call(3, "repo_show", "{}"),
            ],
        );
        assert!(
            started.elapsed() >= RETRY_WINDOW,
            "the failure mode answered after the real window: {:?}",
            started.elapsed()
        );
        assert_eq!(
            broken_lines.len(),
            3,
            "the handshake, the list, the carrier"
        );

        // The handshake and the tool list are byte-identical between
        // the modes — the degraded server is the daemon's shape. The
        // responses are matched by JSON-RPC id (the module-level
        // helper's rule), never by position.
        assert_eq!(
            response_of(1, &broken_lines),
            response_of(1, &healthy_lines),
            "the handshake is byte-identical to the daemon's"
        );
        assert_eq!(
            response_of(2, &broken_lines),
            response_of(2, &healthy_lines),
            "tools/list is byte-identical to the daemon's"
        );
        // Every tool call answers the io carrier.
        let message = format!(
            "the daemon is unreachable: no connection to {} within the {}s retry window — \
             the tool did not run; retry the call once the daemon is back",
            broken.path().join("serve.sock").display(),
            RETRY_WINDOW.as_secs()
        );
        assert_carrier(response_of(3, &broken_lines), "io", &message);
    }

    /// 3. The daemon spawned when absent, attached to when present:
    ///    (a) no daemon pre-existing — the session works, which is
    ///    the proof of the spawn (the shim cannot answer otherwise);
    ///    (b) a daemon pre-existing — the shim attaches, and exactly
    ///    one daemon serves the root while the session is live: the
    ///    pre-existing pid, never a second one.
    #[test]
    fn the_daemon_is_spawned_when_absent_and_attached_when_present() {
        // (a) No daemon pre-existing: the session answers through the
        // daemon the shim spawned (the common drive stops it after).
        let root = shim_root();
        let driven = drive_with(
            root.path(),
            Some(&fixture_slug()),
            &[call(2, "repo_show", "{}")],
        );
        assert!(
            driven.status.success(),
            "a completed session ends 0; stderr: {}",
            driven.stderr
        );
        assert_eq!(slug_of(&driven.responses[0]), FIXTURE);

        // (b) A daemon pre-existing: spawn it, wait for the socket,
        // then drive a shim session manually so the daemon census can
        // run while the session is live.
        let present = shim_root();
        let daemon = spawn_daemon(present.path());
        wait_for_socket(present.path());
        let mut session = Session::open(present.path(), Some(&fixture_slug()));
        session.finish_handshake();
        let response = session.call(2, "repo_show", "{}");
        assert_eq!(slug_of(&response), FIXTURE, "{response}");
        // Exactly one daemon serves this root while the session is
        // live: the pre-existing pid, never a second one.
        let pids = daemon_pids(present.path());
        assert_eq!(
            pids,
            vec![daemon.id()],
            "the shim attached to the pre-existing daemon, no second one appeared"
        );
        drop(session);
        // The common rule, applied by hand for the manual drive: stop
        // the daemon, then reap the test's own child.
        stop_daemon(present.path());
        let output = daemon.wait_with_output().expect("the daemon is reaped");
        assert_eq!(output.status.code(), Some(0));
    }

    /// 4. The abnormal end does not hang the exit: a live session
    ///    whose daemon is SIGKILLed beyond recovery — the socket path
    ///    replaced by an un-bindable directory before the kill, so
    ///    the reconnect's respawned daemon can never ensure the
    ///    socket and the retry window expires — answers one stderr
    ///    line and exit 1 within the bound, never waiting for the
    ///    client. The pre-fix shape hung exactly here: the runtime's
    ///    implicit drop waited out the client task's in-flight
    ///    blocking-pool stdin read, so the exit code arrived only
    ///    when the client closed — a supervisor waiting on the exit
    ///    (U67's restart flow) would deadlock. The fix is the
    ///    binary's bounded teardown; this test pins it. The
    ///    reconnect-success path — the same SIGKILL with a bindable
    ///    socket — is the update suite's (tests/update.rs).
    #[test]
    fn a_lost_daemon_exits_one_without_waiting_for_the_client() {
        let root = shim_root();
        let mut child = Command::new(env!("CARGO_BIN_EXE_todo-mcp"))
            .arg("--root")
            .arg(root.path())
            .arg("--repo")
            .arg(FIXTURE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shim spawns");
        let mut stdin = child.stdin.take().expect("the shim's stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("the shim's stdout"));
        // The handshake completes through the daemon the shim spawned.
        stdin
            .write_all(format!("{INITIALIZE}\n{INITIALIZED}\n").as_bytes())
            .expect("the handshake is sent");
        let mut handshake = String::new();
        stdout
            .read_line(&mut handshake)
            .expect("the handshake arrives");
        assert!(
            handshake.starts_with(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"#),
            "{handshake}"
        );
        // The socket path is made un-bindable BEFORE the kill: the
        // live daemon keeps serving its connected session (the socket
        // file's removal orphans its inode, nothing more), and the
        // reconnect's respawned daemon — probing, failing to remove
        // the directory, exiting — can never bind, so the shim's
        // reconnect window expires into the terminal.
        let pids = daemon_pids(root.path());
        assert_eq!(pids.len(), 1, "one daemon serves the root");
        std::fs::remove_file(root.path().join("serve.sock"))
            .expect("the live daemon's socket file is removed");
        std::fs::create_dir(root.path().join("serve.sock")).expect("the socket path is occupied");
        let signal = Command::new("/bin/kill")
            .arg("-9")
            .arg(pids[0].to_string())
            .status()
            .expect("the signal tool runs");
        assert!(signal.success(), "the SIGKILL is delivered");
        // The shim answers the loss with the terminal — the reconnect
        // window expired, one stderr line, exit 1 — within the bound,
        // without waiting for the client's still-open stdin.
        let deadline = Instant::now() + EXIT_BOUND;
        let status = loop {
            if let Some(status) = child.try_wait().expect("the shim is waitable") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "the shim exits within the bound after the loss — the exit must not \
                 wait on the client's open stdin"
            );
            thread::sleep(Duration::from_millis(25));
        };
        assert_eq!(status.code(), Some(1), "the lost connection is exit 1");
        drop(stdin);
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .expect("the shim's stderr")
            .read_to_string(&mut stderr)
            .expect("read the shim's stderr");
        assert!(
            stderr.contains("the daemon connection was lost mid-session"),
            "one stderr line names the loss: {stderr}"
        );
    }

    /// 5. The client's EOF mid-reconnect still ends the session 0: a
    ///    live session whose daemon is SIGKILLed, the client closing
    ///    stdin shortly after the kill with NO post-kill bytes — the
    ///    EOF read completes while the reconnect is still running, so
    ///    the half the copy task holds and shuts down is the stale
    ///    generation's, and the current generation's half sits
    ///    untaken in the slot. The proxy loop must forward the EOF to
    ///    the current generation (take the slot's untaken half, shut
    ///    it down) and exit 0 within the bound — the pre-fix shape
    ///    hung forever here: the respawned daemon never saw its
    ///    transport EOF and the unbounded await waited it out. The
    ///    update suite never caught this because its clients send a
    ///    query before closing — the bytes arm re-acquires, the EOF
    ///    rides the fresh half.
    #[test]
    fn a_client_eof_mid_reconnect_still_ends_zero() {
        let root = shim_root();
        let mut child = Command::new(env!("CARGO_BIN_EXE_todo-mcp"))
            .arg("--root")
            .arg(root.path())
            .arg("--repo")
            .arg(FIXTURE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shim spawns");
        let mut stdin = child.stdin.take().expect("the shim's stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("the shim's stdout"));
        stdin
            .write_all(format!("{INITIALIZE}\n{INITIALIZED}\n").as_bytes())
            .expect("the handshake is sent");
        let mut handshake = String::new();
        stdout
            .read_line(&mut handshake)
            .expect("the handshake arrives");
        assert!(
            handshake.starts_with(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"#),
            "{handshake}"
        );
        // The daemon dies hard; the client closes stdin shortly
        // after — mid-reconnect, the respawn's bind still hundreds of
        // milliseconds out — with no bytes after the kill.
        let pids = daemon_pids(root.path());
        assert_eq!(pids.len(), 1, "one daemon serves the root");
        let signal = Command::new("/bin/kill")
            .arg("-9")
            .arg(pids[0].to_string())
            .status()
            .expect("the signal tool runs");
        assert!(signal.success(), "the SIGKILL is delivered");
        thread::sleep(Duration::from_millis(50));
        drop(stdin);
        // The session ends 0 within the bound: the reconnect
        // completes, the EOF reaches the new generation, the daemon's
        // session ends, the copy EOFs.
        let deadline = Instant::now() + EXIT_BOUND;
        let status = loop {
            if let Some(status) = child.try_wait().expect("the shim is waitable") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "the shim exits 0 after the EOF — the EOF must reach the \
                 respawned generation, not die with the stale half"
            );
            thread::sleep(Duration::from_millis(25));
        };
        assert_eq!(status.code(), Some(0), "the completed session ends 0");
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .expect("the shim's stderr")
            .read_to_string(&mut stderr)
            .expect("read the shim's stderr");
        assert!(stderr.is_empty(), "the reconnect is silent: {stderr}");
        stop_daemon(root.path());
    }

    /// 6. The client's EOF after a completed reconnect still ends the
    ///    session 0: the same kill, the stdin close landing after the
    ///    respawn — the copy task is blocked in its read under the
    ///    NEW generation but still holding the stale half (no bytes
    ///    ever arrived to make it re-acquire), so its EOF shutdown
    ///    hits the dead socket while the current generation's half
    ///    sits untaken in the slot. The forwarding is the same fix;
    ///    the pre-fix shape hung here too.
    #[test]
    fn a_client_eof_after_the_reconnect_still_ends_zero() {
        let root = shim_root();
        let mut child = Command::new(env!("CARGO_BIN_EXE_todo-mcp"))
            .arg("--root")
            .arg(root.path())
            .arg("--repo")
            .arg(FIXTURE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shim spawns");
        let mut stdin = child.stdin.take().expect("the shim's stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("the shim's stdout"));
        stdin
            .write_all(format!("{INITIALIZE}\n{INITIALIZED}\n").as_bytes())
            .expect("the handshake is sent");
        let mut handshake = String::new();
        stdout
            .read_line(&mut handshake)
            .expect("the handshake arrives");
        assert!(
            handshake.starts_with(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"#),
            "{handshake}"
        );
        // The daemon dies hard; the respawn is awaited, then the
        // reconnect is given the retry cadence to complete its
        // connect, handshake and publish before the close.
        let pids = daemon_pids(root.path());
        assert_eq!(pids.len(), 1, "one daemon serves the root");
        let old_daemon = pids[0];
        let signal = Command::new("/bin/kill")
            .arg("-9")
            .arg(old_daemon.to_string())
            .status()
            .expect("the signal tool runs");
        assert!(signal.success(), "the SIGKILL is delivered");
        let deadline = Instant::now() + EXIT_BOUND;
        loop {
            let pids = daemon_pids(root.path());
            if pids.len() == 1 && pids[0] != old_daemon {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the respawn lands within the bound: {pids:?}"
            );
            thread::sleep(Duration::from_millis(25));
        }
        thread::sleep(Duration::from_millis(500));
        drop(stdin);
        let deadline = Instant::now() + EXIT_BOUND;
        let status = loop {
            if let Some(status) = child.try_wait().expect("the shim is waitable") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "the shim exits 0 after the EOF — the EOF must reach the \
                 current generation, not die with the stale half"
            );
            thread::sleep(Duration::from_millis(25));
        };
        assert_eq!(status.code(), Some(0), "the completed session ends 0");
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .expect("the shim's stderr")
            .read_to_string(&mut stderr)
            .expect("read the shim's stderr");
        assert!(stderr.is_empty(), "the reconnect is silent: {stderr}");
        stop_daemon(root.path());
    }

    /// 7. A daemon killed after the connect window is reaped, not left
    ///    a zombie (U121): the spawned handle is carried for the
    ///    shim's whole life, so the killed generation is the shim's to
    ///    reap on the reconnect. The old daemon is a child of the live
    ///    shim; the reconnect respawns a fresh one, and the old pid
    ///    must then be gone from the process table while the shim is
    ///    still alive — the pre-fix shape dropped the handle after the
    ///    connect window, so the SIGKILLed daemon stayed `<defunct>`
    ///    until the shim exited.
    #[test]
    fn a_daemon_killed_after_the_connect_window_is_reaped() {
        let root = shim_root();
        let mut child = Command::new(env!("CARGO_BIN_EXE_todo-mcp"))
            .arg("--root")
            .arg(root.path())
            .arg("--repo")
            .arg(FIXTURE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shim spawns");
        let mut stdin = child.stdin.take().expect("the shim's stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("the shim's stdout"));
        stdin
            .write_all(format!("{INITIALIZE}\n{INITIALIZED}\n").as_bytes())
            .expect("the handshake is sent");
        let mut handshake = String::new();
        stdout
            .read_line(&mut handshake)
            .expect("the handshake arrives");
        assert!(
            handshake.starts_with(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"#),
            "{handshake}"
        );
        // The daemon dies hard after the connect window closed, so the
        // live proxy session observes the loss and the reconnect
        // respawns the daemon.
        let pids = daemon_pids(root.path());
        assert_eq!(pids.len(), 1, "one daemon serves the root");
        let old_daemon = pids[0];
        let signal = Command::new("/bin/kill")
            .arg("-9")
            .arg(old_daemon.to_string())
            .status()
            .expect("the signal tool runs");
        assert!(signal.success(), "the SIGKILL is delivered");
        // The reconnect's respawn must appear: one new pid, not the
        // killed one.
        let deadline = Instant::now() + EXIT_BOUND;
        loop {
            let pids = daemon_pids(root.path());
            if pids.len() == 1 && pids[0] != old_daemon {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the respawn lands within the bound: {pids:?}"
            );
            thread::sleep(Duration::from_millis(25));
        }
        // With the shim still alive, the old pid must be gone from the
        // process table. Pre-fix it never was: the connect phase
        // dropped its Child handle on success, so the SIGKILLed daemon
        // held its pid as a zombie until the shim exited.
        let deadline = Instant::now() + EXIT_BOUND;
        loop {
            let output = Command::new("ps")
                .args(["-p", &old_daemon.to_string(), "-o", "stat="])
                .output()
                .expect("ps runs");
            if output.stdout.is_empty() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the old daemon ({old_daemon}) is reaped while the shim lives; \
                 ps stat: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            thread::sleep(Duration::from_millis(25));
        }
        // The completed session still ends 0, silently.
        drop(stdin);
        let deadline = Instant::now() + EXIT_BOUND;
        let status = loop {
            if let Some(status) = child.try_wait().expect("the shim is waitable") {
                break status;
            }
            assert!(Instant::now() < deadline, "the shim exits 0 after the EOF");
            thread::sleep(Duration::from_millis(25));
        };
        assert_eq!(status.code(), Some(0), "the completed session ends 0");
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .expect("the shim's stderr")
            .read_to_string(&mut stderr)
            .expect("read the shim's stderr");
        assert!(stderr.is_empty(), "the reconnect is silent: {stderr}");
        stop_daemon(root.path());
    }

    /// 8. A daemon spawned into the degraded window and killed during
    ///    its serve is reaped, not held as a zombie (U122): the ensure
    ///    lock is held so the spawned daemon blocks before binding,
    ///    the retry window expires into the terminal degraded mode
    ///    with that child alive, and the SIGKILL mid-serve must leave
    ///    no `<defunct>` child under the shim while the shim lives.
    ///    Pre-fix the degraded arm held the child holder across
    ///    `waiting()` with no mid-serve reap, so the killed daemon
    ///    stayed a zombie until the client closed and the shim exited.
    #[test]
    fn a_daemon_killed_in_the_degraded_serve_is_reaped() {
        let root = shim_root();
        // The fixture holds the ensure lock, so the daemon's startup
        // ensure blocks and the spawned child is alive but never binds;
        // the shim's retry window expires into the degraded mode with
        // the child held.
        let mut fixture = DegradedFixture::start(root.path());
        // The client's handshake rides the pipe until the degraded
        // mode starts serving after the real window.
        fixture.send_handshake();
        let handshake = fixture.receive();
        assert!(
            handshake.starts_with(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"#),
            "{handshake}"
        );
        // The spawned daemon is alive and blocked in the ensure — the
        // one child the degraded arm holds.
        let daemon = fixture.wait_for_daemon();
        assert_eq!(
            daemon_pids(root.path()).len(),
            1,
            "one spawned daemon blocks in the ensure"
        );
        // Kill it mid-serve: the shim is in the terminal degraded mode
        // and must reap the child without waiting for the client.
        let signal = Command::new("/bin/kill")
            .arg("-9")
            .arg(daemon.to_string())
            .status()
            .expect("the signal tool runs");
        assert!(signal.success(), "the SIGKILL is delivered");
        // With the shim still alive and its client still connected,
        // the killed daemon must be gone from the process table.
        // Pre-fix it stayed `<defunct>` until the client closed: the
        // degraded arm held the holder across `waiting()` with no
        // mid-serve reap.
        wait_until_gone(daemon, "the daemon is reaped while the degraded shim lives");
        // The completed degraded session still ends 0, silently.
        let (status, stderr) = fixture.finish();
        assert_eq!(status.code(), Some(0), "the completed session ends 0");
        assert!(
            stderr.is_empty(),
            "the degraded session is silent: {stderr}"
        );
    }

    /// 9. A daemon killed BEFORE the degraded handshake is reaped
    ///    (U123): the ensure lock is held so the spawned daemon blocks
    ///    and stays alive, the retry window expires into the degraded
    ///    failure mode, and the client has not sent `initialize` — the
    ///    degraded serve is still awaiting it. The SIGKILL must leave
    ///    no `<defunct>` child under the shim while the shim lives.
    ///    Pre-fix the degraded arm awaited `serve()` before its reaper
    ///    loop existed, so the killed daemon stayed a zombie until the
    ///    client's handshake arrived.
    #[test]
    fn a_daemon_killed_before_the_degraded_handshake_is_reaped() {
        let root = shim_root();
        // The fixture holds the ensure lock: the spawned daemon stays
        // alive, never binds, and the shim's retry window expires into
        // the degraded mode with the child held.
        let mut fixture = DegradedFixture::start(root.path());
        // No handshake yet: the client stays silent while the shim's
        // connect window runs. Wait for the spawned daemon, blocked in
        // the ensure.
        let daemon = fixture.wait_for_daemon();
        assert_eq!(
            daemon_pids(root.path()).len(),
            1,
            "one spawned daemon blocks in the ensure"
        );
        // Alive and blocked, not a zombie: the held lock is what keeps
        // it in the ensure.
        let alive = Command::new("ps")
            .args(["-p", &daemon.to_string(), "-o", "stat="])
            .output()
            .expect("ps runs");
        let alive_stat = String::from_utf8_lossy(&alive.stdout);
        assert!(
            !alive_stat.trim().is_empty() && !alive_stat.trim_start().starts_with('Z'),
            "the spawned daemon is alive in the ensure; ps stat: {alive_stat}"
        );
        // The real window expires with the client still silent: the
        // shim is inside the degraded serve, awaiting initialize.
        thread::sleep(RETRY_WINDOW + Duration::from_secs(1));
        assert!(
            fixture
                .shim()
                .try_wait()
                .expect("the shim is waitable")
                .is_none(),
            "the shim serves degraded while the client is silent"
        );
        // Kill the child before the handshake: the degraded arm must
        // reap it while the serve future is still pending.
        let signal = Command::new("/bin/kill")
            .arg("-9")
            .arg(daemon.to_string())
            .status()
            .expect("the signal tool runs");
        assert!(signal.success(), "the SIGKILL is delivered");
        // With the shim still alive and its client still silent, the
        // killed daemon must be gone from the process table. Pre-fix it
        // stayed `<defunct>` until the client's handshake arrived: the
        // degraded arm awaited `serve()` before its reaper loop began.
        wait_until_gone(
            daemon,
            "the daemon is reaped while the degraded shim lives before the handshake",
        );
        // The degraded serve still answers the handshake driven late,
        // and the completed session still ends 0, silently.
        fixture.send_handshake();
        let handshake = fixture.receive();
        assert!(
            handshake.starts_with(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"#),
            "{handshake}"
        );
        let (status, stderr) = fixture.finish();
        assert_eq!(status.code(), Some(0), "the completed session ends 0");
        assert!(
            stderr.is_empty(),
            "the degraded session is silent: {stderr}"
        );
    }

    /// 10. The degraded fixture's cleanup is unwind-safe (U124): a
    ///     scoped fixture that panics before its explicit cleanup must
    ///     still leave no shim and no daemon behind. Tests 8 and 9
    ///     hold the ensure lock and spawn before their cleanup, so a
    ///     failed assertion there would otherwise leak the blocked
    ///     daemon and the shim into the next test's pid census.
    #[test]
    fn a_panicking_fixture_leaves_no_processes() {
        let root = shim_root();
        let mut shim_pid = None;
        let mut daemon_pid = None;
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let fixture = DegradedFixture::start(root.path());
            shim_pid = Some(fixture.shim_pid());
            daemon_pid = Some(fixture.wait_for_daemon());
            panic!("the fixture scope panics before its explicit cleanup");
        }));
        assert!(panicked.is_err(), "the fixture scope unwinds");
        let shim = shim_pid.expect("the shim pid was captured before the panic");
        let daemon = daemon_pid.expect("the daemon pid was captured before the panic");
        wait_until_gone(shim, "the shim is gone after the fixture's unwind");
        wait_until_gone(daemon, "the daemon is gone after the fixture's unwind");
        assert!(
            daemon_pids(root.path()).is_empty(),
            "no daemon remains for the root"
        );
    }

    /// A degraded-window fixture: `serve.lock` held, the shim spawned
    /// with its stdio taken. Tests 8 and 9 drive it directly; the
    /// unwind-safety pin (U124) panics inside it before any explicit
    /// cleanup. The drop always cleans up — close the client, wait or
    /// kill the shim, kill any daemon still blocked in the ensure,
    /// release the lock — so a failed assertion cannot leak a process
    /// into the next test's pid census.
    struct DegradedFixture {
        root: PathBuf,
        ensure_lock: Option<File>,
        shim: Option<Child>,
        stdin: Option<ChildStdin>,
        stdout: BufReader<ChildStdout>,
    }

    impl DegradedFixture {
        /// Holds the ensure lock, spawns the shim over `root` with
        /// `--repo fixture`, and takes its stdio. The lock is held for
        /// the fixture's whole life; the drop releases it.
        fn start(root: &Path) -> Self {
            let ensure_lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(root.join("serve.lock"))
                .expect("the ensure lock file opens");
            ensure_lock.lock().expect("the ensure lock is held");
            let mut shim = Command::new(env!("CARGO_BIN_EXE_todo-mcp"))
                .arg("--root")
                .arg(root)
                .arg("--repo")
                .arg(FIXTURE)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("the shim spawns");
            let stdin = shim.stdin.take().expect("the shim's stdin");
            let stdout = BufReader::new(shim.stdout.take().expect("the shim's stdout"));
            Self {
                root: root.to_path_buf(),
                ensure_lock: Some(ensure_lock),
                shim: Some(shim),
                stdin: Some(stdin),
                stdout,
            }
        }

        /// The live shim handle.
        fn shim(&mut self) -> &mut Child {
            self.shim.as_mut().expect("the shim handle")
        }

        /// The shim's pid.
        fn shim_pid(&self) -> u32 {
            self.shim.as_ref().expect("the shim handle").id()
        }

        /// Writes one line to the shim.
        fn send(&mut self, line: &str) {
            let stdin = self.stdin.as_mut().expect("the shim's stdin");
            stdin.write_all(line.as_bytes()).expect("write the line");
            stdin.write_all(b"\n").expect("terminate the line");
        }

        /// Reads one response line.
        fn receive(&mut self) -> String {
            let mut line = String::new();
            self.stdout
                .read_line(&mut line)
                .expect("the shim's response line");
            assert!(!line.is_empty(), "the shim closed its stdout");
            line
        }

        /// Sends the initialize request and its completion notification.
        fn send_handshake(&mut self) {
            self.send(INITIALIZE);
            self.send(INITIALIZED);
        }

        /// Waits for the daemon the shim spawned (blocked in the held
        /// ensure) and returns its pid.
        fn wait_for_daemon(&self) -> u32 {
            let deadline = Instant::now() + EXIT_BOUND;
            loop {
                if let Some(&pid) = daemon_pids(&self.root).first() {
                    return pid;
                }
                assert!(
                    Instant::now() < deadline,
                    "the spawned daemon appears within the bound"
                );
                thread::sleep(Duration::from_millis(25));
            }
        }

        /// Closes the client, waits out the shim's exit within
        /// [`EXIT_BOUND`], and returns its status and stderr — the
        /// green path's assertions. The drop then releases the lock and
        /// sweeps any daemon still standing.
        fn finish(&mut self) -> (ExitStatus, String) {
            drop(self.stdin.take());
            let deadline = Instant::now() + EXIT_BOUND;
            // The handle stays in the fixture: a timeout assertion must
            // leave the child for the drop to kill, not leak it with the
            // unwinding frame.
            let shim = self.shim.as_mut().expect("the shim handle");
            let status = loop {
                if let Some(status) = shim.try_wait().expect("the shim is waitable") {
                    break status;
                }
                assert!(Instant::now() < deadline, "the shim exits after the EOF");
                thread::sleep(Duration::from_millis(25));
            };
            let mut stderr = String::new();
            shim.stderr
                .take()
                .expect("the shim's stderr")
                .read_to_string(&mut stderr)
                .expect("read the shim's stderr");
            (status, stderr)
        }
    }

    impl Drop for DegradedFixture {
        /// The unwind path's cleanup, also the green path's tail: the
        /// client close, a bounded shim wait then kill, the blocked
        /// daemon's SIGKILL (a drain SIGTERM cannot be answered while
        /// the ensure is blocked), and the lock release. The drop
        /// asserts nothing itself; `daemon_pids` still panics if `ps`
        /// cannot run, the precondition every cleanup path shares.
        fn drop(&mut self) {
            drop(self.stdin.take());
            if let Some(mut shim) = self.shim.take() {
                let deadline = Instant::now() + EXIT_BOUND;
                loop {
                    match shim.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) if Instant::now() < deadline => {
                            thread::sleep(Duration::from_millis(25));
                        }
                        Ok(None) | Err(_) => {
                            let _ = shim.kill();
                            let _ = shim.wait();
                            break;
                        }
                    }
                }
            }
            kill_daemons(&self.root);
            drop(self.ensure_lock.take());
        }
    }

    /// SIGKILLs every daemon serving `root`, bounded: the drop path's
    /// sweep, with no assertion of its own (`daemon_pids` still panics
    /// if `ps` cannot run). The blocked ensure cannot answer SIGTERM
    /// until the lock it waits on is released, so the sweep kills first
    /// and the drop releases the lock after.
    fn kill_daemons(root: &Path) {
        let deadline = Instant::now() + EXIT_BOUND;
        loop {
            let pids = daemon_pids(root);
            if pids.is_empty() {
                return;
            }
            for pid in pids {
                let _ = Command::new("/bin/kill")
                    .arg("-9")
                    .arg(pid.to_string())
                    .status();
            }
            if Instant::now() >= deadline {
                return;
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    /// Waits, bounded, for one process to leave the table.
    fn wait_until_gone(pid: u32, what: &str) {
        let deadline = Instant::now() + EXIT_BOUND;
        loop {
            let output = Command::new("ps")
                .args(["-p", &pid.to_string(), "-o", "stat="])
                .output()
                .expect("ps runs");
            if output.stdout.is_empty() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{what} ({pid}); ps stat: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            thread::sleep(Duration::from_millis(25));
        }
    }

    /// Drives the shim in the protocol suite's shape — every request
    /// line written, stdin closed, exit waited out, lines collected —
    /// stopping the daemon the shim leaves behind (the common
    /// drive's own rule, U66).
    fn drive_lines(root: &Path, requests: &[String]) -> Vec<String> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_todo-mcp"))
            .arg("--root")
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn todo-mcp");
        {
            let mut stdin = child.stdin.take().expect("the child's stdin");
            let mut text = String::new();
            for request in requests {
                text.push_str(request);
                text.push('\n');
            }
            stdin
                .write_all(text.as_bytes())
                .expect("write the requests");
        }
        let output = child.wait_with_output().expect("wait for the shim");
        stop_daemon(root);
        let stdout = String::from_utf8(output.stdout).expect("stdout is utf-8");
        let lines: Vec<String> = stdout.lines().map(str::to_owned).collect();
        let stderr = String::from_utf8(output.stderr).expect("stderr is utf-8");
        assert!(
            output.status.success(),
            "a completed session ends 0; stderr: {stderr}"
        );
        lines
    }

    /// Spawns the daemon binary over `root` — the daemon suite's
    /// shape, stdout piped so it stays assertably empty.
    fn spawn_daemon(root: &Path) -> Child {
        Command::new(env!("CARGO_BIN_EXE_todo-mcp"))
            .arg("--root")
            .arg(root)
            .arg("--daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the daemon spawns")
    }

    /// Waits for the root's socket to answer a connect — the
    /// daemon's readiness (the silent probe shape: nothing sent,
    /// nothing logged).
    fn wait_for_socket(root: &Path) {
        let path = root.join("serve.sock");
        let deadline = Instant::now() + READ_TIMEOUT;
        loop {
            match std::os::unix::net::UnixStream::connect(&path) {
                Ok(_) => return,
                Err(_) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(25));
                }
                Err(error) => panic!("the daemon's socket never answered: {error}"),
            }
        }
    }

    /// One manual shim session over stdio: the shim's stdin and
    /// stdout held open, the handshake driven interactively — the
    /// shape the daemon census needs (the session live while the
    /// process table is read).
    struct Session {
        stdin: Option<ChildStdin>,
        stdout: BufReader<ChildStdout>,
        child: Child,
    }

    impl Session {
        /// Spawns the shim (no subcommand, `--repo` as the default)
        /// and sends the initialize request.
        fn open(root: &Path, repo: Option<&RepoSlug>) -> Session {
            let mut command = Command::new(env!("CARGO_BIN_EXE_todo-mcp"));
            command.arg("--root").arg(root);
            if let Some(slug) = repo {
                command.arg("--repo").arg(slug.as_str());
            }
            let mut child = command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("the shim spawns");
            let stdin = child.stdin.take().expect("the shim's stdin");
            let stdout = BufReader::new(child.stdout.take().expect("the shim's stdout"));
            let mut session = Session {
                stdin: Some(stdin),
                stdout,
                child,
            };
            session.send(INITIALIZE);
            session
        }

        /// Reads the initialize response and completes the handshake.
        fn finish_handshake(&mut self) {
            let response = self.receive();
            assert!(
                response.starts_with(
                    r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25""#
                ),
                "the handshake answered: {response}"
            );
            self.send(INITIALIZED);
        }

        /// Sends one `tools/call` and reads its response line.
        fn call(&mut self, id: u64, name: &str, arguments: &str) -> String {
            self.send(&format!(
                r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}","arguments":{arguments}}}}}"#
            ));
            self.receive()
        }

        /// Writes one line.
        fn send(&mut self, line: &str) {
            let stdin = self.stdin.as_mut().expect("the session's stdin");
            stdin.write_all(line.as_bytes()).expect("write the line");
            stdin.write_all(b"\n").expect("terminate the line");
        }

        /// Reads one response line with a bound — a missing line
        /// fails the assertion instead of hanging the suite.
        fn receive(&mut self) -> String {
            let mut line = String::new();
            match self.stdout.read_line(&mut line) {
                Ok(0) => panic!("the shim closed its stdout before answering"),
                Ok(_) => line,
                Err(error) => panic!("the response never arrived: {error}"),
            }
        }
    }

    impl Drop for Session {
        /// Closes the session's stdin — the shim's natural end — and
        /// waits for its exit: a completed session ends 0, with the
        /// shim's stderr empty on the green path.
        fn drop(&mut self) {
            drop(self.stdin.take());
            let deadline = Instant::now() + READ_TIMEOUT;
            let status = loop {
                if let Some(status) = self.child.try_wait().expect("the shim is waitable") {
                    break status;
                }
                assert!(Instant::now() < deadline, "the shim exits after the close");
                thread::sleep(Duration::from_millis(25));
            };
            assert_eq!(status.code(), Some(0), "a completed session ends 0");
            let mut stderr = String::new();
            if let Some(mut pipe) = self.child.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            assert!(stderr.is_empty(), "the shim's stderr stays empty: {stderr}");
        }
    }
}
