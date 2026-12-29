//! The page with the accounts and calendars, and the form that adds or removes one (ADR-0025,
//! ADR-0034).
use super::{Window, ask, calendar, command, label, select, step};
use crate::command::Place;
use aether_ipc::{
    ADD, ADD_CALENDAR, Account, Calendar, Mail, REMOVE, REMOVE_CALENDAR, STATUS, lines,
};
use gtk4::{self as gtk, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    io,
    rc::Rc,
    time::Duration,
};
use zeroize::Zeroizing;

/// How often the page asks for the states. A refused login changes nothing in the profile, so
/// nothing else would tell.
const AGAIN: Duration = Duration::from_secs(2);

/// An account or a calendar on the page.
struct Line {
    who: Who,
    /// What it says about it.
    state: gtk::Label,
    row: gtk::ListBoxRow,
}

#[derive(Clone)]
enum Who {
    Account(Account),
    Calendar(Calendar),
}

impl Who {
    fn name(&self) -> String {
        match self {
            Self::Account(account) => account.address.clone(),
            Self::Calendar(calendar) => format!("Calendar {}", calendar.name),
        }
    }

    /// What the status of the daemon says about it.
    fn state(&self, status: &str) -> String {
        match self {
            Self::Account(account) => about(status, account.id),
            Self::Calendar(calendar) => calendar::about(status, calendar.id),
        }
    }
}

/// What the form is for.
#[derive(Default)]
enum Purpose {
    #[default]
    Add,
    Remove(String),
    AddCalendar,
    RemoveCalendar(String),
}

/// The servers of the form and one value that they need.
struct Server {
    host: gtk::Entry,
    port: gtk::Entry,
    user: gtk::Entry,
}

impl Server {
    fn new() -> Self {
        let user = gtk::Entry::builder().placeholder_text("The address, if empty");
        Self {
            host: gtk::Entry::new(),
            port: gtk::Entry::new(),
            user: user.build(),
        }
    }
}

/// Gmail's servers for reading and for sending.
const GMAIL: [&str; 2] = ["imap.gmail.com", "smtp.gmail.com"];

fn is_gmail(address: &str) -> bool {
    let address = address.trim().to_lowercase();
    address.ends_with("@gmail.com") || address.ends_with("@googlemail.com")
}

pub struct Accounts {
    pub page: gtk::Box,
    pub form: gtk::ScrolledWindow,
    /// How an account sends.
    pub sender: gtk::Box,
    sender_title: gtk::Label,
    name: gtk::Entry,
    copies: gtk::CheckButton,
    store: gtk::Button,
    /// The account that this page is about.
    edited: RefCell<Option<Account>>,
    list: gtk::ListBox,
    none: gtk::Label,
    lines: RefCell<Vec<Line>>,
    /// Counts how often the page was opened, so that only the last one asks again.
    opened: Cell<u32>,
    title: gtk::Label,
    /// What a removal does.
    about: gtk::Label,
    /// Everything that only adding needs.
    fields: gtk::Grid,
    kinds: [gtk::CheckButton; 3],
    address: gtk::Entry,
    secret: gtk::PasswordEntry,
    server: Server,
    smtp: Server,
    starttls: gtk::CheckButton,
    /// What only IMAP needs.
    sending: Vec<gtk::Widget>,
    /// The same for a calendar.
    link_fields: gtk::Grid,
    title_of_link: gtk::Entry,
    link: gtk::PasswordEntry,
    pass: gtk::PasswordEntry,
    problem: gtk::Label,
    go: gtk::Button,
    purpose: RefCell<Purpose>,
    /// Whether the form was opened on the page with the coming days.
    from_days: Cell<bool>,
    /// Whether the daemon is changing something. It locks Aether for that, which must not empty the
    /// form.
    changing: Cell<bool>,
}

/// The states in the status of the daemon by account, as syncing and as sending has them.
fn states(status: &str) -> Vec<(u64, &str)> {
    let words = status.split(' ').skip(1);
    let pairs = words.flat_map(|word| match word.strip_prefix("outbox=") {
        Some(problems) => problems.split(',').map(|p| p.split_once(':')).collect(),
        None => vec![word.split_once('=')],
    });
    let pairs = pairs.flatten();
    pairs
        .filter_map(|(id, state)| Some((id.parse().ok()?, state)))
        .collect()
}

