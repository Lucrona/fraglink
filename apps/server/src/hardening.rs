//! Request and response hardening applied to the whole router: which proxy may name the
//! client's IP, and defence-in-depth response headers (Caddy sets the site's own on
//! HTTPS; these also cover direct and plain-HTTP requests).

use crate::error::{ApiResult, AppError};
use crate::AppState;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::net::{IpAddr, SocketAddr};

/// Loopback (Caddy on the same machine) is always trusted; `extra` comes from
/// `FRAGLINK_TRUSTED_PROXIES`.
fn trusted(peer: IpAddr, extra: &[IpAddr]) -> bool {
    let peer = peer.to_canonical();
    peer.is_loopback() || extra.iter().any(|p| p.to_canonical() == peer)
}

/// A caller that isn't a trusted proxy can't choose its own IP: its forwarding headers
/// are replaced with the address it actually connected from.
pub async fn client_address(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    if let Some(peer) = peer.filter(|p| !trusted(*p, &st.cfg.trusted_proxies)) {
        let h = req.headers_mut();
        h.remove("cf-connecting-ip");
        h.remove("x-real-ip");
        h.remove("x-forwarded-for");
        if let Ok(v) = HeaderValue::from_str(&peer.to_canonical().to_string()) {
            h.insert("x-forwarded-for", v);
        }
    }
    next.run(req).await
}

/// Our pages send `X-Fraglink-CSRF: 1`. Another site can't add a header like that without
/// a CORS preflight, which is never granted; the browser's own origin headers are checked
/// as well.
pub fn from_our_pages(headers: &HeaderMap, st: &AppState) -> ApiResult<()> {
    let value = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if value("x-fraglink-csrf") != Some("1") {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "csrf_required",
            "Reload the page and try again.",
        ));
    }
    if value("sec-fetch-site").is_some_and(|s| s != "same-origin" && s != "none") {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "bad_origin",
            "Request came from another site.",
        ));
    }
    crate::api::same_origin(headers, st)
}

/// API writes that can be made with the session cookie. HQ has its own CSRF tokens; the two
/// plain HTML forms never act on the session.
fn cookie_write_path(path: &str) -> bool {
    path.starts_with("/api/v1/")
        && !path.starts_with("/api/v1/hq/")
        && path != "/api/v1/form-fallback"
        // carries its own one-time token (see `connect::confirm`)
        && !(path.starts_with("/api/v1/connect/") && path.ends_with("/confirm"))
}

/// CSRF guard for every cookie-authenticated write. Bearer calls (the app, API clients)
/// are not affected: a browser never adds that header on its own.
pub async fn csrf(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let headers = req.headers();
    // staff calls from HQ are checked by `hq::staff_from_hq`, which ignores this cookie
    let hq = path.starts_with("/api/v1/admin/") && crate::hq::hq_requested(headers);
    let cookie_sign_in =
        crate::auth::bearer_or_cookie_headers(headers).is_some_and(|(_, via_cookie)| via_cookie);
    if !req.method().is_safe() && cookie_write_path(path) && !hq && cookie_sign_in {
        if let Err(e) = from_our_pages(headers, &st) {
            return e.into_response();
        }
    }
    next.run(req).await
}

/// Responses that carry, or were asked for with, somebody's sign-in.
fn private_path(path: &str) -> bool {
    [
        "/api/v1/auth/",
        "/api/v1/me",
        "/api/v1/device",
        "/api/v1/connect",
        "/api/v1/admin",
        "/api/v1/hq",
        "/api/v1/export",
        "/api/v1/notify/",
        "/login",
        "/signup",
        "/logout",
        "/pair",
        "/auth/",
        "/web/",
    ]
    .iter()
    .any(|p| path.starts_with(p))
}

/// Adds headers only where a handler didn't set its own, so deliberate public caching
/// (avatars, icons, art, news) is unchanged.
pub async fn security_headers(req: Request, next: Next) -> Response {
    let signed_in = req.headers().contains_key(header::AUTHORIZATION)
        || crate::auth::cookie_value(req.headers(), crate::auth::SESSION_COOKIE).is_some()
        || crate::auth::cookie_value(req.headers(), crate::hq::COOKIE).is_some();
    let private = private_path(req.uri().path());
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    let mut add = |name: HeaderName, value: &'static str| {
        h.entry(name).or_insert(HeaderValue::from_static(value));
    };
    add(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    add(header::X_FRAME_OPTIONS, "DENY");
    add(header::REFERRER_POLICY, "strict-origin-when-cross-origin");
    add(
        HeaderName::from_static("permissions-policy"),
        PERMISSIONS_POLICY,
    );
    if signed_in || private {
        add(header::CACHE_CONTROL, "no-store");
    }
    res
}

/// Browser features no Fraglink page uses.
pub const PERMISSIONS_POLICY: &str =
    "accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()";

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_trusted_peer_can_name_the_client_in_x_real_ip() {
        use axum::body::Body;
        use tower::ServiceExt;
        // never connects: the middleware only reads the config
        let db = sqlx::PgPool::connect_lazy("postgres://unused@127.0.0.1/unused").unwrap();
        let st = AppState::new(db, crate::Config::for_tests("postgres://unused"));
        let app = axum::Router::new()
            .route(
                "/",
                axum::routing::get(|h: axum::http::HeaderMap| async move { crate::client_ip(&h) }),
            )
            .layer(axum::middleware::from_fn_with_state(st, client_address));
        for (peer, want) in [
            ("203.0.113.50:4000", "203.0.113.50"),
            ("[::ffff:203.0.113.50]:4000", "203.0.113.50"),
            ("127.0.0.1:4000", "198.51.100.7"),
            ("[::1]:4000", "198.51.100.7"),
        ] {
            let mut req = Request::builder()
                .uri("/")
                .header("x-real-ip", "198.51.100.7")
                .header("x-forwarded-for", "192.0.2.1")
                .body(Body::empty())
                .unwrap();
            let addr: SocketAddr = peer.parse().unwrap();
            req.extensions_mut().insert(ConnectInfo(addr));
            let res = app.clone().oneshot(req).await.unwrap();
            let got = axum::body::to_bytes(res.into_body(), 100).await.unwrap();
            assert_eq!(got, want.as_bytes(), "{peer}");
        }
    }

    #[test]
    fn only_loopback_and_listed_proxies_are_trusted() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(trusted(ip("127.0.0.1"), &[]));
        assert!(trusted(ip("::1"), &[]));
        assert!(trusted(ip("::ffff:127.0.0.1"), &[]));
        assert!(!trusted(ip("203.0.113.5"), &[]));
        assert!(!trusted(ip("172.18.0.1"), &[]));
        assert!(trusted(ip("172.18.0.1"), &[ip("172.18.0.1")]));
    }
}
