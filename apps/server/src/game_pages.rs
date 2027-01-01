//! Public `/games/<slug>` pages, the Games tab extras, and a cached Steam / RSS
//! feed for game info and news (plus a Wikipedia/Wikidata fallback).
//!
//! Hours and player lists are hidden until a configurable number of distinct
//! players have contributed, so one person's time is never published as a
//! community figure. Outbound Steam, Wikipedia and news fetches are limited to
//! catalogue app ids (or an admin-set / curated feed URL) and share a
//! process-wide rate cap. A background warmer walks the catalogue so pages
//! fill in without waiting for a first view.

use crate::admin::{Role, Staff};
use crate::error::{ApiResult, AppError};
use crate::week;
use crate::AppState;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use url::Url;

const SEO_START: &str = "<!--seo-->";
const SEO_END: &str = "<!--/seo-->";
const PAGE_HTML: &str = "games-one.html";
pub(crate) const MAX_NEWS: usize = 8;
pub(crate) const MAX_FEED_ITEMS: usize = 80;
/// Steam news mixes in posts from other sites, some not in English. Ask for
/// more than we show so a page can still fill up after those are dropped.
pub(crate) const STEAM_NEWS_FETCH: usize = 100;
pub(crate) const MAX_FEED_BYTES: usize = 512_000;
pub(crate) const FEED_UA: &str = "Fraglink/1.0 (https://playfraglink.com; hello@playfraglink.com)";
/// Ask Steam, Wikipedia, and news hosts for English copy. Steam's store CDN
/// otherwise keys cache entries on the last locale it saw.
pub(crate) const FEED_ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";
const VIEW_WAIT: Duration = Duration::from_secs(2);
const BACKOFF_CAP_SECS: u64 = 7 * 86_400;
const MOST_PLAYED: i64 = 8;
const NEW_TO_LIST: i64 = 8;
const TOP_PLAYERS: i64 = 10;

/// In-memory slug <-> id map, rebuilt whenever the public catalogue is.
#[derive(Default, Clone)]
pub struct SlugIndex {
    /// Any accepted slug (canonical, id kebab, unique name kebab, admin).
    pub by_slug: HashMap<String, String>,
    /// game_id -> canonical slug used in links.
    pub canonical: HashMap<String, String>,
}

/// Process-wide cap on outbound store / news fetches (like the art proxy).
#[derive(Default)]
pub struct FeedGate {
    hits: Mutex<Vec<Instant>>,
}

impl FeedGate {
    /// Records a hit and returns whether it is allowed.
    pub fn try_acquire(&self, max: usize, window: Duration) -> bool {
        let mut v = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        v.retain(|t| t.elapsed() < window);
        if v.len() >= max {
            return false;
        }
        v.push(Instant::now());
        true
    }

    /// Whether a new fetch would be allowed right now (does not consume a slot).
    pub fn available(&self, max: usize, window: Duration) -> bool {
        let mut v = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        v.retain(|t| t.elapsed() < window);
        v.len() < max
    }

    /// Time until a slot frees, or zero when a fetch is allowed now.
    pub fn wait_hint(&self, max: usize, window: Duration) -> Duration {
        let mut v = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        v.retain(|t| t.elapsed() < window);
        if v.len() < max {
            return Duration::ZERO;
        }
        v.first()
            .map(|t| window.saturating_sub(t.elapsed()))
            .unwrap_or(Duration::ZERO)
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/games/tab", get(tab))
        .route("/api/v1/games/page/{slug}", get(page_api))
        .route("/api/v1/games/page/{slug}/me", get(page_me))
        .route("/games", get(list_html))
        .route("/games/{slug}", get(page_html))
}

pub fn admin_routes() -> Router<AppState> {
    Router::new().route(
        "/api/v1/admin/games/{id}/page",
        get(admin_get_page).post(admin_save_page),
    )
}

// ------------------------------------------------------------------ slugs

/// Lower-case kebab form used in `/games/<slug>`. Apostrophes are dropped so
/// "Baldur's Gate 3" becomes `baldurs-gate-3`.
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if c == '\'' || c == '’' || c == '`' {
            continue;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "game".into()
    } else {
        out
    }
}

pub fn id_slug(id: &str) -> String {
    slugify(&id.replace('_', "-"))
}

pub fn name_slug(name: &str) -> String {
    slugify(name)
}

/// Assign a canonical slug to each catalogue game and a full lookup map.
///
/// Preference: an admin override, then a unique name kebab, then the id kebab.
/// The id kebab (and `steam-<appid>` when present) are always accepted as
/// aliases so old links keep working.
pub fn build_slug_index(
    games: &[(String, String, Option<u32>)],
    admin: &HashMap<String, String>,
) -> SlugIndex {
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    let mut id_slugs: HashMap<String, String> = HashMap::new();
    for (id, name, _) in games {
        let ns = name_slug(name);
        *name_counts.entry(ns).or_default() += 1;
        id_slugs.insert(id.clone(), id_slug(id));
    }
    let mut reserved: HashSet<String> = HashSet::new();
    for s in admin.values() {
        if !s.is_empty() {
            reserved.insert(s.clone());
        }
    }
    // Reserve id slugs so a name kebab cannot steal another game's id path.
    for s in id_slugs.values() {
        reserved.insert(s.clone());
    }

    let mut index = SlugIndex::default();
    let mut used_canonical: HashSet<String> = HashSet::new();

    for (id, name, appid) in games {
        let ids = id_slugs[id].clone();
        let ns = name_slug(name);
        let mut canon = if let Some(a) = admin.get(id).filter(|s| !s.is_empty()) {
            a.clone()
        } else if name_counts.get(&ns).copied().unwrap_or(0) == 1
            && (!reserved.contains(&ns) || ns == ids)
        {
            ns.clone()
        } else {
            ids.clone()
        };
        if used_canonical.contains(&canon) && canon != ids {
            canon = ids.clone();
        }
        if used_canonical.contains(&canon) {
            let mut n = 2u32;
            loop {
                let cand = format!("{ids}-{n}");
                if !used_canonical.contains(&cand) && !reserved.contains(&cand) {
                    canon = cand;
                    break;
                }
                n += 1;
                if n > 100 {
                    canon = format!("{ids}-{id}");
                    break;
                }
            }
        }
        used_canonical.insert(canon.clone());
        index.canonical.insert(id.clone(), canon.clone());
        index.by_slug.insert(canon.clone(), id.clone());
        index.by_slug.insert(ids.clone(), id.clone());
        if name_counts.get(&ns).copied().unwrap_or(0) == 1 {
            index.by_slug.entry(ns).or_insert_with(|| id.clone());
        }
        if let Some(a) = *appid {
            if a > 0 {
                index
                    .by_slug
                    .entry(format!("steam-{a}"))
                    .or_insert_with(|| id.clone());
            }
        }
        if let Some(a) = admin.get(id).filter(|s| !s.is_empty()) {
            index.by_slug.insert(a.clone(), id.clone());
        }
    }
    index
}

pub fn remember_slugs(st: &AppState, index: SlugIndex) {
    *st.game_slugs.lock().unwrap_or_else(|e| e.into_inner()) = index;
}

async fn admin_slugs(db: &PgPool) -> ApiResult<HashMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT game_id, slug FROM game_page_meta WHERE slug IS NOT NULL AND slug <> ''",
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Rebuild the slug index from the current public catalogue.
pub async fn refresh_slugs(
    st: &AppState,
    games: &[(String, String, Option<u32>)],
) -> ApiResult<()> {
    let admin = admin_slugs(&st.db).await.unwrap_or_default();
    remember_slugs(st, build_slug_index(games, &admin));
    Ok(())
}

fn slugs_of(st: &AppState) -> SlugIndex {
    st.game_slugs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

async fn ensure_slugs(st: &AppState) -> ApiResult<SlugIndex> {
    {
        let cur = slugs_of(st);
        if !cur.canonical.is_empty() {
            return Ok(cur);
        }
    }
    let _ = crate::game_history::all_catalogue(st).await?;
    Ok(slugs_of(st))
}

/// The canonical slug of each of `ids` that has a game page, without copying the index.
pub(crate) async fn page_slugs(st: &AppState, ids: &[&str]) -> ApiResult<Vec<Option<String>>> {
    let cold = st
        .game_slugs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .canonical
        .is_empty();
    if cold {
        crate::game_history::all_catalogue(st).await?;
    }
    let index = st.game_slugs.lock().unwrap_or_else(|e| e.into_inner());
    Ok(ids
        .iter()
        .map(|id| index.canonical.get(*id).cloned())
        .collect())
}

pub fn slug_for(index: &SlugIndex, id: &str) -> String {
    index
        .canonical
        .get(id)
        .cloned()
        .unwrap_or_else(|| id_slug(id))
}

fn resolve_slug<'a>(index: &'a SlugIndex, slug: &str) -> Option<&'a str> {
    let key = slugify(slug);
    index.by_slug.get(&key).map(|s| s.as_str())
}

// ------------------------------------------------------------------ config helpers

fn min_players(st: &AppState) -> i64 {
    st.cfg.game_stats_min_players.max(1) as i64
}

fn week_tz(st: &AppState) -> chrono_tz::Tz {
    week::parse_tz(&st.cfg.public_week_tz)
}

fn windows(st: &AppState) -> (week::Window, week::Window) {
    let tz = week_tz(st);
    let now = Utc::now();
    let this = week::window(tz, now);
    let prev_end = DateTime::from_timestamp(this.bounds[0].saturating_sub(1), 0).unwrap_or(now);
    let prev = week::window(tz, prev_end);
    (this, prev)
}

// ------------------------------------------------------------------ privacy + stats (read-only)

const COUNTED_USERS: &str =
    "u.deleted_at IS NULL AND u.banned_at IS NULL AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now())) AND u.delete_after IS NULL AND NOT u.is_test";

const PUBLIC_BOARD: &str =
    "u.deleted_at IS NULL AND u.banned_at IS NULL AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now())) AND u.delete_after IS NULL AND NOT u.is_test
         AND u.age_review_at IS NULL
         AND u.public_profile AND coalesce((u.privacy->>'games')::boolean, true)
         AND coalesce((u.privacy->>'leaderboards')::boolean, true)
         AND NOT EXISTS (SELECT 1 FROM hidden_games h WHERE h.user_id = u.id AND h.game_id = $1)";

/// All-time figures for one game across [`COUNTED_USERS`].
#[derive(sqlx::FromRow)]
struct AllTime {
    /// Players whose profile shows time for the game.
    players: i64,
    /// Sum of `user_game_stats.display_min`: the number each profile shows.
    total_min: i64,
    /// Time Fraglink recorded itself, including games running right now.
    tracked_s: i64,
    /// Stored sessions longer than zero.
    sessions: i64,
    /// True if any counted player's total includes imported (Steam or /played) hours.
    has_imported: bool,
}

/// The `user_game_stats` rule (migration 0051) for one game. The view is not used
/// here: every CTE filters on `$1` itself so other games' rows are not read.
/// Keep the two in step when the view changes.
async fn all_time(db: &PgPool, game_id: &str) -> ApiResult<AllTime> {
    let sql = format!(
        "WITH ps AS MATERIALIZED (
             SELECT user_id, started_at, ended_at, GREATEST(duration_s, 0) AS duration_s, open
             FROM play_sessions WHERE game_id = $1
         ), s AS (
             SELECT user_id, sum(duration_s) AS secs,
                    count(*) FILTER (WHERE NOT open AND duration_s > 0) AS n
             FROM ps GROUP BY user_id
         ), st AS (
             SELECT user_id, max(minutes_forever) AS steam_min, max(fetched_at) AS fetched_at
             FROM steam_playtime WHERE game_id = $1 GROUP BY user_id
         ), st_after AS (
             SELECT t.user_id,
                    (sum(LEAST(x.duration_s::numeric,
                               extract(epoch FROM x.ended_at - GREATEST(x.started_at, t.fetched_at))))
                     / 60)::bigint AS after_min
             FROM st t JOIN ps x ON x.user_id = t.user_id AND x.ended_at > t.fetched_at
             GROUP BY t.user_id
         ), imp AS (
             SELECT DISTINCT ON (user_id) user_id, minutes AS imported_min, carry_min, captured_at
             FROM hours_entries WHERE game_id = $1 AND tier = 'imported'
             ORDER BY user_id, captured_at DESC, created_at DESC
         ), imp_after AS (
             SELECT i.user_id,
                    (sum(LEAST(x.duration_s::numeric,
                               extract(epoch FROM x.ended_at - GREATEST(x.started_at, i.captured_at))))
                     / 60)::bigint AS after_min
             FROM imp i JOIN ps x ON x.user_id = i.user_id AND x.ended_at > i.captured_at
             GROUP BY i.user_id
         ), keys AS (
             SELECT user_id FROM s UNION SELECT user_id FROM st UNION SELECT user_id FROM imp
         ), per_user AS (
             SELECT coalesce(s.secs, 0) AS secs, coalesce(s.n, 0) AS n,
                    GREATEST(coalesce(s.secs / 60, 0),
                             coalesce(st.steam_min + coalesce(sa.after_min, 0), 0),
                             CASE WHEN imp.imported_min IS NULL THEN 0
                                  ELSE imp.imported_min + imp.carry_min + coalesce(a.after_min, 0)
                             END)::bigint AS display_min
             FROM keys k
             JOIN users u ON u.id = k.user_id
             LEFT JOIN s ON s.user_id = k.user_id
             LEFT JOIN st ON st.user_id = k.user_id
             LEFT JOIN st_after sa ON sa.user_id = k.user_id
             LEFT JOIN imp ON imp.user_id = k.user_id
             LEFT JOIN imp_after a ON a.user_id = k.user_id
             WHERE {counted}
         )
         SELECT count(*) FILTER (WHERE display_min > 0) AS players,
                coalesce(sum(display_min), 0)::bigint AS total_min,
                coalesce(sum(secs), 0)::bigint AS tracked_s,
                coalesce(sum(n), 0)::bigint AS sessions,
                coalesce(bool_or(display_min > secs / 60), false) AS has_imported
         FROM per_user",
        counted = COUNTED_USERS,
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(game_id)
        .fetch_one(db)
        .await?)
}

