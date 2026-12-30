//! History behind the HQ charts: players online, service health, host load and app
//! version counts. Aggregates only, never anything about a person.
//!
//! A sampler ([`run`]) wakes once a minute:
//! - health and host load every minute, kept [`HEALTH_KEEP_DAYS`] days;
//! - players online / playing every 5 minutes, kept [`ACTIVITY_KEEP_DAYS`] days;
//! - app version counts every 5 minutes (only the latest set is kept).
//!
//! Expected size at those rates: about 26,000 activity rows (~3 MB), 46,000 health
//! rows (~6 MB) and 12,000 host rows (~1 MB). If the server was down, buckets are
//! simply missing; readers treat that as a gap, never as zero.
//!
//! What each health check means (none signs anyone in, counts a failed attempt,
//! sends email or leaves this machine):
//! - `api`: `GET /api/v1/health` over loopback to our own listener.
//! - `web`: the built website's `index.html` is there and complete, and a website
//!   route this server answers for the website (`/sitemaps/pages.xml`) responds over loopback. Caddy, which
//!   serves the static pages, is checked from outside by the office stats job.
//! - `auth`: the tables a sign-in reads can be read, and Argon2 verifies a known
//!   password. No account is looked up by name and no session is created.
//! - `database`: `SELECT 1`.
//!
//! Read endpoints (owner and admin, like `GET /api/v1/admin/health`):
//! - `GET /api/v1/admin/history/activity?range=24h|today|7d|30d`
//! - `GET /api/v1/admin/history/health?range=1h|24h|7d`
//! - `GET /api/v1/admin/history/adoption`

use crate::admin::{bad, Role, Staff};
use crate::error::ApiResult;
use crate::{auth, AppState};
use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Duration, TimeZone, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::PgPool;
use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::Instant;

pub const ACTIVITY_STEP_S: i64 = 300;
pub const HEALTH_STEP_S: i64 = 60;
pub const ACTIVITY_KEEP_DAYS: i64 = 90;
pub const HEALTH_KEEP_DAYS: i64 = 8;
/// Presence is cleared when the server starts; wait for the apps to reconnect
/// before counting them, or every deploy would draw a dip.
const WARMUP: std::time::Duration = std::time::Duration::from_secs(180);
const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// Most rows removed from one table in one prune.
pub const PRUNE_BATCH: i64 = 10_000;
/// Failed checks kept in memory while the database can't be written (about 2 h).
const PENDING_MAX: usize = 500;
/// A device counts as active if it was used this recently.
const ACTIVE_DEVICE_DAYS: i32 = 30;
/// Held around the counts (activity, adoption).
const LOCK_SQL: &str = "SELECT pg_try_advisory_xact_lock(hashtext('fraglink.hq_history'))";
/// Held while the health checks run, which can take [`CHECK_TIMEOUT`]. Separate, so
/// a slow check never makes another instance skip a count.
const HEALTH_LOCK_SQL: &str = "SELECT pg_try_advisory_xact_lock(hashtext('fraglink.hq_health'))";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/history/activity", get(activity))
        .route("/api/v1/admin/history/health", get(health))
        .route("/api/v1/admin/history/adoption", get(adoption))
}

/// The start of the bucket holding `at`.
pub fn bucket(at: DateTime<Utc>, step_s: i64) -> DateTime<Utc> {
    let t = at.timestamp();
    Utc.timestamp_opt(t - t.rem_euclid(step_s), 0)
        .single()
        .unwrap_or(at)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub bucket: DateTime<Utc>,
    pub service: &'static str,
    pub ok: bool,
    pub ms: Option<i32>,
}

/// State the sampler carries between ticks.
pub struct Sampler {
    started: Instant,
    http: reqwest::Client,
    /// `http://host:port` of our own listener, if it has a fixed port.
    local: Option<String>,
    cpu: Option<(u64, u64)>,
    pending: VecDeque<Check>,
    pruned: Option<Instant>,
}

