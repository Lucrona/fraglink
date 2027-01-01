//! Website sessions live in HttpOnly cookies: which sign-ins set them, CSRF protection
//! for cookie-authenticated writes, the WebSocket, and moving an old localStorage token
//! into the cookie.

mod common;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use common::*;
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const PW: &str = "correct horse battery";
const CSRF: (&str, &str) = ("x-fraglink-csrf", "1");
const FROM_US: (&str, &str) = ("origin", ORIGIN);

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Resp {
    let mut b = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let body = match body {
        Some(v) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    send(app, b.body(body).unwrap()).await
}

fn set_cookies(r: &Resp) -> Vec<String> {
    r.headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

#[track_caller]
fn assert_signed_in(r: &Resp, secure: bool) {
    let c = set_cookies(r);
    assert_eq!(c.len(), 2, "{c:?} {}", r.text);
    let (session, hint) = (&c[0], &c[1]);
    assert!(session.starts_with("fl_session="), "{session}");
    assert!(hint.starts_with("fl_signed_in=1;"), "{hint}");
    for c in [session, hint] {
        assert!(c.contains("; Path=/;"), "{c}");
        assert!(c.contains("SameSite=Lax"), "{c}");
        assert!(!c.contains("Domain"), "{c}");
        assert_eq!(c.contains("Secure"), secure, "{c}");
    }
    assert!(session.contains("HttpOnly"), "{session}");
    assert!(!hint.contains("HttpOnly"), "{hint}");
}

#[track_caller]
fn assert_cleared(r: &Resp) {
    let c = set_cookies(r);
    assert_eq!(c.len(), 2, "{c:?}");
    assert!(c[0].starts_with("fl_session=;") && c[0].contains("Max-Age=0"));
    assert!(c[1].starts_with("fl_signed_in=;") && c[1].contains("Max-Age=0"));
}

/// Stored as `mfa` hashes backup codes: SHA-256 of the code without its dash.
async fn add_backup_code(pool: &PgPool, code: &str) {
    sqlx::query(
        "INSERT INTO mfa_backup_codes(user_id, code_hash)
         SELECT id, sha256(convert_to($1, 'UTF8')) FROM users",
    )
    .bind(code.replace('-', ""))
    .execute(pool)
    .await
    .unwrap();
}

fn signup_body(handle: &str) -> Value {
    json!({ "email": format!("{handle}@example.com"), "password": PW, "handle": handle,
            "birth_date": "1990-01-15" })
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn website_sign_ins_set_both_cookies(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let r = call(
        &app,
        "POST",
        "/api/v1/auth/signup",
        &[],
        Some(signup_body("jar")),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_signed_in(&r, false);
    assert!(set_cookies(&r)[0].contains("Max-Age=2592000"));
    assert_eq!(r.cookie().unwrap(), r.json()["token"].as_str().unwrap());

    let login = json!({ "email": "jar", "password": PW });
    let r = call(&app, "POST", "/api/v1/auth/login", &[], Some(login)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_signed_in(&r, false);

    let r = form(
        &app,
        "/login",
        None,
        Some(ORIGIN),
        "email=jar&password=correct+horse+battery",
    )
    .await;
    assert_signed_in(&r, false);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn cookies_are_secure_on_https(pool: PgPool) {
    let app = fraglink_server::router(state_with(pool, |c| {
        c.public_url = "https://playfraglink.com".into()
    }));
    let r = call(
        &app,
        "POST",
        "/api/v1/auth/signup",
        &[],
        Some(signup_body("tls")),
    )
    .await;
    assert_signed_in(&r, true);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn the_app_gets_no_cookies(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let r = call(
        &app,
        "POST",
        "/api/v1/device/signup",
        &[],
        Some(signup_body("desk")),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert!(set_cookies(&r).is_empty());
    let login = json!({ "login": "desk", "password": PW });
    let r = call(&app, "POST", "/api/v1/device/login", &[], Some(login)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(set_cookies(&r).is_empty());

    let web = signup(&app, "pairer@example.com", "pairer").await;
    let s = api(&app, "POST", "/api/v1/device/start", None, Some(json!({})))
        .await
        .json();
    api(
        &app,
        "POST",
        "/api/v1/device/approve",
        Some(&web),
        Some(json!({ "user_code": s["user_code"] })),
    )
    .await;
    let r = call(
        &app,
        "POST",
        "/api/v1/device/poll",
        &[],
        Some(json!({ "device_code": s["device_code"] })),
    )
    .await;
    assert_eq!(r.json()["status"], "approved", "{}", r.text);
    assert!(set_cookies(&r).is_empty());
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn the_second_step_sets_cookies_for_the_website_only(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "two@example.com", "twostep").await;
    sqlx::query(
        "INSERT INTO user_mfa(user_id, secret, enabled_at)
         SELECT id, '\\x0102030405'::bytea, now() FROM users",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (n, (path, body, cookies)) in [
        (
            "/api/v1/auth/login",
            json!({ "email": "twostep", "password": PW }),
            true,
        ),
        (
            "/api/v1/device/login",
            json!({ "login": "twostep", "password": PW }),
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let r = call(&app, "POST", path, &[], Some(body)).await;
        assert_eq!(r.json()["mfa_required"], true, "{}", r.text);
        assert!(set_cookies(&r).is_empty());
        let code = format!("abcde-{n:05}");
        add_backup_code(&pool, &code).await;
        let body = json!({ "mfa_token": r.json()["mfa_token"], "code": code });
        let r = call(&app, "POST", "/api/v1/auth/mfa", &[], Some(body)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        if cookies {
            assert_signed_in(&r, false);
        } else {
            assert!(set_cookies(&r).is_empty());
        }
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn cookie_writes_need_the_csrf_header_from_our_own_pages(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let t = signup(&app, "c@example.com", "csrf").await;
    let cookie = format!("fl_session={t}");
    let c = ("cookie", cookie.as_str());
    let path = "/api/v1/me/timezone";
    let body = || Some(json!({ "timezone": "Australia/Sydney" }));

    let r = call(&app, "GET", "/api/v1/me", &[c], None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");

    for (headers, error) in [
        (vec![c, FROM_US], "csrf_required"),
        (vec![c, FROM_US, ("x-fraglink-csrf", "0")], "csrf_required"),
        (
            vec![c, CSRF, ("origin", "https://evil.example")],
            "bad_origin",
        ),
        (
            vec![c, CSRF, ("referer", "https://evil.example/x")],
            "bad_origin",
        ),
        (
            vec![c, CSRF, FROM_US, ("sec-fetch-site", "cross-site")],
            "bad_origin",
        ),
        (vec![c, CSRF, ("sec-fetch-site", "same-site")], "bad_origin"),
        // a lower-case scheme is not a bearer sign-in, so the cookie is what counts
        (vec![c, ("authorization", "bearer x")], "csrf_required"),
    ] {
        let r = call(&app, "POST", path, &headers, body()).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{headers:?} {}", r.text);
        assert_eq!(r.json()["error"], error, "{headers:?}");
    }
    // uploads and deletes are writes too
    for (method, path) in [
        ("POST", "/api/v1/me/avatar"),
        ("DELETE", "/api/v1/friends/nobody"),
        ("POST", "/api/v1/auth/logout"),
    ] {
        let r = call(&app, method, path, &[c, FROM_US], None).await;
        assert_eq!(r.json()["error"], "csrf_required", "{method} {path}");
    }

    for headers in [
        vec![c, CSRF, FROM_US, ("sec-fetch-site", "same-origin")],
        vec![c, CSRF, ("referer", "http://localhost:8787/settings")],
        vec![c, CSRF],
    ] {
        let r = call(&app, "POST", path, &headers, body()).await;
        assert_eq!(r.status, StatusCode::OK, "{headers:?} {}", r.text);
    }

    // the app and API clients send a bearer token and need none of it
    let bearer = format!("Bearer {t}");
    let h = [
        ("authorization", bearer.as_str()),
        c,
        ("origin", "https://evil.example"),
    ];
    let r = call(&app, "GET", "/api/v1/me", &h, None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = call(
        &app,
        "POST",
        "/api/v1/friends/request",
        &h,
        Some(json!({ "handle": "csrf" })),
    )
    .await;
    assert_ne!(r.json()["error"], "csrf_required", "{}", r.text);
    assert_ne!(r.json()["error"], "bad_origin", "{}", r.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn plain_html_forms_without_a_session_write_still_work(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let t = signup(&app, "f@example.com", "forms").await;
    let r = form(&app, "/api/v1/form-fallback", Some(&t), Some(ORIGIN), "").await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.text);
    // the "link this account?" page posts a one-time token, not a session
    let r = form(
        &app,
        "/api/v1/connect/steam/confirm",
        Some(&t),
        Some(ORIGIN),
        "token=nope",
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn the_beta_site_counts_as_ours(pool: PgPool) {
    let app = fraglink_server::router(state_with(pool, |c| {
        c.public_url = "https://playfraglink.com".into()
    }));
    let t = signup(&app, "b@example.com", "beta").await;
    let cookie = format!("fl_session={t}");
    for (host, origin, ok) in [
        (
            "beta.playfraglink.com",
            "https://beta.playfraglink.com",
            true,
        ),
        ("playfraglink.com", "https://beta.playfraglink.com", false),
        ("beta.playfraglink.com", "https://evil.example", false),
    ] {
        let h = [
            ("cookie", cookie.as_str()),
            CSRF,
            ("host", host),
            ("origin", origin),
        ];
        let body = json!({ "timezone": "Australia/Sydney" });
        let r = call(&app, "POST", "/api/v1/me/timezone", &h, Some(body)).await;
        assert_eq!(r.status == StatusCode::OK, ok, "{host} {origin} {}", r.text);
    }
}

/// Another sign-in of the same account; returns its token.
async fn log_in(app: &Router, handle: &str) -> String {
    let body = json!({ "email": handle, "password": PW });
    let r = api(app, "POST", "/api/v1/auth/login", None, Some(body)).await;
    r.json()["token"].as_str().unwrap().to_string()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn signing_out_clears_the_cookies(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let first = signup(&app, "o@example.com", "outgoing").await;

    // a bearer caller never had cookies to clear
    let r = api(&app, "POST", "/api/v1/auth/logout", Some(&first), None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(set_cookies(&r).is_empty());

    for (method, path, body) in [
        ("POST", "/api/v1/auth/logout", None),
        (
            "POST",
            "/api/v1/me/sessions/revoke_all",
            Some(json!({ "include_current": true })),
        ),
        ("DELETE", "current", None),
        ("DELETE", "/api/v1/me", Some(json!({ "password": PW }))),
    ] {
        let t = log_in(&app, "outgoing").await;
        let cookie = format!("fl_session={t}");
        let path = if path == "current" {
            let r = api(&app, "GET", "/api/v1/me/sessions", Some(&t), None).await;
            let id = r.json()["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["current"] == true)
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string();
            format!("/api/v1/me/sessions/{id}")
        } else {
            path.to_string()
        };
        let h = [("cookie", cookie.as_str()), CSRF, FROM_US];
        let r = call(&app, method, &path, &h, body).await;
        assert!(r.status.is_success(), "{method} {path} {}", r.text);
        assert_cleared(&r);
        let r = call(&app, "GET", "/api/v1/me", &h, None).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

async fn migrate(app: &Router, token: &str, extra: &[(&str, &str)]) -> Resp {
    let bearer = format!("Bearer {token}");
    let mut h = vec![("authorization", bearer.as_str())];
    h.extend_from_slice(extra);
    call(app, "POST", "/api/v1/auth/cookie-session", &h, None).await
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn an_old_stored_token_becomes_the_cookie(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let t = signup(&app, "m@example.com", "mover").await;
    sqlx::query("UPDATE auth_tokens SET expires_at = now() + interval '1 day'")
        .execute(&pool)
        .await
        .unwrap();
    // two tabs at once
    let (a, b) = tokio::join!(
        migrate(&app, &t, &[CSRF, FROM_US]),
        migrate(&app, &t, &[CSRF, FROM_US])
    );
    for r in [a, b] {
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");
        assert_signed_in(&r, false);
        assert_eq!(r.cookie().unwrap(), t);
        let max_age: i64 = set_cookies(&r)[0]
            .split("Max-Age=")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!((86_000..=86_400).contains(&max_age), "{max_age}");
    }
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM auth_tokens")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);

    let r = migrate(&app, &t, &[FROM_US]).await;
    assert_eq!(r.json()["error"], "csrf_required", "{}", r.text);
    let r = migrate(&app, &t, &[CSRF, ("origin", "https://evil.example")]).await;
    assert_eq!(r.json()["error"], "bad_origin", "{}", r.text);
    assert!(set_cookies(&r).is_empty());
    // the cookie on its own can't be used here
    let cookie = format!("fl_session={t}");
    let h = [("cookie", cookie.as_str()), CSRF, FROM_US];
    let r = call(&app, "POST", "/api/v1/auth/cookie-session", &h, None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.text);

    let device = pair(&app, &t).await;
    let r = migrate(&app, &device, &[CSRF]).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    assert!(set_cookies(&r).is_empty());

    for kill in [
        "UPDATE users SET banned_at = now()",
        "UPDATE auth_tokens SET expires_at = now() - interval '1 second'",
        "UPDATE auth_tokens SET revoked_at = now()",
    ] {
        let t = signup(
            &app,
            &format!("k{}@example.com", kill.len()),
            &format!("k{}", kill.len()),
        )
        .await;
        sqlx::query(kill).execute(&pool).await.unwrap();
        let r = migrate(&app, &t, &[CSRF]).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{kill} {}", r.text);
        assert!(set_cookies(&r).is_empty());
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn the_websocket_takes_the_cookie_and_not_a_query_token(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let t = signup(&app, "s@example.com", "sock").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/ws", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let cookie = format!("fl_session={t}");
    for (query, headers, allowed) in [
        (format!("?token={t}"), vec![("origin", ORIGIN)], false),
        (String::new(), vec![("cookie", cookie.as_str())], false),
        (
            String::new(),
            vec![("cookie", cookie.as_str()), FROM_US],
            true,
        ),
    ] {
        let mut req = format!("{url}{query}").into_client_request().unwrap();
        for (k, v) in &headers {
            req.headers_mut().insert(*k, v.parse().unwrap());
        }
        let r = tokio_tungstenite::connect_async(req).await;
        assert_eq!(r.is_ok(), allowed, "{query} {headers:?}");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn staff_tools_work_with_the_cookie_and_writes_need_the_header(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let t = signup(&app, "st@example.com", "staffer").await;
    sqlx::query("UPDATE users SET role = 'owner'")
        .execute(&pool)
        .await
        .unwrap();
    let cookie = format!("fl_session={t}");
    let c = ("cookie", cookie.as_str());
    let r = call(&app, "GET", "/api/v1/admin/me", &[c], None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = call(
        &app,
        "POST",
        "/api/v1/admin/news-image",
        &[c, FROM_US],
        None,
    )
    .await;
    assert_eq!(r.json()["error"], "csrf_required", "{}", r.text);
    // HQ requests carry their own CSRF token; a website cookie alongside changes nothing
    let h = [c, ("x-fraglink-hq", "1"), FROM_US];
    let r = call(&app, "POST", "/api/v1/admin/news-image", &h, None).await;
    assert_ne!(r.json()["error"], "csrf_required", "{}", r.text);
    assert_ne!(r.status, StatusCode::OK, "{}", r.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn turning_two_step_off_ends_the_other_sign_ins(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let mine = signup(&app, "td@example.com", "turnoff").await;
    let login = json!({ "email": "turnoff", "password": PW });
    let r = api(&app, "POST", "/api/v1/auth/login", None, Some(login)).await;
    let other = r.json()["token"].as_str().unwrap().to_string();
    sqlx::query(
        "INSERT INTO user_mfa(user_id, secret, enabled_at)
         SELECT id, '\\x0102030405'::bytea, now() FROM users",
    )
    .execute(&pool)
    .await
    .unwrap();
    add_backup_code(&pool, "abcde-fghij").await;
    let body = json!({ "password": PW, "code": "abcde-fghij" });
    let r = api(
        &app,
        "POST",
        "/api/v1/me/mfa/disable",
        Some(&mine),
        Some(body),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    for (t, want) in [(mine, StatusCode::OK), (other, StatusCode::UNAUTHORIZED)] {
        let r = api(&app, "GET", "/api/v1/me", Some(&t), None).await;
        assert_eq!(r.status, want, "{}", r.text);
    }
}
