//! Search engines: the sitemap (an index plus paged files) and the profile page HTML with
//! per-profile robots, canonical and preview tags, and (for indexable profiles) the
//! content a signed-out visitor sees (see [`crate::ssr`]).
//!
//! Only profiles that are public (adults, or under-18s who switched their profile to public
//! themselves), not test accounts, not banned, deleted, leaving or under age review, are ever
//! indexable, and only while Admin > Public profiles is on. Everything else gets `noindex`.
//! Test, unknown, deleted and leaving accounts answer 404 exactly like an unknown name, so the
//! page never tells anyone a hidden account exists.

use crate::ssr::esc;
use crate::AppState;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde_json::Value;

/// Profiles per sitemap file (the protocol allows 50,000).
pub const PROFILES_PER_FILE: i64 = 5000;
/// Games per sitemap file (the protocol's limit).
pub const GAMES_PER_FILE: usize = 50_000;
/// The public pages in the sitemap (path on the canonical site).
pub const PAGES: &[&str] = &[
    "/",
    "/download",
    "/news",
    "/privacy",
    "/terms",
    "/faq",
    "/games",
    "/changelog",
    "/contact",
    "/status",
    "/media",
];
/// SQL condition (on `users u`) for a profile search engines may index (a macro so the
/// queries stay `&'static str`).
macro_rules! indexable {
    () => {
        "u.public_profile AND NOT u.is_test AND u.deleted_at IS NULL AND u.banned_at IS NULL AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now()))
         AND u.delete_after IS NULL AND u.age_review_at IS NULL"
    };
}
pub(crate) use indexable;
const SEO_START: &str = "<!--seo-->";
const SEO_END: &str = "<!--/seo-->";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/sitemap.xml", get(index))
        .route("/sitemaps/{file}", get(file))
        .route("/u/{*rest}", get(profile_page))
}

fn enc(h: &str) -> String {
    url::form_urlencoded::byte_serialize(h.as_bytes()).collect()
}

fn base(st: &AppState) -> &str {
    st.cfg.canonical_url.trim_end_matches('/')
}

