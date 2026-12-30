//! Friends and presence (M3). Only runs while signed in to sync: one background
//! thread keeps a WebSocket to the server, publishes this PC's status and the
//! game being tracked right now, and receives friends' presence. Signed out,
//! nothing here touches the network and the Friends tab shows sample data.
//!
//! Privacy: "Invisible" is sent as invisible and the server shows it to friends
//! as offline. Excluded games are never tracked, so they never appear here.

use crate::LockOk;
use crate::{now, sync, AppState, ToastPayload};
use fraglink_core::engine::keys as core_keys;
use fraglink_sync::presence::{
    Event, FriendPresence, GameRef, ListeningTo, MyPresence, PresenceSocket,
};
use fraglink_sync::{Client, SyncError};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub const FRIENDS_EVENT: &str = "fraglink://friends";
/// Keep-alive. The server drops a socket after 150 s of silence, but NAT routers and
/// proxies on the way can cut idle TCP connections after 60 s (seen in testing), so
/// ping well inside that. Discord heartbeats about every 41 s.
const PING_EVERY: Duration = Duration::from_secs(30);
/// At most one "started playing" toast per friend in this window.
const TOAST_GAP_SECS: i64 = 30 * 60;

pub mod keys {
    /// "0" turns friend toasts off (the global `toasts` switch also applies).
    pub const FRIEND_TOASTS: &str = "friend_toasts";
    /// "1" (default) = no friend toasts while I'm in a game.
    pub const FRIEND_TOASTS_DND: &str = "friend_toasts_dnd";
    /// Comma-separated lower-case handles whose toasts are muted.
    pub const MUTED: &str = "muted_friends";
}

#[derive(Default)]
pub struct FriendsShared {
    /// Session of the running presence thread (0 = none).
    active_presence_gen: AtomicU64,
    connected: AtomicBool,
    /// The last connect attempt failed (HTTPS/DNS/network): the UI shows "can't connect"
    /// while the thread keeps retrying over HTTPS (there is no plain-HTTP fallback).
    cant_connect: AtomicBool,
    /// Latest `FriendsList` JSON from the server (hello or REST refresh).
    pub(crate) list: Mutex<Option<Value>>,
    last_toast: Mutex<HashMap<String, i64>>,
    /// Set by the UI to re-fetch the friends list.
    refresh: AtomicBool,
    /// Set when status changes so the thread republishes right away.
    dirty: AtomicBool,
    /// Last Spotify track read from SMTC (before game / Invisible / toggle rules).
    detected_listen: Mutex<Option<ListeningTo>>,
}

pub(crate) fn setting(app: &AppHandle, k: &str) -> Option<String> {
    let st = app.state::<AppState>();
    let e = st.engine.lock_ok();
    e.tracker.store.get_setting(k).ok().flatten()
}

pub fn emit(app: &AppHandle) {
    crate::refresh_tray_icon(app);
    let _ = app.emit(FRIENDS_EVENT, ());
}

/// What I publish right now: status setting + the game being tracked (if any).
pub fn my_presence(app: &AppHandle) -> MyPresence {
    let st = app.state::<AppState>();
    let e = st.engine.lock_ok();
    let mut status = e
        .tracker
        .store
        .get_setting(core_keys::STATUS)
        .ok()
        .flatten()
        .filter(|s| ["online", "away", "invisible"].contains(&s.as_str()))
        .unwrap_or_else(|| "online".into());
    // automatic Away (10 min without input) only replaces Online
    if status == "online" && st.auto_away.load(std::sync::atomic::Ordering::SeqCst) {
        status = "away".into();
    }
    // Options > Privacy: "Show my game to my friends"
    let share = e
        .tracker
        .store
        .get_setting("share_game")
        .ok()
        .flatten()
        .as_deref()
        != Some("0");
    // Only the game id is sent; the server names it from its own list. The game is
    // sent even when it isn't shared (hidden), because the server records the hours.
    let tags = if e
        .now_playing()
        .is_some_and(|n| n.game_id.starts_with("manual:"))
    {
        e.tracker.store.manual_tags().unwrap_or_default()
    } else {
        Default::default()
    };
    let game = e.now_playing().map(|n| GameRef {
        name: own_name(&n.game_id, &tags),
        id: public_game_id(&n.game_id, &tags),
        started_at: Some(n.started_at),
        detail: n.detail.filter(|_| share),
        hidden: !share,
    });
    // Read through this same guard. setting() locks the engine again, and
    // std::sync::Mutex is not re-entrant — that hung the tray on every
    // 0.3.0-beta.11 start (icon showed, clicks did nothing).
    let custom_on = e.tracker.store.get_setting("custom_on").ok().flatten();
    let custom_text = e.tracker.store.get_setting("custom_status").ok().flatten();
    let custom_status = published_custom_status(custom_on.as_deref(), custom_text.as_deref());
    let show_spotify = e
        .tracker
        .store
        .get_setting("show_spotify_status")
        .ok()
        .flatten()
        .as_deref()
        != Some("0");
    let in_game = game.is_some();
    drop(e);
    let detected = st.friends.detected_listen.lock_ok().clone();
    let listening_to =
        crate::spotify::published_listening(detected, in_game, &status, show_spotify);
    MyPresence {
        status,
        game,
        custom_status,
        listening_to,
    }
}

