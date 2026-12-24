//! The page where a mail is written, and how it is stored and sent (ADR-0026).
use super::{Shared, Undo, Window, ask, label};
use crate::command::Place;
use aether_ipc::{Account, Kept, Mail, Reply, Row, Saved, Sent, TOO_LARGE, Typed};
use gtk4::{self as gtk, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    io,
    rc::Rc,
    time::{Duration, Instant},
};

/// A lock or a crash costs at most what was typed within this time.
const SOON: Duration = Duration::from_secs(1);
/// How long a reply waits for what the server knows about the message that it answers.
const PATIENCE: Duration = Duration::from_secs(3);

pub struct Writing {
    pub page: gtk::Box,
    /// The addresses to write from, and the accounts in the same order.
    from: gtk::DropDown,
    accounts: RefCell<Vec<Account>>,
    to: gtk::Entry,
    cc: gtk::Entry,
    bcc: gtk::Entry,
    subject: gtk::Entry,
    /// What the user has to know about this reply.
    about: gtk::Label,
    text: gtk::TextView,
    /// Whether everything is stored.
    state: gtk::Label,
    /// The message that it answers, and its conversation.
    thread: RefCell<(String, String)>,
    kept: Cell<Option<Kept>>,
    /// Something was typed that is not stored.
    changed: Cell<bool>,
    /// It is stored soon.
    soon: Cell<bool>,
    storing: Cell<bool>,
    /// Counts what was opened, so that a late answer does not hit the next draft.
    opened: Cell<u32>,
    /// Whether the fields are being filled, which is no typing.
    filling: Cell<bool>,
    /// The page to go back to.
    before: Cell<Option<Place>>,
    /// The window was closed once although the draft could not be stored.
    pub closing: Cell<bool>,
}

/// What the page can show.
struct Begun {
    accounts: Vec<Account>,
    typed: Typed,
    kept: Option<Kept>,
}

/// The beginning of an answer to exactly this message, because its number can be another one's now.
fn answer(mail: &mut Mail, row: &Row, to: Reply) -> io::Result<Option<(Typed, bool)>> {
    let same = mail.rows(&[row.id])?.pop().filter(|now| now.is(row));
    same.map_or(Ok(None), |row| mail.reply(row.id, to))
}

impl Writing {
    pub fn new() -> Self {
        let new = Self {
            page: gtk::Box::new(gtk::Orientation::Vertical, 0),
            from: gtk::DropDown::from_strings(&[]),
            accounts: RefCell::default(),
            to: gtk::Entry::new(),
            cc: gtk::Entry::new(),
            bcc: gtk::Entry::new(),
            subject: gtk::Entry::new(),
            about: gtk::Label::builder()
                .css_classes(["about"])
                .wrap(true)
                .xalign(0.0)
                .visible(false)
                .build(),
            text: gtk::TextView::builder()
                // It leads to the next field, as everywhere else.
                .accepts_tab(false)
                .wrap_mode(gtk::WrapMode::WordChar)
                .build(),
            state: label("quiet"),
            thread: RefCell::default(),
            kept: Cell::new(None),
            changed: Cell::new(false),
            soon: Cell::new(false),
            storing: Cell::new(false),
            opened: Cell::new(0),
            filling: Cell::new(false),
            before: Cell::new(None),
            closing: Cell::new(false),
        };
        let fields = gtk::Grid::builder()
            .row_spacing(6)
            .column_spacing(12)
            .css_classes(["header"])
            .build();
        let lines: [(&str, &gtk::Widget); 5] = [
            ("From", new.from.upcast_ref()),
            ("To", new.to.upcast_ref()),
            ("Cc", new.cc.upcast_ref()),
            ("Bcc", new.bcc.upcast_ref()),
            ("Subject", new.subject.upcast_ref()),
        ];
        for (at, (name, widget)) in (0..).zip(lines) {
            let left = gtk::Label::builder().label(name).xalign(0.0).build();
            let named = gtk::accessible::Relation::LabelledBy(&[left.upcast_ref()]);
            widget.update_relation(&[named]);
            widget.set_hexpand(true);
            fields.attach(&left, 0, at, 1, 1);
            fields.attach(widget, 1, at, 1, 1);
        }
        fields.attach(&new.state, 1, 5, 1, 1);
        new.text
            .update_property(&[gtk::accessible::Property::Label("Text")]);
        let scrolled = gtk::ScrolledWindow::builder().vexpand(true);
        new.page.append(&fields);
        new.page.append(&new.about);
        new.page.append(&scrolled.child(&new.text).build());
        new
    }

    fn entries(&self) -> [&gtk::Entry; 4] {
        [&self.to, &self.cc, &self.bcc, &self.subject]
    }

