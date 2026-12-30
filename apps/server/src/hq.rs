//! HQ admin sign-in: cookie sessions for owner and admin, always with two-step.
//!
//! Website staff tools keep using a bearer token (`Staff` without `X-Fraglink-HQ`).
//! HQ calls send `X-Fraglink-HQ` and the `fl_hq` cookie. Moderators stay on `/admin`.

use crate::admin::{self, Role};
use crate::auth::{self, User};
use crate::error::{ApiResult, AppError};
use crate::geo::ReqCtx;
use crate::{api, AppState};
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub const COOKIE: &str = "fl_hq";
pub const HQ_HEADER: &str = "x-fraglink-hq";
pub const CSRF_HEADER: &str = "x-csrf-token";
pub const IDLE_MINUTES: i64 = 30;
pub const ABSOLUTE_HOURS: i64 = 12;
pub const STEP_UP_MINUTES: i64 = 5;
const TICKET_MINUTES: i64 = 5;
const TICKET_ATTEMPTS: i32 = 5;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/hq/login", post(login))
        .route("/api/v1/hq/mfa", post(mfa))
        .route("/api/v1/hq/session", get(session))
        .route("/api/v1/hq/logout", post(logout))
        .route("/api/v1/hq/step-up", post(step_up))
        .route("/api/v1/hq/csrf", get(csrf))
}

/// SQL: the account is inside an active suspension window.
pub const SUSPENDED_SQL: &str =
    "(suspended_at IS NOT NULL AND (suspended_until IS NULL OR suspended_until > now()))";

pub fn hq_requested(headers: &HeaderMap) -> bool {
    headers
        .get(HQ_HEADER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.trim().is_empty())
}

pub async fn lift_expired_suspensions(st: &AppState) -> ApiResult<u64> {
    let n = sqlx::query(
        "UPDATE users SET suspended_at = NULL, suspended_until = NULL, suspend_reason = NULL
         WHERE suspended_at IS NOT NULL AND suspended_until IS NOT NULL AND suspended_until <= now()",
    )
    .execute(&st.db)
    .await?
    .rows_affected();
    if n > 0 {
        tracing::info!(accounts = n, "expired suspensions lifted");
    }
    Ok(n)
}

pub async fn lift_if_expired(st: &AppState, user: Uuid) -> ApiResult<()> {
    sqlx::query(
        "UPDATE users SET suspended_at = NULL, suspended_until = NULL, suspend_reason = NULL
         WHERE id = $1 AND suspended_at IS NOT NULL AND suspended_until IS NOT NULL
           AND suspended_until <= now()",
    )
    .bind(user)
    .execute(&st.db)
    .await?;
    Ok(())
}

pub async fn is_suspended(st: &AppState, user: Uuid) -> ApiResult<bool> {
    lift_if_expired(st, user).await?;
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT {SUSPENDED_SQL} FROM users WHERE id = $1"
    )))
    .bind(user)
    .fetch_one(&st.db)
    .await?)
}

pub async fn revoke_user(st: &AppState, user: Uuid) -> ApiResult<u64> {
    Ok(sqlx::query(
        "UPDATE hq_sessions SET revoked_at = now()
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user)
    .execute(&st.db)
    .await?
    .rows_affected())
}

/// HQ sign-in records (IP and user agent) that stopped working are kept this
/// long after they were revoked or expired, then deleted. Privacy Policy: "30 days".
pub const SESSION_KEEP_DAYS: i32 = 30;

/// Delete HQ sessions revoked or expired more than [`SESSION_KEEP_DAYS`] ago.
pub async fn purge_sessions(st: &AppState) -> ApiResult<u64> {
    let n = sqlx::query(
        "DELETE FROM hq_sessions
         WHERE revoked_at < now() - make_interval(days => $1)
            OR expires_at < now() - make_interval(days => $1)",
    )
    .bind(SESSION_KEEP_DAYS)
    .execute(&st.db)
    .await?
    .rows_affected();
    if n > 0 {
        tracing::info!(sessions = n, "old HQ sessions purged");
    }
    Ok(n)
}

