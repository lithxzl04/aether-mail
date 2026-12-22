//! What is on the screen, and when it asks the daemon for what. Every question runs on another
//! thread, so a slow answer never holds up the window.
use crate::{
    command::{COMMANDS, Place},
    list::{Entry, Order},
    show,
};
use aether_ipc::{LOCK, MAIL_SOCKET, Mail, Row, STATUS, UNLOCK, control, endpoint};
use gtk4::{self as gtk, gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use zeroize::Zeroizing;

/// Rows in one question.
const ROWS: usize = 200;
/// Mailboxes in one question.
const MAILBOXES: usize = 100;

type Shared = Arc<Mutex<Mail>>;

pub struct Window {
    window: gtk::ApplicationWindow,
    /// `start`, `list` or `message`.
    pages: gtk::Stack,
    title: gtk::Label,
    pass: gtk::PasswordEntry,
    again: gtk::Button,
    problem: gtk::Label,
    empty: gtk::Label,
    list: gtk::ListView,
    selection: gtk::SingleSelection,
    order: Order,
    sender: gtk::Label,
    subject: gtk::Label,
    date: gtk::Label,
    text: gtk::TextView,
    scrolled: gtk::ScrolledWindow,
    hints: gtk::Label,
    /// The connection for questions, while Aether is unlocked.
    mail: RefCell<Option<Shared>>,
    /// Whether something finds out or changes if Aether is unlocked.
    busy: Cell<bool>,
    /// The rows GTK keeps ready, by message.
    bound: RefCell<HashMap<i64, gtk::ListItem>>,
    wanted: RefCell<Vec<i64>>,
    loading: Cell<bool>,
    /// The open message.
    open: Cell<Option<i64>>,
}

async fn elsewhere<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    match gio::spawn_blocking(work).await {
        Ok(done) => done,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

async fn command(command: u8, pass: Zeroizing<String>) -> io::Result<String> {
    elsewhere(move || control(&endpoint()?, command, pass)).await
}

async fn ask<T: Send + 'static>(
    mail: &Shared,
    question: impl FnOnce(&mut Mail) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let mail = mail.clone();
    elsewhere(move || question(&mut mail.lock().unwrap_or_else(PoisonError::into_inner))).await
}

fn label(class: &str) -> gtk::Label {
    let label = gtk::Label::builder().xalign(0.0).build();
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.add_css_class(class);
    label
}

fn now() -> Option<glib::DateTime> {
    glib::DateTime::now_local().ok()
}

/// One line of the list. Without a row it stays empty until the row arrives.
fn fill(item: &gtk::ListItem, row: Option<&Row>) {
    let unread = row.is_some_and(|row| !row.flags.iter().any(|flag| flag == "$seen"));
    let texts = match (row, now()) {
        (Some(row), Some(now)) => [
            show::name(&row.sender).to_owned(),
            row.subject.clone(),
            show::date(row.received, &now),
        ],
        _ => Default::default(),
    };
    let mut next = item.child().and_then(|line| line.first_child());
    for text in &texts {
        let Some(label) = next.and_downcast::<gtk::Label>() else {
            return;
        };
        label.set_text(text);
        match unread {
            true => label.add_css_class("unread"),
            false => label.remove_css_class("unread"),
        }
        next = label.next_sibling();
    }
    let spoken = texts.join(", ");
    item.set_accessible_label(&match unread {
        true => format!("unread, {spoken}"),
        false => spoken,
    });
}

fn line() -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    for (class, width, grow) in [
        ("sender", 200, false),
        ("title-line", 0, true),
        ("quiet", 90, false),
    ] {
        let label = label(class);
        label.set_single_line_mode(true);
        label.set_hexpand(grow);
        if width > 0 {
            label.set_width_request(width);
            // Or a long name would make its column wider than the others.
            label.set_max_width_chars(1);
        }
        line.append(&label);
    }
    line
}

pub fn open(app: &gtk::Application) {
    let window = Window::build(app);
    window.window.present();
    window.look();
}