    pub fn connect(&self, window: &Rc<Window>) {
        for entry in self.entries() {
            let weak = Rc::downgrade(window);
            entry.connect_changed(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.typed();
                }
            });
        }
        let weak = Rc::downgrade(window);
        self.from.connect_selected_notify(move |_| {
            if let Some(this) = weak.upgrade() {
                this.typed();
            }
        });
    }

    fn typed(&self) -> Typed {
        let [to, cc, bcc, subject] = self.entries().map(|entry| entry.text().to_string());
        let buffer = self.text.buffer();
        let (start, end) = buffer.bounds();
        let (answers, references) = self.thread.borrow().clone();
        let account = self.accounts.borrow();
        let account = account.get(self.from.selected() as usize);
        Typed {
            account: account.map_or(0, |account| account.id),
            to,
            cc,
            bcc,
            subject,
            body: buffer.text(&start, &end, true).into(),
            answers,
            references,
        }
    }

    /// Drops everything that was typed.
    pub fn clear(&self) {
        self.fill(None, &Typed::default());
        self.accounts.take();
        self.from.set_model(None::<&gtk::StringList>);
        self.before.take();
    }

    fn fill(&self, kept: Option<Kept>, typed: &Typed) {
        self.filling.set(true);
        self.opened.set(self.opened.get().wrapping_add(1));
        self.kept.set(kept);
        self.changed.set(false);
        self.closing.set(false);
        let texts = [&typed.to, &typed.cc, &typed.bcc, &typed.subject];
        for (entry, text) in self.entries().into_iter().zip(texts) {
            // Or it could undo what belongs to another mail.
            entry.set_enable_undo(false);
            entry.set_text(text);
            entry.set_enable_undo(true);
        }
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_enable_undo(false);
        buffer.set_text(&typed.body);
        buffer.set_enable_undo(true);
        buffer.place_cursor(&buffer.start_iter());
        self.text.set_buffer(Some(&buffer));
        let thread = (typed.answers.clone(), typed.references.clone());
        self.thread.replace(thread);
        self.state
            .set_text(if kept.is_some() { "saved" } else { "" });
        self.state.remove_css_class("error");
        self.about.set_visible(false);
        self.filling.set(false);
    }

    fn explain(&self, about: &str) {
        self.about.set_text(about);
        self.about.set_visible(!about.is_empty());
    }

    /// Whether there is something to lose.
    pub fn unsaved(&self) -> bool {
        self.changed.get() || self.storing.get()
    }
}

impl Window {
    /// Something was typed. It is stored within a second, whether more follows or not.
    fn typed(self: &Rc<Self>) {
        let page = &self.writing;
        if page.filling.get() {
            return;
        }
        page.changed.set(true);
        page.closing.set(false);
        page.state.remove_css_class("error");
        page.state.set_text("not saved yet");
        if !page.soon.replace(true) {
            let this = self.clone();
            glib::spawn_future_local(async move {
                glib::timeout_future(SOON).await;
                this.writing.soon.set(false);
                this.store_draft().await;
            });
        }
    }

    /// Stores what was typed. False if that is not possible, which the page then says.
    pub async fn store_draft(&self) -> bool {
        let page = &self.writing;
        let opened = page.opened.get();
        while page.storing.replace(true) {
            glib::timeout_future(Duration::from_millis(5)).await;
        }
        let stored = self.store_now(opened).await;
        page.storing.set(false);
        stored
    }

    async fn store_now(&self, opened: u32) -> bool {
        let page = &self.writing;
        if page.opened.get() != opened || !page.changed.get() {
            return true;
        }
        let Some(mail) = self.mail.borrow().clone() else {
            return false;
        };
        page.changed.set(false);
        let (over, typed) = (page.kept.get(), page.typed());
        let answer = ask(&mail, move |mail| mail.save(over, &typed)).await;
        if page.opened.get() != opened {
            return answer.is_ok();
        }
        match answer {
            Ok(kept) => {
                page.kept.set(Some(kept));
                if !page.changed.get() {
                    page.state.set_text("saved");
                }
                true
            }
            Err(error) => {
                page.changed.set(true);
                let why = match error.to_string() {
                    why if why == TOO_LARGE => "the text is too long".into(),
                    why => why,
                };
                let problem = format!("This draft is not saved: {why}");
                page.state.add_css_class("error");
                page.state.set_text(&problem);
                self.announce(&problem);
                false
            }
        }
    }

