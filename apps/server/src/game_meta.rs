//! Shared public game metadata for `/games`, the home `#1` card, and `/games/<slug>`.
//!
//! Field-by-field precedence: non-empty admin override (`game_page_meta`) → cached
//! store/wiki details (`game_feed_cache.details_json`) → trusted catalogue genre
//! from the bundled signatures → unknown. Lookups are batched; page render never
//! makes outbound HTTP calls.

use crate::error::ApiResult;
use crate::game_pages::{info_from_details, InfoBits};
use crate::AppState;
use serde_json::Value;
use sqlx::PgPool;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct GameMeta {
    pub genres: Option<String>,
    pub platforms: Option<String>,
    pub developer: Option<String>,
    pub publisher: Option<String>,
    pub release_date: Option<String>,
}

impl GameMeta {
    pub fn genre_label(&self) -> Option<&str> {
        self.genres
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

fn nonempty(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn pick(admin: Option<&str>, cached: Option<&str>, catalogue: Option<&str>) -> Option<String> {
    nonempty(admin)
        .or_else(|| nonempty(cached))
        .or_else(|| nonempty(catalogue))
}

fn pretty_catalogue_genre(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mmo" => "MMO".into(),
        "fps" => "FPS".into(),
        "rpg" => "RPG".into(),
        "moba" => "MOBA".into(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        }
    }
}

fn catalogue_genre(game_id: &str) -> Option<String> {
    crate::steam::sigs()
        .get(game_id)
        .and_then(|g| g.genre.as_deref())
        .map(pretty_catalogue_genre)
        .filter(|s| !s.is_empty())
}

fn from_cache(details: Option<&Value>, ok: Option<bool>) -> InfoBits {
    if ok != Some(true) {
        return InfoBits::default();
    }
    let Some(v) = details else {
        return InfoBits::default();
    };
    let info = info_from_details(v);
    if v.get("kind").and_then(|k| k.as_str()) == Some("wiki") {
        crate::game_wiki::tidy_info(info)
    } else {
        info
    }
}

fn merge_one(
    game_id: &str,
    admin: Option<&(
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    )>,
    cache: Option<&(Option<Value>, Option<bool>)>,
) -> GameMeta {
    let parsed = cache
        .map(|(j, ok)| from_cache(j.as_ref(), *ok))
        .unwrap_or_default();
    let cat_genre = catalogue_genre(game_id);
    GameMeta {
        genres: pick(
            admin.and_then(|a| a.0.as_deref()),
            parsed.genres.as_deref(),
            cat_genre.as_deref(),
        ),
        platforms: pick(
            admin.and_then(|a| a.1.as_deref()),
            parsed.platforms.as_deref(),
            None,
        ),
        developer: pick(
            admin.and_then(|a| a.2.as_deref()),
            parsed.developer.as_deref(),
            None,
        ),
        publisher: pick(
            admin.and_then(|a| a.3.as_deref()),
            parsed.publisher.as_deref(),
            None,
        ),
        release_date: pick(
            admin.and_then(|a| a.4.as_deref()),
            parsed.release_date.as_deref(),
            None,
        ),
    }
}

/// Genres and platforms for the public catalogue. Reads only those JSON keys
/// from the store/wiki cache so a full `/games` list does not load every
/// screenshot, movie and description blob.
pub async fn resolve_catalogue_fields(
    db: &PgPool,
    ids: &[String],
) -> ApiResult<HashMap<String, (Option<String>, Option<String>)>> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let admin_rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT game_id, genres, platforms FROM game_page_meta WHERE game_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(db)
    .await?;
    let cache_rows: Vec<(
        String,
        Option<bool>,
        Option<String>,
        Option<Value>,
        Option<Value>,
    )> = sqlx::query_as(
        "SELECT game_id, details_ok, details_json->>'kind',
                COALESCE(details_json->'genres', details_json#>'{data,genres}'),
                COALESCE(details_json->'platforms', details_json#>'{data,platforms}')
         FROM game_feed_cache WHERE game_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(db)
    .await?;
    let mut admin = HashMap::new();
    for (id, genres, platforms) in admin_rows {
        admin.insert(id, (genres, platforms));
    }
    let mut cache = HashMap::new();
    for (id, ok, kind, genres, platforms) in cache_rows {
        cache.insert(id, (ok, kind, genres, platforms));
    }
    for id in ids {
        let admin_row = admin.get(id);
        let parsed = cache.get(id).and_then(|(ok, kind, genres, platforms)| {
            if *ok != Some(true) {
                return None;
            }
            let mut obj = serde_json::Map::new();
            if let Some(g) = genres {
                obj.insert("genres".into(), g.clone());
            }
            if let Some(p) = platforms {
                obj.insert("platforms".into(), p.clone());
            }
            if kind.as_deref() == Some("wiki") {
                obj.insert("kind".into(), Value::String("wiki".into()));
            }
            let info = crate::game_pages::info_from_details(&Value::Object(obj));
            Some(if kind.as_deref() == Some("wiki") {
                crate::game_wiki::tidy_info(info)
            } else {
                info
            })
        });
        let cat_genre = catalogue_genre(id);
        let genres = pick(
            admin_row.and_then(|a| a.0.as_deref()),
            parsed.as_ref().and_then(|p| p.genres.as_deref()),
            cat_genre.as_deref(),
        );
        let platforms = pick(
            admin_row.and_then(|a| a.1.as_deref()),
            parsed.as_ref().and_then(|p| p.platforms.as_deref()),
            None,
        );
        out.insert(id.clone(), (genres, platforms));
    }
    Ok(out)
}

/// Resolve metadata for many game ids in two SQL queries.
pub async fn resolve_many(db: &PgPool, ids: &[String]) -> ApiResult<HashMap<String, GameMeta>> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let admin_rows: Vec<(
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = match sqlx::query_as(
        "SELECT game_id, genres, platforms, developer, publisher, release_date
         FROM game_page_meta WHERE game_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(db)
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(error = %e, "game metadata admin lookup failed");
            return Err(e.into());
        }
    };
    let cache_rows: Vec<(String, Option<Value>, Option<bool>)> = match sqlx::query_as(
        "SELECT game_id, details_json, details_ok FROM game_feed_cache WHERE game_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(db)
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(error = %e, "game metadata cache lookup failed");
            return Err(e.into());
        }
    };
    let mut admin = HashMap::new();
    for (id, genres, platforms, developer, publisher, release_date) in admin_rows {
        admin.insert(id, (genres, platforms, developer, publisher, release_date));
    }
    let mut cache = HashMap::new();
    for (id, json, ok) in cache_rows {
        cache.insert(id, (json, ok));
    }
    for id in ids {
        out.insert(id.clone(), merge_one(id, admin.get(id), cache.get(id)));
    }
    Ok(out)
}

pub async fn resolve_one(st: &AppState, game_id: &str) -> ApiResult<GameMeta> {
    let map = resolve_many(&st.db, &[game_id.to_string()]).await?;
    Ok(map.get(game_id).cloned().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn field_precedence_prefers_admin_then_cache_then_catalogue() {
        let admin = (
            Some("Action, Racing".into()),
            None,
            Some("Admin Dev".into()),
            None,
            None,
        );
        let cache = (
            Some(json!({
                "developers": ["Cache Dev"],
                "genres": [{"description": "Adventure"}],
                "release_date": {"date": "1 Jan, 2020"},
                "platforms": {"windows": true}
            })),
            Some(true),
        );
        let meta = merge_one("cs2", Some(&admin), Some(&cache));
        assert_eq!(meta.genres.as_deref(), Some("Action, Racing"));
        assert_eq!(meta.developer.as_deref(), Some("Admin Dev"));
        assert_eq!(meta.release_date.as_deref(), Some("1 Jan, 2020"));
        assert_eq!(meta.platforms.as_deref(), Some("Windows"));
    }

    #[test]
    fn empty_admin_falls_through_to_cache_and_catalogue() {
        let cache = (
            Some(json!({
                "developer": "Valve",
                "genres": "Action, Free To Play"
            })),
            Some(true),
        );
        let meta = merge_one("cs2", None, Some(&cache));
        assert_eq!(meta.developer.as_deref(), Some("Valve"));
        assert_eq!(meta.genres.as_deref(), Some("Action, Free To Play"));

        let wow = merge_one("wow", None, None);
        assert_eq!(wow.genres.as_deref(), Some("MMO"));
    }

    #[test]
    fn unknown_when_every_tier_is_empty() {
        let meta = merge_one("definitely-not-a-real-game-id", None, None);
        assert!(meta.genres.is_none());
        assert!(meta.developer.is_none());
    }
}
