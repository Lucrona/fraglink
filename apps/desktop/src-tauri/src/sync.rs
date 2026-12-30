//! Optional account sync. Off by default: nothing here touches the network
//! until the user presses "Sign in to sync" in Options and approves the pairing
//! code in their browser. Since 0.2.0-dev.14 hours only count while connected:
//! the server records them from live presence (friends.rs), so nothing is queued
//! or uploaded from here. The worker just refreshes the account totals.

use crate::LockOk;
use crate::{now, AppState};
use fraglink_sync::{
    secret::{self, TokenRead},
    Client, PollResult, SyncError, DEFAULT_SERVER, LEGACY_DEFAULT_SERVER, OLD_IP_SERVER,
};
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

pub const SYNC_EVENT: &str = "fraglink://sync";
const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);

pub mod keys {
    pub const SERVER: &str = "sync_server";
    pub const TOKEN: &str = "sync_token";
    pub const USER: &str = "sync_user";
    pub const LAST_OK: &str = "sync_last_ok";
    pub const LAST_ERROR: &str = "sync_last_error";
    /// Id of the last staff announcement shown as a toast.
    pub const ANNOUNCEMENT_SEEN: &str = "announcement_seen";
    /// Settings the webview must never see.
    pub const HIDDEN: &[&str] = &[TOKEN];
}

#[derive(Debug, Clone, Serialize)]
pub struct PairingView {
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_at: i64,
}

/// The signed-in account of this run. Its token may exist only here (never stored).
#[derive(Clone)]
pub struct ActiveSession {
    pub gen: u64,
    pub token: String,
    pub handle: String,
    pub server: String,
    /// Stored, so the next start is signed in too.
    pub persisted: bool,
}

impl ActiveSession {
    pub fn client(&self) -> Client {
        Client::new(&self.server, Some(self.token.clone()))
    }
}

/// The generation and the account it belongs to, changed together. Every sign-in and
/// sign-out bumps the generation, so work started before it can tell it is out of date.
#[derive(Default)]
struct Sessions {
    gen: u64,
    active: Option<ActiveSession>,
}

impl Sessions {
    fn sign_in(&mut self, token: &str, handle: &str, server: &str, persisted: bool) -> u64 {
        self.gen += 1;
        self.active = Some(ActiveSession {
            gen: self.gen,
            token: token.into(),
            handle: handle.into(),
            server: server.into(),
            persisted,
        });
        self.gen
    }

    /// Returns the session that ended, if any.
    fn sign_out(&mut self) -> Option<ActiveSession> {
        self.gen += 1;
        self.active.take()
    }

    fn is_current(&self, gen: u64) -> bool {
        self.gen == gen && self.active.is_some()
    }
}

/// Orders browser sign-in against Cancel and the other ways of signing in: a pairing
/// may only sign in while its number is still the latest one.
#[derive(Default)]
struct PairingGate(Mutex<u64>);

impl PairingGate {
    /// Make every earlier pairing out of date, then run `f` before anything else can.
    fn supersede<R>(&self, f: impl FnOnce(u64) -> R) -> R {
        let mut gen = self.0.lock_ok();
        *gen += 1;
        f(*gen)
    }

    /// Run `f` only if `gen` is still the latest, holding off Cancel until it returns.
    fn if_current<R>(&self, gen: u64, f: impl FnOnce() -> R) -> Option<R> {
        let cur = self.0.lock_ok();
        (*cur == gen).then(f)
    }

    fn is_current(&self, gen: u64) -> bool {
        self.if_current(gen, || ()).is_some()
    }

    /// The server approved pairing `gen`: sign in, or `revoke` the token if it came too late.
    fn approve<R>(
        &self,
        gen: u64,
        activate: impl FnOnce() -> R,
        revoke: impl FnOnce(),
    ) -> Option<R> {
        let done = self.if_current(gen, activate);
        if done.is_none() {
            revoke();
        }
        done
    }
}

/// Lock order: `pairing_gate`, then `session`, then anything else (engine, friends list).
/// Nothing emits an event or touches the network while holding either of the first two.
#[derive(Default)]
pub struct SyncShared {
    session: Mutex<Sessions>,
    /// The sync worker's wake-up channel and its session.
    nudge: Mutex<Option<(u64, Sender<()>)>>,
    /// Session of the running sync worker (0 = none).
    active_worker_gen: AtomicU64,
    pairing: Mutex<Option<PairingView>>,
    pairing_gate: PairingGate,
    pairing_error: Mutex<Option<String>>,
    /// Latest `/api/v1/stats` response (per-game totals by tier). None when
    /// signed out or the last fetch failed: the Stats tab then uses local data.
    server_stats: Mutex<Option<(i64, serde_json::Value)>>,
    /// Dropped to stop the announcements thread of an ended session.
    announcements: Mutex<Option<Sender<()>>>,
}

