//! Account pages of the website v2: email verification, profile fields and gaming rig,
//! signed-in sessions (Security tab), played games (hide / reset hours), notification
//! preferences, and purging accounts whose 7-day deletion grace period is over.

use crate::auth::{self, AuthUser, User};
use crate::error::{ApiResult, AppError};
use crate::{api, avatars, mailer, mfa, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Html;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Map, Value};
use uuid::Uuid;

const MINUTE: std::time::Duration = std::time::Duration::from_secs(60);
pub const RIG_FIELDS: &[&str] = &[
    "manufacturer",
    "cpu",
    "gpu",
    "memory",
    "storage",
    "motherboard",
    "monitor",
    "monitor2",
    "headset",
    "microphone",
    "keyboard",
    "mouse",
    "mousepad",
    "controller",
    "chair",
    "case",
    "os",
    "other",
];
pub const GAMING_STYLES: &[&str] = &[
    "Casual",
    "Weekend warrior",
    "Competitive",
    "Completionist",
    "MMO addict",
    "Sniper only",
    "Support main",
    "Speedrunner",
    "Explorer",
    "Clueless",
];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/verify", post(verify_email))
        .route("/api/v1/me/verify/resend", post(resend))
        .route("/api/v1/auth/forgot", post(forgot))
        .route("/api/v1/auth/reset", post(reset_password))
        .route("/api/v1/me/profile", post(save_profile))
        .route("/api/v1/me/spotify", post(save_spotify))
        .route("/api/v1/me/sessions", get(sessions))
        .route("/api/v1/me/sessions/{id}", delete(revoke_session))
        .route("/api/v1/me/sessions/revoke_all", post(revoke_all))
        .route("/api/v1/me/games", get(my_games))
        .route("/api/v1/me/games/hide", post(hide_game))
        .route("/api/v1/me/games/reset", post(reset_game))
        .route("/api/v1/me/notifications", post(save_notifications))
        .route("/api/v1/me/timezone", post(save_timezone))
        .route("/api/v1/me/mfa", get(mfa_status))
        .route("/api/v1/notify/off", get(notify_off))
}

// ------------------------------------------------------------------ /me extras

pub async fn me_extra(st: &AppState, uid: Uuid) -> ApiResult<Value> {
    let (
        kind,
        hash,
        preset,
        about,
        location,
        style,
        rig,
        public,
        show_friends,
        prefs,
        delete_after,
        created,
        privacy,
    ): (
        Option<String>,
        Option<String>,
        Option<i16>,
        Option<String>,
        Option<String>,
        Option<String>,
        Value,
        bool,
        bool,
        Value,
        Option<DateTime<Utc>>,
        DateTime<Utc>,
        Value,
    ) = sqlx::query_as(
        "SELECT avatar_kind, avatar_hash, avatar_preset, about, location, gaming_style, rig,
                public_profile, show_friends, notify_prefs, delete_after, created_at, privacy
         FROM users WHERE id = $1",
    )
    .bind(uid)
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
    .bind(uid)
    .fetch_one(&st.db)
    .await?;
    let (spotify_url, show_spotify_status): (Option<String>, bool) =
        sqlx::query_as("SELECT spotify_url, show_spotify_status FROM users WHERE id = $1")
            .bind(uid)
            .fetch_one(&st.db)
            .await?;
    let (show_adult_games, show_adult_publicly): (bool, bool) =
        sqlx::query_as("SELECT show_adult_games, show_adult_publicly FROM users WHERE id = $1")
            .bind(uid)
            .fetch_one(&st.db)
            .await?;
    let minor = is_minor(st, uid).await?;
    // only known adults (18+ with a date of birth on file) get the 18+ switches
    let adult_ok = crate::game_flags::is_known_adult(st, uid).await?;
    Ok(json!({
        // the 18+ switches: both off until turned on, and never on for under-18s or
        // accounts with no date of birth
        "adult_settings": adult_ok,
        "show_adult_games": show_adult_games && adult_ok,
        "show_adult_publicly": show_adult_publicly && adult_ok,
        "avatar": avatars::avatar_json(uid, kind.as_deref(), hash.as_deref(), preset),
        "about": about, "location": location, "gaming_style": style, "rig": rig,
        "favorite_genres": favorite_genres, "usually_on": usually_on,
        "voice_chat": voice_chat, "gaming_region": gaming_region,
        "spotify_url": spotify_url, "show_spotify_status": show_spotify_status,
        "public_profile": public, "show_friends": show_friends,
        "is_minor": minor,
        "privacy": privacy_view(&privacy),
        "site_url": st.cfg.site_url.trim_end_matches('/'),
        "notify_prefs": notify_defaults(&prefs),
        "delete_after": delete_after, "created_at": created,
        "mfa": mfa::status(st, uid).await?,
        "details": details_json(st, uid).await?,
        "mail_live": mailer::live(st),
        // Settings > Account > Timezone: an IANA name, or null = automatic (the browser's)
        "timezone": crate::week::saved_zone(st, uid).await,
        "avatar_upload_allowed": avatars::upload_block_reason(st, uid).await?.is_none(),
        "avatar_upload_block": avatars::upload_block_reason(st, uid).await?,
        "has_wow": has_wow(st, uid).await?,
    }))
}

