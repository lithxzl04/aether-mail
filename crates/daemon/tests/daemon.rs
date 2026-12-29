use aether_core::Scope;
use aether_ipc::{
    ADD, ADD_CALENDAR, ARCHIVE, Decision, INBOX, Mail, Mailbox, Moved, REMOVE, REMOVE_CALENDAR,
    Reply, Row, SEEN, STARRED, Sent, Sort, State, TRASH, Typed, control, lines,
};
use aether_storage::{Error, Event, Outgoing, RecipientState, Store};
use dbus::{Message, channel::Channel};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::{
        fd::OwnedFd,
        unix::{fs::PermissionsExt, net::UnixStream},
    },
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
        .env("XDG_DATA_HOME", root)
        // Never the bus of this computer.
        .env("DBUS_SYSTEM_BUS_ADDRESS", address(root));
    cmd
}

fn address(root: &Path) -> String {
    format!("unix:path={}/bus", root.display())
}

fn input(root: &Path, action: &str, pass: &str) -> Output {
    run(command(root, action), &[pass])
}

/// Pipes one secret per line, and checks that none is printed.
fn run(mut command: Command, secrets: &[&str]) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = secrets.join("\n") + "\n";
    // A command that refuses its arguments exits without reading.
    let _ = child.stdin.take().unwrap().write_all(lines.as_bytes());
    let output = child.wait_with_output().unwrap();
    for bytes in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(bytes);
        assert!(!secrets.iter().any(|secret| text.contains(secret)));
    }
    output
}

/// Makes a profile, confirms its recovery code and returns it.
fn create(root: &Path) -> String {
    let made = input(root, "init", PASS);
    assert!(made.status.success());
    let code = String::from_utf8(made.stdout).unwrap().trim().to_owned();
    assert!(input(root, "confirm", &code).status.success());
    code
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const LOGIND: &str = "/org/freedesktop/login1";
const SESSION: &str = "org.freedesktop.login1.Session";
const MANAGER: &str = "org.freedesktop.login1.Manager";

fn eventually<T>(what: &str, mut attempt: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(value) = attempt() {
            return value;
        }
        assert!(Instant::now() < until, "{what}");
        sleep(Duration::from_millis(20));
    }
}

/// A private system bus.
fn start_bus(root: &Path) -> Daemon {
    let config = root.join("bus.conf");
    let listen = address(root);
    let rules = r#"<allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/>"#;
    let text = format!(
        "<busconfig><listen>{listen}</listen><policy context=\"default\">{rules}</policy></busconfig>"
    );
    fs::write(&config, text).unwrap();
    let mut cmd = Command::new("dbus-daemon");
    cmd.arg("--nofork").arg("--config-file").arg(config);
    Daemon(cmd.spawn().unwrap())
}

fn join_bus(root: &Path) -> Channel {
    eventually("no bus", || {
        let mut bus = Channel::open_private(&address(root)).ok()?;
        bus.register().ok()?;
        Some(bus)
    })
}

fn signal(from: &Channel, to: Option<&str>, path: &str, interface: &str, name: &str) {
    let mut message = Message::new_signal(path, interface, name).unwrap();
    if name == "PrepareForSleep" {
        message = message.append1(true);
    }
    message.set_destination(to.map(Into::into));
    from.send(message).unwrap();
    from.flush();
}

/// An invented logind.
struct Logind(Channel);

impl Logind {
    fn start(root: &Path) -> Self {
        let bus = join_bus(root);
        let driver = "org.freedesktop.DBus";
        let call = Message::new_method_call(driver, "/org/freedesktop/DBus", driver, "RequestName");
        let call = call.unwrap().append2("org.freedesktop.login1", 4u32);
        let wait = Duration::from_secs(10);
        let reply = bus.send_with_reply_and_block(call, wait).unwrap();
        assert_eq!(reply.read1::<u32>().unwrap(), 1, "the name is taken");
        Self(bus)
    }

    /// Waits until Aether asks to delay sleep. Returns its connection, and a stream that ends
    /// when it lets the computer sleep.
    fn delay(&self) -> (String, UnixStream) {
        let (held, given) = UnixStream::pair().unwrap();
        held.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let wait = Duration::from_millis(1);
        let call = eventually("no request to delay sleep", || {
            let message = self.0.blocking_pop_message(wait).unwrap()?;
            (message.member().as_deref() == Some("Inhibit")).then_some(message)
        });
        let args = call.read4::<&str, &str, &str, &str>().unwrap();
        assert_eq!((args.0, args.3), ("sleep", "delay"));
        let answer = call.method_return().append1(OwnedFd::from(given));
        self.0.send(answer).unwrap();
        self.0.flush();
        (call.sender().unwrap().to_string(), held)
    }

