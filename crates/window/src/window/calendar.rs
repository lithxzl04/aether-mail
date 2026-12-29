//! The page with the coming days, and the one with an open event (ADR-0034). Nothing can be changed
//! here.
use super::{Shared, Window, ask, label, now, select, step};
use crate::{command::Place, show};
use aether_ipc::{Calendar as Feed, Date, Days};
use gtk4::{self as gtk, glib, prelude::*};
use std::{cell::RefCell, io, rc::Rc};

/// How far the list goes.
const COMING: i32 = 30;
/// Before the title of an event in the list.
const TIMES: i32 = 190;

pub struct Calendar {
    pub page: gtk::Box,
    /// What is wrong with the calendars, or missing in the list.
    about: gtk::Label,
    list: gtk::ListBox,
    none: gtk::Label,
    /// What the list shows, with the day on which it was made.
    shown: RefCell<Option<(Days, String)>>,
    /// The page with an open event.
    pub event: gtk::Box,
    title: gtk::Label,
    when: gtk::Label,
    place: gtk::Label,
    from: gtk::Label,
    unsure: gtk::Label,
    text: gtk::TextView,
    scrolled: gtk::ScrolledWindow,
}

/// What the state of a calendar means.
fn meaning(state: &str) -> String {
    let (first, large) = match state.split_once(",large-") {
        Some((first, large)) => (first, Some(large)),
        None => (state, None),
    };
    let meaning = match first {
        "" => "not downloaded, because the daemon runs without --sync",
        "starting" => "connecting",
        "current" => "up to date",
        "unreachable" => "no connection, trying again",
        "untrusted-certificate" => "the server's certificate is not trusted",
        "private-address" => "the link does not lead to a server on the internet",
        "refused" => "the server does not accept the link any more",
        "too-large" => "the calendar has more than 4 MB, which is too much",
        "no-calendar" => "the server did not send a complete calendar",
        "storage-error" => "the events cannot be stored",
        other => other,
    };
    match large {
        Some(large) => format!("{meaning}, events that are too large: {large}"),
        None => meaning.into(),
    }
}

/// What the status of the daemon says about a calendar.
pub fn about(status: &str, calendar: u64) -> String {
    let name = format!("calendar-{calendar}=");
    let mut words = status.split(' ');
    meaning(
        words
            .find_map(|word| word.strip_prefix(&name))
            .unwrap_or(""),
    )
}

/// What the user has to know about the list, or nothing.
fn trouble(days: &Days, now: &glib::DateTime) -> String {
    let fine = |feed: &&Feed| !matches!(&*feed.state, "current" | "starting");
    let mut said: Vec<_> = days
        .calendars
        .iter()
        .filter(fine)
        .map(|feed| {
            let old = match feed.checked {
                Some(checked) if !feed.state.starts_with("current") => {
                    format!(". What is here is from {}", show::moment(checked, now))
                }
                _ => String::new(),
            };
            format!("{}: {}{old}.", feed.name, meaning(&feed.state))
        })
        .collect();
    match days.lost {
        0 => {}
        1 => said.push("1 event has no date that Aether can read.".into()),
        lost => said.push(format!("{lost} events have no date that Aether can read.")),
    }
    if days.more {
        said.push(
            "There are more events than this list can hold. The later ones are missing.".into(),
        );
    }
    said.join("\n")
}

fn title(date: &Date) -> &str {
    match date.title.trim() {
        "" => "(no title)",
        title => title,
    }
}

