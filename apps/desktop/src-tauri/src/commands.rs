//! Tauri commands called from the webview (`window.__TAURI__.core.invoke`).

use crate::LockOk;
use crate::{now, windows, AppState, MainAction, ToastPayload};
use fraglink_core::catalog;
use fraglink_core::detector::Candidate;
use fraglink_core::engine::keys;
use fraglink_core::stats::Glance;
use fraglink_core::store::{ActivityRow, GameRow};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

#[tauri::command]
pub fn get_glance(state: State<'_, AppState>) -> CmdResult<Glance> {
    state.engine.lock_ok().glance(now()).map_err(err)
}

#[tauri::command]
pub fn get_activity(state: State<'_, AppState>, limit: Option<i64>) -> CmdResult<Vec<ActivityRow>> {
    state
        .engine
        .lock_ok()
        .tracker
        .store
        .recent_activity(limit.unwrap_or(50).clamp(1, 500))
        .map_err(err)
}

#[tauri::command]
pub fn get_games(state: State<'_, AppState>) -> CmdResult<Vec<GameRow>> {
    state
        .engine
        .lock_ok()
        .tracker
        .store
        .list_games()
        .map_err(err)
}

#[tauri::command]
pub fn get_candidates(state: State<'_, AppState>) -> CmdResult<Vec<Candidate>> {
    Ok(state.engine.lock_ok().candidates())
}

#[tauri::command]
pub fn tag_process(
    app: AppHandle,
    state: State<'_, AppState>,
    exe: String,
    name: String,
) -> CmdResult<String> {
    let id = state
        .engine
        .lock_ok()
        .tag_exe(&exe, &name, now())
        .map_err(err)?;
    log::info!("tagged {exe} as {id}");
    // beta.5: "Add game manually" goes to Game approvals like the prompt's Add it!
    send_suggestion(&app, &exe, &name);
    crate::handle_events(&app, vec![]);
    Ok(id)
}

/// beta.6: programs the app asked about that are still unanswered (Options > Games).
#[tauri::command]
pub fn get_prompted(state: State<'_, AppState>) -> Vec<fraglink_core::engine::Prompted> {
    state.engine.lock_ok().prompted()
}

/// The pending "Track <exe> as a game?" question, if any.
#[tauri::command]
pub fn track_prompt(state: State<'_, AppState>) -> Option<Candidate> {
    state.track_prompt.lock_ok().clone()
}

/// Report a program the user chose to track (exe + name, no user id) so it shows up in
/// Admin > Game approvals. Background thread; failures are only logged.
fn send_suggestion(app: &AppHandle, exe: &str, name: &str) {
    let app2 = app.clone();
    let (e2, n2) = (exe.trim().to_string(), name.trim().to_string());
    std::thread::spawn(move || {
        let c = crate::sync::client(&app2)
            .unwrap_or_else(|| fraglink_sync::Client::new(&crate::sync::server(&app2), None));
        if let Err(e) = c.suggest_game(&e2, &n2) {
            log::info!("game suggestion not sent: {e}");
        }
    });
}

/// `OddGame.exe` -> `OddGame`, `my_cool-game.exe` -> `my cool game`.
pub fn name_from_exe(exe: &str) -> String {
    let stem = exe
        .rsplit_once('.')
        .filter(|(_, ext)| ext.eq_ignore_ascii_case("exe"))
        .map(|(s, _)| s)
        .unwrap_or(exe);
    let n = stem.replace(['_', '-'], " ");
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        exe.to_string()
    } else {
        n.chars().take(80).collect()
    }
}

/// Answer the question. Yes: track it from now on (manual tag) and report the exe and
/// name to the server for review. No: never ask about this exe again.
#[tauri::command]
pub fn track_prompt_answer(
    app: AppHandle,
    state: State<'_, AppState>,
    exe: String,
    yes: bool,
    name: Option<String>,
) -> CmdResult<Option<String>> {
    let exe = exe.trim().to_string();
    if exe.is_empty() {
        return Err("no program".into());
    }
    let mut out = None;
    if yes {
        let name = name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| name_from_exe(&exe));
        let id = state
            .engine
            .lock_ok()
            .tag_exe(&exe, &name, now())
            .map_err(err)?;
        log::info!("track prompt: {exe} is a game ({id})");
        send_suggestion(&app, &exe, &name);
        out = Some(id);
    } else {
        state.engine.lock_ok().dismiss_prompt(&exe).map_err(err)?;
        log::info!("track prompt: {exe} is not a game");
    }
    {
        let mut p = state.track_prompt.lock_ok();
        if p.as_ref().is_some_and(|c| c.exe.eq_ignore_ascii_case(&exe)) {
            *p = None;
        }
    }
    let toast_is_prompt = state
        .pending_toast
        .lock_ok()
        .as_ref()
        .is_some_and(|t| t.kind.starts_with("track:"));
    if toast_is_prompt {
        if let Some(w) = app.get_webview_window("toast") {
            let _ = w.close();
        }
    }
    let _ = app.emit(crate::TRACK_PROMPT_EVENT, None::<Candidate>);
    let _ = app.emit("fraglink://catalog", ());
    crate::handle_events(&app, vec![]);
    Ok(out)
}

#[cfg(test)]
mod track_tests {
    #[test]
    fn names_from_exes() {
        use super::name_from_exe;
        assert_eq!(name_from_exe("OddGame.exe"), "OddGame");
        assert_eq!(name_from_exe("my_cool-game.EXE"), "my cool game");
        assert_eq!(name_from_exe("noext"), "noext");
        assert_eq!(name_from_exe(".exe"), ".exe");
    }
}

