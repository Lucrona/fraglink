//! HQ suggestions: ideas the bots post and the owner answers New / Yes / No / Later.
//!
//! Endpoints (owner and admin, through an HQ session only; a website or app token
//! gets "no such page"):
//! - `GET  /api/v1/admin/hq/suggestions?status=&area=&bot=&sort=&page=&per=`
//! - `POST /api/v1/admin/hq/suggestions` adds the owner's own idea
//! - `POST /api/v1/admin/hq/suggestions/status`
//! - `POST /api/v1/admin/hq/suggestions/reply`
//!
//! Bots have no HTTP way in: they post with `fraglink-server hq-suggest` on the
//! server itself (see `main.rs`), which calls [`add`].

use crate::admin::{bad, Role, Staff};
use crate::error::{ApiResult, AppError};
use crate::AppState;
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{AssertSqlSafe, PgPool, Postgres, QueryBuilder};

pub const BOTS: [&str; 4] = [
    "chief_of_staff",
    "cto",
    "head_of_growth",
    "executive_assistant",
];
pub const OWNER: &str = "owner";
const AREAS: [&str; 5] = ["site", "app", "growth", "ops", "general"];
const STATUSES: [&str; 4] = ["new", "yes", "no", "later"];
pub const TITLE_MAX: usize = 80;
pub const WHY_MAX: usize = 200;
pub const REPLY_MAX: usize = 300;
/// Most new suggestions one bot may add in an hour.
pub const PER_HOUR: i64 = 10;
/// A repeat of an answered title is still a duplicate for this many days.
const DUPLICATE_DAYS: i32 = 7;
const PER_MAX: i64 = 50;
const PATH: &str = "/api/v1/admin/hq/suggestions";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(PATH, get(list).post(create))
        .route("/api/v1/admin/hq/suggestions/status", post(set_status))
        .route("/api/v1/admin/hq/suggestions/reply", post(set_reply))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct New {
    #[serde(default)]
    pub bot: String,
    pub title: String,
    pub why: String,
    #[serde(default)]
    pub area: Option<String>,
    #[serde(default)]
    pub revisit_on: Option<NaiveDate>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AddError {
    Invalid(String),
    RateLimited,
    Db(String),
}

impl std::fmt::Display for AddError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AddError::Invalid(m) => f.write_str(m),
            AddError::RateLimited => {
                write!(f, "Rate limit: {PER_HOUR} suggestions per bot per hour.")
            }
            AddError::Db(m) => write!(f, "Database error: {m}"),
        }
    }
}

impl std::error::Error for AddError {}

impl From<sqlx::Error> for AddError {
    fn from(e: sqlx::Error) -> Self {
        AddError::Db(e.to_string())
    }
}

/// Trimmed text of 1..=`max` characters, without control or direction-override characters.
fn text(value: &str, max: usize, name: &str) -> Result<String, String> {
    let v = value.trim();
    if v.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
    {
        return Err(format!("{name} can't contain control characters."));
    }
    let n = v.chars().count();
    if n == 0 || n > max {
        return Err(format!("{name} must be 1 to {max} characters."));
    }
    Ok(v.to_string())
}

fn one_of(value: &str, allowed: &[&str], name: &str) -> Result<(), String> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!("{name} must be one of: {}.", allowed.join(", ")))
    }
}

