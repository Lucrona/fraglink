//! Fraglink tray app (Tauri 2): tray icon + menu, single instance, optional
//! autostart, the 290x381 classic window, a toast window, and the local tracker
//! thread from `fraglink-core`. No telemetry; without an account the app only
//! downloads public files (updates, the game detection lists in `gamelist.rs`).
//! The optional account sync (`sync.rs`) only runs after the user signs in.

mod avatars;
mod commands;
mod exe_migrate;
#[cfg_attr(not(test), allow(dead_code))]
mod friend_sort;
mod friends;
mod gamelist;
mod health;
mod icons;
mod licences;
mod milestones;
mod sounds;
mod spotify;
mod sync;
mod update_toast;
mod updater;
mod whatsnew;
mod windows;

use fraglink_core::engine::{keys, Engine, DEFAULT_POLL_SECS};
use fraglink_core::env::{Environment, SystemEnv};
use fraglink_core::sim::{SimEnv, DEFAULT_SCRIPT};
use fraglink_core::store::Store;
use fraglink_core::tracker::{local_day_fn, TrackerEvent};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{CheckMenuItem, IconMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent};
use tauri_plugin_autostart::MacosLauncher;

pub use health::LockOk;

pub const EVENTS: &str = "fraglink://events";
pub const TOAST_EVENT: &str = "fraglink://toast";

#[derive(Debug, Clone, Serialize, Default)]
pub struct ToastPayload {
    pub kind: String,
    pub title: String,
    pub line: String,
    pub game_id: String,
    pub game: String,
    /// `data:` URL of the game icon (filled in by `show_toast` if empty).
    pub icon: Option<String>,
    /// Extra line under the text, e.g. the WoW realm (empty when unknown).
    pub detail: String,
    /// The friend's picture (dev.19): `data:` URL of an uploaded avatar, else drawn by
    /// the toast from `avatar_color` (0-5) / `avatar_preset` like the website does.
    pub avatar: Option<String>,
    pub avatar_color: u8,
    pub avatar_preset: Option<u8>,
    /// Personal message on a friend-request toast (empty otherwise).
    #[serde(default)]
    pub message: String,
}

/// Something the main window has to do. It waits in [`AppState`] until the page takes
/// it, so it isn't lost when the window was closed to the tray and is still loading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MainAction {
    Logoff,
    ShowFriend { handle: String },
}

pub const MAIN_ACTION_EVENT: &str = "fraglink://main-action";

/// Show the main window and have it do `action` (the newest one replaces any waiting).
pub fn queue_main_action(app: &AppHandle, action: MainAction) {
    *app.state::<AppState>().pending_main_action.lock_ok() = Some(action);
    windows::show_main(app);
    let _ = app.emit(MAIN_ACTION_EVENT, ());
}

pub struct AppState {
    pub engine: Mutex<Engine>,
    pub data_dir: PathBuf,
    pub sim: bool,
    pub pending_toast: Mutex<Option<ToastPayload>>,
    pub main_pos: Mutex<Option<(i32, i32)>>,
    /// Dark-skin window size (logical px, without the info panel).
    pub main_size: Mutex<Option<(f64, f64)>>,
    pub side_open: Mutex<bool>,
    pub sync: sync::SyncShared,
    pub friends: friends::FriendsShared,
    /// Automatic Away: no keyboard/mouse input for [`AUTO_AWAY_SECS`].
    pub auto_away: std::sync::atomic::AtomicBool,
    /// "Track <exe> as a game?" waiting for an answer (dev.12).
    pub track_prompt: Mutex<Option<fraglink_core::detector::Candidate>>,
    /// See [`queue_main_action`].
    pub pending_main_action: Mutex<Option<MainAction>>,
}

pub const TRACK_PROMPT_EVENT: &str = "fraglink://track-prompt";

/// An unknown program has been full screen for 5 minutes: ask (toast + in-app bar).
fn offer_track(app: &AppHandle, c: fraglink_core::detector::Candidate) {
    log::info!("asking whether {} is a game", c.exe);
    *app.state::<AppState>().track_prompt.lock_ok() = Some(c.clone());
    // beta.6: kept for Options > Games > Detected, not added, until answered there
    if let Err(e) = app
        .state::<AppState>()
        .engine
        .lock_ok()
        .note_prompted(&c, chrono::Utc::now().timestamp())
    {
        log::warn!("could not save the prompt: {e}");
    }
    let _ = app.emit(TRACK_PROMPT_EVENT, Some(&c));
    // the question also waits in the main window, so toasts-off just skips the popup
    if get_setting(app, keys::TOASTS).as_deref() != Some("0") {
        let icon =
            fraglink_core::icons::extract_exe_icon(std::path::Path::new(&c.path)).map(|img| {
                use base64::Engine as _;
                let png = fraglink_core::icons::normalize_rgba(img);
                format!(
                    "data:image/png;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(png)
                )
            });
        windows::show_toast(
            app,
            ToastPayload {
                kind: format!("track:{}", c.exe),
                // the toast shows "Playing <title>?" with Add it! / Not a game (beta.5)
                title: commands::name_from_exe(&c.exe),
                line: "as a game?".into(),
                game_id: String::new(),
                game: c.exe.clone(),
                icon,
                detail: String::new(),
                ..Default::default()
            },
        );
    }
}

/// Like Discord: Away after 10 minutes without input (not a setting). Only replaces
/// "Online"; a status the user picked (Away, Invisible) is left alone.
pub const AUTO_AWAY_SECS: u64 = 10 * 60;

/// Update the automatic Away flag; tells the UI and friends when it flips.
fn update_auto_away(app: &AppHandle, idle_s: u64) {
    use std::sync::atomic::Ordering;
    let away = idle_s >= AUTO_AWAY_SECS;
    let st = app.state::<AppState>();
    if st.auto_away.swap(away, Ordering::SeqCst) != away {
        log::info!("auto-away: {}", if away { "away" } else { "back" });
        let _ = app.emit("fraglink://auto-away", away);
        friends::nudge(app);
        refresh_tray_icon(app);
    }
}

