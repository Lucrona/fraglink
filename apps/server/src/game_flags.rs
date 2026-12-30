//! Staff verification and 18+ flags per game (`game_flags`), and the one rule for who
//! may see an 18+ game.
//!
//! **18+ rule.** A player always sees their own games. Anyone else sees a player's 18+
//! game only when the viewer is signed in, is an adult and switched "Show 18+ games"
//! on, *and* the player is an adult who switched "Display my 18+ games publicly" on.
//! An account with no date of birth is treated like an under-18 account.
//! Under-18 accounts never see, or show others, an 18+ game. Friends are viewers like
//! anyone else.
//!
//! Every surface applies it on the server: in SQL with [`sql_visible`], in Rust with
//! [`Gate`].

use crate::catalogue_filter::{has_adult_descriptor, looks_adult, parse_descriptor_ids};
use crate::error::ApiResult;
use crate::AppState;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// SQL: the `users` row `u` is a known adult (so may use the 18+ switches). An account
/// with no date of birth is not a known adult: it is treated like an under-18 account.
pub fn sql_adult(u: &str) -> String {
    format!(
        "NOT {u}.is_minor AND {u}.age_review_at IS NULL AND {u}.birth_date IS NOT NULL
          AND {u}.birth_date <= (now() AT TIME ZONE 'Australia/Sydney')::date - interval '18 years'"
    )
}

/// Whether `uid` is a known adult (see [`sql_adult`]).
pub async fn is_known_adult(st: &AppState, uid: Uuid) -> ApiResult<bool> {
    crate::account::refresh_minor_from_dob(st, uid).await?;
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT EXISTS (SELECT 1 FROM users u WHERE u.id = $1 AND {})",
        sql_adult("u")
    )))
    .bind(uid)
    .fetch_one(&st.db)
    .await?)
}

/// SQL: `viewer` has 18+ games on and `owner` shows theirs. Both must be adults.
fn sql_both_allow(owner: &str, viewer: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM users av WHERE av.id = {viewer}::uuid AND av.show_adult_games AND {va})
          AND EXISTS (SELECT 1 FROM users ao WHERE ao.id = {owner} AND ao.show_adult_publicly AND {oa}))",
        va = sql_adult("av"),
        oa = sql_adult("ao"),
    )
}

/// SQL condition: may `viewer` (a uuid expression, NULL when signed out) be told that
/// the user `owner` played the game `game`. All three are SQL expressions or bind
/// parameters chosen by the caller, never user input.
pub fn sql_visible(game: &str, owner: &str, viewer: &str) -> String {
    format!(
        "coalesce({owner} = {viewer}::uuid
          OR NOT EXISTS (SELECT 1 FROM game_flags gf WHERE gf.game_id = {game} AND gf.is_adult)
          OR {both}, false)",
        both = sql_both_allow(owner, viewer),
    )
}

/// Which of `viewers` may see `owner`'s 18+ games.
pub async fn viewers_allowed(st: &AppState, owner: Uuid, viewers: &[Uuid]) -> ApiResult<Vec<Uuid>> {
    let sql = format!(
        "SELECT v.id FROM unnest($2::uuid[]) AS v(id) WHERE v.id = $1 OR {}",
        sql_both_allow("$1", "v.id")
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(owner)
        .bind(viewers)
        .fetch_all(&st.db)
        .await?)
}

/// Whether `viewer` has 18+ games switched on and may use that switch.
pub async fn viewer_sees_adult(st: &AppState, viewer: Option<Uuid>) -> ApiResult<bool> {
    let Some(v) = viewer else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT EXISTS (SELECT 1 FROM users av WHERE av.id = $1 AND av.show_adult_games AND {})",
        sql_adult("av")
    )))
    .bind(v)
    .fetch_one(&st.db)
    .await?)
}

