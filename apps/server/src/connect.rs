//! Linking outside accounts from the website (Settings > Connections).
//!
//! The site keeps its sign-in token in localStorage, so a provider redirect can't carry
//! it. `POST /api/v1/connect/{provider}/start` (signed in) returns a provider URL with a
//! one-time `state` (10 minutes, in memory); the provider sends the browser back to
//! `GET /api/v1/connect/{provider}/return`, which links the account to the user who
//! started it and redirects to `<site>/settings?connected=...#connections`.
//!
//! - Steam: OpenID 2.0 ("Sign in through Steam"), no keys needed. Hours import needs
//!   `STEAM_API_KEY`.
//! - Discord: OAuth2 `identify`, needs `DISCORD_CLIENT_ID` + `DISCORD_CLIENT_SECRET`.
//! - Battle.net: OAuth2 `openid wow.profile` (the WoW characters on the account, see
//!   `wow::sync_characters`), needs `BNET_CLIENT_ID` + `BNET_CLIENT_SECRET`.
//!
//! Redirect URL to register with Discord / Blizzard: `<FRAGLINK_SITE_URL>/api/v1/connect/<discord|bnet>/return`.

use crate::api;
use crate::auth::AuthUser;
use crate::error::{ApiResult, AppError};
use crate::AppState;
use axum::extract::{Form, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use rand::RngCore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use uuid::Uuid;

const PROVIDERS: [&str; 3] = ["steam", "discord", "bnet"];
const STATE_TTL: Duration = Duration::from_secs(600);
/// Cookie holding the state of the link this browser started.
const STATE_COOKIE: &str = "fl_connect";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/connect", get(status))
        .route("/api/v1/connect/{provider}/start", post(start))
        .route("/api/v1/connect/{provider}/return", get(finish))
        .route("/api/v1/connect/{provider}/confirm", post(confirm))
        .route("/api/v1/connect/{provider}", delete(unlink))
}

struct Pending {
    user: Uuid,
    handle: String,
    provider: String,
    /// Where the link was started from (`limit_ip` form).
    ip: String,
    at: Instant,
    /// The provider's answer, held while the user confirms (see [`finish`]).
    answer: Option<HashMap<String, String>>,
}

fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    static P: std::sync::OnceLock<Mutex<HashMap<String, Pending>>> = std::sync::OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

fn take(key: &str, provider: &str) -> Option<Pending> {
    pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key)
        .filter(|p| p.provider == provider && p.at.elapsed() < STATE_TTL)
}

fn random_state() -> String {
    let mut b = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A 10-minute, HttpOnly cookie for an outside sign-in round trip. SameSite=Lax so it
/// comes back with the provider's redirect.
pub(crate) fn state_cookie(base: &str, name: &str, path: &str, value: &str) -> HeaderValue {
    let secure = if base.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    HeaderValue::from_str(&format!(
        "{name}={value}; Path={path}; HttpOnly; SameSite=Lax; Max-Age=600{secure}"
    ))
    .expect("cookie")
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty())
}

fn creds(provider: &str) -> Option<(String, String)> {
    match provider {
        "discord" => Some((env("DISCORD_CLIENT_ID")?, env("DISCORD_CLIENT_SECRET")?)),
        "bnet" => Some((env("BNET_CLIENT_ID")?, env("BNET_CLIENT_SECRET")?)),
        _ => None,
    }
}

fn site(st: &AppState) -> String {
    st.cfg.site_url.trim_end_matches('/').to_string()
}

pub fn return_url(st: &AppState, provider: &str) -> String {
    format!("{}/api/v1/connect/{provider}/return", site(st))
}

fn available(provider: &str) -> bool {
    provider == "steam" || creds(provider).is_some()
}

