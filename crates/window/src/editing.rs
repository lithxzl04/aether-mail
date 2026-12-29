//! Opens the text of a draft in the user's editor, in a terminal of its own (ADR-0031). The file is
//! in memory that is never swapped out, in a folder that other programs do not see. Whatever else
//! the editor writes for itself goes there too, and all of it is gone with the editor.
use crate::attaching::open;
use gtk4::glib;
use rustix::{
    mount::{MountFlags, mount},
    process::{Signal, set_parent_process_death_signal},
};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::Duration,
};

/// Not `.eml`, or Vim would break the lines at 72 characters.
const FILE: &str = "mail.txt";
/// Tried in this order if the user names none.
const TERMINALS: [&str; 3] = ["foot", "kitty", "alacritty"];
/// Lets Vim save after every change, so that a lock costs no more than in Aether's own field. An
/// `autocmd` does not start others, so what a plugin does when saving does not happen each time.
const AUTOSAVE: &str =
    "autocmd TextChanged,TextChangedI,TextChangedP,InsertLeave <buffer> silent! update";
/// A file that changed just now may be written still.
const SETTLED: Duration = Duration::from_millis(50);
/// More than the daemon takes, so that what is too long can be made shorter in the window.
const MOST: u64 = 4 << 20;

/// What is started, without the file.
#[derive(Debug, PartialEq)]
struct Plan {
    words: Vec<String>,
    name: String,
    saves: bool,
}

/// `var` reads the environment, and `there` says whether a program is installed.
fn plan(
    var: impl Fn(&str) -> Option<String>,
    there: impl Fn(&str) -> bool,
) -> Result<Plan, String> {
    // Words and no shell, so nothing in them can do anything else.
    let words = |name| {
        let words = var(name)?.split_whitespace().map(String::from).collect();
        Some(words).filter(|words: &Vec<String>| !words.is_empty())
    };
    let editor = words("VISUAL").or_else(|| words("EDITOR"));
    let mut editor = editor.ok_or("neither VISUAL nor EDITOR names one")?;
    let name = Path::new(&editor[0]).file_name();
    let name = name.map_or(editor[0].clone(), |name| name.to_string_lossy().into());
    let first = || TERMINALS.into_iter().find(|name| there(name));
    let terminal = words("TERMINAL").or_else(|| Some(vec![first()?.into()]));
    let mut all =
        terminal.ok_or("there is no terminal that Aether knows. TERMINAL can name one")?;
    for program in [&editor[0], &all[0]] {
        if !there(program) {
            return Err(format!("{program} is not installed"));
        }
    }
    let saves = matches!(&*name, "nvim" | "vim");
    if saves {
        editor.extend(["-c", AUTOSAVE].map(String::from));
    }
    if name == "vim" {
        // Its history would be in the home folder. Neovim keeps it where it is told to.
        editor.extend(["-i", "NONE"].map(String::from));
    }
    all.push("-e".into());
    all.extend(editor);
    Ok(Plan {
        words: all,
        name,
        saves,
    })
}

