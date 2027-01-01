//! `GET /api/v1/users/{handle}/presence` must never say more than the profile page does.

mod common;
use axum::http::StatusCode;
use axum::Router;
use common::*;
use serde_json::{json, Value};
use sqlx::PgPool;

async fn sql(pool: &PgPool, q: &'static str) {
    sqlx::query(q).execute(pool).await.unwrap();
}

/// Both answers for `bob` as `viewer`: same status code and, when fine, the same presence.
async fn both(app: &Router, viewer: Option<&str>) -> (StatusCode, Value) {
    let profile = api(app, "GET", "/api/v1/users/bob/profile", viewer, None).await;
    let live = api(app, "GET", "/api/v1/users/bob/presence", viewer, None).await;
    assert_eq!(
        live.status, profile.status,
        "{} / {}",
        live.text, profile.text
    );
    if live.status != StatusCode::OK {
        return (live.status, Value::Null);
    }
    let shown = profile.json()["presence"].clone();
    assert_eq!(live.json(), json!({ "presence": shown }));
    (live.status, shown)
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn live_presence_follows_the_profile_rules(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let friend = signup(&app, "a@example.com", "alice").await;
    let bob = signup(&app, "b@example.com", "bob").await;
    let stranger = signup(&app, "c@example.com", "carol").await;
    for (token, other) in [(&friend, "bob"), (&bob, "alice")] {
        let body = Some(json!({ "handle": other }));
        api(&app, "POST", "/api/v1/friends/request", Some(token), body).await;
    }
    sql(
        &pool,
        "INSERT INTO games (id, name, verified) VALUES ('wow', 'World of Warcraft', true)",
    )
    .await;
    sql(
        &pool,
        "INSERT INTO presence(user_id, status, game_id, game_name, session_started_at, heartbeat_at, updated_at)
         SELECT id, 'online', 'wow', 'World of Warcraft', now() - interval '5 minutes', now(), now()
         FROM users WHERE handle = 'bob'",
    )
    .await;

    let viewers = [
        None,
        Some(stranger.as_str()),
        Some(friend.as_str()),
        Some(bob.as_str()),
    ];
    for v in viewers {
        assert_eq!(both(&app, v).await.1["game_id"], "wow");
    }

    // "what I'm playing" switched off: only the owner still sees the game
    sql(
        &pool,
        r#"UPDATE users SET privacy = '{"now_playing": false}' WHERE handle = 'bob'"#,
    )
    .await;
    for v in viewers {
        let p = both(&app, v).await.1;
        assert_eq!(p["status"], "online");
        assert_eq!(p["game_id"] == "wow", v == Some(bob.as_str()), "{p}");
    }
    sql(
        &pool,
        "UPDATE users SET privacy = '{}' WHERE handle = 'bob'",
    )
    .await;

    // a hidden game
    sql(
        &pool,
        "INSERT INTO hidden_games (user_id, game_id) SELECT id, 'wow' FROM users WHERE handle = 'bob'",
    )
    .await;
    for v in viewers {
        assert!(both(&app, v).await.1["game_id"].is_null() || v == Some(bob.as_str()));
    }
    sql(&pool, "DELETE FROM hidden_games").await;

    // invisible is offline
    sql(&pool, "UPDATE presence SET status = 'invisible'").await;
    for v in viewers {
        let p = both(&app, v).await.1;
        assert_eq!(p["status"], "offline", "{p}");
        assert!(p["game_id"].is_null(), "{p}");
    }
    sql(&pool, "UPDATE presence SET status = 'online'").await;

    // private profile: nothing for anyone but friends and the owner
    sql(
        &pool,
        "UPDATE users SET public_profile = false WHERE handle = 'bob'",
    )
    .await;
    assert!(both(&app, None).await.1.is_null());
    assert!(both(&app, Some(&stranger)).await.1.is_null());
    assert_eq!(both(&app, Some(&friend)).await.1["game_id"], "wow");
    assert_eq!(both(&app, Some(&bob)).await.1["game_id"], "wow");
    sql(
        &pool,
        "UPDATE users SET public_profile = true WHERE handle = 'bob'",
    )
    .await;

    // scheduled for deletion: gone for everyone else
    sql(
        &pool,
        "UPDATE users SET delete_after = now() + interval '3 days' WHERE handle = 'bob'",
    )
    .await;
    assert_eq!(both(&app, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(both(&app, Some(&friend)).await.0, StatusCode::NOT_FOUND);
    sql(
        &pool,
        "UPDATE users SET delete_after = NULL WHERE handle = 'bob'",
    )
    .await;

    // blocked either way
    let body = Some(json!({ "handle": "carol" }));
    api(&app, "POST", "/api/v1/blocks", Some(&bob), body).await;
    assert_eq!(both(&app, Some(&stranger)).await.0, StatusCode::NOT_FOUND);
}