/// Running with the fake process source (`--sim`).
pub fn is_sim(app: &AppHandle) -> bool {
    app.try_state::<AppState>().is_some_and(|s| s.sim)
}

/// "0.2.0-10" -> "0.2.0-dev.10" (how those test releases were named); "0.3.0-beta.1" stays as it is.
pub fn dev_version(v: &str) -> String {
    match v.split_once('-') {
        Some((base, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
            format!("{base}-dev.{n}")
        }
        _ => v.to_string(),
    }
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

struct Flags {
    sim: bool,
    sim_script: String,
    minimized: bool,
    /// `--no-splash`: open the main window straight away (development).
    no_splash: bool,
}

fn flags() -> Flags {
    let args: Vec<String> = std::env::args().collect();
    let sim =
        args.iter().any(|a| a == "--sim") || std::env::var("FRAGLINK_SIM").is_ok_and(|v| v == "1");
    let sim_script = args
        .iter()
        .position(|a| a == "--sim-script")
        .and_then(|i| args.get(i + 1).cloned())
        .or_else(|| std::env::var("FRAGLINK_SIM_SCRIPT").ok())
        .unwrap_or_else(|| DEFAULT_SCRIPT.to_string());
    Flags {
        sim,
        sim_script,
        minimized: args.iter().any(|a| a == "--minimized"),
        no_splash: args.iter().any(|a| a == "--no-splash"),
    }
}

fn fmt_hm(secs: i64) -> String {
    let m = secs / 60;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

/// React to tracker events: notify the UI, show toasts, update the tray tooltip.
pub fn handle_events(app: &AppHandle, evs: Vec<TrackerEvent>) {
    let state = app.state::<AppState>();
    if !evs.is_empty() {
        let _ = app.emit(EVENTS, &evs);
        friends::nudge(app);
    }
    let toasts_on = {
        let e = state.engine.lock_ok();
        e.tracker
            .store
            .get_setting(keys::TOASTS)
            .ok()
            .flatten()
            .as_deref()
            != Some("0")
    };
    for ev in &evs {
        let toast = match ev {
            TrackerEvent::Started {
                game_id,
                name,
                resumed: false,
                first_time,
                ..
            } => Some(ToastPayload {
                kind: "started".into(),
                title: "You".into(),
                line: if *first_time {
                    "started playing (first time on Fraglink)".into()
                } else {
                    "have started playing".into()
                },
                game_id: game_id.clone(),
                game: name.clone(),
                icon: None,
                detail: String::new(),
                ..Default::default()
            }),
            TrackerEvent::Milestone {
                game_id,
                name,
                hours,
            } => Some(ToastPayload {
                kind: "milestone".into(),
                title: "You".into(),
                line: format!("hit {hours} hours in"),
                game_id: game_id.clone(),
                game: name.clone(),
                icon: None,
                detail: String::new(),
                ..Default::default()
            }),
            TrackerEvent::Stopped {
                game_id,
                name,
                active_seconds,
                kept: true,
                ..
            } => Some(ToastPayload {
                kind: "stopped".into(),
                title: "You".into(),
                line: format!("played {} of", fmt_hm(*active_seconds)),
                game_id: game_id.clone(),
                game: name.clone(),
                icon: None,
                detail: String::new(),
                ..Default::default()
            }),
            _ => None,
        };
        if let (true, Some(t)) = (toasts_on, toast) {
            windows::show_toast(app, t);
        }
    }
    if evs
        .iter()
        .any(|e| matches!(e, TrackerEvent::Stopped { kept: true, .. }))
    {
        sync::nudge(app);
    }
    update_tray_tooltip(app);
}

/// The tray tooltip is "Fraglink" plus any waiting friend requests (the playing /
/// paused detail lives in the main window; a simulation build is still labelled).
pub fn update_tray_tooltip(app: &AppHandle) {
    refresh_tray_icon(app);
}

/// A 16 px menu icon from a cached game icon (`data:image/png;base64,...`).
pub fn menu_icon(data_url: &str) -> Option<tauri::image::Image<'static>> {
    use base64::Engine as _;
    let b64 = data_url.strip_prefix("data:image/png;base64,")?;
    let png = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let img = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let img = if img.width() == 16 && img.height() == 16 {
        img
    } else {
        image::imageops::resize(&img, 16, 16, image::imageops::FilterType::Triangle)
    };
    Some(tauri::image::Image::new_owned(img.into_raw(), 16, 16))
}

fn get_setting(app: &AppHandle, k: &str) -> Option<String> {
    let state = app.state::<AppState>();
    let e = state.engine.lock_ok();
    e.tracker.store.get_setting(k).ok().flatten()
}

/// Save a setting from the tray and let the windows follow it.
fn put_setting(app: &AppHandle, k: &str, v: &str) {
    {
        let state = app.state::<AppState>();
        let mut e = state.engine.lock_ok();
        let _ = e.tracker.store.set_setting(k, v);
        let _ = e.apply_settings();
    }
    let _ = app.emit("fraglink://settings", (k, v));
}

/// "Looking to Play" is a preset custom status (shown with the Online status).
pub const LOOKING: &str = "Looking to Play";

/// The classic tray menu: Launch >, Skin >, Status >, Log Off..., Exit.
type Item = Box<dyn tauri::menu::IsMenuItem<tauri::Wry>>;
fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    fn refs(v: &[Item]) -> Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> {
        v.iter().map(|b| b.as_ref()).collect()
    }
    // Launch: installed games A-Z, then Detect Games
    let mut installed = commands::catalog_now(&app.state::<AppState>());
    installed.retain(|g| g.installed && g.can_launch && !g.excluded);
    // only 40 fit: the games played most recently keep their place in a big library
    installed.sort_by_key(|g| std::cmp::Reverse(g.last_played));
    installed.truncate(40);
    let mut games: Vec<(String, String)> = installed.into_iter().map(|g| (g.name, g.id)).collect();
    games.sort_by_key(|g| g.0.to_lowercase());
    let mut launch: Vec<Item> = Vec::new();
    if games.is_empty() {
        launch.push(Box::new(MenuItem::with_id(
            app,
            "none",
            "No games found",
            false,
            None::<&str>,
        )?));
    }
    // Game icons next to the entries (cached icons only: never blocks on the network).
    let ids: Vec<String> = games.iter().take(40).map(|g| g.1.clone()).collect();
    let icons = icons::resolve(app, &ids, false);
    for (name, id) in games.iter().take(40) {
        let icon = icons.get(id).cloned().flatten().and_then(|u| menu_icon(&u));
        launch.push(Box::new(IconMenuItem::with_id(
            app,
            format!("launch:{id}"),
            name,
            true,
            icon,
            None::<&str>,
        )?));
    }
    launch.push(Box::new(PredefinedMenuItem::separator(app)?));
    launch.push(Box::new(MenuItem::with_id(
        app,
        "detect",
        "Detect Games",
        true,
        None::<&str>,
    )?));
    let launch = Submenu::with_id_and_items(app, "launch", "Launch", true, &refs(&launch))?;
    // Status
    let status = get_setting(app, keys::STATUS).unwrap_or_else(|| "online".into());
    let custom = get_setting(app, "custom_status").unwrap_or_default();
    let custom_on = get_setting(app, "custom_on").as_deref() == Some("1") && !custom.is_empty();
    let hist: Vec<String> = get_setting(app, "status_history")
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    let online = status == "online";
    let looking = online && custom_on && custom == LOOKING;
    let mut st: Vec<Item> = vec![
        Box::new(CheckMenuItem::with_id(
            app,
            "st:reset",
            "Online",
            true,
            online && !custom_on,
            None::<&str>,
        )?),
        Box::new(CheckMenuItem::with_id(
            app,
            "st:away",
            "Away",
            true,
            status == "away",
            None::<&str>,
        )?),
        Box::new(CheckMenuItem::with_id(
            app,
            "st:invisible",
            "Invisible",
            true,
            status == "invisible",
            None::<&str>,
        )?),
        Box::new(CheckMenuItem::with_id(
            app,
            "st:looking",
            LOOKING,
            true,
            looking,
            None::<&str>,
        )?),
    ];
    let hist: Vec<&String> = hist.iter().filter(|h| h.as_str() != LOOKING).collect();
    if !hist.is_empty() {
        st.push(Box::new(PredefinedMenuItem::separator(app)?));
    }
    for (i, h) in hist.iter().take(5).enumerate() {
        let on = online && custom_on && **h == custom;
        st.push(Box::new(CheckMenuItem::with_id(
            app,
            format!("st:h:{i}"),
            *h,
            true,
            on,
            None::<&str>,
        )?));
    }
    let status = Submenu::with_id_and_items(app, "status", "Status", true, &refs(&st))?;
    let sep = PredefinedMenuItem::separator(app)?;
    let logoff = MenuItem::with_id(app, "logoff", "Sign Out", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, "exit", "Exit", true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open Fraglink", true, None::<&str>)?;
    let sep0 = PredefinedMenuItem::separator(app)?;
    let signed = sync::signed_in(app);
    let show_spotify = get_setting(app, "show_spotify_status").as_deref() != Some("0");
    let invisible = get_setting(app, keys::STATUS).as_deref() == Some("invisible");
    let spotify_item = CheckMenuItem::with_id(
        app,
        "spotify",
        "Show Spotify status",
        signed,
        show_spotify,
        None::<&str>,
    )?;
    let invis_item =
        CheckMenuItem::with_id(app, "invisible", "Invisible", true, invisible, None::<&str>)?;
    let profile = MenuItem::with_id(app, "profile", "Open Profile", signed, None::<&str>)?;
    let miles = MenuItem::with_id(app, "milestones", "Open Milestones", signed, None::<&str>)?;
    let sep_q = PredefinedMenuItem::separator(app)?;
    // "Check for Updates" (dev.10); once an update is downloaded it becomes
    // "Restart to Update" at the top instead.
    if updater::ready_version(app).is_some() {
        let upd = MenuItem::with_id(app, "update", "Restart to Update", true, None::<&str>)?;
        return Menu::with_items(
            app,
            &[
                &open,
                &upd,
                &sep0,
                &launch,
                &status,
                &spotify_item,
                &invis_item,
                &profile,
                &miles,
                &sep_q,
                &sep,
                &logoff,
                &exit,
            ],
        );
    }
    let chk = MenuItem::with_id(
        app,
        "check_updates",
        "Check for Updates",
        true,
        None::<&str>,
    )?;
    Menu::with_items(
        app,
        &[
            &open,
            &sep0,
            &launch,
            &status,
            &spotify_item,
            &invis_item,
            &profile,
            &miles,
            &sep_q,
            &sep,
            &chk,
            &logoff,
            &exit,
        ],
    )
}

/// Rebuild the tray menu (games, skin or statuses changed).
pub fn refresh_tray(app: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), tray_menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

/// Tray icons: the white Fraglink mark (beta.6 option B, faint dark outline), drawn for each size Windows uses for the
/// notification area (16 px at 100 %, 20 at 125 %, 24 at 150 %, 32 at 200 % scaling).
const TRAY_PNGS: [(u32, &[u8]); 4] = [
    (16, include_bytes!("../icons/tray-16.png")),
    (20, include_bytes!("../icons/tray-20.png")),
    (24, include_bytes!("../icons/tray-24.png")),
    (32, include_bytes!("../icons/tray-32.png")),
];

/// beta.6: black versions of the mark, for a light Windows taskbar.
const TRAY_PNGS_LIGHT: [(u32, &[u8]); 4] = [
    (16, include_bytes!("../icons/tray-16-light.png")),
    (20, include_bytes!("../icons/tray-20-light.png")),
    (24, include_bytes!("../icons/tray-24-light.png")),
    (32, include_bytes!("../icons/tray-32-light.png")),
];

/// Whether the update dot is showing (so a theme change can redraw the same state).
static TRAY_DOT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True when Windows uses a light taskbar (`SystemUsesLightTheme` = 1). Dark (the
/// Windows default) when the value is missing or this isn't Windows.
#[cfg(windows)]
fn taskbar_light() -> bool {
    {
        use windows_sys::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
        };
        let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let key = w(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let val = w("SystemUsesLightTheme");
        let mut data: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                &mut data as *mut u32 as *mut _,
                &mut len,
            )
        };
        rc == 0 && data == 1
    }
}

#[cfg(not(windows))]
fn taskbar_light() -> bool {
    false
}

/// Redraw the tray icon when the taskbar switches between light and dark (checked
/// every few seconds; reading one registry value is cheap).
fn watch_taskbar_theme(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last = taskbar_light();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let now = taskbar_light();
            if now != last {
                last = now;
                set_tray_update_dot(&app, TRAY_DOT.load(std::sync::atomic::Ordering::Relaxed));
            }
        }
    });
}

