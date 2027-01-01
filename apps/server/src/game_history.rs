//! Catalogue change history for Admin > Games and the public /games page.
//!
//! Every staff or system edit to the games list (name, detection, icons, merges,
//! Steam sync, the daily list refresh) is written here in the same database
//! transaction as the edit. A failed edit therefore writes no history, and the
//! history insert cannot change hours, sessions, uploads or merge behaviour.
//!
//! Public /games "Recent updates" shows only public-safe rows (added, renamed,
//! icon, manual, and sync summaries of those) that have not been hidden.

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::{
    admin::{self, Role, Staff},
    error::{ApiResult, AppError},
    game_overrides::GameOverride,
    names::UNLISTED_TITLE,
    AppState,
};

pub const PAGE: i64 = 50;
pub const PUBLIC_UPDATES: i64 = 5;

/// One history row waiting to be inserted on the current transaction.
pub struct New {
    pub actor_kind: &'static str,
    pub actor_id: Option<Uuid>,
    pub actor_label: String,
    pub action: &'static str,
    pub game_id: Option<String>,
    pub game_name: Option<String>,
    pub summary: String,
    pub diff: Option<Value>,
    pub public: bool,
    pub list_updated: Option<String>,
}

impl New {
    pub fn admin(s: &Staff, action: &'static str, summary: impl Into<String>) -> Self {
        Self {
            actor_kind: "admin",
            actor_id: Some(s.user.id),
            actor_label: s.user.handle.clone(),
            action,
            game_id: None,
            game_name: None,
            summary: clip(summary.into(), 300),
            diff: None,
            public: is_public_action(action),
            list_updated: None,
        }
    }

    pub fn system(label: &str, action: &'static str, summary: impl Into<String>) -> Self {
        Self {
            actor_kind: "system",
            actor_id: None,
            actor_label: label.to_string(),
            action,
            game_id: None,
            game_name: None,
            summary: clip(summary.into(), 300),
            diff: None,
            public: is_public_action(action),
            list_updated: None,
        }
    }

    pub fn game(mut self, id: impl Into<String>, name: Option<String>) -> Self {
        self.game_id = Some(id.into());
        self.game_name = name.filter(|n| !n.is_empty());
        self
    }

    pub fn diff(mut self, diff: Value) -> Self {
        self.diff = Some(diff);
        self
    }

    pub fn public(mut self, yes: bool) -> Self {
        self.public = yes;
        self
    }

    pub fn list_updated(mut self, v: impl Into<String>) -> Self {
        self.list_updated = Some(v.into());
        self
    }
}

pub fn is_public_action(action: &str) -> bool {
    matches!(action, "added" | "renamed" | "icon" | "manual")
}

pub fn list_updated(st: &AppState) -> Option<String> {
    st.games
        .current()
        .map(|b| b.updated)
        .filter(|s| !s.is_empty())
}

fn clip(s: String, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        s
    } else {
        s.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
    }
}

/// Write one history row on the same transaction as the catalogue edit.
pub async fn insert(tx: &mut Transaction<'_, Postgres>, st: &AppState, e: New) -> ApiResult<i64> {
    Ok(insert_sql(tx, st, e).await?)
}

pub async fn insert_sql(
    tx: &mut Transaction<'_, Postgres>,
    st: &AppState,
    e: New,
) -> Result<i64, sqlx::Error> {
    let e = with_name(st, e).await;
    let list = e_list(&e, st);
    sqlx::query_scalar(
        "INSERT INTO game_catalogue_history
            (actor_kind, actor_id, actor_label, action, game_id, game_name, summary, diff, public, list_updated)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING id",
    )
    .bind(e.actor_kind)
    .bind(e.actor_id)
    .bind(&e.actor_label)
    .bind(e.action)
    .bind(&e.game_id)
    .bind(&e.game_name)
    .bind(&e.summary)
    .bind(&e.diff)
    .bind(e.public)
    .bind(&list)
    .fetch_one(&mut **tx)
    .await
}

/// Put the game's shown name in for its raw id, in the summary as well
/// ("Updated icon for steam:4705510" -> "Updated icon for Happy Wheels").
pub fn named_summary(summary: &str, id: &str, name: &str) -> String {
    if id.is_empty() || name.is_empty() || name == UNLISTED_TITLE {
        return summary.to_string();
    }
    // whole ids only ("cs" must not touch "icons"), and keep within the 300-char limit
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | ':' | '-' | '.');
    let mut out = String::with_capacity(summary.len());
    let mut rest = summary;
    while let Some(i) = rest.find(id) {
        let before = rest[..i].chars().next_back();
        let after = rest[i + id.len()..].chars().next();
        let bounded_after = match after {
            None => true,
            // a trailing full stop ends the sentence, it isn't part of the id
            Some('.') => rest[i + id.len() + 1..]
                .chars()
                .next()
                .is_none_or(|c| !part(c)),
            Some(c) => !part(c),
        };
        out.push_str(&rest[..i]);
        if before.is_none_or(|c| !part(c)) && bounded_after {
            out.push_str(name);
        } else {
            out.push_str(id);
        }
        rest = &rest[i + id.len()..];
    }
    out.push_str(rest);
    if out.chars().count() > 300 {
        return summary.to_string();
    }
    out
}

