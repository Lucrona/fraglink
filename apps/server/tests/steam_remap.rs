//! Steam auto-remap: `steam:<appid>` rows move onto the catalogue game once the games
//! list knows the app id, through Admin merge's row moves. Nothing is summed or lost.
mod common;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use common::*;
use fraglink_server::AppState;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::HashMap;
use uuid::Uuid;

const GABEN: &str = "76561197960287930";
const KEY: &str = "test-key-not-real";

const LIST: &str = r#"[
 {"id":"1308492082369003631","name":"Microsoft Flight Simulator 2024","executables":[{"name":"limitless/flightsimulator2024.exe","os":"win32","is_launcher":false}],"third_party_skus":[{"distributor":"steam","id":"2537590"}]},
 {"id":"2001","name":"Twin One","executables":[{"name":"twinone.exe","os":"win32","is_launcher":false}],"third_party_skus":[{"distributor":"steam","id":"999001"}]},
 {"id":"2002","name":"Twin Two","executables":[{"name":"twintwo.exe","os":"win32","is_launcher":false}],"third_party_skus":[{"distributor":"steam","id":"999001"}]},
 {"id":"2003","name":"Remap Test Shooter","executables":[{"name":"s2_mp64_ship.exe","os":"win32","is_launcher":false}],"third_party_skus":[{"distributor":"steam","id":"476620"},{"distributor":"steam","id":"476600"}]},
 {"id":"2004","name":"Aliased Game","executables":[{"name":"aliased.exe","os":"win32","is_launcher":false}],"third_party_skus":[{"distributor":"steam","id":"555001"}]},
 {"id":"2005","name":"Hades II","executables":[{"name":"hades2.exe","os":"win32","is_launcher":false}],"third_party_skus":[{"distributor":"steam","id":"1145350"}]}
]"#;

const MSFS: &str = "microsoft_flight_simulator_2024";

fn with_list(
    pool: PgPool,
    f: impl FnOnce(&mut fraglink_server::Config),
) -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("detectable")).unwrap();
    std::fs::write(dir.path().join("detectable/discord.json"), LIST).unwrap();
    let data = dir.path().to_path_buf();
    let st = state_with(pool, move |c| {
        c.data_dir = data;
        f(c);
    });
    let built = fraglink_server::games::build_from_cache(dir.path(), &st.sigs).unwrap();
    st.games.install(built);
    (st, dir)
}