/// Poll SMTC and remember the current Spotify track. Called from the presence thread.
pub fn refresh_spotify(app: &AppHandle) {
    let next = crate::spotify::current_spotify();
    let st = app.state::<AppState>();
    let mut cur = st.friends.detected_listen.lock_ok();
    if *cur != next {
        *cur = next;
        drop(cur);
        nudge(app);
        emit(app);
    }
}

/// Custom status sent to friends: only when the toggle is on and the text is not blank.
pub fn published_custom_status(
    custom_on: Option<&str>,
    custom_status: Option<&str>,
) -> Option<String> {
    if custom_on != Some("1") {
        return None;
    }
    custom_status
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// beta.5: the user's own name for a program they added, so their own profile shows
/// it (not "A game") until an admin approves it. Friends never see it.
pub fn own_name(
    id: &str,
    tags: &std::collections::HashMap<String, (String, String)>,
) -> Option<String> {
    if !id.starts_with("manual:") {
        return None;
    }
    tags.values()
        .find(|(gid, _)| gid == id)
        .map(|(_, n)| n.clone())
}

/// The id sent for a game: a program the user tagged ("This is a game") goes as
/// `exe:<program>.exe` so an admin can approve it into the list; its local name
/// never leaves the PC. Everything else is the list id as detected.
pub fn public_game_id(
    id: &str,
    tags: &std::collections::HashMap<String, (String, String)>,
) -> String {
    if id.starts_with("manual:") {
        let mut exes: Vec<&String> = tags
            .iter()
            .filter(|(_, (gid, _))| gid == id)
            .map(|(exe, _)| exe)
            .collect();
        exes.sort();
        if let Some(exe) = exes.first() {
            return format!("exe:{}", exe.to_lowercase());
        }
    }
    id.to_string()
}

/// Toast decision, kept pure for tests.
pub struct ToastPrefs {
    pub toasts: bool,
    pub friend_toasts: bool,
    pub dnd: bool,
    pub muted: Vec<String>,
}

pub fn should_toast(
    p: &FriendPresence,
    prefs: &ToastPrefs,
    i_am_playing: bool,
    last: Option<i64>,
    now: i64,
) -> bool {
    p.started
        && p.game_name.is_some()
        && prefs.toasts
        && prefs.friend_toasts
        && !(prefs.dnd && i_am_playing)
        && !prefs.muted.contains(&p.handle.to_lowercase())
        && last.is_none_or(|t| now - t >= TOAST_GAP_SECS)
}

/// "<name> logged on": they were offline in our list and are now online/away.
pub fn signed_on(old: Option<&str>, new: &str) -> bool {
    old == Some("offline") && matches!(new, "online" | "away")
}

pub fn signed_off(old: Option<&str>, new: &str) -> bool {
    matches!(old, Some("online") | Some("away")) && new == "offline"
}

pub fn should_toast_logon(
    handle: &str,
    prefs: &ToastPrefs,
    i_am_playing: bool,
    last: Option<i64>,
    now: i64,
) -> bool {
    prefs.toasts
        && prefs.friend_toasts
        && !(prefs.dnd && i_am_playing)
        && !prefs.muted.contains(&handle.to_lowercase())
        && last.is_none_or(|t| now - t >= TOAST_GAP_SECS)
}

fn old_status(list: &Option<Value>, handle: &str) -> Option<String> {
    list.as_ref()?
        .get("friends")?
        .as_array()?
        .iter()
        .find(|f| f.get("handle").and_then(|h| h.as_str()) == Some(handle))?
        .get("presence")?
        .get("status")?
        .as_str()
        .map(String::from)
}

fn prefs(app: &AppHandle) -> ToastPrefs {
    ToastPrefs {
        toasts: setting(app, core_keys::TOASTS).as_deref() != Some("0"),
        friend_toasts: setting(app, keys::FRIEND_TOASTS).as_deref() != Some("0"),
        dnd: setting(app, keys::FRIEND_TOASTS_DND).as_deref() != Some("0"),
        muted: muted(app),
    }
}

pub fn muted(app: &AppHandle) -> Vec<String> {
    setting(app, keys::MUTED)
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn set_muted(app: &AppHandle, handle: &str, mute: bool) {
    let h = handle.trim().trim_start_matches('@').to_lowercase();
    let mut m = muted(app);
    m.retain(|x| x != &h);
    if mute && !h.is_empty() {
        m.push(h);
    }
    m.truncate(500);
    let st = app.state::<AppState>();
    let e = st.engine.lock_ok();
    let _ = e.tracker.store.set_setting(keys::MUTED, &m.join(","));
}

/// Friends state for the UI. `list` is None while signed out or before the
/// first successful fetch; the UI then shows sample data or "connecting".
pub fn view(app: &AppHandle) -> Value {
    let st = app.state::<AppState>();
    // the name, the list and the flags are read together, so they are of one account
    let (signed_in, connected, cant_connect, me, list) = sync::with_session(app, |session| {
        let signed_in = session.is_some();
        (
            signed_in,
            signed_in && st.friends.connected.load(Ordering::SeqCst),
            signed_in && st.friends.cant_connect.load(Ordering::SeqCst),
            session
                .map(|s| s.handle.clone())
                .or_else(|| setting(app, sync::keys::USER)),
            session.and_then(|_| st.friends.list.lock_ok().clone()),
        )
    });
    serde_json::json!({
        "signed_in": signed_in,
        "connected": connected,
        "cant_connect": cant_connect,
        "me": me,
        "list": list,
        "muted": muted(app),
        "listening_to": my_presence(app).listening_to,
        "show_spotify_status": setting(app, "show_spotify_status").as_deref() != Some("0"),
    })
}

/// Signed in with the presence socket up.
pub fn connected(app: &AppHandle) -> bool {
    let st = app.state::<AppState>();
    sync::with_session(app, |session| {
        session.is_some() && st.friends.connected.load(Ordering::SeqCst)
    })
}

/// Incoming friend requests waiting in the cached list (0 while signed out).
pub fn pending_requests(app: &AppHandle) -> usize {
    let st = app.state::<AppState>();
    sync::with_session(app, |session| {
        if session.is_none() {
            return 0;
        }
        st.friends
            .list
            .lock_ok()
            .as_ref()
            .and_then(|l| l.get("incoming"))
            .and_then(|v| v.as_array())
            .map_or(0, |a| a.len())
    })
}

/// Start the presence thread of the current session (no-op when it already runs or
/// signed out). A thread of an earlier session may still be on its way out.
pub fn start(app: &AppHandle) {
    let st = app.state::<AppState>();
    let gen = sync::session_gen(app);
    let fresh = sync::with_current(app, gen, || {
        st.friends.active_presence_gen.swap(gen, Ordering::SeqCst) != gen
    });
    if fresh != Some(true) {
        return;
    }
    let app2 = app.clone();
    let spawned = std::thread::Builder::new()
        .name("fraglink-presence".into())
        .spawn(move || {
            run(&app2, gen);
            let st = app2.state::<AppState>();
            // a newer session's state is not ours to clear
            let cleared = sync::with_current(&app2, gen, || reset(&app2));
            sync::release(&st.friends.active_presence_gen, gen);
            if cleared.is_some() {
                emit(&app2);
            }
            log::info!("presence: {gen} stopped");
        });
    if spawned.is_err() {
        sync::release(&st.friends.active_presence_gen, gen);
    }
}

/// Forget one account's friends and stop counting. Called with the session lock held.
pub fn reset(app: &AppHandle) {
    let st = app.state::<AppState>();
    st.friends.connected.store(false, Ordering::SeqCst);
    st.friends.cant_connect.store(false, Ordering::SeqCst);
    *st.friends.list.lock_ok() = None;
    st.friends.last_toast.lock_ok().clear();
    set_live(app, false);
}

/// Hours only count while connected (dev.14): the tracker runs only while the
/// presence socket is up, and the server records the time it sees.
fn set_live(app: &AppHandle, live: bool) {
    let st = app.state::<AppState>();
    let r = st.engine.lock_ok().set_live(live);
    if let Err(e) = r {
        log::warn!("presence: set_live({live}) failed: {e:#}");
    }
    nudge(app);
}

/// Republish soon (status changed, or a game started/stopped).
pub fn nudge(app: &AppHandle) {
    app.state::<AppState>()
        .friends
        .dirty
        .store(true, Ordering::SeqCst);
}

pub fn request_refresh(app: &AppHandle) {
    app.state::<AppState>()
        .friends
        .refresh
        .store(true, Ordering::SeqCst);
}

fn sleep_while_current(app: &AppHandle, gen: u64, wait: Duration) -> bool {
    let end = Instant::now() + wait;
    while Instant::now() < end {
        if !sync::is_current_session(app, gen) {
            return false;
        }
        std::thread::sleep((end - Instant::now()).min(Duration::from_secs(1)));
    }
    sync::is_current_session(app, gen)
}

/// Random 0.0..1.0 without an extra crate (RandomState is seeded per process).
fn rand01() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
    );
    (h.finish() >> 11) as f64 / (1u64 << 53) as f64
}