/// A line, with the name of its day above it if it is the first one of that day.
fn row(
    date: &Date,
    day: Option<&str>,
    feed: Option<&str>,
    now: &glib::DateTime,
) -> gtk::ListBoxRow {
    let when = show::slot(date.start, date.end, date.whole, now);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.add_css_class("event-row");
    let time = label("quiet");
    time.set_text(&when);
    time.set_width_request(TIMES);
    let name = label("title-line");
    // A title can have several lines.
    name.set_text(&title(date).replace('\n', " "));
    name.set_hexpand(true);
    line.append(&time);
    line.append(&name);
    let place = date.place.replace('\n', ", ");
    let unsure = if date.unsure { "may be wrong" } else { "" };
    let more = [unsure, &*place, feed.unwrap_or_default()];
    for text in more.iter().filter(|text| !text.is_empty()) {
        let more = label("quiet");
        more.set_text(text);
        more.set_max_width_chars(28);
        line.append(&more);
    }
    let entry = gtk::Box::new(gtk::Orientation::Vertical, 0);
    if let Some(day) = day {
        let heading = label("day");
        heading.set_text(day);
        entry.append(&heading);
    }
    entry.append(&line);
    let row = gtk::ListBoxRow::builder().child(&entry).build();
    let day = show::coming(date.start, now);
    let spoken = [&*day, &when, title(date)].into_iter().chain(more);
    let spoken: Vec<_> = spoken.filter(|text| !text.is_empty()).collect();
    row.update_property(&[gtk::accessible::Property::Label(&spoken.join(", "))]);
    row
}

impl Calendar {
    pub fn new() -> Self {
        let new = Self {
            page: gtk::Box::new(gtk::Orientation::Vertical, 0),
            about: label("about"),
            list: gtk::ListBox::new(),
            none: gtk::Label::builder().css_classes(["quiet"]).build(),
            shown: RefCell::default(),
            event: gtk::Box::new(gtk::Orientation::Vertical, 0),
            title: label("subject"),
            when: label("sender"),
            place: label("title-line"),
            from: label("quiet"),
            unsure: label("about"),
            text: gtk::TextView::builder()
                .editable(false)
                .cursor_visible(false)
                .wrap_mode(gtk::WrapMode::WordChar)
                .build(),
            scrolled: gtk::ScrolledWindow::builder().vexpand(true).build(),
        };
        new.about.set_wrap(true);
        new.about.set_visible(false);
        let lines = gtk::Overlay::new();
        let scrolled = gtk::ScrolledWindow::builder().vexpand(true);
        lines.set_child(Some(&scrolled.child(&new.list).build()));
        new.none.set_can_target(false);
        new.none.set_wrap(true);
        lines.add_overlay(&new.none);
        new.page.append(&new.about);
        new.page.append(&lines);
        new.list.add_css_class("days");
        let name = gtk::accessible::Property::Label("Calendar, coming days");
        new.list.update_property(&[name]);
        let about = gtk::accessible::Relation::DescribedBy(&[new.about.upcast_ref()]);
        new.list.update_relation(&[about]);

        let header = gtk::Box::new(gtk::Orientation::Vertical, 6);
        header.add_css_class("header");
        for line in [&new.title, &new.when, &new.place, &new.from] {
            line.set_wrap(true);
            header.append(line);
        }
        new.unsure.set_text(
            "Aether cannot read all of this event. Its time may be wrong, or dates may be missing.",
        );
        new.unsure.set_wrap(true);
        new.event.append(&header);
        new.event.append(&new.unsure);
        new.scrolled.set_child(Some(&new.text));
        new.event.append(&new.scrolled);
        new
    }

