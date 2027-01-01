//! Home page data (`GET /api/v1/home`, signed in or out), Steam header art for game tiles
//! (`/api/v1/art/<appid>.jpg`, fetched once and cached on disk so browsers never talk to
//! Steam, and only for app ids in the public catalogue or the games table), and the shareable signature image (`/api/v1/sig/<handle>.png`).
//!
//! Privacy: signed out, only aggregate numbers and people who turned on "public profile"
//! appear. Signed in, top players are people who share their activity (like the game
//! leaderboards) and live games come from friends plus public profiles.

use crate::auth::MaybeUser;
use crate::error::ApiResult;
use crate::{avatars, friends, names, presence, AppState};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/home", get(home))
        .route("/api/v1/home/week", get(home_week))
        .route("/api/v1/art/{file}", get(art))
        .route("/api/v1/sig/{file}", get(crate::sig::serve))
}

/// Steam app id for game ids (`steam:570`, or a games row with steam_appid).
pub async fn appids(st: &AppState, ids: &[String]) -> ApiResult<HashMap<String, i32>> {
    let mut out: HashMap<String, i32> = ids
        .iter()
        .filter_map(|i| {
            i.strip_prefix("steam:")
                .and_then(|n| n.parse().ok())
                .map(|n| (i.clone(), n))
        })
        .collect();
    let rows: Vec<(String, i32)> = sqlx::query_as(
        "SELECT id, steam_appid FROM games WHERE steam_appid IS NOT NULL AND id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&st.db)
    .await?;
    out.extend(rows);
    Ok(out)
}

/// Desktop pill: Tracking while a live desktop device is reporting play or presence,
/// Connected while a desktop device socket or recent device token check-in is present,
/// otherwise Not connected. Website browser sockets and the shared presence heartbeat
/// never count: `startFriendsLive()` opens `/api/v1/ws` for the site and refreshes that
/// heartbeat without the tray running.
async fn desktop_client_state(st: &AppState, user: Uuid) -> ApiResult<Value> {
    let row: Option<(String, DateTime<Utc>, Option<String>)> =
        sqlx::query_as("SELECT status, heartbeat_at, game_id FROM presence WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&st.db)
            .await
            .map_err(|e| {
                tracing::error!(error = ?e, "desktop heartbeat lookup failed");
                e
            })?;
    // The most recently used sign-in of the app: when it checked in, and which version it runs.
    let device: Option<(DateTime<Utc>, Option<String>)> = sqlx::query_as(
        "SELECT last_used_at, app_version FROM auth_tokens
         WHERE user_id = $1 AND kind = 'device' AND revoked_at IS NULL
           AND (expires_at IS NULL OR expires_at > now())
         ORDER BY last_used_at DESC LIMIT 1",
    )
    .bind(user)
    .fetch_optional(&st.db)
    .await
    .map_err(|e| {
        tracing::error!(error = ?e, "desktop session lookup failed");
        e
    })?;
    let device_seen = device.as_ref().map(|(seen, _)| *seen);
    let now = Utc::now();
    let idle = presence::IDLE_TIMEOUT_SECS as i64;
    let hb_fresh = row
        .as_ref()
        .is_some_and(|(_, hb, _)| (now - *hb).num_seconds() <= idle);
    let device_socket = st.hub.has_device_socket(user);
    let device_fresh = device_seen.is_some_and(|t| (now - t).num_seconds() <= idle);
    let desktop_live = device_socket || device_fresh;
    let tracking = device_socket
        && hb_fresh
        && row.as_ref().is_some_and(|(status, _, game)| {
            status != "offline" && status != "invisible" || game.is_some()
        });
    let state = if tracking {
        "tracking"
    } else if desktop_live {
        "connected"
    } else {
        "not_connected"
    };
    // Newer app builds don't send a version with their sessions, so the sign-in's version
    // wins; sessions only answer when that sign-in never reported one.
    let version = match device.and_then(|(_, v)| v) {
        Some(v) => Some(v),
        None => sqlx::query_scalar::<_, Option<String>>(
            "SELECT client_version FROM sessions
             WHERE user_id = $1 AND client_version IS NOT NULL AND client_version <> ''
             ORDER BY ended_at DESC NULLS LAST, started_at DESC LIMIT 1",
        )
        .bind(user)
        .fetch_optional(&st.db)
        .await
        .map_err(|e| {
            tracing::error!(error = ?e, "desktop version lookup failed");
            e
        })?
        .flatten(),
    };
    // Has this account ever had the app? A device sign-in (remembered on the user) or any
    // session the app recorded.
    let had_app = had_app(st, user).await?;
    Ok(json!({
        "state": state,
        "heartbeat_at": row.as_ref().map(|(_, hb, _)| hb),
        "version": version,
        "known": had_app || device_seen.is_some() || version.is_some(),
    }))
}

/// Whether this account has ever had the desktop app: a device sign-in (remembered on the
/// user) or any session the app recorded.
pub(crate) async fn had_app(st: &AppState, user: Uuid) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT app_linked_at IS NOT NULL OR EXISTS (SELECT 1 FROM sessions WHERE user_id = $1)
         FROM users WHERE id = $1",
    )
    .bind(user)
    .fetch_one(&st.db)
    .await?)
}

