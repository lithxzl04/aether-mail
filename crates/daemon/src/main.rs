//! Daemon and control client for Aether's profile. It connects to an SMTP server when an account
//! has queued mail, and to IMAP and JMAP servers only with `--sync`.
#![forbid(unsafe_code)]
mod accounts;
mod desktop;
mod mailbox;
mod outbox;
mod reading;
mod session;
mod smtp;
mod tls;

use aether_storage::{Account, Error, Store};
use reading::Desk;
use rustix::{
    io::Errno,
    net::sockopt::socket_peercred,
    process::{DumpableBehavior, Resource, Rlimit, geteuid, set_dumpable_behavior, setrlimit},
};
use session::{Closed, Draining, Session, Tasks};
use std::{
    env,
    fs::{self, File},
    io::{self, IsTerminal, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const MAX_PASS: usize = 4096;
const VERSION: u8 = 1;
const STATUS: u8 = 1;
const UNLOCK: u8 = 2;
const LOCK: u8 = 3;
const STOP: u8 = 4;
const LOCK_SOCKET: &str = "lock.sock";
const MAIL_SOCKET: &str = "mail.sock";
/// The folder of a profile whose recovery code was not confirmed yet, beside the real one. Only
/// `init` and `confirm` use it, so nothing gets into a profile that nobody could recover.
const UNCONFIRMED: &str = "profile.new";

fn invalid() -> io::Error {
    io::Error::other("invalid control request")
}

fn profile() -> io::Result<PathBuf> {
    let base = env::var_os("XDG_DATA_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("missing data directory"))?;
    Ok(base.join("aether/profile"))
}

fn private(dir: &Path) -> io::Result<()> {
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != geteuid().as_raw() || meta.mode() & 0o077 != 0 {
        return Err(io::Error::other("unsafe runtime directory"));
    }
    Ok(())
}

fn endpoint() -> io::Result<PathBuf> {
    let root = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("missing XDG_RUNTIME_DIR"))?;
    private(&root)?;
    let dir = root.join("aether");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)?;
    private(&dir)?;
    Ok(dir.join("control.sock"))
}

fn check_peer(socket: &UnixStream) -> io::Result<()> {
    if socket_peercred(socket)?.uid != geteuid() {
        return Err(io::Error::other("unexpected peer"));
    }
    socket.set_write_timeout(Some(Duration::from_secs(2)))
}

fn read_until(socket: &mut UnixStream, mut buf: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !buf.is_empty() {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(invalid)?;
        socket.set_read_timeout(Some(left))?;
        let n = socket.read(buf)?;
        if n == 0 {
            return Err(invalid());
        }
        buf = &mut buf[n..];
    }
    Ok(())
}

fn request(socket: &mut UnixStream) -> io::Result<(u8, Zeroizing<String>)> {
    check_peer(socket)?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut header = [0; 4];
    read_until(socket, &mut header, deadline)?;
    let [version, cmd, hi, lo] = header;
    let len = u16::from_be_bytes([hi, lo]) as usize;
    if version != VERSION
        || !matches!(cmd, STATUS | UNLOCK | LOCK | STOP)
        || len > MAX_PASS
        || (cmd == UNLOCK) != (len > 0)
    {
        return Err(invalid());
    }
    let mut bytes = Zeroizing::new(vec![0u8; len]);
    read_until(socket, &mut bytes, deadline)?;
    let pass = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    Ok((cmd, Zeroizing::new(pass.to_owned())))
}

/// Per-connection or resource-pressure failures. Others mean the listener is unusable.
fn transient(error: &io::Error) -> bool {
    matches!(
        Errno::from_io_error(error),
        Some(
            Errno::CONNABORTED
                | Errno::INTR
                | Errno::AGAIN
                | Errno::MFILE
                | Errno::NFILE
                | Errno::NOBUFS
                | Errno::NOMEM
                | Errno::PROTO
        )
    )
}

/// Fixed replies only: storage errors carry no secrets, paths or payloads.
fn unlock_error(error: &Error) -> &'static str {
    match error {
        Error::Unreadable => "error wrong passphrase or damaged profile",
        Error::Busy => "error profile in use by another process",
        Error::UnsafeProfile => "error unsafe profile permissions",
        Error::NoCipher => "error sqlcipher unavailable",
        Error::UnsupportedSchema => "error unsupported profile version",
        Error::InvalidInput => "error invalid passphrase",
        Error::NoKey => "error key.db is missing, set a new passphrase with aetherd recover",
        Error::Io(io::ErrorKind::NotFound) => "error profile not found, run init and confirm",
        _ => "error unlock failed",
    }
}