    fn lock(&self, session: &str) {
        let path = format!("{LOGIND}/session/{session}");
        signal(&self.0, None, &path, SESSION, "Lock");
    }
}

/// The daemon, a bus and a logind that announces nothing.
fn serve(root: &Path, args: &[&str]) -> (Daemon, Daemon, Logind) {
    let bus = start_bus(root);
    let logind = Logind::start(root);
    let service = Daemon(command(root, "serve").args(args).spawn().unwrap());
    logind.delay();
    (service, bus, logind)
}

fn refused_without_logind(root: &Path) {
    let output = input(root, "unlock", PASS);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        !output.status.success() && error.contains("logind"),
        "{error}"
    );
}

/// Aether may need a moment to notice that logind is back.
fn unlock_again(root: &Path) {
    eventually("still refused", || {
        input(root, "unlock", PASS).status.success().then_some(())
    });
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
fn mail_is_read_until_the_next_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    create(root);
    let (_service, _bus, _logind) = serve(root, &["--synthetic", "300"]);
    wait_status(root, "locked");
    let path = root.join("aether/mail.sock");
    let mode = path.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let connect = || Mail::open(&path).unwrap();
    let locked = || connect().mailboxes().err().unwrap().to_string() == "locked";
    assert!(locked());
    assert!(input(root, "unlock", PASS).status.success());

    // The second account answers only on its third attempt. A window that asks after every
    // change sees its mail without asking in vain.
    let (mut mail, mut changes) = (connect(), connect());
    let inboxes;
    let order = loop {
        let mailboxes = mail.mailboxes().unwrap().mailboxes;
        let inbox = |b: &&Mailbox| b.role.as_deref() == Some("inbox");
        let ids: Vec<_> = mailboxes.iter().filter(inbox).map(|b| b.id).collect();
        let order = mail.order(&ids, Sort::Newest).unwrap();
        // Both have 300 messages and send them in pages.
        if order.messages.len() == 600 {
            inboxes = ids;
            break order;
        }
        changes.change(order.revision).unwrap();
    };
    let unread: usize = order
        .messages
        .chunks(200)
        .map(|ids| {
            mail.rows(ids)
                .unwrap()
                .iter()
                .filter(|row| !row.has(SEEN))
                .count()
        })
        .sum();
    assert_eq!(order.unread, Some(unread));
    assert_eq!(
        mail.order(&inboxes, Sort::Unread).unwrap().unread,
        Some(unread)
    );
    let rows = mail.rows(&order.messages[..200]).unwrap();
    let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
    assert_eq!(ids, order.messages[..200]);
    assert!(rows.is_sorted_by_key(|row| -row.received));
    let mut newest: Vec<_> = rows[..2].iter().map(|r| (r.account, &*r.subject)).collect();
    newest.sort();
    assert_eq!(newest, [(1, "synthetic alpha"), (2, "synthetic beta")]);
    // The rest of an opened message arrives soon.
    mail.fetch(&rows[0]).unwrap();
    eventually("the text does not arrive", || {
        let text = mail.text(rows[0].id).unwrap().unwrap();
        assert_eq!(text.text, rows[0].subject);
        (text.state == State::Whole).then_some(())
    });

    // One change arrives. The newest message of the second account refuses every change.
    for row in &rows[..2] {
        assert!(!row.has(SEEN) && !row.has(STARRED));
        assert!(mail.flag(row, STARRED, true).unwrap());
    }
    let starred = |mail: &mut Mail| {
        let rows = mail.rows(&order.messages[..2]).unwrap().into_iter();
        rows.filter(|row| row.has(STARRED))
            .map(|row| row.account)
            .collect::<Vec<_>>()
    };
    assert_eq!(starred(&mut mail).len(), 2);
    let refused = |mail: &mut Mail| mail.mailboxes().unwrap().refused;
    let told = eventually("the refusal is not told", || {
        Some(refused(&mut mail)).filter(|refused| refused.count > 0)
    });
    assert_eq!(starred(&mut mail), [1]);

    // A move hides the message at once, and is not sent for some seconds.
    let listed = |mail: &mut Mail, row: &Row| {
        let order = mail.order(&inboxes, Sort::Newest).unwrap();
        order.messages.contains(&row.id)
    };
    assert_eq!(mail.relocate(&rows[7], TRASH).unwrap(), Moved::Stored);
    assert!(!listed(&mut mail, &rows[7]));
    assert!(mail.take_back(&rows[7]).unwrap());
    assert!(listed(&mut mail, &rows[7]));
    assert_eq!(mail.relocate(&rows[8], ARCHIVE).unwrap(), Moved::Stored);
    // It is in the inbox already.
    assert_eq!(mail.relocate(&rows[7], INBOX).unwrap(), Moved::Gone);

    // A lock ends both, also the one that waits.
    let mut revision = order.revision;
    let waiting = std::thread::spawn(move || {
        while let Ok(now) = changes.change(revision) {
            revision = now;
        }
    });
    sleep(Duration::from_millis(100));
    let lock = command(root, "lock").output().unwrap();
    assert!(lock.status.success());
    waiting.join().unwrap();
    assert!(mail.mailboxes().is_err());
    assert!(locked());
    // Both outcomes are kept until the user says otherwise.
    assert!(input(root, "unlock", PASS).status.success());
    let mut mail = connect();
    assert_eq!(starred(&mut mail), [1]);
    assert_eq!(refused(&mut mail), told);
    assert!(listed(&mut mail, &rows[7]) && !listed(&mut mail, &rows[8]));
    mail.dismiss(told).unwrap();
    assert_eq!(refused(&mut mail).count, 0);
    assert!(command(root, "lock").output().unwrap().status.success());
    // Nothing keeps the profile open.
    assert!(Store::unlock(&root.join("aether/profile"), PASS).is_ok());
    assert!(command(root, "stop").output().unwrap().status.success());
    eventually("mail.sock is left behind", || {
        (!path.exists()).then_some(())
    });
}

