//! Local Windows Spotify "Listening to" detection via SMTC
//! (`GlobalSystemMediaTransportControls`). No Spotify API and no OAuth.
//! Non-Windows builds compile a no-op stub so Linux CI stays green.

use fraglink_sync::presence::ListeningTo;

/// One media session as seen by the filter (pure; SMTC fills this on Windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSession {
    pub source_app_id: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

/// True when this SMTC source is the Spotify desktop app (`Spotify.exe`).
/// Browsers, YouTube, and other media players are ignored.
pub fn is_spotify_source(id: &str) -> bool {
    let s = id.trim();
    if s.is_empty() {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if lower == "spotify.exe" {
        return true;
    }
    if lower.ends_with("\\spotify.exe") || lower.ends_with("/spotify.exe") {
        return true;
    }
    // Microsoft Store Spotify reports an AUMID, not a path.
    lower.starts_with("spotifyab.spotifymusic")
}

/// Pick the active Spotify track from SMTC sessions. Paused / stopped sessions
/// do not count as listening.
pub fn spotify_from_sessions(sessions: &[MediaSession]) -> Option<ListeningTo> {
    sessions.iter().find_map(|s| {
        if !s.playing || !is_spotify_source(&s.source_app_id) {
            return None;
        }
        let track = s.title.trim();
        if track.is_empty() {
            return None;
        }
        let artist = s.artist.trim();
        Some(ListeningTo {
            track: track.to_string(),
            artist: if artist.is_empty() {
                "Unknown artist".into()
            } else {
                artist.to_string()
            },
            source: "spotify".into(),
        })
    })
}

/// What friends should be told right now.
///
/// Playing a game always wins: the published line is cleared so the server
/// shows `Playing <Game>` only. Invisible, or Show Spotify status off, also
/// clears it. When the game closes, a still-playing Spotify track comes back.
pub fn published_listening(
    detected: Option<ListeningTo>,
    in_game: bool,
    status: &str,
    show_spotify: bool,
) -> Option<ListeningTo> {
    if in_game || status == "invisible" || !show_spotify {
        return None;
    }
    detected.filter(|l| !l.track.trim().is_empty())
}

/// Current Spotify track, or None when nothing is playing / not Windows.
pub fn current_spotify() -> Option<ListeningTo> {
    spotify_from_sessions(&read_sessions())
}

#[cfg(not(windows))]
fn read_sessions() -> Vec<MediaSession> {
    Vec::new()
}

#[cfg(windows)]
fn read_sessions() -> Vec<MediaSession> {
    windows_smtc::read_sessions().unwrap_or_default()
}

#[cfg(windows)]
mod windows_smtc {
    use super::MediaSession;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    pub fn read_sessions() -> windows::core::Result<Vec<MediaSession>> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
        let list = manager.GetSessions()?;
        let count = list.Size()?;
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let session = list.GetAt(i)?;
            let source_app_id = session
                .SourceAppUserModelId()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let playing = session
                .GetPlaybackInfo()
                .ok()
                .and_then(|p| p.PlaybackStatus().ok())
                .is_some_and(|st| {
                    st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
                });
            let (title, artist) = match session.TryGetMediaPropertiesAsync() {
                Ok(op) => match op.get() {
                    Ok(props) => (
                        props.Title().map(|s| s.to_string()).unwrap_or_default(),
                        props.Artist().map(|s| s.to_string()).unwrap_or_default(),
                    ),
                    Err(_) => (String::new(), String::new()),
                },
                Err(_) => (String::new(), String::new()),
            };
            out.push(MediaSession {
                source_app_id,
                title,
                artist,
                playing,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sess(id: &str, title: &str, artist: &str, playing: bool) -> MediaSession {
        MediaSession {
            source_app_id: id.into(),
            title: title.into(),
            artist: artist.into(),
            playing,
        }
    }

    fn song() -> ListeningTo {
        ListeningTo {
            track: "Song".into(),
            artist: "Artist".into(),
            source: "spotify".into(),
        }
    }

    #[test]
    fn filters_strictly_to_spotify_exe() {
        assert!(is_spotify_source("Spotify.exe"));
        assert!(is_spotify_source("spotify.exe"));
        assert!(is_spotify_source(
            r"C:\Users\me\AppData\Roaming\Spotify\Spotify.exe"
        ));
        assert!(is_spotify_source(
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"
        ));
        assert!(!is_spotify_source("chrome.exe"));
        assert!(!is_spotify_source("msedge.exe"));
        assert!(!is_spotify_source("firefox.exe"));
        assert!(!is_spotify_source("vlc.exe"));
        assert!(!is_spotify_source(
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"
        ));
        assert!(!is_spotify_source(""));
    }

    #[test]
    fn ignores_browsers_and_paused_spotify() {
        let sessions = [
            sess("chrome.exe", "YouTube mix", "Someone", true),
            sess("Spotify.exe", "Song", "Artist", false),
            sess("vlc.exe", "Movie", "", true),
        ];
        assert_eq!(spotify_from_sessions(&sessions), None);
        let playing = [
            sess("chrome.exe", "YouTube mix", "Someone", true),
            sess("Spotify.exe", "Song", "Artist", true),
        ];
        assert_eq!(spotify_from_sessions(&playing), Some(song()));
    }

    #[test]
    fn playing_a_game_overrides_listening() {
        let detected = Some(song());
        assert_eq!(
            published_listening(detected.clone(), true, "online", true),
            None,
            "in a game: only Playing"
        );
        assert_eq!(
            published_listening(detected.clone(), false, "online", true),
            detected,
            "game closed: fall back to Listening to"
        );
    }

    #[test]
    fn invisible_or_toggle_off_clears_listening() {
        let detected = Some(song());
        assert_eq!(
            published_listening(detected.clone(), false, "invisible", true),
            None
        );
        assert_eq!(
            published_listening(detected.clone(), false, "online", false),
            None
        );
        assert_eq!(
            published_listening(detected.clone(), false, "away", true),
            detected
        );
        assert_eq!(published_listening(None, false, "online", true), None);
    }

    #[test]
    fn linux_stub_reports_nothing() {
        #[cfg(not(windows))]
        assert!(current_spotify().is_none());
    }
}