/// The small-icon size of the primary display (what the tray draws at).
fn tray_size() -> u32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
        let n = unsafe { GetSystemMetrics(SM_CXSMICON) };
        if n > 0 {
            return n as u32;
        }
    }
    32
}

/// The one corner mark on the tray icon (never stacked): a green download arrow
/// while an update is ready (highest priority), else a red dot while friend
/// requests are waiting, else the status dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayMark {
    Requests,
    Update,
    Online,
    Away,
    Invisible,
    Offline,
}

/// Pick the tray mark. Offline (greyed logo) while signed out or not connected;
/// `status` is the effective status ("online", "away", "invisible").
pub fn tray_mark(connected: bool, status: &str, pending: usize, update_ready: bool) -> TrayMark {
    if update_ready {
        TrayMark::Update
    } else if pending > 0 {
        TrayMark::Requests
    } else if !connected {
        TrayMark::Offline
    } else {
        match status {
            "away" => TrayMark::Away,
            "invisible" => TrayMark::Invisible,
            _ => TrayMark::Online,
        }
    }
}

/// The tray tooltip text.
pub fn tray_tip(sim: bool, pending: usize, update_ready: bool) -> String {
    let mut t = String::from(if sim {
        "Fraglink [simulation]"
    } else {
        "Fraglink"
    });
    match pending {
        0 => {}
        1 => t.push_str("\n1 friend request"),
        n => t.push_str(&format!("\n{n} friend requests")),
    }
    if update_ready {
        t.push_str("\nUpdate ready");
    }
    t
}