/// True when this account has any WoW time: a character, an import, or a tracked session.
async fn has_wow(st: &AppState, uid: Uuid) -> ApiResult<bool> {
    let on: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM wow_characters WHERE user_id = $1)
         OR EXISTS(SELECT 1 FROM user_game_stats WHERE user_id = $1
                    AND game_id IN ('wow', 'wow_forever') AND display_min > 0)
         OR EXISTS(SELECT 1 FROM sessions WHERE user_id = $1
                    AND game_id IN ('wow', 'wow_forever'))",
    )
    .bind(uid)
    .fetch_one(&st.db)
    .await?;
    Ok(on)
}

fn notify_defaults(p: &Value) -> Value {
    let b = |k: &str, d: bool| p.get(k).and_then(Value::as_bool).unwrap_or(d);
    json!({
        "signin_email": b("signin_email", true),
        "friend_request_email": b("friend_request_email", true),
        "news_email": b("news_email", false),
        "friend_request_client": b("friend_request_client", true),
        "friend_online_client": b("friend_online_client", true),
    })
}

// ------------------------------------------------------------------ email verification

pub async fn send_verification(st: &AppState, user: &User) -> ApiResult<()> {
    if user.email.trim().is_empty() {
        return Ok(());
    }
    let (token, hash) = auth::new_token();
    sqlx::query(
        "INSERT INTO email_tokens(token_hash, user_id, purpose, email, expires_at)
         VALUES($1, $2, 'verify', $3, now() + interval '3 days')",
    )
    .bind(hash)
    .bind(user.id)
    .bind(&user.email)
    .execute(&st.db)
    .await?;
    mailer::send_email(
        st,
        &user.email,
        &crate::emails::confirm(
            &user.display_name,
            &format!("{}/verify?token={token}", st.cfg.site_url),
        ),
    );
    Ok(())
}

/// Welcome email, once per account (claimed atomically via `welcome_sent_at`). Errors are
/// logged and never fail the confirmation.
async fn send_welcome(st: &AppState, uid: Uuid) {
    let row: Result<Option<(String, String, String)>, _> = sqlx::query_as(
        "UPDATE users SET welcome_sent_at = now()
         WHERE id = $1 AND welcome_sent_at IS NULL AND email_verified AND deleted_at IS NULL
         RETURNING email, display_name, handle",
    )
    .bind(uid)
    .fetch_optional(&st.db)
    .await;
    match row {
        Ok(Some((email, name, handle))) => {
            mailer::send_email(st, &email, &crate::emails::welcome(&name, &handle));
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(user = %uid, error = %e, "welcome email: claim failed; skipped"),
    }
}

#[derive(Deserialize)]
struct TokenReq {
    token: String,
}

async fn verify_email(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(r): Json<TokenReq>,
) -> ApiResult<Json<Value>> {
    api::login_limit(&st, &headers)?;
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "UPDATE email_tokens SET used_at = now()
         WHERE token_hash = $1 AND purpose = 'verify' AND used_at IS NULL AND expires_at > now()
         RETURNING user_id, email",
    )
    .bind(auth::hash_token(r.token.trim()))
    .fetch_optional(&st.db)
    .await?;
    let Some((uid, email)) = row else {
        return Err(AppError::bad_request(
            "bad_token",
            "That link has expired or was already used. Send a new one from Settings.",
        ));
    };
    // Only if the account still has that address.
    let n = sqlx::query(
        "UPDATE users SET email_verified = true WHERE id = $1 AND lower(email) = lower($2)",
    )
    .bind(uid)
    .bind(&email)
    .execute(&st.db)
    .await?
    .rows_affected();
    if n == 1 {
        send_welcome(&st, uid).await;
    }
    Ok(Json(json!({ "verified": n == 1 })))
}

async fn resend(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    st.rate_limit(format!("verify:{}", a.user.id), 3, 60 * MINUTE)?;
    let verified: bool = sqlx::query_scalar("SELECT email_verified FROM users WHERE id = $1")
        .bind(a.user.id)
        .fetch_one(&st.db)
        .await?;
    if !verified {
        send_verification(&st, &a.user).await?;
    }
    Ok(Json(
        json!({ "sent": !verified && !a.user.email.is_empty(), "mail_live": mailer::live(&st) }),
    ))
}

// ------------------------------------------------------------------ forgot password

/// Email a one-hour password reset link (also used by Admin > Users).
pub async fn send_reset(st: &AppState, u: &User) -> ApiResult<()> {
    let (token, hash) = auth::new_token();
    sqlx::query(
        "INSERT INTO email_tokens(token_hash, user_id, purpose, email, expires_at)
         VALUES($1, $2, 'reset', $3, now() + interval '1 hour')",
    )
    .bind(hash)
    .bind(u.id)
    .bind(&u.email)
    .execute(&st.db)
    .await?;
    mailer::send_email(
        st,
        &u.email,
        &crate::emails::reset(
            &u.display_name,
            &format!("{}/reset?token={token}", st.cfg.site_url),
        ),
    );
    Ok(())
}

#[derive(Deserialize)]
struct ForgotReq {
    email: String,
    #[serde(default)]
    turnstile: Option<String>,
}