    pub fn connect(&self, window: &Rc<Window>) {
        let weak = Rc::downgrade(window);
        self.list.connect_row_activated(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.open_date();
            }
        });
    }

    pub fn forget(&self) {
        self.show(None);
        self.none.set_visible(false);
        self.close();
    }

    fn close(&self) {
        for label in [&self.title, &self.when, &self.place, &self.from] {
            label.set_text("");
        }
        // See `Window::close`.
        self.text.set_buffer(Some(&gtk::TextBuffer::new(None)));
        self.text
            .update_property(&[gtk::accessible::Property::Label("Event")]);
    }

    fn show(&self, days: Option<&Days>) {
        self.list.remove_all();
        self.shown
            .replace(days.cloned().map(|days| (days, today())));
        let about = match (days, now()) {
            (Some(days), Some(now)) => {
                let mut before = None;
                for date in &days.dates {
                    let day = show::coming(date.start, &now);
                    let new = before.as_ref() != Some(&day);
                    let mut feeds = days.calendars.iter().filter(|_| days.calendars.len() > 1);
                    let feed = feeds.find(|feed| feed.id == date.calendar);
                    let feed = feed.map(|feed| &*feed.name);
                    self.list
                        .append(&row(date, new.then_some(&*day), feed, &now));
                    before = Some(day);
                }
                let mut feeds = days.calendars.iter();
                self.none.set_text(&match feeds.len() {
                    0 => "No calendar yet. Press a to add one from its secret link.".into(),
                    _ if feeds.any(|feed| feed.checked.is_some()) => {
                        format!("Nothing in the next {COMING} days")
                    }
                    _ => "Nothing is here yet".into(),
                });
                self.none.set_visible(days.dates.is_empty());
                trouble(days, &now)
            }
            _ => String::new(),
        };
        self.about.set_text(&about);
        self.about.set_visible(!about.is_empty());
    }

    fn selected(&self) -> Option<Date> {
        let at = self.list.selected_row()?.index() as usize;
        let shown = self.shown.borrow();
        shown.as_ref()?.0.dates.get(at).cloned()
    }

    fn show_event(&self, date: &Date, text: &str) {
        let when = now().map_or(String::new(), |now| {
            show::span(date.start, date.end, date.whole, &now)
        });
        let shown = self.shown.borrow();
        let mut feeds = shown.iter().flat_map(|(days, _)| &days.calendars);
        let feed = feeds.find(|feed| feed.id == date.calendar);
        let from = feed.map_or(String::new(), |feed| format!("Calendar   {}", feed.name));
        for (label, text) in [
            (&self.title, title(date)),
            (&self.when, &when),
            (&self.place, date.place.trim()),
            (&self.from, &from),
        ] {
            label.set_text(text);
            label.set_visible(!text.is_empty());
        }
        self.unsure.set_visible(date.unsure);
        let buffer = self.text.buffer();
        buffer.set_text(text);
        // A screen reader starts reading here, and says first what stands above.
        buffer.place_cursor(&buffer.start_iter());
        self.scrolled.vadjustment().set_value(0.0);
        let mut spoken = vec![title(date), &when, date.place.trim(), &from];
        let unsure = self.unsure.text();
        spoken.extend(date.unsure.then_some(&*unsure));
        spoken.retain(|text| !text.is_empty());
        self.text
            .update_property(&[gtk::accessible::Property::Label(&spoken.join(", "))]);
    }
}

fn today() -> String {
    let today = now().and_then(|now| now.format("%F").ok());
    today.map(String::from).unwrap_or_default()
}

/// From the first moment of today.
fn coming() -> Option<(i64, i64)> {
    let (year, month, day) = now()?.ymd();
    let today = glib::DateTime::from_local(year, month, day, 0, 0, 0.0).ok()?;
    Some((today.to_unix(), today.add_days(COMING).ok()?.to_unix()))
}

async fn days(mail: &Shared) -> io::Result<Days> {
    let (from, until) = coming().ok_or_else(|| io::Error::other("the clock is wrong"))?;
    ask(mail, move |mail| mail.days(from, until)).await
}

impl Window {
    pub fn show_calendar(self: &Rc<Self>) {
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        self.calendar.forget();
        self.turn_to("days");
        let this = self.clone();
        glib::spawn_future_local(async move {
            if let Err(error) = this.look_at_days(&mail).await {
                this.say(&format!("The calendar cannot be shown: {error}"));
            }
        });
    }