/// Grey out the logo (offline): desaturate and fade.
fn grey_logo(img: &mut image::RgbaImage) {
    for p in img.pixels_mut() {
        let [r, g, b, a] = p.0;
        let l = (0.3 * r as f32 + 0.59 * g as f32 + 0.11 * b as f32) * 0.72;
        p.0 = [l as u8, l as u8, l as u8, (a as f32 * 0.8) as u8];
    }
}

/// Draw the corner dot. `hole` > 0 leaves a transparent centre of that radius
/// (Invisible's hollow ring). Anti-aliased, with a dark outline so it reads on
/// light and dark taskbars.
fn draw_dot(img: &mut image::RgbaImage, top: [f32; 3], bottom: [f32; 3], hole: f32) {
    let (w, h) = img.dimensions();
    let n = w.min(h) as f32;
    let r = (n * 0.2).max(3.0); // 3.2 px at 16, 6.4 at 32
    let ring = (n / 16.0).max(1.0);
    let (cx, cy) = (w as f32 - r - ring, h as f32 - r - ring);
    let dark = [12.0, 14.0, 16.0];
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let cov = |edge: f32| (edge - d + 0.5).clamp(0.0, 1.0);
            let (outer, inner) = (cov(r + ring), cov(r));
            if outer <= 0.0 {
                continue;
            }
            let fill = if y as f32 + 0.5 < cy - r * 0.2 {
                top
            } else {
                bottom
            };
            let p = img.get_pixel_mut(x, y);
            for ((ch, d), fc) in p.0.iter_mut().take(3).zip(dark).zip(fill) {
                let c = d * (1.0 - inner) + fc * inner;
                *ch = (*ch as f32 * (1.0 - outer) + c * outer).round() as u8;
            }
            p.0[3] = (p.0[3] as f32 + (255.0 - p.0[3] as f32) * outer).round() as u8;
            if hole > 0.0 {
                // dark inner edge, then see-through centre
                let (hi, ho) = (cov(hole), cov(hole + ring));
                for ch in p.0.iter_mut().take(3) {
                    *ch = (*ch as f32 * (1.0 - ho) + dark[0] * ho).round() as u8;
                }
                p.0[3] = (p.0[3] as f32 * (1.0 - hi)).round() as u8;
            }
        }
    }
}

/// The update arrow polygon (pointing down, like a download) in a unit box.
const ARROW: [(f32, f32); 7] = [
    (0.31, 0.0),
    (0.69, 0.0),
    (0.69, 0.44),
    (1.0, 0.44),
    (0.5, 1.0),
    (0.0, 0.44),
    (0.31, 0.44),
];