/// Always answers the same (no account enumeration). Sends a reset link to accounts with
/// that email; while mail is off the link is only logged.
async fn forgot(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(r): Json<ForgotReq>,
) -> ApiResult<Json<Value>> {
    api::login_limit(&st, &headers)?;
    crate::turnstile::check(&st, &headers, r.turnstile.as_deref()).await?;
    let email = r.email.trim().to_lowercase();
    // no account has a longer address; don't keep huge keys in the limiter
    if email.len() > 254 {
        return Ok(Json(json!({ "ok": true, "mail_live": mailer::live(&st) })));
    }
    st.rate_limit(format!("forgot:{email}"), 3, 60 * MINUTE)?;
    let user: Option<User> = sqlx::query_as(
        "SELECT id, email, handle, display_name FROM users
         WHERE lower(email) = $1 AND email <> '' AND deleted_at IS NULL AND banned_at IS NULL AND NOT (suspended_at IS NOT NULL AND (suspended_until IS NULL OR suspended_until > now()))",
    )
    .bind(&email)
    .fetch_optional(&st.db)
    .await?;
    if let Some(u) = user {
        send_reset(&st, &u).await?;
    }
    Ok(Json(json!({ "ok": true, "mail_live": mailer::live(&st) })))
}

#[derive(Deserialize)]
struct ResetReq2 {
    token: String,
    password: String,
}

async fn reset_password(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(r): Json<ResetReq2>,
) -> ApiResult<Json<Value>> {
    api::login_limit(&st, &headers)?;
    let n = r.password.chars().count();
    if !(10..=128).contains(&n) {
        return Err(AppError::bad_request(
            "weak_password",
            "Use a password of at least 10 characters.",
        ));
    }
    let uid: Option<Uuid> = sqlx::query_scalar(
        "UPDATE email_tokens t SET used_at = now()
         WHERE t.token_hash = $1 AND t.purpose = 'reset' AND t.used_at IS NULL AND t.expires_at > now()
           AND EXISTS (SELECT 1 FROM users u WHERE u.id = t.user_id AND lower(u.email) = lower(t.email))
         RETURNING t.user_id",
    )
    .bind(auth::hash_token(r.token.trim()))
    .fetch_optional(&st.db)
    .await?;
    let Some(uid) = uid else {
        return Err(AppError::bad_request(
            "bad_token",
            "That reset link has expired or was already used.",
        ));
    };
    let pw = r.password.clone();
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&pw))
        .await
        .map_err(AppError::internal)??;
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
        .bind(uid)
        .bind(hash)
        .execute(&st.db)
        .await?;
    sqlx::query(
        "UPDATE auth_tokens SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(uid)
    .execute(&st.db)
    .await?;
    auth::revoke_pending(&st, uid).await?;
    st.hub.kick_revoked(&st.db, uid).await;
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------------------------ profile fields

#[derive(Deserialize)]
struct ProfileReq {
    about: Option<String>,
    location: Option<String>,
    gaming_style: Option<String>,
    rig: Option<Map<String, Value>>,
    // Absent = unchanged; "" or null = cleared.
    real_name: Option<Value>,
    gender: Option<Value>,
    birth_date: Option<Value>,
    country: Option<Value>,
    // Absent = unchanged; "" or null = cleared.
    #[serde(default, deserialize_with = "present")]
    favorite_genres: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    usually_on: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    voice_chat: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    gaming_region: Option<Value>,
}

// Keep JSON null distinct from an omitted field so `null` can clear a preference.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn clean(s: Option<String>, max: usize) -> Option<String> {
    s.map(|v| {
        v.chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(max)
            .collect::<String>()
            .trim()
            .to_string()
    })
    .filter(|v| !v.is_empty())
}

/// Characters that draw nothing or reorder text: zero-width, bidi controls, soft hyphen,
/// word joiner, BOM, invisible fillers and tag characters.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{17b4}'
            | '\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

