//! Profile page data for the website (`/u/<handle>`): one read-only call.
//!
//! `GET /api/v1/users/{handle}/profile` (signed in). Everyone signed in sees the name,
//! member-since date and friend count. Live presence is shown to friends only (same
//! rules as the friends list: invisible = offline, hidden games stay hidden). The
//! games table and recent sessions are shown to the user themselves, and to friends
//! when the user shares activity. Games the server can't name never expose their id.

use crate::auth::{AuthUser, MaybeUser};
use crate::error::{ApiResult, AppError};
use crate::{api, friends, name_safety, names, presence, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub const RECENT_DAYS: i64 = 14;
pub const RECENT_LIMIT: i64 = 80;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/users/{handle}/profile", get(profile))
        .route("/api/v1/users/{handle}/presence", get(live_presence))
        .route("/api/v1/me/display_name", post(set_display_name))
        .route("/api/v1/users/{handle}/report", post(report_profile))
}

#[derive(Deserialize)]
struct DisplayNameReq {
    display_name: String,
}

/// Words a nickname may not use (staff titles and the service's own name), unless you're staff.
const RESERVED: [&str; 12] = [
    "admin",
    "administrator",
    "moderator",
    "mod",
    "staff",
    "fraglink",
    "official",
    "support",
    "owner",
    "system",
    "developer",
    "dev",
];

/// Nickname changes allowed per 24 hours.
pub const NICK_CHANGES_PER_DAY: i64 = 3;

/// Whether a nickname looks like a staff title or the service ("Fraglink Support", "[MOD] x").
pub fn looks_official(name: &str) -> bool {
    reads_official(&name.to_lowercase(), str::to_string)
        || name_safety::readable_forms(name).iter().any(|form| {
            // spell the titles the way lookalike replacement does ("admin" → "adrnin")
            reads_official(form, |w| name_safety::readable_forms(w)[1].clone())
        })
}

fn reads_official(lower: &str, spell: impl Fn(&str) -> String) -> bool {
    let compact: String = lower.chars().filter(|c| c.is_alphanumeric()).collect();
    if ["fraglink", "admin", "moderator"]
        .iter()
        .any(|t| compact.contains(&spell(t)))
    {
        return true;
    }
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| RESERVED.iter().any(|r| w == spell(r)))
}

/// Clean a requested nickname: no control characters, trimmed, runs of spaces collapsed.
pub fn clean_nickname(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Change your nickname (the name people see; 1-32 characters; empty = your username).
/// At most 3 changes a day; it can't hold hidden characters, be or look like someone
/// else's username or nickname, or look like staff. The previous nickname goes to the
/// history ("Previously known as"). A nickname you already have is never re-checked.
async fn set_display_name(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Json(r): Json<DisplayNameReq>,
) -> ApiResult<Json<Value>> {
    if a.via_cookie {
        api::same_origin(&headers, &st)?;
    }
    st.rate_limit(
        format!("displayname:{}", a.user.id),
        20,
        std::time::Duration::from_secs(900),
    )?;
    // Everything is read and written in one transaction with the user's row locked, so
    // concurrent requests can't get past the daily limit, and a staff username change
    // can't happen underneath. Lock order: this row, then the name locks.
    let mut tx = st.db.begin().await?;
    let (handle, current, role): (String, String, Option<String>) =
        sqlx::query_as("SELECT handle, display_name, role FROM users WHERE id = $1 FOR UPDATE")
            .bind(a.user.id)
            .fetch_one(&mut *tx)
            .await?;
    let name = clean_nickname(&r.display_name);
    let name = if name.is_empty() {
        handle.clone()
    } else {
        name
    };
    if name.chars().count() > 32 {
        return Err(AppError::bad_request(
            "invalid_display_name",
            "Nicknames are up to 32 characters.",
        ));
    }
    if current == name {
        return Ok(Json(
            json!({ "display_name": name, "changes_left": Value::Null }),
        ));
    }
    if name_safety::has_hidden_chars(&name) {
        return Err(AppError::bad_request(
            "invalid_display_name",
            "Nicknames can't contain hidden or direction-changing characters.",
        ));
    }
    let own_handle = name.eq_ignore_ascii_case(&handle);
    if !own_handle && role.is_none() && looks_official(&name) {
        return Err(AppError::bad_request(
            "reserved_name",
            "Nicknames can't look like a staff title or Fraglink itself.",
        ));
    }
    let recent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM name_history WHERE user_id = $1 AND changed_at > now() - interval '24 hours'",
    )
    .bind(a.user.id)
    .fetch_one(&mut *tx)
    .await?;
    let mut keys = name_safety::skeletons(&name);
    if own_handle {
        // your username is always yours; only a new reading added by capitals is checked
        let own = name_safety::skeletons(&handle);
        keys.retain(|k| !own.contains(k));
    }
    // The lock on the skeletons stops two accounts taking lookalike names at once.
    if !keys.is_empty() {
        name_safety::lock(&mut tx, &keys).await?;
        let mut taken = false;
        if !own_handle {
            taken = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM users WHERE id <> $1 AND deleted_at IS NULL
                                 AND (lower(handle) = lower($2) OR lower(display_name) = lower($2)))
                     OR EXISTS(SELECT 1 FROM handle_redirects WHERE user_id <> $1 AND old_handle = lower($2))",
            )
            .bind(a.user.id)
            .bind(&name)
            .fetch_one(&mut *tx)
            .await?;
        }
        if taken || name_safety::taken(&mut tx, a.user.id, &keys).await? {
            return Err(AppError::new(
                StatusCode::CONFLICT,
                "name_taken",
                "Someone already uses that name. Pick another nickname.",
            ));
        }
    }
    if recent >= NICK_CHANGES_PER_DAY {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_name_changes",
            "You can change your nickname 3 times a day. Try again tomorrow.",
        ));
    }
    sqlx::query("INSERT INTO name_history(user_id, name) VALUES($1, $2)")
        .bind(a.user.id)
        .bind(&current)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE users SET display_name = $2 WHERE id = $1")
        .bind(a.user.id)
        .bind(&name)
        .execute(&mut *tx)
        .await?;
    name_safety::refresh(&mut tx, a.user.id).await?;
    tx.commit().await?;
    crate::sig::forget(&handle);
    Ok(Json(json!({
        "display_name": name,
        "changes_left": (NICK_CHANGES_PER_DAY - recent - 1).max(0),
    })))
}