#[test]
fn lock_disconnect_retry_and_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let socket = root.join("aether/control.sock");
    let profile = root.join("aether/profile");
    create(root);
    assert!(!input(root, "init", PASS).status.success());
    let (mut service, _bus, logind) = serve(root, &["--synthetic"]);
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
    let mut restarted = Daemon(command(root, "serve").arg("--synthetic").spawn().unwrap());
    logind.delay();
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    wait_status(root, "unlocked 1=synced@1");
    assert!(command(root, "stop").output().unwrap().status.success());
    assert!(restarted.0.wait().unwrap().success());
    assert!(!socket.exists());
    assert!(!socket.with_file_name("lock.sock").exists());
    assert!(Store::unlock(&profile, PASS).is_ok());
}

/// Reads the start of a TLS handshake that names the server.
fn expect_hello(mut stream: TcpStream) {
    let mut header = [0; 5];
    stream.read_exact(&mut header).unwrap();
    assert_eq!(header[..2], [0x16, 0x03]);
    let mut hello = vec![0; u16::from_be_bytes([header[3], header[4]]).into()];
    stream.read_exact(&mut hello).unwrap();
    let name = b"localhost";
    assert!(hello.windows(name.len()).any(|part| part == name));
}

/// The output of `aetherd account` on success, or the reason for a failure.
fn account(root: &Path, args: &str, secrets: &[&str]) -> Result<String, String> {
    let mut cmd = command(root, "account");
    cmd.args(args.split_whitespace());
    let output = run(cmd, secrets);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    match output.status.success() {
        true => Ok(text(&output.stdout)),
        false => Err(text(&output.stderr)),
    }
}