/// Reconnect delays: exponential (2 s doubling to 2 min) with "equal jitter", so a server
/// restart or overload doesn't get every client back at the same instant. A server
/// `Retry-After` (503 when it's full) is a floor.
const BACKOFF_MIN: f64 = 2.0;
const BACKOFF_MAX: f64 = 120.0;

fn backoff_delay(attempt: u32, retry_after: Option<u64>) -> Duration {
    let cap = (BACKOFF_MIN * 2f64.powi(attempt.min(10) as i32)).min(BACKOFF_MAX);
    let mut secs = cap / 2.0 + rand01() * cap / 2.0;
    if let Some(ra) = retry_after {
        // A server Retry-After is trusted only up to an hour, so a bogus huge value
        // can't stall reconnects for good (or overflow the Duration).
        secs = secs.max(ra.min(3600) as f64 + rand01() * 10.0);
    }
    Duration::try_from_secs_f64(secs).unwrap_or(Duration::from_secs_f64(BACKOFF_MAX))
}

fn run(app: &AppHandle, gen: u64) {
    let st = app.state::<AppState>();
    let mut attempt = 0u32;
    log::info!("presence: {gen} started");
    while let Some(client) = sync::client_for(app, gen) {
        let mut sock = match client.presence() {
            Ok(s) => s,
            Err(SyncError::Unauthorized) => {
                log::warn!("presence: token refused; the sync worker will sign out");
                sync::nudge(app);
                return;
            }
            Err(e) => {
                let wait = backoff_delay(attempt, e.retry_after());
                attempt += 1;
                let first = sync::with_current(app, gen, || {
                    !st.friends.cant_connect.swap(true, Ordering::SeqCst)
                });
                if first == Some(true) {
                    emit(app);
                }
                log::info!(
                    "presence: can't connect ({e}); retry in {:.0}s",
                    wait.as_secs_f64()
                );
                if !sleep_while_current(app, gen, wait) {
                    return;
                }
                continue;
            }
        };
        let connected_at = Instant::now();
        log::info!("presence: connected");
        let live = sync::with_current(app, gen, || {
            st.friends.connected.store(true, Ordering::SeqCst);
            st.friends.cant_connect.store(false, Ordering::SeqCst);
            set_live(app, true);
        });
        if live.is_none() {
            sock.close();
            return;
        }
        emit(app);
        let reason = session(app, gen, &client, &mut sock);
        let ended = sync::with_current(app, gen, || {
            st.friends.connected.store(false, Ordering::SeqCst);
            set_live(app, false);
        });
        if ended.is_some() {
            emit(app);
        }
        match reason {
            Ok(()) => {
                sock.close();
                return; // signed out or switched account
            }
            Err(e) => {
                // A connection that lived a while resets the backoff; one that drops right
                // away (server restarting or overloaded) keeps escalating it.
                if connected_at.elapsed() > Duration::from_secs(60) {
                    attempt = 0;
                }
                // Spread the first retry over ~15 s so a server restart isn't a reconnect stampede.
                let wait = backoff_delay(attempt, None)
                    .max(Duration::from_secs_f64(1.0 + rand01() * 14.0));
                attempt += 1;
                log::info!(
                    "presence: connection lost ({e}); reconnecting in {:.0}s",
                    wait.as_secs_f64()
                );
                if !sleep_while_current(app, gen, wait) {
                    return;
                }
            }
        }
    }
}

