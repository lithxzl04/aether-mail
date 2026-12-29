//! Hands pictures to WebKit, which has no network. The daemon loads those from the internet
//! (ADR-0033), and attached ones come from the message itself.
use super::{Window, connect, elsewhere, patiently};
use aether_ipc::{File, Mail, PICTURE, Row, Stopper, picture_kind};
use gtk4::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};
use webkit6 as webkit;

/// Behind the end of a mail stands a picture with this name. WebKit asks for it once it has read
/// everything before it.
const END: &str = "end";
const AT_ONCE: usize = 6;
/// Of one mail, together with the attached ones.
const MOST: usize = 100;
const LARGEST: usize = 5 << 20;
const TOGETHER: usize = 25 << 20;
/// Of all mails since the last lock.
const KEPT: usize = 64 << 20;

/// What WebKit wants for one mail.
#[derive(Default)]
struct Wanted {
    waiting: RefCell<VecDeque<(webkit::URISchemeRequest, Row, String)>>,
    running: Cell<usize>,
    /// Ends those that are on their way.
    stops: RefCell<Vec<(String, Stopper)>>,
    files: Files,
    asked: Cell<usize>,
    size: Cell<usize>,
    over: Cell<bool>,
}

/// The files of the message, once one of its pictures asked for them.
type Files = Arc<Mutex<Option<Vec<File>>>>;

#[derive(Default)]
pub(super) struct Pictures {
    wanted: RefCell<Rc<Wanted>>,
    kept: RefCell<VecDeque<(Row, String, glib::Bytes)>>,
}

impl Wanted {
    async fn load(&self, row: &Row, address: &str) -> Option<Vec<u8>> {
        let (mut mail, stop) = connect().await.ok()?;
        if self.over.get() {
            return None;
        }
        self.stops.borrow_mut().push((address.to_owned(), stop));
        let (row, files, name) = (row.clone(), self.files.clone(), address.to_owned());
        let picture = elsewhere(move || load(&mut mail, &row, &files, &name)).await;
        // Two of the same are the same to stop.
        self.stops.borrow_mut().retain(|(name, _)| name != address);
        picture
    }
}

impl Pictures {
    /// Gives up what is not here yet, and says whether there was something.
    pub(super) fn end(&self) -> bool {
        let wanted = self.wanted.borrow().clone();
        wanted.over.set(true);
        let waiting = wanted.waiting.take();
        for (request, ..) in &waiting {
            refuse(request);
        }
        wanted.stops.take();
        !waiting.is_empty() || wanted.running.get() > 0
    }

    /// Another mail comes, or the same one again.
    pub(super) fn begin(&self) {
        self.end();
        self.wanted.take();
    }

    /// Drops all pictures at a lock.
    pub(super) fn forget(&self) {
        self.end();
        self.kept.take();
    }

    fn keep(&self, row: Row, address: String, picture: glib::Bytes) {
        let mut kept = self.kept.borrow_mut();
        kept.push_back((row, address, picture));
        let mut size: usize = kept.iter().map(|(.., picture)| picture.len()).sum();
        while size > KEPT {
            size -= kept.pop_front().map_or(size, |(.., picture)| picture.len());
        }
    }
}

fn refuse(request: &webkit::URISchemeRequest) {
    let mut error = glib::Error::new(gio::IOErrorEnum::NotFound, "no picture");
    request.finish_error(&mut error);
}

fn give(request: &webkit::URISchemeRequest, picture: &glib::Bytes) {
    let stream = gio::MemoryInputStream::from_bytes(picture);
    request.finish(&stream, picture.len() as i64, picture_kind(picture));
}

/// The Content-ID in an address, which starts with `cid:`.
fn identifier(uri: &str) -> Option<String> {
    let (scheme, encoded) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("cid") || encoded.is_empty() || encoded.len() > 3 * 512 {
        return None;
    }
    let mut id = String::new();
    let mut bytes = encoded.bytes();
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            byte
        };
        if !byte.is_ascii_graphic() || matches!(byte, b'<' | b'>') || id.len() == 512 {
            return None;
        }
        id.push(char::from(byte));
    }
    Some(id)
}