#[derive(Debug, Serialize)]
pub struct SyncView {
    pub signed_in: bool,
    pub server: String,
    pub user: Option<String>,
    pub pending: i64,
    pub last_ok: Option<i64>,
    pub last_error: Option<String>,
    pub pairing: Option<PairingView>,
    pub pairing_error: Option<String>,
}

fn setting(app: &AppHandle, k: &str) -> Option<String> {
    let st = app.state::<AppState>();
    let e = st.engine.lock_ok();
    e.tracker
        .store
        .get_setting(k)
        .ok()
        .flatten()
        .filter(|v| !v.is_empty())
}

fn set(app: &AppHandle, k: &str, v: &str) {
    let st = app.state::<AppState>();
    let e = st.engine.lock_ok();
    if let Err(err) = e.tracker.store.set_setting(k, v) {
        log::error!("sync: saving {k} failed: {err:#}");
    }
}

/// The signed-in account, if any.
pub fn current_session(app: &AppHandle) -> Option<ActiveSession> {
    let st = app.state::<AppState>();
    let s = st.sync.session.lock_ok();
    s.active.clone()
}

/// Read the signed-in account together with other state: the account can't change while
/// `f` runs, so `f` must not read the session again, emit or use the network.
pub fn with_session<R>(app: &AppHandle, f: impl FnOnce(Option<&ActiveSession>) -> R) -> R {
    let st = app.state::<AppState>();
    let s = st.sync.session.lock_ok();
    f(s.active.as_ref())
}

/// The generation of the latest sign-in or sign-out.
pub fn session_gen(app: &AppHandle) -> u64 {
    app.state::<AppState>().sync.session.lock_ok().gen
}

/// Still signed in as the account of generation `gen`.
pub fn is_current_session(app: &AppHandle, gen: u64) -> bool {
    let st = app.state::<AppState>();
    let s = st.sync.session.lock_ok();
    s.is_current(gen)
}

/// Apply a reply of session `gen`, or drop it (None) if that session has ended. The
/// account can't change while `f` runs, so `f` must not read the session, emit or use
/// the network.
pub fn with_current<R>(app: &AppHandle, gen: u64, f: impl FnOnce() -> R) -> Option<R> {
    let st = app.state::<AppState>();
    let s = st.sync.session.lock_ok();
    s.is_current(gen).then(f)
}

pub fn token(app: &AppHandle) -> Option<String> {
    current_session(app).map(|s| s.token)
}

/// Shown on the sign-in form when a saved sign-in can't be read on this PC.
const SIGN_IN_AGAIN: &str = "Please sign in again.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Session {
    SignedOut,
    SignedIn,
    /// A token is stored but can't be decrypted: signed out, and say why.
    Unreadable,
}

/// Decided from the stored setting alone and never written back, so it can't race with (or
/// undo) a sign-in that is saving a new token. No network: being offline changes nothing.
fn session_of(stored: Option<&str>) -> Session {
    match stored {
        None | Some("") => Session::SignedOut,
        Some(s) if secret::unprotect(s).is_some() => Session::SignedIn,
        Some(_) => Session::Unreadable,
    }
}

/// The message under the sign-in form (and in Options).
fn shown_error(session: Session, saved: Option<String>) -> Option<String> {
    match session {
        Session::Unreadable => Some(SIGN_IN_AGAIN.to_string()),
        _ => saved,
    }
}

/// The active session wins. Without one, the stored setting only tells "signed out"
/// from "there is a saved sign-in this PC can't read".
fn state_of(active: bool, stored: Option<&str>) -> Session {
    if active {
        return Session::SignedIn;
    }
    match session_of(stored) {
        Session::Unreadable => Session::Unreadable,
        _ => Session::SignedOut,
    }
}

/// True only with an active session.
pub fn signed_in(app: &AppHandle) -> bool {
    token(app).is_some()
}

/// An authenticated client, or None when signed out.
pub fn client(app: &AppHandle) -> Option<Client> {
    client_with_gen(app).map(|(_, c)| c)
}

/// An authenticated client and the session its replies belong to.
pub fn client_with_gen(app: &AppHandle) -> Option<(u64, Client)> {
    current_session(app).map(|s| (s.gen, s.client()))
}

/// The client for session `gen`, or None once it has ended.
pub fn client_for(app: &AppHandle, gen: u64) -> Option<Client> {
    current_session(app)
        .filter(|s| s.gen == gen)
        .map(|s| s.client())
}