/// A folder of `ramfs`, which is never swapped out, in the mounts of this process (see `main`). So
/// only this process and those it starts have it, and it is gone with the last of them.
fn private() -> io::Result<&'static Path> {
    static ROOM: OnceLock<PathBuf> = OnceLock::new();
    if let Some(room) = ROOM.get() {
        return Ok(room);
    }
    let room = glib::user_runtime_dir().join("aether-editor");
    match fs::DirBuilder::new().mode(0o700).create(&room) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let flags = MountFlags::NOSUID | MountFlags::NODEV;
    mount("none", &room, "ramfs", flags, c"mode=0700")?;
    Ok(ROOM.get_or_init(|| room))
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        // An editor whose terminal is gone may write its last things for some milliseconds.
        for _ in 0..20 {
            match fs::remove_dir_all(&self.0) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {}
                _ => return,
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// An editor that is open. It ends when this is dropped, and with this process.
pub struct Editing {
    child: Child,
    folder: Folder,
    /// What the file was like when it was read last.
    seen: Option<[i64; 4]>,
    /// The file got an end of line that the text does not have.
    added: bool,
    pub name: String,
    /// Whether it saves every change by itself.
    pub saves: bool,
}

impl Editing {
    /// Opens the text in the editor that the user has chosen.
    pub fn begin(text: &str) -> io::Result<Self> {
        let there = |program: &str| glib::find_program_in_path(program).is_some();
        let plan = plan(|name| env::var(name).ok(), there).map_err(io::Error::other)?;
        Self::start(private()?, plan, text)
    }

    fn start(room: &Path, plan: Plan, text: &str) -> io::Result<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let folder = Folder(room.join(number.to_string()));
        let state = folder.0.join("state");
        for new in [&folder.0, &state] {
            fs::DirBuilder::new().mode(0o700).create(new)?;
        }
        let path = folder.0.join(FILE);
        let mut options = fs::OpenOptions::new();
        let mut file = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        // Editors add it when they save, which would be a change that nobody made.
        let added = !text.ends_with('\n');
        file.write_all(text.as_bytes())?;
        file.write_all(if added { b"\n" } else { b"" })?;
        let seen = Some(stamp(&file.metadata()?));
        let mut command = Command::new(&plan.words[0]);
        command
            .args(&plan.words[1..])
            .arg(&path)
            .stdin(Stdio::null());
        // Swap files, histories and the files between Vim and a filter. Settings and plugins are
        // in other folders, and stay.
        for name in ["XDG_STATE_HOME", "XDG_CACHE_HOME", "TMPDIR"] {
            command.env(name, &state);
        }
        // SAFETY: between fork and exec this makes one system call and touches no memory. The
        // signal comes when the thread ends that starts the editor, which is the main one.
        #[allow(unsafe_code)]
        unsafe {
            command.pre_exec(|| Ok(set_parent_process_death_signal(Some(Signal::KILL))?));
        }
        Ok(Self {
            child: command.spawn()?,
            folder,
            seen,
            added,
            name: plan.name,
            saves: plan.saves,
        })
    }

    /// What was saved since the last look, and how the editor ended if it did.
    pub fn look(&mut self) -> (Option<io::Result<String>>, Option<ExitStatus>) {
        // In this order, so that what it saved last is not missed.
        let over = self.child.try_wait().ok().flatten();
        (self.saved(over.is_some()), over)
    }

    /// What was saved since the last look. `last` if there may be no other one.
    pub fn saved(&mut self, last: bool) -> Option<io::Result<String>> {
        let found = open(&self.folder.0.join(FILE));
        let (file, about) = match found.and_then(|(file, _)| Ok((file.metadata()?, file))) {
            Ok((about, file)) => (file, about),
            // Some editors replace the file, and then it is missing for a moment.
            Err(_) if !last => return None,
            Err(error) => return Some(Err(error)),
        };
        let now = Some(stamp(&about));
        let fresh = || {
            about
                .modified()
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < SETTLED))
        };
        if now == self.seen || !last && fresh() {
            return None;
        }
        self.seen = now;
        Some(self.read(file))
    }

    fn read(&self, file: fs::File) -> io::Result<String> {
        let mut bytes = Vec::new();
        file.take(MOST + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MOST {
            return Err(io::Error::other("the text is too long"));
        }
        let text = String::from_utf8(bytes);
        let mut text = text.map_err(|_| io::Error::other("the text is not in UTF-8"))?;
        if self.added && text.ends_with('\n') {
            text.pop();
        }
        // The text field takes none.
        text.retain(|sign| sign != '\0');
        Ok(text)
    }
}

impl Drop for Editing {
    fn drop(&mut self) {
        // Without its terminal the editor ends too.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn stamp(about: &fs::Metadata) -> [i64; 4] {
    let (inode, size) = (about.ino() as i64, about.len() as i64);
    [inode, size, about.mtime(), about.mtime_nsec()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn planned(all: &[(&str, &str)], installed: &[&str]) -> Result<String, String> {
        let var = |name: &str| {
            all.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).into())
        };
        let plan = plan(var, |name| installed.contains(&name))?;
        assert_eq!(plan.saves, plan.words.iter().any(|word| word == AUTOSAVE));
        let words = plan.words.join(" ").replace(AUTOSAVE, "AUTOSAVE");
        Ok(format!("{}: {words}", plan.name))
    }

    #[test]
    fn the_user_chooses_the_editor_and_the_terminal() {
        let all = ["nvim", "vim", "nano", "/bin/hx", "foot", "kitty", "st"];
        let some = |vars: &[(&str, &str)]| planned(vars, &all).unwrap();
        assert_eq!(
            some(&[("VISUAL", "nvim"), ("EDITOR", "nano")]),
            "nvim: foot -e nvim -c AUTOSAVE"
        );
        assert_eq!(
            some(&[("VISUAL", " "), ("EDITOR", "nano -w")]),
            "nano: foot -e nano -w"
        );
        assert_eq!(
            some(&[("EDITOR", "vim"), ("TERMINAL", "st -f mono")]),
            "vim: st -f mono -e vim -c AUTOSAVE -i NONE"
        );
        assert_eq!(some(&[("EDITOR", "/bin/hx")]), "hx: foot -e /bin/hx");
        // Nothing here is for a shell.
        assert_eq!(
            some(&[("EDITOR", "nano ;x $(y)")]),
            "nano: foot -e nano ;x $(y)"
        );
        let not = |vars: &[(&str, &str)], there: &[&str]| planned(vars, there).unwrap_err();
        assert_eq!(not(&[], &all), "neither VISUAL nor EDITOR names one");
        assert_eq!(not(&[("EDITOR", "vi")], &all), "vi is not installed");
        assert!(not(&[("EDITOR", "nano")], &["nano"]).starts_with("there is no terminal"));
        let wrong = [("EDITOR", "nano"), ("TERMINAL", "x")];
        assert_eq!(not(&wrong, &all), "x is not installed");
        assert_eq!(
            planned(&wrong[..1], &["nano", "kitty"]).unwrap(),
            "nano: kitty -e nano"
        );
    }

