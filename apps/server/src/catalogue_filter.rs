//! Automatic hide rules for the public Games page and search.
//!
//! Adult games (Steam content descriptors 3 and 4, plus obvious name cues) and
//! junk (demos/playtests, tools, soundtracks, companion apps, bogus names) stay
//! off `/games` and search. Staff can force hide or force show per game via
//! `game_overrides.catalogue_listing`. This does not change hours, profiles, or
//! the "Hide from public / Playing a game" presence flag.

use crate::error::ApiResult;
use crate::game_overrides::{CatalogueListing, GameOverride};
use crate::AppState;
use serde::Serialize;
use serde_json::Value;

/// Steam: Adult Only Sexual Content. Users must confirm they are 18+.
pub const STEAM_ADULT_ONLY_SEXUAL: i32 = 3;
/// Steam: Frequent / Gratuitous Nudity or Sexual Content. Also 18+ gated.
pub const STEAM_FREQUENT_NUDITY_OR_SEXUAL: i32 = 4;

/// Steam store types that are not a playable game. `demo` is handled by name
/// (some catalogue rows point at a demo app id but use the full game's name).
/// `dlc`, `mod`, and `advertising` are not used: live catalogue rows with those
/// types are often the real game with a mismatched app id.
const JUNK_STEAM_TYPES: &[&str] = &["music", "tool", "config", "video"];

#[derive(Clone, Debug, Default)]
pub struct Signals<'a> {
    pub name: &'a str,
    pub steam_name: Option<&'a str>,
    pub steam_type: Option<&'a str>,
    pub content_descriptors: &'a [i32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideReason {
    AdultSteam,
    AdultName,
    Demo,
    JunkType,
    JunkName,
    BogusName,
}

impl HideReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AdultSteam => "adult content on the Steam store",
            Self::AdultName => "the name looks like an adult title",
            Self::Demo => "it's a demo or playtest",
            Self::JunkType => "Steam lists it as a tool, soundtrack or similar, not a game",
            Self::JunkName => "the name looks like a tool, soundtrack or companion app",
            Self::BogusName => "the name doesn't look like a real game",
        }
    }
}

/// Why automatic rules would hide a game, if they would.
pub fn auto_hide(s: &Signals<'_>) -> Option<HideReason> {
    if has_adult_descriptor(s.content_descriptors) {
        return Some(HideReason::AdultSteam);
    }
    if looks_adult(s.name) || s.steam_name.is_some_and(looks_adult) {
        return Some(HideReason::AdultName);
    }
    if looks_like_demo(s.name) {
        // Only the public name. A demo store name with a full-game catalogue
        // name means the Steam id is probably the demo of a real game.
        return Some(HideReason::Demo);
    }
    if s.steam_type
        .is_some_and(|t| JUNK_STEAM_TYPES.iter().any(|x| x.eq_ignore_ascii_case(t)))
    {
        return Some(HideReason::JunkType);
    }
    if looks_junk(s.name) || s.steam_name.is_some_and(looks_junk) {
        return Some(HideReason::JunkName);
    }
    if looks_bogus(s.name) {
        return Some(HideReason::BogusName);
    }
    None
}

/// True when the game should appear on the public Games page and in search.
pub fn show_on_games_page(s: &Signals<'_>, listing: CatalogueListing) -> bool {
    match listing {
        CatalogueListing::Hide => false,
        CatalogueListing::Show => true,
        CatalogueListing::Auto => auto_hide(s).is_none(),
    }
}

/// For a game staff marked "not 18+": the adult checks are skipped, the demo and
/// junk checks still apply.
pub fn show_on_games_page_not_adult(s: &Signals<'_>, listing: CatalogueListing) -> bool {
    match listing {
        CatalogueListing::Hide => false,
        CatalogueListing::Show => true,
        CatalogueListing::Auto => {
            !(looks_like_demo(s.name)
                || s.steam_type
                    .is_some_and(|t| JUNK_STEAM_TYPES.iter().any(|x| x.eq_ignore_ascii_case(t)))
                || looks_junk(s.name)
                || s.steam_name.is_some_and(looks_junk)
                || looks_bogus(s.name))
        }
    }
}

