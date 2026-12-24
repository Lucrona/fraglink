//! Blocking client for the presence WebSocket (`GET /api/v1/ws`).
//!
//! The tray keeps one socket open while signed in, sends its status and current
//! game when they change plus a ping every 30 s, and receives friends' presence
//! and friend-request events. Reads use a short socket timeout so one thread can
//! both send and receive.

use crate::SyncError;
use serde::{Deserialize, Serialize};
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GameRef {
    /// Game id only: the server names games from its own list (0.2.0-dev.14).
    pub id: String,
    /// Unix seconds (informational; the server times sessions itself).
    pub started_at: Option<i64>,
    /// Shown after the name, e.g. the WoW realm (servers before 0.2.0-dev.12 ignore it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Count the time but don't show the game to friends ("Share what I'm playing" off).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// beta.5: the user's own name for a program they added (`exe:` ids only). The
    /// server shows it to the user themself until the game is approved, never to friends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Spotify (or other) now-playing line sent with desktop presence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ListeningTo {
    pub track: String,
    pub artist: String,
    #[serde(default = "spotify_source")]
    pub source: String,
}

fn spotify_source() -> String {
    "spotify".into()
}

impl ListeningTo {
    /// Empty track clears a previously published line on the server.
    pub fn clear() -> Self {
        ListeningTo {
            track: String::new(),
            artist: String::new(),
            source: "spotify".into(),
        }
    }
}

/// What this client publishes. `invisible` is stored but friends see offline.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MyPresence {
    pub status: String,
    pub game: Option<GameRef>,
    /// Friends-visible custom status. Empty / None clears it on the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_status: Option<String>,
    /// Desktop SMTC / Spotify line. Always sent by current apps so a pause can clear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening_to: Option<ListeningTo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct FriendPresence {
    pub handle: String,
    #[serde(default)]
    pub started: bool,
    pub status: String,
    pub game_id: Option<String>,
    pub game_name: Option<String>,
    /// e.g. the WoW realm; absent from older servers.
    #[serde(default)]
    pub game_detail: Option<String>,
    pub session_started_at: Option<String>,
    /// Friends-visible custom status line. Absent on older servers or when unset.
    #[serde(default)]
    pub custom_status: Option<String>,
    /// Friend's Spotify line. Hidden by the server while a game is showing.
    #[serde(default)]
    pub listening_to: Option<ListeningTo>,
}

/// Server → client events.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Hello {
        friends: serde_json::Value,
    },
    Presence(FriendPresence),
    FriendRequest {
        handle: String,
        display_name: String,
        #[serde(default)]
        message: Option<String>,
    },
    FriendAccepted {
        handle: String,
    },
    FriendRemoved {
        handle: String,
    },
    Pong,
    Error {
        message: String,
    },
}

pub struct PresenceSocket {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
}

fn set_timeout(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, d: Option<Duration>) {
    let tcp: &TcpStream = match ws.get_ref() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => &s.sock,
        _ => return,
    };
    let _ = tcp.set_read_timeout(d);
}