/// Options > Games > Remove (games the user added only). Hours stay on the server.
#[tauri::command]
pub fn remove_manual_game(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state
        .engine
        .lock_ok()
        .remove_manual_game(&id)
        .map_err(err)?;
    log::info!("removed added game {id}");
    let _ = app.emit("fraglink://catalog", ());
    Ok(())
}

#[tauri::command]
pub fn untag_process(state: State<'_, AppState>, exe: String) -> CmdResult<()> {
    state.engine.lock_ok().untag_exe(&exe).map_err(err)
}

#[tauri::command]
pub fn set_game_excluded(
    app: AppHandle,
    state: State<'_, AppState>,
    game_id: String,
    excluded: bool,
) -> CmdResult<()> {
    let evs = state
        .engine
        .lock_ok()
        .set_game_excluded(&game_id, excluded, now())
        .map_err(err)?;
    crate::handle_events(&app, evs);
    crate::refresh_tray(&app);
    Ok(())
}

#[derive(Serialize)]
pub struct SettingsView {
    pub settings: BTreeMap<String, String>,
    pub autostart: bool,
    pub sim: bool,
    pub data_dir: String,
    pub log_dir: String,
    pub version: String,
    pub signatures: usize,
    pub signatures_version: String,
    pub steam_apps: usize,
    pub epic_apps: usize,
    pub gog_apps: usize,
    /// This version's CHANGELOG.md notes for the "What's new" pop-up.
    pub whats_new: Option<crate::whatsnew::WhatsNew>,
}

#[tauri::command]
pub fn get_settings(app: AppHandle, state: State<'_, AppState>) -> CmdResult<SettingsView> {
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    let e = state.engine.lock_ok();
    Ok(SettingsView {
        settings: {
            let mut s = e.tracker.store.all_settings().map_err(err)?;
            s.retain(|k, _| !crate::sync::keys::HIDDEN.contains(&k.as_str()));
            s.remove(fraglink_core::folderscan::CACHE_KEY);
            s
        },
        autostart,
        sim: state.sim,
        data_dir: state.data_dir.display().to_string(),
        log_dir: app
            .path()
            .app_log_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        version: env!("CARGO_PKG_VERSION").into(),
        signatures: e.detector.sigs.len(),
        signatures_version: e.detector.sigs.version.clone(),
        steam_apps: e.detector.steam.len(),
        epic_apps: e
            .detector
            .libs
            .count(fraglink_core::libraries::Launcher::Epic),
        gog_apps: e
            .detector
            .libs
            .count(fraglink_core::libraries::Launcher::Gog),
        whats_new: crate::whatsnew::current(),
    })
}

const ALLOWED: &[&str] = &[
    keys::TOASTS,
    keys::SKIN,
    keys::ZOOM,
    keys::STATUS,
    crate::friends::keys::FRIEND_TOASTS,
    crate::friends::keys::FRIEND_TOASTS_DND,
    // 0.2.0-dev.4 Options / menus
    "always_on_top",
    "start_minimized",
    "minimize_to_tray",
    "show_offline",
    "show_fof",
    "share_game",
    "theme",
    // stored but not used yet (see CHANGELOG)
    "nickname",
    "language",
    "friend_request_toasts",
    "share_fof",
    "sound_signin",
    "sound_signout",
    "sound_pack",
    // next build: Options > Sounds "Play a sound when someone sends me a friend request" (default on)
    "sound_request",
    "custom_status",
    "custom_groups",
    "hidden_groups",
    "collapsed_groups",
    "games_detected_once",
    "login_history",
    "login_last",
    "save_password",
    "auto_login",
    "last_run_version",
    "status_history",
    "favorite_friends",
    "friend_groups",
    "friend_toasts_logon",
    "connection_alerts",
    // 0.2.0-dev.9
    "side_w",
    "text_size",
    "first_detect_done",
    // 0.3.0-beta.10: Options > Appearance "Show avatars in friends list" (replaced, still accepted)
    "show_avatars",
    // 0.3.0-beta.10.1: Options > Appearance "Icon next to name": game (default) / avatar
    "name_icon",
    // 0.3.0-beta.11.4
    "show_spotify_status",
    "milestone_toasts",
];

/// Automatic Away is on (10 minutes without keyboard/mouse input).
#[tauri::command]
pub fn get_auto_away(state: State<'_, AppState>) -> bool {
    state.auto_away.load(std::sync::atomic::Ordering::SeqCst)
}

/// Per-game settings from Options > Games (`game_path:<id>`, `launch_args:<id>`).
fn per_game_key(key: &str) -> bool {
    [catalog::PATH_KEY, catalog::ARGS_KEY, "detect_mode:"]
        .iter()
        .any(|p| {
            key.strip_prefix(p).is_some_and(|id| {
                !id.is_empty() && id.len() <= 80 && !id.contains(char::is_whitespace)
            })
        })
}

