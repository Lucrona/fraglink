//! Minimal server-rendered pages (no JavaScript): sign up / sign in, approve a
//! desktop pairing code, link + sync Steam, add Imported hours, manage
//! devices, export. The real website (Astro, M4) replaces these.

#![allow(clippy::type_complexity)]

use crate::api::{self, same_origin, GameStat};
use crate::auth::{self, AuthUser, MaybeUser, SESSION_COOKIE};
use crate::error::AppError;
use crate::hours;
use crate::{steam, AppState};
use axum::extract::{Form, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use std::collections::HashMap;
use uuid::Uuid;

fn dob_ymd(
    y: Option<&str>,
    m: Option<&str>,
    d: Option<&str>,
) -> Result<String, crate::error::AppError> {
    let (y, m, d) = match (
        y.map(str::trim).filter(|s| !s.is_empty()),
        m.map(str::trim).filter(|s| !s.is_empty()),
        d.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(y), Some(m), Some(d)) => (y, m, d),
        _ => {
            return Err(crate::error::AppError::bad_request(
                "dob_required",
                "Please enter your date of birth.",
            ))
        }
    };
    Ok(format!("{y}-{m:0>2}-{d:0>2}"))
}

fn dob_fields_html() -> String {
    use chrono::Datelike;
    let years = (1900..=auth::today_aedt().year())
        .rev()
        .map(|y| format!(r#"<option value="{y}">{y}</option>"#))
        .collect::<String>();
    let months = [
        (1, "January"),
        (2, "February"),
        (3, "March"),
        (4, "April"),
        (5, "May"),
        (6, "June"),
        (7, "July"),
        (8, "August"),
        (9, "September"),
        (10, "October"),
        (11, "November"),
        (12, "December"),
    ]
    .into_iter()
    .map(|(n, name)| format!(r#"<option value="{n:02}">{name}</option>"#))
    .collect::<String>();
    let days = (1..=31)
        .map(|d| format!(r#"<option value="{d:02}">{d}</option>"#))
        .collect::<String>();
    format!(
        r#"<p><label>Date of birth</label><span class="dob">
<select name="dob_day" required aria-label="Day"><option value="">Day</option>{days}</select>
<select name="dob_month" required aria-label="Month"><option value="">Month</option>{months}</select>
<select name="dob_year" required aria-label="Year"><option value="">Year</option>{years}</select>
</span><small>You must be at least 13. We use this to keep under-18 accounts private.</small></p>
<p class="hint">By creating an account you agree to the <a href="/terms" target="_blank">Terms of Use</a> and <a href="/privacy" target="_blank">Privacy Policy</a>.</p>"#
    )
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/signup", get(signup_page).post(signup_post))
        .route("/login", get(login_page).post(login_post))
        .route("/logout", post(logout_post))
        .route("/pair", get(pair_page).post(pair_post))
        .route("/auth/steam/start", get(steam_start))
        .route("/auth/steam/callback", get(steam_callback))
        .route("/web/steam/link", post(web_steam_link))
        .route("/web/steam/sync", post(web_steam_sync))
        .route("/web/estimate", post(api::estimates_gone))
        .route("/web/import", post(api::imports_gone))
        .route("/web/hours/{id}/delete", post(web_delete_hours))
        .route("/web/devices/{id}/revoke", post(web_revoke_device))
        .route("/web/friends/add", post(web_friend_add))
        .route("/web/account/delete", post(web_delete_account))
        .route("/web/friends/{handle}/{action}", post(web_friend_action))
}

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Only same-site relative paths are allowed as redirect targets.
pub fn safe_next(next: Option<&str>) -> String {
    match next {
        // browsers drop tabs and newlines from URLs, so "/\t/host" would leave the site
        Some(n)
            if n.starts_with('/')
                && !n.starts_with("//")
                && !n.contains('\\')
                && !n.chars().any(char::is_control) =>
        {
            n.to_string()
        }
        _ => "/".to_string(),
    }
}

fn page(title: &str, body: &str) -> Html<String> {
    Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{t} · Fraglink</title><style>
body{{margin:0;font:14px/1.45 Tahoma,Verdana,sans-serif;background:#0b1830;color:#dfe8f7}}
header{{background:linear-gradient(#1d3a72,#10254d);padding:10px 18px;border-bottom:2px solid #04c1fa}}
header b{{font-size:18px;letter-spacing:1px;color:#fff}} header small{{color:#9fb3d6;margin-left:8px}}
main{{max-width:880px;margin:18px auto;padding:0 16px}} a{{color:#04c1fa}}
.card{{background:#12254a;border:1px solid #274b8a;border-radius:6px;padding:12px 16px;margin:0 0 14px}}
h1{{font-size:20px}} h2{{font-size:15px;margin:0 0 8px;color:#fff}}
input,select{{font:inherit;padding:5px 7px;border-radius:4px;border:1px solid #3a5ea0;background:#0b1830;color:#fff;height:32px;box-sizing:border-box;color-scheme:dark}}
select{{appearance:none;-webkit-appearance:none;padding-right:24px;background-image:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='12' height='8' viewBox='0 0 12 8'%3E%3Cpath fill='%239fb3d6' d='M1 1l5 5 5-5'/%3E%3C/svg%3E");background-repeat:no-repeat;background-position:right 8px center;cursor:pointer}}
select:focus,input:focus{{outline:none;border-color:#04c1fa;box-shadow:0 0 0 2px #04c1fa33}}
.dob{{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1.15fr) minmax(0,1.35fr);gap:8px;width:100%;margin:4px 0}}
.dob select{{width:100%;min-width:0}}
button{{font:inherit;padding:5px 12px;border-radius:4px;border:1px solid #04c1fa;background:#1b4a8a;color:#fff;cursor:pointer}}
table{{width:100%;border-collapse:collapse}} td,th{{padding:4px 6px;border-bottom:1px solid #22406f;text-align:left}}
th{{color:#9fb3d6;font-weight:normal}} td.n{{text-align:right;white-space:nowrap}}
.t-tracked{{color:#4ee07a}} .t-imported{{color:#5fb2ff}}
.msg{{background:#123d2a;border-color:#2e8a5a}} .err{{background:#4a1a1a;border-color:#a33}}
.code{{font:bold 26px monospace;letter-spacing:3px}} small.m{{color:#9fb3d6}} form.inline{{display:inline}}
</style></head><body><header><b>FRAGLINK</b></header><main>{b}</main></body></html>"#,
        t = esc(title),
        b = body
    ))
}

/// How long the cookies of a new website sign-in last: as long as its token.
pub(crate) const WEB_COOKIE_SECS: i64 = auth::WEB_TOKEN_DAYS * 86400;

/// Add the session cookie and `fl_signed_in`, which holds no secret and only tells the
/// website's script that it is signed in.
pub(crate) fn set_session_cookies(
    headers: &mut HeaderMap,
    state: &AppState,
    token: &str,
    max_age: i64,
) {
    let secure = if state.cfg.secure_cookies() {
        "; Secure"
    } else {
        ""
    };
    let hint = if token.is_empty() { "" } else { "1" };
    for cookie in [
        format!(
            "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}"
        ),
        format!("fl_signed_in={hint}; Path=/; SameSite=Lax; Max-Age={max_age}{secure}"),
    ] {
        headers.append(
            header::SET_COOKIE,
            HeaderValue::from_str(&cookie).expect("cookie"),
        );
    }
}

pub(crate) fn clear_session_cookies(headers: &mut HeaderMap, state: &AppState) {
    set_session_cookies(headers, state, "", 0);
}

fn redirect_with_cookie(state: &AppState, to: &str, token: &str) -> Response {
    let mut r = Redirect::to(to).into_response();
    set_session_cookies(r.headers_mut(), state, token, WEB_COOKIE_SECS);
    r
}

fn back(msg: &str) -> Response {
    Redirect::to(&format!("/?msg={}", enc(msg))).into_response()
}

fn back_err(e: AppError) -> Response {
    Redirect::to(&format!("/?err={}", enc(&e.message))).into_response()
}

fn tier_mark(tier: &str) -> &'static str {
    match tier {
        "imported" => "◆",
        _ => "●",
    }
}

fn hrs(min: i64) -> String {
    format!("{}.{}h", hours::group(min / 60), (min % 60) * 10 / 60)
}

#[derive(Deserialize, Default)]
struct Flash {
    msg: Option<String>,
    err: Option<String>,
}

fn flash(f: &Flash) -> String {
    let mut s = String::new();
    if let Some(m) = &f.msg {
        s += &format!(r#"<div class="card msg">{}</div>"#, esc(m));
    }
    if let Some(e) = &f.err {
        s += &format!(r#"<div class="card err">{}</div>"#, esc(e));
    }
    s
}

async fn home(
    State(st): State<AppState>,
    MaybeUser(u): MaybeUser,
    Query(f): Query<Flash>,
) -> Result<Html<String>, AppError> {
    let Some(a) = u else {
        return Ok(page(
            "Welcome",
            &format!(
                r#"{}<div class="card"><h1>Fraglink sync (preview)</h1><p>Sign in to back up the hours your Fraglink tray app tracks, import your Steam playtime and add older hours you remember. The tray app works fine without an account.</p>
<p><a href="/signup">Create an account</a> · <a href="/login">Sign in</a></p></div>"#,
                flash(&f)
            ),
        ));
    };
    let uid = a.user.id;
    // no browser timezone on this server-rendered page: your saved zone, else Australia/Sydney
    let tz = crate::week::zone(&st, Some(uid), None).await;
    let games = api::game_stats(&st, uid, &tz).await?;
    let steam: Option<(String, bool, Option<chrono::DateTime<chrono::Utc>>, Option<String>)> = sqlx::query_as(
        "SELECT provider_uid, verified, last_sync_at, sync_status FROM linked_accounts WHERE user_id = $1 AND provider = 'steam'",
    )
    .bind(uid)
    .fetch_optional(&st.db)
    .await?;
    let mut entries: Vec<(Uuid, String, String, String, i32, Option<String>)> = sqlx::query_as(
        "SELECT h.id, h.game_id, h.tier, h.source, h.minutes, h.note FROM hours_entries h
         WHERE h.user_id = $1 AND h.tier = 'imported' ORDER BY h.created_at DESC",
    )
    .bind(uid)
    .fetch_all(&st.db)
    .await?;
    {
        let ids: Vec<String> = entries.iter().map(|e| e.1.clone()).collect();
        let names = crate::names::public_names(&st, &ids).await?;
        for e in &mut entries {
            e.1 = names
                .get(&e.1)
                .cloned()
                .unwrap_or_else(|| crate::names::UNLISTED_TITLE.to_string());
        }
    }
    let devices: Vec<(Uuid, Option<String>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT id, device_name, last_used_at FROM auth_tokens WHERE user_id = $1 AND kind = 'device' AND revoked_at IS NULL ORDER BY created_at DESC",
    )
    .bind(uid)
    .fetch_all(&st.db)
    .await?;

    let mut b = flash(&f);
    b += &format!(
        r#"<div class="card"><h1>Hi {h}</h1><form class="inline" method="post" action="/logout"><button>Sign out</button></form> <a href="/api/v1/export.zip">Export my data (zip)</a> · <a href="/api/v1/export">JSON</a></div>"#,
        h = esc(&a.user.handle)
    );
    // stats
    let verified: i64 = games.iter().map(|g| g.display_min).sum();
    b += r#"<div class="card"><h2>Your hours</h2><table><tr><th>Game</th><th class="n">Past 7 days</th><th class="n">Total</th></tr>"#;
    if games.is_empty() {
        b += r#"<tr><td colspan="3"><small class="m">Nothing yet. Pair the tray app, import Steam hours or add hours below.</small></td></tr>"#;
    }
    for g in &games {
        let GameStat {
            name,
            display_min,
            display_tier,
            minutes_7d,
            ..
        } = g;
        let total = if *display_min > 0 {
            format!(
                r#"<span class="t-{display_tier}">{} {}</span>"#,
                tier_mark(display_tier),
                hrs(*display_min)
            )
        } else {
            "–".into()
        };
        b += &format!(
            r#"<tr><td>{}</td><td class="n">{}</td><td class="n">{}</td></tr>"#,
            esc(name),
            hrs(*minutes_7d),
            total
        );
    }
    b += &format!(
        r#"</table><p><b>{}</b> verified<br><small class="m"><span class="t-tracked">● Tracked</span> = Fraglink sessions or Steam's own playtime · <span class="t-imported">◆ Imported</span> = a game's own counter (self-reported, e.g. WoW /played from the Fraglink addon). Past 7 days counts only what the Fraglink app tracked (never imported hours). All-time leaderboards count WoW /played only for characters verified through Battle.net.</small></p></div>"#,
        hrs(verified)
    );
    // steam
    b += r#"<div class="card"><h2>Steam</h2>"#;
    match &steam {
        None => {
            b += r#"<p><a href="/auth/steam/start"><button type="button">Sign in through Steam</button></a> <small class="m">(verified link)</small></p>
<form method="post" action="/web/steam/link">or paste your profile: <input name="profile" placeholder="steamcommunity.com/id/you or SteamID64" size="36"> <button>Link</button></form>"#;
        }
        Some((sid, verified, last, status)) => {
            b += &format!(
                "<p>Linked: <a href=\"https://steamcommunity.com/profiles/{sid}\">{sid}</a> {} · hours imported: {} {}</p>",
                if *verified { "<span class=\"t-tracked\">✓ Verified</span>" } else { "(unverified: <a href=\"/auth/steam/start\">verify by signing in through Steam</a>)" },
                last.map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_else(|| "never".into()),
                match status.as_deref() { Some("private") => "· <b>game details are private</b>", _ => "" },
                sid = esc(sid)
            );
            b += r#"<form method="post" action="/web/steam/sync"><button>Import Steam playtime</button></form>"#;
        }
    }
    if !st.steam.configured() {
        b += r#"<p><small class="m">This server has no STEAM_API_KEY, so importing is switched off.</small></p>"#;
    }
    b += &format!(
        r#"<p><small class="m">{}</small></p></div>"#,
        esc(steam::PRIVATE_HELP)
    );
    // import
    // imported hours saved before manual imports were disabled: list + delete only
    b += r#"<div class="card"><h2>Imported hours</h2><p><small class="m">Manual hour imports are disabled.</small></p>"#;
    if !entries.is_empty() {
        b += "<table style=\"margin-top:10px\">";
        for (id, name, tier, source, minutes, note) in &entries {
            b += &format!(
                r#"<tr><td>{}</td><td class="t-{tier}">{} {}</td><td class="n">{}</td><td>{}</td><td><form class="inline" method="post" action="/web/hours/{id}/delete"><button>Delete</button></form></td></tr>"#,
                esc(name),
                tier_mark(tier),
                esc(tier),
                hrs(*minutes as i64),
                esc(&format!(
                    "{source}{}",
                    note.as_ref().map(|n| format!(" · {n}")).unwrap_or_default()
                )),
            );
        }
        b += "</table>";
    }
    b += "</div>";
    // friends (M3)
    let fl = crate::friends::list(&st, uid).await?;
    b += r#"<div class="card"><h2>Friends</h2><form method="post" action="/web/friends/add">Add by name: <input name="handle" required maxlength="20" placeholder="their Fraglink name"> <button>Send request</button></form>"#;
    for r in &fl.incoming {
        let h = esc(&r.handle);
        b += &format!(
            r#"<div><b>{h}</b> wants to be friends <form class="inline" method="post" action="/web/friends/{h}/accept"><button>Accept</button></form> <form class="inline" method="post" action="/web/friends/{h}/decline"><button>Decline</button></form> <form class="inline" method="post" action="/web/friends/{h}/block"><button>Block</button></form></div>"#
        );
    }
    for r in &fl.outgoing {
        let h = esc(&r.handle);
        b += &format!(
            r#"<div><small class="m">Request sent to {h}</small> <form class="inline" method="post" action="/web/friends/{h}/remove"><button>Cancel</button></form></div>"#
        );
    }
    b += "<table>";
    for f in &fl.friends {
        let h = esc(&f.handle);
        let p = &f.presence;
        let state = match (p.status.as_str(), &p.game_name) {
            ("offline", _) => r#"<small class="m">Offline</small>"#.to_string(),
            (_, Some(g)) => format!(r#"<span class="t-tracked">Playing {}</span>"#, esc(g)),
            ("away", None) => "Away".to_string(),
            _ => "Online".to_string(),
        };
        b += &format!(
            r#"<tr><td>{h}</td><td>{state}</td><td class="n"><form class="inline" method="post" action="/web/friends/{h}/remove"><button>Remove</button></form> <form class="inline" method="post" action="/web/friends/{h}/block"><button>Block</button></form></td></tr>"#
        );
    }
    b += "</table>";
    if fl.friends.is_empty() {
        b += r#"<small class="m">No friends yet. Ask them for their Fraglink name.</small>"#;
    }
    for h in &fl.blocked {
        let h = esc(h);
        b += &format!(
            r#"<div><small class="m">Blocked: {h}</small> <form class="inline" method="post" action="/web/friends/{h}/unblock"><button>Unblock</button></form></div>"#
        );
    }
    b += "</div>";
    // devices
    b += r#"<div class="card"><h2>Paired Fraglink apps</h2>"#;
    if devices.is_empty() {
        b += r#"<small class="m">None yet. In the tray app: Tools → Options → Sign in to sync.</small>"#;
    }
    for (id, name, last) in &devices {
        b += &format!(
            r#"<div>{} <small class="m">last seen {}</small> <form class="inline" method="post" action="/web/devices/{id}/revoke"><button>Sign out this device</button></form></div>"#,
            esc(name.as_deref().unwrap_or("Fraglink desktop")),
            last.format("%Y-%m-%d %H:%M UTC")
        );
    }
    b += "</div>";
    b += r#"<div class="card"><h2>Delete account</h2><p><small class="m">Deletes your account, sessions, hours, Steam link, devices, friends and blocks right away. This can't be undone, so export first if you want a copy. The tray keeps its local data.</small></p>
<form method="post" action="/web/account/delete"><label>Password<br><input name="password" type="password" required autocomplete="current-password"></label> <label><input type="checkbox" name="confirm" value="yes" required> I understand</label> <button>Delete my account</button></form></div>"#;
    Ok(page("Your hours", &b))
}

#[derive(Deserialize)]
struct DeleteForm {
    password: String,
    #[serde(default)]
    confirm: String,
}

async fn web_delete_account(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Form(f): Form<DeleteForm>,
) -> Response {
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    if f.confirm != "yes" {
        return back_err(AppError::bad_request("confirm", "Tick the box to confirm."));
    }
    if let Err(e) = auth::check_login(&st, &a.user.handle, &f.password).await {
        return back_err(e);
    }
    // this form has no code field: two-step accounts delete from the website (which asks)
    match crate::mfa::enabled(&st, a.user.id).await {
        Ok(false) => {}
        Ok(true) => return back_err(AppError::bad_request(
            "mfa_required",
            "This account uses two-step sign-in. Delete it from Settings on the Fraglink website.",
        )),
        Err(e) => return back_err(e),
    }
    if let Err(e) = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(a.user.id)
        .execute(&st.db)
        .await
    {
        return back_err(e.into());
    }
    crate::home::invalidate_public(&st);
    crate::avatars::remove_files(&st, a.user.id);
    st.hub.kick_revoked(&st.db, a.user.id).await;
    let mut r = Redirect::to("/?msg=Your%20account%20was%20deleted.").into_response();
    clear_session_cookies(r.headers_mut(), &st);
    r
}

#[derive(Deserialize, Default)]
struct NextQ {
    next: Option<String>,
    err: Option<String>,
}

/// The bot check, when it's switched on (see [`crate::turnstile`]).
fn turnstile_widget(st: &AppState) -> String {
    if st.cfg.turnstile_secret.is_none() {
        return String::new();
    }
    format!(
        r#"<script src="https://challenges.cloudflare.com/turnstile/v0/api.js" async defer></script><div class="cf-turnstile" data-sitekey="{}" data-theme="dark"></div>"#,
        esc(&st.cfg.turnstile_sitekey)
    )
}

fn auth_form(st: &AppState, kind: &str, next: &str, err: Option<&str>) -> String {
    let (title, action, extra, alt) = if kind == "signup" {
        (
            "Create your Fraglink account",
            "/signup",
            r#"<p><label>Handle<br><input name="handle" required minlength="3" maxlength="20" pattern="[A-Za-z0-9_\-]+"></label></p>"#,
            format!(
                r#"Already have an account? <a href="/login?next={}">Sign in</a>"#,
                enc(next)
            ),
        )
    } else {
        (
            "Sign in",
            "/login",
            "",
            format!(
                r#"New here? <a href="/signup?next={}">Create an account</a>"#,
                enc(next)
            ),
        )
    };
    format!(
        r#"{e}<div class="card"><h1>{title}</h1><form method="post" action="{action}"><input type="hidden" name="next" value="{n}">
<p><label>Email<br><input name="email" type="email" required autocomplete="email"></label></p>{extra}
<p><label>Password<br><input name="password" type="password" required minlength="{min}" autocomplete="{ac}"></label></p>{age}{check}<p><button>{title}</button></p></form><p>{alt}</p></div>"#,
        e = err
            .map(|e| format!(r#"<div class="card err">{}</div>"#, esc(e)))
            .unwrap_or_default(),
        n = esc(next),
        age = if kind == "signup" {
            dob_fields_html()
        } else {
            String::new()
        },
        check = turnstile_widget(st),
        min = if kind == "signup" { 10 } else { 1 },
        ac = if kind == "signup" {
            "new-password"
        } else {
            "current-password"
        },
    )
}

async fn signup_page(State(st): State<AppState>, Query(q): Query<NextQ>) -> Html<String> {
    let next = safe_next(q.next.as_deref());
    page(
        "Sign up",
        &auth_form(&st, "signup", &next, q.err.as_deref()),
    )
}

async fn login_page(State(st): State<AppState>, Query(q): Query<NextQ>) -> Html<String> {
    let next = safe_next(q.next.as_deref());
    page("Sign in", &auth_form(&st, "login", &next, q.err.as_deref()))
}

#[derive(Deserialize)]
struct AuthFormData {
    email: String,
    password: String,
    handle: Option<String>,
    next: Option<String>,
    /// Sign-up date of birth (day / month / year).
    dob_day: Option<String>,
    dob_month: Option<String>,
    #[serde(default)]
    dob_year: Option<String>,
    /// Added to the form by the Turnstile widget.
    #[serde(rename = "cf-turnstile-response", default)]
    cf_turnstile_response: Option<String>,
}

async fn signup_post(
    State(st): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<AuthFormData>,
) -> Response {
    if let Err(e) = crate::features::require(&st, "signups", "Sign-ups are closed right now.").await
    {
        return e.into_response();
    }
    let next = safe_next(f.next.as_deref());
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    let res = async {
        crate::api::signup_limit(&st, &headers)?;
        crate::turnstile::check(&st, &headers, f.cf_turnstile_response.as_deref()).await?;
        let birth = auth::parse_birth_date(Some(&dob_ymd(
            f.dob_year.as_deref(),
            f.dob_month.as_deref(),
            f.dob_day.as_deref(),
        )?))?;
        let u = auth::create_user(
            &st,
            &f.email,
            &f.password,
            f.handle.as_deref().unwrap_or(""),
            birth,
        )
        .await?;
        let ctx = crate::geo::ReqCtx::from_headers(&st, &headers);
        let token = auth::issue_token_ctx(&st, u.id, "web", None, &ctx).await?;
        crate::account::send_verification(&st, &u).await?;
        Ok::<_, AppError>(token)
    }
    .await;
    match res {
        Ok(t) => redirect_with_cookie(&st, &next, &t),
        Err(e) => Redirect::to(&format!(
            "/signup?next={}&err={}",
            enc(&next),
            enc(&e.message)
        ))
        .into_response(),
    }
}

async fn login_post(
    State(st): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<AuthFormData>,
) -> Response {
    let next = safe_next(f.next.as_deref());
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    let res = async {
        crate::api::login_limit(&st, &headers)?;
        crate::turnstile::check(&st, &headers, f.cf_turnstile_response.as_deref()).await?;
        let u = auth::check_login(&st, &f.email, &f.password).await?;
        let two_step = || {
            AppError::bad_request(
                "mfa_required",
                "This account uses two-step sign-in. Sign in on the Fraglink website or app instead.",
            )
        };
        if crate::mfa::enabled(&st, u.id).await? {
            return Err(two_step());
        }
        // same follow-ups as the API: cancels a scheduled deletion, sends the sign-in notice
        let ctx = crate::geo::ReqCtx::from_headers(&st, &headers);
        let done = crate::mfa::finish_login(&st, u, "web", None, &ctx).await?;
        done["token"].as_str().map(String::from).ok_or_else(two_step)
    }
    .await;
    match res {
        Ok(t) => redirect_with_cookie(&st, &next, &t),
        Err(e) => Redirect::to(&format!(
            "/login?next={}&err={}",
            enc(&next),
            enc(&e.message)
        ))
        .into_response(),
    }
}

async fn logout_post(
    State(st): State<AppState>,
    headers: HeaderMap,
    MaybeUser(u): MaybeUser,
) -> Response {
    if let Some(a) = u {
        if same_origin(&headers, &st).is_ok() {
            let _ = sqlx::query("UPDATE auth_tokens SET revoked_at = now() WHERE id = $1")
                .bind(a.token_id)
                .execute(&st.db)
                .await
                .inspect_err(|e| tracing::warn!("web logout: revoke token: {e}"));
            st.hub.kick_revoked(&st.db, a.user.id).await;
        }
    }
    let mut r = Redirect::to("/").into_response();
    clear_session_cookies(r.headers_mut(), &st);
    r
}

#[derive(Deserialize, Default)]
struct PairQ {
    code: Option<String>,
}

async fn pair_page(MaybeUser(u): MaybeUser, Query(q): Query<PairQ>) -> Response {
    let code = q
        .code
        .map(|c| auth::normalize_user_code(&c))
        .unwrap_or_default();
    let Some(a) = u else {
        let next = if code.is_empty() {
            "/pair".to_string()
        } else {
            format!("/pair?code={code}")
        };
        return Redirect::to(&format!("/login?next={}", enc(&next))).into_response();
    };
    page(
        "Pair the Fraglink app",
        &format!(
            r#"<div class="card"><h1>Connect the Fraglink app</h1><p>Signed in as <b>{h}</b>. Check that this code matches the one shown in the Fraglink app, then approve.</p>
<form method="post" action="/pair"><p><input name="code" class="code" value="{c}" size="10" maxlength="9" required></p><p><button>Approve this device</button></p></form>
<p><small class="m">Only approve codes you started yourself. Once connected, your hours count while you're signed in and the app is running, and your friends can see what you're playing.</small></p></div>"#,
            h = esc(&a.user.handle),
            c = esc(&code)
        ),
    )
    .into_response()
}

#[derive(Deserialize)]
struct PairForm {
    code: String,
}

async fn pair_post(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Form(f): Form<PairForm>,
) -> Response {
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    match api::approve_code(&st, a.user.id, &f.code).await {
        Ok(name) => page(
            "Paired",
            &format!(r#"<div class="card msg"><h1>Done!</h1><p><b>{}</b> is now connected. You can close this tab and go back to Fraglink.</p></div><p><a href="/">See your hours</a></p>"#, esc(&name)),
        )
        .into_response(),
        Err(e) => page("Pair", &format!(r#"<div class="card err">{}</div><p><a href="/pair">Try again</a></p>"#, esc(&e.message))).into_response(),
    }
}

async fn steam_start(State(st): State<AppState>, MaybeUser(u): MaybeUser) -> Response {
    if u.is_none() {
        return Redirect::to("/login?next=%2Fauth%2Fsteam%2Fstart").into_response();
    }
    if let Err(e) = crate::features::require(
        &st,
        "connect_steam",
        "Steam linking is turned off right now.",
    )
    .await
    {
        return e.into_response();
    }
    let (nonce, _) = auth::new_token();
    let ret = format!("{}/auth/steam/callback?state={nonce}", st.cfg.public_url);
    let url = st.steam.openid_redirect_to(&ret, &st.cfg.public_url);
    let mut r = Redirect::to(&url).into_response();
    r.headers_mut().insert(
        header::SET_COOKIE,
        crate::connect::state_cookie(&st.cfg.public_url, STEAM_STATE, "/auth/steam", &nonce),
    );
    r
}

/// Cookie holding the nonce of the Steam sign-in this browser started.
const STEAM_STATE: &str = "fl_steam_state";

async fn steam_callback(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if q.get("openid.mode").map(String::as_str) == Some("cancel") {
        return back("Steam sign-in was cancelled.");
    }
    // the assertion must answer a sign-in this browser started (no linking by sent link)
    let started = auth::cookie_value(&headers, STEAM_STATE).filter(|n| {
        let ret = format!("{}/auth/steam/callback?state={n}", st.cfg.public_url);
        q.get("state") == Some(n) && q.get("openid.return_to") == Some(&ret)
    });
    if started.is_none() {
        return back("Steam sign-in expired. Start it again.");
    }
    match st.steam.verify_openid(&st.cfg.public_url, &q).await {
        Ok(id) => match steam::link(&st, a.user.id, id, true).await {
            Ok(()) => back("Steam account verified and linked. Press \"Import Steam playtime\" to pull your hours."),
            Err(e) => back_err(e),
        },
        Err(e) => back_err(e),
    }
}

#[derive(Deserialize)]
struct LinkForm {
    profile: String,
}

async fn web_steam_link(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Form(f): Form<LinkForm>,
) -> Response {
    if let Err(e) = crate::features::require(
        &st,
        "connect_steam",
        "Steam linking is turned off right now.",
    )
    .await
    {
        return e.into_response();
    }
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    let r = async {
        let id = match steam::parse_profile(&f.profile) {
            Some(steam::ProfileRef::Id(id)) => id,
            Some(steam::ProfileRef::Vanity(v)) => st.steam.resolve_vanity(&v).await?,
            None => {
                return Err(AppError::bad_request(
                    "invalid_steam_profile",
                    "Paste your SteamID64 or steamcommunity.com profile link.",
                ))
            }
        };
        steam::link(&st, a.user.id, id, false).await
    }
    .await;
    match r {
        Ok(()) => back("Steam profile linked (unverified)."),
        Err(e) => back_err(e),
    }
}

async fn web_steam_sync(State(st): State<AppState>, headers: HeaderMap, a: AuthUser) -> Response {
    if let Err(e) = crate::features::require(
        &st,
        "connect_steam",
        "Steam linking is turned off right now.",
    )
    .await
    {
        return e.into_response();
    }
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    match steam::import(&st, a.user.id).await {
        Ok(r) => back(&format!(
            "Imported {} Steam games ({} hours).",
            r.games,
            hours::group(r.minutes_total / 60)
        )),
        Err(e) => back_err(e),
    }
}

/// Typed game names that match a known game (case-insensitive) use its id.
async fn web_delete_hours(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    match sqlx::query("DELETE FROM hours_entries WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(a.user.id)
        .execute(&st.db)
        .await
    {
        Ok(_) => back("Deleted."),
        Err(e) => back_err(e.into()),
    }
}

async fn web_revoke_device(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    match sqlx::query("UPDATE auth_tokens SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND kind = 'device'")
        .bind(id)
        .bind(a.user.id)
        .execute(&st.db)
        .await
    {
        Ok(_) => {
            st.hub.kick_revoked(&st.db, a.user.id).await;
            back("Device signed out. It keeps tracking locally but stops syncing.")
        }
        Err(e) => back_err(e.into()),
    }
}

#[allow(dead_code)]
fn status_page(code: StatusCode, msg: &str) -> Response {
    (
        code,
        page(
            "Error",
            &format!(r#"<div class="card err">{}</div>"#, esc(msg)),
        ),
    )
        .into_response()
}

#[derive(Deserialize)]
struct HandleForm {
    handle: String,
    #[serde(default)]
    message: Option<String>,
}

async fn web_friend_add(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Form(f): Form<HandleForm>,
) -> Response {
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    match crate::friends::request(&st, &api::person(&a), &f.handle, f.message.as_deref()).await {
        Ok(crate::friends::RequestOutcome::Accepted) => {
            back(&format!("You and {} are now friends.", f.handle.trim()))
        }
        Ok(_) => back(&format!("Friend request sent to {}.", f.handle.trim())),
        Err(e) => back_err(e),
    }
}

async fn web_friend_action(
    State(st): State<AppState>,
    headers: HeaderMap,
    a: AuthUser,
    Path((handle, action)): Path<(String, String)>,
) -> Response {
    if let Err(e) = same_origin(&headers, &st) {
        return e.into_response();
    }
    let me = api::person(&a);
    let r = match action.as_str() {
        "accept" => crate::friends::respond(&st, &me, &handle, true)
            .await
            .map(|_| "Friend added."),
        "decline" => crate::friends::respond(&st, &me, &handle, false)
            .await
            .map(|_| "Request declined."),
        "remove" => crate::friends::remove(&st, &me, &handle)
            .await
            .map(|_| "Removed."),
        "block" => crate::friends::block(&st, &me, &handle)
            .await
            .map(|_| "Blocked. They can't see you or send you requests."),
        "unblock" => crate::friends::unblock(&st, &me, &handle)
            .await
            .map(|_| "Unblocked."),
        _ => return back_err(AppError::not_found()),
    };
    match r {
        Ok(m) => back(m),
        Err(e) => back_err(e),
    }
}