/// A row recorded with a game id but no name gets the game's public name.
async fn with_name(st: &AppState, mut e: New) -> New {
    if e.game_name.is_none() {
        if let Some(id) = e.game_id.clone() {
            if let Ok(Some(n)) = crate::names::public_name(st, &id).await {
                if !n.is_empty() && n != UNLISTED_TITLE {
                    e.summary = named_summary(&e.summary, &id, &n);
                    e.game_name = Some(n);
                }
            }
        }
    }
    e
}

/// Read-time fill for rows stored without a name (nothing is rewritten).
async fn fill_names(st: &AppState, rows: &mut [HistRow]) {
    let ids: Vec<String> = rows
        .iter()
        .filter(|r| r.6.is_none())
        .filter_map(|r| r.5.clone())
        .collect();
    if ids.is_empty() {
        return;
    }
    let Ok(names) = crate::names::public_names(st, &ids).await else {
        return;
    };
    for r in rows.iter_mut().filter(|r| r.6.is_none()) {
        let Some(id) = r.5.clone() else { continue };
        if let Some(n) = names
            .get(&id)
            .filter(|n| !n.is_empty() && **n != UNLISTED_TITLE)
        {
            r.7 = named_summary(&r.7, &id, n);
            r.6 = Some(n.clone());
        }
    }
}

fn e_list(e: &New, st: &AppState) -> Option<String> {
    e.list_updated.clone().or_else(|| list_updated(st))
}

/// Field-level `{ field: { old, new } }` for the values that actually changed.
pub fn fields_changed(pairs: &[(&str, Value, Value)]) -> Option<Value> {
    let mut m = serde_json::Map::new();
    for (k, old, new) in pairs {
        if old != new {
            m.insert(k.to_string(), json!({ "old": old, "new": new }));
        }
    }
    if m.is_empty() {
        None
    } else {
        Some(Value::Object(m))
    }
}

pub fn ov_name(o: Option<&GameOverride>) -> Value {
    json!(o.and_then(|x| x.name.clone()))
}
pub fn ov_hidden(o: Option<&GameOverride>) -> Value {
    json!(o.map(|x| x.hidden).unwrap_or(false))
}
pub fn ov_exes(o: Option<&GameOverride>) -> Value {
    json!(o.map(|x| x.extra_exes.clone()).unwrap_or_default())
}
pub fn ov_aliases(o: Option<&GameOverride>) -> Value {
    json!(o.map(|x| x.aliases.clone()).unwrap_or_default())
}
pub fn ov_hints(o: Option<&GameOverride>) -> Value {
    json!(o.map(|x| x.path_hints.clone()).unwrap_or_default())
}
pub fn ov_listing(o: Option<&GameOverride>) -> Value {
    json!(o.map(|x| x.listing().as_str()).unwrap_or("auto"))
}

/// Pick the action and one-line summary for a staff game-edit (overrides).
pub fn edit_kind(diff: &Value, name: &str) -> (&'static str, String, bool) {
    let keys: Vec<&str> = diff
        .as_object()
        .map(|m| m.keys().map(|k| k.as_str()).collect())
        .unwrap_or_default();
    if keys == ["hidden"] {
        let hid = diff["hidden"]["new"].as_bool().unwrap_or(false);
        return if hid {
            ("hidden", format!("Hid {name}"), false)
        } else {
            ("unhidden", format!("Unhid {name}"), false)
        };
    }
    if keys == ["name"] {
        let old = display(&diff["name"]["old"]);
        let new = display(&diff["name"]["new"]);
        return ("renamed", format!("Renamed {old} to {new}"), true);
    }
    let mut bits: Vec<String> = Vec::new();
    for k in [
        "name",
        "hidden",
        "extra_exes",
        "aliases",
        "path_hints",
        "steam_appid",
        "icon_pref",
        "art_pref",
        "catalogue_listing",
        "lifecycle",
        "art",
    ] {
        if diff.get(k).is_some() {
            bits.push(
                match k {
                    "name" => "name",
                    "hidden" => "visibility",
                    "extra_exes" => "exe signatures",
                    "aliases" => "aliases",
                    "path_hints" => "folder signatures",
                    "steam_appid" => "Steam app id",
                    "icon_pref" => "icon source",
                    "art_pref" => "art source",
                    "catalogue_listing" => "Games page listing",
                    "lifecycle" => "status",
                    "art" => "art",
                    _ => k,
                }
                .into(),
            );
        }
    }
    let what = if bits.is_empty() {
        "details".into()
    } else {
        bits.join(", ")
    };
    let public = diff.get("name").is_some();
    let summary = if let Some(n) = diff.get("name") {
        format!(
            "Renamed {} to {} and edited {what}",
            display(&n["old"]),
            display(&n["new"])
        )
    } else {
        format!("Edited {what} on {name}")
    };
    ("edited", summary, public)
}

