//! The launcher window: install, play, update, and the links roblox.com opens.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, SystemTime};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::apk::ROBLOX_CERT_SHA256;
use crate::install::{self, Installed};
use crate::paths::{self, APP_ID};
use crate::settings::Settings;
use crate::updates::{self, Package, Progress, UpdateCheck};
use crate::weblaunch::{self, Launch};
use crate::game_session::{self, GameEvent};
use crate::{cookies, gamemode, roblox_settings, runtime};

mod flags;
mod pages;
mod rows;

const CSS: &str = include_str!("style.css");
const UPDATE_INTERVAL_S: u32 = 6 * 3600;
const DOWNLOAD_PAGE: &str = "https://www.apkmirror.com/apk/roblox-corporation/roblox/";
/// Sidebar order: (page name, label).
const PAGES: &[(&str, &str)] = &[
    ("home", "Home"),
    ("performance", "Performance"),
    ("game", "Game settings"),
    ("flags", "Fast flags"),
    ("network", "Network"),
    ("general", "General"),
];

struct Session {
    pid: u32,
    log_path: PathBuf,
}

#[derive(Default)]
struct State {
    settings: Settings,
    session: Option<Session>,
    seen_downloads: Option<SystemTime>,
    monitor: Option<gio::FileMonitor>,
    update_busy: bool,
    installing: bool,
    /// (file, version) downloaded while Roblox runs, installed when it closes
    update_ready: Option<(PathBuf, String)>,
    /// started to play from a link or --play: no launcher window
    headless: bool,
    /// a link waiting for the running Roblox to close and for the website's sign-in
    pending_link: Option<Launch>,
    /// (cookie, error) once the website's ticket is redeemed
    website_session: Option<(Option<String>, Option<String>)>,
    first_install_started: bool,
}

struct Launcher {
    app: gtk::Application,
    window: gtk::ApplicationWindow,
    nav: gtk::ListBox,
    title: gtk::Label,
    text: gtk::Label,
    buttons: gtk::Box,
    /// pages rebuilt from the settings: performance, game, flags, network, general
    pages: Vec<(&'static str, gtk::Box)>,
    status: gtk::Label,
    play: gtk::Button,
    state: RefCell<State>,
}

fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

impl Launcher {
    fn new(app: &gtk::Application) -> Rc<Launcher> {
        let window = gtk::ApplicationWindow::builder().application(app).title("Drunk").default_width(880).default_height(620).build();
        let header = gtk::HeaderBar::new();
        header.set_title_widget(Some(&gtk::Label::new(Some("Drunk"))));
        window.set_titlebar(Some(&header));

        let stack = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        let nav = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).build();
        nav.add_css_class("sidebar");
        nav.update_property(&[gtk::accessible::Property::Label("Pages")]);

        let (home_scroller, home) = rows::page("");
        let title = home.first_child().and_downcast::<gtk::Label>().expect("page heading");
        let text = gtk::Label::builder().xalign(0.0).wrap(true).build();
        text.add_css_class("text");
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        home.append(&text);
        home.append(&buttons);
        stack.add_named(&home_scroller, Some("home"));
        let mut pages = Vec::new();
        for (name, label) in &PAGES[1..] {
            let (scroller, content) = rows::page(label);
            stack.add_named(&scroller, Some(name));
            pages.push((*name, content));
        }
        for (name, label) in PAGES {
            let row_label = gtk::Label::builder().label(*label).xalign(0.0).build();
            let row = gtk::ListBoxRow::builder().child(&row_label).name(*name).build();
            nav.append(&row);
        }
        let nav_stack = stack.clone();
        nav.connect_row_selected(move |_, row| {
            if let Some(row) = row {
                nav_stack.set_visible_child_name(&row.widget_name());
            }
        });
        nav.select_row(nav.row_at_index(0).as_ref());

        let status = gtk::Label::builder().xalign(0.0).wrap(true).hexpand(true).build();
        status.add_css_class("status");
        let play = gtk::Button::with_label("Play");
        play.add_css_class("primary");
        play.set_valign(gtk::Align::Center);
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        footer.add_css_class("footer");
        footer.append(&status);
        footer.append(&play);

        let main = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        main.append(&nav);
        main.append(&stack);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.add_css_class("body");
        body.append(&main);
        body.append(&footer);
        window.set_child(Some(&body));

