//! Desktop toasts for the 46 general-gaming Milestones.
//!
//! The server computes earned milestones on the profile (`catalog[].earned`).
//! The app snapshots already-earned keys on login / first sync and only toasts
//! keys that appear later, so startup never replays old unlocks.

use serde_json::Value;
use std::collections::BTreeSet;

pub const SEEN_KEY: &str = "milestones_seen";
pub const SNAPSHOT_KEY: &str = "milestones_snapshotted";

fn scoped_key(base: &str, user_id: &str) -> String {
    let id: String = user_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    if id.is_empty() {
        base.to_string()
    } else {
        format!("{base}:{id}")
    }
}

pub fn seen_key(user_id: &str) -> String {
    scoped_key(SEEN_KEY, user_id)
}

pub fn snapshot_key(user_id: &str) -> String {
    scoped_key(SNAPSHOT_KEY, user_id)
}

/// Earned milestone keys from a profile (or dedicated) JSON payload.
pub fn earned_keys(payload: &Value) -> BTreeSet<String> {
    let catalog = payload
        .pointer("/milestones/catalog")
        .or_else(|| payload.get("catalog"))
        .and_then(|v| v.as_array());
    let Some(catalog) = catalog else {
        return BTreeSet::new();
    };
    catalog
        .iter()
        .filter(|m| m.get("earned").and_then(|v| v.as_bool()) == Some(true))
        .filter_map(|m| m.get("key").and_then(|v| v.as_str()).map(str::to_string))
        .collect()
}

/// Newly earned keys that were not in `seen`. Empty on the first snapshot.
pub fn newly_earned(
    seen: &BTreeSet<String>,
    now: &BTreeSet<String>,
    snapshotted: bool,
) -> Vec<String> {
    if !snapshotted {
        return Vec::new();
    }
    now.difference(seen).cloned().collect()
}

pub fn parse_seen(raw: Option<&str>) -> BTreeSet<String> {
    raw.and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
        .unwrap_or_default()
        .into_iter()
        .collect()
}

pub fn encode_seen(keys: &BTreeSet<String>) -> String {
    serde_json::to_string(&keys.iter().cloned().collect::<Vec<_>>()).unwrap_or_else(|_| "[]".into())
}

/// Title for a toast, looked up from the same catalog payload.
pub fn title_of(payload: &Value, key: &str) -> String {
    payload
        .pointer("/milestones/catalog")
        .or_else(|| payload.get("catalog"))
        .and_then(|v| v.as_array())
        .and_then(|a| {
            a.iter()
                .find(|m| m.get("key").and_then(|v| v.as_str()) == Some(key))
        })
        .and_then(|m| m.get("title").and_then(|v| v.as_str()))
        .unwrap_or(key)
        .to_string()
}

/// Fetch, diff, persist for one account. Returns titles to toast (empty on first snapshot).
pub fn sync_and_diff(
    store: &fraglink_core::store::Store,
    user_id: &str,
    payload: &Value,
) -> Vec<(String, String)> {
    let now = earned_keys(payload);
    let snap_key = snapshot_key(user_id);
    let seen_key = seen_key(user_id);
    let snapshotted = store.get_setting(&snap_key).ok().flatten().as_deref() == Some("1");
    let seen = parse_seen(store.get_setting(&seen_key).ok().flatten().as_deref());
    let fresh = newly_earned(&seen, &now, snapshotted);
    let mut merged = seen;
    merged.extend(now);
    let _ = store.set_setting(&seen_key, &encode_seen(&merged));
    let _ = store.set_setting(&snap_key, "1");
    fresh
        .into_iter()
        .map(|k| {
            let title = title_of(payload, &k);
            (k, title)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload(earned: &[&str], locked: &[&str]) -> Value {
        let mut catalog = Vec::new();
        for k in earned {
            catalog.push(json!({"key": k, "title": k, "earned": true}));
        }
        for k in locked {
            catalog.push(json!({"key": k, "title": k, "earned": false}));
        }
        json!({ "milestones": { "catalog": catalog } })
    }

    #[test]
    fn first_snapshot_never_toasts() {
        let now = earned_keys(&payload(&["hours_10", "joined"], &["hours_100"]));
        assert!(newly_earned(&BTreeSet::new(), &now, false).is_empty());
        let seen = now.clone();
        assert!(
            newly_earned(&seen, &now, true).is_empty(),
            "no startup spam"
        );
    }

    #[test]
    fn later_unlock_is_the_only_toast() {
        let first = earned_keys(&payload(&["hours_10"], &["hours_100"]));
        let later = earned_keys(&payload(&["hours_10", "hours_100"], &[]));
        assert_eq!(
            newly_earned(&first, &later, true),
            vec!["hours_100".to_string()]
        );
        assert!(newly_earned(&later, &later, true).is_empty());
    }

    #[test]
    fn locked_entries_are_ignored() {
        let keys = earned_keys(&payload(&[], &["hours_10", "joined"]));
        assert!(keys.is_empty());
    }

    #[test]
    fn seen_history_is_scoped_per_account() {
        assert_eq!(seen_key("aaa-111"), "milestones_seen:aaa-111");
        assert_eq!(snapshot_key("bbb-222"), "milestones_snapshotted:bbb-222");
        assert_ne!(seen_key("aaa-111"), seen_key("bbb-222"));
        // First load for account B still snapshots even if A already did.
        let earned = earned_keys(&payload(&["hours_10"], &[]));
        assert!(newly_earned(&BTreeSet::new(), &earned, false).is_empty());
    }
}
