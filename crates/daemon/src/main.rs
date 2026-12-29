//! Daemon and control client for Aether's profile. It connects to an SMTP server when an account
//! has queued mail, and to IMAP and JMAP servers and those of calendars only with `--sync`.
#![forbid(unsafe_code)]
mod accounts;
mod calendar;
mod desktop;
mod mailbox;
mod outbox;
mod pictures;
mod reach;
mod reading;
mod session;
mod smtp;
mod tls;
mod writing;

use accounts::Change;
use aether_ipc::{
    ADD, ADD_CALENDAR, LOCK, LOCK_SOCKET, MAIL_SOCKET, MAX_CHANGE, MAX_PASS, REMOVE,
    REMOVE_CALENDAR, STATUS, STOP, UNLOCK, VERSION, check_peer, control, endpoint, invalid,
    read_until,
};
use aether_storage::{Account, Error, Store};
use reading::Desk;
use rustix::{
    io::Errno,
    process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit},
};
use session::{Closed, Draining, Session, Tasks};
use std::{
    env,
    fs::{self, File},
    io::{self, IsTerminal, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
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

/// The folder of a profile whose recovery code was not confirmed yet, beside the real one. Only
/// `init` and `confirm` use it, so nothing gets into a profile that nobody could recover.
const UNCONFIRMED: &str = "profile.new";

fn profile() -> io::Result<PathBuf> {
    let base = env::var_os("XDG_DATA_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("missing data directory"))?;
    Ok(base.join("aether/profile"))
}

fn request(socket: &mut UnixStream) -> io::Result<(u8, Zeroizing<String>)> {
    check_peer(socket)?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut header = [0; 4];
    read_until(socket, &mut header, deadline)?;
    let [version, cmd, hi, lo] = header;
    let len = u16::from_be_bytes([hi, lo]) as usize;
    let most = match cmd {
        STATUS | LOCK | STOP => 0,
        UNLOCK => MAX_PASS,
        ADD | REMOVE | ADD_CALENDAR | REMOVE_CALENDAR => MAX_CHANGE,
        _ => return Err(invalid()),
    };
    if version != VERSION || len > most || (most > 0) != (len > 0) {
        return Err(invalid());
    }
    let mut bytes = Zeroizing::new(vec![0u8; len]);
    read_until(socket, &mut bytes, deadline)?;
    let body = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    Ok((cmd, Zeroizing::new(body.to_owned())))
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
        self.open(epoch, path, pass, connect)
    }

    /// Requires `transition`, and that nothing is open.
    fn open(
        &self,
        epoch: u64,
        path: PathBuf,
        pass: Zeroizing<String>,
        connect: impl FnOnce(Vec<(u64, Account)>, &mut Tasks) -> aether_storage::Result<()>,
    ) -> &'static str {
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

    /// Locks, changes accounts or calendars and unlocks again (ADR-0025), also if that is refused.
    /// Any later lock wins: it interrupts the change, or closes what was just unlocked. `epoch` is
    /// that of [`Vault::unlock`].
    fn change(
        &self,
        epoch: u64,
        path: PathBuf,
        pass: Zeroizing<String>,
        change: &Change,
        connect: impl FnOnce(Vec<(u64, Account)>, &mut Tasks) -> aether_storage::Result<()>,
    ) -> io::Result<&'static str> {
        let refuse =
            |reason: &str| io::Error::other(reason.trim_start_matches("error ").to_owned());
        // While everything is still open, so that a typo costs nothing. The profile was read with
        // the right one, so it is not damaged.
        Store::check(&path, &pass).map_err(|error| match error {
            Error::Unreadable => refuse("that is not your Aether passphrase"),
            error => refuse(unlock_error(&error)),
        })?;
        let _transition = hold(&self.transition);
        let mut state = hold(&self.state);
        // Or a request that comes right after a screen lock would unlock again.
        if self.epoch() != epoch || !matches!(*state, State::Unlocked(_)) {
            return Err(refuse("locked, nothing was changed"));
        }
        if let State::Unlocked(session) = std::mem::replace(&mut *state, State::Closing) {
            drop(state);
            if self.close(session) != "locked" {
                return Err(refuse(
                    "old connections are still closing, nothing was changed",
                ));
            }
        }
        *hold(&self.state) = State::Closing;
        let made = self.make(epoch, &path, &pass, change);
        // The store is closed.
        *hold(&self.state) = State::Locked;
        let reply = match self.epoch() == epoch {
            true => self.open(epoch, path, pass, connect),
            false => "locked",
        };
        match made {
            Ok(()) if reply == "unlocked" => Ok(reply),
            Ok(()) => Ok("locked"),
            // The lock interrupted it.
            Err(_) if self.epoch() != epoch => Err(refuse("locked, nothing was changed")),
            Err(error) => Err(error),
        }
    }

    /// Changes the locked profile. A lock interrupts it, and then nothing is changed.
    fn make(&self, epoch: u64, path: &Path, pass: &str, change: &Change) -> io::Result<()> {
        let mut store = accounts::open(path, pass)?;
        let interrupter = store.interrupter();
        thread::scope(|scope| {
            let work = scope.spawn(move || change.make(&mut store));
            while !work.is_finished() {
                // Again and again, because one can fall between two statements and do nothing.
                if self.epoch() != epoch {
                    interrupter.interrupt();
                }
                thread::sleep(Duration::from_millis(5));
            }
            let failed = |_| Err(io::Error::other("nothing was changed, storage failed"));
            work.join().unwrap_or_else(failed).map(drop)
        })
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

/// `sync` lets stored accounts contact their servers, to fetch and to send. It is off by default
/// until real accounts are supported (ADR-0011). `synthetic` adds the fixture accounts with that
/// many messages each, for tests.
fn serve(path: &Path, sync: bool, synthetic: u32) -> io::Result<()> {
    let profile = profile()?;
    let connect = |accounts: Vec<_>, tasks: &mut Tasks| {
        // Reads the system's certificate authorities.
        let tls = sync.then(tls::trust).transpose();
        let tls = tls.map_err(|_| Error::Io(io::ErrorKind::Other))?;
        if synthetic > 0 {
            tasks.synthetic(synthetic);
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
        let Ok((cmd, body)) = request(&mut stream) else {
            continue;
        };
        let response = match cmd {
            STATUS => vault.status(),
            UNLOCK => match vault.admit() {
                Some(epoch) => vault.unlock(epoch, profile.clone(), body, connect).into(),
                None => "error cannot reach logind, so a screen lock would be missed".into(),
            },
            ADD | REMOVE | ADD_CALENDAR | REMOVE_CALENDAR => {
                let epoch = vault.epoch();
                let changed = Change::read(cmd, &body).and_then(|(pass, change)| {
                    drop(body);
                    vault.change(epoch, profile.clone(), pass, &change, connect)
                });
                changed.map_or_else(|error| format!("error {error}"), str::to_owned)
            }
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
        ["calendar", ref rest @ ..] => return calendar::run(&profile()?, rest),
        ["serve"] => return serve(&endpoint()?, false, 0),
        ["serve", "--sync"] => return serve(&endpoint()?, true, 0),
        ["serve", "--synthetic"] => return serve(&endpoint()?, false, 1),
        ["serve", "--synthetic", count] => {
            let count = count.parse().map_err(|_| invalid())?;
            return serve(&endpoint()?, false, count);
        }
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
                "usage: aetherd init|confirm|recover|serve [--sync|--synthetic [COUNT]]|status|unlock|lock|stop|account|calendar",
            ));
        }
    };
    let pass = if cmd == UNLOCK {
        let [pass] = secrets()?;
        pass
    } else {
        Zeroizing::new(String::new())
    };
    println!("{}", control(&endpoint()?, cmd, pass)?);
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

    fn add(address: &str) -> Change {
        let body = format!("pass\nmail password\n{address}\nlocalhost\n465\ntls");
        Change::read(ADD, &body).ok().unwrap().1
    }

    fn remove(address: &str) -> Change {
        Change::read(REMOVE, &format!("pass\n{address}"))
            .ok()
            .unwrap()
            .1
    }

    #[test]
    fn accounts_change_only_while_unlocked_and_with_the_passphrase() {
        let (_tmp, dir, pass) = profile();
        let vault = Vault::new();
        let change = |pass: &Zeroizing<String>, change: &Change| {
            let (epoch, dir) = (vault.epoch(), dir.clone());
            let changed = vault.change(epoch, dir, pass.clone(), change, offline);
            changed.map_err(|error| error.to_string())
        };
        let error = change(&pass, &add("a@example.test")).unwrap_err();
        assert_eq!(error, "locked, nothing was changed");
        assert_eq!(vault.status(), "locked");

        let unlocked = vault.unlock(vault.epoch(), dir.clone(), pass.clone(), offline);
        assert_eq!(unlocked, "unlocked");
        // Nothing was closed for a wrong passphrase, so the window keeps what it shows.
        let desk = vault.desk().unwrap();
        let wrong = Zeroizing::new("wrong".to_owned());
        let error = change(&wrong, &add("a@example.test")).unwrap_err();
        assert_eq!(error, "that is not your Aether passphrase");
        assert!(Arc::ptr_eq(&desk, &vault.desk().unwrap()));

        assert_eq!(change(&pass, &add("a@example.test")), Ok("unlocked"));
        assert!(!Arc::ptr_eq(&desk, &vault.desk().unwrap()));
        // What is refused after that is unlocked again too.
        let error = change(&pass, &add("A@example.test")).unwrap_err();
        assert_eq!(error, "this address already has an account");
        assert!(vault.status().starts_with("unlocked"));
        assert_eq!(change(&pass, &add("b@example.test")), Ok("unlocked"));
        assert_eq!(change(&pass, &remove("a@example.test")), Ok("unlocked"));
        let error = change(&pass, &remove("a@example.test")).unwrap_err();
        assert_eq!(error, "no account with this address");
        assert!(vault.status().starts_with("unlocked"));

        assert_eq!(vault.lock(), "locked");
        let accounts = Store::unlock(&dir, &pass).unwrap().accounts().unwrap();
        let addresses: Vec<_> = accounts.iter().map(|(_, a)| &*a.address).collect();
        assert_eq!(addresses, ["b@example.test"]);
    }

    #[test]
    fn a_lock_comes_after_any_change_of_the_accounts() {
        let (_tmp, dir, pass) = profile();
        let vault = Vault::new();
        let unlock = || vault.unlock(vault.epoch(), dir.clone(), pass.clone(), offline);
        for wait in [0, 100, 250, 400, 600, 900] {
            assert_eq!(unlock(), "unlocked");
            let address = format!("a{wait}@example.test");
            let changed = thread::scope(|scope| {
                let (epoch, change) = (vault.epoch(), add(&address));
                let (vault, dir, pass) = (&vault, dir.clone(), pass.clone());
                let work =
                    scope.spawn(move || vault.change(epoch, dir, pass, &change, offline).is_ok());
                thread::sleep(Duration::from_millis(wait));
                assert_eq!(vault.lock(), "locked");
                work.join().unwrap()
            });
            assert_eq!(vault.status(), "locked");
            // The reply said whether there is an account.
            let accounts = Store::unlock(&dir, &pass).unwrap().accounts().unwrap();
            let found = accounts.iter().any(|(_, a)| a.address == address);
            assert_eq!(found, changed, "{wait}");
        }
    }

    #[test]
    fn a_lock_interrupts_the_removal_of_a_large_account() {
        let (_tmp, dir, pass) = profile();
        let vault = Vault::new();
        let mut store = Store::unlock(&dir, &pass).unwrap();
        let change = add("a@example.test");
        let id = change.make(&mut store).unwrap().unwrap();
        let scope = store.bind(id, "INBOX").unwrap();
        let words =
            |item| (0..1200).map(move |w| format!("w{:x} ", (w * 7919 + item * 31) % 50_000));
        let items: Vec<_> = (0..500)
            .map(|item| (item.to_string(), words(item).collect::<String>()))
            .collect();
        let (blank, none) = (Default::default(), Default::default());
        let puts: Vec<_> = items
            .iter()
            .map(|(id, body)| aether_storage::Change::Put {
                id,
                body,
                envelope: &blank,
                marks: &none,
            })
            .collect();
        let base = store.checkpoint(scope).unwrap();
        let page = aether_storage::Page::Complete("s1".into());
        store.apply(&base, page, &puts).unwrap();
        let found = store.search(scope, "w0").unwrap();
        assert!(!found.is_empty());
        drop(store);

        let old = vault.epoch();
        assert_eq!(vault.lock(), "locked");
        assert!(
            vault
                .make(old, &dir, &pass, &remove("a@example.test"))
                .is_err()
        );
        let store = Store::unlock(&dir, &pass).unwrap();
        assert_eq!(store.accounts().unwrap().len(), 1);
        assert_eq!(store.search(scope, "w0").unwrap(), found);
        drop(store);
        let change = remove("a@example.test");
        vault.make(vault.epoch(), &dir, &pass, &change).unwrap();
        let store = Store::unlock(&dir, &pass).unwrap();
        assert!(store.accounts().unwrap().is_empty());
    }

    #[test]
    fn a_change_of_the_accounts_is_checked_before_anything_is_closed() {
        for (command, body) in [
            (ADD, "pass\nsecret\na@example.test\nlocalhost\n465\nplain"),
            (ADD, "pass\nsecret\na@example.test\nlocal host\n465\ntls"),
            (ADD, "pass\nsecret\na@example.test\nlocalhost\n0\ntls"),
            (ADD, "pass\nsecret\nnobody\nlocalhost\n465\ntls"),
            (ADD, "pass\n\na@example.test\nlocalhost\n465\ntls"),
            (ADD, "pass\nsecret"),
            (REMOVE, "pass"),
            (REMOVE, "pass\na@example.test\nb@example.test"),
        ] {
            let error = Change::read(command, body).err().unwrap().to_string();
            assert!(
                error.starts_with("invalid") && !error.contains('\n'),
                "{error}"
            );
        }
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
