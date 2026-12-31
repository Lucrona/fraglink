//! Passwords (Argon2id), opaque bearer tokens (only SHA-256 stored), the
//! `AuthUser` extractor (Bearer header or `fl_session` cookie) and the desktop
//! pairing codes.

use crate::error::{ApiResult, AppError};
use crate::AppState;
use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{header, StatusCode};
use base64::Engine;
use rand::{Rng, RngCore};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const SESSION_COOKIE: &str = "fl_session";
pub const WEB_TOKEN_DAYS: i64 = 30;
pub const DEVICE_CODE_MINUTES: i64 = 10;
const MAX_FAILED_LOGINS: usize = 10;
const FAILED_LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("argon2: {e}"))
}

/// The longest password that can be set (in characters).
const MAX_PASSWORD_CHARS: usize = 128;

/// Every password check goes through here. Anything longer than can be set is simply
/// wrong, and never reaches Argon2.
pub fn verify_password(password: &str, hash: &str) -> bool {
    if password.chars().nth(MAX_PASSWORD_CHARS).is_some() {
        return false;
    }
    PasswordHash::new(hash)
        .map(|h| {
            Argon2::default()
                .verify_password(password.as_bytes(), &h)
                .is_ok()
        })
        .unwrap_or(false)
}

/// A fixed hash so unknown-email logins cost the same as wrong-password logins.
pub fn dummy_hash() -> &'static str {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| hash_password("not-a-real-password-just-timing").unwrap())
}

/// 256-bit random token, URL-safe base64. Returns (token, sha256(token)).
pub fn new_token() -> (String, Vec<u8>) {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    let t = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let h = hash_token(&t);
    (t, h)
}

pub fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Short code the user types/confirms in the browser: `XXXX-XXXX` (no 0/O/1/I/vowels).
pub fn new_user_code() -> String {
    const ALPHA: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ23456789";
    let mut rng = rand::thread_rng();
    let mut s = String::with_capacity(9);
    for i in 0..8 {
        if i == 4 {
            s.push('-');
        }
        // gen_range rejects and redraws, so every symbol is equally likely
        s.push(ALPHA[rng.gen_range(0..ALPHA.len())] as char);
    }
    s
}

pub fn normalize_user_code(s: &str) -> String {
    let c: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if c.len() == 8 {
        format!("{}-{}", &c[..4], &c[4..])
    } else {
        c
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub handle: String,
    pub display_name: String,
}

/// Authenticated caller (from `Authorization: Bearer <token>` or the session cookie).
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user: User,
    pub token_id: Uuid,
    pub kind: String,
    /// True when the token came from the cookie (browser forms need an Origin check).
    pub via_cookie: bool,
}

pub fn bearer_or_cookie(parts: &Parts) -> Option<(String, bool)> {
    bearer_or_cookie_headers(&parts.headers)
}

/// Same as [`bearer_or_cookie`], for handlers that already have the header map
/// (e.g. the presence WebSocket upgrade).
pub fn bearer_or_cookie_headers(headers: &axum::http::HeaderMap) -> Option<(String, bool)> {
    if let Some(v) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(t) = v.strip_prefix("Bearer ") {
            return Some((t.trim().to_string(), false));
        }
    }
    cookie_value(headers, SESSION_COOKIE).map(|t| (t, true))
}