#[tauri::command]
pub fn set_setting(
    app: AppHandle,
    state: State<'_, AppState>,
    key: String,
    value: String,
) -> CmdResult<()> {
    let per_game = per_game_key(&key);
    let max = if key.ends_with("_groups") || key == "favorite_friends" {
        4096 // small JSON lists / maps
    } else if per_game
        || key.starts_with("custom_")
        || key == "status_history"
        || key == "login_history"
    {
        512
    } else {
        64
    };
    if !(ALLOWED.contains(&key.as_str()) || per_game) || value.len() > max {
        return Err(format!("unknown setting {key}"));
    }
    if key == "always_on_top" {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.set_always_on_top(value == "1");
        }
    }
    match key.as_str() {
        k if k == keys::STATUS => {
            crate::set_status(&app, &value);
            return Ok(());
        }
        _ => {}
    }
    {
        let mut e = state.engine.lock_ok();
        e.tracker.store.set_setting(&key, &value).map_err(err)?;
        e.apply_settings().map_err(err)?;
    }
    if key == "text_size" {
        let open = *state.side_open.lock_ok();
        windows::resize_main(&app, open);
    }
    // let the other windows (main <-> Options) follow the change
    let _ = app.emit("fraglink://settings", (&key, &value));
    if matches!(
        key.as_str(),
        "status_history" | "custom_status" | "custom_on" | "show_spotify_status"
    ) || key.starts_with("exclude:")
        || key.starts_with("game_path:")
    {
        crate::refresh_tray(&app);
    }
    if key == "show_spotify_status" {
        crate::friends::nudge(&app);
    }
    Ok(())
}

// Commands that can create windows are async: sync commands run on the main
// thread, and building a WebView2 window there deadlocks on Windows.
#[tauri::command]
pub async fn open_options(app: AppHandle, page: Option<String>) {
    windows::show_options(&app, page);
}

/// Drag the info panel wider: remember the width and grow the window to fit.
#[tauri::command]
pub fn set_side_width(app: AppHandle, state: State<'_, AppState>, width: f64) -> CmdResult<()> {
    if !width.is_finite() {
        return Err("bad width".into());
    }
    let w = width.clamp(windows::SIDE_PANEL_MIN, windows::SIDE_PANEL_MAX);
    state
        .engine
        .lock_ok()
        .tracker
        .store
        .set_setting("side_w", &format!("{w:.0}"))
        .map_err(err)?;
    let open = *state.side_open.lock_ok();
    if open {
        windows::resize_main(&app, true);
    }
    Ok(())
}

/// One entry of a native popup menu built by the page (friend right-click, status).
#[derive(serde::Deserialize)]
pub struct PopItem {
    #[serde(default)]
    id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    disabled: bool,
    checked: Option<bool>,
    #[serde(default)]
    sep: bool,
    #[serde(default)]
    items: Vec<PopItem>,
}

type MenuItemBox = Box<dyn tauri::menu::IsMenuItem<tauri::Wry>>;

fn pop_items(app: &AppHandle, items: &[PopItem], depth: u8) -> tauri::Result<Vec<MenuItemBox>> {
    use tauri::menu::{CheckMenuItem, MenuItem, PredefinedMenuItem, Submenu};
    let mut out: Vec<MenuItemBox> = Vec::new();
    for it in items.iter().take(40) {
        let id = format!("pm:{}", it.id);
        let label: String = it.label.chars().take(80).collect();
        if it.sep {
            out.push(Box::new(PredefinedMenuItem::separator(app)?));
        } else if !it.items.is_empty() && depth < 2 {
            let sub = pop_items(app, &it.items, depth + 1)?;
            let refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> =
                sub.iter().map(|b| b.as_ref()).collect();
            out.push(Box::new(Submenu::with_items(
                app,
                &label,
                !it.disabled,
                &refs,
            )?));
        } else if let Some(c) = it.checked {
            out.push(Box::new(CheckMenuItem::with_id(
                app,
                id,
                &label,
                !it.disabled,
                c,
                None::<&str>,
            )?));
        } else {
            out.push(Box::new(MenuItem::with_id(
                app,
                id,
                &label,
                !it.disabled,
                None::<&str>,
            )?));
        }
    }
    Ok(out)
}

/// Show a real Windows popup menu at (x, y) in the window (logical px), or at the
/// cursor. The pick comes back as a `fraglink://menu-pick` event with the item id.
#[tauri::command]
pub async fn popup_menu(
    app: AppHandle,
    window: tauri::WebviewWindow,
    items: Vec<PopItem>,
    x: Option<f64>,
    y: Option<f64>,
) -> CmdResult<()> {
    let built = pop_items(&app, &items, 0).map_err(err)?;
    let refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> =
        built.iter().map(|b| b.as_ref()).collect();
    let menu = tauri::menu::Menu::with_items(&app, &refs).map_err(err)?;
    match (x, y) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => window
            .popup_menu_at(&menu, tauri::LogicalPosition::new(x, y))
            .map_err(err),
        _ => window.popup_menu(&menu).map_err(err),
    }
}

/// Side panel "Activity Report": friends' recent sessions and what they're playing now.
#[tauri::command]
pub async fn friends_activity(app: AppHandle, tz: Option<String>) -> CmdResult<serde_json::Value> {
    account_call(app, move |c| c.friends_activity(tz.as_deref())).await
}

/// Side panel friend details: current game, hours this week.
#[tauri::command]
pub async fn friend_summary(app: AppHandle, handle: String) -> CmdResult<serde_json::Value> {
    let h = clean_handle(&handle)?;
    account_call(app, move |c| c.friend_summary(&h)).await
}

/// Side panel friend details: total hours and recent games (the friend's profile).
#[tauri::command]
pub async fn friend_profile(app: AppHandle, handle: String) -> CmdResult<serde_json::Value> {
    let h = clean_handle(&handle)?;
    account_call(app, move |c| c.user_profile(&h)).await
}

/// Connections > Tracking: share recent play history and weekly hours with friends.
#[tauri::command]
pub async fn set_share_activity(app: AppHandle, on: bool) -> CmdResult<serde_json::Value> {
    account_call(app, move |c| c.set_share_activity(on)).await
}