/// One connected socket. Ok(()) = signed out or switched account; Err = reconnect.
fn session(
    app: &AppHandle,
    gen: u64,
    client: &Client,
    sock: &mut PresenceSocket,
) -> Result<(), SyncError> {
    let st = app.state::<AppState>();
    let mut sent = my_presence(app);
    sock.send_presence(&sent)?;
    let mut last_ping = Instant::now();
    let mut last_check = Instant::now();
    loop {
        if !sync::is_current_session(app, gen) {
            return Ok(());
        }
        // poll() waits up to the socket read timeout (500 ms).
        if let Some(ev) = sock.poll()? {
            handle(app, gen, client, ev);
        }
        // the account may have changed while we waited
        if !sync::is_current_session(app, gen) {
            return Ok(());
        }
        if st.friends.refresh.swap(false, Ordering::SeqCst) {
            refresh(app, gen, client);
        }
        if st.friends.dirty.swap(false, Ordering::SeqCst)
            || last_check.elapsed() >= Duration::from_secs(3)
        {
            last_check = Instant::now();
            refresh_spotify(app);
            let cur = my_presence(app);
            if cur != sent {
                sock.send_presence(&cur)?;
                sent = cur;
            }
        }
        if last_ping.elapsed() >= PING_EVERY {
            sock.ping()?;
            last_ping = Instant::now();
        }
    }
}