pub fn has_adult_descriptor(ids: &[i32]) -> bool {
    ids.iter()
        .any(|&id| id == STEAM_ADULT_ONLY_SEXUAL || id == STEAM_FREQUENT_NUDITY_OR_SEXUAL)
}

fn looks_like_demo(name: &str) -> bool {
    contains_token(name, "demo")
        || contains_token(name, "playtest")
        || contains_phrase(name, "public test")
        || contains_phrase(name, "playable teaser")
        || contains_phrase(name, "gameplay demo")
        || contains_phrase(name, "1-shot demo")
        || contains_phrase(name, "1 shot demo")
        // Common store translations of "demo" / "trial edition".
        || contains_phrase(name, "демо-версия")
        || contains_phrase(name, "демоверсия")
        || contains_phrase(name, "демо версия")
        || contains_phrase(name, "体験版")
        || contains_phrase(name, "體驗版")
        || contains_phrase(name, "体验版")
        || contains_phrase(name, "試玩版")
        || contains_phrase(name, "체험판")
        || contains_phrase(name, "デモ版")
}

pub(crate) fn looks_adult(name: &str) -> bool {
    const WORDS: &[&str] = &[
        "hentai", "eroge", "nsfw", "porn", "porno", "nukige", "ecchi", "futa", "oppai", "ntr",
        "r-18", "18+",
    ];
    WORDS.iter().any(|w| contains_token(name, w))
        || contains_phrase(name, "adult only")
        || contains_phrase(name, "adult game")
        || contains_phrase(name, "adult visual")
        || contains_phrase(name, "erotic visual")
}

fn looks_junk(name: &str) -> bool {
    contains_token(name, "soundtrack")
        || contains_phrase(name, "sound track")
        || contains_phrase(name, "original soundtrack")
        || contains_token(name, "ost")
        || contains_phrase(name, "dedicated server")
        || contains_phrase(name, "server files")
        || contains_token(name, "sdk")
        || contains_phrase(name, "authoring tools")
        || contains_phrase(name, "authoring tool")
        || contains_phrase(name, "workshop tools")
        || contains_phrase(name, "mod tools")
        || contains_phrase(name, "modding tools")
        || contains_phrase(name, "creation kit")
        || contains_phrase(name, "level editor")
        || contains_phrase(name, "map editor")
        || contains_phrase(name, "developer tools")
        || contains_phrase(name, "companion app")
        || contains_phrase(name, "character creator")
        || contains_phrase(name, "steamworks common redistributables")
        || contains_token(name, "vcredist")
        || contains_phrase(name, "visual c++ redistributable")
        || (contains_token(name, "benchmark") && !contains_token(name, "game"))
}

fn looks_bogus(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() {
        return false;
    }
    let lower = n.to_lowercase();
    matches!(
        lower.as_str(),
        "test"
            | "test app"
            | "testing app"
            | "asdf"
            | "asdfg"
            | "qwer"
            | "qwerty"
            | "xxx"
            | "untitled"
            | "new game"
            | "lorem"
            | "lorem ipsum"
            | "asdasd"
    )
}

/// Case-insensitive token match with alphanumeric boundaries (`Ghost` is not `ost`).
fn contains_token(hay: &str, token: &str) -> bool {
    contains_phrase(hay, token)
}

fn contains_phrase(hay: &str, phrase: &str) -> bool {
    let hay: Vec<char> = hay.to_lowercase().chars().collect();
    let pat: Vec<char> = phrase.to_lowercase().chars().collect();
    if pat.is_empty() || hay.len() < pat.len() {
        return false;
    }
    for i in 0..=hay.len() - pat.len() {
        if hay[i..i + pat.len()] == pat[..] {
            // ASCII word boundaries only: CJK "体験版" must match inside "特別体験版".
            let left_ok = i == 0 || !hay[i - 1].is_ascii_alphanumeric();
            let right_ok =
                i + pat.len() == hay.len() || !hay[i + pat.len()].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

pub fn parse_descriptor_ids(v: &Value) -> Vec<i32> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_i64().map(|n| n as i32))
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, Serialize)]
pub struct CatalogueInspect {
    pub listing: CatalogueListing,
    pub would_hide: bool,
    pub reason: Option<&'static str>,
}