/// Options > Privacy: the same switches as the website (only the keys sent change).
#[tauri::command]
pub async fn account_privacy(
    app: AppHandle,
    patch: serde_json::Value,
) -> CmdResult<serde_json::Value> {
    if !patch.is_object() {
        return Err("bad privacy patch".into());
    }
    account_call(app, move |c| c.set_privacy(patch)).await
}

/// Options > General: notification choices shared with the website.
#[tauri::command]
pub async fn account_notifications(
    app: AppHandle,
    patch: serde_json::Value,
) -> CmdResult<serde_json::Value> {
    if !patch.is_object() {
        return Err("bad notification patch".into());
    }
    account_call(app, move |c| c.set_notifications(patch)).await
}

/// The staff announcement (the website's banner) for the banner under the app's header.
#[tauri::command]
pub async fn announcement(app: AppHandle) -> CmdResult<serde_json::Value> {
    account_call(app, |c| c.announcement()).await
}

/// Opens the announcement's link (https only; staff set it on the website) or the support mailto.
#[tauri::command]
pub fn open_link(url: String) -> CmdResult<()> {
    // Web links, plus the one support address (two-step sign-in help).
    let mail = url == "mailto:support@playfraglink.com";
    if !(mail || url.starts_with("https://"))
        || url.len() > 300
        || url.chars().any(|c| c.is_whitespace())
    {
        return Err("not a web link".into());
    }
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(err)
}

const PROVIDERS: [&str; 3] = ["steam", "discord", "bnet"];

/// Options > Connections: linked accounts from the server.
#[tauri::command]
pub async fn connections(app: AppHandle) -> CmdResult<serde_json::Value> {
    account_call(app, |c| c.connections()).await
}

/// Options > Connections > Connect: starts the website's own link flow (Steam sign-in /
/// OAuth) and opens it in the browser. The server ties it to this account.
#[tauri::command]
pub async fn connect_start(app: AppHandle, provider: String) -> CmdResult<()> {
    if !PROVIDERS.contains(&provider.as_str()) {
        return Err("unknown service".into());
    }
    let v = account_call(app, move |c| c.connect_start(&provider)).await?;
    let url = v["url"].as_str().unwrap_or_default().to_string();
    if !url.starts_with("https://") {
        return Err("The server didn't return a sign-in link.".into());
    }
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(err)
}

#[tauri::command]
pub async fn connect_unlink(app: AppHandle, provider: String) -> CmdResult<serde_json::Value> {
    if !PROVIDERS.contains(&provider.as_str()) {
        return Err("unknown service".into());
    }
    account_call(app, move |c| c.connect_unlink(&provider)).await
}

#[tauri::command]
pub fn set_status(app: AppHandle, status: String) -> CmdResult<()> {
    if !["online", "away", "invisible"].contains(&status.as_str()) {
        return Err("bad status".into());
    }
    crate::set_status(&app, &status);
    Ok(())
}

#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> CmdResult<bool> {
    let al = app.autolaunch();
    if enabled { al.enable() } else { al.disable() }.map_err(err)?;
    al.is_enabled().map_err(err)
}

/// Write the export zip (JSON + CSVs) to Documents\Fraglink (fallback: data folder) and reveal it.
pub fn do_export(app: &AppHandle) -> anyhow::Result<PathBuf> {
    let state = app.state::<AppState>();
    let dir = app
        .path()
        .document_dir()
        .map(|d| d.join("Fraglink"))
        .unwrap_or_else(|_| state.data_dir.join("exports"));
    let e = state.engine.lock_ok();
    let paths = fraglink_core::export::write_export(&e.tracker.store, &dir, now())?;
    drop(e);
    let _ = tauri_plugin_opener::reveal_item_in_dir(&paths);
    Ok(paths)
}

#[tauri::command]
pub fn export_data(app: AppHandle) -> CmdResult<Vec<String>> {
    let z = do_export(&app).map_err(err)?;
    Ok(vec![z.display().to_string()])
}

#[tauri::command]
pub fn open_data_dir(state: State<'_, AppState>) -> CmdResult<()> {
    tauri_plugin_opener::open_path(&state.data_dir, None::<&str>).map_err(err)
}

#[tauri::command]
pub fn hide_main(app: AppHandle) {
    windows::hide_main(&app);
}

#[tauri::command]
pub fn set_window_scale(
    app: AppHandle,
    state: State<'_, AppState>,
    zoom: f64,
    side_open: bool,
) -> CmdResult<()> {
    // `zoom` scaled the old fixed-size skin; the window now only follows the info panel
    let _ = (zoom, state);
    windows::resize_main(&app, side_open);
    Ok(())
}

#[tauri::command]
pub fn toast_payload(state: State<'_, AppState>) -> Option<ToastPayload> {
    state.pending_toast.lock_ok().clone()
}

#[tauri::command]
pub async fn toast_clicked(app: AppHandle) {
    let (kind, link) = app
        .state::<AppState>()
        .pending_toast
        .lock_ok()
        .as_ref()
        .map(|t| (t.kind.clone(), t.game_id.clone()))
        .unwrap_or_default();
    if kind.starts_with("update:") {
        // update-ready toast: clicking the body just dismisses it (the tray arrow stays)
        if let Some(w) = app.get_webview_window("toast") {
            let _ = w.close();
        }
        return;
    }
    if kind.starts_with("news:") {
        // staff announcement: open its link (https only), else just close
        if link.starts_with("https://") {
            let _ = tauri_plugin_opener::open_url(link, None::<&str>);
        }
        if let Some(w) = app.get_webview_window("toast") {
            let _ = w.close();
        }
        return;
    }
    match kind
        .strip_prefix("friend:")
        .or_else(|| kind.strip_prefix("request:"))
    {
        Some(h) => crate::queue_main_action(&app, MainAction::ShowFriend { handle: h.into() }),
        None => windows::show_main(&app),
    }
    if let Some(w) = app.get_webview_window("toast") {
        let _ = w.close();
    }
}