/// Drop the cached signed-out home page. Call it after saving any change to who may appear
/// there. A build that started before the call is not cached.
pub fn invalidate_public(st: &AppState) {
    let mut slot = st.home_public.lock().unwrap_or_else(|e| e.into_inner());
    st.home_public_gen.fetch_add(1, Ordering::AcqRel);
    *slot = None;
}

/// Read before building the signed-out page, then pass to [`store_public`].
pub fn public_generation(st: &AppState) -> u64 {
    st.home_public_gen.load(Ordering::Acquire)
}

/// Cache the signed-out page unless it was invalidated since `started` was read.
pub fn store_public(st: &AppState, started: u64, v: &Value) -> bool {
    // the lock is shared with invalidate_public, so the check and the store are one step
    let mut slot = st.home_public.lock().unwrap_or_else(|e| e.into_inner());
    if public_generation(st) != started {
        return false;
    }
    *slot = Some((Instant::now(), v.clone()));
    true
}

/// Signed out, the page is cached and its "this week" figures use the default timezone
/// (Australia/Sydney); signed in, they use the viewer's zone ([`crate::week::zone`]: saved,
/// else `?tz=`, else Sydney), like `/home/week`.
async fn home(
    State(st): State<AppState>,
    m: MaybeUser,
    axum::extract::Query(q): axum::extract::Query<WeekQuery>,
) -> ApiResult<Json<Value>> {
    let viewer = m.0.as_ref().map(|a| a.user.id);
    if viewer.is_none() {
        if let Some((t, v)) = st
            .home_public
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if t.elapsed() < Duration::from_secs(60) {
                return Ok(Json(v.clone()));
            }
        }
    }
    // read before building: an edit made meanwhile must not be cached over
    let started_gen = public_generation(&st);
    let tz = crate::week::zone(&st, viewer, viewer.and(q.tz.as_deref())).await;
    let v = build(&st, viewer, &tz).await?;
    if viewer.is_none() {
        store_public(&st, started_gen, &v);
    }
    Ok(Json(v))
}

#[derive(serde::Deserialize, Default)]
pub struct WeekQuery {
    pub tz: Option<String>,
}

/// Signed-in home "this week" block: headline hours, daily bars, per-game totals and the
/// friends leaderboard, all from [`crate::week`] (see there for the definition).
async fn home_week(
    State(st): State<AppState>,
    a: crate::auth::AuthUser,
    axum::extract::Query(q): axum::extract::Query<WeekQuery>,
) -> ApiResult<Json<Value>> {
    st.rate_limit(
        format!("homeweek:{}", a.user.id),
        120,
        Duration::from_secs(600),
    )?;
    let tz = crate::week::zone(&st, Some(a.user.id), q.tz.as_deref()).await;
    let mut week = week_json(&st, a.user.id, &tz, chrono::Utc::now()).await?;
    // your own app state, so the home page can follow it with one request
    week["client"] = desktop_client_state(&st, a.user.id).await?;
    Ok(Json(week))
}

fn hm(min: i64) -> String {
    format!("{}h {:02}m", min / 60, min % 60)
}

