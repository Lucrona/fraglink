//! Fraglink server (M2): accounts, desktop pairing, session sync, trust-tier
//! hours and Steam import. Plain axum + Postgres (sqlx); see `docs/decisions.md`.

// sqlx row tuples are long but clearer inline than named aliases.
#![allow(clippy::type_complexity)]

pub mod account;
pub mod achievements;
pub mod activity;
pub mod admin;
pub mod admin_desk;
pub mod admin_tools;
pub mod alerts;
pub mod all_games;
pub mod api;
pub mod art;
pub mod art_backfill;
pub mod auth;
pub mod avatars;
pub mod catalogue_filter;
pub mod config;
pub mod connect;
pub mod contact;
pub mod content;
pub mod detection_aliases;
pub mod emails;
pub mod error;
pub mod features;
pub mod friends;
pub mod game_feed_defaults;
pub mod game_flags;
pub mod game_history;
pub mod game_meta;
pub mod game_overrides;
pub mod game_pages;
pub mod game_requests;
pub mod game_status;
pub mod game_warm;
pub mod game_wiki;
pub mod games;
pub mod geo;
pub mod hardening;
pub mod home;
pub mod hours;
pub mod hours_review;
pub mod hq;
mod hq_gate;
pub mod hq_history;
pub mod hq_suggestions;
pub mod icons;
pub mod mailer;
pub mod merge_preview;
pub mod merge_suggest;
pub mod mfa;
pub mod milestones;
pub mod name_safety;
pub mod names;
pub mod news;
pub mod paging;
pub mod polls;
pub mod presence;
pub mod profile;
pub mod realms;
pub mod retire;
pub mod seo;
pub mod sig;
pub mod ssr;
pub mod status;
pub mod steam;
pub mod steam_remap;
pub mod suggested_merge;
pub mod turnstile;
pub mod web;
pub mod week;
pub mod wow;
mod wow_forever_account;
pub mod wowchar;
pub mod wowpage;

use axum::Router;
use sqlx::PgPool;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddrV4};
use std::sync::atomic::{AtomicI64, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub use config::Config;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub cfg: Arc<Config>,
    pub steam: steam::SteamClient,
    /// Site switches cached only for this app/database.
    pub(crate) feature_cache: features::Cache,
    /// Failed logins per lower-case email (in-memory, per process).
    pub login_failures: Arc<Mutex<HashMap<String, Vec<Instant>>>>,
    /// Last zip export per user (at most one per hour).
    pub export_log: Arc<Mutex<HashMap<uuid::Uuid, Instant>>>,
    /// Live WebSocket connections for presence fan-out.
    pub hub: Arc<presence::Hub>,
    /// Rate-limit hits per key (`signup:<ip>`, `login:<ip>`, `friendreq:<user>` ...).
    pub limits: Arc<Mutex<HashMap<String, Vec<Instant>>>>,
    pub sigs: Arc<fraglink_core::signatures::SignatureDb>,
    /// Detection lists served to the desktop app.
    pub games: Arc<games::GameLists>,
    /// Staff edits to games (see `game_overrides`).
    pub overrides: Arc<game_overrides::OverrideCache>,
    /// Retired games -> successor ids (see `retire`).
    pub retired: Arc<retire::RetireCache>,
    /// WoW realm names (see `realms`).
    pub realms: Arc<realms::RealmCache>,
    /// Signed-out `GET /api/v1/home` response, short-lived (see `home`).
    pub home_public: Arc<std::sync::Mutex<Option<(std::time::Instant, serde_json::Value)>>>,
    /// Bumped by [`home::invalidate_public`] so an in-flight build is not cached.
    pub(crate) home_public_gen: Arc<AtomicU64>,
    /// Public `GET /api/v1/games/tab` response, shared for 5 minutes (see `game_pages`).
    pub games_tab: Arc<std::sync::Mutex<Option<(std::time::Instant, serde_json::Value)>>>,
    /// Built `GET /api/v1/games/catalogue` body (JSON + gzip + ETag), 5 minutes.
    pub catalogue_cache: Arc<Mutex<Option<crate::game_history::CatalogueCache>>>,
    /// The cached catalogue body read back into rows, keyed by its ETag, for the
    /// server-rendered `/games` list and games sitemap.
    pub(crate) catalogue_rows: Arc<Mutex<Option<crate::game_history::CachedRows>>>,
    /// Last public supported-game count, filled with the catalogue cache.
    pub catalogue_count: Arc<Mutex<Option<(std::time::Instant, i64)>>>,
    /// One catalogue rebuild at a time.
    pub catalogue_build: Arc<tokio::sync::Mutex<()>>,
    /// Bumped on every catalogue invalidation so an in-flight rebuild cannot
    /// republish a pre-edit list.
    pub catalogue_gen: Arc<AtomicU64>,
    /// Last seen value of the database's `catalogue_version` (command-line edits).
    pub catalogue_seen: Arc<AtomicI64>,
    /// One Games tab rebuild at a time.
    pub(crate) tab_build: Arc<tokio::sync::Mutex<()>>,
    /// beta.5: user -> (`exe:` id, their own name for it) while they play an unapproved
    /// program. In memory (resent every heartbeat); shown only to that user.
    pub own_names: Arc<std::sync::Mutex<HashMap<uuid::Uuid, (String, String)>>>,
    /// Steam app ids allowed through `GET /api/v1/art`, refreshed with the public catalogue.
    pub art_appids: Arc<Mutex<crate::home::ArtAppids>>,
    /// Public `/games/<slug>` aliases, refreshed with the catalogue.
    pub game_slugs: Arc<Mutex<crate::game_pages::SlugIndex>>,
    /// Process-wide cap on outbound store / news fetches.
    pub feed_gate: Arc<crate::game_pages::FeedGate>,
    /// Staff-started /games banner backfill. Only staff begin a run.
    pub art_backfill: Arc<crate::art_backfill::Ctl>,
    /// Signs the HQ sign-in page's CSRF tokens. New on every start.
    pub(crate) hq_key: Arc<[u8; 32]>,
}