/// What the state of an account means.
fn meaning(state: &str) -> String {
    let mut parts = state.split(',');
    let first = parts.next().unwrap_or_default();
    let name = first.split(['@', '-']).next().unwrap_or_default();
    let mut meaning = match name {
        "starting" => "connecting",
        "fetching" => "logged in, fetching mail",
        "synced" => "up to date",
        "backoff" => "no connection, trying again",
        "paused" => "waiting, because the server asked for it",
        "login" => "the server refused the login",
        "untrusted" => "the server's certificate is not trusted",
        "protocol" => "the server's answers make no sense, trying again",
        "storage" => "the mail cannot be stored",
        _ => first,
    }
    .to_owned();
    for part in parts {
        let (what, count) = part.rsplit_once('-').unwrap_or((part, ""));
        meaning += &match what {
            "refused" => format!(", changes not accepted: {count}"),
            "no-access" => format!(", folders without access: {count}"),
            _ => format!(", {part}"),
        };
    }
    meaning
}

/// What to say about one account.
fn about(status: &str, account: u64) -> String {
    let all = states(status);
    let of = all.iter().filter(|(id, _)| *id == account);
    let said: Vec<_> = of.map(|(_, state)| meaning(state)).collect();
    match &said[..] {
        // It only sends, or the daemon runs without `--sync`.
        [] => "not synced".into(),
        // Both logins failed for the same reason.
        [one, other] if one == other => one.clone(),
        [one] if status.contains(&format!(" {account}=")) => one.clone(),
        [one] => format!("sending: {one}"),
        [one, other, ..] => format!("{one}, sending: {other}"),
    }
}

impl Accounts {
    pub fn new() -> Self {
        let kinds = [
            "IMAP and SMTP",
            "JMAP with a password",
            "JMAP with an access token",
        ];
        let kinds = kinds.map(gtk::CheckButton::with_label);
        kinds[1].set_group(Some(&kinds[0]));
        kinds[2].set_group(Some(&kinds[0]));
        let mut new = Self {
            page: gtk::Box::new(gtk::Orientation::Vertical, 0),
            form: gtk::ScrolledWindow::builder().vexpand(true).build(),
            sender: gtk::Box::new(gtk::Orientation::Vertical, 12),
            sender_title: gtk::Label::builder().css_classes(["title"]).build(),
            name: gtk::Entry::new(),
            copies: gtk::CheckButton::builder()
                .child(
                    &gtk::Label::builder()
                        .label(
                            "Put a copy of sent mail into the folder for it. Switch this off if \
                            the server does that itself, or every copy is there twice.",
                        )
                        .wrap(true)
                        .xalign(0.0)
                        .build(),
                )
                .build(),
            store: gtk::Button::builder()
                .label("Save")
                .css_classes(["main"])
                .halign(gtk::Align::Start)
                .build(),
            edited: RefCell::default(),
            list: gtk::ListBox::new(),
            none: gtk::Label::builder()
                .css_classes(["quiet"])
                .label("No accounts yet")
                .build(),
            lines: RefCell::default(),
            opened: Cell::new(0),
            title: gtk::Label::builder().css_classes(["title"]).build(),
            about: gtk::Label::builder()
                .wrap(true)
                .max_width_chars(64)
                .xalign(0.0)
                .build(),
            fields: gtk::Grid::builder()
                .row_spacing(6)
                .column_spacing(12)
                .build(),
            kinds,
            address: gtk::Entry::new(),
            secret: gtk::PasswordEntry::builder().show_peek_icon(true).build(),
            server: Server::new(),
            smtp: Server::new(),
            starttls: gtk::CheckButton::with_label("Use STARTTLS"),
            sending: Vec::new(),
            link_fields: gtk::Grid::builder()
                .row_spacing(6)
                .column_spacing(12)
                .build(),
            title_of_link: gtk::Entry::new(),
            link: gtk::PasswordEntry::builder().show_peek_icon(true).build(),
            pass: gtk::PasswordEntry::builder().show_peek_icon(true).build(),
            problem: gtk::Label::builder()
                .css_classes(["error"])
                .wrap(true)
                .xalign(0.0)
                .build(),
            go: gtk::Button::builder().halign(gtk::Align::Start).build(),
            purpose: RefCell::default(),
            from_days: Cell::new(false),
            changing: Cell::new(false),
        };
        new.arrange();
        new.clear();
        new
    }

