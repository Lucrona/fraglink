//! The HQ gate, read-only Wall sessions, revocation and the sign-in protections.
mod common;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use common::*;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

const PW: &str = "correct horse battery";
const GATE: &str = "/api/v1/hq/gate";
const HQ: (&str, &str) = ("x-fraglink-hq", "1");
const FROM_US: (&str, &str) = ("origin", "http://localhost:8787");
const PAGE: (&str, &str) = ("accept", "text/html,application/xhtml+xml");

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Resp {
    let mut b = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let req = match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    send(app, req).await
}

/// Ask the gate about `uri`, as Caddy would.
async fn gate(app: &Router, cookie: &str, uri: &str, extra: &[(&str, &str)]) -> Resp {
    let mut h = vec![HQ, ("x-forwarded-method", "GET"), ("x-forwarded-uri", uri)];
    if !cookie.is_empty() {
        h.push(("cookie", cookie));
    }
    h.extend_from_slice(extra);
    call(app, "GET", GATE, &h, None).await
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

struct Person {
    id: Uuid,
    handle: String,
    token: String,
    codes: Vec<String>,
}

/// A signed-up account with `role` and two-step on.
async fn person(app: &Router, pool: &PgPool, handle: &str, role: Option<&str>) -> Person {
    let token = signup(app, &format!("{handle}@example.com"), handle).await;
    let s = api(
        app,
        "POST",
        "/api/v1/me/mfa/setup",
        Some(&token),
        Some(json!({"password": PW})),
    )
    .await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.text);
    let secret = base32_decode(&s.json()["secret"].as_str().unwrap().replace(' ', ""));
    let leftover = 30 - chrono::Utc::now().timestamp().rem_euclid(30);
    if leftover <= 2 {
        tokio::time::sleep(std::time::Duration::from_secs(leftover as u64 + 1)).await;
    }
    let step = fraglink_server::mfa::current_step();
    let code = format!("{:06}", fraglink_server::mfa::totp_at(&secret, step));
    let e = api(
        app,
        "POST",
        "/api/v1/me/mfa/enable",
        Some(&token),
        Some(json!({"code": code})),
    )
    .await;
    assert_eq!(e.status, StatusCode::OK, "{}", e.text);
    let codes = e.json()["backup_codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect();
    let id: Uuid = sqlx::query_scalar("UPDATE users SET role = $2 WHERE handle = $1 RETURNING id")
        .bind(handle)
        .bind(role)
        .fetch_one(pool)
        .await
        .unwrap();
    Person {
        id,
        handle: handle.to_string(),
        token,
        codes,
    }
}

/// A sign-in POST with the pre-sign-in CSRF token, plus any extra headers.
async fn signin_post(app: &Router, path: &str, body: Value, extra: &[(&str, &str)]) -> Resp {
    let (pre, token) = hq_presign(app).await;
    let cookie = format!("fl_hq_pre={pre}");
    let mut h = vec![
        FROM_US,
        ("cookie", cookie.as_str()),
        ("x-csrf-token", token.as_str()),
    ];
    h.extend_from_slice(extra);
    call(app, "POST", path, &h, Some(body)).await
}

async fn password_step(app: &Router, login: &str, password: &str) -> Resp {
    signin_post(
        app,
        "/api/v1/hq/login",
        json!({"email": login, "password": password}),
        &[],
    )
    .await
}

async fn ticket(app: &Router, login: &str) -> String {
    let r = password_step(app, login, PW).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json()["mfa_token"].as_str().unwrap().to_string()
}

fn set_cookies(r: &Resp) -> Vec<String> {
    r.headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

/// `name=value` of the first cookie of that name which isn't being cleared.
fn cookie_pair(r: &Resp, name: &str) -> String {
    set_cookies(r)
        .iter()
        .filter_map(|c| c.split(';').next())
        .find(|c| {
            c.strip_prefix(name)
                .is_some_and(|rest| rest.len() > 1 && rest.starts_with('='))
        })
        .unwrap_or_else(|| panic!("no {name} cookie: {:?}", set_cookies(r)))
        .to_string()
}

/// Full sign-in: `(cookie "name=value", response)`.
async fn sign_in(app: &Router, p: &Person, code: usize, wall: bool) -> (String, Resp) {
    let t = ticket(app, &p.handle).await;
    let r = signin_post(
        app,
        "/api/v1/hq/mfa",
        json!({"mfa_token": t, "code": p.codes[code], "remember_display": wall}),
        &[],
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let name = if wall { "fl_hq_wall" } else { "fl_hq" };
    (cookie_pair(&r, name), r)
}

async fn count(pool: &PgPool, sql: &'static str, id: Uuid) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn gate_lets_a_session_through_and_shows_sign_in_otherwise(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), "<p>HQ sign-in test page</p>").unwrap();
    let signin_dir = dir.path().to_path_buf();
    let app = fraglink_server::router(state_with(pool.clone(), |c| {
        c.hq_signin_dir = Some(signin_dir)
    }));
    let admin = person(&app, &pool, "gateadmin", Some("admin")).await;

    // without the header Caddy adds, there is no such endpoint
    let r = call(&app, "GET", GATE, &[], None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let page = gate(&app, "", "/office/x/", &[PAGE]).await;
    assert_eq!(page.status, StatusCode::UNAUTHORIZED, "{}", page.text);
    assert!(page.text.contains("HQ sign-in test page"));
    assert_eq!(
        page.headers[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    assert!(page.headers.get(header::WWW_AUTHENTICATE).is_none());
    let dest = gate(&app, "", "/office/x/", &[("sec-fetch-dest", "document")]).await;
    assert!(dest.text.contains("HQ sign-in test page"));

    let data = gate(&app, "", "/office/x/status.json", &[("accept", "*/*")]).await;
    assert_eq!(data.status, StatusCode::UNAUTHORIZED);
    assert_eq!(data.json(), json!({"error": "signin_required"}));

    let (cookie, _) = sign_in(&app, &admin, 0, false).await;
    for uri in ["/office/x/", "/office/x/admin/", "/office/x/status.json"] {
        let ok = gate(&app, &cookie, uri, &[]).await;
        assert_eq!(ok.status, StatusCode::NO_CONTENT, "{uri}: {}", ok.text);
        assert_eq!(ok.headers["x-hq-session"], "staff");
        assert_eq!(ok.headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(ok.headers[header::REFERRER_POLICY], "no-referrer");
        assert_eq!(ok.headers["x-robots-tag"], "noindex, nofollow, noarchive");
    }
    let head = call(&app, "HEAD", GATE, &[HQ, ("cookie", cookie.as_str())], None).await;
    assert_eq!(head.status, StatusCode::NO_CONTENT);

    // background requests don't keep the session alive; opening a page does
    let age = "SELECT extract(epoch FROM now() - last_seen_at)::bigint FROM hq_sessions WHERE user_id = $1";
    sqlx::query("UPDATE hq_sessions SET last_seen_at = now() - interval '10 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    gate(&app, &cookie, "/office/x/feed.json", &[]).await;
    gate(&app, &cookie, "/office/x/", &[PAGE]).await;
    assert!(count(&pool, age, admin.id).await > 500);
    gate(
        &app,
        &cookie,
        "/office/x/",
        &[PAGE, ("sec-fetch-user", "?1")],
    )
    .await;
    assert!(count(&pool, age, admin.id).await < 60);

    // checked in the database every time
    sqlx::query("DELETE FROM user_mfa WHERE user_id = $1")
        .bind(admin.id)
        .execute(&pool)
        .await
        .unwrap();
    let gone = gate(&app, &cookie, "/office/x/", &[]).await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn gate_says_unavailable_without_a_sign_in_page(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let r = gate(&app, "", "/office/x/", &[PAGE]).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(r.text.contains("HQ isn't available right now."));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn wall_session_is_read_only(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let owner = person(&app, &pool, "wallowner", Some("owner")).await;
    let (cookie, r) = sign_in(&app, &owner, 0, true).await;
    assert_eq!(r.json()["read_only"], true);
    let set = set_cookies(&r);
    let wall = set.iter().find(|c| c.starts_with("fl_hq_wall=")).unwrap();
    for part in ["HttpOnly", "Secure", "SameSite=Strict", "Max-Age=2592000"] {
        assert!(wall.contains(part), "{wall}");
    }
    assert!(!wall.contains("Domain"), "{wall}");
    let staff = "SELECT count(*) FROM hq_sessions WHERE user_id = $1";
    assert_eq!(count(&pool, staff, owner.id).await, 0);
    let audited =
        "SELECT count(*) FROM admin_audit WHERE actor_id = $1 AND action = 'hq.wall_login'";
    assert_eq!(count(&pool, audited, owner.id).await, 1);

    let ck = ("cookie", cookie.as_str());
    let s = call(&app, "GET", "/api/v1/hq/session", &[ck], None).await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.text);
    assert_eq!(s.json()["wall"], true);
    assert_eq!(s.json()["read_only"], true);
    assert_eq!(s.json()["can"], json!({}));

    // never staff, whichever cookie name it is sent under
    let token = cookie.strip_prefix("fl_hq_wall=").unwrap();
    let as_staff = format!("fl_hq={token}");
    for c in [cookie.as_str(), as_staff.as_str()] {
        let h = [HQ, FROM_US, ("cookie", c)];
        for (method, path) in [
            ("GET", "/api/v1/admin/me"),
            ("GET", "/api/v1/admin/users"),
            ("POST", "/api/v1/admin/news"),
        ] {
            let r = call(&app, method, path, &h, Some(json!({}))).await;
            assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}: {}", r.text);
        }
    }
    for (method, path) in [("GET", "/api/v1/hq/csrf"), ("POST", "/api/v1/hq/step-up")] {
        let body = Some(json!({"password": PW, "code": owner.codes[1]}));
        let r = call(&app, method, path, &[FROM_US, ck], body).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}: {}", r.text);
    }

    let ok = gate(&app, &cookie, "/office/x/status.json", &[]).await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT, "{}", ok.text);
    assert_eq!(ok.headers["x-hq-session"], "wall");

    let page = gate(&app, &cookie, "/office/x/admin/", &[PAGE]).await;
    assert_eq!(page.status, StatusCode::FORBIDDEN);
    assert!(page.text.contains("remembered display"), "{}", page.text);
    assert!(page.text.contains("href=\"../signin/?switch=1\""));
    for uri in [
        "/office/x/admin",
        "/office/x/admin/app.js",
        "/office/x/admin/api/v1/admin/users",
        "/office/x/%41dmin/api/v1/admin/users",
        "/office/x/signin/..%2fadmin/",
    ] {
        let r = gate(&app, &cookie, uri, &[]).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{uri}");
    }
    let own = gate(&app, &cookie, "/office/x/admin/api/v1/hq/session", &[]).await;
    assert_eq!(own.status, StatusCode::NO_CONTENT, "{}", own.text);

    // using it never extends it
    sqlx::query("UPDATE hq_wall_sessions SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    let r = gate(&app, &cookie, "/office/x/", &[]).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // signing out ends a Wall session
    let (cookie, _) = sign_in(&app, &owner, 2, true).await;
    let ck = ("cookie", cookie.as_str());
    let foreign = call(&app, "POST", "/api/v1/hq/logout", &[ck], None).await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN);
    let out = call(&app, "POST", "/api/v1/hq/logout", &[FROM_US, ck], None).await;
    assert_eq!(out.status, StatusCode::OK, "{}", out.text);
    let r = gate(&app, &cookie, "/office/x/", &[]).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    sqlx::query("UPDATE hq_wall_sessions SET revoked_at = now() - interval '31 days'")
        .execute(&pool)
        .await
        .unwrap();
    let n = fraglink_server::hq::purge_sessions(&state(pool.clone()))
        .await
        .unwrap();
    assert_eq!(n, 2);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn every_lock_ends_sessions_wall_sessions_and_pending_sign_ins(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let owner = person(&app, &pool, "boss", Some("owner")).await;
    let cases = [
        "ban",
        "suspend",
        "role",
        "password",
        "mfa",
        "age",
        "everywhere",
        "lockout",
    ];
    for case in cases {
        let p = person(&app, &pool, &format!("t_{case}"), Some("admin")).await;
        let (staff, _) = sign_in(&app, &p, 0, false).await;
        let (wall, _) = sign_in(&app, &p, 1, true).await;
        let pending = ticket(&app, &p.handle).await;
        let admin = |tail: &str| format!("/api/v1/admin/users/{}/{tail}", p.id);
        let (path, body) = match case {
            "ban" => (admin("ban"), json!({"reason": "test"})),
            "suspend" => (admin("suspend"), json!({"reason": "test"})),
            "role" => (
                "/api/v1/admin/staff".to_string(),
                json!({"handle": p.handle, "role": "moderator"}),
            ),
            "password" => (admin("reset_password"), json!({})),
            "mfa" => (admin("mfa/reset"), json!({})),
            "everywhere" => (admin("revoke_all"), json!({})),
            _ => (String::new(), json!({})),
        };
        match case {
            "age" => fraglink_server::account::pause_for_age_review(&state(pool.clone()), p.id)
                .await
                .unwrap(),
            "lockout" => {
                for _ in 0..10 {
                    let r = api(
                        &app,
                        "POST",
                        "/api/v1/auth/login",
                        None,
                        Some(json!({"email": p.handle, "password": "wrong password"})),
                    )
                    .await;
                    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.text);
                }
            }
            _ => {
                let r = api(&app, "POST", &path, Some(&owner.token), Some(body)).await;
                assert_eq!(r.status, StatusCode::OK, "{case}: {}", r.text);
            }
        }
        for sql in [
            "SELECT count(*) FROM hq_sessions WHERE user_id = $1 AND revoked_at IS NULL",
            "SELECT count(*) FROM hq_wall_sessions WHERE user_id = $1 AND revoked_at IS NULL",
            "SELECT count(*) FROM mfa_tickets WHERE user_id = $1 AND kind = 'hq'",
        ] {
            assert_eq!(count(&pool, sql, p.id).await, 0, "{case}: {sql}");
        }
        for cookie in [&staff, &wall] {
            let r = gate(&app, cookie, "/office/x/", &[]).await;
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{case}");
        }
        let done = signin_post(
            &app,
            "/api/v1/hq/mfa",
            json!({"mfa_token": pending, "code": p.codes[2]}),
            &[],
        )
        .await;
        assert_eq!(
            done.status,
            StatusCode::UNAUTHORIZED,
            "{case}: {}",
            done.text
        );
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn refused_sign_ins_all_look_the_same(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    person(&app, &pool, "good", Some("admin")).await;
    person(&app, &pool, "plain", None).await;
    person(&app, &pool, "banned", Some("admin")).await;
    person(&app, &pool, "paused", Some("admin")).await;
    signup(&app, "nomfa@example.com", "nomfa").await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE handle = 'nomfa'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET banned_at = now() WHERE handle = 'banned'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET suspended_at = now() WHERE handle = 'paused'")
        .execute(&pool)
        .await
        .unwrap();

    let want = password_step(&app, "nobody", PW).await;
    assert_eq!(want.status, StatusCode::UNAUTHORIZED, "{}", want.text);
    assert_eq!(
        want.json()["message"],
        "Unable to sign in. Check your username or email and password."
    );
    for (who, pw) in [
        ("good", "wrong password"),
        ("plain", PW),
        ("nomfa", PW),
        ("banned", PW),
        ("paused", PW),
    ] {
        let r = password_step(&app, who, pw).await;
        assert_eq!((r.status, &r.text), (want.status, &want.text), "{who}");
    }

    // The account limit is shared by username and email, and answers like a wrong
    // password, so it can't show that the two are one account.
    for _ in 0..4 {
        password_step(&app, "good", "wrong password").await;
    }
    let by_email = password_step(&app, "good@example.com", PW).await;
    assert_eq!((by_email.status, &by_email.text), (want.status, &want.text));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn sign_in_needs_the_presign_token_and_small_bodies(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    person(&app, &pool, "csrfadmin", Some("admin")).await;
    let body = json!({"email": "csrfadmin", "password": PW});

    let r = call(&app, "GET", "/api/v1/hq/signin-csrf", &[], None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let (pre, token) = hq_presign(&app).await;
    let (other_pre, _) = hq_presign(&app).await;
    let mine = format!("fl_hq_pre={pre}");
    let other = format!("fl_hq_pre={other_pre}");
    for path in ["/api/v1/hq/login", "/api/v1/hq/mfa"] {
        let b = json!({"email": "csrfadmin", "password": PW, "mfa_token": "x", "code": "1"});
        for h in [
            vec![FROM_US],
            vec![FROM_US, ("cookie", mine.as_str())],
            vec![FROM_US, ("x-csrf-token", token.as_str())],
            vec![
                FROM_US,
                ("cookie", other.as_str()),
                ("x-csrf-token", token.as_str()),
            ],
        ] {
            let r = call(&app, "POST", path, &h, Some(b.clone())).await;
            assert_eq!(r.status, StatusCode::FORBIDDEN, "{path}: {}", r.text);
            assert_eq!(r.json()["error"], "csrf");
        }
    }
    let h = [
        FROM_US,
        ("cookie", mine.as_str()),
        ("x-csrf-token", token.as_str()),
    ];
    let r = call(&app, "POST", "/api/v1/hq/login", &h, Some(body)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    let big = json!({"email": "csrfadmin", "password": "x".repeat(5000)});
    let r = call(&app, "POST", "/api/v1/hq/login", &h, Some(big)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn five_failures_a_minute_per_ip_and_per_account(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let p = person(&app, &pool, "slowadmin", Some("admin")).await;

    let ip = ("x-real-ip", "203.0.113.9");
    for i in 0..6 {
        let r = signin_post(
            &app,
            "/api/v1/hq/login",
            json!({"email": format!("nobody{i}"), "password": PW}),
            &[ip],
        )
        .await;
        if i < 5 {
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{i}: {}", r.text);
        } else {
            assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text);
            assert!(r.headers.get(header::RETRY_AFTER).is_some());
        }
    }

    // wrong codes, spread over two tickets
    let first = ticket(&app, &p.handle).await;
    let second = ticket(&app, &p.handle).await;
    for (i, t) in [&first, &first, &first, &second, &second, &second]
        .into_iter()
        .enumerate()
    {
        let r = signin_post(
            &app,
            "/api/v1/hq/mfa",
            json!({"mfa_token": t, "code": "000000"}),
            &[],
        )
        .await;
        if i < 5 {
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{i}: {}", r.text);
        } else {
            assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text);
            assert!(r.headers.get(header::RETRY_AFTER).is_some());
        }
    }

    // an HQ ticket is no use on the website's two-step step
    let r = api(
        &app,
        "POST",
        "/api/v1/auth/mfa",
        None,
        Some(json!({"mfa_token": second, "code": p.codes[0]})),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.text);
    assert_eq!(r.json()["error"], "mfa_expired");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn cookie_path_and_stable_csrf(pool: PgPool) {
    let app = fraglink_server::router(state_with(pool.clone(), |c| {
        c.hq_cookie_path = Some("/office/test/".into())
    }));
    let p = person(&app, &pool, "pathadmin", Some("admin")).await;
    let (cookie, r) = sign_in(&app, &p, 0, false).await;
    let set = set_cookies(&r);
    assert!(
        set[0].starts_with("fl_hq=") && set[0].contains("Path=/office/test/;"),
        "{set:?}"
    );
    assert!(
        set.iter()
            .any(|c| c.starts_with("fl_hq=;") && c.contains("Path=/;") && c.ends_with("Max-Age=0")),
        "{set:?}"
    );

    let ck = ("cookie", cookie.as_str());
    let a = call(&app, "GET", "/api/v1/hq/csrf", &[ck], None).await;
    let b = call(&app, "GET", "/api/v1/hq/csrf", &[ck], None).await;
    assert_eq!(a.json()["csrf"], b.json()["csrf"]);
    assert_eq!(a.json()["csrf"], r.json()["csrf"]);

    let csrf = a.json()["csrf"].as_str().unwrap().to_string();
    let h = [FROM_US, ck, ("x-csrf-token", csrf.as_str())];
    let out = call(&app, "POST", "/api/v1/hq/logout", &h, None).await;
    assert_eq!(out.status, StatusCode::OK, "{}", out.text);
    let set = set_cookies(&out);
    assert!(
        set.iter()
            .any(|c| c.starts_with("fl_hq=;") && c.contains("Path=/office/test/;")),
        "{set:?}"
    );
    assert!(
        set.iter()
            .any(|c| c.starts_with("fl_hq_wall=;") && c.contains("Path=/office/test/;")),
        "{set:?}"
    );
}
