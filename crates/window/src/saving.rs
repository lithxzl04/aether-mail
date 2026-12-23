//! Puts attachments into the download folder (ADR-0023). Names and contents come from strangers, so
//! nothing that exists is ever overwritten, and nothing is opened or can be started.
use aether_ipc::{File, GONE, INTERRUPTED, Mail, PROTOCOL, Row, UNREACHABLE};
use gtk4::glib;
use rustix::{
    fs::{CWD, RenameFlags, renameat_with},
    io::Errno,
};
use std::{
    fs, io,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process,
};

/// How often the connection to the server may break at the same place.
const TRIES: u32 = 4;
/// Longest name in bytes. Most file systems take 255, and a number may follow.
const NAME: usize = 200;
/// How many files with the same name are kept apart.
const SAME: u32 = 1000;

/// A name that stays in the folder, shows the file and is what it looks like.
pub fn name(sent: &str) -> String {
    let odd = |c: char| {
        // Signs that turn the direction can show `gpj.exe` as `exe.jpg`.
        let turns = matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        c.is_control() || c == '/' || turns
    };
    let name = sent.replace(odd, "");
    let name = name.trim_start_matches(|c: char| c == '.' || c.is_whitespace());
    let name = name.trim_end();
    if name.is_empty() {
        return "attachment".into();
    }
    let (stem, ending) = split(name);
    let stem = &stem[..stem.floor_char_boundary(NAME - ending.len())];
    format!("{stem}{ending}")
}

/// The name and its ending with the dot, if it has a short one.
fn split(name: &str) -> (&str, &str) {
    let dot = name
        .rfind('.')
        .filter(|at| *at > 0 && name.len() - at <= 20);
    name.split_at(dot.unwrap_or(name.len()))
}

/// The download folder of the desktop.
pub fn folder() -> PathBuf {
    let folder = glib::user_special_dir(glib::UserDirectory::Downloads);
    folder.unwrap_or_else(|| glib::home_dir().join("Downloads"))
}

/// A path as it is shown.
pub fn short(path: &Path) -> String {
    match path.strip_prefix(glib::home_dir()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Why something did not work, after `because`.
pub fn why(error: &io::Error) -> String {
    use io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};
    if [BrokenPipe, ConnectionReset, UnexpectedEof].contains(&error.kind()) {
        return "Aether was locked".into();
    }
    match &*error.to_string() {
        INTERRUPTED => "the connection to the server broke".into(),
        UNREACHABLE => "the server cannot be reached now".into(),
        GONE => "it is not on the server any more".into(),
        PROTOCOL => "the answer of the server makes no sense".into(),
        other => other.to_owned(),
    }
}

/// Asks again if only the connection to the server broke. The daemon waits before it connects.
pub fn patiently<T>(mut ask: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 1..TRIES {
        match ask() {
            Err(error) if error.to_string() == INTERRUPTED => {}
            done => return done,
        }
    }
    ask()
}

/// A hidden file that is deleted unless it is completed.
struct Unfinished {
    file: fs::File,
    path: PathBuf,
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        // Once it is completed there is none with this name.
        let _ = fs::remove_file(&self.path);
    }
}

