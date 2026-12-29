//! Profile trophy case: 46 general-gaming milestones computed from real hours, games,
//! sessions, streaks, friends and join date. Nothing is stored.

use crate::error::ApiResult;
use crate::AppState;
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

const TOTAL: usize = 46;

fn hours_of(min: i64) -> i64 {
    min.max(0) / 60
}

fn display_hours(min: i64) -> i64 {
    ((min.max(0) as f64) / 60.0).round() as i64
}

fn hour_earned(min: i64, need_h: i64) -> bool {
    min.max(0) >= need_h.max(0).saturating_mul(60)
}

fn hour_progress(min: i64, need_h: i64) -> i64 {
    let target_min = need_h.max(0).saturating_mul(60);
    if target_min <= 0 {
        0
    } else {
        ((min.max(0).min(target_min) * 100) / target_min).clamp(0, 100)
    }
}

fn shown_hours(min: i64, need_h: i64, earned: bool) -> i64 {
    let rounded = display_hours(min);
    // Rounding can make 9.5 h read as 10. Keep a locked label below the target.
    if !earned && rounded >= need_h {
        hours_of(min)
    } else {
        rounded
    }
}

fn hours_to_go(min: i64, need_h: i64) -> i64 {
    let left = need_h.max(0).saturating_mul(60) - min.max(0);
    if left <= 0 {
        0
    } else {
        (left + 59) / 60
    }
}

fn commas(n: i64) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}")
}

fn current_streak(days: &[NaiveDate], today: NaiveDate) -> i64 {
    if days.is_empty() {
        return 0;
    }
    let last = *days.last().unwrap();
    if last != today && last != today - Duration::days(1) {
        return 0;
    }
    let mut n = 1i64;
    for w in days.windows(2).rev() {
        if w[1] - w[0] == Duration::days(1) {
            n += 1;
        } else {
            break;
        }
    }
    n
}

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

fn tier_for(category: &str, target: i64) -> &'static str {
    match category {
        "hours" if target >= 10_000 => "ruby",
        "hours" if target >= 1_000 => "platinum",
        "hours" if target >= 100 => "gold",
        "depth" if target >= 1_000 => "cobalt",
        "depth" => "gold",
        "library" if target >= 250 => "platinum",
        "library" => "orange",
        "streaks" if target >= 100 => "ruby",
        "streaks" => "gold",
        "pace" if target >= 12 => "ruby",
        "pace" => "orange",
        "community" if target >= 365 => "platinum",
        _ => "gold",
    }
}

struct Draft {
    key: String,
    category: &'static str,
    title: String,
    line: String,
    detail: String,
    current: i64,
    target: i64,
    progress: i64,
    at: Option<DateTime<Utc>>,
    unit: &'static str,
}

impl Draft {
    fn earned(&self) -> bool {
        self.current >= self.target
    }
    fn pct(&self) -> i64 {
        self.progress.clamp(0, 100)
    }
    fn json(&self, closest: bool) -> Value {
        json!({
            "key": self.key,
            "category": self.category,
            "title": self.title,
            "line": self.line,
            "detail": self.detail,
            "tier": tier_for(self.category, self.target),
            "earned": self.earned(),
            "current": self.current,
            "target": self.target,
            "progress": self.pct(),
            "unit": self.unit,
            "at": self.at,
            "closest": closest && !self.earned(),
            "game_id": Value::Null,
            "game_name": Value::Null,
        })
    }
}

fn showcase_rank(item: &Draft) -> i64 {
    match item.category {
        "hours" | "depth" => item.target,
        "library" => item.target.saturating_mul(4),
        "streaks" => item.target.saturating_mul(8),
        "pace" => item.target.saturating_mul(20),
        "community" => item.target.saturating_mul(2),
        _ => item.target,
    }
}

/// Profile card: highest earned milestone in each category, with Beta Pioneer for community.
fn featured_showcase(items: &[Draft]) -> Vec<&Draft> {
    let mut picked: Vec<&Draft> = Vec::new();
    for cat in ["hours", "depth", "library", "streaks", "pace"] {
        if let Some(best) = items
            .iter()
            .filter(|i| i.earned() && i.category == cat)
            .max_by_key(|i| (i.target, i.current))
        {
            picked.push(best);
        }
    }
    if let Some(beta) = items.iter().find(|i| i.earned() && i.key == "joined") {
        picked.push(beta);
    } else if let Some(best) = items
        .iter()
        .filter(|i| i.earned() && i.category == "community")
        .max_by_key(|i| (i.target, i.current))
    {
        picked.push(best);
    }
    if picked.len() < 6 {
        let mut rest: Vec<&Draft> = items
            .iter()
            .filter(|i| i.earned() && !picked.iter().any(|p| p.key == i.key))
            .collect();
        rest.sort_by_key(|i| std::cmp::Reverse((showcase_rank(i), i.current)));
        for item in rest {
            if picked.len() >= 6 {
                break;
            }
            picked.push(item);
        }
    }
    picked.truncate(6);
    picked
}

