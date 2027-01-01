//! Options > Games lists every fully installed Steam game, launched or not.

use fraglink_core::catalog::{self, Entry, Launch};
use fraglink_core::detector::Detector;
use fraglink_core::engine::Engine;
use fraglink_core::env::ProcInfo;
use fraglink_core::libraries::{InstalledGame, Launcher, LibraryIndex};
use fraglink_core::signatures::SignatureDb;
use fraglink_core::sim::SimEnv;
use fraglink_core::steam::SteamIndex;
use fraglink_core::store::{GameRow, Store};
use fraglink_core::tracker::fixed_offset_day_fn;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

const UNKNOWN: u32 = 4_000_000_001;

fn manifest(lib: &Path, appid: u32, name: &str, dir: &str, flags: Option<u32>) {
    std::fs::create_dir_all(lib.join("steamapps/common").join(dir)).unwrap();
    let flags = flags.map_or(String::new(), |f| format!("\"StateFlags\" \"{f}\""));
    let text = format!(
        "\"AppState\" {{ \"appid\" \"{appid}\" \"name\" \"{name}\" {flags} \"installdir\" \"{dir}\" }}"
    );
    std::fs::write(lib.join(format!("steamapps/appmanifest_{appid}.acf")), text).unwrap();
}

/// The bundled list has no Steam app ids; the list the app downloads from the
/// server does (`st`). Use that one, as a running app would.
fn detector(lib: &Path) -> Detector {
    let steam = SteamIndex::from_libraries(&[lib.to_path_buf()]);
    let mut det = Detector::new(SignatureDb::builtin(), steam);
    det.detectable = Arc::new(
        fraglink_core::detectable::DetectableDb::from_json(include_bytes!(
            "fixtures/detectable_steam.json"
        ))
        .unwrap(),
    );
    det
}

/// A game on Discord's list (not in the signatures) with one Steam app id.
fn detectable_app(det: &Detector) -> (u32, String) {
    (10u32..3_000_000)
        .find_map(|a| {
            let g = det.detectable.unique_steam(a)?;
            det.sigs
                .by_steam_appid(a)
                .is_none()
                .then(|| (a, g.slug.clone()))
        })
        .expect("the bundled list links some game to Steam")
}

fn list(det: &Detector, games: &[GameRow]) -> Vec<Entry> {
    let settings = BTreeMap::new();
    let mut out = catalog::build(&det.sigs, &det.steam, &det.libs, games, &settings);
    catalog::add_steam_apps(&mut out, det, games, &settings);
    let mut out = catalog::merge_dupes(out, &det.overrides);
    for g in out.iter_mut() {
        g.can_launch = g.installed && catalog::launch_for(g, &det.libs).is_some();
    }
    out
}

fn running_id(det: &Detector, lib: &Path, dir: &str) -> String {
    let exe = lib.join("steamapps/common").join(dir).join("Game.exe");
    let procs = [ProcInfo {
        pid: 1,
        name: "Game.exe".into(),
        path: Some(exe.to_string_lossy().into_owned()),
    }];
    det.detect(&procs, None)[0].game_id.clone()
}

#[test]
fn lists_installed_steam_games_under_the_detectors_id() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path();
    let (listed, slug) = detectable_app(&detector(lib));
    manifest(lib, UNKNOWN, "Unlisted Game", "Unlisted", Some(4));
    manifest(lib, listed, "Listed Game", "Listed", None);
    manifest(
        lib,
        228980,
        "Steamworks Common Redistributables",
        "Shared",
        Some(4),
    );
    manifest(lib, 993090, "Lossless Scaling", "Lossless Scaling", Some(4));
    manifest(lib, 4_000_000_002, "Half Done", "Half Done", Some(1026));
    let det = detector(lib);

    let out = list(&det, &[]);
    assert_eq!(out.iter().filter(|e| e.installed).count(), 3); // incl. Half Done, installed and waiting for an update
    for (appid, dir, id) in [
        (UNKNOWN, "Unlisted", format!("steam:{UNKNOWN}")),
        (listed, "Listed", slug),
    ] {
        let e = out.iter().find(|e| e.steam_appid == Some(appid)).unwrap();
        assert_eq!(e.id, id);
        assert_eq!(e.id, running_id(&det, lib, dir));
        assert!(e.installed && e.can_launch);
        assert_eq!(e.source, "steam");
        assert_eq!(
            catalog::launch_for(e, &det.libs),
            Some(Launch::Url(format!("steam://rungameid/{appid}")))
        );
    }
    // still recognised while it runs
    assert_eq!(running_id(&det, lib, "Half Done"), "steam:4000000002");
}

