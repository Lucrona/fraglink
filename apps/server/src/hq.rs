//! HQ sign-in: cookie sessions for owner and admin, always with two-step.
//!
//! Website staff tools keep using a bearer token (`Staff` without `X-Fraglink-HQ`).
//! HQ calls send `X-Fraglink-HQ` and the `fl_hq` cookie. Moderators stay on `/admin`.
//!
//! There are two kinds of HQ session:
//! - a staff session (`fl_hq`, table `hq_sessions`): 30 minutes idle, 12 hours at most;
//! - a read-only Wall session (`fl_hq_wall`, table `hq_wall_sessions`): a remembered
//!   display, 30 days fixed. It can look, and nothing else: no `/api/v1/admin/*`
//!   request and no HQ write ever reads that cookie.
//!
//! The gate Caddy asks before serving any HQ file is in [`crate::hq_gate`].

use crate::admin::{self, Role};
use crate::auth::{self, User};
use crate::error::{ApiResult, AppError};
use crate::geo::ReqCtx;
use crate::{api, AppState};
use axum::extract::{DefaultBodyLimit, FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::{Duration as StdDuration, Instant};
use uuid::Uuid;

pub const COOKIE: &str = "fl_hq";
/// The read-only Wall session cookie.
pub const WALL_COOKIE: &str = "fl_hq_wall";
/// Ties the sign-in page's CSRF token to one browser before there is a session.
pub const PRE_COOKIE: &str = "fl_hq_pre";
pub const HQ_HEADER: &str = "x-fraglink-hq";
pub const CSRF_HEADER: &str = "x-csrf-token";
pub const IDLE_MINUTES: i64 = 30;
pub const ABSOLUTE_HOURS: i64 = 12;
pub const STEP_UP_MINUTES: i64 = 5;
/// A remembered display is forgotten this long after sign-in, however much it is used.
pub const WALL_DAYS: i64 = 30;
const PRE_MINUTES: i64 = 30;
const TICKET_MINUTES: i64 = 5;
const TICKET_ATTEMPTS: i32 = 5;
/// Failed HQ password or two-step attempts allowed per minute, per account and per IP.
const FAILS_PER_MINUTE: usize = 5;
const FAIL_WINDOW: StdDuration = StdDuration::from_secs(60);
/// A refused password step never answers faster than this, so the database work
/// behind different refusals can't be told apart by timing.
const FAILURE_FLOOR: StdDuration = StdDuration::from_millis(500);
/// `/hq/login` and `/hq/mfa` take a few short strings, nothing more.
const SIGNIN_BODY_BYTES: usize = 4 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/hq/login",
            post(login).layer(DefaultBodyLimit::max(SIGNIN_BODY_BYTES)),
        )
        .route(
            "/api/v1/hq/mfa",
            post(mfa).layer(DefaultBodyLimit::max(SIGNIN_BODY_BYTES)),
        )
        .route("/api/v1/hq/signin-csrf", get(signin_csrf))
        .route("/api/v1/hq/gate", get(crate::hq_gate::gate))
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
        crate::home::invalidate_public(st);
        tracing::info!(accounts = n, "expired suspensions lifted");
    }
    Ok(n)
}