async fn players_this_week(db: &PgPool, game_id: &str, w: &week::Window) -> ApiResult<i64> {
    let secs = week::secs_sql("$2", "$3");
    let inw = week::in_window_sql("$2", "$3");
    let sql = format!(
        "SELECT count(DISTINCT s.user_id)::bigint FROM play_sessions s
         JOIN users u ON u.id = s.user_id
         WHERE s.game_id = $1 AND {inw} AND {counted} AND {secs} >= 30",
        counted = COUNTED_USERS,
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(game_id)
        .bind(w.bounds[0])
        .bind(w.bounds[week::DAYS])
        .fetch_one(db)
        .await?)
}

async fn top_players(
    db: &PgPool,
    game_id: &str,
    w: &week::Window,
    limit: i64,
    viewer: Option<uuid::Uuid>,
) -> ApiResult<Vec<Value>> {
    let secs = week::secs_sql("$2", "$3");
    let inw = week::in_window_sql("$2", "$3");
    let sql = format!(
        "SELECT u.handle, u.display_name, sum({secs})::bigint AS s
         FROM play_sessions s JOIN users u ON u.id = s.user_id
         WHERE s.game_id = $1 AND {inw} AND {who}
           AND ($5::uuid IS NULL OR NOT EXISTS (SELECT 1 FROM blocks b WHERE (b.blocker = u.id AND b.blocked = $5) OR (b.blocker = $5 AND b.blocked = u.id)))
           AND {adult_ok}
         GROUP BY u.handle, u.display_name
         HAVING sum({secs}) >= 30
         ORDER BY s DESC, u.handle
         LIMIT $4",
        who = PUBLIC_BOARD,
        adult_ok = crate::game_flags::sql_visible("$1", "u.id", "$5"),
    );
    let rows: Vec<(String, Option<String>, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(game_id)
        .bind(w.bounds[0])
        .bind(w.bounds[week::DAYS])
        .bind(limit)
        .bind(viewer)
        .fetch_all(db)
        .await?;
    Ok(rows
        .into_iter()
        .enumerate()
        .map(|(i, (handle, display_name, s))| {
            let minutes = week::minutes(s);
            json!({
                "rank": i + 1,
                "handle": handle,
                "display_name": display_name,
                "minutes": minutes,
                "seconds": s,
            })
        })
        .collect())
}

async fn public_board_count(
    db: &PgPool,
    game_id: &str,
    w: &week::Window,
    viewer: Option<uuid::Uuid>,
) -> ApiResult<i64> {
    let secs = week::secs_sql("$2", "$3");
    let inw = week::in_window_sql("$2", "$3");
    let sql = format!(
        "SELECT count(*)::bigint FROM (
            SELECT u.id FROM play_sessions s JOIN users u ON u.id = s.user_id
            WHERE s.game_id = $1 AND {inw} AND {who} AND {adult_ok}
            GROUP BY u.id HAVING sum({secs}) >= 30
         ) t",
        who = PUBLIC_BOARD,
        adult_ok = crate::game_flags::sql_visible("$1", "u.id", "$4"),
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(game_id)
        .bind(w.bounds[0])
        .bind(w.bounds[week::DAYS])
        .bind(viewer)
        .fetch_one(db)
        .await?)
}

// ------------------------------------------------------------------ tab (most played, trending, new)

const TAB_CACHE_TTL: Duration = Duration::from_secs(300);

fn cached_tab(st: &AppState) -> Option<Value> {
    st.games_tab
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|(t, _)| t.elapsed() < TAB_CACHE_TTL)
        .map(|(_, v)| v.clone())
}

async fn tab(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(current_tab(&st).await?))
}

async fn current_tab(st: &AppState) -> ApiResult<Value> {
    if let Some(v) = cached_tab(st) {
        return Ok(v);
    }
    // one rebuild at a time: every catalogue edit now drops this cache
    let _guard = st.tab_build.lock().await;
    if let Some(v) = cached_tab(st) {
        return Ok(v);
    }
    let started_gen = crate::game_history::catalogue_build_generation(st);
    let v = build_tab(st).await?;
    crate::game_history::store_public_if_current(st, &st.games_tab, started_gen, &v);
    Ok(v)
}

/// Rows on the first page of `/games` (app.js `PER`).
const LIST_PER: usize = 18;

/// The first page of the list in the page's default order (most played over the past 7
/// days, then by name), and the number of supported games.
async fn list_block(st: &AppState) -> ApiResult<String> {
    let rows = crate::game_history::public_rows(st).await?;
    let tab = current_tab(st).await.unwrap_or(Value::Null);
    let mut minutes: HashMap<&str, i64> = HashMap::new();
    for g in tab["ranked"].as_array().into_iter().flatten() {
        if let (Some(id), Some(m)) = (g["game_id"].as_str(), g["minutes"].as_i64()) {
            minutes.insert(id, m);
        }
    }
    // asked fresh: an 18+ game is never named here, even from a list built before the flag
    let adult = crate::game_flags::adult_ids(st).await?;
    let (mut hot, mut cold) = (Vec::new(), Vec::new());
    for g in rows.iter().filter(|g| !adult.contains(&g.id)) {
        let m: i64 = std::iter::once(&g.id)
            .chain(&g.aliases)
            .filter_map(|id| minutes.get(id.as_str()))
            .sum();
        if m > 0 {
            hot.push((m, g));
        } else if cold.len() < LIST_PER {
            cold.push(g);
        }
    }
    // stable: equal hours stay in name order
    hot.sort_by_key(|(m, _)| std::cmp::Reverse(*m));
    let items: String = hot
        .into_iter()
        .map(|(_, g)| g)
        .chain(cold)
        .take(LIST_PER)
        .map(|g| {
            format!(
                "<li><a href=\"/games/{}\">{}</a></li>",
                crate::ssr::segment(&g.slug),
                crate::ssr::esc(&g.name)
            )
        })
        .collect();
    Ok(format!(
        "<p>{} supported games</p><ul>{items}</ul>",
        crate::hours::group(rows.len() as i64)
    ))
}

/// `GET /games`: the website's `games.html` with the list written into it.
async fn list_html(State(st): State<AppState>, headers: HeaderMap) -> Response {
    let page = match std::fs::read_to_string(st.cfg.site_dir.join("games.html")) {
        Ok(p) => p,
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let mut html = crate::ssr::for_host(page, &headers);
    match list_block(&st).await {
        Ok(inner) => html = crate::ssr::insert(html, "<div data-list>", &inner),
        // the page still works: its script loads the list itself
        Err(e) => tracing::warn!("games page list: {}", e.message),
    }
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        html,
    )
        .into_response()
}

async fn build_tab(st: &AppState) -> ApiResult<Value> {
    let index = ensure_slugs(st).await?;
    let (this_w, prev_w) = windows(st);
    let min = min_players(st);
    maybe_refresh_feeds(st);
    // Loading the public list reads the whole catalogue: once for all three lists, not
    // once each (that was most of the wait for a cold Games tab).
    let cat = crate::game_history::public_catalogue(st).await?;
    let most = most_played(st, &index, &cat, &this_w, min).await?;
    let ranked = ranked_played(st, &index, &cat, &this_w, min).await?;
    let trending = trending_ids(st, &this_w, &prev_w, min).await?;
    let new_to_list = new_to_list(st, &index, &cat).await?;
    Ok(json!({
        "week_tz": st.cfg.public_week_tz,
        "min_players": min,
        "most_played": most,
        "ranked": ranked,
        "trending": trending,
        "new_to_list": new_to_list,
    }))
}

async fn most_played(
    st: &AppState,
    index: &SlugIndex,
    cat: &[crate::game_history::CatalogueEntry],
    w: &week::Window,
    min: i64,
) -> ApiResult<Vec<Value>> {
    let secs = week::secs_sql("$2", "$3");
    let inw = week::in_window_sql("$2", "$3");
    let sql = format!(
        "SELECT s.game_id, sum({secs})::bigint AS secs, count(DISTINCT s.user_id)::bigint AS n
         FROM play_sessions s JOIN users u ON u.id = s.user_id
         WHERE {inw} AND {counted} AND s.game_id IS NOT NULL AND s.game_id <> ''
         GROUP BY s.game_id
         HAVING count(DISTINCT s.user_id) >= $1 AND sum({secs}) >= 30
         ORDER BY secs DESC, s.game_id
         LIMIT $4",
        counted = COUNTED_USERS,
    );
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(min)
        .bind(w.bounds[0])
        .bind(w.bounds[week::DAYS])
        .bind(MOST_PLAYED)
        .fetch_all(&st.db)
        .await?;
    Ok(played_rows(index, cat, rows))
}

/// Every game with public weekly hours, same ranking rules as [`most_played`].
async fn ranked_played(
    st: &AppState,
    index: &SlugIndex,
    cat: &[crate::game_history::CatalogueEntry],
    w: &week::Window,
    min: i64,
) -> ApiResult<Vec<Value>> {
    let secs = week::secs_sql("$2", "$3");
    let inw = week::in_window_sql("$2", "$3");
    let sql = format!(
        "SELECT s.game_id, sum({secs})::bigint AS secs, count(DISTINCT s.user_id)::bigint AS n
         FROM play_sessions s JOIN users u ON u.id = s.user_id
         WHERE {inw} AND {counted} AND s.game_id IS NOT NULL AND s.game_id <> ''
         GROUP BY s.game_id
         HAVING count(DISTINCT s.user_id) >= $1 AND sum({secs}) >= 30
         ORDER BY secs DESC, s.game_id",
        counted = COUNTED_USERS,
    );
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(min)
        .bind(w.bounds[0])
        .bind(w.bounds[week::DAYS])
        .fetch_all(&st.db)
        .await?;
    Ok(played_rows(index, cat, rows))
}

fn played_rows(
    index: &SlugIndex,
    cat: &[crate::game_history::CatalogueEntry],
    rows: Vec<(String, i64, i64)>,
) -> Vec<Value> {
    let names = names_for(cat, rows.iter().map(|(id, _, _)| id.as_str()));
    rows.into_iter()
        .filter(|(id, _, _)| names.contains_key(id))
        .map(|(id, s, n)| {
            json!({
                "game_id": id,
                "name": names[&id],
                "slug": slug_for(index, &id),
                "minutes": week::minutes(s),
                "seconds": s,
                "players": n,
            })
        })
        .collect()
}

async fn trending_ids(
    st: &AppState,
    this_w: &week::Window,
    prev_w: &week::Window,
    min: i64,
) -> ApiResult<Vec<String>> {
    let secs = week::secs_sql("$2", "$3");
    let inw = week::in_window_sql("$2", "$3");
    // One scan for this week, one for last week; compared in Rust.
    let sql = format!(
        "SELECT s.game_id, sum({secs})::bigint, count(DISTINCT s.user_id)::bigint
         FROM play_sessions s JOIN users u ON u.id = s.user_id
         WHERE {inw} AND {counted} AND s.game_id IS NOT NULL AND s.game_id <> ''
         GROUP BY s.game_id
         HAVING count(DISTINCT s.user_id) >= $1",
        counted = COUNTED_USERS,
    );
    let this_rows: Vec<(String, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql.clone()))
        .bind(min)
        .bind(this_w.bounds[0])
        .bind(this_w.bounds[week::DAYS])
        .fetch_all(&st.db)
        .await?;
    // Prior week is not threshold-gated on its own player count: a game that
    // jumped from a handful of hours still qualifies if this week meets `min`.
    let secs_prev = week::secs_sql("$1", "$2");
    let inw_prev = week::in_window_sql("$1", "$2");
    let sql_prev = format!(
        "SELECT s.game_id, sum({secs_prev})::bigint
         FROM play_sessions s JOIN users u ON u.id = s.user_id
         WHERE {inw_prev} AND {counted} AND s.game_id IS NOT NULL AND s.game_id <> ''
         GROUP BY s.game_id",
        counted = COUNTED_USERS,
    );
    let prev_rows: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql_prev))
        .bind(prev_w.bounds[0])
        .bind(prev_w.bounds[week::DAYS])
        .fetch_all(&st.db)
        .await?;
    let prev: HashMap<String, i64> = prev_rows.into_iter().collect();
    let ratio = st.cfg.game_trending_ratio;
    let min_secs = st.cfg.game_trending_min_secs;
    let mut out: Vec<(String, i64)> = this_rows
        .into_iter()
        .filter(|(id, now, _)| {
            is_trending(*now, prev.get(id).copied().unwrap_or(0), ratio, min_secs)
        })
        .map(|(id, now, _)| (id, now))
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    // the tab is the same for everyone, so it never carries an 18+ game
    let adult = crate::game_flags::adult_ids(st).await?;
    Ok(out
        .into_iter()
        .filter(|(id, _)| !adult.contains(id))
        .take(24)
        .map(|(id, _)| id)
        .collect())
}

pub fn is_trending(now: i64, prev: i64, ratio: f64, min_secs: i64) -> bool {
    if now < min_secs.max(0) {
        return false;
    }
    let delta = now.saturating_sub(prev.max(0));
    if delta < min_secs.max(0) {
        return false;
    }
    if prev <= 0 {
        return true;
    }
    (now as f64) >= (prev as f64) * ratio.max(1.0)
}

async fn new_to_list(
    st: &AppState,
    index: &SlugIndex,
    cat: &[crate::game_history::CatalogueEntry],
) -> ApiResult<Vec<Value>> {
    let rows: Vec<(String, Option<String>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT DISTINCT ON (game_id) game_id, game_name, created_at
         FROM game_catalogue_history
         WHERE public AND NOT hidden_from_public
           AND action IN ('added', 'manual')
           AND game_id IS NOT NULL AND game_id <> ''
         ORDER BY game_id, created_at DESC",
    )
    .fetch_all(&st.db)
    .await?;
    let mut rows = rows;
    rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(NEW_TO_LIST as usize);
    // Only games still on the public list.
    let live: HashSet<String> = index.canonical.keys().cloned().collect();
    let names = names_for(cat, rows.iter().map(|(id, _, _)| id.as_str()));
    Ok(rows
        .into_iter()
        .filter(|(id, _, _)| live.contains(id) && names.contains_key(id))
        .map(|(id, hist_name, at)| {
            let name = names
                .get(&id)
                .cloned()
                .unwrap_or_else(|| hist_name.unwrap_or_else(|| id.clone()));
            json!({
                "game_id": id,
                "name": name,
                "slug": slug_for(index, &id),
                "at": at,
            })
        })
        .collect())
}

