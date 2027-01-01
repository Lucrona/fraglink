//! Site settings: feature switches staff flip in Admin > Site settings.
//!
//! Stored in `site_settings` (only changed keys), cached in memory for 10 s and dropped on
//! every change. `GET /api/v1/features` (public, read-only) gives the website and the desktop
//! app the same view; the server enforces every switch itself (hiding UI is only cosmetic).
//!
//! | key               | default | off means                                                   |
//! |-------------------|---------|-------------------------------------------------------------|
//! | `signups`         | on      | new accounts refused (website, app, legacy form)            |
//! | `announcement`    | on      | the staff banner isn't served (site + app)                  |
//! | `connect_steam`   | on      | linking Steam (and hours import) refused                    |
//! | `connect_bnet`    | on      | linking Battle.net refused                                  |
//! | `connect_discord` | on      | linking Discord refused                                     |
//! | `friend_requests` | on      | new friend requests refused (answering old ones still works)|
//! | `public_profiles` | on      | profiles only for yourself/friends; player search off        |
//! | `maintenance`     | off     | everything but staff gets 503 maintenance (see `gate`)      |
//! | `wow_characters`| off     | WoW character cards hidden on profiles (hours still count)  |
//! | `home_stats`      | on      | the stats strip at the bottom of the home page is hidden    |
//!
//! One choice setting, kept in `site_settings.value`: `home_counts` (`c1` odometer in the
//! header, `c2` Community stats panel, `c4` stats bar under the tabs, `off`), default `off`
//! (no user counts at launch).
//!
//! Download page links, also in `site_settings.value` ([`LINKS`]): empty means the built-in
//! default. Served to everyone as `links` in `GET /api/v1/features`.

use crate::error::{ApiResult, AppError};
use crate::AppState;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// (key, default, label, help) in display order.
pub const SWITCHES: [(&str, bool, &str, &str); 10] = [
    ("signups", true, "Sign-ups open", "New accounts can be created on the website and in the app."),
    ("announcement", true, "Announcement banner", "Show the staff announcement on the website and in the app."),
    ("connect_steam", true, "Steam connect", "Players can link Steam and import their Steam hours."),
    ("connect_bnet", true, "Battle.net connect", "Players can link their Battle.net account."),
    ("connect_discord", true, "Discord connect", "Players can link their Discord account."),
    ("friend_requests", true, "Friend requests", "Players can send new friend requests. Answering ones already sent still works."),
    ("public_profiles", true, "Public profiles and search", "Profiles can be seen by anyone allowed by the player's privacy settings, and players can be searched. Off: only yourself and friends see a profile, and search is off."),
    ("home_stats", true, "Home page stats strip", "The strip of community numbers at the bottom of the home page (hours tracked, players, online)."),
    ("wow_characters", false, "Show WoW character details", "WoW character cards (name, class, level, realm) on profiles and the matching privacy switch. Off: only the WoW hours total shows; owners still see per-character results on the upload and verify pages."),
    ("maintenance", false, "Maintenance mode", "Everyone except staff sees a maintenance page and the app can't sync. Staff can still sign in and use everything."),
];

const TTL: Duration = Duration::from_secs(10);

// Cache snapshots belong to one AppState (shared by its clones), never to an
// unrelated database/app in the same process. SQLx tests each have their own DB.
#[derive(Clone, Default)]
pub(crate) struct Cache(Arc<Mutex<Option<Snapshot>>>);

struct Snapshot {
    generation: u64,
    at: Instant,
    switches: BTreeMap<String, bool>,
}

// Preserve the existing process-wide invalidation API without sharing values.
// A query racing with forget() stores the old generation and cannot rewarm a
// valid stale cache after invalidation.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn forget() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

pub fn is_key(k: &str) -> bool {
    SWITCHES.iter().any(|s| s.0 == k)
}

/// Every switch with its current value.
pub async fn all(st: &AppState) -> ApiResult<BTreeMap<String, bool>> {
    let generation = GENERATION.load(Ordering::Acquire);
    if let Some(snapshot) = st
        .feature_cache
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        if snapshot.generation == generation && snapshot.at.elapsed() < TTL {
            return Ok(snapshot.switches.clone());
        }
    }
    let rows: Vec<(String, bool)> = sqlx::query_as("SELECT key, enabled FROM site_settings")
        .fetch_all(&st.db)
        .await?;
    let mut m: BTreeMap<String, bool> = SWITCHES.iter().map(|s| (s.0.to_string(), s.1)).collect();
    for (k, v) in rows {
        if m.contains_key(&k) {
            m.insert(k, v);
        }
    }
    *st.feature_cache.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Snapshot {
        generation,
        at: Instant::now(),
        switches: m.clone(),
    });
    Ok(m)
}