pub async fn lift_if_expired(st: &AppState, user: Uuid) -> ApiResult<()> {
    let n = sqlx::query(
        "UPDATE users SET suspended_at = NULL, suspended_until = NULL, suspend_reason = NULL
         WHERE id = $1 AND suspended_at IS NOT NULL AND suspended_until IS NOT NULL
           AND suspended_until <= now()",
    )
    .bind(user)
    .execute(&st.db)
    .await?
    .rows_affected();
    if n > 0 {
        crate::home::invalidate_public(st);
    }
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

/// End everything that gives `user` HQ access or could still turn into it: staff
/// sessions, Wall sessions and half-finished HQ sign-ins. Returns how many sessions.
///
/// It takes the same user row lock as session creation ([`finish_hq_session`]), so
/// a sign-in that is being completed either commits first (and is revoked here) or
/// waits and then finds its ticket gone. Never call it while holding that lock.
pub async fn revoke_user(st: &AppState, user: Uuid) -> ApiResult<u64> {
    let mut tx = st.db.begin().await?;
    sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    let staff = sqlx::query(
        "UPDATE hq_sessions SET revoked_at = now()
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let wall = sqlx::query(
        "UPDATE hq_wall_sessions SET revoked_at = now()
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query("DELETE FROM mfa_tickets WHERE user_id = $1 AND kind = 'hq'")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(staff + wall)
}

/// HQ sign-in records (IP and user agent) that stopped working are kept this
/// long after they were revoked or expired, then deleted. Privacy Policy: "30 days".
pub const SESSION_KEEP_DAYS: i32 = 30;

/// Delete HQ and Wall sessions revoked or expired more than [`SESSION_KEEP_DAYS`] ago.
pub async fn purge_sessions(st: &AppState) -> ApiResult<u64> {
    let staff = sqlx::query(
        "DELETE FROM hq_sessions
         WHERE revoked_at < now() - make_interval(days => $1)
            OR expires_at < now() - make_interval(days => $1)",
    )
    .bind(SESSION_KEEP_DAYS)
    .execute(&st.db)
    .await?
    .rows_affected();
    let wall = sqlx::query(
        "DELETE FROM hq_wall_sessions
         WHERE revoked_at < now() - make_interval(days => $1)
            OR expires_at < now() - make_interval(days => $1)",
    )
    .bind(SESSION_KEEP_DAYS)
    .execute(&st.db)
    .await?
    .rows_affected();
    let n = staff + wall;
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

async fn revoke_wall_session(st: &AppState, id: Uuid) -> ApiResult<()> {
    sqlx::query(
        "UPDATE hq_wall_sessions SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&st.db)
    .await?;
    Ok(())
}

// ------------------------------------------------------------------ cookies

fn cookie_header(name: &str, value: &str, path: &str, max_age: i64) -> HeaderValue {
    // value is our own base64url (or empty); path is validated at start-up
    HeaderValue::from_str(&format!(
        "{name}={value}; Path={path}; HttpOnly; Secure; SameSite=Strict; Max-Age={max_age}"
    ))
    .expect("cookie")
}

/// Set (or with `max_age` 0, clear) an HQ cookie on the configured path.
fn put_cookie(res: &mut Response, st: &AppState, name: &str, value: &str, max_age: i64) {
    let path = st.cfg.hq_cookie_path.as_deref().unwrap_or("/");
    let h = res.headers_mut();
    h.append(
        header::SET_COOKIE,
        cookie_header(name, value, path, max_age),
    );
    // `fl_hq` used to be set for the whole site: drop any such leftover
    if name == COOKIE && path != "/" {
        h.append(header::SET_COOKIE, cookie_header(name, "", "/", 0));
    }
}

// ------------------------------------------------------------------ origin and CSRF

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

fn bad_csrf() -> AppError {
    AppError::new(
        StatusCode::FORBIDDEN,
        "csrf",
        "Missing or wrong CSRF token.",
    )
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> Hmac<sha2::Sha256> {
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).expect("any key length");
    mac.update(message);
    mac
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// A session's CSRF token, derived from its cookie: every tab gets the same one,
/// it survives a restart, and the database (which has only hashes) can't produce it.
fn session_csrf(session_token: &str) -> String {
    b64(
        &hmac_sha256(session_token.as_bytes(), b"fraglink-hq-csrf-v1")
            .finalize()
            .into_bytes(),
    )
}

/// Accepts the derived token, or the one stored with a session an older build made.
fn csrf_ok(headers: &HeaderMap, sess: &HqSession) -> bool {
    csrf_from(headers).is_some_and(|t| {
        let h = auth::hash_token(&t);
        h == sess.derived_csrf_hash || h == sess.csrf_hash
    })
}

fn signin_mac(st: &AppState, expires: i64, cookie: &str) -> Hmac<sha2::Sha256> {
    hmac_sha256(
        &st.hq_key[..],
        format!("signin|{expires}|{cookie}").as_bytes(),
    )
}

fn check_signin_csrf(st: &AppState, headers: &HeaderMap) -> ApiResult<()> {
    let cookie = auth::cookie_value(headers, PRE_COOKIE).ok_or_else(bad_csrf)?;
    let token = csrf_from(headers).ok_or_else(bad_csrf)?;
    let (expires, mac) = token.split_once('.').ok_or_else(bad_csrf)?;
    let expires: i64 = expires.parse().map_err(|_| bad_csrf())?;
    if expires <= Utc::now().timestamp() {
        return Err(bad_csrf());
    }
    let mac = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(mac)
        .map_err(|_| bad_csrf())?;
    signin_mac(st, expires, &cookie)
        .verify_slice(&mac)
        .map_err(|_| bad_csrf())
}

/// `GET /api/v1/hq/signin-csrf`: the token the sign-in page sends with the password
/// and two-step requests. Stateless: nothing is stored.
async fn signin_csrf(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if !hq_requested(&headers) {
        return Err(AppError::not_found());
    }
    // keep a well-formed cookie, so a second tab doesn't break the first one's token
    let cookie = auth::cookie_value(&headers, PRE_COOKIE)
        .filter(|c| {
            c.len() == 43
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .unwrap_or_else(|| auth::new_token().0);
    let expires = Utc::now().timestamp() + PRE_MINUTES * 60;
    let mac = b64(&signin_mac(&st, expires, &cookie).finalize().into_bytes());
    let mut res = Json(json!({ "csrf": format!("{expires}.{mac}") })).into_response();
    put_cookie(&mut res, &st, PRE_COOKIE, &cookie, PRE_MINUTES * 60);
    Ok(res)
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

// ------------------------------------------------------------------ sessions

#[derive(Clone)]
pub struct HqSession {
    pub id: Uuid,
    pub user: User,
    pub role: Role,
    pub csrf_hash: Vec<u8>,
    pub derived_csrf_hash: Vec<u8>,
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
    lapsed: bool,
    paused: bool,
    mfa_on: bool,
}

/// Look up a staff session and count this as activity (the idle timer restarts).
pub async fn load_session(st: &AppState, token: &str) -> ApiResult<Option<HqSession>> {
    load_session_with(st, token, true).await
}

/// Every call checks the account in the database. With `touch` false the idle
/// timer is left alone. The timer is written at most once a minute.
pub(crate) async fn load_session_with(
    st: &AppState,
    token: &str,
    touch: bool,
) -> ApiResult<Option<HqSession>> {
    let row: Option<HqSessionRow> = sqlx::query_as(
        "SELECT s.id AS sid, u.id AS uid, u.email, u.handle, u.display_name, s.csrf_hash,
                s.last_seen_at, s.expires_at, s.step_up_until, s.ip, s.user_agent,
                u.role, u.banned_at IS NOT NULL AS banned,
                (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now())) AS suspended,
                (u.suspended_at IS NOT NULL AND u.suspended_until IS NOT NULL AND u.suspended_until <= now()) AS lapsed,
                u.age_review_at IS NOT NULL AS paused,
                EXISTS(SELECT 1 FROM user_mfa m WHERE m.user_id = u.id AND m.enabled_at IS NOT NULL) AS mfa_on
         FROM hq_sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND u.deleted_at IS NULL",
    )
    .bind(auth::hash_token(token))
    .fetch_optional(&st.db)
    .await?;
    let Some(r) = row else {
        return Ok(None);
    };
    if r.lapsed {
        lift_if_expired(st, r.uid).await?;
    }
    let now = Utc::now();
    let idle = r.last_seen_at + Duration::minutes(IDLE_MINUTES) < now;
    let dead = r.expires_at <= now || idle || r.banned || r.suspended || r.paused || !r.mfa_on;
    let role = r.role.as_deref().and_then(Role::parse);
    let role = match role {
        Some(role @ (Role::Owner | Role::Admin)) if !dead => role,
        _ => {
            revoke_session(st, r.sid).await?;
            return Ok(None);
        }
    };
    if touch && r.last_seen_at + Duration::minutes(1) < now {
        sqlx::query("UPDATE hq_sessions SET last_seen_at = now() WHERE id = $1")
            .bind(r.sid)
            .execute(&st.db)
            .await?;
    }
    Ok(Some(HqSession {
        id: r.sid,
        user: User {
            id: r.uid,
            email: r.email,
            handle: r.handle,
            display_name: r.display_name,
        },
        role,
        csrf_hash: r.csrf_hash,
        derived_csrf_hash: auth::hash_token(&session_csrf(token)),
        step_up_until: r.step_up_until,
        ip: r.ip,
        user_agent: r.user_agent,
    }))
}

pub(crate) struct WallSession {
    id: Uuid,
    user: User,
    role: Role,
}

#[derive(sqlx::FromRow)]
struct WallRow {
    sid: Uuid,
    uid: Uuid,
    email: String,
    handle: String,
    display_name: String,
    last_seen_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    role: Option<String>,
    banned: bool,
    suspended: bool,
    paused: bool,
    mfa_on: bool,
}

/// Look up a Wall session, with the same account checks as a staff session. There
/// is no idle timeout, and using it never moves its expiry.
pub(crate) async fn load_wall_session(
    st: &AppState,
    token: &str,
) -> ApiResult<Option<WallSession>> {
    let row: Option<WallRow> = sqlx::query_as(
        "SELECT s.id AS sid, u.id AS uid, u.email, u.handle, u.display_name,
                s.last_seen_at, s.expires_at, u.role, u.banned_at IS NOT NULL AS banned,
                (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now())) AS suspended,
                u.age_review_at IS NOT NULL AS paused,
                EXISTS(SELECT 1 FROM user_mfa m WHERE m.user_id = u.id AND m.enabled_at IS NOT NULL) AS mfa_on
         FROM hq_wall_sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND u.deleted_at IS NULL",
    )
    .bind(auth::hash_token(token))
    .fetch_optional(&st.db)
    .await?;
    let Some(r) = row else {
        return Ok(None);
    };
    let now = Utc::now();
    let dead = r.expires_at <= now || r.banned || r.suspended || r.paused || !r.mfa_on;
    let role = r.role.as_deref().and_then(Role::parse);
    let role = match role {
        Some(role @ (Role::Owner | Role::Admin)) if !dead => role,
        _ => {
            revoke_wall_session(st, r.sid).await?;
            return Ok(None);
        }
    };
    if r.last_seen_at + Duration::minutes(1) < now {
        sqlx::query("UPDATE hq_wall_sessions SET last_seen_at = now() WHERE id = $1")
            .bind(r.sid)
            .execute(&st.db)
            .await?;
    }
    Ok(Some(WallSession {
        id: r.sid,
        user: User {
            id: r.uid,
            email: r.email,
            handle: r.handle,
            display_name: r.display_name,
        },
        role,
    }))
}

/// The staff session named by the request's `fl_hq` cookie, if it is good.
async fn cookie_session(st: &AppState, headers: &HeaderMap) -> ApiResult<Option<HqSession>> {
    match auth::cookie_value(headers, COOKIE) {
        Some(t) => load_session(st, &t).await,
        None => Ok(None),
    }
}

async fn cookie_wall_session(st: &AppState, headers: &HeaderMap) -> ApiResult<Option<WallSession>> {
    match auth::cookie_value(headers, WALL_COOKIE) {
        Some(t) => load_wall_session(st, &t).await,
        None => Ok(None),
    }
}

impl FromRequestParts<AppState> for HqSession {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, AppError> {
        let sess = cookie_session(st, &parts.headers)
            .await?
            .ok_or_else(AppError::unauthorized)?;
        if mutating(&parts.method) {
            check_hq_origin(&parts.headers, st)?;
            if !csrf_ok(&parts.headers, &sess) {
                return Err(bad_csrf());
            }
        }
        Ok(sess)
    }
}

// ------------------------------------------------------------------ audit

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

/// An audit row about the account `handle` doing something to itself.
async fn audit_self(
    st: &AppState,
    uid: Uuid,
    handle: &str,
    action: &str,
    after: Value,
    ctx: &ReqCtx,
) -> ApiResult<()> {
    audit_hq(
        st,
        HqAudit {
            actor_id: Some(uid),
            actor_handle: handle,
            action,
            target: &format!("user:{handle}"),
            before: Value::Null,
            after,
        },
        ctx,
    )
    .await
}

// ------------------------------------------------------------------ sign-in

/// The one answer for every refused sign-in: it says nothing about whether the
/// account exists, is staff, or is locked.
fn signin_failed() -> AppError {
    AppError::new(
        StatusCode::UNAUTHORIZED,
        "signin_failed",
        "Unable to sign in. Check your username or email and password.",
    )
}

/// Record why a sign-in was refused and return the generic error for the client.
async fn refuse(
    st: &AppState,
    headers: &HeaderMap,
    uid: Uuid,
    handle: &str,
    reason: &str,
) -> ApiResult<AppError> {
    let ctx = ReqCtx::from_headers(st, headers);
    audit_self(
        st,
        uid,
        handle,
        "hq.login_refused",
        json!({ "reason": reason }),
        &ctx,
    )
    .await?;
    Ok(signin_failed())
}

/// Failure slots taken before a slow check, so parallel guesses can't all get in.
/// A successful attempt gives them back; a failed one leaves them used.
#[derive(Default)]
struct Slots(Vec<(String, Instant)>);

impl Slots {
    /// `Err(seconds)` when the key already has [`FAILS_PER_MINUTE`] in the window.
    fn take(&mut self, st: &AppState, key: String) -> Result<(), u64> {
        let mut m = st.limits.lock().unwrap_or_else(|e| e.into_inner());
        let v = m.entry(key.clone()).or_default();
        v.retain(|t| t.elapsed() < FAIL_WINDOW);
        if v.len() >= FAILS_PER_MINUTE {
            let age = v.first().map(|t| t.elapsed().as_secs()).unwrap_or(0);
            return Err(FAIL_WINDOW.as_secs().saturating_sub(age).max(1));
        }
        let at = Instant::now();
        v.push(at);
        self.0.push((key, at));
        Ok(())
    }

    fn release(self, st: &AppState) {
        let mut m = st.limits.lock().unwrap_or_else(|e| e.into_inner());
        for (key, at) in self.0 {
            if let Some(v) = m.get_mut(&key) {
                if let Some(i) = v.iter().position(|t| *t == at) {
                    v.remove(i);
                }
            }
        }
    }
}

fn ip_key(headers: &HeaderMap) -> Option<String> {
    let ip = crate::client_ip(headers);
    // direct localhost calls have no IP (public traffic comes via Caddy)
    (ip != "local").then(|| format!("hqfail:ip:{}", crate::limit_ip(&ip)))
}

fn account_fail_key(uid: Uuid) -> String {
    format!("hqfail:acct:{uid}")
}

fn too_many(retry_after: u64) -> Response {
    let mut res = AppError::new(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limited",
        "Too many attempts. Wait a minute and try again.",
    )
    .into_response();
    res.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(retry_after));
    res
}

async fn pad_failure(started: Instant) {
    tokio::time::sleep(FAILURE_FLOOR.saturating_sub(started.elapsed())).await;
}

#[derive(Deserialize)]
struct LoginReq {
    #[serde(alias = "login", alias = "username", alias = "handle")]
    email: String,
    password: String,
}

#[derive(sqlx::FromRow)]
struct LoginAccount {
    id: Uuid,
    handle: String,
    password_hash: String,
}

/// The account what was typed names, matched the way [`auth::check_login`] does.
async fn login_account(st: &AppState, login: &str) -> ApiResult<Option<LoginAccount>> {
    if login.len() > 254 {
        return Ok(None);
    }
    Ok(sqlx::query_as(
        "SELECT id, handle, password_hash FROM users
         WHERE ((lower(email) = $1 AND email <> '') OR lower(handle) = $1) AND deleted_at IS NULL
         ORDER BY (lower(handle) = $1) DESC LIMIT 1",
    )
    .bind(login)
    .fetch_optional(&st.db)
    .await?)
}

async fn login(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(r): Json<LoginReq>,
) -> ApiResult<Response> {
    check_hq_origin(&headers, &st)?;
    check_signin_csrf(&st, &headers)?;
    api::login_limit(&st, &headers)?;
    let started = Instant::now();
    let login = r.email.trim().to_lowercase();
    let mut slots = Slots::default();
    if let Some(key) = ip_key(&headers) {
        if let Err(secs) = slots.take(&st, key) {
            return Ok(too_many(secs));
        }
    }
    // counted on what was typed, whether or not such an account exists
    let typed: String = login.chars().take(254).collect();
    if let Err(secs) = slots.take(&st, format!("hqfail:login:{typed}")) {
        slots.release(&st);
        return Ok(too_many(secs));
    }
    let found = login_account(&st, &login).await?;
    if let Some(a) = &found {
        // A 429 here would show that two spellings are one real account, so the
        // account limit answers like a wrong password, without checking it.
        if slots.take(&st, account_fail_key(a.id)).is_err() {
            let pw = r.password.clone();
            tokio::task::spawn_blocking(move || auth::verify_password(&pw, auth::dummy_hash()))
                .await
                .map_err(AppError::internal)?;
            let e = refuse(&st, &headers, a.id, &a.handle, "rate_limited").await?;
            pad_failure(started).await;
            return Err(e);
        }
    }
    let user = match auth::check_login(&st, &r.email, &r.password).await {
        Ok(u) => u,
        Err(e) => {
            let reason = match e.code {
                "bad_credentials" => None,
                "account_banned" => Some("banned"),
                "account_suspended" => Some("suspended"),
                "account_paused" => Some("age_review"),
                "rate_limited" => Some("locked"),
                _ => {
                    slots.release(&st);
                    return Err(e);
                }
            };
            if let (Some(a), Some(reason)) = (&found, reason) {
                refuse(&st, &headers, a.id, &a.handle, reason).await?;
            }
            pad_failure(started).await;
            return Err(signin_failed());
        }
    };
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM users WHERE id = $1")
        .bind(user.id)
        .fetch_one(&st.db)
        .await?;
    let role = role.as_deref().and_then(Role::parse);
    let refused = if !matches!(role, Some(Role::Owner | Role::Admin)) {
        Some("not_hq_role")
    } else if !crate::mfa::enabled(&st, user.id).await? {
        Some("mfa_off")
    } else {
        None
    };
    if let Some(reason) = refused {
        let e = refuse(&st, &headers, user.id, &user.handle, reason).await?;
        pad_failure(started).await;
        return Err(e);
    }
    let ctx = ReqCtx::from_headers(&st, &headers);
    let (ticket, hash) = auth::new_token();
    sqlx::query("DELETE FROM mfa_tickets WHERE expires_at < now()")
        .execute(&st.db)
        .await?;
    // The password may have been changed, or the account locked, while it was being
    // checked: issue the ticket only if the row is still as it was, under its lock.
    let mut tx = st.db.begin().await?;
    let current: Option<String> = sqlx::query_scalar(
        "SELECT password_hash FROM users
         WHERE id = $1 AND deleted_at IS NULL AND banned_at IS NULL AND age_review_at IS NULL
           AND NOT (suspended_at IS NOT NULL AND (suspended_until IS NULL OR suspended_until > now()))
         FOR UPDATE",
    )
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?;
    let unchanged = found
        .as_ref()
        .is_some_and(|a| a.id == user.id && current.as_deref() == Some(a.password_hash.as_str()));
    if !unchanged {
        drop(tx);
        pad_failure(started).await;
        return Err(signin_failed());
    }
    sqlx::query(
        "INSERT INTO mfa_tickets(ticket_hash, user_id, kind, device_name, ip, user_agent, expires_at)
         VALUES($1, $2, 'hq', NULL, $3, $4, now() + make_interval(mins => $5))",
    )
    .bind(hash)
    .bind(user.id)
    .bind(&ctx.ip)
    .bind(&ctx.user_agent)
    .bind(TICKET_MINUTES as i32)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    slots.release(&st);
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
    /// Sent by the sign-in page in Wall mode: make a read-only Wall session.
    #[serde(default)]
    remember_display: bool,
}

#[derive(sqlx::FromRow)]
struct LockedAccount {
    email: String,
    handle: String,
    display_name: String,
    role: Option<String>,
    banned: bool,
    suspended: bool,
    paused: bool,
    deleted: bool,
}

/// Turn a passed two-step check into a session. The account is re-checked and the
/// session inserted in one transaction holding the user row, so a ban, suspension,
/// role change or revocation landing after the password can't be followed by a new
/// session. The ticket is used up here too: a revocation deletes it.
async fn finish_hq_session(
    st: &AppState,
    headers: &HeaderMap,
    uid: Uuid,
    ticket_hash: &[u8],
    ticket_ip: Option<String>,
    ticket_ua: Option<String>,
    wall: bool,
) -> ApiResult<Response> {
    lift_if_expired(st, uid).await?;
    let mut tx = st.db.begin().await?;
    let account: Option<LockedAccount> = sqlx::query_as(
        "SELECT email, handle, display_name, role, banned_at IS NOT NULL AS banned,
                (suspended_at IS NOT NULL AND (suspended_until IS NULL OR suspended_until > now())) AS suspended,
                age_review_at IS NOT NULL AS paused, deleted_at IS NOT NULL AS deleted
         FROM users WHERE id = $1 FOR UPDATE",
    )
    .bind(uid)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(a) = account else {
        return Err(signin_failed());
    };
    let mfa_on: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM user_mfa WHERE user_id = $1 AND enabled_at IS NOT NULL)",
    )
    .bind(uid)
    .fetch_one(&mut *tx)
    .await?;
    let role = a
        .role
        .as_deref()
        .and_then(Role::parse)
        .filter(|r| matches!(r, Role::Owner | Role::Admin));
    let refused = if a.deleted {
        Some("deleted")
    } else if a.banned {
        Some("banned")
    } else if a.suspended {
        Some("suspended")
    } else if a.paused {
        Some("age_review")
    } else if role.is_none() {
        Some("not_hq_role")
    } else if !mfa_on {
        Some("mfa_off")
    } else if auth::account_locked(st, uid).is_err() {
        Some("locked")
    } else {
        None
    };
    let role = match (role, refused) {
        (Some(role), None) => role,
        (_, reason) => {
            drop(tx);
            return Err(refuse(st, headers, uid, &a.handle, reason.unwrap_or("refused")).await?);
        }
    };
    let used = sqlx::query(
        "DELETE FROM mfa_tickets WHERE ticket_hash = $1 AND user_id = $2 AND kind = 'hq'",
    )
    .bind(ticket_hash)
    .bind(uid)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if used != 1 {
        return Err(ticket_expired());
    }
    let user = User {
        id: uid,
        email: a.email,
        handle: a.handle,
        display_name: a.display_name,
    };
    let mut ctx = ReqCtx::from_headers(st, headers);
    if ctx.ip.is_none() {
        ctx.ip = ticket_ip;
    }
    if ctx.user_agent.is_none() {
        ctx.user_agent = ticket_ua;
    }
    // Same as ordinary MFA sign-in: the password step does not undo a deletion.
    let cancelled = sqlx::query(
        "UPDATE users SET delete_after = NULL WHERE id = $1 AND delete_after IS NOT NULL",
    )
    .bind(uid)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    let (token, token_hash) = auth::new_token();
    let csrf = session_csrf(&token);
    let csrf_hash = auth::hash_token(&csrf);
    if wall {
        // a remembered display keeps no staff session
        if let Some(old) = auth::cookie_value(headers, COOKIE) {
            sqlx::query(
                "UPDATE hq_sessions SET revoked_at = now()
                 WHERE token_hash = $1 AND revoked_at IS NULL",
            )
            .bind(auth::hash_token(&old))
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO hq_wall_sessions(id, user_id, token_hash, csrf_hash, label, expires_at, ip, user_agent)
             VALUES($1, $2, $3, $4, 'Wall display', now() + make_interval(days => $5), $6, $7)",
        )
        .bind(Uuid::new_v4())
        .bind(uid)
        .bind(token_hash)
        .bind(csrf_hash)
        .bind(WALL_DAYS as i32)
        .bind(&ctx.ip)
        .bind(&ctx.user_agent)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "INSERT INTO hq_sessions(id, user_id, token_hash, csrf_hash, expires_at, ip, user_agent)
             VALUES($1, $2, $3, $4, now() + make_interval(hours => $5), $6, $7)",
        )
        .bind(Uuid::new_v4())
        .bind(uid)
        .bind(token_hash)
        .bind(csrf_hash)
        .bind(ABSOLUTE_HOURS as i32)
        .bind(&ctx.ip)
        .bind(&ctx.user_agent)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if cancelled {
        crate::home::invalidate_public(st);
    }
    crate::mfa::new_signin_notice(st, &user, &ctx).await;
    audit_self(
        st,
        uid,
        &user.handle,
        if wall { "hq.wall_login" } else { "hq.login" },
        json!({ "role": role.as_str(), "deletion_cancelled": cancelled }),
        &ctx,
    )
    .await?;
    let res = if wall {
        let mut res = Json(json!({
            "ok": true,
            "wall": true,
            "read_only": true,
            "handle": user.handle,
            "display_name": user.display_name,
            "role": role.as_str(),
            "deletion_cancelled": cancelled,
        }))
        .into_response();
        put_cookie(&mut res, st, WALL_COOKIE, &token, WALL_DAYS * 24 * 3600);
        put_cookie(&mut res, st, COOKIE, "", 0);
        res
    } else {
        let mut res = Json(json!({
            "ok": true,
            "csrf": csrf,
            "handle": user.handle,
            "display_name": user.display_name,
            "role": role.as_str(),
            "step_up": false,
            "deletion_cancelled": cancelled,
        }))
        .into_response();
        put_cookie(&mut res, st, COOKIE, &token, ABSOLUTE_HOURS * 3600);
        res
    };
    Ok(res)
}

fn ticket_expired() -> AppError {
    AppError::new(
        StatusCode::UNAUTHORIZED,
        "mfa_expired",
        "That sign-in took too long. Enter your password again.",
    )
}

async fn mfa(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(r): Json<MfaReq>,
) -> ApiResult<Response> {
    check_hq_origin(&headers, &st)?;
    check_signin_csrf(&st, &headers)?;
    api::login_limit(&st, &headers)?;
    let started = Instant::now();
    let mut slots = Slots::default();
    if let Some(key) = ip_key(&headers) {
        if let Err(secs) = slots.take(&st, key) {
            return Ok(too_many(secs));
        }
    }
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
        return Err(ticket_expired());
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
    if let Err(secs) = slots.take(&st, account_fail_key(uid)) {
        slots.release(&st);
        return Ok(too_many(secs));
    }
    if auth::account_locked(&st, uid).is_err() {
        pad_failure(started).await;
        return Err(signin_failed());
    }
    st.rate_limit(format!("hq-mfa:{uid}"), 10, StdDuration::from_secs(15 * 60))?;
    if !crate::mfa::verify_code(&st, uid, &r.code).await? {
        auth::account_failed(&st, uid).await?;
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "bad_code",
            "That code isn't right. Try the newest code from your authenticator app, or a backup code.",
        ));
    }
    let res = finish_hq_session(&st, &headers, uid, &hash, ip, ua, r.remember_display).await?;
    slots.release(&st);
    Ok(res)
}

// ------------------------------------------------------------------ session endpoints

/// `GET /api/v1/hq/session`. Counts as activity for a staff session (the Admin
/// page pings it), so nothing should poll it in the background.
async fn session(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    if let Some(s) = cookie_session(&st, &headers).await? {
        return Ok(Json(json!({
            "handle": s.user.handle,
            "display_name": s.user.display_name,
            "role": s.role.as_str(),
            "step_up": s.stepped_up(),
            "step_up_until": s.step_up_until,
            "read_only": false,
            "wall": false,
            "can": admin::permissions_for(s.role),
        })));
    }
    let w = cookie_wall_session(&st, &headers)
        .await?
        .ok_or_else(AppError::unauthorized)?;
    Ok(Json(json!({
        "handle": w.user.handle,
        "display_name": w.user.display_name,
        "role": w.role.as_str(),
        "step_up": false,
        "step_up_until": null,
        "read_only": true,
        "wall": true,
        "can": {},
    })))
}

/// The session's CSRF token. It is the same every time, so tabs don't race.
async fn csrf(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = auth::cookie_value(&headers, COOKIE).ok_or_else(AppError::unauthorized)?;
    load_session(&st, &token)
        .await?
        .ok_or_else(AppError::unauthorized)?;
    Ok(Json(json!({ "csrf": session_csrf(&token) })))
}

/// Sign this browser out: its staff session and its Wall session. A staff session
/// needs the CSRF token; a Wall session alone only needs our own Origin.
async fn logout(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    let staff = cookie_session(&st, &headers).await?;
    let wall = cookie_wall_session(&st, &headers).await?;
    if staff.is_none() && wall.is_none() {
        return Err(AppError::unauthorized());
    }
    check_hq_origin(&headers, &st)?;
    if staff.as_ref().is_some_and(|s| !csrf_ok(&headers, s)) {
        return Err(bad_csrf());
    }
    let ctx = ReqCtx::from_headers(&st, &headers);
    if let Some(s) = staff {
        revoke_session(&st, s.id).await?;
        let after = json!({ "ok": true });
        audit_self(&st, s.user.id, &s.user.handle, "hq.logout", after, &ctx).await?;
    }
    if let Some(w) = wall {
        revoke_wall_session(&st, w.id).await?;
        let after = json!({ "ok": true });
        audit_self(
            &st,
            w.user.id,
            &w.user.handle,
            "hq.wall_logout",
            after,
            &ctx,
        )
        .await?;
    }
    let mut res = Json(json!({ "ok": true })).into_response();
    put_cookie(&mut res, &st, COOKIE, "", 0);
    put_cookie(&mut res, &st, WALL_COOKIE, "", 0);
    Ok(res)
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
        StdDuration::from_secs(15 * 60),
    )?;
    if let Err(e) = api::check_current_password(&st, s.user.id, &r.password).await {
        auth::account_failed(&st, s.user.id).await?;
        return Err(e);
    }
    if !crate::mfa::verify_code(&st, s.user.id, &r.code).await? {
        auth::account_failed(&st, s.user.id).await?;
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
    audit_self(
        &st,
        s.user.id,
        &s.user.handle,
        "hq.step_up",
        json!({ "step_up_until": until }),
        &ctx,
    )
    .await?;
    Ok(Json(json!({ "ok": true, "step_up_until": until })))
}

/// Used by the HQ-aware `Staff` extractor. Only the `fl_hq` cookie counts: a Wall
/// session is never staff here.
pub async fn staff_from_hq(parts: &Parts, st: &AppState) -> Result<admin::Staff, AppError> {
    let sess = cookie_session(st, &parts.headers)
        .await
        .map_err(|_| AppError::not_found())?
        .ok_or_else(AppError::not_found)?;
    if mutating(&parts.method) {
        check_hq_origin(&parts.headers, st)?;
        if !csrf_ok(&parts.headers, &sess) {
            return Err(bad_csrf());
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
