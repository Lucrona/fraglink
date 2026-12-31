//! Lookalike and hidden-character nicknames.
mod common;
use axum::http::StatusCode;
use common::*;
use fraglink_server::name_safety;
use serde_json::json;
use sqlx::PgPool;

async fn nick(app: &axum::Router, t: &str, n: &str) -> common::Resp {
    api(
        app,
        "POST",
        "/api/v1/me/display_name",
        Some(t),
        Some(json!({ "display_name": n })),
    )
    .await
}

async fn stale(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM users
                 WHERE name_skeletons_src IS DISTINCT FROM '3' || chr(10) || handle || chr(10) || display_name)
              + (SELECT count(*) FROM handle_redirects
                 WHERE name_skeletons_src IS DISTINCT FROM '3' || chr(10) || old_handle)",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn keys(pool: &PgPool, handle: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT name_skeletons FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hidden_characters_and_lookalikes_are_refused(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "a@example.com", "carol").await;
    let b = signup(&app, "b@example.com", "bobby").await;
    for bad in [
        "Dee\u{200B}Dee",
        "Dee\u{202E}eeD",
        "Dee\u{FE0F}",
        "\u{3164}",
        "De\u{2800}e",
    ] {
        let r = nick(&app, &a, bad).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad:?}: {}", r.text);
        assert_eq!(r.json()["error"], "invalid_display_name");
    }
    assert_eq!(
        nick(&app, &a, "Bob the Builder").await.status,
        StatusCode::OK
    );
    for copy in [
        // of carol's username
        "\u{0441}\u{0430}r\u{043E}l",
        "c\u{03B1}r\u{03BF}l",
        "c.a.r.o.l",
        // of carol's nickname
        "B0b the Bui1der",
        "bob_the_builder",
    ] {
        let r = nick(&app, &b, copy).await;
        assert_eq!(r.status, StatusCode::CONFLICT, "{copy}: {}", r.text);
        assert_eq!(r.json()["error"], "name_taken");
    }
    // staff titles spelt with lookalikes
    let r = nick(&app, &b, "\u{0410}dmin").await;
    assert_eq!(r.json()["error"], "reserved_name", "{}", r.text);
    // your own username, however you write it, and lookalikes of your own names
    assert_eq!(nick(&app, &a, "C4rol").await.status, StatusCode::OK);
    assert_eq!(nick(&app, &a, "CAROL").await.status, StatusCode::OK);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_capital_in_your_own_name_cannot_copy_someone(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "a@example.com", "paui").await;
    signup(&app, "b@example.com", "paul").await;
    assert_eq!(nick(&app, &a, "pauI").await.status, StatusCode::CONFLICT);
    assert_eq!(nick(&app, &a, "Paui").await.status, StatusCode::OK);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn existing_lookalikes_keep_working(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bobby").await;
    // saved before the rule, without skeletons
    let old = "\u{0430}lice\u{200B}";
    sqlx::query("UPDATE users SET display_name = $1 WHERE handle = 'bobby'")
        .bind(old)
        .execute(&pool)
        .await
        .unwrap();
    let p = api(&app, "GET", "/api/v1/users/bobby/profile", Some(&a), None).await;
    assert_eq!(p.status, StatusCode::OK, "{}", p.text);
    assert_eq!(p.json()["display_name"], old);
    assert_eq!(nick(&app, &b, old).await.status, StatusCode::OK);
    assert_eq!(name_safety::backfill(&pool).await.unwrap(), 1);
    let kept: String = sqlx::query_scalar("SELECT display_name FROM users WHERE handle = 'bobby'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kept, old, "the backfill renames nobody");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn skeletons_are_stored_and_stale_rows_still_checked(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "o@example.com", "olive").await;
    signup(&app, "a@example.com", "oldname").await;
    let b = signup(&app, "b@example.com", "bobby").await;
    assert_eq!(stale(&pool).await, 0, "sign-up stores them");
    assert_eq!(nick(&app, &b, "Zed Quartz").await.status, StatusCode::OK);
    assert_eq!(stale(&pool).await, 0, "a nickname change stores them");
    assert!(keys(&pool, "bobby")
        .await
        .contains(&"zedquartz".to_string()));

    sqlx::query("UPDATE users SET role = 'owner' WHERE handle = 'olive'")
        .execute(&pool)
        .await
        .unwrap();
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'oldname'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{id}/handle"),
        Some(&boss),
        Some(json!({ "handle": "newname" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(stale(&pool).await, 0, "a username change stores them");
    // UTS #39 writes "m" as "rn"
    assert!(keys(&pool, "newname")
        .await
        .contains(&"newnarne".to_string()));
    assert_eq!(
        nick(&app, &b, "0ld-name").await.status,
        StatusCode::CONFLICT
    );

    // rows written without skeletons (an older server, manual SQL) are still compared
    for sql in [
        "UPDATE users SET display_name = 'Night Owl' WHERE handle = 'olive'",
        "UPDATE handle_redirects SET name_skeletons = NULL, name_skeletons_src = NULL",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    assert_eq!(stale(&pool).await, 2);
    for copy in ["night_0wl", "o1dname"] {
        assert_eq!(
            nick(&app, &b, copy).await.status,
            StatusCode::CONFLICT,
            "{copy}"
        );
    }
    assert_eq!(name_safety::backfill(&pool).await.unwrap(), 2);
    assert_eq!(name_safety::backfill(&pool).await.unwrap(), 0);
    assert_eq!(stale(&pool).await, 0);
    for copy in ["night_0wl", "o1dname"] {
        assert_eq!(
            nick(&app, &b, copy).await.status,
            StatusCode::CONFLICT,
            "{copy}"
        );
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_waiting_change_sees_the_name_taken_meanwhile(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "a@example.com", "alice").await;
    signup(&app, "b@example.com", "bobby").await;
    let mut tx = pool.begin().await.unwrap();
    name_safety::lock(&mut tx, &["paypal".to_string()])
        .await
        .unwrap();
    sqlx::query("UPDATE users SET display_name = 'PayPal' WHERE handle = 'bobby'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let app2 = app.clone();
    let waiting = tokio::spawn(async move { nick(&app2, &a, "P\u{0430}ypal").await });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!waiting.is_finished(), "waits for the lock");
    tx.commit().await.unwrap();
    assert_eq!(waiting.await.unwrap().status, StatusCode::CONFLICT);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn only_one_of_two_lookalikes_at_once(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bobby").await;
    // three rounds: each account may only change three times a day
    for i in 2..5 {
        let (x, y) = (format!("Zed Quartz{i}"), format!("Zed_Quartz{i}"));
        let (r, s) = tokio::join!(nick(&app, &a, &x), nick(&app, &b, &y));
        let mut got = [r.status, s.status];
        got.sort();
        assert_eq!(got, [StatusCode::OK, StatusCode::CONFLICT], "round {i}");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn lookalike_search_can_use_its_index(pool: PgPool) {
    let mut c = pool.acquire().await.unwrap();
    sqlx::query("SET enable_seqscan = off")
        .execute(&mut *c)
        .await
        .unwrap();
    let plan: Vec<String> =
        sqlx::query_scalar("EXPLAIN SELECT 1 FROM users WHERE name_skeletons && ARRAY['alice']")
            .fetch_all(&mut *c)
            .await
            .unwrap();
    assert!(plan.join("\n").contains("users_name_skeletons"), "{plan:?}");
}

const SIMILAR: &str = "That username is too similar to one that's already taken. Try another.";

async fn try_signup(app: &axum::Router, path: &str, handle: &str) -> common::Resp {
    api(
        app,
        "POST",
        path,
        None,
        Some(json!({
            "email": "", "password": "correct horse battery",
            "handle": handle, "birth_date": "1990-01-15",
        })),
    )
    .await
}

async fn count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn user_id(pool: &PgPool, handle: &str) -> uuid::Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn rename(app: &axum::Router, t: &str, id: uuid::Uuid, to: &str) -> common::Resp {
    api(
        app,
        "POST",
        &format!("/api/v1/admin/users/{id}/handle"),
        Some(t),
        Some(json!({ "handle": to })),
    )
    .await
}

async fn owner(app: &axum::Router, pool: &PgPool) -> String {
    let t = signup(app, "o@example.com", "olive").await;
    sqlx::query("UPDATE users SET role = 'owner' WHERE handle = 'olive'")
        .execute(pool)
        .await
        .unwrap();
    t
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn sign_up_cannot_copy_a_name(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = owner(&app, &pool).await;
    signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bobby").await;
    // a nickname written with a Cyrillic capital А
    let r = nick(&app, &b, "\u{0410}ce Pilot").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    signup(&app, "c@example.com", "oldname").await;
    let id = user_id(&pool, "oldname").await;
    let r = rename(&app, &boss, id, "newname").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let before = count(&pool).await;
    for path in ["/api/v1/auth/signup", "/api/v1/device/signup"] {
        // a username, a nickname, and an old username
        for copy in ["a1ice", "aIice", "Al_ice", "b0bby", "ace_pilot", "0ldname"] {
            let r = try_signup(&app, path, copy).await;
            assert_eq!(r.status, StatusCode::CONFLICT, "{copy}: {}", r.text);
            assert_eq!(r.json()["message"], SIMILAR, "{copy}");
        }
        // exact duplicates say what they always said
        for same in ["alice", "ALICE", "oldname"] {
            let r = try_signup(&app, path, same).await;
            assert_eq!(r.status, StatusCode::CONFLICT, "{same}: {}", r.text);
            assert_eq!(
                r.json()["message"],
                "That email or handle is already registered.",
                "{same}"
            );
        }
        // usernames are ASCII only, so other alphabets never get this far
        let r = try_signup(&app, path, "\u{0430}lice").await;
        assert_eq!(r.json()["error"], "invalid_handle", "{}", r.text);
    }
    assert_eq!(count(&pool).await, before, "refusals create nothing");
    let r = try_signup(&app, "/api/v1/auth/signup", "alicia").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn staff_cannot_rename_to_a_lookalike(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = owner(&app, &pool).await;
    signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bobby").await;
    assert_eq!(nick(&app, &b, "Night Owl").await.status, StatusCode::OK);
    signup(&app, "c@example.com", "carol").await;
    let id = user_id(&pool, "carol").await;
    for copy in ["a1ice", "night_0wl", "0live"] {
        let r = rename(&app, &boss, id, copy).await;
        assert_eq!(r.status, StatusCode::CONFLICT, "{copy}: {}", r.text);
    }
    assert_eq!(user_id(&pool, "carol").await, id);
    // the account's own names, current and old, are no obstacle
    for own in ["Carol", "car0l", "dave", "carol"] {
        let r = rename(&app, &boss, id, own).await;
        assert_eq!(r.status, StatusCode::OK, "{own}: {}", r.text);
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_waiting_sign_up_sees_the_name_taken_meanwhile(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "b@example.com", "bobby").await;
    let mut tx = pool.begin().await.unwrap();
    name_safety::lock(&mut tx, &name_safety::skeletons("paypal"))
        .await
        .unwrap();
    sqlx::query("UPDATE users SET display_name = 'PayPal' WHERE handle = 'bobby'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let app2 = app.clone();
    let waiting =
        tokio::spawn(async move { try_signup(&app2, "/api/v1/auth/signup", "paypa1").await });
    // long enough for the password hash, so it really is at the lock
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert!(!waiting.is_finished(), "waits for the lock");
    tx.commit().await.unwrap();
    assert_eq!(waiting.await.unwrap().status, StatusCode::CONFLICT);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn sign_up_and_staff_renames_race_nickname_changes(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = owner(&app, &pool).await;
    let a = signup(&app, "a@example.com", "alice").await;
    let b = signup(&app, "b@example.com", "bobby").await;
    let bid = user_id(&pool, "bobby").await;
    for i in 2..5 {
        let (x, y) = (format!("Zed Quartz{i}"), format!("zed_quartz{i}"));
        let (r, s) = tokio::join!(
            nick(&app, &a, &x),
            try_signup(&app, "/api/v1/auth/signup", &y)
        );
        let ok = [r.status, s.status]
            .iter()
            .filter(|s| s.is_success())
            .count();
        assert_eq!(ok, 1, "round {i}: {} / {}", r.text, s.text);
    }
    // a staff rename of the very account that is changing its nickname: no deadlock
    for i in 2..5 {
        let (x, y) = (format!("Vex Moth{i}"), format!("vex_moth{i}"));
        let (r, s) = tokio::join!(nick(&app, &b, &x), rename(&app, &boss, bid, &y));
        assert_eq!(r.status, StatusCode::OK, "round {i}: {}", r.text);
        assert_eq!(s.status, StatusCode::OK, "round {i}: {}", s.text);
    }
    // and of another account: only one of the two gets the name
    signup(&app, "c@example.com", "carol").await;
    let cid = user_id(&pool, "carol").await;
    let d = signup(&app, "d@example.com", "dora").await;
    for i in 2..5 {
        let (x, y) = (format!("Rook Fen{i}"), format!("rook_fen{i}"));
        let (r, s) = tokio::join!(nick(&app, &d, &x), rename(&app, &boss, cid, &y));
        let ok = [r.status, s.status]
            .iter()
            .filter(|s| s.is_success())
            .count();
        assert_eq!(ok, 1, "round {i}: {} / {}", r.text, s.text);
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn requests_at_once_cannot_pass_the_daily_limit(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "a@example.com", "alice").await;
    let names = [
        "Ash", "Birch", "Cedar", "Dogwood", "Elder", "Fir", "Ginkgo", "Hazel",
    ];
    let all: Vec<_> = names
        .into_iter()
        .map(|n| {
            let (app, a) = (app.clone(), a.clone());
            tokio::spawn(async move { nick(&app, &a, n).await.status })
        })
        .collect();
    let mut ok = 0;
    for t in all {
        let status = t.await.unwrap();
        if status == StatusCode::OK {
            ok += 1;
        } else {
            assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        }
    }
    assert_eq!(ok, 3);
}