/// Glyphs that take space in the string but draw nothing on their own.
fn is_blank_glyph(c: char) -> bool {
    matches!(c, '\u{2800}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

/// The rig keys a save mentions, and the values to store for them. A key that isn't sent is
/// left as stored, so clients that don't know a newer field can't wipe it. A key sent empty
/// (or not as text) is in the first list only, which clears it.
fn rig_changes(sent: Option<&Map<String, Value>>) -> (Vec<String>, Map<String, Value>) {
    let mut keys = Vec::new();
    let mut values = Map::new();
    let Some(m) = sent else {
        return (keys, values);
    };
    for k in RIG_FIELDS {
        let Some(v) = m.get(*k) else {
            continue;
        };
        keys.push(k.to_string());
        let text = v
            .as_str()
            .map(|v| v.chars().filter(|c| !is_invisible(*c)).collect::<String>());
        if let Some(v) = clean(text, 60) {
            // A value made only of blank glyphs (Braille blank, variation selectors)
            // draws nothing, so treat it as empty and clear the field.
            if v.chars().any(|c| !c.is_whitespace() && !is_blank_glyph(c)) {
                values.insert(k.to_string(), json!(v));
            }
        }
    }
    (keys, values)
}

async fn save_profile(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Json(r): Json<ProfileReq>,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    st.rate_limit(format!("profile-save:{}", a.user.id), 30, 15 * MINUTE)?;
    let style = clean(r.gaming_style, 30);
    if let Some(s) = &style {
        if !GAMING_STYLES.contains(&s.as_str()) {
            return Err(AppError::bad_request(
                "invalid_style",
                "Pick a gaming style from the list.",
            ));
        }
    }
    let (rig_keys, rig_values) = rig_changes(r.rig.as_ref());
    // The rig is merged inside the UPDATE, so concurrent saves can't undo each other's keys.
    sqlx::query(
        "UPDATE users SET about = $2, location = $3, gaming_style = $4,
                rig = (rig - $5::text[]) || $6 WHERE id = $1",
    )
    .bind(a.user.id)
    .bind(clean(r.about, 300))
    .bind(clean(r.location, 40))
    .bind(&style)
    .bind(&rig_keys)
    .bind(Value::Object(rig_values))
    .execute(&st.db)
    .await?;
    let txt = |v: &Value| v.as_str().map(String::from);
    if let Some(v) = &r.real_name {
        sqlx::query("UPDATE users SET real_name = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(clean(txt(v), 40))
            .execute(&st.db)
            .await?;
    }
    if let Some(v) = &r.gender {
        sqlx::query("UPDATE users SET gender = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(clean(txt(v), 20))
            .execute(&st.db)
            .await?;
    }
    if let Some(v) = &r.country {
        let c = clean(txt(v), 2).map(|c| c.to_ascii_uppercase());
        if c.as_ref()
            .is_some_and(|c| c.len() != 2 || !c.chars().all(|x| x.is_ascii_uppercase()))
        {
            return Err(AppError::bad_request(
                "invalid_country",
                "Pick a country from the list.",
            ));
        }
        sqlx::query("UPDATE users SET country = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(c)
            .execute(&st.db)
            .await?;
    }
    let save_pref =
        |raw: &Value, max: usize, too_long: &'static str| -> ApiResult<Option<String>> {
            let s = raw.as_str().unwrap_or("").trim();
            if s.chars().count() > max {
                return Err(AppError::bad_request("too_long", too_long));
            }
            Ok(clean(Some(s.to_string()), max))
        };
    if let Some(v) = &r.favorite_genres {
        let g = save_pref(v, 80, "Genres can be up to 80 characters.")?;
        sqlx::query("UPDATE users SET favorite_genres = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(g)
            .execute(&st.db)
            .await?;
    }
    if let Some(v) = &r.usually_on {
        let g = save_pref(v, 40, "Usually on can be up to 40 characters.")?;
        sqlx::query("UPDATE users SET usually_on = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(g)
            .execute(&st.db)
            .await?;
    }
    if let Some(v) = &r.voice_chat {
        let g = save_pref(v, 40, "Voice chat can be up to 40 characters.")?;
        sqlx::query("UPDATE users SET voice_chat = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(g)
            .execute(&st.db)
            .await?;
    }
    if let Some(v) = &r.gaming_region {
        let g = save_pref(v, 24, "Region can be up to 24 characters.")?;
        sqlx::query("UPDATE users SET gaming_region = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(g)
            .execute(&st.db)
            .await?;
    }
    if let Some(v) = &r.birth_date {
        let existing: Option<chrono::NaiveDate> =
            sqlx::query_scalar("SELECT birth_date FROM users WHERE id = $1")
                .bind(a.user.id)
                .fetch_one(&st.db)
                .await?;
        if existing.is_some() {
            return Err(AppError::bad_request(
                "dob_locked",
                "Your date of birth can't be changed here. Email support@playfraglink.com if it needs a correction.",
            ));
        }
        let check_date = || AppError::bad_request("invalid_birth_date", "Please check the date.");
        let s = clean(txt(v), 10).ok_or_else(check_date)?;
        let d = chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(|_| check_date())?;
        let Some(age) = age_on(d, auth::today_aedt()).filter(|a| *a <= 120) else {
            return Err(check_date());
        };
        if age < 13 {
            // Never stored. Pause the account for staff to look at (Admin > Users).
            pause_for_age_review(&st, a.user.id).await?;
            return Err(auth::account_paused());
        }
        sqlx::query(
            "UPDATE users SET birth_date = $2, age_confirmed_at = coalesce(age_confirmed_at, now()) WHERE id = $1",
        )
        .bind(a.user.id)
        .bind(d)
        .execute(&st.db)
        .await?;
        if age < 18 {
            set_minor(&st, a.user.id, true).await?;
        }
    }
    me_extra(&st, a.user.id).await.map(Json)
}

#[derive(Deserialize)]
struct SpotifyReq {
    url: Option<String>,
    show_spotify_status: Option<bool>,
}

/// Accept a Spotify username or an `open.spotify.com/user/...` profile link.
pub fn normalize_spotify(raw: &str) -> Result<Option<String>, AppError> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let user = if let Some(rest) = s
        .strip_prefix("https://open.spotify.com/user/")
        .or_else(|| s.strip_prefix("http://open.spotify.com/user/"))
        .or_else(|| s.strip_prefix("open.spotify.com/user/"))
    {
        rest.split(['?', '/', '#']).next().unwrap_or("").to_string()
    } else if s.contains("://") || s.contains('/') {
        return Err(AppError::bad_request(
            "invalid_spotify",
            "Use a Spotify username or an open.spotify.com/user/… link.",
        ));
    } else {
        s.to_string()
    };
    let ok = !user.is_empty()
        && user.len() <= 64
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !ok {
        return Err(AppError::bad_request(
            "invalid_spotify",
            "Use a Spotify username or an open.spotify.com/user/… link.",
        ));
    }
    Ok(Some(format!("https://open.spotify.com/user/{user}")))
}

async fn save_spotify(
    State(st): State<AppState>,
    a: AuthUser,
    headers: HeaderMap,
    Json(r): Json<SpotifyReq>,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    if let Some(url) = r.url {
        let stored = normalize_spotify(&url)?;
        sqlx::query("UPDATE users SET spotify_url = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(stored)
            .execute(&st.db)
            .await?;
    }
    if let Some(show) = r.show_spotify_status {
        sqlx::query("UPDATE users SET show_spotify_status = $2 WHERE id = $1")
            .bind(a.user.id)
            .bind(show)
            .execute(&st.db)
            .await?;
    }
    me_extra(&st, a.user.id).await.map(Json)
}

// ------------------------------------------------------------------ age

/// Whole years from `birth` to `today`; None for a date in the future.
pub fn age_on(birth: chrono::NaiveDate, today: chrono::NaiveDate) -> Option<i32> {
    use chrono::Datelike;
    if birth > today {
        return None;
    }
    Some(
        today.year()
            - birth.year()
            - i32::from((today.month(), today.day()) < (birth.month(), birth.day())),
    )
}

pub async fn is_minor(st: &AppState, uid: Uuid) -> ApiResult<bool> {
    refresh_minor_from_dob(st, uid).await?;
    Ok(
        sqlx::query_scalar("SELECT is_minor FROM users WHERE id = $1")
            .bind(uid)
            .fetch_one(&st.db)
            .await?,
    )
}

/// When a stored DOB means they've turned 18, clear is_minor but keep the profile private.
/// When DOB shows 13–17, ensure is_minor and start private (they can go public themselves).
pub async fn refresh_minor_from_dob(st: &AppState, uid: Uuid) -> ApiResult<()> {
    let row: Option<(bool, Option<chrono::NaiveDate>)> =
        sqlx::query_as("SELECT is_minor, birth_date FROM users WHERE id = $1")
            .bind(uid)
            .fetch_optional(&st.db)
            .await?;
    let Some((was_minor, Some(birth))) = row else {
        return Ok(());
    };
    let Some(age) = age_on(birth, auth::today_aedt()) else {
        return Ok(());
    };
    if age >= 18 && was_minor {
        // Clear minor flag only; never flip the profile to public.
        sqlx::query(
            "UPDATE users SET is_minor = false, minor_set_at = now() WHERE id = $1 AND is_minor",
        )
        .bind(uid)
        .execute(&st.db)
        .await?;
    } else if (13..18).contains(&age) && !was_minor {
        set_minor(st, uid, true).await?;
    }
    Ok(())
}

/// Daily job: refresh is_minor for everyone with a DOB (turning 18 keeps profile private).
pub async fn refresh_all_minors(st: &AppState) -> ApiResult<u64> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM users WHERE birth_date IS NOT NULL AND deleted_at IS NULL",
    )
    .fetch_all(&st.db)
    .await?;
    for id in &ids {
        refresh_minor_from_dob(st, *id).await?;
    }
    Ok(ids.len() as u64)
}

/// Becoming under-18: force private (default). They can switch to public themselves later.
async fn set_minor(st: &AppState, uid: Uuid, minor: bool) -> ApiResult<()> {
    sqlx::query(
        "UPDATE users SET is_minor = $2, minor_set_at = now(),
                public_profile = CASE WHEN $2 THEN false ELSE public_profile END,
                show_adult_games = show_adult_games AND NOT $2,
                show_adult_publicly = show_adult_publicly AND NOT $2
         WHERE id = $1 AND is_minor <> $2",
    )
    .bind(uid)
    .bind(minor)
    .execute(&st.db)
    .await?;
    crate::home::invalidate_public(st);
    if minor {
        if let Some(h) = sqlx::query_scalar::<_, String>("SELECT handle FROM users WHERE id = $1")
            .bind(uid)
            .fetch_optional(&st.db)
            .await?
        {
            crate::sig::forget(&h);
        }
    }
    Ok(())
}

/// A birthday under 13 was entered: sign the account out everywhere and block sign-in until
/// staff clear it. Nothing is deleted automatically.
pub async fn pause_for_age_review(st: &AppState, uid: Uuid) -> ApiResult<()> {
    sqlx::query("UPDATE users SET age_review_at = now() WHERE id = $1 AND age_review_at IS NULL")
        .bind(uid)
        .execute(&st.db)
        .await?;
    crate::home::invalidate_public(st);
    sqlx::query(
        "UPDATE auth_tokens SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(uid)
    .execute(&st.db)
    .await?;
    // also drops HQ sessions, two-step tickets, pairing codes and reset links
    crate::auth::revoke_pending(st, uid).await?;
    st.hub.kick(uid);
    tracing::warn!(user = %uid, "account paused for an age review");
    Ok(())
}

// ------------------------------------------------------------------ sessions

fn mask_ip(ip: &str) -> String {
    if let Ok(std::net::IpAddr::V4(v)) = ip.parse::<std::net::IpAddr>() {
        let o = v.octets();
        return format!("{}.{}.x.x", o[0], o[1]);
    }
    ip.split(':').take(3).collect::<Vec<_>>().join(":") + ":…"
}

async fn sessions(State(st): State<AppState>, a: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(Uuid, String, Option<String>, DateTime<Utc>, DateTime<Utc>, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT id, kind, device_name, created_at, last_used_at, ip, user_agent, location FROM auth_tokens
             WHERE user_id = $1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > now())
             ORDER BY last_used_at DESC LIMIT 100",
        )
        .bind(a.user.id)
        .fetch_all(&st.db)
        .await?;
    let list: Vec<Value> = rows
        .into_iter()
        .map(|(id, kind, name, created, used, ip, ua, loc)| {
            let device = if kind == "device" {
                name.unwrap_or_else(|| "Fraglink desktop".into())
            } else {
                crate::geo::describe_ua(ua.as_deref().unwrap_or(""))
            };
            json!({
                "id": id, "kind": kind, "device": device, "created_at": created, "last_used_at": used,
                "ip": ip.as_deref().map(mask_ip), "location": loc, "current": id == a.token_id,
            })
        })
        .collect();
    Ok(Json(json!({ "sessions": list })))
}

async fn revoke_session(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, HeaderMap)> {
    api::check_origin(&a, &headers, &st)?;
    let n = sqlx::query(
        "UPDATE auth_tokens SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
    )
    .bind(id)
    .bind(a.user.id)
    .execute(&st.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(AppError::not_found());
    }
    st.hub.kick_revoked(&st.db, a.user.id).await;
    let mut cookies = HeaderMap::new();
    if a.via_cookie && id == a.token_id {
        crate::web::clear_session_cookies(&mut cookies, &st);
    }
    Ok((StatusCode::NO_CONTENT, cookies))
}

#[derive(Deserialize, Default)]
struct RevokeAllReq {
    #[serde(default)]
    include_current: bool,
}

/// "Log out of all devices": every web session and desktop app, except this one unless asked.
async fn revoke_all(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    body: Option<Json<RevokeAllReq>>,
) -> ApiResult<(HeaderMap, Json<Value>)> {
    api::check_origin(&a, &headers, &st)?;
    let all = body.map(|b| b.0.include_current).unwrap_or(false);
    let n = sqlx::query(
        "UPDATE auth_tokens SET revoked_at = now()
         WHERE user_id = $1 AND revoked_at IS NULL AND ($3 OR id <> $2)",
    )
    .bind(a.user.id)
    .bind(a.token_id)
    .bind(all)
    .execute(&st.db)
    .await?
    .rows_affected();
    auth::revoke_pending(&st, a.user.id).await?;
    st.hub.kick_revoked(&st.db, a.user.id).await;
    let mut cookies = HeaderMap::new();
    if a.via_cookie && all {
        crate::web::clear_session_cookies(&mut cookies, &st);
    }
    Ok((cookies, Json(json!({ "revoked": n }))))
}

// ------------------------------------------------------------------ played games

pub async fn hidden_games(st: &AppState, uid: Uuid) -> ApiResult<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT game_id FROM hidden_games WHERE user_id = $1")
            .bind(uid)
            .fetch_all(&st.db)
            .await?,
    )
}

async fn my_games(
    State(st): State<AppState>,
    a: AuthUser,
    axum::extract::Query(pq): axum::extract::Query<crate::paging::PageQuery>,
    axum::extract::Query(wq): axum::extract::Query<crate::home::WeekQuery>,
) -> ApiResult<Json<Value>> {
    // "this week" per game: tracked only, the home page's week in your zone
    let tz = crate::week::zone(&st, Some(a.user.id), wq.tz.as_deref()).await;
    let rows = api::game_stats(&st, a.user.id, &tz).await?;
    let hidden = hidden_games(&st, a.user.id).await?;
    let ids: Vec<String> = rows.iter().map(|r| r.game_id.clone()).collect();
    let named = crate::names::public_names(&st, &ids).await?;
    let own = crate::presence::own_names_for(&st, a.user.id, &ids).await?;
    let games: Vec<Value> = rows
        .into_iter()
        .filter(|g| g.display_min > 0 || g.minutes_7d > 0)
        .map(|g| {
            json!({
                "game_id": g.game_id, "name": named.get(&g.game_id).or_else(|| own.get(&g.game_id)).cloned().unwrap_or(g.name),
                "total_min": g.display_min, "minutes_7d": g.minutes_7d, "tenths_7d": g.tenths_7d, "last_played_at": g.last_played_at,
                "hidden": hidden.contains(&g.game_id),
            })
        })
        .collect();
    // Paging is opt-in (limit given); without it the whole list comes back as before.
    if pq.limit.is_none() && pq.q.is_none() {
        return Ok(Json(json!({ "games": games })));
    }
    let all = games.len();
    let hidden_n = games.iter().filter(|g| g["hidden"] == true).count();
    let mut games: Vec<Value> = games
        .into_iter()
        .filter(|g| match pq.show.as_deref() {
            Some("hidden") => g["hidden"] == true,
            Some("shown") => g["hidden"] != true,
            _ => true,
        })
        .collect();
    crate::paging::sort_games(&mut games, pq.sort.as_deref(), pq.dir.as_deref());
    let (games, total) =
        crate::paging::page(games, &pq.term(), &["name"], pq.offset(), pq.limit(50));
    Ok(Json(
        json!({ "games": games, "total": total, "all": all, "hidden": hidden_n, "offset": pq.offset() }),
    ))
}

#[derive(Deserialize)]
struct HideReq {
    game_id: String,
    hidden: bool,
}

async fn hide_game(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Json(r): Json<HideReq>,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    let id: String = r.game_id.chars().take(120).collect();
    if r.hidden {
        sqlx::query(
            "INSERT INTO hidden_games(user_id, game_id) VALUES($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(a.user.id)
        .bind(&id)
        .execute(&st.db)
        .await?;
    } else {
        sqlx::query("DELETE FROM hidden_games WHERE user_id = $1 AND game_id = $2")
            .bind(a.user.id)
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    crate::home::invalidate_public(&st);
    crate::presence::push_to_friends(&st, a.user.id, &a.user.handle).await?;
    Ok(Json(json!({ "game_id": id, "hidden": r.hidden })))
}

#[derive(Deserialize)]
struct ResetReq {
    game_id: String,
    password: String,
}

/// Delete every hour recorded for one game (sessions, imported counters, Steam playtime).
async fn reset_game(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Json(r): Json<ResetReq>,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    st.rate_limit(format!("reset:{}", a.user.id), 10, 60 * MINUTE)?;
    api::check_current_password(&st, a.user.id, &r.password).await?;
    let mut tx = st.db.begin().await?;
    let mut n = 0;
    for q in [
        "DELETE FROM sessions WHERE user_id = $1 AND game_id = $2",
        "DELETE FROM hours_entries WHERE user_id = $1 AND game_id = $2",
        "DELETE FROM steam_playtime WHERE user_id = $1 AND game_id = $2",
    ] {
        n += sqlx::query(q)
            .bind(a.user.id)
            .bind(&r.game_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    }
    tx.commit().await?;
    tracing::info!(user = %a.user.id, game = %r.game_id, rows = n, "hours reset by user");
    Ok(Json(json!({ "game_id": r.game_id, "deleted_rows": n })))
}

// ------------------------------------------------------------------ notify off (email one-click)

/// Build a one-click link that turns off one notification preference.
pub async fn notify_off_link(st: &AppState, uid: Uuid, pref: &str) -> ApiResult<String> {
    let (token, hash) = auth::new_token();
    // Store the preference name in the email column (repurposed for notify_off).
    sqlx::query(
        "INSERT INTO email_tokens(token_hash, user_id, purpose, email, expires_at)
         VALUES($1, $2, 'notify_off', $3, now() + interval '30 days')",
    )
    .bind(hash)
    .bind(uid)
    .bind(pref)
    .execute(&st.db)
    .await?;
    Ok(format!(
        "{}/api/v1/notify/off?token={token}",
        st.cfg.site_url.trim_end_matches('/')
    ))
}

#[derive(Deserialize)]
struct NotifyOffQ {
    token: String,
}

async fn notify_off(
    State(st): State<AppState>,
    Query(q): Query<NotifyOffQ>,
) -> ApiResult<Html<String>> {
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "UPDATE email_tokens SET used_at = now()
         WHERE token_hash = $1 AND purpose = 'notify_off' AND used_at IS NULL AND expires_at > now()
         RETURNING user_id, email",
    )
    .bind(auth::hash_token(q.token.trim()))
    .fetch_optional(&st.db)
    .await?;
    let site = st.cfg.site_url.trim_end_matches('/');
    let settings = format!("{site}/settings#notifications");
    let (title, body) = match row {
        Some((uid, _pref)) => {
            sqlx::query("UPDATE users SET notify_prefs = notify_prefs || $2 WHERE id = $1")
                .bind(uid)
                .bind(json!({ "friend_request_email": false }))
                .execute(&st.db)
                .await?;
            (
                "Emails turned off".to_string(),
                format!(
                    "<p>Friend request emails are off for your Fraglink account.</p><p><a href=\"{settings}\">Notification settings</a></p>"
                ),
            )
        }
        None => (
            "Link expired".to_string(),
            format!(
                "<p>That link has already been used or has expired.</p><p><a href=\"{settings}\">Manage notifications</a></p>"
            ),
        ),
    };
    Ok(Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{title} · Fraglink</title>\
<style>body{{font-family:system-ui,sans-serif;background:#0e141b;color:#e8eef5;margin:0;padding:40px 16px}}\
main{{max-width:420px;margin:0 auto;background:#161d27;border:1px solid #2a3544;border-radius:8px;padding:24px}}\
a{{color:#7eb6ff}}h1{{font-size:20px;margin:0 0 12px}}</style></head>\
<body><main><h1>{title}</h1>{body}</main></body></html>"
    )))
}

// ------------------------------------------------------------------ notifications

async fn save_notifications(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Json(r): Json<Map<String, Value>>,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    let mut m = Map::new();
    for k in [
        "signin_email",
        "friend_request_email",
        "news_email",
        "friend_request_client",
        "friend_online_client",
    ] {
        if let Some(b) = r.get(k).and_then(Value::as_bool) {
            m.insert(k.into(), json!(b));
        }
    }
    let v: Value = sqlx::query_scalar(
        "UPDATE users SET notify_prefs = notify_prefs || $2 WHERE id = $1 RETURNING notify_prefs",
    )
    .bind(a.user.id)
    .bind(Value::Object(m))
    .fetch_one(&st.db)
    .await?;
    Ok(Json(notify_defaults(&v)))
}

#[derive(Deserialize)]
struct TimezoneReq {
    /// IANA name ("America/Los_Angeles"); null or "" = automatic (the browser's zone).
    #[serde(default)]
    timezone: Option<String>,
}

/// Settings > Account > Timezone. Saved zones win over the browser's everywhere a week or a
/// time is shown (see [`crate::week::zone`]); null goes back to automatic.
async fn save_timezone(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Json(r): Json<TimezoneReq>,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    let tz = match r
        .timezone
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        None => None,
        Some(t) => Some(crate::week::check_zone(&st, t).await.ok_or_else(|| {
            AppError::bad_request(
                "invalid_timezone",
                "That isn't a time zone we know. Pick one from the list.",
            )
        })?),
    };
    sqlx::query("UPDATE users SET timezone = $2 WHERE id = $1")
        .bind(a.user.id)
        .bind(&tz)
        .execute(&st.db)
        .await?;
    // the signature card shows this week in the owner's zone
    crate::sig::forget(&a.user.handle.to_lowercase());
    Ok(Json(json!({ "timezone": tz })))
}

async fn mfa_status(State(st): State<AppState>, a: AuthUser) -> ApiResult<Json<Value>> {
    mfa::status(&st, a.user.id).await.map(Json)
}

// ------------------------------------------------------------------ deletion purge

/// Delete accounts whose grace period ended (and their avatar files). Returns how many.
pub async fn purge_due(st: &AppState) -> ApiResult<u64> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "DELETE FROM users WHERE delete_after IS NOT NULL AND delete_after < now() RETURNING id",
    )
    .fetch_all(&st.db)
    .await?;
    if !ids.is_empty() {
        crate::home::invalidate_public(st);
    }
    for id in &ids {
        avatars::remove_files(st, *id);
        tracing::info!(user = %id, "account purged after grace period");
    }
    Ok(ids.len() as u64)
}

/// Sign-in records (IP, browser, country) that stopped working are kept this long after
/// they were revoked or expired, then deleted. Privacy Policy: "30 days".
pub const TOKEN_KEEP_DAYS: i32 = 30;
/// App devices nobody used for this long are deleted (that app has to sign in again).
pub const DEVICE_IDLE_DAYS: i32 = 180;

/// Delete old sign-ins: any token revoked or expired more than [`TOKEN_KEEP_DAYS`] ago,
/// and app device tokens unused for [`DEVICE_IDLE_DAYS`]. Returns how many.
pub async fn purge_tokens(st: &AppState) -> ApiResult<u64> {
    let n = sqlx::query(
        "DELETE FROM auth_tokens
         WHERE revoked_at < now() - make_interval(days => $1)
            OR expires_at < now() - make_interval(days => $1)
            OR (kind = 'device' AND last_used_at < now() - make_interval(days => $2))",
    )
    .bind(TOKEN_KEEP_DAYS)
    .bind(DEVICE_IDLE_DAYS)
    .execute(&st.db)
    .await?
    .rows_affected();
    if n > 0 {
        tracing::info!(tokens = n, "old sign-ins purged");
    }
    Ok(n)
}

pub async fn purge_loop(st: AppState) {
    loop {
        if let Err(e) = purge_due(&st).await {
            tracing::warn!("account purge failed: {}", e.message);
            crate::alerts::job_failed("Account purge", &e.message);
        }
        if let Err(e) = purge_tokens(&st).await {
            tracing::warn!("sign-in purge failed: {}", e.message);
            crate::alerts::job_failed("Sign-in purge", &e.message);
        }
        if let Err(e) = crate::hq::purge_sessions(&st).await {
            tracing::warn!("HQ session purge failed: {}", e.message);
            crate::alerts::job_failed("HQ session purge", &e.message);
        }
        if let Err(e) = refresh_all_minors(&st).await {
            tracing::warn!("minor refresh failed: {}", e.message);
            crate::alerts::job_failed("Minor age refresh", &e.message);
        }
        if let Err(e) = crate::hq::lift_expired_suspensions(&st).await {
            tracing::warn!("suspension lift failed: {}", e.message);
            crate::alerts::job_failed("Suspension lift", &e.message);
        }
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}

/// Real name, gender, birthday and country as stored (owner's own view).
pub async fn details_json(st: &AppState, uid: Uuid) -> ApiResult<Value> {
    let (rn, g, b, c): (
        Option<String>,
        Option<String>,
        Option<chrono::NaiveDate>,
        Option<String>,
    ) = sqlx::query_as("SELECT real_name, gender, birth_date, country FROM users WHERE id = $1")
        .bind(uid)
        .fetch_one(&st.db)
        .await?;
    Ok(json!({ "real_name": rn, "gender": g, "birth_date": b, "country": c }))
}

// ------------------------------------------------------------------ per-feature privacy

/// Per-feature visibility switches stored in `users.privacy` (missing key = shown).
pub const PRIVACY_KEYS: [&str; 15] = [
    "now_playing",
    "wow_characters",
    "games",
    "rig",
    "about",
    "location",
    "gaming_style",
    "gaming_preferences",
    "leaderboards",
    "name_history",
    "real_name",
    "gender",
    "age",
    "achievements",
    // Names/handles of linked Steam, Battle.net and Discord accounts (the icons and the
    // verified tick still show when this is off).
    "connection_names",
];

/// Whether `key` is shown (true unless explicitly switched off).
pub fn shows(privacy: &Value, key: &str) -> bool {
    privacy.get(key).and_then(Value::as_bool).unwrap_or(true)
}

/// All keys with their effective value.
pub fn privacy_view(privacy: &Value) -> Value {
    let mut m = serde_json::Map::new();
    for k in PRIVACY_KEYS {
        m.insert(k.to_string(), json!(shows(privacy, k)));
    }
    Value::Object(m)
}

/// SQL expression: is privacy key `k` shown for the row aliased `u`. `k` must be a constant.
pub fn sql_shows(k: &str) -> String {
    debug_assert!(PRIVACY_KEYS.contains(&k));
    format!("coalesce((u.privacy->>'{k}')::boolean, true)")
}