pub async fn revoke_session(st: &AppState, id: Uuid) -> ApiResult<()> {
    sqlx::query("UPDATE hq_sessions SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
        .bind(id)
        .execute(&st.db)
        .await?;
    Ok(())
}

fn cookie_header(token: &str, max_age: i64) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={max_age}"
    ))
    .expect("cookie")
}

fn clear_cookie() -> HeaderValue {
    HeaderValue::from_static("fl_hq=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0")
}

fn with_cookie(mut res: Response, cookie: HeaderValue) -> Response {
    res.headers_mut().append(header::SET_COOKIE, cookie);
    res
}

/// HQ Origin: the public site, or `FRAGLINK_HQ_ORIGIN` when HQ is on another host.
pub fn check_hq_origin(headers: &HeaderMap, st: &AppState) -> ApiResult<()> {
    let public = st.cfg.public_origin();
    let hq = st.cfg.hq_origin.clone().unwrap_or_else(|| public.clone());
    let ok = |v: &str| {
        v == public
            || v == hq
            || v.starts_with(&format!("{public}/"))
            || v.starts_with(&format!("{hq}/"))
    };
    let bad = || {
        AppError::new(
            StatusCode::FORBIDDEN,
            "bad_origin",
            "Request came from another site.",
        )
    };
    if let Some(o) = headers.get("origin").and_then(|v| v.to_str().ok()) {
        return if o == public || o == hq {
            Ok(())
        } else {
            Err(bad())
        };
    }
    if let Some(r) = headers.get("referer").and_then(|v| v.to_str().ok()) {
        return if ok(r) { Ok(()) } else { Err(bad()) };
    }
    Err(bad())
}