/// The week block for `me` at `now` (public so tests can pin the clock).
pub async fn week_json(
    st: &AppState,
    me: Uuid,
    tz_name: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> ApiResult<Value> {
    use crate::week;
    let tz = week::parse_tz(tz_name);
    let w = week::window(tz, now);
    let friend_ids = friends::public_friend_ids(st, me).await?;
    // leaderboard: you, plus friends whose games are visible to friends
    let shown: Vec<(Uuid, String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT u.id, u.handle, u.display_name FROM users u
         WHERE (u.id = $1 OR (u.id = ANY($2) AND {}))
           AND u.deleted_at IS NULL AND u.banned_at IS NULL AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now()))
           AND (u.id = $1 OR (u.delete_after IS NULL AND u.age_review_at IS NULL))",
        crate::account::sql_shows("games")
    )))
    .bind(me)
    .bind(&friend_ids)
    .fetch_all(&st.db)
    .await?;
    let ids: Vec<Uuid> = shown.iter().map(|r| r.0).collect();
    let data = week::load(st, w.clone(), &ids, Some(me)).await?;
    let mine = data.user(me);
    let secs = mine.seconds();
    let total_t = week::tenths(secs);
    let total_m = week::minutes(secs);
    let day_s = mine.days();
    let day_t = week::apportion(total_t, &day_s);
    let day_m = week::apportion(total_m, &day_s);
    let days: Vec<Value> = (0..week::DAYS)
        .map(|i| {
            let d = w.dates[i];
            json!({
                "date": d.to_string(),
                "dow": d.format("%a").to_string(),
                "label": d.format("%a %-d %b").to_string(),
                "today": i == week::DAYS - 1,
                "seconds": day_s[i],
                "tenths": day_t[i],
                "minutes": day_m[i],
                "hm": hm(day_m[i]),
            })
        })
        .collect();
    // games in the home page's order with their tenths (the same split every surface uses)
    let shown_wk = mine.shown(|_| true);
    let games = &shown_wk.games;
    let gids: Vec<String> = games.iter().map(|g| g.game_id.clone()).collect();
    let named = names::public_names(st, &gids).await?;
    let own = presence::own_names_for(st, me, &gids).await?;
    let apps = appids(st, &gids).await?;
    let name_of = |id: &str| {
        named
            .get(id)
            .or_else(|| own.get(id))
            .cloned()
            .unwrap_or_else(|| names::UNLISTED_TITLE.to_string())
    };
    let games_json: Vec<Value> = games
        .iter()
        .map(|g| {
            json!({
                "game_id": g.game_id, "name": name_of(&g.game_id), "steam_appid": apps.get(&g.game_id),
                "seconds": g.seconds, "tenths": g.tenths, "minutes": g.minutes, "last_played_at": g.last_played,
            })
        })
        .collect();
    let top = games
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.seconds.cmp(&b.1.seconds).then(b.0.cmp(&a.0)))
        .map(|(_, g)| json!({ "game_id": g.game_id, "name": name_of(&g.game_id), "seconds": g.seconds, "tenths": g.tenths }));
    let mut board: Vec<Value> = Vec::new();
    for (id, handle, name) in &shown {
        // hours include 18+ games (the board names no games)
        let s = data.user(*id).seconds();
        if *id != me && s <= 0 {
            continue;
        }
        let t = if *id == me { total_t } else { week::tenths(s) };
        board.push(json!({ "handle": handle, "display_name": name, "me": *id == me, "seconds": s, "tenths": t }));
    }
    board.sort_by(|a, b| {
        b["seconds"]
            .as_i64()
            .cmp(&a["seconds"].as_i64())
            .then(a["display_name"].as_str().cmp(&b["display_name"].as_str()))
    });
    // All time: each person's lifetime total exactly as their Profile shows it to you
    // (tracked + imported, games they hide from others left out; your own hidden games count).
    let all_rows: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT g.user_id, coalesce(sum(g.display_min), 0)::bigint FROM user_game_stats g
         WHERE g.user_id = ANY($1)
           AND (g.user_id = $2 OR NOT EXISTS (SELECT 1 FROM hidden_games h WHERE h.user_id = g.user_id AND h.game_id = g.game_id))
         GROUP BY g.user_id",
    )
    .bind(&ids)
    .bind(me)
    .fetch_all(&st.db)
    .await?;
    let all_min: std::collections::HashMap<Uuid, i64> = all_rows.into_iter().collect();
    let mut board_all: Vec<Value> = Vec::new();
    for (id, handle, name) in &shown {
        let m = all_min.get(id).copied().unwrap_or(0);
        if *id != me && m <= 0 {
            continue;
        }
        board_all
            .push(json!({ "handle": handle, "display_name": name, "me": *id == me, "minutes": m }));
    }
    board_all.sort_by(|a, b| {
        b["minutes"]
            .as_i64()
            .cmp(&a["minutes"].as_i64())
            .then(a["display_name"].as_str().cmp(&b["display_name"].as_str()))
    });
    let first = w.dates[0];
    let last = w.dates[week::DAYS - 1];
    let prev_w = week::prev_window(&w);
    let prev = week::load(st, prev_w, &[me], Some(me))
        .await?
        .user(me)
        .shown(|_| true);
    let wow_pct = if prev.seconds > 0 {
        Some(((secs - prev.seconds) as f64 / prev.seconds as f64 * 100.0).round() as i64)
    } else {
        None
    };
    Ok(json!({
        "tz": tz.name(),
        "start": chrono::DateTime::from_timestamp(w.bounds[0], 0),
        "end": chrono::DateTime::from_timestamp(w.bounds[week::DAYS], 0),
        "label": format!("{} – {}", first.format("%a %-d %b"), last.format("%a %-d %b")),
        "seconds": secs, "tenths": total_t, "minutes": total_m,
        "prev_seconds": prev.seconds, "prev_tenths": prev.tenths, "prev_minutes": prev.minutes,
        "wow_pct": wow_pct,
        "days": days,
        "games": games_json,
        "top_game": top,
        "board": board,
        "board_all": board_all,
        "friends": friend_ids.len(),
    }))
}

const LIVE_USER: &str =
    "u.deleted_at IS NULL AND u.banned_at IS NULL AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now())) AND u.delete_after IS NULL AND NOT u.is_test
     AND u.age_review_at IS NULL";
/// Sessions of test accounts never count in public totals.
const NO_TEST_SESSIONS: &str = "s.user_id NOT IN (SELECT id FROM users WHERE is_test)";

