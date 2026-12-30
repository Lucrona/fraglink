//! HQ history: sampler, pruning, adoption counts and the admin endpoints.
#![allow(dead_code)]
mod common;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{DateTime, Duration, TimeZone, Utc};
use common::*;
use fraglink_server::hq_history::{self, Sampler};
use serde_json::{json, Value};
use sqlx::PgPool;

const PW: &str = "correct horse battery";
const ORIGIN: &str = "http://localhost:8787";

fn code_now(secret_b32: &str) -> String {
    let s = base32_decode(&secret_b32.replace(' ', ""));
    let step = fraglink_server::mfa::current_step();
    format!("{:06}", fraglink_server::mfa::totp_at(&s, step))
}

fn base32_decode(s: &str) -> Vec<u8> {
    let a = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut buf, mut bits, mut out) = (0u32, 0u32, vec![]);
    for c in s.bytes() {
        let v = a.iter().position(|x| *x == c).unwrap() as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push((buf >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    out
}

async fn set_role(pool: &PgPool, handle: &str, role: Option<&str>) {
    sqlx::query("UPDATE users SET role = $2 WHERE handle = $1")
        .bind(handle)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
}

async fn uid(pool: &PgPool, handle: &str) -> uuid::Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn enable_mfa(app: &axum::Router, token: &str) -> (String, Vec<String>) {
    let s = api(
        app,
        "POST",
        "/api/v1/me/mfa/setup",
        Some(token),
        Some(json!({"password": PW})),
    )
    .await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.text);
    let secret = s.json()["secret"].as_str().unwrap().to_string();
    let leftover = 30 - chrono::Utc::now().timestamp().rem_euclid(30);
    if leftover <= 2 {
        tokio::time::sleep(std::time::Duration::from_secs(leftover as u64 + 1)).await;
    }
    let e = api(
        app,
        "POST",
        "/api/v1/me/mfa/enable",
        Some(token),
        Some(json!({"code": code_now(&secret)})),
    )
    .await;
    assert_eq!(e.status, StatusCode::OK, "{}", e.text);
    let codes: Vec<String> = e.json()["backup_codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect();
    (secret, codes)
}

struct HqCall<'a> {
    method: &'a str,
    path: &'a str,
    cookie: Option<&'a str>,
    csrf: Option<&'a str>,
    hq: bool,
    origin: Option<&'a str>,
    body: Option<Value>,
}

async fn hq(app: &axum::Router, c: HqCall<'_>) -> common::Resp {
    let mut b = Request::builder().method(c.method).uri(c.path);
    if let Some(cookie) = c.cookie {
        b = b.header(header::COOKIE, format!("fl_hq={cookie}"));
    }
    if c.hq {
        b = b.header("x-fraglink-hq", "1");
    }
    if let Some(csrf) = c.csrf {
        b = b.header("x-csrf-token", csrf);
    }
    if let Some(origin) = c.origin {
        b = b.header("origin", origin);
    }
    if matches!(c.path, "/api/v1/hq/login" | "/api/v1/hq/mfa") {
        let (pre, token) = hq_presign(app).await;
        b = b
            .header(header::COOKIE, format!("fl_hq_pre={pre}"))
            .header("x-csrf-token", token);
    }
    let req = match c.body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    send(app, req).await
}

fn hq_cookie(r: &common::Resp) -> String {
    let c = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    c.split(';')
        .next()
        .unwrap()
        .strip_prefix("fl_hq=")
        .unwrap()
        .to_string()
}

async fn hq_login(app: &axum::Router, login: &str, code: &str) -> (String, String) {
    let l = hq(
        app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/login",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"email": login, "password": PW})),
        },
    )
    .await;
    assert_eq!(l.status, StatusCode::OK, "{}", l.text);
    assert_eq!(l.json()["mfa_required"], true);
    let ticket = l.json()["mfa_token"].as_str().unwrap().to_string();
    let m = hq(
        app,
        HqCall {
            method: "POST",
            path: "/api/v1/hq/mfa",
            cookie: None,
            csrf: None,
            hq: false,
            origin: Some(ORIGIN),
            body: Some(json!({"mfa_token": ticket, "code": code})),
        },
    )
    .await;
    assert_eq!(m.status, StatusCode::OK, "{}", m.text);
    let cookie = hq_cookie(&m);
    let set = m.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set.contains("HttpOnly"), "{set}");
    assert!(set.contains("Secure"), "{set}");
    assert!(set.contains("SameSite=Strict"), "{set}");
    assert!(set.contains("Path=/"), "{set}");
    (cookie, m.json()["csrf"].as_str().unwrap().to_string())
}

