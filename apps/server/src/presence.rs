//! Live presence over a WebSocket (M3).
//!
//! Each signed-in client (tray, later the website) keeps one socket open at
//! `GET /api/v1/ws`. The client sends its status and current game; the server
//! stores it and pushes changes to online friends. `invisible` is stored but
//! always shown to others as `offline`. A socket that sends nothing for
//! [`IDLE_TIMEOUT_SECS`] is closed and the user goes offline, so a killed client
//! disappears within ~2.5 min (spec §7: 60 s heartbeat, 150 s sweep).

use crate::auth::{self, AuthUser};
use crate::error::{ApiResult, AppError};
use crate::friends;
use crate::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

pub const IDLE_TIMEOUT_SECS: u64 = 150;

/// Default cap on live presence sockets (about 3,500 fit a 2 GB VPS with Caddy in front).
pub const DEFAULT_MAX_SOCKETS: usize = 3500;
/// Live sockets one account may hold (PCs plus browser tabs).
pub const MAX_SOCKETS_PER_USER: usize = 32;
/// Messages one socket may have acted on in 10 seconds.
const MAX_MESSAGES_PER_10S: u32 = 120;

/// Whether the sign-in `token` still works (errors keep the socket: a database blip
/// must not sign everyone out).
async fn token_live(db: &sqlx::PgPool, token: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM auth_tokens t JOIN users u ON u.id = t.user_id
          WHERE t.id = $1 AND t.revoked_at IS NULL
            AND (t.expires_at IS NULL OR t.expires_at > now()) AND u.deleted_at IS NULL
            AND u.banned_at IS NULL AND u.age_review_at IS NULL
            AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now())))",
    )
    .bind(token)
    .fetch_one(db)
    .await
    .unwrap_or(true)
}

