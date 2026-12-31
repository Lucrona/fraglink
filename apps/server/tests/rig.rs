mod common;
use axum::http::StatusCode;
use axum::Router;
use common::*;
use serde_json::{json, Value};
use sqlx::PgPool;

async fn save(app: &Router, token: &str, body: Value) -> Value {
    let r = api(app, "POST", "/api/v1/me/profile", Some(token), Some(body)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json()["rig"].clone()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn new_fields_save_show_limit_and_hide(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "rig1@example.com", "riga").await;
    let rig = save(
        &app,
        &a,
        json!({"rig": {
            "microphone": "  Shure SM7B  ", "monitor2": "1080p", "controller": "DualSense",
            "chair": "Secretlab", "other": "x".repeat(80), "bogus": "no"
        }}),
    )
    .await;
    assert_eq!(
        rig,
        json!({"microphone": "Shure SM7B", "monitor2": "1080p", "controller": "DualSense",
               "chair": "Secretlab", "other": "x".repeat(60)})
    );
    let p = api(&app, "GET", "/api/v1/users/riga/profile", Some(&a), None)
        .await
        .json();
    assert_eq!(p["rig"], rig);

    // the privacy switch still hides the whole rig
    let r = api(
        &app,
        "POST",
        "/api/v1/me/privacy",
        Some(&a),
        Some(json!({"public_profile": true, "privacy": {"rig": false}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let p = api(&app, "GET", "/api/v1/users/riga/profile", None, None)
        .await
        .json();
    assert!(p["rig"].is_null(), "{p}");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn invisible_characters_are_stripped_from_every_field(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "rig2@example.com", "rigb").await;
    let junk = "\u{200b}\u{200c}\u{200d}\u{feff}\u{202e}\u{2066}\u{ad}\u{2060}\u{200f}";
    let rig = save(
        &app,
        &a,
        json!({"rig": {
            "cpu": format!("{junk}Ry{junk}zen{junk}"),
            "other": junk,
            // stripped before the 60 characters are counted
            "chair": format!("{}{}", junk.repeat(10), "c".repeat(60)),
        }}),
    )
    .await;
    assert_eq!(rig, json!({"cpu": "Ryzen", "chair": "c".repeat(60)}));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn saves_that_omit_keys_keep_them(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "rig3@example.com", "rigc").await;
    let full = json!({"cpu": "Ryzen", "headset": "HD 600", "microphone": "SM7B",
                      "monitor2": "1080p", "controller": "Pad", "chair": "Seat", "other": "Desk"});
    save(&app, &a, json!({ "rig": full.clone() })).await;

    // an older client that only knows the old fields
    let rig = save(&app, &a, json!({"rig": {"cpu": "Core i7", "headset": ""}})).await;
    let mut want = full.clone();
    want["cpu"] = json!("Core i7");
    want.as_object_mut().unwrap().remove("headset");
    assert_eq!(rig, want);

    // no rig at all, a null rig and an empty one change nothing
    for body in [
        json!({"about": "hi"}),
        json!({"rig": null}),
        json!({"rig": {}}),
    ] {
        assert_eq!(save(&app, &a, body).await, want);
    }

    // present but empty still clears, and so does a null value
    let rig = save(
        &app,
        &a,
        json!({"rig": {"cpu": "", "microphone": "   ", "chair": null, "monitor2": "",
                       "controller": "", "other": ""}}),
    )
    .await;
    assert_eq!(rig, json!({}));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn concurrent_saves_keep_each_others_keys(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "rig4@example.com", "rigd").await;
    let one = |k: &str| save(&app, &a, json!({ "rig": { k: k } }));
    tokio::join!(
        one("cpu"),
        one("gpu"),
        one("chair"),
        one("other"),
        one("microphone")
    );
    let me = api(&app, "GET", "/api/v1/me", Some(&a), None).await.json();
    assert_eq!(
        me["user"]["rig"],
        json!({"cpu": "cpu", "gpu": "gpu", "chair": "chair", "other": "other",
               "microphone": "microphone"})
    );
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn visually_blank_rig_values_are_cleared(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "rig5@example.com", "rige").await;
    save(
        &app,
        &a,
        json!({"rig": {"cpu": "Ryzen", "chair": "Seat", "other": "Desk"}}),
    )
    .await;
    let rig = save(
        &app,
        &a,
        json!({"rig": {
            "cpu": "⠀⠀",
            "chair": "️",
            "other": "Desk ️",
            "microphone": "⠀SM7B"
        }}),
    )
    .await;
    assert_eq!(rig, json!({"other": "Desk ️", "microphone": "⠀SM7B"}));
}