    fn arrange(&mut self) {
        let lines = gtk::Overlay::new();
        let scrolled = gtk::ScrolledWindow::builder().vexpand(true);
        lines.set_child(Some(&scrolled.child(&self.list).build()));
        lines.add_overlay(&super::empty_state("avatar-default-symbolic", &self.none));
        self.page.append(&lines);
        let name = gtk::accessible::Property::Label("Accounts");
        self.list.update_property(&[name]);

        let mut at = 0;
        let mut line = |name: &str, widget: &gtk::Widget| -> [gtk::Widget; 2] {
            let left = gtk::Label::builder().label(name).xalign(0.0).build();
            // A screen reader reads the label with the field. The others have one of their own.
            if !widget.is::<gtk::CheckButton>() {
                let named = gtk::accessible::Relation::LabelledBy(&[left.upcast_ref()]);
                widget.update_relation(&[named]);
            }
            widget.set_hexpand(true);
            self.fields.attach(&left, 0, at, 1, 1);
            self.fields.attach(widget, 1, at, 1, 1);
            at += 1;
            [left.upcast(), widget.clone()]
        };
        for (n, kind) in self.kinds.iter().enumerate() {
            line(if n == 0 { "Kind" } else { "" }, kind.upcast_ref());
        }
        line("Address", self.address.upcast_ref());
        line("Password or token", self.secret.upcast_ref());
        line("Server", self.server.host.upcast_ref());
        line("Port", self.server.port.upcast_ref());
        // A token names its user itself.
        let [_, user] = line("User name", self.server.user.upcast_ref());
        let token = &self.kinds[2];
        token
            .bind_property("active", &user, "sensitive")
            .invert_boolean()
            .sync_create()
            .build();
        let sending = [
            line("Server for sending", self.smtp.host.upcast_ref()),
            line("Port for sending", self.smtp.port.upcast_ref()),
            line("", self.starttls.upcast_ref()),
            line("User name for sending", self.smtp.user.upcast_ref()),
        ];
        self.sending = sending.concat();
        for widget in &self.sending {
            self.kinds[0]
                .bind_property("active", widget, "visible")
                .sync_create()
                .build();
        }
        let port = self.server.port.clone();
        self.kinds[0].connect_toggled(move |imap| {
            // Only if nobody typed another one.
            let (old, new) = if imap.is_active() {
                ("443", "993")
            } else {
                ("993", "443")
            };
            if port.text() == old {
                port.set_text(new);
            }
        });
        let hosts = [self.server.host.clone(), self.smtp.host.clone()];
        let (imap, filled) = (self.kinds[0].clone(), Cell::new(false));
        self.address.connect_changed(move |address| {
            let gmail = imap.is_active() && is_gmail(&address.text());
            // What somebody typed stays.
            if gmail && hosts.iter().all(|host| host.text().is_empty()) {
                hosts
                    .iter()
                    .zip(GMAIL)
                    .for_each(|(at, host)| at.set_text(host));
                filled.set(true);
            } else if !gmail && filled.replace(false) {
                let ours = hosts.iter().zip(GMAIL);
                let ours = ours.filter(|(at, host)| at.text() == *host);
                ours.for_each(|(at, _)| at.set_text(""));
            }
        });
        let port = self.smtp.port.clone();
        self.starttls.connect_toggled(move |starttls| {
            let (old, new) = if starttls.is_active() {
                ("465", "587")
            } else {
                ("587", "465")
            };
            if port.text() == old {
                port.set_text(new);
            }
        });

        for (at, (name, widget)) in (0..).zip([
            ("Name", self.title_of_link.upcast_ref::<gtk::Widget>()),
            ("Secret link", self.link.upcast_ref()),
        ]) {
            let left = gtk::Label::builder().label(name).xalign(0.0).build();
            let named = gtk::accessible::Relation::LabelledBy(&[left.upcast_ref()]);
            widget.update_relation(&[named]);
            widget.set_hexpand(true);
            self.link_fields.attach(&left, 0, at, 1, 1);
            self.link_fields.attach(widget, 1, at, 1, 1);
        }

        let pass = gtk::Label::builder()
            .label("Your Aether passphrase (the one you unlock with)")
            .xalign(0.0)
            .build();
        let named = gtk::accessible::Relation::LabelledBy(&[pass.upcast_ref()]);
        self.pass.update_relation(&[named]);
        let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
        form.add_css_class("form");
        form.set_halign(gtk::Align::Center);
        let parts: [&gtk::Widget; 8] = [
            self.title.upcast_ref(),
            self.about.upcast_ref(),
            self.fields.upcast_ref(),
            self.link_fields.upcast_ref(),
            pass.upcast_ref(),
            self.pass.upcast_ref(),
            self.problem.upcast_ref(),
            self.go.upcast_ref(),
        ];
        parts.into_iter().for_each(|part| form.append(part));
        self.form.set_child(Some(&form));

        let name = gtk::Label::builder()
            .label("The name that others see, or nothing")
            .xalign(0.0)
            .build();
        let named = gtk::accessible::Relation::LabelledBy(&[name.upcast_ref()]);
        self.name.update_relation(&[named]);
        self.sender.add_css_class("form");
        self.sender.set_halign(gtk::Align::Center);
        let parts: [&gtk::Widget; 5] = [
            self.sender_title.upcast_ref(),
            name.upcast_ref(),
            self.name.upcast_ref(),
            self.copies.upcast_ref(),
            self.store.upcast_ref(),
        ];
        parts.into_iter().for_each(|part| self.sender.append(part));
    }

