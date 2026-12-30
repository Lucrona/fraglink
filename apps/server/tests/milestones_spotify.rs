mod common;
use axum::http::StatusCode;
use common::*;
use fraglink_server::presence::{self, ListeningTo};
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn forty_six_milestones_and_spotify_presence(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "ms@example.com", "miles").await;
    let b = signup(&app, "fr@example.com", "friend").await;
    api(
        &app,
        "POST",
        "/api/v1/friends/request",
        Some(&a),
        Some(json!({"handle": "friend"})),
    )
    .await;
    api(
        &app,
        "POST",
        "/api/v1/friends/request",
        Some(&b),
        Some(json!({"handle": "miles"})),
    )
    .await;

    sqlx::query("INSERT INTO games (id, name, verified) VALUES ('wow', 'World of Warcraft', true)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO sessions (id, user_id, game_id, started_at, ended_at, duration_s)
         SELECT gen_random_uuid(), id, 'wow', now() - interval '12 hours', now() - interval '1 hour', 39600
         FROM users WHERE handle = 'miles'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let profile = api(&app, "GET", "/api/v1/users/miles/profile", Some(&a), None)
        .await
        .json();
    let catalog = profile["milestones"]["catalog"]
        .as_array()
        .expect("catalog");
    assert_eq!(catalog.len(), 46, "{profile}");
    assert_eq!(profile["milestones"]["total"], 46);
    assert!(catalog
        .iter()
        .any(|m| m["title"] == "10h" && m["earned"] == true));
    assert!(catalog
        .iter()
        .any(|m| m["title"] == "Marathon session" && m["earned"] == true));
    assert!(catalog
        .iter()
        .any(|m| m["title"] == "Beta Pioneer" && m["earned"] == true));
    assert!(catalog
        .iter()
        .any(|m| m["title"] == "First Friend" && m["earned"] == true));
    assert!(catalog.iter().all(|m| m["game_name"].is_null()));
    let titles: Vec<&str> = catalog.iter().filter_map(|m| m["title"].as_str()).collect();
    assert!(!titles
        .iter()
        .any(|t| t.contains("Warcraft") || t.contains("WoW")));
    let featured = profile["milestones"]["items"].as_array().expect("featured");
    let featured_titles: Vec<&str> = featured
        .iter()
        .filter_map(|m| m["title"].as_str())
        .collect();
    assert!(featured_titles.contains(&"Marathon session"), "{profile}");
    assert!(featured_titles.contains(&"Beta Pioneer"), "{profile}");
    assert!(featured_titles.contains(&"10h"), "{profile}");
    assert_eq!(featured.len(), 6, "{profile}");

    let saved = api(
        &app,
        "POST",
        "/api/v1/me/spotify",
        Some(&a),
        Some(json!({"url": "open.spotify.com/user/miles.fm", "show_spotify_status": true})),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert_eq!(
        saved.json()["spotify_url"],
        "https://open.spotify.com/user/miles.fm"
    );

    let bad = api(
        &app,
        "POST",
        "/api/v1/me/spotify",
        Some(&a),
        Some(json!({"url": "https://example.com/not-spotify"})),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    let uid: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'miles'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let st = state(pool.clone());
    presence::set_from_with(
        &st,
        uid,
        "miles",
        "online",
        Some(None),
        None,
        Some(Some(ListeningTo {
            track: "Song".into(),
            artist: "Artist".into(),
            source: "spotify".into(),
        })),
    )
    .await
    .unwrap();

    let view = api(&app, "GET", "/api/v1/users/miles/profile", Some(&b), None)
        .await
        .json();
    assert_eq!(view["presence"]["listening_to"]["track"], "Song");
    assert!(view["presence"]["game_name"].is_null());
    let friend_profile = api(&app, "GET", "/api/v1/users/friend/profile", Some(&b), None)
        .await
        .json();
    let miles_on_friend = friend_profile["friends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["handle"] == "miles")
        .expect("miles on friend profile");
    assert_eq!(miles_on_friend["listening_to"]["track"], "Song");
    assert!(miles_on_friend["game_name"].is_null());
    let friends_page = api(&app, "GET", "/api/v1/friends/page", Some(&b), None)
        .await
        .json();
    let miles_on_list = friends_page["friends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["handle"] == "miles")
        .expect("miles on friends page");
    assert_eq!(
        miles_on_list["presence"]["listening_to"]["track"], "Song",
        "{friends_page}"
    );
    assert!(
        view["linked"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["provider"] == "spotify"),
        "{view}"
    );

    presence::set_from_with(
        &st,
        uid,
        "miles",
        "online",
        Some(Some(presence::GameRef {
            id: "wow".into(),
            name: None,
            started_at: None,
            detail: None,
            hidden: false,
        })),
        None,
        None,
    )
    .await
    .unwrap();
    let playing = api(&app, "GET", "/api/v1/users/miles/profile", Some(&b), None)
        .await
        .json();
    assert_eq!(playing["presence"]["game_name"], "World of Warcraft");
    assert!(playing["presence"]["listening_to"].is_null(), "{playing}");
    let playing_friend = api(&app, "GET", "/api/v1/users/friend/profile", Some(&b), None)
        .await
        .json();
    let miles_playing = playing_friend["friends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["handle"] == "miles")
        .expect("miles playing on friend profile");
    assert_eq!(miles_playing["game_name"], "World of Warcraft");
    assert!(miles_playing["listening_to"].is_null(), "{playing_friend}");

    presence::set_from_with(&st, uid, "miles", "online", Some(None), None, None)
        .await
        .unwrap();
    let back = api(&app, "GET", "/api/v1/users/miles/profile", Some(&b), None)
        .await
        .json();
    assert!(back["presence"]["game_name"].is_null(), "{back}");
    assert_eq!(back["presence"]["listening_to"]["track"], "Song");

    api(
        &app,
        "POST",
        "/api/v1/me/spotify",
        Some(&a),
        Some(json!({"show_spotify_status": false})),
    )
    .await;
    let hidden = api(&app, "GET", "/api/v1/users/miles/profile", Some(&b), None)
        .await
        .json();
    assert!(hidden["presence"]["listening_to"].is_null(), "{hidden}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn ten_hour_milestone_requires_exact_playtime(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let short = signup(&app, "short@example.com", "shorty").await;
    let full = signup(&app, "full@example.com", "fully").await;
    sqlx::query("INSERT INTO games (id, name, verified) VALUES ('cs2', 'Counter-Strike 2', true)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO sessions (id, user_id, game_id, started_at, ended_at, duration_s)
         SELECT gen_random_uuid(), id, 'cs2', now() - interval '11 hours', now() - interval '11 hours' + interval '570 minutes', 34200
         FROM users WHERE handle = 'shorty'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sessions (id, user_id, game_id, started_at, ended_at, duration_s)
         SELECT gen_random_uuid(), id, 'cs2', now() - interval '11 hours', now() - interval '1 hour', 36000
         FROM users WHERE handle = 'fully'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let short_profile = api(
        &app,
        "GET",
        "/api/v1/users/shorty/profile",
        Some(&short),
        None,
    )
    .await
    .json();
    let full_profile = api(
        &app,
        "GET",
        "/api/v1/users/fully/profile",
        Some(&full),
        None,
    )
    .await
    .json();
    let earned = |profile: &serde_json::Value| {
        profile["milestones"]["catalog"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["title"] == "10h" && m["earned"] == true)
    };
    assert!(
        !earned(&short_profile),
        "9.5 h must not earn 10h: {short_profile}"
    );
    assert!(
        earned(&full_profile),
        "10.0 h must earn 10h: {full_profile}"
    );
    let short_ten = short_profile["milestones"]["catalog"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["title"] == "10h")
        .unwrap();
    assert_eq!(short_ten["progress"], 95, "{short_ten}");
}