/// Store a suggestion. The same title from the same bot that is still open (new or
/// later), or was posted in the last week, is not stored again: its id comes back
/// with `false`. A lock per bot makes the check and the rate limit hold when two
/// posts arrive at once, from any process.
pub async fn add(db: &PgPool, n: &New) -> Result<(i64, bool), AddError> {
    let bot = n.bot.as_str();
    if bot != OWNER {
        one_of(bot, &BOTS, "Bot").map_err(AddError::Invalid)?;
    }
    let title = text(&n.title, TITLE_MAX, "Title").map_err(AddError::Invalid)?;
    let why = text(&n.why, WHY_MAX, "Why").map_err(AddError::Invalid)?;
    if let Some(a) = n.area.as_deref() {
        one_of(a, &AREAS, "Area").map_err(AddError::Invalid)?;
    }
    if n.revisit_on
        .is_some_and(|d| !(2020..=2100).contains(&chrono::Datelike::year(&d)))
    {
        return Err(AddError::Invalid("Revisit date is out of range.".into()));
    }
    let key = title
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('fraglink.hq_suggestions:' || $1))")
        .bind(bot)
        .execute(&mut *tx)
        .await?;
    let same: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM hq_suggestions
         WHERE bot = $1 AND title_key = $2
           AND (status IN ('new', 'later') OR created_at > now() - make_interval(days => $3))
         ORDER BY id DESC LIMIT 1",
    )
    .bind(bot)
    .bind(&key)
    .bind(DUPLICATE_DAYS)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = same {
        return Ok((id, false));
    }
    if bot != OWNER {
        let recent: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM hq_suggestions
             WHERE bot = $1 AND created_at > clock_timestamp() - interval '1 hour'",
        )
        .bind(bot)
        .fetch_one(&mut *tx)
        .await?;
        if recent >= PER_HOUR {
            return Err(AddError::RateLimited);
        }
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO hq_suggestions(bot, title, title_key, why, area, revisit_on)
         VALUES($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(bot)
    .bind(&title)
    .bind(&key)
    .bind(&why)
    .bind(n.area.as_deref())
    .bind(n.revisit_on)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((id, true))
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Item {
    pub id: i64,
    pub bot: String,
    pub title: String,
    pub why: String,
    pub area: Option<String>,
    pub status: String,
    pub rev: i32,
    pub reply: Option<String>,
    pub revisit_on: Option<NaiveDate>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub status_changed_at: Option<DateTime<Utc>>,
}

const COLS: &str = "id, bot, title, why, area, status, rev, reply, revisit_on, created_at, updated_at, status_changed_at";

#[derive(Debug, Default, Deserialize)]
pub struct Filter {
    pub status: Option<String>,
    pub area: Option<String>,
    pub bot: Option<String>,
    pub sort: Option<String>,
    pub page: Option<i64>,
    pub per: Option<i64>,
}

fn narrow(q: &mut QueryBuilder<Postgres>, f: &Filter) {
    q.push(" WHERE true");
    for (column, value) in [
        (" AND status = ", &f.status),
        (" AND area = ", &f.area),
        (" AND bot = ", &f.bot),
    ] {
        if let Some(v) = value {
            q.push(column).push_bind(v.clone());
        }
    }
}

/// One page, with the number matching and the counts per status over everything.
pub async fn page(db: &PgPool, f: &Filter) -> ApiResult<Value> {
    let invalid = |m: String| bad("invalid_filter", &m);
    if let Some(v) = f.status.as_deref() {
        one_of(v, &STATUSES, "Status").map_err(invalid)?;
    }
    if let Some(v) = f.area.as_deref() {
        one_of(v, &AREAS, "Area").map_err(invalid)?;
    }
    if let Some(v) = f.bot.as_deref() {
        if v != OWNER {
            one_of(v, &BOTS, "Bot").map_err(invalid)?;
        }
    }
    let order = match f.sort.as_deref().unwrap_or("newest") {
        "newest" => " ORDER BY created_at DESC, id DESC",
        "oldest" => " ORDER BY created_at, id",
        "updated" => " ORDER BY updated_at DESC, id DESC",
        _ => return Err(invalid("Sort is newest, oldest or updated.".into())),
    };
    let per = f.per.unwrap_or(6).clamp(1, PER_MAX);

    // one snapshot, so the counts, total and rows agree
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let by_status: Vec<(String, i64)> =
        sqlx::query_as("SELECT status, count(*) FROM hq_suggestions GROUP BY status")
            .fetch_all(&mut *tx)
            .await?;
    let mut q = QueryBuilder::new("SELECT count(*) FROM hq_suggestions");
    narrow(&mut q, f);
    let total: i64 = q.build_query_scalar().fetch_one(&mut *tx).await?;
    let pages = ((total + per - 1) / per).max(1);
    // past the end (the last item on a page was just answered): show the last page
    let page = f.page.unwrap_or(1).clamp(1, pages);
    let mut q = QueryBuilder::new(format!("SELECT {COLS} FROM hq_suggestions"));
    narrow(&mut q, f);
    q.push(order)
        .push(" LIMIT ")
        .push_bind(per)
        .push(" OFFSET ")
        .push_bind((page - 1) * per);
    let items: Vec<Item> = q.build_query_as().fetch_all(&mut *tx).await?;
    tx.commit().await?;

    let count = |s: &str| by_status.iter().find(|r| r.0 == s).map_or(0, |r| r.1);
    Ok(json!({
        "items": items,
        "total": total,
        "page": page,
        "pages": pages,
        "per": per,
        "counts": {
            "all": by_status.iter().map(|r| r.1).sum::<i64>(),
            "new": count("new"),
            "yes": count("yes"),
            "no": count("no"),
            "later": count("later"),
        },
    }))
}

/// Record a staff change in the admin audit log, in the same transaction as the change.
async fn audit_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    s: &Staff,
    action: &str,
    id: i64,
    before: Value,
    after: Value,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO admin_audit(actor_id, actor_handle, action, target, before, after, ip, source, user_agent)
         VALUES($1, $2, $3, $4, $5, $6, $7, 'hq', $8)",
    )
    .bind(s.user.id)
    .bind(&s.user.handle)
    .bind(action)
    .bind(format!("hq_suggestion:{id}"))
    .bind(before)
    .bind(after)
    .bind(&s.ip)
    .bind(&s.user_agent)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Owner or admin, signed in to HQ. A locked sign-in (too many wrong passwords or
/// codes) is refused too.
fn gate(st: &AppState, s: &Staff) -> ApiResult<()> {
    if !s.via_hq {
        return Err(AppError::not_found());
    }
    s.need(Role::Admin)?;
    crate::auth::account_locked(st, s.user.id)
}

fn private(v: Value) -> impl IntoResponse {
    ([(header::CACHE_CONTROL, "no-store")], Json(v))
}

async fn list(
    State(st): State<AppState>,
    s: Staff,
    Query(f): Query<Filter>,
) -> ApiResult<impl IntoResponse> {
    gate(&st, &s)?;
    Ok(private(page(&st.db, &f).await?))
}

async fn create(
    State(st): State<AppState>,
    s: Staff,
    Json(mut n): Json<New>,
) -> ApiResult<impl IntoResponse> {
    gate(&st, &s)?;
    // the page only ever adds the owner's own ideas; it can't speak for a bot
    n.bot = OWNER.into();
    let (id, created) = add(&st.db, &n).await.map_err(|e| match e {
        AddError::Invalid(m) => bad("invalid_suggestion", &m),
        AddError::RateLimited => AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Too many suggestions for now.",
        ),
        AddError::Db(m) => {
            tracing::error!("HQ suggestion not stored: {m}");
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "Couldn't save that.",
            )
        }
    })?;
    if created {
        crate::admin::audit(
            &st,
            &s,
            "hq_suggestion_add",
            &format!("hq_suggestion:{id}"),
            Value::Null,
            json!({ "title": n.title.trim(), "area": n.area }),
        )
        .await?;
    }
    Ok(private(json!({ "id": id, "created": created })))
}

