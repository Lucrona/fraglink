//! "What's new" after an update: the installed version's section of the repo's
//! CHANGELOG.md, compiled in, so the pop-up always matches the changelog.
//! Only player notes are shown: the Features / Improvements / Fixes headings (or their older
//! names), and nothing that reads as staff-only.

use serde::Serialize;

const CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct WhatsNew {
    pub version: String,
    /// `YYYY-MM-DD` from the changelog heading.
    pub date: String,
    pub new: Vec<String>,
    pub changes: Vec<String>,
    pub fixes: Vec<String>,
}

const PRIVATE: [&str; 7] = [
    "server",
    "infrastructure",
    "security",
    "internal",
    "deploy",
    "admin",
    "hq",
];

/// Whether a line is tagged, labelled or worded as something for staff.
fn staff_only(text: &str) -> bool {
    let t = text
        .to_lowercase()
        // what the installer doesn't ask players for
        .replace("admin prompt", "")
        .replace("admin rights", "");
    let start = t.trim_start_matches(['-', ' ', '\t', '*', '_', '`']);
    let unknown_tag = start.strip_prefix('[').is_some_and(|rest| {
        rest.split_once(']').is_none_or(|(tag, after)| {
            !after.starts_with('(') && !["feature", "improvement", "fix"].contains(&tag)
        })
    });
    let label = start
        .split_once(':')
        .is_some_and(|(head, _)| PRIVATE.contains(&head.trim_matches(['*', '_', ' '])));
    unknown_tag
        || label
        || t.contains("/api/")
        || PRIVATE.iter().any(|p| t.contains(&format!("[{p}]")))
        || t.split(|c: char| !c.is_alphanumeric()).any(|w| {
            matches!(w, "hq" | "admin" | "admins" | "migration" | "migrations")
                || w.starts_with("deploy")
        })
}

/// Which list a public heading fills: new, changes or fixes.
fn bucket(heading: &str) -> Option<usize> {
    match heading {
        "Features" | "New" | "Added" => Some(0),
        "Improvements" | "Changes" | "Changed" => Some(1),
        "Fixes" | "Fixed" => Some(2),
        _ => None,
    }
}

/// The section `## [version] - date` of `text`, or None when there isn't one.
///
/// Fails closed: any unindented line that isn't a bullet or a public heading ends the public
/// part, and a comment or code block ends the section.
pub fn parse(text: &str, version: &str) -> Option<WhatsNew> {
    let head = format!("## [{version}]");
    let mut lines = text.lines();
    let first = lines.find(|l| l.starts_with(&head))?;
    let mut w = WhatsNew {
        version: version.to_string(),
        date: first[head.len()..]
            .trim()
            .trim_start_matches('-')
            .trim()
            .to_string(),
        ..Default::default()
    };
    // (heading, bullet with its indented lines)
    let mut items: Vec<(usize, String)> = Vec::new();
    let mut heading = None;
    let mut open = false; // whether indented lines belong to the last item
    for l in lines {
        let inner = l.trim_start_matches(['-', '*', '+', ' ', '\t']);
        if l.starts_with("## ")
            || l.contains("<!--")
            || inner.starts_with("```")
            || inner.starts_with("~~~")
        {
            break;
        }
        if l.trim().is_empty() {
            continue;
        }
        if let Some(item) = l.strip_prefix("- ") {
            open = heading.is_some();
            if let Some(h) = heading {
                items.push((h, item.trim().to_string()));
            }
        } else if l.starts_with([' ', '\t']) && !l.trim_start().starts_with(['#', '<']) {
            if let (true, Some((_, item))) = (open, items.last_mut()) {
                let more = l.trim();
                item.push(' ');
                item.push_str(more.strip_prefix("- ").unwrap_or(more));
                // a private sub-bullet hides the whole bullet
                if staff_only(more) {
                    items.pop();
                    open = false;
                }
            }
        } else {
            open = false;
            heading = l.strip_prefix("### ").and_then(|h| bucket(h.trim()));
        }
    }
    for (h, item) in items {
        if staff_only(&item) {
            continue;
        }
        match h {
            0 => w.new.push(item),
            1 => w.changes.push(item),
            _ => w.fixes.push(item),
        }
    }
    Some(w)
}

