//! Starting Roblox under the Android runtime, and the logs it writes.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use gtk::glib;

use crate::paths::{self, APK_NAME};
use crate::settings::Settings;
use crate::fast_flags;
use crate::game_session::{self, GameEvent};

const LOGS_KEPT: usize = 10;

pub fn runtime_ok() -> bool {
    paths::atl_binary().is_file()
}

/// "2026-11-05T21:17:22" in local time.
pub fn timestamp(format: &str) -> String {
    glib::DateTime::now_local().ok().and_then(|t| t.format(format).ok()).map(|s| s.to_string()).unwrap_or_default()
}

/// Append a line to one of the state directory's logs (updates.log, links.log).
pub fn append_log(name: &str, line: &str) {
    let dir = paths::state_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(dir.join(name)) {
        let _ = writeln!(file, "{} {line}", timestamp("%Y-%m-%dT%H:%M:%S"));
    }
}

/// A fresh session log path, deleting the oldest so that LOGS_KEPT remain with the new one.
fn new_log_path() -> io::Result<PathBuf> {
    let dir = paths::logs_dir();
    fs::create_dir_all(&dir)?;
    let mut logs: Vec<PathBuf> = fs::read_dir(&dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("roblox-") && n.to_string_lossy().ends_with(".log")))
        .collect();
    logs.sort();
    let excess = (logs.len() + 1).saturating_sub(LOGS_KEPT);
    for old in logs.iter().take(excess) {
        let _ = fs::remove_file(old);
    }
    Ok(dir.join(format!("roblox-{}.log", timestamp("%Y%m%d-%H%M%S"))))
}

/// What Roblox is told about the machine: on a PC its Android build supports ChromeOS laptops,
/// which is the mode that treats the device as a computer with a keyboard and mouse.
pub fn device_environment(device_type: &str) -> Vec<(&'static str, &'static str)> {
    match device_type {
        "android" => vec![],
        "windows" => vec![("ATL_IS_CHROMEOS", "1"), ("ATL_DEVICE_MANUFACTURER", "Windows"), ("ATL_DEVICE_MODEL", "PC")],
        _ => vec![("ATL_IS_CHROMEOS", "1"), ("ATL_DEVICE_MANUFACTURER", "Linux"), ("ATL_DEVICE_MODEL", "PC")],
    }
}

pub fn environment(settings: &Settings) -> Vec<(String, OsString)> {
    let runtime = paths::runtime();
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin".into());
    let data_dirs = std::env::var_os("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let join = |first: PathBuf, rest: OsString| {
        let mut value = first.into_os_string();
        value.push(":");
        value.push(rest);
        value
    };
    let mut env: Vec<(String, OsString)> = vec![
        ("PATH".into(), join(runtime.join("bin"), path)),
        ("LD_LIBRARY_PATH".into(), runtime.join("lib").into()),
        ("XDG_DATA_DIRS".into(), join(runtime.join("share"), data_dirs)),
        ("ANDROID_APP_DATA_DIR".into(), paths::data_dir().into()),
        ("ATL_CACHE_DIR".into(), paths::cache_dir().join("app-cache").into()),
    ];
    let fixed: &[(&str, &str)] = &[
        ("ATL_SKIP_NATIVES_EXTRACTION", "1"), // staged from the x86_64 split at install time
        ("ATL_UGLY_ENABLE_WEBVIEW", "1"),     // Roblox's sign-in challenges are web pages
        // Roblox renders straight into a Wayland subsurface instead of a texture GTK redraws every
        // frame: measured 60 fps with a 1 ms render job, against 44-50 fps waiting on GTK
        ("ATL_DIRECT_EGL", "1"),
        // Roblox writes the player's settings while it shuts down, after the window has closed
        ("ATL_EXIT_GRACE_MS", "3000"),
        // the Window setting and F11 decide fullscreen, not Roblox's immersive mode requests
        ("ATL_IGNORE_APP_FULLSCREEN", "1"),
        // a PC: Roblox tells its engine there is a mouse and keyboard and no touchscreen
        ("ATL_IS_PC", "1"),
        // hide the desktop cursor inside Roblox so only Roblox's own cursor is visible
        ("ATL_HIDE_CURSOR", "1"),
        // checking every JNI call is a debugging aid; release Android doesn't do it either
        ("ATL_CHECK_JNI", "0"),
    ];
    env.extend(fixed.iter().map(|(k, v)| (k.to_string(), OsString::from(v))));
    // Roblox's frame limiter is `TargetFps ? min(TargetFps, 240) : 60` with a fast flag the server
    // never sets; the runtime writes it and the other flags into the running engine
    env.push(("ATL_ROBLOX_FFLAGS".into(), fast_flags::runtime_list(&settings.engine_flags(), &settings.fast_flags).into()));
    env.extend(device_environment(&settings.device_type).into_iter().map(|(k, v)| (k.to_string(), OsString::from(v))));
    if settings.renderer == "opengl" {
        env.push(("ATL_DISABLE_VULKAN".into(), "1".into()));
    }
    if Path::new("/proc/driver/nvidia").exists() {
        env.push(("WEBKIT_DISABLE_DMABUF_RENDERER".into(), "1".into())); // WebKitGTK draws black on NVIDIA otherwise
        // NVIDIA's GL ES decodes ASTC textures on the CPU while uploading them; Roblox then streams
        // textures it can use directly
        env.push(("ATL_GL_HIDE_FORMATS".into(), "astc".into()));
    }
    env
}