#[test]
fn one_row_per_install_whatever_else_knows_it() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path();
    manifest(lib, UNKNOWN, "Unlisted Game", "Unlisted", Some(4));
    let mut det = detector(lib);
    let id = format!("steam:{UNKNOWN}");
    let row = |appid| GameRow {
        id: id.clone(),
        name: "Unlisted Game".into(),
        source: "auto".into(),
        steam_appid: appid,
        excluded: false,
        total_seconds: 60,
        sessions: 1,
        last_played: None,
    };

    // after the first launch, and a row saved without an app id
    for appid in [Some(UNKNOWN), None] {
        let out = list(&det, &[row(appid)]);
        let mine: Vec<_> = out.iter().filter(|e| e.name == "Unlisted Game").collect();
        assert_eq!(mine.len(), 1);
        assert!(mine[0].installed && mine[0].can_launch);
        assert_eq!(
            (mine[0].id.as_str(), mine[0].total_seconds),
            (id.as_str(), 60)
        );
    }

    // a Ubisoft record of the same folder folds into the Steam game
    let dir = lib.join("steamapps/common/Unlisted");
    let dir = dir.to_string_lossy().into_owned();
    let mut libs = LibraryIndex::default();
    libs.insert(InstalledGame {
        store: Launcher::Ubisoft,
        key: "9".into(),
        name: "Unlisted Game Deluxe".into(),
        prefix: format!("{}/", dir.replace('\\', "/").to_lowercase()),
        install_dir: dir,
        launch_exe: None,
        sig_id: None,
        launch_code: Some("9".into()),
    });
    det.libs = libs;
    // before the first launch, and after it
    for rows in [vec![], vec![row(Some(UNKNOWN))]] {
        let installed: Vec<_> = list(&det, &rows)
            .into_iter()
            .filter(|e| e.installed)
            .collect();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].id, id);
    }
}

#[test]
fn a_never_launched_game_can_be_excluded() {
    let tmp = tempfile::tempdir().unwrap();
    manifest(tmp.path(), UNKNOWN, "Unlisted Game", "Unlisted", Some(4));
    let env = SimEnv::new("C:/none.exe:1", Arc::new(|| 0)).unwrap();
    let mut e = Engine::new(
        Store::open_in_memory().unwrap(),
        Box::new(env),
        fixed_offset_day_fn(0),
    )
    .unwrap();
    e.detector.steam = SteamIndex::from_libraries(&[tmp.path().to_path_buf()]);
    let id = format!("steam:{UNKNOWN}");
    e.set_game_excluded(&id, true, 1_700_000_000).unwrap();
    let rows = e.tracker.store.list_games().unwrap();
    assert_eq!(rows[0].name, "Unlisted Game");
    assert_eq!(rows[0].steam_appid, Some(UNKNOWN));
    let out = list(&e.detector, &rows);
    let mine: Vec<_> = out.iter().filter(|x| x.id == id).collect();
    assert_eq!(mine.len(), 1);
    assert!(mine[0].installed && mine[0].excluded);
    assert!(e.detector.excluded_games.contains(&id));
}