/// Staff view: what automatic rules think, plus the stored override.
pub async fn inspect(st: &AppState, game_id: &str, name: &str) -> ApiResult<CatalogueInspect> {
    let listing = crate::game_overrides::current(st)
        .await?
        .get(game_id)
        .map(GameOverride::listing)
        .unwrap_or_default();
    let row: Option<(Option<String>, Option<String>, Option<Value>)> = sqlx::query_as(
        "SELECT details_json->>'type', details_json->>'name',
                details_json->'content_descriptors'->'ids'
         FROM game_feed_cache
         WHERE game_id = $1 AND details_json IS NOT NULL",
    )
    .bind(game_id)
    .fetch_optional(&st.db)
    .await?;
    let (typ, steam_name, ids_v) = row.unwrap_or((None, None, None));
    let ids = ids_v.as_ref().map(parse_descriptor_ids).unwrap_or_default();
    let signals = Signals {
        name,
        steam_name: steam_name.as_deref(),
        steam_type: typ.as_deref(),
        content_descriptors: &ids,
    };
    let reason = auto_hide(&signals);
    Ok(CatalogueInspect {
        listing,
        would_hide: reason.is_some(),
        reason: reason.map(HideReason::as_str),
    })
}

/// Steam store facts used when filtering the public list. One query for the lot.
/// `details_json` is only written by a successful fetch, so a later failed refresh
/// (`details_ok = false`) must not drop it: adult and demo titles would reappear.
pub async fn load_store_signals(
    st: &AppState,
) -> ApiResult<std::collections::HashMap<String, StoreSignals>> {
    let rows: Vec<(String, Option<String>, Option<String>, Option<Value>)> = sqlx::query_as(
        "SELECT game_id, details_json->>'type', details_json->>'name',
                details_json->'content_descriptors'->'ids'
         FROM game_feed_cache
         WHERE details_json IS NOT NULL",
    )
    .fetch_all(&st.db)
    .await?;
    let mut out = std::collections::HashMap::with_capacity(rows.len());
    for (id, typ, steam_name, ids_v) in rows {
        out.insert(
            id,
            StoreSignals {
                typ,
                steam_name,
                descriptors: ids_v.as_ref().map(parse_descriptor_ids).unwrap_or_default(),
            },
        );
    }
    Ok(out)
}

#[derive(Clone, Debug, Default)]
pub struct StoreSignals {
    pub typ: Option<String>,
    pub steam_name: Option<String>,
    pub descriptors: Vec<i32>,
}