    /// Shows a draft or the beginning of one.
    fn open_writing(self: &Rc<Self>, begun: Begun, about: &str) {
        let Begun {
            accounts,
            typed,
            kept,
        } = begun;
        if accounts.is_empty() {
            return self.say("There is no account to write with. Add one on the page with them.");
        }
        let page = &self.writing;
        let before = self.place();
        let addresses: Vec<_> = accounts.iter().map(|one| &*one.address).collect();
        let addresses = gtk::StringList::new(&addresses);
        let at = accounts.iter().position(|one| one.id == typed.account);
        page.filling.set(true);
        page.from.set_model(Some(&addresses));
        page.from.set_selected(at.unwrap_or(0) as u32);
        page.accounts.replace(accounts);
        page.fill(kept, &typed);
        page.explain(about);
        page.before.set(before);
        let weak = Rc::downgrade(self);
        page.text.buffer().connect_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.typed();
            }
        });
        self.turn_to("write");
        match typed.to.is_empty() {
            true => page.to.grab_focus(),
            false => page.text.grab_focus(),
        };
    }

    /// Begins a new mail, from the account whose mail is on the screen.
    pub fn write(self: &Rc<Self>) {
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        let (this, before) = (self.clone(), self.place());
        let account = self.current().map(|(row, _)| row.account);
        glib::spawn_future_local(async move {
            let answer = ask(&mail, Mail::mailboxes).await;
            // Meanwhile it may have been locked, or another page opened.
            if !this.is_current(&mail) || this.place() != before {
                return;
            }
            match answer {
                Ok(all) => {
                    let typed = Typed {
                        account: account.unwrap_or(0),
                        ..Typed::default()
                    };
                    let begun = Begun {
                        accounts: all.accounts,
                        typed,
                        kept: None,
                    };
                    this.open_writing(begun, "");
                }
                Err(error) => this.say(&format!("No mail can be written: {error}")),
            }
        });
    }

    /// Begins an answer to the open or the selected message.
    pub fn answer(self: &Rc<Self>, to: Reply) {
        let Some((row, mail)) = self.current() else {
            return;
        };
        let (this, before) = (self.clone(), self.place());
        glib::spawn_future_local(async move {
            let answer = this.ask_answer(&mail, &row, to).await;
            if !this.is_current(&mail) || this.place() != before {
                return;
            }
            match answer {
                Ok(Some((begun, known))) => this.open_writing(
                    begun,
                    match (to, known) {
                        (Reply::Forward, true) => "Attachments are not forwarded yet.",
                        (Reply::Forward, false) => {
                            "Not all of this message is here, so some of it is missing below. \
                            Attachments are not forwarded yet."
                        }
                        (_, true) => "",
                        (_, false) => {
                            "Aether could not ask the server about this message. The reply goes \
                            to its sender, and may stand outside the conversation."
                        }
                    },
                ),
                Ok(None) => this.say("This message is gone"),
                Err(error) => this.say(&format!("No reply can be written: {error}")),
            }
        });
    }

    /// Also says whether everything is known that the answer needs. If not, the server is asked.
    async fn ask_answer(
        self: &Rc<Self>,
        mail: &Shared,
        row: &Row,
        to: Reply,
    ) -> io::Result<Option<(Begun, bool)>> {
        let look = || {
            let row = row.clone();
            ask(mail, move |mail| answer(mail, &row, to))
        };
        let mut found = look().await?;
        if matches!(found, Some((_, false))) {
            self.say("Asking the server about this message");
            let asked = row.clone();
            ask(mail, move |mail| mail.fetch(&asked)).await?;
            let until = Instant::now() + PATIENCE;
            while matches!(found, Some((_, false))) && Instant::now() < until {
                glib::timeout_future(Duration::from_millis(100)).await;
                found = look().await?;
            }
        }
        let Some((typed, known)) = found else {
            return Ok(None);
        };
        let begun = Begun {
            accounts: ask(mail, Mail::mailboxes).await?.accounts,
            typed,
            kept: None,
        };
        Ok(Some((begun, known)))
    }

    /// Goes on with a stored draft.
    pub fn open_draft(self: &Rc<Self>, draft: i64, about: &'static str) {
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        let (this, before) = (self.clone(), self.place());
        glib::spawn_future_local(async move {
            let question =
                move |mail: &mut Mail| Ok::<_, io::Error>((mail.draft(draft)?, mail.mailboxes()?));
            let answer = ask(&mail, question).await;
            if !this.is_current(&mail) || this.place() != before {
                return;
            }
            match answer {
                Ok((Some(Saved { kept, typed, .. }), all)) => {
                    let begun = Begun {
                        accounts: all.accounts,
                        typed,
                        kept: Some(kept),
                    };
                    this.open_writing(begun, about);
                }
                Ok((None, _)) => this.say("This draft is gone"),
                Err(error) => this.say(&format!("The draft cannot be shown: {error}")),
            }
        });
    }

    /// Back to the page before. The draft stays, unless there is nothing in it.
    pub fn leave_writing(self: &Rc<Self>) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            if !this.store_draft().await || this.place() != Some(Place::Write) {
                return;
            }
            let page = &this.writing;
            let typed = page.typed();
            let texts = [
                &typed.to,
                &typed.cc,
                &typed.bcc,
                &typed.subject,
                &typed.body,
            ];
            let blank = texts.into_iter().all(|text| text.trim().is_empty());
            let (kept, mail) = (page.kept.get(), this.mail.borrow().clone());
            this.close_writing();
            match (kept, mail) {
                (Some(kept), Some(mail)) if blank => {
                    // If this fails, an empty draft stays.
                    let _ = ask(&mail, move |mail| mail.discard(kept.draft, true)).await;
                }
                (Some(_), _) => this.say("The draft is kept"),
                _ => {}
            }
        });
    }

    /// Stores the draft before the window closes. True if the window has to wait for that.
    pub fn stores_first(self: &Rc<Self>) -> bool {
        let page = &self.writing;
        if !page.unsaved() || page.closing.get() {
            return false;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let stored = this.store_draft().await;
            this.writing.closing.set(true);
            match stored {
                true => this.window.close(),
                false => this.say("This draft is not saved. Close the window again to lose it."),
            }
        });
        true
    }

    fn close_writing(self: &Rc<Self>) {
        let before = self.writing.before.get();
        self.writing.clear();
        match before {
            Some(Place::Message) => {
                self.show_open();
            }
            Some(Place::Drafts) => self.show_drafts(),
            Some(Place::Outbox) => self.show_outbox(),
            _ => {
                self.turn_to("list");
                self.go(0);
            }
        }
    }

    /// Throws away what is being written.
    pub fn throw_writing(self: &Rc<Self>) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            // So that it can be brought back.
            this.store_draft().await;
            let (kept, mail) = (this.writing.kept.get(), this.mail.borrow().clone());
            if let (Some(kept), Some(mail)) = (kept, mail) {
                let answer = ask(&mail, move |mail| mail.discard(kept.draft, true)).await;
                if !this.is_current(&mail) || this.place() != Some(Place::Write) {
                    return;
                }
                if let Err(error) = answer {
                    return this.say(&format!("The draft is not thrown away: {error}"));
                }
                this.moved.borrow_mut().push(Undo::Thrown(kept.draft));
                this.close_writing();
                this.say("Thrown away. Press z to undo.");
            } else if this.place() == Some(Place::Write) {
                this.close_writing();
            }
        });
    }

    pub fn send(self: &Rc<Self>) {
        let (page, Some(mail)) = (&self.writing, self.mail.borrow().clone()) else {
            return;
        };
        if !page.page.is_sensitive() {
            return;
        }
        // A reply can be sent without a change to it.
        page.changed
            .set(page.changed.get() || page.kept.get().is_none());
        let focused = gtk::prelude::GtkWindowExt::focus(&self.window);
        // GTK complains if a field that has the focus is switched off.
        gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        page.page.set_sensitive(false);
        let this = self.clone();
        glib::spawn_future_local(async move {
            let page = &this.writing;
            let stored = this.store_draft().await;
            let answer = match page.kept.get() {
                Some(kept) if stored => Some((kept, ask(&mail, move |mail| mail.send(kept)).await)),
                // The page says why.
                _ => None,
            };
            page.page.set_sensitive(true);
            if !this.is_current(&mail) || this.place() != Some(Place::Write) {
                return;
            }
            let mut at = focused.unwrap_or(page.text.clone().upcast());
            let problem = match answer {
                None => None,
                Some((kept, Ok(Sent::Queued))) => {
                    this.moved.borrow_mut().push(Undo::Sent(kept.draft));
                    this.close_writing();
                    return this.say("It is sent in 10 seconds. Press z to take it back.");
                }
                Some((_, Ok(Sent::Changed))) => {
                    // The next time it is stored as one of its own.
                    page.kept.set(None);
                    Some(
                        "This draft was changed or sent in another window. Send again to send \
                        what is here."
                            .into(),
                    )
                }
                Some((_, Ok(Sent::Address(wrong)))) => {
                    let mut fields = page.entries().into_iter();
                    let field = fields.find(|field| field.text().contains(&*wrong));
                    at = field.unwrap_or(&page.to).clone().upcast();
                    Some(format!("Not sent, because this is no address: {wrong}"))
                }
                Some((_, Ok(Sent::Nobody))) => {
                    at = page.to.clone().upcast();
                    Some("Not sent, because there is no recipient".into())
                }
                Some((_, Ok(Sent::File))) => {
                    Some("Not sent, because a file is not completely here".into())
                }
                Some((_, Ok(Sent::TooLarge))) => {
                    Some("Not sent, because it is too large or has too many recipients".into())
                }
                Some((_, Ok(Sent::Other))) => Some("Not sent, because it cannot be built".into()),
                Some((_, Err(error))) => Some(format!("Not sent: {error}")),
            };
            at.grab_focus();
            if let Some(problem) = problem {
                this.say(&problem);
            }
        });
    }
}