impl AppState {
    pub fn new(db: PgPool, cfg: Config) -> Self {
        let steam = steam::SteamClient::new(&cfg);
        AppState {
            db,
            cfg: Arc::new(cfg),
            steam,
            feature_cache: features::Cache::default(),
            login_failures: Arc::new(Mutex::new(HashMap::new())),
            export_log: Arc::new(Mutex::new(HashMap::new())),
            hub: Arc::new(presence::Hub::default()),
            limits: Arc::new(Mutex::new(HashMap::new())),
            sigs: Arc::new(fraglink_core::signatures::SignatureDb::builtin()),
            games: Arc::new(games::GameLists::default()),
            overrides: Arc::new(game_overrides::OverrideCache::default()),
            retired: Arc::new(retire::RetireCache::default()),
            realms: Arc::new(realms::RealmCache::default()),
            home_public: Arc::new(std::sync::Mutex::new(None)),
            home_public_gen: Arc::new(AtomicU64::new(0)),
            games_tab: Arc::new(std::sync::Mutex::new(None)),
            catalogue_cache: Arc::new(Mutex::new(None)),
            catalogue_rows: Arc::new(Mutex::new(None)),
            catalogue_count: Arc::new(Mutex::new(None)),
            catalogue_build: Arc::new(tokio::sync::Mutex::new(())),
            catalogue_gen: Arc::new(AtomicU64::new(0)),
            catalogue_seen: Arc::new(AtomicI64::new(0)),
            tab_build: Arc::new(tokio::sync::Mutex::new(())),
            own_names: Arc::new(std::sync::Mutex::new(HashMap::new())),
            art_appids: Arc::new(Mutex::new(crate::home::ArtAppids::default())),
            game_slugs: Arc::new(Mutex::new(crate::game_pages::SlugIndex::default())),
            feed_gate: Arc::new(crate::game_pages::FeedGate::default()),
            art_backfill: crate::art_backfill::Ctl::new(),
            hq_key: Arc::new(rand::random()),
        }
    }

    /// Sliding-window rate limit: records a hit for `key` and returns an error once more than
    /// `max` hits fell inside `window`. In memory, per process (one server).
    pub fn rate_limit(
        &self,
        key: String,
        max: usize,
        window: std::time::Duration,
    ) -> error::ApiResult<()> {
        let mut m = self.limits.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() > 50_000 {
            m.retain(|_, v| {
                v.last()
                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3600))
            });
        }
        let v = m.entry(key).or_default();
        v.retain(|t| t.elapsed() < window);
        if v.len() >= max {
            return Err(error::AppError::new(
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "Too many attempts. Wait a few minutes and try again.",
            ));
        }
        v.push(Instant::now());
        Ok(())
    }
}

/// The caller's IP, as named by the trusted proxy (Caddy on localhost). Anyone else's
/// forwarding headers were already replaced by [`hardening::client_address`].
///
/// In order:
/// 1. `X-Real-IP`, if it holds one IP address (returned in canonical form). Caddy sets
///    it to the visitor's address, which `X-Forwarded-For` doesn't have behind Cloudflare.
///    A trusted proxy must always set or overwrite it, or callers could send their own.
/// 2. The last `X-Forwarded-For` entry, the one the nearest proxy added.
/// 3. `"local"`: no proxy named anyone.
pub fn client_ip(headers: &axum::http::HeaderMap) -> String {
    if let Some(ip) = real_ip(headers) {
        return ip.to_string();
    }
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "local".into())
}

/// The address in `X-Real-IP`: `1.2.3.4`, `2001:db8::1`, `[2001:db8::1]` or `1.2.3.4:5678`.
/// `None` for anything else, including repeated headers that disagree.
fn real_ip(headers: &axum::http::HeaderMap) -> Option<IpAddr> {
    let mut values = headers.get_all("x-real-ip").iter();
    let first = values.next()?;
    if values.any(|v| v != first) {
        return None;
    }
    let v = first.to_str().ok()?.trim();
    let ip = match v.strip_prefix('[') {
        Some(rest) => IpAddr::V6(rest.strip_suffix(']')?.parse().ok()?),
        None => v
            .parse()
            .ok()
            .or_else(|| v.parse::<SocketAddrV4>().ok().map(|a| (*a.ip()).into()))?,
    };
    Some(ip.to_canonical())
}