fn csrf_from(headers: &HeaderMap) -> Option<String> {
    headers
        .get(CSRF_HEADER)
        .or_else(|| headers.get("x-fraglink-csrf"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn csrf_ok(headers: &HeaderMap, csrf_hash: &[u8]) -> bool {
    csrf_from(headers).is_some_and(|t| auth::hash_token(&t) == csrf_hash)
}

fn mutating(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// Harmless HQ writes that skip step-up. Every other mutating `/api/v1/admin/*`
/// request from an HQ session needs a fresh password + MFA (5 minutes).
///
/// Allowlist (read-only POSTs; they store nothing):
/// - `POST /api/v1/admin/markdown/preview` — renders markdown
/// - `POST /api/v1/admin/bulk/preview` — previews a bulk status change
/// - `POST /api/v1/admin/detect-test` — runs the detection tester
///
/// Notes and to-do edits are not on the server yet. Add them here if they land
/// as harmless writes. Dismissals, previews that persist, and anything that
/// changes a user, game, session or setting stay off this list.
///
/// The HQ suggestions writes are listed too: answering New / Yes / No / Later,
/// replying and adding an idea are harmless and undoable, and asking for a
/// password each time would make the panel unusable. They still need an owner or
/// admin HQ session, the CSRF token and our own Origin.
pub const STEP_UP_ALLOWLIST: &[&str] = &[
    "/api/v1/admin/markdown/preview",
    "/api/v1/admin/bulk/preview",
    "/api/v1/admin/detect-test",
    "/api/v1/admin/hq/suggestions",
    "/api/v1/admin/hq/suggestions/status",
    "/api/v1/admin/hq/suggestions/reply",
];

/// Destructive HQ actions need a fresh password + MFA (5 minutes).
/// Default: every mutating admin request, except [`STEP_UP_ALLOWLIST`].
pub fn needs_step_up(method: &Method, path: &str) -> bool {
    if !mutating(method) {
        return false;
    }
    let p = path.split('?').next().unwrap_or(path);
    if p != "/api/v1/admin" && !p.starts_with("/api/v1/admin/") {
        return false;
    }
    !STEP_UP_ALLOWLIST.contains(&p)
}

#[derive(Clone)]
pub struct HqSession {
    pub id: Uuid,
    pub user: User,
    pub role: Role,
    pub csrf_hash: Vec<u8>,
    pub step_up_until: Option<DateTime<Utc>>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

impl HqSession {
    pub fn stepped_up(&self) -> bool {
        self.step_up_until.is_some_and(|t| t > Utc::now())
    }
}

#[derive(sqlx::FromRow)]
struct HqSessionRow {
    sid: Uuid,
    uid: Uuid,
    email: String,
    handle: String,
    display_name: String,
    csrf_hash: Vec<u8>,
    last_seen_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    step_up_until: Option<DateTime<Utc>>,
    ip: Option<String>,
    user_agent: Option<String>,
    role: Option<String>,
    banned: bool,
    suspended: bool,
    paused: bool,
    mfa_on: bool,
}

pub async fn load_session(st: &AppState, token: &str) -> ApiResult<Option<HqSession>> {
    let row: Option<HqSessionRow> = sqlx::query_as(
        "SELECT s.id AS sid, u.id AS uid, u.email, u.handle, u.display_name, s.csrf_hash,
                s.last_seen_at, s.expires_at, s.step_up_until, s.ip, s.user_agent,
                u.role, u.banned_at IS NOT NULL AS banned,
                (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now())) AS suspended,
                u.age_review_at IS NOT NULL AS paused,
                EXISTS(SELECT 1 FROM user_mfa m WHERE m.user_id = u.id AND m.enabled_at IS NOT NULL) AS mfa_on
         FROM hq_sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND u.deleted_at IS NULL",
    )
    .bind(auth::hash_token(token))
    .fetch_optional(&st.db)
    .await?;
    let Some(HqSessionRow {
        sid,
        uid,
        email,
        handle,
        display_name,
        csrf_hash,
        last_seen_at: last_seen,
        expires_at: expires,
        step_up_until: step_up,
        ip,
        user_agent: ua,
        role,
        banned,
        suspended,
        paused,
        mfa_on,
    }) = row
    else {
        return Ok(None);
    };
    lift_if_expired(st, uid).await?;
    let now = Utc::now();
    let idle = last_seen + Duration::minutes(IDLE_MINUTES) < now;
    let dead = expires <= now || idle || banned || suspended || paused || !mfa_on;
    let role = role.as_deref().and_then(Role::parse);
    if dead || !matches!(role, Some(Role::Owner | Role::Admin)) {
        revoke_session(st, sid).await?;
        return Ok(None);
    }
    sqlx::query("UPDATE hq_sessions SET last_seen_at = now() WHERE id = $1")
        .bind(sid)
        .execute(&st.db)
        .await?;
    Ok(Some(HqSession {
        id: sid,
        user: User {
            id: uid,
            email,
            handle,
            display_name,
        },
        role: role.unwrap(),
        csrf_hash,
        step_up_until: step_up,
        ip,
        user_agent: ua,
    }))
}

impl FromRequestParts<AppState> for HqSession {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, AppError> {
        let token =
            auth::cookie_value(&parts.headers, COOKIE).ok_or_else(AppError::unauthorized)?;
        let sess = load_session(st, &token)
            .await?
            .ok_or_else(AppError::unauthorized)?;
        if mutating(&parts.method) {
            check_hq_origin(&parts.headers, st)?;
            if !csrf_ok(&parts.headers, &sess.csrf_hash) {
                return Err(AppError::new(
                    StatusCode::FORBIDDEN,
                    "csrf",
                    "Missing or wrong CSRF token.",
                ));
            }
        }
        Ok(sess)
    }
}

struct HqAudit<'a> {
    actor_id: Option<Uuid>,
    actor_handle: &'a str,
    action: &'a str,
    target: &'a str,
    before: Value,
    after: Value,
}

async fn audit_hq(st: &AppState, a: HqAudit<'_>, ctx: &ReqCtx) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO admin_audit(actor_id, actor_handle, action, target, before, after, ip, source, user_agent)
         VALUES($1, $2, $3, $4, $5, $6, $7, 'hq', $8)",
    )
    .bind(a.actor_id)
    .bind(a.actor_handle)
    .bind(a.action)
    .bind(a.target)
    .bind(if a.before.is_null() { None } else { Some(a.before) })
    .bind(if a.after.is_null() { None } else { Some(a.after) })
    .bind(&ctx.ip)
    .bind(&ctx.user_agent)
    .execute(&st.db)
    .await?;
    Ok(())
}

async fn refuse(
    st: &AppState,
    headers: &HeaderMap,
    user: Option<&User>,
    typed: &str,
    reason: &str,
) -> ApiResult<AppError> {
    let ctx = ReqCtx::from_headers(st, headers);
    let handle = user
        .map(|u| u.handle.as_str())
        .unwrap_or(typed)
        .chars()
        .take(80)
        .collect::<String>();
    audit_hq(
        st,
        HqAudit {
            actor_id: user.map(|u| u.id),
            actor_handle: &handle,
            action: "hq.login_refused",
            target: &format!("user:{handle}"),
            before: Value::Null,
            after: json!({ "reason": reason }),
        },
        &ctx,
    )
    .await?;
    Ok(AppError::new(
        StatusCode::FORBIDDEN,
        "hq_refused",
        "HQ sign-in is for owners and admins with two-step sign-in on.",
    ))
}

#[derive(Deserialize)]
struct LoginReq {
    #[serde(alias = "login", alias = "username", alias = "handle")]
    email: String,
    password: String,
}

async fn login(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(r): Json<LoginReq>,
) -> ApiResult<Response> {
    check_hq_origin(&headers, &st)?;
    api::login_limit(&st, &headers)?;
    let user = auth::check_login(&st, &r.email, &r.password).await?;
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM users WHERE id = $1")
        .bind(user.id)
        .fetch_one(&st.db)
        .await?;
    let role = role.as_deref().and_then(Role::parse);
    if !matches!(role, Some(Role::Owner | Role::Admin)) {
        return Err(refuse(&st, &headers, Some(&user), &r.email, "not_hq_role").await?);
    }
    if !crate::mfa::enabled(&st, user.id).await? {
        return Err(refuse(&st, &headers, Some(&user), &r.email, "mfa_off").await?);
    }
    let ctx = ReqCtx::from_headers(&st, &headers);
    let (ticket, hash) = auth::new_token();
    sqlx::query("DELETE FROM mfa_tickets WHERE expires_at < now()")
        .execute(&st.db)
        .await?;
    sqlx::query(
        "INSERT INTO mfa_tickets(ticket_hash, user_id, kind, device_name, ip, user_agent, expires_at)
         VALUES($1, $2, 'hq', NULL, $3, $4, now() + make_interval(mins => $5))",
    )
    .bind(hash)
    .bind(user.id)
    .bind(&ctx.ip)
    .bind(&ctx.user_agent)
    .bind(TICKET_MINUTES as i32)
    .execute(&st.db)
    .await?;
    // the password alone doesn't undo a deletion; the second step does
    Ok(Json(json!({
        "mfa_required": true,
        "mfa_token": ticket,
        "deletion_cancelled": false
    }))
    .into_response())
}

#[derive(Deserialize)]
struct MfaReq {
    mfa_token: String,
    code: String,
}

async fn finish_hq_session(
    st: &AppState,
    headers: &HeaderMap,
    uid: Uuid,
    ticket_ip: Option<String>,
    ticket_ua: Option<String>,
) -> ApiResult<Response> {
    let user: User = sqlx::query_as(
        "SELECT id, email, handle, display_name FROM users
         WHERE id = $1 AND deleted_at IS NULL AND banned_at IS NULL AND NOT (suspended_at IS NOT NULL AND (suspended_until IS NULL OR suspended_until > now())) AND age_review_at IS NULL",
    )
    .bind(uid)
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(AppError::unauthorized)?;
    if is_suspended(st, uid).await? {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "account_suspended",
            "This account is suspended.",
        ));
    }
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM users WHERE id = $1")
        .bind(uid)
        .fetch_one(&st.db)
        .await?;
    let role = role
        .as_deref()
        .and_then(Role::parse)
        .filter(|r| matches!(r, Role::Owner | Role::Admin))
        .ok_or_else(AppError::unauthorized)?;
    if !crate::mfa::enabled(st, uid).await? {
        return Err(AppError::unauthorized());
    }
    let mut ctx = ReqCtx::from_headers(st, headers);
    if ctx.ip.is_none() {
        ctx.ip = ticket_ip;
    }
    if ctx.user_agent.is_none() {
        ctx.user_agent = ticket_ua;
    }
    // Same as ordinary MFA sign-in: the password step does not undo a deletion.
    let cancelled = crate::mfa::cancel_deletion(st, uid).await?;
    let (token, token_hash) = auth::new_token();
    let (csrf, csrf_hash) = auth::new_token();
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO hq_sessions(id, user_id, token_hash, csrf_hash, expires_at, ip, user_agent)
         VALUES($1, $2, $3, $4, now() + make_interval(hours => $5), $6, $7)",
    )
    .bind(id)
    .bind(uid)
    .bind(token_hash)
    .bind(csrf_hash)
    .bind(ABSOLUTE_HOURS as i32)
    .bind(&ctx.ip)
    .bind(&ctx.user_agent)
    .execute(&st.db)
    .await?;
    crate::mfa::new_signin_notice(st, &user, &ctx).await;
    audit_hq(
        st,
        HqAudit {
            actor_id: Some(uid),
            actor_handle: &user.handle,
            action: "hq.login",
            target: &format!("user:{}", user.handle),
            before: Value::Null,
            after: json!({ "role": role.as_str(), "deletion_cancelled": cancelled }),
        },
        &ctx,
    )
    .await?;
    let body = Json(json!({
        "ok": true,
        "csrf": csrf,
        "handle": user.handle,
        "display_name": user.display_name,
        "role": role.as_str(),
        "step_up": false,
        "deletion_cancelled": cancelled,
    }));
    Ok(with_cookie(
        body.into_response(),
        cookie_header(&token, ABSOLUTE_HOURS * 3600),
    ))
}

