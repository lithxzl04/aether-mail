//! The page where a mail is written, and how it is stored and sent (ADR-0026).
use super::{Shared, Undo, Window, ask, connect, elsewhere, label, picker};
use crate::{
    attaching::{self, Far, MOST, Source},
    command::Place,
    editing::Editing,
    saving::{self, patiently},
};
use aether_ipc::{
    Account, Attached, Kept, Mail, Reply, Row, Saved, Sent, State, Stopper, TOO_LARGE, Typed,
};
use gtk4::{self as gtk, gdk, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    io,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

/// A lock or a crash costs at most what was typed within this time.
const SOON: Duration = Duration::from_secs(1);
/// How long a reply waits for what the server knows about the message that it answers.
const PATIENCE: Duration = Duration::from_secs(3);
/// How often the window looks at what an editor saved. It adds to what a lock costs.
const LOOK: Duration = Duration::from_millis(250);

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
    /// Where the text is while an editor has it.
    away: gtk::Label,
    editing: RefCell<Option<Editing>>,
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
    /// A button for each file, which removes it.
    files: gtk::FlowBox,
    file_line: [gtk::Widget; 2],
    /// Where the path of a file is typed, and what fits.
    path: gtk::Entry,
    path_line: [gtk::Widget; 3],
    fitting: gtk::Label,
    checking_path: RefCell<Option<glib::JoinHandle<()>>>,
    picker: RefCell<Option<gtk::Window>>,
    /// How far the file is that is being attached, with a button to stop that.
    far: gtk::Label,
    far_line: gtk::Box,
    stop: gtk::Button,
    /// One after the other, because each can be large.
    jobs: RefCell<VecDeque<Job>>,
    attaching: Cell<bool>,
    /// The connection for that. It ends when this is dropped.
    stopper: RefCell<Option<Stopper>>,
    /// The user ended it.
    halted: Cell<bool>,
}

enum Job {
    Attach(Source),
    /// Finds the files of the message that is forwarded, and attaches them all.
    FilesOf(Box<Row>),
}

/// What the page can show.
struct Begun {
    accounts: Vec<Account>,
    typed: Typed,
    kept: Option<Kept>,
    files: Vec<Attached>,
    /// The message whose files belong to it too.
    files_of: Option<Row>,
}

/// The beginning of an answer to exactly this message, because its number can be another one's now.
fn answer(mail: &mut Mail, row: &Row, to: Reply) -> io::Result<Option<(Typed, bool)>> {
    let same = mail.rows(&[row.id])?.pop().filter(|now| now.is(row));
    same.map_or(Ok(None), |row| mail.reply(row.id, to))
}

