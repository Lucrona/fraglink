//! Friends list order matching the live site: In-game → Online (including
//! Listening) → Away → Offline. Pure so it can be unit-tested on Linux.

/// Rank used to sort the friends list. Lower comes first.
pub fn friend_rank(status: &str, in_game: bool) -> u8 {
    if status == "offline" || status.is_empty() {
        return 3;
    }
    if in_game {
        return 0;
    }
    if status == "away" {
        return 2;
    }
    1
}

/// Status column text. Playing a game never also says "Online".
pub fn friend_status_text(
    status: &str,
    game_name: Option<&str>,
    listening: Option<&str>,
    custom: Option<&str>,
) -> String {
    if status == "offline" || status.is_empty() {
        return "Offline".into();
    }
    if let Some(game) = game_name.map(str::trim).filter(|s| !s.is_empty()) {
        return if status == "away" {
            format!("{game} (Away)")
        } else {
            game.to_string()
        };
    }
    if let Some(listen) = listening.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("Listening to {listen}");
    }
    if let Some(c) = custom.map(str::trim).filter(|s| !s.is_empty()) {
        return c.to_string();
    }
    if status == "away" {
        "Away".into()
    } else {
        "Online".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_in_game_then_online_then_away_then_offline() {
        assert_eq!(friend_rank("online", true), 0);
        assert_eq!(friend_rank("away", true), 0);
        assert_eq!(friend_rank("online", false), 1);
        assert_eq!(friend_rank("away", false), 2);
        assert_eq!(friend_rank("offline", false), 3);
        let mut rows = [
            ("off", friend_rank("offline", false)),
            ("away", friend_rank("away", false)),
            ("listen", friend_rank("online", false)),
            ("game", friend_rank("online", true)),
        ];
        rows.sort_by_key(|r| r.1);
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            ["game", "listen", "away", "off"]
        );
    }

    #[test]
    fn playing_does_not_also_say_online() {
        assert_eq!(
            friend_status_text("online", Some("Dota 2"), Some("Song — Artist"), None),
            "Dota 2"
        );
        assert_eq!(
            friend_status_text("online", None, Some("Song — Artist"), None),
            "Listening to Song — Artist"
        );
        assert_eq!(
            friend_status_text("online", None, None, Some("Looking to Play")),
            "Looking to Play"
        );
        assert_eq!(friend_status_text("away", None, None, None), "Away");
        assert_eq!(
            friend_status_text("offline", Some("Dota 2"), None, None),
            "Offline"
        );
    }
}