/// How to reach our own listener from this machine. Never a public address when
/// the server listens on every interface.
pub fn local_base(bind: &str) -> Option<String> {
    let (host, port) = bind.rsplit_once(':')?;
    let port: u16 = port.parse().ok().filter(|p| *p != 0)?;
    let host = match host {
        "0.0.0.0" => "127.0.0.1",
        "[::]" => "[::1]",
        h => h,
    };
    Some(format!("http://{host}:{port}"))
}

impl Sampler {
    pub fn new(st: &AppState) -> Self {
        Sampler {
            started: Instant::now(),
            http: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(CHECK_TIMEOUT)
                .build()
                .unwrap_or_default(),
            local: local_base(&st.cfg.bind),
            cpu: None,
            pending: VecDeque::new(),
            pruned: None,
        }
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// One wake-up at time `now`.
    pub async fn tick(&mut self, st: &AppState, now: DateTime<Utc>) {
        let warm = self.started.elapsed() >= WARMUP;
        self.sample_health(st, now).await;
        self.sample_host(st, now).await;
        if warm {
            if let Err(e) = sample_activity(&st.db, now).await {
                tracing::warn!("HQ activity sample failed: {e}");
            }
        }
        if let Err(e) = refresh_adoption(&st.db, now).await {
            tracing::warn!("HQ adoption count failed: {e}");
        }
        if self
            .pruned
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(3600))
        {
            match prune(&st.db, now).await {
                Ok(_) => self.pruned = Some(Instant::now()),
                Err(e) => tracing::warn!("HQ history prune failed: {e}"),
            }
        }
    }

    /// Check every service and store the results. If another instance holds the
    /// lock, or this minute is already stored, nothing is checked. If the database
    /// can't be written, the results wait in memory, so an outage still shows.
    pub async fn sample_health(&mut self, st: &AppState, now: DateTime<Utc>) {
        let at = bucket(now, HEALTH_STEP_S);
        let mut tx = match st.db.begin().await {
            Ok(tx) => Some(tx),
            Err(e) => {
                tracing::warn!("HQ health sample: no database ({e})");
                None
            }
        };
        if let Some(t) = tx.as_mut() {
            let free: Result<bool, _> = sqlx::query_scalar(HEALTH_LOCK_SQL)
                .fetch_one(&mut **t)
                .await;
            match free {
                Ok(false) => return,
                Ok(true) => {
                    let done: Result<bool, _> = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM hq_health_samples WHERE bucket = $1)",
                    )
                    .bind(at)
                    .fetch_one(&mut **t)
                    .await;
                    if matches!(done, Ok(true)) {
                        return;
                    }
                }
                Err(e) => {
                    tracing::warn!("HQ health sample: lock failed ({e})");
                    tx = None;
                }
            }
        }
        let checks = self.run_checks(st, at).await;
        self.pending.extend(checks);
        while self.pending.len() > PENDING_MAX {
            self.pending.pop_front();
        }
        let Some(mut tx) = tx else { return };
        let written = async {
            for c in &self.pending {
                sqlx::query(
                    "INSERT INTO hq_health_samples(bucket, service, ok, ms) VALUES($1, $2, $3, $4)
                     ON CONFLICT (bucket, service) DO NOTHING",
                )
                .bind(c.bucket)
                .bind(c.service)
                .bind(c.ok)
                .bind(c.ms)
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await
        }
        .await;
        match written {
            Ok(()) => self.pending.clear(),
            Err(e) => tracing::warn!("HQ health sample not stored: {e}"),
        }
    }

    async fn run_checks(&self, st: &AppState, at: DateTime<Utc>) -> Vec<Check> {
        // In maintenance the site and API refuse on purpose: leave a gap.
        let open = !crate::features::on(st, "maintenance").await;
        let (database, authn, api, web) = tokio::join!(
            timed(check_database(&st.db)),
            timed(check_auth(&st.db)),
            async {
                match self.local.as_deref() {
                    Some(base) if open => Some(timed(check_api(&self.http, base)).await),
                    _ => None,
                }
            },
            async {
                match self.local.as_deref() {
                    Some(base) if open => Some(timed(check_web(st, &self.http, base)).await),
                    _ => None,
                }
            },
        );
        [
            ("database", Some(database)),
            ("auth", Some(authn)),
            ("api", api),
            ("web", web),
        ]
        .into_iter()
        .filter_map(|(service, r)| {
            r.map(|(ok, ms)| {
                if !ok {
                    tracing::warn!(service, "HQ health check failed");
                }
                Check {
                    bucket: at,
                    service,
                    ok,
                    ms: Some(ms),
                }
            })
        })
        .collect()
    }

    /// CPU since the last tick and memory in use, from `/proc` (Linux only).
    pub async fn sample_host(&mut self, st: &AppState, now: DateTime<Utc>) {
        let stat = std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| cpu_times(&s));
        let cpu = match (self.cpu, stat) {
            (Some((idle0, all0)), Some((idle, all))) if all > all0 => {
                let busy = 1.0 - idle.saturating_sub(idle0) as f64 / (all - all0) as f64;
                Some((busy.clamp(0.0, 1.0) * 100.0) as f32)
            }
            _ => None,
        };
        self.cpu = stat;
        let mem = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| mem_used_pct(&s));
        if cpu.is_none() && mem.is_none() {
            return;
        }
        if let Err(e) = sqlx::query(
            "INSERT INTO hq_host_samples(bucket, cpu_pct, mem_pct) VALUES($1, $2, $3)
             ON CONFLICT (bucket) DO NOTHING",
        )
        .bind(bucket(now, HEALTH_STEP_S))
        .bind(cpu)
        .bind(mem)
        .execute(&st.db)
        .await
        {
            tracing::warn!("HQ host sample not stored: {e}");
        }
    }
}