#[test]
fn installed_games_waiting_for_an_update_stay_listed_partial_downloads_do_not() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path();
    manifest(
        lib,
        4_000_000_010,
        "Update Queued",
        "Update Queued",
        Some(6),
    ); // FullyInstalled | UpdateRequired
    manifest(
        lib,
        4_000_000_011,
        "Update Started",
        "Update Started",
        Some(1026),
    ); // UpdateRequired | UpdateStarted
    manifest(
        lib,
        4_000_000_012,
        "Downloading",
        "Downloading",
        Some(1_048_576),
    ); // Downloading only
    manifest(lib, 4_000_000_014, "No Flags", "No Flags", None);
    let det = detector(lib);
    let out = list(&det, &[]);
    let listed = |appid: u32| {
        out.iter()
            .any(|e| e.installed && e.steam_appid == Some(appid))
    };
    assert!(listed(4_000_000_010));
    assert!(listed(4_000_000_011));
    assert!(!listed(4_000_000_012));
    assert!(listed(4_000_000_014));
}

#[test]
fn dont_track_saved_under_the_old_steam_id_still_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path();
    let (appid, slug) = detectable_app(&detector(lib));
    manifest(lib, appid, "Listed Game", "Listed", Some(4));
    let env = SimEnv::new("C:/none.exe:1", Arc::new(|| 0)).unwrap();
    let mut e = Engine::new(
        Store::open_in_memory().unwrap(),
        Box::new(env),
        fixed_offset_day_fn(0),
    )
    .unwrap();
    e.detector.steam = SteamIndex::from_libraries(&[lib.to_path_buf()]);
    e.detector.detectable = detector(lib).detectable;
    assert_ne!(slug, format!("steam:{appid}"));
    // excluded earlier, when the id was still steam:<appid>
    let old = format!("steam:{appid}");
    e.tracker
        .store
        .upsert_game(&old, "Listed Game", "signature", Some(appid), 1)
        .unwrap();
    e.tracker.store.set_game_excluded(&old, true).unwrap();
    e.reload_rules().unwrap();
    assert!(e.detector.excluded_games.contains(&slug));
    let rows = e.tracker.store.list_games().unwrap();
    let out = list(&e.detector, &rows);
    let mine: Vec<_> = out.iter().filter(|x| x.id == slug).collect();
    assert_eq!(mine.len(), 1);
    assert!(mine[0].excluded);

    // turning it back on lifts the old exclusion too
    e.set_game_excluded(&slug, false, 2).unwrap();
    assert!(!e.detector.excluded_games.contains(&slug));
}

#[test]
fn a_saved_path_under_the_old_steam_id_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path();
    let (appid, slug) = detectable_app(&detector(lib));
    manifest(lib, appid, "Listed Game", "Listed", Some(4));
    let det = detector(lib);
    let old = format!("steam:{appid}");
    let custom = lib
        .join("steamapps/common/Listed/Custom.exe")
        .to_string_lossy()
        .into_owned();
    let rows = [GameRow {
        id: old.clone(),
        name: "Listed Game".into(),
        source: "auto".into(),
        steam_appid: Some(appid),
        excluded: false,
        total_seconds: 60,
        sessions: 1,
        last_played: None,
    }];
    let settings = BTreeMap::from([(format!("game_path:{old}"), custom.clone())]);
    let mut out = catalog::build(&det.sigs, &det.steam, &det.libs, &rows, &settings);
    catalog::add_steam_apps(&mut out, &det, &rows, &settings);
    let out = catalog::merge_dupes(out, &det.overrides);
    let mine: Vec<_> = out.iter().filter(|e| e.id == slug).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].game_path.as_deref(), Some(custom.as_str()));
    assert!(!out.iter().any(|e| e.id == old));
}

