//! What `aetherd` and the programs that talk to it share: where its sockets are, who may use
//! them, and how requests look. The protocol is described in `.agents/design/ipc.md`.
#![forbid(unsafe_code)]
mod mail;

pub use mail::{
    ARCHIVE, Attachment, File, GONE, INBOX, INTERRUPTED, Mail, Mailbox, Mailboxes, Moved, Order,
    PROTOCOL, Piece, Refused, Row, SEEN, STARRED, State, Stopper, TRASH, Text, UNREACHABLE,
    receive, send, send_bytes,
};

use rustix::{net::sockopt::socket_peercred, process::geteuid};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub const MAX_PASS: usize = 4096;
pub const VERSION: u8 = 1;
pub const STATUS: u8 = 1;
pub const UNLOCK: u8 = 2;
pub const LOCK: u8 = 3;
pub const STOP: u8 = 4;
/// Both are beside the control socket.
pub const LOCK_SOCKET: &str = "lock.sock";
pub const MAIL_SOCKET: &str = "mail.sock";

pub fn invalid() -> io::Error {
    io::Error::other("invalid control request")
}

fn private(dir: &Path) -> io::Result<()> {
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != geteuid().as_raw() || meta.mode() & 0o077 != 0 {
        return Err(io::Error::other("unsafe runtime directory"));
    }
    Ok(())
}

/// The control socket, in a directory that nobody else can enter.
pub fn endpoint() -> io::Result<PathBuf> {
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

pub fn check_peer(socket: &UnixStream) -> io::Result<()> {
    if socket_peercred(socket)?.uid != geteuid() {
        return Err(io::Error::other("unexpected peer"));
    }
    socket.set_write_timeout(Some(Duration::from_secs(2)))
}

pub fn read_until(
    socket: &mut UnixStream,
    mut buf: &mut [u8],
    deadline: Instant,
) -> io::Result<()> {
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

/// Sends one command to the daemon at `endpoint` and returns its reply. Only [`UNLOCK`] takes a
/// passphrase. What the daemon refuses is an error with its reason as text.
pub fn control(endpoint: &Path, command: u8, pass: Zeroizing<String>) -> io::Result<String> {
    let mut path = endpoint.to_owned();
    if command == LOCK {
        path.set_file_name(LOCK_SOCKET);
    }
    let mut socket = UnixStream::connect(path)?;
    check_peer(&socket)?;
    if command != LOCK {
        let length = u16::try_from(pass.len()).map_err(|_| invalid())?;
        let [hi, lo] = length.to_be_bytes();
        socket.write_all(&[VERSION, command, hi, lo])?;
        socket.write_all(pass.as_bytes())?;
    }
    // The reply can take a while.
    drop(pass);
    socket.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut reply = String::new();
    // Room for a problem with each of about 200 accounts.
    socket.take(4096).read_to_string(&mut reply)?;
    let Some(reply) = reply.strip_suffix('\n') else {
        return Err(io::Error::other("command failed, check status"));
    };
    match reply.strip_prefix("error ") {
        Some(reason) => Err(io::Error::other(reason.to_owned())),
        None => Ok(reply.to_owned()),
    }
}