async fn mfa(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(r): Json<MfaReq>,
) -> ApiResult<Response> {
    check_hq_origin(&headers, &st)?;
    api::login_limit(&st, &headers)?;
    let hash = auth::hash_token(r.mfa_token.trim());
    let row: Option<(Uuid, i32, Option<String>, Option<String>)> = sqlx::query_as(
        "UPDATE mfa_tickets SET attempts = attempts + 1
         WHERE ticket_hash = $1 AND kind = 'hq' AND expires_at > now()
         RETURNING user_id, attempts, ip, user_agent",
    )
    .bind(&hash)
    .fetch_optional(&st.db)
    .await?;
    let Some((uid, attempts, ip, ua)) = row else {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "mfa_expired",
            "That sign-in took too long. Enter your password again.",
        ));
    };
    if attempts > TICKET_ATTEMPTS {
        sqlx::query("DELETE FROM mfa_tickets WHERE ticket_hash = $1")
            .bind(&hash)
            .execute(&st.db)
            .await?;
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "mfa_expired",
            "Too many wrong codes. Enter your password again.",
        ));
    }
    auth::account_locked(&st, uid)?;
    st.rate_limit(
        format!("hq-mfa:{uid}"),
        10,
        std::time::Duration::from_secs(15 * 60),
    )?;
    if !crate::mfa::verify_code(&st, uid, &r.code).await? {
        auth::record_account_failure(&st, uid);
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "bad_code",
            "That code isn't right. Try the newest code from your authenticator app, or a backup code.",
        ));
    }
    sqlx::query("DELETE FROM mfa_tickets WHERE ticket_hash = $1")
        .bind(&hash)
        .execute(&st.db)
        .await?;
    finish_hq_session(&st, &headers, uid, ip, ua).await
}

