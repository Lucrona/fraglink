//! Steam auto-remap. Steam playtime imported before the catalogue knew a Steam app id
//! sits on `steam:<appid>`. Once a signature or exactly one catalogue game lists that
//! app id, everything under `steam:<appid>` moves onto that game through the same
//! row moves as Admin > Merge (`admin::move_rows_and_retire`): Steam snapshots,
//! sessions, imported rows, hidden flags and live presence move, nothing is copied,
//! added together or deleted, and `steam:<appid>` is retired as merged so later
//! reports and re-imports of it count as the catalogue game.
//!
//! Runs after each Steam import and after the games list (re)loads. One transaction
//! per catalogue game; already-merged ids are skipped, so running it again is a no-op.
//!
//! Left alone (logged, nothing moves):
//! * the app id is listed by more than one catalogue game (ambiguous),
//! * staff set a detection fix-up for the app id or the `steam:` id (alias),
//! * a player would end up with two Steam snapshots on the game (shown hours use the
//!   higher snapshot, not the sum, so one would stop counting),
//! * a player has imported counters on both sides (only the later one is shown),
//! * the `steam:` id is already retired, or the catalogue game is,
//! * folder hints keep the two apart (same rule as Admin merge).

use std::collections::{BTreeMap, HashMap};

use serde_json::json;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::ApiResult;
use crate::AppState;

/// Label on the Admin history / audit rows written by this job.
pub const ACTOR: &str = "Steam auto-merge";

/// What one run did.
#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct Report {
    /// (steam id, catalogue id)
    pub merged: Vec<(String, String)>,
    /// (steam id, catalogue id or "", reason)
    pub skipped: Vec<(String, String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Route {
    To(String),
    Ambiguous,
    Unknown,
}

/// Where Steam app `appid` belongs, ignoring staff fix-ups: a signature, else the one
/// catalogue game that lists it.
fn route(st: &AppState, appid: u32) -> Route {
    if let Some(g) = st.sigs.by_steam_appid(appid) {
        return Route::To(g.id.clone());
    }
    let Some(db) = crate::games::detectable_db(st) else {
        return Route::Unknown;
    };
    if let Some(g) = db.unique_steam(appid) {
        return Route::To(g.slug.clone());
    }
    if db.by_steam_appid(appid).is_some() {
        return Route::Ambiguous;
    }
    Route::Unknown
}

fn appid_of(id: &str) -> Option<u32> {
    let a = id.strip_prefix("steam:")?;
    if a.is_empty() || !a.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    a.parse().ok()
}

fn lock() -> &'static Mutex<()> {
    static L: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

/// Remap every `steam:<appid>` id that has saved rows. Errors on one game are logged
/// and the rest still run.
pub async fn run(st: &AppState) -> ApiResult<Report> {
    let _g = lock().lock().await;
    let mut report = Report::default();
    if crate::games::detectable_db(st).is_none() {
        // without the list every catalogue lookup would say "unknown"
        return Ok(report);
    }
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT game_id FROM steam_playtime WHERE game_id LIKE 'steam:%'
         UNION SELECT game_id FROM sessions WHERE game_id LIKE 'steam:%'
         UNION SELECT game_id FROM hours_entries WHERE game_id LIKE 'steam:%'",
    )
    .fetch_all(&st.db)
    .await?;
    let retired: HashMap<String, String> =
        sqlx::query_as("SELECT game_id, successor_id FROM game_retirements")
            .fetch_all(&st.db)
            .await?
            .into_iter()
            .collect();
    let aliases: Vec<(String, String)> = sqlx::query_as(
        "SELECT kind, lower(trim(pattern)) FROM detection_aliases WHERE kind IN ('steam', 'id')",
    )
    .fetch_all(&st.db)
    .await?;
    let has_alias = |id: &str, appid: u32| {
        aliases.iter().any(|(k, p)| {
            (k == "steam" && p.parse::<u32>().ok() == Some(appid)) || (k == "id" && p == id)
        })
    };
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in ids {
        let Some(appid) = appid_of(&id) else { continue };
        if retired.contains_key(&id) {
            continue; // already merged (or retired by staff): nothing to do
        }
        match route(st, appid) {
            Route::Unknown => {}
            Route::Ambiguous => {
                report.skipped.push((
                    id,
                    String::new(),
                    "ambiguous: several catalogue games list this Steam app id".into(),
                ));
            }
            Route::To(target) => {
                if has_alias(&id, appid) {
                    report
                        .skipped
                        .push((id, target, "alias: a detection fix-up exists".into()));
                } else {
                    groups.entry(target).or_default().push(id);
                }
            }
        }
    }
    for (target, sources) in groups {
        match remap_group(st, &target, &sources).await {
            Ok(Ok(())) => {
                for s in &sources {
                    report.merged.push((s.clone(), target.clone()));
                }
            }
            Ok(Err(why)) => {
                for s in &sources {
                    report
                        .skipped
                        .push((s.clone(), target.clone(), why.clone()));
                }
            }
            Err(e) => {
                tracing::warn!("steam remap {sources:?} -> {target}: {e:?}");
                for s in &sources {
                    report
                        .skipped
                        .push((s.clone(), target.clone(), format!("error: {}", e.code)));
                }
            }
        }
    }
    for (s, t, why) in &report.skipped {
        tracing::info!("steam remap: skipped {s} -> {t}: {why}");
    }
    if !report.merged.is_empty() {
        tracing::info!("steam remap: merged {:?}", report.merged);
        let reloaded = crate::retire::reload(st).await;
        // after the import's own invalidation, so it needs one of its own
        crate::game_history::invalidate_catalogue(st);
        crate::achievements::clear_all();
        reloaded?;
    }
    Ok(report)
}

