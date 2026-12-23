//! Everything a key can do, in one table.
use crate::window::{NOWHERE, Window};
use aether_ipc::{ARCHIVE, INBOX, SEEN, STARRED, TRASH};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Mailboxes,
    List,
    Message,
}

pub struct Command {
    pub place: Place,
    /// In the notation of GTK. The first one is shown.
    pub keys: &'static str,
    /// Empty if the key is shown somewhere else.
    pub label: &'static str,
    pub run: fn(&Rc<Window>),
    /// Whether it needs the trash to be shown, or anything else. `None` if it works everywhere.
    pub trash: Option<bool>,
}

impl Command {
    const fn trash(mut self, shown: bool) -> Self {
        self.trash = Some(shown);
        self
    }

    pub fn works(&self, place: Place, trash: bool) -> bool {
        self.place == place && self.trash.is_none_or(|shown| shown == trash)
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
        trash: None,
    }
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
    on(Place::Mailboxes, "x", "", Window::dismiss),
    on(Place::Mailboxes, "<Control>l", "lock", Window::lock),
    on(Place::List, "j", "next", |w| w.go(1)),
    on(Place::List, "k", "previous", |w| w.go(-1)),
    on(Place::List, "l|o", "open", |w| w.open_selected()),
    on(Place::List, "m|h", "mailboxes", Window::show_mailboxes),
    on(Place::List, "i", "to the inbox", |w| w.relocate(INBOX)).trash(true),
    on(Place::List, "d", "delete for good", |w| w.relocate(NOWHERE)).trash(true),
    on(Place::List, "s", "star", |w| w.mark(STARRED, None)),
    on(Place::List, "u", "read or unread", |w| w.mark(SEEN, None)),
    on(Place::List, "e", "archive", |w| w.relocate(ARCHIVE)),
    on(Place::List, "d", "delete", |w| w.relocate(TRASH)).trash(false),
    on(Place::List, "z", "undo", Window::take_back),
    on(Place::List, "x", "", Window::dismiss),
    on(Place::List, "<Control>d", "down", |w| w.go(10)),
    on(Place::List, "<Control>u", "up", |w| w.go(-10)),
    on(Place::List, "g", "first", |w| w.go(i64::MIN)),
    on(Place::List, "<Shift>g", "last", |w| w.go(i64::MAX)),
    on(Place::List, "<Control>l", "lock", Window::lock),
    on(Place::Message, "h|q|Escape", "back", |w| w.back()),
    on(Place::Message, "i", "to the inbox", |w| w.relocate(INBOX)).trash(true),
    on(Place::Message, "d", "delete for good", |w| {
        w.relocate(NOWHERE)
    })
    .trash(true),
    on(Place::Message, "s", "star", |w| w.mark(STARRED, None)),
    on(Place::Message, "u", "read or unread", |w| {
        w.mark(SEEN, None)
    }),
    on(Place::Message, "e", "archive", |w| w.relocate(ARCHIVE)),
    on(Place::Message, "d", "delete", |w| w.relocate(TRASH)).trash(false),
    on(Place::Message, "z", "undo", Window::take_back),
    on(Place::Message, "x", "", Window::dismiss),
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
                for trash in [false, true]
                    .into_iter()
                    .filter(|t| command.trash != Some(!t))
                {
                    let new = seen.insert((command.place as u8, trash, key));
                    assert!(new, "{key} is taken: {}", command.label);
                }
            }
        }
    }
}
