//! The launcher's settings file, ~/.config/drunk/settings.json.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const WINDOW_MODES: &[(&str, &str)] = &[("window", "Window"), ("maximized", "Maximized"), ("fullscreen", "Fullscreen")];
/// Roblox's frame limiter stops at 240.
pub const FRAME_RATES: &[(&str, &str)] = &[
    ("display", "Match display"),
    ("60", "60 FPS"),
    ("120", "120 FPS"),
    ("144", "144 FPS"),
    ("165", "165 FPS"),
    ("unlimited", "240 FPS"),
];
pub const RENDERERS: &[(&str, &str)] = &[("vulkan", "Vulkan"), ("opengl", "OpenGL ES")];
/// Share of the screen's pixels the 3D scene renders at; the interface stays sharp.
pub const RENDER_SCALES: &[(&str, &str)] = &[
    ("auto", "Automatic"),
    ("10", "Full"),
    ("9", "90%"),
    ("8", "80%"),
    ("7", "70%"),
    ("6", "60%"),
    ("5", "50%"),
];
pub const MSAA_MODES: &[(&str, &str)] = &[("auto", "Automatic"), ("1", "Off"), ("2", "2x"), ("4", "4x"), ("8", "8x")];
pub const TEXTURE_DETAILS: &[(&str, &str)] = &[("full", "Full"), ("half", "Half"), ("quarter", "Quarter")];
pub const UPDATE_MODES: &[(&str, &str)] = &[("auto", "Install automatically"), ("notify", "Only tell me"), ("off", "Off")];
pub const DEVICE_TYPES: &[(&str, &str)] = &[("linux", "Linux PC"), ("windows", "Windows PC"), ("android", "Android tablet")];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub width: u32,
    pub height: u32,
    pub window_mode: String,
    pub frame_rate: String,
    pub renderer: String,
    pub render_scale: String,
    pub msaa: String,
    pub texture_detail: String,
    /// Feral GameMode while Roblox runs, when it is installed.
    pub gamemode: bool,
    /// Start Roblox outside the Mullvad VPN tunnel, when Mullvad is installed.
    pub bypass_vpn: bool,
    /// Look up and show where the game server is after joining.
    pub server_location: bool,
    pub updates: String,
    /// What Roblox is told it runs on: its user agent, device name and ChromeOS laptop mode.
    pub device_type: String,
    pub shift_lock_enabled_once: bool,
    /// Your own fast flags, by the name you gave (prefixed or not).
    pub fast_flags: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            width: 1600,
            height: 900,
            window_mode: "window".into(),
            frame_rate: "display".into(),
            renderer: "vulkan".into(),
            render_scale: "auto".into(),
            msaa: "auto".into(),
            texture_detail: "full".into(),
            gamemode: true,
            bypass_vpn: false,
            server_location: false,
            updates: "auto".into(),
            device_type: "linux".into(),
            shift_lock_enabled_once: false,
            fast_flags: BTreeMap::new(),
        }
    }
}

fn known(value: &str, options: &[(&str, &str)]) -> bool {
    options.iter().any(|(v, _)| *v == value)
}

impl Settings {
    /// Settings from disk; a missing or damaged file, or unknown values, fall back to the defaults.
    pub fn load(path: &Path) -> Settings {
        let mut settings: Settings = fs::read(path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
        let defaults = Settings::default();
        let choices: [(&mut String, &[(&str, &str)], String); 8] = [
            (&mut settings.window_mode, WINDOW_MODES, defaults.window_mode),
            (&mut settings.frame_rate, FRAME_RATES, defaults.frame_rate),
            (&mut settings.renderer, RENDERERS, defaults.renderer),
            (&mut settings.render_scale, RENDER_SCALES, defaults.render_scale),
            (&mut settings.msaa, MSAA_MODES, defaults.msaa),
            (&mut settings.texture_detail, TEXTURE_DETAILS, defaults.texture_detail),
            (&mut settings.updates, UPDATE_MODES, defaults.updates),
            (&mut settings.device_type, DEVICE_TYPES, defaults.device_type),
        ];
        for (value, options, default) in choices {
            if !known(value, options) {
                *value = default;
            }
        }
        if !(320..=16384).contains(&settings.width) || !(240..=16384).contains(&settings.height) {
            settings.width = defaults.width;
            settings.height = defaults.height;
        }
        settings
    }

    /// Written to a temporary file and renamed, so a crash never leaves half a file behind.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        crate::fsutil::write_atomic(path, &json, 0o644)
    }

    /// The fast flags the settings above stand for, by engine name.
    pub fn engine_flags(&self) -> Vec<(&'static str, String)> {
        let fps = match self.frame_rate.as_str() {
            "unlimited" => "240".to_string(),
            "display" => "display".to_string(),
            n => n.to_string(),
        };
        let mut flags = vec![("TaskSchedulerTargetFps", fps)];
        if self.render_scale != "auto" {
            flags.push(("DebugAutomaticDRSAreaScaleOverrideTenths", self.render_scale.clone()));
        }
        if self.msaa != "auto" {
            flags.push(("DebugForceMSAASamples", self.msaa.clone()));
        }
        match self.texture_detail.as_str() {
            "half" => flags.push(("DebugTextureManagerSkipMips", "1".into())),
            "quarter" => flags.push(("DebugTextureManagerSkipMips", "2".into())),
            _ => {}
        }
        flags
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let dir = crate::fsutil::test_dir("settings-missing");
        assert_eq!(Settings::load(&dir.join("nope.json")), Settings::default());
    }

    #[test]
    fn keeps_old_keys_and_repairs_bad_values() {
        let dir = crate::fsutil::test_dir("settings-old");
        let path = dir.join("settings.json");
        fs::write(&path, r#"{"width": 1280, "height": 720, "window_mode": "maximized", "frame_rate": "bogus", "renderer": "directx", "shift_lock_enabled_once": true}"#).unwrap();
        let settings = Settings::load(&path);
        assert_eq!((settings.width, settings.height), (1280, 720));
        assert_eq!(settings.window_mode, "maximized");
        assert_eq!(settings.frame_rate, "display");
        assert_eq!(settings.renderer, "vulkan");
        assert_eq!(settings.device_type, "linux");
        assert!(settings.shift_lock_enabled_once);
        assert!(settings.gamemode);
    }

    #[test]
    fn round_trips() {
        let dir = crate::fsutil::test_dir("settings-roundtrip");
        let path = dir.join("sub/settings.json");
        let mut settings = Settings { device_type: "windows".into(), updates: "off".into(), msaa: "4".into(), ..Settings::default() };
        settings.fast_flags.insert("FFlagDebugSkyGray".into(), "true".into());
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        settings.fast_flags.clear();
        settings.save(&path).unwrap();
        assert!(Settings::load(&path).fast_flags.is_empty());
    }

    #[test]
    fn settings_become_engine_flags() {
        let settings = Settings::default();
        assert_eq!(settings.engine_flags(), vec![("TaskSchedulerTargetFps", "display".to_string())]);
        let tuned = Settings { frame_rate: "unlimited".into(), render_scale: "7".into(), msaa: "1".into(), texture_detail: "quarter".into(), ..Settings::default() };
        assert_eq!(
            tuned.engine_flags(),
            vec![
                ("TaskSchedulerTargetFps", "240".to_string()),
                ("DebugAutomaticDRSAreaScaleOverrideTenths", "7".to_string()),
                ("DebugForceMSAASamples", "1".to_string()),
                ("DebugTextureManagerSkipMips", "2".to_string()),
            ]
        );
    }
}