/// The home page. Every "this week" figure is tracked play only, over the [`crate::week`]
/// window in `tz` (imported hours never count in a week), with the same per-session rule and
/// rounding as `/home/week`, so a person's figures here equal their own home headline.
pub async fn build(st: &AppState, viewer: Option<Uuid>, tz: &str) -> ApiResult<Value> {
    let signed_in = viewer.is_some();
    let w = crate::week::window(crate::week::parse_tz(tz), chrono::Utc::now());
    let (wa, wb) = (w.bounds[0], w.bounds[crate::week::DAYS]);
    let secs = crate::week::secs_sql("$1", "$2");
    let inw = crate::week::in_window_sql("$1", "$2");
    let friend_ids = match viewer {
        Some(v) => friends::public_friend_ids(st, v).await?,
        None => vec![],
    };

    // ---- numbers
    let (registered, online, in_game, week_s): (i64, i64, i64, i64) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT (SELECT count(*) FROM users u WHERE {LIVE_USER}),
                (SELECT count(*) FROM presence p JOIN users u ON u.id = p.user_id WHERE {LIVE_USER} AND p.status IN ('online','away')),
                (SELECT count(*) FROM presence p JOIN users u ON u.id = p.user_id WHERE {LIVE_USER} AND p.status IN ('online','away') AND p.game_id IS NOT NULL),
                (SELECT coalesce(sum({secs}), 0)::bigint FROM play_sessions s WHERE {inw} AND {NO_TEST_SESSIONS})"
    )))
    .bind(wa)
    .bind(wb)
    .fetch_one(&st.db)
    .await?;

    // ---- most played this week (aggregate; unlisted/hidden games never shown)
    // (tracked play only, crate::week window: imported hours never count in a week)
    // Private profiles still count (it's an anonymous total), but deleted, banned, pending-delete
    // and test accounts don't. No player count is shown, so a tile can't point at one person.
    let adult_ok = crate::game_flags::sql_visible("s.game_id", "s.user_id", "$3");
    let rows: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT s.game_id, sum({secs})::bigint
         FROM play_sessions s JOIN users u ON u.id = s.user_id
         WHERE {inw} AND {LIVE_USER}
           AND NOT EXISTS (SELECT 1 FROM hidden_games h WHERE h.user_id = s.user_id AND h.game_id = s.game_id)
           AND {adult_ok}
         GROUP BY s.game_id
         HAVING sum({secs}) >= 30
         ORDER BY 2 DESC, 1 LIMIT 40"
    )))
    .bind(wa)
    .bind(wb)
    .bind(viewer)
    .fetch_all(&st.db)
    .await?;
    let rows: Vec<(String, i64)> = rows
        .into_iter()
        .map(|(g, s)| (g, crate::week::minutes(s)))
        .collect();
    let ids: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let named = names::public_names(st, &ids).await?;
    let apps = appids(st, &ids).await?;
    let meta_ids: Vec<String> = rows
        .iter()
        .filter(|r| named.contains_key(&r.0))
        .take(10)
        .map(|r| r.0.clone())
        .collect();
    let meta = if meta_ids.is_empty() {
        HashMap::new()
    } else {
        match crate::game_meta::resolve_many(&st.db, &meta_ids).await {
            Ok(m) => m,
            Err(e) => {
                tracing::error!(error = ?e, "home game metadata lookup failed");
                HashMap::new()
            }
        }
    };
    let most: Vec<Value> = rows
        .iter()
        .filter(|r| named.contains_key(&r.0))
        .take(10)
        .map(|(id, min)| {
            let mut row = json!({ "game_id": id, "name": named[id], "minutes": min,
                    "steam_appid": apps.get(id), "icon_path": crate::icons::icon_path(id, 64) });
            if let Some(resolved) = meta.get(id) {
                let obj = row.as_object_mut().unwrap();
                if let Some(g) = resolved.genre_label() {
                    obj.insert("genre".into(), json!(g));
                    obj.insert("genres".into(), json!(g));
                }
                if let Some(d) = resolved
                    .developer
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    obj.insert("developer".into(), json!(d));
                }
                if let Some(r) = resolved
                    .release_date
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    obj.insert("release_date".into(), json!(r));
                }
            }
            row
        })
        .collect();

    // ---- who's visible here (public profiles, plus your friends when signed in)
    let audience = if signed_in {
        "(u.public_profile OR u.id = ANY($1))"
    } else {
        "(u.public_profile OR (false AND u.id = ANY($1)))"
    };

    // ---- now playing
    let cand: Vec<(Uuid, String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT u.id, u.handle, u.display_name FROM presence p JOIN users u ON u.id = p.user_id
         WHERE {LIVE_USER} AND {audience} AND {np} AND p.status IN ('online','away') AND p.game_id IS NOT NULL
           AND NOT p.game_hidden
           AND (u.id = $2 OR NOT EXISTS (SELECT 1 FROM hidden_games h WHERE h.user_id = u.id AND h.game_id = p.game_id))
           AND NOT EXISTS (SELECT 1 FROM blocks b WHERE (b.blocker = u.id AND b.blocked = $2) OR (b.blocker = $2 AND b.blocked = u.id))
         ORDER BY p.session_started_at DESC NULLS LAST LIMIT 40",
        np = crate::account::sql_shows("now_playing")
    )))
    .bind(&friend_ids)
    .bind(viewer)
    .fetch_all(&st.db)
    .await?;
    let cids: Vec<Uuid> = cand.iter().map(|c| c.0).collect();
    let mut pres = presence::visible_presence_many(st, &cids).await?;
    presence::hide_hidden_games(st, &mut pres).await?;
    presence::hide_adult_games(st, viewer, &mut pres).await?;
    let mut live_ids = vec![];
    for (id, _, _) in &cand {
        if let Some(gid) = pres.get(id).and_then(|p| p.game_id.clone()) {
            live_ids.push(gid);
        }
    }
    let lnamed = names::public_names(st, &live_ids).await?;
    let lapps = appids(st, &live_ids).await?;
    let avs = avatars::many(st, &cids).await?;
    let mut now_playing = vec![];
    for (id, handle, dn) in &cand {
        let Some(p) = pres.get(id) else { continue };
        let Some(gid) = p.game_id.as_ref() else {
            continue;
        };
        let Some(gname) = lnamed.get(gid) else {
            continue;
        };
        now_playing.push(json!({
            "handle": handle, "display_name": dn, "avatar": avs.get(id),
            "game_id": gid, "game_name": gname, "steam_appid": lapps.get(gid),
            "since": p.session_started_at, "friend": friend_ids.contains(id),
        }));
        if now_playing.len() >= 12 {
            break;
        }
    }

    // ---- top players this week
    // Leaderboard: public profiles that show games & hours and opted into leaderboards.
    let share = format!(
        "u.public_profile AND {} AND {}",
        crate::account::sql_shows("games"),
        crate::account::sql_shows("leaderboards")
    );
    let tops: Vec<(Uuid, String, String, i64, Option<String>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "WITH w AS (
            SELECT s.user_id, s.game_id, sum({secs})::bigint AS secs,
                   bool_and({adult_ok}) AS nameable FROM play_sessions s
            WHERE {inw}
              AND NOT EXISTS (SELECT 1 FROM hidden_games h WHERE h.user_id = s.user_id AND h.game_id = s.game_id)
            GROUP BY 1, 2)
         SELECT u.id, u.handle, u.display_name, sum(w.secs)::bigint AS secs,
                (array_agg(w.game_id ORDER BY w.secs DESC, w.game_id) FILTER (WHERE w.nameable))[1]
         FROM w JOIN users u ON u.id = w.user_id
         WHERE {LIVE_USER} AND {share}
           AND ($3::uuid IS NULL OR NOT EXISTS (SELECT 1 FROM blocks b WHERE (b.blocker = u.id AND b.blocked = $3) OR (b.blocker = $3 AND b.blocked = u.id)))
         GROUP BY u.id, u.handle, u.display_name HAVING sum(w.secs) >= 570
         ORDER BY secs DESC, u.handle LIMIT 8"
    )))
    .bind(wa)
    .bind(wb)
    .bind(viewer)
    .fetch_all(&st.db)
    .await?;
    let tids: Vec<Uuid> = tops.iter().map(|t| t.0).collect();
    let tgames: Vec<String> = tops.iter().filter_map(|t| t.4.clone()).collect();
    let tnamed = names::public_names(st, &tgames).await?;
    let tav = avatars::many(st, &tids).await?;
    let top_players: Vec<Value> = tops
        .iter()
        .map(|(id, h, dn, secs, g)| {
            json!({ "handle": h, "display_name": dn, "minutes": crate::week::minutes(*secs),
            "seconds": secs, "tenths": crate::week::tenths(*secs), "avatar": tav.get(id),
            "top_game": g.as_ref().and_then(|g| tnamed.get(g)) })
        })
        .collect();

    // ---- featured profile: the top public player this week, else the public profile
    // with the most lifetime hours. Only people who already appear on the home page.
    let featured = featured_profile(st, viewer, top_players.first()).await?;

    // ---- news (Admin > News posts; pinned first)
    let news = crate::news::latest(st, 4).await?;

    // ---- your week
    let mut mine = Value::Null;
    if let Some(v) = viewer {
        // your own week, as on /home/week (your hidden games count for you)
        let wk = crate::week::load(st, w.clone(), &[v], Some(v))
            .await?
            .user(v)
            .shown(|_| true);
        let week_min = wk.minutes;
        let (total,): (i64,) = sqlx::query_as(
            "SELECT coalesce((SELECT sum(display_min) FROM user_game_stats WHERE user_id = $1), 0)::bigint",
        )
        .bind(v)
        .fetch_one(&st.db)
        .await?;
        let top: Option<(String, i64)> = wk
            .games
            .iter()
            .enumerate()
            .filter(|(_, g)| g.seconds > 0)
            .max_by(|a, b| a.1.seconds.cmp(&b.1.seconds).then(b.0.cmp(&a.0)))
            .map(|(_, g)| (g.game_id.clone(), g.minutes));
        let top_name = match &top {
            Some((g, _)) => names::public_names(st, std::slice::from_ref(g))
                .await?
                .remove(g)
                .or(Some(names::UNLISTED_TITLE.to_string())),
            None => None,
        };
        let mut fp = presence::visible_presence_many(st, &friend_ids).await?;
        presence::hide_hidden_games(st, &mut fp).await?;
        presence::hide_adult_games(st, Some(v), &mut fp).await?;
        let fonline = fp.values().filter(|p| p.status != "offline").count();
        let fgame = fp
            .values()
            .filter(|p| p.status != "offline" && p.game_id.is_some())
            .count();
        let client = desktop_client_state(st, v).await?;
        mine = json!({ "minutes_7d": week_min, "tenths_7d": wk.tenths, "total_min": total,
            "top_game": top_name, "top_game_min": top.map(|t| t.1),
            "friends_online": fonline, "friends_in_game": fgame, "friends": friend_ids.len(),
            "client": client });
    }

    // ---- bottom stats strip: all-time hours (no test accounts)
    let (total_s,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT coalesce(sum(s.duration_s), 0)::bigint FROM play_sessions s WHERE {NO_TEST_SESSIONS}"
    )))
    .fetch_one(&st.db)
    .await?;

    Ok(json!({
        "signed_in": signed_in,
        "counts_style": crate::features::home_counts(st).await,
        "stats_strip": crate::features::on(st, "home_stats").await,
        "stats": { "registered": registered, "online": online, "in_game": in_game, "minutes_7d": crate::week::minutes(week_s), "minutes_total": total_s / 60 },
        "game_count": crate::game_history::public_game_count(st).await?,
        "most_played": most,
        "now_playing": now_playing,
        "top_players": top_players,
        "featured": featured,
        "news": news,
        "me": mine,
    }))
}