    /// An invented editor, which finds its file in `$1`.
    fn editor(room: &Path, script: &str, text: &str) -> Editing {
        let words = ["sh", "-c", script, "editor"].map(String::from).into();
        let plan = Plan {
            words,
            name: "editor".into(),
            saves: false,
        };
        Editing::start(room, plan, text).unwrap()
    }

    /// Everything it saved until it ended, as far as somebody who looks often can see it.
    fn watch(mut editing: Editing) -> (Vec<Result<String, String>>, bool) {
        let (mut all, began) = (Vec::new(), Instant::now());
        loop {
            let (saved, over) = editing.look();
            all.extend(saved.map(|saved| saved.map_err(|error| error.to_string())));
            if let Some(over) = over {
                return (all, over.success());
            }
            assert!(began.elapsed() < Duration::from_secs(20), "it does not end");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn what_the_editor_saves_comes_back() {
        let room = tempfile::tempdir().unwrap();
        let run = |script: &str, text: &str| watch(editor(room.path(), script, text));
        let ok = |all: &[&str]| {
            all.iter()
                .map(|text| Ok((*text).into()))
                .collect::<Vec<_>>()
        };
        // Looked at, or saved without a change.
        assert_eq!(run("cat \"$1\" > /dev/null", "a"), (vec![], true));
        assert_eq!(run("echo a > \"$1\"", "a"), (ok(&["a"]), true));
        // Only an end of line that was not there before is taken away again.
        assert_eq!(
            run(
                "cat \"$1\" >> \"$1.2\"; echo ä >> \"$1.2\"; mv \"$1.2\" \"$1\"",
                "a\n"
            ),
            (ok(&["a\nä\n"]), true)
        );
        assert_eq!(
            run(
                "test \"$(wc -c < \"$1\")\" = 1 && printf 'b\\n\\n' > \"$1\"",
                ""
            ),
            (ok(&["b\n"]), true)
        );
        assert_eq!(run("printf 'a\\0b' > \"$1\"", ""), (ok(&["ab"]), true));
        // Seen while the editor is open, and after it crashed.
        let twice = "echo 1 > \"$1\"; sleep .4; echo 2 > \"$1\"; kill -9 $$";
        assert_eq!(run(twice, "0"), (ok(&["1", "2"]), false));
        assert_eq!(fs::read_dir(room.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_text_that_cannot_be_used_is_told() {
        let room = tempfile::tempdir().unwrap();
        let run = |script: &str| watch(editor(room.path(), script, "a"));
        let bad = |why: &str| vec![Err::<String, _>(why.to_owned())];
        assert_eq!(
            run("printf '\\377' > \"$1\""),
            (bad("the text is not in UTF-8"), true)
        );
        assert_eq!(
            run("head -c 10000000 /dev/zero > \"$1\""),
            (bad("the text is too long"), true)
        );
        assert_eq!(
            run("rm \"$1\"; mkdir \"$1\""),
            (bad("it is a folder"), true)
        );
        let (gone, _) = run("rm \"$1\"");
        assert!(matches!(&gone[..], [Err(_)]), "{gone:?}");
        assert_eq!(fs::read_dir(room.path()).unwrap().count(), 0);
    }

    #[test]
    fn nothing_stays_when_the_editor_is_ended() {
        let room = tempfile::tempdir().unwrap();
        let script = "echo $$ > \"$XDG_STATE_HOME/a\"; cp \"$1\" \"$XDG_CACHE_HOME/b\"; \
            cp \"$1\" \"$TMPDIR/c\"; echo now > \"$1\"; exec sleep 60";
        let mut editing = editor(room.path(), script, "secret");
        let began = Instant::now();
        let saved = loop {
            if let (Some(saved), None) = editing.look() {
                break saved.unwrap();
            }
            assert!(began.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(saved, "now");
        let state = editing.folder.0.join("state");
        assert_eq!(fs::read_dir(&state).unwrap().count(), 3);
        let mode = fs::metadata(&editing.folder.0).unwrap().mode();
        assert_eq!(mode & 0o777, 0o700);
        let process = fs::read_to_string(state.join("a")).unwrap();
        let process = Path::new("/proc").join(process.trim());
        assert!(process.exists());
        drop(editing);
        assert!(!process.exists());
        assert_eq!(fs::read_dir(room.path()).unwrap().count(), 0);
    }
}
