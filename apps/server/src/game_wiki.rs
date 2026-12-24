//! Wikipedia / Wikidata fallback for non-Steam game info and a short blurb.
//! No paid key. Requests identify Fraglink and share the process-wide feed gate.

use crate::game_pages::{self, acquire, fetch_follow, upsert_details, InfoBits};
use crate::AppState;
use chrono::NaiveDate;
use serde_json::{json, Value};
use url::Url;

const EXTRACT_MAX: usize = 600;
/// Bump when GAME INFO extraction changes so cached wiki rows refetch.
pub const WIKI_REV: i64 = 2;

#[derive(Default, Clone)]
pub struct WikiBits {
    pub title: Option<String>,
    pub extract: Option<String>,
    pub url: Option<String>,
    pub wikidata_id: Option<String>,
    pub official_url: Option<String>,
    pub info: InfoBits,
}

/// Fetch (or reuse) Wikipedia/Wikidata details for a non-Steam game.
pub async fn refresh_wiki(
    st: &AppState,
    game_id: &str,
    game_name: &str,
) -> anyhow::Result<Option<WikiBits>> {
    let Some(base) = st.cfg.wikipedia_url.clone() else {
        return Ok(None);
    };
    if !wiki_refresh_due(st, game_id).await? {
        return Ok(None);
    }
    if !acquire(st) {
        return Ok(None);
    }
    let mapped = crate::game_feed_defaults::wiki_title(game_id).map(|s| s.to_string());
    let resolved = if let Some(t) = mapped {
        t
    } else {
        match search_title(&base, game_name).await {
            Ok(Some(t)) => t,
            Ok(None) => {
                upsert_details(st, game_id, None, None, false, Some("wiki")).await?;
                return Ok(None);
            }
            Err(e) => {
                tracing::debug!("wiki search {game_id}: {e}");
                upsert_details(st, game_id, None, None, false, Some("wiki")).await?;
                return Ok(None);
            }
        }
    };
    let summary = match fetch_summary(&base, &resolved).await {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!("wiki summary {game_id} ({resolved}): {e}");
            upsert_details(st, game_id, None, None, false, Some("wiki")).await?;
            return Ok(None);
        }
    };
    let mut bits = match parse_summary(&summary) {
        Some(b) => b,
        None => {
            upsert_details(st, game_id, None, None, false, Some("wiki")).await?;
            return Ok(None);
        }
    };
    let title = bits.title.clone().unwrap_or(resolved);
    if acquire(st) {
        match fetch_wikitext(&base, &title).await {
            Ok(wikitext) => {
                bits.info = merge_info(bits.info, parse_infobox(&wikitext));
            }
            Err(e) => tracing::debug!("wiki infobox {game_id} ({title}): {e}"),
        }
    }
    if let (Some(wd_base), Some(qid)) = (st.cfg.wikidata_url.clone(), bits.wikidata_id.clone()) {
        if acquire(st) {
            match fetch_entity(&wd_base, &qid).await {
                Ok((info, site)) => {
                    bits.info = merge_info(bits.info, info);
                    if bits.official_url.is_none() {
                        bits.official_url = site;
                    }
                }
                Err(e) => tracing::debug!("wikidata {qid}: {e}"),
            }
        }
    }
    bits.info = tidy_info(bits.info);
    if bits.extract.is_none() && info_empty(&bits.info) {
        upsert_details(st, game_id, None, None, false, Some("wiki")).await?;
        return Ok(None);
    }
    let payload = wiki_payload(&bits);
    upsert_details(st, game_id, None, Some(&payload), true, Some("wiki")).await?;
    Ok(Some(bits))
}

async fn wiki_refresh_due(st: &AppState, game_id: &str) -> anyhow::Result<bool> {
    if game_pages::cache_due(
        st,
        game_id,
        "details_ok",
        "details_fetched_at",
        st.cfg.game_store_ttl_secs,
    )
    .await?
    {
        return Ok(true);
    }
    cached_wiki_outdated(st, game_id).await
}

/// True when a successful wiki cache row was written by an older extractor.
pub async fn cached_wiki_outdated(st: &AppState, game_id: &str) -> anyhow::Result<bool> {
    let row: Option<(Option<bool>, Option<String>, Option<Value>)> = sqlx::query_as(
        "SELECT details_ok, details_kind, details_json FROM game_feed_cache WHERE game_id = $1",
    )
    .bind(game_id)
    .fetch_optional(&st.db)
    .await?;
    let Some((ok, kind, json)) = row else {
        return Ok(false);
    };
    if ok != Some(true) {
        return Ok(false);
    }
    let wiki = kind.as_deref() == Some("wiki")
        || json
            .as_ref()
            .and_then(|v| v.get("kind"))
            .and_then(|k| k.as_str())
            == Some("wiki");
    if !wiki {
        return Ok(false);
    }
    Ok(!json.as_ref().is_some_and(wiki_payload_current))
}

pub fn wiki_payload_current(v: &Value) -> bool {
    v.get("wiki_rev").and_then(|x| x.as_i64()) == Some(WIKI_REV)
}

fn wiki_payload(b: &WikiBits) -> Value {
    json!({
        "kind": "wiki",
        "wiki_rev": WIKI_REV,
        "title": b.title,
        "extract": b.extract,
        "url": b.url,
        "wikidata_id": b.wikidata_id,
        "official_url": b.official_url,
        "developers": b.info.developer,
        "publishers": b.info.publisher,
        "release_date": b.info.release_date,
        "genres": b.info.genres,
        "platforms": b.info.platforms,
        "short_description": b.extract,
    })
}