/// A connection from the daemon. Fails instead of waiting forever.
fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok((stream, _)) = listener.accept() {
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            return stream;
        }
        assert!(Instant::now() < until, "the daemon did not connect");
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn accounts_are_edited_while_locked_and_used_after_unlock() {
    const PASSWORD: &str = "synthetic mail password";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let profile = root.join("aether/profile");
    create(root);
    let account = |args: &str, secrets: &[&str]| account(root, args, secrets);
    let refused = |args: &str, secrets: &[&str], reason: &str| {
        let error = account(args, secrets).unwrap_err();
        assert!(error.contains(reason), "{args}: {error}");
    };

    let implicit = TcpListener::bind("127.0.0.1:0").unwrap();
    let starttls = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = |listener: &TcpListener| listener.local_addr().unwrap().port();
    let add_a = format!("add a@example.test localhost {} tls", port(&implicit));
    let add_b = format!(
        "add b@example.test localhost {} starttls bee",
        port(&starttls)
    );
    let both = [PASS, PASSWORD];
    assert!(
        account(&add_a, &both)
            .unwrap()
            .starts_with("added account 3")
    );
    assert!(
        account(&add_b, &both)
            .unwrap()
            .starts_with("added account 4")
    );
    refused(&add_a, &both, "already has an account");
    refused(
        &add_a,
        &["wrong fixture credential", PASSWORD],
        "wrong passphrase",
    );
    refused(&add_a, &[PASS], "invalid");
    refused("add c@example.test localhost 25 plain", &both, "usage");
    refused("add nobody localhost 465 tls", &both, "invalid address");
    refused(
        "add c@example.test localhost 99999 tls",
        &both,
        "invalid address",
    );
    refused("password c@example.test", &both, "no account");
    account("password a@example.test", &[PASS, "changed mail password"]).unwrap();
    let expected = format!(
        "3 a@example.test localhost:{} tls a@example.test\n4 b@example.test localhost:{} starttls bee\n",
        port(&implicit),
        port(&starttls)
    );
    assert_eq!(account("list", &[PASS]).unwrap(), expected);

    // Queued in the profile, so that nothing holds it back.
    let mut db = Store::unlock(&profile, PASS).unwrap();
    let passwords = db.accounts().unwrap().into_iter().map(|(_, a)| a.secret);
    let passwords: Vec<_> = passwords.map(|p| p.to_string()).collect();
    assert_eq!(passwords, ["changed mail password", PASSWORD]);
    for (id, sender) in [(3, "a@example.test"), (4, "b@example.test")] {
        let out = Outgoing {
            id: [1; 16],
            sender,
            recipients: &["to@example.test"],
            message: b"Subject: synthetic\r\n\r\n",
        };
        db.queue(id, &out, 0).unwrap();
    }
    drop(db);
    refused("remove a@example.test", &[PASS], "unfinished mail");

    // Without `--sync` nothing is sent, however long it waits.
    let (mut service, _bus, logind) = serve(root, &[]);
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    refused("list", &[PASS], "aetherd lock first");
    sleep(Duration::from_millis(500));
    for listener in [&implicit, &starttls] {
        listener.set_nonblocking(true).unwrap();
        let error = listener.accept().map(drop).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
    }
    assert!(command(root, "stop").output().unwrap().status.success());
    assert!(service.0.wait().unwrap().success());

    let _service = Daemon(command(root, "serve").arg("--sync").spawn().unwrap());
    logind.delay();
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    // TLS from the first byte: a handshake record that names the server.
    expect_hello(accept(&implicit));
    // Without STARTTLS on offer, the client leaves before it logs in.
    let mut stream = accept(&starttls);
    stream.write_all(b"220 synthetic\r\n").unwrap();
    let mut hello = [0; 512];
    let n = stream.read(&mut hello).unwrap();
    assert_eq!(hello[..n], *b"EHLO [127.0.0.1]\r\n");
    stream.write_all(b"250 AUTH PLAIN\r\n").unwrap();
    let mut rest = String::new();
    stream.read_to_string(&mut rest).unwrap();
    assert!(!rest.contains("AUTH"), "{rest}");
    // Lock waits for the storage thread, which has both outcomes by then.
    sleep(Duration::from_millis(300));
    assert!(command(root, "lock").output().unwrap().status.success());

    let db = Store::unlock(&profile, PASS).unwrap();
    for id in [3, 4] {
        let recipient = db.outbox(id).unwrap().remove(0).recipients.remove(0);
        assert_eq!(recipient.state, RecipientState::Deferred);
        assert_eq!((recipient.attempts, recipient.code), (1, None));
    }
}

#[test]
fn stored_accounts_sync_only_when_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    create(root);
    let [imap, jmap, token] = [(); 3].map(|()| TcpListener::bind("127.0.0.1:0").unwrap());
    let port = |listener: &TcpListener| listener.local_addr().unwrap().port();
    let secrets = [PASS, "synthetic mail password"];
    let imap_at = format!("imap localhost {}", port(&imap));
    for (args, reason) in [
        (format!("a@example.test {imap_at}"), "usage"),
        (
            format!("a@example.test {imap_at} smtp localhost 465"),
            "usage",
        ),
        (
            format!("a@example.test {imap_at} smtp localhost 465 tls x y z"),
            "usage",
        ),
        ("a@example.test jmap localhost 443".into(), "usage"),
        ("a@example.test jmap localhost 443 tls".into(), "usage"),
        // A token has no user name.
        ("a@example.test jmap localhost 443 token me".into(), "usage"),
        (
            "a@example.test jmap localhost 0 token".into(),
            "invalid address",
        ),
        (
            "a@example.test imap localhost x smtp localhost 465 tls".into(),
            "invalid address",
        ),
    ] {
        let error = account(root, &format!("add {args}"), &secrets).unwrap_err();
        assert!(error.contains(reason), "{args}: {error}");
    }
    for (n, args) in (3..).zip([
        format!("a@example.test {imap_at} smtp localhost 587 starttls bee"),
        format!("b@example.test {imap_at} smtp localhost 465 tls bee sea"),
        format!("c@example.test jmap localhost {} password", port(&jmap)),
        format!("d@example.test jmap localhost {} token", port(&token)),
    ]) {
        let added = account(root, &format!("add {args}"), &secrets).unwrap();
        assert!(added.starts_with(&format!("added account {n}")), "{added}");
        assert!(added.contains("serve --sync"), "{added}");
    }
    let [i, j, t] = [&imap, &jmap, &token].map(port);
    let expected = format!(
        "3 a@example.test imap localhost:{i} bee smtp localhost:587 starttls a@example.test\n\
        4 b@example.test imap localhost:{i} bee smtp localhost:465 tls sea\n\
        5 c@example.test jmap localhost:{j} password c@example.test\n\
        6 d@example.test jmap localhost:{t} token\n"
    );
    assert_eq!(account(root, "list", &[PASS]).unwrap(), expected);

    let (mut service, _bus, logind) = serve(root, &[]);
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    sleep(Duration::from_millis(500));
    let status = command(root, "status").output().unwrap().stdout;
    assert_eq!(status, b"unlocked\n");
    for listener in [&imap, &jmap, &token] {
        listener.set_nonblocking(true).unwrap();
        let error = listener.accept().map(drop).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
    }
    assert!(command(root, "stop").output().unwrap().status.success());
    assert!(service.0.wait().unwrap().success());

    assert!(
        !command(root, "serve")
            .arg("--other")
            .output()
            .unwrap()
            .status
            .success()
    );
    let _service = Daemon(command(root, "serve").arg("--sync").spawn().unwrap());
    logind.delay();
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    for listener in [&imap, &imap, &jmap, &token] {
        expect_hello(accept(listener));
    }
    let status = command(root, "status").output().unwrap().stdout;
    let status = String::from_utf8(status).unwrap();
    for account in 3..=6 {
        assert!(status.contains(&format!(" {account}=")), "{status}");
    }
    assert!(command(root, "lock").output().unwrap().status.success());
}

