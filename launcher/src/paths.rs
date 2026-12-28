//! Where Drunk keeps things, following the XDG base directory spec.

use std::env;
use std::path::PathBuf;

pub const APP_ID: &str = "io.github.revxiz.Drunk";
pub const PACKAGE: &str = "com.roblox.client";
/// ATL names the app's data directory after the APK file.
pub const APK_NAME: &str = "com.roblox.client.apk";
pub const SPLIT_NAME: &str = "split_config.x86_64.apk";

fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg(variable: &str, fallback: &str) -> PathBuf {
    match env::var_os(variable) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => home().join(fallback),
    }
}

pub fn share() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("drunk")
}

pub fn runtime() -> PathBuf {
    share().join("runtime")
}

pub fn atl_binary() -> PathBuf {
    runtime().join("bin/android-translation-layer")
}

pub fn roblox_dir() -> PathBuf {
    share().join("roblox")
}

pub fn data_dir() -> PathBuf {
    share().join("data")
}

/// The app's own data directory inside ATL's data dir.
pub fn app_data() -> PathBuf {
    data_dir().join(format!("{APK_NAME}_"))
}

/// PID file for the currently running Roblox session.
pub fn roblox_pid_file() -> PathBuf {
    share().join("roblox.pid")
}

pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("drunk")
}

pub fn logs_dir() -> PathBuf {
    state_dir().join("logs")
}

pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("drunk")
}

pub fn config_file() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("drunk/settings.json")
}

pub fn downloads() -> PathBuf {
    match env::var_os("XDG_DOWNLOAD_DIR") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => home().join("Downloads"),
    }
}