#[test]
fn exclusions_follow_the_game_when_detection_lists_change() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path();
    let (appid, slug) = detectable_app(&detector(lib));
    manifest(lib, appid, "Listed Game", "Listed", Some(4));
    let env = SimEnv::new("C:/none.exe:1", Arc::new(|| 0)).unwrap();
    let mut e = Engine::new(
        Store::open_in_memory().unwrap(),
        Box::new(env),
        fixed_offset_day_fn(0),
    )
    .unwrap();
    e.detector.steam = SteamIndex::from_libraries(&[lib.to_path_buf()]);
    let old = format!("steam:{appid}");
    e.tracker
        .store
        .upsert_game(&old, "Listed Game", "signature", Some(appid), 1)
        .unwrap();
    e.tracker.store.set_game_excluded(&old, true).unwrap();
    e.reload_rules().unwrap();
    assert!(e.detector.excluded_games.contains(&old));
    assert!(!e.detector.excluded_games.contains(&slug));

    let db = fraglink_core::detectable::DetectableDb::from_json(include_bytes!(
        "fixtures/detectable_steam.json"
    ))
    .unwrap();
    e.set_detectable(db);
    assert!(e.detector.excluded_games.contains(&slug));

    let ov = fraglink_core::overrides::Overrides::from_json(&format!(
        r#"{{"schema":1,"version":"t","rules":[],"aliases":[{{"from":"{slug}","to":"renamed_game"}}]}}"#
    ))
    .unwrap();
    e.set_overrides(ov);
    assert!(e.detector.excluded_games.contains("renamed_game"));

    let exe = lib.join("steamapps/common/Listed/Game.exe");
    let procs = [ProcInfo {
        pid: 1,
        name: "Game.exe".into(),
        path: Some(exe.to_string_lossy().into_owned()),
    }];
    assert!(e.detector.detect(&procs, None).is_empty());

    e.set_game_excluded("renamed_game", false, 2).unwrap();
    assert!(!e.detector.excluded_games.contains("renamed_game"));
    assert_eq!(e.detector.detect(&procs, None)[0].game_id, "renamed_game");
}

#[test]
fn re_enabling_a_steam_game_clears_the_exclusion_of_a_folded_launcher_row() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path();
    manifest(lib, UNKNOWN, "Unlisted Game", "Unlisted", Some(4));
    let env = SimEnv::new("C:/none.exe:1", Arc::new(|| 0)).unwrap();
    let mut e = Engine::new(
        Store::open_in_memory().unwrap(),
        Box::new(env),
        fixed_offset_day_fn(0),
    )
    .unwrap();
    e.detector.steam = SteamIndex::from_libraries(&[lib.to_path_buf()]);
    let dir = lib
        .join("steamapps/common/Unlisted")
        .to_string_lossy()
        .into_owned();
    e.detector.libs.insert(InstalledGame {
        store: Launcher::Ubisoft,
        key: "9".into(),
        name: "Unlisted Game Deluxe".into(),
        prefix: format!("{}/", dir.replace('\\', "/").to_lowercase()),
        install_dir: dir,
        launch_exe: None,
        sig_id: None,
        launch_code: Some("9".into()),
    });
    for (id, name) in [
        ("ubisoft:9", "Unlisted Game Deluxe"),
        ("ubisoft:10", "Other"),
    ] {
        e.tracker
            .store
            .upsert_game(id, name, "signature", None, 1)
            .unwrap();
        e.tracker.store.set_game_excluded(id, true).unwrap();
    }
    e.reload_rules().unwrap();

    let id = format!("steam:{UNKNOWN}");
    let shown = |e: &Engine| {
        list(&e.detector, &e.tracker.store.list_games().unwrap())
            .into_iter()
            .find(|x| x.id == id)
            .unwrap()
    };
    assert!(shown(&e).excluded);

    e.set_game_excluded(&id, false, 2).unwrap();
    assert!(!shown(&e).excluded);
    assert!(!e.detector.excluded_games.contains("ubisoft:9"));
    assert!(e.detector.excluded_games.contains("ubisoft:10"));
}