/// Server totals for the Stats tab: `{fetched_at, games, overall}` or null.
pub fn server_stats(app: &AppHandle) -> Option<serde_json::Value> {
    if !signed_in(app) {
        return None;
    }
    let st = app.state::<AppState>();
    let g = st.sync.server_stats.lock_ok();
    g.as_ref().map(|(at, v)| {
        let mut v = v.clone();
        v["fetched_at"] = serde_json::json!(at);
        v
    })
}

pub fn server(app: &AppHandle) -> String {
    match current_session(app) {
        Some(s) => s.server,
        None => saved_server(app, false),
    }
}

fn saved_server(app: &AppHandle, signed_in: bool) -> String {
    let saved = setting(app, keys::SERVER);
    let s = pick_server(saved.clone(), signed_in);
    // dev.10 and older saved the IP; move the saved setting to the domain (same server).
    if saved.as_deref().is_some_and(is_ip_default) {
        set(app, keys::SERVER, &s);
    }
    s
}

/// The production server by IP (the default up to dev.10).
fn is_ip_default(s: &str) -> bool {
    s.trim_end_matches('/') == OLD_IP_SERVER
}

/// The saved server, except that the old localhost default (saved by every sign-in before
/// dev.6) moves to the production server unless this PC is signed in to it, and the
/// production server's IP (dev.6 to dev.10) moves to its domain.
fn pick_server(saved: Option<String>, signed_in: bool) -> String {
    match saved {
        Some(s) if is_ip_default(&s) => DEFAULT_SERVER.to_string(),
        Some(s) if s.trim_end_matches('/') == LEGACY_DEFAULT_SERVER && !signed_in => {
            DEFAULT_SERVER.to_string()
        }
        Some(s) => s,
        None => DEFAULT_SERVER.to_string(),
    }
}

fn emit(app: &AppHandle) {
    let _ = app.emit(SYNC_EVENT, ());
}

pub fn view(app: &AppHandle) -> SyncView {
    let st = app.state::<AppState>();
    // Nothing waits to upload any more (dev.14: no offline sessions).
    let pending = 0;
    let pairing = st.sync.pairing.lock_ok().clone();
    let pairing_error = st.sync.pairing_error.lock_ok().clone();
    // one read, so the flag, the name and the message always agree
    let active = current_session(app);
    let session = state_of(active.is_some(), setting(app, keys::TOKEN).as_deref());
    SyncView {
        signed_in: session == Session::SignedIn,
        server: match &active {
            Some(s) => s.server.clone(),
            None => saved_server(app, false),
        },
        user: active
            .map(|s| s.handle)
            .or_else(|| setting(app, keys::USER)),
        pending,
        last_ok: setting(app, keys::LAST_OK).and_then(|v| v.parse().ok()),
        last_error: shown_error(session, setting(app, keys::LAST_ERROR)),
        pairing,
        pairing_error,
    }
}

/// Save Password and Auto-Login (login screen ticks): "0" (explicitly unticked) for
/// either means don't stay signed in across restarts. Unset (older installs) keeps the
/// old stay-signed-in behaviour.
fn keeps_sign_in(save_password: Option<&str>, auto_login: Option<&str>) -> bool {
    save_password != Some("0") && auto_login != Some("0")
}

/// What to store for a new sign-in; `""` (nothing) unless it is to be kept and can be
/// protected. Never the password.
fn stored_token(keep: bool, token: &str, protect: impl FnOnce(&str) -> Option<String>) -> String {
    if !keep {
        return String::new();
    }
    protect(token).unwrap_or_else(|| {
        log::warn!("sync: couldn't save the sign-in; signed in until Fraglink closes");
        String::new()
    })
}

fn keep_setting(app: &AppHandle) -> bool {
    keeps_sign_in(
        setting(app, "save_password").as_deref(),
        setting(app, "auto_login").as_deref(),
    )
}

/// Called at startup: only starts the sync threads if the user signed in before.
pub fn init(app: &AppHandle) {
    let Some(stored) = setting(app, keys::TOKEN) else {
        log::info!("sync: not signed in; no network activity");
        return;
    };
    let read = secret::unprotect_status(&stored);
    if read != TokenRead::Invalid && !keep_setting(app) {
        log::info!("sync: Save Password/Auto-Login off; forgetting the saved session");
        let base = saved_server(app, true);
        set(app, keys::TOKEN, "");
        set(app, keys::USER, "");
        set(app, keys::LAST_ERROR, "");
        if let Some(t) = secret::unprotect(&stored) {
            revoke(base, t);
        }
        return;
    }
    let Some(restored) = secret::restore(read, secret::protect) else {
        // left in place so the sign-in form keeps saying why
        log::warn!("sync: stored token can't be decrypted (copied database?); sign in again");
        return;
    };
    if let Some(v) = &restored.store {
        set(app, keys::TOKEN, v);
    }
    let base = saved_server(app, true);
    let handle = setting(app, keys::USER).unwrap_or_default();
    let gen = {
        let st = app.state::<AppState>();
        let mut s = st.sync.session.lock_ok();
        activate(
            app,
            &mut s,
            &restored.token,
            &handle,
            &base,
            restored.persisted,
        )
    };
    start_session(app, gen);
    // the tray was built before this, while signed out
    crate::refresh_tray(app);
}