pub fn cookie_value(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

/// The desktop app's version from its user agent (`fraglink-desktop/1.2.3`), if it
/// is a plain version string.
pub fn desktop_version(headers: &axum::http::HeaderMap) -> Option<&str> {
    let v = headers
        .get(header::USER_AGENT)?
        .to_str()
        .ok()?
        .strip_prefix("fraglink-desktop/")?
        .split(' ')
        .next()?;
    let ok = v.len() <= 40
        && v.starts_with(|c: char| c.is_ascii_digit())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'));
    ok.then_some(v)
}

/// `app_version` is what [`desktop_version`] read from the request; it is kept on
/// device sign-ins only. A changed version is written at most once a minute, so a
/// client switching user agents can't force a write on every request.
pub async fn user_for_token(
    state: &AppState,
    token: &str,
    app_version: Option<&str>,
) -> ApiResult<Option<(User, Uuid, String)>> {
    let row: Option<(Uuid, String, Uuid, String, String, String)> = sqlx::query_as(
        "SELECT t.id, t.kind, u.id, u.email, u.handle, u.display_name
         FROM auth_tokens t JOIN users u ON u.id = t.user_id
         WHERE t.token_hash = $1 AND t.revoked_at IS NULL
           AND (t.expires_at IS NULL OR t.expires_at > now()) AND u.deleted_at IS NULL
           AND u.banned_at IS NULL AND u.age_review_at IS NULL
           AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now()))",
    )
    .bind(hash_token(token))
    .fetch_optional(&state.db)
    .await?;
    let Some((tid, kind, id, email, handle, display_name)) = row else {
        return Ok(None);
    };
    crate::hq::lift_if_expired(state, id).await?;
    let app_version = app_version.filter(|_| kind == "device");
    sqlx::query(
        "UPDATE auth_tokens SET last_used_at = now(), app_version = coalesce($2, app_version)
         WHERE id = $1 AND (last_used_at < now() - interval '5 minutes'
                            OR ($2::text IS NOT NULL AND app_version IS DISTINCT FROM $2
                                AND (app_version IS NULL
                                     OR last_used_at < now() - interval '1 minute')))",
    )
    .bind(tid)
    .bind(app_version)
    .execute(&state.db)
    .await?;
    Ok(Some((
        User {
            id,
            email,
            handle,
            display_name,
        },
        tid,
        kind,
    )))
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let (token, via_cookie) = bearer_or_cookie(parts).ok_or_else(AppError::unauthorized)?;
        let (user, token_id, kind) = user_for_token(state, &token, desktop_version(&parts.headers))
            .await?
            .ok_or_else(AppError::unauthorized)?;
        if kind == "device" && web_only(&parts.method, parts.uri.path()) {
            return Err(AppError::new(
                StatusCode::FORBIDDEN,
                "web_sign_in_required",
                "Do this on the Fraglink website.",
            ));
        }
        Ok(AuthUser {
            user,
            token_id,
            kind,
            via_cookie,
        })
    }
}

