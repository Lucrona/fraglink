//! "Fraglink updated" Windows notification after an update, when Fraglink comes back
//! hidden in the tray and so the "What's new" pop-up can't be seen yet.
//!
//! Clicking it only opens the main window: `whatsNew()` in app.js then shows the pop-up
//! and marks it seen (`last_run_version`), and does nothing if it already has. This
//! module never writes `last_run_version`, which would swallow that pop-up.
//!
//! Uses WinRT directly: `tauri-plugin-notification` reports no clicks on desktop.

use tauri::AppHandle;
#[cfg(windows)]
use tauri::Manager;

/// The version the notification was last shown for.
const SHOWN_KEY: &str = "update_toast_version";

/// What the local store remembers about earlier runs.
#[derive(Default)]
struct Seen {
    last_run_version: Option<String>,
    login_last: Option<String>,
    games_detected_once: Option<String>,
    update_toast_version: Option<String>,
}

/// `current` and the stored versions are display versions ([`crate::dev_version`]).
/// The "did it update" signals are those of `whatsNew()` in app.js.
fn due(current: &str, seen: &Seen, window_opens: bool) -> bool {
    // empty counts as missing, as it does in the page
    let set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.is_empty());
    if window_opens || seen.update_toast_version.as_deref() == Some(current) {
        return false;
    }
    match seen.last_run_version.as_deref().filter(|v| !v.is_empty()) {
        Some(last) => last != current && !is_downgrade(last, current),
        // older builds didn't record the version
        None => set(&seen.login_last) || set(&seen.games_detected_once),
    }
}

/// An older build installed over a newer one is not "Fraglink updated".
fn is_downgrade(last: &str, current: &str) -> bool {
    match (
        semver::Version::parse(last),
        semver::Version::parse(current),
    ) {
        (Ok(last), Ok(current)) => crate::updater::is_newer(&current, &last),
        _ => false,
    }
}

/// At startup: show the notification if this launch follows an update.
/// `window_opens`: the main window is about to show the pop-up itself.
pub fn on_start(app: &AppHandle, window_opens: bool) {
    let get = |k: &str| crate::get_setting(app, k);
    let seen = Seen {
        last_run_version: get("last_run_version"),
        login_last: get("login_last"),
        games_detected_once: get("games_detected_once"),
        update_toast_version: get(SHOWN_KEY),
    };
    let version = crate::dev_version(env!("CARGO_PKG_VERSION"));
    if !due(&version, &seen, window_opens) {
        return;
    }
    let silent = get("sound_pack").as_deref() == Some("none");
    log::info!("updated to {version}: showing the notification");
    show(app, version, silent);
}

#[cfg(any(windows, test))]
fn toast_xml(version: &str, silent: bool) -> String {
    let audio = if silent {
        r#"<audio silent="true"/>"#
    } else {
        ""
    };
    format!(
        "<toast><visual><binding template=\"ToastGeneric\">\
         <text>Fraglink updated</text>\
         <text>Now on {version}. Click to see what's new.</text>\
         </binding></visual>{audio}</toast>"
    )
}

#[cfg(windows)]
fn show(app: &AppHandle, version: String, silent: bool) {
    let app = app.clone();
    // off the startup path; a failure is only logged
    let spawned = std::thread::Builder::new()
        .name("update-toast".into())
        .spawn(move || match show_windows(&app, &version, silent) {
            Ok(()) => {
                use crate::LockOk;
                let state = app.state::<crate::AppState>();
                let e = state.engine.lock_ok();
                if let Err(err) = e.tracker.store.set_setting(SHOWN_KEY, &version) {
                    log::warn!("could not record the update notification: {err:#}");
                }
            }
            Err(e) => log::warn!("update notification failed: {e}"),
        });
    if let Err(e) = spawned {
        log::warn!("could not start the update notification thread: {e}");
    }
}

