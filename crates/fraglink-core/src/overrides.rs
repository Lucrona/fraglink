//! Fraglink's own detection rules, checked before every other list (first match
//! wins). They split or merge games that share an exe by install folder: Star
//! Citizen's LIVE / PTU / EPTU channels are one game. (World of Warcraft follows
//! Discord's list as-is since 0.2.0-dev.14.) The server also appends the games an
//! admin approved from "Track this as a game?" answers (`exe:<name>.exe` ids).
//!
//! Bundled from `packages/signatures/overrides.json`; the server can publish a
//! newer copy (`GET /api/v1/games/overrides`) so a renamed beta exe can be fixed
//! without an app release.

use crate::signatures::normalize_path;
use serde::{Deserialize, Serialize};

pub const BUILTIN_JSON: &str = include_str!("../../../packages/signatures/overrides.json");

/// Programs Fraglink never recognises by itself: the retired WoW Forever beta's. It is
/// never World of Warcraft: Forever (Blizzard may reuse the names) and it is not a game
/// until the user says so, so its file name is not sent on its own. Applied to every
/// override file and to Discord's list; the user's own tags are not affected.
const NEVER_AUTO_EXES: &[&str] = &["wowb.exe", "wowb-64.exe"];

/// Whether an exe name, path pattern or `exe:` id names one of [`NEVER_AUTO_EXES`].
pub fn is_never_auto(exe: &str) -> bool {
    let e = exe.trim().to_lowercase();
    let e = e.strip_prefix("exe:").unwrap_or(&e);
    let name = e.rsplit(['/', '\\']).next().unwrap_or(e);
    NEVER_AUTO_EXES.contains(&name)
}