async fn staff_hq(
    app: &axum::Router,
    method: &str,
    path: &str,
    cookie: &str,
    csrf: &str,
    body: Option<Value>,
) -> common::Resp {
    hq(
        app,
        HqCall {
            method,
            path,
            cookie: Some(cookie),
            csrf: Some(csrf),
            hq: true,
            origin: Some(ORIGIN),
            body,
        },
    )
    .await
}

fn at(secs: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(secs, 0).single().unwrap()
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn presence(pool: &PgPool, handle: &str, status: &str, game: Option<&str>) {
    if let Some(g) = game {
        sqlx::query("INSERT INTO games(id, name, verified) VALUES($1, $1, true) ON CONFLICT (id) DO NOTHING")
            .bind(g)
            .execute(pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO presence(user_id, status, game_id) SELECT id, $2, $3 FROM users WHERE handle = $1
         ON CONFLICT (user_id) DO UPDATE SET status = $2, game_id = $3",
    )
    .bind(handle)
    .bind(status)
    .bind(game)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn activity_counts_once_per_bucket_and_skips_hidden_accounts(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    for h in ["aaa", "bbb", "ccc", "ddd", "eee", "fff"] {
        signup(&app, &format!("{h}@example.com"), h).await;
    }
    presence(&pool, "aaa", "online", Some("g1")).await;
    presence(&pool, "bbb", "away", None).await;
    presence(&pool, "ccc", "offline", None).await;
    for h in ["ddd", "eee", "fff"] {
        presence(&pool, h, "online", Some("g1")).await;
    }
    for sql in [
        "UPDATE users SET banned_at = now() WHERE handle = 'ddd'",
        "UPDATE users SET is_test = true WHERE handle = 'eee'",
        "UPDATE users SET delete_after = now() WHERE handle = 'fff'",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let t = at(1_700_000_100);
    assert!(hq_history::sample_activity(&pool, t).await.unwrap());
    presence(&pool, "ccc", "online", None).await;
    assert!(
        !hq_history::sample_activity(&pool, t + Duration::seconds(30))
            .await
            .unwrap()
    );
    let row: (i64, i32, i32) = sqlx::query_as(
        "SELECT extract(epoch FROM bucket)::bigint, online, playing FROM hq_activity_samples",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row, (1_700_000_100, 2, 1));
    // two instances at the same moment still leave one row
    let t = at(1_700_000_400);
    let (a, b) = tokio::join!(
        hq_history::sample_activity(&pool, t),
        hq_history::sample_activity(&pool, t)
    );
    assert!(a.unwrap() || b.unwrap());
    assert_eq!(
        count(&pool, "SELECT count(*) FROM hq_activity_samples").await,
        2
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn health_checks_run_once_a_minute_and_respect_the_lock(pool: PgPool) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let site = std::env::temp_dir().join(format!("fl-hq-site-{}", uuid()));
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "<html></html>").unwrap();
    let st = state_with(pool.clone(), |c| {
        c.bind = addr.to_string();
        c.site_dir = site.clone();
    });
    let app = fraglink_server::router(st.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    signup(&fraglink_server::router(st.clone()), "a@example.com", "aaa").await;

    let sessions = count(&pool, "SELECT count(*) FROM auth_tokens").await;
    let mut s = Sampler::new(&st);
    let t = at(1_700_000_100);
    s.sample_health(&st, t).await;
    s.sample_health(&st, t + Duration::seconds(20)).await;
    let rows: Vec<(String, bool)> =
        sqlx::query_as("SELECT service, ok FROM hq_health_samples ORDER BY service")
            .fetch_all(&pool)
            .await
            .unwrap();
    let want: Vec<(String, bool)> = ["api", "auth", "database", "web"]
        .iter()
        .map(|s| (s.to_string(), true))
        .collect();
    assert_eq!(rows, want);
    // the checks signed nobody in
    assert_eq!(
        count(&pool, "SELECT count(*) FROM auth_tokens").await,
        sessions
    );

    // another instance busy checking doesn't stop a count
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('fraglink.hq_health'))")
        .execute(&mut *tx)
        .await
        .unwrap();
    s.sample_health(&st, t + Duration::seconds(60)).await;
    assert!(hq_history::sample_activity(&pool, t).await.unwrap());
    // while another instance holds the lock, nothing is checked or stored
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('fraglink.hq_history'))")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(
        !hq_history::sample_activity(&pool, t + Duration::seconds(300))
            .await
            .unwrap()
    );
    tx.rollback().await.unwrap();
    assert_eq!(
        count(&pool, "SELECT count(*) FROM hq_health_samples").await,
        4
    );

    // a missing site shows as a failed website check
    std::fs::remove_dir_all(&site).unwrap();
    s.sample_health(&st, t + Duration::seconds(120)).await;
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM hq_health_samples WHERE NOT ok AND service = 'web'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn failed_writes_are_kept_and_stored_later(pool: PgPool) {
    let st = state(pool.clone());
    let mut s = Sampler::new(&st);
    sqlx::query("ALTER TABLE hq_health_samples RENAME TO hq_health_away")
        .execute(&pool)
        .await
        .unwrap();
    s.sample_health(&st, at(1_700_000_100)).await;
    assert_eq!(s.pending(), 2, "database and auth (no listener here)");
    sqlx::query("ALTER TABLE hq_health_away RENAME TO hq_health_samples")
        .execute(&pool)
        .await
        .unwrap();
    s.sample_health(&st, at(1_700_000_160)).await;
    assert_eq!(s.pending(), 0);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM hq_health_samples").await,
        4
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn pruning_is_bounded_and_keeps_recent_rows(pool: PgPool) {
    let now = Utc::now();
    let old = hq_history::PRUNE_BATCH + 5;
    sqlx::query(
        "INSERT INTO hq_activity_samples SELECT $1 - make_interval(mins => g::int), 1, 1
         FROM generate_series(1, $2) g",
    )
    .bind(now - Duration::days(hq_history::ACTIVITY_KEEP_DAYS))
    .bind(old)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO hq_activity_samples VALUES($1, 1, 1)")
        .bind(now - Duration::days(89))
        .execute(&pool)
        .await
        .unwrap();
    for days in [7, 9] {
        sqlx::query("INSERT INTO hq_health_samples VALUES($1, 'api', true, 1)")
            .bind(now - Duration::days(days))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO hq_host_samples VALUES($1, 1, 1)")
            .bind(now - Duration::days(days))
            .execute(&pool)
            .await
            .unwrap();
    }
    let n = hq_history::prune(&pool, now).await.unwrap();
    assert_eq!(n as i64, hq_history::PRUNE_BATCH + 2);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM hq_activity_samples").await,
        6
    );
    assert_eq!(hq_history::prune(&pool, now).await.unwrap(), 5);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM hq_activity_samples").await,
        1
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM hq_health_samples").await,
        1
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM hq_host_samples").await,
        1
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn adoption_follows_the_running_app_version(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let mut devices = Vec::new();
    for h in ["aaa", "bbb", "ccc"] {
        let web = signup(&app, &format!("{h}@example.com"), h).await;
        devices.push(pair(&app, &web).await);
    }
    sqlx::query(
        "UPDATE auth_tokens SET user_agent = 'fraglink-desktop/0.3.0-beta.1' WHERE kind = 'device'",
    )
    .execute(&pool)
    .await
    .unwrap();
    // the first app has since updated itself; a junk user agent is not stored
    for (token, ua) in [
        (&devices[0], "fraglink-desktop/0.3.0-beta.2"),
        (&devices[1], "fraglink-desktop/<script>alert(1)</script>"),
    ] {
        let req = Request::builder()
            .uri("/api/v1/me")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::USER_AGENT, ua)
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&app, req).await.status, StatusCode::OK);
    }
    sqlx::query("UPDATE users SET banned_at = now() WHERE handle = 'ccc'")
        .execute(&pool)
        .await
        .unwrap();
    // a version that is really free text is counted, never repeated
    let third = pair(&app, &signup(&app, "ddd@example.com", "ddd").await).await;
    let req = Request::builder()
        .uri("/api/v1/me")
        .header(header::AUTHORIZATION, format!("Bearer {third}"))
        .header(header::USER_AGENT, "fraglink-desktop/1.0.0-jane.citizen")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, req).await.status, StatusCode::OK);
    let now = Utc::now();
    assert!(hq_history::refresh_adoption(&pool, now).await.unwrap());
    assert!(!hq_history::refresh_adoption(&pool, now).await.unwrap());
    let rows: Vec<(String, i32)> =
        sqlx::query_as("SELECT version, devices FROM hq_adoption ORDER BY version")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![
            (String::new(), 1),
            ("0.3.0-beta.1".to_string(), 1),
            ("0.3.0-beta.2".to_string(), 1)
        ]
    );
}