impl StoreSignals {
    pub fn signals<'a>(&'a self, name: &'a str) -> Signals<'a> {
        Signals {
            name,
            steam_name: self.steam_name.as_deref(),
            steam_type: self.typ.as_deref(),
            content_descriptors: &self.descriptors,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sig(name: &str) -> Signals<'_> {
        Signals {
            name,
            ..Signals::default()
        }
    }

    #[test]
    fn adult_steam_flags_only_3_and_4() {
        assert_eq!(
            auto_hide(&Signals {
                name: "CS2",
                content_descriptors: &[2, 5],
                ..Signals::default()
            }),
            None,
            "violence + general mature must not hide CS2"
        );
        assert_eq!(
            auto_hide(&Signals {
                name: "Skyrim",
                content_descriptors: &[1, 5],
                ..Signals::default()
            }),
            None,
            "some nudity is not enough"
        );
        assert_eq!(
            auto_hide(&Signals {
                name: "Being a DIK",
                content_descriptors: &[1, 3, 4, 5],
                ..Signals::default()
            }),
            Some(HideReason::AdultSteam)
        );
        assert_eq!(
            auto_hide(&Signals {
                name: "Bare Witness",
                content_descriptors: &[1, 4, 5],
                ..Signals::default()
            }),
            Some(HideReason::AdultSteam)
        );
    }

    #[test]
    fn adult_name_and_ost_boundaries() {
        assert_eq!(
            auto_hide(&sig("Hentai Memory")),
            Some(HideReason::AdultName)
        );
        assert_eq!(auto_hide(&sig("Ghost of Tsushima")), None);
        assert_eq!(auto_hide(&sig("Lost Odyssey")), None);
        assert_eq!(
            auto_hide(&sig("Cool Game Official Soundtrack")),
            Some(HideReason::JunkName)
        );
        assert_eq!(auto_hide(&sig("Game OST")), Some(HideReason::JunkName));
    }

    #[test]
    fn demo_uses_catalogue_name_not_mismatched_store_name() {
        assert_eq!(auto_hide(&sig("Brotato Demo")), Some(HideReason::Demo));
        assert_eq!(
            auto_hide(&Signals {
                name: "Little Nightmares II",
                steam_name: Some("Little Nightmares II Demo"),
                steam_type: Some("demo"),
                ..Signals::default()
            }),
            None,
            "full game name with a demo app id stays listed"
        );
        assert_eq!(auto_hide(&sig("Trailer Park Boys: Grea$y Money")), None);
        assert_eq!(
            auto_hide(&sig("Gothic: Playable Teaser")),
            Some(HideReason::Demo)
        );
        assert_eq!(auto_hide(&sig("Minigame Madness")), None);
        assert_eq!(
            auto_hide(&sig("Little Nightmares III - Демо-версия")),
            Some(HideReason::Demo)
        );
        assert_eq!(auto_hide(&sig("仁王３ 体験版")), Some(HideReason::Demo));
        assert_eq!(
            auto_hide(&sig("魔法少女ノ魔女裁判 死遊体験版")),
            Some(HideReason::Demo)
        );
        assert_eq!(auto_hide(&sig("Democracy 4")), None);
        assert_eq!(auto_hide(&sig("Demon Turf")), None);
    }

    #[test]
    fn junk_types_and_companion() {
        assert_eq!(
            auto_hide(&Signals {
                name: "Some SDK",
                steam_type: Some("tool"),
                ..Signals::default()
            }),
            Some(HideReason::JunkType)
        );
        assert_eq!(
            auto_hide(&Signals {
                name: "Enderal: Forgotten Stories",
                steam_type: Some("mod"),
                ..Signals::default()
            }),
            None
        );
        assert_eq!(
            auto_hide(&Signals {
                name: "Paladins",
                steam_type: Some("dlc"),
                ..Signals::default()
            }),
            None
        );
        assert_eq!(
            auto_hide(&sig("How 2 Escape - Companion App")),
            Some(HideReason::JunkName)
        );
        assert_eq!(
            auto_hide(&sig("Skyrim Special Edition: Creation Kit")),
            Some(HideReason::JunkName)
        );
        assert_eq!(
            auto_hide(&sig("Halo Level Editor")),
            Some(HideReason::JunkName)
        );
        assert_eq!(
            auto_hide(&sig(" Warcraft III World Map Editor ")),
            Some(HideReason::JunkName)
        );
        // Real games, including ones with kit/mod/level in the name, stay listed.
        assert_eq!(
            auto_hide(&sig("The Elder Scrolls V: Skyrim Special Edition")),
            None
        );
        assert_eq!(auto_hide(&sig("Garry's Mod")), None);
        assert_eq!(auto_hide(&sig("Next Level")), None);
        assert_eq!(auto_hide(&sig("Kitaria Fables")), None);
        assert_eq!(auto_hide(&sig("test")), Some(HideReason::BogusName));
        assert_eq!(auto_hide(&sig("Counter-Strike 2")), None);
    }

    #[test]
    fn listing_override() {
        let adult = Signals {
            name: "Being a DIK",
            content_descriptors: &[3, 4],
            ..Signals::default()
        };
        assert!(!show_on_games_page(&adult, CatalogueListing::Auto));
        assert!(!show_on_games_page(&adult, CatalogueListing::Hide));
        assert!(show_on_games_page(&adult, CatalogueListing::Show));
        let normal = sig("Stardew Valley");
        assert!(show_on_games_page(&normal, CatalogueListing::Auto));
        assert!(!show_on_games_page(&normal, CatalogueListing::Hide));
    }
}
