//! Staff-verified tick and the 18+ game rules.
mod common;
use axum::http::StatusCode;
use axum::Router;
use common::*;
use serde_json::json;
use sqlx::PgPool;

const GAME: &str = "steam:999001";
const NAME: &str = "Secret Night";

/// An 18+ game played by `ann` in the last hour, who is in it now.
async fn seed(pool: &PgPool) {
    sqlx::query("INSERT INTO games(id, name, steam_appid, verified) VALUES($1, $2, 999001, true)")
        .bind(GAME)
        .bind(NAME)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO game_flags(game_id, adult_override) VALUES($1, 'yes')")
        .bind(GAME)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s, source)
         SELECT gen_random_uuid(), id, $1, now() - interval '1 hour', now() - interval '1 minute', 3540, 'live'
         FROM users WHERE handle = 'ann'",
    )
    .bind(GAME)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO presence(user_id, status, game_id, game_name, session_started_at, heartbeat_at, updated_at)
         SELECT id, 'online', $1, $2, now(), now(), now() FROM users WHERE handle = 'ann'",
    )
    .bind(GAME)
    .bind(NAME)
    .execute(pool)
    .await
    .unwrap();
}

async fn befriend(pool: &PgPool, a: &str, b: &str) {
    sqlx::query(
        "INSERT INTO friendships(user_a, user_b, status, requested_by, accepted_at)
         SELECT least(x.id, y.id), greatest(x.id, y.id), 'accepted', x.id, now()
         FROM users x, users y WHERE x.handle = $1 AND y.handle = $2",
    )
    .bind(a)
    .bind(b)
    .execute(pool)
    .await
    .unwrap();
}

async fn set(app: &Router, token: &str, body: serde_json::Value) -> Resp {
    api(app, "POST", "/api/v1/me/privacy", Some(token), Some(body)).await
}

/// Every surface that names what another player plays.
async fn surfaces(app: &Router, viewer: Option<&str>) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let mut paths = vec![
        ("profile", "/api/v1/users/ann/profile"),
        ("games list", "/api/v1/users/ann/profile?show=games"),
        ("home", "/api/v1/home"),
    ];
    if viewer.is_some() {
        paths.extend([
            ("friends", "/api/v1/friends"),
            ("friends activity", "/api/v1/friends/activity"),
            ("friend summary", "/api/v1/friends/ann/summary"),
            ("leaderboard 7d", "/api/v1/leaderboard/steam:999001"),
            (
                "leaderboard all",
                "/api/v1/leaderboard/steam:999001?period=all",
            ),
        ]);
    }
    for (what, path) in paths {
        let r = api(app, "GET", path, viewer, None).await;
        assert_eq!(r.status, StatusCode::OK, "{what}: {}", r.text);
        out.push((what, r.text));
    }
    out
}

async fn assert_concealed(app: &Router, viewer: Option<&str>, who: &str) {
    for (what, text) in surfaces(app, viewer).await {
        assert!(!text.contains(NAME), "{who} saw the name in {what}: {text}");
        if what.starts_with("leaderboard") {
            assert!(!text.contains("\"ann\""), "{who} saw ann on {what}: {text}");
        }
    }
}