    /// Shows the coming days as they are now, if they are on the screen.
    pub async fn look_at_days(&self, mail: &Shared) -> io::Result<()> {
        let page = &self.calendar;
        let here = || self.place() == Some(Place::Days);
        if !here() {
            return Ok(());
        }
        let days = days(mail).await?;
        // New mail comes here too. A line that is built again would be read out again.
        let same = page.shown.borrow().as_ref() == Some(&(days.clone(), today()));
        if same || !self.is_current(mail) || !here() {
            return Ok(());
        }
        let row = page.list.selected_row().map_or(0, |row| row.index());
        let (selected, before) = (page.selected(), page.about.text());
        page.show(Some(&days));
        // The same date, or whatever is in its place now.
        let place = |date: &Date| (date.event, date.start);
        let same = selected.and_then(|old| {
            let mut dates = days.dates.iter();
            dates.position(|new| place(new) == place(&old))
        });
        let last = days.dates.len() as i32 - 1;
        let at = same.map_or(row.min(last), |at| at as i32);
        match self.choosing.get() {
            // The focus stays where it is.
            true => page.list.select_row(page.list.row_at_index(at).as_ref()),
            false if last < 0 => drop(page.list.grab_focus()),
            false => select(&page.list, at),
        }
        let about = page.about.text();
        if !about.is_empty() && about != before {
            self.announce(&about);
        }
        Ok(())
    }

    pub fn go_date(&self, by: i32) {
        step(&self.calendar.list, by);
    }

    /// Shows all that is written in the selected event.
    pub fn open_date(self: &Rc<Self>) {
        let (date, mail) = (self.calendar.selected(), self.mail.borrow().clone());
        let (Some(date), Some(mail)) = (date, mail) else {
            return;
        };
        let (this, before) = (self.clone(), self.place());
        glib::spawn_future_local(async move {
            let answer = ask(&mail, move |mail| mail.event(&date)).await;
            if !this.is_current(&mail) || this.place() != before {
                return;
            }
            match answer {
                Ok(Some((date, text))) => {
                    this.calendar.show_event(&date, &text);
                    this.turn_to("event");
                    this.calendar.text.grab_focus();
                }
                Ok(None) => this.say("This event is gone"),
                Err(error) => this.say(&format!("This event cannot be shown: {error}")),
            }
        });
    }

    /// Opens the date before or after the open one.
    pub fn turn_date(self: &Rc<Self>, by: i32) {
        self.go_date(by);
        self.open_date();
    }

    /// Back to the list, which may have changed.
    pub fn leave_date(self: &Rc<Self>) {
        self.calendar.close();
        self.turn_to("days");
        self.go_date(0);
        if let Some(mail) = self.mail.borrow().clone() {
            let this = self.clone();
            // Without a connection there is nothing to show, and `follow` notices that.
            glib::spawn_future_local(async move {
                let _ = this.look_at_days(&mail).await;
            });
        }
    }

    pub fn scroll_date(&self, part: f64) {
        let place = self.calendar.scrolled.vadjustment();
        place.set_value(place.value() + part * place.page_size());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_wrong_with_a_calendar_is_said_in_words() {
        let status = "unlocked 1=synced@1 calendar-1=current calendar-12=refused outbox=3:x";
        for (calendar, expected) in [
            (1, "up to date"),
            (12, "the server does not accept the link any more"),
            (2, "not downloaded, because the daemon runs without --sync"),
        ] {
            assert_eq!(about(status, calendar), expected);
        }
        // A daemon that is newer than the window.
        assert_eq!(meaning("resting"), "resting");

        let zone = glib::TimeZone::from_offset(3600);
        let now = glib::DateTime::new(&zone, 2027, 1, 2, 12, 0, 0.0).unwrap();
        let feed = |name: &str, state: &str| Feed {
            id: 1,
            name: name.into(),
            state: state.into(),
            checked: Some(now.to_unix() - 86_400),
        };
        let mut days = Days {
            calendars: vec![feed("Work", "current"), feed("Home", "starting")],
            dates: Vec::new(),
            more: false,
            lost: 0,
        };
        assert_eq!(trouble(&days, &now), "");
        days.calendars = vec![feed("Work", "current,large-2"), feed("Home", "unreachable")];
        (days.more, days.lost) = (true, 1);
        assert_eq!(
            trouble(&days, &now),
            "Work: up to date, events that are too large: 2.\n\
            Home: no connection, trying again. What is here is from Fri 1 Jan 2027, 12:00.\n\
            1 event has no date that Aether can read.\n\
            There are more events than this list can hold. The later ones are missing."
        );
    }
}
