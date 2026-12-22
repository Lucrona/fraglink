//! Profile trophy case: milestones computed from the account's real join date, hours,
//! games and sessions. Nothing is stored; a milestone is omitted when the data isn't there.

use crate::error::ApiResult;
use crate::AppState;
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

const HOUR_TIERS: [(i64, &str); 6] = [
    (100, "100 Hours Club"),
    (500, "500 Hours Club"),
    (1_000, "1,000 Hours Club"),
    (5_000, "5,000 Hours Club"),
    (10_000, "10,000 Hours Club"),
    (20_000, "20,000+ Hours Club"),
];
const GAME_HOUR_TIERS: [(i64, &str); 5] = [
    (100, "100h in one game"),
    (500, "500h in one game"),
    (1_000, "1,000h Veteran"),
    (5_000, "5,000h Veteran"),
    (10_000, "10,000h Veteran"),
];
const LIBRARY_TIERS: [(i64, &str); 4] = [
    (25, "25 Games Tracked"),
    (50, "50 Games Tracked"),
    (100, "100 Games Tracked"),
    (250, "250+ Games Tracked"),
];

fn hours_num(min: i64) -> String {
    let h = min.max(0) / 60;
    if min > 0 && min < 60 {
        "<1".into()
    } else {
        h.to_string()
    }
}

