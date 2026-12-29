//! Applies a temporary stylesheet to preview small attachments in the offline reader.
use super::{Window, connect, elsewhere, patiently, why};
use aether_ipc::{File, Mail, Piece, Row, Stopper};
use gtk4::{glib, prelude::*};
use std::{cell::RefCell, fmt::Write, rc::Rc, time::Duration};
use webkit6::{self as webkit, prelude::*};

const PARTS: usize = 4;
const REFERENCES: usize = 16;
const BYTES: usize = 1000 * 1024;
const DEADLINE: Duration = Duration::from_secs(25);

#[derive(Default)]
pub(super) struct Preview {
    stop: RefCell<Option<Stopper>>,
    style: RefCell<Option<webkit::UserStyleSheet>>,
}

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

fn references(html: &str) -> impl Iterator<Item = (&str, String)> {
    // A bounded hint only. WebKit's selector matches the actual img src in the parsed document.
    html.split(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
        .filter_map(|token| {
            let uri = token
                .split_once('=')
                .filter(|(attr, _)| attr.eq_ignore_ascii_case("src"))
                .map_or(token, |(_, uri)| uri);
            Some((uri, identifier(uri)?))
        })
}

fn find(files: &[File], id: &str) -> Option<usize> {
    let mut found = files
        .iter()
        .enumerate()
        .filter(|(_, file)| file.cid.as_deref() == Some(id));
    let (index, _) = found.next()?;
    found.next().is_none().then_some(index)
}

fn kind(file: &File) -> Option<(&'static str, &'static [u8])> {
    if file.attachment.kind.eq_ignore_ascii_case("image/png") {
        Some(("image/png", b"\x89PNG\r\n\x1a\n"))
    } else if file.attachment.kind.eq_ignore_ascii_case("image/jpeg") {
        Some(("image/jpeg", b"\xff\xd8\xff"))
    } else {
        None
    }
}

fn valid(file: &File, piece: &Piece, prefix: &[u8]) -> bool {
    let size = piece.bytes.len() as u64;
    piece.next.is_none()
        && !piece.damaged
        && piece.bytes.len() <= BYTES
        && size <= file.most
        && file.attachment.size.is_none_or(|expected| size == expected)
        && piece.bytes.starts_with(prefix)
}

fn selector(css: &mut String, uri: &str) {
    css.push_str("img[src=\"");
    for c in uri.bytes() {
        let _ = write!(css, "\\{c:x} ");
    }
    css.push_str("\"]");
}

fn stylesheet(mail: &mut Mail, row: &Row, html: &str) -> Result<(String, bool), String> {
    let files = patiently(|| mail.inline_files(row))
        .map_err(|err| format!("Attached images cannot be loaded: {}", why(&err)))?
        .ok_or_else(|| "Attached images need the updated Aether daemon".to_owned())?;

    let mut jobs: Vec<(usize, Vec<&str>)> = Vec::new();
    let mut missed = false;
    for (uri, id) in references(html) {
        let Some(index) = find(&files, &id) else {
            missed = true;
            continue;
        };
        if let Some((_, selectors)) = jobs.iter_mut().find(|(other, _)| *other == index) {
            if selectors.len() < REFERENCES && !selectors.contains(&uri) {
                selectors.push(uri);
            }
        } else if jobs.len() < PARTS {
            jobs.push((index, vec![uri]));
        } else {
            missed = true;
        }
    }

    let mut css = String::new();
    for (index, selectors) in jobs {
        let file = &files[index];
        let Some((mime, prefix)) =
            kind(file).filter(|_| file.attachment.size.is_none_or(|size| size <= BYTES as u64))
        else {
            missed = true;
            continue;
        };
        let piece = match mail.piece(row, file, 0) {
            Ok(piece) => piece,
            Err(_) => {
                missed = true;
                break;
            }
        };
        if !valid(file, &piece, prefix) {
            missed = true;
            continue;
        }
        for (i, uri) in selectors.into_iter().enumerate() {
            if i != 0 {
                css.push(',');
            }
            selector(&mut css, uri);
        }
        let _ = writeln!(
            css,
            "{{content:url(\"data:{mime};base64,{}\") !important;}}",
            glib::base64_encode(&piece.bytes)
        );
    }
    Ok((css, missed))
}

impl Window {
    fn inline_row(&self) -> Option<Row> {
        if !self.formatted.get() || self.preview.borrow().is_some() {
            return None;
        }
        let drawn = self.drawn.borrow();
        let (origin, text) = drawn.as_ref()?;
        let (row, _) = self.current()?;
        (self.open.get() == Some(row.id)
            && row.is(origin)
            && text
                .as_bytes()
                .windows(4)
                .any(|text| text.eq_ignore_ascii_case(b"cid:")))
        .then_some(row)
    }

    pub(super) fn offers_inline(&self) -> bool {
        self.inline_row().is_some()
    }

    pub(super) fn end_inline(&self, redraw: bool) {
        let Some(preview) = self.preview.take() else {
            return;
        };
        preview.stop.take();
        if let Some(style) = preview.style.take()
            && let Some(canvas) = &*self.canvas.borrow()
            && let Some(manager) = canvas.user_content_manager()
        {
            manager.remove_style_sheet(&style);
            if redraw && let Some((_, html)) = self.drawn.borrow().as_ref() {
                canvas.load_html(html, None);
            }
        }
    }

    fn has_preview(&self, preview: &Preview) -> bool {
        self.preview
            .borrow()
            .as_deref()
            .is_some_and(|now| std::ptr::eq(now, preview))
    }

    pub fn show_inline(self: &Rc<Self>) {
        if self.place() != Some(super::Place::Message) {
            return;
        }
        let Some(row) = self.inline_row() else { return };
        let Some(html) = self.drawn.borrow().as_ref().map(|(_, text)| text.clone()) else {
            return;
        };
        let (Some(canvas), preview) = (self.canvas.borrow().clone(), Rc::new(Preview::default()))
        else {
            return;
        };
        let canvas = canvas.downgrade();
        self.preview.replace(Some(preview.clone()));
        self.say("Loading attached images…");
        let (window, timed) = (Rc::downgrade(self), Rc::downgrade(&preview));
        glib::timeout_add_local_once(DEADLINE, move || {
            if let (Some(window), Some(preview)) = (window.upgrade(), timed.upgrade())
                && window.has_preview(&preview)
                && preview.style.borrow().is_none()
            {
                window.end_inline(false);
                window.say("Attached images took too long to load");
            }
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let connection = connect().await;
            let Some(this) = weak.upgrade().filter(|this| this.has_preview(&preview)) else {
                return;
            };
            let (mut mail, stop) = match connection {
                Ok(connection) => connection,
                Err(err) => {
                    this.end_inline(false);
                    return this.say(&format!("Attached images cannot be loaded: {}", why(&err)));
                }
            };
            preview.stop.replace(Some(stop));
            drop(this);
            let answer = elsewhere(move || {
                let answer = stylesheet(&mut mail, &row, &html);
                (answer, row, html)
            })
            .await;
            let Some(this) = weak.upgrade().filter(|this| this.has_preview(&preview)) else {
                return;
            };
            let (answer, row, html) = answer;
            if !this.current().is_some_and(|(now, _)| now.is(&row)) {
                this.end_inline(false);
                return;
            }
            preview.stop.take();
            match answer {
                Ok((css, missed)) if !css.is_empty() => {
                    let Some((canvas, manager)) = canvas.upgrade().and_then(|view| {
                        view.user_content_manager().map(|manager| (view, manager))
                    }) else {
                        this.end_inline(false);
                        return this.say("Attached images cannot be shown safely");
                    };
                    let style = webkit::UserStyleSheet::new(
                        &css,
                        webkit::UserContentInjectedFrames::TopFrame,
                        webkit::UserStyleLevel::User,
                        &[],
                        &[],
                    );
                    manager.add_style_sheet(&style);
                    preview.style.replace(Some(style));
                    this.load_html(&canvas, row.id, &html, true);
                    this.say(if missed {
                        "Some attached images could not be shown"
                    } else {
                        "Attached images loaded"
                    });
                }
                Ok(_) => {
                    this.end_inline(false);
                    this.say("No supported images could be shown");
                }
                Err(problem) => {
                    this.end_inline(false);
                    this.say(&problem);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{identifier, references, selector};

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

    #[test]
    fn selectors_bind_to_original_image_urls_without_interpreting_them_as_css() {
        let html = "<img src=cid:a%40x><img SRC='CID:a@x'><img src='https://example.test/x'>";
        let found: Vec<_> = references(html).collect();
        assert_eq!(
            found,
            [("cid:a%40x", "a@x".into()), ("CID:a@x", "a@x".into())]
        );
        let mut css = String::new();
        selector(&mut css, "cid:x\"]}");
        assert_eq!(css, "img[src=\"\\63 \\69 \\64 \\3a \\78 \\22 \\5d \\7d \"]");
    }
}
