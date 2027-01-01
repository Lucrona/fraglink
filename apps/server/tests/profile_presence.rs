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

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hide_game_and_now_playing_push_live_updates_to_friends(pool: PgPool) {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });

    let alice = signup(&app, "pp-a@example.com", "alice").await;
    let bob = signup(&app, "pp-b@example.com", "bob").await;
    for (token, other) in [(&alice, "bob"), (&bob, "alice")] {
        api(
            &app,
            "POST",
            "/api/v1/friends/request",
            Some(token),
            Some(json!({ "handle": other })),
        )
        .await;
    }
    sql(
        &pool,
        "INSERT INTO games (id, name, verified) VALUES ('wow', 'World of Warcraft', true) ON CONFLICT DO NOTHING",
    )
    .await;
    let bid: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'bob'")
        .fetch_one(&pool)
        .await
        .unwrap();
    fraglink_server::presence::set_from(
        &st,
        bid,
        "bob",
        "online",
        Some(Some(fraglink_server::presence::GameRef {
            id: "wow".into(),
            name: None,
            started_at: None,
            detail: None,
            hidden: false,
        })),
    )
    .await
    .unwrap();

    let mut ws_req = format!("{}/api/v1/ws", base.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    ws_req
        .headers_mut()
        .insert("authorization", format!("Bearer {alice}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();
    let _hello = ws.next().await.unwrap().unwrap();

    async fn next_bob_presence(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) -> Option<Value> {
        for _ in 0..8 {
            let Ok(Some(Ok(msg))) =
                tokio::time::timeout(std::time::Duration::from_secs(2), ws.next()).await
            else {
                return None;
            };
            let v: Value = serde_json::from_str(msg.to_text().unwrap_or("")).unwrap_or(json!({}));
            if v["type"] == "presence" && v["handle"] == "bob" {
                return Some(v);
            }
        }
        None
    }

    // 1. Hide game via hidden_games -> WS push + /presence strips game
    api(
        &app,
        "POST",
        "/api/v1/me/games/hide",
        Some(&bob),
        Some(json!({ "game_id": "wow", "hidden": true })),
    )
    .await;
    let msg = next_bob_presence(&mut ws).await.expect("WS push on hide");
    assert!(msg["game_id"].is_null(), "expected stripped game: {msg}");
    assert!(both(&app, Some(&alice)).await.1["game_id"].is_null());

    // 2. Unhide game -> WS push + /presence restores game
    api(
        &app,
        "POST",
        "/api/v1/me/games/hide",
        Some(&bob),
        Some(json!({ "game_id": "wow", "hidden": false })),
    )
    .await;
    let msg = next_bob_presence(&mut ws).await.expect("WS push on unhide");
    assert_eq!(msg["game_id"], "wow", "expected restored game: {msg}");
    assert_eq!(both(&app, Some(&alice)).await.1["game_id"], "wow");

    // 3. Toggle privacy.now_playing off -> WS push + /presence strips game
    let r = api(
        &app,
        "POST",
        "/api/v1/me/privacy",
        Some(&bob),
        Some(json!({ "privacy": { "now_playing": false } })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let _msg = next_bob_presence(&mut ws)
        .await
        .expect("WS push when now_playing turned off");
    assert!(both(&app, Some(&alice)).await.1["game_id"].is_null());

    // 4. Toggle privacy.now_playing back on -> WS push + /presence restores game
    let r = api(
        &app,
        "POST",
        "/api/v1/me/privacy",
        Some(&bob),
        Some(json!({ "privacy": { "now_playing": true } })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let _msg = next_bob_presence(&mut ws)
        .await
        .expect("WS push when now_playing turned on");
    assert_eq!(both(&app, Some(&alice)).await.1["game_id"], "wow");
}