/// Forget everything that belongs to one account. Call with the session lock held.
fn reset_account_state(app: &AppHandle) {
    let st = app.state::<AppState>();
    // dropping the senders wakes the old threads so they exit
    *st.sync.nudge.lock_ok() = None;
    *st.sync.announcements.lock_ok() = None;
    *st.sync.server_stats.lock_ok() = None;
    *st.pending_main_action.lock_ok() = None;
    crate::friends::reset(app);
}

fn activate(
    app: &AppHandle,
    s: &mut Sessions,
    token: &str,
    handle: &str,
    server: &str,
    persisted: bool,
) -> u64 {
    let gen = s.sign_in(token, handle, server, persisted);
    reset_account_state(app);
    let kept = s.active.as_ref().is_some_and(|a| a.persisted);
    log::info!("sync: session {gen} started (kept after restart: {kept})");
    gen
}

fn start_session(app: &AppHandle, gen: u64) {
    start_worker(app.clone(), gen);
    crate::friends::start(app);
    start_announcements(app.clone(), gen);
}

/// Ask the worker to refresh now (after a session closes, or "Sync now").
pub fn nudge(app: &AppHandle) {
    let st = app.state::<AppState>();
    let tx = st.sync.nudge.lock_ok().as_ref().map(|(_, tx)| tx.clone());
    if let Some(tx) = tx {
        let _ = tx.send(());
    }
}

/// An exiting thread gives up its slot, unless a newer session's thread has taken it.
pub fn release(slot: &AtomicU64, gen: u64) {
    let _ = slot.compare_exchange(gen, 0, Ordering::SeqCst, Ordering::SeqCst);
}

