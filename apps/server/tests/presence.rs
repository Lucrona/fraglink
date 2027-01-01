//! Multi-client presence over real WebSockets against a server on a random port.
mod common;
use common::*;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Duration;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    ws: Ws,
}

impl Client {
    async fn connect(base: &str, token: &str) -> Client {
        let mut req = format!("{}/api/v1/ws", base.replace("http://", "ws://"))
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        let (ws, _) = tokio_tungstenite::connect_async(req)
            .await
            .expect("ws connect");
        let mut c = Client { ws };
        let hello = c.next().await.expect("hello");
        assert_eq!(hello["type"], "hello");
        c
    }
    async fn send(&mut self, v: Value) {
        self.ws
            .send(Message::Text(v.to_string().into()))
            .await
            .unwrap();
    }
    async fn presence(&mut self, status: &str, game: Option<(&str, &str)>) {
        let game = game
            .map(|(id, name)| json!({ "id": id, "name": name, "started_at": 1_790_000_000i64 }));
        self.send(json!({ "type": "presence", "status": status, "game": game }))
            .await;
    }
    /// Next JSON message within 3 s (None on timeout).
    async fn next(&mut self) -> Option<Value> {
        self.next_within(Duration::from_secs(3)).await
    }
    async fn next_within(&mut self, wait: Duration) -> Option<Value> {
        let deadline = std::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return None;
            }
            match tokio::time::timeout(left, self.ws.next()).await {
                Ok(Some(Ok(Message::Text(t)))) => return serde_json::from_str(&t).ok(),
                Ok(Some(Ok(_))) => continue,
                _ => return None,
            }
        }
    }
    /// Next message of a given type (skipping others) within 3 s.
    async fn expect(&mut self, ty: &str) -> Value {
        loop {
            let m = self
                .next()
                .await
                .unwrap_or_else(|| panic!("no {ty} message"));
            if m["type"] == ty {
                return m;
            }
        }
    }
    /// Assert nothing arrives within `ms`.
    async fn quiet(&mut self, ms: u64) {
        if let Ok(Some(Ok(Message::Text(t)))) =
            tokio::time::timeout(Duration::from_millis(ms), self.ws.next()).await
        {
            panic!("unexpected message: {t}");
        }
    }
    /// Drop messages already sitting on the socket, waiting up to `ms` for quiet.
    async fn drain(&mut self, ms: u64) {
        while tokio::time::timeout(Duration::from_millis(ms), self.ws.next())
            .await
            .ok()
            .flatten()
            .is_some()
        {}
    }
}