    pub fn connect(&self, window: &Rc<Window>) {
        let this = Rc::downgrade(window);
        let weak = this.clone();
        self.pass.connect_activate(move |_| {
            if let Some(this) = weak.upgrade() {
                this.change_accounts();
            }
        });
        let weak = this.clone();
        self.go.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.change_accounts();
            }
        });
        let weak = this.clone();
        self.name.connect_activate(move |_| {
            if let Some(this) = weak.upgrade() {
                this.store_sender();
            }
        });
        self.store.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.store_sender();
            }
        });
    }

    /// Drops everything on both pages, unless the daemon locked Aether only to change an account.
    pub fn forget(&self) {
        self.lines.take();
        self.list.remove_all();
        self.edited.take();
        self.name.set_text("");
        if !self.changing.get() {
            self.clear();
        }
    }

    fn clear(&self) {
        let (server, smtp) = (&self.server, &self.smtp);
        for entry in [
            &self.address,
            &server.host,
            &server.user,
            &smtp.host,
            &smtp.user,
            &self.title_of_link,
        ] {
            entry.set_text("");
        }
        self.secret.set_text("");
        self.link.set_text("");
        self.pass.set_text("");
        self.problem.set_text("");
        self.kinds[0].set_active(true);
        self.starttls.set_active(false);
        server.port.set_text("993");
        smtp.port.set_text("465");
        self.purpose.take();
        self.wait(false);
    }

    /// Whether the form can be used.
    fn wait(&self, waiting: bool) {
        for widget in [
            self.fields.upcast_ref::<gtk::Widget>(),
            self.link_fields.upcast_ref(),
            self.pass.upcast_ref(),
            self.go.upcast_ref(),
        ] {
            widget.set_sensitive(!waiting);
        }
    }

    /// Empties the form and shows what it needs for this.
    fn begin(&self, purpose: Purpose) {
        self.clear();
        let (title, about, go) = match &purpose {
            Purpose::Add => ("Add an account", String::new(), "Add"),
            Purpose::Remove(address) => (
                "Remove an account",
                format!(
                    "{address} and its mail are deleted from this computer, also its drafts, which \
                    are nowhere else. Changes that the server does not have yet are lost. The mail \
                    on the server stays."
                ),
                "Remove",
            ),
            Purpose::AddCalendar => (
                "Add a calendar",
                "Many providers have a secret link for a calendar. Google calls it \u{201c}Secret \
                address in iCal format\u{201d}. Whoever has the link can read the whole calendar, \
                so Aether keeps it like a password. The calendar can only be read here, and what \
                changes there can take hours to arrive."
                    .into(),
                "Add",
            ),
            Purpose::RemoveCalendar(name) => (
                "Remove a calendar",
                format!(
                    "The calendar {name} and its link are deleted from this computer. At the \
                    provider it stays, and the link goes on working."
                ),
                "Remove",
            ),
        };
        self.title.set_text(title);
        self.about.set_text(&about);
        self.about.set_visible(!about.is_empty());
        self.fields.set_visible(matches!(purpose, Purpose::Add));
        self.link_fields
            .set_visible(matches!(purpose, Purpose::AddCalendar));
        self.go.set_label(go);
        self.go.set_css_classes(match purpose {
            Purpose::Add | Purpose::AddCalendar => &["main"],
            Purpose::Remove(_) | Purpose::RemoveCalendar(_) => &["remove"],
        });
        self.purpose.replace(purpose);
    }

    /// What changes, for the sentences about it.
    fn what(&self) -> &'static str {
        match *self.purpose.borrow() {
            Purpose::Add | Purpose::Remove(_) => "Changing the accounts",
            Purpose::AddCalendar | Purpose::RemoveCalendar(_) => "Changing the calendars",
        }
    }

    /// The command for the daemon, or what is missing.
    fn request(&self) -> io::Result<(u8, Zeroizing<String>)> {
        let missing = |what| Err(io::Error::other(format!("{what} is missing")));
        let pass = Zeroizing::new(self.pass.text().to_string());
        if pass.is_empty() {
            return missing("Your Aether passphrase");
        }
        match &*self.purpose.borrow() {
            Purpose::Add => {}
            Purpose::Remove(address) => return Ok((REMOVE, lines(&[&pass, address])?)),
            Purpose::RemoveCalendar(name) => {
                return Ok((REMOVE_CALENDAR, lines(&[&pass, name])?));
            }
            Purpose::AddCalendar => {
                let link = Zeroizing::new(self.link.text().trim().to_owned());
                let name = self.title_of_link.text();
                for (value, what) in [(name.trim(), "The name"), (&*link, "The secret link")] {
                    if value.is_empty() {
                        return missing(what);
                    }
                }
                return Ok((ADD_CALENDAR, lines(&[&pass, &link, name.trim()])?));
            }
        }
        let address = self.address.text();
        let address = address.trim();
        let secret = Zeroizing::new(self.secret.text().to_string());
        let read = |server: &Server| {
            let [host, port, user] = [&server.host, &server.port, &server.user]
                .map(|entry| entry.text().trim().to_owned());
            let user = if user.is_empty() {
                address.to_owned()
            } else {
                user
            };
            [host, port, user]
        };
        let ([host, port, user], [smtp, smtp_port, smtp_user]) =
            (read(&self.server), read(&self.smtp));
        let imap = self.kinds[0].is_active();
        for (value, what) in [
            (address, "The address"),
            (&secret, "The password or token"),
            (&host, "The server"),
            (if imap { &*smtp } else { "-" }, "The server for sending"),
        ] {
            if value.is_empty() {
                return missing(what);
            }
        }
        let security = if self.starttls.is_active() {
            "starttls"
        } else {
            "tls"
        };
        let mut values = vec![&**pass, &**secret, address];
        // The arguments of `aetherd account add`.
        match self.kinds.iter().position(|kind| kind.is_active()) {
            Some(1) => values.extend(["jmap", &host, &port, "password", &user]),
            Some(2) => values.extend(["jmap", &host, &port, "token"]),
            _ => values.extend([
                "imap", &host, &port, "smtp", &smtp, &smtp_port, security, &user, &smtp_user,
            ]),
        }
        Ok((ADD, lines(&values)?))
    }

    fn show_problem(&self, problem: &str) {
        self.problem.set_text(problem);
        self.pass.set_text("");
        self.pass.grab_focus();
    }
}