async fn status(State(st): State<AppState>, a: AuthUser) -> ApiResult<Json<Value>> {
    let linked: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_object_agg(provider, jsonb_build_object('uid', provider_uid, 'display', display,
                'verified', verified, 'show_on_profile', show_on_profile, 'linked_at', linked_at,
                'last_sync_at', last_sync_at, 'sync_status', sync_status,
                'needs_reconnect', provider = 'bnet' AND coalesce(scopes, '') NOT LIKE '%wow.profile%')), '{}'::jsonb)
         FROM linked_accounts WHERE user_id = $1",
    )
    .bind(a.user.id)
    .fetch_one(&st.db)
    .await?;
    // latest WoW (Retail) /played upload, for the "Hours imported" line under Battle.net
    let wow_imported_at: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT max(uploaded_at) FROM wow_characters WHERE user_id = $1 AND game_id = 'wow'",
    )
    .bind(a.user.id)
    .fetch_one(&st.db)
    .await?;
    let mut out = serde_json::Map::new();
    for p in PROVIDERS {
        // a switched-off service (Admin > Site settings) can't be linked; unlinking still works
        let off = !crate::features::on(&st, &format!("connect_{p}")).await;
        out.insert(
            p.into(),
            json!({ "available": available(p) && !off, "off": off, "linked": linked.get(p),
                    "import": p == "steam" && st.steam.configured() && !off }),
        );
        if p == "bnet" {
            out[p]["wow_imported_at"] = json!(wow_imported_at);
        }
    }
    Ok(Json(Value::Object(out)))
}

async fn start(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Path(provider): Path<String>,
) -> ApiResult<Response> {
    api::check_origin(&a, &headers, &st)?;
    if !PROVIDERS.contains(&provider.as_str()) {
        return Err(AppError::not_found());
    }
    if !crate::features::on(&st, &format!("connect_{provider}")).await {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "feature_off",
            "Linking this service is turned off right now.",
        ));
    }
    if !available(&provider) {
        return Err(AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "not_configured",
            "Linking this account is coming soon.",
        ));
    }
    st.rate_limit(
        format!("connect:{}", a.user.id),
        20,
        Duration::from_secs(600),
    )?;
    let state = random_state();
    {
        let mut p = pending().lock().unwrap_or_else(|e| e.into_inner());
        p.retain(|_, v| v.at.elapsed() < STATE_TTL);
        p.insert(
            state.clone(),
            Pending {
                user: a.user.id,
                handle: a.user.handle.clone(),
                provider: provider.clone(),
                ip: crate::limit_ip(&crate::client_ip(&headers)),
                at: Instant::now(),
                answer: None,
            },
        );
    }
    let ret = return_url(&st, &provider);
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    let url = match provider.as_str() {
        "steam" => st
            .steam
            .openid_redirect_to(&format!("{ret}?state={state}"), &site(&st)),
        "discord" => {
            let (id, _) = creds("discord").unwrap();
            format!(
                "https://discord.com/oauth2/authorize?client_id={}&redirect_uri={}&response_type=code&scope=identify&prompt=none&state={state}",
                enc(&id),
                enc(&ret)
            )
        }
        _ => {
            let (id, _) = creds("bnet").unwrap();
            format!(
                "https://oauth.battle.net/authorize?client_id={}&redirect_uri={}&response_type=code&scope=openid%20wow.profile&state={state}",
                enc(&id),
                enc(&ret)
            )
        }
    };
    let mut res = Json(json!({ "url": url })).into_response();
    res.headers_mut().insert(
        header::SET_COOKIE,
        state_cookie(&site(&st), STATE_COOKIE, "/api/v1/connect", &state),
    );
    Ok(res)
}

fn back(st: &AppState, q: &str) -> Response {
    Redirect::to(&format!("{}/settings?{q}#connections", site(st))).into_response()
}

async fn finish(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(provider): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some((state, p)) = q
        .get("state")
        .and_then(|s| take(s, &provider).map(|p| (s.clone(), p)))
    else {
        return back(&st, "connect_error=expired");
    };
    if q.get("openid.mode").map(String::as_str) == Some("cancel") || q.contains_key("error") {
        return back(&st, "connect_error=cancelled");
    }
    // A Steam assertion must be the answer to this very request.
    let steam_ret = format!("{}?state={state}", return_url(&st, "steam"));
    if provider == "steam" && q.get("openid.return_to") != Some(&steam_ret) {
        return back(&st, "connect_error=expired");
    }
    // Is this the person who started it? The same browser (cookie) or, for the desktop
    // app (which opens a browser that never saw the cookie), the same address. Otherwise
    // someone may have been sent another account's link, so say whose it is and ask.
    let same_browser =
        crate::auth::cookie_value(&headers, STATE_COOKIE).as_deref() == Some(state.as_str());
    if !same_browser && p.ip != crate::limit_ip(&crate::client_ip(&headers)) {
        return ask(p, q);
    }
    complete(&st, p.user, &provider, &q).await
}