#[test]
fn the_window_adds_and_removes_accounts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    create(root);
    let (_service, _bus, _logind) = serve(root, &["--sync"]);
    wait_status(root, "locked");
    let socket = root.join("aether/control.sock");
    let send = |command, values: &[&str]| {
        let reply = control(&socket, command, lines(values).unwrap());
        reply.map_err(|error| error.to_string())
    };
    let imap = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = imap.local_addr().unwrap().port().to_string();
    let add = |pass, host| {
        let servers = ["imap", host, &port, "smtp", "localhost", "465", "tls"];
        let account = [
            &[pass, "synthetic mail password", "a@example.test"],
            &servers[..],
        ];
        send(ADD, &account.concat())
    };
    let refused = |reply: Result<String, String>, reason: &str| {
        let error = reply.unwrap_err();
        assert!(error.contains(reason), "{error}");
    };
    refused(add(PASS, "localhost"), "locked");
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());

    // A mistake in the form does not end the connection of the window.
    let path = root.join("aether/mail.sock");
    let mut mail = Mail::open(&path).unwrap();
    assert!(mail.mailboxes().unwrap().accounts.is_empty());
    refused(add("wrong", "localhost"), "not your Aether passphrase");
    refused(add(PASS, "local host"), "invalid address");
    assert!(mail.mailboxes().unwrap().accounts.is_empty());

    assert_eq!(add(PASS, "localhost").unwrap(), "unlocked");
    assert!(mail.mailboxes().is_err());
    // The new account is used at once.
    expect_hello(accept(&imap));
    wait_status(root, "unlocked 3=");
    let accounts = || Mail::open(&path).unwrap().mailboxes().unwrap().accounts;
    let account = &accounts()[0];
    assert_eq!((account.id, &*account.address), (3, "a@example.test"));
    refused(add(PASS, "localhost"), "already has an account");
    assert_eq!(accounts().len(), 1);

    // It writes with the new account.
    let mut mail = Mail::open(&path).unwrap();
    assert!(mail.sender(3, Some("Ann"), Some(false)).unwrap());
    let account = &accounts()[0];
    assert_eq!((&*account.name, account.copies), ("Ann", Some(false)));
    let mut typed = Typed {
        account: 3,
        to: "b@example.test".into(),
        body: "text\n".into(),
        ..Typed::default()
    };
    let kept = mail.save(None, &typed).unwrap();
    typed.subject = "Hi".into();
    let kept = mail.save(Some(kept), &typed).unwrap();
    let file = mail.attach(kept.draft, "a", "text/plain", 3).unwrap();
    let file = file.unwrap();
    assert_eq!(mail.send(kept).unwrap(), Sent::File);
    assert_eq!(mail.fill(file, 0, b"\0\xff").unwrap(), Some(2));
    assert_eq!(mail.fill(file, 2, b"\n").unwrap(), Some(3));
    let saved = mail.draft(kept.draft).unwrap().unwrap();
    assert_eq!((saved.kept, &saved.typed), (kept, &typed));
    assert!(saved.files[0].whole && saved.files[0].size == 3);
    assert_eq!(mail.drafts().unwrap()[0].draft, kept.draft);
    assert_eq!(mail.send(kept).unwrap(), Sent::Queued);
    assert_eq!(mail.send(kept).unwrap(), Sent::Changed);
    assert!(mail.drafts().unwrap().is_empty());
    let departing = mail.outbox().unwrap().remove(0);
    assert_eq!(departing.heading.subject, "Hi");
    assert!(departing.untouched && !departing.uncopied);
    let recipient = &departing.recipients[0];
    assert_eq!(
        (&*recipient.address, &*recipient.state),
        ("b@example.test", "queued")
    );
    refused(send(REMOVE, &[PASS, "a@example.test"]), "unfinished mail");
    let mut mail = Mail::open(&path).unwrap();
    assert!(mail.recall(kept.draft).unwrap());
    assert!(!mail.decide(kept.draft, Decision::GiveUp).unwrap());
    assert!(mail.outbox().unwrap().is_empty());
    assert!(mail.detach(file).unwrap());
    assert!(mail.discard(kept.draft, true).unwrap());
    assert_eq!(mail.reply(1, Reply::All).unwrap(), None);
    assert_eq!(mail.draft(99).unwrap(), None);

    refused(
        send(REMOVE, &["wrong", "a@example.test"]),
        "not your Aether passphrase",
    );
    refused(send(REMOVE, &[PASS, "b@example.test"]), "no account");
    assert_eq!(accounts().len(), 1);
    assert_eq!(send(REMOVE, &[PASS, "a@example.test"]).unwrap(), "unlocked");
    assert!(accounts().is_empty());
    let status = command(root, "status").output().unwrap().stdout;
    assert_eq!(status, b"unlocked\n");
}