/// The game whose art a signed-out visitor gets as the profile banner, or `None` for
/// the default picture. Mirrors app.js `bannerG`: the game being played, else the top
/// named game, under the same switches and hidden games as the signed-out profile API.
///
/// Only call this for a profile [`crate::seo::profile_seo`] found indexable: it does not
/// check whether the profile may be seen at all.
pub async fn public_banner_game(st: &AppState, handle: &str) -> ApiResult<Option<String>> {
    let row: Option<(Uuid, Value)> =
        sqlx::query_as("SELECT id, privacy FROM users WHERE lower(handle) = lower($1)")
            .bind(handle)
            .fetch_optional(&st.db)
            .await?;
    let Some((id, privacy)) = row else {
        return Ok(None);
    };
    let hidden = crate::game_flags::hidden_for(st, None, id).await?;
    if crate::account::shows(&privacy, "now_playing") {
        let v = presence::presence_for_others(st, id).await?;
        let playing = v.status != "offline" && v.game_name.is_some();
        if let Some(g) = v.game_id.filter(|_| playing) {
            if g != names::UNLISTED_ID && !hidden.contains(&g) {
                return Ok(Some(g));
            }
        }
    }
    if !crate::account::shows(&privacy, "games") {
        return Ok(None);
    }
    // the first page of the games table (app.js GPAGE), in the API's order
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT game_id FROM user_game_stats
         WHERE user_id = $1 AND display_min > 0 AND NOT (game_id = ANY($2))
         ORDER BY display_min DESC, name LIMIT 15",
    )
    .bind(id)
    .bind(&hidden)
    .fetch_all(&st.db)
    .await?;
    let named = names::public_names(st, &ids).await?;
    Ok(ids.into_iter().find(|g| named.contains_key(g)))
}

/// Games named in a profile's HTML.
const SUMMARY_GAMES: usize = 10;

/// What the profile API tells a signed-out visitor, cut down to what the page's HTML says.
pub struct PublicSummary {
    pub handle: String,
    pub display_name: String,
    pub member_since: DateTime<Utc>,
    /// `None` when the owner doesn't show their games.
    pub games: Option<PublicGames>,
}

pub struct PublicGames {
    pub total_min: i64,
    /// `(game_id, public name, minutes)`, most played first.
    pub top: Vec<(String, String, i64)>,
}

/// The signed-out view of an indexable profile, or `None` if it isn't one (any more). The
/// same rules as [`profile`] with no viewer; `tests/ssr.rs` holds the two together. The
/// caller has already checked the public profiles switch ([`crate::seo::profile_seo`]).
pub async fn public_summary(st: &AppState, handle: &str) -> ApiResult<Option<PublicSummary>> {
    // the indexable conditions again, in the query that reads the name, so a profile that
    // just went private says nothing
    let row: Option<(Uuid, String, String, DateTime<Utc>, Value)> = sqlx::query_as(concat!(
        "SELECT u.id, u.handle, u.display_name, u.created_at, u.privacy FROM users u
         WHERE lower(u.handle) = lower($1) AND ",
        crate::seo::indexable!()
    ))
    .bind(handle)
    .fetch_optional(&st.db)
    .await?;
    let Some((id, handle, display_name, member_since, privacy)) = row else {
        return Ok(None);
    };
    let games = if crate::account::shows(&privacy, "games") {
        let totals_hidden = crate::account::hidden_games(st, id).await?;
        let mut hidden = crate::game_flags::hidden_for(st, None, id).await?;
        // any 18+ game at all, however its hours got here
        hidden.extend(crate::game_flags::adult_ids(st).await?);
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT game_id, display_min FROM user_game_stats
             WHERE user_id = $1 ORDER BY display_min DESC, name",
        )
        .bind(id)
        .fetch_all(&st.db)
        .await?;
        let total_min: i64 = rows
            .iter()
            .filter(|(g, _)| !totals_hidden.contains(g))
            .map(|(_, m)| m)
            .sum();
        // a few spares, for games with no public name
        let candidates: Vec<(String, i64)> = rows
            .into_iter()
            .filter(|(g, m)| *m > 0 && !totals_hidden.contains(g) && !hidden.contains(g))
            .take(SUMMARY_GAMES * 3)
            .collect();
        let ids: Vec<String> = candidates.iter().map(|c| c.0.clone()).collect();
        let named = names::public_names(st, &ids).await?;
        let top = candidates
            .into_iter()
            .filter_map(|(g, m)| named.get(&g).cloned().map(|n| (g, n, m)))
            .take(SUMMARY_GAMES)
            .collect();
        Some(PublicGames { total_min, top })
    } else {
        None
    };
    Ok(Some(PublicSummary {
        handle,
        display_name,
        member_since,
        games,
    }))
}

