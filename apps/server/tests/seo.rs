mod common;
use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;

const PAGE: &str = "<!doctype html><html><head>\n<!--seo--><title>Profile · Fraglink</title>\n<meta name=\"robots\" content=\"noindex\"><!--/seo-->\n</head><body>x</body></html>";

fn app_with_site(pool: PgPool, tag: &str) -> axum::Router {
    let dir = std::env::temp_dir().join(format!("fraglink-seo-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("u.html"), PAGE).unwrap();
    std::fs::write(dir.join("404.html"), "Not found").unwrap();
    fraglink_server::router(state_with(pool, |c| c.site_dir = dir))
}

async fn set(pool: &PgPool, sql: &'static str) {
    sqlx::query(sql).execute(pool).await.unwrap();
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn banner_preload_never_says_more_than_the_public_profile(pool: PgPool) {
    let app = app_with_site(pool.clone(), "banner");
    signup(&app, "banner@example.com", "banneruser").await;
    set(
        &pool,
        "UPDATE users SET public_profile = true WHERE handle = 'banneruser'",
    )
    .await;
    set(
        &pool,
        "INSERT INTO games (id, name, verified) VALUES ('top quest', 'Top Quest', true), ('next_quest', 'Next Quest', true)",
    )
    .await;
    set(
        &pool,
        "INSERT INTO sessions (id, user_id, game_id, started_at, ended_at, duration_s)
         SELECT gen_random_uuid(), u.id, g.id, now() - interval '5 hours', now() - interval '1 hour', g.s
         FROM users u, (VALUES ('top quest', 7200), ('next_quest', 3600)) AS g(id, s)
         WHERE u.handle = 'banneruser'",
    )
    .await;
    const TOP: &str = "rel=\"preload\" as=\"image\" href=\"/api/v1/game-art/top%20quest.jpg\"";
    const NEXT: &str = "/api/v1/game-art/next_quest.jpg";
    const HERO: &str = "rel=\"preload\" as=\"image\" href=\"/assets/hero-fraglink.webp\"";

    for path in ["/u/banneruser", "/u/banneruser/games"] {
        let r = page(&app, path, None).await;
        assert!(r.text.contains(TOP), "{path}: {}", r.text);
        // the loading skeleton paints the same picture
        assert!(
            r.text.contains("url(\"/api/v1/game-art/top%20quest.jpg\")"),
            "{}",
            r.text
        );
    }
    // these views have no banner
    for path in ["/u/banneruser/milestones", "/u/banneruser/wow"] {
        let r = page(&app, path, None).await;
        assert!(!r.text.contains("preload"), "{path}: {}", r.text);
    }
    // a hidden game is never named
    set(
        &pool,
        "INSERT INTO hidden_games (user_id, game_id) SELECT id, 'top quest' FROM users WHERE handle = 'banneruser'",
    )
    .await;
    let r = page(&app, "/u/banneruser", None).await;
    assert!(r.text.contains(NEXT) && !r.text.contains("top%20quest"));
    // games switched off: the default picture
    set(
        &pool,
        "UPDATE users SET privacy = '{\"games\": false}' WHERE handle = 'banneruser'",
    )
    .await;
    let r = page(&app, "/u/banneruser", None).await;
    assert!(r.text.contains(HERO) && !r.text.contains("game-art"));
    // private profile: nothing at all
    set(
        &pool,
        "UPDATE users SET privacy = '{}', public_profile = false WHERE handle = 'banneruser'",
    )
    .await;
    let r = page(&app, "/u/banneruser", None).await;
    assert!(
        !r.text.contains("preload") && !r.text.contains("quest"),
        "{}",
        r.text
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn only_public_adult_or_opted_in_profiles_are_indexed(pool: PgPool) {
    let app = app_with_site(pool.clone(), "idx");
    for h in [
        "pubadult",
        "privadult",
        "minorpub",
        "minorpriv",
        "testacct",
        "leaving",
        "review",
    ] {
        signup(&app, &format!("{h}@example.com"), h).await;
    }
    set(&pool, "UPDATE users SET public_profile = true WHERE handle IN ('pubadult','minorpub','testacct','leaving','review')").await;
    set(
        &pool,
        "UPDATE users SET public_profile = false WHERE handle IN ('privadult','minorpriv')",
    )
    .await;
    set(
        &pool,
        "UPDATE users SET is_minor = true WHERE handle IN ('minorpub','minorpriv')",
    )
    .await;
    set(
        &pool,
        "UPDATE users SET is_test = true WHERE handle = 'testacct'",
    )
    .await;
    set(
        &pool,
        "UPDATE users SET delete_after = now() + interval '7 days' WHERE handle = 'leaving'",
    )
    .await;
    set(
        &pool,
        "UPDATE users SET age_review_at = now() WHERE handle = 'review'",
    )
    .await;

    // public adult: indexable, canonical on the production host, preview tags
    let r = page(&app, "/u/PubAdult?tab=games", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.headers.get("x-robots-tag").is_none());
    assert!(!r.text.contains("noindex"), "{}", r.text);
    assert!(r
        .text
        .contains("<link rel=\"canonical\" href=\"https://playfraglink.com/u/pubadult\">"));
    assert!(r.text.contains("og:title") && r.text.contains("(@pubadult)"));
    assert!(r.text.ends_with("<body>x</body></html>"));
    // an under-18 who switched to public themselves (opted in): indexable too
    let r = page(&app, "/u/minorpub", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.headers.get("x-robots-tag").is_none());
    // private (adult or minor) and under age review: page works, but noindex and no name in the tags
    for h in ["privadult", "minorpriv", "review"] {
        let r = page(&app, &format!("/u/{h}"), None).await;
        assert_eq!(r.status, StatusCode::OK, "{h}");
        assert_eq!(r.headers["x-robots-tag"], "noindex", "{h}");
        assert!(
            r.text
                .contains("<meta name=\"robots\" content=\"noindex\">"),
            "{h}"
        );
        assert!(!r.text.contains(h) && !r.text.contains("canonical"), "{h}");
    }
    // test accounts and leaving accounts look exactly like a name nobody has
    let unknown = page(&app, "/u/nobodyhere", None).await;
    for h in ["testacct", "leaving", "nobodyhere"] {
        let r = page(&app, &format!("/u/{h}"), None).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{h}");
        assert_eq!(r.headers["x-robots-tag"], "noindex", "{h}");
        assert_eq!(r.text, unknown.text, "{h}");
    }

    // sitemap: index -> pages + one profiles file; only the two indexable profiles
    let r = page(&app, "/sitemap.xml", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.headers["content-type"]
        .to_str()
        .unwrap()
        .starts_with("application/xml"));
    assert!(r
        .text
        .contains("<loc>https://playfraglink.com/sitemaps/pages.xml</loc>"));
    assert!(r
        .text
        .contains("<loc>https://playfraglink.com/sitemaps/profiles-1.xml</loc>"));
    assert!(!r.text.contains("profiles-2.xml"));
    let r = page(&app, "/sitemaps/pages.xml", None).await;
    for p in ["/", "/download", "/privacy", "/terms"] {
        assert!(
            r.text
                .contains(&format!("<loc>https://playfraglink.com{p}</loc>")),
            "{p}"
        );
    }
    let r = page(&app, "/sitemaps/profiles-1.xml", None).await;
    assert_eq!(r.text.matches("<url>").count(), 2, "{}", r.text);
    assert!(r.text.contains("/u/pubadult<") && r.text.contains("/u/minorpub<"));
    assert_eq!(
        page(&app, "/sitemaps/profiles-2.xml", None).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        page(&app, "/sitemaps/profiles-0.xml", None).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn profile_subpages_are_allowlisted(pool: PgPool) {
    let app = app_with_site(pool.clone(), "sub");
    signup(&app, "sub@example.com", "subuser").await;
    set(
        &pool,
        "UPDATE users SET public_profile = true WHERE handle = 'subuser'",
    )
    .await;
    for path in [
        "/u/subuser/games",
        "/u/subuser/activity",
        "/u/subuser/friends",
        "/u/subuser/media",
        "/u/subuser/milestones",
        "/u/subuser/wow",
    ] {
        let r = page(&app, path, None).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
    }
    let missing = page(&app, "/u/subuser/not-a-page", None).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn sitemap_pages_profiles_in_files_of_5000(pool: PgPool) {
    let app = app_with_site(pool.clone(), "pg");
    signup(&app, "seed@example.com", "seeduser").await;
    // 5001 public profiles straight in the database (signing up 5000 accounts would be slow)
    sqlx::query(
        "INSERT INTO users(id, email, handle, display_name, password_hash, public_profile)
         SELECT gen_random_uuid(), 'bulk' || g || '@example.com', 'bulk' || g, 'Bulk ' || g, 'x', true
           FROM generate_series(1, 5000) g",
    )
    .execute(&pool)
    .await
    .unwrap();
    set(
        &pool,
        "UPDATE users SET public_profile = true WHERE handle = 'seeduser'",
    )
    .await;
    let r = page(&app, "/sitemap.xml", None).await;
    assert!(
        r.text.contains("profiles-2.xml") && !r.text.contains("profiles-3.xml"),
        "{}",
        r.text
    );
    let a = page(&app, "/sitemaps/profiles-1.xml", None).await;
    let b = page(&app, "/sitemaps/profiles-2.xml", None).await;
    assert_eq!(a.text.matches("<url>").count(), 5000);
    assert_eq!(b.text.matches("<url>").count(), 1);
}