fn start_worker(app: AppHandle, gen: u64) {
    let st = app.state::<AppState>();
    let rx = with_current(&app, gen, || {
        if st.sync.active_worker_gen.swap(gen, Ordering::SeqCst) == gen {
            return None;
        }
        let (tx, rx) = channel::<()>();
        *st.sync.nudge.lock_ok() = Some((gen, tx));
        Some(rx)
    });
    let Some(Some(rx)) = rx else {
        return;
    };
    let worker_app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("fraglink-sync".into())
        .spawn(move || {
            let app = worker_app;
            let st = app.state::<AppState>();
            log::info!("sync: worker {gen} started");
            while let Some(client) = client_for(&app, gen) {
                match client.stats() {
                    Ok(v) => {
                        let applied = with_current(&app, gen, || {
                            set(&app, keys::LAST_OK, &now().to_string());
                            set(&app, keys::LAST_ERROR, "");
                            *st.sync.server_stats.lock_ok() = Some((now(), v));
                        });
                        if applied.is_none() {
                            break;
                        }
                        crate::commands::sync_account_prefs(&app, gen);
                        crate::commands::check_milestones(&app, gen);
                    }
                    Err(SyncError::Unauthorized) => {
                        expire_session(&app, gen);
                        break;
                    }
                    Err(e) => {
                        log::warn!("sync: {e}");
                        with_current(&app, gen, || {
                            set(&app, keys::LAST_ERROR, &e.to_string());
                            *st.sync.server_stats.lock_ok() = None;
                        });
                    }
                }
                emit(&app);
                match rx.recv_timeout(REFRESH_EVERY) {
                    Ok(()) => std::thread::sleep(Duration::from_secs(2)), // let a burst of nudges settle
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                while rx.try_recv().is_ok() {}
            }
            // only tidy up what is still this worker's
            {
                let mut tx = st.sync.nudge.lock_ok();
                if tx.as_ref().is_some_and(|(g, _)| *g == gen) {
                    *tx = None;
                }
            }
            release(&st.sync.active_worker_gen, gen);
            log::info!("sync: worker {gen} stopped");
        });
    if let Err(e) = spawned {
        log::error!("sync: can't start worker: {e}");
        release(&st.sync.active_worker_gen, gen);
    }
}

/// The server refused session `gen`'s token: sign it out, unless it has already ended.
fn expire_session(app: &AppHandle, gen: u64) {
    let st = app.state::<AppState>();
    {
        let mut s = st.sync.session.lock_ok();
        if !s.is_current(gen) {
            return;
        }
        log::warn!("sync: the server signed this device out");
        s.sign_out();
        clear_local(
            app,
            "Signed out from the website. Sign in again to keep syncing.",
        );
    }
    announce_change(app);
}

/// Clear the stored sign-in and the account's state. Call with the session lock held.
fn clear_local(app: &AppHandle, reason: &str) {
    set(app, keys::TOKEN, "");
    set(app, keys::USER, "");
    set(app, keys::LAST_ERROR, reason);
    reset_account_state(app);
}

/// Tell the windows and the tray that the account changed.
fn announce_change(app: &AppHandle) {
    emit(app);
    crate::friends::emit(app);
    crate::refresh_tray(app);
}

fn device_label() -> String {
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    format!(
        "Fraglink on {}",
        if name.is_empty() { "this PC" } else { &name }
    )
}

/// Store and activate a new sign-in. Call inside the pairing gate, then
/// [`finish_sign_in`] outside it.
fn commit_sign_in(app: &AppHandle, base: &str, token: &str, handle: &str) -> u64 {
    let value = stored_token(keep_setting(app), token, secret::protect);
    let st = app.state::<AppState>();
    let mut s = st.sync.session.lock_ok();
    set(app, keys::TOKEN, &value);
    set(app, keys::SERVER, base);
    set(app, keys::USER, handle);
    set(app, keys::LAST_OK, "");
    set(app, keys::LAST_ERROR, "");
    *st.sync.pairing.lock_ok() = None;
    *st.sync.pairing_error.lock_ok() = None;
    activate(app, &mut s, token, handle, base, !value.is_empty())
}

/// Everything after a sign-in, the same for password, two-step, sign-up and browser.
fn finish_sign_in(app: &AppHandle, gen: u64, handle: &str) {
    log::info!("sync: signed in as {handle}");
    start_session(app, gen);
    announce_change(app);
}

/// A password, two-step or sign-up reply: it wins over any browser pairing in flight.
fn password_signed_in(app: &AppHandle, base: &str, token: &str, handle: &str) {
    let st = app.state::<AppState>();
    let gen = st
        .sync
        .pairing_gate
        .supersede(|_| commit_sign_in(app, base, token, handle));
    finish_sign_in(app, gen, handle);
}

/// Staff announcements (the website's banner) as a one-time toast: checked shortly after
/// start and every 15 minutes while signed in. Each announcement shows once.
fn start_announcements(app: AppHandle, gen: u64) {
    let st = app.state::<AppState>();
    if st.sim {
        return;
    }
    let rx = with_current(&app, gen, || {
        let (tx, rx) = channel::<()>();
        *st.sync.announcements.lock_ok() = Some(tx);
        rx
    });
    let Some(rx) = rx else {
        return;
    };
    std::thread::spawn(move || {
        let mut wait = Duration::from_secs(20);
        // nothing is ever sent: a timeout means "check now", disconnected means "stop"
        while rx.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
            wait = Duration::from_secs(15 * 60);
            let Some(c) = client_for(&app, gen) else {
                return;
            };
            match c.announcement() {
                Ok(v) => {
                    let toast = with_current(&app, gen, || -> Option<crate::ToastPayload> {
                        let seen = setting(&app, keys::ANNOUNCEMENT_SEEN);
                        let toast = announcement_toast(&v, seen.as_deref())?;
                        set(
                            &app,
                            keys::ANNOUNCEMENT_SEEN,
                            toast.kind.trim_start_matches("news:"),
                        );
                        Some(toast)
                    });
                    if let Some(toast) = toast.flatten() {
                        crate::windows::show_toast(&app, toast);
                    }
                }
                Err(e) => log::debug!("announcement: {e}"),
            }
        }
    });
}

/// The toast for `GET /api/v1/announcement`'s answer, unless there is none or it was seen.
/// `game_id` carries the optional https link (opened when the toast is clicked).
pub fn announcement_toast(
    v: &serde_json::Value,
    seen: Option<&str>,
) -> Option<crate::ToastPayload> {
    let a = v.get("announcement")?;
    let id = a.get("id")?.as_i64()?.to_string();
    let msg: String = a
        .get("message")?
        .as_str()?
        .trim()
        .chars()
        .take(200)
        .collect();
    if msg.is_empty() || seen == Some(id.as_str()) {
        return None;
    }
    let link = a
        .get("link")
        .and_then(|l| l.as_str())
        .filter(|l| l.starts_with("https://") && l.len() <= 300)
        .unwrap_or_default();
    Some(crate::ToastPayload {
        kind: format!("news:{id}"),
        title: "Fraglink".into(),
        line: msg,
        game_id: link.to_string(),
        game: String::new(),
        icon: Some(String::new()),
        detail: String::new(),
        ..Default::default()
    })
}