impl Unfinished {
    fn new(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let mut last = io::ErrorKind::AlreadyExists.into();
        for n in 0..SAME {
            let path = folder.join(format!(".aether-{}-{n}.part", process::id()));
            // For the user only and not executable, and never through a link that waits there.
            let mut options = fs::OpenOptions::new();
            match options.write(true).create_new(true).mode(0o600).open(&path) {
                Ok(file) => return Ok(Self { file, path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => last = error,
                Err(error) => return Err(error),
            }
        }
        Err(last)
    }

    /// Gives it its name, or one with a number if that is taken.
    // shortcut: NFS has no such renaming, so nothing can be saved there. Use a hard link instead if
    // someone has their download folder on one.
    fn complete(self, name: &str) -> io::Result<PathBuf> {
        // Or a power cut could leave an empty file with the real name.
        self.file.sync_all()?;
        let folder = self.path.parent().unwrap_or(Path::new("."));
        let (stem, ending) = split(name);
        for n in 1..SAME {
            let path = folder.join(match n {
                1 => name.to_owned(),
                n => format!("{stem} ({n}){ending}"),
            });
            match renameat_with(CWD, &self.path, CWD, &path, RenameFlags::NOREPLACE) {
                Err(Errno::EXIST) => {}
                done => return done.map(|()| path).map_err(Into::into),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

/// An attachment on its way to the disk.
pub struct Download {
    mail: Mail,
    row: Row,
    file: File,
    from: u64,
    pub written: u64,
    /// Some of it is missing or could not be read.
    pub damaged: bool,
    unfinished: Unfinished,
}

impl Download {
    pub fn new(mail: Mail, row: Row, file: File, folder: &Path) -> io::Result<Self> {
        Ok(Self {
            mail,
            row,
            file,
            from: 0,
            written: 0,
            damaged: false,
            unfinished: Unfinished::new(folder)?,
        })
    }

    /// Fetches and writes one piece. True after the last one.
    pub fn step(&mut self) -> io::Result<bool> {
        let piece = patiently(|| self.mail.piece(&self.row, &self.file, self.from))?;
        self.written += piece.bytes.len() as u64;
        if self.written > self.file.most {
            return Err(io::Error::other("it is longer than the server said"));
        }
        self.unfinished.file.write_all(&piece.bytes)?;
        self.damaged |= piece.damaged;
        match piece.next {
            Some(next) => self.from = next,
            None => {
                self.damaged |= match self.file.attachment.size {
                    Some(size) => size != self.written,
                    // Some servers answer that way if they do not have the part.
                    None => self.written == 0,
                };
            }
        }
        Ok(piece.next.is_none())
    }

    /// Where it is now.
    pub fn finish(self) -> io::Result<PathBuf> {
        self.unfinished.complete(&name(&self.file.attachment.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_ipc::{receive, send_bytes};
    use std::{
        os::unix::{
            fs::{PermissionsExt, symlink},
            net::UnixListener,
        },
        thread::{self, JoinHandle},
    };

    #[test]
    fn a_name_cannot_leave_the_folder_or_hide_the_file() {
        for (sent, expected) in [
            ("report.pdf", "report.pdf"),
            ("Größe 山.tar.gz", "Größe 山.tar.gz"),
            ("../../.bashrc", "bashrc"),
            ("/etc/passwd", "etcpasswd"),
            (". . /x", "x"),
            ("a\0b\n\u{1b}[1m.txt", "ab[1m.txt"),
            ("photo\u{202e}gpj.exe", "photogpj.exe"),
            ("  a.txt \t", "a.txt"),
            ("", "attachment"),
            ("..", "attachment"),
            ("/\u{2066}. ", "attachment"),
        ] {
            assert_eq!(name(sent), expected, "{sent:?}");
        }
        let long = name(&format!("{}.pdf", "ü".repeat(300)));
        assert!(long.len() <= NAME && long.ends_with("ü.pdf"), "{long}");
        let odd = name(&format!("a.{}", "ü".repeat(300)));
        assert!(odd.len() <= NAME && odd.starts_with("a.ü"), "{odd}");
    }

    #[test]
    fn nothing_is_overwritten_and_nothing_unfinished_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("made when it is needed");
        let save = |name: &str, text: &str| {
            let mut unfinished = Unfinished::new(&folder).unwrap();
            unfinished.file.write_all(text.as_bytes()).unwrap();
            let path = unfinished.complete(name).unwrap();
            path.file_name().unwrap().to_str().unwrap().to_owned()
        };
        let names = || {
            let all = fs::read_dir(&folder).unwrap();
            let all = all.map(|one| one.unwrap().file_name().into_string().unwrap());
            let mut all: Vec<_> = all.collect();
            all.sort();
            all
        };
        assert_eq!(save("a.txt", "one"), "a.txt");
        assert_eq!(save("a.txt", "two"), "a (2).txt");
        assert_eq!(save("a.txt", "three"), "a (3).txt");
        assert_eq!(save("a", "four"), "a");
        // A link that leads to another file, or nowhere.
        let precious = tmp.path().join("precious");
        fs::write(&precious, "keep").unwrap();
        symlink(&precious, folder.join("b")).unwrap();
        symlink("nowhere", folder.join("c")).unwrap();
        fs::create_dir(folder.join("d")).unwrap();
        for name in ["b", "c", "d"] {
            assert_eq!(save(name, "x"), format!("{name} (2)"));
        }
        assert_eq!(fs::read_to_string(&precious).unwrap(), "keep");
        assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "one");
        let mode = fs::metadata(folder.join("a.txt")).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);

        let before = names();
        let (first, second) = (Unfinished::new(&folder), Unfinished::new(&folder));
        assert_eq!(names().len(), before.len() + 2);
        assert!(names()[..2].iter().all(|name| name.starts_with(".aether-")));
        drop((first, second));
        assert_eq!(names(), before);
    }

    /// A daemon that gives these answers, each with the content that follows it.
    fn daemon(path: &Path, answers: Vec<(&'static str, &'static str)>) -> JoinHandle<Vec<String>> {
        let listener = UnixListener::bind(path).unwrap();
        thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut asked = Vec::new();
            for (answer, content) in answers {
                let Ok(question) = receive(&mut socket, 4096, None) else {
                    break;
                };
                asked.push(String::from_utf8(question).unwrap());
                send_bytes(&socket, answer.as_bytes()).unwrap();
                if !answer.contains("error")
                    && !answer.contains("rows")
                    && !answer.contains("files")
                {
                    send_bytes(&socket, content.as_bytes()).unwrap();
                }
            }
            asked
        })
    }

    #[test]
    fn a_download_goes_on_after_a_break_and_leaves_nothing_if_it_fails() {
        const ROWS: &str = r#"{"rows":[{"id":1,"account":2,"folder":3,"remote":"r","sender":"",
            "subject":"","received":0,"flags":[]}]}"#;
        const FILES: &str = r#"{"files":[{"name":"../a.txt","kind":"","size":4,"part":"p","most":5},
            {"name":"b.txt","kind":"","size":null,"part":"q","most":5}]}"#;
        const BROKEN: (&str, &str) = (r#"{"error":"interrupted"}"#, "");
        const FIRST: (&str, &str) = (r#"{"next":7,"damaged":false}"#, "ab");
        let last = |content| (r#"{"next":null,"damaged":false}"#, content);
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("folder");
        let run = |n: u32, which: usize, pieces: Vec<(&'static str, &'static str)>| {
            let path = tmp.path().join(n.to_string());
            let server = daemon(&path, [vec![(ROWS, ""), (FILES, "")], pieces].concat());
            let mut mail = Mail::open(&path).unwrap();
            let row = mail.rows(&[1]).unwrap().remove(0);
            let file = mail.files(&row).unwrap().remove(which);
            let mut download = Download::new(mail, row, file, &folder).unwrap();
            let done = loop {
                match download.step() {
                    Ok(false) => {}
                    Ok(true) => break Ok((download.damaged, download.finish().unwrap())),
                    Err(error) => {
                        drop(download);
                        break Err(why(&error));
                    }
                }
            };
            (done, server.join().unwrap())
        };
        let (done, asked) = run(1, 0, vec![FIRST, BROKEN, BROKEN, BROKEN, last("cd")]);
        assert_eq!(done, Ok((false, folder.join("a.txt"))));
        assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "abcd");
        let from: Vec<_> = asked[2..]
            .iter()
            .map(|q| q.contains(r#""from":7"#))
            .collect();
        assert_eq!(from, [false, true, true, true, true]);
        // Shorter than the server said.
        let (done, _) = run(2, 0, vec![FIRST, last("c")]);
        assert_eq!(done, Ok((true, folder.join("a (2).txt"))));
        // Of unknown length.
        let (done, _) = run(7, 1, vec![last("")]);
        assert_eq!(done, Ok((true, folder.join("b.txt"))));
        let (done, _) = run(8, 1, vec![FIRST, last("c")]);
        assert_eq!(done, Ok((false, folder.join("b (2).txt"))));
        for (n, pieces, expected) in [
            (3, vec![FIRST, BROKEN, BROKEN, BROKEN, BROKEN], "broke"),
            (4, vec![FIRST, last("cdef")], "longer"),
            (5, vec![(r#"{"error":"gone"}"#, "")], "not on the server"),
            (6, vec![FIRST], "was locked"),
        ] {
            let error = run(n, 0, pieces).0.unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 4);
    }
}
