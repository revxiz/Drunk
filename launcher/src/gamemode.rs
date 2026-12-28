//! Feral GameMode for the Roblox process, asked for over D-Bus. Its `gamemoderun` wrapper preloads
//! libgamemodeauto into every program Roblox starts, WebKit's bubblewrap sandbox included, where it
//! can't reach D-Bus and aborts; registering the process from outside leaves its children alone.

use gtk::prelude::*;
use gtk::{gio, glib};

const NAME: &str = "com.feralinteractive.GameMode";
const PATH: &str = "/com/feralinteractive/GameMode";

pub fn available() -> bool {
    crate::runtime::find_program("gamemoded").is_some()
}

fn call(method: &'static str, pid: u32) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>) else {
        crate::runtime::append_log("launcher.log", "gamemode: no session bus");
        return;
    };
    bus.call(
        Some(NAME),
        PATH,
        NAME,
        method,
        Some(&(pid as i32,).to_variant()),
        Some(glib::VariantTy::new("(i)").expect("valid type")),
        gio::DBusCallFlags::NONE,
        5000,
        None::<&gio::Cancellable>,
        move |result| {
            let status = result.ok().and_then(|reply| reply.get::<(i32,)>()).map(|(status,)| status);
            if status != Some(0) {
                crate::runtime::append_log("launcher.log", &format!("gamemode: {method} {pid} answered {status:?}"));
            }
        },
    );
}

/// Asks gamemoded to optimise while `pid` runs, once the process is `program`: gamemoded reads the
/// process's executable, which it can't while a setuid wrapper (Mullvad's split tunnel launcher)
/// is still starting it. gamemoded also notices on its own when the process ends.
pub fn register(pid: u32, program: std::path::PathBuf) {
    let mut tries = 0;
    glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
        tries += 1;
        match std::fs::read_link(format!("/proc/{pid}/exe")) {
            Ok(exe) if exe == program => {
                call("RegisterGame", pid);
                glib::ControlFlow::Break
            }
            _ if tries >= 40 || unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 => {
                crate::runtime::append_log("launcher.log", &format!("gamemode: {pid} never became {}", program.display()));
                glib::ControlFlow::Break
            }
            _ => glib::ControlFlow::Continue,
        }
    });
}

pub fn unregister(pid: u32) {
    call("UnregisterGame", pid);
}