        let settings = Settings::load(&paths::config_file());
        let launcher = Rc::new(Launcher {
            app: app.clone(),
            window,
            nav,
            title,
            text,
            buttons,
            pages,
            status,
            play,
            state: RefCell::new(State { settings, seen_downloads: Some(SystemTime::now()), ..State::default() }),
        });
        let weak = Rc::downgrade(&launcher);
        launcher.play.connect_clicked(move |_| {
            if let Some(l) = weak.upgrade() {
                l.play(None);
            }
        });
        // closing the window while Roblox runs only hides the launcher, like before
        let weak = Rc::downgrade(&launcher);
        launcher.window.connect_close_request(move |window| {
            if let Some(l) = weak.upgrade() {
                if l.state.borrow().session.is_some() {
                    window.set_visible(false);
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        launcher.refresh();
        let weak = Rc::downgrade(&launcher);
        glib::timeout_add_seconds_local_once(3, move || {
            if let Some(l) = weak.upgrade() {
                l.check_updates_quietly();
            }
        });
        let weak = Rc::downgrade(&launcher);
        glib::timeout_add_seconds_local(UPDATE_INTERVAL_S, move || match weak.upgrade() {
            Some(l) => {
                l.check_updates_quietly();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        launcher
    }

    fn say(&self, message: &str, error: bool) {
        self.status.set_label(message);
        if error {
            self.status.add_css_class("error");
        } else {
            self.status.remove_css_class("error");
        }
    }

    fn button(self: &Rc<Self>, label: &str, primary: bool, action: impl Fn(&Rc<Launcher>) + 'static) -> gtk::Button {
        let button = gtk::Button::with_label(label);
        if primary {
            button.add_css_class("primary");
        }
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(l) = weak.upgrade() {
                action(&l);
            }
        });
        self.buttons.append(&button);
        button
    }

    /// Shows a page by name; unknown names leave the current page.
    fn show_page(&self, name: &str) {
        let mut index = 0;
        while let Some(row) = self.nav.row_at_index(index) {
            if row.widget_name() == name {
                self.nav.select_row(Some(&row));
                return;
            }
            index += 1;
        }
    }

    fn page(&self, name: &str) -> &gtk::Box {
        &self.pages.iter().find(|(n, _)| *n == name).expect("known page").1
    }

    /// Changes and saves the launcher's settings; most apply when Roblox starts next.
    fn update_settings(&self, change: impl FnOnce(&mut Settings)) {
        let result = {
            let mut state = self.state.borrow_mut();
            change(&mut state.settings);
            state.settings.save(&paths::config_file())
        };
        match result {
            Err(e) => self.say(&format!("Couldn't save the setting: {e}"), true),
            Ok(()) if self.state.borrow().session.is_some() => self.say("Saved. It applies the next time Roblox starts.", false),
            Ok(()) => self.say("", false),
        }
    }

    fn build_pages(self: &Rc<Self>) {
        for (_, page) in &self.pages {
            // keep the heading, rebuild the rest
            while let Some(child) = page.first_child().and_then(|heading| heading.next_sibling()) {
                page.remove(&child);
            }
        }
        self.build_performance_page();
        self.build_game_page();
        self.build_flags_page();
        self.build_network_page();
        self.build_general_page();
    }

    fn refresh(self: &Rc<Self>) {
        clear(&self.buttons);
        let running = self.state.borrow().session.is_some();
        self.play.set_sensitive(false);
        self.build_pages();
        if !runtime::runtime_ok() {
            self.title.set_label("Runtime missing");
            self.text.set_label(&format!(
                "The Android runtime isn't installed in {}. Run tools/install-runtime.sh from the Drunk folder, then reopen Drunk.",
                paths::runtime().display()
            ));
            return;
        }
        let Some(info) = install::installed() else {
            self.title.set_label("Installing Roblox");
            self.text.set_label("Drunk downloads the newest Roblox build that runs on this PC and installs it after checking Roblox Corporation's signature.");
            self.button("Choose file", true, |l| l.choose_file());
            self.button("Open APKMirror", false, |l| l.open_download_page());
            self.button("Retry", false, |l| {
                if !l.state.borrow().update_busy {
                    l.run_update_check(true, true);
                }
            });
            self.watch_downloads();
            let first = !self.state.borrow().first_install_started;
            if first {
                self.state.borrow_mut().first_install_started = true;
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(Duration::from_millis(200), move || {
                    if let Some(l) = weak.upgrade() {
                        l.run_update_check(true, true);
                    }
                });
                self.say("Looking for Roblox on the mirrors.", false);
            } else {
                self.say("Waiting for the Roblox download to finish.", false);
            }
            return;
        };
        self.title.set_label(&format!("Roblox {}", info.version));
        self.text.set_label("Signed by Roblox Corporation.");
        self.button("Check for updates", false, |l| l.run_update_check(true, false));
        self.button("Open logs", false, |l| l.open_logs());
        self.play.set_sensitive(!running);
    }

    fn open_uri(&self, uri: &str) {
        if let Err(e) = gio::AppInfo::launch_default_for_uri(uri, None::<&gio::AppLaunchContext>) {
            self.say(&format!("Couldn't open {uri}: {e}"), true);
        }
    }

    fn open_download_page(self: &Rc<Self>) {
        self.open_uri(DOWNLOAD_PAGE);
        self.state.borrow_mut().seen_downloads = SystemTime::now().checked_sub(Duration::from_secs(5));
        self.watch_downloads();
        self.say("Download the bundle that lists x86_64 in your browser. Drunk installs it from Downloads when it finishes.", false);
    }

    fn open_logs(&self) {
        let dir = paths::logs_dir();
        let _ = std::fs::create_dir_all(&dir);
        self.open_uri(&gio::File::for_path(&dir).uri());
    }

    fn choose_file(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("APK bundles and APKs"));
        for pattern in ["*.apkm", "*.apks", "*.xapk", "*.apk"] {
            filter.add_pattern(pattern);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder().title("Choose the Roblox APK bundle").filters(&filters).build();
        dialog.set_initial_folder(Some(&gio::File::for_path(paths::downloads())));
        let weak = Rc::downgrade(self);
        dialog.open(Some(&self.window), None::<&gio::Cancellable>, move |result| {
            if let (Some(l), Ok(file)) = (weak.upgrade(), result) {
                if let Some(path) = file.path() {
                    l.install(path, None);
                }
            }
        });
    }

    fn watch_downloads(self: &Rc<Self>) {
        let downloads = paths::downloads();
        if self.state.borrow().monitor.is_some() || !downloads.is_dir() {
            return;
        }
        let Ok(monitor) = gio::File::for_path(&downloads).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, None::<&gio::Cancellable>) else {
            return;
        };
        let weak = Rc::downgrade(self);
        monitor.connect_changed(move |_, _, _, event| {
            // browsers write a temporary file and rename it when the download completes
            use gio::FileMonitorEvent as E;
            if !matches!(event, E::ChangesDoneHint | E::Renamed | E::MovedIn | E::Created) {
                return;
            }
            let weak = weak.clone();
            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                if let Some(l) = weak.upgrade() {
                    l.check_downloads();
                }
            });
        });
        self.state.borrow_mut().monitor = Some(monitor);
    }

    fn check_downloads(self: &Rc<Self>) {
        let since = self.state.borrow().seen_downloads.unwrap_or(SystemTime::UNIX_EPOCH);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(found) = gio::spawn_blocking(move || install::find_bundle_in_downloads(since)).await else { return };
            let (Some(l), Some(bundle)) = (weak.upgrade(), found) else { return };
            l.state.borrow_mut().seen_downloads = std::fs::metadata(&bundle).and_then(|m| m.modified()).ok();
            l.install(bundle, None);
        });
    }