/// What the tray or a toast asked the main window to do (taken once).
#[tauri::command]
pub fn take_pending_main_action(state: State<'_, AppState>) -> Option<MainAction> {
    state.pending_main_action.lock_ok().take()
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    crate::quit(&app);
}

// ------------------------------------------------------------ optional sync

#[tauri::command]
pub fn sync_status(app: AppHandle) -> crate::sync::SyncView {
    crate::sync::view(&app)
}

#[tauri::command]
pub fn sync_sign_in(app: AppHandle, server: String) -> CmdResult<()> {
    crate::sync::start_pairing(&app, &server)
}

/// Login screen: username (or email) + password.
#[tauri::command]
pub async fn sync_login(
    app: AppHandle,
    server: String,
    username: String,
    password: String,
) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::sync::password_sign_in(&app, &server, username.trim(), &password, None)
    })
    .await
    .map_err(err)?
}

/// Two-step sign-in: the ticket from a `mfa_required:` login error plus a code.
#[tauri::command]
pub async fn sync_login_mfa(
    app: AppHandle,
    server: String,
    ticket: String,
    code: String,
) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::sync::mfa_sign_in(&app, &server, ticket.trim(), code.trim())
    })
    .await
    .map_err(err)?
}

/// Create Account: username, password, optional email and date of birth; signs this PC in.
#[tauri::command]
pub async fn sync_signup(
    app: AppHandle,
    server: String,
    username: String,
    password: String,
    email: String,
    birth_date: String,
) -> CmdResult<()> {
    let h = clean_handle(&username)?;
    let birth = birth_date.trim().to_string();
    if birth.is_empty() {
        return Err("Please enter your date of birth.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        crate::sync::password_sign_in(
            &app,
            &server,
            &h,
            &password,
            Some((email.trim(), birth.as_str())),
        )
    })
    .await
    .map_err(err)?
}

/// Add Friend search by username / display name / exact email.
#[tauri::command]
pub async fn friend_search(app: AppHandle, query: String) -> CmdResult<serde_json::Value> {
    let q: String = query.trim().chars().take(64).collect();
    let (gen, client) = crate::sync::client_with_gen(&app).ok_or("Log in first.")?;
    tauri::async_runtime::spawn_blocking(move || {
        let r = client.search_users(&q).map_err(|e| e.to_string());
        still_signed_in(&app, gen)?;
        r
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn sync_cancel(app: AppHandle) {
    crate::sync::cancel_pairing(&app);
}

#[tauri::command]
pub fn sync_now(app: AppHandle) {
    crate::sync::nudge(&app);
}

#[tauri::command]
pub fn sync_sign_out(app: AppHandle) {
    crate::sync::sign_out(&app);
}

// ------------------------------------------------------------------ friends (M3)

#[tauri::command]
pub fn friends_state(app: AppHandle) -> serde_json::Value {
    crate::friends::view(&app)
}

/// Ask the presence thread to re-fetch the friends list.
#[tauri::command]
pub fn friends_refresh(app: AppHandle) {
    crate::friends::request_refresh(&app);
}

#[tauri::command]
pub fn get_server_stats(app: AppHandle) -> Option<serde_json::Value> {
    crate::sync::server_stats(&app)
}

fn clean_handle(h: &str) -> CmdResult<String> {
    let h = h.trim().trim_start_matches('@').to_string();
    if h.is_empty()
        || h.len() > 40
        || !h
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err("Enter a Fraglink username (letters, numbers, _ or -).".into());
    }
    Ok(h)
}

/// A reply for an account that has since signed out or been switched is not passed on.
fn still_signed_in(app: &AppHandle, gen: u64) -> CmdResult<()> {
    if crate::sync::is_current_session(app, gen) {
        Ok(())
    } else {
        Err("Sign in first.".into())
    }
}

/// Run a friends API call off the UI thread, then refresh the cached list.
async fn friend_call<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&fraglink_sync::Client) -> Result<T, fraglink_sync::SyncError> + Send + 'static,
) -> CmdResult<T> {
    let (gen, client) =
        crate::sync::client_with_gen(&app).ok_or("Sign in to sync first (Options).")?;
    tauri::async_runtime::spawn_blocking(move || {
        let r = f(&client).map_err(|e| e.to_string());
        if r.is_ok() {
            if let Ok(v) = client.friends() {
                crate::friends::set_list(&app, gen, v);
            }
        }
        still_signed_in(&app, gen)?;
        r
    })
    .await
    .map_err(err)?
}

/// Account calls: the server's own message on a refusal ("Your current password isn't
/// right.") rather than "server error 403: ...".
async fn account_call<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&fraglink_sync::Client) -> Result<T, fraglink_sync::SyncError> + Send + 'static,
) -> CmdResult<T> {
    let (gen, client) = crate::sync::client_with_gen(&app).ok_or("Sign in first.")?;
    tauri::async_runtime::spawn_blocking(move || {
        let r = f(&client).map_err(|e| match e {
            fraglink_sync::SyncError::Server { message, .. } if !message.is_empty() => message,
            e => e.to_string(),
        });
        still_signed_in(&app, gen)?;
        r
    })
    .await
    .map_err(err)?
}