fn in_poly(poly: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let Some(mut j) = poly.len().checked_sub(1) else {
        return false;
    };
    for i in 0..poly.len() {
        let ((xi, yi), (xj, yj)) = (poly[i], poly[j]);
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn poly_edge_dist(poly: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let mut best = f32::MAX;
    let Some(mut j) = poly.len().checked_sub(1) else {
        return best;
    };
    for i in 0..poly.len() {
        let ((ax, ay), (bx, by)) = (poly[j], poly[i]);
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        best = best.min(((x - ax - t * dx).powi(2) + (y - ay - t * dy).powi(2)).sqrt());
        j = i;
    }
    best
}

/// Draw the green download arrow in the corner (update ready): bright green
/// fill, dark outline so it reads on light and dark taskbars, 4x4 supersampled.
fn draw_arrow(img: &mut image::RgbaImage) {
    let (w, h) = img.dimensions();
    let n = w.min(h) as f32;
    let ring = (n / 16.0).max(1.0);
    let s = (n * 0.56).max(8.0) - 2.0 * ring; // arrow box: 7 px at 16, ~16 at 32
    let (ox, oy) = (w as f32 - ring - s, h as f32 - ring - s);
    let poly: Vec<(f32, f32)> = ARROW
        .iter()
        .map(|(x, y)| (ox + x * s, oy + y * s))
        .collect();
    let (fill, dark) = ([70.0, 222.0, 100.0], [12.0, 14.0, 16.0]);
    let x0 = (ox - ring - 1.0).max(0.0) as u32;
    let y0 = (oy - ring - 1.0).max(0.0) as u32;
    for y in y0..h {
        for x in x0..w {
            let (mut f, mut o) = (0.0f32, 0.0f32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let (px, py) = (
                        x as f32 + (sx as f32 + 0.5) / 4.0,
                        y as f32 + (sy as f32 + 0.5) / 4.0,
                    );
                    if in_poly(&poly, px, py) {
                        f += 1.0 / 16.0;
                    } else if poly_edge_dist(&poly, px, py) < ring {
                        o += 1.0 / 16.0;
                    }
                }
            }
            let cov = f + o;
            if cov <= 0.0 {
                continue;
            }
            let p = img.get_pixel_mut(x, y);
            for ((ch, fc), dc) in p.0.iter_mut().take(3).zip(fill).zip(dark) {
                let c = (fc * f + dc * o) / cov;
                *ch = (*ch as f32 * (1.0 - cov) + c * cov).round() as u8;
            }
            p.0[3] = (p.0[3] as f32 + (255.0 - p.0[3] as f32) * cov).round() as u8;
        }
    }
}

/// The tray image for the current display scale with its corner mark.
fn tray_image(mark: TrayMark) -> Option<tauri::image::Image<'static>> {
    let want = tray_size();
    // exact size, else the next bigger one (Windows scales down more cleanly than up)
    let set = if taskbar_light() {
        &TRAY_PNGS_LIGHT
    } else {
        &TRAY_PNGS
    };
    let (_, bytes) = set.iter().find(|(n, _)| *n >= want).unwrap_or(&set[3]);
    let mut img = image::load_from_memory(bytes).ok()?.to_rgba8();
    paint_mark(&mut img, mark);
    let (w, h) = img.dimensions();
    Some(tauri::image::Image::new_owned(img.into_raw(), w, h))
}

fn paint_mark(img: &mut image::RgbaImage, mark: TrayMark) {
    let r = (img.width().min(img.height()) as f32 * 0.2).max(3.0);
    match mark {
        TrayMark::Requests => draw_dot(img, [240.0, 70.0, 74.0], [216.0, 35.0, 42.0], 0.0),
        TrayMark::Update => draw_arrow(img),
        TrayMark::Online => draw_dot(img, [96.0, 226.0, 124.0], [52.0, 196.0, 88.0], 0.0),
        TrayMark::Away => draw_dot(img, [252.0, 206.0, 70.0], [240.0, 180.0, 30.0], 0.0),
        TrayMark::Invisible => {
            draw_dot(img, [150.0, 150.0, 150.0], [128.0, 128.0, 128.0], r * 0.45)
        }
        TrayMark::Offline => {
            grey_logo(img);
            draw_dot(img, [112.0, 112.0, 112.0], [96.0, 96.0, 96.0], 0.0);
        }
    }
}

/// Recompute the tray icon and tooltip (status, connection, requests or update changed).
pub fn refresh_tray_icon(app: &AppHandle) {
    let st = app.state::<AppState>();
    let connected = friends::connected(app);
    let status = friends::my_presence(app).status;
    let pending = friends::pending_requests(app);
    let update = TRAY_DOT.load(std::sync::atomic::Ordering::Relaxed);
    let mark = tray_mark(connected, &status, pending, update);
    let tip = tray_tip(st.sim, pending, update);
    // presence updates arrive often: only touch the tray when something shows differently
    static LAST: std::sync::Mutex<Option<(TrayMark, String, u32, bool)>> =
        std::sync::Mutex::new(None);
    let key = (mark, tip.clone(), tray_size(), taskbar_light());
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() == Some(&key) {
            return;
        }
        *last = Some(key);
    }
    if let Some(tray) = app.tray_by_id("main") {
        if let Some(img) = tray_image(mark) {
            let _ = tray.set_icon(Some(img));
        }
        let _ = tray.set_tooltip(Some(tip));
    }
}

/// Switch the tray icon's update dot on or off.
pub fn set_tray_update_dot(app: &AppHandle, on: bool) {
    TRAY_DOT.store(on, std::sync::atomic::Ordering::Relaxed);
    refresh_tray_icon(app);
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = tray_menu(app)?;
    // The Fraglink mark at the size the taskbar wants, black on a light taskbar.
    let mut tb = TrayIconBuilder::with_id("main");
    let dot = updater::ready_version(app).is_some();
    TRAY_DOT.store(dot, std::sync::atomic::Ordering::Relaxed);
    if let Some(icon) = tray_image(tray_mark(false, "online", 0, dot)) {
        tb = tb.icon(icon);
    }
    watch_taskbar_theme(app.clone());
    tb.tooltip("Fraglink")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            // Single or double left click always brings the window up (created if
            // it was closed to the tray, restored if minimised, then focused).
            // It used to toggle, so the two clicks of a double-click opened and
            // closed it again, and a minimised window counted as "visible".
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => windows::show_main(tray.app_handle()),
                _ => {}
            }
        })
        .build(app)?;
    update_tray_tooltip(app);
    Ok(())
}

pub fn set_status(app: &AppHandle, status: &str) {
    let state = app.state::<AppState>();
    {
        let e = state.engine.lock_ok();
        let _ = e.tracker.store.set_setting(keys::STATUS, status);
    }
    refresh_tray(app);
    refresh_tray_icon(app);
    let _ = app.emit("fraglink://status", status);
    friends::nudge(app);
}

