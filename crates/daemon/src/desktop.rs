//! Locks Aether when a screen is locked and before the computer sleeps. logind announces both
//! on the system bus (ADR-0016).
use crate::Vault;
use dbus::{
    Message,
    arg::OwnedFd,
    channel::{BusType, Channel},
};
use std::{sync::mpsc::SyncSender, thread, time::Duration};

const BUS: &str = "org.freedesktop.DBus";
const LOGIND: &str = "org.freedesktop.login1";
const RULES: [&str; 3] = [
    "type='signal',sender='org.freedesktop.login1',\
     interface='org.freedesktop.login1.Session',member='Lock'",
    "type='signal',sender='org.freedesktop.login1',\
     interface='org.freedesktop.login1.Manager',member='PrepareForSleep'",
    // logind has stopped or was started again.
    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',\
     member='NameOwnerChanged',arg0='org.freedesktop.login1'",
];

/// Longest wait for one answer.
pub const ANSWER: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(2);

struct Logind {
    bus: Channel,
    /// The connection that owns logind's name. Any program can send a signal straight to
    /// Aether, but the bus itself fills in the sender.
    owner: String,
    /// Sleep waits while this is open.
    delay: Option<OwnedFd>,
}

/// Asks logind to wait before sleeping. Returns its connection too. Fails while the computer is
/// already going to sleep.
fn delay_sleep(bus: &Channel) -> Option<(String, OwnedFd)> {
    let manager = "org.freedesktop.login1.Manager";
    let call = Message::new_method_call(LOGIND, "/org/freedesktop/login1", manager, "Inhibit");
    let call = call.ok()?.append3("sleep", "Aether", "Locking the profile");
    let answer = bus.send_with_reply_and_block(call.append1("delay"), ANSWER);
    let answer = answer.ok()?;
    Some((answer.sender()?.to_string(), answer.read1().ok()?))
}

impl Logind {
    fn connect() -> Option<Self> {
        let bus = Channel::get_private(BusType::System).ok()?;
        for rule in RULES {
            let call = Message::new_method_call(BUS, "/org/freedesktop/DBus", BUS, "AddMatch");
            let call = call.ok()?.append1(rule);
            bus.send_with_reply_and_block(call, ANSWER).ok()?;
        }
        let (owner, delay) = delay_sleep(&bus)?;
        Some(Self {
            bus,
            owner,
            delay: Some(delay),
        })
    }

    /// Returns when the bus or logind is gone.
    fn follow(&mut self, vault: &Vault) -> Option<()> {
        loop {
            // Waiting ignores messages that have already arrived, so take those first.
            while let Some(message) = self.bus.pop_message() {
                let (Some(sender), Some(member)) = (message.sender(), message.member()) else {
                    continue;
                };
                let from_logind = *sender == *self.owner;
                match &*member {
                    "NameOwnerChanged" if &*sender == BUS => return None,
                    "Lock" if from_logind => drop(vault.lock()),
                    "PrepareForSleep" if from_logind => {
                        if matches!(message.read1(), Ok(false)) {
                            self.delay = Some(delay_sleep(&self.bus)?.1);
                            vault.listen(true);
                        } else {
                            vault.listen(false);
                            self.delay = None;
                        }
                    }
                    _ => {}
                }
            }
            self.bus.read_write(None).ok()?;
        }
    }
}

/// Never returns. Sends to `tried` once the first attempt to reach logind is over.
pub fn follow(vault: &Vault, tried: &SyncSender<()>) {
    loop {
        if let Some(mut logind) = Logind::connect() {
            vault.listen(true);
            let _ = tried.try_send(());
            logind.follow(vault);
            vault.listen(false);
        }
        let _ = tried.try_send(());
        thread::sleep(RETRY);
    }
}
