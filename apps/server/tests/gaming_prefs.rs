mod common;
use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn gaming_preferences_save_load_and_privacy(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "gp1@example.com", "gpa").await;
    let b = signup(&app, "gp2@example.com", "gpb").await;

    let me = api(&app, "GET", "/api/v1/me", Some(&a), None).await.json();
    assert!(me["user"]["favorite_genres"].is_null(), "{me}");
    assert!(me["user"]["usually_on"].is_null(), "{me}");
    assert!(me["user"]["voice_chat"].is_null(), "{me}");
    assert!(me["user"]["gaming_region"].is_null(), "{me}");
    assert_eq!(me["user"]["privacy"]["gaming_preferences"], true);

    let saved = api(
        &app,
        "POST",
        "/api/v1/me/profile",
        Some(&a),
        Some(json!({
            "about": "hi",
            "favorite_genres": "  MMO, Hero shooter, Sim  ",
            "usually_on": "Evenings & weekends",
            "voice_chat": "Discord",
            "gaming_region": "OCE"
        })),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert_eq!(saved.json()["favorite_genres"], "MMO, Hero shooter, Sim");
    assert_eq!(saved.json()["usually_on"], "Evenings & weekends");
    assert_eq!(saved.json()["voice_chat"], "Discord");
    assert_eq!(saved.json()["gaming_region"], "OCE");

    let me = api(&app, "GET", "/api/v1/me", Some(&a), None).await.json();
    assert_eq!(me["user"]["favorite_genres"], "MMO, Hero shooter, Sim");
    assert_eq!(me["user"]["gaming_region"], "OCE");

    let profile = api(&app, "GET", "/api/v1/users/gpa/profile", Some(&a), None)
        .await
        .json();
    assert_eq!(profile["favorite_genres"], "MMO, Hero shooter, Sim");
    assert_eq!(profile["usually_on"], "Evenings & weekends");
    assert_eq!(profile["voice_chat"], "Discord");
    assert_eq!(profile["gaming_region"], "OCE");

    // Saving other profile fields leaves gaming preferences alone.
    let again = api(
        &app,
        "POST",
        "/api/v1/me/profile",
        Some(&a),
        Some(json!({"about": "still here", "location": "Sydney", "rig": {}})),
    )
    .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text);
    assert_eq!(again.json()["favorite_genres"], "MMO, Hero shooter, Sim");
    assert_eq!(again.json()["gaming_region"], "OCE");

    let too_long = api(
        &app,
        "POST",
        "/api/v1/me/profile",
        Some(&a),
        Some(json!({"gaming_region": "this-region-name-is-way-too-long"})),
    )
    .await;
    assert_eq!(
        too_long.status,
        StatusCode::BAD_REQUEST,
        "{}",
        too_long.text
    );

    let cleared = api(
        &app,
        "POST",
        "/api/v1/me/profile",
        Some(&a),
        Some(json!({"favorite_genres": "", "usually_on": "", "voice_chat": "  ", "gaming_region": "NA"})),
    )
    .await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.text);
    assert!(cleared.json()["favorite_genres"].is_null());
    assert!(cleared.json()["usually_on"].is_null());
    assert!(cleared.json()["voice_chat"].is_null());
    assert_eq!(cleared.json()["gaming_region"], "NA");

    let restored = api(
        &app,
        "POST",
        "/api/v1/me/profile",
        Some(&a),
        Some(json!({
            "favorite_genres": "MMO",
            "usually_on": "Evenings",
            "voice_chat": "Discord",
            "gaming_region": "OCE"
        })),
    )
    .await;
    assert_eq!(restored.status, StatusCode::OK, "{}", restored.text);

    let nulled = api(
        &app,
        "POST",
        "/api/v1/me/profile",
        Some(&a),
        Some(json!({
            "favorite_genres": null,
            "usually_on": null,
            "voice_chat": null,
            "gaming_region": null
        })),
    )
    .await;
    assert_eq!(nulled.status, StatusCode::OK, "{}", nulled.text);
    assert!(nulled.json()["favorite_genres"].is_null());
    assert!(nulled.json()["usually_on"].is_null());
    assert!(nulled.json()["voice_chat"].is_null());
    assert!(nulled.json()["gaming_region"].is_null());

    let region = api(
        &app,
        "POST",
        "/api/v1/me/profile",
        Some(&a),
        Some(json!({"gaming_region": "NA"})),
    )
    .await;
    assert_eq!(region.status, StatusCode::OK, "{}", region.text);
    assert_eq!(region.json()["gaming_region"], "NA");

    api(
        &app,
        "POST",
        "/api/v1/me/privacy",
        Some(&a),
        Some(json!({"public_profile": true, "privacy": {"gaming_preferences": false}})),
    )
    .await;
    let hidden = api(&app, "GET", "/api/v1/users/gpa/profile", Some(&b), None)
        .await
        .json();
    assert!(hidden["favorite_genres"].is_null(), "{hidden}");
    assert!(hidden["gaming_region"].is_null(), "{hidden}");
    let own = api(&app, "GET", "/api/v1/users/gpa/profile", Some(&a), None)
        .await
        .json();
    assert_eq!(own["gaming_region"], "NA");

    let cols: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT favorite_genres, gaming_region FROM users WHERE handle = 'gpa'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(cols.0.is_none());
    assert_eq!(cols.1.as_deref(), Some("NA"));
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn new_region_offsets_save_and_show_on_profile(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let a = signup(&app, "gpr@example.com", "gpr").await;
    for region in [
        "NZ (GMT+12/+13)",
        "NA Mountain (GMT-7)",
        "South Asia (GMT+5:30)",
    ] {
        let saved = api(
            &app,
            "POST",
            "/api/v1/me/profile",
            Some(&a),
            Some(json!({ "gaming_region": region })),
        )
        .await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
        assert_eq!(saved.json()["gaming_region"], region);
        let me = api(&app, "GET", "/api/v1/me", Some(&a), None).await.json();
        assert_eq!(me["user"]["gaming_region"], region);
        let profile = api(&app, "GET", "/api/v1/users/gpr/profile", Some(&a), None)
            .await
            .json();
        assert_eq!(profile["gaming_region"], region);
    }
}