fn ask(mut p: Pending, answer: HashMap<String, String>) -> Response {
    let token = random_state();
    let provider = p.provider.clone();
    let name = match provider.as_str() {
        "steam" => "Steam",
        "discord" => "Discord",
        _ => "Battle.net",
    };
    let handle = crate::web::esc(&p.handle);
    p.answer = Some(answer);
    p.at = Instant::now();
    pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(token.clone(), p);
    Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Link {name} · Fraglink</title><style>body{{font-family:system-ui,sans-serif;background:#0e141b;color:#e8eef5;margin:0;padding:40px 16px}}main{{max-width:420px;margin:0 auto;background:#161d27;border:1px solid #2a3544;border-radius:8px;padding:24px}}h1{{font-size:20px;margin:0 0 12px}}button{{font:inherit;padding:8px 16px;cursor:pointer}}</style></head>
<body><main><h1>Link your {name} account?</h1><p>It will be linked to the Fraglink account <b>{handle}</b>.</p><p>Only continue if that is your account and you just asked to link it. If someone sent you here, close this page.</p>
<form method="post" action="/api/v1/connect/{provider}/confirm"><input type="hidden" name="token" value="{token}"><button>Link to {handle}</button></form></main></body></html>"#
    ))
    .into_response()
}

#[derive(serde::Deserialize)]
struct ConfirmForm {
    token: String,
}

/// The "yes, link it" button of [`ask`]. The one-time token was only ever shown to the
/// browser that brought the provider's answer.
async fn confirm(
    State(st): State<AppState>,
    Path(provider): Path<String>,
    Form(f): Form<ConfirmForm>,
) -> Response {
    match take(&f.token, &provider) {
        Some(Pending {
            user,
            answer: Some(q),
            ..
        }) => complete(&st, user, &provider, &q).await,
        _ => back(&st, "connect_error=expired"),
    }
}

async fn complete(
    st: &AppState,
    uid: Uuid,
    provider: &str,
    q: &HashMap<String, String>,
) -> Response {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    let r: ApiResult<()> = async {
        match provider {
            "steam" => {
                let id = st
                    .steam
                    .verify_openid_at(&return_url(st, "steam"), q)
                    .await?;
                crate::steam::link(st, uid, id, true).await?;
                crate::steam::refresh_persona(st, uid, id).await;
                Ok(())
            }
            "discord" | "bnet" => {
                let code = q.get("code").ok_or_else(|| {
                    AppError::bad_request("no_code", "The sign-in didn't return a code.")
                })?;
                let (puid, display, token, scopes) = oauth_identity(st, provider, code).await?;
                let before: Option<String> = sqlx::query_scalar(
                    "SELECT provider_uid FROM linked_accounts WHERE user_id = $1 AND provider = $2",
                )
                .bind(uid)
                .bind(provider)
                .fetch_optional(&st.db)
                .await?;
                link_oauth(st, uid, provider, &puid, &display).await?;
                if provider == "bnet" && before.is_some_and(|b| b != puid) {
                    // a different Battle.net account: the old one's characters stop counting
                    // until the new account's list is fetched
                    crate::wow::on_unlink(st, uid).await;
                }
                if provider == "bnet" {
                    let _ = sqlx::query(
                        "UPDATE linked_accounts SET scopes = $2 WHERE user_id = $1 AND provider = 'bnet'",
                    )
                    .bind(uid)
                    .bind(&scopes)
                    .execute(&st.db)
                    .await
                    .inspect_err(|e| tracing::warn!("bnet connect: save scopes for {uid}: {e}"));
                    if scopes.split(' ').any(|x| x == "wow.profile") {
                        // the verify page fetches the characters as its next shown step
                        crate::wow::stash_token(uid, &token);
                    }
                }
                Ok(())
            }
            _ => Err(AppError::not_found()),
        }
    }
    .await;
    match r {
        Ok(()) if provider == "bnet" => Redirect::to(&format!(
            "{}/connect/battlenet/verify?connected=1",
            site(st)
        ))
        .into_response(),
        Ok(()) => back(st, &format!("connected={provider}")),
        Err(e) => back(st, &format!("connect_error={}", enc(&e.message))),
    }
}

