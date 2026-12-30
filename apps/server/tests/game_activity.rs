//! "Your activity" on the game page: `GET /api/v1/games/page/{slug}/me`.
mod common;
use axum::http::{header, StatusCode};
use axum::Router;
use common::*;
use serde_json::{json, Value};
use sqlx::PgPool;

const GAME: &str = "niche_quest";
const ME: &str = "/api/v1/games/page/niche-quest/me";

async fn run(pool: &PgPool, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_string()))
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

async fn seed_game(pool: &PgPool) {
    run(
        pool,
        "INSERT INTO games(id, name, verified) VALUES('niche_quest', 'Niche Quest', true)",
    )
    .await;
}

async fn sess(pool: &PgPool, handle: &str, hours_ago: i32, secs: i32) {
    sqlx::query(
        "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s, source)
         SELECT gen_random_uuid(), id, $2, now() - make_interval(hours => $3),
                now() - make_interval(hours => $3) + make_interval(secs => $4), $4, 'live'
         FROM users WHERE handle = $1",
    )
    .bind(handle)
    .bind(GAME)
    .bind(hours_ago)
    .bind(secs)
    .execute(pool)
    .await
    .unwrap();
}

async fn friendship(pool: &PgPool, a: &str, b: &str, status: &str) {
    sqlx::query(
        "INSERT INTO friendships(user_a, user_b, status, requested_by, accepted_at)
         SELECT least(x.id, y.id), greatest(x.id, y.id), $3, x.id,
                CASE WHEN $3 = 'accepted' THEN now() END
         FROM users x, users y WHERE x.handle = $1 AND y.handle = $2",
    )
    .bind(a)
    .bind(b)
    .bind(status)
    .execute(pool)
    .await
    .unwrap();
}

