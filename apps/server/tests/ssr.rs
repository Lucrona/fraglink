//! Content written into the website's HTML for search engines, the games sitemap and the
//! beta-only preview strip.
mod common;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use common::*;
use fraglink_server::ssr::{BETA_CLOSE, BETA_OPEN};
use sqlx::PgPool;

const HEAD: &str =
    "<!doctype html><html><head>\n<!--seo--><title>Site</title><!--/seo-->\n</head><body>";

/// A router over a fresh app state (so nothing is cached from before a database change)
/// and stand-ins for the built pages.
fn app(pool: &PgPool, tag: &str, min_players: usize) -> Router {
    let dir = std::env::temp_dir().join(format!("fraglink-ssr-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let strip = format!("{BETA_OPEN}\n<div class=\"preview-flag\">Strip</div>\n{BETA_CLOSE}\n");
    for (file, body) in [
        ("u.html", "<div id=\"profile\">skeleton</div>"),
        ("games.html", "<div data-list>skeleton</div>"),
        (
            "games-one.html",
            "<div class=\"wrap\" data-game-root>skeleton</div>",
        ),
        ("404.html", "Not found"),
    ] {
        std::fs::write(dir.join(file), format!("{HEAD}{strip}{body}</body></html>")).unwrap();
    }
    fraglink_server::router(state_with(pool.clone(), |c| {
        c.site_dir = dir;
        c.game_stats_min_players = min_players;
    }))
}

async fn get(app: &Router, path: &str, host: &str) -> Resp {
    let req = Request::builder()
        .uri(path)
        .header(header::HOST, host)
        .body(Body::empty())
        .unwrap();
    send(app, req).await
}

async fn run(pool: &PgPool, sql: &'static str) {
    sqlx::query(sql).execute(pool).await.unwrap();
}

/// The server-rendered block, or "" when the page has none.
fn block(r: &Resp) -> &str {
    match (r.text.find("<!--ssr-->"), r.text.find("<!--/ssr-->")) {
        (Some(a), Some(z)) => &r.text[a..z],
        _ => "",
    }
}

/// `ssruser`, public, with 2 h of an ordinary game, 10 h of an 18+ one and 1 h of one
/// they hid.
async fn seed(pool: &PgPool) {
    let app = app(pool, "seed", 5);
    signup(&app, "ssr@example.com", "ssruser").await;
    run(
        pool,
        "UPDATE users SET public_profile = true, display_name = 'Sam Sample', created_at = '2024-03-05T12:00:00Z'
         WHERE handle = 'ssruser'",
    )
    .await;
    run(
        pool,
        "INSERT INTO games (id, name, verified) VALUES
           ('ssr_quest', 'Ssr Quest', true), ('adult_quest', 'Velvet Secret', true),
           ('hidden_quest', 'Quiet Corner', true)",
    )
    .await;
    run(
        pool,
        "INSERT INTO sessions (id, user_id, game_id, started_at, ended_at, duration_s)
         SELECT gen_random_uuid(), u.id, g.id, now() - interval '12 hours', now() - interval '1 hour', g.s
         FROM users u, (VALUES ('ssr_quest', 7200), ('adult_quest', 36000), ('hidden_quest', 3600)) AS g(id, s)
         WHERE u.handle = 'ssruser'",
    )
    .await;
    run(
        pool,
        "INSERT INTO game_flags (game_id, adult_override) VALUES ('adult_quest', 'yes')",
    )
    .await;
    run(
        pool,
        "INSERT INTO hidden_games (user_id, game_id) SELECT id, 'hidden_quest' FROM users WHERE handle = 'ssruser'",
    )
    .await;
}

const PRIVATE_BITS: &[&str] = &["Sam Sample", "Ssr Quest", "2 hours", "12 hours", "2024"];

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn public_profile_html_says_what_the_public_api_says(pool: PgPool) {
    seed(&pool).await;
    let app = app(&pool, "profile", 5);
    let r = get(&app, "/u/ssruser", "playfraglink.com").await;
    assert_eq!(r.status, StatusCode::OK);
    let b = block(&r);
    assert!(b.contains("<h1>Sam Sample (@ssruser)</h1>"), "{b}");
    assert!(
        b.contains("<time datetime=\"2024-03-05\">5 March 2024</time>"),
        "{b}"
    );
    // 18+ hours count in the total without the game being named; hidden games don't count
    assert!(b.contains("<dd>12 hours</dd>"), "{b}");
    assert!(b.contains("\">Ssr Quest</a>: 2 hours</li>"), "{b}");
    for secret in ["Velvet", "adult", "Quiet", "hidden_quest"] {
        assert!(!r.text.contains(secret), "{secret}: {}", r.text);
    }
    assert!(r.text.contains("skeleton</div>"));
    assert!(r.text.contains("name=\"twitter:title\""));

    let api = api(&app, "GET", "/api/v1/users/ssruser/profile", None, None)
        .await
        .json();
    assert_eq!(api["overall"]["total_min"], 720, "{api}");

    // sub-pages stay as they were
    let r = get(&app, "/u/ssruser/games", "playfraglink.com").await;
    assert_eq!(block(&r), "");

    // an old name resolves to the current one
    run(
        &pool,
        "INSERT INTO handle_redirects (old_handle, user_id) SELECT 'oldname', id FROM users WHERE handle = 'ssruser'",
    )
    .await;
    let r = get(&app, "/u/oldname", "playfraglink.com").await;
    assert!(block(&r).contains("(@ssruser)"), "{}", r.text);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn nothing_is_written_for_profiles_that_are_not_public(pool: PgPool) {
    seed(&pool).await;
    for (i, (on, off)) in [
        (
            "UPDATE users SET public_profile = false",
            "UPDATE users SET public_profile = true",
        ),
        (
            "UPDATE users SET is_test = true",
            "UPDATE users SET is_test = false",
        ),
        (
            "UPDATE users SET deleted_at = now()",
            "UPDATE users SET deleted_at = NULL",
        ),
        (
            "UPDATE users SET banned_at = now()",
            "UPDATE users SET banned_at = NULL",
        ),
        (
            "UPDATE users SET suspended_at = now()",
            "UPDATE users SET suspended_at = NULL",
        ),
        (
            "UPDATE users SET delete_after = now() + interval '7 days'",
            "UPDATE users SET delete_after = NULL",
        ),
        (
            "UPDATE users SET age_review_at = now()",
            "UPDATE users SET age_review_at = NULL",
        ),
        (
            "INSERT INTO site_settings (key, enabled) VALUES ('public_profiles', false)",
            "DELETE FROM site_settings WHERE key = 'public_profiles'",
        ),
        (
            "INSERT INTO site_settings (key, enabled) VALUES ('maintenance', true)",
            "DELETE FROM site_settings WHERE key = 'maintenance'",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        run(&pool, on).await;
        let r = get(
            &app(&pool, &format!("closed{i}"), 5),
            "/u/ssruser",
            "playfraglink.com",
        )
        .await;
        assert_eq!(block(&r), "", "{on}");
        // In maintenance the title and description still name a public profile, as before
        // this change; only the body content is left out.
        if on.contains("'maintenance'") {
            run(&pool, off).await;
            continue;
        }
        for bit in PRIVATE_BITS {
            assert!(!r.text.contains(bit), "{on}: {bit}: {}", r.text);
        }
        run(&pool, off).await;
    }

    // games switched off: the name and member date, no hours or games
    run(&pool, "UPDATE users SET privacy = '{\"games\": false}'").await;
    let r = get(&app(&pool, "nogames", 5), "/u/ssruser", "playfraglink.com").await;
    let b = block(&r);
    assert!(b.contains("Sam Sample") && b.contains("2024"), "{b}");
    assert!(
        !b.contains("hours") && !b.contains("Quest") && !b.contains("/games/"),
        "{b}"
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn typed_names_are_escaped(pool: PgPool) {
    seed(&pool).await;
    run(
        &pool,
        "UPDATE users SET display_name = '<b a=\"1\">&{{x}}<!--/ssr-->'",
    )
    .await;
    run(
        &pool,
        "UPDATE games SET name = 'Q <i>\"&{{y}}' WHERE id = 'ssr_quest'",
    )
    .await;
    let app = app(&pool, "esc", 1);
    let name = "&lt;b a=&quot;1&quot;&gt;&amp;&#123;&#123;x&#125;&#125;&lt;!--/ssr--&gt;";
    let game = "Q &lt;i&gt;&quot;&amp;&#123;&#123;y&#125;&#125;";
    let r = get(&app, "/u/ssruser", "playfraglink.com").await;
    assert!(r.text.contains(name) && r.text.contains(game), "{}", r.text);
    assert!(
        !r.text.contains("<b a") && !r.text.contains("{{"),
        "{}",
        r.text
    );
    assert_eq!(r.text.matches("<!--/ssr-->").count(), 1);
    for path in ["/games", "/games/q-i-y"] {
        let r = get(&app, path, "playfraglink.com").await;
        assert!(r.text.contains(game), "{path}: {}", r.text);
        assert!(!r.text.contains("<i>") && !r.text.contains("{{"), "{path}");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn games_list_page_and_sitemap(pool: PgPool) {
    seed(&pool).await;
    let app = app(&pool, "games", 1);

    let r = get(&app, "/games", "playfraglink.com").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-cache");
    let b = block(&r);
    let total = api(&app, "GET", "/api/v1/games/count", None, None)
        .await
        .json()["total"]
        .as_i64()
        .unwrap();
    assert!(
        b.contains(&format!(
            "<p>{} supported games</p>",
            fraglink_server::hours::group(total)
        )),
        "{b}"
    );
    assert_eq!(b.matches("<li>").count(), 18, "{b}");
    // most played over the past week comes first
    assert!(
        b.contains("<ul><li><a href=\"/games/ssr-quest\">Ssr Quest</a></li>"),
        "{b}"
    );
    assert!(!r.text.contains("Velvet"), "{}", r.text);

    let r = get(&app, "/games/ssr-quest", "playfraglink.com").await;
    let b = block(&r);
    assert!(b.contains("<h1>Ssr Quest</h1>"), "{}", r.text);
    assert!(
        b.contains("<dt>Community total on Fraglink</dt><dd>2 hours</dd>"),
        "{b}"
    );
    assert!(
        b.contains("<dt>Players in the past 7 days</dt><dd>1</dd>"),
        "{b}"
    );
    assert!(!r.text.contains("ssruser"), "{}", r.text);
    assert!(r.text.contains("name=\"twitter:image\""));

    let r = get(&app, "/sitemap.xml", "playfraglink.com").await;
    assert!(
        r.text
            .contains("<loc>https://playfraglink.com/sitemaps/games.xml</loc>"),
        "{}",
        r.text
    );
    let r = get(&app, "/sitemaps/games.xml", "playfraglink.com").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers[header::CACHE_CONTROL], "public, max-age=3600");
    assert!(r
        .text
        .contains("<url><loc>https://playfraglink.com/games/ssr-quest</loc></url>"));
    assert!(!r.text.contains("/games/velvet-secret<") && !r.text.contains("/games/adult-quest<"));
    assert_eq!(r.text.matches("<url>").count() as i64, total);
    for missing in ["games-1.xml", "games-0.xml", "gamesx.xml"] {
        let r = get(&app, &format!("/sitemaps/{missing}"), "playfraglink.com").await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{missing}");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn game_pages_keep_the_public_thresholds_and_the_unnamed_shell(pool: PgPool) {
    seed(&pool).await;
    let app = app(&pool, "thresholds", 5);
    // one player, five needed: the name only
    let r = get(&app, "/games/ssr-quest", "playfraglink.com").await;
    assert!(block(&r).contains("<h1>Ssr Quest</h1>"), "{}", r.text);
    assert!(!block(&r).contains("<dl>"), "{}", r.text);
    // 18+: exactly the shell, whatever the slug
    for path in ["/games/adult-quest", "/games/velvet-secret"] {
        let r = get(&app, path, "playfraglink.com").await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert_eq!(r.headers["x-robots-tag"], "noindex");
        assert_eq!(
            r.text,
            "<!doctype html><html><head>\n<title>Game · Fraglink</title><meta name=\"robots\" content=\"noindex\">\n</head><body>\n<div class=\"wrap\" data-game-root>skeleton</div></body></html>"
        );
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn the_preview_strip_is_sent_to_beta_only(pool: PgPool) {
    seed(&pool).await;
    let app = app(&pool, "strip", 5);
    for path in [
        "/u/ssruser",
        "/u/nobodyhere",
        "/u/ssruser/not-a-page",
        "/games",
        "/games/ssr-quest",
        "/games/adult-quest",
        "/games/no-such-game",
    ] {
        for host in ["playfraglink.com", "www.playfraglink.com"] {
            let r = get(&app, path, host).await;
            assert!(
                !r.text.contains("preview-flag") && !r.text.contains("{{"),
                "{path} {host}: {}",
                r.text
            );
        }
        let r = get(&app, path, "beta.playfraglink.com").await;
        assert!(
            r.text.contains("preview-flag") && !r.text.contains("{{"),
            "{path}: {}",
            r.text
        );
    }
}