/// Attached to the message under this name, if only one file has it.
fn attached(mail: &mut Mail, row: &Row, files: &Files, id: &str) -> Option<Vec<u8>> {
    let file = {
        // Several pictures wait here for one answer.
        let mut files = files.lock().unwrap_or_else(PoisonError::into_inner);
        if files.is_none() {
            *files = patiently(|| mail.inline_files(row)).ok()?;
        }
        let named = files.iter().flatten();
        let mut named = named.filter(|file| file.cid.as_deref() == Some(id));
        let file = named.next()?;
        if named.next().is_some() {
            return None;
        }
        file.clone()
    };
    if file
        .attachment
        .size
        .is_some_and(|size| size > LARGEST as u64)
    {
        return None;
    }
    let (mut picture, mut from) = (Vec::new(), 0);
    loop {
        let piece = patiently(|| mail.piece(row, &file, from)).ok()?;
        picture.extend_from_slice(&piece.bytes);
        if piece.damaged || picture.len() > LARGEST {
            return None;
        }
        // Or it would never end.
        match piece.next {
            Some(next) if next > from => from = next,
            Some(_) => return None,
            None => return Some(picture),
        }
    }
}

fn load(mail: &mut Mail, row: &Row, files: &Files, address: &str) -> Option<Vec<u8>> {
    let picture = match address.parse() {
        Ok(number) => mail.picture(row.id, number).ok()?,
        Err(_) => attached(mail, row, files, &identifier(address)?)?,
    };
    (picture.len() <= LARGEST && picture_kind(&picture).is_some()).then_some(picture)
}

/// The HTML with its end marked, and with names for its pictures that no other mail has. WebKit
/// would show those of an earlier mail again under the same name.
pub(super) fn named(html: &str, load: u32) -> String {
    let html = html.replace(&format!("{PICTURE}:"), &format!("{PICTURE}:{load}/"));
    let end =
        format!("<img src=\"{PICTURE}:{load}/{END}\" alt=\"\" style=\"display:none!important\">");
    html + &end
}

impl Window {
    /// WebKit wants a picture for the mail, or says that it has read all of it.
    pub(super) fn provide(self: &Rc<Self>, request: &webkit::URISchemeRequest) {
        let name = request.uri().and_then(|name| {
            let (load, name) = name.split_once(':')?.1.split_once('/')?;
            // One of an earlier mail can still come.
            (load.parse() == Ok(self.loads.get())).then(|| name.to_owned())
        });
        let Some(address) = name else {
            return refuse(request);
        };
        if address == END {
            refuse(request);
            return self.has_read();
        }
        let row = self.drawn.borrow().as_ref().map(|(row, _)| row.clone());
        let wanted = self.pictures.wanted.borrow().clone();
        let Some(row) = row.filter(|_| !wanted.over.get()) else {
            return refuse(request);
        };
        let kept = self.pictures.kept.borrow();
        let kept = kept
            .iter()
            .find(|(of, name, _)| of.is(&row) && *name == address);
        if let Some((.., picture)) = kept {
            return give(request, picture);
        }
        wanted.asked.set(wanted.asked.get() + 1);
        if wanted.asked.get() > MOST {
            return refuse(request);
        }
        let mut waiting = wanted.waiting.borrow_mut();
        waiting.push_back((request.clone(), row, address));
        drop(waiting);
        self.supply(&wanted);
    }

    fn supply(self: &Rc<Self>, wanted: &Rc<Wanted>) {
        // Each has its own connection, so the slow ones do not hold up the others.
        while wanted.running.get() < AT_ONCE {
            let Some((request, row, address)) = wanted.waiting.borrow_mut().pop_front() else {
                return;
            };
            if wanted.size.get() > TOGETHER {
                refuse(&request);
                continue;
            }
            wanted.running.set(wanted.running.get() + 1);
            let (this, wanted) = (Rc::downgrade(self), wanted.clone());
            glib::spawn_future_local(async move {
                let picture = wanted.load(&row, &address).await;
                wanted.running.set(wanted.running.get() - 1);
                let this = this.upgrade().filter(|_| !wanted.over.get());
                if let (Some(this), Some(picture)) = (&this, picture) {
                    let picture = glib::Bytes::from_owned(picture);
                    wanted.size.set(wanted.size.get() + picture.len());
                    give(&request, &picture);
                    this.pictures.keep(row, address, picture);
                } else {
                    refuse(&request);
                }
                if let Some(this) = this {
                    this.supply(&wanted);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::identifier;

    #[test]
    fn cid_decodes_once_and_preserves_case() {
        assert_eq!(
            identifier("CID:Picture%2F%2520@example.test").as_deref(),
            Some("Picture/%20@example.test")
        );
        for invalid in [
            "cid:",
            "https://x.example/x",
            "cid:%20",
            "cid:%00",
            "cid:%3cabc",
            "cid:%A",
            "cid:%ZZ",
        ] {
            assert_eq!(identifier(invalid), None, "{invalid}");
        }
        assert!(identifier(&format!("cid:{}", "a".repeat(513))).is_none());
    }
}