/// Where a new sign-in, sign-up or pairing goes: always https://playfraglink.com. The login
/// screen and Options no longer have a Server field (0.3.0-beta.3), and the address the UI sends
/// is ignored. Developers can point a build elsewhere with the `FRAGLINK_SERVER` environment
/// variable.
pub fn sign_in_base(_from_ui: &str) -> Result<String, String> {
    match std::env::var("FRAGLINK_SERVER")
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        Some(dev) => fraglink_sync::normalize_server_url(&dev)
            .ok_or_else(|| format!("FRAGLINK_SERVER isn't a valid http(s) address: {dev}")),
        None => Ok(DEFAULT_SERVER.to_string()),
    }
}

/// Username + password sign-in (or account creation when `create`). Blocking: call off the UI thread.
pub fn password_sign_in(
    app: &AppHandle,
    server_url: &str,
    login: &str,
    password: &str,
    create: Option<(&str, &str)>,
) -> Result<(), String> {
    let base = sign_in_base(server_url)?;
    cancel_pairing(app);
    let client = Client::new(&base, None);
    let res = match create {
        Some((email, birth_date)) => {
            client.password_signup(login, password, email, &device_label(), birth_date)
        }
        None => client.password_login(login, password, &device_label()),
    };
    let (token, user) = res.map_err(|e| sign_in_error(e, &base))?;
    password_signed_in(app, &base, &token, &user.handle);
    Ok(())
}

/// Prefix of the error string the login screen recognises as "ask for a code";
/// the rest is the ticket for [`mfa_sign_in`].
pub const MFA_PREFIX: &str = "mfa_required:";

fn sign_in_error(e: SyncError, base: &str) -> String {
    match e {
        SyncError::MfaRequired(ticket) => format!("{MFA_PREFIX}{ticket}"),
        SyncError::Unauthorized => "Wrong username or password.".to_string(),
        SyncError::Server { message, .. } if !message.is_empty() => message,
        SyncError::Network(_) => format!("Can't reach {base}. Check your connection."),
        e => e.to_string(),
    }
}

/// Second step of a two-step sign-in (authenticator or backup code). Blocking.
pub fn mfa_sign_in(
    app: &AppHandle,
    server_url: &str,
    ticket: &str,
    code: &str,
) -> Result<(), String> {
    let base = sign_in_base(server_url)?;
    let client = Client::new(&base, None);
    let (token, user) = client.mfa_login(ticket, code).map_err(|e| match e {
        SyncError::Unauthorized => {
            "That code isn't right. Try the newest code from your authenticator app.".to_string()
        }
        e => sign_in_error(e, &base),
    })?;
    password_signed_in(app, &base, &token, &user.handle);
    Ok(())
}