pub fn bits_from_cached(v: &Value) -> Option<WikiBits> {
    if v.get("kind").and_then(|k| k.as_str()) != Some("wiki")
        && v.get("extract").is_none()
        && v.get("wikidata_id").is_none()
    {
        return None;
    }
    let text = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };
    Some(WikiBits {
        title: text("title"),
        extract: text("extract").or_else(|| text("short_description")),
        url: text("url"),
        wikidata_id: text("wikidata_id"),
        official_url: text("official_url").or_else(|| text("website")),
        info: tidy_info(InfoBits {
            developer: text("developers").or_else(|| text("developer")),
            publisher: text("publishers").or_else(|| text("publisher")),
            release_date: text("release_date"),
            genres: text("genres"),
            platforms: text("platforms"),
        }),
    })
}

fn api_url(base: &str, path: &str, pairs: &[(&str, &str)]) -> anyhow::Result<Url> {
    let mut u = Url::parse(&format!("{}{path}", base.trim_end_matches('/')))?;
    u.query_pairs_mut().extend_pairs(pairs);
    Ok(u)
}

async fn search_title(base: &str, name: &str) -> anyhow::Result<Option<String>> {
    let q = format!("{name} video game");
    let url = api_url(
        base,
        "/w/api.php",
        &[
            ("action", "query"),
            ("list", "search"),
            ("srsearch", &q),
            ("srlimit", "5"),
            ("srprop", "snippet"),
            ("format", "json"),
        ],
    )?;
    let text = fetch_follow(url.as_str()).await?;
    let v: Value = serde_json::from_str(&text)?;
    let hits = v
        .pointer("/query/search")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let want = norm(name);
    for hit in &hits {
        let title = hit.get("title").and_then(|t| t.as_str()).unwrap_or("");
        let snippet = hit
            .get("snippet")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if title.is_empty() {
            continue;
        }
        let nt = norm(title);
        let gamey = snippet.contains("video game")
            || snippet.contains("videogame")
            || snippet.contains("computer game")
            || title.contains("(video game)")
            || nt == want
            || nt.starts_with(&want);
        if gamey {
            return Ok(Some(title.to_string()));
        }
    }
    if let Some(title) = hits
        .first()
        .and_then(|h| h.get("title"))
        .and_then(|t| t.as_str())
    {
        if norm(title) == want {
            return Ok(Some(title.to_string()));
        }
    }
    Ok(None)
}

async fn fetch_summary(base: &str, title: &str) -> anyhow::Result<Value> {
    let mut u = Url::parse(&format!(
        "{}/api/rest_v1/page/summary/",
        base.trim_end_matches('/')
    ))?;
    u.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("bad wiki base"))?
        .pop_if_empty()
        .push(&title.replace(' ', "_"));
    let text = fetch_follow(u.as_str()).await?;
    Ok(serde_json::from_str(&text)?)
}

async fn fetch_wikitext(base: &str, title: &str) -> anyhow::Result<String> {
    let url = api_url(
        base,
        "/w/api.php",
        &[
            ("action", "parse"),
            ("page", title),
            ("prop", "wikitext"),
            ("section", "0"),
            ("format", "json"),
            ("formatversion", "2"),
        ],
    )?;
    let text = fetch_follow(url.as_str()).await?;
    let v: Value = serde_json::from_str(&text)?;
    v.pointer("/parse/wikitext")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow::anyhow!("no wikitext"))
}

pub fn parse_summary(v: &Value) -> Option<WikiBits> {
    if v.get("type").and_then(|t| t.as_str()) == Some("disambiguation") {
        return None;
    }
    let title = v
        .get("title")
        .and_then(|t| t.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())?;
    let extract = v
        .get("extract")
        .and_then(|t| t.as_str())
        .map(trim_extract)
        .filter(|s| !s.is_empty());
    let url = v
        .pointer("/content_urls/desktop/page")
        .and_then(|u| u.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            Some(format!(
                "https://en.wikipedia.org/wiki/{}",
                title.replace(' ', "_")
            ))
        });
    let wikidata_id = v
        .get("wikibase_item")
        .and_then(|t| t.as_str())
        .map(|s| s.to_string());
    Some(WikiBits {
        title: Some(title),
        extract,
        url,
        wikidata_id,
        official_url: None,
        info: InfoBits::default(),
    })
}

