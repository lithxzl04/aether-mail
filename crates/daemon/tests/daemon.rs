use aether_core::Scope;
use aether_storage::{Error, Store};
use std::{
    fs,
    io::Write,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    process::{Child, Command, Output, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

const PASS: &str = "synthetic test passphrase";

fn command(root: &Path, action: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_aetherd"));
    cmd.arg(action)
        .env("XDG_RUNTIME_DIR", root)
        .env("XDG_DATA_HOME", root);
    cmd
}

fn input(root: &Path, action: &str, pass: &str) -> Output {
    let mut child = command(root, action)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{pass}").unwrap();
    let output = child.wait_with_output().unwrap();
    for bytes in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains(pass));
    }
    output
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_status(root: &Path, expected: &str) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let output = command(root, "status").output().unwrap();
        let status = String::from_utf8_lossy(&output.stdout);
        if output.status.success() && status.trim().starts_with(expected) {
            return;
        }
        assert!(Instant::now() < until, "expected {expected}, got {status}");
        sleep(Duration::from_millis(30));
    }
}

#[test]
fn lock_disconnect_retry_and_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let socket = root.join("aether-synthetic/control.sock");
    let profile = root.join("aether-synthetic-v1");
    assert!(input(root, "init", PASS).status.success());
    assert!(!input(root, "init", PASS).status.success());
    let mut service = Daemon(command(root, "serve").spawn().unwrap());
    wait_status(root, "locked");
    // ADR-0006: not dumpable, so no core file and no same-UID access to its memory.
    // Never print the result: on failure it holds the inherited environment.
    let environ = fs::read(format!("/proc/{}/environ", service.0.id()));
    assert!(
        matches!(&environ, Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied),
        "daemon is dumpable"
    );
    let limits = fs::read_to_string(format!("/proc/{}/limits", service.0.id())).unwrap();
    let core = limits.lines().find(|l| l.starts_with("Max core file size"));
    let core: Vec<_> = core.unwrap().split_whitespace().skip(4).take(2).collect();
    assert_eq!(core, ["0", "0"]);
    assert_eq!(
        socket.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!command(root, "serve").output().unwrap().status.success());
    for frame in [
        &[2, 4, 0, 0][..],
        &[1, 2, 16, 1],
        &[1, 2, 0, 5, 42],
        &[1, 99, 0, 0],
    ] {
        UnixStream::connect(&socket)
            .unwrap()
            .write_all(frame)
            .unwrap();
    }
    let wrong = input(root, "unlock", "wrong fixture credential");
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("wrong passphrase"));
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    wait_status(root, "unlocked 1=synced@1 2=backoff-");
    assert!(matches!(Store::unlock(&profile, PASS), Err(Error::Busy)));

    // No control clients stay connected while the second account retries.
    sleep(Duration::from_millis(3200));
    wait_status(root, "unlocked 1=synced@1 2=synced@1");
    assert!(command(root, "lock").output().unwrap().status.success());
    wait_status(root, "locked");
    let db = Store::unlock(&profile, PASS).unwrap();
    let busy = input(root, "unlock", PASS);
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("profile in use"));
    wait_status(root, "locked");
    for (account, present, absent) in [(1, "alpha", "beta"), (2, "beta", "alpha")] {
        let scope = Scope { account, id: 1 };
        assert_eq!(db.search(scope, present).unwrap(), ["1"]);
        assert!(db.search(scope, absent).unwrap().is_empty());
    }
    drop(db);

    assert!(input(root, "unlock", PASS).status.success());
    service.0.kill().unwrap();
    service.0.wait().unwrap();
    let mut restarted = Daemon(command(root, "serve").spawn().unwrap());
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    wait_status(root, "unlocked 1=synced@1");
    assert!(command(root, "stop").output().unwrap().status.success());
    assert!(restarted.0.wait().unwrap().success());
    assert!(!socket.exists());
    assert!(!socket.with_file_name("lock.sock").exists());
    assert!(Store::unlock(&profile, PASS).is_ok());
}

#[test]
fn stalled_control_clients_cannot_delay_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(input(root, "init", PASS).status.success());
    let _service = Daemon(command(root, "serve").spawn().unwrap());
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    let runtime = root.join("aether-synthetic");
    let mode = runtime.join("lock.sock").metadata().unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    // Serial two-second deadlines would hold the control path for 32 seconds.
    let _stalled: Vec<_> = (0..16)
        .map(|_| UnixStream::connect(runtime.join("control.sock")).unwrap())
        .collect();
    let start = Instant::now();
    assert!(command(root, "lock").output().unwrap().status.success());
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(Store::unlock(&root.join("aether-synthetic-v1"), PASS).is_ok());
}

#[test]
fn unsafe_runtime_directory_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        !command(root.path(), "status")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!root.path().join("aether-synthetic").exists());
}
