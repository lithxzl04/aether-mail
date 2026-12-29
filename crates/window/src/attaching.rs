//! Puts files into a draft: from the disk by their path, or from the message that is forwarded
//! (ADR-0026). The daemon gets them in pieces and keeps them encrypted, so nothing is written here.
use crate::saving::patiently;
use aether_ipc::{File, Mail, Row};
use gtk4::{gio, glib};
use std::{
    fs,
    io::{self, Cursor, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicI64, AtomicU64, Ordering},
};

/// The most that the daemon takes at once.
const PIECE: usize = 1 << 20;
/// All files of a draft together, as the daemon counts them.
pub const MOST: u64 = 35 << 20;
/// How many names are shown if more than one fits.
const SHOWN: usize = 12;

pub enum Source {
    Path(PathBuf),
    /// A file of a message on the server.
    Part(Box<Row>, File),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::Path(path) => path
                .file_name()
                .map_or(String::new(), |name| name.to_string_lossy().into_owned()),
            Self::Part(_, file) => file.attachment.name.clone(),
        }
    }
}

/// How far it is, for the window, which waits elsewhere.
#[derive(Default)]
pub struct Far {
    pub done: AtomicU64,
    /// 0 while it is not known.
    pub size: AtomicU64,
    /// The file in the draft, which has to go again if this does not end well. 0 before there is one.
    pub file: AtomicI64,
}

fn other(why: &str) -> io::Error {
    io::Error::other(why)
}

/// Opens a file that is one. A pipe would never end, and opening it could wait forever.
pub fn open(path: &Path) -> io::Result<(fs::File, u64)> {
    let mut options = fs::OpenOptions::new();
    let nonblock = rustix::fs::OFlags::NONBLOCK.bits() as i32;
    let file = options.read(true).custom_flags(nonblock).open(path)?;
    let about = file.metadata()?;
    if about.is_dir() {
        return Err(other("it is a folder"));
    }
    if !about.is_file() {
        return Err(other("it is no ordinary file"));
    }
    Ok((file, about.len()))
}

/// Whether a file could be attached now.
pub fn check(path: &Path) -> io::Result<()> {
    open(path).map(drop)
}

/// What kind of file it is, going by its name.
fn kind(name: &str) -> String {
    let (kind, _) = gio::content_type_guess(Some(name), None::<&[u8]>);
    let kind = gio::content_type_get_mime_type(&kind);
    kind.map_or("application/octet-stream".into(), String::from)
}

/// Fetches a file of a message into memory. The disk would keep traces of it.
fn fetch(mail: &mut Mail, row: &Row, file: &File, far: &Far) -> io::Result<Vec<u8>> {
    let (mut whole, mut from) = (Vec::new(), 0);
    let size = file.attachment.size;
    far.size.store(size.unwrap_or(0), Ordering::Relaxed);
    loop {
        let piece = patiently(|| mail.piece(row, file, from))?;
        whole.extend_from_slice(&piece.bytes);
        let have = whole.len() as u64;
        far.done.store(have, Ordering::Relaxed);
        if have > MOST.min(file.most) {
            return Err(other("it is too large"));
        }
        // It would arrive like that under the user's name.
        if piece.damaged || piece.next.is_none() && size.map_or(have == 0, |size| size != have) {
            return Err(other("some of it is missing or damaged on the server"));
        }
        match piece.next {
            Some(next) => from = next,
            None => return Ok(whole),
        }
    }
}

/// Puts one file into a draft. If this fails, what is there of it has to be removed.
pub fn attach(mail: &mut Mail, draft: i64, source: Source, far: &Far) -> io::Result<()> {
    let name = source.name();
    let (kind, size, mut content): (_, _, Box<dyn Read>) = match source {
        Source::Path(path) => {
            let (file, size) = open(&path)?;
            (kind(&name), size, Box::new(file))
        }
        Source::Part(row, file) => {
            let whole = fetch(mail, &row, &file, far)?;
            let size = whole.len() as u64;
            (file.attachment.kind, size, Box::new(Cursor::new(whole)))
        }
    };
    let gone = || other("the draft was sent or thrown away");
    let file = mail.attach(draft, &name, &kind, size)?.ok_or_else(gone)?;
    far.file.store(file, Ordering::Relaxed);
    far.size.store(size, Ordering::Relaxed);
    far.done.store(0, Ordering::Relaxed);
    let (mut from, mut piece) = (0, vec![0; PIECE]);
    while from < size {
        let next = &mut piece[..PIECE.min(usize::try_from(size - from).unwrap_or(PIECE))];
        content
            .read_exact(next)
            .map_err(|error| match error.kind() {
                io::ErrorKind::UnexpectedEof => other("it became shorter meanwhile"),
                _ => error,
            })?;
        from = mail.fill(file, from, next)?.ok_or_else(gone)?;
        far.done.store(from, Ordering::Relaxed);
    }
    Ok(())
}

