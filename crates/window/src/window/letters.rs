//! The page with the drafts on this computer, which is also the outbox (ADR-0026).
use super::{Shared, Undo, Window, ask, now, select, step};
use crate::{command::Place, show};
use aether_ipc::{Decision, Departing, Heading, Mail, Recipient};
use gtk4::{self as gtk, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    io,
    rc::Rc,
};

pub struct Letters {
    pub page: gtk::Box,
    list: gtk::ListBox,
    none: gtk::Label,
    /// It shows the outbox and not the drafts.
    pub outbox: Cell<bool>,
    drafts: RefCell<Vec<Heading>>,
    departing: RefCell<Vec<Departing>>,
    /// The decision that is only done if the same key is pressed again.
    warned: Cell<Option<(i64, Decision)>>,
}

/// Whether nothing goes on with this mail until the user does something.
pub fn stuck(mail: &Departing) -> bool {
    let stuck = |r: &Recipient| matches!(&*r.state, "refused" | "unknown") || r.stopped;
    mail.uncopied || mail.recipients.iter().any(stuck)
}

/// What is known about a mail in the outbox. `now` is in seconds since 1970.
fn explain(mail: &Departing, now: u64) -> String {
    let all = || mail.recipients.iter();
    if mail.untouched {
        // It is held by a lock, by a missing connection, or by a daemon without `--sync`.
        let soon = all().any(|r| r.due > now);
        return if soon {
            "Leaves in a moment"
        } else {
            "Still waiting to be sent"
        }
        .into();
    }
    type Fits = fn(&Recipient) -> bool;
    let groups: [(&str, Fits); 7] = [
        ("Being sent to", |r| r.sending),
        ("Refused by the server:", |r| r.state == "refused"),
        ("Nobody knows whether it arrived:", |r| r.state == "unknown"),
        ("Not sent, and Aether stopped trying:", |r| r.stopped),
        ("Not sent yet, Aether tries again:", |r| {
            r.state == "deferred" && !r.stopped
        }),
        ("Still waiting:", |r| r.state == "queued"),
        ("Sent to", |r| r.state == "accepted"),
    ];
    let mut told = vec![false; mail.recipients.len()];
    let mut parts = Vec::new();
    for (what, fits) in groups {
        let mut names = Vec::new();
        for (one, told) in all().zip(&mut told) {
            if !*told && fits(one) {
                *told = true;
                names.push(match one.code {
                    // Only what the server had against it.
                    Some(code) if code >= 400 => format!("{} ({code})", one.address),
                    _ => one.address.clone(),
                });
            }
        }
        if !names.is_empty() {
            parts.push(format!("{what} {}", names.join(", ")));
        }
    }
    if mail.uncopied {
        parts.push("Aether could not put a copy into the folder for sent mail".into());
    }
    parts.join(". ")
}

/// Whom it goes to and what it is about, in one line.
fn title(heading: &Heading) -> String {
    let or = |text: &str, none: &str| match text.trim() {
        "" => none.to_owned(),
        text => text.to_owned(),
    };
    let to = or(&heading.to, "(no recipient)");
    format!("{to}   {}", or(&heading.subject, "(no subject)"))
}

fn row(heading: &Heading, more: &str) -> gtk::ListBoxRow {
    let title = title(heading);
    let date = now().map_or(String::new(), |now| show::date(heading.edited, &now));
    let spoken = [&*title, &date, more].join(", ");
    let row = super::row_of(&title, &date, spoken.trim_end_matches(", "));
    if let (Some(line), false) = (row.child(), more.is_empty()) {
        row.set_child(None::<&gtk::Widget>);
        let more = gtk::Label::builder()
            .label(more)
            .css_classes(["quiet"])
            .wrap(true)
            .xalign(0.0)
            .build();
        let both = gtk::Box::new(gtk::Orientation::Vertical, 2);
        both.add_css_class("letter");
        both.append(&line);
        both.append(&more);
        row.set_child(Some(&both));
    }
    row
}

impl Letters {
    pub fn new() -> Self {
        let new = Self {
            page: gtk::Box::new(gtk::Orientation::Vertical, 0),
            list: gtk::ListBox::new(),
            none: gtk::Label::builder().css_classes(["quiet"]).build(),
            outbox: Cell::new(false),
            drafts: RefCell::default(),
            departing: RefCell::default(),
            warned: Cell::new(None),
        };
        let lines = gtk::Overlay::new();
        let scrolled = gtk::ScrolledWindow::builder().vexpand(true);
        lines.set_child(Some(&scrolled.child(&new.list).build()));
        lines.add_overlay(&super::empty_state("mail-unread-symbolic", &new.none));
        new.page.append(&lines);
        new
    }