impl PresenceSocket {
    pub fn connect(base: &str, token: &str) -> Result<Self, SyncError> {
        let ws_url = if let Some(r) = base.strip_prefix("https://") {
            format!("wss://{r}/api/v1/ws")
        } else if let Some(r) = base.strip_prefix("http://") {
            format!("ws://{r}/api/v1/ws")
        } else {
            return Err(SyncError::Network("bad server address".into()));
        };
        let mut req = ws_url
            .into_client_request()
            .map_err(|e| SyncError::Network(e.to_string()))?;
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {token}")
                .parse()
                .map_err(|_| SyncError::Unauthorized)?,
        );
        req.headers_mut().insert(
            "user-agent",
            concat!("fraglink-desktop/", env!("CARGO_PKG_VERSION"))
                .parse()
                .expect("static header"),
        );
        match tungstenite::connect(req) {
            Ok((mut ws, _)) => {
                set_timeout(&mut ws, Some(Duration::from_millis(500)));
                Ok(PresenceSocket { ws })
            }
            Err(tungstenite::Error::Http(r)) if r.status() == 401 => Err(SyncError::Unauthorized),
            Err(tungstenite::Error::Http(r)) => Err(SyncError::Server {
                status: r.status().as_u16(),
                code: String::new(),
                message: "presence connection refused".into(),
                retry_after: crate::parse_retry_after(
                    r.headers().get("retry-after").and_then(|v| v.to_str().ok()),
                ),
            }),
            Err(e) => Err(SyncError::Network(e.to_string())),
        }
    }

    fn send_json(&mut self, v: serde_json::Value) -> Result<(), SyncError> {
        self.ws
            .send(Message::Text(v.to_string().into()))
            .map_err(|e| SyncError::Network(e.to_string()))
    }

    pub fn send_presence(&mut self, p: &MyPresence) -> Result<(), SyncError> {
        self.send_json(serde_json::json!({
            "type": "presence",
            "status": p.status,
            "game": p.game,
            // Always send the key so an empty string can clear a previous line.
            "custom_status": p.custom_status.as_deref().unwrap_or(""),
            // Always send so a pause / Invisible / toggle-off can clear the stored line.
            "listening_to": p.listening_to.clone().unwrap_or_else(ListeningTo::clear),
        }))
    }

    pub fn ping(&mut self) -> Result<(), SyncError> {
        self.send_json(serde_json::json!({ "type": "ping" }))
    }

    /// Wait up to the socket timeout (500 ms) for one event. `Ok(None)` = nothing yet.
    pub fn poll(&mut self) -> Result<Option<Event>, SyncError> {
        match self.ws.read() {
            Ok(Message::Text(t)) => Ok(serde_json::from_str::<Event>(&t).ok()),
            Ok(Message::Close(_)) => Err(SyncError::Network("server closed the connection".into())),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(SyncError::Network(e.to_string())),
        }
    }

    pub fn close(mut self) {
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_parse() {
        let e: Event = serde_json::from_str(r#"{"type":"presence","handle":"bob","started":true,"status":"online","game_id":"wow","game_name":"World of Warcraft","session_started_at":"2026-09-26T10:00:00Z"}"#).unwrap();
        match e {
            Event::Presence(p) => {
                assert!(p.started);
                assert_eq!(p.game_name.as_deref(), Some("World of Warcraft"));
                assert_eq!(p.game_detail, None);
            }
            other => panic!("{other:?}"),
        }
        let e: Event =
            serde_json::from_str(r#"{"type":"friend_request","handle":"a","display_name":"A"}"#)
                .unwrap();
        assert_eq!(
            e,
            Event::FriendRequest {
                handle: "a".into(),
                display_name: "A".into(),
                message: None,
            }
        );
        let e: Event = serde_json::from_str(
            r#"{"type":"friend_request","handle":"a","display_name":"A","message":"Add me"}"#,
        )
        .unwrap();
        assert_eq!(
            e,
            Event::FriendRequest {
                handle: "a".into(),
                display_name: "A".into(),
                message: Some("Add me".into()),
            }
        );
        let e: Event = serde_json::from_str(
            r#"{"type":"presence","handle":"bob","status":"online","custom_status":"Looking to Play"}"#,
        )
        .unwrap();
        let Event::Presence(p) = e else { panic!() };
        assert_eq!(p.custom_status.as_deref(), Some("Looking to Play"));
        let e: Event = serde_json::from_str(
            r#"{"type":"presence","handle":"bob","status":"online","listening_to":{"track":"Song","artist":"Artist","source":"spotify"}}"#,
        )
        .unwrap();
        let Event::Presence(p) = e else { panic!() };
        let listen = p.listening_to.expect("listening_to");
        assert_eq!(listen.track, "Song");
        assert_eq!(listen.artist, "Artist");
    }

    #[test]
    fn game_detail_round_trips() {
        let e: Event = serde_json::from_str(r#"{"type":"presence","handle":"bob","status":"online","game_id":"wow","game_name":"World of Warcraft","game_detail":"Frostmourne","session_started_at":null}"#).unwrap();
        let Event::Presence(p) = e else { panic!() };
        assert_eq!(p.game_detail.as_deref(), Some("Frostmourne"));
        let g = GameRef {
            name: None,
            id: "wow".into(),
            started_at: None,
            detail: None,
            hidden: false,
        };
        let js = serde_json::to_string(&g).unwrap();
        assert!(!js.contains("detail") && !js.contains("hidden") && !js.contains("name"));
    }

    #[test]
    fn refuses_unreachable() {
        assert!(PresenceSocket::connect("http://127.0.0.1:9", "t")
            .err()
            .unwrap()
            .is_transient());
        assert!(PresenceSocket::connect("ftp://x", "t").is_err());
    }
}
