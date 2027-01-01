//! Security hardening: sign-in revocation, device token scope, rate limits, headers
//! and privacy.

mod common;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use common::*;
use serde_json::json;
use sqlx::PgPool;

const PW: &str = "correct horse battery";

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn device_tokens_cannot_use_web_or_staff_endpoints(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let web = signup(&app, "o@example.com", "owner").await;
    sqlx::query("UPDATE users SET role = 'owner' WHERE handle = 'owner'")
        .execute(&pool)
        .await
        .unwrap();
    let dev = pair(&app, &web).await;
    // what the app needs still works
    for path in ["/api/v1/me", "/api/v1/friends", "/api/v1/stats"] {
        let r = api(&app, "GET", path, Some(&dev), None).await;
        assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.text);
    }
    for (method, path) in [
        ("GET", "/api/v1/me/sessions"),
        ("POST", "/api/v1/me/sessions/revoke_all"),
        ("POST", "/api/v1/device/approve"),
        ("POST", "/api/v1/me/mfa/setup"),
    ] {
        let body = (method == "POST").then(|| json!({ "password": PW, "user_code": "x" }));
        let r = api(&app, method, path, Some(&dev), body).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{path}: {}", r.text);
    }
    let r = api(&app, "GET", "/api/v1/admin/me", Some(&dev), None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    let r = api(&app, "GET", "/api/v1/admin/me", Some(&web), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_password_reset_uses_up_every_pending_way_in(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let web = signup(&app, "r@example.com", "resetter").await;
    let (uid,): (uuid::Uuid,) = sqlx::query_as("SELECT id FROM users WHERE handle = 'resetter'")
        .fetch_one(&pool)
        .await
        .unwrap();
    // two reset links, and a pairing code approved but not yet collected
    let mut links = Vec::new();
    for _ in 0..2 {
        let (token, hash) = fraglink_server::auth::new_token();
        sqlx::query(
            "INSERT INTO email_tokens(token_hash, user_id, purpose, email, expires_at)
             VALUES($1, $2, 'reset', 'r@example.com', now() + interval '1 hour')",
        )
        .bind(hash)
        .bind(uid)
        .execute(&pool)
        .await
        .unwrap();
        links.push(token);
    }
    let code = api(&app, "POST", "/api/v1/device/start", None, Some(json!({})))
        .await
        .json();
    let r = api(
        &app,
        "POST",
        "/api/v1/device/approve",
        Some(&web),
        Some(json!({ "user_code": code["user_code"] })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    let reset = |t: String| {
        let app = app.clone();
        async move {
            api(
                &app,
                "POST",
                "/api/v1/auth/reset",
                None,
                Some(json!({ "token": t, "password": "a brand new password" })),
            )
            .await
        }
    };
    assert_eq!(reset(links[0].clone()).await.status, StatusCode::OK);
    assert_eq!(
        reset(links[1].clone()).await.status,
        StatusCode::BAD_REQUEST
    );
    let r = api(&app, "GET", "/api/v1/me", Some(&web), None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = api(
        &app,
        "POST",
        "/api/v1/device/poll",
        None,
        Some(json!({ "device_code": code["device_code"] })),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn parallel_guesses_cannot_pass_the_failure_limit(pool: PgPool) {
    let st = state(pool);
    let app = fraglink_server::router(st.clone());
    signup(&app, "p@example.com", "parallel").await;
    let guesses = (0..30).map(|_| fraglink_server::auth::check_login(&st, "parallel", "wrong one"));
    let results = futures_util::future::join_all(guesses).await;
    let checked = results
        .iter()
        .filter(|r| r.as_ref().is_err_and(|e| e.code == "bad_credentials"))
        .count();
    assert_eq!(checked, 10);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn successful_sign_ins_do_not_count_as_failures(pool: PgPool) {
    let st = state(pool);
    let app = fraglink_server::router(st.clone());
    signup(&app, "s@example.com", "steady").await;
    for _ in 0..15 {
        assert!(fraglink_server::auth::check_login(&st, "steady", PW)
            .await
            .is_ok());
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn responses_carry_security_headers_and_logout_clears_the_cookie(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let t = signup(&app, "h@example.com", "headers").await;
    let r = api(&app, "GET", "/api/v1/me", Some(&t), None).await;
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("cache-control", "no-store"),
    ] {
        assert_eq!(r.headers.get(name).unwrap(), value, "{name}");
    }
    assert!(r.headers.contains_key("permissions-policy"));
    assert!(!r.headers.contains_key("access-control-allow-origin"));

    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/logout")
        .header(header::COOKIE, format!("fl_session={t}"))
        .header("origin", ORIGIN)
        .header("x-fraglink-csrf", "1")
        .body(Body::empty())
        .unwrap();
    let r = send(&app, req).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let cookie = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(cookie.starts_with("fl_session=;") && cookie.contains("Max-Age=0"));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_direct_caller_cannot_choose_its_ip(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let peer: std::net::SocketAddr = "203.0.113.50:40000".parse().unwrap();
    let mut last = StatusCode::OK;
    // a new made-up address every time must still count as one caller (30 per 10 minutes)
    for i in 0..31 {
        let mut req = Request::builder()
            .method("POST")
            .uri("/api/v1/device/start")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", format!("198.51.100.{i}"))
            .header("x-real-ip", format!("192.0.2.{i}"))
            .body(Body::from("{}"))
            .unwrap();
        req.extensions_mut()
            .insert(axum::extract::ConnectInfo(peer));
        last = send(&app, req).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_sign_in_through_the_proxy_records_the_real_ip(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "x@example.com", "proxied").await;
    let peer: std::net::SocketAddr = "127.0.0.1:40000".parse().unwrap();
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-real-ip", "::ffff:203.0.113.7")
        .header("x-forwarded-for", "198.51.100.1")
        .body(Body::from(
            json!({ "email": "proxied", "password": PW }).to_string(),
        ))
        .unwrap();
    req.extensions_mut()
        .insert(axum::extract::ConnectInfo(peer));
    let r = send(&app, req).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let ips: Vec<String> = sqlx::query_scalar("SELECT ip FROM auth_tokens WHERE ip IS NOT NULL")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(ips, ["203.0.113.7"]);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn the_password_alone_does_not_cancel_a_deletion_with_two_step_on(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "d@example.com", "deleter").await;
    sqlx::query(
        "INSERT INTO user_mfa(user_id, secret, enabled_at)
         SELECT id, '\\x0102030405'::bytea, now() FROM users WHERE handle = 'deleter'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE users SET delete_after = now() + interval '7 days'")
        .execute(&pool)
        .await
        .unwrap();
    let r = api(
        &app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "deleter", "password": PW })),
    )
    .await;
    assert_eq!(r.json()["mfa_required"], true, "{}", r.text);
    let pending: bool = sqlx::query_scalar("SELECT delete_after IS NOT NULL FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(pending);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_cookie_websocket_from_another_origin_is_refused(pool: PgPool) {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let app = fraglink_server::router(state(pool));
    let t = signup(&app, "w@example.com", "socket").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/v1/ws", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for (origin, allowed) in [("https://evil.example", false), (ORIGIN, true)] {
        let mut req = url.as_str().into_client_request().unwrap();
        req.headers_mut()
            .insert("cookie", format!("fl_session={t}").parse().unwrap());
        req.headers_mut().insert("origin", origin.parse().unwrap());
        let r = tokio_tungstenite::connect_async(req).await;
        assert_eq!(r.is_ok(), allowed, "{origin}");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn an_account_paused_for_an_age_check_is_not_public(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "a@example.com", "paused").await;
    let viewer = signup(&app, "v@example.com", "viewer").await;
    let path = "/api/v1/users/paused/profile";
    let r = api(&app, "GET", path, Some(&viewer), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    sqlx::query("UPDATE users SET age_review_at = now() WHERE handle = 'paused'")
        .execute(&pool)
        .await
        .unwrap();
    let r = api(&app, "GET", path, Some(&viewer), None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn an_age_check_pause_drops_pending_sign_ins(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    signup(&app, "q@example.com", "queued").await;
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'queued'")
        .fetch_one(&pool)
        .await
        .unwrap();
    for sql in [
        "INSERT INTO mfa_tickets (ticket_hash, user_id, kind, expires_at)
         VALUES ('\\x01', $1, 'web', now() + interval '5 minutes')",
        "INSERT INTO device_codes (device_code_hash, user_code, device_name, expires_at, approved_by, approved_at)
         VALUES ('\\x02', 'AAAA-BBBB', 'pc', now() + interval '5 minutes', $1, now())",
        "INSERT INTO email_tokens (token_hash, user_id, purpose, email, expires_at)
         VALUES ('\\x03', $1, 'reset', 'q@example.com', now() + interval '5 minutes')",
    ] {
        sqlx::query(sql).bind(id).execute(&pool).await.unwrap();
    }
    fraglink_server::account::pause_for_age_review(&st, id)
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM mfa_tickets WHERE user_id = $1)
              + (SELECT count(*) FROM device_codes WHERE approved_by = $1 AND consumed_at IS NULL)
              + (SELECT count(*) FROM email_tokens WHERE user_id = $1 AND purpose = 'reset' AND used_at IS NULL)
              + (SELECT count(*) FROM auth_tokens WHERE user_id = $1 AND revoked_at IS NULL)",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
}