    /// Verify and install in a worker thread; `done` runs afterwards either way.
    fn install(self: &Rc<Self>, path: PathBuf, done: Option<Box<dyn FnOnce()>>) {
        {
            let state = self.state.borrow();
            if state.session.is_some() || state.installing {
                drop(state);
                self.say("Close Roblox first, then install the update.", true);
                return;
            }
        }
        self.state.borrow_mut().installing = true;
        self.say(&format!("Checking {}.", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()), false);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let source = path.clone();
            let result = gio::spawn_blocking(move || install::install_package(&source)).await;
            let Some(l) = weak.upgrade() else { return };
            l.state.borrow_mut().installing = false;
            match result {
                Ok(Ok(info)) => {
                    l.refresh();
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    l.say(&format!("Installed Roblox {} from {name}.", info.version), false);
                }
                Ok(Err(e)) => {
                    l.say(&e.to_string(), true);
                    if install::installed().is_none() {
                        l.state.borrow_mut().first_install_started = false; // Retry can start again
                    }
                }
                Err(_) => l.say("Installing stopped unexpectedly. Nothing was changed.", true),
            }
            if let Some(done) = done {
                done();
            }
            l.quit_if_finished();
        });
    }

    /// With --play or a link, Drunk quits once Roblox has closed and nothing is being fetched or installed.
    fn quit_if_finished(&self) {
        let state = self.state.borrow();
        if state.headless && state.session.is_none() && !state.update_busy && !state.installing && state.pending_link.is_none() {
            drop(state);
            self.app.quit();
        }
    }

    fn check_updates_quietly(self: &Rc<Self>) {
        if self.state.borrow().settings.updates != "off" {
            self.run_update_check(false, false);
        }
    }

    fn run_update_check(self: &Rc<Self>, announce: bool, first_install: bool) {
        if self.state.borrow().update_busy || (!first_install && install::installed().is_none()) {
            return;
        }
        self.state.borrow_mut().update_busy = true;
        if announce {
            self.say("Checking for a newer Roblox.", false);
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(check_for_update).await;
            let Some(l) = weak.upgrade() else { return };
            l.state.borrow_mut().update_busy = false;
            match result {
                Ok(Ok((current, check))) => l.update_checked(&current, check, announce, first_install),
                Ok(Err(e)) => l.update_check_failed(&e.to_string(), announce, first_install),
                Err(_) => l.update_check_failed("the check stopped unexpectedly", announce, first_install),
            }
        });
    }

    fn update_check_failed(self: &Rc<Self>, reason: &str, announce: bool, first_install: bool) {
        if first_install {
            self.state.borrow_mut().first_install_started = false;
            self.say(&format!("Couldn't fetch Roblox automatically: {reason}. Choose a bundle with Choose file, or try again."), true);
        } else if announce {
            self.say(&format!("Couldn't check for updates: {reason}. Drunk tries again in 6 hours."), true);
        }
        self.quit_if_finished();
    }

    fn update_checked(self: &Rc<Self>, current: &str, check: UpdateCheck, announce: bool, first_install: bool) {
        let newer = updates::version_key(&check.newest) > updates::version_key(current);
        let auto = self.state.borrow().settings.updates == "auto";
        match check.package {
            Some(package) if first_install || announce || auto => self.download_and_install(package),
            Some(package) => self.say(&format!("Roblox {} is available. Choose Check for updates to install it.", package.version), false),
            None if newer => self.say(
                &format!("Roblox {} is out, but no mirror has a build for this PC yet. Drunk installs it as soon as one appears, or download the x86_64 bundle from APKMirror.", check.newest),
                false,
            ),
            None if announce => self.say(&format!("Roblox {current} is the newest version."), false),
            None => {}
        }
        self.quit_if_finished();
    }

    fn download_and_install(self: &Rc<Self>, package: Package) {
        self.state.borrow_mut().update_busy = true;
        self.say(&format!("Downloading Roblox {}.", package.version), false);
        let progress = Arc::new(Progress::default());
        let weak = Rc::downgrade(self);
        let (version, ticker_progress) = (package.version.clone(), progress.clone());
        let ticker = glib::timeout_add_local(Duration::from_millis(250), move || match weak.upgrade() {
            Some(l) if l.state.borrow().update_busy => {
                if let Some(f) = ticker_progress.fraction() {
                    l.say(&format!("Downloading Roblox {version} ({}%).", (f * 100.0) as u32), false);
                }
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let destination = paths::cache_dir().join(format!("roblox-{}.{}", package.version, package.kind.extension()));
            let version = package.version.clone();
            let result = gio::spawn_blocking(move || updates::download(&package, &destination, &progress)).await;
            ticker.remove();
            let Some(l) = weak.upgrade() else { return };
            l.state.borrow_mut().update_busy = false;
            match result {
                Ok(Ok(path)) => l.update_downloaded(path, version),
                Ok(Err(e)) => l.update_check_failed(&e.to_string(), true, false),
                Err(_) => l.update_check_failed("the download stopped unexpectedly", true, false),
            }
        });
    }

    fn update_downloaded(self: &Rc<Self>, path: PathBuf, version: String) {
        if self.state.borrow().session.is_some() {
            self.say(&format!("Roblox {version} is downloaded. Drunk installs it when you close Roblox."), false);
            self.state.borrow_mut().update_ready = Some((path, version));
        } else {
            let file = path.clone();
            self.install(path, Some(Box::new(move || {
                let _ = std::fs::remove_file(&file);
            })));
        }
    }

    // -- links from roblox.com

    fn open_link(self: &Rc<Self>, link: &str) {
        let launch = match weblaunch::parse(link) {
            Ok(launch) => launch,
            Err(e) => {
                self.notify("Drunk couldn't open that link", &e.to_string());
                return;
            }
        };
        runtime::append_log("links.log", &weblaunch::redact(link));
        {
            let mut state = self.state.borrow_mut();
            state.pending_link = Some(launch.clone());
            state.website_session = None;
        }
        if let Some(ticket) = launch.ticket.clone() {
            let weak = Rc::downgrade(self);
            let expected = launch.clone();
            glib::spawn_future_local(async move {
                let result = gio::spawn_blocking(move || weblaunch::redeem(&ticket)).await;
                let Some(l) = weak.upgrade() else { return };
                let session = match result {
                    Ok(Ok(cookie)) => (Some(cookie), None),
                    Ok(Err(e)) => (None, Some(e.to_string())),
                    Err(_) => (None, Some("the sign-in stopped unexpectedly".into())),
                };
                if l.state.borrow().pending_link.as_ref() == Some(&expected) {
                    l.state.borrow_mut().website_session = Some(session);
                    l.continue_link();
                }
            });
        }
        let running = self.state.borrow().session.as_ref().map(|s| s.pid);
        if let Some(pid) = running {
            self.say("Switching to the game you picked on roblox.com.", false);
            // closes like the window's close button: ATL turns SIGTERM into a normal close
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
            return;
        }
        self.continue_link();
    }

    /// Starts the linked game once Roblox is closed and the website's sign-in is redeemed.
    fn continue_link(self: &Rc<Self>) {
        let (launch, session) = {
            let mut state = self.state.borrow_mut();
            let Some(launch) = state.pending_link.clone() else { return };
            if state.session.is_some() || (launch.ticket.is_some() && state.website_session.is_none()) {
                return;
            }
            state.pending_link = None;
            (launch, state.website_session.take())
        };
        let (cookie, mut error) = session.unwrap_or((None, None));
        if let Some(cookie) = cookie {
            let jar = paths::app_data().join("app_webview/cookies");
            let now_ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
            if let Err(e) = cookies::set_roblox_session(&jar, &cookie, now_ms) {
                error = Some(format!("couldn't save the session ({e})"));
            }
        }
        if let Some(error) = error {
            self.notify("Playing with the account already signed in to Drunk", &format!("Signing in as your roblox.com account failed: {error}."));
        }
        self.play(launch.deep_link.as_deref());
        if self.state.borrow().session.is_none() {
            self.quit_if_finished();
        }
    }

    fn notify(&self, title: &str, body: &str) {
        if self.window.is_visible() {
            self.say(&format!("{title}. {body}"), true);
            return;
        }
        let notification = gio::Notification::new(title);
        notification.set_body(Some(body));
        self.app.send_notification(None, &notification);
    }

    // -- running

    fn play(self: &Rc<Self>, uri: Option<&str>) {
        if self.state.borrow().session.is_some() {
            return;
        }
        let settings = self.state.borrow().settings.clone();
        if !settings.shift_lock_enabled_once && roblox_settings::enable_shift_lock(&paths::app_data().join("files/appData/GlobalBasicSettings_13.xml")) {
            let mut state = self.state.borrow_mut();
            state.settings.shift_lock_enabled_once = true;
            let _ = state.settings.save(&paths::config_file());
        }
        if let Err(e) = crate::window_icon::install(&paths::roblox_dir().join("current").join(paths::APK_NAME)) {
            runtime::append_log("launcher.log", &format!("window icon: {e}"));
        }
        let running = match runtime::launch(&settings, uri) {
            Ok(running) => running,
            Err(e) => {
                self.say(&format!("Couldn't start Roblox: {e}"), true);
                return;
            }
        };
        let pid = running.child.id();
        if settings.gamemode && gamemode::available() {
            gamemode::register(pid, paths::atl_binary());
        }
        self.play.set_sensitive(false);
        self.state.borrow_mut().session = Some(Session { pid, log_path: running.log_path });
        self.say("Roblox is running.", false);
        self.watch_game_events(running.events);
        self.build_pages();
        let weak = Rc::downgrade(self);
        // GLib reaps the child; dropping the std handle afterwards never waits on it again
        drop(running.child);
        glib::child_watch_add_local(glib::Pid(pid as i32), move |_, status| {
            if let Some(l) = weak.upgrade() {
                l.on_exit(status);
            }
        });
        self.window.set_visible(false);
    }

    /// Reads the session's game events while it runs: the server's location, when asked for.
    fn watch_game_events(self: &Rc<Self>, events: Receiver<GameEvent>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(l) = weak.upgrade() else { return glib::ControlFlow::Break };
            loop {
                match events.try_recv() {
                    Ok(GameEvent::Server { address }) => l.show_server_location(address),
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => return glib::ControlFlow::Continue,
                    Err(TryRecvError::Disconnected) => return glib::ControlFlow::Break,
                }
            }
        });
    }

    fn show_server_location(self: &Rc<Self>, address: String) {
        if !self.state.borrow().settings.server_location {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || game_session::server_location(&address)).await;
            let Some(l) = weak.upgrade() else { return };
            match result {
                Ok(Ok(place)) => l.notify("Game server", &format!("You're on a server in {place}.")),
                Ok(Err(e)) => runtime::append_log("launcher.log", &format!("server location: {e}")),
                Err(_) => {}
            }
        });
    }

    fn on_exit(self: &Rc<Self>, status: i32) {
        let code = if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { -libc::WTERMSIG(status) };
        let session = self.state.borrow_mut().session.take();
        let _ = std::fs::remove_file(paths::roblox_pid_file());
        if let Some(session) = &session {
            if self.state.borrow().settings.gamemode && gamemode::available() {
                gamemode::unregister(session.pid);
            }
        }
        if self.state.borrow().pending_link.is_some() {
            self.continue_link();
            return;
        }
        let ready = self.state.borrow_mut().update_ready.take();
        if let Some((path, _)) = ready {
            let file = path.clone();
            self.install(path, Some(Box::new(move || {
                let _ = std::fs::remove_file(&file);
            })));
        }
        if self.state.borrow().headless {
            self.quit_if_finished();
            return;
        }
        self.refresh();
        self.window.set_visible(true);
        if code != 0 && code != -libc::SIGTERM {
            let log = session.map(|s| s.log_path.display().to_string()).unwrap_or_default();
            self.say(&format!("Roblox stopped unexpectedly (exit {code}). Log: {log}"), true);
        } else if !self.state.borrow().installing {
            self.say("Roblox closed.", false);
        }
    }
}