/// Up to 5 earlier nicknames, newest first, without the current one or repeats.
pub async fn previous_names(st: &AppState, user: Uuid, current: &str) -> ApiResult<Vec<String>> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM name_history WHERE user_id = $1 ORDER BY changed_at DESC, id DESC LIMIT 50",
    )
    .bind(user)
    .fetch_all(&st.db)
    .await?;
    let mut out: Vec<String> = Vec::new();
    for n in rows {
        if n != current && !out.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
            out.push(n);
        }
        if out.len() == 5 {
            break;
        }
    }
    Ok(out)
}

fn not_found() -> AppError {
    AppError::new(
        StatusCode::NOT_FOUND,
        "user_not_found",
        "No Fraglink user with that name.",
    )
}

/// Who `handle` is, when `viewer` may open their profile at all.
async fn open_profile(
    st: &AppState,
    viewer: Option<Uuid>,
    handle: &str,
) -> ApiResult<friends::Person> {
    let p = friends::find_visible(st, viewer, handle).await?;
    if viewer == Some(p.id) {
        return Ok(p);
    }
    // Admin > Site settings > Public profiles off: only yourself and friends
    if !crate::features::on(st, "public_profiles").await {
        let friend = match viewer {
            Some(v) => friends::are_friends(st, v, p.id).await?,
            None => false,
        };
        if !friend {
            return Err(AppError::new(
                StatusCode::FORBIDDEN,
                "feature_off",
                "Profiles are only visible to friends right now.",
            ));
        }
    }
    if let Some(me) = viewer {
        let blocked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM blocks WHERE (blocker = $1 AND blocked = $2) OR (blocker = $2 AND blocked = $1))",
        )
        .bind(me)
        .bind(p.id)
        .fetch_one(&st.db)
        .await?;
        if blocked {
            return Err(not_found());
        }
    }
    Ok(p)
}

/// The presence a profile shows: invisible is offline, hidden and 18+ games (`hidden`)
/// are left out, and so is any game when the owner doesn't show what they're playing.
async fn shown_presence(
    st: &AppState,
    user: Uuid,
    is_self: bool,
    show_game: bool,
    hidden: &[String],
) -> ApiResult<presence::PresenceView> {
    let mut v = if is_self {
        let mut v = presence::visible_presence(st, user)
            .await?
            .unwrap_or_else(presence::PresenceView::offline);
        presence::apply_own_name(st, user, &mut v).await?;
        v
    } else {
        presence::presence_for_others(st, user).await?
    };
    if !show_game || v.game_id.as_ref().is_some_and(|g| hidden.contains(g)) {
        presence::strip_game(&mut v);
    }
    Ok(v)
}

/// `GET /api/v1/users/{handle}/presence`: just the profile's status line, for the open page
/// to keep it current. Same rules as the profile itself; `presence` is null wherever the
/// profile would show none (a private profile to anyone but friends).
async fn live_presence(
    State(st): State<AppState>,
    m: MaybeUser,
    headers: HeaderMap,
    Path(handle): Path<String>,
) -> ApiResult<Json<Value>> {
    let viewer = m.0.as_ref().map(|a| a.user.id);
    let key = viewer
        .map(|v| v.to_string())
        .unwrap_or_else(|| crate::limit_ip(&crate::client_ip(&headers)));
    // an open page asks twice a minute
    st.rate_limit(
        format!("presence:{key}"),
        300,
        std::time::Duration::from_secs(600),
    )?;
    let p = open_profile(&st, viewer, &handle).await?;
    let is_self = viewer == Some(p.id);
    let (public, privacy, closed): (bool, Value, bool) = sqlx::query_as(
        "SELECT public_profile, privacy, delete_after IS NOT NULL OR age_review_at IS NOT NULL
         FROM users WHERE id = $1",
    )
    .bind(p.id)
    .fetch_one(&st.db)
    .await?;
    if closed && !is_self {
        return Err(not_found());
    }
    let full = is_self
        || public
        || match viewer {
            Some(v) => friends::are_friends(&st, v, p.id).await?,
            None => false,
        };
    if !full {
        return Ok(Json(json!({ "presence": null })));
    }
    let show_game = is_self || crate::account::shows(&privacy, "now_playing");
    let hidden = crate::game_flags::hidden_for(&st, viewer, p.id).await?;
    let v = shown_presence(&st, p.id, is_self, show_game, &hidden).await?;
    Ok(Json(json!({ "presence": v })))
}

