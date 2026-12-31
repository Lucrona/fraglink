//! Passwords longer than can be set are refused on every sign-in path, exactly like a
//! wrong password.
mod common;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use common::*;
use serde_json::json;
use sqlx::PgPool;

/// Store a password directly, past the sign-up rules.
async fn set_password(pool: &PgPool, handle: &str, password: &str) {
    sqlx::query("UPDATE users SET password_hash = $2 WHERE handle = $1")
        .bind(handle)
        .bind(fraglink_server::auth::hash_password(password).unwrap())
        .execute(pool)
        .await
        .unwrap();
}

async fn login(app: &axum::Router, path: &str, password: &str) -> common::Resp {
    api(
        app,
        "POST",
        path,
        None,
        Some(json!({ "login": "alice", "password": password })),
    )
    .await
}

async fn hq_login(app: &axum::Router, password: &str) -> common::Resp {
    let (pre, csrf) = hq_presign(app).await;
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/hq/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header("origin", ORIGIN)
        .header(header::COOKIE, format!("fl_hq_pre={pre}"))
        .header("x-csrf-token", csrf)
        .body(Body::from(
            json!({ "email": "alice", "password": password }).to_string(),
        ))
        .unwrap();
    send(app, req).await
}

async fn hq_password_accepted(pool: &PgPool) -> i64 {
    // an owner without two-step sign-in is refused with this reason only once the
    // password was right
    sqlx::query_scalar(
        "SELECT count(*) FROM admin_audit WHERE action = 'hq.login_refused' AND after->>'reason' = 'mfa_off'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn every_sign_in_path_stops_at_128(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "a@example.com", "alice").await;
    sqlx::query("UPDATE users SET role = 'owner' WHERE handle = 'alice'")
        .execute(&pool)
        .await
        .unwrap();
    let longest = "a".repeat(128);
    let over = "a".repeat(129);
    let api_paths = ["/api/v1/auth/login", "/api/v1/device/login"];

    set_password(&pool, "alice", &longest).await;
    for path in api_paths {
        let r = login(&app, path, &longest).await;
        assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.text);
    }
    let r = form(
        &app,
        "/login",
        None,
        Some(ORIGIN),
        &format!("email=alice&password={longest}"),
    )
    .await;
    let cookie = r.cookie().expect("web sign-in at 128");
    assert_eq!(
        hq_login(&app, &longest).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(hq_password_accepted(&pool).await, 1);

    // a hash of the longer password would match, so only the cap can refuse it
    set_password(&pool, "alice", &over).await;
    for path in api_paths {
        let r = login(&app, path, &over).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}: {}", r.text);
        assert_eq!(r.json()["error"], "bad_credentials", "{path}");
    }
    let r = form(
        &app,
        "/login",
        None,
        Some(ORIGIN),
        &format!("email=alice&password={over}"),
    )
    .await;
    assert!(r.cookie().is_none());
    assert!(r.location().starts_with("/login?"), "{}", r.location());
    let r = hq_login(&app, &over).await;
    assert_eq!(r.json()["error"], "signin_failed", "{}", r.text);
    assert_eq!(hq_password_accepted(&pool).await, 1);

    // current-password checks, and deleting the account from the web form
    let r = api(
        &app,
        "POST",
        "/api/v1/me/password",
        Some(&cookie),
        Some(json!({ "current_password": over, "new_password": "another long password" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    assert_eq!(r.json()["error"], "wrong_password");
    form(
        &app,
        "/web/account/delete",
        Some(&cookie),
        Some(ORIGIN),
        &format!("password={over}&confirm=yes"),
    )
    .await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE handle = 'alice'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn over_long_passwords_count_towards_the_lock(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "a@example.com", "alice").await;
    let over = "a".repeat(5_000);
    for _ in 0..10 {
        let r = login(&app, "/api/v1/auth/login", &over).await;
        assert_eq!(r.json()["error"], "bad_credentials", "{}", r.text);
    }
    let r = login(&app, "/api/v1/auth/login", "correct horse battery").await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text);
}