/// Take [`NEVER_AUTO_EXES`] out of the rules: their own `exe:` entries, their names in
/// any other rule, and rules left with no program. Used on what the server publishes and
/// on every file an app loads (a cached server copy can still carry the old rules).
pub fn strip_never_auto(rules: &mut Vec<Rule>) {
    rules.retain_mut(|r| {
        r.exes.retain(|e| !is_never_auto(e));
        !r.exes.is_empty() && !(r.id.starts_with("exe:") && is_never_auto(&r.id))
    });
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rule {
    /// Fraglink game id (stable: stats hang off it).
    pub id: String,
    pub name: String,
    /// Lower-case exe names; the process must be one of them.
    pub exes: Vec<String>,
    /// Lower-case, forward-slash path fragments (any of). Empty = any path.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Release channel inside the same game (`PTU`), informational.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OverrideFile {
    pub schema: u32,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub rules: Vec<Rule>,
    /// Detection fix-ups from Admin: a detected id (`steam:793460`, an old slug) is
    /// tracked as another game (`112_operator`). Older apps ignore this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<Alias>,
    /// beta.6: game ids staff confirmed detection for (the verified tick), on top of
    /// `verified` in games.json. Room for an Admin toggle later. Older apps ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified: Vec<String>,
    /// Set by the server: every game staff have verified. When present it is the whole
    /// answer for the tick (bundled lists are only the offline fallback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff_verified: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Alias {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub version: String,
    rules: Vec<Rule>,
    aliases: std::collections::HashMap<String, String>,
    verified: std::collections::HashSet<String>,
    staff_verified: Option<std::collections::HashSet<String>>,
}

impl Overrides {
    /// Staff confirmed detection works for this game id.
    pub fn is_verified(&self, id: &str) -> bool {
        self.verified.contains(&id.to_lowercase())
    }

    /// Whether to show the verified tick: the server's staff-verified set when this file
    /// carries one, else `bundled` (games.json) or the bundled list above.
    pub fn verified_tick(&self, id: &str, bundled: bool) -> bool {
        match &self.staff_verified {
            Some(staff) => staff.contains(&id.to_lowercase()),
            None => bundled || self.is_verified(id),
        }
    }

    pub fn builtin() -> Self {
        Self::from_json(BUILTIN_JSON).expect("bundled overrides.json must parse")
    }

    /// Parse and validate (every rule needs an id, a name and at least one exe).
    pub fn from_json(json: &str) -> anyhow::Result<Self> {
        let f: OverrideFile = serde_json::from_str(json)?;
        if f.schema != 1 {
            anyhow::bail!("overrides schema {} (want 1)", f.schema);
        }
        let mut rules = Vec::with_capacity(f.rules.len());
        for mut r in f.rules {
            if r.id.trim().is_empty() || r.name.trim().is_empty() || r.exes.is_empty() {
                anyhow::bail!("override rule {:?} needs an id, a name and exes", r.id);
            }
            r.exes = r
                .exes
                .iter()
                .map(|e| normalize_path(e.trim()).trim_start_matches('/').to_string())
                .collect();
            r.paths = r.paths.iter().map(|p| normalize_path(p.trim())).collect();
            rules.push(r);
        }
        strip_never_auto(&mut rules);
        let aliases = f
            .aliases
            .into_iter()
            .map(|a| (a.from.trim().to_lowercase(), a.to.trim().to_string()))
            .filter(|(f, t)| !f.is_empty() && !t.is_empty() && !f.eq_ignore_ascii_case(t))
            .collect();
        let verified = f
            .verified
            .iter()
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .collect();
        let staff_verified = f
            .staff_verified
            .map(|s| s.iter().map(|v| v.trim().to_lowercase()).collect());
        Ok(Overrides {
            version: f.version,
            rules,
            aliases,
            verified,
            staff_verified,
        })
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// The id a detected game is tracked under (follows Admin aliases, a few hops).
    pub fn resolve<'a>(&'a self, id: &'a str) -> &'a str {
        let mut cur = id;
        for _ in 0..4 {
            match self.aliases.get(&cur.to_lowercase()) {
                Some(t) => cur = t.as_str(),
                None => break,
            }
        }
        cur
    }

    pub fn aliases_len(&self) -> usize {
        self.aliases.len()
    }

    /// First rule matching the process. An exe entry with a folder part
    /// (`world of warcraft/_retail_/wow.exe`, like Discord's list) must match the end
    /// of the process path; a bare name matches the file name.
    pub fn match_process(&self, exe: &str, path: Option<&str>) -> Option<&Rule> {
        let exe_l = exe.to_lowercase();
        let path_n = path.map(normalize_path);
        let exe_ok = |e: &String| {
            if e.contains('/') {
                e.rsplit('/').next() == Some(exe_l.as_str())
                    && path_n
                        .as_deref()
                        .is_some_and(|p| p == e || p.ends_with(&format!("/{e}")))
            } else {
                *e == exe_l
            }
        };
        self.rules.iter().find(|r| {
            r.exes.iter().any(exe_ok)
                && (r.paths.is_empty()
                    || path_n
                        .as_deref()
                        .is_some_and(|p| r.paths.iter().any(|f| p.contains(f.as_str()))))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(exe: &str, path: &str) -> Option<(String, Option<String>)> {
        Overrides::builtin()
            .match_process(exe, Some(path))
            .map(|r| (r.id.clone(), r.channel.clone()))
    }

    #[test]
    fn wow_is_left_to_the_signatures_and_discord_list() {
        // 0.2.0-dev.14: WoW follows Discord's list as-is, no folder rules of our own.
        let o = Overrides::builtin();
        for (exe, p) in [
            (
                "Wow.exe",
                r"E:\Battle.net Games\World of Warcraft\_retail_\Wow.exe",
            ),
            ("WowClassic.exe", r"C:\WoW\_classic_era_\WowClassic.exe"),
            ("WowT.exe", r"C:\WoW\_ptr_\WowT.exe"),
        ] {
            assert!(o.match_process(exe, Some(p)).is_none(), "{p}");
        }
        // no rule for the retired Forever beta's program, wherever it runs
        for p in [
            r"E:\Battle.net Games\World of Warcraft\_classic_beta_\WowB.exe",
            r"E:\Battle.net Games\World of Warcraft\_forever_\WowB-64.exe",
        ] {
            let exe = p.rsplit('\\').next().unwrap();
            assert_eq!(id(exe, p), None, "{p}");
        }
    }

    /// A cached copy of an older server file still has these rules: they are dropped.
    #[test]
    fn retired_beta_rules_are_dropped_from_any_file() {
        let o = Overrides::from_json(
            r#"{"schema":1,"version":"t","rules":[
              {"id":"exe:wowb.exe","name":"Unlisted game","exes":["WowB-64.exe"]},
              {"id":"exe:wowb.exe","name":"Unlisted game","exes":["other.exe"]},
              {"id":"wow_forever","name":"F","exes":["_forever_/wowb.exe"]},
              {"id":"a","name":"A","exes":["wowb.exe","a.exe"]}]}"#,
        )
        .unwrap();
        assert_eq!(o.rules().len(), 1);
        assert_eq!(
            (o.rules()[0].id.as_str(), o.rules()[0].exes.len()),
            ("a", 1)
        );
    }

    /// The Admin > Detection path rule the server sends (`_forever_/wow.exe`): checked
    /// before the signatures, so it fixes Forever on apps that predate the games.json fix.
    #[test]
    fn server_path_rule_claims_forever_wow_exe() {
        let o = Overrides::from_json(
            r#"{"schema":1,"version":"t","rules":[{"id":"wow_forever","name":"World of Warcraft: Forever","exes":["_forever_/wow.exe"]}]}"#,
        )
        .unwrap();
        let root = r"E:\Battle.net Games\World of Warcraft";
        let hit = |exe: &str, dir: &str| {
            o.match_process(exe, Some(&format!(r"{root}\{dir}\{exe}")))
                .map(|r| r.id.clone())
        };
        assert_eq!(hit("Wow.exe", "_forever_").as_deref(), Some("wow_forever"));
        assert_eq!(hit("WOW.EXE", "_forever_").as_deref(), Some("wow_forever"));
        assert_eq!(hit("Wow.exe", "_retail_"), None);
        assert_eq!(hit("Wow-64.exe", "_forever_"), None);
    }

    #[test]
    fn star_citizen_channels_are_one_game() {
        let root = r"C:\Program Files\Roberts Space Industries\StarCitizen";
        for (ch, want) in [("LIVE", "LIVE"), ("PTU", "PTU"), ("EPTU", "EPTU")] {
            let p = format!(r"{root}\{ch}\Bin64\StarCitizen.exe");
            assert_eq!(
                id("StarCitizen.exe", &p),
                Some(("star_citizen".into(), Some(want.into())))
            );
        }
        assert_eq!(
            id("StarCitizen.exe", r"D:\SC\Bin64\StarCitizen.exe"),
            Some(("star_citizen".into(), None))
        );
    }

    #[test]
    fn path_fragment_exes_and_aliases() {
        let o = Overrides::from_json(
            r#"{"schema":1,"version":"x","rules":[
              {"id":"wow_forever","name":"World of Warcraft: Forever","exes":["World of Warcraft/_forever_/Wow.exe"]}],
              "aliases":[{"from":"steam:793460","to":"112_operator"},{"from":"a","to":"b"},{"from":"b","to":"c"}]}"#,
        )
        .unwrap();
        let m = |p: &str| o.match_process("Wow.exe", Some(p)).map(|r| r.id.clone());
        assert_eq!(
            m(r"E:\Games\World of Warcraft\_forever_\Wow.exe").as_deref(),
            Some("wow_forever")
        );
        assert_eq!(m(r"E:\Games\World of Warcraft\_retail_\Wow.exe"), None);
        assert_eq!(m(r"E:\Games\Not World of Warcraft\_forever_\Wow.exe"), None);
        assert!(o.match_process("Wow.exe", None).is_none());
        assert_eq!(o.resolve("steam:793460"), "112_operator");
        assert_eq!(o.resolve("STEAM:793460"), "112_operator");
        assert_eq!(o.resolve("a"), "c");
        assert_eq!(o.resolve("wow"), "wow");
        // older files without aliases still parse
        assert_eq!(Overrides::builtin().aliases_len(), 0);
    }

    #[test]
    fn rejects_bad_files() {
        assert!(Overrides::from_json(r#"{"schema":2,"version":"x","rules":[]}"#).is_err());
        assert!(Overrides::from_json(
            r#"{"schema":1,"version":"x","rules":[{"id":"a","name":"A","exes":[]}]}"#
        )
        .is_err());
        let o = Overrides::from_json(
            r#"{"schema":1,"version":"x","rules":[{"id":"a","name":"A","exes":["NEW.EXE"],"paths":["\\Foo\\"]}]}"#,
        )
        .unwrap();
        assert_eq!(
            o.match_process("new.exe", Some(r"C:\foo\new.exe"))
                .unwrap()
                .id,
            "a"
        );
    }
}

#[cfg(test)]
mod verified_tests {
    use super::Overrides;

    #[test]
    fn verified_ticks_start_list() {
        let o = Overrides::builtin();
        assert!(o.is_verified("112_operator") && o.is_verified("STEAM:793460"));
        assert!(!o.is_verified("cs2"));
        let s = crate::signatures::SignatureDb::builtin();
        let v: Vec<_> = s
            .games()
            .iter()
            .filter(|g| g.verified)
            .map(|g| g.id.as_str())
            .collect();
        for id in ["wow", "hearthstone", "marvel_rivals", "star_citizen"] {
            assert!(v.contains(&id), "{id}");
        }
        assert_eq!(v.len(), 4);
        // older server copies without the field still parse
        let old = Overrides::from_json(r#"{"schema":1,"version":"t","rules":[]}"#).unwrap();
        assert!(!old.is_verified("112_operator"));
    }

    #[test]
    fn staff_set_wins_over_bundled_ticks() {
        // no staff set (offline, or an older server): bundled lists
        assert!(Overrides::builtin().verified_tick("wow", true));
        assert!(Overrides::builtin().verified_tick("112_operator", false));
        let staff = Overrides::from_json(
            r#"{"schema":1,"version":"t","rules":[],"staff_verified":["CS2"]}"#,
        )
        .unwrap();
        assert!(staff.verified_tick("cs2", false));
        assert!(!staff.verified_tick("wow", true), "staff removed it");
    }
}