async fn app_call(app: &axum::Router, token: &str, version: &str) {
    let req = Request::builder()
        .uri("/api/v1/me")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::USER_AGENT, format!("fraglink-desktop/{version}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(app, req).await.status, StatusCode::OK);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn switching_user_agents_cannot_write_on_every_request(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let device = pair(&app, &signup(&app, "a@example.com", "aaa").await).await;
    let stored = || async {
        sqlx::query_as::<_, (Option<String>, String)>(
            "SELECT app_version, xmin::text FROM auth_tokens WHERE kind = 'device'",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    app_call(&app, &device, "1.0.0").await;
    let first = stored().await;
    assert_eq!(first.0.as_deref(), Some("1.0.0"));
    for v in ["2.0.0", "1.0.0", "2.0.0", "2.0.0"] {
        app_call(&app, &device, v).await;
    }
    assert_eq!(stored().await, first, "no further write within the minute");
    sqlx::query("UPDATE auth_tokens SET last_used_at = now() - interval '2 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    app_call(&app, &device, "2.0.0").await;
    let updated = stored().await;
    assert_eq!(updated.0.as_deref(), Some("2.0.0"));
    app_call(&app, &device, "2.0.0").await;
    assert_eq!(stored().await, updated, "settled");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn adoption_endpoint_reads_the_stored_counts_and_lists_every_version(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let tok = signup(&app, "o@example.com", "hqowner").await;
    set_role(&pool, "hqowner", Some("owner")).await;
    let get = || async { api(&app, "GET", PATHS[2], Some(&tok), None).await.json() };

    // a sample that found nothing still counts as sampled
    assert!(hq_history::refresh_adoption(&pool, Utc::now())
        .await
        .unwrap());
    let device = pair(&app, &tok).await;
    app_call(&app, &device, "9.9.9").await;
    let d = get().await;
    assert_eq!(d["active_devices"], 0);
    assert_eq!(d["versions"], json!([]));

    sqlx::query("DELETE FROM hq_adoption")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(get().await["active_devices"], 1, "never sampled: read live");

    sqlx::query(
        "INSERT INTO hq_adoption SELECT '1.0.' || g, 100 - g, now() FROM generate_series(1, 30) g",
    )
    .execute(&pool)
    .await
    .unwrap();
    let d = get().await;
    assert_eq!(d["versions"].as_array().unwrap().len(), 30);
    assert_eq!(d["versions"][29]["version"], "1.0.30");

    sqlx::query("UPDATE hq_adoption SET sampled_at = now() - interval '2 hours'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(get().await["versioned_devices"], 0, "stale, as on the wall");
}

const PATHS: [&str; 3] = [
    "/api/v1/admin/history/activity",
    "/api/v1/admin/history/health",
    "/api/v1/admin/history/adoption",
];

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn history_is_for_admins_and_carries_no_identifiers(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let admin_tok = signup(&app, "secretadmin@example.com", "hqsecretadmin").await;
    let mod_tok = signup(&app, "secretmod@example.com", "hqsecretmod").await;
    let user_tok = signup(&app, "secretuser@example.com", "hqsecretuser").await;
    set_role(&pool, "hqsecretadmin", Some("admin")).await;
    set_role(&pool, "hqsecretmod", Some("moderator")).await;
    let (_secret, codes) = enable_mfa(&app, &admin_tok).await;
    // paired after two-step is on, so the app's sign-in is a live one
    let device = pair(&app, &admin_tok).await;
    let me = api(&app, "GET", "/api/v1/me", Some(&device), None).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text);

    sqlx::query("UPDATE auth_tokens SET user_agent = 'fraglink-desktop/1.0.0', ip = '203.0.113.9'")
        .execute(&pool)
        .await
        .unwrap();
    presence(&pool, "hqsecretuser", "online", Some("g1")).await;
    let now = Utc::now();
    hq_history::sample_activity(&pool, now).await.unwrap();
    hq_history::sample_activity(&pool, now - Duration::days(1))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO hq_health_samples VALUES($1, 'api', true, 12), ($2, 'api', false, 5000)",
    )
    .bind(now - Duration::minutes(1))
    .bind(now - Duration::minutes(2))
    .execute(&pool)
    .await
    .unwrap();

    for path in PATHS {
        // signed out, a non-staff account and a desktop app all see "no such page"
        for token in [None, Some(&user_tok), Some(&device)] {
            let r = api(&app, "GET", path, token.map(String::as_str), None).await;
            assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}: {}", r.text);
        }
        // moderators are refused, as on the health page
        let r = api(&app, "GET", path, Some(&mod_tok), None).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{path}");
        // the HQ header without an HQ session is nothing
        let r = hq(
            &app,
            HqCall {
                method: "GET",
                path,
                cookie: None,
                csrf: None,
                hq: true,
                origin: None,
                body: None,
            },
        )
        .await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}");
    }

    let (cookie, csrf) = hq_login(&app, "hqsecretadmin", &codes[0]).await;
    for path in PATHS {
        let via_hq = staff_hq(&app, "GET", path, &cookie, &csrf, None).await;
        let via_bearer = api(&app, "GET", path, Some(&admin_tok), None).await;
        for r in [via_hq, via_bearer] {
            assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.text);
            for private in [
                "secret",
                "example.com",
                "203.0.113",
                "fraglink-desktop",
                "user_id",
            ] {
                assert!(
                    !r.text.contains(private),
                    "{path} leaked {private}: {}",
                    r.text
                );
            }
        }
    }
    // a revoked HQ session stops working at once
    let id = uid(&pool, "hqsecretadmin").await;
    fraglink_server::hq::revoke_user(&state(pool.clone()), id)
        .await
        .unwrap();
    let r = staff_hq(&app, "GET", PATHS[0], &cookie, &csrf, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let a = api(&app, "GET", PATHS[0], Some(&admin_tok), None)
        .await
        .json();
    assert_eq!(a["yesterday_same_time"], json!({"online": 1, "playing": 1}));
    assert_eq!(a["peak"]["online"], 1);
    let h = api(&app, "GET", PATHS[1], Some(&admin_tok), None)
        .await
        .json();
    assert_eq!(h["services"]["api"]["uptime_pct"], 50.0);
    assert_eq!(h["services"]["api"]["median_ms"], 12);
    let d = api(&app, "GET", PATHS[2], Some(&admin_tok), None)
        .await
        .json();
    assert_eq!(d["versions"], json!([{"version": "1.0.0", "devices": 1}]));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn ranges_are_checked_and_empty_history_is_empty(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let tok = signup(&app, "o@example.com", "hqowner").await;
    set_role(&pool, "hqowner", Some("owner")).await;
    for (path, ranges) in [
        (PATHS[0], &["24h", "today", "7d", "30d"][..]),
        (PATHS[1], &["1h", "24h", "7d"][..]),
    ] {
        for r in ranges {
            let res = api(&app, "GET", &format!("{path}?range={r}"), Some(&tok), None).await;
            assert_eq!(res.status, StatusCode::OK, "{r}: {}", res.text);
        }
        for r in ["", "90d", "1y", "24h%20OR%201=1"] {
            let res = api(&app, "GET", &format!("{path}?range={r}"), Some(&tok), None).await;
            assert_eq!(res.status, StatusCode::BAD_REQUEST, "{r}: {}", res.text);
        }
    }
    let a = api(&app, "GET", PATHS[0], Some(&tok), None).await.json();
    assert_eq!(a["points"], json!([]));
    assert_eq!(a["yesterday_same_time"], Value::Null);
    assert_eq!(a["peak"], Value::Null);
    let d = api(&app, "GET", PATHS[2], Some(&tok), None).await.json();
    assert_eq!(d["active_devices"], 0);
}