/// Like `unlock_error`, for the commands that read a recovery code.
fn code_error(error: Error) -> io::Error {
    io::Error::other(match error {
        Error::Unreadable | Error::InvalidInput => "wrong recovery code or damaged profile",
        Error::Busy => "profile in use, run aetherd lock first",
        Error::Io(io::ErrorKind::DirectoryNotEmpty) => "there already is a profile",
        error => unlock_error(&error).trim_start_matches("error "),
    })
}

enum State {
    Locked,
    Unlocked(Session),
    /// The store may still be open.
    Closing,
    Draining(Draining),
}

/// Orders lock and unlock. `transition` may be held for a KDF or a lock deadline,
/// `state` only for a moment, so status never waits for either.
struct Vault {
    epoch: AtomicU64,
    /// Whether a screen lock or sleep would be noticed. Nothing is unlocked otherwise.
    listening: AtomicBool,
    transition: Mutex<()>,
    state: Mutex<State>,
}

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Vault {
    fn new() -> Self {
        Self {
            epoch: AtomicU64::new(0),
            listening: AtomicBool::new(false),
            transition: Mutex::new(()),
            state: Mutex::new(State::Locked),
        }
    }

    fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    /// The epoch for an unlock, if one is allowed. It is read first, so that an unlock which
    /// still sees `listening` is cancelled by the lock that follows when that ends.
    fn admit(&self) -> Option<u64> {
        let epoch = self.epoch();
        self.listening.load(Ordering::SeqCst).then_some(epoch)
    }

    /// Locks if screen locks and sleep are no longer noticed.
    fn listen(&self, listening: bool) {
        self.listening.store(listening, Ordering::SeqCst);
        if !listening {
            self.lock();
        }
    }

    fn status(&self) -> String {
        let handle = match &*hold(&self.state) {
            State::Unlocked(session) => session.status(),
            State::Draining(old) if !old.is_finished() => return "stuck".into(),
            State::Closing => return "locking".into(),
            _ => return "locked".into(),
        };
        handle.get()
    }

    /// Where mail can be read, while it is unlocked.
    fn desk(&self) -> Option<Arc<Desk>> {
        match &*hold(&self.state) {
            State::Unlocked(session) => session.desk(),
            _ => None,
        }
    }

    /// `epoch` comes from [`Vault::admit`] when the request arrives. Any later lock wins.
    fn unlock(
        &self,
        epoch: u64,
        path: PathBuf,
        pass: Zeroizing<String>,
        connect: impl FnOnce(Vec<(u64, Account)>, &mut Tasks) -> aether_storage::Result<()>,
    ) -> &'static str {
        let _transition = hold(&self.transition);
        match &*hold(&self.state) {
            State::Unlocked(_) => return "error already unlocked",
            State::Draining(old) if !old.is_finished() => {
                return "error previous session still closing";
            }
            _ => {}
        }
        let session = match Session::unlock(path, pass, connect) {
            Ok(session) => session,
            Err(error) => return unlock_error(&error),
        };
        // A lock that arrives after this check waits for `transition`, then closes it.
        if self.epoch() != epoch {
            self.close(session);
            return "error locked during unlock";
        }
        *hold(&self.state) = State::Unlocked(session);
        "unlocked"
    }

    fn lock(&self) -> &'static str {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        let _transition = hold(&self.transition);
        let previous = std::mem::replace(&mut *hold(&self.state), State::Closing);
        match previous {
            State::Unlocked(session) => self.close(session),
            State::Draining(old) if !old.is_finished() => {
                *hold(&self.state) = State::Draining(old);
                "error stuck"
            }
            _ => {
                *hold(&self.state) = State::Locked;
                "locked"
            }
        }
    }

    /// Requires `transition`.
    fn close(&self, session: Session) -> &'static str {
        *hold(&self.state) = State::Closing;
        let (state, reply) = match session.lock() {
            Ok(Closed::Locked) => (State::Locked, "locked"),
            Ok(Closed::Stuck(old)) => (State::Draining(old), "error stuck"),
            Err(_) => (State::Locked, "error worker failed"),
        };
        *hold(&self.state) = state;
        reply
    }
}