impl Writing {
    pub fn new() -> Self {
        let left = |name| gtk::Label::builder().label(name).xalign(0.0).build();
        let files = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(100)
            .column_spacing(6)
            .row_spacing(6)
            .halign(gtk::Align::Start)
            .build();
        let path = gtk::Entry::builder().hexpand(true).build();
        let fitting = gtk::Label::builder()
            .css_classes(["quiet"])
            .wrap(true)
            .xalign(0.0)
            .build();
        let far = label("quiet");
        let stop = gtk::Button::with_label("Stop");
        let far_line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        far_line.append(&far);
        far_line.append(&stop);
        let path_name = left("File");
        path.update_relation(&[
            gtk::accessible::Relation::LabelledBy(&[path_name.upcast_ref()]),
            gtk::accessible::Relation::DescribedBy(&[fitting.upcast_ref()]),
        ]);
        let new = Self {
            file_line: [left("Attached").upcast(), files.clone().upcast()],
            files,
            path_line: [
                path_name.upcast(),
                path.clone().upcast(),
                fitting.clone().upcast(),
            ],
            path,
            fitting,
            checking_path: RefCell::default(),
            picker: RefCell::default(),
            far,
            far_line,
            stop,
            jobs: RefCell::default(),
            attaching: Cell::new(false),
            stopper: RefCell::default(),
            halted: Cell::new(false),
            page: gtk::Box::new(gtk::Orientation::Vertical, 0),
            from: gtk::DropDown::from_strings(&[]),
            accounts: RefCell::default(),
            to: gtk::Entry::builder().placeholder_text("Recipients").build(),
            cc: gtk::Entry::new(),
            bcc: gtk::Entry::new(),
            subject: gtk::Entry::builder()
                .placeholder_text("Add a subject")
                .build(),
            about: gtk::Label::builder()
                .css_classes(["about"])
                .wrap(true)
                .xalign(0.0)
                .visible(false)
                .build(),
            away: gtk::Label::builder()
                .css_classes(["about"])
                .wrap(true)
                .xalign(0.0)
                .visible(false)
                .build(),
            editing: RefCell::default(),
            text: gtk::TextView::builder()
                // It leads to the next field, as everywhere else.
                .accepts_tab(false)
                .wrap_mode(gtk::WrapMode::WordChar)
                .pixels_inside_wrap(4)
                .pixels_below_lines(2)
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
            .css_classes(["header", "fields"])
            .build();
        let lines: [(&str, &gtk::Widget); 5] = [
            ("From", new.from.upcast_ref()),
            ("To", new.to.upcast_ref()),
            ("Cc", new.cc.upcast_ref()),
            ("Bcc", new.bcc.upcast_ref()),
            ("Subject", new.subject.upcast_ref()),
        ];
        new.subject.add_css_class("subject-entry");
        for (at, (name, widget)) in (0..).zip(lines) {
            let left = gtk::Label::builder().label(name).xalign(0.0).build();
            let named = gtk::accessible::Relation::LabelledBy(&[left.upcast_ref()]);
            widget.update_relation(&[named]);
            widget.set_hexpand(true);
            fields.attach(&left, 0, at, 1, 1);
            fields.attach(widget, 1, at, 1, 1);
        }
        for (at, widget) in (0..).zip(&new.file_line) {
            fields.attach(widget, at, 5, 1, 1);
        }
        for (at, widget) in (0..).zip(&new.path_line[..2]) {
            fields.attach(widget, at, 6, 1, 1);
        }
        fields.attach(&new.fitting, 1, 7, 1, 1);
        fields.attach(&new.far_line, 1, 8, 1, 1);
        fields.attach(&new.state, 1, 9, 1, 1);
        new.show_path(false);
        new.far_line.set_visible(false);
        new.text
            .update_property(&[gtk::accessible::Property::Label("Text")]);
        let scrolled = gtk::ScrolledWindow::builder().vexpand(true);
        new.page.append(&fields);
        new.page.append(&new.about);
        new.page.append(&new.away);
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
        let weak = Rc::downgrade(window);
        self.path.connect_activate(move |_| {
            if let Some(this) = weak.upgrade() {
                this.attach_typed();
            }
        });
        let weak = Rc::downgrade(window);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, _| match weak.upgrade() {
            Some(this) if key == gdk::Key::Tab => {
                this.complete_path();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        self.path.add_controller(keys);
        let weak = Rc::downgrade(window);
        self.stop.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.writing.halt();
                this.writing.text.grab_focus();
            }
        });
        let weak = Rc::downgrade(window);
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        // Before the fields, which would take the path as text.
        drop.set_propagation_phase(gtk::PropagationPhase::Capture);
        drop.connect_drop(move |_, value, _, _| {
            let (Some(this), Ok(files)) = (weak.upgrade(), value.get::<gdk::FileList>()) else {
                return false;
            };
            let paths = files.files().into_iter().filter_map(|file| file.path());
            this.do_next(paths.map(|path| Job::Attach(Source::Path(path))));
            true
        });
        self.page.add_controller(drop);
    }

    fn asks_path(&self) -> bool {
        self.path_line[0].is_visible()
    }

    fn show_path(&self, on: bool) {
        if !on && let Some(check) = self.checking_path.take() {
            check.abort();
        }
        self.path_line.iter().for_each(|part| part.set_visible(on));
        self.fitting.set_text("");
    }

    /// Ends what is being attached. True if there was something.
    fn halt(&self) -> bool {
        self.jobs.take();
        self.stopper.take();
        self.halted.set(true);
        self.attaching.get()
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
        self.halt();
        let picker = self.picker.take();
        if let Some(picker) = picker {
            picker.close();
        }
        self.path.set_text("");
        self.show_path(false);
        self.files.remove_all();
        self.far_line.set_visible(false);
        self.accounts.take();
        self.from.set_model(None::<&gtk::StringList>);
        self.before.take();
    }

