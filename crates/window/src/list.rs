//! The messages of the list, as GTK wants them: their number is known, and what they contain
//! is loaded only for those in view.
use gtk4::{gio, glib, prelude::*, subclass::prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Entry {
        pub id: Cell<i64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Entry {
        const NAME: &'static str = "AetherEntry";
        type Type = super::Entry;
    }

    impl ObjectImpl for Entry {}

    #[derive(Default)]
    pub struct Order {
        pub ids: RefCell<Vec<i64>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Order {
        const NAME: &'static str = "AetherOrder";
        type Type = super::Order;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for Order {}

    impl ListModelImpl for Order {
        fn item_type(&self) -> glib::Type {
            super::Entry::static_type()
        }

        fn n_items(&self) -> u32 {
            self.ids.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            let id = *self.ids.borrow().get(position as usize)?;
            let entry: super::Entry = glib::Object::new();
            entry.imp().id.set(id);
            Some(entry.upcast())
        }
    }
}

glib::wrapper! {
    /// One message.
    pub struct Entry(ObjectSubclass<imp::Entry>);
}

glib::wrapper! {
    pub struct Order(ObjectSubclass<imp::Order>) @implements gio::ListModel;
}

impl Entry {
    pub fn id(&self) -> i64 {
        self.imp().id.get()
    }
}

/// What differs between two orders: where it starts, and how many are there before and after.
fn difference(old: &[i64], new: &[i64]) -> (usize, usize, usize) {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[same..], &new[same..]);
    let tail = old.iter().rev().zip(new.iter().rev());
    let tail = tail.take_while(|(a, b)| a == b).count();
    (same, old.len() - tail, new.len() - tail)
}

/// Where the message at a position is in the new order. If it is not there any more, the place of
/// the next one that is, or else of the last.
pub fn follow(old: &[i64], at: usize, new: &[i64]) -> Option<u32> {
    let id = old.get(at)?;
    let same = new.iter().position(|other| other == id);
    let next = || {
        let places: HashMap<_, _> = new.iter().zip(0..).collect();
        let next = old[at..].iter().find_map(|id| places.get(id).copied());
        next.or(new.len().checked_sub(1))
    };
    same.or_else(next).map(|n| n as u32)
}

/// Keeps what is listed already in its place, so that a message does not jump away when it was
/// read. New ones come first.
pub fn settle(old: &[i64], new: Vec<i64>) -> Vec<i64> {
    let (before, now): (HashSet<_>, HashSet<_>) =
        (old.iter().copied().collect(), new.iter().copied().collect());
    let fresh = new.into_iter().filter(|id| !before.contains(id));
    let kept = old.iter().copied().filter(|id| now.contains(id));
    fresh.chain(kept).collect()
}

impl Order {
    pub fn new() -> Self {
        glib::Object::new()
    }

    pub fn id(&self, position: u32) -> Option<i64> {
        self.imp().ids.borrow().get(position as usize).copied()
    }

    pub fn ids(&self) -> Vec<i64> {
        self.imp().ids.borrow().clone()
    }

    /// Reports only what changed, so the list stays where it is when new mail arrives.
    pub fn set(&self, ids: Vec<i64>) {
        let (start, removed, added) = difference(&self.imp().ids.borrow(), &ids);
        self.imp().ids.replace(ids);
        if removed + added > 0 {
            self.items_changed(start as u32, removed as u32, added as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selection_goes_to_the_next_message() {
        let old = [5, 4, 3, 2];
        for (at, new, expected) in [
            (1, &[5, 4, 3, 2][..], Some(1)),
            // New mail arrived.
            (1, &[7, 6, 5, 4, 3, 2], Some(3)),
            (1, &[5, 3, 2], Some(1)),
            (1, &[6, 5, 2], Some(2)),
            // Nothing after it is left.
            (2, &[5, 4], Some(1)),
            (0, &[], None),
            // Nothing was selected.
            (9, &[5], None),
        ] {
            assert_eq!(follow(&old, at, new), expected, "{at} {new:?}");
        }
    }

    #[test]
    fn a_message_stays_in_its_place_when_it_was_read() {
        // 4 was read and would come after 2, 9 is new, and 3 is gone.
        assert_eq!(settle(&[5, 4, 3, 2], vec![9, 5, 2, 4]), [9, 5, 4, 2]);
        assert_eq!(settle(&[], vec![2, 1]), [2, 1]);
    }

    #[test]
    fn only_the_difference_is_reported() {
        for (old, new, expected) in [
            (&[][..], &[3, 2, 1][..], (0, 0, 3)),
            (&[3, 2, 1], &[3, 2, 1], (3, 0, 0)),
            (&[3, 2, 1], &[4, 3, 2, 1], (0, 0, 1)),
            (&[3, 2, 1], &[3, 1], (1, 1, 0)),
            (&[3, 2, 1], &[5, 2, 4], (0, 3, 3)),
            // Longer than either could be if both ends were counted twice.
            (&[1, 1], &[1, 1, 1], (2, 0, 1)),
            (&[3, 2, 1], &[], (0, 3, 0)),
        ] {
            assert_eq!(difference(old, new), expected, "{old:?} {new:?}");
        }
    }
}