fn names_for<'a>(
    cat: &[crate::game_history::CatalogueEntry],
    ids: impl IntoIterator<Item = &'a str>,
) -> HashMap<String, String> {
    let wanted: HashSet<&str> = ids.into_iter().collect();
    let mut map = HashMap::new();
    if wanted.is_empty() {
        return map;
    }
    for g in cat {
        if wanted.contains(g.id.as_str()) {
            map.insert(g.id.clone(), g.name.clone());
        }
        for alias in &g.aliases {
            if wanted.contains(alias.as_str()) {
                map.insert(alias.clone(), g.name.clone());
            }
        }
    }
    map
}

// ------------------------------------------------------------------ game page API + HTML

async fn page_api(
    State(st): State<AppState>,
    m: crate::auth::MaybeUser,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let index = ensure_slugs(&st).await?;
    let Some(game_id) = resolve_slug(&index, &slug).map(|s| s.to_string()) else {
        return Err(AppError::not_found());
    };
    let viewer = m.0.as_ref().map(|a| a.user.id);
    if crate::game_flags::is_adult(&st, &game_id).await?
        && !crate::game_flags::may_open_page(&st, viewer, &game_id).await?
    {
        return Err(AppError::not_found());
    }
    Ok(Json(page_payload(&st, &index, &game_id, viewer).await?))
}

/// How many of your own finished sessions "Your activity" lists.
const MY_RECENT_SESSIONS: i64 = 5;
/// How many friends "Friends who play" lists.
const FRIENDS_WHO_PLAY: i64 = 5;

/// The signed-in viewer's side of a game page ("Your activity"). Kept apart from
/// [`page_api`] so that response is never built from, or cached with, anyone's own data.
async fn page_me(
    State(st): State<AppState>,
    a: crate::auth::AuthUser,
    Path(slug): Path<String>,
    axum::extract::Query(wq): axum::extract::Query<crate::home::WeekQuery>,
) -> ApiResult<impl IntoResponse> {
    let me = a.user.id;
    st.rate_limit(format!("game-me:{me}"), 240, Duration::from_secs(600))?;
    let index = ensure_slugs(&st).await?;
    let Some(game_id) = resolve_slug(&index, &slug).map(|s| s.to_string()) else {
        return Err(AppError::not_found());
    };
    if crate::game_flags::is_adult(&st, &game_id).await?
        && !crate::game_flags::may_open_page(&st, Some(me), &game_id).await?
    {
        return Err(AppError::not_found());
    }
    // The same rows the viewer's own profile is built from, so the hours and the
    // "Past 7 days" share always match it.
    let tz = week::zone(&st, Some(me), wq.tz.as_deref()).await;
    let mine = crate::api::game_stats(&st, me, &tz)
        .await?
        .into_iter()
        .find(|g| g.game_id == game_id);
    let recent: Vec<(DateTime<Utc>, DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT started_at, ended_at, duration_s::bigint FROM sessions
         WHERE user_id = $1 AND game_id = $2 AND duration_s >= 60
         ORDER BY ended_at DESC LIMIT $3",
    )
    .bind(me)
    .bind(&game_id)
    .bind(MY_RECENT_SESSIONS)
    .fetch_all(&st.db)
    .await?;
    let total_min = mine.as_ref().map_or(0, |g| g.display_min);
    let minutes_7d = mine.as_ref().map_or(0, |g| g.minutes_7d);
    let tenths_7d = mine.as_ref().map_or(0, |g| g.tenths_7d);
    let played = total_min > 0 || minutes_7d > 0 || tenths_7d > 0 || !recent.is_empty();
    let body = json!({
        "game_id": game_id,
        "handle": a.user.handle,
        "played": played,
        "app_linked": crate::home::had_app(&st, me).await?,
        "total_min": total_min,
        "minutes_7d": minutes_7d,
        "tenths_7d": tenths_7d,
        "last_played_at": mine.as_ref().and_then(|g| g.last_played_at),
        "last_session_s": recent.first().map(|r| r.2),
        "recent": recent
            .iter()
            .map(|(started, ended, secs)| json!({ "started_at": started, "ended_at": ended, "duration_s": secs }))
            .collect::<Vec<_>>(),
        "friends": friends_who_play(&st.db, me, &game_id).await?,
    });
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)))
}

/// SQL for [`friends_who_play`]: `$1` the viewer, `$2` the game, `$3` the limit.
///
/// Only accepted friends, and only what the friend's own profile would show this viewer:
/// their games and history are shared, the game is not hidden, neither side blocked the
/// other, the account is in good standing and the 18+ rule allows it. A private profile
/// is still open to friends. Hours are `user_game_stats.display_min`, the profile's number,
/// read per friend for this one game.
/// `OFFSET 0` keeps the planner from flattening that into one sum over everyone who has
/// played the game: each friend is looked up by (user, game) instead.
pub fn friends_who_play_sql() -> String {
    format!(
        "SELECT u.id, u.handle, u.display_name, u.avatar_kind, u.avatar_hash, u.avatar_preset,
                s.display_min
         FROM (SELECT user_b AS id FROM friendships WHERE user_a = $1 AND status = 'accepted'
               UNION ALL
               SELECT user_a FROM friendships WHERE user_b = $1 AND status = 'accepted') f
         JOIN users u ON u.id = f.id
         CROSS JOIN LATERAL (SELECT g.display_min FROM user_game_stats g
                             WHERE g.user_id = u.id AND g.game_id = $2 OFFSET 0) s
         WHERE s.display_min > 0
           AND u.deleted_at IS NULL AND u.banned_at IS NULL AND u.delete_after IS NULL
           AND u.age_review_at IS NULL
           AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now()))
           AND (NOT u.is_test OR (SELECT is_test FROM users WHERE id = $1))
           AND u.share_activity AND {games}
           AND NOT EXISTS (SELECT 1 FROM hidden_games h WHERE h.user_id = u.id AND h.game_id = $2)
           AND NOT EXISTS (SELECT 1 FROM blocks b WHERE (b.blocker = u.id AND b.blocked = $1)
                                                     OR (b.blocker = $1 AND b.blocked = u.id))
           AND {adult_ok}
         ORDER BY s.display_min DESC, u.handle
         LIMIT $3",
        games = crate::account::sql_shows("games"),
        adult_ok = crate::game_flags::sql_visible("$2", "u.id", "$1"),
    )
}

async fn friends_who_play(db: &PgPool, me: uuid::Uuid, game_id: &str) -> ApiResult<Vec<Value>> {
    type Row = (
        uuid::Uuid,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<i16>,
        i64,
    );
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(friends_who_play_sql()))
        .bind(me)
        .bind(game_id)
        .bind(FRIENDS_WHO_PLAY)
        .fetch_all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, handle, display_name, kind, hash, preset, total_min)| {
            json!({
                "handle": handle,
                "display_name": display_name,
                "avatar": crate::avatars::avatar_json(id, kind.as_deref(), hash.as_deref(), preset),
                "total_min": total_min,
            })
        })
        .collect())
}

