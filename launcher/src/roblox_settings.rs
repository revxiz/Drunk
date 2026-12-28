//! Roblox's own saved settings, GlobalBasicSettings_13.xml in the app's files. Roblox reads the file
//! when it starts and writes it while closing, so Drunk only changes it while Roblox is closed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn path() -> PathBuf {
    crate::paths::app_data().join("files/appData/GlobalBasicSettings_13.xml")
}

/// The file's text, with values found and replaced by setting name. Settings are elements such as
/// `<float name="MasterVolume">0.5</float>`; only settings already in the file are changed.
#[derive(Clone, Debug, PartialEq)]
pub struct GlobalSettings {
    text: String,
}

impl GlobalSettings {
    pub fn load(path: &Path) -> io::Result<GlobalSettings> {
        Ok(GlobalSettings { text: fs::read_to_string(path)? })
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        crate::fsutil::write_atomic(path, self.text.as_bytes(), 0o644)
    }

    /// Byte range of a setting's value.
    fn value_range(&self, name: &str) -> Option<(usize, usize)> {
        let start = self.text.find(&format!(" name=\"{name}\">"))? + name.len() + 9;
        let end = start + self.text[start..].find("</")?;
        Some((start, end))
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.value_range(name).map(|(start, end)| &self.text[start..end])
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        self.get(name)?.trim().parse().ok()
    }

    pub fn get_bool(&self, name: &str) -> Option<bool> {
        match self.get(name)?.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    /// Returns false when the file has no such setting.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        match self.value_range(name) {
            Some((start, end)) => {
                self.text.replace_range(start..end, value);
                true
            }
            None => false,
        }
    }

    /// Roblox's graphics quality: 0 is Automatic, 1 to 10 the in-game slider. The engine level it
    /// keeps alongside runs from 1 to 21 (slider 8 is level 17, 10 is 21).
    pub fn set_graphics_quality(&mut self, level: u32) {
        let level = level.min(10);
        self.set("SavedQualityLevel", &level.to_string());
        if level > 0 {
            self.set("GraphicsQualityLevel", &(level * 2 + 1).to_string());
        }
    }
}

/// Returns true once the Shift Lock Switch has been dealt with (switched on, or already on), false
/// when Roblox hasn't written its settings yet and the next launch should try again.
pub fn enable_shift_lock(settings_xml: &Path) -> bool {
    let Ok(mut settings) = GlobalSettings::load(settings_xml) else { return false };
    if settings.get("ControlMode") == Some("0") {
        settings.set("ControlMode", "1");
        let _ = settings.save(settings_xml);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<roblox><Item class="UserGameSettings"><Properties>
<token name="ControlMode">0</token>
<int name="FramerateCap">-1</int>
<int name="GraphicsQualityLevel">17</int>
<float name="MasterVolume">0.5</float>
<bool name="ReducedMotion">false</bool>
<token name="SavedQualityLevel">8</token>
</Properties></Item></roblox>"#;

    #[test]
    fn switches_control_mode_once() {
        let dir = crate::fsutil::test_dir("shift-lock");
        let xml = dir.join("GlobalBasicSettings_13.xml");
        assert!(!enable_shift_lock(&xml));
        fs::write(&xml, SAMPLE).unwrap();
        assert!(enable_shift_lock(&xml));
        let text = fs::read_to_string(&xml).unwrap();
        assert!(text.contains(r#"<token name="ControlMode">1</token>"#));
    }

    #[test]
    fn reads_and_changes_values_in_place() {
        let mut settings = GlobalSettings { text: SAMPLE.into() };
        assert_eq!(settings.get_f64("MasterVolume"), Some(0.5));
        assert_eq!(settings.get_bool("ReducedMotion"), Some(false));
        assert!(settings.set("MasterVolume", "1"));
        assert!(settings.set("ReducedMotion", "true"));
        assert!(!settings.set("NotASetting", "1"));
        assert_eq!(settings.get("MasterVolume"), Some("1"));
        assert!(settings.text.contains(r#"<bool name="ReducedMotion">true</bool>"#));
        assert!(settings.text.contains(r#"<int name="FramerateCap">-1</int>"#));
    }

    #[test]
    fn graphics_quality_keeps_both_values_in_step() {
        let mut settings = GlobalSettings { text: SAMPLE.into() };
        settings.set_graphics_quality(3);
        assert_eq!((settings.get("SavedQualityLevel"), settings.get("GraphicsQualityLevel")), (Some("3"), Some("7")));
        settings.set_graphics_quality(0);
        assert_eq!((settings.get("SavedQualityLevel"), settings.get("GraphicsQualityLevel")), (Some("0"), Some("7")));
    }
}