/// Cache a friends list fetched by session `gen`; dropped if that session has ended.
pub fn set_list(app: &AppHandle, gen: u64, list: Value) {
    let applied = sync::with_current(app, gen, || {
        *app.state::<AppState>().friends.list.lock_ok() = Some(list);
    });
    if applied.is_some() {
        emit(app);
    }
}

fn refresh(app: &AppHandle, gen: u64, client: &Client) {
    match client.friends() {
        Ok(v) => set_list(app, gen, v),
        Err(e) => log::info!("presence: friends refresh failed: {e}"),
    }
}

/// Apply a presence update to the cached list.
pub fn apply_presence(list: &mut Value, p: &FriendPresence) {
    if let Some(arr) = list.get_mut("friends").and_then(|f| f.as_array_mut()) {
        for f in arr {
            if f.get("handle").and_then(|h| h.as_str()) == Some(p.handle.as_str()) {
                f["presence"] = serde_json::json!({
                    "status": p.status,
                    "game_id": p.game_id,
                    "game_name": p.game_name,
                    "game_detail": p.game_detail,
                    "session_started_at": p.session_started_at,
                    "custom_status": p.custom_status,
                    "listening_to": p.listening_to,
                });
            }
        }
    }
}

fn display_name(list: &Option<Value>, handle: &str) -> String {
    list.as_ref()
        .and_then(|l| l.get("friends")?.as_array().cloned())
        .and_then(|a| {
            a.into_iter()
                .find(|f| f.get("handle").and_then(|h| h.as_str()) == Some(handle))
        })
        .and_then(|f| f.get("display_name")?.as_str().map(String::from))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| handle.to_string())
}