async fn profile(
    State(st): State<AppState>,
    m: MaybeUser,
    headers: HeaderMap,
    Path(handle): Path<String>,
    axum::extract::Query(pq): axum::extract::Query<crate::paging::PageQuery>,
    axum::extract::Query(wq): axum::extract::Query<crate::home::WeekQuery>,
) -> ApiResult<Json<Value>> {
    let viewer = m.0.as_ref().map(|a| a.user.id);
    let games_only = pq.show.as_deref() == Some("games");
    let key = viewer
        .map(|v| v.to_string())
        .unwrap_or_else(|| crate::client_ip(&headers));
    st.rate_limit(
        format!("profile:{key}"),
        240,
        std::time::Duration::from_secs(600),
    )?;
    let p = open_profile(&st, viewer, &handle).await?;
    let is_self = viewer == Some(p.id);
    // test accounts never show in friend counts, grids or events on profiles
    let test_handles = friends::test_handles(&st).await?;
    type Extra = (
        DateTime<Utc>,
        bool,
        bool,
        bool,
        Option<String>,
        Option<String>,
        Option<i16>,
        Option<String>,
        Option<String>,
        Option<String>,
        Value,
        Option<DateTime<Utc>>,
        Value,
    );
    let (
        created,
        shares,
        public,
        show_friends,
        akind,
        ahash,
        apreset,
        about,
        location,
        style,
        rig,
        delete_after,
        privacy,
    ): Extra = sqlx::query_as(
        "SELECT created_at, share_activity, public_profile, show_friends, avatar_kind, avatar_hash, avatar_preset,
                    about, location, gaming_style, rig, delete_after, privacy FROM users WHERE id = $1",
    )
        .bind(p.id)
        .fetch_one(&st.db)
        .await?;
    let (favorite_genres, usually_on, voice_chat, gaming_region): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT favorite_genres, usually_on, voice_chat, gaming_region FROM users WHERE id = $1",
    )
    .bind(p.id)
    .fetch_one(&st.db)
    .await?;
    // accounts paused for an age check are locked: nothing public until staff clear them
    let paused: bool =
        sqlx::query_scalar("SELECT age_review_at IS NOT NULL FROM users WHERE id = $1")
            .bind(p.id)
            .fetch_one(&st.db)
            .await?;
    if (delete_after.is_some() || paused) && !is_self {
        return Err(not_found());
    }
    let friend_count = if test_handles.is_empty() {
        friends::friend_ids(&st, p.id).await?.len()
    } else {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM friendships f
             JOIN users u ON u.id = CASE WHEN f.user_a = $1 THEN f.user_b ELSE f.user_a END
             WHERE (f.user_a = $1 OR f.user_b = $1) AND f.status = 'accepted' AND NOT u.is_test",
        )
        .bind(p.id)
        .fetch_one(&st.db)
        .await? as usize
    };
    let relation = match viewer {
        None => "public",
        Some(_) if is_self => "self",
        Some(me) if friends::are_friends(&st, me, p.id).await? => "friend",
        Some(me) => {
            let mine = friends::list(&st, me).await?;
            if mine.incoming.iter().any(|r| r.handle == p.handle) {
                "incoming"
            } else if mine.outgoing.iter().any(|r| r.handle == p.handle) {
                "outgoing"
            } else {
                "none"
            }
        }
    };
    let avatar = crate::avatars::avatar_json(p.id, akind.as_deref(), ahash.as_deref(), apreset);
    // Private profile: only friends (and the owner) see more than name and picture.
    let full = is_self || relation == "friend" || public;
    if !full {
        // Friend actions on the private card: anyone but test accounts (blocked pairs never
        // get here) while friend requests are switched on. Signed out it's a sign-in prompt.
        let is_test: bool = sqlx::query_scalar("SELECT is_test FROM users WHERE id = $1")
            .bind(p.id)
            .fetch_one(&st.db)
            .await?;
        let can_add = !is_test
            && matches!(relation, "none" | "public")
            && crate::features::on(&st, "friend_requests").await;
        return Ok(Json(json!({
            "handle": p.handle,
            "display_name": p.display_name,
            "relation": relation,
            "can_add": can_add,
            "private": true,
            "avatar": avatar,
            "public_profile": false,
        })));
    }
    // Per-feature switches apply to everyone but the owner.
    let show = |k: &str| is_self || crate::account::shows(&privacy, k);
    let show_game = show("now_playing");
    let can_see_games = show("games");
    let can_see_history = is_self || shares;
    let previous = if show("name_history") {
        previous_names(&st, p.id, &p.display_name).await?
    } else {
        vec![]
    };
    // the owner's hidden games, and 18+ games this viewer may not be told about:
    // rows, names, art and presence leave both out
    let hidden = crate::game_flags::hidden_for(&st, viewer, p.id).await?;
    // totals leave out only the owner's hidden games: 18+ hours still count for others,
    // without the game being named
    let totals_hidden = if is_self {
        vec![]
    } else {
        crate::account::hidden_games(&st, p.id).await?
    };

    let presence = Some(shown_presence(&st, p.id, is_self, show_game, &hidden).await?);
    let (mut games, mut recent) = (Vec::new(), Vec::new());
    let (mut total_min, mut min_7d, mut tenths_7d) = (0i64, 0i64, 0i64);
    let mut week_label = None;
    let mut week_days = Vec::new();
    if can_see_games {
        // "Past 7 days": tracked hours only, from crate::week (same window and rounding as
        // the home page) in the profile owner's saved zone, else the viewer's browser zone,
        // so the owner's profile always matches their "Hours this week". Lifetime totals
        // below still include imported hours.
        let tz = crate::week::zone(&st, Some(p.id), wq.tz.as_deref()).await;
        let rows = api::game_stats(&st, p.id, &tz).await?;
        let w = crate::week::window(crate::week::parse_tz(&tz), Utc::now());
        let (first, last) = (w.dates[0], w.dates[crate::week::DAYS - 1]);
        week_label = Some(format!(
            "{} – {}",
            first.format("%a %-d %b"),
            last.format("%a %-d %b")
        ));
        let user_wk = crate::week::load(&st, w.clone(), &[p.id], is_self.then_some(p.id))
            .await?
            .user(p.id);
        let wk = user_wk.shown(|g| !totals_hidden.iter().any(|h| h == g));
        min_7d = wk.minutes;
        tenths_7d = wk.tenths;
        let mut day_s = [0i64; crate::week::DAYS];
        for (gid, game) in &user_wk.games {
            if totals_hidden.iter().any(|h| h == gid) {
                continue;
            }
            for (slot, secs) in day_s.iter_mut().zip(game.days) {
                *slot += secs;
            }
        }
        let day_t = crate::week::apportion(tenths_7d, &day_s);
        let day_m = crate::week::apportion(min_7d, &day_s);
        week_days = (0..crate::week::DAYS)
            .map(|i| {
                let d = w.dates[i];
                json!({
                    "date": d.to_string(),
                    "dow": d.format("%a").to_string().to_uppercase(),
                    "seconds": day_s[i],
                    "tenths": day_t[i],
                    "minutes": day_m[i],
                })
            })
            .collect();
        let ids: Vec<String> = rows.iter().map(|r| r.game_id.clone()).collect();
        let named = names::public_names(&st, &ids).await?;
        let apps = crate::home::appids(&st, &ids).await?;
        let own = if is_self {
            presence::own_names_for(&st, p.id, &ids).await?
        } else {
            Default::default()
        };
        let mine_hidden = if is_self {
            crate::account::hidden_games(&st, p.id).await?
        } else {
            vec![]
        };
        for g in rows {
            if totals_hidden.contains(&g.game_id) {
                continue;
            }
            total_min += g.display_min;
            if hidden.contains(&g.game_id) {
                // an 18+ game this viewer may not be told about: counted, not listed
                continue;
            }
            let (g_min_7d, g_tenths_7d) = wk.game(&g.game_id);
            let listed = named.contains_key(&g.game_id);
            if g.display_min == 0 && g_min_7d == 0 {
                continue;
            }
            games.push(json!({
                "game_id": if listed || is_self { g.game_id.clone() } else { names::UNLISTED_ID.to_string() },
                "name": if is_self { own.get(&g.game_id).cloned().unwrap_or(g.name) } else { g.name.clone() },
                "listed": listed,
                "minutes_7d": g_min_7d,
                "tenths_7d": g_tenths_7d,
                "total_min": g.display_min,
                "tier": g.display_tier,
                "last_played_at": g.last_played_at,
                "steam_appid": if listed { apps.get(&g.game_id).copied() } else { None },
                "hidden": mine_hidden.contains(&g.game_id),
            }));
        }
    }
    // One page of the games table (search/sort on the server). `show=games` returns only that.
    let week_only = pq.filter.as_deref() == Some("week");
    if week_only {
        games.retain(|g| {
            g["minutes_7d"].as_i64().unwrap_or(0) > 0 || g["tenths_7d"].as_i64().unwrap_or(0) > 0
        });
    }
    let games_all = games.len();
    let games_page = {
        let mut g = games.clone();
        if pq.sort.is_some() {
            crate::paging::sort_games(&mut g, pq.sort.as_deref(), pq.dir.as_deref());
        }
        let default = if games_only { 50 } else { 8 };
        crate::paging::page(g, &pq.term(), &["name"], pq.offset(), pq.limit(default))
    };
    if games_only {
        return Ok(Json(json!({
            "games": games_page.0, "total": games_page.1, "all": games_all, "offset": pq.offset(),
            "visible": can_see_games,
        })));
    }
    // Extra details (each behind its own switch) and age from the birthday.
    let (real_name, gender, birth, country): (
        Option<String>,
        Option<String>,
        Option<chrono::NaiveDate>,
        Option<String>,
    ) = sqlx::query_as("SELECT real_name, gender, birth_date, country FROM users WHERE id = $1")
        .bind(p.id)
        .fetch_one(&st.db)
        .await?;
    let age = birth.map(|b| {
        let t = Utc::now().date_naive();
        use chrono::Datelike;
        t.year() - b.year() - i32::from((t.month(), t.day()) < (b.month(), b.day()))
    });
    // Mini activity events for the last 3 days: new friends and first plays.
    let mut events: Vec<Value> = Vec::new();
    if is_self || show_friends {
        let rows: Vec<(String, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT u.handle, u.display_name, f.accepted_at FROM friendships f
             JOIN users u ON u.id = CASE WHEN f.user_a = $1 THEN f.user_b ELSE f.user_a END
             WHERE (f.user_a = $1 OR f.user_b = $1) AND f.status = 'accepted'
               AND f.accepted_at > now() - interval '3 days' AND u.delete_after IS NULL AND u.banned_at IS NULL AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now()))
               AND NOT u.is_test
             ORDER BY f.accepted_at DESC LIMIT 10",
        )
        .bind(p.id)
        .fetch_all(&st.db)
        .await?;
        events.extend(rows.into_iter().map(
            |(h, d, at)| json!({ "kind": "friend", "at": at, "handle": h, "display_name": d }),
        ));
    }
    if can_see_history && can_see_games {
        let rows: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT game_id, min(started_at) FROM sessions WHERE user_id = $1 AND NOT (game_id = ANY($2))
             GROUP BY game_id HAVING min(started_at) > now() - interval '3 days' ORDER BY 2 DESC LIMIT 10",
        )
        .bind(p.id)
        .bind(&hidden)
        .fetch_all(&st.db)
        .await?;
        events.extend(
            rows.into_iter()
                // only games the viewer can see by name (never leak an unlisted id)
                .filter(|(g, _)| {
                    games
                        .iter()
                        .any(|x| x["game_id"] == g.as_str() && x["listed"] == true)
                })
                .map(|(g, at)| {
                    let name = games
                        .iter()
                        .find(|x| x["game_id"] == g.as_str())
                        .map(|x| x["name"].clone());
                    json!({ "kind": "first_play", "at": at, "game_id": g, "name": name })
                }),
        );
    }
    let achievements = if can_see_games && show("achievements") {
        crate::achievements::for_user(&st, p.id, &totals_hidden).await?
    } else {
        Value::Null
    };
    let milestones = if can_see_games && show("achievements") {
        crate::milestones::for_user(&st, p.id, &totals_hidden).await?
    } else {
        Value::Null
    };
    // WoW characters from the addon. Retail cards are Battle.net-verified. Forever
    // cards are included without a tick until that account list is on. A profile
    // set to one flavour omits the other from this response; the rows stay stored.
    let wow_show = crate::wowpage::profile_show(&st, p.id).await?;
    let wow_default = crate::wowpage::default_flavour(&st, p.id).await?;
    let wow_characters = if wow_show == "none"
        || !(can_see_games
            && show("wow_characters")
            && crate::features::on(&st, "wow_characters").await)
    {
        if wow_show == "none" {
            json!([])
        } else {
            Value::Null
        }
    } else if can_see_games
        && show("wow_characters")
        && crate::features::on(&st, "wow_characters").await
    {
        // Hidden rows stay stored. The profile never lists them, including for the owner.
        let mut c = crate::wow::characters(&st, p.id, false, true).await?;
        crate::wowchar::warm_guilds(
            &st,
            c.iter()
                .filter(|x| x["show_guild"] == true && x["hidden"] == false)
                .filter(|x| {
                    x["guild"].is_null()
                        || (x["game_id"] == "wow"
                            && x["guild"].is_string()
                            && x["guild_armory"].is_null())
                })
                .filter_map(|x| x["id"].as_str().and_then(|i| i.parse().ok()))
                .collect(),
        );
        c.retain(|x| {
            !x["game_id"]
                .as_str()
                .is_some_and(|g| hidden.iter().any(|h| h == g))
        });
        if wow_show != "both" {
            c.retain(|x| x["game_id"].as_str() == Some(wow_show.as_str()));
        }
        // Hours stay on the manager. The public cards do not receive them.
        for row in &mut c {
            if let Some(o) = row.as_object_mut() {
                o.remove("played_min");
                o.remove("played_at");
            }
        }
        json!(c)
    } else {
        Value::Null
    };
    let (retail_n, forever_n) = match wow_characters.as_array() {
        Some(rows) => (
            rows.iter().filter(|x| x["game_id"] == "wow").count() as i64,
            rows.iter()
                .filter(|x| x["game_id"] == "wow_forever")
                .count() as i64,
        ),
        None => (0, 0),
    };
    let (wow_open, wow_toggle) =
        crate::wowpage::public_roster(&wow_show, &wow_default, retail_n, forever_n);
    if can_see_history && can_see_games {
        recent = recent_sessions(&st, p.id, is_self, &hidden).await?;
    }

    // Friends grid: the user's own, friends' and public profiles (unless switched off).
    let mut friend_grid = Value::Null;
    if is_self || show_friends {
        // unfiltered: what may be shown depends on this viewer, not on the profile owner
        let mut fl = friends::list_unfiltered(&st, p.id).await?;
        fl.friends.retain(|f| !test_handles.contains(&f.handle));
        // Friends who hide their game (or are private to this viewer) show no game here.
        let fids: Vec<String> = fl.friends.iter().map(|f| f.handle.clone()).collect();
        let quiet: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT u.handle FROM users u WHERE u.handle = ANY($1) AND NOT ({} AND (u.public_profile OR u.id = ANY($2)))",
            crate::account::sql_shows("now_playing")
        )))
        .bind(&fids)
        .bind(match viewer {
            Some(v) => friends::friend_ids(&st, v).await?.into_iter().chain([v]).collect::<Vec<_>>(),
            None => vec![],
        })
        .fetch_all(&st.db)
        .await?;
        // Friends who are private to this viewer (or blocked either way) show as offline.
        let closed: Vec<String> = sqlx::query_scalar(
            "SELECT u.handle FROM users u WHERE u.handle = ANY($1) AND (
                 NOT (u.public_profile OR u.id = ANY($2)) OR u.age_review_at IS NOT NULL
                 OR EXISTS (SELECT 1 FROM blocks b
                            WHERE (b.blocker = u.id AND b.blocked = $3) OR (b.blocker = $3 AND b.blocked = u.id)))",
        )
        .bind(&fids)
        .bind(match viewer {
            Some(v) => friends::friend_ids(&st, v).await?.into_iter().chain([v]).collect::<Vec<_>>(),
            None => vec![],
        })
        .bind(viewer)
        .fetch_all(&st.db)
        .await?;
        // each friend's own hidden games stay hidden from visitors
        let friend_hidden: Vec<(String, String)> = if is_self {
            vec![]
        } else {
            sqlx::query_as(
                "SELECT u.handle, h.game_id FROM hidden_games h JOIN users u ON u.id = h.user_id
                 WHERE u.handle = ANY($1) AND u.id IS DISTINCT FROM $2",
            )
            .bind(&fids)
            .bind(viewer)
            .fetch_all(&st.db)
            .await?
        };
        let friend_users: Vec<(Uuid, String)> =
            sqlx::query_as("SELECT id, handle FROM users WHERE handle = ANY($1)")
                .bind(&fids)
                .fetch_all(&st.db)
                .await?;
        let friend_uids: Vec<Uuid> = friend_users.iter().map(|u| u.0).collect();
        let gate = crate::game_flags::Gate::load(&st, viewer, &friend_uids).await?;
        let mut list: Vec<Value> = fl
            .friends
            .iter()
            .map(|f| {
                let open = !closed.contains(&f.handle);
                let show_game = open
                    && !quiet.contains(&f.handle)
                    && f.presence.game_id.as_deref().is_some_and(|g| {
                        g != names::UNLISTED_ID
                            && !friend_hidden
                                .iter()
                                .any(|(h, id)| *h == f.handle && id == g)
                            && !friend_users
                                .iter()
                                .any(|(id, h)| *h == f.handle && gate.hides(*id, g))
                    });
                json!({
                    "handle": f.handle,
                    "display_name": f.display_name,
                    "avatar": f.avatar,
                    "status": if open { f.presence.status.as_str() } else { "offline" },
                    "game_name": if show_game { f.presence.game_name.clone() } else { None },
                    "game_id": if show_game { f.presence.game_id.clone() } else { None },
                    // Keep Spotify hidden while a game is active, even if the game name is private.
                    "listening_to": if open && f.presence.game_name.is_none() {
                        f.presence.listening_to.clone()
                    } else {
                        None
                    },
                })
            })
            .collect();
        list.sort_by_key(|f| match (f["status"].as_str(), f["game_name"].is_null()) {
            (Some("online"), false) => 0,
            (Some("online"), true) => 1,
            (Some("away"), _) => 2,
            _ => 3,
        });
        friend_grid = json!(list);
    }

    // Never expose a raw SteamID as a name: until the persona name is known, display is null
    // (and a lookup runs in the background).
    let rows: Vec<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT provider, display, provider_uid FROM linked_accounts
         WHERE user_id = $1 AND verified AND show_on_profile ORDER BY array_position(ARRAY['steam','bnet','discord'], provider)",
    )
    .bind(p.id)
    .fetch_all(&st.db)
    .await?;
    // "Show connected account names" off: other viewers get the provider and the verified
    // tick only (no name, no link that would identify the account).
    let names = show("connection_names");
    let mut linked: Vec<Value> = rows
        .into_iter()
        .map(|(prov, display, puid)| {
            if !names {
                return json!({ "provider": prov, "display": null, "verified": true });
            }
            let raw = display.as_deref().is_none_or(|d| d == puid);
            if prov == "steam" {
                if raw {
                    if let Ok(sid) = puid.parse::<u64>() {
                        let (st2, uid) = (st.clone(), p.id);
                        tokio::spawn(
                            async move { crate::steam::refresh_persona(&st2, uid, sid).await },
                        );
                    }
                }
                json!({ "provider": prov, "display": if raw { None } else { display }, "verified": true,
                        "url": format!("https://steamcommunity.com/profiles/{puid}") })
            } else if prov == "discord" {
                json!({ "provider": prov, "display": display, "verified": true,
                        "url": format!("https://discord.com/users/{puid}") })
            } else {
                json!({ "provider": prov, "display": display, "verified": true })
            }
        })
        .collect();
    let spotify: Option<String> = sqlx::query_scalar("SELECT spotify_url FROM users WHERE id = $1")
        .bind(p.id)
        .fetch_one(&st.db)
        .await?;
    if let Some(url) = spotify.filter(|u| !u.is_empty()) {
        let user = url.rsplit('/').next().unwrap_or("").to_string();
        linked.push(if names {
            json!({ "provider": "spotify", "display": user, "verified": false, "url": url })
        } else {
            json!({ "provider": "spotify", "display": null, "verified": false })
        });
    }
    let linked = Value::Array(linked);
    let has_rig = rig.as_object().is_some_and(|o| !o.is_empty());

    let mut body = json!({
        "handle": p.handle,
        "display_name": p.display_name,
        "member_since": created,
        "relation": relation,
        "friend_count": friend_count,
        "shares_activity": shares,
        "public_profile": public,
        "history_visible": can_see_history,
        "games_visible": can_see_games,
        "previous_names": previous,
        "privacy": if is_self { crate::account::privacy_view(&privacy) } else { Value::Null },
        "presence": presence,
        "games": games_page.0,
        "games_total": games_all,
        "games_filter": if week_only { "week" } else { "all" },
        "overall": { "total_min": total_min, "minutes_7d": min_7d, "tenths_7d": tenths_7d, "week_label": week_label, "days": week_days },
        "recent": recent,
        "recent_days": RECENT_DAYS,
        "avatar": avatar,
        "about": if show("about") { about } else { None },
        "location": if show("location") { location } else { None },
        "gaming_style": if show("gaming_style") { style } else { None },
        "real_name": if show("real_name") { real_name } else { None },
        "gender": if show("gender") { gender } else { None },
        "age": if show("age") { age } else { None },
        "country": if show("location") { country } else { None },
        "events": events,
        "achievements": achievements,
        "milestones": milestones,
        "wow_refreshing": wow_characters.is_array() && crate::wow::stale_refresh_running(p.id),
        "wow_characters": wow_characters,
        "wow_default": wow_default,
        "wow_show": wow_show,
        "wow_open": wow_open,
        "wow_toggle": wow_toggle,
        "rig": if has_rig && show("rig") { rig } else { Value::Null },
        "friends": friend_grid,
        "linked": linked,
        "delete_after": if is_self { json!(delete_after) } else { Value::Null },
    });
    if let Some(obj) = body.as_object_mut() {
        let show_gp = show("gaming_preferences");
        obj.insert(
            "favorite_genres".into(),
            json!(if show_gp { favorite_genres } else { None }),
        );
        obj.insert(
            "usually_on".into(),
            json!(if show_gp { usually_on } else { None }),
        );
        obj.insert(
            "voice_chat".into(),
            json!(if show_gp { voice_chat } else { None }),
        );
        obj.insert(
            "gaming_region".into(),
            json!(if show_gp { gaming_region } else { None }),
        );
    }
    Ok(Json(body))
}