/// (idle + iowait, total) jiffies from the first line of `/proc/stat`.
fn cpu_times(stat: &str) -> Option<(u64, u64)> {
    let v: Vec<u64> = stat
        .lines()
        .next()?
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8)
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    (v.len() >= 5).then(|| (v[3] + v[4], v.iter().sum()))
}

fn mem_used_pct(info: &str) -> Option<f32> {
    let get = |k: &str| {
        info.lines()
            .find_map(|l| l.strip_prefix(k))?
            .split_whitespace()
            .next()?
            .parse::<f64>()
            .ok()
    };
    let (total, free) = (get("MemTotal:")?, get("MemAvailable:")?);
    (total > 0.0).then(|| ((1.0 - free / total).clamp(0.0, 1.0) * 100.0) as f32)
}

/// Run one check with a time limit: (passed, milliseconds).
async fn timed(f: impl std::future::Future<Output = bool>) -> (bool, i32) {
    let t = Instant::now();
    let ok = tokio::time::timeout(CHECK_TIMEOUT, f)
        .await
        .unwrap_or(false);
    (ok, t.elapsed().as_millis().min(i32::MAX as u128) as i32)
}

async fn check_database(db: &PgPool) -> bool {
    sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(db)
        .await
        .is_ok()
}

async fn check_auth(db: &PgPool) -> bool {
    static KNOWN: OnceLock<Option<String>> = OnceLock::new();
    const PROBE: &str = "fraglink-health-probe";
    // LIMIT 0: the tables and columns are there and readable; no row is fetched.
    let readable = sqlx::query(
        "SELECT u.password_hash, t.token_hash FROM users u JOIN auth_tokens t ON t.user_id = u.id LIMIT 0",
    )
    .execute(db)
    .await
    .is_ok();
    let hasher = tokio::task::spawn_blocking(|| {
        KNOWN
            .get_or_init(|| auth::hash_password(PROBE).ok())
            .as_deref()
            .is_some_and(|h| auth::verify_password(PROBE, h))
    })
    .await
    .unwrap_or(false);
    readable && hasher
}