fn on_menu(app: &AppHandle, id: &str) {
    let app2 = app.clone();
    match id {
        "exit" => quit(app),
        "open" => windows::show_main(app),
        "st:looking" => {
            put_setting(app, "custom_status", LOOKING);
            put_setting(app, "custom_on", "1");
            set_status(app, "online");
            refresh_tray(app);
        }
        // native popup menus from the main window (friend right-click, status)
        s if s.starts_with("pm:") => {
            let _ = app.emit(
                "fraglink://menu-pick",
                s.strip_prefix("pm:").unwrap_or_default(),
            );
        }
        "update" => updater::install_from_tray(app),
        "check_updates" => updater::check_from_tray(app),
        "logoff" => queue_main_action(app, MainAction::Logoff),
        "detect" => {
            tauri::async_runtime::spawn(async move {
                commands::detect_games(app2.clone()).await;
                let _ = app2.emit("fraglink://catalog", ());
            });
        }
        "st:reset" => {
            put_setting(app, "custom_on", "0");
            set_status(app, "online");
        }
        "st:away" => set_status(app, "away"),
        "st:invisible" => set_status(app, "invisible"),
        "invisible" => {
            let now = get_setting(app, keys::STATUS).unwrap_or_else(|| "online".into());
            set_status(
                app,
                if now == "invisible" {
                    "online"
                } else {
                    "invisible"
                },
            );
        }
        "spotify" => commands::toggle_spotify_from_tray(app),
        "profile" => commands::open_own_page(app, ""),
        "milestones" => commands::open_own_page(app, "/milestones"),
        s if s.starts_with("st:h:") => {
            let hist: Vec<String> = get_setting(app, "status_history")
                .and_then(|v| serde_json::from_str(&v).ok())
                .unwrap_or_default();
            let pick = s
                .strip_prefix("st:h:")
                .and_then(|n| n.parse::<usize>().ok());
            if let Some(h) = pick.and_then(|i| hist.get(i)) {
                put_setting(app, "custom_status", h);
                put_setting(app, "custom_on", "1");
                set_status(app, "online");
            }
        }
        s if s.starts_with("launch:") => {
            let id = s.strip_prefix("launch:").unwrap_or_default().to_string();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = commands::launch_game(app2, id).await {
                    log::warn!("tray launch: {e}");
                }
            });
        }
        _ => {}
    }
}

/// Close sessions cleanly before an update replaces the app.
pub fn stop_for_update(app: &AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut e = state.engine.lock_ok();
        let _ = e.tracker.stop();
    }
    windows::persist_main_pos(app);
}

pub fn quit(app: &AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut e = state.engine.lock_ok();
        match e.tracker.stop() {
            Ok(evs) => log::info!("quit: closed {} session(s)", evs.len()),
            Err(err) => log::error!("quit: {err:#}"),
        }
    }
    windows::persist_main_pos(app);
    app.exit(0);
}

fn tracker_poll(app: &AppHandle) {
    let state = app.state::<AppState>();
    // The installed-games scan reads Steam's library files, launcher records and
    // the registry: done without the engine lock so the window never waits on it.
    let sigs = {
        let e = state.engine.lock_ok();
        e.installs_due(now()).then(|| e.detector.sigs.clone())
    };
    if let Some(sigs) = sigs {
        health::beat_tracker("install scan");
        let scan = fraglink_core::engine::InstallScan::load(&sigs);
        state.engine.lock_ok().apply_installs(now(), scan);
    }
    health::beat_tracker("step");
    let (evs, idle, ask, details) = {
        let mut e = state.engine.lock_ok();
        let evs = e.step(now());
        (
            evs,
            e.idle_seconds(),
            e.take_prompt(),
            e.take_details_changed(),
        )
    };
    health::beat_tracker("events");
    update_auto_away(app, idle);
    if details {
        // the WoW realm appeared or changed: refresh my status and tell friends
        let _ = app.emit(EVENTS, Vec::<TrackerEvent>::new());
        friends::nudge(app);
    }
    if let Some(c) = ask {
        offer_track(app, c);
    }
    match evs {
        Ok(evs) => handle_events(app, evs),
        Err(err) => log::error!("tracker step failed: {err:#}"),
    }
}

fn start_tracker(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("fraglink-tracker".into())
        .spawn(move || loop {
            health::beat_tracker("poll");
            // One bad poll (a panic in detection, a broken event) is logged and the
            // next poll runs as normal instead of the tracker dying for good.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tracker_poll(&app)));
            if r.is_err() {
                log::error!("tracker poll panicked (details above); carrying on");
            }
            health::beat_tracker("sleep");
            std::thread::sleep(Duration::from_secs(DEFAULT_POLL_SECS));
        });
    if let Err(e) = spawned {
        // No tracker thread means nothing gets detected; say so loudly rather than
        // taking the whole app (friends, chat, tray) down with it.
        log::error!("could not start the tracker thread: {e}");
    }
}

/// Write the bundled licence files into `folder`. Returns the process exit code.
pub fn export_licences(folder: Option<&std::path::Path>) -> i32 {
    let Some(folder) = folder else {
        eprintln!("usage: fraglink --export-licences <folder>");
        return 2;
    };
    match licences::export(folder) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("could not write the licence files: {e}");
            1
        }
    }
}