/// Website and staff actions the desktop app never performs. A token copied from a PC
/// can't use them (it lives far longer than a browser sign-in).
fn web_only(method: &axum::http::Method, path: &str) -> bool {
    let under = |p: &str| {
        path.strip_prefix(p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    under("/api/v1/admin")
        || under("/api/v1/device/approve")
        || under("/api/v1/me/mfa")
        || under("/api/v1/me/sessions")
        || (method == axum::http::Method::DELETE && under("/api/v1/devices"))
        || under("/pair")
        || under("/web")
        || under("/auth/steam")
}

/// Drop everything that could still turn into a sign-in after the password or sessions
/// changed: two-step tickets, approved-but-uncollected pairing codes and reset links.
pub async fn revoke_pending(state: &AppState, user: Uuid) -> ApiResult<()> {
    sqlx::query("DELETE FROM mfa_tickets WHERE user_id = $1")
        .bind(user)
        .execute(&state.db)
        .await?;
    crate::hq::revoke_user(state, user).await?;
    sqlx::query("DELETE FROM device_codes WHERE approved_by = $1 AND consumed_at IS NULL")
        .bind(user)
        .execute(&state.db)
        .await?;
    revoke_reset_links(state, user).await
}

/// Use up every outstanding password reset link for `user`.
pub async fn revoke_reset_links(state: &AppState, user: Uuid) -> ApiResult<()> {
    sqlx::query(
        "UPDATE email_tokens SET used_at = now()
         WHERE user_id = $1 AND purpose = 'reset' AND used_at IS NULL",
    )
    .bind(user)
    .execute(&state.db)
    .await?;
    Ok(())
}

/// Optional variant for pages that work signed in or out.
pub struct MaybeUser(pub Option<AuthUser>);

impl FromRequestParts<AppState> for MaybeUser {
    type Rejection = AppError;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match AuthUser::from_request_parts(parts, state).await {
            Ok(u) => Ok(MaybeUser(Some(u))),
            Err(e) if e.status == StatusCode::UNAUTHORIZED => Ok(MaybeUser(None)),
            Err(e) => Err(e),
        }
    }
}

/// Issue a token for `user_id`. Web tokens expire after 30 days; device tokens
/// live until revoked (Settings → Devices, or signing out in the tray).
pub async fn issue_token(
    state: &AppState,
    user_id: Uuid,
    kind: &str,
    device_name: Option<&str>,
) -> ApiResult<String> {
    issue_token_ctx(
        state,
        user_id,
        kind,
        device_name,
        &crate::geo::ReqCtx::default(),
    )
    .await
}

/// `issue_token` that also records where the sign-in came from (Security tab).
pub async fn issue_token_ctx(
    state: &AppState,
    user_id: Uuid,
    kind: &str,
    device_name: Option<&str>,
    ctx: &crate::geo::ReqCtx,
) -> ApiResult<String> {
    let (token, hash) = new_token();
    let expires: Option<chrono::DateTime<chrono::Utc>> =
        (kind == "web").then(|| chrono::Utc::now() + chrono::Duration::days(WEB_TOKEN_DAYS));
    sqlx::query(
        "INSERT INTO auth_tokens(id, user_id, token_hash, kind, device_name, expires_at, ip, user_agent, location)
         VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(hash)
    .bind(kind)
    .bind(device_name)
    .bind(expires)
    .bind(&ctx.ip)
    .bind(&ctx.user_agent)
    .bind(&ctx.location)
    .execute(&state.db)
    .await?;
    // Outlives the token (revoked and idle sign-ins are deleted), so the website can tell
    // "app not running" from "never had the app".
    if kind == "device" {
        // Best effort: a failure here must not stop the app from signing in.
        if let Err(e) = sqlx::query(
            "UPDATE users SET app_linked_at = now() WHERE id = $1 AND app_linked_at IS NULL",
        )
        .bind(user_id)
        .execute(&state.db)
        .await
        {
            tracing::warn!(error = ?e, "could not record the first desktop sign-in");
        }
    }
    Ok(token)
}

/// Basic email shape check: something@something, no spaces, at most 254 characters.
pub fn validate_email(email: &str) -> Result<(), AppError> {
    let email = email.trim();
    let at = email.find('@');
    let domain_ok = at.is_some_and(|i| {
        let d = &email[i + 1..];
        !d.is_empty() && !d.contains('@') && !d.starts_with('.') && !d.ends_with('.')
    });
    if email.len() > 254
        || at.is_none_or(|i| i == 0 || i == email.len() - 1)
        || !domain_ok
        || email.contains(char::is_whitespace)
    {
        return Err(AppError::bad_request(
            "invalid_email",
            "Enter a valid email address (or leave it empty).",
        ));
    }
    Ok(())
}

pub fn validate_signup(email: &str, password: &str, handle: &str) -> Result<(), AppError> {
    let email = email.trim();
    if !email.is_empty() {
        validate_email(email)?;
    }
    let n = password.chars().count();
    if !(10..=128).contains(&n) {
        return Err(AppError::bad_request(
            "weak_password",
            "Use a password of at least 10 characters.",
        ));
    }
    let h = handle.trim();
    if !(3..=20).contains(&h.len())
        || !h
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(AppError::bad_request(
            "invalid_handle",
            "Handles are 3-20 characters: letters, digits, _ or -.",
        ));
    }
    Ok(())
}

/// Neutral message when someone under 13 tries to sign up (no account is created).
pub const TOO_YOUNG_TEXT: &str =
    "Sorry, you aren't eligible to create a Fraglink account right now.";

pub fn too_young() -> AppError {
    AppError::bad_request("too_young", TOO_YOUNG_TEXT)
}

/// Shown when an account is paused for an age check (neutral on purpose).
pub const PAUSED_TEXT: &str = "Your account is paused while our team takes a quick look. If you have questions, email support@playfraglink.com.";

pub fn account_paused() -> AppError {
    AppError::new(StatusCode::FORBIDDEN, "account_paused", PAUSED_TEXT)
}

/// Today's date in Australia/Sydney (Fraglink's home zone), for age checks.
pub fn today_aedt() -> chrono::NaiveDate {
    use chrono::TimeZone;
    chrono_tz::Australia::Sydney
        .from_utc_datetime(&chrono::Utc::now().naive_utc())
        .date_naive()
}

/// Parse a required YYYY-MM-DD date of birth from sign-up.
pub fn parse_birth_date(raw: Option<&str>) -> ApiResult<chrono::NaiveDate> {
    let s = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::bad_request("dob_required", "Please enter your date of birth."))?;
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map_err(|_| AppError::bad_request("invalid_birth_date", "Please check the date."))
}