async fn check_api(http: &reqwest::Client, base: &str) -> bool {
    let Ok(r) = http.get(format!("{base}/api/v1/health")).send().await else {
        return false;
    };
    r.status().is_success() && r.json::<Value>().await.is_ok_and(|v| v["ok"] == true)
}

async fn check_web(st: &AppState, http: &reqwest::Client, base: &str) -> bool {
    let index = st.cfg.site_dir.join("index.html");
    let built = tokio::task::spawn_blocking(move || {
        std::fs::read_to_string(index).is_ok_and(|s| s.contains("</html>"))
    })
    .await
    .unwrap_or(false);
    built
        && http
            .get(format!("{base}/sitemaps/pages.xml"))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
}

/// Count who is online for the bucket holding `now`. Returns false if that bucket
/// was already stored or another instance is writing it. The definition matches
/// the office stats job.
pub async fn sample_activity(db: &PgPool, now: DateTime<Utc>) -> Result<bool, sqlx::Error> {
    let mut tx = db.begin().await?;
    let free: bool = sqlx::query_scalar(LOCK_SQL).fetch_one(&mut *tx).await?;
    if !free {
        return Ok(false);
    }
    sqlx::query("SET LOCAL statement_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    let n = sqlx::query(
        "INSERT INTO hq_activity_samples(bucket, online, playing)
         SELECT $1, count(*), count(*) FILTER (WHERE p.game_id IS NOT NULL)
         FROM presence p JOIN users u ON u.id = p.user_id
         WHERE u.deleted_at IS NULL AND u.banned_at IS NULL AND u.delete_after IS NULL
           AND NOT u.is_test AND p.status IN ('online','away')
         ON CONFLICT (bucket) DO NOTHING",
    )
    .bind(bucket(now, ACTIVITY_STEP_S))
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(n == 1)
}

/// Active desktop devices per app version: one per (person, device name), used in
/// the last 30 days. The version string comes from the client, so only the shape of a
/// real release (`1.2.3`, `0.3.0-beta.11.4`) is passed on: anything else counts as ''.
/// Free text must never reach the wall.
const ADOPTION_SQL: &str = r"SELECT CASE WHEN v ~ '^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}(-(alpha|beta|rc|dev)(\.[0-9]{1,4}){0,3})?$'
                 THEN v ELSE '' END AS version,
            count(*)::int AS devices
     FROM (
       SELECT DISTINCT ON (t.user_id, coalesce(t.device_name, ''))
              coalesce(t.app_version, substring(t.user_agent from '^fraglink-desktop/([^ ]+)')) AS v
       FROM auth_tokens t JOIN users u ON u.id = t.user_id
       WHERE t.kind = 'device' AND t.revoked_at IS NULL
         AND (t.expires_at IS NULL OR t.expires_at > now())
         AND t.last_used_at > now() - make_interval(days => $1)
         AND u.deleted_at IS NULL AND u.banned_at IS NULL AND u.delete_after IS NULL
         AND NOT u.is_test
       ORDER BY t.user_id, coalesce(t.device_name, ''), t.last_used_at DESC
     ) d
     GROUP BY 1 ORDER BY 2 DESC, 1 DESC";