/// One switch (unknown keys count as on). A database error keeps the default.
pub async fn on(st: &AppState, key: &str) -> bool {
    let default = SWITCHES
        .iter()
        .find(|s| s.0 == key)
        .map(|s| s.1)
        .unwrap_or(true);
    match all(st).await {
        Ok(m) => m.get(key).copied().unwrap_or(default),
        Err(_) => default,
    }
}

/// Err(403 feature_off) when `key` is off.
pub async fn require(st: &AppState, key: &str, message: &'static str) -> ApiResult<()> {
    if on(st, key).await {
        Ok(())
    } else {
        Err(AppError::new(StatusCode::FORBIDDEN, "feature_off", message))
    }
}

/// `GET /api/v1/features`: `{ "features": { key: bool, ... } }`. Public, cached 30 s.
pub async fn public(State(st): State<AppState>) -> ApiResult<impl IntoResponse> {
    let m = all(&st).await?;
    let l = links(&st).await;
    Ok((
        [(header::CACHE_CONTROL, "public, max-age=30")],
        Json(json!({ "features": m, "links": l })),
    ))
}

/// Admin list: every switch with label, help, default and who changed it last.
pub async fn admin_list(st: &AppState) -> ApiResult<Value> {
    let m = all(st).await?;
    let rows: Vec<(String, chrono::DateTime<chrono::Utc>, Option<String>)> = sqlx::query_as(
        "SELECT s.key, s.updated_at, u.handle FROM site_settings s LEFT JOIN users u ON u.id = s.updated_by",
    )
    .fetch_all(&st.db)
    .await?;
    let items: Vec<Value> = SWITCHES
        .iter()
        .map(|(k, d, label, help)| {
            let r = rows.iter().find(|r| r.0 == *k);
            json!({ "key": k, "enabled": m.get(*k).copied().unwrap_or(*d), "default": d,
                    "label": label, "help": help,
                    "updated_at": r.map(|r| r.1), "updated_by": r.and_then(|r| r.2.clone()) })
        })
        .collect();
    let l = links(st).await;
    let links_json: Vec<Value> = LINKS
        .iter()
        .map(|(k, label, help)| {
            let r = rows.iter().find(|r| r.0 == *k);
            json!({ "key": k, "label": label, "help": help, "value": l.get(*k).cloned().unwrap_or_default(),
                    "updated_at": r.map(|r| r.1), "updated_by": r.and_then(|r| r.2.clone()) })
        })
        .collect();
    Ok(
        json!({ "settings": items, "links": links_json, "home_counts": home_counts(st).await,
               "home_counts_options": HOME_COUNTS.iter().map(|(k, l)| json!({ "key": k, "label": l })).collect::<Vec<_>>() }),
    )
}

pub async fn set(st: &AppState, key: &str, enabled: bool, by: uuid::Uuid) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO site_settings(key, enabled, updated_by) VALUES($1, $2, $3)
         ON CONFLICT (key) DO UPDATE SET enabled = $2, updated_by = $3, updated_at = now()",
    )
    .bind(key)
    .bind(enabled)
    .bind(by)
    .execute(&st.db)
    .await?;
    forget();
    Ok(())
}

pub const HOME_COUNTS_KEY: &str = "home_counts";
pub const HOME_COUNTS: [(&str, &str); 4] = [
    (
        "c1",
        "Header counters (registered players and online now, top right)",
    ),
    ("c2", "Community stats panel (right column)"),
    ("c4", "Stats bar under the menu tabs"),
    ("off", "Off (no user counts at the top)"),
];

pub fn valid_home_counts(v: &str) -> bool {
    HOME_COUNTS.iter().any(|c| c.0 == v)
}

/// The home page user-count style (`c1`, `c2`, `c4` or `off`). Unset, errors or bad values give
/// `off`: no registered/online counts at launch unless staff turn them on.
pub async fn home_counts(st: &AppState) -> String {
    let v: Option<(Option<String>,)> =
        sqlx::query_as("SELECT value FROM site_settings WHERE key = $1")
            .bind(HOME_COUNTS_KEY)
            .fetch_optional(&st.db)
            .await
            .unwrap_or(None);
    match v.and_then(|r| r.0) {
        Some(s) if valid_home_counts(&s) => s,
        _ => "off".into(),
    }
}

pub async fn set_home_counts(st: &AppState, v: &str, by: uuid::Uuid) -> ApiResult<()> {
    if !valid_home_counts(v) {
        return Err(AppError::bad_request(
            "bad_value",
            "Pick c1, c2, c4 or off.",
        ));
    }
    sqlx::query(
        "INSERT INTO site_settings(key, enabled, value, updated_by) VALUES($1, true, $2, $3)
         ON CONFLICT (key) DO UPDATE SET value = $2, updated_by = $3, updated_at = now()",
    )
    .bind(HOME_COUNTS_KEY)
    .bind(v)
    .bind(by)
    .execute(&st.db)
    .await?;
    Ok(())
}

