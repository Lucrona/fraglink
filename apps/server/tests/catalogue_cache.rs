//! Homepage game count, lightweight `/games/count`, and catalogue caching / ETag.
mod common;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use common::*;
use serde_json::json;
use sqlx::PgPool;

async fn seed_game(pool: &PgPool, id: &str, name: &str) {
    sqlx::query(
        "INSERT INTO games (id, name, verified) VALUES ($1, $2, true)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, verified = true",
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
}

fn ids_in(cat: &serde_json::Value) -> Vec<String> {
    cat["games"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|g| g[0].as_str().map(str::to_string))
        .collect()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn home_includes_game_count_and_games_count_matches(pool: PgPool) {
    seed_game(&pool, "cache_quest", "Cache Quest").await;
    let app = fraglink_server::router(state(pool.clone()));

    let cat = api(&app, "GET", "/api/v1/games/catalogue", None, None).await;
    assert_eq!(cat.status, StatusCode::OK, "{}", cat.text);
    let total = cat.json()["total"].as_i64().expect("catalogue total");
    assert!(total >= 1, "{}", cat.text);

    let count = api(&app, "GET", "/api/v1/games/count", None, None).await;
    assert_eq!(count.status, StatusCode::OK, "{}", count.text);
    assert_eq!(count.json()["total"], total);

    let home = api(&app, "GET", "/api/v1/home", None, None).await;
    assert_eq!(home.status, StatusCode::OK, "{}", home.text);
    assert_eq!(home.json()["game_count"], total);

    let tok = signup(&app, "player@example.com", "player").await;
    let signed = api(&app, "GET", "/api/v1/home", Some(&tok), None).await;
    assert_eq!(signed.status, StatusCode::OK, "{}", signed.text);
    assert_eq!(signed.json()["game_count"], total);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn catalogue_is_cached_with_etag_and_304(pool: PgPool) {
    seed_game(&pool, "etag_quest", "ETag Quest").await;
    let app = fraglink_server::router(state(pool.clone()));

    let first = api(&app, "GET", "/api/v1/games/catalogue", None, None).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text);
    assert_eq!(
        first
            .headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("public, max-age=300")
    );
    let etag = first
        .headers
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("etag")
        .to_string();
    assert!(etag.starts_with('"'), "{etag}");
    assert!(ids_in(&first.json()).contains(&"etag_quest".into()));

    let second = api(&app, "GET", "/api/v1/games/catalogue", None, None).await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.text);
    assert_eq!(
        second
            .headers
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok()),
        Some(etag.as_str())
    );
    assert_eq!(second.text, first.text);

    let not_mod = send(
        &app,
        Request::builder()
            .uri("/api/v1/games/catalogue")
            .header(header::IF_NONE_MATCH, &etag)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(not_mod.status, StatusCode::NOT_MODIFIED, "{}", not_mod.text);
    assert!(not_mod.bytes.is_empty());
    assert_eq!(
        not_mod
            .headers
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok()),
        Some(etag.as_str())
    );

    // Direct DB insert is invisible until the cache is dropped or expires.
    seed_game(&pool, "late_quest", "Late Quest").await;
    let cached = api(&app, "GET", "/api/v1/games/catalogue", None, None).await;
    assert!(
        !ids_in(&cached.json()).contains(&"late_quest".into()),
        "cached catalogue rebuilt too soon: {}",
        cached.text
    );

    let tok = signup(&app, "staff@example.com", "staffer").await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'staffer'")
        .execute(&pool)
        .await
        .unwrap();
    let hide = api(
        &app,
        "POST",
        "/api/v1/admin/games/etag_quest",
        Some(&tok),
        Some(json!({ "hidden": true })),
    )
    .await;
    assert_eq!(hide.status, StatusCode::OK, "{}", hide.text);

    let fresh = api(&app, "GET", "/api/v1/games/catalogue", None, None).await;
    assert_eq!(fresh.status, StatusCode::OK, "{}", fresh.text);
    let ids = ids_in(&fresh.json());
    assert!(
        !ids.contains(&"etag_quest".into()),
        "admin hide should drop the cached list: {ids:?}"
    );
    assert!(
        ids.contains(&"late_quest".into()),
        "rebuild after admin edit should see later inserts: {ids:?}"
    );
    let new_etag = fresh
        .headers
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .unwrap();
    assert_ne!(new_etag, etag);

    let count = api(&app, "GET", "/api/v1/games/count", None, None).await;
    assert_eq!(count.json()["total"], fresh.json()["total"]);
}
