//! Steam import against a local mock of the Steam Web API + OpenID endpoint.
//! No real Steam key is needed or used.
mod common;
use axum::extract::{Form, Query};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use common::*;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::HashMap;

const GABEN: &str = "76561197960287930";
const PRIVATE: &str = "76561190000000002";
const KEY: &str = "test-key-not-real";

async fn mock_steam() -> String {
    async fn vanity(Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, StatusCode> {
        if q.get("key").map(String::as_str) != Some(KEY) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(Json(match q.get("vanityurl").map(String::as_str) {
            Some("gabelogannewell") => json!({ "response": { "steamid": GABEN, "success": 1 } }),
            _ => json!({ "response": { "success": 42, "message": "No match" } }),
        }))
    }
    async fn owned(Query(q): Query<HashMap<String, String>>) -> Result<String, StatusCode> {
        if q.get("key").map(String::as_str) != Some(KEY) {
            return Err(StatusCode::FORBIDDEN);
        }
        assert_eq!(q.get("include_appinfo").map(String::as_str), Some("1"));
        match q.get("steamid").map(String::as_str) {
            Some(GABEN) => Ok(include_str!("fixtures/steam_owned_games.json").to_string()),
            Some(PRIVATE) => {
                Ok(include_str!("fixtures/steam_owned_games_private.json").to_string())
            }
            _ => Err(StatusCode::INTERNAL_SERVER_ERROR),
        }
    }
    async fn openid(Form(f): Form<HashMap<String, String>>) -> String {
        let ok = f.get("openid.mode").map(String::as_str) == Some("check_authentication")
            && f.get("openid.sig").map(String::as_str) == Some("good-signature");
        format!("ns:http://specs.openid.net/auth/2.0\nis_valid:{ok}\n")
    }
    let app = Router::new()
        .route("/ISteamUser/ResolveVanityURL/v1/", get(vanity))
        .route("/IPlayerService/GetOwnedGames/v1/", get(owned))
        .route("/openid/login", post(openid));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

async fn app_with_mock(pool: PgPool, key: Option<&str>) -> (Router, String) {
    let base = mock_steam().await;
    let b = base.clone();
    let key = key.map(str::to_string);
    let st = state_with(pool, move |c| {
        c.steam_api_key = key;
        c.steam_api_base = b.clone();
        c.steam_openid_url = format!("{b}/openid/login");
    });
    (fraglink_server::router(st), base)
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn link_by_vanity_and_import(pool: PgPool) {
    let (app, _) = app_with_mock(pool.clone(), Some(KEY)).await;
    let t = signup(&app, "g@example.com", "gamer").await;

    assert_eq!(
        api(&app, "POST", "/api/v1/steam/sync", Some(&t), None)
            .await
            .status,
        StatusCode::BAD_REQUEST,
        "not linked yet"
    );
    let r = api(
        &app,
        "POST",
        "/api/v1/steam/link",
        Some(&t),
        Some(json!({ "profile": "https://steamcommunity.com/id/nobody-here/" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["error"], "steam_profile_not_found");
    let r = api(
        &app,
        "POST",
        "/api/v1/steam/link",
        Some(&t),
        Some(json!({ "profile": "https://steamcommunity.com/id/gabelogannewell/" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json()["steamid"], GABEN);
    assert_eq!(r.json()["verified"], false);

    // an Admin > Detection alias: this Steam app counts as a game staff merged it into
    sqlx::query("INSERT INTO detection_aliases(kind, pattern, game_id) VALUES('steam', '1145350', 'hades_ii')")
        .execute(&pool)
        .await
        .unwrap();
    let r = api(&app, "POST", "/api/v1/steam/sync", Some(&t), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v = r.json();
    assert_eq!(v["games"], 3, "games with 0 minutes are skipped");
    // CS2 maps onto the signature id so Steam minutes and tracked sessions merge
    let rows: Vec<(String, i32)> =
        sqlx::query_as("SELECT game_id, minutes_forever FROM steam_playtime ORDER BY steam_appid")
            .fetch_all(&pool)
            .await
            .unwrap();
    let cs2_min = rows
        .iter()
        .find(|(g, _)| g == "cs2")
        .expect("appid 730 maps to cs2")
        .1;
    assert!(rows.iter().any(|(g, _)| g == "dota2"));
    assert!(rows.iter().all(|(_, m)| *m > 0));

    let s = api(&app, "GET", "/api/v1/stats", Some(&t), None)
        .await
        .json();
    let cs2 = s["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["game_id"] == "cs2")
        .unwrap()
        .clone();
    assert_eq!(cs2["display_tier"], "tracked");
    assert_eq!(cs2["tracked_min"], cs2_min);

    // icon lookup for friends' trays: our own icon paths only, never a third-party URL
    let ic = api(
        &app,
        "GET",
        "/api/v1/games/icons?ids=cs2,dota2,steam:999,wow-unknown",
        Some(&t),
        None,
    )
    .await
    .json();
    assert_eq!(ic["cs2"]["steam_appid"], 730);
    assert_eq!(ic["cs2"]["icon_path"], "/icons/games/32/cs2.png");
    assert!(ic["cs2"]["icon_url"].is_null());
    assert!(ic["dota2"]["icon_url"].is_null());
    assert_eq!(ic["steam:999"]["steam_appid"], 999);
    assert!(ic.get("wow-unknown").is_none());

    // cooldown
    let r = api(&app, "POST", "/api/v1/steam/sync", Some(&t), None).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.json()["error"], "steam_sync_cooldown");
    sqlx::query("UPDATE linked_accounts SET last_sync_at = now() - interval '11 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        api(&app, "POST", "/api/v1/steam/sync", Some(&t), None)
            .await
            .status,
        StatusCode::OK
    );
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM steam_playtime")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 3, "re-import updates in place");
    // each import is recorded for Admin > All games; changed game rows get updated_at and
    // a system audit entry, and an unchanged re-import adds none
    let (ok, detail): (bool, String) = sqlx::query_as(
        "SELECT last_ok_at IS NOT NULL, detail FROM job_runs WHERE job = 'steam_sync'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(ok);
    assert!(detail.contains("games"), "{detail}");
    let (audits, stamped): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM admin_audit WHERE action = 'game.steam_sync' AND actor_id IS NULL),
                (SELECT count(*) FROM games WHERE updated_at IS NOT NULL)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(audits > 0 && stamped > 0, "{audits} {stamped}");
    let hades: String =
        sqlx::query_scalar("SELECT game_id FROM steam_playtime WHERE steam_appid = 1145350")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        hades, "hades_ii",
        "aliased Steam app stays merged after a re-sync"
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn resync_moves_an_old_steam_snapshot_onto_its_game(pool: PgPool) {
    let (app, _) = app_with_mock(pool.clone(), Some(KEY)).await;
    let t = signup(&app, "keep@example.com", "keeper").await;
    let r = api(
        &app,
        "POST",
        "/api/v1/steam/link",
        Some(&t),
        Some(json!({ "profile": "https://steamcommunity.com/id/gabelogannewell/" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let uid: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'keeper'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO games(id, name, verified) VALUES ('steam:730', 'Counter-Strike 2', true)
         ON CONFLICT DO NOTHING",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO steam_playtime(user_id, steam_appid, game_id, minutes_forever, minutes_2weeks, fetched_at)
         VALUES ($1, 730, 'steam:730', 11, 0, now())",
    )
    .bind(uid)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s)
         VALUES (gen_random_uuid(), $1, 'steam:730', now() - interval '1 hour', now(), 3600)",
    )
    .bind(uid)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO hours_entries(id, user_id, game_id, tier, source, minutes, captured_at)
         VALUES (gen_random_uuid(), $1, 'steam:730', 'imported', 'manual', 80, timestamptz '2026-10-01')",
    )
    .bind(uid)
    .execute(&pool)
    .await
    .unwrap();
    let r = api(&app, "POST", "/api/v1/steam/sync", Some(&t), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // an old steam:730 history moves onto the game the app id belongs to (cs2), the
    // same row moves as Admin merge: nothing copied, added together or dropped
    let (gid, minutes): (String, i32) = sqlx::query_as(
        "SELECT game_id, minutes_forever FROM steam_playtime WHERE steam_appid = 730",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(gid, "cs2");
    assert_eq!(
        minutes, 61234,
        "the Steam counter refreshes on the same row"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM steam_playtime WHERE steam_appid = 730")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sessions WHERE game_id = 'cs2'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT coalesce(sum(minutes),0) FROM hours_entries WHERE game_id = 'cs2' AND tier = 'imported'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        80
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM game_retirements WHERE game_id = 'steam:730' AND successor_id = 'cs2' AND merged"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    let dota: String =
        sqlx::query_scalar("SELECT game_id FROM steam_playtime WHERE steam_appid = 570")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        dota, "dota2",
        "a snapshot that did not exist yet uses the signature id"
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn private_profile_explains_setting(pool: PgPool) {
    let (app, _) = app_with_mock(pool.clone(), Some(KEY)).await;
    let t = signup(&app, "p@example.com", "private").await;
    api(
        &app,
        "POST",
        "/api/v1/steam/link",
        Some(&t),
        Some(json!({ "profile": PRIVATE })),
    )
    .await;
    let r = api(&app, "POST", "/api/v1/steam/sync", Some(&t), None).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.json()["error"], "steam_private");
    assert!(
        r.json()["message"]
            .as_str()
            .unwrap()
            .contains("Game details"),
        "{}",
        r.text
    );
    let st: String = sqlx::query_scalar("SELECT sync_status FROM linked_accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(st, "private");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn missing_key_and_upstream_errors(pool: PgPool) {
    let (app, _) = app_with_mock(pool.clone(), None).await;
    let t = signup(&app, "k@example.com", "nokey").await;
    // linking by SteamID64 needs no key
    assert_eq!(
        api(
            &app,
            "POST",
            "/api/v1/steam/link",
            Some(&t),
            Some(json!({ "profile": GABEN }))
        )
        .await
        .status,
        StatusCode::OK
    );
    let r = api(&app, "POST", "/api/v1/steam/sync", Some(&t), None).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(r.json()["error"], "steam_not_configured");

    // upstream failure: the key must never appear in errors
    let (app, _) = app_with_mock(pool, Some(KEY)).await;
    let t = signup(&app, "u@example.com", "upstream").await;
    api(
        &app,
        "POST",
        "/api/v1/steam/link",
        Some(&t),
        Some(json!({ "profile": "76561190000000099" })),
    )
    .await;
    let r = api(&app, "POST", "/api/v1/steam/sync", Some(&t), None).await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
    assert!(!r.text.contains(KEY), "{}", r.text);
}

fn openid_query(base: &str, steamid: &str, sig: &str, state: &str) -> String {
    let claimed = format!("https://steamcommunity.com/openid/id/{steamid}");
    let return_to = format!("http://localhost:8787/auth/steam/callback?state={state}");
    let params = [
        ("openid.ns", "http://specs.openid.net/auth/2.0"),
        ("openid.mode", "id_res"),
        ("openid.op_endpoint", &format!("{base}/openid/login")),
        ("openid.claimed_id", &claimed),
        ("openid.identity", &claimed),
        ("openid.return_to", &return_to),
        ("openid.response_nonce", "2026-09-26T10:00:00Zabc"),
        ("openid.assoc_handle", "1234567890"),
        (
            "openid.signed",
            "signed,op_endpoint,claimed_id,identity,return_to,response_nonce,assoc_handle",
        ),
        ("openid.sig", sig),
    ];
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params)
        .finish();
    format!("state={state}&{query}")
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn sign_in_through_steam_verifies_link(pool: PgPool) {
    let (app, base) = app_with_mock(pool.clone(), Some(KEY)).await;
    let r = form(
        &app,
        "/signup",
        None,
        Some(ORIGIN),
        "email=o%40example.com&handle=openid&password=correct+horse+battery&dob_year=1990&dob_month=01&dob_day=15",
    )
    .await;
    let cookie = r.cookie().unwrap();

    let r = page(&app, "/auth/steam/start", Some(&cookie)).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert!(r
        .location()
        .starts_with(&format!("{base}/openid/login?openid.ns=")));
    // the start call leaves a nonce in the browser that the callback must match
    let state = r.headers["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .strip_prefix("fl_steam_state=")
        .unwrap()
        .to_string();
    // a link sent to somebody who never started a sign-in links nothing
    let r = page(
        &app,
        &format!(
            "/auth/steam/callback?{}",
            openid_query(&base, GABEN, "good-signature", &state)
        ),
        Some(&cookie),
    )
    .await;
    assert!(r.location().starts_with("/?msg="), "{}", r.location());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM linked_accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
    // from here on the browser sends both cookies
    let cookie = format!("{cookie}; fl_steam_state={state}");

    // forged signature is refused
    let r = page(
        &app,
        &format!(
            "/auth/steam/callback?{}",
            openid_query(&base, GABEN, "forged", &state)
        ),
        Some(&cookie),
    )
    .await;
    assert!(r.location().starts_with("/?err="), "{}", r.location());
    // assertion from a different OP endpoint is refused without asking it
    let r = page(
        &app,
        &format!(
            "/auth/steam/callback?{}",
            openid_query("https://evil.example", GABEN, "good-signature", &state)
        ),
        Some(&cookie),
    )
    .await;
    assert!(r.location().starts_with("/?err="));
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM linked_accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);

    let r = page(
        &app,
        &format!(
            "/auth/steam/callback?{}",
            openid_query(&base, GABEN, "good-signature", &state)
        ),
        Some(&cookie),
    )
    .await;
    assert!(r.location().starts_with("/?msg="), "{}", r.location());
    let (uid, verified): (String, bool) =
        sqlx::query_as("SELECT provider_uid, verified FROM linked_accounts")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(uid, GABEN);
    assert!(verified);

    // the same Steam account can't be verified by a second Fraglink account
    let r = form(
        &app,
        "/signup",
        None,
        Some(ORIGIN),
        "email=o2%40example.com&handle=openid2&password=correct+horse+battery&dob_year=1990&dob_month=01&dob_day=15",
    )
    .await;
    let cookie2 = format!("{}; fl_steam_state={state}", r.cookie().unwrap());
    let r = page(
        &app,
        &format!(
            "/auth/steam/callback?{}",
            openid_query(&base, GABEN, "good-signature", &state)
        ),
        Some(&cookie2),
    )
    .await;
    assert!(r.location().contains("already"), "{}", r.location());

    // the dashboard shows the verified link
    let home = page(&app, "/", Some(&cookie)).await;
    assert!(
        home.text.contains(GABEN) && home.text.contains("Verified"),
        "{}",
        home.text
    );
}
