//! HQ suggestions: auth, validation, rate limit, duplicates, paging and concurrency.
#![allow(dead_code)]
mod common;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use common::*;
use fraglink_server::hq_suggestions::{self as sug, AddError, New};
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

const LIST: &str = "/api/v1/admin/hq/suggestions";
const STATUS: &str = "/api/v1/admin/hq/suggestions/status";
const REPLY: &str = "/api/v1/admin/hq/suggestions/reply";

fn idea(bot: &str, title: &str) -> New {
    New {
        bot: bot.into(),
        title: title.into(),
        why: "Because.".into(),
        ..Default::default()
    }
}

fn writes(id: i64) -> [(&'static str, Value); 3] {
    [
        (LIST, json!({"title": "Mine", "why": "w"})),
        (STATUS, json!({"id": id, "status": "yes", "rev": 0})),
        (REPLY, json!({"id": id, "reply": "ok"})),
    ]
}

/// Every endpoint refuses this HQ session with `want`.
async fn refused(app: &axum::Router, cookie: &str, csrf: &str, id: i64, want: StatusCode) {
    let r = staff_hq(app, "GET", LIST, cookie, csrf, None).await;
    assert_eq!(r.status, want, "GET: {}", r.text);
    for (path, body) in writes(id) {
        let r = staff_hq(app, "POST", path, cookie, csrf, Some(body)).await;
        assert_eq!(r.status, want, "{path}: {}", r.text);
    }
}

async fn untouched(pool: &PgPool) {
    let row: (i64, i32, Option<String>) = sqlx::query_as(
        "SELECT count(*) OVER (), rev, reply FROM hq_suggestions ORDER BY id LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(row, (1, 0, None));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn only_hq_owner_and_admin_get_in(pool: PgPool) {
    let st = state(pool.clone());
    let app = fraglink_server::router(st.clone());
    let admin_tok = signup(&app, "sugadmin@example.com", "sugadmin").await;
    let mod_tok = signup(&app, "sugmod@example.com", "sugmod").await;
    let user_tok = signup(&app, "suguser@example.com", "suguser").await;
    set_role(&pool, "sugadmin", Some("admin")).await;
    set_role(&pool, "sugmod", Some("moderator")).await;
    let (_secret, codes) = enable_mfa(&app, &admin_tok).await;
    let (id, _) = sug::add(&pool, &idea("cto", "First")).await.unwrap();

    // signed out, non-staff, moderator and a staff website token without HQ
    for token in [None, Some(&user_tok), Some(&mod_tok), Some(&admin_tok)] {
        let t = token.map(String::as_str);
        let r = api(&app, "GET", LIST, t, None).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
        for (path, body) in writes(id) {
            let r = api(&app, "POST", path, t, Some(body)).await;
            assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}: {}", r.text);
        }
    }
    refused(&app, "nonsense", "nonsense", id, StatusCode::NOT_FOUND).await;
    untouched(&pool).await;

    let (cookie, csrf) = hq_login(&app, "sugadmin", &codes[0]).await;
    let r = staff_hq(&app, "GET", LIST, &cookie, &csrf, None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.headers.get(header::CACHE_CONTROL).unwrap(), "no-store");

    // writes need the CSRF token and our own origin
    for (path, body) in writes(id) {
        for (token, origin) in [
            (None, Some(ORIGIN)),
            (Some("wrong"), Some(ORIGIN)),
            (Some(csrf.as_str()), Some("https://evil.example")),
            (Some(csrf.as_str()), None),
        ] {
            let r = hq(
                &app,
                HqCall {
                    method: "POST",
                    path,
                    cookie: Some(&cookie),
                    csrf: token,
                    hq: true,
                    origin,
                    body: Some(body.clone()),
                },
            )
            .await;
            assert_eq!(r.status, StatusCode::FORBIDDEN, "{path}: {}", r.text);
        }
    }
    untouched(&pool).await;

    // a locked sign-in can't use an existing session
    let uid = uid(&pool, "sugadmin").await;
    for _ in 0..10 {
        fraglink_server::auth::record_account_failure(&st, uid);
    }
    refused(&app, &cookie, &csrf, id, StatusCode::TOO_MANY_REQUESTS).await;
    untouched(&pool).await;

    // suspended, banned, age review, demoted: the session is revoked, not just refused
    let app = fraglink_server::router(state(pool.clone()));
    for (n, (block, unblock)) in [
        ("suspended_at = now()", "suspended_at = NULL"),
        ("banned_at = now()", "banned_at = NULL"),
        ("age_review_at = now()", "age_review_at = NULL"),
        ("role = 'moderator'", "role = 'admin'"),
    ]
    .into_iter()
    .enumerate()
    {
        let (cookie, csrf) = hq_login(&app, "sugadmin", &codes[n + 1]).await;
        for sql in [block, unblock] {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE users SET {sql} WHERE id = $1"
            )))
            .bind(uid)
            .execute(&pool)
            .await
            .unwrap();
            // refused while blocked, and still refused once the block is lifted
            refused(&app, &cookie, &csrf, id, StatusCode::NOT_FOUND).await;
        }
    }
    let (cookie, csrf) = hq_login(&app, "sugadmin", &codes[5]).await;
    fraglink_server::hq::revoke_user(&state(pool.clone()), uid)
        .await
        .unwrap();
    refused(&app, &cookie, &csrf, id, StatusCode::NOT_FOUND).await;
    untouched(&pool).await;

    // the owner gets in, and writes need no step-up
    set_role(&pool, "sugadmin", Some("owner")).await;
    let (cookie, csrf) = hq_login(&app, "sugadmin", &codes[6]).await;
    for (path, body) in writes(id) {
        let r = staff_hq(&app, "POST", path, &cookie, &csrf, Some(body)).await;
        assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.text);
    }
    // the page can't post as a bot
    let r = staff_hq(
        &app,
        "POST",
        LIST,
        &cookie,
        &csrf,
        Some(json!({"bot": "cto", "title": "As a bot", "why": "w"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let bot: String = sqlx::query_scalar("SELECT bot FROM hq_suggestions WHERE title = 'As a bot'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(bot, "owner");

    // stale rev, unknown id and bad values
    let post = |path, body| staff_hq(&app, "POST", path, &cookie, &csrf, Some(body));
    let r = post(STATUS, json!({"id": id, "status": "no", "rev": 0})).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    let r = post(STATUS, json!({"id": 999_999, "status": "no", "rev": 0})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = post(STATUS, json!({"id": id, "status": "maybe", "rev": 1})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = post(REPLY, json!({"id": id, "reply": "x".repeat(301)})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = post(REPLY, json!({"id": id, "reply": "  "})).await;
    assert_eq!(r.json()["item"]["reply"], Value::Null);
    for q in ["status=maybe", "sort=random", "area=x", "bot=x"] {
        let r = staff_hq(&app, "GET", &format!("{LIST}?{q}"), &cookie, &csrf, None).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{q}");
    }

    // two answers at once: exactly one wins, and Undo can't overwrite a newer one
    let (a, b) = tokio::join!(
        post(STATUS, json!({"id": id, "status": "no", "rev": 1})),
        post(STATUS, json!({"id": id, "status": "later", "rev": 1})),
    );
    let mut got = [a.status, b.status];
    got.sort();
    assert_eq!(got, [StatusCode::OK, StatusCode::CONFLICT]);
    let r = post(STATUS, json!({"id": id, "status": "new", "rev": 1})).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn validation_duplicates_and_rate_limit(pool: PgPool) {
    for bad in [
        idea("ops", "t"),
        idea("cto", "  "),
        idea("cto", &"x".repeat(81)),
        idea("cto", "line\nbreak"),
        idea("cto", "\u{202e}flip"),
        New {
            why: "y".repeat(201),
            ..idea("cto", "t")
        },
        New {
            area: Some("Web".into()),
            ..idea("cto", "t")
        },
    ] {
        let r = sug::add(&pool, &bad).await;
        assert!(matches!(r, Err(AddError::Invalid(_))), "{bad:?}: {r:?}");
    }
    let (id, created) = sug::add(&pool, &idea("cto", &format!(" {} ", "é".repeat(80))))
        .await
        .unwrap();
    assert!(created && id > 0);

    // the same idea at once, and again with other spacing and case
    let twice = idea("cto", "Same idea");
    let (a, b) = tokio::join!(sug::add(&pool, &twice), sug::add(&pool, &twice));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.0, b.0);
    assert!(a.1 != b.1);
    let again = sug::add(&pool, &idea("cto", "  SAME   Idea ")).await;
    assert_eq!(again.unwrap(), (a.0, false));
    assert!(
        sug::add(&pool, &idea("head_of_growth", "Same idea"))
            .await
            .unwrap()
            .1
    );
    // an old, answered title may come back
    sqlx::query("UPDATE hq_suggestions SET status = 'no', created_at = now() - interval '8 days' WHERE id = $1")
        .bind(a.0)
        .execute(&pool)
        .await
        .unwrap();
    assert!(sug::add(&pool, &twice).await.unwrap().1);

    // ten an hour per bot, even when the last ones arrive together
    for n in 0..7 {
        sug::add(&pool, &idea("cto", &format!("n{n}")))
            .await
            .unwrap();
    }
    let (x, y) = (idea("cto", "x"), idea("cto", "y"));
    let (x, y) = tokio::join!(sug::add(&pool, &x), sug::add(&pool, &y));
    assert_eq!(x.is_ok() as u8 + y.is_ok() as u8, 1, "{x:?} {y:?}");
    assert_eq!(
        sug::add(&pool, &idea("cto", "z")).await,
        Err(AddError::RateLimited)
    );
    assert!(sug::add(&pool, &idea("chief_of_staff", "z")).await.is_ok());
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn filters_sorting_and_pages(pool: PgPool) {
    sqlx::query(
        "INSERT INTO hq_suggestions(bot, title, title_key, why, area, status, created_at, updated_at)
         SELECT CASE WHEN n % 2 = 0 THEN 'cto' ELSE 'head_of_growth' END, 't' || n, 't' || n, 'w',
                CASE WHEN n % 3 = 0 THEN 'site' END,
                CASE WHEN n <= 3 THEN 'new' ELSE 'yes' END,
                now() - make_interval(hours => n), now() - make_interval(hours => 100 - n)
         FROM generate_series(1, 14) n",
    )
    .execute(&pool)
    .await
    .unwrap();
    let get = |f: sug::Filter| {
        let pool = pool.clone();
        async move { sug::page(&pool, &f).await.unwrap() }
    };
    let titles = |v: &Value| {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["title"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let all = get(sug::Filter::default()).await;
    assert_eq!(titles(&all), ["t1", "t2", "t3", "t4", "t5", "t6"]);
    assert_eq!(
        (all["total"].as_i64(), all["pages"].as_i64()),
        (Some(14), Some(3))
    );
    assert_eq!(
        all["counts"],
        json!({"all": 14, "new": 3, "yes": 11, "no": 0, "later": 0})
    );
    let last = get(sug::Filter {
        page: Some(99),
        ..Default::default()
    })
    .await;
    assert_eq!(
        (last["page"].as_i64(), titles(&last)),
        (Some(3), vec!["t13".into(), "t14".into()])
    );
    let f = get(sug::Filter {
        status: Some("yes".into()),
        area: Some("site".into()),
        bot: Some("cto".into()),
        sort: Some("oldest".into()),
        ..Default::default()
    })
    .await;
    assert_eq!(titles(&f), ["t12", "t6"]);
    assert_eq!(f["counts"]["all"], 14);
    let u = get(sug::Filter {
        sort: Some("updated".into()),
        per: Some(100_000),
        ..Default::default()
    })
    .await;
    assert_eq!(
        (u["per"].as_i64(), titles(&u)[0].as_str()),
        (Some(50), "t14")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn staff_changes_are_audited(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let tok = signup(&app, "sugaudit@example.com", "sugaudit").await;
    set_role(&pool, "sugaudit", Some("admin")).await;
    let (_secret, codes) = enable_mfa(&app, &tok).await;
    let (cookie, csrf) = hq_login(&app, "sugaudit", &codes[0]).await;
    let (id, _) = sug::add(&pool, &idea("cto", "Audit me")).await.unwrap();

    let r = staff_hq(
        &app,
        "POST",
        STATUS,
        &cookie,
        &csrf,
        Some(json!({ "id": id, "status": "yes", "rev": 0 })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // a stale answer changes nothing and is not audited
    let r = staff_hq(
        &app,
        "POST",
        STATUS,
        &cookie,
        &csrf,
        Some(json!({ "id": id, "status": "no", "rev": 0 })),
    )
    .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    let r = staff_hq(
        &app,
        "POST",
        REPLY,
        &cookie,
        &csrf,
        Some(json!({ "id": id, "reply": "Ship it" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = staff_hq(
        &app,
        "POST",
        LIST,
        &cookie,
        &csrf,
        Some(json!({ "title": "Owner idea", "why": "Because" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    type AuditRow = (String, String, String, Option<Value>, Option<Value>, String);
    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT actor_handle, action, target, before, after, source FROM admin_audit
         WHERE action LIKE 'hq_suggestion%' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let target = format!("hq_suggestion:{id}");
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows.iter().all(|r| r.0 == "sugaudit" && r.5 == "hq"));
    assert_eq!(
        (rows[0].1.as_str(), &rows[0].2),
        ("hq_suggestion_status", &target)
    );
    assert_eq!(
        (rows[0].3.clone(), rows[0].4.clone()),
        (
            Some(json!({ "status": "new" })),
            Some(json!({ "status": "yes" }))
        )
    );
    assert_eq!(rows[1].1, "hq_suggestion_reply");
    assert_eq!(
        (rows[1].3.clone(), rows[1].4.clone()),
        (
            Some(json!({ "reply": null })),
            Some(json!({ "reply": "Ship it" }))
        )
    );
    assert_eq!(rows[2].1, "hq_suggestion_add");
}