    fn fill(&self, kept: Option<Kept>, typed: &Typed) {
        self.filling.set(true);
        self.opened.set(self.opened.get().wrapping_add(1));
        // It would go on with the text of another mail, or after a lock.
        self.give_back();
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

    /// The editor that has the text now.
    fn editor(&self) -> Option<String> {
        self.editing.borrow().as_ref().map(|one| one.name.clone())
    }

    /// Leaves the text to an editor.
    fn hand_over(&self, editing: Editing) -> String {
        let name = &editing.name;
        let kept = match editing.saves {
            true => "Aether keeps every change.".into(),
            false => format!("Aether keeps what you save in {name}."),
        };
        let text = format!("The text is open in {name}. {kept} Close it there to go on here.");
        self.away.set_text(&text);
        self.away.set_visible(true);
        self.text.set_editable(false);
        self.editing.replace(Some(editing));
        text
    }

    /// Ends the editor, if there is one.
    fn give_back(&self) {
        self.editing.take();
        self.away.set_visible(false);
        self.text.set_editable(true);
    }

    /// Shows another text, which is not stored yet.
    fn put(&self, text: &str) {
        self.filling.set(true);
        self.text.buffer().set_text(text);
        self.filling.set(false);
        self.changed.set(true);
        self.closing.set(false);
    }

    /// The same, but so that the user can go back to the text before with one step.
    fn put_after(&self, before: &str, text: &str) {
        self.put(before);
        self.filling.set(true);
        let buffer = self.text.buffer();
        buffer.begin_user_action();
        let (mut start, mut end) = buffer.bounds();
        buffer.delete(&mut start, &mut end);
        buffer.insert(&mut start, text);
        buffer.end_user_action();
        buffer.place_cursor(&buffer.start_iter());
        self.filling.set(false);
    }

    /// Takes what the editor saved last, before it is ended.
    pub fn catch_up(&self) {
        let saved = self
            .editing
            .borrow_mut()
            .as_mut()
            .map(|one| one.saved(true));
        if let Some(Some(Ok(text))) = saved {
            self.put(&text);
        }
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
            files,
            files_of,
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
        self.show_attached(files);
        if let Some(row) = files_of {
            self.do_next([Job::FilesOf(Box::new(row))]);
        }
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

    /// Opens the text in the user's editor, and follows what is saved there.
    pub fn edit(self: &Rc<Self>) {
        let page = &self.writing;
        if !page.page.is_sensitive() || self.is_away("Not opened again") {
            return;
        }
        let (this, opened) = (self.clone(), page.opened.get());
        glib::spawn_future_local(async move {
            let page = &this.writing;
            // If it is not stored, the page says why.
            let stored = this.store_draft().await;
            let same = page.opened.get() == opened && page.page.is_sensitive();
            if !stored || !same || page.editor().is_some() {
                return;
            }
            let before = page.typed().body;
            let name = match Editing::begin(&before) {
                Ok(editing) => {
                    let name = editing.name.clone();
                    this.announce(&page.hand_over(editing));
                    name
                }
                Err(error) => return this.say(&format!("No editor can be opened: {error}")),
            };
            let (began, mut trouble) = (Instant::now(), None);
            let over = loop {
                glib::timeout_future(LOOK).await;
                // A lock or another mail ended it.
                if page.opened.get() != opened {
                    return;
                }
                let look = page.editing.borrow_mut().as_mut().map(Editing::look);
                let Some((saved, over)) = look else { return };
                match saved {
                    Some(Ok(text)) => {
                        trouble = None;
                        page.put(&text);
                        this.store_draft().await;
                    }
                    Some(Err(error)) => {
                        let text = format!("What {name} saved is not taken: {error}");
                        this.say(&text);
                        trouble = Some(text);
                    }
                    None => {}
                }
                if let Some(over) = over {
                    break over;
                }
            };
            if page.opened.get() != opened {
                return;
            }
            page.give_back();
            // The page has what was saved last, also if that was not taken here.
            let last = page.typed().body;
            if last != before {
                page.put_after(&before, &last);
                this.store_draft().await;
            }
            page.text.grab_focus();
            if let Some(trouble) = trouble {
                this.say(&trouble);
            } else if last == before && began.elapsed() < Duration::from_secs(2) {
                this.say(&format!("{name} ended at once, and nothing was changed"));
            } else if !over.success() {
                this.say(&format!(
                    "{name} ended with an error. This is what it saved last."
                ));
            } else {
                this.announce("The text is here again");
            }
        });
    }

    /// Whether an editor has the text. Then it says so, and what is not done because of it.
    fn is_away(self: &Rc<Self>, not: &str) -> bool {
        let name = self.writing.editor();
        if let Some(name) = &name {
            self.say(&format!("{not}, because the text is open in {name}"));
        }
        name.is_some()
    }

    /// Begins a new mail, from the account whose mail is on the screen.
    pub fn write(self: &Rc<Self>) {
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        let (this, before, mailbox) = (self.clone(), self.place(), self.view.borrow().id);
        let account = self
            .view
            .borrow()
            .owner
            .or_else(|| self.current().map(|(row, _)| row.account));
        glib::spawn_future_local(async move {
            let answer = ask(&mail, Mail::mailboxes).await;
            // Meanwhile it may have been locked, or another page opened.
            if !this.is_current(&mail) || this.place() != before || this.view.borrow().id != mailbox
            {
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
                        files: Vec::new(),
                        files_of: None,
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
        let (this, before, mailbox) = (self.clone(), self.place(), self.view.borrow().id);
        glib::spawn_future_local(async move {
            let answer = this.ask_answer(&mail, &row, to).await;
            if !this.is_current(&mail) || this.place() != before || this.view.borrow().id != mailbox
            {
                return;
            }
            match answer {
                Ok(Some((begun, known))) => this.open_writing(
                    begun,
                    match (to, known) {
                        (_, true) => "",
                        (Reply::Forward, false) => {
                            "Not all of this message is here, so some of it is missing below."
                        }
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
        let id = row.id;
        let question = move |mail: &mut Mail| Ok((mail.mailboxes()?.accounts, mail.text(id)?));
        let (accounts, text) = ask(mail, question).await?;
        // The beginning of a message may not name all of them.
        let more = text.is_none_or(|t| t.state != State::Whole || !t.attachments.is_empty());
        let begun = Begun {
            accounts,
            typed,
            kept: None,
            files: Vec::new(),
            files_of: (to == Reply::Forward && more).then(|| row.clone()),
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
                Ok((Some(Saved { kept, typed, files }), all)) => {
                    let begun = Begun {
                        accounts: all.accounts,
                        typed,
                        kept: Some(kept),
                        files,
                        files_of: None,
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
        if self.writing.asks_path() {
            self.writing.show_path(false);
            self.writing.text.grab_focus();
            return;
        }
        if self.is_away("Not left") {
            return;
        }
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
            let blank = texts.into_iter().all(|text| text.trim().is_empty())
                && page.files.first_child().is_none();
            let halted = page.halt();
            let (kept, mail) = (page.kept.get(), this.mail.borrow().clone());
            this.close_writing();
            match (kept, mail) {
                (Some(kept), Some(mail)) if blank => {
                    // If this fails, an empty draft stays.
                    let _ = ask(&mail, move |mail| mail.discard(kept.draft, true)).await;
                }
                (Some(_), _) if halted => {
                    this.say("The draft is kept, without what was still being attached");
                }
                (Some(_), _) => this.say("The draft is kept"),
                _ => {}
            }
        });
    }

    /// Stores the draft before the window closes. True if the window has to wait for that.
    pub fn stores_first(self: &Rc<Self>) -> bool {
        let page = &self.writing;
        if let Some(name) = page.editor() {
            // The second time it is meant, and what was saved there is kept.
            if !page.closing.replace(true) {
                self.say(&format!(
                    "The text is open in {name}. Close the window again to end it."
                ));
                return true;
            }
            page.catch_up();
            page.give_back();
            page.closing.set(false);
        }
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
        if self.is_away("Not thrown away") {
            return;
        }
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
                this.say_undo("Thrown away");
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
        if page.attaching.get() || page.checking_path.borrow().is_some() {
            return self.say("Not sent, because a file is still being attached");
        }
        if self.is_away("Not sent") {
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
                    return this.say_undo("It is sent in 10 seconds");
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
                Some((_, Ok(Sent::File))) => Some(
                    "Not sent, because a file is not completely here. Remove it and attach it \
                    again."
                        .into(),
                ),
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

    /// Lets the user choose local files for the current draft.
    pub fn attach(self: &Rc<Self>) {
        let page = &self.writing;
        if !page.page.is_sensitive() || page.picker.borrow().is_some() {
            return;
        }
        let opened = page.opened.get();
        let weak = Rc::downgrade(self);
        let dialog = picker::open(&self.window, move |choice| {
            let Some(this) = weak.upgrade() else { return };
            if this.writing.opened.get() != opened || this.place() != Some(Place::Write) {
                return;
            }
            match choice {
                picker::Choice::Files(paths) => {
                    this.writing.path.set_text("");
                    this.writing.show_path(false);
                    this.writing.text.grab_focus();
                    this.do_next(
                        paths
                            .into_iter()
                            .map(|path| Job::Attach(Source::Path(path))),
                    );
                }
                picker::Choice::Path => this.show_attachment_path(),
                picker::Choice::Lock => this.lock(),
            }
        });
        let weak = Rc::downgrade(self);
        dialog.connect_close_request(move |_| {
            if let Some(this) = weak.upgrade() {
                this.writing.picker.take();
            }
            glib::Propagation::Proceed
        });
        page.picker.replace(Some(dialog.clone()));
        dialog.present();
    }

    fn show_attachment_path(&self) {
        let page = &self.writing;
        page.show_path(true);
        if page.path.text().is_empty() {
            page.path.set_text("~/");
        }
        page.path.grab_focus();
        page.path.set_position(-1);
    }

    fn complete_path(self: &Rc<Self>) {
        let typed = self.writing.path.text();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let asked = typed.clone();
            let answer = elsewhere(move || attaching::complete(&asked)).await;
            let page = &this.writing;
            if page.path.text() != typed || !page.asks_path() {
                return;
            }
            let about = match answer {
                Ok((path, names)) => {
                    let same = path == typed;
                    page.path.set_text(&path);
                    page.path.set_position(-1);
                    match names.is_empty() {
                        true if same => "Nothing more fits".into(),
                        true => String::new(),
                        false => names.join("   "),
                    }
                }
                Err(error) => format!("This folder cannot be read: {error}"),
            };
            page.fitting.set_text(&about);
            this.announce(
                if about.is_empty() {
                    page.path.text().into()
                } else {
                    about
                }
                .as_str(),
            );
        });
    }

    fn attach_typed(self: &Rc<Self>) {
        let typed = self.writing.path.text();
        if typed.ends_with('/') || typed.trim().is_empty() {
            return self.complete_path();
        }
        if self.writing.checking_path.borrow().is_some() {
            return;
        }
        let this = self.clone();
        let check = glib::spawn_future_local(async move {
            let path = attaching::path(&typed);
            let asked = path.clone();
            // The line stays if it is wrong, so that it can be corrected.
            let found = elsewhere(move || attaching::check(&asked)).await;
            let page = &this.writing;
            page.checking_path.take();
            if page.path.text() != typed || !page.asks_path() {
                return;
            }
            if let Err(error) = found {
                let about = format!("This cannot be attached: {error}");
                page.fitting.set_text(&about);
                return this.announce(&about);
            }
            page.path.set_text("");
            page.show_path(false);
            page.text.grab_focus();
            this.do_next([Job::Attach(Source::Path(path))]);
        });
        self.writing.checking_path.replace(Some(check));
    }

    fn do_next(self: &Rc<Self>, jobs: impl IntoIterator<Item = Job>) {
        let page = &self.writing;
        page.jobs.borrow_mut().extend(jobs);
        if page.attaching.replace(true) {
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let page = &this.writing;
            loop {
                let Some(job) = page.jobs.borrow_mut().pop_front() else {
                    break;
                };
                page.halted.set(false);
                let opened = page.opened.get();
                let (name, forwarded) = match &job {
                    Job::Attach(source) => (
                        format!("{} is", saving::name(&source.name())),
                        matches!(source, Source::Part(..)),
                    ),
                    Job::FilesOf(_) => ("The files of this message are".into(), true),
                };
                let done = this.work(job).await;
                page.stopper.take();
                // It may show another mail now.
                let (Err(error), true) = (done, page.opened.get() == opened) else {
                    continue;
                };
                if page.halted.get() {
                    this.say("Stopped");
                    continue;
                }
                let why = match error.to_string() {
                    why if why == TOO_LARGE => {
                        let most = glib::format_size(MOST);
                        format!("all files of a mail together can have {most}")
                    }
                    _ => saving::why(&error),
                };
                let problem = format!("{name} not attached, because {why}");
                match forwarded {
                    // Nobody would miss them.
                    true => {
                        let before = page.about.text();
                        page.explain(format!("{before} {problem}.").trim_start());
                        this.announce(&problem);
                    }
                    false => this.say(&problem),
                }
            }
            page.attaching.set(false);
            page.far_line.set_visible(false);
        });
    }

    async fn work(self: &Rc<Self>, job: Job) -> io::Result<()> {
        let page = &self.writing;
        let opened = page.opened.get();
        let show = |text: &str| {
            if page.opened.get() == opened {
                page.far.set_text(text);
                page.far_line.set_visible(true);
            }
        };
        show(match job {
            Job::Attach(_) => "Attaching",
            Job::FilesOf(_) => "Asking the server for the files of this message",
        });
        let (mut mail, stopper) = connect().await?;
        if page.opened.get() != opened {
            return Ok(());
        }
        // There was nothing to end yet.
        if page.halted.get() {
            return Err(io::Error::other("it was stopped"));
        }
        page.stopper.replace(Some(stopper));
        let source = match job {
            Job::Attach(source) => source,
            Job::FilesOf(row) => {
                let asked = row.clone();
                let files = elsewhere(move || patiently(|| mail.files(&asked))).await?;
                if page.opened.get() == opened {
                    let files = files.into_iter();
                    let each = files.map(|file| Job::Attach(Source::Part(row.clone(), file)));
                    page.jobs.borrow_mut().extend(each);
                }
                return Ok(());
            }
        };
        // The file needs a draft that it belongs to.
        if page.kept.get().is_none() {
            page.changed.set(true);
        }
        let stored = self.store_draft().await;
        let (true, true, Some(kept)) = (stored, page.opened.get() == opened, page.kept.get())
        else {
            return Err(io::Error::other("the draft is not saved"));
        };
        let far = Arc::new(Far::default());
        let name = saving::name(&source.name());
        let (seen, weak) = (far.clone(), Rc::downgrade(self));
        let tick = glib::timeout_add_local(Duration::from_millis(200), move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let [done, size] = [&seen.done, &seen.size].map(|n| n.load(Ordering::Relaxed));
            let of = match size {
                0 => String::new(),
                size => format!(" of {}", glib::format_size(size)),
            };
            if this.writing.opened.get() == opened {
                let done = glib::format_size(done);
                let text = format!("Attaching {name}, {done}{of}");
                this.writing.far.set_text(&text);
            }
            glib::ControlFlow::Continue
        });
        let seen = far.clone();
        let done = elsewhere(move || attaching::attach(&mut mail, kept.draft, source, &seen)).await;
        tick.remove();
        let file = far.file.load(Ordering::Relaxed);
        let mail = self.mail.borrow().clone();
        if let (Err(_), Some(mail), true) = (&done, mail, file != 0) {
            // If this fails, the page shows that it is not complete.
            let _ = ask(&mail, move |mail| mail.detach(file)).await;
        }
        self.load_attached(opened).await;
        done
    }

    /// Shows the files that the draft has now.
    async fn load_attached(self: &Rc<Self>, opened: u32) {
        let (kept, mail) = (self.writing.kept.get(), self.mail.borrow().clone());
        let (Some(kept), Some(mail)) = (kept, mail) else {
            return;
        };
        let answer = ask(&mail, move |mail| mail.draft(kept.draft)).await;
        if let (Ok(Some(saved)), true) = (answer, self.writing.opened.get() == opened) {
            self.show_attached(saved.files);
        }
    }

    fn show_attached(self: &Rc<Self>, files: Vec<Attached>) {
        let page = &self.writing;
        page.files.remove_all();
        for part in &page.file_line {
            part.set_visible(!files.is_empty());
        }
        for file in files {
            let name = saving::name(&file.name);
            let more = match file.whole {
                true => glib::format_size(file.size).to_string(),
                false => "not complete".into(),
            };
            let button = gtk::Button::with_label(&format!("{name}, {more}   ✕"));
            button.set_tooltip_text(Some("Remove"));
            let spoken = format!("Remove {name}, {more}");
            button.update_property(&[gtk::accessible::Property::Label(&spoken)]);
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.remove_attached(file.id);
                }
            });
            let place = gtk::FlowBoxChild::builder()
                .accessible_role(gtk::AccessibleRole::Generic)
                .focusable(false)
                .child(&button)
                .build();
            page.files.append(&place);
        }
    }

    fn remove_attached(self: &Rc<Self>, file: i64) {
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        let (this, opened) = (self.clone(), self.writing.opened.get());
        glib::spawn_future_local(async move {
            let answer = ask(&mail, move |mail| mail.detach(file)).await;
            if !this.is_current(&mail) || this.writing.opened.get() != opened {
                return;
            }
            this.load_attached(opened).await;
            // The button that had the focus is gone.
            this.writing.text.grab_focus();
            match answer {
                Ok(_) => this.announce("Removed"),
                Err(error) => this.say(&format!("The file is not removed: {error}")),
            }
        });
    }
}