/// `FRAGLINK_MAX_WS`: live socket cap; past it new sockets get 503 + Retry-After so
/// clients back off instead of piling onto an overloaded box.
pub fn max_sockets() -> usize {
    static MAX: OnceLock<usize> = OnceLock::new();
    *MAX.get_or_init(|| {
        std::env::var("FRAGLINK_MAX_WS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(DEFAULT_MAX_SOCKETS)
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct PresenceView {
    /// `online`, `away` or `offline` (invisible users show as offline).
    pub status: String,
    pub game_id: Option<String>,
    pub game_name: Option<String>,
    /// Shown after the game name, e.g. the WoW realm (0.2.0-dev.12 clients).
    #[serde(default)]
    pub game_detail: Option<String>,
    pub session_started_at: Option<DateTime<Utc>>,
    /// Friends-visible custom status line. Absent when offline or unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_status: Option<String>,
    /// Last heartbeat, shown to friends as "Last seen …" while this person is offline.
    /// Hidden for invisible users (they already look offline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<DateTime<Utc>>,
    /// Optional Spotify (or other) now-playing line. Hidden while a game is showing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening_to: Option<ListeningTo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ListeningTo {
    pub track: String,
    pub artist: String,
    #[serde(default = "spotify_source")]
    pub source: String,
}

fn spotify_source() -> String {
    "spotify".into()
}

impl PresenceView {
    pub fn offline() -> Self {
        PresenceView {
            status: "offline".into(),
            ..Default::default()
        }
    }
    pub fn with_handle(self, handle: &str, started: bool) -> FriendPresence {
        FriendPresence {
            handle: handle.to_string(),
            started,
            presence: self,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FriendPresence {
    pub handle: String,
    /// True when this update means "just started playing `game_name`" (drives toasts).
    pub started: bool,
    #[serde(flatten)]
    pub presence: PresenceView,
}

/// Server → client.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Hello {
        friends: serde_json::Value,
    },
    Presence(FriendPresence),
    FriendRequest {
        handle: String,
        display_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    FriendAccepted {
        handle: String,
    },
    FriendRemoved {
        handle: String,
    },
    Pong,
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GameRef {
    pub id: String,
    /// Ignored since 0.2.0-dev.14 (the server names games); older apps still send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Unix seconds.
    pub started_at: Option<i64>,
    /// e.g. the WoW realm; optional (older clients don't send it).
    #[serde(default)]
    pub detail: Option<String>,
    /// "Show my game to my friends" is off: record the hours, show nobody (dev.14 apps).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// Client → server.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum ClientMsg {
    Presence {
        status: String,
        game: Option<GameRef>,
        /// Present on current desktop apps; omitted by the website and older apps
        /// (those leave the stored custom status alone). An empty string clears it.
        #[serde(default)]
        custom_status: Option<String>,
        /// Desktop SMTC / Spotify line. Omitted by the website and older apps.
        #[serde(default)]
        listening_to: Option<ListeningTo>,
    },
    Ping,
}

/// In-process fan-out of messages to connected sockets (one process, see decisions D19).
#[derive(Default)]
pub struct Hub {
    conns: Mutex<
        HashMap<
            Uuid,
            Vec<(
                u64,
                mpsc::UnboundedSender<ServerMsg>,
                Arc<tokio::sync::Notify>,
            )>,
        >,
    >,
    /// Live sockets authenticated with a desktop device token, keyed by user.
    device_conns: Mutex<HashMap<Uuid, Vec<u64>>>,
    /// Connection id -> the sign-in token it was opened with (see [`Hub::kick_revoked`]).
    conn_tokens: Mutex<HashMap<u64, Uuid>>,
    next: AtomicU64,
    /// Sockets accepted or being upgraded (includes ones not yet in `conns`).
    live: AtomicUsize,
}

/// Holds one socket slot; released when dropped (also when an upgrade never happens).
pub struct SocketSlot(Arc<Hub>);

impl Drop for SocketSlot {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Hub {
    /// Reserve a socket slot, or None when `max` sockets are already live.
    pub fn try_reserve(self: &Arc<Self>, max: usize) -> Option<SocketSlot> {
        if self.live.fetch_add(1, Ordering::SeqCst) >= max {
            self.live.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(SocketSlot(self.clone()))
    }
    pub fn live_sockets(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }
    fn add(
        &self,
        user: Uuid,
        tx: mpsc::UnboundedSender<ServerMsg>,
        kill: Arc<tokio::sync::Notify>,
        device: bool,
        token: Uuid,
    ) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.conn_tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, token);
        self.conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(user)
            .or_default()
            .push((id, tx, kill));
        if device {
            self.device_conns
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(user)
                .or_default()
                .push(id);
        }
        id
    }
    /// Remove a connection; returns true if it was the user's last one.
    fn remove(&self, user: Uuid, id: u64) -> bool {
        self.conn_tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        let last = {
            let mut c = self.conns.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(v) = c.get_mut(&user) {
                v.retain(|(i, _, _)| *i != id);
                if v.is_empty() {
                    c.remove(&user);
                    true
                } else {
                    false
                }
            } else {
                true
            }
        };
        let mut d = self.device_conns.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = d.get_mut(&user) {
            v.retain(|i| *i != id);
            if v.is_empty() {
                d.remove(&user);
            }
        }
        last
    }
    pub fn send(&self, user: Uuid, msg: ServerMsg) {
        if let Some(v) = self
            .conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user)
        {
            for (_, tx, _) in v {
                let _ = tx.send(msg.clone());
            }
        }
    }
    /// Drop every socket of `user` (banned, password reset): their writers end and
    /// close the sockets.
    pub fn kick(&self, user: Uuid) {
        if let Some(v) = self
            .conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user)
        {
            for (_, _, kill) in v {
                kill.notify_one();
            }
        }
    }
    /// Drop the sockets of `user` whose sign-in no longer works (signed out, revoked,
    /// password changed). The others stay connected.
    pub async fn kick_revoked(&self, db: &sqlx::PgPool, user: Uuid) {
        let ids: Vec<u64> = self
            .conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user)
            .map(|v| v.iter().map(|c| c.0).collect())
            .unwrap_or_default();
        for id in ids {
            let token = self
                .conn_tokens
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .copied();
            let Some(token) = token else { continue };
            if token_live(db, token).await {
                continue;
            }
            let conns = self.conns.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = conns.get(&user).and_then(|v| v.iter().find(|c| c.0 == id)) {
                c.2.notify_one();
            }
        }
    }
    /// Open sockets of one user.
    fn user_sockets(&self, user: Uuid) -> usize {
        self.conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user)
            .map_or(0, Vec::len)
    }
    /// Users with at least one live socket.
    pub fn online_users(&self) -> usize {
        self.conns.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
    pub fn is_online(&self, user: Uuid) -> bool {
        self.conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&user)
    }
    /// True while this user has at least one live desktop-device WebSocket.
    pub fn has_device_socket(&self, user: Uuid) -> bool {
        self.device_conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user)
            .is_some_and(|v| !v.is_empty())
    }
    pub fn connection_count(&self) -> usize {
        self.conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(Vec::len)
            .sum()
    }
}

type Row = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<DateTime<Utc>>,
    DateTime<Utc>,
    bool,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// `presence.game_name` holds the server's public name (NULL = unlisted), never a
/// client-sent one, and `game_id` the user's own (private) id.
fn to_view(r: Row) -> PresenceView {
    let (
        status,
        game_id,
        game_name,
        game_detail,
        started,
        heartbeat,
        hidden,
        custom_status,
        listen_track,
        listen_artist,
        listen_source,
    ) = r;
    let stale = (Utc::now() - heartbeat).num_seconds() > IDLE_TIMEOUT_SECS as i64;
    if status == "invisible" {
        return PresenceView::offline();
    }
    if status == "offline" || stale {
        return PresenceView {
            last_seen: Some(heartbeat),
            ..PresenceView::offline()
        };
    }
    let (game_id, game_name, game_detail, started) = match (game_id, game_name) {
        (Some(_), _) if hidden => (None, None, None, None),
        (Some(id), Some(name)) => (Some(id), Some(name), game_detail, started),
        (Some(_), None) => (
            Some(crate::names::UNLISTED_ID.to_string()),
            Some(crate::names::UNLISTED_NAME.to_string()),
            None,
            started,
        ),
        (None, _) => (None, None, None, None),
    };
    PresenceView {
        status,
        listening_to: if game_name.is_some() {
            None
        } else {
            listening_from(listen_track, listen_artist, listen_source)
        },
        game_id,
        game_name,
        game_detail,
        session_started_at: started,
        custom_status: custom_status
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        last_seen: None,
    }
}

fn listening_from(
    track: Option<String>,
    artist: Option<String>,
    source: Option<String>,
) -> Option<ListeningTo> {
    let track = track
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let artist = artist
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown artist".into());
    Some(ListeningTo {
        track,
        artist,
        source: source
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "spotify".into()),
    })
}

pub fn sanitize_listening(v: Option<ListeningTo>) -> Option<ListeningTo> {
    let v = v?;
    let track = clean(&v.track, 120);
    if track.is_empty() {
        return None;
    }
    let artist = clean(&v.artist, 120);
    Some(ListeningTo {
        track,
        artist: if artist.is_empty() {
            "Unknown artist".into()
        } else {
            artist
        },
        source: {
            let s = clean(&v.source, 24);
            if s.is_empty() {
                "spotify".into()
            } else {
                s
            }
        },
    })
}

/// Clear the current game so friends see the player as online or away, not in a game.
pub fn strip_game(v: &mut PresenceView) {
    v.game_id = None;
    v.game_name = None;
    v.game_detail = None;
    v.session_started_at = None;
}

/// Hide games on each player's hidden-games list. Uses the stored presence id, so an
/// unlisted program that was hidden is cleared even after it is shown as "a game".
pub async fn hide_hidden_games(
    st: &AppState,
    views: &mut HashMap<Uuid, PresenceView>,
) -> ApiResult<()> {
    let ids: Vec<Uuid> = views.keys().copied().collect();
    if ids.is_empty() {
        return Ok(());
    }
    let live: Vec<(Uuid, Option<String>)> =
        sqlx::query_as("SELECT user_id, game_id FROM presence WHERE user_id = ANY($1)")
            .bind(&ids)
            .fetch_all(&st.db)
            .await?;
    let hidden: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT user_id, game_id FROM hidden_games WHERE user_id = ANY($1)")
            .bind(&ids)
            .fetch_all(&st.db)
            .await?;
    for (uid, gid) in live {
        let Some(gid) = gid else { continue };
        if hidden.iter().any(|(u, h)| *u == uid && h == &gid) {
            if let Some(v) = views.get_mut(&uid) {
                strip_game(v);
            }
        }
    }
    Ok(())
}

/// What friends may see of `user` right now: hidden games are cleared.
pub async fn presence_for_others(st: &AppState, user: Uuid) -> ApiResult<PresenceView> {
    let mut one = HashMap::from([(
        user,
        visible_presence(st, user)
            .await?
            .unwrap_or_else(PresenceView::offline),
    )]);
    hide_hidden_games(st, &mut one).await?;
    Ok(one.remove(&user).unwrap_or_else(PresenceView::offline))
}

/// Clear games `viewer` may not be told about under the 18+ rule
/// ([`crate::game_flags`]). Like [`hide_hidden_games`], it goes by the stored presence id.
pub async fn hide_adult_games(
    st: &AppState,
    viewer: Option<Uuid>,
    views: &mut HashMap<Uuid, PresenceView>,
) -> ApiResult<()> {
    let ids: Vec<Uuid> = views.keys().copied().collect();
    if ids.is_empty() {
        return Ok(());
    }
    let live: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT p.user_id, p.game_id FROM presence p
         JOIN game_flags f ON f.game_id = p.game_id AND f.is_adult
         WHERE p.user_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&st.db)
    .await?;
    if live.is_empty() {
        return Ok(());
    }
    let gate = crate::game_flags::Gate::load(st, viewer, &ids).await?;
    for (uid, gid) in live {
        if gate.hides(uid, &gid) {
            if let Some(v) = views.get_mut(&uid) {
                strip_game(v);
            }
        }
    }
    Ok(())
}