impl Window {
    fn build(app: &gtk::Application) -> Rc<Self> {
        if let Some(display) = gdk::Display::default() {
            let css = gtk::CssProvider::new();
            css.load_from_string(include_str!("style.css"));
            let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
            gtk::style_context_add_provider_for_display(&display, &css, priority);
        }
        let order = Order::new();
        let selection = gtk::SingleSelection::new(Some(order.clone()));
        let this = Rc::new(Self {
            window: gtk::ApplicationWindow::builder()
                .application(app)
                // Without anything from the mail, because other programs can read titles.
                .title("Aether")
                .default_width(1100)
                .default_height(700)
                .build(),
            pages: gtk::Stack::new(),
            title: gtk::Label::builder().css_classes(["title"]).build(),
            pass: gtk::PasswordEntry::builder()
                .placeholder_text("Passphrase")
                .show_peek_icon(true)
                .visible(false)
                .build(),
            again: gtk::Button::builder()
                .label("Try again")
                .halign(gtk::Align::Center)
                .visible(false)
                .build(),
            problem: gtk::Label::builder()
                .css_classes(["error"])
                .wrap(true)
                .build(),
            empty: gtk::Label::builder()
                .css_classes(["quiet"])
                .label("No mail yet")
                .build(),
            list: gtk::ListView::new(Some(selection.clone()), None::<gtk::ListItemFactory>),
            selection,
            order,
            sender: label("sender"),
            subject: label("subject"),
            date: label("quiet"),
            text: gtk::TextView::builder()
                .editable(false)
                .cursor_visible(false)
                .wrap_mode(gtk::WrapMode::WordChar)
                .build(),
            scrolled: gtk::ScrolledWindow::builder().vexpand(true).build(),
            hints: label("hints"),
            mail: RefCell::default(),
            busy: Cell::new(false),
            bound: RefCell::default(),
            wanted: RefCell::default(),
            loading: Cell::new(false),
            open: Cell::new(None),
        });
        this.arrange();
        this.connect();
        this
    }

    fn arrange(&self) {
        let start = gtk::Box::new(gtk::Orientation::Vertical, 12);
        start.set_valign(gtk::Align::Center);
        start.set_halign(gtk::Align::Center);
        start.set_width_request(360);
        start.append(&self.title);
        start.append(&self.pass);
        start.append(&self.problem);
        start.append(&self.again);

        let scrolled = gtk::ScrolledWindow::builder().vexpand(true);
        let list = gtk::Overlay::new();
        list.set_child(Some(&scrolled.child(&self.list).build()));
        self.empty.set_valign(gtk::Align::Center);
        self.empty.set_can_target(false);
        list.add_overlay(&self.empty);

        let message = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let header = gtk::Box::new(gtk::Orientation::Vertical, 4);
        header.add_css_class("header");
        for label in [&self.subject, &self.sender, &self.date] {
            header.append(label);
        }
        message.append(&header);
        self.scrolled.set_child(Some(&self.text));
        message.append(&self.scrolled);

        self.pages.add_named(&start, Some("start"));
        self.pages.add_named(&list, Some("list"));
        self.pages.add_named(&message, Some("message"));
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        self.pages.set_vexpand(true);
        all.append(&self.pages);
        all.append(&self.hints);
        self.window.set_child(Some(&all));

        let name = |widget: &gtk::Widget, name| {
            widget.update_property(&[gtk::accessible::Property::Label(name)]);
        };
        name(self.pass.upcast_ref(), "Passphrase");
        name(self.list.upcast_ref(), "Inbox");
        name(self.text.upcast_ref(), "Message");
    }