/// (installed version, what the mirrors offer), logged to updates.log.
pub fn check_for_update() -> Result<(String, UpdateCheck), updates::UpdateError> {
    let current = install::installed().map(|i: Installed| i.version).unwrap_or_else(|| "0".into());
    let check = updates::find_update(&current, ROBLOX_CERT_SHA256)?;
    let reasons = if check.reasons.is_empty() { String::new() } else { format!(" {:?}", check.reasons) };
    runtime::append_log("updates.log", &format!("{}{reasons}", updates::describe(&current, &check)));
    Ok((current, check))
}

pub fn run(args: Vec<String>) -> glib::ExitCode {
    let app = gtk::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    let launcher: Rc<RefCell<Option<Rc<Launcher>>>> = Rc::new(RefCell::new(None));
    app.connect_command_line(move |app, command_line| {
        let args: Vec<String> = command_line.arguments().iter().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
        let first = launcher.borrow().is_none();
        if first {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(CSS);
            if let Some(display) = gdk::Display::default() {
                gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            }
            *launcher.borrow_mut() = Some(Launcher::new(app));
        }
        let l = launcher.borrow().clone().expect("created above");
        let link = args.iter().find(|a| matches!(a.split(':').next().map(str::to_ascii_lowercase).as_deref(), Some("roblox-player" | "roblox")));
        let uri = args.iter().position(|a| a == "--uri").and_then(|i| args.get(i + 1));
        if (link.is_some() || uri.is_some() || args.iter().any(|a| a == "--play")) && install::installed().is_some() && runtime::runtime_ok() {
            if first {
                l.state.borrow_mut().headless = true;
            }
            match link {
                Some(link) => l.open_link(link),
                None => l.play(uri.map(String::as_str)),
            }
            let busy = {
                let state = l.state.borrow();
                state.session.is_some() || state.pending_link.is_some()
            };
            if busy {
                return glib::ExitCode::SUCCESS;
            }
        }
        l.state.borrow_mut().headless = false;
        if let Some(page) = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)) {
            l.show_page(page);
        }
        l.window.present();
        glib::ExitCode::SUCCESS
    });
    app.run_with_args(&args)
}