async fn fetch_entity(base: &str, qid: &str) -> anyhow::Result<(InfoBits, Option<String>)> {
    if !qid.starts_with('Q') || !qid[1..].chars().all(|c| c.is_ascii_digit()) {
        anyhow::bail!("bad wikidata id");
    }
    let url = api_url(
        base,
        "/w/api.php",
        &[
            ("action", "wbgetentities"),
            ("ids", qid),
            ("props", "claims"),
            ("format", "json"),
        ],
    )?;
    let text = fetch_follow(url.as_str()).await?;
    let v: Value = serde_json::from_str(&text)?;
    let claims = v
        .pointer(&format!("/entities/{qid}/claims"))
        .cloned()
        .unwrap_or(json!({}));
    let mut need: Vec<String> = Vec::new();
    let mut dev_ids = claim_entity_ids(&claims, "P178", 6);
    if dev_ids.is_empty() {
        // Some pages (e.g. Roblox) record a creator instead of a game developer.
        dev_ids = claim_entity_ids(&claims, "P170", 6);
    }
    let pub_ids = claim_entity_ids(&claims, "P123", 6);
    let genre_ids = claim_entity_ids(&claims, "P136", 8);
    let plat_ids = claim_entity_ids(&claims, "P400", 16);
    for id in dev_ids
        .iter()
        .chain(pub_ids.iter())
        .chain(genre_ids.iter())
        .chain(plat_ids.iter())
    {
        if !need.contains(id) {
            need.push(id.clone());
        }
    }
    let mut labels: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if !need.is_empty() {
        let joined = need.join("|");
        let url = api_url(
            base,
            "/w/api.php",
            &[
                ("action", "wbgetentities"),
                ("ids", &joined),
                ("props", "labels"),
                ("languages", "en"),
                ("format", "json"),
            ],
        )?;
        // Second request is not separately gated so a page can finish in one pass.
        if let Ok(text) = fetch_follow(url.as_str()).await {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                if let Some(ents) = v.get("entities").and_then(|e| e.as_object()) {
                    for (id, ent) in ents {
                        if let Some(lab) = ent.pointer("/labels/en/value").and_then(|x| x.as_str())
                        {
                            if !lab.is_empty() {
                                labels.insert(id.clone(), lab.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    Ok((
        info_from_claims(&claims, &labels),
        official_url_from_claims(&claims),
    ))
}

/// Build GAME INFO from Wikidata claims plus already-fetched English labels.
pub fn info_from_claims(
    claims: &Value,
    labels: &std::collections::HashMap<String, String>,
) -> InfoBits {
    let mut dev_ids = claim_entity_ids(claims, "P178", 6);
    if dev_ids.is_empty() {
        dev_ids = claim_entity_ids(claims, "P170", 6);
    }
    let pub_ids = claim_entity_ids(claims, "P123", 6);
    let genre_ids = claim_entity_ids(claims, "P136", 8);
    let plat_ids = claim_entity_ids(claims, "P400", 16);
    tidy_info(InfoBits {
        developer: join_labels(&dev_ids, labels, tidy_names),
        publisher: join_labels(&pub_ids, labels, tidy_names),
        release_date: release_from_claims(claims),
        genres: join_labels(&genre_ids, labels, tidy_genres),
        platforms: join_labels(&plat_ids, labels, tidy_platforms),
    })
}

fn join_labels(
    ids: &[String],
    labels: &std::collections::HashMap<String, String>,
    tidy: fn(Vec<String>) -> Option<String>,
) -> Option<String> {
    let parts: Vec<String> = ids
        .iter()
        .filter_map(|id| labels.get(id).cloned())
        .collect();
    tidy(parts)
}

pub fn claim_entity_ids(claims: &Value, prop: &str, limit: usize) -> Vec<String> {
    let mut preferred = Vec::new();
    let mut normal = Vec::new();
    let Some(arr) = claims.get(prop).and_then(|c| c.as_array()) else {
        return Vec::new();
    };
    for c in arr {
        let Some(rank) = claim_rank(c) else {
            continue;
        };
        let Some(id) = claim_entity_id(c) else {
            continue;
        };
        let bucket = if rank == 2 {
            &mut preferred
        } else {
            &mut normal
        };
        if !bucket.iter().any(|x| x == &id) {
            bucket.push(id);
        }
    }
    let mut out = if preferred.is_empty() {
        normal
    } else {
        preferred
    };
    out.truncate(limit);
    out
}

fn claim_rank(c: &Value) -> Option<u8> {
    match c.get("rank").and_then(|r| r.as_str()).unwrap_or("normal") {
        "deprecated" => None,
        "preferred" => Some(2),
        _ => Some(1),
    }
}

fn claim_entity_id(c: &Value) -> Option<String> {
    let snak = c.get("mainsnak")?;
    if snak.get("snaktype").and_then(|s| s.as_str()) != Some("value") {
        return None;
    }
    snak.pointer("/datavalue/value/id")
        .and_then(|x| x.as_str())
        .filter(|s| is_qid(s))
        .map(|s| s.to_string())
}

fn official_url_from_claims(claims: &Value) -> Option<String> {
    let arr = claims.get("P856")?.as_array()?;
    let mut preferred = None;
    let mut normal = None;
    for c in arr {
        let Some(rank) = claim_rank(c) else {
            continue;
        };
        let Some(snak) = c.get("mainsnak") else {
            continue;
        };
        if snak.get("snaktype").and_then(|s| s.as_str()) != Some("value") {
            continue;
        }
        let Some(url) = snak
            .pointer("/datavalue/value")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        else {
            continue;
        };
        if rank == 2 {
            preferred = Some(url.to_string());
            break;
        }
        if normal.is_none() {
            normal = Some(url.to_string());
        }
    }
    preferred.or(normal)
}

pub fn release_from_claims(claims: &Value) -> Option<String> {
    claim_date(claims, "P577").or_else(|| claim_date(claims, "P571"))
}

fn claim_date(claims: &Value, prop: &str) -> Option<String> {
    let arr = claims.get(prop)?.as_array()?;
    let mut preferred: Vec<(i32, u32, u32, u8, String)> = Vec::new();
    let mut normal: Vec<(i32, u32, u32, u8, String)> = Vec::new();
    for c in arr {
        let Some(rank) = claim_rank(c) else {
            continue;
        };
        let Some((raw, precision)) = claim_time(c) else {
            continue;
        };
        let Some(parsed) = parse_wd_time(raw, precision) else {
            continue;
        };
        if rank == 2 {
            preferred.push(parsed);
        } else {
            normal.push(parsed);
        }
    }
    let pool = if preferred.is_empty() {
        normal
    } else {
        preferred
    };
    pool.into_iter()
        .min_by_key(|d| (d.0, d.1, d.2))
        .map(|d| d.4)
}

fn claim_time(c: &Value) -> Option<(&str, Option<u64>)> {
    let snak = c.get("mainsnak")?;
    if snak.get("snaktype").and_then(|s| s.as_str()) != Some("value") {
        return None;
    }
    let time = snak.pointer("/datavalue/value/time")?.as_str()?;
    let precision = snak
        .pointer("/datavalue/value/precision")
        .and_then(|p| p.as_u64());
    Some((time, precision))
}

fn merge_info(base: InfoBits, extra: InfoBits) -> InfoBits {
    InfoBits {
        developer: extra.developer.or(base.developer),
        publisher: extra.publisher.or(base.publisher),
        release_date: extra.release_date.or(base.release_date),
        genres: extra.genres.or(base.genres),
        platforms: extra.platforms.or(base.platforms),
    }
}

fn info_empty(info: &InfoBits) -> bool {
    info.developer.is_none()
        && info.publisher.is_none()
        && info.release_date.is_none()
        && info.genres.is_none()
        && info.platforms.is_none()
}

pub fn tidy_info(info: InfoBits) -> InfoBits {
    InfoBits {
        developer: info
            .developer
            .and_then(|s| tidy_names(game_pages::split_list(&s))),
        publisher: info
            .publisher
            .and_then(|s| tidy_names(game_pages::split_list(&s))),
        release_date: info
            .release_date
            .as_deref()
            .and_then(normalize_release_display)
            .or(info.release_date),
        genres: info
            .genres
            .and_then(|s| tidy_genres(game_pages::split_list(&s))),
        platforms: info
            .platforms
            .and_then(|s| tidy_platforms(game_pages::split_list(&s))),
    }
}

pub fn trim_extract(s: &str) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= EXTRACT_MAX {
        return t;
    }
    let mut out = String::new();
    for (i, c) in t.chars().enumerate() {
        if i >= EXTRACT_MAX {
            break;
        }
        out.push(c);
    }
    if let Some(i) = out.rfind(". ") {
        out.truncate(i + 1);
        return out;
    }
    if let Some(i) = out.rfind(' ') {
        out.truncate(i);
    }
    out.push('…');
    out
}

/// Format a Wikidata time value. Accepts the `+YYYY-MM-DDT00:00:00Z` form.
pub fn format_wd_date(raw: &str) -> Option<String> {
    parse_wd_time(raw, None).map(|d| d.4)
}

pub fn format_wd_time(raw: &str, precision: Option<u64>) -> Option<String> {
    parse_wd_time(raw, precision).map(|d| d.4)
}

fn parse_wd_time(raw: &str, precision: Option<u64>) -> Option<(i32, u32, u32, u8, String)> {
    let t = raw.trim();
    let t = t.strip_prefix('+').unwrap_or(t);
    if t.starts_with('-') {
        return None;
    }
    let date = t.get(..10).unwrap_or(t);
    let mut parts = date.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next().unwrap_or("0").parse().ok()?;
    let day: u32 = parts.next().unwrap_or("0").parse().ok()?;
    if year <= 0 {
        return None;
    }
    let prec = precision.unwrap_or(if day > 0 {
        11
    } else if month > 0 {
        10
    } else {
        9
    });
    if prec >= 11 && month > 0 && day > 0 {
        let d = NaiveDate::from_ymd_opt(year, month, day)?;
        return Some((year, month, day, 11, d.format("%-d %b %Y").to_string()));
    }
    if prec >= 10 && month > 0 {
        let d = NaiveDate::from_ymd_opt(year, month, 1)?;
        return Some((year, month, 1, 10, d.format("%b %Y").to_string()));
    }
    if prec >= 9 {
        return Some((year, 1, 1, 9, year.to_string()));
    }
    None
}

fn normalize_release_display(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(formatted) = format_wd_date(t).or_else(|| parse_human_date(t)) {
        return Some(formatted);
    }
    Some(t.to_string())
}

fn tidy_names(parts: Vec<String>) -> Option<String> {
    let mut out = Vec::new();
    for p in parts {
        let t = p.trim();
        if t.is_empty() || is_qid(t) {
            continue;
        }
        if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
        if out.len() >= 8 {
            break;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out.join(", "))
    }
}

pub fn tidy_genres(parts: Vec<String>) -> Option<String> {
    let mut out = Vec::new();
    for p in parts {
        let t = p.trim();
        if t.is_empty() || is_qid(t) {
            continue;
        }
        let nice = title_case_genre(t);
        if nice.is_empty() {
            continue;
        }
        if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&nice)) {
            out.push(nice);
        }
        if out.len() >= 8 {
            break;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out.join(", "))
    }
}

fn tidy_platforms(parts: Vec<String>) -> Option<String> {
    let prefer = [
        "Windows",
        "macOS",
        "Mac OS",
        "Linux",
        "Xbox",
        "PlayStation",
        "Nintendo",
        "iOS",
        "Android",
        "Steam Deck",
    ];
    let mut out = Vec::new();
    for p in parts {
        if is_qid(&p) {
            continue;
        }
        let mapped = normalize_platform(&p);
        if mapped.is_empty() {
            continue;
        }
        let low = mapped.to_ascii_lowercase();
        if low.contains("architecture") || low.contains("instruction set") {
            continue;
        }
        let known = prefer.iter().any(|k| mapped.contains(k));
        if (known || out.len() < 8) && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&mapped))
        {
            out.push(mapped);
        }
        if out.len() >= 8 {
            break;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out.join(", "))
    }
}

fn normalize_platform(s: &str) -> String {
    let t = s.trim();
    let low = t.to_ascii_lowercase();
    match low.as_str() {
        "microsoft windows" | "windows" | "pc" | "windows pc" => "Windows".into(),
        "mac os" | "macos" | "os x" | "mac os x" | "macintosh" | "mac" => "macOS".into(),
        "linux" => "Linux".into(),
        "ios" => "iOS".into(),
        _ => t.to_string(),
    }
}

fn title_case_genre(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(acr) = genre_acronym(trimmed) {
        return acr.to_string();
    }
    let mut words = Vec::new();
    for (i, word) in trimmed.split_whitespace().enumerate() {
        words.push(title_case_genre_word(word, i == 0));
    }
    words.join(" ")
}

fn title_case_genre_word(word: &str, first: bool) -> String {
    if let Some(acr) = genre_acronym(word) {
        return acr.to_string();
    }
    if word.contains('-') {
        return word
            .split('-')
            .map(|part| title_case_genre_word(part, true))
            .collect::<Vec<_>>()
            .join("-");
    }
    let low = word.to_ascii_lowercase();
    if !first
        && matches!(
            low.as_str(),
            "a" | "an" | "and" | "of" | "the" | "or" | "for"
        )
    {
        return low;
    }
    capitalize_word(&low)
}

fn capitalize_word(low: &str) -> String {
    let mut chars = low.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn genre_acronym(s: &str) -> Option<&'static str> {
    Some(match s.to_ascii_lowercase().as_str() {
        "mmorpg" => "MMORPG",
        "rpg" => "RPG",
        "fps" => "FPS",
        "rts" => "RTS",
        "moba" => "MOBA",
        "arpg" => "ARPG",
        "mmo" => "MMO",
        "jrpg" => "JRPG",
        "crpg" => "CRPG",
        "pvp" => "PvP",
        "pve" => "PvE",
        "vr" => "VR",
        "3d" => "3D",
        "2d" => "2D",
        _ => return None,
    })
}

/// Parse GAME INFO fields from a Wikipedia video-game infobox.
pub fn parse_infobox(wikitext: &str) -> InfoBits {
    let Some(block) = infobox_block(wikitext) else {
        return InfoBits::default();
    };
    let fields = infobox_fields(&block);
    let get = |keys: &[&str]| -> Option<String> {
        keys.iter()
            .find_map(|k| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()))
            .map(|v| clean_wiki_markup(&v))
            .filter(|s| !s.is_empty())
    };
    tidy_info(InfoBits {
        developer: get(&["developer", "developers"]),
        publisher: get(&["publisher", "publishers"]),
        release_date: get(&["released", "release", "release_date"])
            .as_deref()
            .and_then(parse_infobox_date),
        genres: get(&["genre", "genres"]),
        platforms: get(&["platforms", "platform"]),
    })
}

fn infobox_block(wikitext: &str) -> Option<String> {
    let lower = wikitext.to_ascii_lowercase();
    let start = lower.find("{{infobox video game")?;
    let bytes = wikitext.as_bytes();
    let mut depth = 0i32;
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'{' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            depth += 1;
            i += 2;
            continue;
        }
        if bytes[i] == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return Some(wikitext[start..i].to_string());
            }
            continue;
        }
        i += 1;
    }
    None
}