fn display(v: &Value) -> String {
    match v {
        Value::Null => "(none)".into(),
        Value::String(s) if s.is_empty() => "(none)".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(a) => {
            if a.is_empty() {
                "(none)".into()
            } else {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
        other => other.to_string(),
    }
}

pub fn game_label(id: &str, name: Option<&str>) -> String {
    name.filter(|n| !n.is_empty() && *n != UNLISTED_TITLE)
        .map(|n| n.to_string())
        .unwrap_or_else(|| id.to_string())
}

/// One summary row plus per-game added/renamed (public) and other list changes (admin-only).
pub async fn record_list_sync(
    tx: &mut Transaction<'_, Postgres>,
    st: &AppState,
    changes: &[(String, &str, Value, Value)],
    updated: &str,
) -> Result<(), sqlx::Error> {
    let count = |k: &str| changes.iter().filter(|c| c.1 == k).count();
    let added = count("new") + count("back");
    let renamed = count("renamed");
    let exes = count("exes");
    let removed = count("removed");
    let mut bits = Vec::new();
    if added > 0 {
        bits.push(format!(
            "{added} game{} added",
            if added == 1 { "" } else { "s" }
        ));
    }
    if renamed > 0 {
        bits.push(format!("{renamed} renamed"));
    }
    if exes > 0 {
        bits.push(format!(
            "{exes} exe change{}",
            if exes == 1 { "" } else { "s" }
        ));
    }
    if removed > 0 {
        bits.push(format!("{removed} removed"));
    }
    let summary = if bits.is_empty() {
        "Games list refreshed".into()
    } else {
        format!("Games list: {}", bits.join(", "))
    };
    insert_sql(
        tx,
        st,
        New::system("system: games list", "list_sync", summary)
            .diff(json!({
                "added": added, "renamed": renamed, "exes": exes, "removed": removed, "list_updated": updated,
            }))
            .public(added + renamed > 0)
            .list_updated(updated),
    )
    .await?;
    for (id, kind, before, after) in changes {
        let name = after
            .get("name")
            .and_then(|v| v.as_str())
            .or_else(|| before.get("name").and_then(|v| v.as_str()))
            .unwrap_or(id.as_str())
            .to_string();
        let (action, summary, public) = match *kind {
            "new" | "back" => ("added", format!("Added {name}"), true),
            "renamed" => (
                "renamed",
                format!(
                    "Renamed {} to {}",
                    before.get("name").and_then(|v| v.as_str()).unwrap_or(id),
                    after.get("name").and_then(|v| v.as_str()).unwrap_or(id)
                ),
                true,
            ),
            "exes" => (
                "edited",
                format!("Updated exe signatures for {name}"),
                false,
            ),
            "removed" => (
                "removed",
                format!("Removed {name} from the games list"),
                false,
            ),
            _ => continue,
        };
        insert_sql(
            tx,
            st,
            New::system("system: games list", action, summary)
                .game(id, Some(name))
                .diff(json!({ "kind": kind, "before": before, "after": after }))
                .public(public)
                .list_updated(updated),
        )
        .await?;
    }
    Ok(())
}

// ------------------------------------------------------------------ routes

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/games/catalogue", get(catalogue))
        .route("/api/v1/games/count", get(catalogue_count))
        .route("/api/v1/games/updates", get(public_updates))
}

/// In-memory copy of the unfiltered public catalogue response.
#[derive(Clone)]
pub struct CatalogueCache {
    pub at: Instant,
    pub etag: String,
    pub json: Arc<Vec<u8>>,
    pub gz: Option<Arc<Vec<u8>>>,
    pub total: i64,
}

const CATALOGUE_TTL: Duration = Duration::from_secs(300);
const CATALOGUE_CACHE_CONTROL: &str = "public, max-age=300";

fn cache_fresh(at: Instant) -> bool {
    at.elapsed() < CATALOGUE_TTL
}

fn cached_catalogue(st: &AppState) -> Option<CatalogueCache> {
    st.catalogue_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|c| cache_fresh(c.at))
        .cloned()
}

fn cached_count(st: &AppState) -> Option<i64> {
    if let Some(c) = cached_catalogue(st) {
        return Some(c.total);
    }
    st.catalogue_count
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|(t, _)| cache_fresh(*t))
        .map(|(_, n)| *n)
}

fn catalogue_generation(st: &AppState) -> u64 {
    st.catalogue_gen.load(Ordering::Acquire)
}

fn remember_count(st: &AppState, started_gen: u64, n: i64) {
    let _cache = st.catalogue_cache.lock().unwrap_or_else(|e| e.into_inner());
    if catalogue_generation(st) != started_gen {
        return;
    }
    *st.catalogue_count.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), n));
}

