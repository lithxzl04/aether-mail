//! Everything a key can do, in one table.
use crate::window::{NOWHERE, Window};
use aether_ipc::{ARCHIVE, INBOX, SEEN, STARRED, TRASH};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Mailboxes,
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
    pub run: fn(&Rc<Window>),
    /// Whether it works in a mailbox with this role.
    pub when: fn(Option<&str>) -> bool,
}

impl Command {
    const fn when(mut self, when: fn(Option<&str>) -> bool) -> Self {
        self.when = when;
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

/// The arrow keys, Home, End, Page Up, Page Down and Enter work too. GTK brings them.
pub const COMMANDS: &[Command] = &[
    on(Place::Mailboxes, "j", "next", |w| w.go_mailbox(1)),
    on(Place::Mailboxes, "k", "previous", |w| w.go_mailbox(-1)),
    on(Place::Mailboxes, "l|o", "open", |w| w.open_mailbox()),
    on(Place::Mailboxes, "h|q|Escape|m", "back", |w| w.back()),
    on(Place::Mailboxes, "g", "first", |w| w.go_mailbox(i32::MIN)),
    on(Place::Mailboxes, "<Shift>g", "last", |w| {
        w.go_mailbox(i32::MAX);
    }),
    on(Place::Mailboxes, "x", "", Window::stop),
    on(Place::Mailboxes, "<Control>l", "lock", Window::lock),
    on(Place::List, "j", "next", |w| w.go(1)),
    on(Place::List, "k", "previous", |w| w.go(-1)),
    on(Place::List, "l|o", "open", |w| w.open_selected()),
    on(Place::List, "m|h", "mailboxes", Window::show_mailboxes),
    on(Place::List, "i", "to the inbox", |w| w.relocate(INBOX)).when(put_away),
    on(Place::List, "d", "delete for good", |w| w.relocate(NOWHERE)).when(in_trash),
    on(Place::List, "s", "star", |w| w.mark(STARRED, None)),
    on(Place::List, "u", "read or unread", |w| w.mark(SEEN, None)),
    on(Place::List, "e", "archive", |w| w.relocate(ARCHIVE)),
    on(Place::List, "d", "delete", |w| w.relocate(TRASH)).when(elsewhere),
    on(Place::List, "z", "undo", Window::take_back),
    on(Place::List, "x", "", Window::stop),
    on(Place::List, "<Control>d", "down", |w| w.go(10)),
    on(Place::List, "<Control>u", "up", |w| w.go(-10)),
    on(Place::List, "g", "first", |w| w.go(i64::MIN)),
    on(Place::List, "<Shift>g", "last", |w| w.go(i64::MAX)),
    on(Place::List, "<Control>l", "lock", Window::lock),
    on(Place::Message, "h|q|Escape", "back", |w| w.back()),
    on(Place::Message, "i", "to the inbox", |w| w.relocate(INBOX)).when(put_away),
    on(Place::Message, "d", "delete for good", |w| {
        w.relocate(NOWHERE)
    })
    .when(in_trash),
    on(Place::Message, "s", "star", |w| w.mark(STARRED, None)),
    on(Place::Message, "u", "read or unread", |w| {
        w.mark(SEEN, None)
    }),
    on(Place::Message, "e", "archive", |w| w.relocate(ARCHIVE)),
    on(Place::Message, "d", "delete", |w| w.relocate(TRASH)).when(elsewhere),
    on(Place::Message, "z", "undo", Window::take_back),
    on(Place::Message, "x", "", Window::stop),
    on(Place::Message, "a", "attachments", Window::show_files),
    on(Place::Message, "v", "HTML or text", Window::turn_over),
    on(Place::Message, "j", "down", |w| w.scroll(0.1)),
    on(Place::Message, "k", "up", |w| w.scroll(-0.1)),
    on(Place::Message, "<Control>d", "half a page down", |w| {
        w.scroll(0.5);
    }),
    on(Place::Message, "<Control>u", "half a page up", |w| {
        w.scroll(-0.5);
    }),
    on(Place::Message, "n|<Shift>j", "next", |w| w.turn(1)),
    on(Place::Message, "p|<Shift>k", "previous", |w| w.turn(-1)),
    on(Place::Message, "<Control>l", "lock", Window::lock),
    on(Place::Files, "Return|KP_Enter|l|o", "save", |w| {
        w.save_selected();
    }),
    on(Place::Files, "<Shift>a", "save all", |w| w.save_all()),
    on(Place::Files, "j", "next", |w| w.go_file(1)),
    on(Place::Files, "k", "previous", |w| w.go_file(-1)),
    on(Place::Files, "h|q|Escape|a", "back", |w| w.leave_files()),
    on(Place::Files, "g", "first", |w| w.go_file(i32::MIN)),
    on(Place::Files, "<Shift>g", "last", |w| w.go_file(i32::MAX)),
    on(Place::Files, "x", "", Window::stop),
    on(Place::Files, "<Control>l", "lock", Window::lock),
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
}