fn infobox_fields(block: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let mut depth_brace = 0i32;
    let mut depth_link = 0i32;
    let mut cur = String::new();
    let chars: Vec<char> = block.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '{' && next == Some('{') {
            depth_brace += 1;
            cur.push(c);
            cur.push('{');
            i += 2;
            continue;
        }
        if c == '}' && next == Some('}') {
            depth_brace -= 1;
            if depth_brace > 0 {
                cur.push(c);
                cur.push('}');
            }
            i += 2;
            continue;
        }
        if c == '[' && next == Some('[') {
            depth_link += 1;
            cur.push(c);
            cur.push('[');
            i += 2;
            continue;
        }
        if c == ']' && next == Some(']') {
            depth_link -= 1;
            cur.push(c);
            cur.push(']');
            i += 2;
            continue;
        }
        if c == '|' && depth_brace <= 1 && depth_link == 0 {
            push_infobox_field(&mut fields, &cur);
            cur.clear();
            i += 1;
            continue;
        }
        cur.push(c);
        i += 1;
    }
    push_infobox_field(&mut fields, &cur);
    fields
}

fn push_infobox_field(fields: &mut Vec<(String, String)>, raw: &str) {
    let Some((k, v)) = raw.split_once('=') else {
        return;
    };
    let key = k.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    fields.push((key, v.trim().to_string()));
}

