//! Reads calendars (iCalendar, RFC 5545) and calculates the dates of their events. Anyone can write
//! a calendar, so everything here has a limit, and nothing panics on damaged input. The bytes of an
//! event are never changed. Without files and without a network.
#![forbid(unsafe_code)]
mod event;
mod lines;
mod rule;
mod zone;

pub use event::{Found, Part, Point, Series};
pub use jiff;
pub use lines::{File, mark, split};
pub use zone::Zones;

/// Most bytes of an event. Each changed date of a series is one of its own.
pub const LARGEST: usize = 1 << 20;
/// Most steps to find the dates of one event. A day that is looked at is a step, and so is each
/// time on it. A daily event that began 200 years ago stays below it.
pub const STEPS: u32 = 100_000;
/// Most dates of one event in one answer.
pub const DATES: usize = 1000;

#[cfg(test)]
mod tests;