/// Start device pairing against `server_url`. Runs in the background: opens the
/// browser on the approval page and polls until approved, expired or cancelled.
pub fn start_pairing(app: &AppHandle, server_url: &str) -> Result<(), String> {
    let base = sign_in_base(server_url)?;
    let st = app.state::<AppState>();
    let gen = st.sync.pairing_gate.supersede(|gen| {
        *st.sync.pairing_error.lock_ok() = None;
        *st.sync.pairing.lock_ok() = None;
        gen
    });
    set(app, keys::SERVER, &base);
    let app = app.clone();
    std::thread::Builder::new()
        .name("fraglink-pair".into())
        .spawn(move || {
            let st = app.state::<AppState>();
            let gate = &st.sync.pairing_gate;
            let fail = |msg: String| {
                let shown = gate.if_current(gen, || {
                    *st.sync.pairing.lock_ok() = None;
                    *st.sync.pairing_error.lock_ok() = Some(msg);
                });
                if shown.is_some() {
                    emit(&app);
                }
            };
            let client = Client::new(&base, None);
            let start = match client.start_pairing(&device_label()) {
                Ok(s) => s,
                Err(e) => return fail(format!("Couldn't start sign-in: {e}")),
            };
            let shown = gate.if_current(gen, || {
                *st.sync.pairing.lock_ok() = Some(PairingView {
                    user_code: start.user_code.clone(),
                    verification_uri: start.verification_uri.clone(),
                    verification_uri_complete: start.verification_uri_complete.clone(),
                    expires_at: now() + start.expires_in,
                });
            });
            if shown.is_none() {
                return; // cancelled while starting
            }
            emit(&app);
            // Only open http(s) pages on the server the user typed.
            if gate.is_current(gen)
                && start
                    .verification_uri_complete
                    .starts_with(&format!("{base}/"))
            {
                let _ =
                    tauri_plugin_opener::open_url(&start.verification_uri_complete, None::<&str>);
            }
            let deadline = now() + start.expires_in;
            let interval = Duration::from_secs(start.interval.clamp(2, 30) as u64);
            loop {
                std::thread::sleep(interval);
                if !gate.is_current(gen) {
                    return; // cancelled or restarted
                }
                match client.poll(&start.device_code) {
                    Ok(PollResult::Pending) if now() < deadline => continue,
                    Ok(PollResult::Pending) | Ok(PollResult::Expired) => {
                        return fail("The code expired. Press Sign in to try again.".into())
                    }
                    Ok(PollResult::Approved { token, user }) => {
                        let session = gate.approve(
                            gen,
                            || commit_sign_in(&app, &base, &token, &user.handle),
                            || revoke(base.clone(), token.clone()),
                        );
                        if let Some(session) = session {
                            finish_sign_in(&app, session, &user.handle);
                        }
                        return;
                    }
                    Err(e) if e.is_transient() && now() < deadline => continue,
                    Err(e) => return fail(format!("Sign-in failed: {e}")),
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn cancel_pairing(app: &AppHandle) {
    let st = app.state::<AppState>();
    st.sync.pairing_gate.supersede(|_| {
        *st.sync.pairing.lock_ok() = None;
        *st.sync.pairing_error.lock_ok() = None;
    });
    emit(app);
}

/// Revoke a token on the server, best effort, in the background.
fn revoke(base: String, token: String) {
    let _ = std::thread::Builder::new()
        .name("fraglink-signout".into())
        .spawn(move || {
            if let Err(e) = Client::new(&base, Some(token)).logout() {
                log::warn!(
                    "sync: server sign-out failed ({e}); you can sign this PC out on the website"
                );
            }
        });
}

/// Sign out: revoke the token on the server (best effort, in the background) and
/// forget it locally. Local data stays; everything is re-sent after the next sign-in.
pub fn sign_out(app: &AppHandle) {
    let st = app.state::<AppState>();
    let ended = st.sync.pairing_gate.supersede(|_| {
        *st.sync.pairing.lock_ok() = None;
        let mut s = st.sync.session.lock_ok();
        let ended = s.sign_out();
        clear_local(app, "");
        ended
    });
    announce_change(app);
    if let Some(s) = ended {
        revoke(s.server, s.token);
    }
}

#[cfg(test)]
mod server_default_tests {
    use super::*;

    #[test]
    fn sign_in_ignores_the_ui_server_and_uses_playfraglink() {
        if std::env::var("FRAGLINK_SERVER").is_ok() {
            return; // a developer override is set on this machine
        }
        for ui in [
            "",
            "http://localhost:8787",
            "http://119.42.54.86",
            "not a url",
        ] {
            assert_eq!(sign_in_base(ui).unwrap(), "https://playfraglink.com");
        }
    }

    #[test]
    fn announcement_toast_shows_once_and_keeps_only_https_links() {
        let v = serde_json::json!({"announcement": {"id": 7, "message": " Server maintenance at 10 PM ", "style": "info", "link": "https://playfraglink.com/news"}});
        let t = announcement_toast(&v, None).unwrap();
        assert_eq!(t.kind, "news:7");
        assert_eq!(t.line, "Server maintenance at 10 PM");
        assert_eq!(t.game_id, "https://playfraglink.com/news");
        assert!(announcement_toast(&v, Some("7")).is_none());
        let v = serde_json::json!({"announcement": {"id": 8, "message": "hi", "link": "javascript:alert(1)"}});
        assert_eq!(announcement_toast(&v, Some("7")).unwrap().game_id, "");
        assert!(announcement_toast(&serde_json::json!({"announcement": null}), None).is_none());
    }
    #[test]
    fn only_a_readable_token_counts_as_signed_in() {
        assert_eq!(session_of(None), Session::SignedOut);
        assert_eq!(session_of(Some("")), Session::SignedOut);
        let good = secret::protect("token-123").unwrap();
        assert_eq!(session_of(Some(&good)), Session::SignedIn);
        for bad in ["nonsense", "plain:!!!", "dpapi:AAAA"] {
            assert_eq!(session_of(Some(bad)), Session::Unreadable, "{bad}");
        }
    }

    #[test]
    fn unreadable_token_asks_to_sign_in_again() {
        let saved = Some("network is down".to_string());
        assert_eq!(
            shown_error(Session::Unreadable, saved.clone()).as_deref(),
            Some("Please sign in again.")
        );
        // otherwise the saved message is passed through untouched
        assert_eq!(shown_error(Session::SignedIn, saved.clone()), saved);
        assert_eq!(shown_error(Session::SignedOut, None), None);
    }

    #[test]
    fn a_stale_reply_is_not_for_the_new_account() {
        let mut s = Sessions::default();
        assert_eq!(s.gen, 0);
        assert!(!s.is_current(0), "nobody is signed in yet");
        let a = s.sign_in("ta", "alice", "https://x", true);
        assert!(s.is_current(a));
        // straight to another account, without signing out
        let b = s.sign_in("tb", "bob", "https://x", false);
        assert!(b > a);
        assert!(!s.is_current(a), "a late reply or 401 of A must be dropped");
        assert!(s.is_current(b));
        let ended = s.sign_out().unwrap();
        assert_eq!((ended.handle.as_str(), ended.token.as_str()), ("bob", "tb"));
        assert!(!s.is_current(b));
        assert!(!s.is_current(s.gen), "signed out is never current");
        let c = s.sign_in("tc", "alice", "https://x", true);
        assert!(!s.is_current(a) && s.is_current(c));
    }

    #[test]
    fn an_old_thread_cannot_free_a_newer_threads_slot() {
        let slot = AtomicU64::new(1);
        slot.store(2, Ordering::SeqCst); // the next session's thread started
        release(&slot, 1);
        assert_eq!(slot.load(Ordering::SeqCst), 2);
        release(&slot, 2);
        assert_eq!(slot.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn switches_off_means_nothing_is_stored() {
        assert!(keeps_sign_in(None, None), "older installs stay signed in");
        assert!(keeps_sign_in(Some("1"), Some("1")));
        for (save, auto) in [
            (Some("0"), Some("1")),
            (Some("1"), Some("0")),
            (Some("0"), None),
            (None, Some("0")),
        ] {
            assert!(!keeps_sign_in(save, auto), "{save:?} {auto:?}");
        }
        assert_eq!(stored_token(false, "tok", |_| panic!("not wanted")), "");
        assert_eq!(stored_token(true, "tok", |_| None), "");
        assert_eq!(stored_token(true, "tok", |_| Some("x:1".into())), "x:1");
    }

    #[test]
    fn the_active_session_wins_over_the_stored_setting() {
        assert_eq!(state_of(true, None), Session::SignedIn);
        assert_eq!(state_of(true, Some("nonsense")), Session::SignedIn);
        assert_eq!(state_of(false, None), Session::SignedOut);
        assert_eq!(state_of(false, Some("nonsense")), Session::Unreadable);
        let good = secret::protect("token-123").unwrap();
        assert_eq!(state_of(false, Some(&good)), Session::SignedOut);
    }

    /// Cancel pressed while the approving poll was in flight.
    #[test]
    fn approval_after_cancel_revokes_and_does_not_sign_in() {
        let gate = PairingGate::default();
        let gen = gate.supersede(|g| g);
        gate.supersede(|_| ()); // Cancel, a restart or another sign-in
        let (mut activated, mut revoked) = (false, false);
        let r = gate.approve(gen, || activated = true, || revoked = true);
        assert!(r.is_none() && !activated && revoked);

        let gen = gate.supersede(|g| g);
        let (mut activated, mut revoked) = (false, false);
        let r = gate.approve(gen, || activated = true, || revoked = true);
        assert!(r.is_some() && activated && !revoked);
    }

    #[test]
    fn cancel_waits_for_an_approval_already_under_way() {
        let gate = std::sync::Arc::new(PairingGate::default());
        let gen = gate.supersede(|g| g);
        let events = std::sync::Arc::new(Mutex::new(Vec::new()));
        let mut cancel = None;
        gate.approve(
            gen,
            || {
                let (g, e) = (gate.clone(), events.clone());
                cancel = Some(std::thread::spawn(move || {
                    g.supersede(|_| e.lock_ok().push("cancel"));
                }));
                std::thread::sleep(Duration::from_millis(50));
                events.lock_ok().push("signed in");
            },
            || panic!("approved in time"),
        );
        cancel.unwrap().join().unwrap();
        assert_eq!(*events.lock_ok(), ["signed in", "cancel"]);
    }

    #[test]
    fn legacy_localhost_migrates_unless_signed_in() {
        assert_eq!(pick_server(None, false), DEFAULT_SERVER);
        assert_eq!(DEFAULT_SERVER, "https://playfraglink.com");
        for ip in ["http://119.42.54.86", "http://119.42.54.86/"] {
            assert_eq!(pick_server(Some(ip.into()), true), DEFAULT_SERVER);
            assert_eq!(pick_server(Some(ip.into()), false), DEFAULT_SERVER);
        }
        assert_eq!(
            pick_server(Some("http://localhost:8787".into()), false),
            DEFAULT_SERVER
        );
        assert_eq!(
            pick_server(Some("http://localhost:8787".into()), true),
            "http://localhost:8787"
        );
        assert_eq!(
            pick_server(Some("https://my.example".into()), false),
            "https://my.example"
        );
    }
}