async fn page_html(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Response {
    let index = match ensure_slugs(&st).await {
        Ok(i) => i,
        Err(e) => return e.into_response(),
    };
    let Some(game_id) = resolve_slug(&index, &slug).map(|s| s.to_string()) else {
        return missing_game_page(&st, &headers, true);
    };
    // An HTML request carries no sign-in, so an 18+ game gets the plain shell: no name
    // in the title or link previews, and no redirect to the slug that spells it. The page
    // script then asks the API, which knows who is looking.
    match crate::game_flags::is_adult(&st, &game_id).await {
        Ok(false) => {}
        Ok(true) => return unnamed_game_page(&st, &headers),
        Err(e) => return e.into_response(),
    }
    let canon = slug_for(&index, &game_id);
    if slugify(&slug) != canon {
        return Redirect::permanent(&format!("/games/{canon}")).into_response();
    }
    let body = match std::fs::read_to_string(st.cfg.site_dir.join(PAGE_HTML)) {
        Ok(p) => crate::ssr::for_host(p, &headers),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    // a game the catalogue no longer has (hidden by staff) gets no content, as in the API
    let listed = match crate::game_history::all_catalogue(&st).await {
        Ok(c) => c.into_iter().find(|g| g.id == game_id).map(|g| g.name),
        Err(_) => None,
    };
    let name = listed.clone().unwrap_or_else(|| game_id.clone());
    let base = st.cfg.canonical_url.trim_end_matches('/');
    let url = format!("{base}/games/{canon}");
    let title = format!("{name} · Fraglink");
    let desc = format!("Hours, players, news and info for {name} on Fraglink.");
    let head = format!(
        "<title>{t}</title><meta name=\"description\" content=\"{d}\">\n\
         <link rel=\"canonical\" href=\"{u}\"><meta property=\"og:type\" content=\"website\">\
         <meta property=\"og:site_name\" content=\"Fraglink\"><meta property=\"og:title\" content=\"{t}\">\
         <meta property=\"og:description\" content=\"{d}\"><meta property=\"og:url\" content=\"{u}\">{social}",
        t = crate::ssr::esc(&title),
        d = crate::ssr::esc(&desc),
        u = crate::ssr::esc(&url),
        social = crate::ssr::social(base, &title, &desc),
    );
    let mut html = match (body.find(SEO_START), body.find(SEO_END)) {
        (Some(a), Some(z)) if a < z => {
            format!("{}{head}{}", &body[..a], &body[z + SEO_END.len()..])
        }
        _ => body,
    };
    if let Some(name) = listed.filter(|_| crate::ssr::allowed(&st, &headers)) {
        match game_block(&st, &game_id, &name).await {
            Ok(inner) => html = crate::ssr::insert(html, "data-game-root>", &inner),
            Err(e) => tracing::warn!("game page content: {}", e.message),
        }
    }
    let mut r = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    r
}

/// The game page shell with nothing about the game in it (18+ games).
fn unnamed_game_page(st: &AppState, headers: &HeaderMap) -> Response {
    let body = match std::fs::read_to_string(st.cfg.site_dir.join(PAGE_HTML)) {
        Ok(p) => crate::ssr::for_host(p, headers),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let head = "<title>Game · Fraglink</title><meta name=\"robots\" content=\"noindex\">";
    let html = match (body.find(SEO_START), body.find(SEO_END)) {
        (Some(a), Some(z)) if a < z => {
            format!("{}{head}{}", &body[..a], &body[z + SEO_END.len()..])
        }
        _ => body,
    };
    let mut r = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    r.headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    r
}

fn missing_game_page(st: &AppState, headers: &HeaderMap, not_found: bool) -> Response {
    let body = match std::fs::read_to_string(st.cfg.site_dir.join(PAGE_HTML)) {
        Ok(p) => crate::ssr::for_host(p, headers),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let title = "Game not found · Fraglink";
    let desc = "That game is not on the Fraglink list.";
    let url = format!("{}/games", st.cfg.canonical_url.trim_end_matches('/'));
    let head = format!(
        "<title>{t}</title><meta name=\"robots\" content=\"noindex\"><meta name=\"description\" content=\"{d}\">\
         <link rel=\"canonical\" href=\"{u}\">",
        t = crate::web::esc(title),
        d = crate::web::esc(desc),
        u = crate::web::esc(&url),
    );
    let html = match (body.find(SEO_START), body.find(SEO_END)) {
        (Some(a), Some(z)) if a < z => {
            format!("{}{head}{}", &body[..a], &body[z + SEO_END.len()..])
        }
        _ => body,
    };
    let status = if not_found {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::OK
    };
    let mut r = (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    r.headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    r
}

async fn page_payload(
    st: &AppState,
    index: &SlugIndex,
    game_id: &str,
    viewer: Option<uuid::Uuid>,
) -> ApiResult<Value> {
    let cat = crate::game_history::all_catalogue(st).await?;
    let Some(game) = cat.into_iter().find(|g| g.id == game_id) else {
        return Err(AppError::not_found());
    };
    increment_views(&st.db, game_id).await;
    ensure_fresh(st, &game.id, game.steam_appid, &game.name).await;
    // that fetch may have just found the game is 18+: check again before answering
    if crate::game_flags::is_adult(st, game_id).await?
        && !crate::game_flags::may_open_page(st, viewer, game_id).await?
    {
        return Err(AppError::not_found());
    }
    let (this_w, _) = windows(st);
    let min = min_players(st);
    let stats = public_stats(st, game_id, &this_w).await?;
    let show_stats = !stats.is_null();
    let board_n = public_board_count(&st.db, game_id, &this_w, viewer).await?;
    let show_top = board_n >= min;
    let top = if show_top {
        Value::Array(top_players(&st.db, game_id, &this_w, TOP_PLAYERS, viewer).await?)
    } else {
        Value::Null
    };
    let (info, info_source) = game_info(st, game_id, game.steam_appid).await?;
    let (news, news_source) = game_news(st, game_id).await?;
    let (description, description_source, description_url) = game_blurb(st, game_id).await?;
    let store = official_link(st, game_id, game.steam_appid).await?;
    Ok(json!({
        "game_id": game.id,
        "name": game.name,
        "slug": slug_for(index, &game.id),
        "steam_appid": game.steam_appid,
        "verified": crate::game_flags::is_verified(st, game_id).await?,
        "stats_visible": show_stats,
        "stats": stats,
        "top_players_visible": show_top,
        "top_players": top,
        "info": info,
        "info_source": info_source,
        "description": description,
        "description_source": description_source,
        "description_url": description_url,
        "store": store,
        "news": news,
        "news_source": news_source,
        "week_tz": st.cfg.public_week_tz,
        "min_players": min,
    }))
}

/// The community figures anyone may see, or null until [`min_players`] people have played.
async fn public_stats(st: &AppState, game_id: &str, this_w: &week::Window) -> ApiResult<Value> {
    let all = all_time(&st.db, game_id).await?;
    if all.players < min_players(st) {
        return Ok(Value::Null);
    }
    let players_week = players_this_week(&st.db, game_id, this_w).await?;
    Ok(json!({
        "total_seconds": if all.has_imported { all.total_min * 60 } else { all.tracked_s },
        "total_minutes": all.total_min,
        "tracked_seconds": all.tracked_s,
        "tracked_minutes": week::minutes(all.tracked_s),
        "has_imported": all.has_imported,
        "sessions": all.sessions,
        "players_this_week": players_week,
    }))
}

/// What a game page says in its HTML. Top players are deliberately left to the script.
async fn game_block(st: &AppState, game_id: &str, name: &str) -> ApiResult<String> {
    let (this_w, _) = windows(st);
    let s = public_stats(st, game_id, &this_w).await?;
    let mut out = format!("<h1>{}</h1>", crate::ssr::esc(name));
    if !s.is_null() {
        let n = |k: &str| s[k].as_i64().unwrap_or(0);
        out += &format!(
            "<dl><dt>Community total on Fraglink</dt><dd>{}</dd><dt>Players in the past 7 days</dt><dd>{}</dd><dt>Tracked sessions</dt><dd>{}</dd></dl>",
            crate::ssr::time(n("total_minutes")),
            crate::hours::group(n("players_this_week")),
            crate::hours::group(n("sessions")),
        );
    }
    out += "<p><a href=\"/games\">All games on Fraglink</a></p>";
    Ok(out)
}

async fn increment_views(db: &PgPool, game_id: &str) {
    let _ = sqlx::query(
        "INSERT INTO game_page_views (game_id, views, last_viewed_at)
         VALUES ($1, 1, now())
         ON CONFLICT (game_id) DO UPDATE SET
           views = game_page_views.views + 1,
           last_viewed_at = now()",
    )
    .bind(game_id)
    .execute(db)
    .await;
}

async fn ensure_fresh(st: &AppState, game_id: &str, appid: Option<u32>, name: &str) {
    let due = game_needs_refresh(st, game_id, appid, st.cfg.game_news_ttl_secs)
        .await
        .unwrap_or(true);
    if !due {
        return;
    }
    let empty = cache_is_empty(st, game_id).await && can_wait_for_fetch(st, game_id, appid);
    let st2 = st.clone();
    let id = game_id.to_string();
    let n = name.to_string();
    let handle = tokio::spawn(async move {
        if let Err(e) = refresh_game(&st2, &id, appid, Some(&n)).await {
            tracing::debug!("game feed {id}: {e}");
        }
    });
    if empty {
        let _ = tokio::time::timeout(VIEW_WAIT, handle).await;
    }
}

fn can_wait_for_fetch(st: &AppState, game_id: &str, appid: Option<u32>) -> bool {
    let https = |u: &str| u.starts_with("https://");
    (appid.is_some() && st.cfg.steam_store_url.as_deref().is_some_and(https))
        || (appid.is_some() && https(&st.cfg.steam_api_base))
        || (appid.is_none() && st.cfg.wikipedia_url.as_deref().is_some_and(https))
        || crate::game_feed_defaults::official_news_url(game_id).is_some()
}

async fn cache_is_empty(st: &AppState, game_id: &str) -> bool {
    let row: Option<(Option<bool>, Option<bool>)> =
        sqlx::query_as("SELECT details_ok, news_ok FROM game_feed_cache WHERE game_id = $1")
            .bind(game_id)
            .fetch_optional(&st.db)
            .await
            .ok()
            .flatten();
    !matches!(row, Some((Some(true), _)) | Some((_, Some(true))))
}

// ------------------------------------------------------------------ info + news

#[derive(sqlx::FromRow)]
struct MetaRow {
    slug: Option<String>,
    developer: Option<String>,
    publisher: Option<String>,
    release_date: Option<String>,
    genres: Option<String>,
    platforms: Option<String>,
    news_feed_url: Option<String>,
    description: Option<String>,
    official_url: Option<String>,
}

async fn load_meta(db: &PgPool, game_id: &str) -> ApiResult<Option<MetaRow>> {
    Ok(sqlx::query_as(
        "SELECT slug, developer, publisher, release_date, genres, platforms, news_feed_url, description, official_url
         FROM game_page_meta WHERE game_id = $1",
    )
    .bind(game_id)
    .fetch_optional(db)
    .await?)
}

async fn game_info(
    st: &AppState,
    game_id: &str,
    appid: Option<u32>,
) -> ApiResult<(Value, Option<String>)> {
    let resolved = crate::game_meta::resolve_one(st, game_id).await?;
    let meta = load_meta(&st.db, game_id).await?;
    let cached: Option<(Option<Value>, Option<bool>)> =
        sqlx::query_as("SELECT details_json, details_ok FROM game_feed_cache WHERE game_id = $1")
            .bind(game_id)
            .fetch_optional(&st.db)
            .await
            .map_err(|e| {
                tracing::error!(error = ?e, game_id, "game info cache lookup failed");
                e
            })?;
    let details = cached
        .as_ref()
        .and_then(|(j, ok)| if *ok == Some(true) { j.clone() } else { None });
    let wiki = details
        .as_ref()
        .and_then(crate::game_wiki::bits_from_cached);
    let has_over = meta.as_ref().is_some_and(|m| {
        m.developer.as_ref().is_some_and(|s| !s.trim().is_empty())
            || m.publisher.as_ref().is_some_and(|s| !s.trim().is_empty())
            || m.release_date
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty())
            || m.genres.as_ref().is_some_and(|s| !s.trim().is_empty())
            || m.platforms.as_ref().is_some_and(|s| !s.trim().is_empty())
    });
    let info = json!({
        "developer": resolved.developer,
        "publisher": resolved.publisher,
        "release_date": resolved.release_date,
        "genres": resolved.genres,
        "platforms": resolved.platforms,
    });
    let empty = resolved.developer.is_none()
        && resolved.publisher.is_none()
        && resolved.release_date.is_none()
        && resolved.genres.is_none()
        && resolved.platforms.is_none();
    let source = if empty {
        None
    } else if has_over {
        Some("Edited".to_string())
    } else if appid.is_some() && details.is_some() && wiki.is_none() {
        Some("Store listing".to_string())
    } else if wiki.is_some() {
        Some("Wikipedia".to_string())
    } else if details.is_some() {
        Some("Store listing".to_string())
    } else if resolved.genres.is_some() {
        Some("Catalogue".to_string())
    } else {
        None
    };
    Ok((info, source))
}

async fn game_blurb(
    st: &AppState,
    game_id: &str,
) -> ApiResult<(Option<String>, Option<String>, Option<String>)> {
    let meta = load_meta(&st.db, game_id).await?;
    if let Some(d) = meta
        .as_ref()
        .and_then(|m| m.description.as_ref())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return Ok((Some(d.to_string()), Some("Edited".into()), None));
    }
    let cached: Option<(Option<Value>, Option<bool>)> =
        sqlx::query_as("SELECT details_json, details_ok FROM game_feed_cache WHERE game_id = $1")
            .bind(game_id)
            .fetch_optional(&st.db)
            .await?;
    let details = cached
        .as_ref()
        .and_then(|(j, ok)| if *ok == Some(true) { j.clone() } else { None });
    let Some(v) = details else {
        return Ok((None, None, None));
    };
    if let Some(w) = crate::game_wiki::bits_from_cached(&v) {
        if let Some(extract) = w.extract {
            return Ok((Some(extract), Some("Wikipedia".into()), w.url));
        }
    }
    if let Some(s) = short_description(&v) {
        return Ok((Some(s), Some("Store listing".into()), None));
    }
    Ok((None, None, None))
}

async fn official_link(st: &AppState, game_id: &str, appid: Option<u32>) -> ApiResult<Value> {
    let meta = load_meta(&st.db, game_id).await?;
    if let Some(url) = meta
        .as_ref()
        .and_then(|m| m.official_url.as_ref())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return Ok(json!({
            "url": url,
            "label": crate::game_feed_defaults::official_link_label(url),
        }));
    }
    if let Some(id) = appid {
        let url = format!("https://store.steampowered.com/app/{id}");
        return Ok(json!({
            "url": url,
            "label": "View on Steam",
        }));
    }
    if let Some(url) = crate::game_feed_defaults::official_site_url(game_id) {
        return Ok(json!({
            "url": url,
            "label": crate::game_feed_defaults::official_link_label(url),
        }));
    }
    let cached: Option<(Option<Value>, Option<bool>)> =
        sqlx::query_as("SELECT details_json, details_ok FROM game_feed_cache WHERE game_id = $1")
            .bind(game_id)
            .fetch_optional(&st.db)
            .await?;
    let details = cached
        .as_ref()
        .and_then(|(j, ok)| if *ok == Some(true) { j.clone() } else { None });
    if let Some(v) = details.as_ref() {
        if let Some(w) = crate::game_wiki::bits_from_cached(v) {
            if let Some(url) = w.official_url {
                return Ok(json!({
                    "url": url,
                    "label": crate::game_feed_defaults::official_link_label(&url),
                }));
            }
        }
        if let Some(url) = website_from_details(v) {
            return Ok(json!({
                "url": url,
                "label": crate::game_feed_defaults::official_link_label(&url),
            }));
        }
    }
    Ok(Value::Null)
}

#[derive(Default, Clone)]
pub struct InfoBits {
    pub developer: Option<String>,
    pub publisher: Option<String>,
    pub release_date: Option<String>,
    pub genres: Option<String>,
    pub platforms: Option<String>,
}

pub(crate) fn info_from_details(v: &Value) -> InfoBits {
    let data = if v.get("developers").is_some() || v.get("genres").is_some() {
        v
    } else {
        // raw appdetails wrapper: { "730": { "success": true, "data": {..} } }
        v.as_object()
            .and_then(|m| m.values().next())
            .and_then(|x| x.get("data"))
            .unwrap_or(v)
    };
    let list = |key: &str| -> Option<String> {
        if let Some(s) = data.get(key).and_then(|x| x.as_str()) {
            let t = s.trim();
            return if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            };
        }
        let arr = data.get(key)?.as_array()?;
        let parts: Vec<String> = arr
            .iter()
            .filter_map(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(", "))
        }
    };
    let genres = data.get("genres").and_then(|g| {
        let arr = g.as_array()?;
        let parts: Vec<String> = arr
            .iter()
            .filter_map(|x| x.get("description").and_then(|d| d.as_str()))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(", "))
        }
    });
    let platforms = data.get("platforms").and_then(|p| {
        let mut out = Vec::new();
        if p.get("windows").and_then(|x| x.as_bool()) == Some(true) {
            out.push("Windows");
        }
        if p.get("mac").and_then(|x| x.as_bool()) == Some(true) {
            out.push("macOS");
        }
        if p.get("linux").and_then(|x| x.as_bool()) == Some(true) {
            out.push("Linux");
        }
        if out.is_empty() {
            None
        } else {
            Some(out.join(", "))
        }
    });
    let release = data
        .pointer("/release_date/date")
        .and_then(|d| d.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    InfoBits {
        developer: list("developers").or_else(|| list("developer")),
        publisher: list("publishers").or_else(|| list("publisher")),
        release_date: release.or_else(|| {
            data.get("release_date")
                .and_then(|d| d.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        }),
        genres: genres.or_else(|| list("genres")),
        platforms: platforms.or_else(|| list("platforms")),
    }
}

pub fn short_description(v: &Value) -> Option<String> {
    let data = if v.get("short_description").is_some() || v.get("extract").is_some() {
        v
    } else {
        v.as_object()
            .and_then(|m| m.values().next())
            .and_then(|x| x.get("data"))
            .unwrap_or(v)
    };
    data.get("short_description")
        .or_else(|| data.get("extract"))
        .and_then(|s| s.as_str())
        .map(crate::game_wiki::trim_extract)
        .filter(|s| !s.is_empty())
}

pub fn website_from_details(v: &Value) -> Option<String> {
    let data = if v.get("website").is_some() || v.get("official_url").is_some() {
        v
    } else {
        v.as_object()
            .and_then(|m| m.values().next())
            .and_then(|x| x.get("data"))
            .unwrap_or(v)
    };
    data.get("website")
        .or_else(|| data.get("official_url"))
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && parse_public_http_url(s).is_some())
        .map(|s| s.to_string())
}

pub fn split_list(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in s.split([',', ';', '/', '|']) {
        let t = part.trim();
        if t.is_empty() {
            continue;
        }
        if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
    }
    out
}

/// News older than this is left off game pages.
const NEWS_MAX_AGE_DAYS: i64 = 365;

/// Items without a readable date are kept: their age is unknown.
fn is_stale_news(item: &Value, now: DateTime<Utc>) -> bool {
    item["at"]
        .as_str()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .is_some_and(|at| at < now - chrono::Duration::days(NEWS_MAX_AGE_DAYS))
}

async fn game_news(st: &AppState, game_id: &str) -> ApiResult<(Vec<Value>, Option<String>)> {
    let meta = load_meta(&st.db, game_id).await?;
    let custom = meta
        .as_ref()
        .and_then(|m| m.news_feed_url.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| !crate::game_feed_defaults::ignore_admin_news_url(game_id, s));
    let row: Option<(Option<Value>, Option<bool>, Option<String>)> = sqlx::query_as(
        "SELECT news_json, news_ok, news_kind FROM game_feed_cache WHERE game_id = $1",
    )
    .bind(game_id)
    .fetch_optional(&st.db)
    .await?;
    let items = row
        .as_ref()
        .filter(|r| r.1 == Some(true))
        .and_then(|r| r.0.as_ref())
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    // Cached rows fetched before the English-only filter can still hold
    // Russian (and other) posts, so filter again on the way out.
    // Third-party feeds choose these links: only web addresses become an href.
    let now = Utc::now();
    let items: Vec<Value> = english_news(items)
        .into_iter()
        .filter(|it| !is_stale_news(it, now))
        .map(|mut it| {
            if !it["url"].as_str().is_some_and(is_web_link) {
                it["url"] = json!("");
            }
            it
        })
        .collect();
    if items.is_empty() {
        return Ok((Vec::new(), None));
    }
    let kind = row.and_then(|r| r.2);
    // Other feeds get no label: the panel is already headed "News".
    let source = if custom.is_some() {
        Some("News feed".to_string())
    } else if kind.as_deref() == Some("steam") {
        Some("Official news".to_string())
    } else {
        None
    };
    Ok((items, source))
}