/// Options > Account: `{handle, email, email_verified}` from the server.
#[tauri::command]
pub async fn account_info(app: AppHandle) -> CmdResult<serde_json::Value> {
    account_call(app, |c| {
        let v = c.me_raw()?;
        let u = &v["user"];
        Ok(serde_json::json!({
            "handle": u["handle"], "display_name": u["display_name"],
            "email": u["email"], "email_verified": u["email_verified"],
            "share_activity": u["share_activity"], "avatar": u["avatar"],
            "public_profile": u["public_profile"], "show_friends": u["show_friends"],
            "is_minor": u["is_minor"],
            "show_adult_games": u["show_adult_games"],
            "show_adult_publicly": u["show_adult_publicly"],
            "adult_settings": u["adult_settings"],
            "privacy": u["privacy"], "notify_prefs": u["notify_prefs"],
            "mfa": u["mfa"],
            "spotify_url": u["spotify_url"],
            "show_spotify_status": u["show_spotify_status"],
            "gaming_region": u["gaming_region"],
            "favorite_genres": u["favorite_genres"],
            "usually_on": u["usually_on"],
            "voice_chat": u["voice_chat"],
            "about": u["about"],
            "location": u["location"],
            "gaming_style": u["gaming_style"],
            "rig": u["rig"],
        }))
    })
    .await
}

#[tauri::command]
pub async fn account_change_password(
    app: AppHandle,
    current: String,
    new: String,
) -> CmdResult<serde_json::Value> {
    if new.chars().count() < 10 {
        return Err("Use a new password of at least 10 characters.".into());
    }
    account_call(app, move |c| c.change_password(&current, &new)).await
}

/// Options > Account / click your own name: change your nickname.
#[tauri::command]
pub async fn account_set_nickname(app: AppHandle, name: String) -> CmdResult<serde_json::Value> {
    let name: String = name.chars().take(64).collect();
    account_call(app, move |c| c.set_display_name(name.trim())).await
}

#[tauri::command]
pub async fn account_change_email(
    app: AppHandle,
    current: String,
    email: String,
) -> CmdResult<serde_json::Value> {
    account_call(app, move |c| c.change_email(&current, email.trim())).await
}

#[tauri::command]
pub async fn friend_add(
    app: AppHandle,
    handle: String,
    message: Option<String>,
) -> CmdResult<String> {
    let h = clean_handle(&handle)?;
    let msg = message.and_then(|m| {
        let t: String = m.chars().filter(|c| !c.is_control()).take(200).collect();
        let t = t.trim().to_string();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    });
    friend_call(app, move |c| c.friend_request(&h, msg.as_deref())).await
}

#[tauri::command]
pub async fn friend_respond(app: AppHandle, handle: String, accept: bool) -> CmdResult<()> {
    let h = clean_handle(&handle)?;
    friend_call(app, move |c| c.friend_respond(&h, accept)).await
}

#[tauri::command]
pub async fn friend_remove(app: AppHandle, handle: String) -> CmdResult<()> {
    let h = clean_handle(&handle)?;
    friend_call(app, move |c| c.friend_remove(&h)).await
}

#[tauri::command]
pub async fn friend_block(app: AppHandle, handle: String, block: bool) -> CmdResult<()> {
    let h = clean_handle(&handle)?;
    friend_call(
        app,
        move |c| if block { c.block(&h) } else { c.unblock(&h) },
    )
    .await
}

#[tauri::command]
pub fn friend_mute(app: AppHandle, handle: String, mute: bool) -> CmdResult<()> {
    let h = clean_handle(&handle)?;
    crate::friends::set_muted(&app, &h, mute);
    crate::friends::emit(&app);
    Ok(())
}

/// Game icons as `data:` URLs (null = draw the generic icon). Max 60 ids.
#[tauri::command]
pub async fn game_icons(
    app: AppHandle,
    ids: Vec<String>,
    friends: Option<bool>,
) -> CmdResult<std::collections::HashMap<String, Option<String>>> {
    let ids: Vec<String> = ids
        .into_iter()
        .filter(|i| !i.is_empty() && i.len() <= 120)
        .take(60)
        .collect();
    // Same priority for friends' games and our own (server, Steam, exe); `friends`
    // is kept for older UI builds.
    let _ = friends;
    tauri::async_runtime::spawn_blocking(move || crate::icons::resolve(&app, &ids, true))
        .await
        .map_err(err)
}

/// Profile pictures (uploaded avatars) as data URLs, cached in memory and on disk.
#[tauri::command]
pub async fn avatar_images(
    app: AppHandle,
    urls: Vec<String>,
) -> CmdResult<std::collections::HashMap<String, String>> {
    let urls: Vec<String> = urls
        .into_iter()
        .filter(|u| u.len() <= 200)
        .take(80)
        .collect();
    tauri::async_runtime::spawn_blocking(move || crate::avatars::resolve(&app, &urls))
        .await
        .map_err(err)
}

pub(crate) fn catalog_now(state: &AppState) -> Vec<catalog::Entry> {
    // catalog::build looks for exes on disk: copy its inputs and let go of the
    // engine lock first, so a slow disk never freezes the tracker or the window
    let (det, games, settings) = {
        let e = state.engine.lock_ok();
        (
            e.detector.clone(),
            e.tracker.store.list_games().unwrap_or_default(),
            e.tracker.store.all_settings().unwrap_or_default(),
        )
    };
    let mut out = catalog::build(&det.sigs, &det.steam, &det.libs, &games, &settings);
    catalog::add_steam_apps(&mut out, &det, &games, &settings);
    let e = state.engine.lock_ok();
    let mut out = catalog::merge_dupes(out, &e.detector.overrides);
    // folding entries can change installed / source / path, so decide Launch again
    for g in out.iter_mut() {
        g.can_launch = g.installed && catalog::launch_for(g, &det.libs).is_some();
    }
    // staff renames (override rules) win over the bundled signature names
    for g in out.iter_mut() {
        g.verified = e.detector.overrides.verified_tick(&g.id, g.verified);
        if let Some(n) = e.override_name(&g.id) {
            if g.source != "manual" && n != g.name {
                g.name = n.to_string();
            }
        }
    }
    out
}