/// Whether `viewer` may open the game page of an 18+ game: an adult who has "Show 18+
/// games" on, or who has played it themselves.
pub async fn may_open_page(st: &AppState, viewer: Option<Uuid>, game_id: &str) -> ApiResult<bool> {
    let Some(v) = viewer else {
        return Ok(false);
    };
    let sql = format!(
        "SELECT EXISTS (SELECT 1 FROM users av WHERE av.id = $1 AND {adult} AND (av.show_adult_games
           OR EXISTS (SELECT 1 FROM user_game_stats g WHERE g.user_id = av.id AND g.game_id = $2)))",
        adult = sql_adult("av")
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(v)
        .bind(game_id)
        .fetch_one(&st.db)
        .await?)
}

/// Every 18+ game id.
pub async fn adult_ids(st: &AppState) -> ApiResult<HashSet<String>> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT game_id FROM game_flags WHERE is_adult")
        .fetch_all(&st.db)
        .await?;
    Ok(ids.into_iter().collect())
}

/// Games staff marked "not 18+", whatever the automatic check says.
pub async fn not_adult_ids(st: &AppState) -> ApiResult<HashSet<String>> {
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT game_id FROM game_flags WHERE adult_override = 'no'")
            .fetch_all(&st.db)
            .await?;
    Ok(ids.into_iter().collect())
}

pub async fn is_adult(st: &AppState, game_id: &str) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM game_flags WHERE game_id = $1 AND is_adult)",
    )
    .bind(game_id)
    .fetch_one(&st.db)
    .await?)
}

/// What one viewer may see of several players, loaded in at most three queries.
pub struct Gate {
    viewer: Option<Uuid>,
    adult: HashSet<String>,
    /// Players whose 18+ games this viewer may see.
    open: HashSet<Uuid>,
}

impl Gate {
    pub async fn load(st: &AppState, viewer: Option<Uuid>, owners: &[Uuid]) -> ApiResult<Gate> {
        let adult = adult_ids(st).await?;
        let mut open = HashSet::new();
        if !adult.is_empty() && viewer_sees_adult(st, viewer).await? {
            let ids: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT ao.id FROM users ao WHERE ao.id = ANY($1) AND ao.show_adult_publicly AND {}",
                sql_adult("ao")
            )))
            .bind(owners)
            .fetch_all(&st.db)
            .await?;
            open.extend(ids);
        }
        Ok(Gate {
            viewer,
            adult,
            open,
        })
    }

    /// Whether `game` played by `owner` must be kept from this viewer.
    pub fn hides(&self, owner: Uuid, game: &str) -> bool {
        self.viewer != Some(owner) && self.adult.contains(game) && !self.open.contains(&owner)
    }
}

/// The 18+ games `owner` has played (or is playing) that `viewer` may not be told
/// about. Used like the hidden-games list.
pub async fn concealed(st: &AppState, viewer: Option<Uuid>, owner: Uuid) -> ApiResult<Vec<String>> {
    let sql = format!(
        "SELECT gf.game_id FROM game_flags gf
         WHERE gf.is_adult AND NOT {}
           AND gf.game_id IN (SELECT game_id FROM sessions WHERE user_id = $1
                              UNION SELECT game_id FROM steam_playtime WHERE user_id = $1
                              UNION SELECT game_id FROM hours_entries WHERE user_id = $1
                              UNION SELECT game_id FROM presence WHERE user_id = $1 AND game_id IS NOT NULL)",
        sql_visible("gf.game_id", "$1", "$2")
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(owner)
        .bind(viewer)
        .fetch_all(&st.db)
        .await?)
}

/// `owner`'s hidden games plus the 18+ ones `viewer` may not see. For the owner looking
/// at their own figures, nothing.
pub async fn hidden_for(
    st: &AppState,
    viewer: Option<Uuid>,
    owner: Uuid,
) -> ApiResult<Vec<String>> {
    if viewer == Some(owner) {
        return Ok(vec![]);
    }
    let mut out = crate::account::hidden_games(st, owner).await?;
    out.extend(concealed(st, viewer, owner).await?);
    Ok(out)
}

// ------------------------------------------------------------------ verification

pub async fn is_verified(st: &AppState, game_id: &str) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM game_flags WHERE game_id = $1 AND verified_at IS NOT NULL)",
    )
    .bind(game_id)
    .fetch_one(&st.db)
    .await?)
}