// ------------------------------------------------------------------ outbound fetch (catalogue app ids only)

fn maybe_refresh_feeds(st: &AppState) {
    // tab load: refresh a handful of stale catalogue games in the background.
    let st = st.clone();
    tokio::spawn(async move {
        if let Err(e) = refresh_stale(&st, 4).await {
            tracing::debug!("game feed refresh: {e}");
        }
    });
}

async fn refresh_stale(st: &AppState, n: usize) -> anyhow::Result<()> {
    let cat = match crate::game_history::all_catalogue(st).await {
        Ok(c) => c,
        Err(_) => return Ok(()),
    };
    let store_ttl = Duration::from_secs(st.cfg.game_store_ttl_secs);
    let news_ttl = Duration::from_secs(st.cfg.game_news_ttl_secs);
    let miss_ttl = Duration::from_secs(st.cfg.game_feed_miss_ttl_secs);
    let now = Utc::now();
    let stale = |ok: Option<bool>, at: Option<DateTime<Utc>>, ttl: Duration| -> bool {
        match (ok, at) {
            (None, _) | (_, None) => true,
            (Some(true), Some(t)) => now.signed_duration_since(t).to_std().unwrap_or(ttl) >= ttl,
            (Some(false), Some(t)) => {
                now.signed_duration_since(t).to_std().unwrap_or(miss_ttl) >= miss_ttl
            }
        }
    };
    let mut did = 0;
    for g in cat {
        if did >= n {
            break;
        }
        let meta = load_meta(&st.db, &g.id).await.ok().flatten();
        let has_feed = meta
            .as_ref()
            .and_then(|m| m.news_feed_url.as_deref())
            .is_some_and(|s| {
                !s.trim().is_empty() && !crate::game_feed_defaults::ignore_admin_news_url(&g.id, s)
            })
            || crate::game_feed_defaults::official_news_url(&g.id).is_some();
        if g.steam_appid.is_none() && !has_feed {
            continue;
        }
        let row: Option<(
            Option<bool>,
            Option<DateTime<Utc>>,
            Option<bool>,
            Option<DateTime<Utc>>,
        )> = sqlx::query_as(
            "SELECT details_ok, details_fetched_at, news_ok, news_fetched_at
             FROM game_feed_cache WHERE game_id = $1",
        )
        .bind(&g.id)
        .fetch_optional(&st.db)
        .await
        .ok()
        .flatten();
        let need = match row {
            None => true,
            Some((dok, dat, nok, nat)) => {
                (g.steam_appid.is_some() && stale(dok, dat, store_ttl))
                    || ((g.steam_appid.is_some() || has_feed) && stale(nok, nat, news_ttl))
            }
        };
        if !need {
            continue;
        }
        refresh_game(st, &g.id, g.steam_appid, Some(&g.name)).await?;
        did += 1;
    }
    Ok(())
}

pub(crate) async fn refresh_game(
    st: &AppState,
    game_id: &str,
    appid: Option<u32>,
    name: Option<&str>,
) -> anyhow::Result<()> {
    let meta = load_meta(&st.db, game_id).await.ok().flatten();
    let admin_feed = meta
        .as_ref()
        .and_then(|m| m.news_feed_url.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| !crate::game_feed_defaults::ignore_admin_news_url(game_id, s))
        .map(|s| s.to_string());
    let curated = crate::game_feed_defaults::official_news_url(game_id).map(|s| s.to_string());
    if let Some(a) = appid {
        if !allowed_appid(st, a) {
            anyhow::bail!("appid {a} is not on the catalogue allow-list");
        }
        refresh_store(st, game_id, a).await?;
        let _ = copy_steam_details(st, game_id, a).await;
    } else {
        let label = name.unwrap_or(game_id);
        let _ = crate::game_wiki::refresh_wiki(st, game_id, label).await;
    }
    let mut news_ok = false;
    if let Some(url) = admin_feed.as_deref() {
        news_ok =
            refresh_rss(st, game_id, url, false).await.is_ok() && news_cache_ok(st, game_id).await;
    }
    if !news_ok {
        if let Some(url) = curated.as_deref() {
            if admin_feed.as_deref() != Some(url) {
                news_ok = refresh_rss(st, game_id, url, true).await.is_ok()
                    && news_cache_ok(st, game_id).await;
            }
        }
    }
    if !news_ok {
        if let Some(a) = appid {
            refresh_steam_news(st, game_id, a).await?;
            let _ = copy_steam_news(st, game_id, a).await;
        }
    }
    Ok(())
}

async fn news_cache_ok(st: &AppState, game_id: &str) -> bool {
    let ok: Option<bool> =
        sqlx::query_scalar("SELECT news_ok FROM game_feed_cache WHERE game_id = $1")
            .bind(game_id)
            .fetch_optional(&st.db)
            .await
            .ok()
            .flatten()
            .flatten();
    ok == Some(true)
}

async fn sibling_ids(st: &AppState, appid: u32, except: &str) -> Vec<String> {
    let cat = crate::game_history::all_catalogue(st)
        .await
        .unwrap_or_default();
    cat.into_iter()
        .filter(|g| g.steam_appid == Some(appid) && g.id != except)
        .map(|g| g.id)
        .collect()
}

async fn copy_steam_details(st: &AppState, from_id: &str, appid: u32) -> anyhow::Result<()> {
    let row: Option<(Option<Value>, Option<bool>)> =
        sqlx::query_as("SELECT details_json, details_ok FROM game_feed_cache WHERE game_id = $1")
            .bind(from_id)
            .fetch_optional(&st.db)
            .await?;
    let Some((Some(data), Some(true))) = row else {
        return Ok(());
    };
    for id in sibling_ids(st, appid, from_id).await {
        upsert_details(
            st,
            &id,
            Some(appid as i32),
            Some(&data),
            true,
            Some("steam"),
        )
        .await?;
    }
    Ok(())
}

async fn copy_steam_news(st: &AppState, from_id: &str, appid: u32) -> anyhow::Result<()> {
    let row: Option<(Option<Value>, Option<bool>)> =
        sqlx::query_as("SELECT news_json, news_ok FROM game_feed_cache WHERE game_id = $1")
            .bind(from_id)
            .fetch_optional(&st.db)
            .await?;
    let Some((Some(items), Some(true))) = row else {
        return Ok(());
    };
    let arr = items.as_array().cloned().unwrap_or_default();
    for id in sibling_ids(st, appid, from_id).await {
        upsert_news(st, &id, &arr, true, "steam").await?;
    }
    Ok(())
}

pub(crate) fn gate_available(st: &AppState) -> bool {
    st.feed_gate
        .available(st.cfg.game_feed_per_min.max(1), Duration::from_secs(60))
}

/// Whether store, news, or (for non-Steam) Wikipedia data is missing or stale.
pub(crate) async fn game_needs_refresh(
    st: &AppState,
    game_id: &str,
    appid: Option<u32>,
    news_ttl: u64,
) -> anyhow::Result<bool> {
    let meta = load_meta(&st.db, game_id).await.ok().flatten();
    let has_feed = meta
        .as_ref()
        .and_then(|m| m.news_feed_url.as_deref())
        .is_some_and(|s| {
            !s.trim().is_empty() && !crate::game_feed_defaults::ignore_admin_news_url(game_id, s)
        })
        || crate::game_feed_defaults::official_news_url(game_id).is_some();
    let need_details = appid.is_some() || st.cfg.wikipedia_url.is_some();
    let need_news = appid.is_some() || has_feed;
    if !need_details && !need_news {
        return Ok(false);
    }
    if need_details
        && cache_due(
            st,
            game_id,
            "details_ok",
            "details_fetched_at",
            st.cfg.game_store_ttl_secs,
        )
        .await?
    {
        return Ok(true);
    }
    if need_details
        && appid.is_none()
        && crate::game_wiki::cached_wiki_outdated(st, game_id).await?
    {
        return Ok(true);
    }
    if need_news && cache_due(st, game_id, "news_ok", "news_fetched_at", news_ttl).await? {
        return Ok(true);
    }
    Ok(false)
}

fn allowed_appid(st: &AppState, appid: u32) -> bool {
    let g = st.art_appids.lock().unwrap_or_else(|e| e.into_inner());
    g.contains(appid)
}

async fn refresh_store(st: &AppState, game_id: &str, appid: u32) -> anyhow::Result<()> {
    if !cache_due(
        st,
        game_id,
        "details_ok",
        "details_fetched_at",
        st.cfg.game_store_ttl_secs,
    )
    .await?
    {
        return Ok(());
    }
    let Some(base) = st.cfg.steam_store_url.clone() else {
        return Ok(());
    };
    if !acquire(st) {
        return Ok(());
    }
    let url = steam_appdetails_url(&base, appid);
    let body = fetch_text(&url).await;
    match body.and_then(|t| parse_appdetails(&t, appid)) {
        Ok(data) => {
            upsert_details(
                st,
                game_id,
                Some(appid as i32),
                Some(&data),
                true,
                Some("steam"),
            )
            .await?;
        }
        Err(e) => {
            tracing::debug!("store {appid}: {e}");
            upsert_details(st, game_id, Some(appid as i32), None, false, Some("steam")).await?;
        }
    }
    Ok(())
}

/// Steam store `appdetails` URL. `l=english` and `cc=us` pin the CDN cache key
/// so a prior Russian (or other localized) hit cannot leak onto game pages.
pub(crate) fn steam_appdetails_url(base: &str, appid: u32) -> String {
    format!("{base}/api/appdetails?appids={appid}&l=english&cc=us")
}

pub fn parse_appdetails(text: &str, appid: u32) -> anyhow::Result<Value> {
    let v: Value = serde_json::from_str(text)?;
    let d = v
        .get(appid.to_string())
        .ok_or_else(|| anyhow::anyhow!("no app entry"))?;
    if d.get("success").and_then(|s| s.as_bool()) != Some(true) {
        anyhow::bail!("success=false");
    }
    Ok(d.get("data").cloned().unwrap_or(json!({})))
}

async fn refresh_steam_news(st: &AppState, game_id: &str, appid: u32) -> anyhow::Result<()> {
    if !cache_due(
        st,
        game_id,
        "news_ok",
        "news_fetched_at",
        st.cfg.game_news_ttl_secs,
    )
    .await?
    {
        return Ok(());
    }
    if !acquire(st) {
        return Ok(());
    }
    let url = steam_news_url(&st.cfg.steam_api_base, appid);
    match fetch_text(&url)
        .await
        .and_then(|t| parse_steam_news(&t, appid))
    {
        Ok(items) => {
            upsert_news(st, game_id, &items, true, "steam").await?;
        }
        Err(e) => {
            tracing::debug!("steam news {appid}: {e}");
            upsert_news(st, game_id, &[], false, "steam").await?;
        }
    }
    Ok(())
}

/// Steam news for one app. `l=english` asks for English headlines; parse still
/// drops leftover foreign titles and feeds.
pub(crate) fn steam_news_url(api_base: &str, appid: u32) -> String {
    format!(
        "{}/ISteamNews/GetNewsForApp/v2/?appid={appid}&count={STEAM_NEWS_FETCH}&maxlength=400&format=json&l=english",
        api_base.trim_end_matches('/')
    )
}

pub fn parse_steam_news(text: &str, appid: u32) -> anyhow::Result<Vec<Value>> {
    let v: Value = serde_json::from_str(text)?;
    let items = v
        .pointer("/appnews/newsitems")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for it in items {
        if out.len() >= MAX_NEWS {
            break;
        }
        let foreign_feed = ["feedname", "feedlabel"].iter().any(|k| {
            it.get(*k)
                .and_then(|f| f.as_str())
                .is_some_and(foreign_feed_name)
        });
        if foreign_feed {
            continue;
        }
        let title = it
            .get("title")
            .and_then(|t| t.as_str())
            .unwrap_or("Update")
            .trim();
        if title.is_empty() || !looks_english(title) {
            continue;
        }
        let gid = it.get("gid").and_then(|g| g.as_str()).unwrap_or("");
        let url = if !gid.is_empty() {
            format!("https://store.steampowered.com/news/app/{appid}/view/{gid}")
        } else {
            it.get("url")
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .to_string()
        };
        let date = it
            .get("date")
            .and_then(|d| d.as_i64())
            .and_then(|s| DateTime::from_timestamp(s, 0).map(|t| t.to_rfc3339()));
        out.push(json!({
            "title": clean_news_title(title).chars().take(200).collect::<String>(),
            "url": url,
            "at": date,
        }));
    }
    Ok(out)
}

async fn refresh_rss(
    st: &AppState,
    game_id: &str,
    raw_url: &str,
    force: bool,
) -> anyhow::Result<()> {
    if !force
        && !cache_due(
            st,
            game_id,
            "news_ok",
            "news_fetched_at",
            st.cfg.game_news_ttl_secs,
        )
        .await?
    {
        return Ok(());
    }
    let url = parse_public_http_url(raw_url).ok_or_else(|| anyhow::anyhow!("unsafe news URL"))?;
    if !acquire(st) {
        return Ok(());
    }
    match fetch_follow(url.as_str())
        .await
        .and_then(|t| parse_feed(&t).map_err(|e| anyhow::anyhow!(e)))
    {
        Ok(items) => {
            // Drop other languages before the per-game filters cap the list.
            let items: Vec<Value> = items
                .into_iter()
                .filter(|it| {
                    it.get("title")
                        .and_then(|t| t.as_str())
                        .is_none_or(looks_english)
                })
                .collect();
            let items = crate::game_feed_defaults::refine_news(game_id, url.as_str(), items);
            upsert_news(st, game_id, &items, true, "rss").await?;
        }
        Err(e) => {
            tracing::debug!("rss {game_id}: {e}");
            upsert_news(st, game_id, &[], false, "rss").await?;
        }
    }
    Ok(())
}