/// The key a per-IP limit counts against: the address, or the /64 for IPv6 (one home
/// connection has that whole block to rotate through).
pub fn limit_ip(ip: &str) -> String {
    match ip.parse::<IpAddr>().map(|a| a.to_canonical()) {
        Ok(IpAddr::V6(v6)) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        _ => ip.to_string(),
    }
}

/// The whole HTTP surface.
pub fn router(state: AppState) -> Router {
    admin::mark_started();
    Router::new()
        .merge(api::routes())
        .merge(crate::game_history::routes())
        .merge(crate::game_pages::routes())
        .merge(crate::game_pages::admin_routes())
        .merge(crate::game_requests::routes())
        .merge(web::routes())
        .merge(profile::routes())
        .merge(admin::routes())
        .merge(hq::routes())
        .merge(hq_history::routes())
        .merge(hq_suggestions::routes())
        .merge(detection_aliases::routes())
        .merge(merge_suggest::routes())
        .merge(news::routes())
        .merge(content::routes())
        .merge(polls::routes())
        .merge(status::routes())
        .merge(contact::routes())
        .merge(mfa::routes())
        .merge(account::routes())
        .merge(avatars::routes())
        .merge(home::routes())
        .merge(art::routes())
        .merge(connect::routes())
        .merge(wow::routes())
        .merge(wowpage::routes())
        .merge(wowchar::routes())
        .merge(seo::routes())
        .route("/api/v1/features", axum::routing::get(features::public))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            hardening::csrf,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            features::gate,
        ))
        .layer(axum::middleware::from_fn(alerts::track))
        .layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            hardening::client_address,
        ))
        .layer(axum::middleware::from_fn(hardening::security_headers))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};

    fn headers(real: &[&str], forwarded: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in real {
            h.append("x-real-ip", HeaderValue::from_str(v).unwrap());
        }
        if let Some(v) = forwarded {
            h.insert("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    }

    const XFF: Option<&str> = Some("198.51.100.1, 198.51.100.2 ");

    #[test]
    fn real_ip_wins_and_is_canonical() {
        for (sent, want) in [
            ("203.0.113.7", "203.0.113.7"),
            (" 203.0.113.7 ", "203.0.113.7"),
            ("203.0.113.7:5678", "203.0.113.7"),
            ("2001:db8::1", "2001:db8::1"),
            ("2001:0DB8:0000::0001", "2001:db8::1"),
            ("[2001:db8::1]", "2001:db8::1"),
            ("::ffff:1.2.3.4", "1.2.3.4"),
            ("[::ffff:1.2.3.4]", "1.2.3.4"),
        ] {
            assert_eq!(client_ip(&headers(&[sent], XFF)), want, "{sent}");
            assert_eq!(client_ip(&headers(&[sent], None)), want, "{sent}");
        }
    }

    #[test]
    fn a_bad_real_ip_falls_back_to_forwarded_for() {
        let long = "1".repeat(60_000);
        for sent in [
            "",
            "  ",
            "garbage",
            "local",
            "example.com",
            "203.0.113.7, 203.0.113.8",
            "203.0.113.7,",
            "[203.0.113.7]",
            "[2001:db8::1",
            "[2001:db8::1]:443",
            "203.0.113.7:99999",
            "fe80::1%eth0",
            long.as_str(),
        ] {
            assert_eq!(client_ip(&headers(&[sent], XFF)), "198.51.100.2", "{sent}");
            assert_eq!(client_ip(&headers(&[sent], None)), "local", "{sent}");
        }
        let mut h = headers(&[], XFF);
        h.insert("x-real-ip", HeaderValue::from_bytes(b"\xff").unwrap());
        assert_eq!(client_ip(&h), "198.51.100.2");
    }

    #[test]
    fn repeated_real_ip_headers_must_agree() {
        let same = headers(&["203.0.113.7", "203.0.113.7"], XFF);
        assert_eq!(client_ip(&same), "203.0.113.7");
        for sent in [["203.0.113.7", "203.0.113.8"], ["203.0.113.7", ""]] {
            assert_eq!(client_ip(&headers(&sent, XFF)), "198.51.100.2");
        }
    }

    #[test]
    fn without_real_ip_the_last_forwarded_for_entry_is_used() {
        assert_eq!(client_ip(&headers(&[], XFF)), "198.51.100.2");
        assert_eq!(client_ip(&headers(&[], Some(" "))), "local");
        assert_eq!(client_ip(&headers(&[], None)), "local");
    }

    #[test]
    fn real_ipv6_is_limited_by_its_64() {
        for sent in ["2001:db8:1:2::1", "[2001:db8:1:2:ffff::9]"] {
            let ip = client_ip(&headers(&[sent], XFF));
            assert_eq!(limit_ip(&ip), "2001:db8:1:2::/64");
        }
    }
}