async fn featured_profile(
    st: &AppState,
    viewer: Option<Uuid>,
    top: Option<&Value>,
) -> ApiResult<Value> {
    let handle = if let Some(h) = top.and_then(|t| t["handle"].as_str()) {
        h.to_string()
    } else {
        let row: Option<(String,)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT u.handle FROM users u
             JOIN user_game_stats g ON g.user_id = u.id
             WHERE {LIVE_USER} AND u.public_profile AND {} AND {}
             GROUP BY u.id, u.handle
             HAVING coalesce(sum(g.display_min), 0) > 0
             ORDER BY sum(g.display_min) DESC, u.handle LIMIT 1",
            crate::account::sql_shows("games"),
            crate::account::sql_shows("leaderboards")
        )))
        .fetch_optional(&st.db)
        .await?;
        match row {
            Some((h,)) => h,
            None => return Ok(Value::Null),
        }
    };
    let user: Option<(
        Uuid,
        String,
        String,
        DateTime<Utc>,
        Option<String>,
        Option<String>,
        Value,
    )> = sqlx::query_as(
        "SELECT id, handle, display_name, created_at, location, country, privacy FROM users
             WHERE lower(handle) = lower($1) AND deleted_at IS NULL AND banned_at IS NULL AND NOT (suspended_at IS NOT NULL AND (suspended_until IS NULL OR suspended_until > now()))",
    )
    .bind(&handle)
    .fetch_optional(&st.db)
    .await?;
    let Some((id, handle, display_name, created, location, country, privacy)) = user else {
        return Ok(Value::Null);
    };
    let show_loc = crate::account::shows(&privacy, "location");
    let show_game = crate::account::shows(&privacy, "now_playing");
    // Here the owner gets no exception: the featured card reads the same to them as their
    // public one did before, less any 18+ game this viewer may not see.
    // hidden games stay out of everything here; 18+ games this viewer may not be told
    // about still count in the totals, but are never named
    let hidden = crate::account::hidden_games(st, id).await?;
    let concealed = crate::game_flags::concealed(st, viewer, id).await?;
    let games: Vec<(String, i64)> = sqlx::query_as(
        "SELECT game_id, display_min FROM user_game_stats
         WHERE user_id = $1 AND display_min > 0 AND NOT (game_id = ANY($2))
         ORDER BY display_min DESC, game_id",
    )
    .bind(id)
    .bind(&hidden)
    .fetch_all(&st.db)
    .await?;
    let total_min: i64 = games.iter().map(|g| g.1).sum();
    let nameable: Vec<(String, i64)> = games
        .iter()
        .filter(|(gid, _)| !concealed.contains(gid))
        .cloned()
        .collect();
    let ids: Vec<String> = nameable.iter().take(4).map(|g| g.0.clone()).collect();
    let named = names::public_names(st, &ids).await?;
    let top_games: Vec<Value> = nameable
        .iter()
        .take(4)
        .filter(|(gid, _)| named.contains_key(gid))
        .map(|(gid, min)| json!({ "game_id": gid, "name": named[gid], "minutes": min }))
        .collect();
    let tz = crate::week::zone(st, Some(id), None).await;
    let wk = crate::week::for_user(st, id, &tz, false)
        .await?
        .shown(|_| true);
    let mut one = HashMap::from([(id, presence::presence_for_others(st, id).await?)]);
    presence::hide_adult_games(st, viewer, &mut one).await?;
    let mut pv = one
        .remove(&id)
        .unwrap_or_else(presence::PresenceView::offline);
    if !show_game
        || pv
            .game_id
            .as_ref()
            .is_some_and(|g| hidden.iter().any(|h| h == g) || g == names::UNLISTED_ID)
    {
        pv.game_id = None;
        pv.game_name = None;
        pv.game_detail = None;
        pv.session_started_at = None;
    } else if let Some(gid) = pv.game_id.clone() {
        let named_live = names::public_names(st, std::slice::from_ref(&gid)).await?;
        if let Some(n) = named_live.get(&gid) {
            pv.game_name = Some(n.clone());
        } else {
            pv.game_id = None;
            pv.game_name = None;
            pv.game_detail = None;
        }
    }
    let av = avatars::many(st, &[id]).await?;
    Ok(json!({
        "handle": handle,
        "display_name": display_name,
        "avatar": av.get(&id),
        "member_since": created,
        "location": if show_loc { location } else { None },
        "country": if show_loc { country } else { None },
        "presence": pv,
        "total_min": total_min,
        "minutes_7d": wk.minutes,
        "tenths_7d": wk.tenths,
        "games": nameable.len(),
        "top_games": top_games,
        "top_game": top.and_then(|t| t["top_game"].as_str()).map(|s| s.to_string())
            .or_else(|| top_games.first().and_then(|g| g["name"].as_str()).map(|s| s.to_string())),
    }))
}

