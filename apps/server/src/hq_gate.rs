//! The HQ gate: `GET /api/v1/hq/gate`, which Caddy's `forward_auth` asks before it
//! serves any HQ file (see `deploy/hq-gate.Caddyfile.proposed`).
//!
//! 204 lets the request through. Anything else is what the browser gets instead.
//! The account is checked in the database every time; nothing is cached, and any
//! failure to check refuses.
//!
//! Idle timer: a staff session is kept alive by a gate check only when the person
//! themselves opened a page (`Sec-Fetch-User: ?1`, which browsers leave off
//! scripted reloads and background requests). Polled data never keeps it alive.
//! The Admin page's API calls still count as activity in the API itself, as before.

use crate::error::ApiResult;
use crate::{auth, hq, AppState};
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

const FORWARDED_METHOD: &str = "x-forwarded-method";
const FORWARDED_URI: &str = "x-forwarded-uri";
const UNAVAILABLE_TEXT: &str = "HQ isn't available right now.";

enum Verdict {
    Staff,
    Wall,
    /// A Wall session asking for something under `admin/`.
    WallAdmin,
    /// A Wall session trying to change something.
    WallWrite,
    SignedOut,
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The method of the request Caddy is asking about.
fn original_method<'a>(headers: &'a HeaderMap, method: &'a Method) -> &'a str {
    header_str(headers, FORWARDED_METHOD).unwrap_or(method.as_str())
}

/// Is a person (or their browser) opening a page, rather than fetching a resource?
fn is_navigation(headers: &HeaderMap, method: &str) -> bool {
    if method != "GET" && method != "HEAD" {
        return false;
    }
    header_str(headers, "sec-fetch-dest") == Some("document")
        || header_str(headers, "accept")
            .is_some_and(|a| a.to_ascii_lowercase().contains("text/html"))
}

fn path_of(uri: &str) -> &str {
    uri.split(['?', '#']).next().unwrap_or("")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Lower-case path segments after decoding, as generously as any file server might.
fn segments(uri: &str) -> Vec<String> {
    let mut path = path_of(uri).to_string();
    for _ in 0..3 {
        path = percent_decode(&path);
    }
    path.split(['/', '\\'])
        .map(|s| s.trim_end_matches(['.', ' ', '\0']).to_ascii_lowercase())
        .collect()
}

/// Deliberately blunt: any `admin` segment anywhere, so no `..`, doubled slash or
/// encoding can walk around it.
fn touches_admin(uri: &str) -> bool {
    segments(uri).iter().any(|s| s == "admin")
}

fn is_admin_api(uri: &str) -> bool {
    segments(uri)
        .windows(2)
        .any(|w| w[0] == "admin" && w[1] == "api")
}

/// The two Admin API calls a Wall session may make: read its own session, and sign
/// out. Matched exactly, with nothing to decode or resolve.
fn wall_may_call(method: &str, uri: &str, hq_path: Option<&str>) -> bool {
    let path = path_of(uri);
    let tail = match method {
        "GET" | "HEAD" => "admin/api/v1/hq/session",
        "POST" => "admin/api/v1/hq/logout",
        _ => return false,
    };
    let Some(base) = path.strip_suffix(tail) else {
        return false;
    };
    match hq_path {
        Some(p) => base == p,
        None => {
            base.ends_with('/')
                && !base.contains(['%', '\\'])
                && !base.contains("..")
                && !touches_admin(base)
        }
    }
}

/// Relative link from the refused admin page to the sign-in page.
fn signin_link(uri: &str) -> String {
    let parts: Vec<&str> = path_of(uri).split('/').collect();
    let admin = parts
        .iter()
        .position(|p| percent_decode(p).eq_ignore_ascii_case("admin"));
    let ups = admin.map_or(1, |i| (parts.len() - 1 - i).min(8));
    format!("{}signin/?switch=1", "../".repeat(ups))
}

async fn decide(st: &AppState, headers: &HeaderMap, method: &str) -> ApiResult<Verdict> {
    if let Some(token) = auth::cookie_value(headers, hq::COOKIE) {
        let opened_by_hand =
            is_navigation(headers, method) && header_str(headers, "sec-fetch-user") == Some("?1");
        if hq::load_session_with(st, &token, opened_by_hand)
            .await?
            .is_some()
        {
            return Ok(Verdict::Staff);
        }
    }
    let Some(token) = auth::cookie_value(headers, hq::WALL_COOKIE) else {
        return Ok(Verdict::SignedOut);
    };
    if hq::load_wall_session(st, &token).await?.is_none() {
        return Ok(Verdict::SignedOut);
    }
    let uris: Vec<&str> = headers
        .get_all(FORWARDED_URI)
        .iter()
        .map(|v| v.to_str().unwrap_or(""))
        .collect();
    // without knowing what is being asked for, a Wall session gets nothing
    if uris.is_empty() || uris.iter().any(|u| u.is_empty()) {
        return Ok(Verdict::WallAdmin);
    }
    if uris.len() == 1 && wall_may_call(method, uris[0], st.cfg.hq_cookie_path.as_deref()) {
        return Ok(Verdict::Wall);
    }
    if uris.iter().any(|u| touches_admin(u)) {
        return Ok(Verdict::WallAdmin);
    }
    if method != "GET" && method != "HEAD" {
        return Ok(Verdict::WallWrite);
    }
    Ok(Verdict::Wall)
}

fn html(status: StatusCode, body: impl Into<Body>) -> Response {
    let body: Body = body.into();
    (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        body,
    )
        .into_response()
}

fn small_page(status: StatusCode, body: &str) -> Response {
    html(
        status,
        format!(
            "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>Fraglink HQ</title></head><body>{body}</body></html>\n"
        ),
    )
}

fn unavailable(navigation: bool) -> Response {
    if navigation {
        small_page(
            StatusCode::SERVICE_UNAVAILABLE,
            &format!("<p>{UNAVAILABLE_TEXT}</p>"),
        )
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "unavailable" })),
        )
            .into_response()
    }
}

