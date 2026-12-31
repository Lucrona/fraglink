//! Linking an outside account: what the provider's redirect back does, depending on the
//! browser it arrives in. Steam against a local mock of its OpenID endpoint.
mod common;
use axum::body::Body;
use axum::extract::Form;
use axum::http::{header, Request, StatusCode};
use axum::routing::post;
use axum::Router;
use common::*;
use sqlx::PgPool;
use std::collections::HashMap;

const STEAMID: &str = "76561197960287930";
/// Both the start and the return come from this address.
const IP: &str = "203.0.113.7";

async fn mock_openid() -> String {
    async fn check(Form(_): Form<HashMap<String, String>>) -> &'static str {
        "ns:http://specs.openid.net/auth/2.0\nis_valid:true\n"
    }
    let app = Router::new().route("/openid/login", post(check));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/openid/login")
}

/// Start a Steam link; returns the one-time state.
async fn start(app: &Router, token: &str) -> String {
    let req = Request::post("/api/v1/connect/steam/start")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-real-ip", IP)
        .body(Body::empty())
        .unwrap();
    let r = send(app, req).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.headers[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .strip_prefix("fl_connect=")
        .unwrap()
        .to_string()
}

/// The provider sending the browser back, with or without the starting browser's cookie.
async fn come_back(app: &Router, openid: &str, state: &str, cookie: bool) -> Resp {
    let claimed = format!("https://steamcommunity.com/openid/id/{STEAMID}");
    let return_to = format!("{ORIGIN}/api/v1/connect/steam/return?state={state}");
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("state", state),
            ("openid.ns", "http://specs.openid.net/auth/2.0"),
            ("openid.mode", "id_res"),
            ("openid.op_endpoint", openid),
            ("openid.claimed_id", &claimed),
            ("openid.return_to", &return_to),
            ("openid.sig", "sig"),
        ])
        .finish();
    let mut req =
        Request::get(format!("/api/v1/connect/steam/return?{query}")).header("x-real-ip", IP);
    if cookie {
        req = req.header(header::COOKIE, format!("fl_connect={state}"));
    }
    send(app, req.body(Body::empty()).unwrap()).await
}

async fn links(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM linked_accounts WHERE provider = 'steam'")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn setup(pool: PgPool) -> (Router, String, String) {
    let openid = mock_openid().await;
    let url = openid.clone();
    let app = fraglink_server::router(state_with(pool, move |c| c.steam_openid_url = url));
    let token = signup(&app, "link@example.com", "linker").await;
    (app, openid, token)
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn the_starting_browser_links_directly(pool: PgPool) {
    let (app, openid, token) = setup(pool.clone()).await;
    let state = start(&app, &token).await;
    let r = come_back(&app, &openid, &state, true).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.text);
    assert!(r.location().contains("connected=steam"), "{}", r.location());
    assert_eq!(links(&pool).await, 1);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn another_browser_is_asked_first_even_on_the_same_address(pool: PgPool) {
    let (app, openid, token) = setup(pool.clone()).await;
    let state = start(&app, &token).await;
    let r = come_back(&app, &openid, &state, false).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.text.contains("Link to linker"), "{}", r.text);
    assert!(r.text.contains("/api/v1/connect/steam/confirm"));
    assert_eq!(links(&pool).await, 0);

    let ask = r
        .text
        .split("name=\"token\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let body = format!("token={ask}");
    let confirm = "/api/v1/connect/steam/confirm";
    let r = form(&app, confirm, None, Some(ORIGIN), &body).await;
    assert!(r.location().contains("connected=steam"), "{}", r.location());
    assert_eq!(links(&pool).await, 1);
    // the token works once
    let r = form(&app, confirm, None, Some(ORIGIN), &body).await;
    assert!(
        r.location().contains("connect_error=expired"),
        "{}",
        r.location()
    );
}