// ------------------------------------------------------------------ Steam header art
//
// Paths stay `{data_dir}/art/{appid}.jpg` and `{appid}.miss`. Unknown app ids
// (not in the public catalogue or the games table) 404 without touching Steam
// or disk. The in-memory allow set is refreshed whenever the catalogue is built.

/// Allowed Steam app ids for `/api/v1/art`. Refreshed with the public catalogue
/// (and rebuilt lazily if an art request arrives first).
#[derive(Default)]
pub struct ArtAppids {
    ids: HashSet<u32>,
    /// When the set was last built. `None` means it has never been populated.
    at: Option<Instant>,
}

impl ArtAppids {
    const TTL: Duration = Duration::from_secs(3600);

    fn remember(&mut self, ids: impl IntoIterator<Item = u32>) {
        self.ids = ids.into_iter().collect();
        self.at = Some(Instant::now());
    }

    fn fresh(&self) -> bool {
        self.at.is_some_and(|t| t.elapsed() < Self::TTL)
    }

    pub fn contains(&self, appid: u32) -> bool {
        self.ids.contains(&appid)
    }
}

/// Record the current allow set (called from `public_catalogue`).
pub fn remember_art_appids(st: &AppState, ids: impl IntoIterator<Item = u32>) {
    st.art_appids
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remember(ids);
}