/// [`presence_for_others`] as one particular viewer may see it.
pub async fn presence_for_viewer(
    st: &AppState,
    user: Uuid,
    viewer: Uuid,
) -> ApiResult<PresenceView> {
    let mut one = HashMap::from([(user, presence_for_others(st, user).await?)]);
    hide_adult_games(st, Some(viewer), &mut one).await?;
    Ok(one.remove(&user).unwrap_or_else(PresenceView::offline))
}

/// Whether the game in `user`'s presence row is an 18+ game.
async fn playing_adult(st: &AppState, user: Uuid) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM presence p
         JOIN game_flags f ON f.game_id = p.game_id AND f.is_adult WHERE p.user_id = $1)",
    )
    .bind(user)
    .fetch_one(&st.db)
    .await?)
}

/// Send `after` to every friend, each getting only what they may see. With `before`
/// (the earlier view and whether its game was 18+), friends who see no difference are
/// skipped.
async fn fan_out(
    st: &AppState,
    user: Uuid,
    handle: &str,
    before: Option<(&PresenceView, bool)>,
    after: &PresenceView,
) -> ApiResult<()> {
    let friend_ids = friends::friend_ids(st, user).await?;
    let after_adult = playing_adult(st, user).await?;
    let allowed = if after_adult || before.is_some_and(|b| b.1) {
        crate::game_flags::viewers_allowed(st, user, &friend_ids).await?
    } else {
        Vec::new()
    };
    for f in friend_ids {
        let seen = |v: &PresenceView, adult: bool| {
            let mut v = v.clone();
            if adult && !allowed.contains(&f) {
                strip_game(&mut v);
            }
            v
        };
        let now = seen(after, after_adult);
        let mut started = false;
        if let Some((view, adult)) = before {
            let was = seen(view, adult);
            if was == now {
                continue;
            }
            started = now.game_id.is_some() && now.game_id != was.game_id;
        }
        st.hub
            .send(f, ServerMsg::Presence(now.with_handle(handle, started)));
    }
    Ok(())
}