async fn session(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = auth::cookie_value(&headers, COOKIE).ok_or_else(AppError::unauthorized)?;
    let s = load_session(&st, &token)
        .await?
        .ok_or_else(AppError::unauthorized)?;
    Ok(Json(json!({
        "handle": s.user.handle,
        "display_name": s.user.display_name,
        "role": s.role.as_str(),
        "step_up": s.stepped_up(),
        "step_up_until": s.step_up_until,
        "can": admin::permissions_for(s.role),
    })))
}

async fn csrf(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = auth::cookie_value(&headers, COOKIE).ok_or_else(AppError::unauthorized)?;
    let s = load_session(&st, &token)
        .await?
        .ok_or_else(AppError::unauthorized)?;
    let (csrf, hash) = auth::new_token();
    sqlx::query("UPDATE hq_sessions SET csrf_hash = $2 WHERE id = $1")
        .bind(s.id)
        .bind(hash)
        .execute(&st.db)
        .await?;
    Ok(Json(json!({ "csrf": csrf })))
}

async fn logout(
    State(st): State<AppState>,
    s: HqSession,
    headers: HeaderMap,
) -> ApiResult<Response> {
    revoke_session(&st, s.id).await?;
    let ctx = ReqCtx::from_headers(&st, &headers);
    audit_hq(
        &st,
        HqAudit {
            actor_id: Some(s.user.id),
            actor_handle: &s.user.handle,
            action: "hq.logout",
            target: &format!("user:{}", s.user.handle),
            before: Value::Null,
            after: json!({ "ok": true }),
        },
        &ctx,
    )
    .await?;
    Ok(with_cookie(
        Json(json!({ "ok": true })).into_response(),
        clear_cookie(),
    ))
}

