//! Content written into the website's HTML for signed-out visitors and search engines, and
//! the beta-only "Private preview" strip.
//!
//! The pages keep their loading skeleton exactly as built. What is added here sits in a
//! clipped, inert block between `<!--ssr-->` and `<!--/ssr-->`, inside the element the
//! site's script replaces, so nothing is ever drawn or shown twice. Only what the public
//! API tells a signed-out viewer may be written here.

use axum::http::{header, HeaderMap};

/// The strip's Caddy template markers (apps/site-web/layout.html). Caddy evaluates them on
/// the static files; pages the server sends are evaluated here, from the same condition.
/// They sit in HTML comments, so a web server without `templates` shows nothing odd.
pub const BETA_OPEN: &str =
    r"<!--{{if regexMatch `(?i)^beta\.playfraglink\.com(:[0-9]+)?$` .Req.Host}}-->";
pub const BETA_CLOSE: &str = "<!--{{end}}-->";
const BETA_HOST: &str = "beta.playfraglink.com";

/// Escaped for HTML text and quoted attributes. Braces too, so that nothing a person typed
/// can ever read as a template if Caddy's `templates` is pointed at these pages.
pub fn esc(s: &str) -> String {
    crate::web::esc(s)
        .replace('{', "&#123;")
        .replace('}', "&#125;")
}

/// The same test as [`BETA_OPEN`]'s: the beta host, any case, with or without a port.
pub fn is_beta(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let name = match host.split_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        Some(_) => return false,
        None => host,
    };
    name.eq_ignore_ascii_case(BETA_HOST)
}

/// A page file as this host should get it. Call it on the file as read, before anything
/// about a person or game is put in.
pub fn for_host(page: String, headers: &HeaderMap) -> String {
    if is_beta(headers) {
        return page.replace(BETA_OPEN, "").replace(BETA_CLOSE, "");
    }
    let mut page = page;
    while let Some(start) = page.find(BETA_OPEN) {
        let Some(len) = page[start..].find(BETA_CLOSE) else {
            break;
        };
        page.replace_range(start..start + len + BETA_CLOSE.len(), "");
    }
    page
}

/// Put `inner` (already escaped HTML) in a crawlable block right after `anchor`. A page
/// without the anchor is returned unchanged.
pub fn insert(mut page: String, anchor: &str, inner: &str) -> String {
    if let Some(at) = page.find(anchor) {
        // Clipped to nothing with inline styles, so no stylesheet can change it; `inert`
        // keeps its links out of the tab order and away from screen readers.
        page.insert_str(
            at + anchor.len(),
            &format!(
                "<!--ssr--><div inert style=\"position:absolute;width:1px;height:1px;margin:-1px;padding:0;border:0;overflow:hidden;clip:rect(0 0 0 0);white-space:nowrap\">{inner}</div><!--/ssr-->"
            ),
        );
    }
    page
}

pub const OG_ALT: &str = "Fraglink, a lightweight gaming tracker for Windows. See what your friends are playing and track your gaming hours.";

/// Preview image and Twitter tags for a page's head. `base` is the canonical site;
/// `title` and `desc` are plain text.
pub fn social(base: &str, title: &str, desc: &str) -> String {
    let image = esc(&format!("{base}/assets/og-card.png"));
    format!(
        "<meta property=\"og:image\" content=\"{image}\"><meta property=\"og:image:width\" content=\"1200\">\
         <meta property=\"og:image:height\" content=\"630\"><meta property=\"og:image:alt\" content=\"{OG_ALT}\">{}",
        twitter(title, desc, &format!("{base}/assets/og-card.png"))
    )
}

/// `twitter:*` tags; all three arguments are plain text.
pub fn twitter(title: &str, desc: &str, image: &str) -> String {
    let alt = if image.ends_with("/assets/og-card.png") {
        format!("<meta name=\"twitter:image:alt\" content=\"{}\">", OG_ALT)
    } else {
        String::new()
    };
    format!(
        "<meta name=\"twitter:card\" content=\"summary_large_image\"><meta name=\"twitter:title\" content=\"{}\"><meta name=\"twitter:description\" content=\"{}\"><meta name=\"twitter:image\" content=\"{}\">{}",
        esc(title),
        esc(desc),
        esc(image),
        alt
    )
}

/// Whether this address may ask for page content right now: it costs database queries, so
/// a flood gets the plain page instead.
pub fn allowed(st: &crate::AppState, headers: &HeaderMap) -> bool {
    st.rate_limit(
        format!("ssr:{}", crate::limit_ip(&crate::client_ip(headers))),
        600,
        std::time::Duration::from_secs(600),
    )
    .is_ok()
}

/// Percent-encoding for one path segment.
pub fn segment(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// "1 hour", "1,234 hours", "45 minutes": the rounding the site uses.
pub fn time(minutes: i64) -> String {
    if minutes < 60 {
        let m = minutes.max(0);
        return format!("{m} minute{}", if m == 1 { "" } else { "s" });
    }
    let h = (minutes + 30) / 60;
    format!(
        "{} hour{}",
        crate::hours::group(h),
        if h == 1 { "" } else { "s" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn host(h: &str) -> HeaderMap {
        let mut m = HeaderMap::new();
        m.insert(header::HOST, HeaderValue::from_str(h).unwrap());
        m
    }

    #[test]
    fn only_the_beta_host_gets_the_strip() {
        let page = format!("a{BETA_OPEN}strip{BETA_CLOSE}b");
        for h in [
            "beta.playfraglink.com",
            "BETA.PlayFraglink.com",
            "beta.playfraglink.com:443",
        ] {
            assert_eq!(for_host(page.clone(), &host(h)), "astripb", "{h}");
        }
        for h in [
            "playfraglink.com",
            "www.playfraglink.com",
            "beta.playfraglink.com.evil.example",
            "beta.playfraglink.com:",
            "beta.playfraglink.com:x",
            "evilbeta.playfraglink.com",
            "localhost:8787",
        ] {
            assert_eq!(for_host(page.clone(), &host(h)), "ab", "{h}");
        }
        assert_eq!(for_host(page, &HeaderMap::new()), "ab");
    }

    #[test]
    fn typed_text_cannot_become_markup_or_a_template() {
        assert_eq!(
            esc("{{env \"X\"}}<!--/ssr-->&'"),
            "&#123;&#123;env &quot;X&quot;&#125;&#125;&lt;!--/ssr--&gt;&amp;&#39;"
        );
        assert_eq!(segment("a b/\"?"), "a%20b%2F%22%3F");
    }

    #[test]
    fn times_read_like_the_site() {
        assert_eq!(time(1), "1 minute");
        assert_eq!(time(59), "59 minutes");
        assert_eq!(time(89), "1 hour");
        assert_eq!(time(90), "2 hours");
        assert_eq!(time(90_000), "1,500 hours");
    }
}