/// What's new in this build.
pub fn current() -> Option<WhatsNew> {
    parse(CHANGELOG, env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_version_has_changelog_notes() {
        let w = current().expect("CHANGELOG.md needs a section for this version");
        assert_eq!(w.date.len(), 10, "date like 2026-11-02: {:?}", w.date);
        assert!(w.new.len() + w.changes.len() + w.fixes.len() > 0);
    }

    /// CHANGELOG.md is public: player notes only.
    #[test]
    fn changelog_holds_only_player_notes() {
        for (n, l) in CHANGELOG.lines().enumerate() {
            let at = format!("CHANGELOG.md:{}: {l}", n + 1);
            if l.trim_start().starts_with('#') {
                assert!(
                    l == "# Changelog"
                        || l.starts_with("## [")
                        || ["### Features", "### Improvements", "### Fixes"].contains(&l),
                    "not a public heading, {at}"
                );
                continue;
            }
            assert!(!staff_only(l), "internal marker, {at}");
            let markers = [
                "<!--",
                "```",
                "~~~",
                "fraglink-server ",
                "scripts/",
                "cargo ",
            ];
            for marker in markers {
                assert!(!l.contains(marker), "{marker:?} in {at}");
            }
        }
    }

    #[test]
    fn every_bullet_reaches_the_popup() {
        for section in CHANGELOG.split("\n## [").skip(1) {
            let version = section.split(']').next().unwrap();
            let w = parse(CHANGELOG, version).unwrap();
            assert_eq!(
                w.new.len() + w.changes.len() + w.fixes.len(),
                section.lines().filter(|l| l.starts_with("- ")).count(),
                "{version}"
            );
        }
    }

    #[test]
    fn parses_only_public_headings_old_and_new() {
        let t = "# C\n\n## [Unreleased]\n\n## [1.0.1] - 2026-01-02\n\nIntro.\n\n### Features\n- A\n- B\n  on two lines\n\n### Bug\n- hidden\n\n### Improvements\n- C\n\n### Fixes\n- D\n\n## [1.0.0] - 2026-01-01\n\n### New\n- old\n### Added\n- older\n### Changed\n- c1\n### Changes\n- c2\n### Fixed\n- f\n";
        let w = parse(t, "1.0.1").unwrap();
        assert_eq!(w.date, "2026-01-02");
        assert_eq!(w.new, ["A", "B on two lines"]);
        assert_eq!(w.changes, ["C"]);
        assert_eq!(w.fixes, ["D"]);
        assert!(parse(t, "1.0").is_none());
        let old = parse(t, "1.0.0").unwrap();
        assert_eq!(old.new, ["old", "older"]);
        assert_eq!(old.changes, ["c1", "c2"]);
        assert_eq!(old.fixes, ["f"]);
    }

    #[test]
    fn never_shows_private_sections_or_staff_bullets() {
        for body in [
            "### Server\n- SECRET",
            "### Internal\n- SECRET",
            "### Fixes (staff)\n- SECRET",
            "### New\n#### Internal\n- SECRET",
            "### New\n# Internal\n- SECRET",
            "### New\n**Internal**\n- SECRET",
            "### New\nInternal:\n- SECRET",
            "### New\n  ### Internal\n- SECRET",
            "### New\n<!--\n### New\n- SECRET\n-->",
            "### New\n```\n### New\n- SECRET\n```",
            "### New\n- HQ sessions SECRET",
            "### New\n- Admin > Games SECRET",
            "### New\n- Only admins can SECRET",
            "### New\n- [security] SECRET",
            "### New\n- **[secrurity]** SECRET",
            "### New\n- [fix] [server] SECRET",
            "### New\n- **Server:** SECRET",
            "### New\n- SECRET at /api/v1/x",
            "### New\n- SECRET needs migration 0010",
            "### New\n- SECRET deployed today",
            "### New\n- SECRET\n  - [internal] detail",
            "### New\n- SECRET\n  for admins",
        ] {
            let w = parse(&format!("## [1.0.0]\n{body}\n"), "1.0.0").unwrap();
            let shown = format!("{w:?}");
            assert!(!shown.contains("SECRET"), "{body:?}: {shown}");
        }
        let fine = "## [1.0.0]\n### Fixes\n- No admin prompt\n- [Friends](https://playfraglink.com) load\n- Reconnecting after a server restart";
        assert_eq!(parse(fine, "1.0.0").unwrap().fixes.len(), 3);
    }
}
