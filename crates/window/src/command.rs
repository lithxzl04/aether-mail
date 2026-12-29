//! Everything a key or a button can do, in one table.
use crate::window::{NOWHERE, Window};
use aether_ipc::{ARCHIVE, Decision, INBOX, Reply, SEEN, STARRED, TRASH};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Mailboxes,
    Accounts,
    /// Adds or removes an account. Most keys write into its fields.
    Form,
    /// The name of the sender, and who files the copy. It has a field too.
    Sender,
    /// Most keys write into the mail.
    Write,
    Drafts,
    Outbox,
    List,
    Message,
    /// The attachments of a message.
    Files,
    /// The coming days of the calendars.
    Days,
    /// One of their events.
    Event,
    /// The list of all keys.
    Keys,
}

pub struct Command {
    pub place: Place,
    /// In the notation of GTK. The first one is shown.
    pub keys: &'static str,
    /// Empty if the key is shown somewhere else.
    pub label: &'static str,
    /// What its button above the page says. Empty if there is none, because a click, the wheel or
    /// a button that is always there does the same.
    pub button: &'static str,
    /// Icons that can take the place of these words. The first one that the theme has is shown.
    pub icon: &'static str,
    /// Whether its button stands a little apart from those before it.
    pub apart: bool,
    pub run: fn(&Rc<Window>),
    /// Whether it works in a mailbox with this role.
    pub when: fn(Option<&str>) -> bool,
}

impl Command {
    const fn when(mut self, when: fn(Option<&str>) -> bool) -> Self {
        self.when = when;
        self
    }

    const fn button(mut self, button: &'static str) -> Self {
        self.button = button;
        self
    }

    const fn icon(mut self, icon: &'static str) -> Self {
        self.icon = icon;
        self
    }

    const fn apart(mut self) -> Self {
        self.apart = true;
        self
    }

    /// Whether its button is on the left, where one goes somewhere else.
    pub fn leads(&self) -> bool {
        matches!(self.button, "Back" | MAILBOXES | "Previous" | "Next")
    }

    pub fn works(&self, place: Place, role: Option<&str>) -> bool {
        self.place == place && (self.when)(role)
    }
}

const fn on(
    place: Place,
    keys: &'static str,
    label: &'static str,
    run: fn(&Rc<Window>),
) -> Command {
    Command {
        place,
        keys,
        label,
        button: "",
        icon: "",
        apart: false,
        run,
        when: |_| true,
    }
}

fn in_trash(role: Option<&str>) -> bool {
    role == Some(TRASH)
}

fn elsewhere(role: Option<&str>) -> bool {
    !in_trash(role)
}

/// Where `i` brings a message back from.
fn put_away(role: Option<&str>) -> bool {
    in_trash(role) || role == Some(ARCHIVE)
}

// Buttons that only show when there is something for them to do.
pub const MAILBOXES: &str = "Mailboxes";
pub const WRITE: &str = "Compose";
pub const ATTACHMENTS: &str = "Attachments";
pub const FORMAT: &str = "HTML/text";
pub const COLOURS: &str = "Original colours";