/// The sign-in page, read from `FRAGLINK_HQ_SIGNIN_DIR` each time.
async fn signin_page(st: &AppState) -> Response {
    let Some(dir) = st.cfg.hq_signin_dir.clone() else {
        tracing::warn!("HQ sign-in page: FRAGLINK_HQ_SIGNIN_DIR is not set");
        return unavailable(true);
    };
    let read = tokio::task::spawn_blocking(move || std::fs::read(dir.join("index.html"))).await;
    match read {
        Ok(Ok(page)) => html(StatusCode::UNAUTHORIZED, page),
        Ok(Err(e)) => {
            tracing::warn!("HQ sign-in page can't be read: {}", e.kind());
            unavailable(true)
        }
        Err(e) => {
            tracing::warn!("HQ sign-in page task: {e}");
            unavailable(true)
        }
    }
}

fn pass(kind: &'static str) -> Response {
    (
        StatusCode::NO_CONTENT,
        [(HeaderName::from_static("x-hq-session"), kind)],
    )
        .into_response()
}

fn refused(error: &str) -> Response {
    (StatusCode::FORBIDDEN, Json(json!({ "error": error }))).into_response()
}

async fn answer(st: &AppState, headers: &HeaderMap, method: &Method) -> Response {
    if !hq::hq_requested(headers) {
        return crate::error::AppError::not_found().into_response();
    }
    let method = original_method(headers, method);
    let navigation = is_navigation(headers, method);
    let uri = header_str(headers, FORWARDED_URI).unwrap_or("");
    match decide(st, headers, method).await {
        Ok(Verdict::Staff) => pass("staff"),
        Ok(Verdict::Wall) => pass("wall"),
        Ok(Verdict::WallAdmin) => {
            if navigation && !is_admin_api(uri) {
                small_page(
                    StatusCode::FORBIDDEN,
                    &format!(
                        "<p>Admin isn't available on a remembered display. \
                         Sign in with your staff account to open Admin.</p>\
                         <p><a href=\"{}\">Sign in</a></p>",
                        signin_link(uri)
                    ),
                )
            } else {
                refused("read_only")
            }
        }
        Ok(Verdict::WallWrite) => refused("read_only"),
        Ok(Verdict::SignedOut) if navigation => signin_page(st).await,
        Ok(Verdict::SignedOut) => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "signin_required" })),
        )
            .into_response(),
        Err(e) => {
            tracing::warn!(code = e.code, "HQ gate could not check a session");
            unavailable(navigation)
        }
    }
}

pub(crate) async fn gate(
    State(st): State<AppState>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let mut res = answer(&st, &headers, &method).await;
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        HeaderName::from_static("x-robots-tag"),
        HeaderValue::from_static("noindex, nofollow, noarchive"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_is_spotted_however_it_is_spelled() {
        for uri in [
            "/office/x/admin",
            "/office/x/admin/",
            "/office/x/ADMIN/app.js",
            "/office/x/%61dmin/",
            "/office/x/%2561dmin/",
            "/office/x%2Fadmin%2F",
            "/office/x/signin/../admin/",
            "/office/x/signin/%2e%2e/admin/",
            "/office/x//admin//",
            "/office/x\\admin\\",
            "/office/x/admin./",
            "/office/x/admin%00",
        ] {
            assert!(touches_admin(uri), "{uri}");
        }
        for uri in [
            "/office/x/",
            "/office/x/admins.json",
            "/office/x/feed.json?next=/admin/",
        ] {
            assert!(!touches_admin(uri), "{uri}");
        }
    }

    #[test]
    fn wall_may_only_read_its_session_and_sign_out() {
        let p = Some("/office/x/");
        assert!(wall_may_call("GET", "/office/x/admin/api/v1/hq/session", p));
        assert!(wall_may_call("POST", "/office/x/admin/api/v1/hq/logout", p));
        assert!(wall_may_call(
            "GET",
            "/office/x/admin/api/v1/hq/session",
            None
        ));
        for (m, uri) in [
            ("POST", "/office/x/admin/api/v1/hq/session"),
            ("GET", "/office/x/admin/api/v1/hq/csrf"),
            ("GET", "/office/x/admin/api/v1/admin/users"),
            (
                "GET",
                "/office/x/admin/api/v1/admin/../admin/api/v1/hq/session",
            ),
            ("GET", "/office/x/%2e%2e/admin/api/v1/hq/session"),
            ("GET", "/office/y/admin/api/v1/hq/session"),
        ] {
            assert!(!wall_may_call(m, uri, p), "{m} {uri}");
        }
    }

    #[test]
    fn signin_link_is_relative_to_the_refused_page() {
        assert_eq!(signin_link("/office/x/admin/"), "../signin/?switch=1");
        assert_eq!(signin_link("/office/x/admin"), "signin/?switch=1");
        assert_eq!(signin_link("/office/x/admin/a/b"), "../../signin/?switch=1");
    }
}
