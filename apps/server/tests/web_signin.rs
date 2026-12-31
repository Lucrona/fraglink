//! The server's own sign-up and sign-in forms (used by pairing and Steam sign-in) do the
//! same checks and follow-ups as the JSON API.
mod common;
use axum::extract::Form;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use common::*;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::HashMap;

const LOGIN: &str = "email=form%40example.com&password=correct+horse+battery";
const SIGNUP: &str = "email=new%40example.com&handle=newbie&password=correct+horse+battery&dob_year=1990&dob_month=01&dob_day=15";

/// Accepts only the response "good".
async fn mock_siteverify() -> String {
    async fn verify(Form(f): Form<HashMap<String, String>>) -> Json<Value> {
        Json(json!({ "success": f.get("response").map(String::as_str) == Some("good") }))
    }
    let app = Router::new().route("/siteverify", post(verify));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/siteverify")
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn forms_show_no_bot_check_when_it_is_off(pool: PgPool) {
    let app = fraglink_server::router(state(pool));
    for path in ["/login", "/signup"] {
        let r = page(&app, path, None).await;
        assert!(!r.text.contains("turnstile"), "{path}");
    }
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn forms_require_the_bot_check_when_it_is_on(pool: PgPool) {
    // the account is made before the check is switched on
    let plain = fraglink_server::router(state(pool.clone()));
    signup(&plain, "form@example.com", "former").await;
    let verify = mock_siteverify().await;
    let app = fraglink_server::router(state_with(pool.clone(), move |c| {
        c.turnstile_secret = Some("x".into());
        c.turnstile_verify_url = verify;
    }));
    for path in ["/login", "/signup"] {
        let r = page(&app, path, None).await;
        assert!(r
            .text
            .contains("challenges.cloudflare.com/turnstile/v0/api.js"));
        assert!(r
            .text
            .contains(r#"data-sitekey="0x4AAAAAAFUF0sKGuaUYzQ8H""#));
    }
    for (path, body) in [("/login", LOGIN), ("/signup", SIGNUP)] {
        for extra in ["", "&cf-turnstile-response=bad"] {
            let r = form(&app, path, None, Some(ORIGIN), &format!("{body}{extra}")).await;
            assert!(r.location().contains("human"), "{path} {}", r.location());
            assert!(r.cookie().is_none(), "{path}");
        }
    }
    assert_eq!(count(&pool, "SELECT count(*) FROM users").await, 1);
    for (path, body) in [("/login", LOGIN), ("/signup", SIGNUP)] {
        let body = format!("{body}&cf-turnstile-response=good");
        let r = form(&app, path, None, Some(ORIGIN), &body).await;
        assert!(r.cookie().is_some(), "{path} {}", r.location());
    }
    assert_eq!(count(&pool, "SELECT count(*) FROM users").await, 2);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn form_signup_sends_the_verification_email(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    let body = SIGNUP.replace("new%40", "formverify%40");
    let r = form(&app, "/signup", None, Some(ORIGIN), &body).await;
    assert!(r.cookie().is_some(), "{}", r.location());
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM email_tokens WHERE purpose = 'verify'"
        )
        .await,
        1
    );
    let sent = fraglink_server::mailer::outbox()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|m| m.to == "formverify@example.com" && m.body.contains("/verify?token="));
    assert!(sent, "verification mail logged");
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn form_sign_in_cancels_a_scheduled_deletion(pool: PgPool) {
    let app = fraglink_server::router(state(pool.clone()));
    signup(&app, "form@example.com", "former").await;
    sqlx::query("UPDATE users SET delete_after = now() + interval '7 days'")
        .execute(&pool)
        .await
        .unwrap();
    let r = form(&app, "/login", None, Some(ORIGIN), LOGIN).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert!(r.cookie().is_some(), "{}", r.location());
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM users WHERE delete_after IS NOT NULL"
        )
        .await,
        0
    );
}