/// Options > Games and Tools > Launch: known games, installed first.
#[tauri::command]
pub fn games_catalog(state: State<'_, AppState>) -> Vec<catalog::Entry> {
    catalog_now(&state)
}

/// "Detect Games": re-read the Steam / Epic / GOG install lists.
#[tauri::command]
pub async fn detect_games(app: AppHandle) -> Vec<catalog::Entry> {
    let state = app.state::<AppState>();
    fraglink_core::installs::clear_exe_cache();
    if !state.sim {
        let sigs = state.engine.lock_ok().detector.sigs.clone();
        let scan = fraglink_core::engine::InstallScan::load(&sigs);
        state.engine.lock_ok().apply_installs(now(), scan);
    }
    crate::refresh_tray(&app);
    catalog_now(&state)
}

static SCANNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// "Scan for games": walk the usual game folders (background priority, bounded,
/// never holding the engine lock while reading the disk) and cache what matches.
/// Local only. Returns None when a scan is already running.
pub(crate) fn run_folder_scan(app: &AppHandle) -> Option<usize> {
    use std::sync::atomic::Ordering;
    if SCANNING.swap(true, Ordering::SeqCst) {
        return None;
    }
    let state = app.state::<AppState>();
    let roots = state.engine.lock_ok().folder_scan_roots();
    fraglink_core::folderscan::background_priority();
    let started = std::time::Instant::now();
    let (exes, dirs) = fraglink_core::folderscan::walk_exes(
        &roots,
        &fraglink_core::folderscan::ScanOpts::default(),
    );
    log::info!(
        "folder scan: {} roots, {} folders in {:.1}s",
        roots.len(),
        dirs,
        started.elapsed().as_secs_f32()
    );
    let n = state.engine.lock_ok().apply_folder_scan(&exes, dirs, now());
    SCANNING.store(false, Ordering::SeqCst);
    crate::refresh_tray(app);
    let _ = app.emit("games-changed", ());
    Some(n)
}

/// First start: one background folder scan after the app has settled.
pub(crate) fn start_first_folder_scan(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.sim || state.engine.lock_ok().folder_scan_cache().is_some() {
        return;
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("folder-scan".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(45));
            run_folder_scan(&app);
        })
        .ok();
}

/// Re-read the Steam / Epic / GOG install lists (and the exe cache), done
/// without the engine lock while reading the disk.
fn refresh_installs(app: &AppHandle) {
    let state = app.state::<AppState>();
    fraglink_core::installs::clear_exe_cache();
    let sigs = state.engine.lock_ok().detector.sigs.clone();
    let scan = fraglink_core::engine::InstallScan::load(&sigs);
    state.engine.lock_ok().apply_installs(now(), scan);
}

/// Options > Games "Scan for games": re-read the Steam / Epic / GOG install
/// lists first (so a game installed since the last refresh, or in a new
/// library, shows up without launching it), then walk the game folders.
#[tauri::command]
pub async fn scan_games(app: AppHandle) -> CmdResult<Vec<catalog::Entry>> {
    if app.state::<AppState>().sim {
        return Ok(catalog_now(&app.state::<AppState>()));
    }
    let a = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        refresh_installs(&a);
        run_folder_scan(&a)
    })
    .await
    .map_err(err)?
    .ok_or("A scan is already running.")?;
    Ok(catalog_now(&app.state::<AppState>()))
}

/// Start an installed game (Steam/Epic via their launchers, else its exe).
#[tauri::command]
pub async fn launch_game(app: AppHandle, id: String) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let entries = catalog_now(&state);
    let entry = entries.iter().find(|e| e.id == id).ok_or("unknown game")?;
    let how = {
        let e = state.engine.lock_ok();
        catalog::launch_for(entry, &e.detector.libs)
    };
    match how.ok_or(
        "Fraglink doesn't know how to start this game yet. Set its path in Options > Games.",
    )? {
        catalog::Launch::Url(u) => tauri_plugin_opener::open_url(u, None::<&str>).map_err(err),
        catalog::Launch::Exe { path, args } => {
            let p = std::path::Path::new(&path);
            let mut c = std::process::Command::new(p);
            c.args(&args);
            if let Some(dir) = p.parent() {
                c.current_dir(dir);
            }
            c.spawn()
                .map(|_| ())
                .map_err(|e| format!("could not start {path}: {e}"))
        }
    }
}

/// Options > Games "Browse…": pick the game's .exe (async, so the dialog runs
/// off the main thread).
#[tauri::command]
pub async fn pick_game_exe(app: AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    app.dialog()
        .file()
        .set_title("Choose the game's program")
        .add_filter("Programs", &["exe"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string())
}

/// Placeholder address of the Fraglink website (Fraglink > My Stats).
pub const WEBSITE: &str = "https://playfraglink.com";

/// Open a page of the website in the default browser.
#[tauri::command]
pub async fn open_website(page: String) -> CmdResult<()> {
    let page: String = page
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '#'))
        .take(100)
        .collect();
    tauri_plugin_opener::open_url(
        format!("{WEBSITE}/{}", page.trim_start_matches('/')),
        None::<&str>,
    )
    .map_err(err)
}