async fn art_appid_allowed(st: &AppState, appid: u32) -> bool {
    {
        let g = st.art_appids.lock().unwrap_or_else(|e| e.into_inner());
        if g.fresh() {
            return g.contains(appid);
        }
    }
    let _ = crate::game_history::all_catalogue(st).await;
    st.art_appids
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(appid)
}

fn art_dir(st: &AppState) -> std::path::PathBuf {
    st.cfg.data_dir.join("art")
}

fn is_art_cache_jpg(name: &str) -> bool {
    name.strip_suffix(".jpg")
        .is_some_and(|n| n.parse::<u32>().is_ok())
}

fn is_art_cache_miss(name: &str) -> bool {
    name.strip_suffix(".miss")
        .is_some_and(|n| n.parse::<u32>().is_ok())
}

fn art_fresh(path: &std::path::Path, secs: u64) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|e| e < Duration::from_secs(secs))
}

fn touch_mtime(path: &std::path::Path) {
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Delete `{appid}.miss` markers whose mtime is at least `ttl_secs` old.
/// Only files directly in `dir` matching `{appid}.miss` are touched.
pub(crate) fn expire_art_misses(dir: &std::path::Path, ttl_secs: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let ttl = Duration::from_secs(ttl_secs);
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !is_art_cache_miss(name) {
            continue;
        }
        let stale = std::fs::metadata(e.path())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_none_or(|age| age >= ttl);
        if stale {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Evict least-recently-used (`mtime`) cached header jpegs until the art
/// directory is at or under `cap` bytes. Only `{appid}.jpg` files directly in
/// `dir` are considered (never `art/g` or `art/override`). `keep` (a file name
/// like `730.jpg`) is never deleted, even if the cap is already exceeded.
pub(crate) fn evict_art_cache(dir: &std::path::Path, cap: u64, keep: Option<&str>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, std::path::PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !is_art_cache_jpg(name) {
            continue;
        }
        let Ok(meta) = e.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        files.push((mtime, meta.len(), e.path()));
    }
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= cap {
        return;
    }
    files.sort_by_key(|f| f.0);
    for (_, size, path) in &files {
        if total <= cap {
            break;
        }
        if keep.is_some_and(|k| path.file_name().and_then(|n| n.to_str()) == Some(k)) {
            continue;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(*size);
        }
    }
}

fn send_jpeg(b: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "public, max-age=604800"),
        ],
        Body::from(b),
    )
        .into_response()
}

