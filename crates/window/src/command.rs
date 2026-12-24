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
}

pub struct Command {
    pub place: Place,
    /// In the notation of GTK. The first one is shown.
    pub keys: &'static str,
    /// Empty if the key is shown somewhere else.
    pub label: &'static str,
    /// What its button says. Empty if there is none, because a click or the wheel does the same.
    pub button: &'static str,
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
pub const STOP: &str = "Stop";
pub const ATTACHMENTS: &str = "Attachments";
pub const FORMAT: &str = "HTML/text";

/// The arrow keys, Home, End, Page Up, Page Down and Enter work too. GTK brings them.
pub const COMMANDS: &[Command] = &[
    on(Place::Mailboxes, "h|q|Escape|m", "back", |w| w.back()).button("Back"),
    on(Place::Mailboxes, "j", "next", |w| w.go_mailbox(1)),
    on(Place::Mailboxes, "k", "previous", |w| w.go_mailbox(-1)),
    on(Place::Mailboxes, "l|o", "open", |w| w.open_mailbox()),
    on(Place::Mailboxes, "a", "accounts", Window::show_accounts).button("Accounts"),
    on(Place::Mailboxes, "g", "first", |w| w.go_mailbox(i32::MIN)),
    on(Place::Mailboxes, "<Shift>g", "last", |w| {
        w.go_mailbox(i32::MAX);
    }),
    on(Place::Mailboxes, "<Control>l", "lock", Window::lock).button("Lock"),
    // At the end, because it comes and goes. It must not move the others.
    on(Place::Mailboxes, "x", "", Window::stop).button(STOP),
    on(Place::Accounts, "h|q|Escape", "back", |w| w.back()).button("Back"),
    on(Place::Accounts, "a", "add", |w| w.add_account()).button("Add"),
    on(Place::Accounts, "e", "name and copies", Window::edit_sender).button("Name and copies"),
    on(Place::Accounts, "d", "remove", Window::remove_account).button("Remove"),
    on(Place::Accounts, "j", "next", |w| w.go_account(1)),
    on(Place::Accounts, "k", "previous", |w| w.go_account(-1)),
    on(Place::Accounts, "g", "first", |w| w.go_account(i32::MIN)),
    on(Place::Accounts, "<Shift>g", "last", |w| {
        w.go_account(i32::MAX);
    }),
    on(Place::Accounts, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Accounts, "x", "", Window::stop).button(STOP),
    on(Place::Form, "Escape", "back", |w| w.leave_form()).button("Back"),
    on(Place::Form, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Sender, "Escape", "back", Window::show_accounts).button("Back"),
    on(Place::Sender, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Write, "Escape", "back, the draft stays", |w| {
        w.leave_writing()
    })
    .button("Back"),
    on(
        Place::Write,
        "<Control>Return|<Control>KP_Enter",
        "send",
        Window::send,
    )
    .button("Send"),
    on(Place::Write, "<Control>o", "attach", Window::attach).button("Attach"),
    on(
        Place::Write,
        "<Control><Shift>d",
        "throw away",
        Window::throw_writing,
    )
    .button("Throw away"),
    on(Place::Write, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Drafts, "h|q|Escape", "back", |w| w.back()).button("Back"),
    on(Place::Drafts, "j", "next", |w| w.go_letter(1)),
    on(Place::Drafts, "k", "previous", |w| w.go_letter(-1)),
    on(Place::Drafts, "l|o", "open", Window::open_letter),
    on(Place::Drafts, "c", "write", Window::write).button("Write"),
    on(Place::Drafts, "d", "throw away", Window::throw_letter).button("Throw away"),
    on(Place::Drafts, "z", "undo", Window::take_back).button("Undo"),
    on(Place::Drafts, "g", "first", |w| w.go_letter(i32::MIN)),
    on(Place::Drafts, "<Shift>g", "last", |w| w.go_letter(i32::MAX)),
    on(Place::Drafts, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Drafts, "x", "", Window::stop).button(STOP),
    on(Place::Outbox, "h|q|Escape", "back", |w| w.back()).button("Back"),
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
    on(Place::Outbox, "z", "undo", Window::take_back).button("Undo"),
    on(Place::Outbox, "g", "first", |w| w.go_letter(i32::MIN)),
    on(Place::Outbox, "<Shift>g", "last", |w| w.go_letter(i32::MAX)),
    on(Place::Outbox, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Outbox, "x", "", Window::stop).button(STOP),
    on(Place::List, "j", "next", |w| w.go(1)),
    on(Place::List, "k", "previous", |w| w.go(-1)),
    on(Place::List, "l|o", "open", |w| w.open_selected()),
    on(Place::List, "m|h", "mailboxes", Window::show_mailboxes).button("Mailboxes"),
    on(Place::List, "i", "to the inbox", |w| w.relocate(INBOX))
        .when(put_away)
        .button("To the inbox"),
    on(Place::List, "d", "delete for good", |w| w.relocate(NOWHERE))
        .when(in_trash)
        .button("Delete for good"),
    on(Place::List, "c", "write", Window::write).button("Write"),
    on(Place::List, "r", "reply", |w| w.answer(Reply::Sender)).button("Reply"),
    on(Place::List, "<Shift>r", "reply to all", |w| {
        w.answer(Reply::All)
    })
    .button("Reply to all"),
    on(Place::List, "f", "forward", |w| w.answer(Reply::Forward)).button("Forward"),
    on(Place::List, "s", "star", |w| w.mark(STARRED, None)).button("Star"),
    on(Place::List, "u", "read or unread", |w| w.mark(SEEN, None)).button("Read/unread"),
    on(Place::List, "e", "archive", |w| w.relocate(ARCHIVE)).button("Archive"),
    on(Place::List, "d", "delete", |w| w.relocate(TRASH))
        .when(elsewhere)
        .button("Delete"),
    on(Place::List, "z", "undo", Window::take_back).button("Undo"),
    on(Place::List, "<Control>d", "down", |w| w.go(10)),
    on(Place::List, "<Control>u", "up", |w| w.go(-10)),
    on(Place::List, "g", "first", |w| w.go(i64::MIN)),
    on(Place::List, "<Shift>g", "last", |w| w.go(i64::MAX)),
    on(Place::List, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::List, "x", "", Window::stop).button(STOP),
    on(Place::Message, "h|q|Escape", "back", |w| w.back()).button("Back"),
    on(Place::Message, "p|<Shift>k", "previous", |w| w.turn(-1)).button("Previous"),
    on(Place::Message, "n|<Shift>j", "next", |w| w.turn(1)).button("Next"),
    on(Place::Message, "i", "to the inbox", |w| w.relocate(INBOX))
        .when(put_away)
        .button("To the inbox"),
    on(Place::Message, "d", "delete for good", |w| {
        w.relocate(NOWHERE)
    })
    .when(in_trash)
    .button("Delete for good"),
    on(Place::Message, "c", "write", Window::write).button("Write"),
    on(Place::Message, "r", "reply", |w| w.answer(Reply::Sender)).button("Reply"),
    on(Place::Message, "<Shift>r", "reply to all", |w| {
        w.answer(Reply::All)
    })
    .button("Reply to all"),
    on(Place::Message, "f", "forward", |w| w.answer(Reply::Forward)).button("Forward"),
    on(Place::Message, "s", "star", |w| w.mark(STARRED, None)).button("Star"),
    on(Place::Message, "u", "read or unread", |w| {
        w.mark(SEEN, None)
    })
    .button("Read/unread"),
    on(Place::Message, "e", "archive", |w| w.relocate(ARCHIVE)).button("Archive"),
    on(Place::Message, "d", "delete", |w| w.relocate(TRASH))
        .when(elsewhere)
        .button("Delete"),
    on(Place::Message, "z", "undo", Window::take_back).button("Undo"),
    on(Place::Message, "a", "attachments", Window::show_files).button(ATTACHMENTS),
    on(Place::Message, "v", "HTML or text", Window::turn_over).button(FORMAT),
    on(Place::Message, "j", "down", |w| w.scroll(0.1)),
    on(Place::Message, "k", "up", |w| w.scroll(-0.1)),
    on(Place::Message, "<Control>d", "half a page down", |w| {
        w.scroll(0.5);
    }),
    on(Place::Message, "<Control>u", "half a page up", |w| {
        w.scroll(-0.5);
    }),
    on(Place::Message, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Message, "x", "", Window::stop).button(STOP),
    on(Place::Files, "h|q|Escape|a", "back", |w| w.leave_files()).button("Back"),
    // Enter saves as well. It is not listed, because it has to press a button that has the focus.
    on(Place::Files, "l|o", "save", |w| w.save_selected()).button("Save"),
    on(Place::Files, "<Shift>a", "save all", |w| w.save_all()).button("Save all"),
    on(Place::Files, "j", "next", |w| w.go_file(1)),
    on(Place::Files, "k", "previous", |w| w.go_file(-1)),
    on(Place::Files, "g", "first", |w| w.go_file(i32::MIN)),
    on(Place::Files, "<Shift>g", "last", |w| w.go_file(i32::MAX)),
    on(Place::Files, "<Control>l", "lock", Window::lock).button("Lock"),
    on(Place::Files, "x", "", Window::stop).button(STOP),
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
        for command in COMMANDS.iter().filter(|command| command.button.is_empty()) {
            let label = command.label.trim_start_matches("half a page ");
            assert!(by_hand.contains(&label), "{label} has no button");
        }
    }
}