/// Push the friends-visible presence of `user` to every friend (hide/unhide, etc.).
pub async fn push_to_friends(st: &AppState, user: Uuid, handle: &str) -> ApiResult<()> {
    let p = presence_for_others(st, user).await?;
    fan_out(st, user, handle, None, &p).await
}

/// Send `user` their friends list again, for when what they may see has changed.
pub async fn resend_friends(st: &AppState, user: Uuid) -> ApiResult<()> {
    let list = friends::list(st, user).await?;
    st.hub.send(
        user,
        ServerMsg::Hello {
            friends: serde_json::to_value(list).unwrap_or_default(),
        },
    );
    Ok(())
}

/// A game's flags changed: update the friends of everyone who is in a game now.
pub async fn resend_in_game(st: &AppState) -> ApiResult<()> {
    let playing: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT u.id, u.handle FROM presence p JOIN users u ON u.id = p.user_id
         WHERE p.game_id IS NOT NULL AND p.status IN ('online', 'away')",
    )
    .fetch_all(&st.db)
    .await?;
    for (id, handle) in playing {
        push_to_friends(st, id, &handle).await?;
    }
    Ok(())
}

/// An unapproved program the user added: the name they gave it, for their own view only.
/// Staff approvals still win: an approved game is listed, not unlisted.
pub async fn apply_own_name(st: &AppState, user: Uuid, v: &mut PresenceView) -> ApiResult<()> {
    if v.game_id.as_deref() != Some(crate::names::UNLISTED_ID) {
        return Ok(());
    }
    let cached = {
        let own = st.own_names.lock().unwrap_or_else(|e| e.into_inner());
        own.get(&user).cloned()
    };
    let found = match cached {
        Some(p) => Some(p),
        None => {
            sqlx::query_as::<_, (String, String)>(
                "SELECT o.game_id, o.name FROM presence p
                 JOIN own_game_names o ON o.user_id = p.user_id AND o.game_id = p.game_id
                 WHERE p.user_id = $1",
            )
            .bind(user)
            .fetch_optional(&st.db)
            .await?
        }
    };
    if let Some((id, n)) = found {
        v.game_id = Some(id);
        v.game_name = Some(n);
    }
    Ok(())
}