/// The ids staff have verified, sorted.
pub async fn verified_ids(st: &AppState) -> ApiResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT game_id FROM game_flags WHERE verified_at IS NOT NULL ORDER BY game_id",
    )
    .fetch_all(&st.db)
    .await?)
}

/// The flags as Admin > Games shows them (defaults when the game has no row).
pub async fn admin_view(st: &AppState, game_id: &str) -> ApiResult<Value> {
    let row: Option<(Option<DateTime<Utc>>, String, bool, bool)> = sqlx::query_as(
        "SELECT verified_at, adult_override, adult_auto, is_adult FROM game_flags WHERE game_id = $1",
    )
    .bind(game_id)
    .fetch_optional(&st.db)
    .await?;
    let (at, adult_override, adult_auto, is_adult) =
        row.unwrap_or_else(|| (None, "auto".into(), false, false));
    Ok(json!({
        "verified": at.is_some(),
        "verified_at": at,
        "adult_override": adult_override,
        "adult_auto": adult_auto,
        "is_adult": is_adult,
    }))
}

/// `to` now holds what was recorded under `from` (merge, mapping, retirement): if `from`
/// is 18+, so is `to`, unless staff already decided `to` themselves.
/// Returns whether `to` became 18+ by this.
pub async fn carry_adult(
    conn: &mut sqlx::PgConnection,
    from: &str,
    to: &str,
) -> sqlx::Result<bool> {
    let before: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM game_flags WHERE game_id = $1 AND is_adult)",
    )
    .bind(to)
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO game_flags (game_id, adult_override)
         SELECT $2, 'yes' FROM game_flags WHERE game_id = $1 AND is_adult
         ON CONFLICT (game_id) DO UPDATE SET adult_override = 'yes', updated_at = now()
         WHERE game_flags.adult_override = 'auto'",
    )
    .bind(from)
    .bind(to)
    .execute(&mut *conn)
    .await?;
    if before {
        return Ok(false);
    }
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM game_flags WHERE game_id = $1 AND is_adult)")
        .bind(to)
        .fetch_one(conn)
        .await
}

// ------------------------------------------------------------------ keeping adult_auto current

/// Work out `adult_auto` again for `ids` from the stored Steam details (their own, or
/// another entry's for the same Steam app id) and every name the server has for them.
/// Returns whether anything changed.
pub async fn refresh(st: &AppState, ids: &[String]) -> ApiResult<bool> {
    if ids.is_empty() {
        return Ok(false);
    }
    let mut appids: HashMap<String, i32> = ids
        .iter()
        .filter_map(|i| {
            i.strip_prefix("steam:")
                .and_then(|n| n.parse().ok())
                .map(|n| (i.clone(), n))
        })
        .collect();
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    let rows: Vec<(String, String, Option<i32>)> =
        sqlx::query_as("SELECT id, name, steam_appid FROM games WHERE id = ANY($1)")
            .bind(ids)
            .fetch_all(&st.db)
            .await?;
    for (id, name, appid) in rows {
        if let Some(a) = appid {
            appids.insert(id.clone(), a);
        }
        names.entry(id).or_default().push(name);
    }
    let cached: Vec<(String, i32)> = sqlx::query_as(
        "SELECT game_id, steam_appid FROM game_feed_cache
         WHERE game_id = ANY($1) AND steam_appid IS NOT NULL",
    )
    .bind(ids)
    .fetch_all(&st.db)
    .await?;
    appids.extend(cached);
    let wanted: Vec<i32> = appids.values().copied().collect();
    let details: Vec<(String, Option<i32>, Option<String>, Option<Value>)> = sqlx::query_as(
        "SELECT game_id, steam_appid, details_json->>'name',
                details_json->'content_descriptors'->'ids'
         FROM game_feed_cache
         WHERE details_json IS NOT NULL AND (game_id = ANY($1) OR steam_appid = ANY($2))",
    )
    .bind(ids)
    .bind(&wanted)
    .fetch_all(&st.db)
    .await?;
    let mut by_id: HashMap<&str, bool> = HashMap::new();
    let mut by_app: HashMap<i32, bool> = HashMap::new();
    for (id, appid, store_name, desc) in &details {
        let adult = desc
            .as_ref()
            .is_some_and(|d| has_adult_descriptor(&parse_descriptor_ids(d)))
            || store_name.as_deref().is_some_and(looks_adult);
        *by_id.entry(id.as_str()).or_default() |= adult;
        if let Some(a) = appid {
            *by_app.entry(*a).or_default() |= adult;
        }
    }
    let overrides = crate::game_overrides::current(st).await?;
    let auto: Vec<bool> = ids
        .iter()
        .map(|id| {
            by_id.get(id.as_str()) == Some(&true)
                || appids.get(id).and_then(|a| by_app.get(a)) == Some(&true)
                || names
                    .get(id)
                    .is_some_and(|n| n.iter().any(|n| looks_adult(n)))
                || overrides
                    .get(id)
                    .and_then(|o| o.name.as_deref())
                    .is_some_and(looks_adult)
                || crate::names::list_name(st, id).is_some_and(|n| looks_adult(&n))
        })
        .collect();
    let changed = sqlx::query(
        "INSERT INTO game_flags (game_id, adult_auto)
         SELECT u.g, u.a FROM unnest($1::text[], $2::bool[]) AS u(g, a)
         WHERE u.a OR EXISTS (SELECT 1 FROM game_flags f WHERE f.game_id = u.g)
         ON CONFLICT (game_id) DO UPDATE SET adult_auto = excluded.adult_auto, updated_at = now()
         WHERE game_flags.adult_auto IS DISTINCT FROM excluded.adult_auto",
    )
    .bind(ids)
    .bind(&auto)
    .execute(&st.db)
    .await?
    .rows_affected()
        > 0;
    if changed {
        published(st).await;
    }
    Ok(changed)
}

