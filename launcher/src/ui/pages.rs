//! The settings pages: performance, Roblox's own game settings, network and general.

use std::path::Path;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

use super::{Launcher, rows};
use crate::paths;
use crate::roblox_settings::{self, GlobalSettings};
use crate::runtime;
use crate::settings::{DEVICE_TYPES, FRAME_RATES, MSAA_MODES, RENDER_SCALES, RENDERERS, TEXTURE_DETAILS, UPDATE_MODES, WINDOW_MODES};

/// Total size of the files under `dir`.
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(t) if t.is_dir() => dir_size(&entry.path()),
            Ok(t) if t.is_file() => entry.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

fn describe_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{} MB", b >> 20),
        _ => "less than 1 MB".into(),
    }
}

impl Launcher {
    /// A closure that changes the launcher's settings, for a row's change handler.
    fn setter<T: 'static>(self: &Rc<Self>, change: impl Fn(&mut crate::settings::Settings, T) + 'static) -> impl Fn(T) + 'static {
        let weak = Rc::downgrade(self);
        move |value| {
            if let Some(l) = weak.upgrade() {
                l.update_settings(|s| change(s, value));
            }
        }
    }

    pub(super) fn build_performance_page(self: &Rc<Self>) {
        let page = self.page("performance");
        let s = self.state.borrow().settings.clone();
        rows::dropdown(page, "Renderer", Some("Vulkan is faster and smoother on most PCs. OpenGL ES is the fallback."), RENDERERS, &s.renderer, self.setter(|s, v: &'static str| s.renderer = v.into()));
        rows::dropdown(page, "Frame rate limit", None, FRAME_RATES, &s.frame_rate, self.setter(|s, v: &'static str| s.frame_rate = v.into()));
        rows::dropdown(page, "Render resolution", Some("The 3D scene only. Menus and text stay sharp."), RENDER_SCALES, &s.render_scale, self.setter(|s, v: &'static str| s.render_scale = v.into()));
        rows::dropdown(page, "Anti-aliasing", None, MSAA_MODES, &s.msaa, self.setter(|s, v: &'static str| s.msaa = v.into()));
        rows::dropdown(page, "Texture detail", Some("Lower detail uses less video memory."), TEXTURE_DETAILS, &s.texture_detail, self.setter(|s, v: &'static str| s.texture_detail = v.into()));
        if crate::gamemode::available() {
            rows::switch(page, "GameMode", Some("Asks Feral GameMode for full CPU speed while Roblox runs."), s.gamemode, self.setter(|s, v: bool| s.gamemode = v));
        }
    }

    /// Roblox's own settings file. Roblox writes it while closing, so it is only changed while
    /// Roblox is closed, and every change rereads the file first.
    fn change_game_setting(self: &Rc<Self>, change: impl FnOnce(&mut GlobalSettings)) {
        if self.state.borrow().session.is_some() {
            self.say("Close Roblox first: it saves these settings while closing.", true);
            return;
        }
        let path = roblox_settings::path();
        let result = GlobalSettings::load(&path).and_then(|mut settings| {
            change(&mut settings);
            settings.save(&path)
        });
        match result {
            Ok(()) => self.say("", false),
            Err(e) => self.say(&format!("Couldn't change Roblox's settings: {e}"), true),
        }
    }

    fn game_setter<T: 'static>(self: &Rc<Self>, change: impl Fn(&mut GlobalSettings, T) + 'static) -> impl Fn(T) + 'static {
        let weak = Rc::downgrade(self);
        move |value| {
            if let Some(l) = weak.upgrade() {
                l.change_game_setting(|s| change(s, value));
            }
        }
    }

    pub(super) fn build_game_page(self: &Rc<Self>) {
        let page = self.page("game");
        let Ok(game) = GlobalSettings::load(&roblox_settings::path()) else {
            let note = gtk::Label::builder().label("Roblox creates these settings the first time it starts. Play once, then come back.").xalign(0.0).wrap(true).build();
            note.add_css_class("text");
            page.append(&note);
            return;
        };
        page.set_sensitive(self.state.borrow().session.is_none());
        let quality = game.get("SavedQualityLevel").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0).min(10);
        let levels: Vec<String> = std::iter::once("Automatic".to_string()).chain((1..=10).map(|n| n.to_string())).collect();
        rows::dropdown_indexed(page, "Graphics quality", Some("Roblox's own quality slider. Lower is faster."), &levels, quality, self.game_setter(|g, level: u32| g.set_graphics_quality(level)));
        if let Some(volume) = game.get_f64("MasterVolume") {
            rows::scale(page, "Volume", None, (0.0, 10.0, 1.0), (volume * 10.0).round(), self.game_setter(|g, v: f64| {
                g.set("MasterVolume", &format!("{}", (v.round() / 10.0)));
            }));
        }
        if let Some(sensitivity) = game.get_f64("MouseSensitivity") {
            rows::scale(page, "Camera sensitivity", None, (0.05, 4.0, 0.05), sensitivity, self.game_setter(|g, v: f64| {
                g.set("MouseSensitivity", &format!("{:.2}", v));
            }));
        }
        let toggles: [(&str, &'static str, Option<&str>); 3] = [
            ("Invert camera", "CameraYInverted", None),
            ("Reduced motion", "ReducedMotion", None),
            ("Performance stats", "PerformanceStatsVisible", Some("Roblox's frame rate and timing overlay.")),
        ];
        for (label, key, hint) in toggles {
            if let Some(value) = game.get_bool(key) {
                rows::switch(page, label, hint, value, self.game_setter(move |g, v: bool| {
                    g.set(key, if v { "true" } else { "false" });
                }));
            }
        }
    }

    pub(super) fn build_network_page(self: &Rc<Self>) {
        let page = self.page("network");
        let s = self.state.borrow().settings.clone();
        if runtime::find_program("mullvad-exclude").is_some() {
            rows::switch(
                page,
                "Play outside the VPN",
                Some("Starts Roblox outside the Mullvad tunnel. Ping is lower, and Roblox sees your real IP address."),
                s.bypass_vpn,
                self.setter(|s, v: bool| s.bypass_vpn = v),
            );
        }
        rows::switch(
            page,
            "Show the server's location",
            Some("After you join, Drunk asks ipinfo.io where the game server is and shows it in a notification."),
            s.server_location,
            self.setter(|s, v: bool| s.server_location = v),
        );
    }

    pub(super) fn build_general_page(self: &Rc<Self>) {
        let page = self.page("general");
        let s = self.state.borrow().settings.clone();
        rows::dropdown(page, "Window", Some("F11 switches fullscreen while playing."), WINDOW_MODES, &s.window_mode, self.setter(|s, v: &'static str| s.window_mode = v.into()));
        rows::dropdown(page, "Device", Some("What Roblox is told this PC is."), DEVICE_TYPES, &s.device_type, self.setter(|s, v: &'static str| s.device_type = v.into()));
        rows::dropdown(page, "Updates", None, UPDATE_MODES, &s.updates, self.setter(|s, v: &'static str| s.updates = v.into()));
        let cache = paths::cache_dir().join("app-cache/com.roblox.client");
        let weak = Rc::downgrade(self);
        let button = rows::button(page, "Roblox's cache", Some("Downloaded game assets. Roblox fetches them again when needed."), "Clear cache", move |button| {
            if let Some(l) = weak.upgrade() {
                l.clear_cache(button);
            }
        });
        button.set_sensitive(false);
        let running = self.state.borrow().session.is_some();
        let label = button.clone();
        glib::spawn_future_local(async move {
            let size = gio::spawn_blocking(move || dir_size(&cache)).await.unwrap_or(0);
            label.set_label(&format!("Clear {}", describe_size(size)));
            label.set_sensitive(!running && size > 0);
        });
    }

    fn clear_cache(self: &Rc<Self>, button: &gtk::Button) {
        if self.state.borrow().session.is_some() {
            self.say("Close Roblox first, then clear its cache.", true);
            return;
        }
        button.set_sensitive(false);
        let cache = paths::cache_dir().join("app-cache/com.roblox.client");
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let freed = dir_size(&cache);
                std::fs::remove_dir_all(&cache).map(|_| freed)
            })
            .await;
            let Some(l) = weak.upgrade() else { return };
            match result {
                Ok(Ok(freed)) => l.say(&format!("Cleared {} of cached assets.", describe_size(freed)), false),
                Ok(Err(e)) => l.say(&format!("Couldn't clear the cache: {e}"), true),
                Err(_) => l.say("Clearing the cache stopped unexpectedly.", true),
            }
            l.build_pages();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(describe_size(0), "less than 1 MB");
        assert_eq!(describe_size(5 << 20), "5 MB");
        assert_eq!(describe_size(2_684_354_560), "2.5 GB");
    }
}