async fn recent_sessions(
    st: &AppState,
    user: Uuid,
    is_self: bool,
    hidden: &[String],
) -> ApiResult<Vec<Value>> {
    let rows: Vec<(String, DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT game_id, ended_at, duration_s::bigint FROM sessions
         WHERE user_id = $1 AND ended_at >= $2 AND duration_s >= 60
         ORDER BY ended_at DESC LIMIT $3",
    )
    .bind(user)
    .bind(Utc::now() - Duration::days(RECENT_DAYS))
    .bind(RECENT_LIMIT)
    .fetch_all(&st.db)
    .await?;
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|(gid, _, _)| is_self || !hidden.iter().any(|h| h == gid))
        .collect();
    let ids: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let named = names::public_names(st, &ids).await?;
    let own = if is_self {
        presence::own_names_for(st, user, &ids).await?
    } else {
        Default::default()
    };
    Ok(rows
        .into_iter()
        .map(|(gid, ended, secs)| {
            let (id, name) = match named.get(&gid) {
                Some(n) => (gid, n.clone()),
                None if is_self => {
                    let n = own.get(&gid).cloned();
                    (gid, n.unwrap_or_else(|| names::UNLISTED_TITLE.to_string()))
                }
                None => (
                    names::UNLISTED_ID.to_string(),
                    names::UNLISTED_NAME.to_string(),
                ),
            };
            json!({ "game_id": id, "game_name": name, "ended_at": ended, "duration_s": secs })
        })
        .collect())
}

#[derive(Deserialize)]
struct ReportReq {
    reason: Option<String>,
}

/// Report a profile to the moderators (one open report per reporter and profile).
async fn report_profile(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Path(handle): Path<String>,
    Json(r): Json<ReportReq>,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    st.rate_limit(
        format!("profile-report:{}", a.user.id),
        10,
        std::time::Duration::from_secs(3600),
    )?;
    let p = friends::find_visible(&st, Some(a.user.id), &handle).await?;
    if p.id == a.user.id {
        return Err(AppError::bad_request(
            "own_profile",
            "You can't report yourself.",
        ));
    }
    let reason: Option<String> = r
        .reason
        .map(|s| {
            s.chars()
                .filter(|c| !c.is_control())
                .take(300)
                .collect::<String>()
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty());
    sqlx::query(
        "INSERT INTO profile_reports(target, reporter, reason) VALUES($1, $2, $3)
         ON CONFLICT (target, reporter) WHERE resolved_at IS NULL DO UPDATE SET reason = excluded.reason",
    )
    .bind(p.id)
    .bind(a.user.id)
    .bind(reason)
    .execute(&st.db)
    .await?;
    Ok(Json(json!({ "ok": true })))
}