/// A program in PATH, for the optional wrappers Roblox starts under.
pub fn find_program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file()))
}

/// Variables glibc removes from the environment of a setuid program (sysdeps/generic/unsecvars.h)
/// that a Roblox session may need again.
const SETUID_STRIPPED: &[&str] = &["LD_LIBRARY_PATH", "TMPDIR", "TZDIR", "LOCPATH", "GCONV_PATH", "NLSPATH", "LOCALDOMAIN", "RES_OPTIONS", "HOSTALIASES", "RESOLV_HOST_CONF"];

/// The program and arguments that start the runtime: directly, or through Mullvad's split tunnel
/// launcher, which puts the process outside the VPN and execs the next program. That launcher is
/// setuid root, so glibc strips LD_LIBRARY_PATH (the runtime's libraries) and the other variables
/// above on the way; `env` puts back those the session has.
pub fn command_line(atl: &Path, vpn_exclude: Option<&Path>, env_program: &Path, environment: &[(String, OsString)]) -> Vec<OsString> {
    let Some(exclude) = vpn_exclude else { return vec![atl.into()] };
    let mut args = vec![exclude.into(), env_program.into()];
    for name in SETUID_STRIPPED {
        let value = environment.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.clone()).or_else(|| std::env::var_os(name));
        if let Some(value) = value {
            let mut assignment = OsString::from(format!("{name}="));
            assignment.push(value);
            args.push(assignment);
        }
    }
    args.push(atl.into());
    args
}

/// Debug aids a developer's shell might export; a normal session never wants them.
const STRIPPED: &[&str] = &["ATL_FRAME_DUMP_DIR", "ATL_FPS_LOG", "LINKER_DIE_AT_RUNTIME", "LD_PRELOAD", "JDWP_LISTEN"];

pub struct Running {
    pub child: Child,
    pub log_path: PathBuf,
    /// joining, server and leaving events read from the log as it is written
    pub events: Receiver<GameEvent>,
}

pub fn launch(settings: &Settings, uri: Option<&str>) -> io::Result<Running> {
    let env = environment(settings);
    let vpn_exclude = if settings.bypass_vpn { find_program("mullvad-exclude") } else { None };
    let env_program = find_program("env").unwrap_or_else(|| PathBuf::from("/usr/bin/env"));
    let chain = command_line(&paths::atl_binary(), vpn_exclude.as_deref(), &env_program, &env);
    let mut command = Command::new(&chain[0]);
    command.args(&chain[1..]);
    command.arg("-w").arg(settings.width.to_string()).arg("-h").arg(settings.height.to_string());
    if settings.window_mode == "maximized" || settings.window_mode == "fullscreen" {
        command.arg(format!("--{}", settings.window_mode));
    }
    if let Some(uri) = uri {
        command.arg("-u").arg(uri);
    }
    command.arg(APK_NAME);
    for name in STRIPPED {
        command.env_remove(name);
    }
    command.envs(env);
    fs::create_dir_all(paths::data_dir())?;
    fs::create_dir_all(paths::cache_dir().join("app-cache"))?;
    command.current_dir(paths::roblox_dir().join("current"));
    // one pipe for both streams keeps the log in the order the runtime wrote it
    let (reader, writer) = io::pipe()?;
    command.stdin(Stdio::null()).stdout(writer.try_clone()?).stderr(writer);
    // its own session, so a terminal's Ctrl+C or hangup doesn't take Roblox down with the launcher
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let log_path = new_log_path()?;
    let mut log = BufWriter::new(File::create(&log_path)?);
    let child = command.spawn()?;
    // the parent's copies of the write end must go, or the pipe never reports end of file
    drop(command);
    let (sender, events) = mpsc::channel();
    thread::spawn(move || copy_log(reader, &mut log, &sender));
    let _ = fs::write(paths::roblox_pid_file(), child.id().to_string());
    Ok(Running { child, log_path, events })
}