    fn connect(self: &Rc<Self>) {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                item.set_child(Some(&line()));
            }
        });
        let this = Rc::downgrade(self);
        let weak = this.clone();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>();
            let id = item.and_then(|item| item.item().and_downcast::<Entry>());
            if let (Some(this), Some(item), Some(entry)) = (weak.upgrade(), item, id) {
                fill(item, None);
                this.bound.borrow_mut().insert(entry.id(), item.clone());
                this.want(entry.id());
            }
        });
        let weak = this.clone();
        factory.connect_unbind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>();
            let id = item.and_then(|item| item.item().and_downcast::<Entry>());
            if let (Some(this), Some(item), Some(entry)) = (weak.upgrade(), item, id) {
                let mut bound = this.bound.borrow_mut();
                // GTK can fill the new line of a message before it gives up the old one.
                if bound.get(&entry.id()) == Some(item) {
                    bound.remove(&entry.id());
                }
            }
        });
        self.list.set_factory(Some(&factory));
        self.list.set_tab_behavior(gtk::ListTabBehavior::Item);
        let weak = this.clone();
        self.list.connect_activate(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.open_selected();
            }
        });
        let weak = this.clone();
        self.pass.connect_activate(move |_| {
            if let Some(this) = weak.upgrade() {
                this.unlock();
            }
        });
        let weak = this.clone();
        self.again.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.look();
            }
        });
        // Aether can be unlocked somewhere else. Looking only now needs no timer.
        let weak = this.clone();
        self.window.connect_is_active_notify(move |window| {
            if let Some(this) = weak.upgrade()
                && window.is_active()
                && this.mail.borrow().is_none()
            {
                this.look();
            }
        });

        let keys = gtk::ShortcutController::new();
        for command in COMMANDS {
            let weak = this.clone();
            let run = gtk::CallbackAction::new(move |_, _| match weak.upgrade() {
                Some(this) if this.place() == Some(command.place) => {
                    (command.run)(&this);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            });
            let trigger = gtk::ShortcutTrigger::parse_string(command.keys);
            keys.add_shortcut(gtk::Shortcut::new(trigger, Some(run)));
        }
        self.window.add_controller(keys);
        // The window has to stay as long as GTK shows it.
        let this = RefCell::new(Some(self.clone()));
        self.window.connect_destroy(move |_| drop(this.take()));
    }

    fn place(&self) -> Option<Place> {
        match self.pages.visible_child_name().as_deref() {
            Some("list") => Some(Place::List),
            Some("message") => Some(Place::Message),
            _ => None,
        }
    }

    fn turn_to(&self, page: &str) {
        self.pages.set_visible_child_name(page);
        let place = self.place();
        let display = WidgetExt::display(&self.window);
        let hint = |command: &crate::command::Command| {
            let key = command.keys.split('|').next()?;
            let key = gtk::ShortcutTrigger::parse_string(key)?.to_label(&display);
            Some(format!("{key} {}", command.label))
        };
        let commands = COMMANDS.iter().filter(|c| Some(c.place) == place);
        let hints: Vec<_> = commands.filter_map(hint).collect();
        self.hints.set_text(&hints.join("   "));
        self.hints.set_visible(place.is_some());
    }

    /// The first page: a title, and a passphrase or a button to try again.
    fn start(&self, title: &str, problem: &str, locked: bool) {
        self.title.set_text(title);
        self.problem.set_text(problem);
        self.pass.set_visible(locked);
        self.pass.set_sensitive(true);
        self.again.set_visible(!locked);
        self.turn_to("start");
        match locked {
            true => self.pass.grab_focus(),
            false => self.again.grab_focus(),
        };
    }

    /// Finds out whether there is a daemon and whether it is unlocked.
    fn look(self: &Rc<Self>) {
        if !self.busy.replace(true) {
            let this = self.clone();
            glib::spawn_future_local(async move {
                this.find_out().await;
                this.busy.set(false);
            });
        }
    }

    async fn find_out(self: &Rc<Self>) {
        match command(STATUS, Zeroizing::default()).await {
            Ok(status) if status.starts_with("unlocked") => self.read().await,
            // Do not touch what is being typed.
            Ok(_) if self.pass.is_visible() && self.pass.is_sensitive() => {}
            Ok(status) if status == "locked" => self.start("Aether is locked", "", true),
            Ok(_) => self.start("Aether is locking", "", false),
            Err(error) => {
                let none = [io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused];
                let problem = match none.contains(&error.kind()) {
                    true => "Start it with: aetherd serve".into(),
                    false => error.to_string(),
                };
                self.start("Aether is not running", &problem, false);
            }
        }
    }

    fn unlock(self: &Rc<Self>) {
        let pass = Zeroizing::new(self.pass.text().to_string());
        if pass.is_empty() {
            return;
        }
        self.pass.set_text("");
        self.pass.set_sensitive(false);
        self.problem.set_text("");
        self.title.set_text("Unlocking");
        let this = self.clone();
        glib::spawn_future_local(async move {
            // Coming back to the window asks whether Aether is unlocked, for some milliseconds.
            while this.busy.replace(true) {
                glib::timeout_future(Duration::from_millis(5)).await;
            }
            match command(UNLOCK, pass).await {
                Ok(_) => this.read().await,
                Err(error) if error.to_string() == "already unlocked" => this.read().await,
                // The daemon gave a reason.
                Err(error) if error.kind() == io::ErrorKind::Other => {
                    this.start("Aether is locked", &error.to_string(), true);
                }
                Err(_) => this.find_out().await,
            }
            this.busy.set(false);
        });
    }

    pub fn lock(self: &Rc<Self>) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            // The connections end as soon as Aether is locked, which clears the window.
            if let Err(error) = command(LOCK, Zeroizing::default()).await {
                this.hints
                    .set_text(&format!("Aether is not locked: {error}"));
            }
        });
    }

    /// Opens both connections and starts to follow the mail.
    async fn read(self: &Rc<Self>) {
        if self.mail.borrow().is_some() {
            return;
        }
        let open = || {
            let path = endpoint()?.with_file_name(MAIL_SOCKET);
            Ok::<_, io::Error>((Mail::open(&path)?, Mail::open(&path)?))
        };
        let first = async {
            let (mail, changes) = elsewhere(open).await?;
            let mail = Arc::new(Mutex::new(mail));
            Ok::<_, io::Error>((Self::inbox(&mail).await?, mail, changes))
        };
        match first.await {
            Ok((order, mail, changes)) => {
                // Someone may have been typing while Aether was unlocked elsewhere.
                self.pass.set_text("");
                self.mail.replace(Some(mail.clone()));
                self.show_order(order.messages);
                self.turn_to("list");
                self.list.grab_focus();
                let this = self.clone();
                glib::spawn_future_local(async move {
                    // It ends with an error in any case.
                    let _ = this.follow(&mail, changes, order.revision).await;
                    this.forget();
                    this.look();
                });
            }
            Err(error) => {
                self.start("Aether cannot show mail", &error.to_string(), false);
            }
        }
    }

    async fn inbox(mail: &Shared) -> io::Result<aether_ipc::Order> {
        ask(mail, |mail| {
            let mailboxes = mail.mailboxes()?.mailboxes.into_iter();
            let inboxes = mailboxes.filter(|mailbox| mailbox.role.as_deref() == Some("inbox"));
            // shortcut: only the first 100 accounts, ask more than once when someone has more.
            let ids: Vec<_> = inboxes.map(|mailbox| mailbox.id).take(MAILBOXES).collect();
            mail.order(&ids)
        })
        .await
    }

    async fn follow(
        self: &Rc<Self>,
        mail: &Shared,
        mut changes: Mail,
        mut revision: u64,
    ) -> io::Result<()> {
        loop {
            let waited = elsewhere(move || (changes.change(revision), changes)).await;
            waited.0?;
            changes = waited.1;
            let order = Self::inbox(mail).await?;
            revision = order.revision;
            self.show_order(order.messages);
            // Flags may have changed without a new order.
            let bound: Vec<_> = self.bound.borrow().keys().copied().collect();
            bound.into_iter().for_each(|id| self.want(id));
        }
    }

    fn show_order(&self, ids: Vec<i64>) {
        let selected = self.order.id(self.selection.selected());
        self.empty.set_visible(ids.is_empty());
        self.order.set(ids);
        let position = selected.and_then(|id| self.order.position(id));
        if let Some(position) = position {
            self.selection.set_selected(position);
        }
    }

    /// Drops all mail.
    fn forget(&self) {
        self.mail.take();
        self.wanted.take();
        self.close();
        self.order.set(Vec::new());
        self.start("Aether is locked", "", true);
    }

    fn close(&self) {
        self.open.set(None);
        for label in [&self.sender, &self.subject, &self.date] {
            label.set_text("");
        }
        // A new buffer, because the old one could still undo. Not `None`, which crashes GTK 4.24
        // if a screen reader looked at the text.
        let empty = gtk::TextBuffer::new(None);
        self.text.set_buffer(Some(&empty));
    }

    fn is_current(&self, mail: &Shared) -> bool {
        let current = self.mail.borrow();
        current.as_ref().is_some_and(|now| Arc::ptr_eq(now, mail))
    }

    /// Asks for a row soon, together with others.
    fn want(self: &Rc<Self>, id: i64) {
        self.wanted.borrow_mut().push(id);
        if !self.loading.replace(true) {
            let this = self.clone();
            glib::spawn_future_local(async move {
                this.load().await;
                this.loading.set(false);
            });
        }
    }

    async fn load(&self) {
        loop {
            let mut ids = self.wanted.take();
            // Whatever was scrolled past meanwhile is not worth asking for.
            ids.retain(|id| self.bound.borrow().contains_key(id));
            ids.sort_unstable();
            ids.dedup();
            let rest = ids.split_off(ids.len().min(ROWS));
            self.wanted.borrow_mut().extend(rest);
            let mail = self.mail.borrow().clone();
            let (false, Some(mail)) = (ids.is_empty(), mail) else {
                return;
            };
            // Without a connection there is nothing to show, and `follow` notices that.
            let rows = ask(&mail, move |mail| mail.rows(&ids)).await;
            let (Ok(rows), true) = (rows, self.is_current(&mail)) else {
                return;
            };
            for row in rows {
                if let Some(item) = self.bound.borrow().get(&row.id) {
                    fill(item, Some(&row));
                }
            }
        }
    }

    /// Moves the selection by some messages, at most to either end.
    pub fn go(&self, by: i64) {
        let Some(last) = self.order.n_items().checked_sub(1) else {
            return;
        };
        let to = i64::from(self.selection.selected()).saturating_add(by);
        let to = to.clamp(0, i64::from(last)) as u32;
        let flags = gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS;
        self.list.scroll_to(to, flags, None);
    }

    pub fn open_selected(self: &Rc<Self>) {
        let mail = self.mail.borrow().clone();
        let id = self.order.id(self.selection.selected());
        let (Some(id), Some(mail)) = (id, mail) else {
            return;
        };
        self.open.set(Some(id));
        let this = self.clone();
        glib::spawn_future_local(async move {
            let question = move |mail: &mut Mail| Ok((mail.rows(&[id])?.pop(), mail.text(id)?));
            let answer = ask(&mail, question).await;
            // Meanwhile it may have been locked, or another message opened.
            if !this.is_current(&mail) || this.open.get() != Some(id) {
                return;
            }
            this.close();
            this.open.set(Some(id));
            match answer {
                Ok((Some(row), Some(text))) => this.show_message(&row, &text),
                Ok(_) => this.subject.set_text("This message is gone"),
                Err(error) => {
                    let problem = format!("This message cannot be shown: {error}");
                    this.subject.set_text(&problem);
                }
            }
            this.turn_to("message");
            this.text.grab_focus();
        });
    }

    fn show_message(&self, row: &Row, text: &str) {
        self.sender.set_text(&row.sender);
        self.subject.set_text(match row.subject.trim() {
            "" => "(no subject)",
            subject => subject,
        });
        let date = now().map(|now| show::moment(row.received, &now));
        self.date.set_text(&date.unwrap_or_default());
        let buffer = self.text.buffer();
        buffer.set_text(text);
        // A screen reader starts reading here.
        buffer.place_cursor(&buffer.start_iter());
        self.scrolled.vadjustment().set_value(0.0);
    }

    pub fn back(&self) {
        self.close();
        self.turn_to("list");
        self.go(0);
    }

    /// Opens the message before or after this one.
    pub fn turn(self: &Rc<Self>, by: i64) {
        self.go(by);
        self.open_selected();
    }

    /// Scrolls the open message by a part of the page.
    pub fn scroll(&self, part: f64) {
        let place = self.scrolled.vadjustment();
        place.set_value(place.value() + part * place.page_size());
    }
}