#[derive(Deserialize)]
struct StepUpReq {
    password: String,
    code: String,
}

async fn step_up(
    State(st): State<AppState>,
    s: HqSession,
    headers: HeaderMap,
    Json(r): Json<StepUpReq>,
) -> ApiResult<Json<Value>> {
    api::login_limit(&st, &headers)?;
    auth::account_locked(&st, s.user.id)?;
    st.rate_limit(
        format!("hq-step-up:{}", s.user.id),
        10,
        std::time::Duration::from_secs(15 * 60),
    )?;
    if let Err(e) = api::check_current_password(&st, s.user.id, &r.password).await {
        auth::record_account_failure(&st, s.user.id);
        return Err(e);
    }
    if !crate::mfa::verify_code(&st, s.user.id, &r.code).await? {
        auth::record_account_failure(&st, s.user.id);
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "bad_code",
            "That code isn't right. Try the newest code from your authenticator app, or a backup code.",
        ));
    }
    let until = Utc::now() + Duration::minutes(STEP_UP_MINUTES);
    sqlx::query("UPDATE hq_sessions SET step_up_until = $2 WHERE id = $1")
        .bind(s.id)
        .bind(until)
        .execute(&st.db)
        .await?;
    let ctx = ReqCtx::from_headers(&st, &headers);
    audit_hq(
        &st,
        HqAudit {
            actor_id: Some(s.user.id),
            actor_handle: &s.user.handle,
            action: "hq.step_up",
            target: &format!("user:{}", s.user.handle),
            before: Value::Null,
            after: json!({ "step_up_until": until }),
        },
        &ctx,
    )
    .await?;
    Ok(Json(json!({ "ok": true, "step_up_until": until })))
}

/// Used by the HQ-aware `Staff` extractor.
pub async fn staff_from_hq(parts: &Parts, st: &AppState) -> Result<admin::Staff, AppError> {
    let token = auth::cookie_value(&parts.headers, COOKIE).ok_or_else(AppError::not_found)?;
    let sess = load_session(st, &token)
        .await
        .map_err(|_| AppError::not_found())?
        .ok_or_else(AppError::not_found)?;
    if mutating(&parts.method) {
        check_hq_origin(&parts.headers, st).map_err(|_| {
            AppError::new(
                StatusCode::FORBIDDEN,
                "bad_origin",
                "Request came from another site.",
            )
        })?;
        if !csrf_ok(&parts.headers, &sess.csrf_hash) {
            return Err(AppError::new(
                StatusCode::FORBIDDEN,
                "csrf",
                "Missing or wrong CSRF token.",
            ));
        }
        if needs_step_up(&parts.method, parts.uri.path()) && !sess.stepped_up() {
            return Err(AppError::new(
                StatusCode::FORBIDDEN,
                "step_up_required",
                "Confirm your password and two-step code to do that.",
            ));
        }
    }
    let ctx = ReqCtx::from_headers(st, &parts.headers);
    Ok(admin::Staff {
        user: sess.user,
        role: sess.role,
        via_hq: true,
        ip: ctx.ip.or(sess.ip),
        user_agent: ctx.user_agent.or(sess.user_agent),
    })
}