/// Replace the stored version counts, at most once per 5-minute bucket.
pub async fn refresh_adoption(db: &PgPool, now: DateTime<Utc>) -> Result<bool, sqlx::Error> {
    let at = bucket(now, ACTIVITY_STEP_S);
    let mut tx = db.begin().await?;
    let free: bool = sqlx::query_scalar(LOCK_SQL).fetch_one(&mut *tx).await?;
    if !free {
        return Ok(false);
    }
    sqlx::query("SET LOCAL statement_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    let done: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM hq_adoption WHERE sampled_at = $1)")
            .bind(at)
            .fetch_one(&mut *tx)
            .await?;
    if done {
        return Ok(false);
    }
    sqlx::query("DELETE FROM hq_adoption")
        .execute(&mut *tx)
        .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "WITH a AS ({ADOPTION_SQL})
         INSERT INTO hq_adoption(version, devices, sampled_at)
         SELECT version, devices, $2 FROM a
         UNION ALL SELECT '', 0, $2 WHERE NOT EXISTS (SELECT 1 FROM a)"
    )))
    .bind(ACTIVE_DEVICE_DAYS)
    .bind(at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// Delete samples past their keep time, at most [`PRUNE_BATCH`] rows per table.
pub async fn prune(db: &PgPool, now: DateTime<Utc>) -> Result<u64, sqlx::Error> {
    let mut removed = 0;
    for (table, days) in [
        ("hq_activity_samples", ACTIVITY_KEEP_DAYS),
        ("hq_health_samples", HEALTH_KEEP_DAYS),
        ("hq_host_samples", HEALTH_KEEP_DAYS),
    ] {
        removed += sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE ctid IN
               (SELECT ctid FROM {table} WHERE bucket < $1 ORDER BY bucket LIMIT $2)"
        )))
        .bind(now - Duration::days(days))
        .bind(PRUNE_BATCH)
        .execute(db)
        .await?
        .rows_affected();
    }
    Ok(removed)
}

/// Sample once a minute, just after the minute turns.
pub async fn run(st: AppState) {
    let mut s = Sampler::new(&st);
    loop {
        let into = Utc::now().timestamp_millis().rem_euclid(60_000);
        tokio::time::sleep(std::time::Duration::from_millis((61_000 - into) as u64)).await;
        s.tick(&st, Utc::now()).await;
    }
}

// ---------------------------------------------------------------------------
// Reading

#[derive(Deserialize)]
struct RangeQ {
    #[serde(default)]
    range: Option<String>,
}

fn bad_range(allowed: &str) -> crate::error::AppError {
    bad("bad_range", &format!("Range is {allowed}."))
}

async fn activity(
    State(st): State<AppState>,
    s: Staff,
    Query(q): Query<RangeQ>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let range = q.range.as_deref().unwrap_or("24h");
    let now = Utc::now();
    let (from, step) = match range {
        "24h" => (now - Duration::hours(24), ACTIVITY_STEP_S),
        "today" => (midnight(&st.db, now).await?, ACTIVITY_STEP_S),
        "7d" => (now - Duration::days(7), 3600),
        "30d" => (now - Duration::days(30), 4 * 3600),
        _ => return Err(bad_range("24h, today, 7d or 30d")),
    };
    let points: Vec<(i64, i32, i32)> = sqlx::query_as(
        "SELECT (floor(extract(epoch FROM bucket) / $3::float8) * $3::float8)::bigint AS t,
                round(avg(online))::int, round(avg(playing))::int
         FROM hq_activity_samples WHERE bucket >= $1 AND bucket <= $2
         GROUP BY 1 ORDER BY 1",
    )
    .bind(from)
    .bind(now)
    .bind(step)
    .fetch_all(&st.db)
    .await?;
    let peak: Option<(DateTime<Utc>, i32, i32)> = sqlx::query_as(
        "SELECT bucket, online, playing FROM hq_activity_samples
         WHERE bucket >= $1 AND bucket <= $2 ORDER BY online DESC, bucket DESC LIMIT 1",
    )
    .bind(from)
    .bind(now)
    .fetch_optional(&st.db)
    .await?;
    // The sample nearest to this time yesterday, if there is one within 10 minutes.
    let then = now - Duration::days(1);
    let yesterday: Option<(i32, i32)> = sqlx::query_as(
        "SELECT online, playing FROM hq_activity_samples
         WHERE bucket BETWEEN $1 - interval '10 minutes' AND $1 + interval '10 minutes'
         ORDER BY abs(extract(epoch FROM bucket - $1)) LIMIT 1",
    )
    .bind(then)
    .fetch_optional(&st.db)
    .await?;
    let since: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT min(bucket) FROM hq_activity_samples")
            .fetch_one(&st.db)
            .await?;
    Ok(Json(json!({
        "range": range,
        "from": from.timestamp(),
        "now": now.timestamp(),
        "step_s": step,
        "points": points.iter().map(|p| json!({ "t": p.0, "online": p.1, "playing": p.2 })).collect::<Vec<_>>(),
        "yesterday_same_time": yesterday.map(|y| json!({ "online": y.0, "playing": y.1 })),
        "peak": peak.map(|p| json!({ "t": p.0.timestamp(), "online": p.1, "playing": p.2 })),
        "since": since.map(|t| t.timestamp()),
    })))
}