pub(crate) fn acquire(st: &AppState) -> bool {
    st.feed_gate
        .try_acquire(st.cfg.game_feed_per_min.max(1), Duration::from_secs(60))
}

/// Wait until the shared feed gate has a free slot, then consume it.
/// Used by Wikipedia/Wikidata follow-up lookups so a refresh is not abandoned
/// mid-game when the 30 req/min window is full.
pub(crate) async fn acquire_wait(st: &AppState, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if acquire(st) {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        let hint = st
            .feed_gate
            .wait_hint(st.cfg.game_feed_per_min.max(1), Duration::from_secs(60));
        let slice = hint
            .max(Duration::from_millis(50))
            .min(Duration::from_millis(500))
            .min(timeout.saturating_sub(start.elapsed()));
        if slice.is_zero() {
            return acquire(st);
        }
        tokio::time::sleep(slice).await;
    }
}

/// When a store/news cache field should next be fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DueAt {
    /// No row or no timestamp: due immediately.
    Now,
    /// This game has no source the warmer can fetch.
    Never,
    At(DateTime<Utc>),
}

impl DueAt {
    pub fn is_due(self, now: DateTime<Utc>) -> bool {
        match self {
            DueAt::Now => true,
            DueAt::Never => false,
            DueAt::At(t) => now >= t,
        }
    }

    pub fn to_sql(self) -> String {
        match self {
            DueAt::Now => "-infinity".into(),
            DueAt::Never => "infinity".into(),
            DueAt::At(t) => t.to_rfc3339(),
        }
    }

    fn sooner(self, other: DueAt) -> DueAt {
        match (self, other) {
            (DueAt::Now, _) | (_, DueAt::Now) => DueAt::Now,
            (DueAt::Never, x) | (x, DueAt::Never) => x,
            (DueAt::At(a), DueAt::At(b)) => DueAt::At(a.min(b)),
        }
    }
}

/// Success uses `ttl`; failures back off from `miss_ttl` up to `BACKOFF_CAP_SECS`.
pub fn field_due_at(
    ok: Option<bool>,
    at: Option<DateTime<Utc>>,
    fails: i32,
    ttl_secs: u64,
    miss_ttl_secs: u64,
) -> DueAt {
    let Some(at) = at else {
        return DueAt::Now;
    };
    if ok == Some(true) {
        return DueAt::At(at + chrono::Duration::seconds(ttl_secs as i64));
    }
    let exp = fails.max(0) as u32;
    let factor = 2u64.saturating_pow(exp.min(5));
    let wait = miss_ttl_secs.saturating_mul(factor).min(BACKOFF_CAP_SECS) as i64;
    DueAt::At(at + chrono::Duration::seconds(wait))
}

pub(crate) fn has_news_source(game_id: &str, admin_feed: Option<&str>) -> bool {
    let admin = admin_feed
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| !crate::game_feed_defaults::ignore_admin_news_url(game_id, s));
    admin.is_some() || crate::game_feed_defaults::official_news_url(game_id).is_some()
}

/// TTLs used to compute the warmer's next_due_at.
pub struct WarmTtls {
    pub wikipedia: bool,
    pub store_ttl: u64,
    pub news_ttl: u64,
    pub miss_ttl: u64,
}

/// Cache timestamps used to compute the warmer's next_due_at.
pub struct CacheTimes {
    pub details_ok: Option<bool>,
    pub details_at: Option<DateTime<Utc>>,
    pub details_fails: i32,
    pub news_ok: Option<bool>,
    pub news_at: Option<DateTime<Utc>>,
    pub news_fails: i32,
}

impl CacheTimes {
    pub fn from_row(
        row: (
            Option<bool>,
            Option<DateTime<Utc>>,
            i32,
            Option<bool>,
            Option<DateTime<Utc>>,
            i32,
        ),
    ) -> Self {
        Self {
            details_ok: row.0,
            details_at: row.1,
            details_fails: row.2,
            news_ok: row.3,
            news_at: row.4,
            news_fails: row.5,
        }
    }
}

/// When the warmer should next look at this catalogue game (warmer news TTL).
pub fn compute_warm_due_at(
    game_id: &str,
    appid: Option<u32>,
    admin_feed: Option<&str>,
    row: Option<CacheTimes>,
    ttl: &WarmTtls,
) -> DueAt {
    let need_details = appid.is_some() || ttl.wikipedia;
    let need_news = appid.is_some() || has_news_source(game_id, admin_feed);
    if !need_details && !need_news {
        return DueAt::Never;
    }
    let Some(row) = row else {
        return DueAt::Now;
    };
    let mut due = DueAt::Never;
    if need_details {
        due = due.sooner(field_due_at(
            row.details_ok,
            row.details_at,
            row.details_fails,
            ttl.store_ttl,
            ttl.miss_ttl,
        ));
    }
    if need_news {
        due = due.sooner(field_due_at(
            row.news_ok,
            row.news_at,
            row.news_fails,
            ttl.news_ttl,
            ttl.miss_ttl,
        ));
    }
    due
}

/// Keep the warmer queue in sync after a cache write. No-op if the game is
/// not on the queue yet (the next rebuild will pick it up).
pub(crate) async fn sync_warm_queue_due(st: &AppState, game_id: &str) -> anyhow::Result<()> {
    let cache: Option<(
        Option<i32>,
        Option<bool>,
        Option<DateTime<Utc>>,
        i32,
        Option<bool>,
        Option<DateTime<Utc>>,
        i32,
    )> = sqlx::query_as(
        "SELECT steam_appid, details_ok, details_fetched_at, details_fail_count,
                news_ok, news_fetched_at, news_fail_count
         FROM game_feed_cache WHERE game_id = $1",
    )
    .bind(game_id)
    .fetch_optional(&st.db)
    .await?;
    let appid = cache.as_ref().and_then(|r| r.0).map(|n| n as u32);
    let row = cache.map(|r| CacheTimes::from_row((r.1, r.2, r.3, r.4, r.5, r.6)));
    let meta = load_meta(&st.db, game_id).await.ok().flatten();
    let admin = meta.as_ref().and_then(|m| m.news_feed_url.as_deref());
    let due = compute_warm_due_at(
        game_id,
        appid,
        admin,
        row,
        &WarmTtls {
            wikipedia: st.cfg.wikipedia_url.is_some(),
            store_ttl: st.cfg.game_store_ttl_secs,
            news_ttl: st.cfg.game_warmer_news_ttl_secs,
            miss_ttl: st.cfg.game_feed_miss_ttl_secs,
        },
    );
    sqlx::query("UPDATE game_warm_queue SET next_due_at = $2::timestamptz WHERE game_id = $1")
        .bind(game_id)
        .bind(due.to_sql())
        .execute(&st.db)
        .await?;
    Ok(())
}

pub(crate) async fn cache_due(
    st: &AppState,
    game_id: &str,
    ok_col: &str,
    at_col: &str,
    ttl: u64,
) -> anyhow::Result<bool> {
    // Column names are from a fixed allow-list, never user input.
    let sql = if ok_col == "details_ok" && at_col == "details_fetched_at" {
        "SELECT details_ok, details_fetched_at, details_fail_count FROM game_feed_cache WHERE game_id = $1"
    } else if ok_col == "news_ok" && at_col == "news_fetched_at" {
        "SELECT news_ok, news_fetched_at, news_fail_count FROM game_feed_cache WHERE game_id = $1"
    } else {
        anyhow::bail!("unknown cache columns");
    };
    let row: Option<(Option<bool>, Option<DateTime<Utc>>, i32)> = sqlx::query_as(sql)
        .bind(game_id)
        .fetch_optional(&st.db)
        .await?;
    let Some((ok, at, fails)) = row else {
        return Ok(true);
    };
    Ok(field_due_at(ok, at, fails, ttl, st.cfg.game_feed_miss_ttl_secs).is_due(Utc::now()))
}

fn listing_signals(details: Option<&Value>) -> (Option<String>, Option<String>, Vec<i32>) {
    let Some(v) = details else {
        return (None, None, Vec::new());
    };
    let data = if v.get("type").is_some() || v.get("genres").is_some() {
        v
    } else {
        v.as_object()
            .and_then(|m| m.values().next())
            .and_then(|x| x.get("data"))
            .unwrap_or(v)
    };
    (
        data.get("type")
            .and_then(|x| x.as_str())
            .map(str::to_string),
        data.get("name")
            .and_then(|x| x.as_str())
            .map(str::to_string),
        data.pointer("/content_descriptors/ids")
            .map(crate::catalogue_filter::parse_descriptor_ids)
            .unwrap_or_default(),
    )
}

pub(crate) async fn upsert_details(
    st: &AppState,
    game_id: &str,
    appid: Option<i32>,
    data: Option<&Value>,
    ok: bool,
    kind: Option<&str>,
) -> anyhow::Result<()> {
    // The last good details stay in force through a failed refresh (see
    // `catalogue_filter::load_store_signals`), so compare against those.
    let before: Option<Value> = if ok {
        sqlx::query_scalar("SELECT details_json FROM game_feed_cache WHERE game_id = $1")
            .bind(game_id)
            .fetch_optional(&st.db)
            .await?
            .flatten()
    } else {
        None
    };
    sqlx::query(
        "INSERT INTO game_feed_cache (
            game_id, steam_appid, details_json, details_fetched_at, details_ok, details_kind, details_fail_count
         ) VALUES ($1, $2, $3, now(), $4, $5, CASE WHEN $4 THEN 0 ELSE 1 END)
         ON CONFLICT (game_id) DO UPDATE SET
           steam_appid = coalesce(excluded.steam_appid, game_feed_cache.steam_appid),
           details_json = CASE WHEN $4 THEN excluded.details_json ELSE game_feed_cache.details_json END,
           details_fetched_at = excluded.details_fetched_at,
           details_ok = excluded.details_ok,
           details_kind = CASE WHEN $4 THEN excluded.details_kind ELSE game_feed_cache.details_kind END,
           details_fail_count = CASE WHEN $4 THEN 0 ELSE game_feed_cache.details_fail_count + 1 END",
    )
    .bind(game_id)
    .bind(appid)
    .bind(data)
    .bind(ok)
    .bind(kind)
    .execute(&st.db)
    .await?;
    if ok && listing_signals(before.as_ref()) != listing_signals(data) {
        // Adult/junk visibility is derived from these store fields.
        crate::game_history::invalidate_catalogue(st);
    }
    if ok {
        crate::game_flags::refresh_for_details(st, game_id, appid).await;
    }
    if let Err(e) = sync_warm_queue_due(st, game_id).await {
        tracing::debug!("warm queue due {game_id}: {e}");
    }
    Ok(())
}

pub(crate) async fn upsert_news(
    st: &AppState,
    game_id: &str,
    items: &[Value],
    ok: bool,
    kind: &str,
) -> anyhow::Result<()> {
    let payload = if ok { Some(json!(items)) } else { None };
    sqlx::query(
        "INSERT INTO game_feed_cache (game_id, news_json, news_fetched_at, news_ok, news_kind, news_fail_count)
         VALUES ($1, $2, now(), $3, $4, CASE WHEN $3 THEN 0 ELSE 1 END)
         ON CONFLICT (game_id) DO UPDATE SET
           news_json = CASE WHEN $3 THEN excluded.news_json ELSE game_feed_cache.news_json END,
           news_fetched_at = excluded.news_fetched_at,
           news_ok = excluded.news_ok,
           news_kind = excluded.news_kind,
           news_fail_count = CASE WHEN $3 THEN 0 ELSE game_feed_cache.news_fail_count + 1 END",
    )
    .bind(game_id)
    .bind(payload)
    .bind(ok)
    .bind(kind)
    .execute(&st.db)
    .await?;
    if let Err(e) = sync_warm_queue_due(st, game_id).await {
        tracing::debug!("warm queue due {game_id}: {e}");
    }
    Ok(())
}

fn feed_client(follow: bool) -> anyhow::Result<reqwest::Client> {
    let redirect = if follow {
        reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 3 {
                return attempt.error(anyhow::anyhow!("too many redirects"));
            }
            if parse_public_http_url(attempt.url().as_str()).is_none() {
                return attempt.error(anyhow::anyhow!("redirect to a non-public URL"));
            }
            attempt.follow()
        })
    } else {
        reqwest::redirect::Policy::none()
    };
    let mut builder = reqwest::Client::builder();
    // the followed (staff- or third-party-chosen) addresses must also resolve publicly
    if follow {
        builder = builder.dns_resolver(std::sync::Arc::new(PublicDns));
    }
    Ok(builder
        .timeout(Duration::from_secs(15))
        .redirect(redirect)
        .user_agent(FEED_UA)
        .default_headers({
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(
                reqwest::header::ACCEPT_LANGUAGE,
                reqwest::header::HeaderValue::from_static(FEED_ACCEPT_LANGUAGE),
            );
            headers
        })
        .build()?)
}

async fn fetch_text(url: &str) -> anyhow::Result<String> {
    fetch_with(url, false).await
}

/// Follow a small number of redirects, but only to other public http(s) URLs.
pub(crate) async fn fetch_follow(url: &str) -> anyhow::Result<String> {
    fetch_with(url, true).await
}