/// Classify a date of birth: Err(too_young) if under 13, else Ok(is_minor).
pub fn classify_dob(birth: chrono::NaiveDate) -> ApiResult<bool> {
    let Some(age) = crate::account::age_on(birth, today_aedt()).filter(|a| *a <= 120) else {
        return Err(AppError::bad_request(
            "invalid_birth_date",
            "Please check the date.",
        ));
    };
    if age < 13 {
        return Err(too_young());
    }
    Ok(age < 18)
}

/// Creates the account. Requires a date of birth (day/month/year). Under 13 is refused
/// with no row created. Ages 13–17 start as minors (private by default; real name, gender, location and age hidden); 18+ as adults (age hidden).
pub async fn create_user(
    state: &AppState,
    email: &str,
    password: &str,
    handle: &str,
    birth_date: chrono::NaiveDate,
) -> ApiResult<User> {
    validate_signup(email, password, handle)?;
    let minor = classify_dob(birth_date)?;
    // usernames freed by a staff rename stay with their old owner (old links redirect there)
    let reserved: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM handle_redirects WHERE old_handle = lower($1))",
    )
    .bind(handle.trim())
    .fetch_one(&state.db)
    .await?;
    if reserved {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "taken",
            "That email or handle is already registered.",
        ));
    }
    let pw = password.to_string();
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw))
        .await
        .map_err(AppError::internal)??;
    let user = User {
        id: Uuid::new_v4(),
        email: email.trim().to_string(),
        handle: handle.trim().to_string(),
        display_name: handle.trim().to_string(),
    };
    // New accounts: age hidden by default (matches Privacy Policy v9). Existing rows
    // keep whatever is already in privacy — we never backfill.
    // 13–17 also hide real name, gender and location (user can turn any of these on).
    let privacy = if minor {
        serde_json::json!({
            "age": false, "real_name": false, "gender": false, "location": false
        })
    } else {
        serde_json::json!({"age": false})
    };
    // One transaction with the same name locks as nickname and username changes, so a
    // lookalike can't be taken while this account is being made.
    let keys = crate::name_safety::skeletons(&user.handle);
    let mut tx = state.db.begin().await?;
    crate::name_safety::lock(&mut tx, &keys).await?;
    let r = sqlx::query(
        "INSERT INTO users(id, email, handle, display_name, password_hash, age_confirmed_at,
                           birth_date, is_minor, minor_set_at, public_profile, privacy,
                           name_skeletons, name_skeletons_src)
         VALUES($1, $2, $3, $4, $5, now(), $6, $7, CASE WHEN $7 THEN now() END, NOT $7, $8, $9, $10)",
    )
    .bind(user.id)
    .bind(&user.email)
    .bind(&user.handle)
    .bind(&user.display_name)
    .bind(hash)
    .bind(birth_date)
    .bind(minor)
    .bind(privacy)
    .bind(&keys)
    .bind(crate::name_safety::user_source(
        &user.handle,
        &user.display_name,
    ))
    .execute(&mut *tx)
    .await;
    match r {
        Ok(_) => {}
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            return Err(AppError::new(
                StatusCode::CONFLICT,
                "taken",
                "That email or handle is already registered.",
            ))
        }
        Err(e) => return Err(e.into()),
    }
    // checked after the insert, so an exact duplicate keeps its own message above
    if crate::name_safety::taken(&mut tx, user.id, &keys).await? {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "taken",
            "That username is too similar to one that's already taken. Try another.",
        ));
    }
    tx.commit().await?;
    Ok(user)
}

fn too_many_failures(state: &AppState, key: &str) -> bool {
    let mut m = state
        .login_failures
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if m.len() > 50_000 {
        m.retain(|_, v| v.last().is_some_and(|t| t.elapsed() < FAILED_LOGIN_WINDOW));
    }
    let Some(v) = m.get_mut(key) else {
        return false;
    };
    v.retain(|t| t.elapsed() < FAILED_LOGIN_WINDOW);
    v.len() >= MAX_FAILED_LOGINS
}