/// Today's midnight in the site's home zone.
async fn midnight(db: &PgPool, now: DateTime<Utc>) -> Result<DateTime<Utc>, sqlx::Error> {
    sqlx::query_scalar("SELECT date_trunc('day', $1 AT TIME ZONE $2) AT TIME ZONE $2")
        .bind(now)
        .bind(crate::activity::DEFAULT_TZ)
        .fetch_one(db)
        .await
}

async fn health(
    State(st): State<AppState>,
    s: Staff,
    Query(q): Query<RangeQ>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let range = q.range.as_deref().unwrap_or("24h");
    let now = Utc::now();
    let (from, step) = match range {
        "1h" => (now - Duration::hours(1), HEALTH_STEP_S),
        "24h" => (now - Duration::hours(24), 600),
        "7d" => (now - Duration::days(7), 3600),
        _ => return Err(bad_range("1h, 24h or 7d")),
    };
    let rows: Vec<(String, i64, Option<f64>, Option<f64>, i64, i64)> = sqlx::query_as(
        "SELECT service, (floor(extract(epoch FROM bucket) / $3::float8) * $3::float8)::bigint AS t,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY ms) FILTER (WHERE ok),
                percentile_cont(0.95) WITHIN GROUP (ORDER BY ms) FILTER (WHERE ok),
                count(*) FILTER (WHERE ok), count(*)
         FROM hq_health_samples WHERE bucket >= $1 AND bucket <= $2
         GROUP BY 1, 2 ORDER BY 1, 2",
    )
    .bind(from)
    .bind(now)
    .bind(step)
    .fetch_all(&st.db)
    .await?;
    let totals: Vec<(String, i64, i64, Option<f64>, Option<f64>)> = sqlx::query_as(
        "SELECT service, count(*) FILTER (WHERE ok), count(*),
                percentile_cont(0.5) WITHIN GROUP (ORDER BY ms) FILTER (WHERE ok),
                percentile_cont(0.95) WITHIN GROUP (ORDER BY ms) FILTER (WHERE ok)
         FROM hq_health_samples WHERE bucket >= $1 AND bucket <= $2 GROUP BY 1 ORDER BY 1",
    )
    .bind(from)
    .bind(now)
    .fetch_all(&st.db)
    .await?;
    let last: Vec<(String, DateTime<Utc>, bool, Option<i32>)> = sqlx::query_as(
        "SELECT DISTINCT ON (service) service, bucket, ok, ms FROM hq_health_samples
         WHERE bucket >= $1 AND bucket <= $2 ORDER BY service, bucket DESC",
    )
    .bind(from)
    .bind(now)
    .fetch_all(&st.db)
    .await?;
    let whole = |v: Option<f64>| v.map(|v| v.round() as i64);
    let mut services = Map::new();
    for (name, ok, n, p50, p95) in totals {
        let points: Vec<Value> = rows
            .iter()
            .filter(|r| r.0 == name)
            .map(|r| json!({ "t": r.1, "median_ms": whole(r.2), "p95_ms": whole(r.3), "ok": r.4, "n": r.5 }))
            .collect();
        let last = last.iter().find(|l| l.0 == name);
        services.insert(
            name,
            json!({
                "points": points,
                "uptime_pct": (n > 0).then(|| (ok as f64 * 10_000.0 / n as f64).floor() / 100.0),
                "median_ms": whole(p50),
                "p95_ms": whole(p95),
                "samples": n,
                "last": last.map(|l| json!({ "t": l.1.timestamp(), "ok": l.2, "ms": l.3 })),
            }),
        );
    }
    let host: Vec<(i64, Option<f64>, Option<f64>)> = sqlx::query_as(
        "SELECT (floor(extract(epoch FROM bucket) / $3::float8) * $3::float8)::bigint AS t,
                avg(cpu_pct)::float8, avg(mem_pct)::float8
         FROM hq_host_samples WHERE bucket >= $1 AND bucket <= $2 GROUP BY 1 ORDER BY 1",
    )
    .bind(from)
    .bind(now)
    .bind(step)
    .fetch_all(&st.db)
    .await?;
    let tenth = |v: Option<f64>| v.map(|v| (v * 10.0).round() / 10.0);
    Ok(Json(json!({
        "range": range,
        "from": from.timestamp(),
        "now": now.timestamp(),
        "step_s": step,
        "services": services,
        "host": host.iter().map(|h| json!({ "t": h.0, "cpu_pct": tenth(h.1), "mem_pct": tenth(h.2) })).collect::<Vec<_>>(),
    })))
}