/// Copy the runtime's output to the log as clean UTF-8. The Android log stream contains NUL bytes
/// and stray binary, which makes editors guess a wrong encoding (it shows up as CJK characters).
fn copy_log(mut stream: impl Read, log: &mut impl Write, events: &Sender<GameEvent>) {
    let mut buf = vec![0u8; 64 << 10];
    let mut pending: Vec<u8> = Vec::new();
    let mut line = String::new();
    loop {
        let n = match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        pending.extend(buf[..n].iter().copied().filter(|&b| b != 0));
        // keep an incomplete UTF-8 sequence at the end for the next read
        let keep = incomplete_utf8_suffix(&pending);
        let text = String::from_utf8_lossy(&pending[..pending.len() - keep]).into_owned();
        pending.drain(..pending.len() - keep);
        let _ = log.write_all(text.as_bytes());
        let _ = log.flush();
        for piece in text.split_inclusive('\n') {
            line.push_str(piece);
            if line.ends_with('\n') || line.len() > 64 << 10 {
                if let Some(event) = game_session::parse(&line) {
                    let _ = events.send(event);
                }
                line.clear();
            }
        }
    }
    let _ = log.write_all(String::from_utf8_lossy(&pending).as_bytes());
    let _ = log.flush();
}

/// How many bytes at the end of `data` start a UTF-8 sequence that isn't complete yet.
fn incomplete_utf8_suffix(data: &[u8]) -> usize {
    for back in 1..=3.min(data.len()) {
        let b = data[data.len() - back];
        if b & 0xc0 != 0x80 {
            let needed = match b {
                0xc0..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf7 => 4,
                _ => 1,
            };
            return if needed > back { back } else { 0 };
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_types() {
        assert!(device_environment("android").is_empty());
        assert!(device_environment("linux").contains(&("ATL_DEVICE_MANUFACTURER", "Linux")));
        assert!(device_environment("windows").contains(&("ATL_IS_CHROMEOS", "1")));
    }

    #[test]
    fn environment_follows_settings() {
        let get = |env: &[(String, OsString)], key: &str| env.iter().find(|(k, _)| k == key).map(|(_, v)| v.to_string_lossy().into_owned());
        let defaults = environment(&Settings::default());
        assert_eq!(get(&defaults, "ATL_ROBLOX_FFLAGS").as_deref(), Some("TaskSchedulerTargetFps=display"));
        assert_eq!(get(&defaults, "ATL_DISABLE_VULKAN"), None);
        let mut settings = Settings { renderer: "opengl".into(), frame_rate: "144".into(), ..Settings::default() };
        settings.fast_flags.insert("FFlagDebugSkyGray".into(), "true".into());
        let env = environment(&settings);
        assert_eq!(get(&env, "ATL_ROBLOX_FFLAGS").as_deref(), Some("DebugSkyGray=true,TaskSchedulerTargetFps=144"));
        assert_eq!(get(&env, "ATL_DISABLE_VULKAN").as_deref(), Some("1"));
    }

    #[test]
    fn vpn_exclusion_puts_back_what_setuid_strips() {
        let atl = Path::new("/rt/bin/atl");
        assert_eq!(command_line(atl, None, Path::new("/usr/bin/env"), &[]), vec![OsString::from("/rt/bin/atl")]);
        let env = vec![("LD_LIBRARY_PATH".to_string(), OsString::from("/rt/lib")), ("ATL_IS_PC".to_string(), OsString::from("1"))];
        let line = command_line(atl, Some(Path::new("/usr/bin/mullvad-exclude")), Path::new("/usr/bin/env"), &env);
        assert_eq!(&line[..3], &[OsString::from("/usr/bin/mullvad-exclude"), OsString::from("/usr/bin/env"), OsString::from("LD_LIBRARY_PATH=/rt/lib")]);
        assert_eq!(line.last(), Some(&OsString::from("/rt/bin/atl")));
        assert!(!line.iter().any(|a| a.to_string_lossy().starts_with("ATL_IS_PC=")));
    }

    #[test]
    fn utf8_boundaries() {
        assert_eq!(incomplete_utf8_suffix(b"abc"), 0);
        assert_eq!(incomplete_utf8_suffix("é".as_bytes()), 0);
        assert_eq!(incomplete_utf8_suffix(&"é".as_bytes()[..1]), 1);
        assert_eq!(incomplete_utf8_suffix(&"日".as_bytes()[..2]), 2);
    }

    #[test]
    fn copy_log_strips_nul_and_bad_bytes() {
        let dir = crate::fsutil::test_dir("copy-log");
        let path = dir.join("log");
        let mut log = BufWriter::new(File::create(&path).unwrap());
        let (sender, events) = mpsc::channel();
        copy_log(&b"I/Roblox\x00 ok \xe6\x97\xa5\n\xff end\n[FLog::Output] ! Joining game 'x' place 42 at 10.0.0.1\n"[..], &mut log, &sender);
        drop(log);
        assert_eq!(fs::read_to_string(&path).unwrap(), "I/Roblox ok 日\n\u{fffd} end\n[FLog::Output] ! Joining game 'x' place 42 at 10.0.0.1\n");
        assert_eq!(events.try_recv(), Ok(GameEvent::Joining { place_id: 42 }));
    }
}