#[derive(Deserialize)]
struct StatusReq {
    id: i64,
    status: String,
    /// The `rev` the page was showing.
    rev: i32,
}

async fn set_status(
    State(st): State<AppState>,
    s: Staff,
    Json(r): Json<StatusReq>,
) -> ApiResult<impl IntoResponse> {
    gate(&st, &s)?;
    one_of(&r.status, &STATUSES, "Status").map_err(|m| bad("invalid_status", &m))?;
    let mut tx = st.db.begin().await?;
    let before: Option<String> =
        sqlx::query_scalar("SELECT status FROM hq_suggestions WHERE id = $1 FOR UPDATE")
            .bind(r.id)
            .fetch_optional(&mut *tx)
            .await?;
    let item: Option<Item> = sqlx::query_as(AssertSqlSafe(format!(
        "UPDATE hq_suggestions
         SET status = $2, rev = rev + 1, updated_at = now(), status_changed_at = now()
         WHERE id = $1 AND rev = $3 RETURNING {COLS}"
    )))
    .bind(r.id)
    .bind(&r.status)
    .bind(r.rev)
    .fetch_optional(&mut *tx)
    .await?;
    if item.is_some() {
        audit_tx(
            &mut tx,
            &s,
            "hq_suggestion_status",
            r.id,
            json!({ "status": before }),
            json!({ "status": r.status }),
        )
        .await?;
    }
    tx.commit().await?;
    match item {
        Some(item) => Ok(private(json!({ "item": item }))),
        None => Err(missing_or(&st.db, r.id).await?),
    }
}

/// Why an update matched nothing.
async fn missing_or(db: &PgPool, id: i64) -> ApiResult<AppError> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM hq_suggestions WHERE id = $1)")
            .bind(id)
            .fetch_one(db)
            .await?;
    Ok(if exists {
        AppError::new(
            StatusCode::CONFLICT,
            "changed",
            "That suggestion changed somewhere else. Showing the latest.",
        )
    } else {
        AppError::new(
            StatusCode::NOT_FOUND,
            "no_suggestion",
            "That suggestion is gone.",
        )
    })
}

#[derive(Deserialize)]
struct ReplyReq {
    id: i64,
    /// Empty removes the reply.
    reply: String,
}

async fn set_reply(
    State(st): State<AppState>,
    s: Staff,
    Json(r): Json<ReplyReq>,
) -> ApiResult<impl IntoResponse> {
    gate(&st, &s)?;
    let reply = match r.reply.trim() {
        "" => None,
        v => Some(text(v, REPLY_MAX, "Reply").map_err(|m| bad("invalid_reply", &m))?),
    };
    let mut tx = st.db.begin().await?;
    let before: Option<Option<String>> =
        sqlx::query_scalar("SELECT reply FROM hq_suggestions WHERE id = $1 FOR UPDATE")
            .bind(r.id)
            .fetch_optional(&mut *tx)
            .await?;
    let item: Option<Item> = sqlx::query_as(AssertSqlSafe(format!(
        "UPDATE hq_suggestions SET reply = $2, updated_at = now() WHERE id = $1 RETURNING {COLS}"
    )))
    .bind(r.id)
    .bind(&reply)
    .fetch_optional(&mut *tx)
    .await?;
    if item.is_some() {
        audit_tx(
            &mut tx,
            &s,
            "hq_suggestion_reply",
            r.id,
            json!({ "reply": before.flatten() }),
            json!({ "reply": reply }),
        )
        .await?;
    }
    tx.commit().await?;
    match item {
        Some(item) => Ok(private(json!({ "item": item }))),
        None => Err(missing_or(&st.db, r.id).await?),
    }
}