/// The arrow keys, Home, End, Page Up, Page Down and Enter work too. GTK brings them.
pub const COMMANDS: &[Command] = &[
    on(Place::Mailboxes, "<Control>0", "all inboxes", |w| {
        w.switch_inbox(0)
    }),
    on(Place::Mailboxes, "<Control>1", "first account", |w| {
        w.switch_inbox(1)
    }),
    on(Place::Mailboxes, "<Control>2", "second account", |w| {
        w.switch_inbox(2)
    }),
    on(Place::Mailboxes, "h|q|Escape|m", "back", |w| {
        w.leave_mailboxes()
    }),
    on(Place::Mailboxes, "j", "next", |w| w.go_mailbox(1)),
    on(Place::Mailboxes, "k", "previous", |w| w.go_mailbox(-1)),
    on(Place::Mailboxes, "l|o", "open", |w| w.open_mailbox()),
    on(Place::Mailboxes, "a", "accounts", Window::show_accounts),
    on(Place::Mailboxes, "c", "write", Window::write),
    on(Place::Mailboxes, "g", "first", |w| w.go_mailbox(i32::MIN)),
    on(Place::Mailboxes, "<Shift>g", "last", |w| {
        w.go_mailbox(i32::MAX);
    }),
    on(Place::Mailboxes, "<Control>l", "lock", Window::lock),
    on(
        Place::Mailboxes,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::Mailboxes, "x", "stop saving", Window::stop),
    on(Place::Accounts, "h|q|Escape", "back", |w| w.back())
        .button("Back")
        .icon("go-previous-symbolic"),
    on(Place::Accounts, "a", "add", |w| w.add_account()).button("Add"),
    on(Place::Accounts, "<Shift>a", "add a calendar", |w| {
        w.add_calendar()
    })
    .button("Add a calendar"),
    on(Place::Accounts, "e", "name and copies", Window::edit_sender).button("Name and copies"),
    on(Place::Accounts, "d", "remove", Window::remove_account).button("Remove"),
    on(Place::Accounts, "j", "next", |w| w.go_account(1)),
    on(Place::Accounts, "k", "previous", |w| w.go_account(-1)),
    on(Place::Accounts, "g", "first", |w| w.go_account(i32::MIN)),
    on(Place::Accounts, "<Shift>g", "last", |w| {
        w.go_account(i32::MAX);
    }),
    on(Place::Accounts, "<Control>l", "lock", Window::lock),
    on(
        Place::Accounts,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::Accounts, "x", "stop saving", Window::stop),
    on(Place::Form, "Escape", "back", |w| w.leave_form())
        .button("Back")
        .icon("go-previous-symbolic"),
    on(Place::Form, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Sender, "Escape", "back", Window::show_accounts)
        .button("Back")
        .icon("go-previous-symbolic"),
    on(Place::Sender, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Write, "Escape", "back, the draft stays", |w| {
        w.leave_writing()
    })
    .button("Back")
    .icon("go-previous-symbolic"),
    on(
        Place::Write,
        "<Control>Return|<Control>KP_Enter",
        "send",
        Window::send,
    )
    .button("Send"),
    on(Place::Write, "<Control>o", "attach", Window::attach).button("Attach"),
    on(Place::Write, "<Control>e", "editor", Window::edit).button("Editor"),
    on(
        Place::Write,
        "<Control><Shift>d",
        "throw away",
        Window::throw_writing,
    )
    .button("Throw away"),
    on(Place::Write, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Drafts, "h|q|Escape", "back", |w| w.back())
        .button("Back")
        .icon("go-previous-symbolic"),
    on(Place::Drafts, "j", "next", |w| w.go_letter(1)),
    on(Place::Drafts, "k", "previous", |w| w.go_letter(-1)),
    on(Place::Drafts, "l|o", "open", Window::open_letter),
    on(Place::Drafts, "c", "write", Window::write).button(WRITE),
    on(Place::Drafts, "d", "throw away", Window::throw_letter).button("Throw away"),
    on(Place::Drafts, "z", "undo", Window::take_back),
    on(Place::Drafts, "g", "first", |w| w.go_letter(i32::MIN)),
    on(Place::Drafts, "<Shift>g", "last", |w| w.go_letter(i32::MAX)),
    on(Place::Drafts, "<Control>l", "lock", Window::lock),
    on(
        Place::Drafts,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::Drafts, "x", "stop saving", Window::stop),
    on(Place::Outbox, "h|q|Escape", "back", |w| w.back())
        .button("Back")
        .icon("go-previous-symbolic"),
    on(Place::Outbox, "j", "next", |w| w.go_letter(1)),
    on(Place::Outbox, "k", "previous", |w| w.go_letter(-1)),
    on(Place::Outbox, "l|o", "make it a draft again", |w| {
        w.open_letter()
    })
    .button("Make it a draft again"),
    on(Place::Outbox, "y", "it arrived", |w| {
        w.decide(Decision::Arrived)
    })
    .button("It arrived"),
    on(Place::Outbox, "r", "send again", |w| {
        w.decide(Decision::Again)
    })
    .button("Send again"),
    on(Place::Outbox, "d", "give up", |w| {
        w.decide(Decision::GiveUp)
    })
    .button("Give up"),
    on(Place::Outbox, "z", "undo", Window::take_back),
    on(Place::Outbox, "g", "first", |w| w.go_letter(i32::MIN)),
    on(Place::Outbox, "<Shift>g", "last", |w| w.go_letter(i32::MAX)),
    on(Place::Outbox, "<Control>l", "lock", Window::lock),
    on(
        Place::Outbox,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::Outbox, "x", "stop saving", Window::stop),
    on(Place::List, "<Control>0", "all inboxes", |w| {
        w.switch_inbox(0)
    }),
    on(Place::List, "<Control>1", "first account", |w| {
        w.switch_inbox(1)
    }),
    on(Place::List, "<Control>2", "second account", |w| {
        w.switch_inbox(2)
    }),
    on(Place::List, "j", "next", |w| w.go(1)),
    on(Place::List, "k", "previous", |w| w.go(-1)),
    on(Place::List, "l|o", "open", |w| w.open_selected()),
    on(Place::List, "m|h", "mailboxes", |w| w.enter_mailboxes())
        .button(MAILBOXES)
        .icon("sidebar-show-symbolic"),
    on(Place::List, "r", "reply", |w| w.answer(Reply::Sender))
        .button("Reply")
        .icon("mail-reply-sender-symbolic"),
    on(Place::List, "<Shift>r", "reply to all", |w| {
        w.answer(Reply::All)
    })
    .button("Reply to all")
    .icon("mail-reply-all-symbolic"),
    on(Place::List, "f", "forward", |w| w.answer(Reply::Forward))
        .button("Forward")
        .icon("mail-forward-symbolic"),
    on(Place::List, "s", "star", |w| w.mark(STARRED, None))
        .button("Star")
        .icon("starred-symbolic")
        .apart(),
    on(Place::List, "u", "read or unread", |w| w.mark(SEEN, None))
        .button("Read/unread")
        .icon("mail-unread-symbolic"),
    on(Place::List, "e", "archive", |w| w.relocate(ARCHIVE))
        .button("Archive")
        .icon("mail-archive-symbolic folder-download-symbolic")
        .apart(),
    on(Place::List, "d", "delete", |w| w.relocate(TRASH))
        .when(elsewhere)
        .button("Delete")
        .icon("user-trash-symbolic"),
    on(Place::List, "i", "to the inbox", |w| w.relocate(INBOX))
        .when(put_away)
        .button("To the inbox"),
    on(Place::List, "d", "delete for good", |w| w.relocate(NOWHERE))
        .when(in_trash)
        .button("Delete for good"),
    on(Place::List, "c", "write", Window::write)
        .button(WRITE)
        .icon("mail-message-new-symbolic")
        .apart(),
    on(Place::List, "<Shift>s", "sort", |w| w.sort_next()),
    on(Place::List, "z", "undo", Window::take_back),
    on(Place::List, "<Control>d", "down", |w| w.go(10)),
    on(Place::List, "<Control>u", "up", |w| w.go(-10)),
    on(Place::List, "g", "first", |w| w.go(i64::MIN)),
    on(Place::List, "<Shift>g", "last", |w| w.go(i64::MAX)),
    on(Place::List, "<Control>l", "lock", Window::lock),
    on(
        Place::List,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::List, "x", "stop saving", Window::stop),
    on(Place::Message, "<Control>0", "all inboxes", |w| {
        w.switch_inbox(0)
    }),
    on(Place::Message, "<Control>1", "first account", |w| {
        w.switch_inbox(1)
    }),
    on(Place::Message, "<Control>2", "second account", |w| {
        w.switch_inbox(2)
    }),
    on(Place::Message, "h|q|Escape", "back", |w| w.back())
        .button("Back")
        .icon("go-previous-symbolic"),
    on(Place::Message, "p|<Shift>k", "previous", |w| w.turn(-1))
        .button("Previous")
        .icon("go-up-symbolic"),
    on(Place::Message, "n|<Shift>j", "next", |w| w.turn(1))
        .button("Next")
        .icon("go-down-symbolic"),
    on(Place::Message, "r", "reply", |w| w.answer(Reply::Sender))
        .button("Reply")
        .icon("mail-reply-sender-symbolic"),
    on(Place::Message, "<Shift>r", "reply to all", |w| {
        w.answer(Reply::All)
    })
    .button("Reply to all")
    .icon("mail-reply-all-symbolic"),
    on(Place::Message, "f", "forward", |w| w.answer(Reply::Forward))
        .button("Forward")
        .icon("mail-forward-symbolic"),
    on(Place::Message, "s", "star", |w| w.mark(STARRED, None))
        .button("Star")
        .icon("starred-symbolic")
        .apart(),
    on(Place::Message, "u", "read or unread", |w| {
        w.mark(SEEN, None)
    })
    .button("Read/unread")
    .icon("mail-unread-symbolic"),
    on(Place::Message, "e", "archive", |w| w.relocate(ARCHIVE))
        .button("Archive")
        .icon("mail-archive-symbolic folder-download-symbolic")
        .apart(),
    on(Place::Message, "d", "delete", |w| w.relocate(TRASH))
        .when(elsewhere)
        .button("Delete")
        .icon("user-trash-symbolic"),
    on(Place::Message, "i", "to the inbox", |w| w.relocate(INBOX))
        .when(put_away)
        .button("To the inbox"),
    on(Place::Message, "d", "delete for good", |w| {
        w.relocate(NOWHERE)
    })
    .when(in_trash)
    .button("Delete for good"),
    on(Place::Message, "a", "attachments", Window::show_files)
        .button(ATTACHMENTS)
        .icon("mail-attachment-symbolic")
        .apart(),
    on(Place::Message, "v", "HTML or text", Window::turn_over)
        .button(FORMAT)
        .icon("text-x-generic-symbolic"),
    on(
        Place::Message,
        "b",
        "original colours",
        Window::turn_colours,
    )
    .button(COLOURS),
    on(Place::Message, "c", "write", Window::write),
    on(Place::Message, "z", "undo", Window::take_back),
    on(Place::Message, "j", "down", |w| w.scroll(0.1)),
    on(Place::Message, "k", "up", |w| w.scroll(-0.1)),
    on(Place::Message, "<Control>d", "half a page down", |w| {
        w.scroll(0.5);
    }),
    on(Place::Message, "<Control>u", "half a page up", |w| {
        w.scroll(-0.5);
    }),
    on(Place::Message, "<Control>l", "lock", Window::lock),
    on(
        Place::Message,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::Message, "x", "stop saving", Window::stop),
    on(Place::Files, "h|q|Escape|a", "back", |w| w.leave_files())
        .button("Back")
        .icon("go-previous-symbolic"),
    // Enter saves as well. It is not listed, because it has to press a button that has the focus.
    on(Place::Files, "l|o", "save", |w| w.save_selected()).button("Save"),
    on(Place::Files, "<Shift>a", "save all", |w| w.save_all()).button("Save all"),
    on(Place::Files, "j", "next", |w| w.go_file(1)),
    on(Place::Files, "k", "previous", |w| w.go_file(-1)),
    on(Place::Files, "g", "first", |w| w.go_file(i32::MIN)),
    on(Place::Files, "<Shift>g", "last", |w| w.go_file(i32::MAX)),
    on(Place::Files, "<Control>l", "lock", Window::lock),
    on(
        Place::Files,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::Files, "x", "stop saving", Window::stop),
    // Like those of the mail list, as far as there is something for them to do.
    on(Place::Days, "<Control>0", "all inboxes", |w| {
        w.switch_inbox(0)
    }),
    on(Place::Days, "<Control>1", "first account", |w| {
        w.switch_inbox(1)
    }),
    on(Place::Days, "<Control>2", "second account", |w| {
        w.switch_inbox(2)
    }),
    on(Place::Days, "j", "next", |w| w.go_date(1)),
    on(Place::Days, "k", "previous", |w| w.go_date(-1)),
    on(Place::Days, "l|o", "open", Window::open_date),
    on(Place::Days, "m|h", "mailboxes", |w| w.enter_mailboxes())
        .button(MAILBOXES)
        .icon("sidebar-show-symbolic"),
    on(Place::Days, "a", "add a calendar", |w| w.add_calendar()).button("Add a calendar"),
    on(Place::Days, "c", "write", Window::write)
        .button(WRITE)
        .icon("mail-message-new-symbolic")
        .apart(),
    on(Place::Days, "<Control>d", "down", |w| w.go_date(10)),
    on(Place::Days, "<Control>u", "up", |w| w.go_date(-10)),
    on(Place::Days, "g", "first", |w| w.go_date(i32::MIN)),
    on(Place::Days, "<Shift>g", "last", |w| w.go_date(i32::MAX)),
    on(Place::Days, "<Control>l", "lock", Window::lock),
    on(
        Place::Days,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::Days, "x", "stop saving", Window::stop),
    on(Place::Event, "h|q|Escape", "back", Window::leave_date)
        .button("Back")
        .icon("go-previous-symbolic"),
    on(Place::Event, "p|<Shift>k", "previous", |w| w.turn_date(-1))
        .button("Previous")
        .icon("go-up-symbolic"),
    on(Place::Event, "n|<Shift>j", "next", |w| w.turn_date(1))
        .button("Next")
        .icon("go-down-symbolic"),
    on(Place::Event, "j", "down", |w| w.scroll_date(0.1)),
    on(Place::Event, "k", "up", |w| w.scroll_date(-0.1)),
    on(Place::Event, "<Control>d", "half a page down", |w| {
        w.scroll_date(0.5);
    }),
    on(Place::Event, "<Control>u", "half a page up", |w| {
        w.scroll_date(-0.5);
    }),
    on(Place::Event, "<Control>l", "lock", Window::lock),
    on(
        Place::Event,
        "question|<Shift>question",
        "all keys",
        Window::show_keys,
    ),
    on(Place::Event, "x", "stop saving", Window::stop),
    on(
        Place::Keys,
        "h|q|Escape|question|<Shift>question",
        "back",
        |w| w.leave_keys(),
    )
    .button("Back")
    .icon("go-previous-symbolic"),
    on(Place::Keys, "j", "down", |w| w.scroll_keys(0.2)),
    on(Place::Keys, "k", "up", |w| w.scroll_keys(-0.2)),
    on(Place::Keys, "<Control>l", "lock", Window::lock),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn no_key_does_two_things() {
        let mut seen = HashSet::new();
        for command in COMMANDS {
            for key in command.keys.split('|') {
                let roles = [None, Some(INBOX), Some(ARCHIVE), Some(TRASH)];
                for role in roles.into_iter().filter(|role| (command.when)(*role)) {
                    let new = seen.insert((command.place as u8, role, key));
                    assert!(new, "{key} is taken: {}", command.label);
                }
            }
        }
    }
    #[test]
    fn the_mouse_can_do_what_the_keys_can() {
        // A click on a line opens it, and the wheel moves.
        let by_hand = ["open", "next", "previous", "first", "last", "up", "down"];
        // Beside the mailboxes, in the menu above the list, and beside the sentence at the bottom.
        let always = [
            "all inboxes",
            "first account",
            "second account",
            "accounts",
            "all keys",
            "lock",
            "sort",
            "undo",
            "stop saving",
            "write",
        ];
        for command in COMMANDS.iter().filter(|command| command.button.is_empty()) {
            let label = command.label.trim_start_matches("half a page ");
            let there = by_hand.contains(&label) || always.contains(&label);
            let back = command.place == Place::Mailboxes && label == "back";
            assert!(there || back, "{label} has no button");
        }
        // The mailboxes cannot be used while something is typed, and neither can what is below.
        for place in [Place::Form, Place::Sender, Place::Write] {
            let mut here = COMMANDS.iter().filter(|command| command.place == place);
            assert!(here.any(|command| command.button == "Lock"));
        }
    }
}