/// Takes one of the key's failure slots before the slow password check, so parallel
/// guesses can't all pass the limit at once. [`release_attempt`] gives it back.
fn reserve_attempt(state: &AppState, key: &str) -> Option<Instant> {
    let mut m = state
        .login_failures
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let v = m.entry(key.to_string()).or_default();
    v.retain(|t| t.elapsed() < FAILED_LOGIN_WINDOW);
    if v.len() >= MAX_FAILED_LOGINS {
        return None;
    }
    let at = Instant::now();
    v.push(at);
    Some(at)
}

fn release_attempt(state: &AppState, key: &str, at: Instant) {
    let mut m = state
        .login_failures
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(v) = m.get_mut(key) {
        if let Some(i) = v.iter().position(|t| *t == at) {
            v.remove(i);
        }
    }
}

fn record_failure(state: &AppState, key: &str) {
    state
        .login_failures
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key.to_string())
        .or_default()
        .push(Instant::now());
}

/// Failure-limit key for an account, whatever was typed to reach it (email or username).
fn account_key(id: Uuid) -> String {
    format!("acct:{id}")
}

/// Same message whether the account exists or not.
fn too_many_signins() -> AppError {
    AppError::new(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limited",
        "Too many sign-in attempts. Wait 15 minutes and try again.",
    )
}

/// Per-account limit for the second sign-in step (2FA): wrong codes count against the
/// same 10-per-15-minutes budget as wrong passwords.
pub fn account_locked(state: &AppState, user: Uuid) -> ApiResult<()> {
    if too_many_failures(state, &account_key(user)) {
        return Err(too_many_signins());
    }
    Ok(())
}

/// Records a failed second step (wrong 2FA code) against the account. Request
/// handlers use [`account_failed`], which also acts on the lock.
pub fn record_account_failure(state: &AppState, user: Uuid) {
    record_failure(state, &account_key(user));
}

/// [`record_account_failure`], then [`end_hq_if_locked`].
pub async fn account_failed(state: &AppState, user: Uuid) -> ApiResult<()> {
    record_account_failure(state, user);
    end_hq_if_locked(state, user).await
}

/// An account that has reached its failure limit loses its HQ sessions, Wall
/// sessions and half-finished HQ sign-ins.
async fn end_hq_if_locked(state: &AppState, user: Uuid) -> ApiResult<()> {
    if too_many_failures(state, &account_key(user)) {
        crate::hq::revoke_user(state, user).await?;
    }
    Ok(())
}

