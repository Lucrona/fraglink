//! HQ admin sessions (step 1) and account suspension (step 4).
mod common;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use common::*;
use serde_json::{json, Value};
use sqlx::PgPool;

const PW: &str = "correct horse battery";
const ORIGIN: &str = "http://localhost:8787";

fn code_now(secret_b32: &str) -> String {
    let s = base32_decode(&secret_b32.replace(' ', ""));
    let step = fraglink_server::mfa::current_step();
    format!("{:06}", fraglink_server::mfa::totp_at(&s, step))
}

fn base32_decode(s: &str) -> Vec<u8> {
    let a = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut buf, mut bits, mut out) = (0u32, 0u32, vec![]);
    for c in s.bytes() {
        let v = a.iter().position(|x| *x == c).unwrap() as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push((buf >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    out
}

async fn set_role(pool: &PgPool, handle: &str, role: Option<&str>) {
    sqlx::query("UPDATE users SET role = $2 WHERE handle = $1")
        .bind(handle)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
}

async fn uid(pool: &PgPool, handle: &str) -> uuid::Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn enable_mfa(app: &axum::Router, token: &str) -> (String, Vec<String>) {
    let s = api(
        app,
        "POST",
        "/api/v1/me/mfa/setup",
        Some(token),
        Some(json!({"password": PW})),
    )
    .await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.text);
    let secret = s.json()["secret"].as_str().unwrap().to_string();
    let leftover = 30 - chrono::Utc::now().timestamp().rem_euclid(30);
    if leftover <= 2 {
        tokio::time::sleep(std::time::Duration::from_secs(leftover as u64 + 1)).await;
    }
    let e = api(
        app,
        "POST",
        "/api/v1/me/mfa/enable",
        Some(token),
        Some(json!({"code": code_now(&secret)})),
    )
    .await;
    assert_eq!(e.status, StatusCode::OK, "{}", e.text);
    let codes: Vec<String> = e.json()["backup_codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect();
    (secret, codes)
}

struct HqCall<'a> {
    method: &'a str,
    path: &'a str,
    cookie: Option<&'a str>,
    csrf: Option<&'a str>,
    hq: bool,
    origin: Option<&'a str>,
    body: Option<Value>,
}

async fn hq(app: &axum::Router, c: HqCall<'_>) -> common::Resp {
    let mut b = Request::builder().method(c.method).uri(c.path);
    if let Some(cookie) = c.cookie {
        b = b.header(header::COOKIE, format!("fl_hq={cookie}"));
    }
    if c.hq {
        b = b.header("x-fraglink-hq", "1");
    }
    if let Some(csrf) = c.csrf {
        b = b.header("x-csrf-token", csrf);
    }
    if let Some(origin) = c.origin {
        b = b.header("origin", origin);
    }
    if matches!(c.path, "/api/v1/hq/login" | "/api/v1/hq/mfa") {
        let (pre, token) = hq_presign(app).await;
        b = b
            .header(header::COOKIE, format!("fl_hq_pre={pre}"))
            .header("x-csrf-token", token);
    }
    let req = match c.body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    send(app, req).await
}

fn hq_cookie(r: &common::Resp) -> String {
    let c = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    c.split(';')
        .next()
        .unwrap()
        .strip_prefix("fl_hq=")
        .unwrap()
        .to_string()
}

async fn hq_login(app: &axum::Router, login: &str, code: &str) -> (String, String) {
    let l = hq(
        app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/login",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"email": login, "password": PW})),
        },
    )
    .await;
    assert_eq!(l.status, StatusCode::OK, "{}", l.text);
    assert_eq!(l.json()["mfa_required"], true);
    let ticket = l.json()["mfa_token"].as_str().unwrap().to_string();
    let m = hq(
        app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/mfa",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"mfa_token": ticket, "code": code})),
        },
    )
    .await;
    assert_eq!(m.status, StatusCode::OK, "{}", m.text);
    let cookie = hq_cookie(&m);
    let set = m.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set.contains("HttpOnly"), "{set}");
    assert!(set.contains("Secure"), "{set}");
    assert!(set.contains("SameSite=Strict"), "{set}");
    assert!(set.contains("Path=/"), "{set}");
    (cookie, m.json()["csrf"].as_str().unwrap().to_string())
}