pub fn run() {
    let fl = flags();
    let log_level = if cfg!(debug_assertions) {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    };

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            windows::show_main(app)
        }))
        .plugin(
            tauri_plugin_log::Builder::new()
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                        file_name: Some("fraglink".into()),
                    }),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                ])
                .level(log_level)
                .max_file_size(2_000_000)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepOne)
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::UpdateState::default())
        .setup(move |app| {
            let handle = app.handle().clone();
            if let Ok(dir) = app.path().app_log_dir() {
                health::install_panic_hook(dir);
            }
            let base = app.path().app_data_dir()?;
            let data_dir = if fl.sim { base.join("sim") } else { base };
            std::fs::create_dir_all(&data_dir)?;
            let store = Store::open(&data_dir.join("fraglink.db"))?;
            windows::migrate_text_size(&store);
            let env: Box<dyn Environment> = if fl.sim {
                log::warn!(
                    "SIMULATION MODE: fake processes, script = {}",
                    fl.sim_script
                );
                Box::new(SimEnv::realtime(&fl.sim_script)?)
            } else {
                Box::new(SystemEnv::new())
            };
            let mut engine = Engine::new(store, env, local_day_fn())?;
            // testing aid: FRAGLINK_PROMPT_SECS shortens the 5-minute full-screen wait
            if let Some(s) = std::env::var("FRAGLINK_PROMPT_SECS")
                .ok()
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|s| *s > 0)
            {
                engine.prompt_after_secs = s;
            }
            // Closing out a session left open by a crash is best effort: if it fails the
            // app still starts (the server keeps the hours; this is local history only).
            let recovered = engine.tracker.recover().unwrap_or_else(|e| {
                log::error!("could not recover the last session after a crash: {e:#}");
                Vec::new()
            });
            // dev.14: nothing is tracked until the presence socket connects (friends.rs).
            engine.set_live(false)?;
            log::info!(
                "Fraglink {} starting: data={} env={} signatures={} ({}) recovered={}",
                env!("CARGO_PKG_VERSION"),
                data_dir.display(),
                engine.env_label(),
                engine.detector.sigs.len(),
                engine.detector.sigs.version,
                recovered.len()
            );
            let main_pos = engine
                .tracker
                .store
                .get_setting("main_pos")
                .ok()
                .flatten()
                .and_then(|s| {
                    let (x, y) = s.split_once(',')?;
                    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
                });
            // 0.2.0-dev.20: Dark is the only skin; anyone still on Classic Silver moves to it.
            if engine
                .tracker
                .store
                .get_setting(fraglink_core::engine::keys::SKIN)
                .ok()
                .flatten()
                .is_some_and(|s| s != "dark")
            {
                let _ = engine
                    .tracker
                    .store
                    .set_setting(fraglink_core::engine::keys::SKIN, "dark");
            }
            let main_size = engine
                .tracker
                .store
                .get_setting("main_size")
                .ok()
                .flatten()
                .and_then(|s| windows::parse_size(&s));
            app.manage(AppState {
                engine: Mutex::new(engine),
                data_dir,
                sim: fl.sim,
                pending_toast: Mutex::new(None),
                main_pos: Mutex::new(main_pos),
                main_size: Mutex::new(main_size),
                side_open: Mutex::new(false),
                sync: sync::SyncShared::default(),
                friends: friends::FriendsShared::default(),
                auto_away: Default::default(),
                track_prompt: Mutex::new(None),
                pending_main_action: Mutex::new(None),
            });
            crate::exe_migrate::apply();
            build_tray(&handle)?;
            let start_min = windows::flag(&handle, "start_minimized");
            // beta.6: "Start hidden in the tray when Windows starts". Windows autostart passes
            // `--minimized`; only then (and only with the setting on) does the app stay hidden.
            // Opening Fraglink yourself always shows the window.
            let show = !(fl.minimized && start_min);
            if show && !fl.no_splash {
                // Startup window: check for updates first, then open the client.
                windows::show_splash(&handle);
                updater::start_with_splash(handle.clone());
            } else {
                // Started to the tray (autostart / start minimised), like Discord's
                // "Start Minimized": no startup window. An update downloaded last time
                // (and ignored) is applied now; if that fails the window is shown.
                let apply_now = !fl.sim && updater::pending_on_start(&handle);
                if !fl.sim {
                    updater::start(handle.clone(), apply_now, show);
                }
                if show && !apply_now {
                    windows::show_main(&handle);
                }
                // not when a staged update is about to restart us again
                if !apply_now {
                    update_toast::on_start(&handle, show);
                }
            }
            sync::init(&handle);
            gamelist::start(&handle);
            commands::start_first_folder_scan(&handle);
            start_tracker(handle.clone());
            health::start_watchdog(handle);
            Ok(())
        })
        .on_window_event(windows::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::get_glance,
            commands::get_activity,
            commands::get_games,
            commands::get_candidates,
            commands::tag_process,
            commands::untag_process,
            commands::remove_manual_game,
            commands::set_game_excluded,
            commands::get_settings,
            commands::set_setting,
            commands::set_autostart,
            commands::export_data,
            commands::open_data_dir,
            commands::hide_main,
            commands::set_window_scale,
            commands::open_options,
            commands::games_catalog,
            commands::detect_games,
            commands::scan_games,
            commands::launch_game,
            commands::pick_game_exe,
            commands::open_website,
            commands::join_game,
            commands::toast_payload,
            commands::toast_clicked,
            commands::set_status,
            commands::set_side_width,
            commands::popup_menu,
            commands::friends_activity,
            commands::friend_summary,
            commands::friend_profile,
            commands::set_share_activity,
            commands::account_privacy,
            commands::account_notifications,
            commands::connections,
            commands::announcement,
            commands::open_link,
            commands::connect_start,
            commands::connect_unlink,
            commands::sync_login,
            commands::sync_signup,
            commands::friend_search,
            updater::update_available,
            updater::install_update,
            updater::check_for_updates,
            commands::get_auto_away,
            commands::quit_app,
            commands::take_pending_main_action,
            commands::sync_status,
            commands::sync_sign_in,
            commands::sync_login_mfa,
            commands::sync_cancel,
            commands::sync_now,
            commands::sync_sign_out,
            commands::friends_state,
            commands::game_icons,
            commands::avatar_images,
            commands::friends_refresh,
            commands::get_server_stats,
            commands::friend_add,
            commands::friend_respond,
            commands::friend_remove,
            commands::friend_block,
            commands::account_info,
            commands::set_spotify_status,
            commands::save_gaming_region,
            commands::account_change_password,
            commands::account_change_email,
            commands::account_set_nickname,
            commands::friend_mute,
            commands::track_prompt,
            commands::track_prompt_answer,
            commands::get_prompted,
        ])
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            // Nothing to show a window with yet: log it and quit with an error code.
            log::error!("Fraglink could not start: {e}");
            eprintln!("Fraglink could not start: {e}");
            std::process::exit(1);
        }
    };

    app.run(|app, event| {
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            // Last window closed: keep running in the tray.
            api.prevent_exit();
            let _ = app;
        }
    });
}