/// [`refresh`] for a caller that must not fail because of it.
pub async fn refresh_logged(st: &AppState, ids: &[String]) {
    if let Err(e) = refresh(st, ids).await {
        tracing::warn!("18+ check failed: {}", e.message);
    }
}

/// Steam details arrived for `game_id`: check it, and every other id for the same app.
pub async fn refresh_for_details(st: &AppState, game_id: &str, appid: Option<i32>) {
    let mut ids = vec![game_id.to_string()];
    if let Some(a) = appid {
        let same: Result<Vec<String>, _> = sqlx::query_scalar(
            "SELECT id FROM games WHERE steam_appid = $1
             UNION SELECT game_id FROM game_feed_cache WHERE steam_appid = $1",
        )
        .bind(a)
        .fetch_all(&st.db)
        .await;
        match same {
            Ok(more) => ids.extend(more),
            Err(e) => tracing::warn!("18+ check: ids for app {a}: {e}"),
        }
        ids.push(format!("steam:{a}"));
        ids.sort();
        ids.dedup();
    }
    refresh_logged(st, &ids).await;
}

/// Every game the server knows. Run at start-up and after the games list loads.
pub async fn refresh_all(st: &AppState) -> ApiResult<()> {
    let mut ids: HashSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT id FROM games WHERE id NOT LIKE 'manual:%'
         UNION SELECT game_id FROM game_feed_cache",
    )
    .fetch_all(&st.db)
    .await?
    .into_iter()
    .collect();
    ids.extend(
        crate::game_history::all_catalogue(st)
            .await?
            .into_iter()
            .map(|g| g.id),
    );
    let ids: Vec<String> = ids.into_iter().collect();
    for chunk in ids.chunks(5000) {
        refresh(st, chunk).await?;
    }
    Ok(())
}

/// [`refresh_all`] at start-up (the first run fills the flags for games already known),
/// then hourly for names that arrive any other way (command-line tools, games list
/// updates).
pub async fn refresh_loop(st: AppState) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
    loop {
        tick.tick().await;
        if let Err(e) = refresh_all(&st).await {
            tracing::warn!("18+ sweep failed: {}", e.message);
        }
    }
}

/// A flag changed: drop every cached response that could still show the old state and
/// send live friends lists again.
pub async fn published(st: &AppState) {
    crate::game_history::invalidate_catalogue(st);
    crate::sig::forget_all();
    if let Err(e) = crate::presence::resend_in_game(st).await {
        tracing::warn!("friends refresh after a game flag change: {}", e.message);
    }
}