/// Drop the built catalogue response so the next request rebuilds it.
/// Bumps the generation first so a rebuild that started earlier cannot store
/// its stale result after this returns. Also drops the signed-out home cache
/// (it includes `game_count`) and the Games tab cache (it names games from the
/// public list).
pub fn invalidate_catalogue(st: &AppState) {
    let mut cache = st.catalogue_cache.lock().unwrap_or_else(|e| e.into_inner());
    st.catalogue_gen.fetch_add(1, Ordering::AcqRel);
    *cache = None;
    *st.catalogue_count.lock().unwrap_or_else(|e| e.into_inner()) = None;
    crate::home::invalidate_public(st);
    *st.games_tab.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Keep a public response built from catalogue data (signed-out home, Games tab)
/// only if nothing was invalidated since `started_gen` was read.
pub fn store_public_if_current(
    st: &AppState,
    slot: &std::sync::Mutex<Option<(Instant, Value)>>,
    started_gen: u64,
    v: &Value,
) -> bool {
    // Held across the store, so an invalidation cannot slip in between.
    let _cache = st.catalogue_cache.lock().unwrap_or_else(|e| e.into_inner());
    if catalogue_generation(st) != started_gen {
        return false;
    }
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v.clone()));
    true
}

/// How often the server looks for edits made by another process.
const EXTERNAL_EDIT_POLL: Duration = Duration::from_secs(5);

/// Called after a command-line edit: the running server cannot see this process's
/// memory, so it watches this database sequence instead.
pub async fn bump_catalogue_version(db: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT nextval('catalogue_version')")
        .execute(db)
        .await?;
    Ok(())
}

/// Invalidate if another process bumped the catalogue version. Returns whether it did.
pub async fn sync_external_edits(st: &AppState) -> Result<bool, sqlx::Error> {
    let v: i64 = sqlx::query_scalar("SELECT last_value FROM catalogue_version")
        .fetch_one(&st.db)
        .await?;
    if st.catalogue_seen.swap(v, Ordering::AcqRel) == v {
        return Ok(false);
    }
    invalidate_catalogue(st);
    Ok(true)
}

/// Background task for [`sync_external_edits`].
pub async fn watch_external_edits(st: AppState) {
    loop {
        if let Err(e) = sync_external_edits(&st).await {
            tracing::debug!("catalogue version check: {e}");
        }
        tokio::time::sleep(EXTERNAL_EDIT_POLL).await;
    }
}

/// Store a finished rebuild only if no invalidation happened since `started_gen`.
/// Returns whether the cache was updated.
pub fn store_catalogue_if_current(st: &AppState, started_gen: u64, c: CatalogueCache) -> bool {
    let mut cache = st.catalogue_cache.lock().unwrap_or_else(|e| e.into_inner());
    if catalogue_generation(st) != started_gen {
        return false;
    }
    *st.catalogue_count.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), c.total));
    *cache = Some(c);
    true
}

/// Current invalidation generation. Tests use this to simulate a rebuild that
/// started before an admin edit.
pub fn catalogue_build_generation(st: &AppState) -> u64 {
    catalogue_generation(st)
}

/// Supported games on the public Games page. Uses the cached catalogue total
/// when it is fresh; otherwise counts the public list without building JSON.
pub async fn public_game_count(st: &AppState) -> ApiResult<i64> {
    if let Some(n) = cached_count(st) {
        return Ok(n);
    }
    let _guard = st.catalogue_build.lock().await;
    if let Some(n) = cached_count(st) {
        return Ok(n);
    }
    let started_gen = catalogue_generation(st);
    let n = public_catalogue(st).await?.len() as i64;
    remember_count(st, started_gen, n);
    Ok(n)
}

async fn catalogue_count(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "total": public_game_count(&st).await? })))
}

pub fn admin_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/admin/games-history",
            get(admin_list).post(manual_add),
        )
        .route(
            "/api/v1/admin/games-history/{id}/visibility",
            post(set_visibility),
        )
}

#[derive(Deserialize, Default)]
struct ListQ {
    game: Option<String>,
    #[serde(rename = "type")]
    typ: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
}

fn page(q: &ListQ, default: i64, max: i64) -> (i64, i64) {
    let limit = q.limit.unwrap_or(default).clamp(1, max);
    let offset = q.offset.unwrap_or(0).max(0);
    (offset, limit)
}

type HistRow = (
    i64,
    DateTime<Utc>,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    Option<Value>,
    bool,
    bool,
    Option<String>,
);

fn to_json(r: HistRow) -> Value {
    json!({
        "id": r.0,
        "at": r.1,
        "actor_kind": r.2,
        "by": r.3,
        "action": r.4,
        "game_id": r.5,
        "game_name": r.6,
        "summary": r.7,
        "diff": r.8,
        "public": r.9,
        "hidden_from_public": r.10,
        "list_updated": r.11,
    })
}

async fn admin_list(
    State(st): State<AppState>,
    s: Staff,
    Query(q): Query<ListQ>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let (offset, limit) = page(&q, PAGE, 200);
    let game = q.game.as_deref().map(str::trim).filter(|g| !g.is_empty());
    let typ = q
        .typ
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != "all");
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM game_catalogue_history
         WHERE ($1::text IS NULL OR game_id = $1)
           AND ($2::text IS NULL OR action = $2)",
    )
    .bind(game)
    .bind(typ)
    .fetch_one(&st.db)
    .await?;
    let mut rows: Vec<HistRow> = sqlx::query_as(
        "SELECT id, created_at, actor_kind, actor_label, action, game_id, game_name,
                summary, diff, public, hidden_from_public, list_updated
         FROM game_catalogue_history
         WHERE ($1::text IS NULL OR game_id = $1)
           AND ($2::text IS NULL OR action = $2)
         ORDER BY created_at DESC, id DESC
         LIMIT $3 OFFSET $4",
    )
    .bind(game)
    .bind(typ)
    .bind(limit)
    .bind(offset)
    .fetch_all(&st.db)
    .await?;
    fill_names(&st, &mut rows).await;
    Ok(Json(json!({
        "entries": rows.into_iter().map(to_json).collect::<Vec<_>>(),
        "total": total,
        "offset": offset,
        "limit": limit,
        "list_updated": list_updated(&st),
    })))
}