#[cfg(test)]
mod main_action_tests {
    use super::*;

    #[test]
    fn a_waiting_action_is_replaced_and_taken_once() {
        let slot: Mutex<Option<MainAction>> = Mutex::new(None);
        assert_eq!(slot.lock_ok().take(), None);
        *slot.lock_ok() = Some(MainAction::Logoff);
        let friend = MainAction::ShowFriend {
            handle: "bob".into(),
        };
        *slot.lock_ok() = Some(friend.clone());
        assert_eq!(slot.lock_ok().take(), Some(friend));
        assert_eq!(slot.lock_ok().take(), None);
    }

    /// The shape app.js reads.
    #[test]
    fn actions_serialise_with_a_kind() {
        assert_eq!(
            serde_json::to_value(MainAction::Logoff).unwrap(),
            serde_json::json!({"kind": "logoff"})
        );
        assert_eq!(
            serde_json::to_value(MainAction::ShowFriend {
                handle: "bob".into()
            })
            .unwrap(),
            serde_json::json!({"kind": "show_friend", "handle": "bob"})
        );
    }
}

#[cfg(test)]
mod tray_mark_tests {
    use super::*;

    #[test]
    fn empty_polygon_is_not_a_panic() {
        assert!(!in_poly(&[], 1.0, 1.0));
        assert_eq!(poly_edge_dist(&[], 1.0, 1.0), f32::MAX);
        let sq = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        assert!(in_poly(&sq, 2.0, 2.0));
        assert!((poly_edge_dist(&sq, 2.0, 1.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn single_mark_update_then_requests_win() {
        assert_eq!(tray_mark(true, "online", 2, true), TrayMark::Update);
        assert_eq!(tray_mark(false, "away", 3, true), TrayMark::Update);
        assert_eq!(tray_mark(true, "online", 2, false), TrayMark::Requests);
        assert_eq!(tray_mark(false, "away", 1, false), TrayMark::Requests);
        assert_eq!(tray_mark(true, "online", 0, true), TrayMark::Update);
        assert_eq!(tray_mark(true, "online", 0, false), TrayMark::Online);
        assert_eq!(tray_mark(true, "away", 0, false), TrayMark::Away);
        assert_eq!(tray_mark(true, "invisible", 0, false), TrayMark::Invisible);
        assert_eq!(tray_mark(false, "online", 0, false), TrayMark::Offline);
    }

    #[test]
    fn tooltip_counts_requests() {
        assert_eq!(tray_tip(false, 0, false), "Fraglink");
        assert_eq!(tray_tip(false, 1, false), "Fraglink\n1 friend request");
        assert_eq!(
            tray_tip(true, 3, true),
            "Fraglink [simulation]\n3 friend requests\nUpdate ready"
        );
    }

    #[test]
    fn marks_paint_every_size() {
        for (n, bytes) in TRAY_PNGS.iter().chain(TRAY_PNGS_LIGHT.iter()) {
            for m in [
                TrayMark::Requests,
                TrayMark::Update,
                TrayMark::Online,
                TrayMark::Away,
                TrayMark::Invisible,
                TrayMark::Offline,
            ] {
                let mut img = image::load_from_memory(bytes).unwrap().to_rgba8();
                paint_mark(&mut img, m);
                assert_eq!(img.width(), *n);
                let f = *n as f32;
                let r = (f * 0.2).max(3.0);
                let c = (f - r - (f / 16.0).max(1.0)) as u32;
                let br = img.get_pixel(c, c).0;
                if m == TrayMark::Requests {
                    assert!(br[0] > 150 && br[1] < 90, "red at {n}: {br:?}");
                }
                if m == TrayMark::Update {
                    // arrow shaft centre is green; the corner pixel beside the tip is not
                    let ring = (f / 16.0).max(1.0);
                    let s = (f * 0.56).max(8.0) - 2.0 * ring;
                    let (ox, oy) = (f - ring - s, f - ring - s);
                    let g = img
                        .get_pixel((ox + 0.5 * s) as u32, (oy + 0.3 * s) as u32)
                        .0;
                    assert!(
                        g[1] > 150 && g[0] < 140 && g[3] > 200,
                        "green arrow at {n}: {g:?}"
                    );
                    let tip = img
                        .get_pixel((ox + 0.5 * s) as u32, (oy + 0.85 * s) as u32)
                        .0;
                    assert!(tip[1] > 100, "arrow head at {n}: {tip:?}");
                    let side = img.get_pixel(*n - 1, (oy + 0.1 * s) as u32).0;
                    assert!(side[1] < 150 || side[0] > 150, "not a dot at {n}: {side:?}");
                }
            }
        }
        if let Ok(dir) = std::env::var("TRAY_PREVIEW_DIR") {
            for (n, bytes) in TRAY_PNGS.iter().chain(TRAY_PNGS_LIGHT.iter()) {
                for (i, m) in [
                    TrayMark::Update,
                    TrayMark::Requests,
                    TrayMark::Online,
                    TrayMark::Away,
                    TrayMark::Invisible,
                    TrayMark::Offline,
                ]
                .into_iter()
                .enumerate()
                {
                    let mut img = image::load_from_memory(bytes).unwrap().to_rgba8();
                    paint_mark(&mut img, m);
                    let light = TRAY_PNGS_LIGHT
                        .iter()
                        .any(|(_, b)| std::ptr::eq(*b, *bytes));
                    img.save(format!(
                        "{dir}/{}-{n}-{i}.png",
                        if light { "l" } else { "d" }
                    ))
                    .unwrap();
                }
            }
        }
        // hollow ring: centre is see-through
        let mut img = image::load_from_memory(TRAY_PNGS[3].1).unwrap().to_rgba8();
        paint_mark(&mut img, TrayMark::Invisible);
        let r: f32 = 32.0 * 0.2;
        let c = (32.0 - r - 2.0) as u32;
        assert!(img.get_pixel(c, c).0[3] < 60);
    }
}