/// Right-click > Join Game: `steam://connect/<ip:port>` for a friend's server.
#[tauri::command]
pub async fn join_game(address: String) -> CmdResult<()> {
    let ok = address.len() <= 64
        && address.split_once(':').is_some_and(|(ip, port)| {
            ip.parse::<std::net::Ipv4Addr>().is_ok() && port.parse::<u16>().is_ok()
        });
    if !ok {
        return Err("not a joinable server address".into());
    }
    tauri_plugin_opener::open_url(format!("steam://connect/{address}"), None::<&str>).map_err(err)
}

/// Options / tray: Show Spotify status (same switch as the website).
#[tauri::command]
pub async fn set_spotify_status(app: AppHandle, on: bool) -> CmdResult<serde_json::Value> {
    {
        let st = app.state::<AppState>();
        let e = st.engine.lock_ok();
        let _ = e
            .tracker
            .store
            .set_setting("show_spotify_status", if on { "1" } else { "0" });
    }
    crate::friends::nudge(&app);
    crate::refresh_tray(&app);
    let _ = app.emit(
        "fraglink://settings",
        ("show_spotify_status", if on { "1" } else { "0" }),
    );
    account_call(app, move |c| c.set_spotify_status(on)).await
}

pub fn toggle_spotify_from_tray(app: &AppHandle) {
    let on = {
        let st = app.state::<AppState>();
        let e = st.engine.lock_ok();
        e.tracker
            .store
            .get_setting("show_spotify_status")
            .ok()
            .flatten()
            .as_deref()
            == Some("0")
    };
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = set_spotify_status(app2, on).await;
    });
}

/// Tray: open `https://playfraglink.com/u/<handle>` or `.../milestones`.
pub fn open_own_page(app: &AppHandle, suffix: &str) {
    let Some(handle) = crate::sync::view(app).user.filter(|h| !h.is_empty()) else {
        return;
    };
    let handle: String = handle
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(32)
        .collect();
    if handle.is_empty() {
        return;
    }
    let url = format!("{WEBSITE}/u/{handle}{suffix}");
    let _ = tauri_plugin_opener::open_url(url, None::<&str>);
}

/// Pull Show Spotify status from `/api/v1/me` so the tray and Options match the site.
pub fn sync_account_prefs(app: &AppHandle, gen: u64) {
    let Some(client) = crate::sync::client_for(app, gen) else {
        return;
    };
    let Ok(v) = client.me_raw() else {
        return;
    };
    let show = v["user"]["show_spotify_status"].as_bool().unwrap_or(true);
    let next = if show { "1" } else { "0" };
    let changed = crate::sync::with_current(app, gen, || {
        let st = app.state::<AppState>();
        let e = st.engine.lock_ok();
        let prev = e
            .tracker
            .store
            .get_setting("show_spotify_status")
            .ok()
            .flatten();
        let changed = prev.as_deref() != Some(next);
        if changed {
            let _ = e.tracker.store.set_setting("show_spotify_status", next);
        }
        changed
    });
    if changed == Some(true) {
        crate::friends::nudge(app);
        crate::refresh_tray(app);
        let _ = app.emit("fraglink://settings", ("show_spotify_status", next));
    }
}

/// After a session syncs, toast genuinely new Milestone unlocks.
pub fn check_milestones(app: &AppHandle, gen: u64) {
    if crate::is_sim(app) {
        return;
    }
    let toasts_on = {
        let st = app.state::<AppState>();
        let e = st.engine.lock_ok();
        e.tracker
            .store
            .get_setting("milestone_toasts")
            .ok()
            .flatten()
            .as_deref()
            != Some("0")
    };
    let Some(session) = crate::sync::current_session(app).filter(|s| s.gen == gen) else {
        return;
    };
    let (handle, client) = (session.handle.clone(), session.client());
    if handle.is_empty() {
        return;
    }
    let user_id = client
        .me_raw()
        .ok()
        .and_then(|v| {
            v["user"]["id"]
                .as_str()
                .map(str::to_string)
                .or_else(|| v["user"]["id"].as_u64().map(|n| n.to_string()))
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| handle.clone());
    let Ok(profile) = client.user_profile(&handle) else {
        return;
    };
    let Some(fresh) = crate::sync::with_current(app, gen, || {
        let st = app.state::<AppState>();
        let e = st.engine.lock_ok();
        crate::milestones::sync_and_diff(&e.tracker.store, &user_id, &profile)
    }) else {
        return;
    };
    if !toasts_on {
        return;
    }
    for (_key, title) in fresh {
        if !crate::sync::is_current_session(app, gen) {
            return;
        }
        crate::windows::show_toast(
            app,
            ToastPayload {
                kind: "milestone".into(),
                title: "You".into(),
                line: "unlocked a Milestone".into(),
                game_id: String::new(),
                game: title,
                icon: None,
                detail: String::new(),
                ..Default::default()
            },
        );
    }
}

/// Options > Account: save Gaming Preferences Region (and keep the other profile fields).
#[tauri::command]
pub async fn save_gaming_region(app: AppHandle, region: String) -> CmdResult<serde_json::Value> {
    let region = region.trim().to_string();
    account_call(app, move |c| {
        let me = c.me_raw()?;
        let u = &me["user"];
        c.save_profile(serde_json::json!({
            "about": u["about"],
            "location": u["location"],
            "gaming_style": u["gaming_style"],
            "rig": u["rig"].as_object().cloned().unwrap_or_default(),
            "gaming_region": region,
        }))
    })
    .await
}