fn pick_tier<'a>(value: i64, tiers: &'a [(i64, &'a str)]) -> Option<(i64, &'a str)> {
    tiers.iter().rev().find(|(n, _)| value >= *n).copied()
}

/// Walk sessions in time order and return the instant cumulative tracked hours crossed `need_h`.
fn crossed_at(sessions: &[(DateTime<Utc>, i64)], need_h: i64) -> Option<DateTime<Utc>> {
    let need_s = need_h.saturating_mul(3600);
    let mut acc = 0i64;
    for (at, secs) in sessions {
        acc += (*secs).max(0);
        if acc >= need_s {
            return Some(*at);
        }
    }
    None
}

fn current_streak(days: &[NaiveDate], today: NaiveDate) -> i64 {
    if days.is_empty() {
        return 0;
    }
    let last = *days.last().unwrap();
    if last != today && last != today - chrono::Duration::days(1) {
        return 0;
    }
    let mut n = 1i64;
    for w in days.windows(2).rev() {
        if w[1] - w[0] == chrono::Duration::days(1) {
            n += 1;
        } else {
            break;
        }
    }
    n
}

pub async fn for_user(st: &AppState, user: Uuid, hidden: &[String]) -> ApiResult<Value> {
    let created: DateTime<Utc> = sqlx::query_scalar("SELECT created_at FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(&st.db)
        .await?;
    let tz = crate::week::zone(st, Some(user), None).await;
    let today = Utc::now()
        .with_timezone(&crate::week::parse_tz(&tz))
        .date_naive();

    let games: Vec<(String, i64)> = sqlx::query_as(
        "SELECT game_id, display_min FROM user_game_stats
         WHERE user_id = $1 AND display_min > 0 AND NOT (game_id = ANY($2))
         ORDER BY display_min DESC, game_id",
    )
    .bind(user)
    .bind(hidden)
    .fetch_all(&st.db)
    .await?;
    let total_min: i64 = games.iter().map(|g| g.1).sum();
    let games_n = games.len() as i64;
    let top = games.first().cloned();

    let sessions: Vec<(DateTime<Utc>, i64, String)> = sqlx::query_as(
        "SELECT ended_at, duration_s::bigint, game_id FROM sessions
         WHERE user_id = $1 AND NOT (game_id = ANY($2))
         ORDER BY ended_at, started_at",
    )
    .bind(user)
    .bind(hidden)
    .fetch_all(&st.db)
    .await?;
    let session_pairs: Vec<(DateTime<Utc>, i64)> =
        sessions.iter().map(|(at, s, _)| (*at, *s)).collect();

    let days: Vec<NaiveDate> = sqlx::query_scalar(
        "SELECT DISTINCT (started_at AT TIME ZONE $3)::date d FROM sessions
         WHERE user_id = $1 AND NOT (game_id = ANY($2)) ORDER BY d",
    )
    .bind(user)
    .bind(hidden)
    .bind(&tz)
    .fetch_all(&st.db)
    .await?;
    let longest = crate::achievements::longest_streak(&days);
    let current = current_streak(&days, today);

    let mut items = Vec::new();
    items.push(json!({
        "key": "joined",
        "title": "Beta Pioneer",
        "line": format!("Member since {}", created.format("%-d %b %Y")),
        "detail": "Joined Fraglink in the open beta",
        "at": created,
        "game_id": Value::Null,
        "game_name": Value::Null,
    }));

    if let Some((need, title)) = pick_tier(total_min / 60, &HOUR_TIERS) {
        let at = crossed_at(&session_pairs, need).map(|t| t.max(created));
        items.push(json!({
            "key": "hours",
            "title": title,
            "line": format!("{} total hours tracked", hours_num(total_min)),
            "detail": at.map(|t| format!("Reached {} hours on {}", need, t.format("%-d %b %Y")))
                .unwrap_or_else(|| format!("{} hours on the profile", total_min / 60)),
            "at": at,
            "hours": total_min / 60,
            "game_id": Value::Null,
            "game_name": Value::Null,
        }));
    }

    if let Some((gid, gmin)) = top {
        if let Some((need, title)) = pick_tier(gmin / 60, &GAME_HOUR_TIERS) {
            let named = crate::names::public_names(st, std::slice::from_ref(&gid)).await?;
            let name = named
                .get(&gid)
                .cloned()
                .unwrap_or_else(|| crate::names::UNLISTED_TITLE.to_string());
            let game_sessions: Vec<(DateTime<Utc>, i64)> = sessions
                .iter()
                .filter(|(_, _, g)| g == &gid)
                .map(|(at, s, _)| (*at, *s))
                .collect();
            let at = crossed_at(&game_sessions, need).map(|t| t.max(created));
            items.push(json!({
                "key": "top_game",
                "title": title,
                "line": format!("{} · {} h", name, gmin / 60),
                "detail": at.map(|t| format!("Reached {} h on {}", need, t.format("%-d %b %Y")))
                    .unwrap_or_else(|| format!("{} hours in this game", gmin / 60)),
                "at": at,
                "hours": gmin / 60,
                "game_id": gid,
                "game_name": name,
            }));
        }
    }

    if let Some((need, title)) = pick_tier(games_n, &LIBRARY_TIERS) {
        items.push(json!({
            "key": "library",
            "title": title,
            "line": format!("{} games in library", games_n),
            "detail": format!("Reached {} games tracked", need),
            "at": Value::Null,
            "count": games_n,
            "game_id": Value::Null,
            "game_name": Value::Null,
        }));
    }

    let show_streak = if current >= 3 {
        Some((current, true))
    } else if longest >= 3 {
        Some((longest, false))
    } else {
        None
    };
    if let Some((n, live)) = show_streak {
        let start = if live {
            days.last()
                .copied()
                .map(|d| d - chrono::Duration::days(n - 1))
        } else {
            None
        };
        items.push(json!({
            "key": "streak",
            "title": format!("{}-Day Streak", n),
            "line": if live {
                format!("{} days played in a row", n)
            } else {
                format!("Longest run: {} days in a row", n)
            },
            "detail": start
                .map(|d| format!("Current streak · since {}", d.format("%-d %b %Y")))
                .unwrap_or_else(|| "From tracked play sessions".into()),
            "at": start.map(|d| d.to_string()),
            "days": n,
            "current": live,
            "game_id": Value::Null,
            "game_name": Value::Null,
        }));
    }
    Ok(json!({
        "earned": items.len(),
        "items": items,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_and_streaks() {
        assert_eq!(pick_tier(99, &HOUR_TIERS), None);
        assert_eq!(pick_tier(100, &HOUR_TIERS).unwrap().1, "100 Hours Club");
        assert_eq!(
            pick_tier(20_726, &HOUR_TIERS).unwrap().1,
            "20,000+ Hours Club"
        );
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert_eq!(
            current_streak(
                &[d("2026-12-19"), d("2026-12-20"), d("2026-12-21")],
                d("2026-12-21")
            ),
            3
        );
        assert_eq!(current_streak(&[d("2026-12-10")], d("2026-12-21")), 0);
        let t = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            crossed_at(
                &[
                    (t("2026-01-01T00:00:00Z"), 50 * 3600),
                    (t("2026-01-02T00:00:00Z"), 60 * 3600)
                ],
                100
            ),
            Some(t("2026-01-02T00:00:00Z"))
        );
    }
}