impl Window {
    /// Shows the accounts, and what is wrong with them for as long as the page is open.
    pub fn show_accounts(self: &Rc<Self>) {
        self.open_accounts(None);
    }

    /// `done` is what to say there.
    fn open_accounts(self: &Rc<Self>, done: Option<&'static str>) {
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        let (this, before) = (self.clone(), self.place());
        glib::spawn_future_local(async move {
            let question = |mail: &mut Mail| {
                let accounts = mail.mailboxes()?.accounts.into_iter().map(Who::Account);
                // Without any time there are only the calendars in it.
                let calendars = mail.days(0, 0)?.calendars.into_iter().map(Who::Calendar);
                Ok(accounts.chain(calendars).collect::<Vec<_>>())
            };
            let answer = ask(&mail, question).await;
            if !this.is_current(&mail) || this.place() != before {
                return;
            }
            let all = match answer {
                Ok(all) => all,
                Err(error) => {
                    return this.say(&format!("The accounts cannot be shown: {error}"));
                }
            };
            let page = &this.accounts;
            page.list.remove_all();
            page.none.set_visible(all.is_empty());
            let lines = all.into_iter().map(|who| {
                let name = who.name();
                let title = label("title-line");
                title.set_text(&name);
                let state = gtk::Label::builder()
                    .css_classes(["quiet"])
                    .xalign(0.0)
                    .wrap(true)
                    .build();
                let details = gtk::Box::new(gtk::Orientation::Vertical, 4);
                details.add_css_class("account-details");
                details.append(&title);
                details.append(&state);
                let row = gtk::ListBoxRow::builder().child(&details).build();
                row.update_property(&[gtk::accessible::Property::Label(&name)]);
                page.list.append(&row);
                Line { who, state, row }
            });
            let lines = lines.collect();
            page.lines.replace(lines);
            this.turn_to("accounts");
            select(&page.list, 0);
            if let Some(done) = done {
                this.say(done);
            }
            let opened = page.opened.get().wrapping_add(1);
            page.opened.set(opened);
            while this.is_current(&mail)
                && this.place() == Some(Place::Accounts)
                && page.opened.get() == opened
            {
                if let Ok(status) = command(STATUS, Zeroizing::default()).await
                    && status.starts_with("unlocked")
                {
                    this.show_states(&status);
                }
                glib::timeout_future(AGAIN).await;
            }
        });
    }