#[test]
fn calendars_are_added_read_and_removed_and_their_link_is_never_shown() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    create(root);
    // It leads home, so nobody is ever asked.
    let link = "https://localhost/synthetic-secret-link.ics";
    let calendar = |args: &[&str], secrets: &[&str]| {
        let mut command = command(root, "calendar");
        command.args(args);
        // This also checks that no secret is printed.
        let output = run(command, secrets);
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        match output.status.success() {
            true => Ok(text(&output.stdout)),
            false => Err(text(&output.stderr)),
        }
    };
    let added = calendar(&["add", "Work"], &[PASS, link]).unwrap();
    assert!(added.starts_with("added calendar 1"), "{added}");
    for (args, secrets, expected) in [
        (
            &["add", "work"][..],
            &[PASS, link][..],
            "already is a calendar",
        ),
        (
            &["add", "Home"],
            &[PASS, "http://localhost/other-secret-link"],
            "begin with https://",
        ),
        (&["add", "Home"], &[PASS], "invalid"),
        (&["add", "Home", link], &[PASS], "usage"),
        (
            &["add", "Home"],
            &["not the right one", link],
            "wrong passphrase",
        ),
        (&["remove", "Home"], &[PASS], "no calendar with this name"),
    ] {
        let error = calendar(args, secrets).unwrap_err();
        assert!(error.contains(expected), "{args:?}: {error}");
    }
    assert_eq!(calendar(&["list"], &[PASS]).unwrap(), "1 Work\n");

    // As if it had been downloaded.
    let raw = "BEGIN:VEVENT\r\nUID:1\r\nSUMMARY:Invented\r\nDESCRIPTION:Bring cake\r\n\
        DTSTART:20270101T090000Z\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY\r\nEND:VEVENT\r\n";
    let event = Event {
        uid: "1".into(),
        mark: 1,
        ends: None,
        raw: raw.into(),
    };
    let mut store = Store::unlock(&root.join("aether/profile"), PASS).unwrap();
    let none = Default::default();
    store.replace_events(1, b"", &[event], &none, 5).unwrap();
    drop(store);

    let (_bus, _daemon, _logind) = serve(root, &["--sync"]);
    unlock_again(root);
    wait_status(root, "unlocked calendar-1=private-address");
    let socket = root.join("aether/mail.sock");
    let mut mail = Mail::open(&socket).unwrap();
    let (new_year, week) = (1_798_761_600, 7 * 86_400);
    let days = mail.days(new_year, new_year + 2 * week).unwrap();
    let one = &days.calendars[0];
    let shown = (&*one.name, &*one.state, one.checked);
    assert_eq!(shown, ("Work", "private-address", Some(5)));
    let starts: Vec<_> = days.dates.iter().map(|date| date.start).collect();
    assert_eq!(starts, [new_year + 9 * 3600, new_year + week + 9 * 3600]);
    let (date, text) = mail.event(&days.dates[1]).unwrap().unwrap();
    assert_eq!((&date, &*text), (&days.dates[1], "Bring cake"));
    assert_eq!((date.end - date.start, &*date.title), (3600, "Invented"));
    assert!(mail.days(0, 400 * 86_400).is_err());

    // The window does the same without a terminal.
    let control_path = root.join("aether/control.sock");
    let change = |code, values: &[&str]| {
        let changed = control(&control_path, code, lines(values).unwrap());
        changed.map_err(|error| error.to_string())
    };
    let other = "webcal://localhost/another-secret-link";
    assert_eq!(
        change(ADD_CALENDAR, &[PASS, other, "Home"]),
        Ok("unlocked".into())
    );
    let error = change(ADD_CALENDAR, &[PASS, "ftp://localhost/secret", "Third"]).unwrap_err();
    assert!(
        error.contains("https://") && !error.contains("secret"),
        "{error}"
    );
    let error = change(REMOVE_CALENDAR, &["wrong", "Work"]).unwrap_err();
    assert_eq!(error, "that is not your Aether passphrase");
    assert_eq!(
        change(REMOVE_CALENDAR, &[PASS, "Work"]),
        Ok("unlocked".into())
    );
    let mut mail = Mail::open(&socket).unwrap();
    let days = mail.days(new_year, new_year + week).unwrap();
    let names: Vec<_> = days.calendars.iter().map(|one| &*one.name).collect();
    assert_eq!((names, days.dates.len()), (vec!["Home"], 0));
    let locked = command(root, "lock").output().unwrap();
    assert!(locked.status.success());
    assert!(mail.days(0, 0).is_err());
}