#[allow(clippy::too_many_arguments)]
fn push_tier(
    out: &mut Vec<Draft>,
    category: &'static str,
    prefix: &str,
    title: impl Fn(i64) -> String,
    current: i64,
    target: i64,
    unit: &'static str,
    at: Option<DateTime<Utc>>,
) {
    let earned = current >= target;
    out.push(Draft {
        key: format!("{prefix}_{target}"),
        category,
        title: title(target),
        line: if earned {
            format!("{} {unit}", commas(current))
        } else {
            format!("{} / {} {unit}", commas(current), commas(target))
        },
        detail: if earned {
            at.map(|t| format!("Earned {}", t.format("%-d %b %Y")))
                .unwrap_or_default()
        } else {
            format!("{} to go", commas((target - current).max(0)))
        },
        current,
        target,
        progress: if target <= 0 {
            0
        } else {
            ((current.min(target) * 100) / target).clamp(0, 100)
        },
        at: if earned { at } else { None },
        unit,
    });
}

#[allow(clippy::too_many_arguments)]
fn push_hours(
    out: &mut Vec<Draft>,
    category: &'static str,
    prefix: &str,
    title: impl Fn(i64) -> String,
    current_min: i64,
    target_h: i64,
    at: Option<DateTime<Utc>>,
) {
    let earned = hour_earned(current_min, target_h);
    let shown = shown_hours(current_min, target_h, earned);
    out.push(Draft {
        key: format!("{prefix}_{target_h}"),
        category,
        title: title(target_h),
        line: if earned {
            format!("{} hours", commas(shown))
        } else {
            format!("{} / {} hours", commas(shown), commas(target_h))
        },
        detail: if earned {
            at.map(|t| format!("Earned {}", t.format("%-d %b %Y")))
                .unwrap_or_default()
        } else {
            format!("{} to go", commas(hours_to_go(current_min, target_h)))
        },
        current: hours_of(current_min),
        target: target_h,
        progress: hour_progress(current_min, target_h),
        at: if earned { at } else { None },
        unit: "hours",
    });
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
    let top_min = games.first().map(|g| g.1).unwrap_or(0);
    let games_100 = games.iter().filter(|g| hour_earned(g.1, 100)).count() as i64;
    let games_1000 = games.iter().filter(|g| hour_earned(g.1, 1_000)).count() as i64;

    let sessions: Vec<(DateTime<Utc>, DateTime<Utc>, i64, String)> = sqlx::query_as(
        "SELECT started_at, ended_at, duration_s::bigint, game_id FROM sessions
         WHERE user_id = $1 AND NOT (game_id = ANY($2))
         ORDER BY ended_at, started_at",
    )
    .bind(user)
    .bind(hidden)
    .fetch_all(&st.db)
    .await?;
    let session_pairs: Vec<(DateTime<Utc>, i64)> =
        sessions.iter().map(|(_, at, s, _)| (*at, *s)).collect();
    let longest_session_h = sessions.iter().map(|s| s.2).max().unwrap_or(0) / 3600;
    let longest_session_at = sessions.iter().max_by_key(|s| s.2).map(|s| s.1);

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
    let streak = current.max(longest);

    let mut week_secs: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    let mut month_secs: BTreeMap<(i32, u32), i64> = BTreeMap::new();
    for (start, _, secs, _) in &sessions {
        let d = start
            .with_timezone(&crate::week::parse_tz(&tz))
            .date_naive();
        let week = d - Duration::days(d.weekday().num_days_from_monday() as i64);
        *week_secs.entry(week).or_default() += *secs;
        *month_secs.entry((d.year(), d.month())).or_default() += *secs;
    }
    let best_week_h = week_secs.values().copied().max().unwrap_or(0) / 3600;
    let best_month_h = month_secs.values().copied().max().unwrap_or(0) / 3600;

    let friends: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM friendships WHERE status = 'accepted' AND (user_a = $1 OR user_b = $1)",
    )
    .bind(user)
    .fetch_one(&st.db)
    .await?;
    let age_days = (Utc::now() - created).num_days();

    let mut items = Vec::with_capacity(TOTAL);

    for need in [
        10, 50, 100, 250, 500, 1_000, 2_500, 5_000, 10_000, 20_000, 25_000,
    ] {
        push_hours(
            &mut items,
            "hours",
            "hours",
            |n| format!("{n}h"),
            total_min,
            need,
            crossed_at(&session_pairs, need).map(|t| t.max(created)),
        );
    }

    for need in [25, 100, 500, 1_000, 5_000, 10_000] {
        push_hours(
            &mut items,
            "depth",
            "depth",
            |n| format!("{n}h in any game"),
            top_min,
            need,
            None,
        );
    }
    push_tier(
        &mut items,
        "depth",
        "depth_g100_5",
        |_| "100h+ in 5 games".into(),
        games_100,
        5,
        "games",
        None,
    );
    push_tier(
        &mut items,
        "depth",
        "depth_g100_10",
        |_| "100h+ in 10 games".into(),
        games_100,
        10,
        "games",
        None,
    );
    push_tier(
        &mut items,
        "depth",
        "depth_g1000_2",
        |_| "1,000h+ in 2 games".into(),
        games_1000,
        2,
        "games",
        None,
    );

    for need in [10, 25, 50, 100, 250, 500, 1_000] {
        push_tier(
            &mut items,
            "library",
            "library",
            |n| format!("{n} games tracked"),
            games_n,
            need,
            "games",
            None,
        );
    }

    for need in [3, 7, 14, 30, 100, 365] {
        push_tier(
            &mut items,
            "streaks",
            "streak",
            |n| format!("{n}-day streak"),
            streak,
            need,
            "days",
            None,
        );
    }

    for (need, title) in [
        (2, "2h session"),
        (4, "4h session"),
        (6, "Marathon session"),
        (12, "Ironman session"),
    ] {
        push_tier(
            &mut items,
            "pace",
            "session",
            |_| title.into(),
            longest_session_h,
            need,
            "hours",
            longest_session_at,
        );
    }
    for need in [20, 50] {
        push_tier(
            &mut items,
            "pace",
            "week",
            |n| format!("{n}h in a week"),
            best_week_h,
            need,
            "hours",
            None,
        );
    }
    push_tier(
        &mut items,
        "pace",
        "month",
        |_| "100h in a month".into(),
        best_month_h,
        100,
        "hours",
        None,
    );

    items.push(Draft {
        key: "joined".into(),
        category: "community",
        title: "Beta Pioneer".into(),
        line: format!("Member since {}", created.format("%-d %b %Y")),
        detail: "Joined Fraglink in the open beta".into(),
        current: 1,
        target: 1,
        progress: 100,
        at: Some(created),
        unit: "",
    });
    push_tier(
        &mut items,
        "community",
        "friends",
        |_| "First Friend".into(),
        friends,
        1,
        "friends",
        None,
    );
    push_tier(
        &mut items,
        "community",
        "friends",
        |_| "Squad of 10".into(),
        friends,
        10,
        "friends",
        None,
    );
    push_tier(
        &mut items,
        "community",
        "friends",
        |_| "Guild of 25".into(),
        friends,
        25,
        "friends",
        None,
    );
    push_tier(
        &mut items,
        "community",
        "tenure",
        |_| "1-Year Member".into(),
        age_days,
        365,
        "days",
        Some(created + Duration::days(365)),
    );
    push_tier(
        &mut items,
        "community",
        "tenure",
        |_| "5-Year Member".into(),
        age_days,
        365 * 5,
        "days",
        Some(created + Duration::days(365 * 5)),
    );

    debug_assert_eq!(items.len(), TOTAL);

    let closest_key = items
        .iter()
        .filter(|i| !i.earned())
        .max_by_key(|i| (i.pct(), i.current))
        .map(|i| i.key.clone());
    let earned_n = items.iter().filter(|i| i.earned()).count();
    let featured: Vec<Value> = featured_showcase(&items)
        .into_iter()
        .map(|i| i.json(false))
        .collect();
    let catalog: Vec<Value> = items
        .iter()
        .map(|i| i.json(closest_key.as_deref() == Some(i.key.as_str())))
        .collect();

    Ok(json!({
        "earned": earned_n,
        "total": TOTAL,
        "locked": TOTAL - earned_n,
        "closest": closest_key,
        "items": featured,
        "catalog": catalog,
        "counts": {
            "hours": 11,
            "depth": 9,
            "library": 7,
            "streaks": 6,
            "pace": 7,
            "community": 6,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_forty_six_general_milestones() {
        // The live builder is async; this locks the published category sizes.
        assert_eq!(11 + 9 + 7 + 6 + 7 + 6, TOTAL);
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert_eq!(
            current_streak(
                &[d("2026-12-19"), d("2026-12-20"), d("2026-12-21")],
                d("2026-12-21")
            ),
            3
        );
        assert_eq!(current_streak(&[d("2026-12-10")], d("2026-12-21")), 0);
        assert!(
            !hour_earned(9 * 60 + 30, 10),
            "9.5 h must not earn the 10 h milestone"
        );
        assert!(hour_earned(10 * 60, 10), "10.0 h earns the 10 h milestone");
        assert_eq!(hour_progress(9 * 60 + 30, 10), 95);
        assert!(!hour_earned(99 * 60 + 30, 100));
        assert!(hour_earned(100 * 60, 100));
        assert_eq!(shown_hours(9 * 60 + 30, 10, false), 9);
        assert_eq!(display_hours(9 * 60 + 30), 10);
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