/// Callers must hold the directory lock, which makes any existing socket stale.
fn bind(path: &Path) -> io::Result<UnixListener> {
    if let Ok(meta) = path.symlink_metadata() {
        if !meta.file_type().is_socket() {
            return Err(io::Error::other("unexpected socket path"));
        }
        fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn accept(listener: &UnixListener) -> io::Result<UnixStream> {
    loop {
        match listener.accept() {
            Ok((stream, _)) => return Ok(stream),
            // Avoid spinning while descriptors or memory are exhausted.
            Err(error) if transient(&error) => thread::sleep(Duration::from_millis(100)),
            Err(error) => return Err(error),
        }
    }
}

/// Connecting is the request. Never read here, so that no client can delay a lock.
fn serve_lock(listener: &UnixListener, vault: &Vault) {
    while let Ok(mut stream) = accept(listener) {
        if check_peer(&stream).is_ok() {
            let _ = writeln!(stream, "{}", vault.lock());
        }
    }
    // Without a lock path the daemon must not stay unlocked.
    vault.lock();
    std::process::exit(1);
}

/// Never waits for a client, so that none can keep others from reading.
fn serve_mail(listener: &UnixListener, vault: &Vault) {
    while let Ok(stream) = accept(listener) {
        if check_peer(&stream).is_ok() {
            // One that could not be served sees its connection end.
            let _ = match vault.desk() {
                Some(desk) => desk.admit(stream),
                None => reading::refuse(&stream, "locked"),
            };
        }
    }
    // The window could show no mail, and nobody would know why.
    vault.lock();
    std::process::exit(1);
}

/// `sync` lets stored accounts contact their IMAP or JMAP server. It is off by default until
/// real accounts are supported (ADR-0011). `synthetic` adds the fixture accounts, for tests.
fn serve(path: &Path, sync: bool, synthetic: bool) -> io::Result<()> {
    let profile = profile()?;
    let connect = |accounts: Vec<_>, tasks: &mut Tasks| {
        // Reads the system's certificate authorities.
        let tls = sync.then(tls::trust).transpose();
        let tls = tls.map_err(|_| Error::Io(io::ErrorKind::Other))?;
        if synthetic {
            tasks.synthetic();
        }
        session::connect(accounts, tasks, tls)
    };
    let guard = File::open(path.parent().ok_or_else(invalid)?)?;
    guard
        .try_lock()
        .map_err(|_| io::Error::other("daemon already running or directory unavailable"))?;
    let lock_path = path.with_file_name(LOCK_SOCKET);
    let vault = Arc::new(Vault::new());
    let lock_listener = bind(&lock_path)?;
    let lock_vault = vault.clone();
    thread::Builder::new()
        .name("lock".into())
        .spawn(move || serve_lock(&lock_listener, &lock_vault))?;
    let mail_path = path.with_file_name(MAIL_SOCKET);
    let mail_listener = bind(&mail_path)?;
    let mail_vault = vault.clone();
    thread::Builder::new()
        .name("mail".into())
        .spawn(move || serve_mail(&mail_listener, &mail_vault))?;
    let (tried, first) = mpsc::sync_channel(1);
    let desktop_vault = vault.clone();
    thread::Builder::new()
        .name("desktop".into())
        .spawn(move || {
            let follow = || desktop::follow(&desktop_vault, &tried);
            let _ = catch_unwind(AssertUnwindSafe(follow));
            // Without this thread the daemon would miss a screen lock.
            desktop_vault.lock();
            std::process::exit(1);
        })?;
    // An unlock right after the start would be refused otherwise.
    let _ = first.recv_timeout(desktop::ANSWER);
    let listener = bind(path)?;
    loop {
        let mut stream = accept(&listener)?;
        let Ok((cmd, pass)) = request(&mut stream) else {
            continue;
        };
        let response = match cmd {
            STATUS => vault.status(),
            UNLOCK => match vault.admit() {
                Some(epoch) => vault.unlock(epoch, profile.clone(), pass, connect).into(),
                None => "error cannot reach logind, so a screen lock would be missed".into(),
            },
            LOCK | STOP => vault.lock().into(),
            _ => unreachable!(),
        };
        let _ = writeln!(stream, "{response}");
        if cmd == STOP {
            break;
        }
    }
    fs::remove_file(lock_path)?;
    fs::remove_file(mail_path)?;
    fs::remove_file(path)
}

/// Exactly `N` lines from a pipe, so no secret is an argument or shows on a terminal.
fn secrets<const N: usize>() -> io::Result<[Zeroizing<String>; N]> {
    if io::stdin().is_terminal() {
        return Err(io::Error::other("pipe one secret per line through stdin"));
    }
    let mut buf = Zeroizing::new(vec![0u8; N * (MAX_PASS + 1) + 1]);
    let mut n = 0;
    while n < buf.len() {
        let count = io::stdin().read(&mut buf[n..])?;
        if count == 0 {
            break;
        }
        n += count;
    }
    let text = std::str::from_utf8(&buf[..n]).map_err(|_| invalid())?;
    let lines = text.strip_suffix('\n').unwrap_or(text).split('\n');
    let lines: Vec<_> = lines.map(|line| Zeroizing::new(line.to_owned())).collect();
    let bad = |line: &str| line.trim().is_empty() || line.len() > MAX_PASS || line.contains('\r');
    if lines.iter().any(|line| bad(line)) {
        return Err(invalid());
    }
    lines.try_into().map_err(|_| invalid())
}

fn main() -> io::Result<()> {
    // ADR-0006: keep passphrases and decrypted mail out of core files and same-UID ptrace.
    // The limit covers fs.suid_dumpable=2 hosts, where a pipe handler still gets the dump.
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    let args: Result<Vec<_>, _> = env::args_os().skip(1).map(|a| a.into_string()).collect();
    let args = args.map_err(|_| invalid())?;
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let action = match args[..] {
        ["account", ref rest @ ..] => return accounts::run(&profile()?, rest),
        ["serve"] => return serve(&endpoint()?, false, false),
        ["serve", "--sync"] => return serve(&endpoint()?, true, false),
        ["serve", "--synthetic"] => return serve(&endpoint()?, false, true),
        [action] => action,
        _ => "",
    };
    let cmd = match action {
        "init" => {
            let path = profile()?;
            let [pass] = secrets()?;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path.parent().ok_or_else(invalid)?)?;
            if path.symlink_metadata().is_ok() {
                return Err(io::Error::other("there already is a profile"));
            }
            let new = path.with_file_name(UNCONFIRMED);
            let code = Store::discard(&new).and_then(|()| Store::create(&new, &pass));
            let code = code.map_err(|_| io::Error::other("cannot create a profile"))?;
            eprintln!(
                "This is the recovery code. It opens the profile if you forget the passphrase.\n\
                Write it down or put it into a password manager. It is not shown again, but this\n\
                terminal keeps it until you close it. The profile can be used after you pipe the\n\
                code into aetherd confirm."
            );
            return writeln!(io::stdout(), "{}", *code.grouped());
        }
        "confirm" => {
            let path = profile()?;
            let [code] = secrets()?;
            let new = path.with_file_name(UNCONFIRMED);
            return Store::confirm(&new, &path, &code).map_err(|error| match error {
                Error::Io(io::ErrorKind::NotFound) => {
                    io::Error::other("no profile to confirm, run init")
                }
                error => code_error(error),
            });
        }
        "recover" => {
            let [code, pass] = secrets()?;
            return Store::recover(&profile()?, &code, &pass)
                .map(drop)
                .map_err(code_error);
        }
        "status" => STATUS,
        "unlock" => UNLOCK,
        "lock" => LOCK,
        "stop" => STOP,
        _ => {
            return Err(io::Error::other(
                "usage: aetherd init|confirm|recover|serve [--sync|--synthetic]|status|unlock|lock|stop|account",
            ));
        }
    };
    let pass = if cmd == UNLOCK {
        let [pass] = secrets()?;
        pass
    } else {
        Zeroizing::new(String::new())
    };
    let mut path = endpoint()?;
    if cmd == LOCK {
        path.set_file_name(LOCK_SOCKET);
    }
    let mut socket = UnixStream::connect(path)?;
    check_peer(&socket)?;
    if cmd != LOCK {
        let [hi, lo] = (pass.len() as u16).to_be_bytes();
        socket.write_all(&[VERSION, cmd, hi, lo])?;
        socket.write_all(pass.as_bytes())?;
    }
    drop(pass);
    socket.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut result = String::new();
    // Room for a problem with each of about 200 accounts.
    socket.take(4096).read_to_string(&mut result)?;
    if !result.ends_with('\n') {
        return Err(io::Error::other("command failed, check status"));
    }
    if let Some(reason) = result.strip_prefix("error ") {
        return Err(io::Error::other(reason.trim_end().to_owned()));
    }
    print!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use session::{
        LOCK_DEADLINE,
        tests::{Stuck, offline, profile, stuck},
    };

    #[test]
    fn later_lock_cancels_an_unlock_in_progress() {
        let (_tmp, dir, pass) = profile();
        let vault = Vault::new();
        let requested = vault.epoch();
        assert_eq!(vault.lock(), "locked");
        let reply = vault.unlock(requested, dir.clone(), pass.clone(), offline);
        assert_eq!(reply, "error locked during unlock");
        assert_eq!(vault.status(), "locked");
        assert!(Store::unlock(&dir, &pass).is_ok());
    }

    #[test]
    fn losing_logind_cancels_an_unlock_in_progress() {
        let (_tmp, dir, pass) = profile();
        let vault = Vault::new();
        assert_eq!(vault.admit(), None);
        vault.listen(true);
        let requested = vault.admit().unwrap();
        vault.listen(false);
        let reply = vault.unlock(requested, dir, pass, offline);
        assert_eq!(reply, "error locked during unlock");
        assert_eq!(vault.admit(), None);
    }

    #[test]
    fn concurrent_lock_never_replies_while_a_store_is_open() {
        let (_tmp, dir, pass) = profile();
        let vault = Vault::new();
        thread::scope(|scope| {
            let (vault, dir, key) = (&vault, dir.clone(), pass.clone());
            let requested = vault.epoch();
            scope.spawn(move || vault.unlock(requested, dir, key, offline));
            thread::sleep(Duration::from_millis(50));
            assert_eq!(vault.lock(), "locked");
            assert_eq!(vault.status(), "locked");
        });
        // Whichever side won the race, the lock came last.
        assert_eq!(vault.status(), "locked");
        assert!(Store::unlock(&dir, &pass).is_ok());
    }

    #[test]
    fn stuck_session_blocks_unlock_until_it_exits() {
        let (_tmp, dir, pass) = profile();
        let vault = Vault::new();
        let connect = stuck(Stuck::Blocking(LOCK_DEADLINE + Duration::from_secs(2)));
        let reply = vault.unlock(vault.epoch(), dir.clone(), pass.clone(), connect);
        assert_eq!(reply, "unlocked");
        thread::sleep(Duration::from_millis(50));
        thread::scope(|scope| {
            let lock = scope.spawn(|| vault.lock());
            thread::sleep(Duration::from_millis(500));
            assert_eq!(vault.status(), "locking");
            assert_eq!(lock.join().unwrap(), "error stuck");
        });
        assert_eq!(vault.status(), "stuck");
        let retry = || vault.unlock(vault.epoch(), dir.clone(), pass.clone(), offline);
        assert_eq!(retry(), "error previous session still closing");
        let until = Instant::now() + Duration::from_secs(10);
        while vault.status() == "stuck" {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(vault.lock(), "locked");
        assert_eq!(retry(), "unlocked");
    }

    #[test]
    fn only_resource_and_connection_errors_are_transient() {
        for errno in [Errno::CONNABORTED, Errno::MFILE, Errno::NFILE, Errno::NOMEM] {
            assert!(transient(&io::Error::from_raw_os_error(
                errno.raw_os_error()
            )));
        }
        for errno in [Errno::BADF, Errno::INVAL, Errno::NOTSOCK] {
            assert!(!transient(&io::Error::from_raw_os_error(
                errno.raw_os_error()
            )));
        }
        assert!(!transient(&io::Error::other("no errno")));
    }
}