/// The player's own names for `ids` (programs they added). Shown only to the owner.
pub async fn own_names_for(
    st: &AppState,
    user: Uuid,
    ids: &[String],
) -> ApiResult<HashMap<String, String>> {
    let ids: Vec<&String> = ids.iter().filter(|i| i.starts_with("exe:")).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT game_id, name FROM own_game_names WHERE user_id = $1 AND game_id = ANY($2)",
    )
    .bind(user)
    .bind(ids)
    .fetch_all(&st.db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// What friends are allowed to see of `user` right now.
pub async fn visible_presence(st: &AppState, user: Uuid) -> ApiResult<Option<PresenceView>> {
    let r: Option<Row> = sqlx::query_as("SELECT status, game_id, game_name, game_detail, session_started_at, heartbeat_at, game_hidden, custom_status, listening_track, listening_artist, listening_source FROM presence WHERE user_id = $1")
        .bind(user)
        .fetch_optional(&st.db)
        .await?;
    let v = r.map(to_view).unwrap_or_else(PresenceView::offline);
    let mut one = HashMap::from([(user, v)]);
    hide_spotify_if_disabled(st, &mut one).await?;
    Ok(one.remove(&user))
}

async fn hide_spotify_if_disabled(
    st: &AppState,
    views: &mut HashMap<Uuid, PresenceView>,
) -> ApiResult<()> {
    let ids: Vec<Uuid> = views.keys().copied().collect();
    if ids.is_empty() {
        return Ok(());
    }
    let rows: Vec<(Uuid, bool)> =
        sqlx::query_as("SELECT id, show_spotify_status FROM users WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(&st.db)
            .await?;
    for (id, show) in rows {
        if !show {
            if let Some(v) = views.get_mut(&id) {
                v.listening_to = None;
            }
        }
    }
    Ok(())
}

pub async fn visible_presence_many(
    st: &AppState,
    users: &[Uuid],
) -> ApiResult<HashMap<Uuid, PresenceView>> {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(Uuid, String, Option<String>, Option<String>, Option<String>, Option<DateTime<Utc>>, DateTime<Utc>, bool, Option<String>, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT user_id, status, game_id, game_name, game_detail, session_started_at, heartbeat_at, game_hidden, custom_status, listening_track, listening_artist, listening_source FROM presence WHERE user_id = ANY($1)",
    )
    .bind(users)
    .fetch_all(&st.db)
    .await?;
    let mut m: HashMap<Uuid, PresenceView> = users
        .iter()
        .map(|u| (*u, PresenceView::offline()))
        .collect();
    for (u, s, gid, gname, gdetail, started, hb, hidden, custom, track, artist, source) in rows {
        m.insert(
            u,
            to_view((
                s, gid, gname, gdetail, started, hb, hidden, custom, track, artist, source,
            )),
        );
    }
    hide_spotify_if_disabled(st, &mut m).await?;
    Ok(m)
}

pub(crate) fn clean(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Live sessions shorter than this aren't kept.
pub const MIN_LIVE_SECS: i64 = 30;
/// A session that lost its connection ends this long after the last heartbeat
/// (clients ping every 30 s).
pub(crate) const HEARTBEAT_GRACE_SECS: i64 = 45;
/// Same cap as uploaded sessions had (the sessions table checks it).
const MAX_SESSION_SECS: i64 = 24 * 3600;

/// When a session that was last confirmed at `heartbeat` ends if it ends `now`.
fn session_end(now: DateTime<Utc>, heartbeat: DateTime<Utc>) -> DateTime<Utc> {
    now.min(heartbeat + chrono::Duration::seconds(HEARTBEAT_GRACE_SECS))
}

/// Keep `start..end` of play the server watched live (split into <= 24 h rows).
///
/// Live hours: while it runs, the session already counts through the `play_sessions` view
/// (presence's open session). The rows are written and presence's `session_started_at`
/// cleared in one transaction, so no query ever sees the time twice (or not at all).
pub async fn record_live_session(
    st: &AppState,
    user: Uuid,
    game_id: &str,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> ApiResult<()> {
    let keep = (end - start).num_seconds() >= MIN_LIVE_SECS;
    let game_id = &crate::names::list_id_for_exe(st, game_id);
    let game_id = &crate::names::resolve_alias(st, game_id).await?;
    if keep {
        crate::names::ensure_game_row(st, game_id).await?;
    }
    let mut tx = st.db.begin().await?;
    let mut from = start;
    while keep && from < end {
        let to = end.min(from + chrono::Duration::seconds(MAX_SESSION_SECS));
        sqlx::query(
            "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s, source)
             VALUES($1, $2, $3, $4, $5, $6, 'live')",
        )
        .bind(Uuid::new_v4())
        .bind(user)
        .bind(game_id)
        .bind(from)
        .bind(to)
        .bind((to - from).num_seconds() as i32)
        .execute(&mut *tx)
        .await?;
        from = to;
    }
    sqlx::query(
        "UPDATE presence SET session_started_at = NULL WHERE user_id = $1 AND session_started_at = $2",
    )
    .bind(user)
    .bind(start)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Store a new presence and push it to online friends if what they see changed.
///
/// Hours (0.2.0-dev.14): the only time recorded is what the server observes here.
/// A game counts from the first presence update that names it until the update
/// that drops or changes it, the user goes offline, or the connection is lost
/// (then until the last heartbeat). The game id is the client's; its name is the
/// server's own ([`crate::names`]).
pub async fn set(
    st: &AppState,
    user: Uuid,
    handle: &str,
    status: &str,
    game: Option<GameRef>,
) -> ApiResult<()> {
    set_from(st, user, handle, status, Some(game)).await
}

/// Game starts allowed per user: 6 a minute and 30 an hour. Over that, the new game is
/// ignored (the previous session still ends, so nothing is over-counted) and logged.
const SWITCHES_PER_MIN: usize = 6;
const SWITCHES_PER_HOUR: usize = 30;

fn switch_allowed(st: &AppState, user: Uuid) -> bool {
    let min = st.rate_limit(
        format!("game-switch-min:{user}"),
        SWITCHES_PER_MIN,
        Duration::from_secs(60),
    );
    let hour = min.is_ok()
        && st
            .rate_limit(
                format!("game-switch-hour:{user}"),
                SWITCHES_PER_HOUR,
                Duration::from_secs(3600),
            )
            .is_ok();
    if !hour {
        tracing::warn!("presence: {user} switched games too often; ignoring the new game");
    }
    hour
}

/// `game`: `Some(..)` sets the game (desktop app); `None` keeps whatever game is running
/// (website and other sign-ins may only change the status).
pub async fn set_from(
    st: &AppState,
    user: Uuid,
    handle: &str,
    status: &str,
    game: Option<Option<GameRef>>,
) -> ApiResult<()> {
    set_from_with(st, user, handle, status, game, None, None).await
}

/// `custom_status`: `None` keeps whatever is stored; `Some(None)` clears it;
/// `Some(Some(text))` stores the sanitised line (max 60 characters).
pub async fn set_from_with(
    st: &AppState,
    user: Uuid,
    handle: &str,
    status: &str,
    game: Option<Option<GameRef>>,
    custom_status: Option<Option<String>>,
    listening_to: Option<Option<ListeningTo>>,
) -> ApiResult<()> {
    let keep_game = game.is_none();
    let game = game.flatten();
    let mut status = match status {
        "online" | "away" | "invisible" | "offline" => status,
        _ => "online",
    };
    let own_name = game
        .as_ref()
        .and_then(|g| g.name.as_deref())
        .map(|n| clean(n, 80))
        .filter(|n| !n.trim().is_empty());
    let game = game.filter(|_| status != "offline").and_then(|g| {
        let id = crate::names::canonical_id(user, &clean(&g.id, 120))?;
        let detail = g
            .detail
            .as_deref()
            .map(|d| clean(d, 64))
            .filter(|d| !d.is_empty());
        Some((id, detail, g.hidden))
    });
    // a retired game's program now counts for its successor
    let game = match game {
        Some((id, d, h)) => {
            let id = crate::names::list_id_for_exe(st, &id);
            Some((crate::retire::effective_id(st, &id).await?, d, h))
        }
        None => None,
    };
    let now = Utc::now();
    let before = presence_for_others(st, user).await?;
    let before_adult = playing_adult(st, user).await?;
    let prev: Option<(
        Option<String>,
        Option<DateTime<Utc>>,
        DateTime<Utc>,
        bool,
        String,
    )> = sqlx::query_as(
        "SELECT game_id, session_started_at, heartbeat_at, game_hidden, status FROM presence WHERE user_id = $1",
    )
    .bind(user)
    .fetch_optional(&st.db)
    .await?;
    let (prev_game, prev_start, prev_hb, prev_hidden, prev_status) = match prev {
        Some((Some(g), Some(s), hb, h, stt)) => (Some(g), Some(s), hb, h, stt),
        Some((_, _, hb, _, stt)) => (None, None, hb, false, stt),
        None => (None, None, now, false, String::new()),
    };
    // Disconnect and explicit offline must not turn Invisible into a last-seen timestamp.
    if status == "offline" && prev_status == "invisible" {
        status = "invisible";
    }
    let live = (now - prev_hb).num_seconds() <= IDLE_TIMEOUT_SECS as i64;
    let game = if keep_game {
        // status-only update: the running game (if any) carries on unchanged
        prev_game
            .clone()
            .filter(|_| live && status != "offline")
            .map(|g| (g, None, prev_hidden))
    } else if game
        .as_ref()
        .is_some_and(|g| prev_game.as_deref() != Some(g.0.as_str()))
        && !switch_allowed(st, user)
    {
        None
    } else {
        game
    };
    let new_id = game.as_ref().map(|g| g.0.clone());
    if !keep_game {
        let save = {
            let mut own = st.own_names.lock().unwrap_or_else(|e| e.into_inner());
            match (&new_id, own_name) {
                (Some(id), Some(n)) if id.starts_with("exe:") => {
                    let pair = (id.clone(), n);
                    let changed = own.get(&user) != Some(&pair);
                    own.insert(user, pair.clone());
                    changed.then_some(pair)
                }
                _ => {
                    own.remove(&user);
                    None
                }
            }
        };
        // Only when it changes (not every heartbeat); kept across restarts.
        if let Some((id, n)) = save {
            sqlx::query(
                "INSERT INTO own_game_names(user_id, game_id, name) VALUES($1, $2, $3)
                 ON CONFLICT (user_id, game_id) DO UPDATE SET name = EXCLUDED.name, updated_at = now()
                 WHERE own_game_names.name IS DISTINCT FROM EXCLUDED.name",
            )
            .bind(user)
            .bind(&id)
            .bind(&n)
            .execute(&st.db)
            .await?;
        }
    }
    let continuing = live && prev_game.is_some() && prev_game == new_id;
    if let (Some(pg), Some(ps), false) = (&prev_game, prev_start, continuing) {
        record_live_session(st, user, pg, ps, session_end(now, prev_hb)).await?;
    }
    let started_at = match (&new_id, continuing) {
        (Some(_), true) => prev_start,
        (Some(_), false) => Some(now),
        (None, _) => None,
    };
    // Live hours: the open session counts in totals (which join `games`) from the start.
    if let (Some(id), false) = (&new_id, continuing) {
        let id = crate::names::resolve_alias(st, id).await?;
        // ids nobody knows yet are queued in Game approvals only once a session is kept
        let known = crate::names::list_name(st, &id).is_some()
            || ["steam:", "exe:", "manual:"]
                .iter()
                .any(|p| id.starts_with(p));
        if known {
            crate::names::ensure_game_row(st, &id).await?;
        }
    }
    let public = match &new_id {
        Some(id) => {
            let n = crate::names::public_name(st, id).await?;
            if n.is_none() {
                crate::names::lookup_steam_name(st, id);
            }
            n
        }
        None => None,
    };
    let set_custom = custom_status.is_some();
    let custom_val = custom_status
        .flatten()
        .map(|s| clean(&s, 60))
        .filter(|s| !s.is_empty());
    sqlx::query(
        "INSERT INTO presence(user_id, status, game_id, game_name, session_started_at, game_detail, game_hidden, custom_status, listening_track, listening_artist, listening_source, heartbeat_at, updated_at)
         VALUES($1, $2, $3, $4, $5, $6, $7, $8, $13, $14, $15, now(), now())
         ON CONFLICT (user_id) DO UPDATE SET status = excluded.status, game_id = excluded.game_id,
             game_name = excluded.game_name, session_started_at = excluded.session_started_at,
             game_detail = excluded.game_detail, game_hidden = excluded.game_hidden,
             custom_status = CASE WHEN $9 THEN excluded.custom_status ELSE presence.custom_status END,
             listening_track = CASE WHEN $10 THEN excluded.listening_track ELSE presence.listening_track END,
             listening_artist = CASE WHEN $11 THEN excluded.listening_artist ELSE presence.listening_artist END,
             listening_source = CASE WHEN $12 THEN excluded.listening_source ELSE presence.listening_source END,
             heartbeat_at = now(), updated_at = now()",
    )
    .bind(user)
    .bind(status)
    .bind(&new_id)
    .bind(&public)
    .bind(started_at)
    // WoW realm (game_detail) is ignored for now: detection wasn't reliable (dev.18)
    .bind(None::<String>)
    .bind(game.as_ref().is_some_and(|g| g.2))
    .bind(&custom_val)
    .bind(set_custom)
    .bind(listening_to.is_some())
    .bind(listening_to.is_some())
    .bind(listening_to.is_some())
    .bind(listening_to.as_ref().and_then(|v| v.as_ref()).map(|l| l.track.clone()))
    .bind(listening_to.as_ref().and_then(|v| v.as_ref()).map(|l| l.artist.clone()))
    .bind(listening_to.as_ref().and_then(|v| v.as_ref()).map(|l| l.source.clone()))
    .execute(&st.db)
    .await?;
    let after = presence_for_others(st, user).await?;
    if after != before {
        fan_out(st, user, handle, Some((&before, before_adult)), &after).await?;
    }
    Ok(())
}

async fn heartbeat(st: &AppState, user: Uuid) -> ApiResult<()> {
    sqlx::query("UPDATE presence SET heartbeat_at = now() WHERE user_id = $1")
        .bind(user)
        .execute(&st.db)
        .await?;
    Ok(())
}

/// At startup nobody is connected yet: keep the sessions that were open (up to
/// their last heartbeat) and mark everyone offline.
pub async fn reset_all(st: &AppState) -> ApiResult<()> {
    let open: Vec<(Uuid, String, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT user_id, game_id, session_started_at, heartbeat_at FROM presence
         WHERE game_id IS NOT NULL AND session_started_at IS NOT NULL",
    )
    .fetch_all(&st.db)
    .await?;
    let now = Utc::now();
    for (user, game, start, hb) in open {
        if let Err(e) = record_live_session(st, user, &game, start, session_end(now, hb)).await {
            tracing::warn!("keeping open session of {user} failed: {}", e.message);
        }
    }
    sqlx::query("UPDATE presence SET status = 'offline', game_id = NULL, game_name = NULL, game_detail = NULL, session_started_at = NULL, game_hidden = false WHERE status <> 'offline' OR game_id IS NOT NULL")
        .execute(&st.db)
        .await?;
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct WsAuth {
    /// Browser WebSockets can't set Authorization headers, so the website passes
    /// the same bearer token as `?token=`. Desktop still uses the header.
    token: Option<String>,
}

async fn auth_for_ws(st: &AppState, headers: &HeaderMap, q: &WsAuth) -> Result<AuthUser, AppError> {
    let from_header = auth::bearer_or_cookie_headers(headers);
    let (token, via_cookie) = match (
        q.token.as_deref().map(str::trim).filter(|t| !t.is_empty()),
        from_header,
    ) {
        (Some(t), _) => (t.to_string(), false),
        (None, Some(x)) => x,
        (None, None) => return Err(AppError::unauthorized()),
    };
    let (user, token_id, kind) = auth::user_for_token(st, &token, auth::desktop_version(headers))
        .await?
        .ok_or_else(AppError::unauthorized)?;
    Ok(AuthUser {
        user,
        token_id,
        kind,
        via_cookie,
    })
}

pub async fn ws_handler(
    State(st): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<WsAuth>,
    ws: WebSocketUpgrade,
) -> Response {
    let a = match auth_for_ws(&st, &headers, &q).await {
        Ok(a) => a,
        Err(e) => return e.into_response(),
    };
    // Browsers send cookies with a WebSocket from any page on the same site, so a
    // cookie sign-in only counts from our own origin (the app sends a bearer header).
    if a.via_cookie
        && (!headers.contains_key(axum::http::header::ORIGIN)
            || crate::api::same_origin(&headers, &st).is_err())
    {
        return AppError::new(
            axum::http::StatusCode::FORBIDDEN,
            "bad_origin",
            "Request came from another site.",
        )
        .into_response();
    }
    if st.hub.user_sockets(a.user.id) >= MAX_SOCKETS_PER_USER {
        return AppError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Too many open connections. Close some Fraglink tabs or apps.",
        )
        .into_response();
    }
    let Some(slot) = st.hub.try_reserve(max_sockets()) else {
        tracing::warn!(
            "presence: {} sockets live, refusing new ones (503)",
            st.hub.live_sockets()
        );
        return AppError::overloaded().into_response();
    };
    ws.max_message_size(16 * 1024)
        .max_frame_size(16 * 1024)
        .on_upgrade(move |socket| async move {
            let _slot = slot;
            connection(st, a, socket).await
        })
}

async fn connection(st: AppState, a: AuthUser, socket: WebSocket) {
    let user = a.user.id;
    let handle = a.user.handle.clone();
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerMsg>();
    let kill = Arc::new(tokio::sync::Notify::new());
    let conn_id = st.hub.add(
        user,
        tx.clone(),
        kill.clone(),
        a.kind == "device",
        a.token_id,
    );
    // messages in the current 10 s, and when the sign-in was last re-checked
    let (mut window, mut in_window) = (std::time::Instant::now(), 0u32);
    let mut checked = std::time::Instant::now();

    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            let Ok(text) = serde_json::to_string(&m) else {
                continue;
            };
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    if let Ok(l) = friends::list(&st, user).await {
        let _ = tx.send(ServerMsg::Hello {
            friends: serde_json::to_value(l).unwrap_or_default(),
        });
    }

    loop {
        let next = tokio::select! {
            n = tokio::time::timeout(
                Duration::from_secs(st.cfg.presence_idle_secs),
                stream.next(),
            ) => n,
            _ = kill.notified() => break, // signed out by staff
        };
        let msg = match next {
            Ok(Some(Ok(m))) => m,
            _ => break, // timeout, error or closed
        };
        // sign-ins also end without a kick (expiry, staff tools)
        if checked.elapsed() >= Duration::from_secs(60) {
            if !token_live(&st.db, a.token_id).await {
                break;
            }
            checked = std::time::Instant::now();
        }
        if window.elapsed() >= Duration::from_secs(10) {
            (window, in_window) = (std::time::Instant::now(), 0);
        }
        in_window += 1;
        // far above what the app or website sends; the excess does no database work
        if in_window > MAX_MESSAGES_PER_10S && !matches!(msg, Message::Close(_)) {
            continue;
        }
        match msg {
            Message::Text(t) => match serde_json::from_str::<ClientMsg>(&t) {
                Ok(ClientMsg::Presence {
                    status,
                    game,
                    custom_status,
                    listening_to,
                }) => {
                    // Only the desktop app reports games; the website (and any other
                    // sign-in) can change the status, and its game field is ignored.
                    let game = (a.kind == "device").then_some(game);
                    // Desktop always sends custom_status (empty string clears it). Older
                    // apps and the website omit the field, so we leave the stored line.
                    let custom = if a.kind == "device" {
                        custom_status.map(|s| {
                            let t = clean(&s, 60);
                            if t.is_empty() {
                                None
                            } else {
                                Some(t)
                            }
                        })
                    } else {
                        None
                    };
                    let listening = if a.kind == "device" {
                        listening_to.map(|v| sanitize_listening(Some(v)))
                    } else {
                        None
                    };
                    if let Err(e) =
                        set_from_with(&st, user, &handle, &status, game, custom, listening).await
                    {
                        tracing::warn!("presence set failed: {}", e.message);
                    }
                }
                Ok(ClientMsg::Ping) => {
                    let _ = heartbeat(&st, user).await;
                    let _ = tx.send(ServerMsg::Pong);
                }
                Err(_) => {
                    let _ = tx.send(ServerMsg::Error {
                        message: "unknown message".into(),
                    });
                }
            },
            Message::Ping(_) | Message::Pong(_) => {
                let _ = heartbeat(&st, user).await;
            }
            Message::Close(_) => break,
            Message::Binary(_) => {}
        }
    }

    drop(tx);
    let last = st.hub.remove(user, conn_id);
    writer.abort();
    if last {
        if let Err(e) = set(&st, user, &handle, "offline", None).await {
            tracing::warn!("presence offline failed: {}", e.message);
        }
    }
}