/// Email-or-username + password check with a per-account failure limit (10 per 15 min),
/// counted both on what was typed and on the account it matched, so switching between
/// email and username doesn't reset it. Used by web, app (device) and form sign-in.
pub async fn check_login(state: &AppState, email: &str, password: &str) -> ApiResult<User> {
    let login = email.trim().to_lowercase();
    // longer than any email or handle; don't keep huge keys in the limiter
    if login.len() > 254 {
        return Err(bad_credentials());
    }
    let key = format!("login:{login}");
    if too_many_failures(state, &key) {
        return Err(too_many_signins());
    }
    let row: Option<(Uuid, String, String, String, String, bool, bool, bool)> = sqlx::query_as(
        "SELECT id, email, handle, display_name, password_hash, banned_at IS NOT NULL, age_review_at IS NOT NULL,
                (suspended_at IS NOT NULL AND (suspended_until IS NULL OR suspended_until > now()))
         FROM users
         WHERE ((lower(email) = $1 AND email <> '') OR lower(handle) = $1) AND deleted_at IS NULL
         ORDER BY (lower(handle) = $1) DESC LIMIT 1",
    )
    .bind(&login)
    .fetch_optional(&state.db)
    .await?;
    let pw = password.to_string();
    let (user, hash, banned, paused, suspended) = match row {
        Some((id, email, handle, display_name, hash, banned, paused, suspended)) => (
            Some(User {
                id,
                email,
                handle,
                display_name,
            }),
            hash,
            banned,
            paused,
            suspended,
        ),
        None => (None, dummy_hash().to_string(), false, false, false),
    };
    let typed = reserve_attempt(state, &key).ok_or_else(too_many_signins)?;
    let account = match &user {
        Some(u) => {
            let k = account_key(u.id);
            let Some(at) = reserve_attempt(state, &k) else {
                release_attempt(state, &key, typed);
                return Err(too_many_signins());
            };
            Some((k, at))
        }
        None => None,
    };
    // Argon2 is CPU-heavy: keep it off the async workers.
    let ok = tokio::task::spawn_blocking(move || verify_password(&pw, &hash))
        .await
        .map_err(AppError::internal)?;
    if ok && user.is_some() {
        release_attempt(state, &key, typed);
        if let Some((k, at)) = &account {
            release_attempt(state, k, *at);
        }
    } else if let Some(u) = &user {
        end_hq_if_locked(state, u.id).await?;
    }
    match (user, ok) {
        (Some(_), true) if banned => Err(AppError::new(
            StatusCode::FORBIDDEN,
            "account_banned",
            "This account has been suspended.",
        )),
        (Some(_), true) if suspended => Err(AppError::new(
            StatusCode::FORBIDDEN,
            "account_suspended",
            "This account is suspended.",
        )),
        (Some(_), true) if paused => Err(account_paused()),
        (Some(u), true) => {
            crate::hq::lift_if_expired(state, u.id).await?;
            Ok(u)
        }
        // the reserved slots stay used
        _ => Err(bad_credentials()),
    }
}

fn bad_credentials() -> AppError {
    AppError::new(
        StatusCode::UNAUTHORIZED,
        "bad_credentials",
        "Wrong username or password.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_roundtrip() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery", &h));
        assert!(!verify_password("wrong", &h));
        assert!(!verify_password("x", "not a hash"));
    }

    #[test]
    fn tokens_are_random_and_hashed() {
        let (a, ha) = new_token();
        let (b, _) = new_token();
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
        assert_eq!(ha, hash_token(&a));
        assert_eq!(ha.len(), 32);
    }

    #[test]
    fn user_codes() {
        let c = new_user_code();
        assert_eq!(c.len(), 9);
        assert_eq!(&c[4..5], "-");
        assert_eq!(normalize_user_code(" bcdf ghjk "), "BCDF-GHJK");
        assert_eq!(normalize_user_code("bcdf-ghjk"), "BCDF-GHJK");
    }

    #[test]
    fn user_codes_use_the_whole_alphabet_evenly() {
        let mut seen = std::collections::HashMap::new();
        for _ in 0..20_000 {
            for c in new_user_code().chars().filter(|c| *c != '-') {
                *seen.entry(c).or_insert(0u32) += 1;
            }
        }
        assert_eq!(seen.len(), 28);
        assert!(seen
            .keys()
            .all(|c| "BCDFGHJKLMNPQRSTVWXZ23456789".contains(*c)));
        // 160,000 symbols: about 5,714 each, give or take far less than 10%
        assert!(
            seen.values().all(|n| (5_143..=6_286).contains(n)),
            "{seen:?}"
        );
    }

    #[test]
    fn long_passwords_are_refused_before_hashing() {
        let longest = "é".repeat(128);
        assert!(verify_password(&longest, &hash_password(&longest).unwrap()));
        // even against its own hash
        let over = "é".repeat(129);
        assert!(!verify_password(&over, &hash_password(&over).unwrap()));
    }

    #[test]
    fn signup_validation() {
        assert!(validate_signup("a@b.co", "0123456789", "Lucrona").is_ok());
        assert_eq!(
            validate_signup("nope", "0123456789", "abc")
                .unwrap_err()
                .code,
            "invalid_email"
        );
        assert_eq!(
            validate_signup("a@b.co", "short", "abc").unwrap_err().code,
            "weak_password"
        );
        assert_eq!(
            validate_signup("a@b.co", "0123456789", "a b")
                .unwrap_err()
                .code,
            "invalid_handle"
        );
        assert_eq!(
            validate_signup("a@b.co", "0123456789", "ab")
                .unwrap_err()
                .code,
            "invalid_handle"
        );
    }
}