/// Shown minutes per (user, game) for these ids, from the same view the site uses.
async fn shown(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ids: &[String],
) -> ApiResult<Vec<(Uuid, String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT user_id, game_id, display_min FROM user_game_stats WHERE game_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?)
}

/// (Steam snapshots, sessions, hours entries) stored under these ids.
async fn row_counts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ids: &[String],
) -> ApiResult<(i64, i64, i64)> {
    Ok(sqlx::query_as(
        "SELECT (SELECT count(*) FROM steam_playtime WHERE game_id = ANY($1)),
                (SELECT count(*) FROM sessions WHERE game_id = ANY($1)),
                (SELECT count(*) FROM hours_entries WHERE game_id = ANY($1))",
    )
    .bind(ids)
    .fetch_one(&mut **tx)
    .await?)
}

/// Why these ids must not be merged automatically, if anything stops it.
async fn blocker(db: &mut sqlx::PgConnection, ids: &[String]) -> ApiResult<Option<String>> {
    // one Steam snapshot per player on the game, or the lower one stops counting
    let multi: Option<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM steam_playtime WHERE game_id = ANY($1)
         GROUP BY user_id HAVING count(DISTINCT steam_appid) > 1 LIMIT 1",
    )
    .bind(ids)
    .fetch_optional(&mut *db)
    .await?;
    if multi.is_some() {
        return Ok(Some(
            "multiple Steam app ids: a player would have more than one Steam snapshot on this game"
                .into(),
        ));
    }
    // imported counters are not added; with one on each side one would stop showing
    let imports: Option<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM hours_entries WHERE game_id = ANY($1) AND tier = 'imported'
         GROUP BY user_id HAVING count(DISTINCT game_id) > 1 LIMIT 1",
    )
    .bind(ids)
    .fetch_optional(&mut *db)
    .await?;
    if imports.is_some() {
        return Ok(Some(
            "imported counters on both ids for a player (later one would hide the other)".into(),
        ));
    }
    Ok(None)
}

