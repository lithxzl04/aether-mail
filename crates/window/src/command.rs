//! Everything a key can do, in one table.
use crate::window::Window;
use aether_ipc::{ARCHIVE, SEEN, STARRED, TRASH};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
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
    }
}

/// The arrow keys, Home, End, Page Up, Page Down and Enter work too. GTK brings them.
pub const COMMANDS: &[Command] = &[
    on(Place::List, "j", "next", |w| w.go(1)),
    on(Place::List, "k", "previous", |w| w.go(-1)),
    on(Place::List, "l|o", "open", |w| w.open_selected()),
    on(Place::List, "s", "star", |w| w.mark(STARRED, None)),
    on(Place::List, "u", "read or unread", |w| w.mark(SEEN, None)),
    on(Place::List, "e", "archive", |w| w.relocate(ARCHIVE)),
    on(Place::List, "d", "delete", |w| w.relocate(TRASH)),
    on(Place::List, "z", "undo", Window::take_back),
    on(Place::List, "x", "", Window::dismiss),
    on(Place::List, "<Control>d", "down", |w| w.go(10)),
    on(Place::List, "<Control>u", "up", |w| w.go(-10)),
    on(Place::List, "g", "first", |w| w.go(i64::MIN)),
    on(Place::List, "<Shift>g", "last", |w| w.go(i64::MAX)),
    on(Place::List, "<Control>l", "lock", Window::lock),
    on(Place::Message, "h|q|Escape", "back", |w| w.back()),
    on(Place::Message, "s", "star", |w| w.mark(STARRED, None)),
    on(Place::Message, "u", "read or unread", |w| {
        w.mark(SEEN, None)
    }),
    on(Place::Message, "e", "archive", |w| w.relocate(ARCHIVE)),
    on(Place::Message, "d", "delete", |w| w.relocate(TRASH)),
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
                let new = seen.insert((command.place as u8, key));
                assert!(new, "{key} is taken: {}", command.label);
            }
        }
    }
}
