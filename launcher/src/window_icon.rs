//! The Roblox window's icon. On Wayland a window has no icon of its own: the compositor shows the
//! icon of the desktop entry named after the window's app id, which ATL sets to the package name.
//! Without `com.roblox.client.desktop` KDE draws a generic "W". The entry is hidden from menus and
//! uses the launcher icon from the installed APK.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::paths::{self, PACKAGE};
use crate::zipread::Archive;

/// Largest first: the APK's legacy launcher icons, plain PNGs.
const ICONS: &[&str] = &[
    "res/mipmap-xxxhdpi-v4/ic_launcher.png",
    "res/mipmap-xxhdpi-v4/ic_launcher.png",
    "res/mipmap-xhdpi-v4/ic_launcher.png",
    "res/mipmap-hdpi-v4/ic_launcher.png",
];

fn data_home() -> PathBuf {
    paths::share().parent().map(Path::to_path_buf).unwrap_or_else(paths::share)
}

fn png_size(data: &[u8]) -> Option<u32> {
    if data.len() < 24 || &data[..8] != b"\x89PNG\r\n\x1a\n" || &data[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(data[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(data[20..24].try_into().ok()?);
    (width == height && (16..=1024).contains(&width)).then_some(width)
}

fn desktop_entry() -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Roblox\nComment=Roblox running in Drunk\nIcon={PACKAGE}\nExec=drunk --play\nNoDisplay=true\nStartupWMClass={PACKAGE}\n"
    )
}

/// Writes the icon and the hidden desktop entry under `data_home` unless they are already there.
pub fn install_in(apk: &Path, data_home: &Path) -> io::Result<()> {
    let entry_path = data_home.join("applications").join(format!("{PACKAGE}.desktop"));
    let icons = data_home.join("icons/hicolor");
    let have_icon = fs::read_dir(&icons).is_ok_and(|sizes| sizes.flatten().any(|size| size.path().join(format!("apps/{PACKAGE}.png")).is_file()));
    if have_icon && fs::read_to_string(&entry_path).is_ok_and(|text| text == desktop_entry()) {
        return Ok(());
    }
    let archive = Archive::open(apk).map_err(|e| io::Error::other(e.to_string()))?;
    let (data, size) = ICONS
        .iter()
        .filter_map(|name| archive.dir.find(name))
        .filter_map(|entry| archive.read(entry).ok())
        .find_map(|data| png_size(&data).map(|size| (data, size)))
        .ok_or_else(|| io::Error::other("no launcher icon in the APK"))?;
    let icon_dir = icons.join(format!("{size}x{size}/apps"));
    fs::create_dir_all(&icon_dir)?;
    crate::fsutil::write_atomic(&icon_dir.join(format!("{PACKAGE}.png")), &data, 0o644)?;
    fs::create_dir_all(entry_path.parent().unwrap_or(data_home))?;
    crate::fsutil::write_atomic(&entry_path, desktop_entry().as_bytes(), 0o644)
}

pub fn install(apk: &Path) -> io::Result<()> {
    install_in(apk, &data_home())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zipread::build_zip;

    fn png(size: u32) -> Vec<u8> {
        let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        data.extend_from_slice(&size.to_be_bytes());
        data.extend_from_slice(&size.to_be_bytes());
        data.extend_from_slice(&[8, 6, 0, 0, 0]);
        data
    }

    #[test]
    fn installs_largest_icon_and_hidden_entry_once() {
        let dir = crate::fsutil::test_dir("window-icon");
        let apk = dir.join("base.apk");
        let big = png(192);
        let small = png(72);
        fs::write(&apk, build_zip(&[("res/mipmap-hdpi-v4/ic_launcher.png", &small, false), ("res/mipmap-xxxhdpi-v4/ic_launcher.png", &big, true)])).unwrap();
        let home = dir.join("share");
        install_in(&apk, &home).unwrap();
        assert_eq!(fs::read(home.join("icons/hicolor/192x192/apps/com.roblox.client.png")).unwrap(), big);
        let entry = fs::read_to_string(home.join("applications/com.roblox.client.desktop")).unwrap();
        assert!(entry.contains("Icon=com.roblox.client\n") && entry.contains("NoDisplay=true\n"));
        // already installed: the APK isn't opened again
        fs::remove_file(&apk).unwrap();
        install_in(&apk, &home).unwrap();
    }

    #[test]
    fn rejects_non_square_or_non_png() {
        assert_eq!(png_size(b"not a png at all, really not"), None);
        let mut wide = png(64);
        wide[16..20].copy_from_slice(&128u32.to_be_bytes());
        assert_eq!(png_size(&wide), None);
        assert_eq!(png_size(&png(64)), Some(64));
    }
}