async fn user(pool: &PgPool, handle: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users(id, email, handle, display_name, password_hash) VALUES($1, $2, $3, $3, 'x')",
    )
    .bind(id)
    .bind(format!("{handle}@example.com"))
    .bind(handle)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn game(pool: &PgPool, id: &str) {
    sqlx::query(
        "INSERT INTO games(id, name, verified) VALUES($1, $1, true) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

async fn snapshot(pool: &PgPool, u: Uuid, appid: i32, gid: &str, min: i32, fetched: &str) {
    game(pool, gid).await;
    sqlx::query(
        "INSERT INTO steam_playtime(user_id, steam_appid, game_id, minutes_forever, minutes_2weeks, fetched_at)
         VALUES($1, $2, $3, $4, 0, $5::timestamptz)",
    )
    .bind(u)
    .bind(appid)
    .bind(gid)
    .bind(min)
    .bind(fetched)
    .execute(pool)
    .await
    .unwrap();
}

async fn session(pool: &PgPool, u: Uuid, gid: &str, start: &str, secs: i32) {
    game(pool, gid).await;
    sqlx::query(
        "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s)
         VALUES(gen_random_uuid(), $1, $2, $3::timestamptz, $3::timestamptz + make_interval(secs => $4), $4)",
    )
    .bind(u)
    .bind(gid)
    .bind(start)
    .bind(secs)
    .execute(pool)
    .await
    .unwrap();
}

async fn shown(pool: &PgPool, u: Uuid, gid: &str) -> Option<i64> {
    sqlx::query_scalar(
        "SELECT display_min FROM user_game_stats WHERE user_id = $1 AND game_id = $2",
    )
    .bind(u)
    .bind(gid)
    .fetch_optional(pool)
    .await
    .unwrap()
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn remap_moves_snapshot_and_sessions_and_keeps_the_total(pool: PgPool) {
    let (st, _d) = with_list(pool.clone(), |_| {});
    let u = user(&pool, "pilot").await;
    snapshot(
        &pool,
        u,
        2537590,
        "steam:2537590",
        4208,
        "2026-11-04T03:25:00Z",
    )
    .await;
    session(&pool, u, "steam:2537590", "2026-10-20T10:00:00Z", 1800).await; // before the snapshot
    session(&pool, u, MSFS, "2026-12-10T21:51:27Z", 3656).await; // after it
    sqlx::query(
        "INSERT INTO hours_entries(id, user_id, game_id, tier, source, minutes, captured_at)
                 VALUES (gen_random_uuid(), $1, 'steam:2537590', 'estimated', 'manual', 5, now())",
    )
    .bind(u)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(shown(&pool, u, "steam:2537590").await, Some(4208));
    assert_eq!(shown(&pool, u, MSFS).await, Some(60));

    for slot in [&st.home_public, &st.games_tab] {
        *slot.lock().unwrap() = Some((std::time::Instant::now(), json!({})));
    }
    let r = fraglink_server::steam_remap::run(&st).await.unwrap();
    assert_eq!(
        r.merged,
        vec![("steam:2537590".to_string(), MSFS.to_string())]
    );
    assert!(st.home_public.lock().unwrap().is_none(), "merge left home");
    assert!(st.games_tab.lock().unwrap().is_none(), "merge left the tab");

    // one row now: Steam's counter plus the play after it (4208 + 3656 s, which the
    // view rounds to 61 min) = 71.1 h, not the 4208 + 60 + 30 a sum would give
    assert_eq!(shown(&pool, u, MSFS).await, Some(4269));
    assert_eq!(shown(&pool, u, "steam:2537590").await, None);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM steam_playtime WHERE game_id = 'microsoft_flight_simulator_2024'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT minutes_forever::bigint FROM steam_playtime WHERE steam_appid = 2537590"
        )
        .await,
        4208,
        "counter not changed"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM sessions WHERE game_id = 'microsoft_flight_simulator_2024'"
        )
        .await,
        2
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM hours_entries WHERE game_id = 'microsoft_flight_simulator_2024'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM sessions WHERE game_id LIKE 'steam:%'"
        )
        .await,
        0
    );
    // logged for Admin history, as the system
    assert_eq!(count(&pool, "SELECT count(*) FROM admin_audit WHERE actor_id IS NULL AND actor_handle = 'Steam auto-merge' AND action = 'game.merge' AND target = 'game:steam:2537590'").await, 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM game_catalogue_history WHERE actor_kind = 'system' AND action = 'merged' AND game_id = 'microsoft_flight_simulator_2024'").await, 1);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn old_id_resolves_through_the_alias_and_rerun_is_a_no_op(pool: PgPool) {
    let (st, _d) = with_list(pool.clone(), |_| {});
    let u = user(&pool, "pilot2").await;
    snapshot(
        &pool,
        u,
        2537590,
        "steam:2537590",
        100,
        "2026-11-04T03:25:00Z",
    )
    .await;
    fraglink_server::steam_remap::run(&st).await.unwrap();
    assert_eq!(
        fraglink_server::retire::effective_id(&st, "steam:2537590")
            .await
            .unwrap(),
        MSFS
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM game_retirements WHERE game_id = 'steam:2537590' AND successor_id = 'microsoft_flight_simulator_2024' AND merged AND NOT partial").await, 1);

    let snap = |p: PgPool| async move {
        sqlx::query_as::<_, (String, i32, i32)>(
            "SELECT game_id, steam_appid, minutes_forever FROM steam_playtime ORDER BY steam_appid",
        )
        .fetch_all(&p)
        .await
        .unwrap()
    };
    let before = snap(pool.clone()).await;
    let r = fraglink_server::steam_remap::run(&st).await.unwrap();
    assert!(r.merged.is_empty() && r.skipped.is_empty(), "{r:?}");
    assert_eq!(snap(pool.clone()).await, before);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM admin_audit WHERE actor_handle = 'Steam auto-merge'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn skips_ambiguous_alias_and_multi_appid(pool: PgPool) {
    let (st, _d) = with_list(pool.clone(), |_| {});
    let u = user(&pool, "skipper").await;
    // two catalogue games list 999001
    snapshot(&pool, u, 999001, "steam:999001", 50, "2026-11-04T03:25:00Z").await;
    // staff fix-up for 555001
    snapshot(&pool, u, 555001, "steam:555001", 60, "2026-11-04T03:25:00Z").await;
    sqlx::query("INSERT INTO detection_aliases(kind, pattern, game_id) VALUES('steam', '555001', 'aliased_game')")
        .execute(&pool).await.unwrap();
    // CoD WWII: two app ids, one player, one game
    snapshot(
        &pool,
        u,
        476620,
        "steam:476620",
        1746,
        "2026-11-04T03:25:00Z",
    )
    .await;
    snapshot(
        &pool,
        u,
        476600,
        "steam:476600",
        402,
        "2026-11-04T03:25:00Z",
    )
    .await;
    let w = shown(&pool, u, "steam:476620").await;

    let r = fraglink_server::steam_remap::run(&st).await.unwrap();
    assert!(r.merged.is_empty(), "{r:?}");
    let why: HashMap<String, String> = r
        .skipped
        .iter()
        .map(|(s, _, w)| (s.clone(), w.clone()))
        .collect();
    assert!(why["steam:999001"].starts_with("ambiguous"), "{why:?}");
    assert!(why["steam:555001"].starts_with("alias"), "{why:?}");
    assert!(
        why["steam:476620"].starts_with("multiple Steam app ids"),
        "{why:?}"
    );
    assert!(
        why["steam:476600"].starts_with("multiple Steam app ids"),
        "{why:?}"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM steam_playtime WHERE game_id LIKE 'steam:%'"
        )
        .await,
        4,
        "nothing moved"
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM game_retirements").await,
        0
    );
    assert_eq!(shown(&pool, u, "steam:476620").await, w);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM games WHERE id IN ('remap_test_shooter', 'twin_one', 'twin_two', 'aliased_game')"
        )
        .await,
        0,
        "a skipped game gets no new games row"
    );

    // also when the second app id's snapshot already sits on the catalogue game
    game(&pool, "remap_test_shooter").await;
    sqlx::query(
        "UPDATE steam_playtime SET game_id = 'remap_test_shooter' WHERE steam_appid = 476600",
    )
    .execute(&pool)
    .await
    .unwrap();
    let r = fraglink_server::steam_remap::run(&st).await.unwrap();
    assert!(r.merged.is_empty(), "{r:?}");
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM steam_playtime WHERE game_id = 'steam:476620'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn reimport_does_not_recreate_the_steam_id(pool: PgPool) {
    async fn owned(Query(q): Query<HashMap<String, String>>) -> Result<String, StatusCode> {
        if q.get("key").map(String::as_str) != Some(KEY) {
            return Err(StatusCode::FORBIDDEN);
        }
        match q.get("steamid").map(String::as_str) {
            Some(GABEN) => Ok(include_str!("fixtures/steam_owned_games.json").to_string()),
            _ => Err(StatusCode::INTERNAL_SERVER_ERROR),
        }
    }
    async fn vanity() -> Json<Value> {
        Json(json!({ "response": { "steamid": GABEN, "success": 1 } }))
    }
    let mock = Router::new()
        .route("/ISteamUser/ResolveVanityURL/v1/", get(vanity))
        .route("/IPlayerService/GetOwnedGames/v1/", get(owned));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let b = base.clone();
    let (st, _d) = with_list(pool.clone(), move |c| {
        c.steam_api_key = Some(KEY.into());
        c.steam_api_base = b;
    });
    let app = fraglink_server::router(st.clone());
    let t = signup(&app, "hades@example.com", "hadesfan").await;
    let r = api(
        &app,
        "POST",
        "/api/v1/steam/link",
        Some(&t),
        Some(json!({ "profile": "https://steamcommunity.com/id/gabelogannewell/" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let u: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'hadesfan'")
        .fetch_one(&pool)
        .await
        .unwrap();
    // imported before the games list knew Hades II's app id
    snapshot(
        &pool,
        u,
        1145350,
        "steam:1145350",
        900,
        "2026-11-04T03:25:00Z",
    )
    .await;
    session(&pool, u, "steam:1145350", "2026-10-01T10:00:00Z", 600).await;

    for _ in 0..2 {
        sqlx::query("UPDATE linked_accounts SET last_sync_at = NULL WHERE user_id = $1")
            .bind(u)
            .execute(&pool)
            .await
            .unwrap();
        let r = api(&app, "POST", "/api/v1/steam/sync", Some(&t), None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM steam_playtime WHERE game_id LIKE 'steam:%'"
            )
            .await,
            0
        );
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM sessions WHERE game_id LIKE 'steam:%'"
            )
            .await,
            0
        );
        let (gid, min): (String, i32) = sqlx::query_as(
            "SELECT game_id, minutes_forever FROM steam_playtime WHERE steam_appid = 1145350",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(gid, "hades2", "the list's frozen id for Hades II");
        assert_eq!(min, 1500, "Steam's counter refreshes on the moved row");
    }
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM game_retirements WHERE game_id = 'steam:1145350'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM admin_audit WHERE actor_handle = 'Steam auto-merge'"
        )
        .await,
        1
    );
}