/// `Ok(Err(reason))` when the group is skipped.
async fn remap_group(
    st: &AppState,
    target: &str,
    sources: &[String],
) -> ApiResult<Result<(), String>> {
    if crate::retire::effective_id(st, target).await? != target {
        return Ok(Err("the catalogue game is itself retired".into()));
    }
    let target_name = crate::names::list_name(st, target);
    for s in sources {
        if let Some(why) = crate::suggested_merge::blocks_merge(
            st,
            s,
            target,
            s,
            target_name.as_deref().unwrap_or(target),
        ) {
            return Ok(Err(why.to_string()));
        }
    }
    let mut all: Vec<String> = sources.to_vec();
    all.push(target.to_string());
    // checked before any games row is created, and again under the lock below
    let pre = {
        let mut c = st.db.acquire().await?;
        blocker(&mut c, &all).await?
    };
    if let Some(why) = pre {
        return Ok(Err(why));
    }
    crate::names::ensure_game_row(st, target).await?;
    for s in sources {
        crate::names::ensure_game_row(st, s).await?;
    }

    let mut adult_carried = false;
    let mut tx = st.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('fraglink.steam_remap'))")
        .execute(&mut *tx)
        .await?;
    // re-check under the lock: another run may have merged these already
    let done: i64 =
        sqlx::query_scalar("SELECT count(*) FROM game_retirements WHERE game_id = ANY($1)")
            .bind(&all)
            .fetch_one(&mut *tx)
            .await?;
    if done > 0 {
        return Ok(Err("already merged or retired".into()));
    }
    if let Some(why) = blocker(&mut tx, &all).await? {
        return Ok(Err(why));
    }
    let before = shown(&mut tx, &all).await?;
    let moved: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM steam_playtime WHERE game_id = ANY($1)),
                (SELECT count(*) FROM sessions WHERE game_id = ANY($1)),
                (SELECT count(*) FROM hours_entries WHERE game_id = ANY($1))",
    )
    .bind(sources)
    .fetch_one(&mut *tx)
    .await?;
    let rows_before = row_counts(&mut tx, &all).await?;
    for s in sources {
        adult_carried |= crate::admin::move_rows_and_retire(&mut tx, s, target, None).await?;
    }
    let rows_after = row_counts(&mut tx, &all).await?;
    if rows_before != rows_after {
        // never happens with UPDATEs only; refuse rather than lose a row
        return Ok(Err("row count changed during the move".into()));
    }
    let after = shown(&mut tx, &[target.to_string()]).await?;
    // per player: the merged figure may not be below what either id showed
    let mut prev: HashMap<Uuid, (i64, i64)> = HashMap::new();
    for (u, _, m) in &before {
        let e = prev.entry(*u).or_default();
        e.0 = e.0.max(*m);
        e.1 += *m;
    }
    let now: HashMap<Uuid, i64> = after.iter().map(|(u, _, m)| (*u, *m)).collect();
    for (u, (max, _)) in &prev {
        if now.get(u).copied().unwrap_or(0) < *max {
            return Ok(Err(format!(
                "shown total for a player would drop ({max} -> {} min)",
                now.get(u).copied().unwrap_or(0)
            )));
        }
    }
    let users: Vec<_> = prev
        .iter()
        .map(|(u, (max, sum))| {
            json!({ "user": u, "shown_max_before": max, "shown_sum_before": sum,
                    "shown_after": now.get(u).copied().unwrap_or(0) })
        })
        .collect();
    let label = target_name.clone().unwrap_or_else(|| target.to_string());
    for s in sources {
        let summary =
            format!("Moved Steam hours from {s} onto {label} (Steam app id now on the games list)");
        crate::game_history::insert(
            &mut tx,
            st,
            crate::game_history::New::system(ACTOR, "merged", summary)
                .game(target, target_name.clone())
                .diff(json!({ "from": s, "into": target, "into_name": target_name, "auto": true })),
        )
        .await?;
        sqlx::query(
            "INSERT INTO admin_audit(actor_id, actor_handle, action, target, before, after)
             VALUES(NULL, $1, 'game.merge', $2, $3, $4)",
        )
        .bind(ACTOR)
        .bind(format!("game:{s}"))
        .bind(
            json!({ "steam_snapshots": moved.0, "sessions": moved.1, "hours_entries": moved.2,
                      "sources": sources }),
        )
        .bind(json!({ "into": target, "into_name": target_name, "users": users }))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if adult_carried {
        // the target is now 18+: live friends lists must stop naming it
        crate::game_flags::published(st).await;
    }
    Ok(Ok(()))
}