async fn fetch_header_jpeg(url: &str, max: usize) -> Option<Vec<u8>> {
    let r = reqwest::Client::new()
        .get(url)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        return None;
    }
    let b = r.bytes().await.ok()?;
    (b.len() < max && b.starts_with(&[0xff, 0xd8])).then(|| b.to_vec())
}

async fn art(State(st): State<AppState>, Path(file): Path<String>, headers: HeaderMap) -> Response {
    let Some(appid) = file
        .strip_suffix(".jpg")
        .and_then(|n| n.parse::<u32>().ok())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !art_appid_allowed(&st, appid).await {
        return StatusCode::NOT_FOUND.into_response();
    }
    let d = art_dir(&st);
    let p = d.join(format!("{appid}.jpg"));
    let miss = d.join(format!("{appid}.miss"));
    if art_fresh(&p, 30 * 86400) {
        if let Ok(b) = tokio::fs::read(&p).await {
            touch_mtime(&p);
            return send_jpeg(b);
        }
    }
    if miss.exists() {
        if art_fresh(&miss, st.cfg.art_miss_ttl_secs) {
            return StatusCode::NOT_FOUND.into_response();
        }
        let _ = std::fs::remove_file(&miss);
    }
    let ip = crate::client_ip(&headers);
    if let Err(e) = st.rate_limit(
        format!("art:{ip}"),
        st.cfg.art_miss_per_min,
        Duration::from_secs(60),
    ) {
        if let Ok(b) = tokio::fs::read(&p).await {
            return send_jpeg(b);
        }
        return e.into_response();
    }
    let url = format!("{}/{appid}/header.jpg", st.cfg.steam_art_cdn);
    let max = st.cfg.art_max_bytes;
    let mut got = fetch_header_jpeg(&url, max).await;
    if got.is_none() {
        // newer Steam apps: the warmer's stored header_image (Steam image hosts only)
        if let Some(stored) = crate::art::stored_header_url(&st, appid).await {
            got = fetch_header_jpeg(&stored, max).await;
        }
    }
    let _ = std::fs::create_dir_all(&d);
    expire_art_misses(&d, st.cfg.art_miss_ttl_secs);
    match got {
        Some(b) => {
            let _ = std::fs::write(&p, &b);
            evict_art_cache(&d, st.cfg.art_cache_bytes, Some(&format!("{appid}.jpg")));
            send_jpeg(b)
        }
        None => {
            if let Ok(b) = tokio::fs::read(&p).await {
                return send_jpeg(b); // stale copy beats nothing
            }
            let _ = std::fs::write(&miss, b"");
            StatusCode::NOT_FOUND.into_response()
        }
    }
}

#[cfg(test)]
mod art_cache_tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn write_jpg(dir: &std::path::Path, name: &str, size: usize, age: Duration) {
        let p = dir.join(name);
        std::fs::write(&p, vec![0u8; size]).unwrap();
        let m = SystemTime::now() - age;
        let f = std::fs::File::options().write(true).open(&p).unwrap();
        f.set_modified(m).unwrap();
    }

    #[test]
    fn evicts_oldest_jpg_by_mtime_until_under_cap() {
        let dir = tempfile::tempdir().unwrap();
        write_jpg(dir.path(), "111.jpg", 80, Duration::from_secs(30));
        write_jpg(dir.path(), "222.jpg", 80, Duration::from_secs(20));
        write_jpg(dir.path(), "333.jpg", 80, Duration::from_secs(1));
        evict_art_cache(dir.path(), 160, Some("333.jpg"));
        assert!(!dir.path().join("111.jpg").exists());
        assert!(dir.path().join("222.jpg").exists());
        assert!(dir.path().join("333.jpg").exists());
    }

    #[test]
    fn evict_skips_subdirs_and_non_appid_files() {
        let dir = tempfile::tempdir().unwrap();
        write_jpg(dir.path(), "111.jpg", 80, Duration::from_secs(30));
        std::fs::create_dir_all(dir.path().join("g")).unwrap();
        std::fs::create_dir_all(dir.path().join("override")).unwrap();
        std::fs::write(dir.path().join("g/keep.jpg"), vec![0u8; 200]).unwrap();
        std::fs::write(dir.path().join("override/1.jpg"), vec![0u8; 200]).unwrap();
        std::fs::write(dir.path().join("header.jpg"), vec![0u8; 200]).unwrap();
        evict_art_cache(dir.path(), 0, None);
        assert!(!dir.path().join("111.jpg").exists());
        assert!(dir.path().join("g/keep.jpg").exists());
        assert!(dir.path().join("override/1.jpg").exists());
        assert!(dir.path().join("header.jpg").exists());
    }

    #[test]
    fn expire_art_misses_deletes_stale_markers_only() {
        let dir = tempfile::tempdir().unwrap();
        let stale = dir.path().join("111.miss");
        let fresh = dir.path().join("222.miss");
        std::fs::write(&stale, b"").unwrap();
        std::fs::write(&fresh, b"").unwrap();
        let f = std::fs::File::options().write(true).open(&stale).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(86_400 * 2))
            .unwrap();
        expire_art_misses(dir.path(), 86_400);
        assert!(!stale.exists());
        assert!(fresh.exists());
    }
}
