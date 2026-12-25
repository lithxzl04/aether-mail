//! What is on the screen, and when it asks the daemon for what. Every question runs on another
//! thread, so a slow answer never holds up the window.
mod accounts;
mod letters;
mod writing;

use crate::{
    command::{ATTACHMENTS, COMMANDS, Command, FORMAT, MAILBOXES as OPEN_SIDE, Place, WRITE},
    html,
    list::{Entry, Order, follow, settle},
    places::{Line, View, lines, views},
    saving::{self, Download, patiently, short, why},
    show,
};
use accounts::Accounts;
use aether_ipc::{
    ARCHIVE, Attachment, File, INBOX, LOCK, MAIL_SOCKET, Mail, Moved, Refused, Row, SEEN, STARRED,
    STATUS, Sort, State, Stopper, Text, UNLOCK, control, endpoint, name,
};
use gtk4::{self as gtk, gdk, gio, glib, prelude::*};
use letters::{Letters, stuck};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    io,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use webkit6::{self as webkit, prelude::*};
use writing::Writing;
use zeroize::Zeroizing;

/// Rows in one question.
const ROWS: usize = 200;
/// Mailboxes in one question.
const MAILBOXES: usize = 100;
/// Where a message goes that is deleted for good.
pub const NOWHERE: &str = "nowhere";
/// The mouse waits this long after another page came. GTK takes two clicks within it as one.
const TWICE: Duration = Duration::from_millis(400);
/// How long a sentence stays in place of the key hints.
const SAID: Duration = Duration::from_secs(10);
/// How long WebKit may take to draw a mail. Some need all the memory there is, or never end.
const PATIENCE: Duration = Duration::from_secs(5);

/// Below this width the mailboxes and the page do not fit beside each other.
const NARROW: i32 = 800;
/// Below this one the buttons need a line of their own.
const CRAMPED: i32 = 660;
/// How wide the mailboxes are, and how wide a line of text may get.
const SIDE: i32 = 220;
const LINE: i32 = 840;
/// The name above the drafts and the outbox. GTK names a row after its class if nobody else does.
const OWN: &str = "This computer";
/// The orders of the list, as the menu above it names them.
const SORTS: [(Sort, &str); 4] = [
    (Sort::Newest, "Newest first"),
    (Sort::Unread, "Unread first"),
    (Sort::Sender, "By sender"),
    (Sort::Subject, "By subject"),
];
/// The pages whose keys are listed.
const EXPLAINED: [(Place, &str); 8] = [
    (Place::List, "Mail"),
    (Place::Message, "An open mail"),
    (Place::Mailboxes, "Mailboxes"),
    (Place::Files, "Attachments"),
    (Place::Write, "Writing"),
    (Place::Drafts, "Drafts"),
    (Place::Outbox, "Outbox"),
    (Place::Accounts, "Accounts"),
];

type Shared = Arc<Mutex<Mail>>;

/// What `z` takes back.
#[derive(Clone)]
enum Undo {
    /// A message that was archived or deleted.
    Moved(Row),
    /// A draft that was sent.
    Sent(i64),
    /// A draft that was thrown away.
    Thrown(i64),
}

/// What the line at the bottom tells until the user does something.
#[derive(Clone, Copy, Default)]
struct Trouble {
    refused: Refused,
    /// Mail in the outbox that needs the user.
    stuck: usize,
}

/// What the window shows of all mail, at one moment.
struct News {
    revision: u64,
    messages: Vec<i64>,
    views: Vec<View>,
    /// How many drafts there are on this computer, and how many mails in the outbox.
    kept: [usize; 2],
    trouble: Trouble,
}