#[test]
fn only_a_profile_with_a_confirmed_code_is_used_and_the_code_recovers_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let (new, profile) = (root.join("aether/profile.new"), root.join("aether/profile"));
    let secrets = [PASS, "synthetic mail password"];
    let add = "add a@example.test localhost 465 tls";
    let files = |dir: &Path| -> Vec<_> {
        let entries = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path());
        let mut files: Vec<_> = entries
            .map(|path| (fs::read(&path).unwrap(), path))
            .collect();
        files.sort();
        files
    };
    let refused = |action: &str, secrets: &[&str], reason: &str| {
        let output = run(command(root, action), secrets);
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            !output.status.success() && error.contains(reason),
            "{action}: {error}"
        );
    };
    let init = || {
        let made = input(root, "init", PASS);
        assert!(made.status.success());
        let code = String::from_utf8(made.stdout).unwrap();
        let code = code.strip_suffix('\n').unwrap().to_owned();
        let groups: Vec<_> = code.split('-').map(str::len).collect();
        assert_eq!(groups, [4; 16]);
        assert!(!String::from_utf8(made.stderr).unwrap().contains(&code));
        code
    };
    refused("confirm", &["0"], "no profile to confirm");

    // What an init that was interrupted can leave behind.
    fs::create_dir_all(&new).unwrap();
    for dir in [&new, new.parent().unwrap()] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(new.join("profile.db"), "half").unwrap();
    let lost = init();
    let code = init();
    assert_ne!(lost, code);

    let (mut service, _bus, _logind) = serve(root, &[]);
    wait_status(root, "locked");
    let before = files(&new);
    let plain = code.replace('-', "");
    for (data, _) in &before {
        for shown in [&code, &plain] {
            assert!(
                !data
                    .windows(shown.len())
                    .any(|part| part == shown.as_bytes())
            );
        }
    }
    refused("unlock", &[PASS], "profile not found");
    refused("recover", &[&code, "new"], "profile not found");
    let error = account(root, add, &secrets).unwrap_err();
    assert!(error.contains("profile not found"), "{error}");
    let wrong = if plain.ends_with('0') { "1" } else { "0" };
    let wrong = format!("{}{wrong}", &plain[..63]);
    for wrong in [&lost, &wrong, &plain[1..]] {
        refused("confirm", &[wrong], "wrong recovery code");
    }
    assert!(!profile.exists());
    assert!(files(&new) == before);

    let spoken = code.replace('-', " ").to_uppercase();
    assert!(input(root, "confirm", &spoken).status.success());
    assert!(!new.exists());
    let before = files(&profile);
    refused("init", &[PASS], "already is a profile");
    refused("confirm", &[&code], "no profile to confirm");
    // Not even if both are there.
    fs::create_dir(&new).unwrap();
    fs::set_permissions(&new, fs::Permissions::from_mode(0o700)).unwrap();
    for (data, path) in &before {
        let copy = new.join(path.file_name().unwrap());
        fs::write(&copy, data).unwrap();
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o600)).unwrap();
    }
    refused("confirm", &[&code], "already is a profile");
    assert!(files(&profile) == before);

    account(root, add, &secrets).unwrap();
    assert!(input(root, "unlock", PASS).status.success());
    refused("recover", &[&code, "new passphrase"], "in use");
    assert!(command(root, "lock").output().unwrap().status.success());
    fs::remove_file(profile.join("key.db")).unwrap();
    refused("unlock", &[PASS], "aetherd recover");
    refused(
        "recover",
        &[&wrong, "new passphrase"],
        "wrong recovery code",
    );
    assert!(!profile.join("key.db").exists());
    assert!(
        run(command(root, "recover"), &[&spoken, "new passphrase"])
            .status
            .success()
    );
    refused("unlock", &[PASS], "wrong passphrase");
    assert!(input(root, "unlock", "new passphrase").status.success());
    assert!(command(root, "stop").output().unwrap().status.success());
    assert!(service.0.wait().unwrap().success());
    let list = account(root, "list", &["new passphrase"]).unwrap();
    assert!(list.contains("a@example.test"), "{list}");
}