/// (provider uid, display name, access token, granted scopes).
async fn oauth_identity(
    st: &AppState,
    provider: &str,
    code: &str,
) -> ApiResult<(String, String, String, String)> {
    let (id, secret) = creds(provider)
        .ok_or_else(|| AppError::bad_request("not_configured", "Not configured."))?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(AppError::internal)?;
    let up = |e: reqwest::Error| {
        AppError::new(
            StatusCode::BAD_GATEWAY,
            "provider_unreachable",
            e.without_url().to_string(),
        )
    };
    let bad = || {
        AppError::bad_request(
            "link_failed",
            "The account couldn't be verified. Try again.",
        )
    };
    let (token_url, me_url) = match provider {
        "discord" => (
            "https://discord.com/api/oauth2/token",
            "https://discord.com/api/users/@me",
        ),
        _ => (
            "https://oauth.battle.net/token",
            "https://oauth.battle.net/userinfo",
        ),
    };
    let ret = return_url(st, provider);
    let tok: Value = http
        .post(token_url)
        .basic_auth(&id, Some(&secret))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", ret.as_str()),
        ])
        .send()
        .await
        .map_err(up)?
        .json()
        .await
        .map_err(|_| bad())?;
    let at = tok["access_token"].as_str().ok_or_else(bad)?;
    let me: Value = http
        .get(me_url)
        .bearer_auth(at)
        .send()
        .await
        .map_err(up)?
        .json()
        .await
        .map_err(|_| bad())?;
    let (uid, display) = match provider {
        "discord" => (
            me["id"].as_str().map(String::from),
            me["global_name"]
                .as_str()
                .or(me["username"].as_str())
                .map(String::from),
        ),
        _ => (
            me["id"]
                .as_i64()
                .map(|i| i.to_string())
                .or(me["sub"].as_str().map(String::from)),
            me["battletag"].as_str().map(String::from),
        ),
    };
    let uid = uid.ok_or_else(bad)?;
    let scopes = tok["scope"].as_str().unwrap_or_default().to_string();
    Ok((uid.clone(), display.unwrap_or(uid), at.to_string(), scopes))
}

async fn link_oauth(
    st: &AppState,
    uid: Uuid,
    provider: &str,
    puid: &str,
    display: &str,
) -> ApiResult<()> {
    let other: Option<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM linked_accounts WHERE provider = $1 AND provider_uid = $2 AND verified AND user_id <> $3",
    )
    .bind(provider)
    .bind(puid)
    .bind(uid)
    .fetch_optional(&st.db)
    .await?;
    if other.is_some() {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "already_linked",
            "That account is already linked to another Fraglink account.",
        ));
    }
    sqlx::query(
        "INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified)
         VALUES($1, $2, $3, $4, true)
         ON CONFLICT (user_id, provider) DO UPDATE
           SET provider_uid = excluded.provider_uid, display = excluded.display, verified = true, linked_at = now()",
    )
    .bind(uid)
    .bind(provider)
    .bind(puid)
    .bind(display.chars().take(64).collect::<String>())
    .execute(&st.db)
    .await?;
    Ok(())
}

async fn unlink(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Path(provider): Path<String>,
) -> ApiResult<Json<Value>> {
    api::check_origin(&a, &headers, &st)?;
    if !PROVIDERS.contains(&provider.as_str()) {
        return Err(AppError::not_found());
    }
    sqlx::query("DELETE FROM linked_accounts WHERE user_id = $1 AND provider = $2")
        .bind(a.user.id)
        .bind(&provider)
        .execute(&st.db)
        .await?;
    if provider == "bnet" {
        crate::wow::on_unlink(&st, a.user.id).await;
    }
    Ok(Json(json!({ "ok": true })))
}
