//! The cached signed-out home page is dropped whenever who may appear on it changes.
mod common;
use axum::http::StatusCode;
use common::*;
use fraglink_server::home::{invalidate_public, public_generation, store_public};
use fraglink_server::AppState;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Instant;

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_build_older_than_a_change_is_not_kept(pool: PgPool) {
    let st = state(pool);
    let started = public_generation(&st);
    invalidate_public(&st);
    assert!(!store_public(&st, started, &json!({})));
    assert!(st.home_public.lock().unwrap().is_none());

    assert!(store_public(&st, public_generation(&st), &json!({})));
    invalidate_public(&st);
    assert!(st.home_public.lock().unwrap().is_none());
}

/// Fill the cache, make the call, and expect the cache to be gone.
async fn drops(st: &AppState, app: &axum::Router, path: &str, token: &str, body: Option<Value>) {
    *st.home_public.lock().unwrap() = Some((Instant::now(), json!({})));
    let r = api(app, "POST", path, Some(token), body).await;
    assert_eq!(r.status, StatusCode::OK, "{path} {}", r.text);
    assert!(st.home_public.lock().unwrap().is_none(), "{path}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn account_changes_drop_the_cached_home_page(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let staff = signup(&app, "staff@example.com", "staffer").await;
    let user = signup(&app, "user@example.com", "player").await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'staffer'")
        .execute(&pool)
        .await
        .unwrap();
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'player'")
        .fetch_one(&pool)
        .await
        .unwrap();

    let privacy = json!({ "public_profile": false });
    drops(&st, &app, "/api/v1/me/privacy", &user, Some(privacy)).await;
    let hide = json!({ "game_id": "cs2", "hidden": true });
    drops(&st, &app, "/api/v1/me/games/hide", &user, Some(hide)).await;

    let admin = format!("/api/v1/admin/users/{id}");
    for (action, body) in [
        ("ban", json!({ "reason": "test" })),
        ("unban", json!({})),
        ("suspend", json!({ "reason": "test" })),
        ("unsuspend", json!({})),
        ("test", json!({ "value": true })),
        ("test", json!({ "value": false })),
    ] {
        drops(&st, &app, &format!("{admin}/{action}"), &staff, Some(body)).await;
    }

    *st.home_public.lock().unwrap() = Some((Instant::now(), json!({})));
    fraglink_server::account::pause_for_age_review(&st, id)
        .await
        .unwrap();
    assert!(st.home_public.lock().unwrap().is_none(), "age review pause");
    let clear = format!("{admin}/age_review/clear");
    drops(&st, &app, &clear, &staff, Some(json!({}))).await;

    // ban and pause signed the player out, so sign in again for the deletion
    let login = json!({ "email": "user@example.com", "password": "correct horse battery" });
    let user = api(
        &app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(login.clone()),
    )
    .await;
    let user = user.json()["token"].as_str().unwrap().to_string();
    *st.home_public.lock().unwrap() = Some((Instant::now(), json!({})));
    let r = api(
        &app,
        "DELETE",
        "/api/v1/me",
        Some(&user),
        Some(json!({ "password": "correct horse battery" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(st.home_public.lock().unwrap().is_none(), "delete");
    // signing in cancels the deletion
    drops(&st, &app, "/api/v1/auth/login", "", Some(login)).await;

    let gone = json!({ "confirm": "player" });
    drops(&st, &app, &format!("{admin}/delete"), &staff, Some(gone)).await;
}