async fn me(app: &Router, token: &str) -> Value {
    let r = api(app, "GET", ME, Some(token), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json()
}

fn friends(v: &Value) -> Vec<String> {
    v["friends"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["handle"].as_str().unwrap().to_string())
        .collect()
}

/// The game's row on a profile as `token` sees it.
async fn profile_row(app: &Router, token: &str, handle: &str) -> Value {
    let r = api(
        app,
        "GET",
        &format!("/api/v1/users/{handle}/profile?show=games&limit=50"),
        Some(token),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json()["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["game_id"] == GAME)
        .cloned()
        .unwrap_or_else(|| panic!("{handle} has no row for the game: {}", r.text))
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hours_and_sessions_match_the_profile(pool: PgPool) {
    seed_game(&pool).await;
    let app = fraglink_server::router(state(pool.clone()));
    let ann = signup(&app, "ann@example.com", "ann").await;

    let r = api(&app, "GET", ME, Some(&ann), None).await;
    assert_eq!(r.headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let v = r.json();
    assert_eq!(v["played"], false, "{v}");
    assert_eq!(v["app_linked"], false, "{v}");
    assert_eq!(v["total_min"], 0, "{v}");
    assert_eq!(v["recent"], json!([]), "{v}");

    // 40 h imported from /played, plus tracked sessions: six recent, one old, one too
    // short to list
    seed_imported(&pool, "ann", GAME, "Niche Quest", 2400).await;
    run(
        &pool,
        "UPDATE hours_entries SET captured_at = now() - interval '30 days'",
    )
    .await;
    for n in 1..=6 {
        sess(&pool, "ann", n * 10, 1000 + n * 97).await;
    }
    sess(&pool, "ann", 24 * 20, 7200).await;
    sess(&pool, "ann", 2, 30).await;

    let v = me(&app, &ann).await;
    let row = profile_row(&app, &ann, "ann").await;
    assert_eq!(v["played"], true, "{v}");
    assert_eq!(v["app_linked"], true, "{v}");
    assert_eq!(v["handle"], "ann", "{v}");
    assert!(v["total_min"].as_i64().unwrap() > 2400, "{v}");
    assert_eq!(v["total_min"], row["total_min"], "{v} vs {row}");
    assert_eq!(v["tenths_7d"], row["tenths_7d"], "{v} vs {row}");
    assert_eq!(v["minutes_7d"], row["minutes_7d"], "{v} vs {row}");
    let recent: Vec<i64> = v["recent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["duration_s"].as_i64().unwrap())
        .collect();
    assert_eq!(recent, [1097, 1194, 1291, 1388, 1485], "{v}");
    assert_eq!(v["last_session_s"], 1097, "{v}");
    assert!(v["last_played_at"].is_string(), "{v}");

    // the public page response carries none of it, signed in or not
    for token in [None, Some(ann.as_str())] {
        let r = api(&app, "GET", "/api/v1/games/page/niche-quest", token, None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let p = r.json();
        for key in ["recent", "friends", "app_linked", "last_session_s"] {
            assert!(p.get(key).is_none(), "{key} on the public response: {p}");
        }
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn signed_out_revoked_and_locked_get_nothing(pool: PgPool) {
    seed_game(&pool).await;
    let app = fraglink_server::router(state(pool.clone()));
    let ann = signup(&app, "ann@example.com", "ann").await;
    sess(&pool, "ann", 3, 600).await;
    let status = |token: Option<String>| {
        let app = app.clone();
        async move { api(&app, "GET", ME, token.as_deref(), None).await.status }
    };
    assert_eq!(status(None).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        status(Some("nonsense".into())).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(status(Some(ann.clone())).await, StatusCode::OK);
    for (lock, unlock) in [
        ("banned_at = now()", "banned_at = NULL"),
        ("suspended_at = now()", "suspended_at = NULL"),
        ("deleted_at = now()", "deleted_at = NULL"),
        ("age_review_at = now()", "age_review_at = NULL"),
    ] {
        run(&pool, &format!("UPDATE users SET {lock}")).await;
        assert_eq!(
            status(Some(ann.clone())).await,
            StatusCode::UNAUTHORIZED,
            "{lock}"
        );
        run(&pool, &format!("UPDATE users SET {unlock}")).await;
    }
    let r = api(&app, "POST", "/api/v1/auth/logout", Some(&ann), None).await;
    assert!(r.status.is_success(), "{}", r.text);
    assert_eq!(status(Some(ann)).await, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn friends_who_play_shows_only_what_their_profiles_would(pool: PgPool) {
    seed_game(&pool).await;
    let app = fraglink_server::router(state(pool.clone()));
    let ann = signup(&app, "ann@example.com", "ann").await;
    signup(&app, "bob@example.com", "bob").await;
    signup(&app, "cat@example.com", "cat").await;
    signup(&app, "dan@example.com", "dan").await;
    sess(&pool, "bob", 5, 3600).await;
    sess(&pool, "cat", 5, 600).await; // no friendship
    sess(&pool, "dan", 5, 600).await; // request not accepted
    friendship(&pool, "ann", "bob", "accepted").await;
    friendship(&pool, "ann", "dan", "pending").await;

    let v = me(&app, &ann).await;
    assert_eq!(friends(&v), ["bob"], "{v}");
    let row = profile_row(&app, &ann, "bob").await;
    assert_eq!(
        v["friends"][0]["total_min"], row["total_min"],
        "{v} vs {row}"
    );

    // a private profile is still open to friends
    run(
        &pool,
        "UPDATE users SET public_profile = false WHERE handle = 'bob'",
    )
    .await;
    assert_eq!(friends(&me(&app, &ann).await), ["bob"]);

    let bob = "(SELECT id FROM users WHERE handle = 'bob')";
    let ann_id = "(SELECT id FROM users WHERE handle = 'ann')";
    let user = |set: &str| format!("UPDATE users SET {set} WHERE handle = 'bob'");
    let cases: Vec<(String, String)> = vec![
        (
            user("share_activity = false"),
            user("share_activity = true"),
        ),
        (
            user("privacy = '{\"games\": false}'"),
            user("privacy = '{}'"),
        ),
        (
            format!("INSERT INTO hidden_games(user_id, game_id) VALUES({bob}, '{GAME}')"),
            "DELETE FROM hidden_games".into(),
        ),
        (
            format!("INSERT INTO blocks(blocker, blocked) VALUES({bob}, {ann_id})"),
            "DELETE FROM blocks".into(),
        ),
        (
            format!("INSERT INTO blocks(blocker, blocked) VALUES({ann_id}, {bob})"),
            "DELETE FROM blocks".into(),
        ),
        (user("deleted_at = now()"), user("deleted_at = NULL")),
        (
            user("delete_after = now() + interval '1 day'"),
            user("delete_after = NULL"),
        ),
        (user("banned_at = now()"), user("banned_at = NULL")),
        (user("suspended_at = now()"), user("suspended_at = NULL")),
        (user("age_review_at = now()"), user("age_review_at = NULL")),
        (user("is_test = true"), user("is_test = false")),
    ];
    for (hide, restore) in cases {
        run(&pool, &hide).await;
        let v = me(&app, &ann).await;
        assert_eq!(v["friends"], json!([]), "{hide}: {v}");
        run(&pool, &restore).await;
        assert_eq!(friends(&me(&app, &ann).await), ["bob"], "{restore}");
    }

    // a suspension that has run out no longer hides them
    run(
        &pool,
        &user(
            "suspended_at = now() - interval '2 days', suspended_until = now() - interval '1 day'",
        ),
    )
    .await;
    assert_eq!(friends(&me(&app, &ann).await), ["bob"]);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn friends_who_play_is_the_top_five_by_hours(pool: PgPool) {
    seed_game(&pool).await;
    let app = fraglink_server::router(state(pool.clone()));
    let ann = signup(&app, "ann@example.com", "ann").await;
    for n in 1..=7 {
        let h = format!("pal{n}");
        signup(&app, &format!("{h}@example.com"), &h).await;
        sess(&pool, &h, 5, n * 600).await;
        friendship(&pool, &h, "ann", "accepted").await;
    }
    let v = me(&app, &ann).await;
    assert_eq!(friends(&v), ["pal7", "pal6", "pal5", "pal4", "pal3"], "{v}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn an_18_plus_game_needs_both_switches(pool: PgPool) {
    seed_game(&pool).await;
    run(
        &pool,
        "INSERT INTO game_flags(game_id, adult_override) VALUES('niche_quest', 'yes')",
    )
    .await;
    let app = fraglink_server::router(state(pool.clone()));
    let ann = signup(&app, "ann@example.com", "ann").await;
    signup(&app, "bob@example.com", "bob").await;
    sess(&pool, "bob", 5, 3600).await;
    friendship(&pool, "ann", "bob", "accepted").await;

    let status = api(&app, "GET", ME, Some(&ann), None).await.status;
    assert_eq!(status, StatusCode::NOT_FOUND, "not opted in, never played");

    run(
        &pool,
        "UPDATE users SET show_adult_games = true WHERE handle = 'ann'",
    )
    .await;
    assert_eq!(
        me(&app, &ann).await["friends"],
        json!([]),
        "bob is not sharing"
    );
    run(
        &pool,
        "UPDATE users SET show_adult_publicly = true WHERE handle = 'bob'",
    )
    .await;
    assert_eq!(friends(&me(&app, &ann).await), ["bob"]);

    // having played it opens the page, but friends still need the viewer's switch
    run(
        &pool,
        "UPDATE users SET show_adult_games = false WHERE handle = 'ann'",
    )
    .await;
    sess(&pool, "ann", 3, 600).await;
    let v = me(&app, &ann).await;
    assert_eq!(v["played"], true, "{v}");
    assert_eq!(v["friends"], json!([]), "{v}");

    // an under-18 viewer gets no page at all
    run(
        &pool,
        "UPDATE users SET show_adult_games = true, is_minor = true,
                birth_date = (now() - interval '15 years')::date WHERE handle = 'ann'",
    )
    .await;
    let status = api(&app, "GET", ME, Some(&ann), None).await.status;
    assert_eq!(status, StatusCode::NOT_FOUND, "minor");
}
