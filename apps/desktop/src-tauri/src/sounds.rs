//! Notification sounds from Options: a friend signing in or out, or someone
//! sending a friend request, using the chosen pack (Fraglink, Soft, or none). Played from Rust so they still work
//! when the main window is hidden in the tray.

use tauri::AppHandle;

use crate::friends::setting;
const DEFAULT_SIGNIN: &[u8] = include_bytes!("../sounds/default-signin.wav");
const DEFAULT_SIGNOUT: &[u8] = include_bytes!("../sounds/default-signout.wav");
const SOFT_SIGNIN: &[u8] = include_bytes!("../sounds/soft-signin.wav");
const SOFT_SIGNOUT: &[u8] = include_bytes!("../sounds/soft-signout.wav");
const DEFAULT_REQUEST: &[u8] = include_bytes!("../sounds/default-request.wav");
const SOFT_REQUEST: &[u8] = include_bytes!("../sounds/soft-request.wav");

/// Whether this event should make a sound, given the saved Options.
pub fn should_play(kind: &str, on: Toggles, pack: &str) -> bool {
    if pack == "none" {
        return false;
    }
    match kind {
        "signin" => on.signin,
        "signout" => on.signout,
        "request" => on.request,
        _ => false,
    }
}

/// The Options > Sounds checkboxes.
#[derive(Clone, Copy, Debug)]
pub struct Toggles {
    pub signin: bool,
    pub signout: bool,
    pub request: bool,
}

/// Friend sign-in/out sounds are off until ticked; the friend-request sound is on
/// unless it's unticked.
pub fn toggle(saved: Option<&str>, default_on: bool) -> bool {
    match saved {
        Some("1") => true,
        Some("0") => false,
        _ => default_on,
    }
}

fn wav_for(kind: &str, pack: &str) -> Option<&'static [u8]> {
    match (pack, kind) {
        ("soft", "signin") => Some(SOFT_SIGNIN),
        ("soft", "signout") => Some(SOFT_SIGNOUT),
        ("soft", "request") => Some(SOFT_REQUEST),
        (_, "signin") => Some(DEFAULT_SIGNIN),
        (_, "signout") => Some(DEFAULT_SIGNOUT),
        (_, "request") => Some(DEFAULT_REQUEST),
        _ => None,
    }
}

/// Play a sign-in, sign-out or friend-request sound when the user has that option on.
pub fn maybe_play(app: &AppHandle, kind: &str) {
    let on = Toggles {
        signin: toggle(setting(app, "sound_signin").as_deref(), false),
        signout: toggle(setting(app, "sound_signout").as_deref(), false),
        request: toggle(setting(app, "sound_request").as_deref(), true),
    };
    let pack = setting(app, "sound_pack").unwrap_or_else(|| "default".into());
    if !should_play(kind, on, &pack) {
        return;
    }
    let Some(bytes) = wav_for(kind, &pack) else {
        return;
    };
    play_wav(bytes);
}

fn play_wav(bytes: &'static [u8]) {
    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("fraglink-sound".into())
            .spawn(move || unsafe { play_wav_windows(bytes) })
            .ok();
    }
    #[cfg(not(windows))]
    {
        let _ = bytes;
    }
}

#[cfg(windows)]
unsafe fn play_wav_windows(bytes: &'static [u8]) {
    use windows_sys::Win32::Media::Audio::{PlaySoundA, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
    // SAFETY: SND_MEMORY means pszSound is a WAV buffer; it is 'static and
    // PlaySoundA is called with SND_SYNC, so the buffer stays valid for the call.
    let _ = PlaySoundA(
        bytes.as_ptr(),
        core::ptr::null_mut(),
        SND_MEMORY | SND_NODEFAULT | SND_SYNC,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_toggles_and_pack() {
        let t = |signin, signout, request| Toggles {
            signin,
            signout,
            request,
        };
        assert!(should_play("signin", t(true, false, false), "default"));
        assert!(!should_play("signin", t(false, true, true), "default"));
        assert!(should_play("signout", t(false, true, false), "soft"));
        assert!(!should_play("signin", t(true, true, true), "none"));
        assert!(should_play("request", t(false, false, true), "default"));
        assert!(!should_play("request", t(true, true, false), "default"));
        assert!(!should_play("request", t(true, true, true), "none"));
        assert!(wav_for("signin", "default").unwrap().starts_with(b"RIFF"));
        assert!(wav_for("signout", "soft").unwrap().starts_with(b"RIFF"));
    }

    #[test]
    fn request_sound_defaults_on_and_matches_packs() {
        assert!(toggle(None, true));
        assert!(!toggle(Some("0"), true));
        assert!(toggle(Some("1"), true));
        assert!(!toggle(None, false));
        assert!(!toggle(Some("junk"), false));
        for (pack, other) in [("default", "soft"), ("soft", "default")] {
            let req = wav_for("request", pack).unwrap();
            assert!(req.starts_with(b"RIFF"));
            assert_ne!(req, wav_for("signin", pack).unwrap());
            assert_ne!(req, wav_for("request", other).unwrap());
        }
    }
}