#[derive(Deserialize)]
struct ManualBody {
    summary: String,
    game_id: Option<String>,
    game_name: Option<String>,
    /// Default true: manual notes show on /games unless later hidden.
    #[serde(default = "default_true")]
    public: bool,
}

fn default_true() -> bool {
    true
}

async fn manual_add(
    State(st): State<AppState>,
    s: Staff,
    Json(b): Json<ManualBody>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let summary = admin::clean(&b.summary, 300);
    if summary.is_empty() {
        return Err(admin::bad("empty", "Write a short summary."));
    }
    let game_id = b
        .game_id
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(|g| g.to_string());
    if let Some(id) = &game_id {
        if id.len() > 80 || id.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(admin::bad("bad_game", "That isn't a game id."));
        }
    }
    let name = b
        .game_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(80).collect::<String>());
    let mut entry = New::admin(&s, "manual", summary).public(b.public);
    if let Some(id) = game_id {
        entry = entry.game(id, name);
    }
    let mut tx = st.db.begin().await?;
    let id = insert(&mut tx, &st, entry).await?;
    tx.commit().await?;
    // the Games tab's "new to the list" reads these rows
    invalidate_catalogue(&st);
    Ok(Json(json!({ "id": id, "ok": true })))
}

#[derive(Deserialize)]
struct VisBody {
    hidden: bool,
}

async fn set_visibility(
    State(st): State<AppState>,
    s: Staff,
    Path(id): Path<i64>,
    Json(b): Json<VisBody>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let n = sqlx::query("UPDATE game_catalogue_history SET hidden_from_public = $2 WHERE id = $1")
        .bind(id)
        .bind(b.hidden)
        .execute(&st.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(AppError::not_found());
    }
    invalidate_catalogue(&st);
    Ok(Json(
        json!({ "ok": true, "id": id, "hidden_from_public": b.hidden }),
    ))
}

async fn public_updates(
    State(st): State<AppState>,
    Query(q): Query<ListQ>,
) -> ApiResult<Json<Value>> {
    let (_, limit) = page(&q, PUBLIC_UPDATES, 20);
    let mut rows: Vec<HistRow> = sqlx::query_as(
        "SELECT id, created_at, actor_kind, actor_label, action, game_id, game_name,
                summary, diff, public, hidden_from_public, list_updated
         FROM game_catalogue_history
         WHERE public AND NOT hidden_from_public
         ORDER BY created_at DESC, id DESC
         LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&st.db)
    .await?;
    fill_names(&st, &mut rows).await;
    // this feed is the same for everyone, so 18+ games are never named in it
    let adult = crate::game_flags::adult_ids(&st).await?;
    rows.retain(|r| !r.5.as_deref().is_some_and(|g| adult.contains(g)));
    // Public payload: no actor handles, no hidden flags, no staff-only diffs for detection etc.
    // Manual and added/renamed/icon diffs are names and icons only.
    let entries: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            json!({
                "id": r.0,
                "at": r.1,
                "action": r.4,
                "game_id": r.5,
                "game_name": r.6,
                "summary": r.7,
                "list_updated": r.11,
            })
        })
        .collect();
    Ok(Json(
        json!({ "updates": entries, "list_updated": list_updated(&st) }),
    ))
}

#[derive(Deserialize, Default)]
struct CatQ {
    q: Option<String>,
}

async fn catalogue(
    State(st): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<CatQ>,
) -> ApiResult<Response> {
    let term = q.q.as_deref().unwrap_or("").trim().to_lowercase();
    if term.is_empty() {
        return Ok(serve_catalogue(&headers, &current_catalogue(&st).await?));
    }
    let built = build_catalogue_payload(&st, &term).await?;
    Ok(serve_catalogue_search(&built))
}

/// The cached public catalogue, rebuilt (one request at a time) when stale.
async fn current_catalogue(st: &AppState) -> ApiResult<CatalogueCache> {
    if let Some(c) = cached_catalogue(st) {
        return Ok(c);
    }
    let _guard = st.catalogue_build.lock().await;
    if let Some(c) = cached_catalogue(st) {
        return Ok(c);
    }
    let mut built = None;
    for _ in 0..3 {
        let started_gen = catalogue_generation(st);
        let next = build_catalogue_payload(st, "").await?;
        let stored = store_catalogue_if_current(st, started_gen, next.clone());
        built = Some(next);
        if stored {
            break;
        }
    }
    Ok(built.expect("catalogue rebuild"))
}

/// One row of the public Games page.
pub(crate) struct Row {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub aliases: Vec<String>,
}