pub struct Window {
    window: gtk::ApplicationWindow,
    /// The mailboxes, and buttons that are always there.
    side: gtk::Box,
    /// Leads from there to the page if only one of them fits.
    side_back: gtk::Button,
    side_buttons: [gtk::Button; 4],
    /// The page and what is above and below it.
    main: gtk::Box,
    narrow: Cell<bool>,
    /// Whether the keys go to the mailboxes and not to the page.
    choosing: Cell<bool>,
    /// One for each [`Place`], and `start`.
    pages: gtk::Stack,
    title: gtk::Label,
    pass: gtk::PasswordEntry,
    again: gtk::Button,
    problem: gtk::Label,
    mailboxes: gtk::ListBox,
    /// The same ones, and the numbers behind the drafts and the outbox, which come after them.
    views: RefCell<Vec<View>>,
    kept: Cell<[usize; 2]>,
    /// What is at the side, line by line.
    lines: RefCell<Vec<Line>>,
    /// The account whose mailboxes are shown. Empty if the user folded it, `None` before any choice.
    unfolded: RefCell<Option<String>>,
    /// What the list shows, and in which order.
    view: RefCell<View>,
    sorter: gtk::DropDown,
    /// The name of the page.
    heading: gtk::Label,
    empty: gtk::Label,
    list: gtk::ListView,
    selection: gtk::SingleSelection,
    order: Order,
    sender: gtk::Label,
    subject: gtk::Label,
    date: gtk::Label,
    attached: gtk::Label,
    /// Says what is missing of the text.
    about: gtk::Label,
    text: gtk::TextView,
    scrolled: gtk::ScrolledWindow,
    /// The page with the open message.
    message: gtk::Box,
    /// Takes the place of the text. From the first message with HTML until Aether is locked,
    /// because WebKit needs a while to start.
    canvas: RefCell<Option<webkit::WebView>>,
    /// The HTML in it.
    drawn: RefCell<String>,
    /// Whether the user wants HTML where there is some.
    formatted: Cell<bool>,
    /// A sentence or how far something is, with a button that belongs to it. Hidden otherwise.
    status: gtk::Box,
    hints: gtk::Label,
    undo: gtk::Button,
    stop: gtk::Button,
    /// What the mouse can do on this page. All buttons are always in it, and most are hidden.
    bar: gtk::Box,
    lead: gtk::Box,
    acts: gtk::Box,
    buttons: RefCell<Vec<(&'static Command, gtk::Button)>>,
    /// All keys, and the page before.
    keys: gtk::ScrolledWindow,
    before_keys: RefCell<(String, Option<gtk::Widget>)>,
    /// Whether the open message has HTML.
    has_html: Cell<bool>,
    /// How many sentences were shown there.
    said: Cell<u32>,
    /// Says how many changes were refused, with a button to hide that, and what is stuck.
    notice: gtk::Box,
    notice_text: gtk::Label,
    hide: gtk::Button,
    trouble: Cell<Trouble>,
    /// The connection for questions, while Aether is unlocked.
    mail: RefCell<Option<Shared>>,
    /// Whether something finds out or changes if Aether is unlocked.
    busy: Cell<bool>,
    /// The rows GTK keeps ready, by message.
    bound: RefCell<HashMap<i64, gtk::ListItem>>,
    /// What those rows and the open message show. A key changes only that.
    shown: RefCell<HashMap<i64, Row>>,
    wanted: RefCell<Vec<i64>>,
    loading: Cell<bool>,
    /// The open message.
    open: Cell<Option<i64>>,
    /// Whether more of its text may arrive.
    partial: Cell<bool>,
    /// The last one at the end.
    moved: RefCell<Vec<Undo>>,
    /// The attachments of the open message as the message itself names them.
    known: RefCell<Vec<Attachment>>,
    /// The same as the server names them now, which is needed to save them.
    files: RefCell<Vec<File>>,
    file_list: gtk::ListBox,
    /// The connection that asks the server for them.
    asking: RefCell<Option<Rc<Stopper>>>,
    /// What is saved next, with its message.
    queue: RefCell<VecDeque<(Row, File)>>,
    /// Whether something is being saved, and the connection for that.
    saving: Cell<bool>,
    fetching: RefCell<Option<Stopper>>,
    /// How far it is, for the bottom line.
    progress: RefCell<String>,
    accounts: Accounts,
    writing: Writing,
    letters: Letters,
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

/// Another connection for questions that can take minutes. They would hold up all the others.
async fn connect() -> io::Result<(Mail, Stopper)> {
    elsewhere(|| {
        let mail = Mail::open(&endpoint()?.with_file_name(MAIL_SOCKET))?;
        let stopper = mail.stopper()?;
        Ok((mail, stopper))
    })
    .await
}

fn select(list: &gtk::ListBox, at: i32) {
    if let Some(row) = list.row_at_index(at) {
        list.select_row(Some(&row));
        row.grab_focus();
    }
}

/// Moves the selection by some lines, at most to either end.
fn step(list: &gtk::ListBox, by: i32) {
    // Headings are children of the list too.
    let last = (0..).take_while(|at| list.row_at_index(*at).is_some());
    let last = last.count() as i32 - 1;
    let at = list.selected_row().map_or(0, |row| row.index());
    select(list, at.saturating_add(by).clamp(0, last.max(0)));
}

/// A line of a list with two texts.
fn row_of(name: &str, more: &str, spoken: &str) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let left = label("title-line");
    left.set_text(name);
    left.set_hexpand(true);
    let right = label("quiet");
    right.set_text(more);
    line.append(&left);
    line.append(&right);
    let row = gtk::ListBoxRow::builder().child(&line).build();
    row.update_property(&[gtk::accessible::Property::Label(spoken)]);
    row
}

/// The first of these icons that the user's theme has.
fn icon(names: &str) -> Option<gtk::Image> {
    let theme = gtk::IconTheme::for_display(&gdk::Display::default()?);
    let mut names = names.split_whitespace();
    names
        .find(|name| theme.has_icon(name))
        .map(gtk::Image::from_icon_name)
}

/// Puts an icon on a button, or its name if there is none. The tip says the rest.
fn face(button: &gtk::Button, name: &str, image: &str, key: &str) {
    match icon(image) {
        Some(image) => {
            button.set_child(Some(&image));
            button.set_tooltip_text(Some(&format!("{name} ({key})")));
            button.update_property(&[gtk::accessible::Property::Label(name)]);
        }
        None => {
            button.set_label(name);
            button.set_tooltip_text(Some(key));
        }
    }
}

/// A line at the side. `kept` counts the drafts and the outbox.
fn side_row(line: &Line, kept: [usize; 2]) -> gtk::ListBoxRow {
    let own = |image, name: &str, count: usize| {
        let shown = if count > 0 {
            count.to_string()
        } else {
            String::new()
        };
        (image, name.to_owned(), shown, format!("{name}, {count}"))
    };
    let (image, name, count, spoken) = match line {
        Line::Mailbox(view) => {
            let (name, spoken) = (view.name.clone(), view.title());
            (view.icon(), name, String::new(), spoken)
        }
        Line::Account(name, open) => {
            let image = match open {
                true => "pan-down-symbolic",
                false => "pan-end-symbolic",
            };
            (image, name.clone(), String::new(), name.clone())
        }
        Line::Drafts => own("document-edit-symbolic", "Drafts here", kept[0]),
        Line::Outbox => own("mail-send-symbolic", "Outbox", kept[1]),
    };
    let row = row_of(&name, &count, &spoken);
    if let (Some(line), Some(image)) = (row.child().and_downcast::<gtk::Box>(), icon(image)) {
        line.prepend(&image);
    }
    match line {
        Line::Mailbox(view) if view.id.is_some() => row.add_css_class("inside"),
        Line::Mailbox(_) => {}
        Line::Account(name, open) => {
            row.add_css_class("account");
            row.set_tooltip_text(Some(name));
            row.update_state(&[gtk::accessible::State::Expanded(Some(*open))]);
        }
        // They stand together below this name.
        Line::Drafts | Line::Outbox => row.set_widget_name(OWN),
    }
    row
}

/// A message as far as it is here.
struct Found {
    row: Row,
    text: Text,
    html: Option<String>,
    /// Whether there may be more of it on the server.
    partial: bool,
}

/// Looks up a message, with its HTML if that is `wanted`.
fn find(mail: &mut Mail, id: i64, wanted: bool) -> io::Result<Option<Found>> {
    let (Some(row), Some(text)) = (mail.rows(&[id])?.pop(), mail.text(id)?) else {
        return Ok(None);
    };
    let wanted = wanted && text.html;
    let html = if wanted { mail.html(id)? } else { None };
    let partial = matches!(text.state, State::Waiting | State::Cut) || (wanted && html.is_none());
    Ok(Some(Found {
        row,
        text,
        html,
        partial,
    }))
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
    let unread = row.is_some_and(|row| !row.has(SEEN));
    let starred = row.is_some_and(|row| row.has(STARRED));
    let texts = match (row, now()) {
        (Some(row), Some(now)) => [
            if starred { "★" } else { "☆" }.to_owned(),
            name(&row.sender).to_owned(),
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
        match starred {
            true => label.add_css_class("starred"),
            false => label.remove_css_class("starred"),
        }
        next = label.next_sibling();
    }
    let mut spoken = texts[1..].join(", ");
    for (set, word) in [(starred, "starred"), (unread, "unread")] {
        if set {
            spoken = format!("{word}, {spoken}");
        }
    }
    item.set_accessible_label(&spoken);
}

fn line() -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    for (class, width, grow) in [
        ("star", 22, false),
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
        if class == "quiet" {
            label.set_xalign(1.0);
        }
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
        // The colours are dark. GTK's own parts, such as menus, have to fit to them.
        if let Some(settings) = gtk::Settings::default() {
            // The name since GTK 4.20, where the old one is only a warning.
            let new = "gtk-interface-color-scheme";
            let dark = settings.find_property(new).and_then(|scheme| {
                glib::EnumClass::with_type(scheme.value_type())?.to_value_by_nick("dark")
            });
            match dark {
                Some(dark) => settings.set_property_from_value(new, &dark),
                None => settings.set_gtk_application_prefer_dark_theme(true),
            }
        }
        if let Some(name) = app.application_id() {
            gtk::Window::set_default_icon_name(&name);
        }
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
            side: gtk::Box::new(gtk::Orientation::Vertical, 6),
            side_back: gtk::Button::new(),
            side_buttons: Default::default(),
            main: gtk::Box::new(gtk::Orientation::Vertical, 0),
            narrow: Cell::new(false),
            choosing: Cell::new(false),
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
                .build(),
            problem: gtk::Label::builder()
                .css_classes(["error"])
                .wrap(true)
                .build(),
            mailboxes: gtk::ListBox::new(),
            views: RefCell::default(),
            kept: Cell::default(),
            lines: RefCell::default(),
            unfolded: RefCell::default(),
            view: RefCell::new(View::inboxes()),
            sorter: gtk::DropDown::from_strings(&SORTS.map(|(_, name)| name)),
            heading: label("heading"),
            empty: gtk::Label::builder()
                .css_classes(["quiet"])
                .label("No mail here")
                .build(),
            list: gtk::ListView::new(Some(selection.clone()), None::<gtk::ListItemFactory>),
            selection,
            order,
            sender: label("sender"),
            subject: label("subject"),
            date: label("quiet"),
            attached: label("quiet"),
            about: label("about"),
            text: gtk::TextView::builder()
                .editable(false)
                .cursor_visible(false)
                .wrap_mode(gtk::WrapMode::WordChar)
                .build(),
            scrolled: gtk::ScrolledWindow::builder().vexpand(true).build(),
            message: gtk::Box::new(gtk::Orientation::Vertical, 0),
            canvas: RefCell::default(),
            drawn: RefCell::default(),
            formatted: Cell::new(true),
            status: gtk::Box::new(gtk::Orientation::Horizontal, 12),
            hints: label("hints"),
            undo: gtk::Button::with_label("Undo (z)"),
            stop: gtk::Button::with_label("Stop (x)"),
            bar: gtk::Box::new(gtk::Orientation::Horizontal, 6),
            lead: gtk::Box::new(gtk::Orientation::Horizontal, 2),
            acts: gtk::Box::builder()
                .accessible_role(gtk::AccessibleRole::Toolbar)
                .spacing(2)
                .halign(gtk::Align::End)
                .build(),
            buttons: RefCell::default(),
            keys: gtk::ScrolledWindow::builder().focusable(true).build(),
            before_keys: RefCell::default(),
            has_html: Cell::new(false),
            said: Cell::new(0),
            notice: gtk::Box::new(gtk::Orientation::Horizontal, 12),
            notice_text: label("notice-text"),
            hide: gtk::Button::with_label("Hide (x)"),
            trouble: Cell::default(),
            mail: RefCell::default(),
            busy: Cell::new(false),
            bound: RefCell::default(),
            shown: RefCell::default(),
            wanted: RefCell::default(),
            loading: Cell::new(false),
            open: Cell::new(None),
            partial: Cell::new(false),
            moved: RefCell::default(),
            known: RefCell::default(),
            files: RefCell::default(),
            file_list: gtk::ListBox::new(),
            asking: RefCell::default(),
            queue: RefCell::default(),
            saving: Cell::new(false),
            fetching: RefCell::default(),
            progress: RefCell::default(),
            accounts: Accounts::new(),
            writing: Writing::new(),
            letters: Letters::new(),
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
        let name = self
            .window
            .application()
            .and_then(|app| app.application_id());
        if let Some(image) = icon(name.as_deref().unwrap_or_default()) {
            image.set_pixel_size(96);
            start.append(&image);
        }
        start.append(&self.title);
        start.append(&self.pass);
        start.append(&self.problem);
        start.append(&self.again);

        let scrolled = || gtk::ScrolledWindow::builder().vexpand(true);
        let mailboxes = scrolled().child(&self.mailboxes).build();
        mailboxes.set_hscrollbar_policy(gtk::PolicyType::Never);
        self.mailboxes.set_header_func(|row, before| {
            let own = |row: &gtk::ListBoxRow| row.widget_name() == OWN;
            let name = (own(row) && !before.is_some_and(own)).then(|| {
                let name = label("group");
                name.set_text(OWN);
                name
            });
            row.set_header(name.as_ref());
        });
        let [write, accounts, keys, lock] = &self.side_buttons;
        write.add_css_class("main");
        let below = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        for button in [accounts, keys, lock] {
            button.set_hexpand(true);
            below.append(button);
        }
        self.side.add_css_class("side");
        self.side.set_width_request(SIDE);
        self.side.append(&self.side_back);
        self.side.append(write);
        self.side.append(&mailboxes);
        self.side.append(&below);
        let mail = gtk::Overlay::new();
        mail.set_child(Some(&scrolled().child(&self.list).build()));
        self.empty.set_valign(gtk::Align::Center);
        self.empty.set_can_target(false);
        mail.add_overlay(&self.empty);

        let header = gtk::Box::new(gtk::Orientation::Vertical, 6);
        header.add_css_class("header");
        let whom = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        self.sender.set_hexpand(true);
        whom.append(&self.sender);
        whom.append(&self.date);
        header.append(&self.subject);
        header.append(&whom);
        header.append(&self.attached);
        self.attached.set_wrap(true);
        self.attached.set_lines(3);
        self.about.set_wrap(true);
        self.message.append(&header);
        self.message.append(&self.about);
        self.scrolled.set_child(Some(&self.text));
        self.message.append(&self.scrolled);

        self.pages.add_named(&start, Some("start"));
        self.pages.add_named(&self.accounts.page, Some("accounts"));
        self.pages.add_named(&self.accounts.form, Some("form"));
        self.pages.add_named(&self.accounts.sender, Some("sender"));
        self.pages.add_named(&self.writing.page, Some("write"));
        self.pages.add_named(&self.letters.page, Some("letters"));
        self.pages.add_named(&mail, Some("list"));
        self.pages.add_named(&self.message, Some("message"));
        let files = scrolled().child(&self.file_list).build();
        self.pages.add_named(&files, Some("files"));
        self.pages.add_named(&self.keys, Some("keys"));
        self.pages.set_vexpand(true);
        // Or the widest page would set how narrow the window can be.
        self.pages.set_hhomogeneous(false);
        self.bar.add_css_class("bar");
        self.heading.set_hexpand(true);
        self.sorter.set_valign(gtk::Align::Center);
        self.sorter
            .update_property(&[gtk::accessible::Property::Label("Order of the list")]);
        let place = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        place.append(&self.lead);
        place.append(&self.heading);
        place.append(&self.sorter);
        self.bar.append(&place);
        self.bar.append(&self.acts);
        self.main.set_hexpand(true);
        self.main.append(&self.bar);
        self.main.append(&self.pages);
        self.notice.add_css_class("notice");
        self.notice.set_visible(false);
        self.notice_text.set_hexpand(true);
        self.notice_text.set_wrap(true);
        self.notice.append(&self.notice_text);
        self.notice.append(&self.hide);
        self.main.append(&self.notice);
        self.status.add_css_class("notice");
        self.status.set_visible(false);
        self.hints.set_hexpand(true);
        self.status.append(&self.hints);
        self.status.append(&self.undo);
        self.status.append(&self.stop);
        self.main.append(&self.status);
        let all = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        all.append(&self.side);
        all.append(&self.main);
        self.window.set_child(Some(&all));

        let name = |widget: &gtk::Widget, name| {
            widget.update_property(&[gtk::accessible::Property::Label(name)]);
        };
        name(self.pass.upcast_ref(), "Passphrase");
        name(self.mailboxes.upcast_ref(), "Mailboxes");
        name(self.file_list.upcast_ref(), "Attachments");
        name(self.text.upcast_ref(), "Message");
        // The text has the focus, and may be empty.
        let about = gtk::accessible::Relation::DescribedBy(&[self.about.upcast_ref()]);
        self.text.update_relation(&[about]);
    }

    fn connect(self: &Rc<Self>) {
        let factory = gtk::SignalListItemFactory::new();
        let this = Rc::downgrade(self);
        let weak = this.clone();
        factory.connect_setup(move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                let line = line();
                let click = gtk::GestureClick::new();
                let (weak, clicked) = (weak.clone(), item.downgrade());
                // GTK could open with one click too, but then the selection follows the pointer,
                // and `d` would delete whatever is below it.
                click.connect_released(move |click, times, x, y| {
                    if let (Some(this), Some(item), Some(line)) =
                        (weak.upgrade(), clicked.upgrade(), click.widget())
                        && times == 1
                        && line.contains(x, y)
                    {
                        this.selection.set_selected(item.position());
                        let star = line.first_child();
                        let star = star.is_some_and(|star| x < f64::from(star.width()));
                        match star {
                            true => this.mark(STARRED, None),
                            false => this.open_selected(),
                        }
                    }
                });
                line.add_controller(click);
                item.set_child(Some(&line));
            }
        });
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
        self.mailboxes.connect_row_activated(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.open_mailbox();
            }
        });
        let weak = this.clone();
        // Or a click would put a file on the disk that was only looked at.
        self.file_list.set_activate_on_single_click(false);
        self.file_list.connect_row_activated(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.save_selected();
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
                match this.pass.is_visible() {
                    true => this.unlock(),
                    false => this.look(),
                }
            }
        });
        let weak = this.clone();
        self.hide.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.dismiss();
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

        let weak = this.clone();
        // With Tab or a click too.
        self.window.connect_focus_widget_notify(move |window| {
            let focus = gtk::prelude::GtkWindowExt::focus(window);
            if let (Some(this), Some(focus)) = (weak.upgrade(), focus) {
                this.choose(focus.is_ancestor(&this.side));
            }
        });
        let weak = this.clone();
        self.window.connect_realize(move |window| {
            let weak = weak.clone();
            if let Some(surface) = window.surface() {
                surface.connect_layout(move |_, width, _| {
                    // Nothing may change while GTK still lays out the window.
                    let weak = weak.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(this) = weak.upgrade() {
                            this.fit(width);
                        }
                    });
                });
            }
        });
        let weak = this.clone();
        self.sorter.connect_selected_notify(move |_| {
            if let Some(this) = weak.upgrade() {
                this.announce(SORTS[this.sorter.selected() as usize].1);
                this.reload();
            }
        });
        let [write, accounts, keys, lock] = &self.side_buttons;
        write.set_label(WRITE);
        write.set_tooltip_text(Some("C"));
        face(&self.side_back, "Back", "go-previous-symbolic", "H");
        self.side_back.set_halign(gtk::Align::Start);
        face(
            accounts,
            "Accounts",
            "avatar-default-symbolic",
            "A in the mailboxes",
        );
        face(keys, "All keys", "input-keyboard-symbolic", "?");
        face(lock, "Lock", "system-lock-screen-symbolic", "Ctrl+L");
        self.press(&self.side_back, |w| w.leave_mailboxes());
        self.press(write, Window::write);
        self.press(accounts, Window::show_accounts);
        self.press(keys, Window::show_keys);
        self.press(lock, Window::lock);
        self.press(&self.undo, Window::take_back);
        self.press(&self.stop, Window::stop);
        self.explain_keys();

        self.accounts.connect(self);
        self.writing.connect(self);
        self.letters.connect(self);

        let keys = gtk::ShortcutController::new();
        // Before the mail, because a field in it can take the focus by itself and with it every key.
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        for command in COMMANDS {
            let weak = this.clone();
            let run = gtk::CallbackAction::new(move |_, _| match weak.upgrade() {
                Some(this) if this.takes(command) => {
                    (command.run)(&this);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            });
            let trigger = gtk::ShortcutTrigger::parse_string(command.keys);
            keys.add_shortcut(gtk::Shortcut::new(trigger, Some(run)));
        }
        self.window.add_controller(keys);
        for command in COMMANDS.iter().filter(|c| !c.button.is_empty()) {
            let button = gtk::Button::new();
            let key = self.key(command).unwrap_or_default();
            face(&button, command.button, command.icon, &key);
            if command.button == WRITE || command.button == "Send" {
                button.add_css_class("main");
            }
            self.press(&button, command.run);
            if command.apart {
                button.add_css_class("apart");
            }
            match command.leads() {
                true => self.lead.append(&button),
                false => self.acts.append(&button),
            }
            self.buttons.borrow_mut().push((command, button));
        }
        // The window has to stay as long as GTK shows it. Not until `destroy`, which only comes once
        // nobody holds it any more.
        let this = RefCell::new(Some(self.clone()));
        self.window.connect_close_request(move |_| {
            if this.borrow().as_ref().is_some_and(Self::stores_first) {
                return glib::Propagation::Stop;
            }
            if let Some(this) = this.take() {
                this.halt();
            }
            glib::Propagation::Proceed
        });
    }

    /// Lets a button do something.
    fn press(self: &Rc<Self>, button: &gtk::Button, run: fn(&Rc<Self>)) {
        // The selection keeps the focus, so keys go on working after a click.
        button.set_focus_on_click(false);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                run(&this);
            }
        });
    }

    /// Gives the keys to the page that is shown, unless it has them. The page before may have them
    /// still, and GTK would soon give them to the next button.
    fn focus_page(&self) {
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window);
        if let Some(page) = self.pages.visible_child()
            && !focus.is_some_and(|one| one.is_ancestor(&page))
        {
            page.child_focus(gtk::DirectionType::TabForward);
        }
    }

    /// Lets the keys go to the mailboxes, or to the page again.
    fn choose(&self, on: bool) {
        if self.choosing.replace(on) != on {
            self.show_side();
        }
    }

    /// Shows the mailboxes beside the page, or only one of the two if there is no room for both.
    fn show_side(&self) {
        let (place, narrow) = (self.place(), self.narrow.get());
        let choosing = self.choosing.get() && place.is_some();
        self.side
            .set_visible(place.is_some() && (choosing || !narrow));
        self.side.set_hexpand(narrow);
        self.side_back.set_visible(narrow);
        self.main.set_visible(!(choosing && narrow));
        // What is typed there has to be finished or left first.
        let typing = matches!(place, Some(Place::Form | Place::Sender | Place::Write));
        self.side.set_sensitive(!typing);
        if choosing {
            return;
        }
        // Marks what is on the screen.
        let (lines, view) = (self.lines.borrow(), self.view.borrow());
        let find = |wanted| lines.iter().position(|line| line.is(&wanted));
        let at = match place {
            Some(Place::Drafts) => find(Line::Drafts),
            Some(Place::Outbox) => find(Line::Outbox),
            Some(Place::Accounts | Place::Form | Place::Sender) => None,
            // Or its account, if that is folded.
            _ => find(Line::Mailbox(view.clone()))
                .or_else(|| find(Line::Account(view.account.clone(), false))),
        };
        let row = at.and_then(|at| self.mailboxes.row_at_index(at as i32));
        self.mailboxes.select_row(row.as_ref());
    }

    /// Arranges everything for the width of the window.
    fn fit(&self, width: i32) {
        let narrow = width < NARROW;
        if self.narrow.replace(narrow) != narrow {
            self.show_side();
            self.show_bar();
        }
        self.bar.set_orientation(match width < CRAMPED {
            true => gtk::Orientation::Vertical,
            false => gtk::Orientation::Horizontal,
        });
        let room = if narrow { width } else { width - SIDE };
        for text in [&self.text, self.writing.text()] {
            text.set_right_margin((room - LINE).max(0));
        }
    }

    /// The page on the screen.
    fn place(&self) -> Option<Place> {
        match self.pages.visible_child_name().as_deref() {
            Some("accounts") => Some(Place::Accounts),
            Some("form") => Some(Place::Form),
            Some("sender") => Some(Place::Sender),
            Some("write") => Some(Place::Write),
            Some("letters") if self.letters.outbox.get() => Some(Place::Outbox),
            Some("letters") => Some(Place::Drafts),
            Some("list") => Some(Place::List),
            Some("message") => Some(Place::Message),
            Some("files") => Some(Place::Files),
            Some("keys") => Some(Place::Keys),
            _ => None,
        }
    }

    /// Where the keys go.
    fn target(&self) -> Option<Place> {
        let place = self.place()?;
        Some(if self.choosing.get() {
            Place::Mailboxes
        } else {
            place
        })
    }

    /// Whether a command works with what has the keys. An open menu has all of them.
    fn takes(&self, command: &Command) -> bool {
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window);
        let menu = focus.is_some_and(|one| one.ancestor(gtk::Popover::static_type()).is_some());
        let view = self.view.borrow();
        let target = self.target().filter(|_| !menu);
        target.is_some_and(|place| command.works(place, view.role.as_deref()))
    }

    fn turn_to(&self, page: &str) {
        let mut turned = self.pages.visible_child_name().as_deref() != Some(page);
        if self.choosing.replace(false) {
            turned |= self.narrow.get();
            // GTK complains if something that has the focus is switched off.
            gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        }
        self.pages.set_visible_child_name(page);
        self.show_side();
        // Or the second half of a double-click would hit what is there now, such as a message
        // that is then marked as read.
        if let (true, Some(all)) = (turned, self.window.child()) {
            all.set_can_target(false);
            glib::timeout_add_local_once(TWICE, move || all.set_can_target(true));
        }
        // What can be undone stays, on any page but the first.
        match self.undo.is_visible() && page != "start" {
            true => self.show_bar(),
            false => self.show_hints(),
        }
    }

    /// The first key of a command, as the keyboard names it.
    fn key(&self, command: &Command) -> Option<String> {
        let key = gtk::ShortcutTrigger::parse_string(command.keys.split('|').next()?)?;
        Some(key.to_label(&WidgetExt::display(&self.window)).into())
    }

    fn show_bar(&self) {
        let (place, view) = (self.place(), self.view.borrow());
        for (command, button) in &*self.buttons.borrow() {
            let useful = match command.button {
                // Wide windows have them at the side.
                OPEN_SIDE | WRITE => self.narrow.get(),
                // More may be found on the server.
                ATTACHMENTS => self.partial.get() || !self.known.borrow().is_empty(),
                FORMAT => self.has_html.get(),
                _ => true,
            };
            let works = place.is_some_and(|place| command.works(place, view.role.as_deref()));
            button.set_visible(useful && works);
        }
        self.heading.set_text(&match place {
            Some(Place::List) => view.title(),
            Some(Place::Accounts) => "Accounts".into(),
            Some(Place::Drafts) => "Drafts on this computer".into(),
            Some(Place::Outbox) => "Outbox".into(),
            Some(Place::Files) if self.asking.borrow().is_some() => {
                "Attachments (asking the server)".into()
            }
            Some(Place::Files) => "Attachments".into(),
            Some(Place::Keys) => "All keys".into(),
            _ => String::new(),
        });
        self.sorter.set_visible(place == Some(Place::List));
        self.bar.set_visible(place.is_some());
    }

    /// Shows how far something is that is being saved, or nothing.
    fn show_hints(&self) {
        self.show_bar();
        let progress = self.progress.borrow();
        self.hints.set_text(&progress);
        self.hints.remove_css_class("said");
        self.undo.set_visible(false);
        self.stop.set_visible(!progress.is_empty());
        self.status.set_visible(!progress.is_empty());
    }

    /// Fills the page with all keys.
    fn explain_keys(&self) {
        let groups = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(3)
            .valign(gtk::Align::Start)
            .css_classes(["keys"])
            .build();
        for (place, name) in EXPLAINED {
            let lines = gtk::Grid::builder()
                .column_spacing(12)
                .row_spacing(4)
                .build();
            let title = label("title-line");
            title.add_css_class("unread");
            title.set_text(name);
            lines.attach(&title, 0, 0, 2, 1);
            let commands = COMMANDS.iter().filter(|command| command.place == place);
            for (at, command) in (1..).zip(commands) {
                let (key, does) = (label("quiet"), label("title-line"));
                key.set_text(&self.key(command).unwrap_or_default());
                does.set_text(command.label);
                lines.attach(&key, 0, at, 1, 1);
                lines.attach(&does, 1, at, 1, 1);
            }
            let place = gtk::FlowBoxChild::builder().focusable(false).child(&lines);
            groups.append(&place.build());
        }
        self.keys.set_child(Some(&groups));
    }

    pub fn show_keys(self: &Rc<Self>) {
        if let Some(page) = self.pages.visible_child_name()
            && page != "keys"
        {
            let focus = gtk::prelude::GtkWindowExt::focus(&self.window);
            self.before_keys.replace((page.into(), focus));
            self.turn_to("keys");
            self.keys.grab_focus();
        }
    }

    pub fn leave_keys(&self) {
        let (page, focus) = self.before_keys.take();
        self.turn_to(&page);
        if !focus.is_some_and(|one| one.is_ancestor(&self.pages) && one.grab_focus()) {
            self.focus_page();
        }
    }

    pub fn scroll_keys(&self, part: f64) {
        let place = self.keys.vadjustment();
        place.set_value(place.value() + part * place.page_size());
    }

    /// The first page: a title, and a passphrase or a button to try again.
    fn start(&self, title: &str, problem: &str, locked: bool) {
        self.title.set_text(title);
        self.problem.set_text(problem);
        self.pass.set_visible(locked);
        self.pass.set_sensitive(true);
        self.again
            .set_label(if locked { "Unlock" } else { "Try again" });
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
            // A lock must not wait for long, also if the draft cannot be stored.
            let writer = this.clone();
            let stored = glib::spawn_future_local(async move { writer.store_draft().await });
            let _ = glib::future_with_timeout(Duration::from_secs(1), stored).await;
            // The connections end as soon as Aether is locked, which clears the window.
            if let Err(error) = command(LOCK, Zeroizing::default()).await {
                this.say(&format!("Aether is not locked: {error}"));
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
            let news = Self::messages(&mail, (None, self.sort())).await?;
            Ok::<_, io::Error>((news, mail, changes))
        };
        match first.await {
            Ok((news, mail, changes)) => {
                // Someone may have been typing while Aether was unlocked elsewhere.
                self.pass.set_text("");
                self.mail.replace(Some(mail.clone()));
                self.turn_view(View::inboxes());
                let revision = news.revision;
                self.show_order(news.messages);
                self.show_mailboxes(news.views, news.kept);
                self.show_trouble(news.trouble);
                self.turn_to("list");
                self.list.grab_focus();
                let this = self.clone();
                glib::spawn_future_local(async move {
                    // It ends with an error in any case.
                    let _ = this.follow(&mail, changes, revision).await;
                    // Otherwise that was done already, and this could be another session.
                    if this.is_current(&mail) {
                        this.forget();
                    }
                    this.look();
                });
            }
            Err(error) => {
                self.start("Aether cannot show mail", &error.to_string(), false);
            }
        }
    }

    fn sort(&self) -> Sort {
        SORTS[self.sorter.selected() as usize].0
    }

    /// What the list shows: the mailbox, or `None` for all inboxes, and the order.
    fn asked(&self) -> (Option<i64>, Sort) {
        (self.view.borrow().id, self.sort())
    }

    async fn messages(mail: &Shared, (mailbox, sort): (Option<i64>, Sort)) -> io::Result<News> {
        ask(mail, move |mail| {
            let all = mail.mailboxes()?;
            let shown = all.mailboxes.iter().filter(|other| match mailbox {
                Some(id) => other.id == id,
                None => other.role.as_deref() == Some(INBOX),
            });
            // shortcut: only the first 100 accounts, ask more than once when someone has more.
            let ids: Vec<_> = shown.map(|mailbox| mailbox.id).take(MAILBOXES).collect();
            let messages = mail.order(&ids, sort)?.messages;
            let outbox = mail.outbox()?;
            Ok(News {
                // The first revision counts, so a change in between is not missed.
                revision: all.revision,
                messages,
                kept: [mail.drafts()?.len(), outbox.len()],
                trouble: Trouble {
                    refused: all.refused,
                    stuck: outbox.iter().filter(|one| stuck(one)).count(),
                },
                views: views(all),
            })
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
            let asked = self.asked();
            let news = Self::messages(mail, asked).await?;
            revision = news.revision;
            // Otherwise another mailbox was opened meanwhile, which asks for its own.
            if self.asked() == asked {
                self.show_order(match asked.1 {
                    Sort::Unread => settle(&self.order.ids(), news.messages),
                    _ => news.messages,
                });
            }
            self.show_mailboxes(news.views, news.kept);
            self.show_trouble(news.trouble);
            self.look_at_letters(mail).await?;
            // Flags may have changed without a new order.
            let bound: Vec<_> = self.bound.borrow().keys().copied().collect();
            let shown = bound.into_iter().chain(self.open.get());
            shown.for_each(|id| self.want(id));
            if self.partial.get() {
                self.look_again(mail, false).await;
            }
        }
    }

    fn show_order(&self, ids: Vec<i64>) {
        let (old, at) = (self.order.ids(), self.selection.selected());
        let selected = self.order.id(at);
        let position = follow(&old, at as usize, &ids);
        self.empty.set_visible(ids.is_empty());
        self.order.set(ids);
        if let Some(position) = position {
            self.selection.set_selected(position);
            // The line that had the focus is gone.
            if self.order.id(position) != selected && self.target() == Some(Place::List) {
                self.go(0);
            }
        }
    }

    /// Lets the list show something else. Its messages come later.
    fn turn_view(&self, view: View) {
        let name = view.title();
        let name = gtk::accessible::Property::Label(&name);
        self.list.update_property(&[name]);
        self.view.replace(view);
        self.order.set(Vec::new());
        // It is not known yet.
        self.empty.set_visible(false);
    }

    /// Lists the mailboxes at the side, if they are others than before.
    fn show_mailboxes(&self, views: Vec<View>, kept: [usize; 2]) {
        if *self.views.borrow() == views && self.kept.get() == kept {
            return;
        }
        self.views.replace(views);
        self.kept.set(kept);
        self.show_lines();
    }

    /// Fills the side. What was selected there stays selected.
    fn show_lines(&self) {
        let lines = lines(&self.views.borrow(), self.unfolded.borrow().as_deref());
        let at = self.mailboxes.selected_row().map(|row| row.index());
        let was = at.and_then(|at| self.lines.borrow().get(at as usize).cloned());
        self.mailboxes.remove_all();
        for line in &lines {
            self.mailboxes.append(&side_row(line, self.kept.get()));
        }
        let same = was.and_then(|was| lines.iter().position(|line| line.is(&was)));
        self.lines.replace(lines);
        self.show_side();
        if let (true, Some(at)) = (self.choosing.get(), at) {
            step(&self.mailboxes, same.map_or(at, |same| same as i32));
        }
    }

    /// Lets the keys go to the mailboxes.
    pub fn enter_mailboxes(&self) {
        let at = self.mailboxes.selected_row().map_or(0, |row| row.index());
        self.choose(true);
        select(&self.mailboxes, at);
    }

    /// Back to the page, as it was.
    pub fn leave_mailboxes(&self) {
        self.choose(false);
        self.focus_page();
    }

    pub fn go_mailbox(&self, by: i32) {
        step(&self.mailboxes, by);
    }

    pub fn open_mailbox(self: &Rc<Self>) {
        let row = self.mailboxes.selected_row();
        let line = row.and_then(|row| self.lines.borrow().get(row.index() as usize).cloned());
        let view = match line {
            None => return,
            Some(Line::Account(name, open)) => {
                let unfolded = if open { String::new() } else { name };
                self.unfolded.replace(Some(unfolded));
                return self.show_lines();
            }
            Some(Line::Drafts) => {
                self.close();
                return self.show_drafts();
            }
            Some(Line::Outbox) => {
                self.close();
                return self.show_outbox();
            }
            Some(Line::Mailbox(view)) => view,
        };
        self.close();
        self.turn_view(view);
        self.turn_to("list");
        self.list.grab_focus();
        self.reload();
    }

    /// Asks for the messages of the list and shows them from the top.
    fn reload(self: &Rc<Self>) {
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        let (this, asked) = (self.clone(), self.asked());
        glib::spawn_future_local(async move {
            // Without a connection there is nothing to show, and `follow` notices that.
            let answer = Self::messages(&mail, asked).await;
            if let Ok(news) = answer
                && this.is_current(&mail)
                && this.asked() == asked
            {
                this.show_order(news.messages);
                this.show_mailboxes(news.views, news.kept);
                this.show_trouble(news.trouble);
                if this.target() == Some(Place::List) {
                    this.go(i64::MIN);
                }
            }
        });
    }

    /// Sorts the list in the next way.
    pub fn sort_next(&self) {
        let next = (self.sorter.selected() + 1) % SORTS.len() as u32;
        self.sorter.set_selected(next);
    }

    /// Drops all mail.
    fn forget(&self) {
        self.mail.take();
        self.wanted.take();
        self.shown.take();
        self.moved.take();
        self.halt();
        self.close();
        // WebKit's processes end with it.
        if let Some(canvas) = self.canvas.take() {
            self.message.remove(&canvas);
        }
        self.views.take();
        self.kept.take();
        self.lines.take();
        self.unfolded.take();
        self.mailboxes.remove_all();
        self.turn_view(View::inboxes());
        self.order.set(Vec::new());
        self.show_trouble(Trouble::default());
        self.accounts.forget();
        self.writing.clear();
        self.letters.forget();
        self.start("Aether is locked", "", true);
        self.show_changing();
    }

    fn close(&self) {
        self.open.set(None);
        self.partial.set(false);
        self.known.take();
        self.files.take();
        self.asking.take();
        self.file_list.remove_all();
        for label in [&self.sender, &self.subject, &self.date] {
            label.set_text("");
        }
        for label in [&self.attached, &self.about] {
            label.set_text("");
            label.set_visible(false);
        }
        // A new buffer, because the old one could still undo. Not `None`, which crashes GTK 4.24
        // if a screen reader looked at the text.
        let empty = gtk::TextBuffer::new(None);
        self.text.set_buffer(Some(&empty));
        if !self.drawn.take().is_empty()
            && let Some(canvas) = &*self.canvas.borrow()
        {
            match canvas.is_loading() {
                // It may be too busy to listen.
                true => canvas.terminate_web_process(),
                false => canvas.load_html("", None),
            }
        }
        self.show_plain();
    }

    /// Shows the text instead of the HTML.
    fn show_plain(&self) {
        self.scrolled.set_visible(true);
        if let Some(canvas) = &*self.canvas.borrow()
            && canvas.is_visible()
        {
            let focused = canvas.has_focus();
            canvas.set_visible(false);
            if focused {
                self.text.grab_focus();
            }
        }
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
            let open = self.open.get();
            ids.retain(|id| self.bound.borrow().contains_key(id) || open == Some(*id));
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
            let bound = |id: &i64| self.bound.borrow().contains_key(id);
            let open = self.open.get();
            self.shown
                .borrow_mut()
                .retain(|id, _| bound(id) || open == Some(*id));
            rows.into_iter().for_each(|row| self.refresh(row));
        }
    }

    /// Shows a message as it is now, wherever it is on the screen.
    fn refresh(&self, row: Row) {
        if let Some(item) = self.bound.borrow().get(&row.id) {
            fill(item, Some(&row));
        }
        if self.open.get() == Some(row.id) {
            self.show_state(&row);
        }
        self.shown.borrow_mut().insert(row.id, row);
    }

    /// Sets or clears a flag of the open or the selected message. Without `on` it becomes the
    /// opposite of what it is.
    pub fn mark(self: &Rc<Self>, flag: &'static str, on: Option<bool>) {
        let Some((shown, mail)) = self.current() else {
            return;
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let question = move |mail: &mut Mail| {
                // The flags on the screen may be older than the last change. If the message is
                // gone, its number can be another one's.
                let look = |mail: &mut Mail| {
                    let row = mail.rows(&[shown.id])?.pop();
                    Ok::<_, io::Error>(row.filter(|row| row.is(&shown)))
                };
                let Some(row) = look(mail)? else {
                    return Ok(None);
                };
                let on = on.unwrap_or(!row.has(flag));
                mail.flag(&row, flag, on)?;
                Ok(look(mail)?.map(|row| (row, on)))
            };
            let answer = ask(&mail, question).await;
            if !this.is_current(&mail) {
                return;
            }
            match answer {
                Ok(Some((row, now))) => {
                    this.refresh(row);
                    if on.is_none() {
                        this.announce(match (flag, now) {
                            (STARRED, true) => "starred",
                            (STARRED, false) => "star removed",
                            (_, true) => "read",
                            (_, false) => "unread",
                        });
                    }
                }
                // It is gone, and the list will show that.
                Ok(None) => {}
                Err(error) => this.say(&format!("The change is not stored: {error}")),
            }
        });
    }

    /// The open or the selected message, as it is on the screen.
    fn current(&self) -> Option<(Row, Shared)> {
        let mail = self.mail.borrow().clone();
        let selected = || self.order.id(self.selection.selected());
        let id = self.open.get().or_else(selected)?;
        let shown = self.shown.borrow().get(&id).cloned();
        shown.zip(mail)
    }

    /// Moves the open or the selected message to the archive, the trash or the inbox, or deletes
    /// it for good.
    pub fn relocate(self: &Rc<Self>, to: &'static str) {
        let Some((row, mail)) = self.current() else {
            return;
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            // The daemon goes by the server's name of the message, so this one is meant even if
            // another one has its number now.
            let asked = row.clone();
            let question = move |mail: &mut Mail| match to {
                NOWHERE => mail.destroy(&asked),
                to => mail.relocate(&asked, to),
            };
            let answer = ask(&mail, question).await;
            if !this.is_current(&mail) {
                return;
            }
            match answer {
                Ok(Moved::Stored) => {
                    // Not to the next message, because opening it would mark it as read.
                    if this.open.get() == Some(row.id) {
                        this.back();
                    }
                    let mut ids = this.order.ids();
                    ids.retain(|id| *id != row.id);
                    this.show_order(ids);
                    this.moved.borrow_mut().push(Undo::Moved(row));
                    this.say_undo(match to {
                        ARCHIVE => "Archived",
                        INBOX => "Moved to the inbox",
                        NOWHERE => "Deleted for good in 10 seconds",
                        _ => "Moved to the trash",
                    });
                }
                Ok(Moved::Gone) if to == NOWHERE => {
                    this.say("Not deleted, because it is not only in the trash");
                }
                // It is gone, and the list will show that.
                Ok(Moved::Gone) => {}
                Ok(Moved::NoFolder(0)) => {
                    this.say(&format!("This account has no {to} folder"));
                }
                Ok(Moved::NoFolder(_)) => {
                    let problem = format!("This account has more than one {to} folder");
                    this.say(&problem);
                }
                Err(error) => this.say(&format!("The change is not stored: {error}")),
            }
        });
    }

    /// Takes back the last mail that was sent, archived or deleted, if no server was told yet.
    pub fn take_back(self: &Rc<Self>) {
        let (last, mail) = (self.moved.borrow_mut().pop(), self.mail.borrow().clone());
        let (Some(last), Some(mail)) = (last, mail) else {
            return self.say("There is nothing to undo");
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let asked = last.clone();
            let question = move |mail: &mut Mail| match &asked {
                Undo::Moved(row) => mail.take_back(row),
                Undo::Sent(draft) => mail.recall(*draft),
                Undo::Thrown(draft) => mail.discard(*draft, false),
            };
            let answer = ask(&mail, question).await;
            if !this.is_current(&mail) {
                return;
            }
            // The line that offered this is no longer true.
            this.show_hints();
            match (answer, &last) {
                // The list will show it.
                (Ok(true), Undo::Moved(_)) => this.say("The message is back"),
                (Ok(true), Undo::Sent(draft)) => {
                    this.open_draft(*draft, "This mail was not sent. It is a draft again.");
                }
                (Ok(true), Undo::Thrown(draft)) => this.open_draft(*draft, ""),
                (Ok(false), Undo::Thrown(_)) => this.say("Too late to undo, the draft is deleted"),
                (Ok(false), _) => this.say("Too late to undo, the server has been told"),
                (Err(error), _) => {
                    this.moved.borrow_mut().push(last);
                    this.say(&format!("This cannot be undone now: {error}"));
                }
            }
        });
    }

    /// Says what was done, with a button that takes it back.
    fn say_undo(self: &Rc<Self>, text: &str) {
        self.tell(text);
        self.undo.set_visible(true);
        self.announce(&format!("{text}. Press z to undo."));
    }

    /// Says something for a while.
    fn say(self: &Rc<Self>, text: &str) {
        self.tell(text);
        self.announce(text);
    }

    fn tell(self: &Rc<Self>, text: &str) {
        self.show_hints();
        self.hints.set_text(text);
        self.hints.add_css_class("said");
        self.status.set_visible(true);
        let said = self.said.get().wrapping_add(1);
        self.said.set(said);
        let this = self.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(SAID).await;
            if this.said.get() == said {
                this.show_hints();
            }
        });
    }

    /// For a screen reader. What changes on the screen is not always where the focus is.
    fn announce(&self, text: &str) {
        let priority = gtk::AccessibleAnnouncementPriority::Medium;
        self.window.announce(text, priority);
    }

    fn show_trouble(&self, now: Trouble) {
        let refused = match now.refused.count {
            0 => String::new(),
            1 => "The server did not accept 1 change.".into(),
            n => format!("The server did not accept {n} changes."),
        };
        let stuck = match now.stuck {
            0 => String::new(),
            1 => "1 mail in the outbox needs you.".into(),
            n => format!("{n} mails in the outbox need you."),
        };
        let text = [refused, stuck].join(" ");
        self.notice_text.set_text(text.trim());
        self.notice.set_visible(!text.trim().is_empty());
        self.hide.set_visible(now.refused.count > 0);
        let before = self.trouble.replace(now);
        if now.refused.count > before.refused.count || now.stuck > before.stuck {
            self.announce(text.trim());
        }
    }

    pub fn dismiss(self: &Rc<Self>) {
        let (refused, mail) = (self.trouble.get().refused, self.mail.borrow().clone());
        let (true, Some(mail)) = (refused.count > 0, mail) else {
            return;
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            // If this fails, the notice stays. Without a connection `follow` notices that.
            if ask(&mail, move |mail| mail.dismiss(refused)).await.is_ok() && this.is_current(&mail)
            {
                this.show_trouble(Trouble {
                    refused: Refused::default(),
                    ..this.trouble.get()
                });
            }
        });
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
            let formatted = this.formatted.get();
            let question = move |mail: &mut Mail| {
                let found = find(mail, id, formatted)?;
                if let Some(found) = found.as_ref().filter(|found| found.partial) {
                    mail.fetch(&found.row)?;
                }
                Ok(found)
            };
            let answer = ask(&mail, question).await;
            // Meanwhile it may have been locked, or another message opened.
            if !this.is_current(&mail) || this.open.get() != Some(id) {
                return;
            }
            this.close();
            this.open.set(Some(id));
            match answer {
                Ok(Some(found)) => {
                    this.show_message(&found);
                    let unread = !found.row.has(SEEN);
                    if let Some(html) = found.html {
                        this.draw(&mail, id, html);
                    }
                    this.refresh(found.row);
                    if unread {
                        this.mark(SEEN, Some(true));
                    }
                }
                Ok(None) => this.subject.set_text("This message is gone"),
                Err(error) => {
                    let problem = format!("This message cannot be shown: {error}");
                    this.subject.set_text(&problem);
                }
            }
            this.turn_to("message");
            this.text.grab_focus();
        });
    }

    /// Shows more of the open message if it arrived. If the user asked for it, the daemon fetches
    /// what is missing.
    async fn look_again(self: &Rc<Self>, mail: &Shared, asked: bool) {
        let id = self.open.get();
        let shown = id.and_then(|id| self.shown.borrow().get(&id).cloned());
        let Some(shown) = shown else {
            return;
        };
        let id = shown.id;
        let formatted = self.formatted.get();
        let before = shown.clone();
        let question = move |mail: &mut Mail| {
            // The number of a message that is gone can be another one's.
            let found = find(mail, id, formatted)?.filter(|found| found.row.is(&before));
            if let Some(found) = found.as_ref().filter(|found| asked && found.partial) {
                mail.fetch(&found.row)?;
            }
            Ok(found)
        };
        if let Ok(Some(found)) = ask(mail, question).await
            && self.is_current(mail)
            && self.open.get() == Some(id)
        {
            let before = self.about.text();
            self.show_text(&found);
            if asked && !found.text.html {
                self.say("This message has no HTML");
            }
            if let Some(html) = found.html {
                self.draw(mail, id, html);
            }
            match self.about.text() {
                now if now == before => {}
                now if now.is_empty() => self.announce("The text is here"),
                now => self.announce(&now),
            }
        }
    }

    fn show_message(&self, found: &Found) {
        let row = &found.row;
        self.sender.set_text(&row.sender);
        self.subject.set_text(match row.subject.trim() {
            "" => "(no subject)",
            subject => subject,
        });
        self.show_text(found);
    }

    /// Draws the HTML of the open message. The text stays until that is done.
    fn draw(self: &Rc<Self>, mail: &Shared, id: i64, html: String) {
        if html == *self.drawn.borrow() {
            return self.reveal();
        }
        let (this, mail) = (self.clone(), mail.clone());
        glib::spawn_future_local(async move {
            let ready = this.canvas.borrow().clone();
            let canvas = match ready {
                Some(canvas) => canvas,
                None => match this.start_webkit().await {
                    Ok(canvas) => canvas,
                    Err(error) => {
                        return this.say(&format!("HTML cannot be shown safely: {error}"));
                    }
                },
            };
            // Meanwhile it may have been locked, or another message opened.
            if !this.is_current(&mail) || this.open.get() != Some(id) {
                return;
            }
            if this.canvas.borrow().is_none() {
                this.message.append(&canvas);
                this.canvas.replace(Some(canvas));
            }
            let Some(canvas) = this.canvas.borrow().clone() else {
                return;
            };
            // shortcut: more of a long message starts at its top again, keep the place once WebKit
            // can tell it without scripts.
            canvas.load_html(&html, None);
            this.drawn.replace(html);
            // Held weakly, or WebKit would outlive a lock until the time is up.
            let waiting = canvas.downgrade();
            glib::timeout_add_local_once(PATIENCE, move || {
                if let Some(canvas) = waiting.upgrade()
                    && this.open.get() == Some(id)
                    && canvas.is_loading()
                {
                    canvas.terminate_web_process();
                }
            });
        });
    }

    async fn start_webkit(self: &Rc<Self>) -> Result<webkit::WebView, glib::Error> {
        let this = Rc::downgrade(self);
        let weak = this.clone();
        let canvas = html::view(move |address| {
            if let Some(this) = weak.upgrade() {
                this.say(&format!("Links are not opened: {address}"));
            }
        });
        let canvas = canvas.await?;
        let weak = this.clone();
        canvas.connect_load_changed(move |_, event| {
            if let Some(this) = weak.upgrade()
                && event == webkit::LoadEvent::Finished
            {
                this.reveal();
            }
        });
        canvas.connect_web_process_terminated(move |_, _| {
            if let Some(this) = this.upgrade()
                && !this.drawn.take().is_empty()
            {
                this.show_plain();
                this.say("WebKit failed at this message, so this is its text");
            }
        });
        Ok(canvas)
    }

    /// Shows the HTML in place of the text, once it is drawn.
    fn reveal(&self) {
        let drawn = !self.drawn.borrow().is_empty() && self.formatted.get();
        // Whoever scrolled is reading the text already.
        let reading = self.scrolled.vadjustment().value() > 0.0;
        if let Some(canvas) = &*self.canvas.borrow()
            && drawn
            && !reading
            && !canvas.is_loading()
        {
            let focused = self.text.has_focus();
            canvas.set_visible(true);
            self.scrolled.set_visible(false);
            if focused {
                canvas.grab_focus();
            }
        }
    }

    /// The HTML, if it is on the screen.
    fn in_front(&self) -> Option<webkit::WebView> {
        let canvas = self.canvas.borrow().clone();
        canvas.filter(|canvas| canvas.is_visible())
    }

    /// Changes between HTML and text, also for the messages after this one.
    pub fn turn_over(self: &Rc<Self>) {
        let formatted = self.in_front().is_none();
        self.formatted.set(formatted);
        if !formatted {
            self.show_plain();
            return self.announce("text");
        }
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        self.scrolled.vadjustment().set_value(0.0);
        let this = self.clone();
        glib::spawn_future_local(async move { this.look_again(&mail, true).await });
    }

    fn show_text(&self, found: &Found) {
        let Found { row, text, .. } = found;
        self.partial.set(found.partial);
        self.known.replace(text.attachments.clone());
        self.has_html.set(text.html);
        self.show_bar();
        // Before the text is there, IMAP gives nothing but the subject, which is above already.
        let known = text.state == State::Waiting || text.state == State::Unreadable;
        let body = match &*text.text {
            subject if known && subject == row.subject => "",
            body => body,
        };
        let above = [
            (&self.attached, show::attachments(&text.attachments)),
            (&self.about, show::about(text.state, body).to_owned()),
        ];
        for (label, line) in above {
            label.set_visible(!line.is_empty());
            label.set_text(&line);
        }
        let buffer = self.text.buffer();
        let (start, mut end) = buffer.bounds();
        let old = buffer.text(&start, &end, true);
        match body.strip_prefix(&*old) {
            // Whoever reads already stays where they are.
            Some(more) if !old.is_empty() => buffer.insert(&mut end, more),
            _ => {
                buffer.set_text(body);
                // A screen reader starts reading here.
                buffer.place_cursor(&buffer.start_iter());
                self.scrolled.vadjustment().set_value(0.0);
            }
        }
    }

    /// Lists the attachments of the open message, and asks the server for those that the message
    /// does not know.
    pub fn show_files(self: &Rc<Self>) {
        let Some((row, mail)) = self.current() else {
            return;
        };
        let known = self.known.borrow().clone();
        if known.is_empty() && !self.partial.get() {
            return self.say("This message has no attachments");
        }
        self.files.take();
        self.fill_files(&known);
        self.turn_to("files");
        select(&self.file_list, 0);
        let this = self.clone();
        glib::spawn_future_local(async move {
            let id = row.id;
            let (mut mail_of_its_own, mine) = match connect().await {
                Ok((mail, stopper)) => (mail, Rc::new(stopper)),
                Err(error) => {
                    return this.say(&format!("The server cannot be asked: {}", why(&error)));
                }
            };
            // This ends an older question.
            this.asking.replace(Some(mine.clone()));
            this.show_bar();
            let answer = elsewhere(move || patiently(|| mail_of_its_own.files(&row))).await;
            // Meanwhile it may have been locked, or left.
            let asking = this.asking.borrow().clone();
            if !asking.is_some_and(|now| Rc::ptr_eq(&now, &mine))
                || !this.is_current(&mail)
                || this.open.get() != Some(id)
            {
                return;
            }
            this.asking.take();
            this.show_bar();
            match answer {
                Ok(files) => {
                    let all: Vec<_> = files.iter().map(|one| one.attachment.clone()).collect();
                    // Only if it differs, because the focus would be lost.
                    if all != known {
                        let at = this.file_list.selected_row().map_or(0, |row| row.index());
                        this.fill_files(&all);
                        if this.place() == Some(Place::Files) {
                            select(&this.file_list, at);
                        }
                    }
                    if files.is_empty() && this.place() == Some(Place::Files) {
                        this.leave_files();
                        this.say("This message has no attachments");
                    }
                    this.files.replace(files);
                }
                Err(error) => {
                    let why = why(&error);
                    this.say(&format!("The attachments cannot be saved, because {why}"));
                }
            }
        });
    }

    fn fill_files(&self, all: &[Attachment]) {
        self.file_list.remove_all();
        for one in all {
            let name = saving::name(&one.name);
            let more = match one.size {
                Some(size) => format!("{}, {}", one.kind, glib::format_size(size)),
                None => one.kind.clone(),
            };
            let row = row_of(&name, &more, &format!("{name}, {more}"));
            self.file_list.append(&row);
        }
    }

    pub fn go_file(&self, by: i32) {
        step(&self.file_list, by);
    }

    /// Back to the message.
    pub fn leave_files(&self) {
        self.asking.take();
        self.show_open();
    }

    /// Shows the open message again, as it was left.
    fn show_open(&self) {
        self.turn_to("message");
        match self.in_front() {
            Some(canvas) => canvas.grab_focus(),
            None => self.text.grab_focus(),
        };
    }

    pub fn save_selected(self: &Rc<Self>) {
        let row = self.file_list.selected_row();
        let at = row.map_or(0, |row| row.index() as usize);
        let file = self.files.borrow().get(at).cloned();
        self.save(file.into_iter().collect());
    }

    pub fn save_all(self: &Rc<Self>) {
        let files = self.files.borrow().clone();
        self.save(files);
    }

    fn save(self: &Rc<Self>, files: Vec<File>) {
        let Some((row, _)) = self.current() else {
            return;
        };
        if files.is_empty() {
            // It is asked again if that failed.
            return match self.asking.borrow().is_some() {
                true => self.say("The server is still being asked for the attachments"),
                false => self.show_files(),
            };
        }
        let files = files.into_iter().map(|file| (row.clone(), file));
        self.queue.borrow_mut().extend(files);
        // The progress takes the place of an older sentence.
        self.hints.remove_css_class("said");
        self.announce("Saving");
        if !self.saving.replace(true) {
            // So that an unfinished file is deleted if the window is closed.
            let hold = self.window.application().map(|app| app.hold());
            let this = self.clone();
            glib::spawn_future_local(async move {
                // More can be chosen while the last one still stops.
                while !this.queue.borrow().is_empty() {
                    this.save_queue().await;
                }
                this.fetching.take();
                this.progress.take();
                this.saving.set(false);
                drop(hold);
            });
        }
    }

    /// Saves one after the other until nothing is left, one fails or the user stops it.
    async fn save_queue(self: &Rc<Self>) {
        let (mut paths, mut damaged) = (Vec::new(), 0);
        loop {
            let next = self.queue.borrow_mut().pop_front();
            let Some((row, file)) = next else {
                break;
            };
            let name = saving::name(&file.attachment.name);
            match self.fetch(row, file, &name).await {
                Ok(Some((path, whole))) => {
                    damaged += usize::from(!whole);
                    paths.push(path);
                }
                // The user has been told already.
                Ok(None) => return,
                Err(error) => {
                    self.queue.take();
                    self.progress.take();
                    let why = why(&error);
                    return self.say(&format!("{name} is not saved, because {why}"));
                }
            }
        }
        self.progress.take();
        let folder = short(&saving::folder());
        let saved = match &paths[..] {
            [path] => format!("Saved as {}", short(path)),
            all => format!("Saved {} files in {folder}", all.len()),
        };
        self.say(&match (damaged, paths.len()) {
            (0, _) => saved,
            (_, 1) => format!("{saved}, but some of it is missing or damaged"),
            (n, _) => format!("{saved}, but {n} of them are not complete"),
        });
    }

    /// Where a file was saved and whether it is whole, or nothing if the user stopped it.
    async fn fetch(
        self: &Rc<Self>,
        row: Row,
        file: File,
        name: &str,
    ) -> io::Result<Option<(PathBuf, bool)>> {
        let size = file.attachment.size.map(glib::format_size);
        let size = size.map_or(String::new(), |size| format!(" of {size}"));
        let far = |written| {
            let written = glib::format_size(written);
            self.progress
                .replace(format!("Saving {name}, {written}{size}"));
            self.show_bar();
            // A sentence stays for its time.
            if !self.hints.has_css_class("said") {
                self.show_hints();
            }
        };
        far(0);
        let (mail, stopper) = connect().await?;
        // It may have been stopped before there was anything to end.
        if self.progress.borrow().is_empty() {
            return Ok(None);
        }
        self.fetching.replace(Some(stopper));
        let start = move || Download::new(mail, row, file, &saving::folder());
        let mut download = elsewhere(start).await?;
        loop {
            let (done, now) = elsewhere(move || (download.step(), download)).await;
            download = now;
            if self.fetching.borrow().is_none() {
                return Ok(None);
            }
            if done? {
                break;
            }
            far(download.written);
        }
        let whole = !download.damaged;
        let path = elsewhere(move || download.finish()).await?;
        Ok(Some((path, whole)))
    }

    /// Ends what is being saved. True if there was something.
    fn halt(&self) -> bool {
        self.queue.take();
        self.fetching.take();
        !self.progress.take().is_empty()
    }

    /// Stops saving. If nothing is being saved, it hides the notice.
    pub fn stop(self: &Rc<Self>) {
        match self.halt() {
            true => self.say("Stopped, and the unfinished file is deleted"),
            false => self.dismiss(),
        }
    }

    /// The line with the date, which also says whether the message is starred or unread.
    fn show_state(&self, row: &Row) {
        let mut line = now().map_or(String::new(), |now| show::moment(row.received, &now));
        for (set, word) in [(row.has(STARRED), "★ starred"), (!row.has(SEEN), "unread")] {
            if set {
                line = format!("{line}   {word}");
            }
        }
        self.date.set_text(line.trim_start());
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
        if let Some(canvas) = self.in_front() {
            return html::scroll(&canvas, part);
        }
        let place = self.scrolled.vadjustment();
        place.set_value(place.value() + part * place.page_size());
    }
}