    pub fn connect(&self, window: &Rc<Window>) {
        let weak = Rc::downgrade(window);
        self.list.connect_row_activated(move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.open_letter();
            }
        });
    }

    pub fn forget(&self) {
        self.show(Vec::new(), Vec::new());
    }

    fn show(&self, drafts: Vec<Heading>, departing: Vec<Departing>) {
        self.warned.take();
        self.list.remove_all();
        let now = glib::real_time() / 1_000_000;
        let now = u64::try_from(now).unwrap_or(0);
        let rows = drafts.iter().map(|one| row(one, ""));
        let sent = departing.iter();
        let sent = sent.map(|one| row(&one.heading, &explain(one, now)));
        rows.chain(sent).for_each(|row| self.list.append(&row));
        self.none
            .set_visible(drafts.is_empty() && departing.is_empty());
        self.drafts.replace(drafts);
        self.departing.replace(departing);
    }

    fn selected(&self) -> Option<i64> {
        let at = self.list.selected_row()?.index() as usize;
        let (drafts, departing) = (self.drafts.borrow(), self.departing.borrow());
        let all = drafts
            .iter()
            .chain(departing.iter().map(|one| &one.heading));
        all.map(|one| one.draft).nth(at)
    }

    /// Whether the user is told first what a decision about this mail costs.
    fn warning(&self, draft: i64, decision: Decision) -> Option<&'static str> {
        let departing = self.departing.borrow();
        let mail = departing.iter().find(|one| one.heading.draft == draft)?;
        let unclear = mail.recipients.iter().any(|r| r.state == "unknown");
        match decision {
            Decision::Again if unclear => {
                Some("It may arrive twice. Do the same again to send it anyway.")
            }
            // Nothing else has the text.
            Decision::GiveUp => {
                Some("This deletes the mail from this computer. Do the same again to give it up.")
            }
            _ => None,
        }
    }
}

impl Window {
    pub fn show_drafts(self: &Rc<Self>) {
        self.show_letters(false);
    }

    pub fn show_outbox(self: &Rc<Self>) {
        self.show_letters(true);
    }

    fn show_letters(self: &Rc<Self>, outbox: bool) {
        let Some(mail) = self.mail.borrow().clone() else {
            return;
        };
        let page = &self.letters;
        page.outbox.set(outbox);
        page.forget();
        let (title, none) = match outbox {
            true => ("Outbox", "Everything is sent"),
            false => ("Drafts on this computer", "No drafts here"),
        };
        page.none.set_text(none);
        // It is not known yet.
        page.none.set_visible(false);
        // A click must not take back a mail that leaves.
        page.list.set_activate_on_single_click(!outbox);
        let name = gtk::accessible::Property::Label(title);
        page.list.update_property(&[name]);
        self.turn_to("letters");
        let this = self.clone();
        glib::spawn_future_local(async move {
            if let Err(error) = this.look_at_letters(&mail).await {
                this.say(&format!("This cannot be shown: {error}"));
            }
        });
    }

    /// Shows the drafts or the outbox as they are now, if they are on the screen.
    pub async fn look_at_letters(&self, mail: &Shared) -> io::Result<()> {
        let page = &self.letters;
        let here = || matches!(self.place(), Some(Place::Drafts | Place::Outbox));
        if !here() {
            return Ok(());
        }
        let outbox = page.outbox.get();
        let question = move |mail: &mut Mail| {
            Ok(match outbox {
                true => (Vec::new(), mail.outbox()?),
                false => (mail.drafts()?, Vec::new()),
            })
        };
        let (drafts, departing) = ask(mail, question).await?;
        let changed = *page.drafts.borrow() != drafts || *page.departing.borrow() != departing;
        if !self.is_current(mail) || !here() || page.outbox.get() != outbox {
            return Ok(());
        }
        if !changed {
            page.none
                .set_visible(drafts.is_empty() && departing.is_empty());
            return Ok(());
        }
        let row = page.list.selected_row().map_or(0, |row| row.index());
        let selected = page.selected();
        page.show(drafts, departing);
        let ids = page.list.observe_children().n_items() as i32;
        // The same mail, or whatever is in its place now.
        let same = (0..ids).find(|at| {
            page.list.select_row(page.list.row_at_index(*at).as_ref());
            page.selected() == selected
        });
        let at = same.unwrap_or(row.min(ids - 1));
        match self.choosing.get() {
            // The focus stays where it is.
            true => page.list.select_row(page.list.row_at_index(at).as_ref()),
            false => select(&page.list, at),
        }
        Ok(())
    }

    pub fn go_letter(&self, by: i32) {
        step(&self.letters.list, by);
    }