fn handle(app: &AppHandle, gen: u64, client: &Client, ev: Event) {
    let st = app.state::<AppState>();
    match ev {
        Event::Hello { friends } => set_list(app, gen, friends),
        Event::Presence(p) => {
            let applied = sync::with_current(app, gen, || {
                let mut l = st.friends.list.lock_ok();
                let was = old_status(&l, &p.handle);
                if let Some(v) = l.as_mut() {
                    apply_presence(v, &p);
                }
                (display_name(&l, &p.handle), was)
            });
            let Some((name, was)) = applied else {
                return;
            };
            emit(app);
            let playing = st.engine.lock_ok().tracker.now_playing().is_some();
            let key = p.handle.to_lowercase();
            let last = st.friends.last_toast.lock_ok().get(&key).copied();
            if !sync::is_current_session(app, gen) {
                return;
            }
            if should_toast(&p, &prefs(app), playing, last, now()) {
                // fetching the icon can take a while: check the account again after it
                let icon = crate::icons::one(app, p.game_id.as_deref().unwrap_or(""), true);
                if !sync::is_current_session(app, gen) {
                    return;
                }
                st.friends.last_toast.lock_ok().insert(key, now());
                crate::windows::show_toast(
                    app,
                    ToastPayload {
                        kind: format!("friend:{}", p.handle),
                        title: name,
                        line: "is now playing".into(),
                        game_id: p.game_id.clone().unwrap_or_default(),
                        game: p.game_name.clone().unwrap_or_default(),
                        icon,
                        detail: p.game_detail.clone().unwrap_or_default(),
                        ..Default::default()
                    },
                );
            } else if signed_on(was.as_deref(), &p.status)
                && setting(app, "friend_toasts_logon").as_deref() != Some("0")
                && should_toast_logon(&p.handle, &prefs(app), playing, last, now())
            {
                st.friends.last_toast.lock_ok().insert(key, now());
                crate::windows::show_toast(
                    app,
                    ToastPayload {
                        kind: format!("friend:{}", p.handle),
                        title: name,
                        line: "logged on".into(),
                        game_id: String::new(),
                        game: String::new(),
                        icon: None,
                        detail: String::new(),
                        ..Default::default()
                    },
                );
            }
            if signed_on(was.as_deref(), &p.status) {
                crate::sounds::maybe_play(app, "signin");
            } else if signed_off(was.as_deref(), &p.status) {
                crate::sounds::maybe_play(app, "signout");
            }
        }
        Event::FriendRequest {
            handle,
            display_name,
            message,
        } => {
            refresh(app, gen, client);
            if !sync::is_current_session(app, gen) {
                return;
            }
            crate::sounds::maybe_play(app, "request");
            let p = prefs(app);
            if p.toasts
                && setting(app, "friend_request_toasts").as_deref() != Some("0")
                && !p.muted.contains(&handle.to_lowercase())
            {
                crate::windows::show_toast(
                    app,
                    ToastPayload {
                        kind: format!("request:{handle}"),
                        title: if display_name.is_empty() {
                            handle.clone()
                        } else {
                            display_name
                        },
                        line: "wants to be your friend".into(),
                        game_id: String::new(),
                        game: format!("@{handle}"),
                        icon: None,
                        detail: message.clone().unwrap_or_default(),
                        message: message.unwrap_or_default(),
                        ..Default::default()
                    },
                );
            }
        }
        Event::FriendAccepted { .. } | Event::FriendRemoved { .. } => refresh(app, gen, client),
        Event::Pong => {}
        Event::Error { message } => log::warn!("presence: server said: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_survives_a_huge_retry_after() {
        // A bogus Retry-After used to overflow Duration and panic the presence thread.
        let d = backoff_delay(3, Some(u64::MAX));
        assert!(d <= Duration::from_secs(3600 + 10), "{d:?}");
        assert!(d >= Duration::from_secs(3600));
        assert!(backoff_delay(u32::MAX, None) <= Duration::from_secs_f64(BACKOFF_MAX));
    }

    #[test]
    fn tagged_programs_are_sent_by_exe_only() {
        let mut tags = HashMap::new();
        tags.insert(
            "MyIndie.exe".to_string(),
            ("manual:my-indie".to_string(), "My Indie".to_string()),
        );
        assert_eq!(public_game_id("manual:my-indie", &tags), "exe:myindie.exe");
        assert_eq!(public_game_id("wow", &tags), "wow");
        assert_eq!(public_game_id("manual:gone", &tags), "manual:gone");
        assert_eq!(
            own_name("manual:my-indie", &tags).as_deref(),
            Some("My Indie")
        );
        assert_eq!(own_name("wow", &tags), None);
    }

    fn fp(started: bool) -> FriendPresence {
        FriendPresence {
            handle: "Bob".into(),
            started,
            status: "online".into(),
            game_id: Some("steam:570".into()),
            game_name: Some("Dota 2".into()),
            game_detail: None,
            session_started_at: None,
            custom_status: None,
            listening_to: None,
        }
    }
    fn prefs() -> ToastPrefs {
        ToastPrefs {
            toasts: true,
            friend_toasts: true,
            dnd: true,
            muted: vec![],
        }
    }

    #[test]
    fn logon_rules() {
        assert!(signed_on(Some("offline"), "online"));
        assert!(signed_on(Some("offline"), "away"));
        assert!(!signed_on(None, "online")); // first snapshot: no toast
        assert!(!signed_on(Some("online"), "online"));
        assert!(!signed_on(Some("offline"), "offline"));
        assert!(signed_off(Some("online"), "offline"));
        assert!(signed_off(Some("away"), "offline"));
        assert!(!signed_off(Some("offline"), "offline"));
        assert!(!signed_off(None, "offline"));
        assert!(should_toast_logon("a", &prefs(), false, None, 1000));
        assert!(!should_toast_logon("a", &prefs(), true, None, 1000));
    }

    #[test]
    fn toast_rules() {
        assert!(should_toast(&fp(true), &prefs(), false, None, 1000));
        assert!(
            !should_toast(&fp(false), &prefs(), false, None, 1000),
            "only on start"
        );
        assert!(
            !should_toast(&fp(true), &prefs(), true, None, 1000),
            "DND while I play"
        );
        let no_dnd = ToastPrefs {
            dnd: false,
            ..prefs()
        };
        assert!(should_toast(&fp(true), &no_dnd, true, None, 1000));
        assert!(
            !should_toast(&fp(true), &prefs(), false, Some(1000), 1000 + 60),
            "30 min gap"
        );
        assert!(should_toast(
            &fp(true),
            &prefs(),
            false,
            Some(0),
            TOAST_GAP_SECS
        ));
        let muted = ToastPrefs {
            muted: vec!["bob".into()],
            ..prefs()
        };
        assert!(!should_toast(&fp(true), &muted, false, None, 1000));
        let off = ToastPrefs {
            toasts: false,
            ..prefs()
        };
        assert!(!should_toast(&fp(true), &off, false, None, 1000));
        let off = ToastPrefs {
            friend_toasts: false,
            ..prefs()
        };
        assert!(!should_toast(&fp(true), &off, false, None, 1000));
    }

    #[test]
    fn published_custom_status_rules() {
        assert_eq!(
            published_custom_status(Some("1"), Some("Looking to Play")),
            Some("Looking to Play".into())
        );
        assert_eq!(
            published_custom_status(Some("1"), Some("  hi  ")),
            Some("hi".into())
        );
        assert_eq!(published_custom_status(Some("1"), Some("   ")), None);
        assert_eq!(published_custom_status(Some("1"), Some("")), None);
        assert_eq!(published_custom_status(Some("1"), None), None);
        assert_eq!(
            published_custom_status(Some("0"), Some("Looking to Play")),
            None
        );
        assert_eq!(published_custom_status(None, Some("Looking to Play")), None);
    }

    #[test]
    fn my_presence_does_not_reenter_the_engine_lock() {
        // setup() builds the tray then calls my_presence on the UI thread.
        // setting() takes the engine mutex; a second lock on the same thread
        // deadlocks (std::sync::Mutex is not re-entrant) and the tray icon
        // appears but never responds. Keep reads on the existing guard.
        let src = include_str!("friends.rs");
        let start = src.find("pub fn my_presence").expect("my_presence");
        let rest = &src[start..];
        let end = rest[1..]
            .find(
                "
pub fn ",
            )
            .map(|i| i + 1)
            .unwrap_or(rest.len());
        let body = &rest[..end];
        assert!(
            !body.contains("setting(app"),
            "my_presence must not call setting(app, ...) while the engine lock is held"
        );
        let m = std::sync::Mutex::new(0);
        let _g = m.lock().unwrap();
        assert!(
            m.try_lock().is_err(),
            "a second lock on the same thread would hang the tray"
        );
    }

    #[test]
    fn presence_applied_to_list() {
        let mut l = serde_json::json!({"friends":[{"handle":"Bob","display_name":"B","presence":{"status":"offline"}}],"incoming":[]});
        apply_presence(&mut l, &fp(true));
        assert_eq!(l["friends"][0]["presence"]["game_name"], "Dota 2");
        assert_eq!(l["friends"][0]["presence"]["status"], "online");
        assert_eq!(display_name(&Some(l.clone()), "Bob"), "B");
        let mut listen = fp(false);
        listen.game_id = None;
        listen.game_name = None;
        listen.listening_to = Some(fraglink_sync::presence::ListeningTo {
            track: "Song".into(),
            artist: "Artist".into(),
            source: "spotify".into(),
        });
        apply_presence(&mut l, &listen);
        assert_eq!(l["friends"][0]["presence"]["listening_to"]["track"], "Song");
    }
}