/// [`current_catalogue`] as rows, with the ETag they were read from.
pub(crate) type CachedRows = (String, Arc<Vec<Row>>);

/// The same list `GET /api/v1/games/catalogue` serves (name order), parsed once per build.
pub(crate) async fn public_rows(st: &AppState) -> ApiResult<Arc<Vec<Row>>> {
    let c = current_catalogue(st).await?;
    if let Some((etag, rows)) = st
        .catalogue_rows
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        if *etag == c.etag {
            return Ok(rows.clone());
        }
    }
    let body: Value = serde_json::from_slice(&c.json).unwrap_or(Value::Null);
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let rows: Arc<Vec<Row>> = Arc::new(
        body["games"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| Row {
                id: text(&g[0]),
                name: text(&g[1]),
                slug: text(&g[3]),
                aliases: g[6].as_array().into_iter().flatten().map(text).collect(),
            })
            .collect(),
    );
    *st.catalogue_rows.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((c.etag.clone(), rows.clone()));
    Ok(rows)
}

fn serve_catalogue(headers: &HeaderMap, c: &CatalogueCache) -> Response {
    crate::games::respond_with(
        headers,
        &c.etag,
        &c.json,
        c.gz.as_deref().map(|g| g.as_slice()),
        CATALOGUE_CACHE_CONTROL,
    )
}

fn serve_catalogue_search(c: &CatalogueCache) -> Response {
    Json(serde_json::from_slice::<Value>(&c.json).unwrap_or(Value::Null)).into_response()
}

async fn build_catalogue_payload(st: &AppState, term: &str) -> ApiResult<CatalogueCache> {
    let mut games = public_catalogue(st).await?;
    if !term.is_empty() {
        games.retain(|g| {
            g.name.to_lowercase().contains(term)
                || g.id.to_lowercase().contains(term)
                || g.aliases.iter().any(|a| a.to_lowercase().contains(term))
        });
    }
    let total = games.len() as i64;
    let ids: Vec<String> = games.iter().map(|g| g.id.clone()).collect();
    let resolved = match crate::game_meta::resolve_catalogue_fields(&st.db, &ids).await {
        Ok(m) => m,
        Err(e) => {
            tracing::error!(error = ?e, "catalogue game metadata lookup failed");
            std::collections::HashMap::new()
        }
    };
    // Compact [id, name, steam_appid|null, slug, genre|null, platform|null, aliases?].
    // Extra fields are additive; older clients keep reading the first four.
    let payload = json!({
        "games": games
            .iter()
            .map(|g| {
                let meta = resolved.get(&g.id);
                let genre = meta.and_then(|m| m.0.as_ref());
                let plat = meta.and_then(|m| m.1.as_ref());
                if g.aliases.is_empty() {
                    json!([g.id, g.name, g.steam_appid, g.slug, genre, plat])
                } else {
                    json!([g.id, g.name, g.steam_appid, g.slug, genre, plat, g.aliases])
                }
            })
            .collect::<Vec<_>>(),
        "total": total,
        "verified": crate::game_flags::verified_ids(st).await?,
    });
    let body = serde_json::to_vec(&payload).map_err(|e| {
        AppError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "encode",
            e.to_string(),
        )
    })?;
    let etag = crate::games::etag_of(&body);
    let gz = crate::games::gzip(&body).ok().map(Arc::new);
    Ok(CatalogueCache {
        at: Instant::now(),
        etag,
        json: Arc::new(body),
        gz,
        total,
    })
}

/// One public catalogue row. `steam_appid` is omitted from the JSON when unknown.
#[derive(Clone, Debug)]
pub struct CatalogueEntry {
    pub id: String,
    pub name: String,
    pub steam_appid: Option<u32>,
    pub slug: String,
    /// Other catalogue ids folded into this row (same game, different listing).
    pub aliases: Vec<String>,
}

