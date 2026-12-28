//! Drunk: run the official Roblox Android app on Linux through Android Translation Layer.
//!
//! Usage: drunk [--play] [--uri URI] [LINK] [--page PAGE] [--install FILE] [--check-updates] [--update]
//! LINK is a roblox-player: or roblox: link, as roblox.com's Play buttons open.

mod apk;
mod cookies;
mod fast_flags;
mod fsutil;
mod game_session;
mod gamemode;
mod http;
mod install;
mod paths;
mod roblox_settings;
mod runtime;
mod settings;
mod ui;
mod updates;
mod weblaunch;
mod window_icon;
mod zipread;

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

const USAGE: &str = "Usage: drunk [--play] [--uri URI] [LINK] [--page PAGE] [--install FILE] [--check-updates] [--update]

  (no options)      open the launcher
  --page PAGE       open the launcher on a page: home, performance, game, flags, network, general
  --play            start Roblox without the launcher window
  --uri URI         start Roblox with an Android deep link, e.g. roblox://experiences/start?placeId=1
  LINK              a roblox-player: or roblox: link, as roblox.com's Play buttons open
  --install FILE    verify and install a Roblox bundle (.apkm/.apks/.xapk) or APK
  --check-updates   look for a newer Roblox that runs on this PC
  --update          the same, and download and install it";

fn roblox_running() -> bool {
    std::fs::read_to_string(paths::roblox_pid_file())
        .ok()
        .and_then(|pid| pid.trim().parse::<i32>().ok())
        .is_some_and(|pid| unsafe { libc::kill(pid, 0) } == 0)
}

fn command_line(args: &[String]) -> Result<Option<ExitCode>, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(Some(ExitCode::SUCCESS));
    }
    if let Some(i) = args.iter().position(|a| a == "--install") {
        let file = args.get(i + 1).ok_or("--install needs a file")?;
        if roblox_running() {
            return Err("Close Roblox first, then install.".into());
        }
        let info = install::install_package(Path::new(file)).map_err(|e| e.to_string())?;
        println!("Installed Roblox {}", info.version);
        return Ok(Some(ExitCode::SUCCESS));
    }
    if args.iter().any(|a| a == "--check-updates" || a == "--update") {
        let (current, check) = ui::check_for_update().map_err(|e| e.to_string())?;
        println!("Installed: {current}. Newest on the mirrors: {}.", check.newest);
        let Some(package) = check.package else {
            if updates::version_key(&check.newest) > updates::version_key(&current) {
                println!("No build of {} runs on this PC yet: {}", check.newest, updates::apkmirror_release_page(&check.newest));
                for reason in &check.reasons {
                    println!("  {reason}");
                }
            }
            return Ok(Some(ExitCode::SUCCESS));
        };
        println!("{} has an installable build: {} ({}, {} bytes).", package.source, package.version, package.kind.extension(), package.size);
        if args.iter().any(|a| a == "--update") {
            if roblox_running() {
                return Err("Close Roblox first, then update.".into());
            }
            let destination = paths::cache_dir().join(format!("roblox-{}.{}", package.version, package.kind.extension()));
            let progress = std::sync::Arc::new(updates::Progress::default());
            let shown = progress.clone();
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let finished = done.clone();
            let reporter = std::thread::spawn(move || {
                while !finished.load(Ordering::Relaxed) {
                    if let Some(f) = shown.fraction() {
                        eprint!("\r{}%", (f * 100.0) as u32);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                eprintln!("\r100%");
            });
            let result = updates::download(&package, &destination, &progress);
            done.store(true, Ordering::Relaxed);
            let _ = reporter.join();
            let path = result.map_err(|e| e.to_string())?;
            let installed = install::install_package(&path);
            let _ = std::fs::remove_file(&path);
            println!("Installed Roblox {}", installed.map_err(|e| e.to_string())?.version);
        }
        return Ok(Some(ExitCode::SUCCESS));
    }
    Ok(None)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match command_line(&args[1..]) {
        Ok(Some(code)) => code,
        Ok(None) => ui::run(args).into(),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
