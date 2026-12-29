//! Privacy gaps: hidden games, leaderboard blocks, unapproved names, milestones,
//! two-step sign-out, email-change notice, and admin-only game art.
mod common;
use axum::http::StatusCode;
use common::*;
use fraglink_server::presence::{self, GameRef};
use serde_json::json;
use sqlx::PgPool;

const PW: &str = "correct horse battery";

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
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
}

async fn uid(pool: &PgPool, handle: &str) -> uuid::Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn seed_play(pool: &PgPool, handle: &str, game: &str, name: &str, secs: i32) {
    sqlx::query(
        "INSERT INTO games (id, name, verified) VALUES ($1, $2, true) ON CONFLICT DO NOTHING",
    )
    .bind(game)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sessions (id, user_id, game_id, started_at, ended_at, duration_s)
         SELECT gen_random_uuid(), id, $2, now() - make_interval(secs => $3), now(), $3
         FROM users WHERE handle = $1",
    )
    .bind(handle)
    .bind(game)
    .bind(secs)
    .execute(pool)
    .await
    .unwrap();
}

fn code_now(secret_b32: &str) -> String {
    let a = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut buf, mut bits, mut out) = (0u32, 0u32, vec![]);
    for c in secret_b32.replace(' ', "").bytes() {
        let v = a.iter().position(|x| *x == c).unwrap() as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push((buf >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    let step = fraglink_server::mfa::current_step();
    format!("{:06}", fraglink_server::mfa::totp_at(&out, step))
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hidden_games_stay_off_friends_list_home_and_sockets(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });

    let a = signup(&app, "hide-a@example.com", "hider").await;
    let b = signup(&app, "hide-b@example.com", "watcher").await;
    befriend(&app, &a, &b, "watcher", "hider").await;
    sqlx::query("INSERT INTO games (id, name, verified) VALUES ('wow', 'World of Warcraft', true) ON CONFLICT DO NOTHING")
        .execute(&pool)
        .await
        .unwrap();
    let hid = uid(&pool, "hider").await;
    presence::set_from(
        &st,
        hid,
        "hider",
        "online",
        Some(Some(GameRef {
            id: "wow".into(),
            name: None,
            started_at: None,
            detail: None,
            hidden: false,
        })),
    )
    .await
    .unwrap();
    sqlx::query("INSERT INTO hidden_games (user_id, game_id) VALUES ($1, 'wow')")
        .bind(hid)
        .execute(&pool)
        .await
        .unwrap();

    let list = api(&app, "GET", "/api/v1/friends", Some(&b), None)
        .await
        .json();
    let p = &list["friends"][0]["presence"];
    assert_eq!(p["status"], "online", "{list}");
    assert!(p["game_id"].is_null() && p["game_name"].is_null(), "{list}");

    let page = api(&app, "GET", "/api/v1/friends/page", Some(&b), None)
        .await
        .json();
    let fp = &page["friends"][0]["presence"];
    assert!(
        fp["game_id"].is_null() && fp["game_name"].is_null(),
        "{page}"
    );

    let home = api(&app, "GET", "/api/v1/home", Some(&b), None)
        .await
        .json();
    let live = home["now_playing"].as_array().cloned().unwrap_or_default();
    assert!(
        !live.iter().any(|r| r["handle"] == "hider"),
        "hidden game leaked on home: {home}"
    );
    assert_eq!(home["me"]["friends_in_game"], 0, "{home}");

    let sum = api(&app, "GET", "/api/v1/friends/hider/summary", Some(&b), None)
        .await
        .json();
    assert!(
        sum["presence"]["game_id"].is_null() && sum["presence"]["game_name"].is_null(),
        "{sum}"
    );

    // hiding while friends are watching pushes a presence without the game
    sqlx::query("DELETE FROM hidden_games WHERE user_id = $1")
        .bind(hid)
        .execute(&pool)
        .await
        .unwrap();
    presence::push_to_friends(&st, hid, "hider").await.unwrap();
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut ws_req = format!("{}/api/v1/ws", base.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    ws_req
        .headers_mut()
        .insert("authorization", format!("Bearer {b}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();
    use futures_util::StreamExt;
    let hello = ws.next().await.unwrap().unwrap();
    let hello: serde_json::Value = serde_json::from_str(hello.to_text().unwrap()).unwrap();
    assert_eq!(hello["type"], "hello");
    assert_eq!(
        hello["friends"]["friends"][0]["presence"]["game_name"],
        "World of Warcraft"
    );

    api(
        &app,
        "POST",
        "/api/v1/me/games/hide",
        Some(&a),
        Some(json!({ "game_id": "wow", "hidden": true })),
    )
    .await;
    let mut saw = false;
    for _ in 0..8 {
        let Ok(Some(Ok(msg))) =
            tokio::time::timeout(std::time::Duration::from_secs(2), ws.next()).await
        else {
            break;
        };
        let v: serde_json::Value =
            serde_json::from_str(msg.to_text().unwrap_or("")).unwrap_or(json!({}));
        if v["type"] == "presence" && v["handle"] == "hider" {
            assert!(v["game_id"].is_null() && v["game_name"].is_null(), "{v}");
            saw = true;
            break;
        }
    }
    assert!(saw, "friends never got the hide update");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn leaderboards_hide_blocked_players_both_ways(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "lb-a@example.com", "alpha").await;
    let b = signup(&app, "lb-b@example.com", "bravo").await;
    let c = signup(&app, "lb-c@example.com", "charlie").await;
    seed_play(&pool, "alpha", "wow", "World of Warcraft", 7200).await;
    seed_play(&pool, "bravo", "wow", "World of Warcraft", 3600).await;
    seed_play(&pool, "charlie", "wow", "World of Warcraft", 1800).await;

    api(
        &app,
        "POST",
        "/api/v1/blocks",
        Some(&a),
        Some(json!({ "handle": "bravo" })),
    )
    .await;

    let ranks = |tok: String, period: &'static str| {
        let app = app.clone();
        async move {
            api(
                &app,
                "GET",
                &format!("/api/v1/leaderboard/wow?period={period}"),
                Some(&tok),
                None,
            )
            .await
            .json()["ranks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["handle"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        }
    };
    for period in ["all", "7d"] {
        let seen_by_a = ranks(a.clone(), period).await;
        assert!(
            seen_by_a.contains(&"alpha".into()) && seen_by_a.contains(&"charlie".into()),
            "{period} {seen_by_a:?}"
        );
        assert!(
            !seen_by_a.contains(&"bravo".into()),
            "{period} {seen_by_a:?}"
        );
        let seen_by_b = ranks(b.clone(), period).await;
        assert!(
            !seen_by_b.contains(&"alpha".into()),
            "{period} {seen_by_b:?}"
        );
        let seen_by_c = ranks(c.clone(), period).await;
        assert!(
            seen_by_c.contains(&"alpha".into()) && seen_by_c.contains(&"bravo".into()),
            "{period} {seen_by_c:?}"
        );
    }

    let home = api(&app, "GET", "/api/v1/home", Some(&a), None)
        .await
        .json();
    let tops: Vec<String> = home["top_players"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|r| r["handle"].as_str().map(str::to_string))
        .collect();
    assert!(tops.contains(&"charlie".into()), "{home}");
    assert!(!tops.contains(&"bravo".into()), "{home}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn game_page_top_players_hide_blocked_accounts(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    sqlx::query(
        "INSERT INTO games (id, name, verified) VALUES ('wow_forever', 'World of Warcraft Forever', true)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, verified = true",
    )
    .execute(&pool)
    .await
    .unwrap();
    let viewer = signup(&app, "gp-v@example.com", "viewer1").await;
    let blocked = signup(&app, "gp-b@example.com", "blocked1").await;
    let others = ["alpha1", "bravo1", "charlie1", "delta1"];
    for h in others {
        signup(&app, &format!("{h}@example.com"), h).await;
        seed_play(&pool, h, "wow_forever", "World of Warcraft Forever", 3600).await;
    }
    seed_play(
        &pool,
        "viewer1",
        "wow_forever",
        "World of Warcraft Forever",
        1800,
    )
    .await;
    seed_play(
        &pool,
        "blocked1",
        "wow_forever",
        "World of Warcraft Forever",
        7200,
    )
    .await;
    api(
        &app,
        "POST",
        "/api/v1/blocks",
        Some(&viewer),
        Some(json!({ "handle": "blocked1" })),
    )
    .await;
    let _ = blocked;

    let page = api(
        &app,
        "GET",
        "/api/v1/games/page/world-of-warcraft-forever",
        Some(&viewer),
        None,
    )
    .await
    .json();
    let tops: Vec<String> = page["top_players"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|r| r["handle"].as_str().map(str::to_string))
        .collect();
    assert!(
        page["top_players_visible"] == true,
        "board should be visible: {page}"
    );
    assert!(tops.contains(&"alpha1".into()), "{page}");
    assert!(!tops.contains(&"blocked1".into()), "{page}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn unapproved_program_names_stay_with_the_owner(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let owner = signup(&app, "own@example.com", "ownerp").await;
    let friend = signup(&app, "frn@example.com", "friendp").await;
    befriend(&app, &owner, &friend, "friendp", "ownerp").await;
    let oid = uid(&pool, "ownerp").await;
    presence::set_from(
        &st,
        oid,
        "ownerp",
        "online",
        Some(Some(GameRef {
            id: "exe:secretgame.exe".into(),
            name: Some("Secret Game".into()),
            started_at: None,
            detail: None,
            hidden: false,
        })),
    )
    .await
    .unwrap();
    seed_play(&pool, "ownerp", "exe:secretgame.exe", "Unlisted game", 600).await;

    let fl = api(&app, "GET", "/api/v1/friends", Some(&friend), None)
        .await
        .json();
    assert_eq!(fl["friends"][0]["presence"]["game_name"], "a game");
    assert!(!fl.to_string().contains("Secret Game"), "{fl}");
    assert!(!fl.to_string().contains("secretgame.exe"), "{fl}");

    let home = api(&app, "GET", "/api/v1/home", Some(&friend), None)
        .await
        .json();
    assert!(!home.to_string().contains("Secret Game"), "{home}");
    assert!(!home.to_string().contains("secretgame.exe"), "{home}");

    let profile = api(
        &app,
        "GET",
        "/api/v1/users/ownerp/profile",
        Some(&friend),
        None,
    )
    .await
    .json();
    assert!(!profile.to_string().contains("Secret Game"), "{profile}");
    assert!(!profile.to_string().contains("secretgame.exe"), "{profile}");

    let mine = api(
        &app,
        "GET",
        "/api/v1/users/ownerp/profile",
        Some(&owner),
        None,
    )
    .await
    .json();
    assert!(
        mine.to_string().contains("Secret Game"),
        "owner should still see their name: {mine}"
    );

    let stats = api(&app, "GET", "/api/v1/stats", Some(&owner), None)
        .await
        .json();
    assert!(stats.to_string().contains("Secret Game"), "{stats}");

    let act = api(&app, "GET", "/api/v1/friends/activity", Some(&friend), None)
        .await
        .json();
    assert!(!act.to_string().contains("Secret Game"), "{act}");

    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'friendp'")
        .execute(&pool)
        .await
        .unwrap();
    api(
        &app,
        "POST",
        "/api/v1/games/suggest",
        None,
        Some(json!({ "exe": "secretgame.exe", "name": "Secret Game" })),
    )
    .await;
    let q = api(
        &app,
        "GET",
        "/api/v1/admin/suggestions",
        Some(&friend),
        None,
    )
    .await
    .json();
    assert!(
        q.to_string().contains("secretgame.exe") || q.to_string().contains("Secret Game"),
        "staff queue should still show the suggestion: {q}"
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn milestones_follow_the_achievements_switch(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "ms-a@example.com", "milea").await;
    let b = signup(&app, "ms-b@example.com", "mileb").await;
    seed_play(&pool, "milea", "wow", "World of Warcraft", 7200).await;
    let shown = api(&app, "GET", "/api/v1/users/milea/profile", Some(&b), None)
        .await
        .json();
    assert!(shown["milestones"].is_object(), "{shown}");
    api(
        &app,
        "POST",
        "/api/v1/me/privacy",
        Some(&a),
        Some(json!({ "privacy": { "achievements": false } })),
    )
    .await;
    let hidden = api(&app, "GET", "/api/v1/users/milea/profile", Some(&b), None)
        .await
        .json();
    assert!(hidden["achievements"].is_null(), "{hidden}");
    assert!(hidden["milestones"].is_null(), "{hidden}");
    let own = api(&app, "GET", "/api/v1/users/milea/profile", Some(&a), None)
        .await
        .json();
    assert!(own["milestones"].is_object(), "{own}");
    let home = api(&app, "GET", "/api/v1/home", Some(&a), None)
        .await
        .json();
    assert!(home["signed_in"] == true, "{home}");
    let sig = api(&app, "GET", "/api/v1/sig/milea.png", None, None).await;
    assert_eq!(sig.status, StatusCode::OK, "{}", sig.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn turning_on_two_step_signs_out_other_sessions(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let web = signup(&app, "mfa2@example.com", "mfakeep").await;
    let other = api(
        &app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({ "email": "mfakeep", "password": PW })),
    )
    .await
    .json()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let device = pair(&app, &web).await;
    assert_eq!(
        api(&app, "GET", "/api/v1/me", Some(&device), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        api(&app, "GET", "/api/v1/stats", Some(&device), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        api(&app, "GET", "/api/v1/friends", Some(&device), None)
            .await
            .status,
        StatusCode::OK
    );

    let setup = api(
        &app,
        "POST",
        "/api/v1/me/mfa/setup",
        Some(&web),
        Some(json!({ "password": PW })),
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
        Some(&web),
        Some(json!({ "code": code_now(&secret) })),
    )
    .await;
    assert_eq!(en.status, StatusCode::OK, "{}", en.text);

    assert_eq!(
        api(&app, "GET", "/api/v1/me", Some(&web), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        api(&app, "GET", "/api/v1/me", Some(&other), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        api(&app, "GET", "/api/v1/me", Some(&device), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        api(&app, "GET", "/api/v1/stats", Some(&device), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn turning_on_two_step_closes_other_websockets(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });

    let web = signup(&app, "mfa-ws@example.com", "mfaws").await;
    let device = pair(&app, &web).await;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let connect = |tok: String| {
        let base = base.clone();
        async move {
            let mut ws_req = format!("{}/api/v1/ws", base.replace("http://", "ws://"))
                .into_client_request()
                .unwrap();
            ws_req
                .headers_mut()
                .insert("authorization", format!("Bearer {tok}").parse().unwrap());
            tokio_tungstenite::connect_async(ws_req).await.unwrap().0
        }
    };
    let mut keep = connect(web.clone()).await;
    let mut drop = connect(device.clone()).await;
    use futures_util::StreamExt;
    let hello = keep.next().await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(hello.to_text().unwrap()).unwrap()["type"],
        "hello"
    );
    let hello = drop.next().await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(hello.to_text().unwrap()).unwrap()["type"],
        "hello"
    );

    let setup = api(
        &app,
        "POST",
        "/api/v1/me/mfa/setup",
        Some(&web),
        Some(json!({ "password": PW })),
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
        Some(&web),
        Some(json!({ "code": code_now(&secret) })),
    )
    .await;
    assert_eq!(en.status, StatusCode::OK, "{}", en.text);

    let closed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            match drop.next().await {
                None | Some(Err(_)) => break true,
                Some(Ok(msg)) if msg.is_close() => break true,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await
    .unwrap_or(false);
    assert!(closed, "the other device socket should close");

    let still = tokio::time::timeout(std::time::Duration::from_millis(400), keep.next()).await;
    assert!(
        still.is_err(),
        "the current session socket should stay open: {still:?}"
    );
    assert_eq!(
        api(&app, "GET", "/api/v1/me", Some(&web), None)
            .await
            .status,
        StatusCode::OK
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn changing_email_notifies_the_old_address(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let t = signup(&app, "old-mail@example.com", "mailer").await;
    fraglink_server::mailer::outbox().lock().unwrap().clear();
    let r = api(
        &app,
        "POST",
        "/api/v1/me/email",
        Some(&t),
        Some(json!({ "current_password": PW, "new_email": "new-mail@example.com" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let box_ = fraglink_server::mailer::outbox().lock().unwrap().clone();
    let note = box_
        .iter()
        .find(|m| m.to == "old-mail@example.com")
        .expect("old address should get a notice");
    assert!(
        note.subject.to_lowercase().contains("email"),
        "{}",
        note.subject
    );
    let body = format!("{} {}", note.body, note.html.clone().unwrap_or_default());
    assert!(
        body.to_lowercase().contains("wasn't you") || body.to_lowercase().contains("wasnt you"),
        "{body}"
    );
    assert!(body.contains("support@playfraglink.com"), "{body}");
    assert!(!box_
        .iter()
        .any(|m| m.to == "new-mail@example.com" && m.subject.contains("changed")));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn only_admins_can_change_game_art_and_steam_ids(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin = signup(&app, "art-a@example.com", "artadmin").await;
    let moder = signup(&app, "art-m@example.com", "artmod").await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'artadmin'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET role = 'moderator' WHERE handle = 'artmod'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO games (id, name, verified) VALUES ('wow', 'World of Warcraft', true)")
        .execute(&pool)
        .await
        .unwrap();

    let r = api(
        &app,
        "GET",
        "/api/v1/admin/games/wow/media",
        Some(&moder),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    let r = api(
        &app,
        "POST",
        "/api/v1/admin/games/wow/media",
        Some(&moder),
        Some(json!({ "steam_appid": 1091500 })),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    let r = api(
        &app,
        "POST",
        "/api/v1/admin/games/wow/art/url",
        Some(&moder),
        Some(json!({ "url": "https://example.com/art.jpg" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    let r = api(
        &app,
        "DELETE",
        "/api/v1/admin/games/wow/art",
        Some(&moder),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);

    let r = api(
        &app,
        "POST",
        "/api/v1/admin/games/wow/media",
        Some(&admin),
        Some(json!({ "steam_appid": 1091500 })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    // moderators keep approvals
    let r = api(&app, "GET", "/api/v1/admin/suggestions", Some(&moder), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}