/// Every supported/detected game: id, name, and a Steam app id when we know one.
/// No hours or player data. Presence-hidden and unlisted entries are left out.
/// Adult and junk titles stay in this list so game pages, slugs and art still
/// work; the public Games page uses [`public_catalogue`]. Alphabetical by name, then id.
pub async fn all_catalogue(st: &AppState) -> ApiResult<Vec<CatalogueEntry>> {
    use std::collections::{BTreeMap, HashMap};
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    let mut appids: HashMap<String, u32> = HashMap::new();

    if let Some(db) = crate::games::detectable_db(st) {
        for g in db.games() {
            if !g.slug.is_empty() && !g.name.is_empty() {
                map.insert(g.slug.clone(), g.name.clone());
            }
        }
    }
    for g in crate::steam::sigs().games() {
        if !g.id.is_empty() && !g.name.is_empty() {
            map.entry(g.id.clone()).or_insert_with(|| g.name.clone());
        }
    }
    for (id, name) in st.games.override_names(&st.cfg.data_dir).iter() {
        if !id.is_empty() && !name.is_empty() {
            map.entry(id.clone()).or_insert_with(|| name.clone());
        }
    }

    let rows: Vec<(
        String,
        String,
        bool,
        Option<String>,
        Option<bool>,
        Option<i32>,
    )> = sqlx::query_as(
        "SELECT g.id, g.name, g.verified, o.name, o.hidden, g.steam_appid
         FROM games g
         LEFT JOIN game_overrides o ON o.game_id = g.id",
    )
    .fetch_all(&st.db)
    .await?;

    let hidden: std::collections::HashSet<String> = rows
        .iter()
        .filter(|r| r.4.unwrap_or(false))
        .map(|r| r.0.clone())
        .collect();

    for (id, name, verified, ov_name, hid, appid) in &rows {
        if let Some(a) = *appid {
            if a > 0 {
                appids.insert(id.clone(), a as u32);
            }
        }
        if hid.unwrap_or(false) {
            map.remove(id);
            continue;
        }
        let shown = ov_name.as_deref().filter(|n| !n.is_empty()).unwrap_or(name);
        if !*verified && !map.contains_key(id) {
            continue;
        }
        if shown == UNLISTED_TITLE {
            map.remove(id);
            continue;
        }
        if map.contains_key(id) || *verified {
            map.insert(id.clone(), shown.to_string());
        }
    }
    for id in &hidden {
        map.remove(id);
    }

    // Fill in app ids from the id itself, Steam signatures, and the detectable list
    // when the games table didn't already have one.
    for id in map.keys() {
        if let Some(a) = fraglink_core::icons::appid_from_game_id(id) {
            appids.entry(id.clone()).or_insert(a);
        }
    }
    let sigs = crate::steam::sigs();
    let icons = st.games.icon_index();
    for id in map.keys() {
        if appids.contains_key(id) {
            continue;
        }
        if let Some(a) = sigs.get(id).and_then(|g| g.steam_appids.first().copied()) {
            appids.insert(id.clone(), a);
            continue;
        }
        if let Some(a) = icons.by_slug.get(id).and_then(|s| s.steam_appid) {
            appids.insert(id.clone(), a);
        }
    }

    let mut out: Vec<(String, String, Option<u32>)> = map
        .into_iter()
        .map(|(id, name)| (id.clone(), name, appids.get(&id).copied()))
        .collect();
    out.sort_by(|a, b| {
        a.1.to_lowercase()
            .cmp(&b.1.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    let _ = crate::game_pages::refresh_slugs(st, &out).await;
    let index = st
        .game_slugs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let out: Vec<CatalogueEntry> = out
        .into_iter()
        .map(|(id, name, steam_appid)| CatalogueEntry {
            slug: crate::game_pages::slug_for(&index, &id),
            id,
            name,
            steam_appid,
            aliases: Vec::new(),
        })
        .collect();
    // Public catalogue steam ids plus every games-table steam_appid (including hidden rows).
    crate::home::remember_art_appids(st, appids.values().copied());
    Ok(out)
}

/// Public `/games` list and search: [`all_catalogue`] with adult/junk titles
/// removed, unless staff set a force-show override (which never applies to 18+ games). Hours and profiles are
/// unchanged. Presence-hidden rows are already omitted by [`all_catalogue`].
pub async fn public_catalogue(st: &AppState) -> ApiResult<Vec<CatalogueEntry>> {
    let all = all_catalogue(st).await?;
    let filtered = filter_public(st, all.clone()).await?;
    let visible: std::collections::HashSet<String> =
        filtered.iter().map(|g| g.id.clone()).collect();
    let removed: Vec<CatalogueEntry> = all
        .into_iter()
        .filter(|g| !visible.contains(&g.id))
        .collect();
    let mut deduped = dedupe_catalogue(st, filtered);
    // Hiding either listing of the same game hides the public row.
    deduped.retain(|g| !removed.iter().any(|gone| same_public_game(st, g, gone)));
    Ok(deduped)
}

fn positive_appid(g: &CatalogueEntry) -> Option<u32> {
    g.steam_appid.filter(|a| *a > 0)
}

fn same_public_game(st: &AppState, a: &CatalogueEntry, b: &CatalogueEntry) -> bool {
    if a.id == b.id {
        return true;
    }
    if let (Some(x), Some(y)) = (positive_appid(a), positive_appid(b)) {
        return x == y;
    }
    catalogue_owner(st, b).as_deref() == Some(a.id.as_str())
        || catalogue_owner(st, a).as_deref() == Some(b.id.as_str())
}

/// One public row per game. Fold only on positive identity: a `steam:<appid>`
/// id that already belongs to a catalogue game, or two rows that share a Steam
/// app id. A matching display name is not enough. Folded ids stay searchable
/// as aliases. Hours stay stored on the original ids.
fn dedupe_catalogue(st: &AppState, games: Vec<CatalogueEntry>) -> Vec<CatalogueEntry> {
    use std::collections::{HashMap, HashSet};
    let ids: HashSet<String> = games.iter().map(|g| g.id.clone()).collect();
    let mut owner_of: HashMap<String, String> = HashMap::new();
    for g in &games {
        if let Some(owner) = catalogue_owner(st, g) {
            if owner != g.id && ids.contains(&owner) {
                owner_of.insert(g.id.clone(), owner);
            }
        }
    }
    let mut by_app: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, g) in games.iter().enumerate() {
        if owner_of.contains_key(&g.id) {
            continue;
        }
        if let Some(app) = positive_appid(g) {
            by_app.entry(app).or_default().push(i);
        }
    }
    for (app, idxs) in &by_app {
        let app = *app;
        let idxs = idxs.as_slice();
        if idxs.len() < 2 {
            continue;
        }
        let preferred = steam_catalogue_id(st, app);
        let keep = idxs
            .iter()
            .copied()
            .find(|&i| preferred.as_deref() == Some(games[i].id.as_str()))
            .unwrap_or_else(|| {
                idxs.iter()
                    .copied()
                    .min_by_key(|&i| catalogue_rank(&games[i]))
                    .unwrap()
            });
        for &i in idxs {
            if i != keep {
                owner_of.insert(games[i].id.clone(), games[keep].id.clone());
            }
        }
    }
    // Follow fold chains so a steam: id that landed on a slug still lists on
    // the surviving row.
    let owners: Vec<(String, String)> = owner_of
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (id, mut owner) in owners {
        let mut guard = 0;
        while let Some(next) = owner_of.get(&owner).cloned() {
            if next == owner || next == id || guard > 8 {
                break;
            }
            owner = next;
            guard += 1;
        }
        owner_of.insert(id, owner);
    }
    let mut aliases: HashMap<String, Vec<String>> = HashMap::new();
    for (id, owner) in &owner_of {
        aliases.entry(owner.clone()).or_default().push(id.clone());
    }
    let mut out: Vec<CatalogueEntry> = games
        .into_iter()
        .filter(|g| !owner_of.contains_key(&g.id))
        .map(|mut g| {
            if let Some(mut extra) = aliases.remove(&g.id) {
                extra.sort();
                g.aliases = extra;
            }
            g
        })
        .collect();
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

fn steam_catalogue_id(st: &AppState, app: u32) -> Option<String> {
    if app == 0 {
        return None;
    }
    if let Some(sig) = st.sigs.by_steam_appid(app) {
        return Some(sig.id.clone());
    }
    if let Some(db) = crate::games::detectable_db(st) {
        if let Some(row) = db.unique_steam(app) {
            return Some(row.slug.clone());
        }
    }
    None
}

fn catalogue_owner(st: &AppState, g: &CatalogueEntry) -> Option<String> {
    let app = g.id.strip_prefix("steam:").and_then(|s| s.parse().ok())?;
    steam_catalogue_id(st, app)
}

fn catalogue_rank(g: &CatalogueEntry) -> (u8, u8, u8, &str) {
    let steam_id = g.id.starts_with("steam:") as u8;
    let suffix = (g.id.ends_with("_2")
        || g.id.ends_with("_3")
        || g.id.ends_with("_demo")
        || g.id.contains("_demo")) as u8;
    let no_app = g.steam_appid.is_none() as u8;
    (steam_id, suffix, no_app, g.id.as_str())
}

async fn filter_public(st: &AppState, all: Vec<CatalogueEntry>) -> ApiResult<Vec<CatalogueEntry>> {
    let store = crate::catalogue_filter::load_store_signals(st).await?;
    let ov = crate::game_overrides::current(st).await?;
    // 18+ games are never on the public list, even with a force-show override
    // (staff mark a false positive "not 18+" instead)
    let adult = crate::game_flags::adult_ids(st).await?;
    // staff said "not 18+": the name and Steam checks below must not hide it again
    let not_adult = crate::game_flags::not_adult_ids(st).await?;
    Ok(all
        .into_iter()
        .filter(|g| !adult.contains(&g.id))
        .filter(|g| {
            let listing = ov.get(&g.id).map(|o| o.listing()).unwrap_or_default();
            let empty = crate::catalogue_filter::StoreSignals::default();
            let facts = store.get(&g.id).unwrap_or(&empty);
            let sig = facts.signals(&g.name);
            if not_adult.contains(&g.id) {
                crate::catalogue_filter::show_on_games_page_not_adult(&sig, listing)
            } else {
                crate::catalogue_filter::show_on_games_page(&sig, listing)
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::named_summary;

    #[test]
    fn named_summary_swaps_whole_ids_only() {
        assert_eq!(
            named_summary(
                "Updated icon for steam:4705510",
                "steam:4705510",
                "Happy Wheels"
            ),
            "Updated icon for Happy Wheels"
        );
        assert_eq!(
            named_summary("Renamed steam:4705510.", "steam:4705510", "Happy Wheels"),
            "Renamed Happy Wheels."
        );
        // part of a longer id or word: left alone
        assert_eq!(
            named_summary("Updated icon for steam:47055100", "steam:4705510", "X"),
            "Updated icon for steam:47055100"
        );
        assert_eq!(
            named_summary("Updated icon for on", "on", "Onward"),
            "Updated icon for Onward"
        );
        assert_eq!(named_summary("Updated icon", "", "X"), "Updated icon");
        assert_eq!(
            named_summary("Updated icon for a", "a", ""),
            "Updated icon for a"
        );
        let long = "n".repeat(300);
        assert_eq!(
            named_summary("Updated icon for a", "a", &long),
            "Updated icon for a"
        );
    }
}