async fn assert_shown(app: &Router, viewer: &str) {
    let all = surfaces(app, Some(viewer)).await;
    for what in ["profile", "games list", "friends", "friends activity"] {
        let text = &all.iter().find(|s| s.0 == what).unwrap().1;
        assert!(text.contains(NAME), "{what} should name it: {text}");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn who_sees_an_18_plus_game(pool: PgPool) {
    let state = state(pool.clone());
    let app = fraglink_server::router(state.clone());
    let ann = signup(&app, "ann@example.com", "ann").await;
    let bob = signup(&app, "bob@example.com", "bob").await;
    seed(&pool).await;
    befriend(&pool, "ann", "bob").await;

    // both switches start off
    let me = api(&app, "GET", "/api/v1/me", Some(&bob), None)
        .await
        .json();
    assert_eq!(me["user"]["show_adult_games"], false, "{me}");
    assert_eq!(me["user"]["show_adult_publicly"], false, "{me}");

    assert_concealed(&app, None, "signed out").await;
    assert_concealed(&app, Some(&bob), "default adult").await;

    // the viewer opting in is not enough on its own
    let r = set(&app, &bob, json!({ "show_adult_games": true })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_concealed(&app, Some(&bob), "owner not sharing").await;

    // nor is the owner sharing
    let r = set(&app, &ann, json!({ "show_adult_publicly": true })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_concealed(&app, None, "signed out, owner sharing").await;
    assert_shown(&app, &bob).await;
    set(&app, &bob, json!({ "show_adult_games": false })).await;
    assert_concealed(&app, Some(&bob), "viewer off, owner sharing").await;
    set(&app, &bob, json!({ "show_adult_games": true })).await;

    // the public signature image never names it, sharing or not
    let card = fraglink_server::sig::card_for(&state, "ann")
        .await
        .unwrap()
        .unwrap();
    assert!(!card.line1.contains(NAME) && !card.line2.contains(NAME));

    // under-18: never, even with the switch already stored, and it can't be turned on
    sqlx::query(
        "UPDATE users SET is_minor = true, birth_date = (now() - interval '15 years')::date
         WHERE handle = 'bob'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_concealed(&app, Some(&bob), "minor").await;
    let r = set(&app, &bob, json!({ "show_adult_games": true })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = set(&app, &bob, json!({ "show_adult_publicly": true })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // no date of birth on file: treated like under-18, even with the switch stored
    sqlx::query(
        "UPDATE users SET is_minor = false, birth_date = NULL, show_adult_games = true WHERE handle = 'bob'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_concealed(&app, Some(&bob), "no date of birth").await;
    let me = api(&app, "GET", "/api/v1/me", Some(&bob), None)
        .await
        .json();
    assert_eq!(me["user"]["adult_settings"], false, "{me}");
    assert_eq!(me["user"]["show_adult_games"], false, "{me}");
    let r = set(&app, &bob, json!({ "show_adult_games": true })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = set(&app, &bob, json!({ "show_adult_publicly": true })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // once a date of birth showing 18+ is on file, the switches work again
    sqlx::query("UPDATE users SET birth_date = '1990-01-15' WHERE handle = 'bob'")
        .execute(&pool)
        .await
        .unwrap();
    let me = api(&app, "GET", "/api/v1/me", Some(&bob), None)
        .await
        .json();
    assert_eq!(me["user"]["adult_settings"], true, "{me}");
    assert_shown(&app, &bob).await;
}

/// Other viewers see the owner's totals with the 18+ hours counted, but never the game.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn totals_keep_18_plus_hours_without_naming_the_game(pool: PgPool) {
    let state = state(pool.clone());
    let app = fraglink_server::router(state.clone());
    let _ann = signup(&app, "ann@example.com", "ann").await;
    let bob = signup(&app, "bob@example.com", "bob").await;
    seed(&pool).await;
    // ann also played an ordinary game for 30 minutes
    sqlx::query("INSERT INTO games(id, name, verified) VALUES('steam:999002', 'Plain Game', true)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s, source)
         SELECT gen_random_uuid(), id, 'steam:999002', now() - interval '3 hours', now() - interval '150 minutes', 1800, 'live'
         FROM users WHERE handle = 'ann'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let own = api(&app, "GET", "/api/v1/users/ann/profile", Some(&_ann), None)
        .await
        .json();
    let own_total = own["overall"]["total_min"].as_i64().unwrap();
    assert!(own_total >= 80, "{own}");
    for viewer in [None, Some(bob.as_str())] {
        let r = api(&app, "GET", "/api/v1/users/ann/profile", viewer, None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        assert!(
            !r.text.contains(NAME) && !r.text.contains(GAME),
            "{}",
            r.text
        );
        assert!(r.text.contains("Plain Game"), "{}", r.text);
        let p = r.json();
        assert_eq!(p["overall"]["total_min"].as_i64(), Some(own_total), "{p}");
        assert_eq!(p["games_total"], 1, "{p}");
    }
    let card = fraglink_server::sig::card_for(&state, "ann")
        .await
        .unwrap()
        .unwrap();
    assert!(!card.line1.contains(NAME) && !card.line2.contains(NAME));
    let hours = (own_total + 30) / 60;
    assert!(
        card.line2.contains(&format!("{hours} h total"))
            || card.line2.contains(&format!("{hours}h total")),
        "{} vs {own_total}",
        card.line2
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn owner_always_sees_their_own(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let ann = signup(&app, "ann@example.com", "ann").await;
    seed(&pool).await;
    for path in [
        "/api/v1/users/ann/profile",
        "/api/v1/users/ann/profile?show=games",
    ] {
        let r = api(&app, "GET", path, Some(&ann), None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        assert!(r.text.contains(NAME), "{path}: {}", r.text);
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn verified_and_18_plus_are_admin_only(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let tok = signup(&app, "mod@example.com", "modder").await;
    let flags = "/api/v1/admin/games/wow/flags";

    // the games that had the tick keep it
    let seeded: Vec<String> = sqlx::query_scalar(
        "SELECT game_id FROM game_flags WHERE verified_at IS NOT NULL ORDER BY game_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        seeded,
        [
            "112_operator",
            "hearthstone",
            "marvel_rivals",
            "star_citizen",
            "steam:793460",
            "wow"
        ]
    );

    let body = json!({ "verified": false });
    let r = api(&app, "POST", flags, None, Some(body.clone())).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    // a player, then a moderator
    for role in [None, Some("moderator")] {
        sqlx::query("UPDATE users SET role = $1 WHERE handle = 'modder'")
            .bind(role)
            .execute(&pool)
            .await
            .unwrap();
        let r = api(&app, "POST", flags, Some(&tok), Some(body.clone())).await;
        assert!(!r.status.is_success(), "{role:?}: {}", r.text);
    }
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'modder'")
        .execute(&pool)
        .await
        .unwrap();

    let page = api(&app, "GET", "/api/v1/games/page/wow", None, None).await;
    assert_eq!(page.json()["verified"], true, "{}", page.text);

    let r = api(&app, "POST", flags, Some(&tok), Some(body)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json()["flags"]["verified"], false);
    let page = api(&app, "GET", "/api/v1/games/page/wow", None, None).await;
    assert_eq!(page.json()["verified"], false, "{}", page.text);
    let ov = api(&app, "GET", "/api/v1/games/overrides", None, None).await;
    let f: fraglink_core::overrides::OverrideFile = serde_json::from_str(&ov.text).unwrap();
    let staff = f.staff_verified.expect("staff set");
    assert!(!staff.contains(&"wow".to_string()), "{staff:?}");
    assert!(staff.contains(&"hearthstone".to_string()), "{staff:?}");
    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM game_catalogue_history WHERE game_id = 'wow' AND action = 'edited'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(logged, 1);

    let bad = api(
        &app,
        "POST",
        flags,
        Some(&tok),
        Some(json!({ "adult": "maybe" })),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);

    // marking it 18+ drops it from the public list at once, even with "Always show"
    let show = api(
        &app,
        "POST",
        "/api/v1/admin/games/wow",
        Some(&tok),
        Some(json!({ "catalogue_listing": "show" })),
    )
    .await;
    assert_eq!(show.status, StatusCode::OK, "{}", show.text);
    let listed =
        |v: serde_json::Value| v["games"].as_array().unwrap().iter().any(|g| g[0] == "wow");
    let cat = api(&app, "GET", "/api/v1/games/catalogue", None, None).await;
    assert!(listed(cat.json()));
    let r = api(
        &app,
        "POST",
        flags,
        Some(&tok),
        Some(json!({ "adult": "yes" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let cat = api(&app, "GET", "/api/v1/games/catalogue", None, None).await;
    assert!(!listed(cat.json()));
    let hidden = api(&app, "GET", "/api/v1/games/page/wow", None, None).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND, "{}", hidden.text);
}