fn xml(body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/xml; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

async fn profile_count(st: &AppState) -> Result<i64, crate::error::AppError> {
    if !crate::features::on(st, "public_profiles").await {
        return Ok(0);
    }
    Ok(
        sqlx::query_scalar(concat!("SELECT count(*) FROM users u WHERE ", indexable!()))
            .fetch_one(&st.db)
            .await?,
    )
}

/// Slugs of the game pages search engines may index: the public Games list (no 18+).
async fn game_slugs(st: &AppState) -> Result<Vec<String>, crate::error::AppError> {
    let rows = crate::game_history::public_rows(st).await?;
    // asked fresh, as the list may have been built before a game was flagged
    let adult = crate::game_flags::adult_ids(st).await?;
    Ok(rows
        .iter()
        .filter(|g| !adult.contains(&g.id))
        .map(|g| g.slug.clone())
        .collect())
}

/// The names of the games sitemap files for `n` games.
fn game_files(n: usize) -> Vec<String> {
    match n {
        0 => vec![],
        n if n <= GAMES_PER_FILE => vec!["games.xml".into()],
        n => (1..=n.div_ceil(GAMES_PER_FILE))
            .map(|i| format!("games-{i}.xml"))
            .collect(),
    }
}

async fn index(State(st): State<AppState>) -> Result<Response, crate::error::AppError> {
    let n = profile_count(&st).await?;
    let files = (n + PROFILES_PER_FILE - 1) / PROFILES_PER_FILE;
    let b = base(&st);
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n");
    s += &format!("<sitemap><loc>{b}/sitemaps/pages.xml</loc></sitemap>\n");
    for f in game_files(game_slugs(&st).await?.len()) {
        s += &format!("<sitemap><loc>{b}/sitemaps/{f}</loc></sitemap>\n");
    }
    for i in 1..=files {
        s += &format!("<sitemap><loc>{b}/sitemaps/profiles-{i}.xml</loc></sitemap>\n");
    }
    s += "</sitemapindex>\n";
    Ok(xml(s))
}

async fn file(
    State(st): State<AppState>,
    Path(file): Path<String>,
) -> Result<Response, crate::error::AppError> {
    let b = base(&st);
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n";
    if file == "pages.xml" {
        let mut s = String::from(head);
        for p in PAGES {
            s += &format!("<url><loc>{b}{p}</loc></url>\n");
        }
        return Ok(xml(s + "</urlset>\n"));
    }
    if file.starts_with("games") {
        let slugs = game_slugs(&st).await?;
        let Some(i) = game_files(slugs.len()).iter().position(|f| *f == file) else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        let mut s = String::from(head);
        for slug in slugs.iter().skip(i * GAMES_PER_FILE).take(GAMES_PER_FILE) {
            s += &format!(
                "<url><loc>{b}/games/{}</loc></url>\n",
                esc(&crate::ssr::segment(slug))
            );
        }
        return Ok(xml(s + "</urlset>\n"));
    }
    let page = file
        .strip_prefix("profiles-")
        .and_then(|r| r.strip_suffix(".xml"))
        .and_then(|n| n.parse::<i64>().ok())
        .filter(|n| *n >= 1);
    let total = profile_count(&st).await?;
    let Some(page) = page.filter(|p| (*p - 1) * PROFILES_PER_FILE < total) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let handles: Vec<String> = sqlx::query_scalar(concat!(
        "SELECT u.handle FROM users u WHERE ",
        indexable!(),
        " ORDER BY u.created_at, u.id LIMIT $1 OFFSET $2"
    ))
    .bind(PROFILES_PER_FILE)
    .bind((page - 1) * PROFILES_PER_FILE)
    .fetch_all(&st.db)
    .await?;
    let mut s = String::from(head);
    for h in handles {
        s += &format!("<url><loc>{b}/u/{}</loc></url>\n", esc(&enc(&h)));
    }
    Ok(xml(s + "</urlset>\n"))
}

/// What a signed-out visitor (or a crawler) may learn about `/u/<name>`.
pub enum ProfileSeo {
    /// unknown, test, deleted, banned or leaving: same as a name nobody has
    Missing,
    /// exists but not indexable (private, under age review, public profiles off)
    NoIndex,
    Index {
        handle: String,
        display_name: String,
    },
}

pub async fn profile_seo(st: &AppState, name: &str) -> Result<ProfileSeo, crate::error::AppError> {
    let h = name.trim().trim_start_matches('@');
    if h.is_empty() || h.len() > 64 {
        return Ok(ProfileSeo::Missing);
    }
    let row: Option<(String, String, bool, bool)> = sqlx::query_as(concat!(
        "SELECT u.handle, u.display_name, u.is_test OR u.delete_after IS NOT NULL, ",
        indexable!(),
        " FROM users u
          WHERE (lower(u.handle) = lower($1)
                 OR u.id = (SELECT user_id FROM handle_redirects WHERE old_handle = lower($1)))
            AND u.deleted_at IS NULL AND u.banned_at IS NULL AND NOT (u.suspended_at IS NOT NULL AND (u.suspended_until IS NULL OR u.suspended_until > now()))
          ORDER BY lower(u.handle) = lower($1) DESC LIMIT 1"
    ))
    .bind(h)
    .fetch_optional(&st.db)
    .await?;
    Ok(match row {
        None | Some((_, _, true, _)) => ProfileSeo::Missing,
        Some((handle, display_name, false, true))
            if crate::features::on(st, "public_profiles").await =>
        {
            ProfileSeo::Index {
                handle,
                display_name,
            }
        }
        Some(_) => ProfileSeo::NoIndex,
    })
}

/// The tags that replace the page's `<!--seo-->…<!--/seo-->` block.
pub fn profile_head(base: &str, seo: &ProfileSeo) -> String {
    match seo {
        ProfileSeo::Index {
            handle,
            display_name,
        } => {
            let url = format!("{base}/u/{}", enc(handle));
            let title = format!("{display_name} (@{handle}) · Fraglink");
            let desc = format!(
                "{display_name}'s gaming profile on Fraglink: games, hours played and recent activity."
            );
            format!(
                "<title>{t}</title>\n<meta name=\"description\" content=\"{d}\">\n<link rel=\"canonical\" href=\"{u}\">\n\
                 <meta property=\"og:type\" content=\"profile\">\n<meta property=\"og:site_name\" content=\"Fraglink\">\n\
                 <meta property=\"og:title\" content=\"{t}\">\n<meta property=\"og:description\" content=\"{d}\">\n\
                 <meta property=\"og:url\" content=\"{u}\">\n<meta property=\"og:image\" content=\"{base}/assets/og-card.png\">\n\
                 <meta property=\"og:image:width\" content=\"1200\">\n<meta property=\"og:image:height\" content=\"630\">\n<meta property=\"og:image:alt\" content=\"{alt}\">\n\
                 {tw}",
                t = esc(&title),
                d = esc(&desc),
                u = esc(&url),
                alt = crate::ssr::OG_ALT,
                tw = crate::ssr::twitter(&title, &desc, &format!("{base}/assets/og-card.png")),
            )
        }
        _ => {
            let (title, desc) = (
                "Profile · Fraglink",
                "Time well played. Fraglink is a lightweight gaming tracker for Windows.",
            );
            format!(
                "<title>{title}</title>\n<meta name=\"robots\" content=\"noindex\">\n\
                 <meta name=\"description\" content=\"{desc}\">\n\
                 <meta property=\"og:title\" content=\"{title}\"><meta property=\"og:description\" content=\"{desc}\">{}",
                crate::ssr::social(base, title, desc)
            )
        }
    }
}

/// What an indexable profile's overview says in its HTML.
async fn profile_block(
    st: &AppState,
    handle: &str,
) -> Result<Option<String>, crate::error::AppError> {
    let Some(p) = crate::profile::public_summary(st, handle).await? else {
        return Ok(None);
    };
    let name = esc(&p.display_name);
    let since = p
        .member_since
        .with_timezone(&crate::week::parse_tz(&st.cfg.public_week_tz));
    let mut out = format!(
        "<h1>{name} (@{h})</h1><p>{name}'s gaming profile on Fraglink.</p><dl><dt>Member since</dt><dd><time datetime=\"{iso}\">{day}</time></dd>",
        h = esc(&p.handle),
        iso = since.format("%Y-%m-%d"),
        day = since.format("%-d %B %Y"),
    );
    let Some(games) = p.games else {
        return Ok(Some(out + "</dl>"));
    };
    out += &format!(
        "<dt>Total time played</dt><dd>{}</dd></dl>",
        crate::ssr::time(games.total_min)
    );
    if !games.top.is_empty() {
        let ids: Vec<&str> = games.top.iter().map(|g| g.0.as_str()).collect();
        let slugs = crate::game_pages::page_slugs(st, &ids).await?;
        out += "<h2>Most played games</h2><ol>";
        for ((_, game, minutes), slug) in games.top.iter().zip(slugs) {
            let game = esc(game);
            let game = match slug {
                Some(s) => format!("<a href=\"/games/{}\">{game}</a>", crate::ssr::segment(&s)),
                None => game,
            };
            out += &format!("<li>{game}: {}</li>", crate::ssr::time(*minutes));
        }
        out += "</ol>";
    }
    Ok(Some(out))
}

/// Stable character links contain a Fraglink UUID, not a mutable character name.
pub fn character_path(rest: &str) -> Option<(&str, &str, uuid::Uuid)> {
    let bits: Vec<_> = rest.trim_end_matches('/').split('/').collect();
    if bits.len() != 4 || bits[1] != "wow" || bits[0].is_empty() {
        return None;
    }
    let game = match bits[2] {
        "retail" => "wow",
        "forever" => "wow_forever",
        _ => return None,
    };
    Some((bits[0], game, uuid::Uuid::parse_str(bits[3]).ok()?))
}

fn character_head(base: &str, handle: &str, c: &Value) -> String {
    let version = if c["game_id"] == "wow_forever" {
        "forever"
    } else {
        "retail"
    };
    let url = format!(
        "{base}/u/{}/wow/{version}/{}",
        enc(handle),
        c["id"].as_str().unwrap_or("")
    );
    let title = format!(
        "{} · {} · Fraglink",
        c["name"].as_str().unwrap_or(""),
        if version == "forever" {
            "Forever"
        } else {
            "Retail"
        }
    );
    let desc = format!(
        "Level {} {}{} · @{}",
        c["level"],
        c["class"].as_str().unwrap_or(""),
        c["guild"]
            .as_str()
            .map(|g| format!(" · <{g}>"))
            .unwrap_or_default(),
        handle
    );
    let image = if c["render"] == true {
        format!(
            "{base}/api/v1/users/{}/wow/{}/render.png",
            enc(handle),
            c["id"].as_str().unwrap_or("")
        )
    } else {
        format!("{base}/assets/og-card.png")
    };
    let image_meta = if c["render"] == true {
        format!(
            "<meta property=\"og:image:alt\" content=\"{}\">",
            esc(&format!(
                "{}'s World of Warcraft character on Fraglink",
                c["name"].as_str().unwrap_or("")
            ))
        )
    } else {
        format!(
            "<meta property=\"og:image:width\" content=\"1200\"><meta property=\"og:image:height\" content=\"630\"><meta property=\"og:image:alt\" content=\"{}\">",
            crate::ssr::OG_ALT
        )
    };
    format!("<title>{t}</title><meta name=\"robots\" content=\"noindex\"><meta name=\"description\" content=\"{d}\">\n<link rel=\"canonical\" href=\"{u}\"><meta property=\"og:type\" content=\"profile\"><meta property=\"og:site_name\" content=\"Fraglink\"><meta property=\"og:title\" content=\"{t}\"><meta property=\"og:description\" content=\"{d}\"><meta property=\"og:url\" content=\"{u}\"><meta property=\"og:image\" content=\"{i}\">{image_meta}{tw}",t=esc(&title),d=esc(&desc),u=esc(&url),i=esc(&image),image_meta=image_meta,tw=crate::ssr::twitter(&title,&desc,&image))
}

fn profile_subpath_ok(rest: &str) -> bool {
    let bits: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    match bits.as_slice() {
        [_] => true,
        [_, "games" | "activity" | "friends" | "media" | "milestones" | "wow"] => true,
        [_, "wow", "retail" | "forever", id] if !id.is_empty() => true,
        _ => false,
    }
}

/// The profile views that draw the banner (not Milestones or the WoW gallery).
fn draws_banner(rest: &str) -> bool {
    let bits: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    matches!(
        bits.as_slice(),
        [_] | [_, "games" | "activity" | "friends" | "media"] | [_, "wow", "retail" | "forever", _]
    )
}

/// JavaScript's `encodeURIComponent`, so the preload is exactly the URL app.js asks for.
fn encode_component(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Start the banner download with the page, not after the script and the API answer, and
/// paint it behind the loading skeleton. `url` needs no CSS escaping: it is either fixed
/// text or `encode_component` output, which has no quote, backslash or angle bracket.
fn banner_preload(game: Option<&str>) -> String {
    let url = match game {
        Some(id) => format!("/api/v1/game-art/{}.jpg", encode_component(id)),
        None => "/assets/hero-fraglink.webp".to_string(),
    };
    format!(
        "\n<link rel=\"preload\" as=\"image\" href=\"{}\" fetchpriority=\"high\">\n\
         <style>.skel .pbanner .art{{background-image:url(\"{url}\")!important}}</style>",
        esc(&url)
    )
}

/// `GET /u/<name>`: the website's profile page (`u.html` from the site files) with the right
/// robots header and head tags. The page itself is still drawn by the site's script.
async fn profile_page(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(rest): Path<String>,
) -> Response {
    if !profile_subpath_ok(&rest) {
        let page = std::fs::read_to_string(st.cfg.site_dir.join("404.html"))
            .map(|p| crate::ssr::for_host(p, &headers))
            .unwrap_or_else(|_| "Not found".into());
        let mut r = (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            page,
        )
            .into_response();
        r.headers_mut()
            .insert("x-robots-tag", HeaderValue::from_static("noindex"));
        return r;
    }
    let name = rest.split('/').next().unwrap_or("");
    let mut seo = match profile_seo(&st, name).await {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    // The HTML request carries no sign-in, so the preload is what a signed-out visitor
    // sees, and only for indexable profiles. Over the limit, the page just goes without.
    let preload = match &seo {
        ProfileSeo::Index { handle, .. }
            if draws_banner(&rest)
                && st
                    .rate_limit(
                        format!("banner:{}", crate::limit_ip(&crate::client_ip(&headers))),
                        240,
                        std::time::Duration::from_secs(600),
                    )
                    .is_ok() =>
        {
            crate::profile::public_banner_game(&st, handle)
                .await
                .ok()
                .map(|g| banner_preload(g.as_deref()))
        }
        _ => None,
    };
    // Only anonymous/public visibility may contribute character-specific tags.
    // Hidden/private/unknown ids all get the same generic profile response.
    let character_head = if matches!(seo, ProfileSeo::Index { .. }) {
        if let Some((handle, game, id)) = character_path(&rest) {
            crate::wowchar::share_metadata(&st, handle, id)
                .await
                .ok()
                .filter(|c| c["game_id"] == game)
                .map(|c| character_head(base(&st), handle, &c))
        } else {
            None
        }
    } else {
        None
    };
    // /u/<name>/wow is the character gallery, not the profile search engines index.
    if rest.contains('/') && !matches!(seo, ProfileSeo::Missing) {
        seo = ProfileSeo::NoIndex;
    }
    let page = match std::fs::read_to_string(st.cfg.site_dir.join("u.html")) {
        Ok(p) => crate::ssr::for_host(p, &headers),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let mut head = character_head.unwrap_or_else(|| profile_head(base(&st), &seo));
    head.push_str(preload.as_deref().unwrap_or(""));
    let mut html = match (page.find(SEO_START), page.find(SEO_END)) {
        (Some(a), Some(z)) if a < z => {
            format!("{}{head}{}", &page[..a], &page[z + SEO_END.len()..])
        }
        _ => page,
    };
    // `seo` is Index only for the overview. In maintenance the profile API is closed, so
    // the page says nothing either.
    if let ProfileSeo::Index { handle, .. } = &seo {
        if !crate::features::on(&st, "maintenance").await && crate::ssr::allowed(&st, &headers) {
            match profile_block(&st, handle).await {
                Ok(Some(inner)) => html = crate::ssr::insert(html, "<div id=\"profile\">", &inner),
                Ok(None) => {}
                Err(e) => tracing::warn!("profile page content: {}", e.message),
            }
        }
    }
    let status = match seo {
        ProfileSeo::Missing => StatusCode::NOT_FOUND,
        _ => StatusCode::OK,
    };
    let mut r = (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    let h = r.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if !matches!(seo, ProfileSeo::Index { .. }) {
        h.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    }
    r
}
