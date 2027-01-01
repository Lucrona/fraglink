//! Public Games page filter: adult/junk titles stay off `/games` and search,
//! staff can override, and hours / profile / game pages stay available.
mod common;
use axum::http::StatusCode;
use common::*;
use fraglink_server::catalogue_filter::load_store_signals;
use serde_json::json;
use sqlx::PgPool;

const PAGE: &str = "<!doctype html><html><head>\n<!--seo--><title>Games · Fraglink</title><!--/seo-->\n</head><body><div data-game-root>x</div></body></html>";

fn app_with_site(pool: PgPool, tag: &str) -> axum::Router {
    let dir = std::env::temp_dir().join(format!("fraglink-cf-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("games-one.html"), PAGE).unwrap();
    fraglink_server::router(state_with(pool, |c| c.site_dir = dir))
}

async fn seed_game(pool: &PgPool, id: &str, name: &str, appid: Option<i32>) {
    sqlx::query(
        "INSERT INTO games (id, name, verified, steam_appid) VALUES ($1, $2, true, $3)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, verified = true, steam_appid = excluded.steam_appid",
    )
    .bind(id)
    .bind(name)
    .bind(appid)
    .execute(pool)
    .await
    .unwrap();
}

async fn seed_details(
    pool: &PgPool,
    id: &str,
    appid: Option<i32>,
    typ: &str,
    name: &str,
    ids: &[i32],
) {
    let details = json!({
        "type": typ,
        "name": name,
        "content_descriptors": { "ids": ids, "notes": null }
    });
    sqlx::query(
        "INSERT INTO game_feed_cache (game_id, steam_appid, details_json, details_ok, details_fetched_at)
         VALUES ($1, $2, $3, true, now())
         ON CONFLICT (game_id) DO UPDATE SET
           steam_appid = excluded.steam_appid,
           details_json = excluded.details_json,
           details_ok = true,
           details_fetched_at = now()",
    )
    .bind(id)
    .bind(appid)
    .bind(&details)
    .execute(pool)
    .await
    .unwrap();
}

fn ids_in(cat: &serde_json::Value) -> Vec<String> {
    cat["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g[0].as_str().unwrap().to_string())
        .collect()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn auto_hides_adult_and_demo_keeps_normal_and_hours(pool: PgPool) {
    let app = app_with_site(pool.clone(), "auto");
    seed_game(&pool, "stardew_valley", "Stardew Valley", Some(413150)).await;
    seed_game(&pool, "being_a_dik", "Being a DIK", Some(1070770)).await;
    seed_game(&pool, "brotato_demo", "Brotato Demo", Some(1942280)).await;
    seed_game(&pool, "cs2", "Counter-Strike 2", Some(730)).await;
    seed_game(
        &pool,
        "little_nightmares_ii",
        "Little Nightmares II",
        Some(1443440),
    )
    .await;
    seed_details(
        &pool,
        "stardew_valley",
        Some(413150),
        "game",
        "Stardew Valley",
        &[],
    )
    .await;
    seed_details(
        &pool,
        "being_a_dik",
        Some(1070770),
        "game",
        "Being a DIK",
        &[1, 3, 4, 5],
    )
    .await;
    seed_details(
        &pool,
        "brotato_demo",
        Some(1942280),
        "demo",
        "Brotato Demo",
        &[],
    )
    .await;
    seed_details(&pool, "cs2", Some(730), "game", "Counter-Strike 2", &[2, 5]).await;
    seed_details(
        &pool,
        "little_nightmares_ii",
        Some(1443440),
        "demo",
        "Little Nightmares II Demo",
        &[],
    )
    .await;

    let tok = signup(&app, "pat@example.com", "pat").await;
    sqlx::query(
        "INSERT INTO sessions (id, user_id, game_id, started_at, ended_at, duration_s)
         SELECT gen_random_uuid(), id, 'being_a_dik', now() - interval '2 hours', now() - interval '1 hour', 3600
         FROM users WHERE handle = 'pat'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let cat = api(&app, "GET", "/api/v1/games/catalogue", None, None)
        .await
        .json();
    let ids = ids_in(&cat);
    assert!(
        ids.contains(&"stardew_valley".into()) || ids.contains(&"stardew".into()),
        "{ids:?}"
    );
    assert!(
        !(ids.contains(&"stardew_valley".into()) && ids.contains(&"stardew".into())),
        "Stardew Valley listed twice: {ids:?}"
    );
    assert!(
        ids.contains(&"cs2".into()),
        "violence/mature must stay, got {ids:?}"
    );
    assert!(
        ids.contains(&"little_nightmares_ii".into()),
        "full game name with a demo app id must stay, got {ids:?}"
    );
    assert!(
        !ids.contains(&"being_a_dik".into()),
        "adult title leaked: {ids:?}"
    );
    assert!(
        !ids.contains(&"brotato_demo".into()),
        "demo leaked: {ids:?}"
    );

    let search = api(
        &app,
        "GET",
        "/api/v1/games/catalogue?q=being_a_dik",
        None,
        None,
    )
    .await
    .json();
    assert_eq!(
        search["total"], 0,
        "search must not find hidden adult titles: {search}"
    );

    let me = api(&app, "GET", "/api/v1/me/games", Some(&tok), None)
        .await
        .json();
    let games = me["games"].as_array().cloned().unwrap_or_default();
    assert!(
        games
            .iter()
            .any(|g| g["game_id"] == "being_a_dik" && g["total_min"].as_i64().unwrap_or(0) >= 60),
        "own hours for a hidden game must remain: {me}"
    );

    sqlx::query("UPDATE users SET public_profile = true, show_games = true WHERE handle = 'pat'")
        .execute(&pool)
        .await
        .ok();
    let prof = api(&app, "GET", "/api/v1/users/pat/profile", Some(&tok), None)
        .await
        .json();
    let blob = prof.to_string();
    assert!(
        blob.contains("being_a_dik") || blob.contains("Being a DIK"),
        "public profile should still show the hidden game: {prof}"
    );

    let page = api(&app, "GET", "/api/v1/games/page/being-a-dik", None, None).await;
    assert_eq!(
        page.status,
        StatusCode::OK,
        "game page should stay reachable: {}",
        page.text
    );
    assert_eq!(page.json()["game_id"], "being_a_dik");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn staff_can_force_show_or_hide(pool: PgPool) {
    let app = app_with_site(pool.clone(), "ov");
    seed_game(&pool, "being_a_dik", "Being a DIK", Some(1070770)).await;
    seed_game(&pool, "stardew_valley", "Stardew Valley", Some(413150)).await;
    seed_details(
        &pool,
        "being_a_dik",
        Some(1070770),
        "game",
        "Being a DIK",
        &[3, 4],
    )
    .await;
    seed_details(
        &pool,
        "stardew_valley",
        Some(413150),
        "game",
        "Stardew Valley",
        &[],
    )
    .await;

    let tok = signup(&app, "mod@example.com", "modder").await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'modder'")
        .execute(&pool)
        .await
        .unwrap();

    let info = api(
        &app,
        "GET",
        "/api/v1/admin/games/being_a_dik",
        Some(&tok),
        None,
    )
    .await
    .json();
    assert_eq!(info["catalogue_filter"]["would_hide"], true, "{info}");
    assert_eq!(info["catalogue_filter"]["listing"], "auto", "{info}");

    let hide = api(
        &app,
        "POST",
        "/api/v1/admin/games/stardew_valley",
        Some(&tok),
        Some(json!({ "catalogue_listing": "hide" })),
    )
    .await;
    assert_eq!(hide.status, StatusCode::OK, "{}", hide.text);

    let show = api(
        &app,
        "POST",
        "/api/v1/admin/games/being_a_dik",
        Some(&tok),
        Some(json!({ "catalogue_listing": "show" })),
    )
    .await;
    assert_eq!(show.status, StatusCode::OK, "{}", show.text);

    let cat = api(&app, "GET", "/api/v1/games/catalogue", None, None)
        .await
        .json();
    let ids = ids_in(&cat);
    assert!(
        ids.contains(&"being_a_dik".into()),
        "force-show failed: {ids:?}"
    );
    assert!(
        !ids.contains(&"stardew_valley".into()) && !ids.contains(&"stardew".into()),
        "force-hide failed: {ids:?}"
    );

    let bad = api(
        &app,
        "POST",
        "/api/v1/admin/games/stardew_valley",
        Some(&tok),
        Some(json!({ "catalogue_listing": "maybe" })),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
}

fn aliases_in(cat: &serde_json::Value, id: &str) -> Vec<String> {
    cat["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g[0].as_str() == Some(id))
        .and_then(|g| g.get(6))
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn catalogue_folds_only_on_shared_steam_identity(pool: PgPool) {
    let app = app_with_site(pool.clone(), "fold");
    seed_game(&pool, "shadow_warrior", "Shadow Warrior", None).await;
    seed_game(&pool, "shadow_warrior_3", "Shadow Warrior", None).await;
    seed_game(&pool, "named_with_id", "Twin Title", Some(900001)).await;
    seed_game(&pool, "named_without_id", "Twin Title", None).await;
    seed_game(&pool, "shared_a", "Shared One", Some(900002)).await;
    seed_game(&pool, "shared_b", "Shared Two", Some(900002)).await;
    seed_game(&pool, "split_a", "Split Title", Some(900003)).await;
    seed_game(&pool, "split_b", "Split Title", Some(900004)).await;

    let cat = api(&app, "GET", "/api/v1/games/catalogue", None, None)
        .await
        .json();
    let ids = ids_in(&cat);
    assert!(ids.contains(&"shadow_warrior".into()), "{ids:?}");
    assert!(
        ids.contains(&"shadow_warrior_3".into()),
        "same name and no Steam ids must stay separate: {ids:?}"
    );
    assert!(ids.contains(&"named_with_id".into()), "{ids:?}");
    assert!(
        ids.contains(&"named_without_id".into()),
        "same name with one missing Steam id must stay separate: {ids:?}"
    );
    let shared: Vec<_> = ["shared_a", "shared_b"]
        .into_iter()
        .filter(|id| ids.contains(&(*id).into()))
        .collect();
    assert_eq!(shared.len(), 1, "same shared Steam id must merge: {ids:?}");
    let folded = if shared[0] == "shared_a" {
        "shared_b"
    } else {
        "shared_a"
    };
    assert!(
        aliases_in(&cat, shared[0]).contains(&folded.to_string()),
        "{cat}"
    );
    assert!(
        ids.contains(&"split_a".into()) && ids.contains(&"split_b".into()),
        "{ids:?}"
    );

    let tok = signup(&app, "foldmod@example.com", "foldmod").await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'foldmod'")
        .execute(&pool)
        .await
        .unwrap();
    let hide_same_name = api(
        &app,
        "POST",
        "/api/v1/admin/games/shadow_warrior",
        Some(&tok),
        Some(json!({ "catalogue_listing": "hide" })),
    )
    .await;
    assert_eq!(
        hide_same_name.status,
        StatusCode::OK,
        "{}",
        hide_same_name.text
    );
    let hide_shared = api(
        &app,
        "POST",
        &format!("/api/v1/admin/games/{folded}"),
        Some(&tok),
        Some(json!({ "catalogue_listing": "hide" })),
    )
    .await;
    assert_eq!(hide_shared.status, StatusCode::OK, "{}", hide_shared.text);

    let after = api(&app, "GET", "/api/v1/games/catalogue", None, None)
        .await
        .json();
    let after_ids = ids_in(&after);
    assert!(
        after_ids.contains(&"shadow_warrior_3".into()),
        "hiding one same-name game must not hide the other: {after_ids:?}"
    );
    assert!(
        !after_ids.contains(&"shadow_warrior".into()),
        "{after_ids:?}"
    );
    assert!(
        !after_ids.contains(&"shared_a".into()) && !after_ids.contains(&"shared_b".into()),
        "hiding either listing of a shared Steam id must hide the public row: {after_ids:?}"
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn name_only_adult_hides_without_store_flags(pool: PgPool) {
    let app = app_with_site(pool.clone(), "name");
    seed_game(&pool, "hentai_memory", "Hentai Memory", None).await;
    let cat = api(&app, "GET", "/api/v1/games/catalogue", None, None)
        .await
        .json();
    let ids = ids_in(&cat);
    assert!(!ids.contains(&"hentai_memory".into()), "{ids:?}");
}

type SignalRow = (String, Option<String>, Option<String>, Vec<i32>);

async fn signal_rows(pool: &PgPool) -> Vec<SignalRow> {
    let signals = load_store_signals(&state(pool.clone())).await.ok().unwrap();
    let mut rows: Vec<SignalRow> = signals
        .into_iter()
        .map(|(id, s)| (id, s.typ, s.steam_name, s.descriptors))
        .collect();
    rows.sort();
    rows
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn store_signals_follow_details_and_survive_a_failed_refresh(pool: PgPool) {
    seed_details(&pool, "full", Some(1), "demo", "Full Demo", &[3, 4]).await;
    sqlx::query(
        "INSERT INTO game_feed_cache (game_id, details_json, details_ok)
         VALUES ('bare', $1, true), ('no_ids', $2, true), ('never', NULL, false)",
    )
    .bind(json!({"type": "game"}))
    .bind(json!({"name": "No Ids", "content_descriptors": {}}))
    .execute(&pool)
    .await
    .unwrap();

    let text = |s: &str| Some(s.to_string());
    let want: Vec<SignalRow> = vec![
        ("bare".into(), text("game"), None, vec![]),
        ("full".into(), text("demo"), text("Full Demo"), vec![3, 4]),
        ("no_ids".into(), None, text("No Ids"), vec![]),
    ];
    assert_eq!(signal_rows(&pool).await, want);

    // What a failed refresh writes: the last good details stay.
    sqlx::query("UPDATE game_feed_cache SET details_ok = false, details_json = details_json")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(signal_rows(&pool).await, want);

    // A later good fetch replaces them.
    seed_details(&pool, "full", Some(1), "game", "Full", &[]).await;
    assert_eq!(
        signal_rows(&pool).await[1],
        ("full".into(), text("game"), text("Full"), vec![])
    );
}