async fn fetch_with(url: &str, follow: bool) -> anyhow::Result<String> {
    let res = feed_client(follow)?.get(url).send().await?;
    if !res.status().is_success() {
        anyhow::bail!("HTTP {}", res.status());
    }
    let bytes = res.bytes().await?;
    if bytes.len() > MAX_FEED_BYTES {
        anyhow::bail!("response too large");
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// http(s) URLs to public hosts only (blocks loopback / private / link-local).
pub fn parse_public_http_url(raw: &str) -> Option<Url> {
    let u = Url::parse(raw.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    if u.username() != "" || u.password().is_some() {
        return None;
    }
    // `host()`, not `host_str()`: the latter keeps the brackets round an IPv6 address
    match u.host()? {
        url::Host::Ipv4(ip) if !ip_is_public(ip.into()) => return None,
        url::Host::Ipv6(ip) if !ip_is_public(ip.into()) => return None,
        url::Host::Domain(d) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            if d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local") {
                return None;
            }
        }
        _ => {}
    }
    Some(u)
}

/// An absolute http(s) link, safe to put in an `href`.
fn is_web_link(s: &str) -> bool {
    Url::parse(s).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

/// Refuses names that resolve to loopback, private or link-local addresses.
pub(crate) struct PublicDns;

impl reqwest::dns::Resolve for PublicDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(public_addrs(name.as_str().to_string()))
    }
}

async fn public_addrs(
    host: String,
) -> Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>> {
    let found: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
        .await?
        .filter(|a| ip_is_public(a.ip()))
        .collect();
    if found.is_empty() {
        return Err("that name has no public address".into());
    }
    let addrs: reqwest::dns::Addrs = Box::new(found.into_iter());
    Ok(addrs)
}

pub fn ip_is_public(ip: IpAddr) -> bool {
    // `::ffff:127.0.0.1` is loopback too
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_multicast()
                || v.is_unspecified()
                || v.is_broadcast()
                || o[0] == 0
                || (o[0] == 100 && o[1] >= 64 && o[1] <= 127)
                || o[0] == 169 && o[1] == 254)
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            !(v.is_loopback()
                || v.is_multicast()
                || v.is_unspecified()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80)
        }
    }
}

pub fn parse_feed(xml: &str) -> Result<Vec<Value>, &'static str> {
    let body = xml;
    let mut items = Vec::new();
    for (tag, end) in [("<item", "</item>"), ("<entry", "</entry>")] {
        let mut rest = body;
        while let Some(start) = rest.find(tag) {
            let after = &rest[start..];
            let Some(close) = after.find('>') else { break };
            // skip if it's a self-close that isn't the body
            let inner_start = close + 1;
            let Some(stop) = after.find(end) else { break };
            if stop < inner_start {
                break;
            }
            let inner = &after[inner_start..stop];
            rest = &after[stop + end.len()..];
            if let Some(it) = feed_item(inner, tag == "<entry") {
                items.push(it);
                if items.len() >= MAX_FEED_ITEMS {
                    return Ok(items);
                }
            }
        }
        if !items.is_empty() {
            break;
        }
    }
    Ok(items)
}

fn feed_item(inner: &str, atom: bool) -> Option<Value> {
    let title = clean_news_title(&text_tag(inner, "title")?)
        .chars()
        .take(200)
        .collect::<String>();
    if title.trim().is_empty() {
        return None;
    }
    let url = if atom {
        atom_link(inner).unwrap_or_default()
    } else {
        text_tag(inner, "link")
            .or_else(|| text_tag(inner, "guid"))
            .unwrap_or_default()
    };
    let at = text_tag(inner, "pubDate")
        .or_else(|| text_tag(inner, "published"))
        .or_else(|| text_tag(inner, "updated"))
        .and_then(|s| parse_feed_date(&s));
    Some(json!({ "title": title.trim(), "url": url, "at": at }))
}

fn text_tag(s: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let i = s.to_ascii_lowercase().find(&open.to_ascii_lowercase())?;
    let after = &s[i + open.len()..];
    let gt = after.find('>')?;
    let rest = &after[gt + 1..];
    let j = rest
        .to_ascii_lowercase()
        .find(&close.to_ascii_lowercase())?;
    Some(unescape(&strip_cdata(&rest[..j])))
}

fn atom_link(s: &str) -> Option<String> {
    let low = s.to_ascii_lowercase();
    // prefer rel="alternate"
    let mut rest = s;
    let mut low_rest = low.as_str();
    let mut fallback = None;
    while let Some(i) = low_rest.find("<link") {
        let chunk = &rest[i..];
        let Some(end) = chunk.find('>') else { break };
        let tag = &chunk[..end];
        let href = attr(tag, "href");
        let rel = attr(tag, "rel");
        if rel.as_deref() == Some("alternate") {
            return href;
        }
        if fallback.is_none() {
            fallback = href;
        }
        rest = &chunk[end + 1..];
        low_rest = &low_rest[i + end + 1..];
    }
    fallback
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let key = format!("{name}=");
    let i = low.find(&key)?;
    let after = tag[i + key.len()..].trim_start();
    let quote = after.chars().next()?;
    if quote == '"' || quote == '\'' {
        let rest = &after[1..];
        let j = rest.find(quote)?;
        Some(unescape(&rest[..j]))
    } else {
        let j = after
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap_or(after.len());
        Some(after[..j].to_string())
    }
}

fn strip_cdata(s: &str) -> String {
    let t = s.trim();
    if let Some(inner) = t
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
    {
        inner.trim().to_string()
    } else {
        t.to_string()
    }
}

fn unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&times;", "×")
        .replace("&#215;", "×")
}

fn clean_news_title(s: &str) -> String {
    unescape(s)
        .replace('×', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_feed_date(s: &str) -> Option<String> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&Utc).to_rfc3339());
    }
    // Some feeds still say "GMT"; chrono's RFC 2822 parser wants a numeric offset.
    let rfc2822 = s.replace(" GMT", " +0000").replace(" UT", " +0000");
    if let Ok(t) = DateTime::parse_from_rfc2822(&rfc2822) {
        return Some(t.with_timezone(&Utc).to_rfc3339());
    }
    None
}

// ------------------------------------------------------------------ admin

async fn admin_get_page(
    State(st): State<AppState>,
    s: Staff,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let meta = load_meta(&st.db, &id).await?;
    Ok(Json(json!({
        "game_id": id,
        "slug": meta.as_ref().and_then(|m| m.slug.clone()),
        "developer": meta.as_ref().and_then(|m| m.developer.clone()),
        "publisher": meta.as_ref().and_then(|m| m.publisher.clone()),
        "release_date": meta.as_ref().and_then(|m| m.release_date.clone()),
        "genres": meta.as_ref().and_then(|m| m.genres.clone()),
        "platforms": meta.as_ref().and_then(|m| m.platforms.clone()),
        "news_feed_url": meta.as_ref().and_then(|m| m.news_feed_url.clone()),
        "description": meta.as_ref().and_then(|m| m.description.clone()),
        "official_url": meta.as_ref().and_then(|m| m.official_url.clone()),
    })))
}

#[derive(Deserialize, Default)]
struct PageSave {
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    developer: Option<String>,
    #[serde(default)]
    publisher: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    genres: Option<String>,
    #[serde(default)]
    platforms: Option<String>,
    #[serde(default)]
    news_feed_url: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    official_url: Option<String>,
}

fn clean_field(s: Option<String>, max: usize) -> ApiResult<Option<String>> {
    let Some(s) = s else { return Ok(None) };
    let t = s.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.chars().count() > max || t.chars().any(|c| c.is_control() && c != '\n') {
        return Err(AppError::bad_request(
            "invalid_field",
            format!("That value is too long or contains control characters (up to {max})."),
        ));
    }
    Ok(Some(t.to_string()))
}

async fn admin_save_page(
    State(st): State<AppState>,
    s: Staff,
    Path(id): Path<String>,
    Json(r): Json<PageSave>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    // Catalogue or games table must know this id.
    let cat = crate::game_history::all_catalogue(&st).await?;
    let known = cat.iter().any(|g| g.id == id)
        || sqlx::query_scalar::<_, bool>("SELECT exists(SELECT 1 FROM games WHERE id = $1)")
            .bind(&id)
            .fetch_one(&st.db)
            .await?;
    if !known {
        return Err(AppError::not_found());
    }
    let slug = match r.slug {
        None => None,
        Some(raw) => {
            let t = raw.trim();
            if t.is_empty() {
                None
            } else {
                let s = slugify(t);
                if s == "game" || s.len() < 2 {
                    return Err(AppError::bad_request(
                        "invalid_slug",
                        "Pick a longer page address made of letters and numbers.",
                    ));
                }
                Some(s)
            }
        }
    };
    if let Some(ref sl) = slug {
        let taken: Option<String> = sqlx::query_scalar(
            "SELECT game_id FROM game_page_meta WHERE slug = $1 AND game_id <> $2",
        )
        .bind(sl)
        .bind(&id)
        .fetch_optional(&st.db)
        .await?;
        if taken.is_some() {
            return Err(AppError::bad_request(
                "slug_taken",
                "That page address is already used by another game.",
            ));
        }
    }
    let news_url = match clean_field(r.news_feed_url, 400)? {
        None => None,
        Some(u) => {
            if parse_public_http_url(&u).is_none() {
                return Err(AppError::bad_request(
                    "invalid_url",
                    "News feed must be a public http or https URL.",
                ));
            }
            Some(u)
        }
    };
    let description = clean_field(r.description, 2000)?;
    let official_url = match clean_field(r.official_url, 400)? {
        None => None,
        Some(u) => {
            if parse_public_http_url(&u).is_none() {
                return Err(AppError::bad_request(
                    "invalid_url",
                    "Official site must be a public http or https URL.",
                ));
            }
            Some(u)
        }
    };
    sqlx::query(
        "INSERT INTO game_page_meta (
            game_id, slug, developer, publisher, release_date, genres, platforms,
            news_feed_url, description, official_url, updated_at, updated_by
         ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10, now(), $11)
         ON CONFLICT (game_id) DO UPDATE SET
            slug = excluded.slug,
            developer = excluded.developer,
            publisher = excluded.publisher,
            release_date = excluded.release_date,
            genres = excluded.genres,
            platforms = excluded.platforms,
            news_feed_url = excluded.news_feed_url,
            description = excluded.description,
            official_url = excluded.official_url,
            updated_at = now(),
            updated_by = excluded.updated_by",
    )
    .bind(&id)
    .bind(&slug)
    .bind(clean_field(r.developer, 120)?)
    .bind(clean_field(r.publisher, 120)?)
    .bind(clean_field(r.release_date, 80)?)
    .bind(clean_field(r.genres, 200)?)
    .bind(clean_field(r.platforms, 120)?)
    .bind(&news_url)
    .bind(&description)
    .bind(&official_url)
    .bind(s.user.id)
    .execute(&st.db)
    .await?;
    // Invalidate news cache when the feed URL changes so the next view refetches.
    if news_url.is_some() {
        sqlx::query(
            "UPDATE game_feed_cache SET news_fetched_at = NULL, news_ok = NULL WHERE game_id = $1",
        )
        .bind(&id)
        .execute(&st.db)
        .await?;
        sqlx::query("UPDATE game_warm_queue SET next_due_at = '-infinity' WHERE game_id = $1")
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    let _ = refresh_slugs(
        &st,
        &cat.iter()
            .map(|g| (g.id.clone(), g.name.clone(), g.steam_appid))
            .collect::<Vec<_>>(),
    )
    .await;
    crate::game_history::invalidate_catalogue(&st);
    admin_get_page(State(st), s, Path(id)).await
}

// ------------------------------------------------------------------ English-only news

/// Steam news feeds that post in another language even when a headline is
/// mostly a Latin-script game name.
const FOREIGN_FEEDS: &[&str] = &["playground.ru", "gamemag.ru", "pressakey.com"];

/// Words that are common in other Latin-script languages and rare in English
/// headlines. Two or more of them means the post isn't in English.
const FOREIGN_WORDS: &[&str] = &[
    // German
    "und",
    "für",
    "mit",
    "nicht",
    "auch",
    "jetzt",
    "neue",
    "neuen",
    "neuer",
    "neues",
    "wird",
    "werden",
    "bei",
    "zum",
    "zur",
    "eine",
    "einen",
    "einer",
    "einem",
    "ist",
    "sind",
    "auf",
    "aus",
    "nach",
    "über",
    "erscheint",
    "erschienen",
    "verfügbar",
    "aktualisierung",
    "mehr",
    "schon",
    "noch",
    "euch",
    "ihr",
    "wir",
    "diese",
    "dieser",
    "das",
    "der",
    "dem",
    "den",
    // French
    "pour",
    "avec",
    "dans",
    "vous",
    "nous",
    "une",
    "les",
    "est",
    "sont",
    "sur",
    "du",
    "au",
    "aux",
    "nouveau",
    "nouvelle",
    "disponible",
    "maintenant",
    "votre",
    "notre",
    "cette",
    "qui",
    // Spanish
    "para",
    "los",
    "las",
    "una",
    "por",
    "del",
    "nuevo",
    "nueva",
    "actualización",
    "ya",
    "más",
    "juego",
    "este",
    "esta",
    // Portuguese
    "não",
    "você",
    "novo",
    "nova",
    "disponível",
    "atualização",
    "dos",
    "das",
    "está",
    "agora",
    // Italian
    "della",
    "gli",
    "sono",
    "aggiornamento",
    "nel",
    "nella",
    // Polish
    "jest",
    "nie",
    "się",
    "oraz",
    "dla",
    "nowa",
    "nowy",
    "już",
    // Dutch
    "het",
    "een",
    "voor",
    "niet",
    "nieuw",
    "nieuwe",
    // Turkish
    "için",
    "yeni",
    "bir",
    "ile",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum LetterScript {
    Latin,
    Cyrillic,
    Other,
}

fn letter_script(c: char) -> Option<LetterScript> {
    if !c.is_alphabetic() {
        return None;
    }
    let u = c as u32;
    // Greek capitals like Δ and α show up in English titles (Metal Gear Solid Δ).
    if matches!(c, 'Δ' | 'α' | 'β') {
        return Some(LetterScript::Latin);
    }
    let latin = u < 0x0250
        || (0x1E00..=0x1EFF).contains(&u)
        || (0x2C60..=0x2C7F).contains(&u)
        || (0xA720..=0xA7FF).contains(&u)
        || (0xAB30..=0xAB6F).contains(&u)
        // styled letters (bold, italic, fullwidth) used in English posts
        || (0xFF21..=0xFF3A).contains(&u)
        || (0xFF41..=0xFF5A).contains(&u)
        || (0x1D400..=0x1D7FF).contains(&u);
    if latin {
        return Some(LetterScript::Latin);
    }
    let cyrillic = (0x0400..=0x052F).contains(&u)
        || (0x1C80..=0x1C8F).contains(&u)
        || (0x2DE0..=0x2DFF).contains(&u)
        || (0xA640..=0xA69F).contains(&u);
    if cyrillic {
        return Some(LetterScript::Cyrillic);
    }
    Some(LetterScript::Other)
}

/// Whether a news headline is English (or close enough to show). Drops
/// headlines written mostly in another script, headlines with a couple of
/// Cyrillic letters (Russian posts that start with the game's English name),
/// and Latin-script headlines with several foreign stop words.
pub fn looks_english(title: &str) -> bool {
    let mut latin = 0usize;
    let mut cyr = 0usize;
    let mut other = 0usize;
    for c in title.chars() {
        match letter_script(c) {
            Some(LetterScript::Latin) => latin += 1,
            Some(LetterScript::Cyrillic) => cyr += 1,
            Some(LetterScript::Other) => other += 1,
            None => {}
        }
    }
    let non_latin = cyr + other;
    if non_latin > 0 {
        if non_latin >= latin {
            return false;
        }
        if cyr >= 2 {
            return false;
        }
        if non_latin >= 6 && non_latin * 5 >= non_latin + latin {
            return false;
        }
    }
    let hits = title
        .to_lowercase()
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty() && FOREIGN_WORDS.contains(w))
        .count();
    hits < 2
}

