//! Public caches built from the catalogue must not outlive an edit: in-flight
//! builds, failed store refreshes, command-line approvals, merges and history edits.
mod common;
use axum::http::StatusCode;
use common::*;
use fraglink_server::game_history::{
    catalogue_build_generation, invalidate_catalogue, store_public_if_current, sync_external_edits,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Instant;

async fn seed_game(pool: &PgPool, id: &str, name: &str) {
    sqlx::query("INSERT INTO games (id, name, verified) VALUES ($1, $2, true)")
        .bind(id)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
}

async fn catalogue_ids(app: &axum::Router) -> Vec<String> {
    let r = api(app, "GET", "/api/v1/games/catalogue", None, None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json()["games"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|g| g[0].as_str().map(str::to_string))
        .collect()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_build_older_than_an_edit_is_not_kept(pool: PgPool) {
    let st = state(pool);
    for slot in [&st.home_public, &st.games_tab] {
        let started = catalogue_build_generation(&st);
        invalidate_catalogue(&st);
        let stale: Value = json!({ "game_count": 999 });
        assert!(!store_public_if_current(&st, slot, started, &stale));
        assert!(slot.lock().unwrap().is_none());

        let now = catalogue_build_generation(&st);
        assert!(store_public_if_current(&st, slot, now, &stale));
        invalidate_catalogue(&st);
        assert!(slot.lock().unwrap().is_none(), "an edit drops the cache");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn failed_store_refresh_keeps_the_adult_filter(pool: PgPool) {
    seed_game(&pool, "after_dark_quest", "After Dark Quest").await;
    sqlx::query(
        "INSERT INTO game_feed_cache (game_id, details_json, details_ok, details_fetched_at)
         VALUES ('after_dark_quest', $1, true, now())",
    )
    .bind(json!({ "type": "game", "name": "After Dark Quest",
                  "content_descriptors": { "ids": [1, 3, 4, 5] } }))
    .execute(&pool)
    .await
    .unwrap();
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    assert!(!catalogue_ids(&app)
        .await
        .contains(&"after_dark_quest".to_string()));

    // what a failed refresh writes: the old details stay, details_ok goes false
    sqlx::query("UPDATE game_feed_cache SET details_ok = false, details_fail_count = 1")
        .execute(&pool)
        .await
        .unwrap();
    invalidate_catalogue(&st);
    assert!(!catalogue_ids(&app)
        .await
        .contains(&"after_dark_quest".to_string()));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn command_line_approval_reaches_a_running_server(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    sync_external_edits(&st).await.unwrap();
    assert!(!sync_external_edits(&st).await.unwrap(), "nothing changed");
    let id = "exe:clitool.exe".to_string();
    assert!(!catalogue_ids(&app).await.contains(&id));

    // the CLI only has the database, never this process's memory
    fraglink_server::names::approve(&pool, "CliTool.exe", "CLI Tool Game")
        .await
        .unwrap();
    assert!(!catalogue_ids(&app).await.contains(&id), "still cached");
    assert!(sync_external_edits(&st).await.unwrap());
    assert!(catalogue_ids(&app).await.contains(&id));

    fraglink_server::names::unapprove(&pool, "CliTool.exe")
        .await
        .unwrap();
    assert!(sync_external_edits(&st).await.unwrap());
    assert!(!catalogue_ids(&app).await.contains(&id));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn history_edits_drop_the_games_tab(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let tok = signup(&app, "staff@example.com", "staffer").await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'staffer'")
        .execute(&pool)
        .await
        .unwrap();
    *st.games_tab.lock().unwrap() = Some((Instant::now(), json!({})));
    let r = api(
        &app,
        "POST",
        "/api/v1/admin/games-history",
        Some(&tok),
        Some(json!({ "summary": "A manual note" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(st.games_tab.lock().unwrap().is_none());
}