    /// Goes on with the selected mail. One in the outbox becomes a draft again.
    pub fn open_letter(self: &Rc<Self>) {
        let mail = self.mail.borrow().clone();
        let (Some(draft), Some(mail)) = (self.letters.selected(), mail) else {
            return;
        };
        if !self.letters.outbox.get() {
            return self.open_draft(draft, "");
        }
        let departing = self.letters.departing.borrow();
        let mut departing = departing.iter();
        let whole = departing.any(|one| one.heading.draft == draft && one.untouched);
        let about = match whole {
            true => "This mail is a draft again.",
            false => "This mail is a draft again. Whoever has it already is not in it any more.",
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let answer = ask(&mail, move |mail| mail.recall(draft)).await;
            if !this.is_current(&mail) {
                return;
            }
            match answer {
                Ok(true) => this.open_draft(draft, about),
                Ok(false) => this.say(
                    "It cannot be changed now. Everybody has it, it is being sent, or you have \
                    to say first whether it arrived.",
                ),
                Err(error) => this.say(&format!("It cannot be changed now: {error}")),
            }
        });
    }

    /// Throws away the selected draft.
    pub fn throw_letter(self: &Rc<Self>) {
        let mail = self.mail.borrow().clone();
        let (Some(draft), Some(mail)) = (self.letters.selected(), mail) else {
            return;
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let answer = ask(&mail, move |mail| mail.discard(draft, true)).await;
            if !this.is_current(&mail) {
                return;
            }
            match answer {
                Ok(true) => {
                    this.moved.borrow_mut().push(Undo::Thrown(draft));
                    this.say_undo("Thrown away");
                }
                // It is gone, and the list will show that.
                Ok(false) => {}
                Err(error) => this.say(&format!("The draft is not thrown away: {error}")),
            }
            let _ = this.look_at_letters(&mail).await;
        });
    }

    /// Applies what the user knows or wants about the selected mail in the outbox.
    pub fn decide(self: &Rc<Self>, decision: Decision) {
        let mail = self.mail.borrow().clone();
        let page = &self.letters;
        let (Some(draft), Some(mail)) = (page.selected(), mail) else {
            return;
        };
        let before = page.warned.take();
        if let Some(warning) = page.warning(draft, decision)
            && before != Some((draft, decision))
        {
            page.warned.set(Some((draft, decision)));
            return self.say(warning);
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let answer = ask(&mail, move |mail| mail.decide(draft, decision)).await;
            if !this.is_current(&mail) {
                return;
            }
            this.say(&match (answer, decision) {
                (Ok(true), Decision::Arrived) => "Noted that it arrived".into(),
                (Ok(true), Decision::GiveUp) => "Given up".into(),
                (Ok(true), Decision::Again) => "It is sent again".into(),
                (Ok(false), _) => "There is nothing to decide about this mail now".into(),
                (Err(error), _) => format!("The decision is not stored: {error}"),
            });
            let _ = this.look_at_letters(&mail).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outbox_says_what_became_of_a_mail() {
        let to = |address: &str, state: &str, code| Recipient {
            address: address.into(),
            state: state.into(),
            sending: false,
            stopped: false,
            due: 100,
            code,
        };
        let mut mail = Departing {
            heading: Heading {
                draft: 1,
                account: 1,
                to: " ".into(),
                subject: "Hi".into(),
                edited: 0,
            },
            recipients: vec![to("a", "queued", None), to("b", "queued", None)],
            uncopied: false,
            untouched: true,
        };
        assert_eq!(title(&mail.heading), "(no recipient)   Hi");
        assert_eq!(explain(&mail, 99), "Leaves in a moment");
        assert_eq!(explain(&mail, 100), "Still waiting to be sent");
        assert!(!stuck(&mail));

        mail.untouched = false;
        mail.recipients[0].sending = true;
        assert_eq!(explain(&mail, 100), "Being sent to a. Still waiting: b");
        mail.recipients = vec![
            to("a", "accepted", Some(250)),
            to("b", "deferred", Some(451)),
            to("c", "canceled", None),
        ];
        let trying = "Not sent yet, Aether tries again: b (451). Sent to a";
        assert_eq!(explain(&mail, 100), trying);
        assert!(!stuck(&mail));
        mail.recipients[1].stopped = true;
        let stopped = "Not sent, and Aether stopped trying: b (451). Sent to a";
        assert_eq!(explain(&mail, 100), stopped);
        assert!(stuck(&mail));

        for (state, code, expected) in [
            ("refused", 550, "Refused by the server: b (550)"),
            ("unknown", 250, "Nobody knows whether it arrived: b"),
        ] {
            mail.recipients = vec![to("b", state, Some(code))];
            assert_eq!(explain(&mail, 100), expected);
            assert!(stuck(&mail));
        }
        mail.recipients = vec![to("a", "accepted", Some(250))];
        mail.uncopied = true;
        let uncopied = "Sent to a. Aether could not put a copy into the folder for sent mail";
        assert_eq!(explain(&mail, 100), uncopied);
        assert!(stuck(&mail));
    }
}