fn foreign_feed_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    if FOREIGN_FEEDS.iter().any(|f| lower.contains(f)) {
        return true;
    }
    let non_latin = name
        .chars()
        .filter(|&c| matches!(letter_script(c), Some(s) if s != LetterScript::Latin))
        .count();
    non_latin >= 2
}

/// Keep only the English items, in their original order, capped at `MAX_NEWS`.
pub fn english_news(items: Vec<Value>) -> Vec<Value> {
    items
        .into_iter()
        .filter(|it| {
            it.get("title")
                .and_then(|t| t.as_str())
                .is_none_or(looks_english)
        })
        .take(MAX_NEWS)
        .collect()
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_common_titles() {
        assert_eq!(
            slugify("World of Warcraft Forever"),
            "world-of-warcraft-forever"
        );
        assert_eq!(id_slug("wow_forever"), "wow-forever");
        assert_eq!(slugify("Baldur's Gate 3"), "baldurs-gate-3");
        assert_eq!(slugify("Counter-Strike 2"), "counter-strike-2");
        assert_eq!(slugify("  --Foo__Bar--  "), "foo-bar");
        assert_eq!(slugify("!!!"), "game");
    }

    #[test]
    fn slug_index_aliases_and_canonical() {
        let games = vec![
            (
                "wow_forever".into(),
                "World of Warcraft Forever".into(),
                None,
            ),
            ("cs2".into(), "Counter-Strike 2".into(), Some(730)),
            ("steam:1".into(), "Twin Name".into(), Some(1)),
            ("steam:2".into(), "Twin Name".into(), Some(2)),
        ];
        let idx = build_slug_index(&games, &HashMap::new());
        assert_eq!(idx.canonical["wow_forever"], "world-of-warcraft-forever");
        assert_eq!(idx.by_slug["wow-forever"], "wow_forever");
        assert_eq!(idx.by_slug["world-of-warcraft-forever"], "wow_forever");
        assert_eq!(idx.canonical["cs2"], "counter-strike-2");
        assert_eq!(idx.by_slug["cs2"], "cs2");
        assert_eq!(idx.by_slug["steam-730"], "cs2");
        // duplicate names fall back to the id kebab
        assert_eq!(idx.canonical["steam:1"], "steam-1");
        assert_eq!(idx.canonical["steam:2"], "steam-2");
    }

    #[test]
    fn admin_slug_wins() {
        let games = vec![("cs2".into(), "Counter-Strike 2".into(), Some(730))];
        let mut admin = HashMap::new();
        admin.insert("cs2".into(), "csgo".into());
        let idx = build_slug_index(&games, &admin);
        assert_eq!(idx.canonical["cs2"], "csgo");
        assert_eq!(idx.by_slug["counter-strike-2"], "cs2");
        assert_eq!(idx.by_slug["cs2"], "cs2");
    }

    #[test]
    fn trending_needs_jump_and_floor() {
        assert!(!is_trending(100, 10, 1.5, 1_000));
        assert!(is_trending(10_000, 1_000, 1.5, 1_000));
        assert!(!is_trending(1_200, 1_000, 1.5, 100));
        assert!(is_trending(5_000, 0, 1.5, 1_000));
    }

    #[test]
    fn public_urls_only() {
        assert!(parse_public_http_url("https://worldofwarcraft.blizzard.com/en-us/news").is_some());
        assert!(parse_public_http_url("http://example.com/feed.xml").is_some());
        assert!(parse_public_http_url("https://127.0.0.1/secret").is_none());
        assert!(parse_public_http_url("https://10.0.0.4/x").is_none());
        assert!(parse_public_http_url("https://localhost/x").is_none());
        assert!(parse_public_http_url("https://localhost./x").is_none());
        assert!(parse_public_http_url("http://[::1]:8787/").is_none());
        assert!(parse_public_http_url("http://[::ffff:127.0.0.1]/").is_none());
        assert!(parse_public_http_url("http://[fd00::1]/").is_none());
        assert!(is_web_link("https://example.com/a"));
        assert!(!is_web_link("javascript:alert(1)"));
        assert!(!is_web_link("data:text/html,x"));
        assert!(parse_public_http_url("file:///etc/passwd").is_none());
        assert!(parse_public_http_url("https://user:pass@example.com/x").is_none());
    }

    #[test]
    fn rss_and_atom_parse() {
        let rss = r#"<?xml version="1.0"?><rss><channel>
            <item><title>Hotfixes</title><link>https://example.com/a</link><pubDate>Fri, 13 Nov 2026 00:00:00 GMT</pubDate></item>
            <item><title><![CDATA[Now Live!]]></title><guid>https://example.com/b</guid></item>
          </channel></rss>"#;
        let items = parse_feed(rss).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["title"], "Hotfixes");
        assert_eq!(items[0]["url"], "https://example.com/a");
        assert!(items[0]["at"].as_str().unwrap().starts_with("2026-11-13"));
        assert_eq!(items[1]["title"], "Now Live!");

        let atom = r#"<feed><entry><title>Ping</title><link rel="alternate" href="https://ex.com/p"/><updated>2026-11-04T00:00:00Z</updated></entry></feed>"#;
        let a = parse_feed(atom).unwrap();
        assert_eq!(a[0]["title"], "Ping");
        assert_eq!(a[0]["url"], "https://ex.com/p");
    }

    #[test]
    fn steam_store_urls_request_english_us() {
        let details = steam_appdetails_url("https://store.steampowered.com", 1172470);
        assert_eq!(
            details,
            "https://store.steampowered.com/api/appdetails?appids=1172470&l=english&cc=us"
        );
        let news = steam_news_url("https://api.steampowered.com/", 730);
        assert!(news.contains("l=english"), "{news}");
        assert!(
            news.starts_with("https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/?"),
            "{news}"
        );
    }

    #[tokio::test]
    async fn appdetails_mock_sees_english_query_and_accept_language() {
        use axum::extract::Query;
        use axum::http::HeaderMap;
        use axum::routing::get;
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};

        let seen = Arc::new(Mutex::new(
            None::<(HashMap<String, String>, Option<String>)>,
        ));
        let seen_q = seen.clone();
        let app = axum::Router::new().route(
            "/api/appdetails",
            get(
                move |Query(q): Query<HashMap<String, String>>, headers: HeaderMap| {
                    let seen_q = seen_q.clone();
                    async move {
                        let lang = headers
                            .get(axum::http::header::ACCEPT_LANGUAGE)
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_string);
                        *seen_q.lock().unwrap_or_else(|e| e.into_inner()) = Some((q, lang));
                        r#"{"1172470":{"success":true,"data":{"name":"Apex Legends","release_date":{"date":"4 Nov, 2020"},"genres":[{"description":"Action"},{"description":"Adventure"},{"description":"Free to Play"}]}}}"#
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let url = steam_appdetails_url(&base, 1172470);
        let body = fetch_text(&url).await.unwrap();
        let data = parse_appdetails(&body, 1172470).unwrap();
        assert_eq!(data["name"], "Apex Legends");
        assert_eq!(data["release_date"]["date"], "4 Nov, 2020");

        let (q, lang) = seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap();
        assert_eq!(q.get("appids").map(String::as_str), Some("1172470"));
        assert_eq!(q.get("l").map(String::as_str), Some("english"));
        assert_eq!(q.get("cc").map(String::as_str), Some("us"));
        assert_eq!(lang.as_deref(), Some(FEED_ACCEPT_LANGUAGE));
    }

    #[test]
    fn appdetails_and_news_parse() {
        let raw = r#"{"730":{"success":true,"data":{"developers":["Valve"],"publishers":["Valve"],
            "release_date":{"date":"21 Aug, 2012"},"genres":[{"description":"Action"},{"description":"Free To Play"}],
            "platforms":{"windows":true,"mac":false,"linux":true}}}}"#;
        let d = parse_appdetails(raw, 730).unwrap();
        let info = info_from_details(&d);
        assert_eq!(info.developer.as_deref(), Some("Valve"));
        assert_eq!(info.genres.as_deref(), Some("Action, Free To Play"));
        assert_eq!(info.platforms.as_deref(), Some("Windows, Linux"));

        let news = r#"{"appnews":{"newsitems":[{"title":"Counter-Strike 2 Update","gid":"123","date":1731369600}]}}"#;
        let n = parse_steam_news(news, 730).unwrap();
        assert_eq!(n[0]["title"], "Counter-Strike 2 Update");
        assert!(n[0]["url"]
            .as_str()
            .unwrap()
            .contains("/news/app/730/view/123"));
    }
    #[test]
    fn english_headlines_are_kept() {
        for t in [
            "Counter-Strike 2 Update",
            "Patch Notes: HOTFIX S07.01",
            "The 40% OFF SALE for METAL GEAR SOLID Δ: SNAKE EATER is underway!",
            "Trains or Automobiles? Why not both? ¯\\_(ツ)_/¯",
            "Bad North (绝境北方) is arriving to the Mobile market in China",
            "Play the 𝗳𝗿𝗲𝗲 𝗱𝗲𝗺𝗼 of Cattails: Wildwood Story, the Cattails sequel! 🎉",
            "Pokémon Legends: Z-A launches",
            "Let It Die update",
            "Update v1.01 released（*ﾟДﾟ）!!",
        ] {
            assert!(looks_english(t), "{t}");
        }
    }

    #[test]
    fn foreign_headlines_are_dropped() {
        for t in [
            "Для Deep Rock Galactic: Survivor вышло дополнение с пустынным биомом",
            // Russian headline that starts with the English game name
            "Stellar Blade успешно стартовала на Nintendo Switch 2, с выпуском Stellar Blade: Blood Rain",
            "God of War и Uncharted: Legacy of Thieves Collection выйдут в GOG",
            "AdHoc Studio анонсировала Dispatch Season 2",
            "ユキメ誕生日記念キャンペーン",
            "春季特惠，江湖的故事由你书写！",
            "『Heroes of Hammerwatch 2』が完全日本語対応！",
            "타사 콜라보 관련 공지",
            // Latin-script languages
            "Submerged: Hidden Depths - Relaxploration-Abenteuer erscheint für PC und Konsolen",
            "Purrgatory est disponible en français !",
            "Returnal - Roguelike-Actionspiel erscheint im Februar auf der PS5",
        ] {
            assert!(!looks_english(t), "{t}");
        }
    }

    #[test]
    fn steam_news_skips_foreign_feeds_and_keeps_filling_up() {
        let mut items = Vec::new();
        for i in 0..6 {
            items.push(json!({"title": format!("Для игры вышло обновление {i}"), "gid": format!("r{i}"), "date": 1731369600,
                "feedname": "PlayGround.ru - официальная группа", "feedlabel": "PlayGround.ru - официальная группа"}));
        }
        // Russian feed post whose headline happens to be Latin-only
        items.push(json!({"title": "S.T.A.L.K.E.R. 2 - Day One Patch", "gid": "r9", "date": 1731369600, "feedname": "Gamemag.ru"}));
        items.push(json!({"title": "完蛋IP新作今日全平台上线！", "gid": "c1", "date": 1731369600, "feedname": "steam_community_announcements"}));
        for i in 0..10 {
            items.push(json!({"title": format!("English update {i}"), "gid": format!("e{i}"), "date": 1731369600,
                "feedname": "steam_community_announcements", "feedlabel": "Community Announcements"}));
        }
        let raw = json!({"appnews": {"newsitems": items}}).to_string();
        let n = parse_steam_news(&raw, 730).unwrap();
        assert_eq!(n.len(), MAX_NEWS);
        for it in &n {
            assert!(
                it["title"].as_str().unwrap().starts_with("English update"),
                "{it}"
            );
        }
    }

    #[test]
    fn cached_news_is_filtered_when_served() {
        let cached = vec![
            json!({"title": "Factorio 2.1 вышла и стала последним крупным обновлением", "url": "https://x/1"}),
            json!({"title": "Friday Facts #449 - 2.1 Stable", "url": "https://x/2"}),
        ];
        let out = english_news(cached);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["title"], "Friday Facts #449 - 2.1 Stable");
    }

    #[test]
    fn news_older_than_a_year_is_stale() {
        let now = Utc::now();
        let ago = |days: i64| json!({"at": (now - chrono::Duration::days(days)).to_rfc3339()});
        assert!(!is_stale_news(&ago(0), now));
        assert!(!is_stale_news(&ago(364), now));
        assert!(is_stale_news(&ago(366), now));
        assert!(!is_stale_news(&json!({"at": null}), now));
        assert!(!is_stale_news(&json!({"title": "no date"}), now));
    }
}
