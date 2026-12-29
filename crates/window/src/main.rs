//! Aether's window. It shows what the daemon sends and has no network (ADR-0017, ADR-0018). It writes
//! nothing to the disk but the attachments that the user saves (ADR-0023). The file of an external
//! editor is in memory (ADR-0031).
#![deny(unsafe_code)]
mod attaching;
mod command;
mod editing;
mod html;
mod list;
mod places;
mod saving;
mod show;
mod window;

use gtk4::{self as gtk, glib, prelude::*};
use rustix::{
    mount::{MountFlags, mount},
    process::{
        DumpableBehavior, Resource, Rlimit, getegid, geteuid, set_dumpable_behavior, setrlimit,
    },
    thread::UnshareFlags,
};
use std::{fs, io, path::Path};

/// Where other programs look up names on the internet for whoever asks. A network of its own does
/// not stop that, because these are files.
const LOOKUPS: [&str; 3] = ["/run/nscd", "/run/systemd/resolve", "/run/avahi-daemon"];

/// Moves this process into a network without any connection. Local sockets that are files, such
/// as those of Wayland, D-Bus and the daemon, still work, but not those for looking up names.
fn leave_network() -> io::Result<()> {
    let (user, group) = (geteuid().as_raw(), getegid().as_raw());
    // SAFETY: only `UnshareFlags::FILES` can take descriptors away from other threads. There are
    // no other threads yet either, or the kernel would refuse a new user namespace.
    #[allow(unsafe_code)]
    unsafe {
        rustix::thread::unshare_unsafe(
            UnshareFlags::NEWUSER | UnshareFlags::NEWNS | UnshareFlags::NEWNET,
        )?;
    }
    // Stay the same user, or D-Bus and the daemon would see a stranger.
    fs::write("/proc/self/setgroups", "deny")?;
    fs::write("/proc/self/uid_map", format!("{user} {user} 1"))?;
    fs::write("/proc/self/gid_map", format!("{group} {group} 1"))?;
    // Only this process and those it starts see the empty directories.
    let flags = MountFlags::RDONLY | MountFlags::NOSUID | MountFlags::NODEV | MountFlags::NOEXEC;
    for lookup in LOOKUPS.into_iter().filter(|path| Path::new(path).exists()) {
        mount("none", lookup, "tmpfs", flags, None)?;
    }
    Ok(())
}

fn main() -> io::Result<glib::ExitCode> {
    leave_network().map_err(|error| {
        let why = format!("cannot give up the network, so Aether does not start: {error}");
        io::Error::new(error.kind(), why)
    })?;
    // As in the daemon (ADR-0006). It has to come second, because /proc/self is closed afterwards.
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    let none = Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    setrlimit(Resource::Core, none)?;
    let app = gtk::Application::builder()
        .application_id("io.github.lithxzl04.Aether")
        .build();
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => window::open(app),
    });
    Ok(app.run())
}