async fn befriend(app: &axum::Router, a: &str, b: &str, b_handle: &str, a_handle: &str) {
    api(
        app,
        "POST",
        "/api/v1/friends/request",
        Some(a),
        Some(json!({ "handle": b_handle })),
    )
    .await;
    let r = api(
        app,
        "POST",
        "/api/v1/friends/respond",
        Some(b),
        Some(json!({ "handle": a_handle, "accept": true })),
    )
    .await;
    assert_eq!(r.status, axum::http::StatusCode::NO_CONTENT);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn presence_fans_out_to_friends_only(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });

    let a = signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bob").await;
    let c = signup(&app, "c@example.com", "carol").await; // not a friend
    befriend(&app, &a, &b, "bob", "alice").await;
    let a_dev = pair(&app, &a).await; // the tray uses its device token

    let mut ca = Client::connect(&base, &a_dev).await;
    let mut cb = Client::connect(&base, &b).await;
    let mut cc = Client::connect(&base, &c).await;

    // alice comes online, then starts a game
    let t0 = std::time::Instant::now();
    ca.presence("online", None).await;
    let m = cb.expect("presence").await;
    assert_eq!(
        (
            m["handle"].as_str(),
            m["status"].as_str(),
            m["started"].as_bool()
        ),
        (Some("alice"), Some("online"), Some(false))
    );
    ca.presence("online", Some(("wow", "World of Warcraft")))
        .await;
    let m = cb.expect("presence").await;
    assert_eq!(m["game_name"], "World of Warcraft");
    assert_eq!(m["started"], true);
    assert!(m["session_started_at"].is_string());
    assert!(
        t0.elapsed() < Duration::from_secs(5),
        "presence should arrive well under 5 s"
    );
    cc.quiet(500).await; // carol isn't a friend: nothing
                         // the same state again sends nothing
    ca.presence("online", Some(("wow", "World of Warcraft")))
        .await;
    cb.quiet(500).await;

    // the realm (game detail) is dropped for now (dev.18): nothing changes for friends
    ca.send(json!({ "type": "presence", "status": "online", "game": { "id": "wow", "name": "World of Warcraft", "started_at": 1_790_000_000i64, "detail": "Frostmourne\u{7}" } }))
        .await;
    cb.quiet(500).await;
    let l = api(&app, "GET", "/api/v1/friends", Some(&b), None)
        .await
        .json();
    assert!(l["friends"][0]["presence"]["game_detail"].is_null());

    // bob's REST list shows it too
    let l = api(&app, "GET", "/api/v1/friends", Some(&b), None)
        .await
        .json();
    assert_eq!(l["friends"][0]["presence"]["game_id"], "wow");

    // invisible: friends see offline, with no game, and the REST list agrees
    ca.presence("invisible", Some(("wow", "World of Warcraft")))
        .await;
    let m = cb.expect("presence").await;
    assert_eq!(m["status"], "offline");
    assert!(m["game_id"].is_null());
    let l = api(&app, "GET", "/api/v1/friends", Some(&b), None)
        .await
        .json();
    assert_eq!(l["friends"][0]["presence"]["status"], "offline");
    assert!(l["friends"][0]["presence"]["game_id"].is_null());
    assert!(l["friends"][0]["presence"]["last_seen"].is_null());

    // disconnecting while invisible must not reveal a last-seen time
    drop(ca);
    cb.quiet(400).await;
    let l = api(&app, "GET", "/api/v1/friends", Some(&b), None)
        .await
        .json();
    assert_eq!(l["friends"][0]["presence"]["status"], "offline");
    assert!(l["friends"][0]["presence"]["last_seen"].is_null(), "{l}");
    let stored: String = sqlx::query_scalar(
        "SELECT status FROM presence WHERE user_id = (SELECT id FROM users WHERE handle = 'alice')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, "invisible");
    let mut ca = Client::connect(&base, &a_dev).await;
    ca.presence("online", None).await;
    assert_eq!(cb.expect("presence").await["status"], "online");

    // away
    ca.presence("away", None).await;
    assert_eq!(cb.expect("presence").await["status"], "away");

    // ping/pong heartbeat
    ca.send(json!({ "type": "ping" })).await;
    ca.expect("pong").await;

    // a second device for alice: closing one socket keeps her online
    let mut ca2 = Client::connect(&base, &a).await;
    ca2.ws.close(None).await.unwrap();
    cb.quiet(500).await;
    // closing the last socket (killed client) -> offline for friends
    drop(ca);
    let m = cb.expect("presence").await;
    assert_eq!(
        (m["handle"].as_str(), m["status"].as_str()),
        (Some("alice"), Some("offline"))
    );
    cc.quiet(300).await;
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn requests_accepts_and_blocks_are_pushed(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });

    let a = signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bob").await;
    let a_dev = pair(&app, &a).await; // only the desktop app reports games
    let mut ca = Client::connect(&base, &a_dev).await;
    let mut cb = Client::connect(&base, &b).await;
    ca.presence("online", Some(("cs2", "Counter-Strike 2")))
        .await;
    cb.presence("online", None).await;
    cb.quiet(300).await; // not friends yet: no presence

    api(
        &app,
        "POST",
        "/api/v1/friends/request",
        Some(&a),
        Some(json!({ "handle": "bob" })),
    )
    .await;
    let m = cb.expect("friend_request").await;
    assert_eq!(m["handle"], "alice");

    api(
        &app,
        "POST",
        "/api/v1/friends/respond",
        Some(&b),
        Some(json!({ "handle": "alice", "accept": true })),
    )
    .await;
    assert_eq!(ca.expect("friend_accepted").await["handle"], "bob");
    // on accept, each side gets the other's current presence
    // (a slow runner may deliver an earlier presence update first; the game must follow)
    let mut p = cb.expect("presence").await;
    for _ in 0..3 {
        if p["game_id"].as_str().is_some() {
            break;
        }
        p = cb.expect("presence").await;
    }
    assert_eq!(
        (p["handle"].as_str(), p["game_id"].as_str()),
        (Some("alice"), Some("cs2"))
    );
    assert_eq!(ca.expect("presence").await["handle"], "bob");

    // hello snapshot on a new connection includes the friend with presence
    let mut req = format!("{}/api/v1/ws", base.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {b}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let hello: Value = match ws.next().await.unwrap().unwrap() {
        Message::Text(t) => serde_json::from_str(&t).unwrap(),
        m => panic!("{m:?}"),
    };
    assert_eq!(hello["friends"]["friends"][0]["handle"], "alice");
    assert_eq!(hello["friends"]["friends"][0]["presence"]["game_id"], "cs2");
    drop(ws);
    // Accept can leave a second presence update still queued on bob's first
    // socket. Drain those so a leftover cs2 frame is not mistaken for a leak
    // after the block.
    cb.drain(200).await;

    // bob blocks alice: alice just sees "removed"; later presence from alice never reaches bob
    api(
        &app,
        "POST",
        "/api/v1/blocks",
        Some(&b),
        Some(json!({ "handle": "alice" })),
    )
    .await;
    assert_eq!(ca.expect("friend_removed").await["handle"], "bob");
    ca.presence("online", Some(("dota2", "Dota 2"))).await;
    loop {
        match cb.next().await {
            None => break,
            Some(m) => assert_ne!(m["type"], "presence", "blocked user's presence leaked: {m}"),
        }
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn websocket_needs_a_valid_token(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("ws://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut req = format!("{base}/api/v1/ws").into_client_request().unwrap();
    req.headers_mut()
        .insert("authorization", "Bearer nope".parse().unwrap());
    assert!(tokio_tungstenite::connect_async(req).await.is_err());
    assert!(
        tokio_tungstenite::connect_async(format!("{base}/api/v1/ws"))
            .await
            .is_err()
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn silent_client_times_out_to_offline(pool: PgPool) {
    let app = fraglink_server::router(state_with(pool, |c| c.presence_idle_secs = 2));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    let a = signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bob").await;
    befriend(&app, &a, &b, "bob", "alice").await;
    // bob first: sockets have a 2 s idle limit (slow CI runners need the slack), so both speak right away
    let mut cb = Client::connect(&base, &b).await;
    cb.send(json!({ "type": "ping" })).await;
    let a_dev = pair(&app, &a).await;
    let mut ca = Client::connect(&base, &a_dev).await;
    ca.presence("online", Some(("wow", "World of Warcraft")))
        .await;
    assert_eq!(cb.expect("presence").await["status"], "online");
    // bob keeps pinging, alice goes silent (a hung or killed client that never closed its socket).
    // Ping more slowly than the server's 120 messages / 10 s cap, and never wait longer than
    // the 2 s idle timeout without sending: a tight ping loop gets rate-limited, stops
    // receiving pongs, then sits in next() until bob's own socket is closed as idle.
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    let mut went_offline = false;
    while std::time::Instant::now() < deadline {
        cb.send(json!({ "type": "ping" })).await;
        let slice = std::time::Instant::now() + Duration::from_millis(400);
        while std::time::Instant::now() < slice && std::time::Instant::now() < deadline {
            if let Some(m) = cb.next_within(Duration::from_millis(100)).await {
                if m["type"] == "presence" && m["handle"] == "alice" && m["status"] == "offline" {
                    went_offline = true;
                    break;
                }
            }
        }
        if went_offline {
            break;
        }
    }
    assert!(
        went_offline,
        "alice should be shown offline after the idle timeout"
    );
    drop(ca);
}

/// dev.14: names come from the server, unknown games are "a game" until an admin
/// approves them, hidden games count but aren't shown, and hours are only what the
/// server saw live.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn server_names_and_live_sessions(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    let a = signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bob").await;
    befriend(&app, &a, &b, "bob", "alice").await;
    let a_dev = pair(&app, &a).await;
    let mut ca = Client::connect(&base, &a_dev).await;
    let mut cb = Client::connect(&base, &b).await;
    let backdate = |mins: i64| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "UPDATE presence SET session_started_at = now() - make_interval(mins => $1)
                 WHERE user_id = (SELECT id FROM users WHERE handle = 'alice')",
            )
            .bind(mins as i32)
            .execute(&pool)
            .await
            .unwrap();
        }
    };

    // a client-sent name is ignored: the list name is shown
    ca.presence("online", Some(("wow", "Totally Not WoW")))
        .await;
    let m = cb.expect("presence").await;
    assert_eq!(
        (m["game_id"].as_str(), m["game_name"].as_str()),
        (Some("wow"), Some("World of Warcraft"))
    );
    backdate(10).await;

    // a program the player added, nobody approved: friends see "a game"
    ca.presence("online", Some(("exe:MyThing.exe", "My Own Label")))
        .await;
    let m = cb.expect("presence").await;
    assert_eq!(m["game_name"].as_str(), Some("a game"), "{m}");
    assert_eq!(m["game_id"].as_str(), Some("unlisted"), "{m}");
    let l = api(&app, "GET", "/api/v1/friends", Some(&b), None)
        .await
        .json();
    assert_eq!(l["friends"][0]["presence"]["game_name"], "a game");
    assert!(!l.to_string().contains("My Own Label"), "{l}");
    // switching games closed the WoW session the server saw (~10 minutes)
    let rows: Vec<(String, i32, String)> =
        sqlx::query_as("SELECT game_id, duration_s, source FROM sessions ORDER BY started_at")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].0.as_str(), rows[0].2.as_str()), ("wow", "live"));
    assert!((595..=605).contains(&rows[0].1), "{rows:?}");
    backdate(20).await;

    // an admin approves it: same id, the hours stay attached, the name shows
    fraglink_server::names::approve(&pool, "mything.exe", "My Thing")
        .await
        .unwrap();
    ca.presence("online", Some(("wow", ""))).await; // closes 20 min of exe:mything.exe
    cb.expect("presence").await;
    ca.presence("online", Some(("exe:mything.exe", "whatever")))
        .await;
    let m = cb.expect("presence").await;
    assert_eq!(
        (m["game_id"].as_str(), m["game_name"].as_str()),
        (Some("exe:mything.exe"), Some("My Thing"))
    );
    let stats = api(&app, "GET", "/api/v1/stats", Some(&a), None)
        .await
        .json();
    let s = stats.to_string();
    assert!(
        s.contains("My Thing") && s.contains("World of Warcraft"),
        "{s}"
    );
    // ...and approved programs are handed to every app as detection rules
    let o = api(&app, "GET", "/api/v1/games/overrides", None, None).await;
    assert!(
        o.text.contains("exe:mything.exe") && o.text.contains("mything.exe"),
        "{}",
        o.text
    );

    // "Share what I'm playing" off: time still counts, friends see no game
    ca.send(
        json!({ "type": "presence", "status": "online", "game": { "id": "wow", "hidden": true } }),
    )
    .await;
    let m = cb.expect("presence").await;
    assert!(m["game_id"].is_null() && m["game_name"].is_null(), "{m}");
    backdate(5).await;
    ca.presence("online", None).await; // stop playing (friends see no change)
    let mut n = 0i64;
    for _ in 0..30 {
        n = sqlx::query_scalar("SELECT count(*) FROM sessions WHERE game_id = 'wow'")
            .fetch_one(&pool)
            .await
            .unwrap();
        if n == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(n, 2, "the hidden WoW time was recorded too");

    // the activity feed uses public names only
    let feed = api(&app, "GET", "/api/v1/friends/activity", Some(&b), None).await;
    assert!(!feed.text.contains("Secret"), "{}", feed.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn decline_and_cancel_push_friend_removed(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    let a = signup(&app, "da@example.com", "decl_a").await;
    let b = signup(&app, "db@example.com", "decl_b").await;
    let mut wa = Client::connect(&base, &a).await;
    let mut wb = Client::connect(&base, &b).await;

    api(
        &app,
        "POST",
        "/api/v1/friends/request",
        Some(&a),
        Some(json!({ "handle": "decl_b" })),
    )
    .await;
    let m = wb.expect("friend_request").await;
    assert_eq!(m["handle"], "decl_a");

    api(
        &app,
        "POST",
        "/api/v1/friends/respond",
        Some(&b),
        Some(json!({ "handle": "decl_a", "accept": false })),
    )
    .await;
    let m = wa.expect("friend_removed").await;
    assert_eq!(m["handle"], "decl_b");

    api(
        &app,
        "POST",
        "/api/v1/friends/request",
        Some(&a),
        Some(json!({ "handle": "decl_b" })),
    )
    .await;
    let _ = wb.expect("friend_request").await;
    api(&app, "DELETE", "/api/v1/friends/decl_b", Some(&a), None).await;
    let m = wb.expect("friend_removed").await;
    assert_eq!(m["handle"], "decl_a");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn ws_accepts_token_query_param(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    let t = signup(&app, "wq@example.com", "wsquery").await;
    let enc: String = t
        .chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            _ => format!("%{:02X}", c as u8),
        })
        .collect();
    let mut req = format!("{}/api/v1/ws?token={enc}", base.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    let _ = req.headers_mut().remove("authorization");
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect with ?token=");
    let mut c = Client { ws };
    let hello = c.next().await.expect("hello");
    assert_eq!(hello["type"], "hello");
}

/// Only desktop-app sign-ins report games: a website token's game is ignored (status still
/// works), and it never ends the game the app is running.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn only_the_app_reports_games(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    let a = signup(&app, "oa@example.com", "only_a").await;
    let b = signup(&app, "ob@example.com", "only_b").await;
    befriend(&app, &a, &b, "only_b", "only_a").await;
    let mut cb = Client::connect(&base, &b).await;
    let mut web = Client::connect(&base, &a).await;
    web.presence("online", Some(("wow", "World of Warcraft")))
        .await;
    let m = cb.expect("presence").await;
    assert_eq!(m["status"], "online");
    assert!(m["game_id"].is_null(), "{m}");
    let game: Option<String> = sqlx::query_scalar(
        "SELECT game_id FROM presence WHERE user_id = (SELECT id FROM users WHERE handle = 'only_a')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(game.is_none());
    // the app starts a game; a status-only change from the website keeps it running
    let a_dev = pair(&app, &a).await;
    let mut dev = Client::connect(&base, &a_dev).await;
    dev.presence("online", Some(("wow", "World of Warcraft")))
        .await;
    assert_eq!(cb.expect("presence").await["game_id"], "wow");
    web.presence("away", None).await;
    let m = cb.expect("presence").await;
    assert_eq!(
        (m["status"].as_str(), m["game_id"].as_str()),
        (Some("away"), Some("wow")),
        "{m}"
    );
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(open, 0, "the running session wasn't cut");
    // game switches are capped (6 starts a minute): wow + 5 more, then the next is ignored
    for i in 0..5 {
        let g = if i % 2 == 0 { "cs2" } else { "dota2" };
        dev.presence("online", Some((g, ""))).await;
        assert_eq!(cb.expect("presence").await["game_id"], g);
    }
    dev.presence("online", Some(("dota2", ""))).await;
    let m = cb.expect("presence").await;
    assert!(m["game_id"].is_null(), "{m}");
}

async fn home_client_state(app: &axum::Router, token: &str) -> String {
    let h = api(app, "GET", "/api/v1/home", Some(token), None).await;
    assert_eq!(h.status, axum::http::StatusCode::OK, "{}", h.text);
    h.json()["me"]["client"]["state"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

async fn stale_device_tokens(pool: &PgPool) {
    sqlx::query(
        "UPDATE auth_tokens SET last_used_at = now() - interval '10 minutes' WHERE kind = 'device'",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Website sockets refresh the shared presence heartbeat, so the desktop pill must
/// ignore browser presence and follow device sockets / device token check-ins only.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn desktop_client_state_ignores_browser_presence(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });

    let web = signup(&app, "desk@example.com", "deskuser").await;
    assert_eq!(home_client_state(&app, &web).await, "not_connected");

    let mut browser = Client::connect(&base, &web).await;
    browser.send(json!({ "type": "ping" })).await;
    browser.presence("online", None).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        home_client_state(&app, &web).await,
        "not_connected",
        "a website WebSocket must not mark the desktop app connected"
    );

    let device = pair(&app, &web).await;
    stale_device_tokens(&pool).await;
    browser.send(json!({ "type": "ping" })).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        home_client_state(&app, &web).await,
        "not_connected",
        "a paired but idle device token plus a browser socket is still not the desktop app"
    );

    let mut tray = Client::connect(&base, &device).await;
    tray.presence("online", None).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let live = home_client_state(&app, &web).await;
    assert!(
        live == "connected" || live == "tracking",
        "desktop device socket should count as connected, got {live}"
    );

    tray.presence("online", Some(("wow", "World of Warcraft")))
        .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(home_client_state(&app, &web).await, "tracking");

    drop(tray);
    tokio::time::sleep(Duration::from_millis(250)).await;
    stale_device_tokens(&pool).await;
    browser.send(json!({ "type": "ping" })).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        home_client_state(&app, &web).await,
        "not_connected",
        "closing the desktop socket must not leave Connected while the website stays open"
    );
}

/// Once someone has had the app, `known` stays true after their device sign-in is revoked
/// and purged, and the answer is only ever about the viewer.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn desktop_client_known_outlives_the_device_token(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let paired = signup(&app, "paired@example.com", "paired").await;
    let other = signup(&app, "other@example.com", "otheruser").await;

    for path in ["/api/v1/home", "/api/v1/home/week"] {
        assert!(!client_known(&app, &paired, path).await, "{path}");
    }

    pair(&app, &paired).await;
    sqlx::query("DELETE FROM auth_tokens WHERE kind = 'device'")
        .execute(&pool)
        .await
        .unwrap();

    for path in ["/api/v1/home", "/api/v1/home/week"] {
        assert!(client_known(&app, &paired, path).await, "{path}");
        assert!(!client_known(&app, &other, path).await, "{path}");
    }
}

async fn client_known(app: &axum::Router, token: &str, path: &str) -> bool {
    let r = api(app, "GET", path, Some(token), None).await;
    assert_eq!(r.status, axum::http::StatusCode::OK, "{}", r.text);
    let body = r.json();
    let client = if path.ends_with("/week") {
        &body["client"]
    } else {
        &body["me"]["client"]
    };
    client["known"].as_bool().expect("client.known")
}

/// `client.version` as `/home/week` reports it, checked to match `/home`.
async fn client_version(app: &axum::Router, token: &str) -> Value {
    let week = api(app, "GET", "/api/v1/home/week", Some(token), None).await;
    assert_eq!(week.status, axum::http::StatusCode::OK, "{}", week.text);
    let version = week.json()["client"]["version"].clone();
    let home = api(app, "GET", "/api/v1/home", Some(token), None).await;
    assert_eq!(
        home.json()["me"]["client"]["version"],
        version,
        "{}",
        home.text
    );
    version
}

async fn set_device(pool: &PgPool, id: uuid::Uuid, version: Option<&str>, minutes_ago: i32) {
    sqlx::query(
        "UPDATE auth_tokens SET app_version = $2,
         last_used_at = now() - make_interval(mins => $3) WHERE id = $1",
    )
    .bind(id)
    .bind(version)
    .bind(minutes_ago)
    .execute(pool)
    .await
    .unwrap();
}

/// The version shown is the one on the app's most recently used sign-in, not the one stamped
/// on an old session; sessions answer only when that sign-in has none.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn desktop_client_version_prefers_the_device_sign_in(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let web = signup(&app, "ver@example.com", "veruser").await;
    assert_eq!(client_version(&app, &web).await, Value::Null);

    pair(&app, &web).await;
    pair(&app, &web).await;
    let ids: Vec<uuid::Uuid> =
        sqlx::query_scalar("SELECT id FROM auth_tokens WHERE kind = 'device' ORDER BY created_at")
            .fetch_all(&pool)
            .await
            .unwrap();
    let (first, second) = (ids[0], ids[1]);
    sqlx::query(
        "INSERT INTO games(id, name) VALUES('cs2', 'Counter-Strike 2') ON CONFLICT DO NOTHING",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s, client_version)
         SELECT gen_random_uuid(), id, 'cs2', now() - interval '90 days',
                now() - interval '90 days' + interval '1 hour', 3600, '0.2.0-11'
         FROM users WHERE handle = 'veruser'",
    )
    .execute(&pool)
    .await
    .unwrap();

    set_device(&pool, first, Some("0.3.0-beta.9"), 60).await;
    set_device(&pool, second, Some("0.3.0-beta.12"), 10).await;
    assert_eq!(client_version(&app, &web).await, "0.3.0-beta.12");

    // last use decides, not which sign-in was made last
    set_device(&pool, first, Some("0.3.0-beta.9"), 1).await;
    assert_eq!(client_version(&app, &web).await, "0.3.0-beta.9");

    // a removed device no longer counts
    sqlx::query("UPDATE auth_tokens SET revoked_at = now() WHERE id = $1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(client_version(&app, &web).await, "0.3.0-beta.12");

    // the current device never reported a version: the session's, not another device's
    set_device(&pool, second, None, 10).await;
    assert_eq!(client_version(&app, &web).await, "0.2.0-11");

    // no device left: the session's
    set_device(&pool, second, Some("0.3.0-beta.12"), 10).await;
    sqlx::query("UPDATE auth_tokens SET revoked_at = now() WHERE kind = 'device'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(client_version(&app, &web).await, "0.2.0-11");
}