#[cfg(windows)]
fn show_windows(app: &AppHandle, version: &str, silent: bool) -> windows::core::Result<()> {
    use windows::core::{IInspectable, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    // WinRT needs an initialised apartment on this thread (as in spotify.rs).
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(toast_xml(version, silent)))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    let handle = app.clone();
    let clicked = TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        crate::windows::show_main(&handle);
        Ok(())
    });
    toast.Activated(&clicked)?;
    // The AUMID the installer puts on the Start menu shortcut (the app identifier);
    // that shortcut gives the notification its "Fraglink" name and icon.
    let aumid = HSTRING::from(app.config().identifier.as_str());
    ToastNotificationManager::CreateToastNotifierWithId(&aumid)?.Show(&toast)?;
    // Clicks, including later ones from the notification centre, are only delivered
    // while the object lives: keep it for the life of the process (one per launch).
    std::mem::forget(toast);
    Ok(())
}

#[cfg(not(windows))]
fn show(_app: &AppHandle, _version: String, _silent: bool) {
    log::debug!("no update notification on this platform");
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "0.3.0-beta.13";

    fn ran(last: &str) -> Seen {
        Seen {
            last_run_version: Some(last.into()),
            ..Default::default()
        }
    }

    #[test]
    fn after_an_update_started_to_the_tray() {
        assert!(due(NOW, &ran("0.3.0-beta.12"), false));
        assert!(due(NOW, &ran("0.3.0-beta.9.1"), false));
        assert!(due(NOW, &ran("0.2.0-dev.21"), false));
        // display format of the old test builds
        assert!(due("0.2.0-dev.10", &ran("0.2.0-dev.9"), false));
    }

    #[test]
    fn never_when_the_window_opens() {
        assert!(!due(NOW, &ran("0.3.0-beta.12"), true));
    }

    #[test]
    fn never_on_a_first_install_or_the_same_version() {
        assert!(!due(NOW, &Seen::default(), false));
        assert!(!due(NOW, &ran(NOW), false));
        assert!(!due("0.3.0-dev.13", &ran("0.3.0-dev.13"), false));
        let empty = Seen {
            last_run_version: Some(String::new()),
            login_last: Some(String::new()),
            ..Default::default()
        };
        assert!(!due(NOW, &empty, false));
    }

    #[test]
    fn older_builds_without_a_recorded_version_leave_other_traces() {
        for last in [None, Some(String::new())] {
            let login = Seen {
                last_run_version: last.clone(),
                login_last: Some("bob".into()),
                ..Default::default()
            };
            let games = Seen {
                last_run_version: last,
                games_detected_once: Some("1".into()),
                ..Default::default()
            };
            assert!(due(NOW, &login, false));
            assert!(due(NOW, &games, false));
        }
    }

    #[test]
    fn once_per_version() {
        let mut seen = ran("0.3.0-beta.12");
        seen.update_toast_version = Some(NOW.into());
        assert!(!due(NOW, &seen, false));
        // the window was never opened and the next update arrived
        assert!(due("0.3.0-beta.14", &seen, false));
        // an older build never recorded a version
        seen.last_run_version = None;
        seen.login_last = Some("bob".into());
        assert!(!due(NOW, &seen, false));
    }

    #[test]
    fn a_downgrade_is_not_an_update() {
        assert!(!due(NOW, &ran("0.3.0-beta.14"), false));
        assert!(!due(NOW, &ran("0.3.0"), false));
        // unreadable but different still counts, as for the pop-up
        assert!(due(NOW, &ran("junk"), false));
    }

    #[test]
    fn xml_has_the_text_and_follows_no_sounds() {
        let loud = toast_xml(NOW, false);
        assert!(loud.contains("<text>Fraglink updated</text>"));
        assert!(loud.contains("<text>Now on 0.3.0-beta.13. Click to see what's new.</text>"));
        assert!(!loud.contains("<audio"));
        assert!(toast_xml(NOW, true).contains(r#"<audio silent="true"/>"#));
    }
}