fn clean_wiki_markup(s: &str) -> String {
    let mut t = s.to_string();
    t = strip_refs(&t);
    t = replace_templates(&t);
    t = replace_links(&t);
    t = t.replace("<br />", ", ");
    t = t.replace("<br/>", ", ");
    t = t.replace("<br>", ", ");
    t = t.replace("'''", "");
    t = t.replace("''", "");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_refs(s: &str) -> String {
    let mut out = String::new();
    let lower = s.to_ascii_lowercase();
    let mut i = 0;
    while i < s.len() {
        if lower[i..].starts_with("<ref") {
            if let Some(gt) = lower[i..].find('>') {
                let tag = &lower[i..i + gt + 1];
                if tag.ends_with("/>") {
                    i += gt + 1;
                    continue;
                }
                if let Some(end) = lower[i + gt + 1..].find("</ref>") {
                    i += gt + 1 + end + 6;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap_or('\0');
        if ch == '\0' {
            break;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn replace_links(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' && chars.get(i + 1) == Some(&'[') {
            if let Some(end) = find_pair(&chars, i + 2, ']', ']') {
                let inner: String = chars[i + 2..end].iter().collect();
                let label = inner.rsplit_once('|').map(|(_, b)| b).unwrap_or(&inner);
                out.push_str(label);
                i = end + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn replace_templates(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' && chars.get(i + 1) == Some(&'{') {
            if let Some(end) = find_pair(&chars, i + 2, '}', '}') {
                let inner: String = chars[i + 2..end].iter().collect();
                out.push_str(&flatten_template(&inner));
                i = end + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn find_pair(chars: &[char], from: usize, a: char, b: char) -> Option<usize> {
    let mut i = from;
    while i + 1 < chars.len() {
        if chars[i] == a && chars[i + 1] == b {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn split_template_parts(inner: &str) -> Vec<String> {
    let chars: Vec<char> = inner.chars().collect();
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut depth_brace = 0i32;
    let mut depth_link = 0i32;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '{' && next == Some('{') {
            depth_brace += 1;
            cur.push(c);
            cur.push('{');
            i += 2;
            continue;
        }
        if c == '}' && next == Some('}') {
            depth_brace -= 1;
            cur.push(c);
            cur.push('}');
            i += 2;
            continue;
        }
        if c == '[' && next == Some('[') {
            depth_link += 1;
            cur.push(c);
            cur.push('[');
            i += 2;
            continue;
        }
        if c == ']' && next == Some(']') {
            depth_link -= 1;
            cur.push(c);
            cur.push(']');
            i += 2;
            continue;
        }
        if c == '|' && depth_brace == 0 && depth_link == 0 {
            parts.push(cur);
            cur = String::new();
            i += 1;
            continue;
        }
        cur.push(c);
        i += 1;
    }
    parts.push(cur);
    parts
}

fn flatten_template(inner: &str) -> String {
    let parts = split_template_parts(inner);
    let name = parts
        .first()
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let args: Vec<&str> = parts
        .iter()
        .skip(1)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    match name.as_str() {
        "ubl" | "unbulleted list" | "plainlist" | "flatlist" | "hlist" => args
            .iter()
            .map(|a| clean_wiki_markup(a))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        "start date" | "start date and age" => format_template_date(&args),
        "vgrelease" | "video game release" => args
            .iter()
            .filter_map(|a| {
                parse_human_date(&clean_wiki_markup(a)).or_else(|| {
                    let cleaned = clean_wiki_markup(a);
                    if cleaned.chars().any(|c| c.is_ascii_digit()) {
                        Some(cleaned)
                    } else {
                        None
                    }
                })
            })
            .next()
            .unwrap_or_default(),
        _ => args
            .last()
            .map(|s| clean_wiki_markup(s))
            .unwrap_or_default(),
    }
}

fn format_template_date(args: &[&str]) -> String {
    let nums: Vec<u32> = args.iter().filter_map(|a| a.parse().ok()).collect();
    match nums.as_slice() {
        [y, m, d] => NaiveDate::from_ymd_opt(*y as i32, *m, *d)
            .map(|d| d.format("%-d %b %Y").to_string())
            .unwrap_or_default(),
        [y, m] => NaiveDate::from_ymd_opt(*y as i32, *m, 1)
            .map(|d| d.format("%b %Y").to_string())
            .unwrap_or_default(),
        [y] => y.to_string(),
        _ => String::new(),
    }
}

fn parse_infobox_date(s: &str) -> Option<String> {
    parse_human_date(s).or_else(|| {
        s.split([',', ';', '/', '|'])
            .find_map(|p| parse_human_date(p.trim()))
    })
}

fn parse_human_date(s: &str) -> Option<String> {
    let t = clean_wiki_markup(s);
    let t = t
        .trim()
        .trim_start_matches("WW")
        .trim_start_matches("NA")
        .trim_start_matches("EU")
        .trim_start_matches("JP")
        .trim();
    if t.is_empty() {
        return None;
    }
    if let Some(d) = format_wd_date(t) {
        return Some(d);
    }
    const DAY_FMTS: &[&str] = &[
        "%B %-d, %Y",
        "%B %d, %Y",
        "%-d %B %Y",
        "%d %B %Y",
        "%b %-d, %Y",
        "%b %d, %Y",
        "%-d %b %Y",
        "%d %b %Y",
        "%Y-%m-%d",
    ];
    for fmt in DAY_FMTS {
        if let Ok(d) = NaiveDate::parse_from_str(t, fmt) {
            return Some(d.format("%-d %b %Y").to_string());
        }
    }
    const MONTH_FMTS: &[&str] = &["%B %Y", "%b %Y"];
    for fmt in MONTH_FMTS {
        if let Ok(d) = NaiveDate::parse_from_str(&format!("1 {t}"), &format!("%d {fmt}")) {
            return Some(d.format("%b %Y").to_string());
        }
    }
    if t.len() == 4 && t.chars().all(|c| c.is_ascii_digit()) {
        return Some(t.to_string());
    }
    None
}

fn is_qid(s: &str) -> bool {
    let t = s.trim();
    t.starts_with('Q') && t.len() > 1 && t[1..].chars().all(|c| c.is_ascii_digit())
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn parse_minecraft_summary() {
        let v = json!({
            "type": "standard",
            "title": "Minecraft",
            "extract": "Minecraft is a 2011 sandbox game developed and published by Mojang Studios.",
            "wikibase_item": "Q49740",
            "content_urls": { "desktop": { "page": "https://en.wikipedia.org/wiki/Minecraft" } }
        });
        let b = parse_summary(&v).unwrap();
        assert_eq!(b.title.as_deref(), Some("Minecraft"));
        assert_eq!(b.wikidata_id.as_deref(), Some("Q49740"));
        assert!(b.extract.unwrap().contains("sandbox"));
        assert!(b.url.unwrap().contains("Minecraft"));
    }

    #[test]
    fn skips_disambiguation() {
        let v = json!({"type": "disambiguation", "title": "Rust"});
        assert!(parse_summary(&v).is_none());
    }

    #[test]
    fn extract_is_trimmed() {
        let long = "Word. ".repeat(200);
        let t = trim_extract(&long);
        assert!(t.chars().count() <= EXTRACT_MAX);
        assert!(t.ends_with('.'));
    }

    #[test]
    fn wikidata_date_format() {
        assert_eq!(
            format_wd_date("2011-11-18T00:00:00Z").as_deref(),
            Some("18 Nov 2011")
        );
        assert_eq!(
            format_wd_date("+2026-11-04T00:00:00Z").as_deref(),
            Some("4 Nov 2026")
        );
    }

    #[test]
    fn wikidata_month_and_year_precision() {
        assert_eq!(
            format_wd_time("+2026-11-00T00:00:00Z", Some(10)).as_deref(),
            Some("Nov 2026")
        );
        assert_eq!(
            format_wd_time("+2026-00-00T00:00:00Z", Some(9)).as_deref(),
            Some("2026")
        );
    }

    fn time_claim(time: &str, precision: u64, rank: &str) -> Value {
        json!({
            "rank": rank,
            "mainsnak": {
                "snaktype": "value",
                "datavalue": { "value": { "time": time, "precision": precision } }
            }
        })
    }

    fn id_claim(id: &str, rank: &str) -> Value {
        json!({
            "rank": rank,
            "mainsnak": {
                "snaktype": "value",
                "datavalue": { "value": { "id": id } }
            }
        })
    }

    fn novalue_claim(rank: &str) -> Value {
        json!({
            "rank": rank,
            "mainsnak": { "snaktype": "novalue" }
        })
    }

    #[test]
    fn wow_forever_p577_release_date() {
        let claims = json!({
            "P577": [time_claim("+2026-11-04T00:00:00Z", 11, "normal")]
        });
        assert_eq!(release_from_claims(&claims).as_deref(), Some("4 Nov 2026"));
    }

    #[test]
    fn preferred_rank_beats_normal_and_deprecated_is_skipped() {
        let claims = json!({
            "P577": [
                time_claim("+2024-01-01T00:00:00Z", 11, "deprecated"),
                time_claim("+2025-06-01T00:00:00Z", 11, "normal"),
                time_claim("+2026-11-04T00:00:00Z", 11, "preferred")
            ],
            "P178": [
                id_claim("Q1", "deprecated"),
                id_claim("Q2", "normal"),
                id_claim("Q3", "preferred")
            ]
        });
        assert_eq!(release_from_claims(&claims).as_deref(), Some("4 Nov 2026"));
        assert_eq!(claim_entity_ids(&claims, "P178", 6), vec!["Q3".to_string()]);
    }

    #[test]
    fn p571_fallback_when_p577_missing() {
        let claims = json!({
            "P571": [time_claim("+2006-09-01T00:00:00Z", 11, "normal")]
        });
        assert_eq!(release_from_claims(&claims).as_deref(), Some("1 Sep 2006"));
    }

    #[test]
    fn skips_novalue_and_somevalue_snaks() {
        let claims = json!({
            "P178": [
                novalue_claim("normal"),
                { "rank": "normal", "mainsnak": { "snaktype": "somevalue" } },
                id_claim("Q9", "normal")
            ]
        });
        assert_eq!(claim_entity_ids(&claims, "P178", 6), vec!["Q9".to_string()]);
    }

    #[test]
    fn lowercase_wikidata_genres_are_titled_and_deduped() {
        assert_eq!(
            tidy_genres(vec![
                "massively multiplayer online role-playing game".into(),
                "MMORPG".into(),
                "action role-playing game".into(),
                "first-person shooter".into(),
                "mmorpg".into(),
            ])
            .as_deref(),
            Some(
                "Massively Multiplayer Online Role-Playing Game, MMORPG, Action Role-Playing Game, First-Person Shooter"
            )
        );
        assert_eq!(
            tidy_genres(vec!["mmorpg".into(), "fps".into(), "sci-fi".into()]).as_deref(),
            Some("MMORPG, FPS, Sci-Fi")
        );
    }

    #[test]
    fn developer_publisher_platform_extraction_and_dedup() {
        let claims = json!({
            "P178": [id_claim("Q10", "normal"), id_claim("Q10", "normal")],
            "P123": [id_claim("Q10", "preferred"), id_claim("Q11", "normal")],
            "P400": [
                id_claim("Q1406", "normal"),
                id_claim("Q1406", "normal"),
                id_claim("Q14116", "normal"),
                novalue_claim("normal")
            ],
            "P136": [id_claim("Q175173", "normal")],
            "P577": [time_claim("+2026-11-04T00:00:00Z", 11, "normal")]
        });
        let mut labels = HashMap::new();
        labels.insert("Q10".into(), "Blizzard Entertainment".into());
        labels.insert("Q11".into(), "blizzard entertainment".into());
        labels.insert("Q1406".into(), "Microsoft Windows".into());
        labels.insert("Q14116".into(), "macOS".into());
        labels.insert(
            "Q175173".into(),
            "massively multiplayer online role-playing game".into(),
        );
        let info = info_from_claims(&claims, &labels);
        assert_eq!(info.developer.as_deref(), Some("Blizzard Entertainment"));
        // Preferred publisher wins; the normal-rank extra publisher is ignored.
        assert_eq!(info.publisher.as_deref(), Some("Blizzard Entertainment"));
        assert_eq!(info.platforms.as_deref(), Some("Windows, macOS"));
        assert_eq!(
            info.genres.as_deref(),
            Some("Massively Multiplayer Online Role-Playing Game")
        );
        assert_eq!(info.release_date.as_deref(), Some("4 Nov 2026"));
    }

    #[test]
    fn missing_field_does_not_blank_the_others() {
        let claims = json!({
            "P178": [id_claim("Q10", "normal")],
            "P400": [id_claim("Q1406", "normal")]
        });
        let mut labels = HashMap::new();
        labels.insert("Q10".into(), "Quiet Studio".into());
        labels.insert("Q1406".into(), "Microsoft Windows".into());
        let info = info_from_claims(&claims, &labels);
        assert_eq!(info.developer.as_deref(), Some("Quiet Studio"));
        assert!(info.publisher.is_none());
        assert!(info.release_date.is_none());
        assert_eq!(info.platforms.as_deref(), Some("Windows"));
    }

    #[test]
    fn wikipedia_infobox_fills_game_info() {
        let wikitext = r#"{{Infobox video game
| title = World of Warcraft Forever
| developer = [[Blizzard Entertainment]]
| publisher = Blizzard Entertainment
| released = November 4, 2026
| genre = [[Massively multiplayer online role-playing game|MMORPG]]
| platforms = {{ubl|[[Windows]]|[[macOS]]}}
}}
"#;
        let info = parse_infobox(wikitext);
        assert_eq!(info.developer.as_deref(), Some("Blizzard Entertainment"));
        assert_eq!(info.publisher.as_deref(), Some("Blizzard Entertainment"));
        assert_eq!(info.release_date.as_deref(), Some("4 Nov 2026"));
        assert_eq!(info.genres.as_deref(), Some("MMORPG"));
        assert_eq!(info.platforms.as_deref(), Some("Windows, macOS"));
    }

    #[test]
    fn wow_forever_infobox_from_wikipedia() {
        let wikitext = "{{Short description|2026 video game}}\n{{Infobox video game\n| title = World of Warcraft Forever\n| developer = [[Blizzard Entertainment]]\n| publisher = Blizzard Entertainment\n| released = November 4, 2026\n| genre = [[Massively multiplayer online role-playing game|MMORPG]]\n| platforms = {{ubl|[[Windows]]|[[macOS]]}}\n}}\n";
        let info = parse_infobox(wikitext);
        assert_eq!(info.release_date.as_deref(), Some("4 Nov 2026"));
        assert_eq!(info.developer.as_deref(), Some("Blizzard Entertainment"));
        assert_eq!(info.platforms.as_deref(), Some("Windows, macOS"));
        assert_eq!(info.genres.as_deref(), Some("MMORPG"));
    }

    #[test]
    fn infobox_keeps_piped_wikilink_labels() {
        let wikitext = r#"{{Infobox video game
| developer = Studio A
| platforms = {{ubl|[[Microsoft Windows|Windows]]|[[macOS]]}}
}}
"#;
        let info = parse_infobox(wikitext);
        assert_eq!(info.platforms.as_deref(), Some("Windows, macOS"));
    }

    #[test]
    fn infobox_keeps_values_after_self_closing_refs() {
        let wikitext = r#"{{Infobox video game
| developer = Studio A<ref name="a"/><br>Studio B<ref>citation</ref>
}}
"#;
        let info = parse_infobox(wikitext);
        assert_eq!(info.developer.as_deref(), Some("Studio A, Studio B"));
    }

    #[test]
    fn cached_wiki_payload_roundtrip() {
        let b = WikiBits {
            title: Some("Roblox".into()),
            extract: Some("Roblox is a game platform.".into()),
            url: Some("https://en.wikipedia.org/wiki/Roblox".into()),
            wikidata_id: Some("Q12873706".into()),
            official_url: Some("https://www.roblox.com".into()),
            info: InfoBits {
                developer: Some("Roblox Corporation".into()),
                publisher: Some("Roblox Corporation".into()),
                release_date: Some("1 Sep 2006".into()),
                genres: Some("Massively multiplayer online game".into()),
                platforms: Some("Windows, iOS, Android".into()),
            },
        };
        let v = wiki_payload(&b);
        assert_eq!(v["wiki_rev"], WIKI_REV);
        let back = bits_from_cached(&v).unwrap();
        assert_eq!(back.info.developer.as_deref(), Some("Roblox Corporation"));
        assert_eq!(back.extract.as_deref(), Some("Roblox is a game platform."));
        assert_eq!(back.official_url.as_deref(), Some("https://www.roblox.com"));
        assert_eq!(
            back.info.genres.as_deref(),
            Some("Massively Multiplayer Online Game")
        );
    }
}