/// The path that was typed. `~` is the home folder, which is also where a path begins that does not
/// say where.
pub fn path(typed: &str) -> PathBuf {
    let home = glib::home_dir();
    match typed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if typed == "~" => home,
        None => home.join(typed),
    }
}

/// Completes the last name of a path as far as only one is possible. Also returns the names that
/// fit if there are several.
pub fn complete(typed: &str) -> io::Result<(String, Vec<String>)> {
    let (folder, begun) = typed.split_at(typed.rfind('/').map_or(0, |at| at + 1));
    let mut names = Vec::new();
    for entry in fs::read_dir(path(folder))? {
        let entry = entry?;
        // A name that is no text cannot be typed either.
        let Ok(mut name) = entry.file_name().into_string() else {
            continue;
        };
        let hidden = name.starts_with('.') && !begun.starts_with('.');
        if name.starts_with(begun) && !hidden {
            // Also for a link to a folder.
            if entry.path().is_dir() {
                name.push('/');
            }
            names.push(name);
        }
    }
    names.sort_unstable();
    let mut common = names.first().cloned().unwrap_or(begun.to_owned());
    for name in &names {
        let same = common.chars().zip(name.chars()).take_while(|(a, b)| a == b);
        let same = same.map(|(a, _)| a.len_utf8()).sum();
        common.truncate(same);
    }
    let completed = format!("{folder}{common}");
    if names.len() == 1 {
        names.clear();
    } else if names.len() > SHOWN {
        let more = names.len() - SHOWN;
        names.truncate(SHOWN);
        names.push(format!("and {more} more"));
    }
    Ok((completed, names))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_path_is_completed_as_far_as_it_is_clear() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["report 1.pdf", "report ä.pdf", "x.txt", ".hidden"] {
            fs::write(folder.path().join(name), "a").unwrap();
        }
        fs::create_dir(folder.path().join("sub")).unwrap();
        symlink(folder.path().join("sub"), folder.path().join("to sub")).unwrap();
        let base = format!("{}/", folder.path().display());
        let done = |begun: &str| {
            let (path, names) = complete(&format!("{base}{begun}")).unwrap();
            (path.strip_prefix(&base).unwrap().to_owned(), names)
        };
        let both = vec!["report 1.pdf".to_owned(), "report ä.pdf".to_owned()];
        assert_eq!(done("rep"), ("report ".into(), both));
        assert_eq!(done("report ä"), ("report ä.pdf".into(), vec![]));
        assert_eq!(done("s"), ("sub/".into(), vec![]));
        assert_eq!(done("to"), ("to sub/".into(), vec![]));
        assert_eq!(done("sub/"), ("sub/".into(), vec![]));
        assert_eq!(done("nothing"), ("nothing".into(), vec![]));
        assert_eq!(done(".h"), (".hidden".into(), vec![]));
        assert_eq!(done("").1.len(), 5);
        assert!(complete(&format!("{base}none/a")).is_err());

        for n in 0..20 {
            fs::write(folder.path().join(format!("many {n}")), "").unwrap();
        }
        let (path, names) = done("m");
        assert_eq!((&*path, names.len()), ("many ", SHOWN + 1));
        assert_eq!(names[SHOWN], "and 8 more");
    }

    #[test]
    fn only_ordinary_files_are_opened() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a");
        fs::write(&file, "abc").unwrap();
        assert_eq!(open(&file).unwrap().1, 3);
        let why = |path: &Path| open(path).unwrap_err().to_string();
        assert_eq!(why(folder.path()), "it is a folder");
        // Nobody writes into it, so opening it would wait.
        let pipe = folder.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert_eq!(why(&pipe), "it is no ordinary file");
        assert_eq!(why(Path::new("/dev/zero")), "it is no ordinary file");
        assert_eq!(path("~/a b"), glib::home_dir().join("a b"));
        assert_eq!(path("/x"), Path::new("/x"));
        assert_eq!(path("x"), glib::home_dir().join("x"));
    }
}