    fn show_states(&self, status: &str) {
        for line in &*self.accounts.lines.borrow() {
            let (old, new) = (line.state.text(), line.who.state(status));
            if old != new {
                line.state.set_text(&new);
                let spoken = format!("{}, {new}", line.who.name());
                let name = gtk::accessible::Property::Label(&spoken);
                line.row.update_property(&[name]);
                // Not when the page opens.
                if !old.is_empty() {
                    self.announce(&spoken);
                }
            }
        }
    }

    pub fn go_account(&self, by: i32) {
        step(&self.accounts.list, by);
    }

    pub fn add_account(&self) {
        self.accounts.begin(Purpose::Add);
        self.turn_to("form");
        self.accounts.address.grab_focus();
    }

    pub fn add_calendar(&self) {
        let from_days = self.place() == Some(Place::Days);
        self.accounts.from_days.set(from_days);
        self.accounts.begin(Purpose::AddCalendar);
        self.turn_to("form");
        self.accounts.title_of_link.grab_focus();
    }

    /// The selected line of the page.
    fn chosen(&self) -> Option<Who> {
        let at = self.accounts.list.selected_row()?.index() as usize;
        Some(self.accounts.lines.borrow().get(at)?.who.clone())
    }

    /// Shows how the selected account sends.
    pub fn edit_sender(self: &Rc<Self>) {
        let page = &self.accounts;
        let Some(Who::Account(account)) = self.chosen() else {
            return self.say("There is no account to change");
        };
        page.sender_title.set_text(&account.address);
        page.name.set_text(&account.name);
        // JMAP servers always file it.
        page.copies.set_visible(account.copies.is_some());
        page.copies.set_active(account.copies.unwrap_or(false));
        page.edited.replace(Some(account));
        self.turn_to("sender");
        page.name.grab_focus();
    }

    fn store_sender(self: &Rc<Self>) {
        let page = &self.accounts;
        let (account, mail) = (page.edited.borrow().clone(), self.mail.borrow().clone());
        let (Some(account), Some(mail)) = (account, mail) else {
            return;
        };
        let name = page.name.text().trim().to_owned();
        let copies = account.copies.map(|_| page.copies.is_active());
        let this = self.clone();
        glib::spawn_future_local(async move {
            let question = move |mail: &mut Mail| mail.sender(account.id, Some(&name), copies);
            let answer = ask(&mail, question).await;
            if !this.is_current(&mail) || this.place() != Some(Place::Sender) {
                return;
            }
            match answer {
                Ok(true) => this.open_accounts(Some("Saved")),
                Ok(false) => this.open_accounts(Some("This account is gone")),
                Err(error) => this.say(&format!("This is not saved: {error}")),
            }
        });
    }