/// The stored counts, the same ones the wall shows. Counts older than an hour are
/// left out, as on the wall. Sign-ins are only read directly before the first sample.
async fn adoption(State(st): State<AppState>, s: Staff) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let mut tx = st.db.begin().await?;
    sqlx::query("SET LOCAL statement_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    let sampled: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT max(sampled_at) FROM hq_adoption")
            .fetch_one(&mut *tx)
            .await?;
    let rows: Vec<(String, i32)> = match sampled {
        Some(t) if t > Utc::now() - Duration::hours(1) => {
            sqlx::query_as(
                "SELECT version, devices FROM hq_adoption ORDER BY devices DESC, version DESC",
            )
            .fetch_all(&mut *tx)
            .await?
        }
        Some(_) => Vec::new(),
        None => {
            sqlx::query_as(ADOPTION_SQL)
                .bind(ACTIVE_DEVICE_DAYS)
                .fetch_all(&mut *tx)
                .await?
        }
    };
    tx.commit().await?;
    let total: i64 = rows.iter().map(|r| i64::from(r.1)).sum();
    let known: Vec<&(String, i32)> = rows.iter().filter(|r| !r.0.is_empty()).collect();
    Ok(Json(json!({
        "active_days": ACTIVE_DEVICE_DAYS,
        "active_devices": total,
        "versioned_devices": known.iter().map(|r| i64::from(r.1)).sum::<i64>(),
        // every version, so the latest release is in the list however few run it
        "versions": known.iter().map(|r| json!({ "version": r.0, "devices": r.1 })).collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_align() {
        let t = Utc.timestamp_opt(1_000_000_199, 500).single().unwrap();
        assert_eq!(bucket(t, 300).timestamp(), 999_999_900);
        assert_eq!(bucket(t, 60).timestamp(), 1_000_000_140);
    }

    #[test]
    fn local_base_stays_on_this_machine() {
        assert_eq!(
            local_base("0.0.0.0:8787").as_deref(),
            Some("http://127.0.0.1:8787")
        );
        assert_eq!(local_base("[::]:80").as_deref(), Some("http://[::1]:80"));
        assert_eq!(local_base("127.0.0.1:0"), None);
        assert_eq!(local_base("nonsense"), None);
    }

    #[test]
    fn proc_files_parse() {
        let a = cpu_times("cpu  10 0 10 70 10 0 0 0 0 0\ncpu0 1\n").unwrap();
        assert_eq!(a, (80, 100));
        let m = mem_used_pct("MemTotal: 200 kB\nMemFree: 1 kB\nMemAvailable: 50 kB\n").unwrap();
        assert_eq!(m, 75.0);
        assert_eq!(cpu_times("intr 1"), None);
    }
}
