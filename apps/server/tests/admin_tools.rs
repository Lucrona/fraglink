mod common;
use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;

async fn uid(pool: &PgPool, handle: &str) -> uuid::Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn role(pool: &PgPool, handle: &str, role: &str) {
    sqlx::query("UPDATE users SET role = $2 WHERE handle = $1")
        .bind(handle)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
}

async fn audits(pool: &PgPool, action: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM admin_audit WHERE action = $1")
        .bind(action)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn changelog_keeps_private_items_private(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "clp@example.com", "clpboss").await;
    let modr = signup(&app, "clq@example.com", "clpmod").await;
    role(&pool, "clpboss", "admin").await;
    role(&pool, "clpmod", "moderator").await;
    let admin_post = |path: String, body: serde_json::Value| {
        let (app, boss) = (app.clone(), boss.clone());
        async move {
            let path = format!("/api/v1/admin/changelog{path}");
            api(&app, "POST", &path, Some(&boss), Some(body)).await
        }
    };

    // Public categories go in the entry; private, unknown and missing ones never do.
    let r = admin_post(
        String::new(),
        json!({ "area": "Website", "date": "2026-12-30",
            "items": [
                { "category": "feature", "text": "Shiny thing" },
                { "category": "improvement", "text": "Quicker thing" },
                { "category": "security", "text": "SECRET-security" },
                { "category": "featrue", "text": "SECRET-typo" },
                { "text": "SECRET-missing" }
            ],
            "private": [{ "category": "feature", "text": "SECRET-boxed" }] }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let e = r.json()["entry"].clone();
    let id = e["id"].as_i64().unwrap();
    assert_eq!(e["new"], json!(["Shiny thing"]));
    assert_eq!(e["changes"], json!(["Quicker thing"]));
    let cats: Vec<&str> = e["private"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["category"].as_str().unwrap())
        .collect();
    assert_eq!(
        cats,
        [
            "security",
            "uncategorised",
            "uncategorised",
            "uncategorised"
        ]
    );
    let r = admin_post(format!("/{id}/publish"), json!({ "publish": true })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let p = api(&app, "GET", "/api/v1/changelog", None, None).await;
    assert!(p.text.contains("Shiny thing"));
    assert!(!p.text.contains("SECRET"), "{}", p.text);

    // An edit that doesn't mention private notes keeps them.
    let r = admin_post(
        String::new(),
        json!({ "id": id, "area": "App", "date": "2026-12-30", "new": ["Shiny thing"] }),
    )
    .await;
    assert_eq!(r.json()["entry"]["private"].as_array().unwrap().len(), 4);

    // Only private notes: saved, but never published or shown.
    let r = admin_post(
        String::new(),
        json!({ "area": "Website", "date": "2026-12-30",
            "private": [{ "category": "deploy", "text": "SECRET-deploy" }] }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let only = r.json()["entry"]["id"].as_i64().unwrap();
    let r = admin_post(format!("/{only}/publish"), json!({ "publish": true })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["error"], "nothing_public");

    // An id that doesn't exist is not found, whether publishing or unpublishing.
    for publish in [true, false] {
        let r = admin_post("/999999/publish".into(), json!({ "publish": publish })).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
        assert_eq!(r.json()["error"], "not_found");
    }

    // Markdown that renders to nothing is not a public entry either.
    let r = admin_post(
        String::new(),
        json!({ "area": "Website", "date": "2026-12-30", "format": "markdown", "new": ["---"] }),
    )
    .await;
    let blank = r.json()["entry"]["id"].as_i64().unwrap();
    let r = admin_post(format!("/{blank}/publish"), json!({ "publish": true })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Hidden even if something marked them published.
    sqlx::query("UPDATE changelog_entries SET published_at = now() WHERE id = ANY($1)")
        .bind(vec![only, blank])
        .execute(&pool)
        .await
        .unwrap();
    let p = api(&app, "GET", "/api/v1/changelog", None, None).await;
    assert_eq!(p.json()["entries"].as_array().unwrap().len(), 1);

    // Removing everything public takes the entry back to draft.
    let r = admin_post(
        String::new(),
        json!({ "id": id, "area": "App", "date": "2026-12-30", "new": [] }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json()["entry"]["published_at"].is_null());

    // The private log and the admin list are for admins only.
    for path in [
        "/api/v1/admin/changelog",
        "/api/v1/admin/changelog/private",
        "/api/v1/admin/changelog/private?format=markdown",
    ] {
        for who in [None, Some(modr.as_str())] {
            let r = api(&app, "GET", path, who, None).await;
            assert_ne!(r.status, StatusCode::OK, "{path}");
            assert!(!r.text.contains("SECRET"), "{path}");
        }
        let r = api(&app, "GET", path, Some(&boss), None).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert!(r.text.contains("SECRET"), "{path}");
        assert_eq!(r.headers["cache-control"], "private, no-store");
    }

    // Deleting an entry keeps its notes in the log.
    let r = admin_post(format!("/{only}/delete"), json!({ "confirm": "delete" })).await;
    assert_eq!(r.status, StatusCode::OK);
    let path = "/api/v1/admin/changelog/private";
    let log = api(&app, "GET", path, Some(&boss), None).await;
    assert!(log.text.contains("SECRET-deploy"));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn changelog_edit_keeps_unchanged_private_notes(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "cln@example.com", "clnboss").await;
    role(&pool, "clnboss", "admin").await;
    let path = "/api/v1/admin/changelog";
    let save = |id: Option<i64>, date: &str, notes: &[(&str, &str)]| {
        let notes: Vec<_> = notes
            .iter()
            .map(|(c, t)| json!({ "category": c, "text": t }))
            .collect();
        let body = json!({ "id": id, "area": "Website", "date": date, "private": notes });
        let (app, boss) = (app.clone(), boss.clone());
        async move {
            let r = api(&app, "POST", path, Some(&boss), Some(body)).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.text);
            r.json()["entry"]["id"].as_i64().unwrap()
        }
    };
    let rows = || async {
        sqlx::query_as::<_, (i64, String, String, String)>(
            "SELECT id, category, body, entry_date::text FROM changelog_private_items ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .unwrap()
    };

    // Two identical notes are two rows, and stay two.
    let first = [
        ("server", "Keep"),
        ("server", "Twice"),
        ("server", "Twice"),
        ("deploy", "Drop"),
        ("admin", "Recategorise"),
    ];
    let id = save(None, "2026-12-29", &first).await;
    let before = rows().await;
    let last = before.last().unwrap().0;

    // Saving the same notes again, even with a new date, exports nothing twice.
    save(Some(id), "2026-12-30", &first).await;
    let same = rows().await;
    assert!(same.iter().all(|r| r.3 == "2026-12-30"));
    let ids = |v: &[(i64, String, String, String)]| v.iter().map(|r| r.0).collect::<Vec<_>>();
    assert_eq!(ids(&same), ids(&before));
    let export = format!("{path}/private?format=markdown&after={last}");
    let r = api(&app, "GET", &export, Some(&boss), None).await;
    assert_eq!(r.json()["markdown"], "");

    // Only removed notes go and only new or changed ones are added.
    let next = [
        ("server", "Keep"),
        ("server", "Twice"),
        ("security", "Recategorise"),
        ("server", "Added"),
    ];
    save(Some(id), "2026-12-30", &next).await;
    let after = rows().await;
    assert_eq!(ids(&after[..2]), ids(&before[..2]));
    assert_eq!(after.len(), 4);
    let r = api(&app, "GET", &export, Some(&boss), None).await;
    let md = r.json()["markdown"].as_str().unwrap().to_owned();
    assert!(md.contains("[security] Recategorise") && md.contains("[server] Added"));
    assert!(!md.contains("Keep") && !md.contains("Twice"), "{md}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn changelog_export_waits_for_uncommitted_notes(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "cle@example.com", "cleboss").await;
    role(&pool, "cleboss", "admin").await;
    // Stalls a save after its note has an id but before it commits.
    for sql in [
        "CREATE FUNCTION stall_note() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN PERFORM pg_advisory_xact_lock(7); RETURN NEW; END $$",
        "CREATE TRIGGER stall AFTER INSERT ON changelog_private_items
         FOR EACH ROW WHEN (NEW.body = 'Slow') EXECUTE FUNCTION stall_note()",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let mut gate = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(7)")
        .execute(&mut *gate)
        .await
        .unwrap();
    let save = |note: &str| {
        let body = json!({ "area": "Website", "date": "2026-12-30",
            "private": [{ "category": "server", "text": note }] });
        let (app, boss) = (app.clone(), boss.clone());
        async move {
            let path = "/api/v1/admin/changelog";
            let r = api(&app, "POST", path, Some(&boss), Some(body)).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        }
    };
    let slow = tokio::spawn(save("Slow"));
    let stalled = "SELECT count(*) FROM pg_locks l JOIN pg_database d ON d.oid = l.database
         WHERE d.datname = current_database() AND l.locktype = 'advisory'
           AND l.objid = 7 AND NOT l.granted";
    let mut tries = 0;
    while sqlx::query_scalar::<_, i64>(stalled)
        .fetch_one(&mut *gate)
        .await
        .unwrap()
        == 0
    {
        tries += 1;
        assert!(tries < 500, "the save never reached its insert");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // Other saves aren't held up, and get a higher id that commits first.
    save("Fast").await;
    let export = tokio::spawn({
        let (app, boss) = (app.clone(), boss.clone());
        async move {
            let path = "/api/v1/admin/changelog/private?format=markdown&after=0";
            api(&app, "GET", path, Some(&boss), None).await.json()
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!export.is_finished(), "exported past an uncommitted note");
    gate.commit().await.unwrap();
    slow.await.unwrap();
    let md = export.await.unwrap()["markdown"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(md.contains("Slow") && md.contains("Fast"), "{md}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn changelog_drafts_publish_and_public(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "clb@example.com", "clboss").await;
    let modr = signup(&app, "clm@example.com", "clmod").await;
    role(&pool, "clboss", "admin").await;
    role(&pool, "clmod", "moderator").await;

    let entry = json!({ "area": "Website", "date": "2026-11-05", "new": ["- Admin console", ""], "changes": [], "fixes": ["Counts fixed"] });
    // moderators can't write the changelog
    let r = api(
        &app,
        "POST",
        "/api/v1/admin/changelog",
        Some(&modr),
        Some(entry.clone()),
    )
    .await;
    assert_ne!(r.status, StatusCode::OK);
    // bad input
    for bad in [
        json!({ "area": "Blog", "date": "2026-11-05", "new": ["x"] }),
        json!({ "area": "App", "date": "5 Nov", "new": ["x"] }),
        json!({ "area": "App", "date": "2026-11-05", "new": [" ", ""] }),
        json!({ "area": "App", "date": "2026-11-05", "new": ["Works like Xfire"] }),
    ] {
        let r = api(
            &app,
            "POST",
            "/api/v1/admin/changelog",
            Some(&boss),
            Some(bad.clone()),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let r = api(
        &app,
        "POST",
        "/api/v1/admin/changelog",
        Some(&boss),
        Some(entry),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json());
    let e = r.json()["entry"].clone();
    let id = e["id"].as_i64().unwrap();
    assert_eq!(e["new"], json!(["Admin console"]));
    assert!(e["published_at"].is_null());

    // drafts don't show publicly
    let p = api(&app, "GET", "/api/v1/changelog", None, None)
        .await
        .json();
    assert_eq!(p["entries"].as_array().unwrap().len(), 0);
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/changelog/{id}/publish"),
        Some(&boss),
        Some(json!({ "publish": true })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let p = api(&app, "GET", "/api/v1/changelog", None, None)
        .await
        .json();
    assert_eq!(p["entries"][0]["label"], "5 November 2026");
    assert_eq!(p["entries"][0]["fixes"], json!(["Counts fixed"]));

    // edit keeps it published
    let r = api(&app, "POST", "/api/v1/admin/changelog", Some(&boss), Some(json!({ "id": id, "area": "App", "date": "2026-11-05", "version": "0.9.1", "new": ["One"] }))).await;
    assert_eq!(r.status, StatusCode::OK);
    let l = api(&app, "GET", "/api/v1/admin/changelog", Some(&boss), None)
        .await
        .json();
    assert_eq!(l["total"], 1);
    assert_eq!(l["rows"][0]["version"], "0.9.1");
    assert!(!l["rows"][0]["published_at"].is_null());

    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/changelog/{id}/delete"),
        Some(&boss),
        Some(json!({ "confirm": "no" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/changelog/{id}/delete"),
        Some(&boss),
        Some(json!({ "confirm": "delete" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    for a in [
        "changelog.create",
        "changelog.edit",
        "changelog.publish",
        "changelog.delete",
    ] {
        assert_eq!(audits(&pool, a).await, 1, "{a}");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn download_links_are_checked_and_public(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "lnk@example.com", "lnkboss").await;
    role(&pool, "lnkboss", "admin").await;
    for v in ["http://x.example", "javascript:alert(1)", "https://a b"] {
        let r = api(
            &app,
            "POST",
            "/api/v1/admin/settings",
            Some(&boss),
            Some(json!({ "key": "link_discord", "value": v })),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{v}");
    }
    let r = api(
        &app,
        "POST",
        "/api/v1/admin/settings",
        Some(&boss),
        Some(json!({ "key": "link_discord", "value": "https://chat.example/invite" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.json()["links"].to_string().contains("chat.example"));
    let f = api(&app, "GET", "/api/v1/features", None, None)
        .await
        .json();
    assert_eq!(f["links"]["link_discord"], "https://chat.example/invite");
    assert!(f["links"].get("link_download").is_none());
    // empty puts the default back
    api(
        &app,
        "POST",
        "/api/v1/admin/settings",
        Some(&boss),
        Some(json!({ "key": "link_discord", "value": "" })),
    )
    .await;
    let f = api(&app, "GET", "/api/v1/features", None, None)
        .await
        .json();
    assert!(f["links"].get("link_discord").is_none());
    assert_eq!(audits(&pool, "site_setting").await, 2);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn user_delete_needs_typed_handle_and_spares_staff(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "udb@example.com", "udboss").await;
    let modr = signup(&app, "udm@example.com", "udmod").await;
    signup(&app, "udv@example.com", "udvictim").await;
    role(&pool, "udboss", "admin").await;
    role(&pool, "udmod", "moderator").await;
    let victim = uid(&pool, "udvictim").await;
    let path = format!("/api/v1/admin/users/{victim}/delete");

    let r = api(
        &app,
        "POST",
        &path,
        Some(&modr),
        Some(json!({ "confirm": "udvictim" })),
    )
    .await;
    assert_ne!(r.status, StatusCode::OK, "moderators can't delete");
    let r = api(
        &app,
        "POST",
        &path,
        Some(&boss),
        Some(json!({ "confirm": "udvictimx" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let me = uid(&pool, "udboss").await;
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{me}/delete"),
        Some(&boss),
        Some(json!({ "confirm": "udboss" })),
    )
    .await;
    assert_ne!(r.status, StatusCode::OK, "not yourself");
    let m = uid(&pool, "udmod").await;
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{m}/delete"),
        Some(&boss),
        Some(json!({ "confirm": "udmod" })),
    )
    .await;
    assert_ne!(r.status, StatusCode::OK, "not staff");

    let r = api(
        &app,
        "POST",
        &path,
        Some(&boss),
        Some(json!({ "confirm": "UDVICTIM" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json());
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE id = $1")
        .bind(victim)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert_eq!(audits(&pool, "user.delete").await, 1);

    // the user list pages
    let l = api(
        &app,
        "GET",
        "/api/v1/admin/users?q=&offset=0",
        Some(&boss),
        None,
    )
    .await
    .json();
    assert_eq!(l["total"], 2);
    assert_eq!(l["page_size"], 50);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn hours_check_compares_and_closes_stuck_sessions(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "hcb@example.com", "hcboss").await;
    signup(&app, "hcp@example.com", "hcplayer").await;
    let plain = signup(&app, "hcx@example.com", "hcplain").await;
    role(&pool, "hcboss", "moderator").await;
    let p = uid(&pool, "hcplayer").await;
    sqlx::query("INSERT INTO games (id, name, verified) VALUES ('wow', 'World of Warcraft', true) ON CONFLICT DO NOTHING")
        .execute(&pool)
        .await
        .unwrap();
    let sid = uuid::Uuid::new_v4();
    sqlx::query(
        "INSERT INTO sessions(id, user_id, game_id, started_at, ended_at, duration_s, source)
         VALUES ($1, $2, 'wow', now() - interval '3 hours', now() - interval '1 hour', 7200, 'tracked'),
                ($3, $2, 'wow', now() - interval '90 minutes', now() - interval '30 minutes', 3600, 'tracked')",
    )
    .bind(sid)
    .bind(p)
    .bind(uuid::Uuid::new_v4())
    .execute(&pool)
    .await
    .unwrap();
    // an open session whose app went quiet 10 minutes ago
    sqlx::query(
        "INSERT INTO presence(user_id, status, game_id, session_started_at, heartbeat_at)
         VALUES ($1, 'online', 'wow', now() - interval '40 minutes', now() - interval '10 minutes')",
    )
    .bind(p)
    .execute(&pool)
    .await
    .unwrap();

    let path = format!("/api/v1/admin/users/{p}/hours_check");
    let r = api(&app, "GET", &path, Some(&plain), None).await;
    assert_ne!(r.status, StatusCode::OK);
    let d = api(&app, "GET", &path, Some(&boss), None).await.json();
    assert_eq!(d["mismatches"], 0, "{d}");
    assert!(d["open_session"]["stuck"].as_bool().unwrap(), "{d}");
    let flags = d["sessions"].to_string();
    assert!(flags.contains("overlap"), "{flags}");

    // reasons are required
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{p}/open_session/close"),
        Some(&boss),
        Some(json!({ "reason": "", "keep": true })),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{p}/open_session/close"),
        Some(&boss),
        Some(json!({ "reason": "App crashed", "keep": true })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions WHERE user_id = $1")
        .bind(p)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 3, "kept up to the last heartbeat");
    let d = api(&app, "GET", &path, Some(&boss), None).await.json();
    assert!(d["open_session"].is_null());

    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{p}/sessions/{sid}/remove"),
        Some(&boss),
        Some(json!({ "reason": "Duplicate upload" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let why: serde_json::Value =
        sqlx::query_scalar("SELECT after FROM admin_audit WHERE action = 'hours.delete_session'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(why["reason"], "Duplicate upload");
    assert_eq!(audits(&pool, "hours.close_session").await, 1);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn health_is_admin_only(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "hb@example.com", "hlboss").await;
    let modr = signup(&app, "hm@example.com", "hlmod").await;
    role(&pool, "hlboss", "admin").await;
    role(&pool, "hlmod", "moderator").await;
    let r = api(&app, "GET", "/api/v1/admin/health", Some(&modr), None).await;
    assert_ne!(r.status, StatusCode::OK);
    let d = api(&app, "GET", "/api/v1/admin/health", Some(&boss), None)
        .await
        .json();
    assert!(d["version"].is_string(), "{d}");
    assert!(d["migration"]["version"].as_i64().unwrap() >= 54, "{d}");
    assert!(
        d["backups"].is_object() && d["email"]["live"].is_boolean(),
        "{d}"
    );
    // no job rows: the page must not be handed a made-up healthy job
    assert!(d["jobs"].as_array().unwrap().is_empty(), "{d}");
    assert!(
        d["errors"].is_null() || d["errors"].is_array(),
        "errors are missing or a real list, never a stand-in: {d}"
    );

    sqlx::query(
        "INSERT INTO job_runs(job, last_run_at, last_ok_at, detail) VALUES
         ('steam_sync', timestamptz '2026-10-01', timestamptz '2026-10-01', 'old import'),
         ('games_list', timestamptz '2026-10-01', timestamptz '2026-10-01', 'old list')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let d = api(&app, "GET", "/api/v1/admin/health", Some(&boss), None)
        .await
        .json();
    let jobs = d["jobs"].as_array().unwrap();
    let steam = jobs.iter().find(|j| j["job"] == "steam_sync").unwrap();
    let list = jobs.iter().find(|j| j["job"] == "games_list").unwrap();
    assert_eq!(steam["scheduled"], false, "{steam}");
    assert_eq!(
        steam["stale"], false,
        "an old import is not a missed schedule: {steam}"
    );
    assert_eq!(steam["failing"], false, "{steam}");
    assert_eq!(list["scheduled"], true, "{list}");
    assert_eq!(list["stale"], true, "{list}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn bulk_preview_reads_and_does_not_write(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "bpb@example.com", "bpboss").await;
    let modr = signup(&app, "bpm@example.com", "bpmod").await;
    role(&pool, "bpboss", "admin").await;
    role(&pool, "bpmod", "moderator").await;
    sqlx::query(
        "INSERT INTO games(id, name, verified) VALUES ('preview_game', 'Preview Game', true)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO game_status(game_id, lifecycle, note) VALUES ('preview_game', 'beta', 'still in beta')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let body = json!({
        "ids": ["preview_game", "missing_game", "preview_game"],
        "lifecycle": "ended",
        "note": "season over",
        "checked": true
    });
    let r = api(
        &app,
        "POST",
        "/api/v1/admin/bulk/preview",
        Some(&modr),
        Some(body.clone()),
    )
    .await;
    assert_ne!(
        r.status,
        StatusCode::OK,
        "moderators can't preview bulk changes"
    );
    let d = api(
        &app,
        "POST",
        "/api/v1/admin/bulk/preview",
        Some(&boss),
        Some(body),
    )
    .await
    .json();
    assert_eq!(d["lifecycle"], "ended");
    assert_eq!(
        d["rows"].as_array().unwrap().len(),
        2,
        "duplicates collapse: {d}"
    );
    assert_eq!(d["rows"][0]["found"], true);
    assert_eq!(d["rows"][0]["name"], "Preview Game");
    assert_eq!(d["rows"][0]["before"]["lifecycle"], "beta");
    assert_eq!(d["rows"][1]["id"], "missing_game");
    assert_eq!(d["rows"][1]["found"], false);
    assert_eq!(d["missing"], 1);
    let life: String =
        sqlx::query_scalar("SELECT lifecycle FROM game_status WHERE game_id = 'preview_game'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(life, "beta", "preview must not write");
    let audits_n: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_audit")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audits_n, 0);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn editor_sections_move_private_markers_to_private_log(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let boss = signup(&app, "cle@example.com", "cleditor").await;
    role(&pool, "cleditor", "admin").await;
    let save = |body: serde_json::Value| {
        let (app, boss) = (app.clone(), boss.clone());
        async move {
            api(
                &app,
                "POST",
                "/api/v1/admin/changelog",
                Some(&boss),
                Some(body),
            )
            .await
        }
    };

    // The admin editor: one Markdown block per section, as admin.js sends it.
    let r = save(
        json!({ "area": "Website", "date": "2026-12-30", "format": "markdown",
        "new": ["- Shiny thing
- Server: SECRET-server
- [Friends](https://playfraglink.com/friends) load faster"],
        "changes": ["1. [secrurity] SECRET-unknown
   - SECRET-child
2. Quicker thing"],
        "fixes": ["- [security] Rotate signing credentials SECRET-security
- Fixed a crash

### Internal
- SECRET-internal"],
        "private": [{ "category": "deploy", "text": "SECRET-existing" }] }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let e = r.json()["entry"].clone();
    let id = e["id"].as_i64().unwrap();
    assert_eq!(
        e["new"],
        json!(["- Shiny thing
- [Friends](https://playfraglink.com/friends) load faster"])
    );
    assert_eq!(e["changes"], json!(["2. Quicker thing"]));
    assert_eq!(e["fixes"], json!(["- Fixed a crash"]));
    let notes = e["private"].as_array().unwrap();
    let cat = |needle: &str| -> String {
        notes
            .iter()
            .find(|n| n["text"].as_str().unwrap().contains(needle))
            .unwrap_or_else(|| panic!("{needle} missing: {notes:?}"))["category"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(cat("SECRET-server"), "server");
    assert_eq!(cat("SECRET-unknown"), "uncategorised");
    assert_eq!(cat("SECRET-child"), "uncategorised");
    assert_eq!(cat("SECRET-security"), "security");
    assert_eq!(cat("SECRET-internal"), "uncategorised");

    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/changelog/{id}/publish"),
        Some(&boss),
        Some(json!({ "publish": true })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let p = api(&app, "GET", "/api/v1/changelog", None, None).await;
    assert!(p.text.contains("Fixed a crash"), "{}", p.text);
    assert!(!p.text.contains("SECRET"), "{}", p.text);

    // An edit through the legacy fields that sends no private notes keeps the existing ones.
    let before: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM changelog_private_items WHERE entry_id = $1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    let r = save(json!({ "id": id, "area": "Website", "date": "2026-12-30",
        "new": ["Plain public", "[admin] SECRET-legacy"],
        "changes": ["**HQ:** SECRET-hq"],
        "fixes": ["Plain fix"] }))
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let e = r.json()["entry"].clone();
    assert_eq!(e["new"], json!(["Plain public"]));
    assert_eq!(e["changes"], json!([]));
    assert_eq!(e["fixes"], json!(["Plain fix"]));
    let after: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM changelog_private_items WHERE entry_id = $1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(&after[..before.len()], &before[..]);
    assert_eq!(after.len(), before.len() + 2);

    // The public version label can't carry a private marker either.
    let r = save(
        json!({ "area": "App", "date": "2026-12-30", "version": "[security] SECRET-version",
        "fixes": ["Plain fix"] }),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // A section with only private bullets is saved privately and can't be published.
    let r = save(
        json!({ "area": "App", "date": "2026-12-30", "format": "markdown",
        "fixes": ["- [security] SECRET-only"] }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let only = r.json()["entry"]["id"].as_i64().unwrap();
    let r = api(
        &app,
        "POST",
        &format!("/api/v1/admin/changelog/{only}/publish"),
        Some(&boss),
        Some(json!({ "publish": true })),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // Rows stored earlier or written directly are filtered when published and when read.
    sqlx::query("UPDATE changelog_entries SET fixes = ARRAY['- [security] SECRET-old','- Old public'], content_format = NULL WHERE id = $1")
        .bind(only).execute(&pool).await.unwrap();
    sqlx::query("UPDATE changelog_entries SET published_at = now() WHERE id = $1")
        .bind(only)
        .execute(&pool)
        .await
        .unwrap();
    let p = api(&app, "GET", "/api/v1/changelog", None, None).await;
    assert!(p.text.contains("Old public"), "{}", p.text);
    assert!(!p.text.contains("SECRET"), "{}", p.text);

    // The editor's preview shows what the site would show.
    let pv = api(
        &app,
        "POST",
        "/api/v1/admin/markdown/preview",
        Some(&boss),
        Some(json!({ "kind": "changelog", "format": "markdown",
            "fixes": ["- [security] SECRET-preview
- Preview public"] })),
    )
    .await;
    assert_eq!(pv.status, StatusCode::OK, "{}", pv.text);
    assert!(pv.text.contains("Preview public"), "{}", pv.text);
    assert!(!pv.text.contains("SECRET"), "{}", pv.text);

    // Legacy plain text removes line breaks and shortens long items; check before that.
    let r = save(json!({ "area": "Website", "date": "2026-12-30",
        "fixes": [
            (["Public first", "Server: SECRET-second-line"].join("\n")),
            format!("{} [security]", "Later detail ".repeat(30))
        ] }))
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let e = r.json()["entry"].clone();
    assert_eq!(e["fixes"], json!(["Public first"]));
    let private = e["private"].to_string();
    assert!(private.contains("SECRET-second-line"), "{private}");
    assert!(private.contains("[security]"), "{private}");

    // Markdown blocks render together: a private heading covers the following blocks.
    let r = save(
        json!({ "area": "App", "date": "2026-12-30", "format": "markdown",
        "new": ["### Security", "- SECRET-next-block", "### Features", "- Public block"],
        "fixes": ["- Public API item"],
        "items": [{ "category": "fix",
            "text": (["Public categorised", "Server: SECRET-categorised"].join("\n")) }] }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let e = r.json()["entry"].clone();
    assert!(!e["new"].to_string().contains("SECRET"), "{e}");
    assert!(e["new"].to_string().contains("Public block"), "{e}");
    assert!(!e["fixes"].to_string().contains("SECRET"), "{e}");
    assert!(
        e["private"].to_string().contains("SECRET-next-block"),
        "{e}"
    );
    assert!(
        e["private"].to_string().contains("SECRET-categorised"),
        "{e}"
    );

    let id = e["id"].as_i64().unwrap();
    sqlx::query("UPDATE changelog_entries SET new_items = ARRAY['### Security','- SECRET-stored-block','### Features','- Public stored'], version = '[security] SECRET-stored-version', published_at = now() WHERE id = $1")
        .bind(id).execute(&pool).await.unwrap();
    let p = api(&app, "GET", "/api/v1/changelog", None, None).await;
    assert!(p.text.contains("Public stored"), "{}", p.text);
    assert!(!p.text.contains("SECRET"), "{}", p.text);

    // Copying for Discord uses the filtered source returned by the preview.
    assert!(pv.json()["fixes"].is_array(), "{}", pv.text);
    assert_eq!(pv.json()["fixes"], json!(["- Preview public"]));
}
