mod common;
use axum::http::StatusCode;
use common::*;
use fraglink_core::wow_played::{sign_with, CharEntry, SIG_KEYS};
use serde_json::{json, Value};
use sqlx::PgPool;

fn entry(name: &str, played: i64, at: i64, tag: &str) -> CharEntry {
    let mut e = CharEntry {
        region: "us".into(),
        realm: "Area 52".into(),
        name: name.into(),
        class: "SHAMAN".into(),
        level: 80,
        played,
        at,
        sv: SIG_KEYS[0].0,
        battletag: tag.into(),
        flavour: String::new(),
        project: 0,
        build: String::new(),
        first: String::new(),
        surname: String::new(),
        guid: String::new(),
        beta: 0,
        confirmed: 0,
        sig: String::new(),
    };
    e.sig = sign_with(SIG_KEYS[0].1, &e);
    e
}

async fn up(app: &axum::Router, t: &str, es: &[CharEntry]) -> Value {
    let r = api(
        app,
        "POST",
        "/api/v1/hours/wow_played",
        Some(t),
        Some(json!({ "game_id": "wow", "characters": es })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    serde_json::from_str(&r.text).unwrap()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn signed_uploads_verify_and_scams_are_refused(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let t = signup(&app, "w@example.com", "wowtester").await;
    sqlx::query("INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified, scopes)
                 SELECT id, 'bnet', '42', 'Thrall#1234', true, 'openid wow.profile' FROM users WHERE handle = 'wowtester'")
        .execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name)
                 SELECT id, 'wow', 'us', 'area-52', 'Thrall' FROM users WHERE handle = 'wowtester'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let now = chrono::Utc::now().timestamp() - 60;

    // a genuine entry for a Battle.net character verifies; one not on the account is self-reported
    let r = up(
        &app,
        &t,
        &[
            entry("Thrall", 360_000, now - 7200, "Thrall#1234"),
            entry("Alt", 3_600, now - 7200, "Thrall#1234"),
        ],
    )
    .await;
    assert_eq!(r["accepted"], 2, "{r}");
    let me: Value = serde_json::from_str(
        &api(&app, "GET", "/api/v1/me/wow", Some(&t), None)
            .await
            .text,
    )
    .unwrap();
    let v: Vec<(String, bool)> = me["characters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_string(),
                c["verified"].as_bool().unwrap(),
            )
        })
        .collect();
    assert!(
        v.contains(&("Thrall".into(), true)) && v.contains(&("Alt".into(), false)),
        "{v:?}"
    );

    // edited after the game wrote it: refused and flagged
    let mut forged = entry("Thrall", 360_000, now - 3600, "Thrall#1234");
    forged.played = 9_000_000;
    let r = up(&app, &t, &[forged]).await;
    assert_eq!(r["rejected"][0]["reason"], "wow_checksum", "{r}");
    // another account's file (validly signed, different BattleTag)
    let r = up(
        &app,
        &t,
        &[entry("Thrall", 370_000, now - 3600, "Someone#9999")],
    )
    .await;
    assert_eq!(r["rejected"][0]["reason"], "wow_battletag", "{r}");
    // /played can't go down
    let r = up(&app, &t, &[entry("Thrall", 100, now - 3000, "Thrall#1234")]).await;
    assert_eq!(r["rejected"][0]["reason"], "wow_decrease", "{r}");
    // more /played than wall-clock time since the last answer
    let r = up(
        &app,
        &t,
        &[entry("Thrall", 360_000 + 90_000, now - 1800, "Thrall#1234")],
    )
    .await;
    assert_eq!(r["rejected"][0]["reason"], "wow_impossible", "{r}");

    let kinds: Vec<String> = sqlx::query_scalar("SELECT DISTINCT kind FROM wow_flags ORDER BY 1")
        .fetch_all(&pool)
        .await
        .unwrap();
    for k in [
        "wow_battletag",
        "wow_checksum",
        "wow_decrease",
        "wow_impossible",
    ] {
        assert!(kinds.iter().any(|x| x == k), "{k} flagged: {kinds:?}");
    }
    // stored value is untouched by every refused upload
    let s: i64 = sqlx::query_scalar("SELECT played_s FROM wow_characters WHERE name = 'Thrall'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(s, 360_000);
}

fn lua(es: &[CharEntry]) -> String {
    let mut s = String::from("FraglinkPlayedDB = {\n\t[\"chars\"] = {\n");
    for e in es {
        s += &format!(
            "\t\t[\"{r}/{m}/{n}\"] = {{ [\"at\"] = {at}, [\"battletag\"] = \"{t}\", [\"class\"] = \"{c}\", [\"level\"] = {l}, [\"name\"] = \"{n}\", [\"played\"] = {p}, [\"realm\"] = \"{m}\", [\"region\"] = \"{r}\", [\"sig\"] = \"{g}\", [\"sv\"] = {sv}, }},\n",
            r = e.region, m = e.realm, n = e.name, at = e.at, t = e.battletag, c = e.class,
            l = e.level, p = e.played, g = e.sig, sv = e.sv
        );
    }
    s + "\t},\n}\n"
}

async fn verified(pool: &PgPool) -> Vec<(String, bool)> {
    sqlx::query_as("SELECT name, verified FROM wow_characters ORDER BY name")
        .fetch_all(pool)
        .await
        .unwrap()
}

/// One PC, several WTF\Account folders: Battle.net A with two WoW licences (WoW1, WoW2:
/// same BattleTag) and a sibling's Battle.net B. Only B's entries are refused; A's from
/// both licences are stored and verified. The same file through the website does the same.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn several_accounts_on_one_pc(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let t = signup(&app, "m@example.com", "multiacct").await;
    let now = chrono::Utc::now().timestamp() - 60;
    let file = [
        entry("Main", 360_000, now - 7200, "Thrall#1234"), // WoW1
        entry("Second", 7_200, now - 7200, "Thrall#1234"), // WoW2, same Battle.net
        entry("Sibling", 99_000, now - 7200, "Jaina#5555"), // another Battle.net
    ];
    // nothing linked yet: all three are kept as self-reported
    let r = api(
        &app,
        "POST",
        "/api/v1/hours/wow_played/file",
        Some(&t),
        Some(json!({ "game_id": "wow", "text": lua(&file) })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v: Value = serde_json::from_str(&r.text).unwrap();
    assert_eq!(
        (v["found"].as_i64(), v["accepted"].as_i64()),
        (Some(3), Some(3)),
        "{v}"
    );
    assert!(verified(&pool).await.iter().all(|c| !c.1));

    // link Battle.net A with Main and Second on it (and, as a test, Sibling too):
    // Sibling still doesn't verify, its stored entry carries B's BattleTag
    sqlx::query("INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified, scopes)
                 SELECT id, 'bnet', '42', 'Thrall#1234', true, 'openid wow.profile' FROM users WHERE handle = 'multiacct'")
        .execute(&pool).await.unwrap();
    for n in ["Main", "Second", "Sibling"] {
        sqlx::query(
            "INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name)
                     SELECT id, 'wow', 'us', 'area-52', $1 FROM users WHERE handle = 'multiacct'",
        )
        .bind(n)
        .execute(&pool)
        .await
        .unwrap();
    }
    let o = api(&app, "POST", "/api/v1/wow/verify/match", Some(&t), None).await;
    assert_eq!(o.status, StatusCode::OK, "{}", o.text);
    assert_eq!(
        verified(&pool).await,
        vec![
            ("Main".into(), true),
            ("Second".into(), true),
            ("Sibling".into(), false)
        ]
    );

    // the next file from that PC: B's newer entry is refused, A's go through
    let file2 = [
        entry("Main", 361_000, now - 3600, "Thrall#1234"),
        entry("Sibling", 100_000, now - 3600, "Jaina#5555"),
    ];
    let v = up(&app, &t, &file2).await;
    assert_eq!(v["accepted"], 1, "{v}");
    assert_eq!(v["rejected"][0]["reason"], "wow_battletag", "{v}");
    // sending it again: Main unchanged, B refused again but flagged once per character
    let v = up(&app, &t, &file2).await;
    assert_eq!(v["unchanged"].as_array().unwrap().len(), 1, "{v}");
    let flags: i64 =
        sqlx::query_scalar("SELECT count(*) FROM wow_flags WHERE kind = 'wow_battletag'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(flags, 1);
    // leaderboard total counts A only through `verified`; the profile shows all
    let main: i64 = sqlx::query_scalar("SELECT played_s FROM wow_characters WHERE name = 'Main'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(main, 361_000);

    // the link now points at another Battle.net (relink): nothing stays verified
    sqlx::query("UPDATE linked_accounts SET display = 'Other#1', provider_uid = '43'")
        .execute(&pool)
        .await
        .unwrap();
    api(&app, "POST", "/api/v1/wow/verify/match", Some(&t), None).await;
    assert!(verified(&pool).await.iter().all(|c| !c.1));

    // a second Fraglink account can't hold the same verified Battle.net link
    signup(&app, "s@example.com", "second1").await;
    let dup = sqlx::query(
        "INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified)
                 SELECT id, 'bnet', '43', 'Other#1', true FROM users WHERE handle = 'second1'",
    )
    .execute(&pool)
    .await;
    assert!(dup.is_err(), "same Battle.net on two Fraglink accounts");

    // junk and oversize files
    let r = api(
        &app,
        "POST",
        "/api/v1/hours/wow_played/file",
        Some(&t),
        Some(json!({ "game_id": "wow", "text": "hello" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = api(
        &app,
        "POST",
        "/api/v1/hours/wow_played/file",
        Some(&t),
        Some(json!({ "game_id": "wow", "text": "x".repeat(1_100_000) })),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

async fn wow_total(pool: &PgPool) -> Option<i32> {
    sqlx::query_scalar(
        "SELECT minutes FROM hours_entries WHERE source = 'wow_addon' ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .unwrap()
}

/// Only Battle.net-verified characters count toward hours and show on the profile.
/// Unverified ones are stored and start counting once they verify.

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn only_verified_characters_count(pool: PgPool) {
    fraglink_server::features::forget();
    let app = fraglink_server::router(state(pool.clone()));
    let t = signup(&app, "v@example.com", "onlyverified").await;
    let now = chrono::Utc::now().timestamp() - 60;

    // nothing linked: stored, but no hours at all
    let r = up(
        &app,
        &t,
        &[
            entry("Thrall", 360_000, now - 7200, "Thrall#1234"),
            entry("Alt", 36_000, now - 7200, "Thrall#1234"),
        ],
    )
    .await;
    assert_eq!(r["accepted"], 2, "{r}");
    assert_eq!(r["total_min"], 0, "{r}");
    assert_eq!(wow_total(&pool).await, None);

    // link Battle.net with only Thrall on it: Thrall counts, Alt doesn't
    sqlx::query("INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified, scopes)
                 SELECT id, 'bnet', '42', 'Thrall#1234', true, 'openid wow.profile' FROM users WHERE handle = 'onlyverified'")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name)
                 SELECT id, 'wow', 'us', 'area-52', 'Thrall' FROM users WHERE handle = 'onlyverified'")
        .execute(&pool).await.unwrap();
    api(&app, "POST", "/api/v1/wow/verify/match", Some(&t), None).await;
    assert_eq!(wow_total(&pool).await, Some(6_000));

    // character details are off by default (Admin > Site settings): no cards on the profile
    let get_profile = || async {
        serde_json::from_str::<Value>(
            &api(
                &app,
                "GET",
                "/api/v1/users/onlyverified/profile",
                Some(&t),
                None,
            )
            .await
            .text,
        )
        .unwrap()
    };
    assert!(get_profile().await["wow_characters"].is_null());
    sqlx::query("INSERT INTO site_settings(key, enabled) VALUES('wow_characters', true)")
        .execute(&pool)
        .await
        .unwrap();
    fraglink_server::features::forget();
    // switched on, the profile lists only the verified character
    let p: Value = serde_json::from_str(
        &api(
            &app,
            "GET",
            "/api/v1/users/onlyverified/profile",
            Some(&t),
            None,
        )
        .await
        .text,
    )
    .unwrap();
    let names: Vec<&str> = p["wow_characters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Thrall"], "{p}");
    // /connect/wow still lists both, so Alt can be verified
    let me: Value = serde_json::from_str(
        &api(&app, "GET", "/api/v1/me/wow", Some(&t), None)
            .await
            .text,
    )
    .unwrap();
    assert_eq!(me["characters"].as_array().unwrap().len(), 2);

    // Alt verifies later: it counts from then on
    sqlx::query(
        "INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name)
                 SELECT id, 'wow', 'us', 'area-52', 'Alt' FROM users WHERE handle = 'onlyverified'",
    )
    .execute(&pool)
    .await
    .unwrap();
    api(&app, "POST", "/api/v1/wow/verify/match", Some(&t), None).await;
    assert_eq!(wow_total(&pool).await, Some(6_600));

    // a character gone from Battle.net (deleted or moved) stops verifying, but the
    // higher total is kept: those hours were played
    sqlx::query("DELETE FROM bnet_characters WHERE name = 'Alt'")
        .execute(&pool)
        .await
        .unwrap();
    api(&app, "POST", "/api/v1/wow/verify/match", Some(&t), None).await;
    assert_eq!(wow_total(&pool).await, Some(6_600));

    // unlinking Battle.net drops the counted hours back to 0
    let r = api(&app, "DELETE", "/api/v1/connect/bnet", Some(&t), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(wow_total(&pool).await, Some(0));
}

async fn shown(pool: &PgPool, handle: &str) -> (i64, i64) {
    sqlx::query_as(
        "SELECT display_min, board_min FROM user_game_stats s JOIN users u ON u.id = s.user_id
         WHERE u.handle = $1 AND s.game_id = 'wow'",
    )
    .bind(handle)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// A lower WoW upload never lowers the shown total or the board; staff can recount.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn lower_uploads_keep_the_higher_total(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let t = signup(&app, "k@example.com", "keephigher").await;
    sqlx::query("INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified, scopes)
                 SELECT id, 'bnet', '42', 'Thrall#1234', true, 'openid wow.profile' FROM users WHERE handle = 'keephigher'")
        .execute(&pool).await.unwrap();
    for n in ["Thrall", "Alt"] {
        sqlx::query(
            "INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name)
                     SELECT id, 'wow', 'us', 'area-52', $1 FROM users WHERE handle = 'keephigher'",
        )
        .bind(n)
        .execute(&pool)
        .await
        .unwrap();
    }
    let now = chrono::Utc::now().timestamp() - 60;
    // first upload: 100 h + 10 h
    let r = up(
        &app,
        &t,
        &[
            entry("Thrall", 360_000, now - 4 * 3600, "Thrall#1234"),
            entry("Alt", 36_000, now - 4 * 3600, "Thrall#1234"),
        ],
    )
    .await;
    assert_eq!(r["total_min"], 6_600, "{r}");
    assert_eq!(shown(&pool, "keephigher").await, (6_600, 6_600));
    // backdate the import so tracked play can land after it, then track 2 h
    sqlx::query("UPDATE hours_entries SET captured_at = now() - interval '3 hours'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s, source)
                 SELECT gen_random_uuid(), id, 'wow', now() - interval '150 minutes', now() - interval '30 minutes', 7200, 'live'
                 FROM users WHERE handle = 'keephigher'")
        .execute(&pool).await.unwrap();
    assert_eq!(shown(&pool, "keephigher").await, (6_720, 6_720));

    // partial upload (only Thrall, +1 h, snapshot just after the session): Alt keeps its hours. /played rose 1 h against 2 h
    // tracked, so the extra hour (menus etc.) is carried forward: 6 660 + 60
    let r = up(
        &app,
        &t,
        &[entry("Thrall", 363_600, now - 1710, "Thrall#1234")],
    )
    .await;
    assert_eq!(r["total_min"], 6_660, "{r}");
    assert!(r["kept_min"].is_null(), "{r}");
    assert_eq!(shown(&pool, "keephigher").await, (6_720, 6_720));

    // a /played that goes down is refused per character; the total stays
    let r = up(&app, &t, &[entry("Alt", 30_000, now, "Thrall#1234")]).await;
    assert_eq!(r["rejected"][0]["reason"], "wow_decrease", "{r}");
    assert_eq!(shown(&pool, "keephigher").await, (6_720, 6_720));
    // an upload adding nothing is not stored and lowers nothing
    let r = up(
        &app,
        &t,
        &[entry("Thrall", 363_600, now - 1710, "Thrall#1234")],
    )
    .await;
    assert!(r["kept_min"].is_null() || r["kept_min"] == 6_720, "{r}");
    assert_eq!(shown(&pool, "keephigher").await, (6_720, 6_720));

    // a higher /played total shrinks carry so minutes + carry stay at the true floor
    let r = up(
        &app,
        &t,
        &[entry("Alt", 36_000 + 3 * 3600, now, "Thrall#1234")],
    )
    .await;
    assert_eq!(r["total_min"], 6_840, "{r}");
    assert_eq!(shown(&pool, "keephigher").await, (6_840, 6_840));
    let c: i32 =
        sqlx::query_scalar("SELECT carry_min FROM hours_entries ORDER BY created_at DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(c, 0);

    // a deleted character (on no Battle.net listing any more) keeps its hours, even through
    // a recount, which only drops the carried extra
    sqlx::query("DELETE FROM bnet_characters WHERE name = 'Alt'")
        .execute(&pool)
        .await
        .unwrap();
    api(&app, "POST", "/api/v1/wow/verify/match", Some(&t), None).await;
    assert_eq!(shown(&pool, "keephigher").await, (6_840, 6_840));
    let r = staff_recount(&app, &pool, "keephigher", "wow").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(shown(&pool, "keephigher").await, (6_840, 6_840));
    let r = staff_recount(&app, &pool, "keephigher", "nope").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

/// A user with Thrall and Alt on a linked Battle.net, uploaded 8 hours ago (100 h + 10 h).
async fn two_chars(app: &axum::Router, pool: &PgPool, handle: &str) -> (String, i64) {
    let t = signup(app, &format!("{handle}@example.com"), handle).await;
    sqlx::query("INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified, scopes)
                 SELECT id, 'bnet', '42', 'Thrall#1234', true, 'openid wow.profile' FROM users WHERE handle = $1")
        .bind(handle).execute(pool).await.unwrap();
    for n in ["Thrall", "Alt"] {
        sqlx::query(
            "INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name)
                     SELECT id, 'wow', 'us', 'area-52', $2 FROM users WHERE handle = $1",
        )
        .bind(handle)
        .bind(n)
        .execute(pool)
        .await
        .unwrap();
    }
    let now = chrono::Utc::now().timestamp() - 60;
    let r = up(
        app,
        &t,
        &[
            entry("Thrall", 360_000, now - 8 * 3600, "Thrall#1234"),
            entry("Alt", 36_000, now - 8 * 3600, "Thrall#1234"),
        ],
    )
    .await;
    assert_eq!(r["total_min"], 6_600, "{r}");
    sqlx::query("UPDATE hours_entries SET captured_at = now() - interval '8 hours'")
        .execute(pool)
        .await
        .unwrap();
    (t, now)
}

async fn track(pool: &PgPool, handle: &str, from_h: f64, secs: i64) {
    sqlx::query("INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s, source)
                 SELECT gen_random_uuid(), id, 'wow', now() - make_interval(secs => $2),
                        now() - make_interval(secs => $2) + make_interval(secs => $3), $3::int, 'live'
                 FROM users WHERE handle = $1")
        .bind(handle).bind(from_h * 3600.0).bind(secs as f64).execute(pool).await.unwrap();
}

/// /played +5 h with 6 h tracked: the extra hour (menus, loading) is kept, so +6 h.
/// More uploads keep adding their extra; a recount starts again from /played.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn menu_time_is_carried_forward(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let h = "menutime";
    let (t, now) = two_chars(&app, &pool, h).await;
    track(&pool, h, 7.5, 6 * 3600).await;
    assert_eq!(shown(&pool, h).await, (6_960, 6_960));
    let r = up(
        &app,
        &t,
        &[entry("Thrall", 360_000 + 5 * 3600, now, "Thrall#1234")],
    )
    .await;
    assert_eq!(r["total_min"], 6_900, "{r}");
    assert_eq!(shown(&pool, h).await, (6_960, 6_960));

    // second upload: Alt +10 min with 50 min tracked: 40 more carried, 100 in all
    sqlx::query(
        "UPDATE hours_entries SET captured_at = now() - interval '1 hour'
                 WHERE created_at = (SELECT max(created_at) FROM hours_entries)",
    )
    .execute(&pool)
    .await
    .unwrap();
    track(&pool, h, 0.9, 3000).await;
    let r = up(&app, &t, &[entry("Alt", 36_000 + 600, now, "Thrall#1234")]).await;
    assert_eq!(r["total_min"], 6_910, "{r}");
    assert_eq!(shown(&pool, h).await, (7_010, 7_010));

    // a recount drops the carried extra
    let r = staff_recount(&app, &pool, "menutime", "wow").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(shown(&pool, h).await, (6_910, 6_910));
}

/// /played +5 h with only 3 h tracked (played with the app closed): +5 h, nothing carried.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn played_more_than_tracked_carries_nothing(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let h = "offlineplay";
    let (t, now) = two_chars(&app, &pool, h).await;
    track(&pool, h, 7.0, 3 * 3600).await;
    let r = up(
        &app,
        &t,
        &[entry("Thrall", 360_000 + 5 * 3600, now, "Thrall#1234")],
    )
    .await;
    assert_eq!(r["total_min"], 6_900, "{r}");
    assert_eq!(shown(&pool, h).await, (6_900, 6_900));
    let c: i32 =
        sqlx::query_scalar("SELECT carry_min FROM hours_entries ORDER BY created_at DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(c, 0);
}

/// WoW crashed: the addon's file kept the /played from before that session, so the upload
/// after it is stale. The crashed session is shown once from tracking, and once a later
/// snapshot's /played includes it, it isn't also kept as carried menu time.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_crashed_session_is_counted_once(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let h = "crashed";
    let (t, now) = two_chars(&app, &pool, h).await;
    // 7-6 h ago: 1 h, clean logout (snapshot 5 h 53 min ago)
    track(&pool, h, 7.0, 3600).await;
    // 5-3 h ago: 2 h, then WoW crashes (no new snapshot)
    track(&pool, h, 5.0, 2 * 3600).await;
    let r = up(
        &app,
        &t,
        &[entry(
            "Thrall",
            360_000 + 3600,
            now + 60 - 353 * 60,
            "Thrall#1234",
        )],
    )
    .await;
    assert_eq!(r["total_min"], 6_660, "{r}");
    assert_eq!(shown(&pool, h).await, (6_780, 6_780));

    // 2-1 h ago: 1 h, clean logout; /played now has all 4 h (the crashed 2 h included)
    track(&pool, h, 2.0, 3600).await;
    let r = up(
        &app,
        &t,
        &[entry(
            "Thrall",
            360_000 + 4 * 3600,
            now + 60 - 50 * 60,
            "Thrall#1234",
        )],
    )
    .await;
    assert_eq!(r["total_min"], 6_840, "{r}");
    assert_eq!(shown(&pool, h).await, (6_840, 6_840));
    let c: i32 =
        sqlx::query_scalar("SELECT carry_min FROM hours_entries ORDER BY created_at DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(c, 0);
}

async fn latest_import(pool: &PgPool, handle: &str) -> (i32, i32) {
    sqlx::query_as(
        "SELECT h.minutes, h.carry_min FROM hours_entries h
         JOIN users u ON u.id = h.user_id
         WHERE u.handle = $1 AND h.game_id = 'wow' AND h.tier = 'imported'
         ORDER BY h.captured_at DESC, h.created_at DESC LIMIT 1",
    )
    .bind(handle)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn link_chars(pool: &PgPool, handle: &str, tag: &str, names: &[&str]) {
    sqlx::query(
        "INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified, scopes)
         SELECT id, 'bnet', '42', $2, true, 'openid wow.profile' FROM users WHERE handle = $1",
    )
    .bind(handle)
    .bind(tag)
    .execute(pool)
    .await
    .unwrap();
    for n in names {
        sqlx::query(
            "INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name)
             SELECT id, 'wow', 'us', 'area-52', $2 FROM users WHERE handle = $1",
        )
        .bind(handle)
        .bind(*n)
        .execute(pool)
        .await
        .unwrap();
    }
}

/// After live tracking, one /played sync keeps the shown total and does not add the
/// tracked minutes a second time.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn single_account_sync_after_tracking_does_not_drop_or_double_count(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let h = "onesync";
    let (t, now) = two_chars(&app, &pool, h).await;
    track(&pool, h, 7.5, 6 * 3600).await;
    assert_eq!(shown(&pool, h).await, (6_960, 6_960));

    let r = up(
        &app,
        &t,
        &[entry("Thrall", 360_000 + 5 * 3600, now, "Thrall#1234")],
    )
    .await;
    assert_eq!(r["total_min"], 6_900, "{r}");
    assert_eq!(shown(&pool, h).await, (6_960, 6_960));
    let (minutes, carry) = latest_import(&pool, h).await;
    assert_eq!(minutes, 6_900);
    assert_eq!(carry, 60);
    assert_eq!(i64::from(minutes) + i64::from(carry), 6_960);
}

/// Two WoW accounts synced a minute apart with the same snapshot time: the second
/// account's minutes must shrink carry_min instead of stacking on the first carry.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn two_account_syncs_with_the_same_snapshot_do_not_double_count(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let h = "twoacct";
    let tag = "Jaina#1234";
    let t = signup(&app, "twoacct@example.com", h).await;
    link_chars(
        &pool,
        h,
        tag,
        &["Seed", "Altone", "Alttwo", "Mainone", "Maintwo"],
    )
    .await;
    let now = chrono::Utc::now().timestamp() - 60;

    let r = up(&app, &t, &[entry("Seed", 3_000 * 60, now - 8 * 3600, tag)]).await;
    assert_eq!(r["total_min"], 3_000, "{r}");
    sqlx::query("UPDATE hours_entries SET captured_at = now() - interval '8 hours'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE wow_characters SET played_at = now() - interval '8 hours'")
        .execute(&pool)
        .await
        .unwrap();

    track(&pool, h, 7.5, 250 * 60).await;
    assert_eq!(shown(&pool, h).await, (3_250, 3_250));

    // 2nd account first: 80 min across 2 chars. Floor is 3 250, so carry holds the total.
    let snap = now;
    let r = up(
        &app,
        &t,
        &[
            entry("Altone", 50 * 60, snap, tag),
            entry("Alttwo", 30 * 60, snap, tag),
        ],
    )
    .await;
    assert_eq!(r["total_min"], 3_080, "{r}");
    assert_eq!(shown(&pool, h).await, (3_250, 3_250));
    let (minutes, carry) = latest_import(&pool, h).await;
    assert_eq!((minutes, carry), (3_080, 170));

    sqlx::query(
        "UPDATE hours_entries SET captured_at = $1 WHERE created_at = (SELECT max(created_at) FROM hours_entries)",
    )
    .bind(chrono::DateTime::<chrono::Utc>::from_timestamp(snap, 0).unwrap())
    .execute(&pool)
    .await
    .unwrap();

    // Main account 1 minute later, same captured_at: +120 min. Carry must shrink.
    let r = up(
        &app,
        &t,
        &[
            entry("Mainone", 70 * 60, snap, tag),
            entry("Maintwo", 50 * 60, snap, tag),
        ],
    )
    .await;
    assert_eq!(r["total_min"], 3_200, "{r}");
    sqlx::query(
        "UPDATE hours_entries SET captured_at = $1 WHERE created_at = (SELECT max(created_at) FROM hours_entries)",
    )
    .bind(chrono::DateTime::<chrono::Utc>::from_timestamp(snap, 0).unwrap())
    .execute(&pool)
    .await
    .unwrap();

    let (minutes, carry) = latest_import(&pool, h).await;
    assert_eq!(minutes, 3_200, "main account minutes should be stored");
    assert_eq!(carry, 50, "carry_min must shrink when more characters sync");
    assert_eq!(i64::from(minutes) + i64::from(carry), 3_250);
    assert_eq!(shown(&pool, h).await, (3_250, 3_250));
}

/// After both accounts are in, a later snapshot with real new /played grows the
/// total by that play and does not revive a stale carry.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn later_sync_with_new_playtime_does_not_revive_stale_carry(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let h = "latersync";
    let tag = "Jaina#1234";
    let t = signup(&app, "latersync@example.com", h).await;
    link_chars(&pool, h, tag, &["Seed", "Altone", "Mainone"]).await;
    let now = chrono::Utc::now().timestamp() - 60;

    let r = up(&app, &t, &[entry("Seed", 3_000 * 60, now - 8 * 3600, tag)]).await;
    assert_eq!(r["total_min"], 3_000, "{r}");
    sqlx::query("UPDATE hours_entries SET captured_at = now() - interval '8 hours'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE wow_characters SET played_at = now() - interval '8 hours'")
        .execute(&pool)
        .await
        .unwrap();
    track(&pool, h, 7.5, 250 * 60).await;

    let snap = now - 120;
    up(&app, &t, &[entry("Altone", 80 * 60, snap, tag)]).await;
    up(&app, &t, &[entry("Mainone", 120 * 60, snap, tag)]).await;
    let (minutes, carry) = latest_import(&pool, h).await;
    assert_eq!((minutes, carry), (3_200, 50));
    assert_eq!(shown(&pool, h).await, (3_250, 3_250));

    sqlx::query("UPDATE hours_entries SET captured_at = now() - interval '2 hours'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE wow_characters SET played_at = now() - interval '2 hours'")
        .execute(&pool)
        .await
        .unwrap();
    track(&pool, h, 1.5, 40 * 60).await;
    assert_eq!(shown(&pool, h).await, (3_290, 3_290));

    let r = up(&app, &t, &[entry("Mainone", 160 * 60, now, tag)]).await;
    assert_eq!(r["total_min"], 3_240, "{r}");
    let (minutes, carry) = latest_import(&pool, h).await;
    assert_eq!(minutes, 3_240);
    assert_eq!(
        carry, 50,
        "menu-time gap stays; stale carry is not added again"
    );
    assert_eq!(shown(&pool, h).await, (3_290, 3_290));
}

#[sqlx::test]
async fn featured_characters_lead_the_profile(pool: PgPool) {
    fraglink_server::features::forget();
    let app = fraglink_server::router(state(pool.clone()));
    let (t, _) = two_chars(&app, &pool, "feat").await;
    sqlx::query("INSERT INTO site_settings(key, enabled) VALUES('wow_characters', true)")
        .execute(&pool)
        .await
        .unwrap();
    fraglink_server::features::forget();
    let names = || async {
        let response = api(&app, "GET", "/api/v1/users/feat/profile", Some(&t), None).await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text);
        let p = response.json();
        p["wow_characters"]
            .as_array()
            .unwrap_or_else(|| panic!("expected WoW character cards: {p}"))
            .iter()
            .filter(|c| c["hidden"] != true)
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let id_of = |n: &str| {
        let pool = pool.clone();
        let n = n.to_string();
        async move {
            sqlx::query_scalar::<_, uuid::Uuid>("SELECT id FROM wow_characters WHERE name = $1")
                .bind(n)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let (thrall, alt) = (id_of("Thrall").await, id_of("Alt").await);
    let feature = |ids: Vec<uuid::Uuid>, g: &str| {
        let body = json!({ "game_id": g, "ids": ids });
        let (app, t) = (app.clone(), t.clone());
        async move {
            api(
                &app,
                "POST",
                "/api/v1/me/wow/featured",
                Some(&t),
                Some(body),
            )
            .await
            .status
        }
    };

    // none picked: by hours
    assert_eq!(names().await, ["Thrall", "Alt"]);
    // picked: in the chosen order, ahead of hours
    assert_eq!(feature(vec![alt, thrall], "wow").await, 200);
    assert_eq!(names().await, ["Alt", "Thrall"]);
    let f: Value = serde_json::from_str(
        &api(&app, "GET", "/api/v1/me/wow/featured", Some(&t), None)
            .await
            .text,
    )
    .unwrap();
    assert_eq!(f["wow"][0]["name"], "Alt", "{f}");
    assert_eq!(f["wow_forever"], json!([]), "{f}");
    // bad picks are refused and change nothing
    assert_eq!(feature(vec![alt, alt], "wow").await, 400);
    assert_eq!(feature(vec![alt, thrall, alt, thrall], "wow").await, 400);
    assert_eq!(
        feature(vec![alt], "wow_forever").await,
        400,
        "other flavour"
    );
    assert_eq!(feature(vec![alt], "wow_classic").await, 400);
    assert_eq!(feature(vec![uuid::Uuid::new_v4()], "wow").await, 400);
    assert_eq!(names().await, ["Alt", "Thrall"]);
    // hiding a featured character drops its pick; hidden ones can't be featured
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/me/wow/{alt}"),
        Some(&t),
        Some(json!({ "hidden": true })),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(names().await, ["Thrall"]);
    assert_eq!(feature(vec![alt], "wow").await, 400);
    let left: Vec<Option<i16>> =
        sqlx::query_scalar("SELECT featured FROM wow_characters ORDER BY name")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(left, [None, Some(2)]);
    // clearing goes back to hours
    assert_eq!(feature(vec![], "wow").await, 200);
    let n: i64 =
        sqlx::query_scalar("SELECT count(*) FROM wow_characters WHERE featured IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(n, 0);
}

fn entry_on(realm: &str, name: &str, played: i64, at: i64, tag: &str) -> CharEntry {
    let mut e = entry(name, played, at, tag);
    e.realm = realm.into();
    e.sig = sign_with(SIG_KEYS[0].1, &e);
    e
}

/// Link Battle.net for `handle` under `tag` (no listing yet).
async fn link(app: &axum::Router, pool: &PgPool, handle: &str, uid: &str, tag: &str) -> String {
    let t = signup(app, &format!("{handle}@example.com"), handle).await;
    sqlx::query("INSERT INTO linked_accounts(user_id, provider, provider_uid, display, verified, scopes)
                 SELECT id, 'bnet', $2, $3, true, 'openid wow.profile' FROM users WHERE handle = $1")
        .bind(handle).bind(uid).bind(tag).execute(pool).await.unwrap();
    t
}

/// Replace `handle`'s Battle.net listing (as a sync does), `ago_h` hours old.
async fn listing(pool: &PgPool, handle: &str, chars: &[(&str, &str, i64)], ago_h: i32) {
    sqlx::query(
        "DELETE FROM bnet_characters WHERE user_id = (SELECT id FROM users WHERE handle = $1)",
    )
    .bind(handle)
    .execute(pool)
    .await
    .unwrap();
    for (slug, name, id) in chars {
        sqlx::query(
            "INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name, bnet_id, fetched_at)
             SELECT id, 'wow', 'us', $2, $3, $4, now() - make_interval(hours => $5) FROM users WHERE handle = $1",
        )
        .bind(handle)
        .bind(slug)
        .bind(name)
        .bind(id)
        .bind(ago_h)
        .execute(pool)
        .await
        .unwrap();
    }
}

async fn total_of(pool: &PgPool, handle: &str) -> i64 {
    shown(pool, handle).await.0
}

/// A rename and a realm transfer keep Battle.net's character id: still one character,
/// counted once, with the higher /played.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn renames_and_realm_transfers_are_one_character(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let h = "renamer";
    let t = link(&app, &pool, h, "50", "Ren#1").await;
    let now = chrono::Utc::now().timestamp() - 60;
    listing(&pool, h, &[("area-52", "Zqxoldname", 9001)], 0).await;
    let r = up(
        &app,
        &t,
        &[entry("Zqxoldname", 360_000, now - 7200, "Ren#1")],
    )
    .await;
    assert_eq!(r["total_min"], 6_000, "{r}");

    // renamed: Battle.net lists the same id under the new name
    listing(&pool, h, &[("area-52", "Zqxnewname", 9001)], 0).await;
    let r = up(
        &app,
        &t,
        &[entry("Zqxnewname", 361_800, now - 3600, "Ren#1")],
    )
    .await;
    assert_eq!(r["total_min"], 6_030, "{r}");
    assert_eq!(total_of(&pool, h).await, 6_030);

    // moved to another realm: same id again
    listing(&pool, h, &[("moon-guard", "Zqxnewname", 9001)], 0).await;
    let r = up(
        &app,
        &t,
        &[entry_on("Moon Guard", "Zqxnewname", 363_600, now, "Ren#1")],
    )
    .await;
    assert_eq!(r["total_min"], 6_060, "{r}");
    assert_eq!(total_of(&pool, h).await, 6_060);
    // one Blizzard id is one row: the earlier names are history, and every snapshot is kept
    let row: (String, String, i64, i64) = sqlx::query_as(
        "SELECT name, realm, played_s,
                (SELECT count(*) FROM wow_played_snaps s WHERE s.char_id = c.id)
         FROM wow_characters c WHERE bnet_id = 9001",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.0, "Zqxnewname");
    assert_eq!(row.1, "Moon Guard");
    assert_eq!(row.2, 363_600);
    assert_eq!(row.3, 3);
}

/// Sold (or moved to another Battle.net): the user Battle.net lists it under now gets the
/// hours, and it leaves the old owner's total, with no menu-time extra from the gap.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_sold_character_moves_to_its_new_owner(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let now = chrono::Utc::now().timestamp() - 60;
    let ts = link(&app, &pool, "seller", "60", "Sel#1").await;
    listing(
        &pool,
        "seller",
        &[("area-52", "Zqxsold", 9002), ("area-52", "Zqxkept", 9003)],
        24,
    )
    .await;
    let r = up(
        &app,
        &ts,
        &[
            entry("Zqxsold", 360_000, now - 7200, "Sel#1"),
            entry("Zqxkept", 36_000, now - 7200, "Sel#1"),
        ],
    )
    .await;
    assert_eq!(r["total_min"], 6_600, "{r}");
    // an hour on the sold character before its snapshot (its /played has it)
    track(&pool, "seller", 3.1, 3600).await;

    let tb = link(&app, &pool, "buyer", "61", "Buy#1").await;
    listing(&pool, "buyer", &[("area-52", "Zqxsold", 9002)], 0).await;
    let r = up(&app, &tb, &[entry("Zqxsold", 363_600, now, "Buy#1")]).await;
    assert_eq!(r["total_min"], 6_060, "{r}");
    assert_eq!(total_of(&pool, "buyer").await, 6_060);
    // the seller keeps only the character they still have; the tracked hour adds nothing
    assert_eq!(total_of(&pool, "seller").await, 600);
    // and their next upload doesn't bring it back
    let r = up(&app, &ts, &[entry("Zqxkept", 36_600, now, "Sel#1")]).await;
    assert_eq!(r["total_min"], 610, "{r}");
}

/// A Retail-shaped file sent as Forever is quarantined. It does not open a character.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn retail_shaped_forever_upload_is_quarantined(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let t = link(&app, &pool, "forever", "70", "For#1").await;
    let now = chrono::Utc::now().timestamp() - 60;
    let r = api(
        &app,
        "POST",
        "/api/v1/hours/wow_played",
        Some(&t),
        Some(json!({ "game_id": "wow_forever", "characters": [entry("Zqx", 3600, now, "For#1")] })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let v = r.json();
    assert_eq!(v["accepted"], 0, "{v}");
    assert_eq!(v["rejected"][0]["reason"], "flavour_mismatch", "{v}");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM wow_characters")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let q: i64 = sqlx::query_scalar("SELECT count(*) FROM wow_played_quarantine")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(q, 1);
}

/// Recount is staff-only (audit-logged); the old user endpoint is gone.
async fn staff_recount(
    app: &axum::Router,
    pool: &PgPool,
    handle: &str,
    game: &str,
) -> common::Resp {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let sh = format!("staff{handle}{n}");
    let st = signup(app, &format!("{sh}@example.com"), &sh).await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = $1")
        .bind(&sh)
        .execute(pool)
        .await
        .unwrap();
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(pool)
        .await
        .unwrap();
    let mine = api(
        app,
        "POST",
        "/api/v1/hours/wow_played/recount",
        Some(&st),
        Some(json!({ "game_id": game })),
    )
    .await;
    assert!(mine.status.is_client_error(), "{}", mine.text);
    let r = api(
        app,
        "POST",
        &format!("/api/v1/admin/users/{id}/wow_recount"),
        Some(&st),
        Some(json!({ "game_id": game })),
    )
    .await;
    if r.status == StatusCode::OK {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM admin_audit WHERE action = 'user.wow_recount' AND target = $1",
        )
        .bind(format!("user:{handle}"))
        .fetch_one(pool)
        .await
        .unwrap();
        assert!(n >= 1);
    }
    r
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn cards_show_the_newer_of_armory_and_played_level(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let (t, _) = two_chars(&app, &pool, "lvl").await;
    sqlx::query("INSERT INTO site_settings(key, enabled) VALUES('wow_characters', true)")
        .execute(&pool)
        .await
        .unwrap();
    fraglink_server::features::forget(); // SQL fixture changed this app's settings.
    let get = |path: &'static str| {
        let (app, t) = (app.clone(), t.clone());
        async move {
            let r = api(&app, "GET", path, Some(&t), None).await;
            assert_eq!(r.status, 200, "{}", r.text);
            serde_json::from_str::<Value>(&r.text).unwrap()
        }
    };
    let levels = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["name"].as_str().unwrap().to_string(),
                    c["level"].as_i64().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let profile = || async {
        let mut l = levels(&get("/api/v1/users/lvl/profile").await["wow_characters"]);
        l.sort();
        l
    };
    let by_level = || async { levels(&get("/api/v1/me/wow/list?sort=level").await["items"]) };
    // `login_h`: Blizzard's last login, in hours after the /played upload (None: unknown)
    let set = |name: &'static str, lvl: i32, login_h: Option<i32>| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "UPDATE wow_characters SET bnet_level = $2,
                        bnet_last_login = played_at + make_interval(hours => $3) WHERE name = $1",
            )
            .bind(name)
            .bind(lvl)
            .bind(login_h)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    let pair = |a: &str, x: i64, b: &str, y: i64| vec![(a.to_string(), x), (b.to_string(), y)];

    // nothing from Blizzard yet: the /played level
    assert_eq!(profile().await, pair("Alt", 80, "Thrall", 80));
    // armory higher (no login time, as from the account listing): it wins
    set("Thrall", 81, None).await;
    // armory lower from a login before the upload (lagging): /played stays
    set("Alt", 79, Some(-1)).await;
    assert_eq!(profile().await, pair("Alt", 80, "Thrall", 81));
    assert_eq!(by_level().await, pair("Thrall", 81, "Alt", 80));
    // armory lower after a later login (a level squish): it wins
    set("Thrall", 70, Some(2)).await;
    assert_eq!(profile().await, pair("Alt", 80, "Thrall", 70));
    assert_eq!(by_level().await, pair("Alt", 80, "Thrall", 70));
    let thrall: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM wow_characters WHERE name = 'Thrall'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let r = api(
        &app,
        "POST",
        "/api/v1/me/wow/featured",
        Some(&t),
        Some(json!({ "game_id": "wow", "ids": [thrall] })),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(get("/api/v1/me/wow/featured").await["wow"][0]["level"], 70);

    // the account listing's level is copied onto the uploaded character
    sqlx::query("UPDATE bnet_characters SET level = 85 WHERE name = 'Alt'")
        .execute(&pool)
        .await
        .unwrap();
    let uid: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'lvl'")
        .fetch_one(&pool)
        .await
        .unwrap();
    fraglink_server::wow::copy_bnet_levels(&pool, uid).await;
    assert_eq!(profile().await, pair("Alt", 85, "Thrall", 70));

    // the addon's own claim is untouched (the cheat check compares it)
    let raw: Vec<i32> = sqlx::query_scalar("SELECT level FROM wow_characters ORDER BY name")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(raw, [80, 80]);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn stale_blizzard_levels_update_cards_not_played(pool: PgPool) {
    use std::collections::BTreeMap;
    let app = fraglink_server::router(state(pool.clone()));
    let t = signup(&app, "stalelevel@example.com", "stalelevel").await;
    sqlx::query("INSERT INTO site_settings(key, enabled) VALUES('wow_characters', true)")
        .execute(&pool)
        .await
        .unwrap();
    fraglink_server::features::forget();
    let uid: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'stalelevel'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO games(id, name) VALUES ('wow', 'World of Warcraft'),
            ('wow_forever', 'World of Warcraft: Forever') ON CONFLICT DO NOTHING",
    )
    .execute(&pool)
    .await
    .unwrap();

    let retail: uuid::Uuid = uuid::Uuid::new_v4();
    let forever: uuid::Uuid = uuid::Uuid::new_v4();
    sqlx::query(
        "INSERT INTO wow_characters(id, user_id, game_id, region, realm, realm_slug, name, class, level, played_s, played_at, verified)
         VALUES ($1, $2, 'wow', 'us', 'Frostmourne', 'frostmourne', 'Lucroner', 'PALADIN', 80, 72000, now() - interval '2 days', true)",
    )
    .bind(retail)
    .bind(uid)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO wow_characters(id, user_id, game_id, region, realm, realm_slug, name, class, level, played_s, played_at, verified)
         VALUES ($1, $2, 'wow_forever', 'us', '', '', 'Vale Ashborne', 'PALADIN', 22, 9876, now() - interval '1 day', true)",
    )
    .bind(forever)
    .bind(uid)
    .execute(&pool)
    .await
    .unwrap();

    let levels = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["name"].as_str().unwrap().to_string(),
                    c["level"].as_i64().unwrap(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let profile = |app: axum::Router, t: String| async move {
        let r = api(
            &app,
            "GET",
            "/api/v1/users/stalelevel/profile",
            Some(&t),
            None,
        )
        .await;
        assert_eq!(r.status, 200, "{}", r.text);
        levels(&serde_json::from_str::<Value>(&r.text).unwrap()["wow_characters"])
    };

    assert_eq!(
        profile(app.clone(), t.clone()).await,
        BTreeMap::from([("Lucroner".into(), 80), ("Vale Ashborne".into(), 22)])
    );

    // The popup / profile fetch writes Blizzard's current level onto the card,
    // without touching the addon's claim or /played seconds.
    let later = chrono::Utc::now().timestamp_millis();
    fraglink_server::wow::apply_blizzard_profile(
        &pool,
        retail,
        &json!({
            "id": 176815246i64,
            "level": 81,
            "character_class": {"name": "Paladin"},
            "race": {"name": "Human"},
            "gender": {"type": "MALE"},
            "faction": {"type": "ALLIANCE"},
            "active_spec": {"name": "Protection"},
            "last_login_timestamp": later
        }),
    )
    .await
    .unwrap();
    fraglink_server::wow::apply_blizzard_profile(
        &pool,
        forever,
        &json!({
            "id": 1395710,
            "level": 27,
            "character_class": {"name": "Paladin"},
            "race": {"name": "Undead"},
            "gender": {"type": "FEMALE"},
            "faction": {"type": "HORDE"},
            "last_login_timestamp": later
        }),
    )
    .await
    .unwrap();

    let shown = profile(app.clone(), t.clone()).await;
    assert_eq!(shown[&"Lucroner".to_string()], 81, "{shown:?}");
    assert_eq!(shown[&"Vale Ashborne".to_string()], 27, "{shown:?}");

    let raw: Vec<(String, i32, i64, Option<i32>, String)> = sqlx::query_as(
        "SELECT name, level, played_s, bnet_level, class FROM wow_characters ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        raw,
        vec![
            ("Lucroner".into(), 80, 72000, Some(81), "PALADIN".into()),
            ("Vale Ashborne".into(), 22, 9876, Some(27), "PALADIN".into()),
        ]
    );

    // Account listing copy also covers Forever, still without rewriting played_s.
    sqlx::query(
        "INSERT INTO bnet_characters(user_id, game_id, region, realm_slug, name, bnet_id, level, class_name)
         VALUES ($1, 'wow_forever', 'us', '', 'Vale Ashborne', 1395710, 28, 'PALADIN')",
    )
    .bind(uid)
    .execute(&pool)
    .await
    .unwrap();
    fraglink_server::wow::copy_bnet_levels(&pool, uid).await;
    assert_eq!(profile(app, t).await[&"Vale Ashborne".to_string()], 28);
    let played: i64 = sqlx::query_scalar("SELECT played_s FROM wow_characters WHERE id = $1")
        .bind(forever)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(played, 9876);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn retail_profile_preserves_missing_and_blank_metadata(pool: PgPool) {
    profile_preserves_missing_and_blank_metadata(pool, "wow").await;
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn forever_profile_preserves_missing_and_blank_metadata(pool: PgPool) {
    profile_preserves_missing_and_blank_metadata(pool, "wow_forever").await;
}

async fn profile_preserves_missing_and_blank_metadata(pool: PgPool, game: &str) {
    let uid = uuid::Uuid::new_v4();
    let id = uuid::Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users(id, email, handle, display_name, password_hash)
         VALUES ($1, 'profile-guard@example.invalid', 'profileguard', 'Profile guard', 'unused')",
    )
    .bind(uid)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO games(id, name) VALUES ($1, 'Profile guard test') ON CONFLICT DO NOTHING",
    )
    .bind(game)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO wow_characters(id, user_id, game_id, region, realm, realm_slug, name,
            class, race, gender, bnet_spec, faction, level, bnet_level, bnet_last_login,
            played_s, played_at, verified, ever_verified, hidden, featured, show_guild, bnet_id)
         VALUES ($1, $2, $3, 'us', 'Test', 'test', 'Guard Example',
            'PALADIN', 'Human', 'male', 'Protection', 'ALLIANCE', 22, 27,
            '2026-01-02T00:00:00Z', 9876, '2026-01-01T00:00:00Z', $4, true, true, 1, true, 123)",
    )
    .bind(id)
    .bind(uid)
    .bind(game)
    .bind(game == "wow") // Both verified and unverified ownership must stay unchanged.
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO wow_played_snaps(char_id, played_s, at) VALUES ($1, 9876, now())")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO hours_entries(id, user_id, game_id, tier, source, minutes)
         VALUES ($1, $2, $3, 'imported', 'wow_addon', 164)",
    )
    .bind(uuid::Uuid::new_v4())
    .bind(uid)
    .bind(game)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s)
         VALUES ($1, $2, $3, now() - interval '1 hour', now(), 3600)",
    )
    .bind(uuid::Uuid::new_v4())
    .bind(uid)
    .bind(game)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO wow_char_details(char_id, status, data)
         VALUES ($1, 'ok', '{\"guild\":\"Saved guild\",\"avatar\":\"saved-avatar\",\"media\":\"saved-media\"}')",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();

    // Compare complete rows, including upload timestamps and every ownership /
    // visibility field; only the refresh-at timestamp may change for blank data.
    let character = || async {
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(c) - 'bnet_checked_at' FROM wow_characters c WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let related = || async {
        sqlx::query_scalar::<_, Value>(
            "SELECT jsonb_build_object(
                'snaps', (SELECT jsonb_agg(to_jsonb(s)) FROM wow_played_snaps s),
                'hours', (SELECT jsonb_agg(to_jsonb(h)) FROM hours_entries h),
                'sessions', (SELECT jsonb_agg(to_jsonb(s)) FROM sessions s),
                'details', (SELECT jsonb_agg(to_jsonb(d)) FROM wow_char_details d))",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let before = character().await;
    let related_before = related().await;
    let mut blanks = vec![json!({}), json!({"level": null, "id": null})];
    for blank in ["", " \t\n\r ", "\u{2003}\u{a0}"] {
        for name in [json!(blank), json!({"en_US": blank})] {
            blanks.push(json!({
                "level": 0, "id": 999,
                "playable_class": {"name": name}, "character_class": {"name": name},
                "race": {"name": name}, "active_spec": {"name": name},
                "gender": {"type": blank}, "faction": {"type": blank},
                "guild": {"name": blank}, "avatar": blank, "media": blank,
                "last_login_timestamp": null
            }));
        }
    }
    blanks.extend([
        json!({"level": -1, "id": 0}),
        json!({"level": 4_294_967_297i64, "id": -1}), // Must not wrap to level 1.
        json!({"race": null, "gender": null, "active_spec": null, "faction": null}),
        json!({"last_login_timestamp": 1_735_689_600_000i64}), // Older login.
    ]);
    for profile in blanks {
        fraglink_server::wow::apply_blizzard_profile(&pool, id, &profile)
            .await
            .unwrap();
        assert_eq!(character().await, before, "{game}: {profile}");
        assert_eq!(related().await, related_before);
    }

    // Valid data still updates the intended card metadata, with trimmed names.
    fraglink_server::wow::apply_blizzard_profile(
        &pool,
        id,
        &json!({"level": 28, "id": 999, "playable_class": {"name": " \t "},
            "character_class": {"name": " Mage "}, "race": {"name": {"en_US": " Elf "}},
            "gender": {"type": " FEMALE "}, "active_spec": {"name": " Frost "},
            "faction": {"type": "HORDE"}, "last_login_timestamp": 1_767_398_400_000i64}),
    )
    .await
    .unwrap();
    let mut expected = before;
    expected["bnet_level"] = json!(28);
    expected["class"] = json!("MAGE");
    expected["race"] = json!("Elf");
    expected["gender"] = json!("female");
    expected["bnet_spec"] = json!("Frost");
    expected["faction"] = json!("HORDE");
    expected["bnet_last_login"] =
        sqlx::query_scalar::<_, Value>("SELECT to_jsonb('2026-01-03T00:00:00Z'::timestamptz)")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(character().await, expected); // Existing bnet_id remains 123, not 999.
    assert_eq!(related().await, related_before);

    // An absent stable ID can be filled, but never with an invalid ID.
    sqlx::query("UPDATE wow_characters SET bnet_id = NULL WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    for profile in [
        json!({}),
        json!({"id": 0}),
        json!({"id": -1}),
        json!({"id": 456}),
    ] {
        fraglink_server::wow::apply_blizzard_profile(&pool, id, &profile)
            .await
            .unwrap();
        expected["bnet_id"] = if profile["id"] == 456 {
            json!(456)
        } else {
            Value::Null
        };
        assert_eq!(character().await, expected);
        assert_eq!(related().await, related_before);
    }
}

/// Regression (15 Nov 2026): Forever cards kept an old level until the popup was
/// opened. The background refresh queued every Retail character (more hours)
/// ahead of Forever ones, one at a time, so the profile's refetch ran long before
/// any Forever card was looked up.
#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn stale_refresh_puts_forever_cards_in_the_first_batch(pool: PgPool) {
    let _app = fraglink_server::router(state(pool.clone()));
    sqlx::query(
        "INSERT INTO games(id, name) VALUES ('wow', 'World of Warcraft'),
            ('wow_forever', 'World of Warcraft: Forever') ON CONFLICT DO NOTHING",
    )
    .execute(&pool)
    .await
    .unwrap();
    let uid: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO users(id, email, handle, display_name, password_hash)
         VALUES ($1, 'queue@example.com', 'queue', 'queue', 'x') RETURNING id",
    )
    .bind(uuid::Uuid::new_v4())
    .fetch_one(&pool)
    .await
    .unwrap();
    // 25 Retail characters, all with more hours than any Forever one, all stale.
    for i in 0..25i64 {
        sqlx::query(
            "INSERT INTO wow_characters(id, user_id, game_id, region, realm, realm_slug, name, class, level,
                 played_s, played_at, verified, race, bnet_spec, bnet_checked_at)
             VALUES (gen_random_uuid(), $1, 'wow', 'us', 'Frostmourne', 'frostmourne', $2, 'MAGE', 80, $3,
                 now() - interval '2 days', true, 'Human', 'Frost', now() - interval '2 hours')",
        )
        .bind(uid)
        .bind(format!("Retail{i}"))
        .bind(1_000_000 - i * 1000)
        .execute(&pool)
        .await
        .unwrap();
    }
    for (name, played) in [
        ("Lucroner Ashborne", 93_600i64),
        ("Lucrona Ashborne", 79_200),
    ] {
        sqlx::query(
            "INSERT INTO wow_characters(id, user_id, game_id, region, realm, realm_slug, name, class, level,
                 played_s, played_at, verified, race, bnet_checked_at)
             VALUES (gen_random_uuid(), $1, 'wow_forever', 'us', '', '', $2, 'PALADIN', 22, $3,
                 now() - interval '5 days', true, 'Undead', now() - interval '2 hours')",
        )
        .bind(uid)
        .bind(name)
        .bind(played)
        .execute(&pool)
        .await
        .unwrap();
    }
    // Checked 5 minutes ago: not due, even if Retail still has no spec or a
    // Forever row has no race. A 404 or a just-finished check must not be
    // retried on every page view; fill_specs still backfills Retail separately.
    sqlx::query(
        "INSERT INTO wow_characters(id, user_id, game_id, region, realm, realm_slug, name, class, level,
             played_s, played_at, verified, race, bnet_checked_at)
         VALUES (gen_random_uuid(), $1, 'wow_forever', 'us', '', '', 'Fresh Ashborne', 'MAGE', 30, 10,
             now(), true, 'Human', now() - interval '5 minutes'),
                (gen_random_uuid(), $1, 'wow', 'us', 'Frostmourne', 'frostmourne', 'Nospec', 'MAGE', 10, 10,
             now(), true, 'Human', now() - interval '5 minutes')",
    )
    .bind(uid)
    .execute(&pool)
    .await
    .unwrap();

    let q = fraglink_server::wow::stale_refresh_queue(&pool, uid)
        .await
        .unwrap();
    let names: Vec<&str> = q.iter().map(|r| r.4.as_str()).collect();
    assert_eq!(
        &names[..4],
        [
            "Lucroner Ashborne",
            "Retail0",
            "Lucrona Ashborne",
            "Retail1"
        ],
        "{names:?}"
    );
    assert!(!names.contains(&"Fresh Ashborne"), "{names:?}");
    assert!(!names.contains(&"Nospec"), "{names:?}");
    assert_eq!(names.len(), 27);

    // Read-only: building the queue never touches hours or levels.
    let hours: i64 =
        sqlx::query_scalar("SELECT sum(played_s)::bigint FROM wow_characters WHERE user_id = $1")
            .bind(uid)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        hours,
        (0..25i64).map(|i| 1_000_000 - i * 1000).sum::<i64>() + 93_600 + 79_200 + 20
    );
}