async fn staff_hq(
    app: &axum::Router,
    method: &str,
    path: &str,
    cookie: &str,
    csrf: &str,
    body: Option<Value>,
) -> common::Resp {
    hq(
        app,
        HqCall {
            method,
            path,
            cookie: Some(cookie),
            csrf: Some(csrf),
            hq: true,
            origin: Some(ORIGIN),
            body,
        },
    )
    .await
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_login_mfa_and_refusals(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let owner_tok = signup(&app, "o@example.com", "hqowner").await;
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    let mod_tok = signup(&app, "m@example.com", "hqmod").await;
    let user_tok = signup(&app, "u@example.com", "hquser").await;
    let plain_admin = signup(&app, "p@example.com", "hqplain").await;
    set_role(&pool, "hqowner", Some("owner")).await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    set_role(&pool, "hqmod", Some("moderator")).await;
    set_role(&pool, "hqplain", Some("admin")).await;
    let (_s, owner_codes) = enable_mfa(&app, &owner_tok).await;
    let (_s, admin_codes) = enable_mfa(&app, &admin_tok).await;
    let (_s, _mod_codes) = enable_mfa(&app, &mod_tok).await;
    let _ = user_tok;
    let _ = plain_admin;

    let bad = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/login",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"email": "hqadmin", "password": "wrong password"})),
        },
    )
    .await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED, "{}", bad.text);

    for (who, reason) in [
        ("hqmod", "not_hq_role"),
        ("hquser", "not_hq_role"),
        ("hqplain", "mfa_off"),
    ] {
        let r = hq(
            &app,
            HqCall {
                method: "POST",
                path: "/api/v1/hq/login",
                cookie: None,
                csrf: None,
                hq: false,
                origin: Some(ORIGIN),
                body: Some(json!({"email": who, "password": PW})),
            },
        )
        .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{who}: {}", r.text);
        assert_eq!(r.json()["error"], "signin_failed");
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM admin_audit WHERE action = 'hq.login_refused' AND actor_handle = $1 AND after->>'reason' = $2",
        )
        .bind(who)
        .bind(reason)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(n, 1, "{who} should be audited");
    }

    let l = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/login",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"email": "hqadmin", "password": PW})),
        },
    )
    .await;
    assert_eq!(l.json()["mfa_required"], true);
    assert!(l.headers.get(header::SET_COOKIE).is_none());
    let ticket = l.json()["mfa_token"].as_str().unwrap().to_string();
    let wrong = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/mfa",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"mfa_token": ticket, "code": "000000"})),
        },
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED, "{}", wrong.text);

    let (cookie, csrf) = hq_login(&app, "hqadmin", &admin_codes[0]).await;
    let sess = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(sess.status, StatusCode::OK, "{}", sess.text);
    assert_eq!(sess.json()["role"], "admin");

    let (ocookie, _) = hq_login(&app, "hqowner", &owner_codes[0]).await;
    let osess = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&ocookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(osess.json()["role"], "owner");

    // backup code login
    let l = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/login",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"email": "hqadmin", "password": PW})),
        },
    )
    .await;
    let ticket = l.json()["mfa_token"].as_str().unwrap().to_string();
    sqlx::query("UPDATE mfa_tickets SET expires_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    let expired = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/mfa",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"mfa_token": ticket, "code": admin_codes[1]})),
        },
    )
    .await;
    assert_eq!(expired.status, StatusCode::UNAUTHORIZED, "{}", expired.text);
    assert_eq!(expired.json()["error"], "mfa_expired");

    let _ = csrf;
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_rate_limit_csrf_expiry_and_step_up(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    signup(&app, "u@example.com", "hquser").await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let (_s, codes) = enable_mfa(&app, &admin_tok).await;

    for _ in 0..5 {
        let r = hq(
            &app,
            HqCall {
                method: "POST",
                path: "/api/v1/hq/login",
                cookie: None,
                csrf: None,
                hq: false,
                origin: Some(ORIGIN),
                body: Some(json!({"email": "hqadmin", "password": "wrong password"})),
            },
        )
        .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.text);
    }
    let locked = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/login",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"email": "hqadmin", "password": PW})),
        },
    )
    .await;
    assert_eq!(
        locked.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        locked.text
    );
    let retry: u64 = locked
        .headers
        .get(header::RETRY_AFTER)
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&retry), "{retry}");

    // fresh account for the rest (the first is limited)
    let admin2 = signup(&app, "b@example.com", "hqadmin2").await;
    set_role(&pool, "hqadmin2", Some("admin")).await;
    let (_s, codes2) = enable_mfa(&app, &admin2).await;
    let (cookie, csrf) = hq_login(&app, "hqadmin2", &codes2[0]).await;
    let uid_user = uid(&pool, "hquser").await;

    let missing = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/logout",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({})),
        },
    )
    .await;
    assert_eq!(missing.status, StatusCode::FORBIDDEN, "{}", missing.text);
    assert_eq!(missing.json()["error"], "csrf");

    let wrong = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/logout",
            cookie: Some(&cookie),
            csrf: Some("not-the-token"),
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({})),
        },
    )
    .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN, "{}", wrong.text);

    let no_step = staff_hq(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{uid_user}/ban"),
        &cookie,
        &csrf,
        Some(json!({"reason": "test"})),
    )
    .await;
    assert_eq!(no_step.status, StatusCode::FORBIDDEN, "{}", no_step.text);
    assert_eq!(no_step.json()["error"], "step_up_required");

    let step = staff_hq(
        &app,
        "POST",
        "/api/v1/hq/step-up",
        &cookie,
        &csrf,
        Some(json!({"password": PW, "code": codes2[1]})),
    )
    .await;
    assert_eq!(step.status, StatusCode::OK, "{}", step.text);

    let banned = staff_hq(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{uid_user}/ban"),
        &cookie,
        &csrf,
        Some(json!({"reason": "test"})),
    )
    .await;
    assert_eq!(banned.status, StatusCode::OK, "{}", banned.text);

    sqlx::query("UPDATE hq_sessions SET last_seen_at = now() - interval '31 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    let idle = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(idle.status, StatusCode::UNAUTHORIZED, "{}", idle.text);

    let (cookie, csrf) = hq_login(&app, "hqadmin2", &codes2[2]).await;
    sqlx::query("UPDATE hq_sessions SET created_at = now() - interval '13 hours', expires_at = now() - interval '1 hour'")
        .execute(&pool)
        .await
        .unwrap();
    let abs = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(abs.status, StatusCode::UNAUTHORIZED, "{}", abs.text);
    let _ = csrf;
    let _ = codes;
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn website_bearer_admin_still_works_for_moderators(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let moder = signup(&app, "m@example.com", "hqmod").await;
    signup(&app, "u@example.com", "hquser").await;
    set_role(&pool, "hqmod", Some("moderator")).await;
    let me = api(&app, "GET", "/api/v1/admin/me", Some(&moder), None).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text);
    assert_eq!(me.json()["role"], "moderator");
    let id = uid(&pool, "hquser").await;
    let ban = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{id}/ban"),
        Some(&moder),
        Some(json!({"reason": "spam"})),
    )
    .await;
    assert_eq!(ban.status, StatusCode::OK, "{}", ban.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn suspend_unsuspend_revoke_and_owner_protections(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let owner = signup(&app, "o@example.com", "hqowner").await;
    let admin = signup(&app, "a@example.com", "hqadmin").await;
    let user = signup(&app, "u@example.com", "hquser").await;
    set_role(&pool, "hqowner", Some("owner")).await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let owner_id = uid(&pool, "hqowner").await;
    let admin_id = uid(&pool, "hqadmin").await;
    let user_id = uid(&pool, "hquser").await;

    let own = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{owner_id}/suspend"),
        Some(&admin),
        Some(json!({"reason": "nope"})),
    )
    .await;
    assert_eq!(own.status, StatusCode::FORBIDDEN, "{}", own.text);

    let self_s = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{admin_id}/suspend"),
        Some(&admin),
        Some(json!({"reason": "nope"})),
    )
    .await;
    assert_eq!(self_s.status, StatusCode::FORBIDDEN, "{}", self_s.text);

    let s = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{user_id}/suspend"),
        Some(&admin),
        Some(json!({"reason": "cooldown", "until": "2099-01-01T00:00:00Z"})),
    )
    .await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.text);

    let login = api(
        &app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({"email": "hquser", "password": PW})),
    )
    .await;
    assert_eq!(login.status, StatusCode::FORBIDDEN, "{}", login.text);
    assert_eq!(login.json()["error"], "account_suspended");

    let me = api(&app, "GET", "/api/v1/me", Some(&user), None).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED, "{}", me.text);

    let profile = api(
        &app,
        "GET",
        "/api/v1/users/hquser/profile",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(profile.status, StatusCode::NOT_FOUND, "{}", profile.text);

    let list = api(
        &app,
        "GET",
        "/api/v1/admin/users?q=&filter=suspended",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text);
    let body = list.json();
    let handles: Vec<&str> = body["users"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["handle"].as_str().unwrap())
        .collect();
    assert!(handles.contains(&"hquser"), "{body:?}");

    let uns = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{user_id}/unsuspend"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(uns.status, StatusCode::OK, "{}", uns.text);

    let login = api(
        &app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({"email": "hquser", "password": PW})),
    )
    .await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.text);
    let tok = login.json()["token"].as_str().unwrap().to_string();

    let tokens: uuid::Uuid = sqlx::query_scalar(
        "SELECT id FROM auth_tokens WHERE user_id = $1 AND revoked_at IS NULL LIMIT 1",
    )
    .bind(user_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let one = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{user_id}/tokens/{tokens}/revoke"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.text);

    let again = api(
        &app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({"email": "hquser", "password": PW})),
    )
    .await;
    let tok2 = again.json()["token"].as_str().unwrap().to_string();
    let all = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{user_id}/revoke_all"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.text);
    let me = api(&app, "GET", "/api/v1/me", Some(&tok2), None).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED, "{}", me.text);
    let _ = tok;
    let _ = owner;
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn expired_suspension_lifts_on_sign_in_and_maintenance(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "u@example.com", "hquser").await;
    signup(&app, "v@example.com", "hqother").await;
    sqlx::query(
        "UPDATE users SET suspended_at = now() - interval '2 days',
                          suspended_until = now() - interval '1 hour',
                          suspend_reason = 'done'
         WHERE handle = 'hquser'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let login = api(
        &app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({"email": "hquser", "password": PW})),
    )
    .await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.text);
    let left: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT suspended_at FROM users WHERE handle = 'hquser'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(left.is_none());

    sqlx::query(
        "UPDATE users SET suspended_at = now() - interval '2 days',
                          suspended_until = now() - interval '1 hour'
         WHERE handle = 'hqother'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let st = state(pool.clone());
    let n = fraglink_server::hq::lift_expired_suspensions(&st)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_sessions_revoked_on_password_reset_and_role_removal(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let owner_tok = signup(&app, "o@example.com", "hqowner").await;
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    set_role(&pool, "hqowner", Some("owner")).await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let (_s, codes) = enable_mfa(&app, &admin_tok).await;
    let (cookie, _) = hq_login(&app, "hqadmin", &codes[0]).await;
    let admin_id = uid(&pool, "hqadmin").await;

    let reset = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{admin_id}/reset_password"),
        Some(&owner_tok),
        None,
    )
    .await;
    assert_eq!(reset.status, StatusCode::OK, "{}", reset.text);
    let sess = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(sess.status, StatusCode::UNAUTHORIZED, "{}", sess.text);

    sqlx::query("UPDATE users SET password_hash = (SELECT password_hash FROM users WHERE handle = 'hqowner') WHERE handle = 'hqadmin'")
        .execute(&pool)
        .await
        .unwrap();
    let (cookie, _) = hq_login(&app, "hqadmin", &codes[1]).await;
    let drop = api(
        &app,
        "POST",
        "/api/v1/admin/staff",
        Some(&owner_tok),
        Some(json!({"handle": "hqadmin", "role": "none"})),
    )
    .await;
    assert_eq!(drop.status, StatusCode::OK, "{}", drop.text);
    let sess = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(sess.status, StatusCode::UNAUTHORIZED, "{}", sess.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_step_up_locks_wrong_passwords(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let (_s, codes) = enable_mfa(&app, &admin_tok).await;
    let (cookie, csrf) = hq_login(&app, "hqadmin", &codes[0]).await;

    for i in 0..10 {
        let r = staff_hq(
            &app,
            "POST",
            "/api/v1/hq/step-up",
            &cookie,
            &csrf,
            Some(json!({"password": "wrong password", "code": codes[1]})),
        )
        .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{i}: {}", r.text);
        assert_eq!(r.json()["error"], "wrong_password");
    }
    let locked = staff_hq(
        &app,
        "POST",
        "/api/v1/hq/step-up",
        &cookie,
        &csrf,
        Some(json!({"password": PW, "code": codes[1]})),
    )
    .await;
    // the tenth failure locked the account, which ends its HQ session
    assert_eq!(locked.status, StatusCode::UNAUTHORIZED, "{}", locked.text);
    let live: i64 = sqlx::query_scalar("SELECT count(*) FROM hq_sessions WHERE revoked_at IS NULL")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(live, 0);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn token_auth_treats_expired_suspension_as_open_without_global_cleanup(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "a@example.com", "hqone").await;
    signup(&app, "b@example.com", "hqtwo").await;
    sqlx::query(
        "UPDATE users SET suspended_at = now() - interval '2 days',
                          suspended_until = now() - interval '1 hour'
         WHERE handle IN ('hqone', 'hqtwo')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let me = api(&app, "GET", "/api/v1/me", Some(&a), None).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text);

    let other: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT suspended_at FROM users WHERE handle = 'hqtwo'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        other.is_some(),
        "token auth must not lift every expired suspension"
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_session_stops_when_account_is_age_paused(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let (_s, codes) = enable_mfa(&app, &admin_tok).await;
    let (cookie, _) = hq_login(&app, "hqadmin", &codes[0]).await;
    let admin_id = uid(&pool, "hqadmin").await;

    let st = state(pool.clone());
    fraglink_server::account::pause_for_age_review(&st, admin_id)
        .await
        .unwrap();

    let live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM hq_sessions WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(admin_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(live, 0, "age pause must revoke HQ sessions");

    let sess = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(sess.status, StatusCode::UNAUTHORIZED, "{}", sess.text);

    // even if a session row were left behind, lookup still refuses a paused account
    sqlx::query("UPDATE hq_sessions SET revoked_at = NULL WHERE user_id = $1")
        .bind(admin_id)
        .execute(&pool)
        .await
        .unwrap();
    let sess = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(sess.status, StatusCode::UNAUTHORIZED, "{}", sess.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_mutating_admin_writes_need_step_up_except_allowlist(pool: PgPool) {
    use axum::http::Method;
    use fraglink_server::hq::{needs_step_up, STEP_UP_ALLOWLIST};

    assert!(!needs_step_up(&Method::GET, "/api/v1/admin/users"));
    assert!(!needs_step_up(&Method::POST, "/api/v1/hq/logout"));
    for path in STEP_UP_ALLOWLIST {
        assert!(
            !needs_step_up(&Method::POST, path),
            "allowlisted write still requires step-up: {path}"
        );
    }
    assert!(needs_step_up(
        &Method::POST,
        "/api/v1/admin/users/00000000-0000-0000-0000-000000000001/open_session/close"
    ));

    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    signup(&app, "u@example.com", "hquser").await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let (_s, codes) = enable_mfa(&app, &admin_tok).await;
    let (cookie, csrf) = hq_login(&app, "hqadmin", &codes[0]).await;
    let uid_user = uid(&pool, "hquser").await;
    let dummy = "00000000-0000-0000-0000-000000000001";

    // One destructive write from every admin module that accepts HQ staff.
    let routes = [
        (
            "POST",
            format!("/api/v1/admin/users/{uid_user}/ban"),
            json!({"reason": "test"}),
        ),
        (
            "POST",
            format!("/api/v1/admin/users/{uid_user}/open_session/close"),
            json!({"reason": "test", "keep": false}),
        ),
        (
            "POST",
            "/api/v1/admin/hours/flags/review".into(),
            json!({"user_id": uid_user}),
        ),
        (
            "POST",
            "/api/v1/admin/suggested-merge/link".into(),
            json!({}),
        ),
        ("POST", "/api/v1/admin/undo".into(), json!({})),
        ("POST", "/api/v1/admin/games-history".into(), json!({})),
        (
            "POST",
            format!("/api/v1/admin/game-requests/{dummy}/approve"),
            json!({}),
        ),
        ("POST", "/api/v1/admin/games/steam-1/page".into(), json!({})),
        ("POST", "/api/v1/admin/polls".into(), json!({})),
        ("POST", "/api/v1/admin/news".into(), json!({})),
        ("POST", "/api/v1/admin/incidents".into(), json!({})),
        ("POST", "/api/v1/admin/detection".into(), json!({})),
        (
            "POST",
            format!("/api/v1/admin/merge_suggestions/{dummy}/dismiss"),
            json!({}),
        ),
        ("POST", "/api/v1/admin/staff".into(), json!({})),
        (
            "DELETE",
            format!("/api/v1/admin/users/{uid_user}/sessions/{dummy}"),
            json!({}),
        ),
        (
            "POST",
            format!("/api/v1/admin/users/{uid_user}/delete"),
            json!({"confirm": "hquser"}),
        ),
    ];
    for (method, path, body) in routes {
        let r = staff_hq(&app, method, &path, &cookie, &csrf, Some(body)).await;
        assert_eq!(
            r.status,
            StatusCode::FORBIDDEN,
            "{method} {path}: {}",
            r.text
        );
        assert_eq!(
            r.json()["error"],
            "step_up_required",
            "{method} {path}: {}",
            r.text
        );
    }

    let preview = staff_hq(
        &app,
        "POST",
        "/api/v1/admin/markdown/preview",
        &cookie,
        &csrf,
        Some(json!({"kind": "news", "body": "hello"})),
    )
    .await;
    assert_ne!(
        preview.json()["error"],
        "step_up_required",
        "{}",
        preview.text
    );

    let detect = staff_hq(
        &app,
        "POST",
        "/api/v1/admin/detect-test",
        &cookie,
        &csrf,
        Some(json!({"exe": "Wow.exe"})),
    )
    .await;
    assert_ne!(
        detect.json()["error"],
        "step_up_required",
        "{}",
        detect.text
    );

    let bulk = staff_hq(
        &app,
        "POST",
        "/api/v1/admin/bulk/preview",
        &cookie,
        &csrf,
        Some(json!({"lifecycle": "live", "ids": []})),
    )
    .await;
    assert_ne!(bulk.json()["error"], "step_up_required", "{}", bulk.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_sessions_purged_after_thirty_days(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let (_s, codes) = enable_mfa(&app, &admin_tok).await;
    let (_cookie, _) = hq_login(&app, "hqadmin", &codes[0]).await;
    let admin_id = uid(&pool, "hqadmin").await;

    sqlx::query(
        "INSERT INTO hq_sessions(id, user_id, token_hash, csrf_hash, expires_at, revoked_at, ip, user_agent)
         VALUES
         ($1, $4, $5, $6, now() + interval '1 hour', now() - interval '31 days', '1.1.1.1', 'old-logout'),
         ($2, $4, $7, $6, now() - interval '31 days', NULL, '1.1.1.1', 'old-expiry'),
         ($3, $4, $8, $6, now() + interval '1 hour', now() - interval '10 days', '1.1.1.1', 'recent-logout')",
    )
    .bind(uuid::Uuid::new_v4())
    .bind(uuid::Uuid::new_v4())
    .bind(uuid::Uuid::new_v4())
    .bind(admin_id)
    .bind(vec![1u8; 32])
    .bind(vec![2u8; 32])
    .bind(vec![3u8; 32])
    .bind(vec![4u8; 32])
    .execute(&pool)
    .await
    .unwrap();

    let st = state(pool.clone());
    let n = fraglink_server::hq::purge_sessions(&st).await.unwrap();
    assert_eq!(n, 2);

    let left: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT user_agent FROM hq_sessions WHERE user_id = $1 ORDER BY user_agent",
    )
    .bind(admin_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        left.iter().any(|ua| ua.as_deref() == Some("recent-logout")),
        "{left:?}"
    );
    assert!(
        !left.iter().any(|ua| ua.as_deref() == Some("old-logout")),
        "{left:?}"
    );
    assert!(
        !left.iter().any(|ua| ua.as_deref() == Some("old-expiry")),
        "{left:?}"
    );
    let live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM hq_sessions WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(admin_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(live, 1, "a live HQ session must survive the purge");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_sessions_revoked_on_email_change(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let (_s, codes) = enable_mfa(&app, &admin_tok).await;
    let (cookie, _) = hq_login(&app, "hqadmin", &codes[0]).await;

    let changed = api(
        &app,
        "POST",
        "/api/v1/me/email",
        Some(&admin_tok),
        Some(json!({"current_password": PW, "new_email": "hqadmin.new@example.com"})),
    )
    .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);

    let sess = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(sess.status, StatusCode::UNAUTHORIZED, "{}", sess.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_sessions_revoked_when_two_step_is_enabled(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let admin_id = uid(&pool, "hqadmin").await;

    // HQ sign-in needs two-step already on, so plant a live HQ row and then
    // turn two-step on from the website. Enable must revoke that HQ session.
    sqlx::query(
        "INSERT INTO hq_sessions(id, user_id, token_hash, csrf_hash, expires_at, ip, user_agent)
         VALUES($1, $2, $3, $4, now() + interval '1 hour', '1.1.1.1', 'enable-test')",
    )
    .bind(uuid::Uuid::new_v4())
    .bind(admin_id)
    .bind(vec![9u8; 32])
    .bind(vec![8u8; 32])
    .execute(&pool)
    .await
    .unwrap();

    let setup = api(
        &app,
        "POST",
        "/api/v1/me/mfa/setup",
        Some(&admin_tok),
        Some(json!({"password": PW})),
    )
    .await;
    assert_eq!(setup.status, StatusCode::OK, "{}", setup.text);
    let leftover = 30 - chrono::Utc::now().timestamp().rem_euclid(30);
    if leftover <= 2 {
        tokio::time::sleep(std::time::Duration::from_secs(leftover as u64 + 1)).await;
    }
    let secret = setup.json()["secret"].as_str().unwrap().to_string();
    let en = api(
        &app,
        "POST",
        "/api/v1/me/mfa/enable",
        Some(&admin_tok),
        Some(json!({"code": code_now(&secret)})),
    )
    .await;
    assert_eq!(en.status, StatusCode::OK, "{}", en.text);

    let live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM hq_sessions WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(admin_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(live, 0, "enabling two-step must revoke HQ sessions");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hq_sign_in_cancels_pending_account_deletion(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "a@example.com", "hqadmin").await;
    set_role(&pool, "hqadmin", Some("admin")).await;
    let (_s, codes) = enable_mfa(&app, &admin_tok).await;
    sqlx::query(
        "UPDATE users SET delete_after = now() + interval '7 days' WHERE handle = 'hqadmin'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let password = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/login",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"email": "hqadmin", "password": PW})),
        },
    )
    .await;
    assert_eq!(password.status, StatusCode::OK, "{}", password.text);
    assert_eq!(password.json()["mfa_required"], true);
    assert_eq!(password.json()["deletion_cancelled"], false);
    let pending: bool =
        sqlx::query_scalar("SELECT delete_after IS NOT NULL FROM users WHERE handle = 'hqadmin'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(pending, "the HQ password step must not cancel deletion");

    let ticket = password.json()["mfa_token"].as_str().unwrap().to_string();
    let done = hq(
        &app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/mfa",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"mfa_token": ticket, "code": codes[0]})),
        },
    )
    .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text);
    assert_eq!(done.json()["deletion_cancelled"], true);
    let pending: bool =
        sqlx::query_scalar("SELECT delete_after IS NOT NULL FROM users WHERE handle = 'hqadmin'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!pending, "a completed HQ sign-in must cancel deletion");

    let cookie = hq_cookie(&done);
    let sess = hq(
        &app,
        HqCall {
            method: "GET",
            path: "/api/v1/hq/session",
            cookie: Some(&cookie),
            csrf: None,
            hq: false,
            origin: None,
            body: None,
        },
    )
    .await;
    assert_eq!(sess.status, StatusCode::OK, "{}", sess.text);
}