/// (key, label, help) of the Download page links staff can change without a deploy.
pub const LINKS: [(&str, &str, &str); 2] = [
    (
        "link_download",
        "Download button link",
        "Where the big Download button points. Leave empty to use the latest build (recommended).",
    ),
    (
        "link_discord",
        "Community chat link on the Download page",
        "The \"let us know\" link under the Download button. Leave empty for the built-in invite.",
    ),
];

pub fn is_link(k: &str) -> bool {
    LINKS.iter().any(|l| l.0 == k)
}

/// Empty (use the default) or one https link of up to 200 characters.
pub fn valid_link(v: &str) -> bool {
    v.is_empty()
        || (v.len() <= 200
            && v.starts_with("https://")
            && v.len() > "https://".len()
            && !v.chars().any(|c| {
                c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '\\')
            }))
}

/// The links that are set (empty ones are left out).
pub async fn links(st: &AppState) -> BTreeMap<String, String> {
    let keys: Vec<&str> = LINKS.iter().map(|l| l.0).collect();
    let rows: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT key, value FROM site_settings WHERE key = ANY($1)")
            .bind(&keys)
            .fetch_all(&st.db)
            .await
            .unwrap_or_default();
    rows.into_iter()
        .filter_map(|(k, v)| v.filter(|v| !v.is_empty() && valid_link(v)).map(|v| (k, v)))
        .collect()
}

pub async fn set_link(st: &AppState, key: &str, v: &str, by: uuid::Uuid) -> ApiResult<()> {
    let v = v.trim();
    if !is_link(key) {
        return Err(AppError::bad_request("unknown_setting", "No such setting."));
    }
    if !valid_link(v) {
        return Err(AppError::bad_request(
            "bad_link",
            "Use one https:// link of up to 200 characters, or leave it empty.",
        ));
    }
    sqlx::query(
        "INSERT INTO site_settings(key, enabled, value, updated_by) VALUES($1, true, $2, $3)
         ON CONFLICT (key) DO UPDATE SET value = $2, updated_by = $3, updated_at = now()",
    )
    .bind(key)
    .bind(v)
    .bind(by)
    .execute(&st.db)
    .await?;
    Ok(())
}

/// Paths that keep working in maintenance mode for everyone: health and the switches
/// themselves, signing in (so staff can get in), the banner, admin (staff-gated itself),
/// and static game data the app and site draw with.
fn open_in_maintenance(path: &str) -> bool {
    matches!(
        path,
        "/api/v1/health"
            | "/api/v1/status"
            | "/api/v1/features"
            | "/api/v1/announcement"
            | "/api/v1/auth/login"
            | "/api/v1/auth/mfa"
            | "/api/v1/form-fallback"
    ) || path.starts_with("/api/v1/admin/")
        || path.starts_with("/api/v1/hq/")
        || path.starts_with("/api/v1/games/")
        || path.starts_with("/api/v1/game-art/")
        || path.starts_with("/api/v1/art/")
        || path.starts_with("/icons/")
        || path.starts_with("/u/")
        || path == "/games"
        || path.starts_with("/games/")
}

/// Middleware: in maintenance mode, non-staff requests get 503 `maintenance`.
pub async fn gate(State(st): State<AppState>, req: Request, next: Next) -> Response {
    if !on(&st, "maintenance").await || open_in_maintenance(req.uri().path()) {
        return next.run(req).await;
    }
    let (mut parts, body) = req.into_parts();
    let staff =
        <crate::admin::Staff as axum::extract::FromRequestParts<AppState>>::from_request_parts(
            &mut parts, &st,
        )
        .await
        .is_ok();
    if staff {
        return next.run(Request::from_parts(parts, body)).await;
    }
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (header::RETRY_AFTER, "300"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Json(json!({ "error": "maintenance",
                     "message": "Fraglink is down for maintenance. Back soon." })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    #[test]
    fn maintenance_lets_staff_tools_and_sign_in_through() {
        assert!(super::open_in_maintenance("/api/v1/auth/login"));
        assert!(super::open_in_maintenance("/api/v1/admin/settings"));
        assert!(super::open_in_maintenance("/api/v1/features"));
        assert!(!super::open_in_maintenance("/api/v1/me"));
        assert!(!super::open_in_maintenance("/api/v1/ws"));
        assert!(!super::open_in_maintenance("/api/v1/sessions/upload"));
        assert!(super::is_key("maintenance") && !super::is_key("nope"));
        assert!(super::is_key("home_stats"));
        for v in ["c1", "c2", "c4", "off"] {
            assert!(super::valid_home_counts(v));
        }
        assert!(!super::valid_home_counts("c3") && !super::valid_home_counts(""));
        assert!(super::valid_link("") && super::valid_link("https://example.com/x"));
        assert!(!super::valid_link("http://example.com") && !super::valid_link("https://a b"));
        assert!(!super::valid_link("javascript:alert(1)") && !super::valid_link("https://"));
    }
}