#[test]
fn stalled_control_clients_cannot_delay_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    create(root);
    let _running = serve(root, &[]);
    wait_status(root, "locked");
    assert!(input(root, "unlock", PASS).status.success());
    let runtime = root.join("aether");
    let mode = runtime.join("lock.sock").metadata().unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    // Serial two-second deadlines would hold the control path for 32 seconds.
    let _stalled: Vec<_> = (0..16)
        .map(|_| UnixStream::connect(runtime.join("control.sock")).unwrap())
        .collect();
    let start = Instant::now();
    assert!(command(root, "lock").output().unwrap().status.success());
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(Store::unlock(&root.join("aether/profile"), PASS).is_ok());
}

#[test]
fn screen_locks_and_sleep_lock_the_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let profile = root.join("aether/profile");
    create(root);
    let bus = start_bus(root);
    let logind = Logind::start(root);
    let service = Daemon(command(root, "serve").spawn().unwrap());
    // No requests before the first answer, so an unlock right after the start is not refused.
    sleep(Duration::from_millis(300));
    assert!(!root.join("aether/control.sock").exists());
    let (aether, mut delay) = logind.delay();
    wait_status(root, "locked");
    for session in ["_31", "c2"] {
        assert!(input(root, "unlock", PASS).status.success());
        logind.lock(session);
        wait_status(root, "locked");
    }

    assert!(input(root, "unlock", PASS).status.success());
    let forger = join_bus(root);
    for to in [None, Some(&*aether)] {
        let driver = "org.freedesktop.DBus";
        signal(
            &forger,
            to,
            &format!("{LOGIND}/session/_31"),
            SESSION,
            "Lock",
        );
        signal(&forger, to, LOGIND, MANAGER, "PrepareForSleep");
        signal(
            &forger,
            to,
            "/org/freedesktop/DBus",
            driver,
            "NameOwnerChanged",
        );
    }
    sleep(Duration::from_millis(300));
    wait_status(root, "unlocked");

    // Sleep waits until the store is closed, and nothing is unlocked before the wake-up.
    signal(&logind.0, None, LOGIND, MANAGER, "PrepareForSleep");
    assert_eq!(delay.read(&mut [0]).unwrap(), 0);
    assert!(Store::unlock(&profile, PASS).is_ok());
    refused_without_logind(root);
    let awake = Message::new_signal(LOGIND, MANAGER, "PrepareForSleep");
    logind.0.send(awake.unwrap().append1(false)).unwrap();
    let (_, mut delay) = logind.delay();
    unlock_again(root);
    delay.set_nonblocking(true).unwrap();
    let held = delay.read(&mut [0]).unwrap_err();
    assert_eq!(held.kind(), std::io::ErrorKind::WouldBlock);
    logind.lock("_31");
    wait_status(root, "locked");

    // During an unlock.
    std::thread::scope(|scope| {
        let unlock = scope.spawn(|| input(root, "unlock", PASS));
        sleep(Duration::from_millis(100));
        logind.lock("_31");
        let error = unlock.join().unwrap().stderr;
        let error = String::from_utf8(error).unwrap();
        assert!(error.contains("locked during unlock"), "{error}");
    });
    wait_status(root, "locked");
    drop((service, bus));
}

#[test]
fn nothing_is_unlocked_without_logind() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    create(root);
    let _service = Daemon(command(root, "serve").spawn().unwrap());
    wait_status(root, "locked");
    refused_without_logind(root);
    let bus = start_bus(root);
    let logind = Logind::start(root);
    logind.delay();
    unlock_again(root);

    drop(logind);
    wait_status(root, "locked");
    refused_without_logind(root);
    let logind = Logind::start(root);
    logind.delay();
    unlock_again(root);

    drop(bus);
    wait_status(root, "locked");
    refused_without_logind(root);
    let _bus = start_bus(root);
    let logind = Logind::start(root);
    logind.delay();
    unlock_again(root);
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
    assert!(!root.path().join("aether").exists());
}