    /// Asks for the passphrase, which confirms it too.
    pub fn remove_account(self: &Rc<Self>) {
        let page = &self.accounts;
        page.begin(match self.chosen() {
            Some(Who::Account(account)) => Purpose::Remove(account.address),
            Some(Who::Calendar(calendar)) => Purpose::RemoveCalendar(calendar.name),
            None => return self.say("There is nothing to remove"),
        });
        self.turn_to("form");
        page.pass.grab_focus();
    }

    /// Back to where the form was opened, unless something is being changed.
    pub fn leave_form(self: &Rc<Self>) {
        let page = &self.accounts;
        if page.changing.get() {
            return;
        }
        let adding = matches!(*page.purpose.borrow(), Purpose::AddCalendar);
        page.clear();
        match adding && page.from_days.get() {
            true => self.show_calendar(),
            false => self.show_accounts(),
        }
    }

    /// Sends what is in the form.
    fn change_accounts(self: &Rc<Self>) {
        let (code, body) = match self.accounts.request() {
            Ok(request) => request,
            Err(error) => return self.accounts.show_problem(&error.to_string()),
        };
        if self.accounts.changing.replace(true) {
            return;
        }
        self.accounts.problem.set_text("");
        self.accounts.pass.set_text("");
        // GTK complains if a field that has the focus is switched off.
        gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        self.accounts.wait(true);
        self.announce(self.accounts.what());
        let this = self.clone();
        glib::spawn_future_local(async move {
            while this.busy.replace(true) {
                glib::timeout_future(Duration::from_millis(5)).await;
            }
            let reply = command(code, body).await;
            this.accounts.changing.set(false);
            this.accounts.wait(false);
            this.show_change(code, reply).await;
            this.busy.set(false);
        });
    }

    async fn show_change(self: &Rc<Self>, code: u8, reply: io::Result<String>) {
        let page = &self.accounts;
        match reply {
            Ok(reply) => {
                let done = match code {
                    ADD => "The account is added",
                    REMOVE => "The account is removed",
                    ADD_CALENDAR => "The calendar is added",
                    _ => "The calendar is removed",
                };
                // Its connections ended, which may not have been noticed yet.
                self.forget();
                if reply != "unlocked" {
                    return self.start("Aether is locked", done, true);
                }
                self.read().await;
                if code != ADD_CALENDAR {
                    return self.open_accounts(Some(done));
                }
                self.show_calendar();
                self.say(done);
            }
            // It was refused before anything was closed.
            Err(error) if self.mail.borrow().is_some() => page.show_problem(&error.to_string()),
            Err(error) => {
                // Unlocked again, or locked by someone else meanwhile.
                self.find_out().await;
                if self.mail.borrow().is_some() {
                    self.turn_to("form");
                    page.show_problem(&error.to_string());
                } else {
                    page.clear();
                    self.problem.set_text(&error.to_string());
                }
            }
        }
    }

    /// While the daemon changes something, the start page says so instead of "locked".
    pub(super) fn show_changing(&self) {
        if self.accounts.changing.get() {
            self.title.set_text(self.accounts.what());
            self.pass.set_sensitive(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_is_said_in_words() {
        let status = "unlocked 1=synced@12 2=synced@3,refused-2,no-access-1 3=backoff-4 \
            5=login-refused 6=fetching outbox=3:login-refused,4:untrusted-certificate,5:login-refused";
        for (account, expected) in [
            (1, "up to date"),
            (
                2,
                "up to date, changes not accepted: 2, folders without access: 1",
            ),
            (
                3,
                "no connection, trying again, sending: the server refused the login",
            ),
            (4, "sending: the server's certificate is not trusted"),
            (5, "the server refused the login"),
            (6, "logged in, fetching mail"),
            (7, "not synced"),
            // Not account 1.
            (12, "not synced"),
        ] {
            assert_eq!(about(status, account), expected, "{account}");
        }
        assert_eq!(about("unlocked", 1), "not synced");
        // A daemon that is newer than the window.
        assert_eq!(about("unlocked 1=resting", 1), "resting");
    }
}
