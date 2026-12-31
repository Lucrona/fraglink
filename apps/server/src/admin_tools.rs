//! Admin sections added with the sidebar console (Nov 2026): Changelog editor, user delete,
//! Hours checker and Health. Same rules as `admin`: staff only (bearer token), the role is
//! checked here, and every change goes into `admin_audit`.
//!
//! - `GET /api/v1/changelog` (public): published changelog entries for `/changelog`. Only
//!   what players notice: `new` (Features), `changes` (Improvements) and `fixes` (Fixes).
//! - `GET|POST /api/v1/admin/changelog`, `POST .../{id}/publish|delete` (admin).
//! - `GET /api/v1/admin/changelog/private?offset&after&format=markdown` (admin): the private
//!   log (server, infrastructure, security, deploy, admin). Never served publicly.
//! - `POST /api/v1/admin/users/{id}/delete {confirm}` (admin; never staff or yourself).
//! - `GET /api/v1/admin/users/{id}/hours_check` (staff): the week's headline, daily bars
//!   and per-game totals side by side, with the sessions behind them and any problems.
//! - `POST /api/v1/admin/users/{id}/sessions/{sid}/remove {reason}` and
//!   `POST /api/v1/admin/users/{id}/open_session/close {reason, keep}` (staff).
//! - `GET /api/v1/admin/health` (admin): version, deploy, backups, jobs, errors, email.

use crate::admin::{audit, bad, clean, may_edit_hours, outranks, target, Role, Staff};
use crate::error::{ApiResult, AppError};
use crate::{week, AppState};
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/changelog", get(changelog_public))
        .route(
            "/api/v1/admin/changelog",
            get(changelog_list).post(changelog_save),
        )
        .route(
            "/api/v1/admin/changelog/private",
            get(changelog_private_log),
        )
        .route(
            "/api/v1/admin/changelog/{id}/publish",
            post(changelog_publish),
        )
        .route(
            "/api/v1/admin/changelog/{id}/delete",
            post(changelog_delete),
        )
        .route("/api/v1/admin/users/{id}/delete", post(user_delete))
        .route("/api/v1/admin/users/{id}/hours_check", get(hours_check))
        .route(
            "/api/v1/admin/users/{id}/sessions/{sid}/remove",
            post(session_remove),
        )
        .route(
            "/api/v1/admin/users/{id}/open_session/close",
            post(open_session_close),
        )
        .route("/api/v1/admin/health", get(health))
        .route("/api/v1/admin/bulk/preview", post(bulk_preview))
}

// ---------------------------------------------------------------------------
// Changelog

const PAGE: i64 = 50;
const MAX_ITEMS: usize = 30;
const MAX_ITEM_LEN: usize = 240;
const MAX_PRIVATE: usize = 100;
const MAX_PRIVATE_LEN: usize = 1000;
const EXPORT_PAGE: i64 = 1000;
/// Advisory lock that makes the export's id cursor commit-safe. Ids are handed out before
/// commit, so saves adding private notes hold it shared until they commit, and the export
/// takes it exclusively: every id below one it returns is then committed or rolled back.
const PRIVATE_LOCK: &str = "hashtext('fraglink.changelog_private')";

/// Where a changelog bullet goes. Public ones land in the entry itself; everything else,
/// including a missing or unknown category, goes to the private log.
enum Category {
    Feature,
    Improvement,
    Fix,
    Private(&'static str),
}

fn category(c: Option<&str>) -> Category {
    match c.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "feature" => Category::Feature,
        "improvement" => Category::Improvement,
        "fix" => Category::Fix,
        "server" => Category::Private("server"),
        "infrastructure" => Category::Private("infrastructure"),
        "security" => Category::Private("security"),
        "deploy" => Category::Private("deploy"),
        "admin" => Category::Private("admin"),
        _ => Category::Private("uncategorised"),
    }
}

/// The private category an item's text marks itself with, if any. Only ever private.
/// Mirrors the Discord poster's rule: any "[tag]" that isn't a public category, isn't a
/// Markdown link and isn't a task-list box marks the item, and so does a leading
/// "Security:"-style label naming a private area.
fn marked_private(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();
    let mut from = 0;
    while let Some(open) = lower[from..].find('[') {
        let start = from + open + 1;
        let Some(len) = lower[start..].find(']') else {
            break;
        };
        let end = start + len;
        from = end + 1;
        let tag = lower[start..end].trim();
        let link = bytes.get(end + 1) == Some(&b'(');
        if link || matches!(tag, "" | "x" | "feature" | "improvement" | "fix") {
            continue;
        }
        return Some(private_name(tag));
    }
    let label = lower.trim_start_matches(['*', '_', ' ']);
    if let Some(colon) = label.find(':') {
        let word = label[..colon].trim_end_matches(['*', '_', ' ']);
        if matches!(
            word,
            "server" | "infrastructure" | "security" | "deploy" | "admin" | "hq" | "internal"
        ) {
            return Some(private_name(word));
        }
    }
    None
}

fn private_name(tag: &str) -> &'static str {
    match tag {
        "server" => "server",
        "infrastructure" => "infrastructure",
        "security" => "security",
        "deploy" => "deploy",
        "admin" | "hq" => "admin",
        _ => "uncategorised",
    }
}

/// Text as the reader sees it, for spotting private markers hidden by markup.
fn marker_text(text: &str) -> String {
    let mut t = text.to_string();
    for (from, to) in [
        ("&#91;", "["),
        ("&#x5b;", "["),
        ("&#X5B;", "["),
        ("&lbrack;", "["),
        ("&#93;", "]"),
        ("&#x5d;", "]"),
        ("&rbrack;", "]"),
        ("\\[", "["),
        ("\\]", "]"),
        ("\u{ff3b}", "["),
        ("\u{ff3d}", "]"),
        ("\u{ff1a}", ":"),
        ("\u{200b}", ""),
        ("\u{200c}", ""),
        ("\u{200d}", ""),
        ("\u{2060}", ""),
        ("\u{feff}", ""),
    ] {
        t = t.replace(from, to);
    }
    t
}

/// A line without its list, quote or heading markers.
fn line_text(line: &str) -> String {
    let t = marker_text(line);
    let mut rest = t.trim();
    loop {
        if let Some(r) = rest.strip_prefix('>') {
            rest = r.trim_start();
            continue;
        }
        let mut stripped = false;
        for m in ["- ", "* ", "+ ", "\u{2022} ", "-\t", "*\t", "+\t"] {
            if let Some(r) = rest.strip_prefix(m) {
                rest = r.trim_start();
                stripped = true;
            }
        }
        if stripped {
            continue;
        }
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && digits <= 9 {
            let after = &rest[digits..];
            if after.starts_with(". ")
                || after.starts_with(") ")
                || after.starts_with(".\t")
                || after.starts_with(")\t")
            {
                rest = after[2..].trim_start();
                continue;
            }
        }
        if rest.starts_with('#') {
            let n = rest.chars().take_while(|c| *c == '#').count();
            rest = rest[n..].trim_start();
            continue;
        }
        break;
    }
    rest.to_string()
}

fn atx(line: &str) -> bool {
    let t = line.trim().trim_start_matches('>').trim();
    t.starts_with('#')
}

fn underline(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && (t.chars().all(|c| c == '=') || (t.len() >= 2 && t.chars().all(|c| c == '-')))
}

/// The private category opened by a heading such as "### Security" or "**Server**".
fn private_section(line: &str, heading: bool) -> Option<&'static str> {
    let t = line_text(line);
    let whole_bold = t.len() >= 4
        && ((t.starts_with("**") && t[2..].find("**") == Some(t.len() - 4))
            || (t.starts_with("__") && t[2..].find("__") == Some(t.len() - 4)));
    if !(heading || atx(line) || whole_bold || t.ends_with(':')) {
        return None;
    }
    let core = t
        .trim_matches(['*', '_', ' ', ':', '#'])
        .trim()
        .to_lowercase();
    // A label with text after it ("Something: else") is a bullet, not a heading.
    if core.contains(':') {
        return None;
    }
    for w in core.split(|c: char| !c.is_alphanumeric()) {
        match w {
            "server" => return Some("server"),
            "infrastructure" => return Some("infrastructure"),
            "security" => return Some("security"),
            "admin" | "admins" | "hq" => return Some("admin"),
            "internal" => return Some("uncategorised"),
            _ if w.starts_with("deploy") => return Some("deploy"),
            _ => {}
        }
    }
    None
}

fn public_heading(line: &str) -> bool {
    let t = line_text(line);
    let core = t
        .trim_matches(['*', '_', ' ', ':', '#'])
        .trim()
        .to_lowercase();
    matches!(
        core.as_str(),
        "features"
            | "improvements"
            | "fixes"
            | "new"
            | "added"
            | "changed"
            | "changes"
            | "improved"
            | "fixed"
            | "bug fixes"
    )
}

fn starts_bullet(line: &str) -> bool {
    line_text(line) != marker_text(line).trim()
}

type Moved = Vec<(&'static str, String)>;

/// Splits a private note into pieces the private log can hold; nothing is dropped.
fn private_pieces(category: &'static str, text: &str, out: &mut Moved) {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = clean(&joined, usize::MAX);
    let chars: Vec<char> = cleaned.chars().collect();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + MAX_PRIVATE_LEN).min(chars.len());
        if end < chars.len() {
            if let Some(space) = chars[start..=end].iter().rposition(|c| *c == ' ') {
                if space > 0 {
                    end = start + space;
                }
            }
        }
        let piece: String = chars[start..end]
            .iter()
            .collect::<String>()
            .trim()
            .to_string();
        if !piece.is_empty() {
            out.push((category, piece));
        }
        start = end;
    }
}

/// Splits private-marked lines out of one public section block: (what stays public, moved
/// notes). A moved bullet takes its continuation lines and nested bullets with it. A private
/// heading takes everything up to the next public heading. Only ever removes public text.
fn split_marked_private(block: &str) -> (String, Moved) {
    split_carrying(block, &mut None)
}

fn split_carrying(block: &str, carried: &mut Option<&'static str>) -> (String, Moved) {
    let normalized = block.replace("\r\n", "\n").replace(
        ['\r', '\u{2028}', '\u{2029}', '\u{85}', '\u{b}', '\u{c}'],
        "\n",
    );
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut public: Vec<&str> = Vec::new();
    let mut groups: Moved = Vec::new();
    let mut section: Option<&'static str> = *carried;
    let mut dropping: Option<&'static str> = None;
    let mut blank_seen = false;

    fn add(groups: &mut Moved, c: &'static str, text: &str, join: bool) {
        let text = line_text(text);
        if text.is_empty() {
            return;
        }
        match groups.last_mut() {
            Some(last) if join && last.0 == c => {
                last.1.push(' ');
                last.1.push_str(&text);
            }
            _ => groups.push((c, text)),
        }
    }

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim();
        i += 1;
        if t.is_empty() {
            blank_seen = true;
            if dropping.is_none() && section.is_none() {
                public.push(line);
            }
            continue;
        }
        let setext = !starts_bullet(line) && i < lines.len() && underline(lines[i]);
        if let Some(c) = private_section(line, setext) {
            section = Some(c);
            dropping = None;
            blank_seen = false;
            add(&mut groups, c, line, false);
            if setext {
                i += 1;
            }
            continue;
        }
        if let Some(c) = section {
            if (atx(line) || setext || t.ends_with(':') || t.starts_with("**"))
                && public_heading(line)
            {
                section = None;
                public.push(line);
                if setext {
                    public.push(lines[i]);
                    i += 1;
                }
            } else {
                add(&mut groups, c, line, !starts_bullet(line));
            }
            blank_seen = false;
            continue;
        }
        if let Some(c) = dropping {
            let indented = line.starts_with([' ', '\t']);
            if indented || (!blank_seen && !starts_bullet(line) && !atx(line)) {
                add(&mut groups, c, line, true);
                blank_seen = false;
                continue;
            }
            dropping = None;
        }
        let text = line_text(line);
        let checked = text.trim_start_matches(['*', '_', '~', '`', ' ']);
        if let Some(c) = marked_private(&text).or_else(|| marked_private(checked)) {
            add(&mut groups, c, line, false);
            dropping = Some(c);
        } else {
            public.push(line);
        }
        blank_seen = false;
    }
    *carried = section;
    if groups.is_empty() {
        return (block.to_string(), Vec::new());
    }
    let mut moved = Vec::new();
    for (c, text) in groups {
        private_pieces(c, &text, &mut moved);
    }
    (public.join("\n").trim().to_string(), moved)
}

/// Splits all blocks of a section. Markdown blocks are rendered together, so a private
/// heading in one block also covers the blocks after it.
fn split_list(v: &[String], format: Option<&str>) -> (Vec<String>, Moved) {
    let mut out = Vec::new();
    let mut all = Vec::new();
    let mut carried = None;
    for b in v {
        let (p, moved) = if format == Some("markdown") {
            split_carrying(b, &mut carried)
        } else {
            split_marked_private(b)
        };
        if moved.is_empty() || !p.is_empty() {
            out.push(p);
        }
        all.extend(moved);
    }
    (out, all)
}

/// The public part of a stored section list: also hides anything written before this check
/// or directly into the database.
pub(crate) fn public_only(v: &[String], format: Option<&str>) -> Vec<String> {
    split_list(v, format).0
}

/// Plain-text items, split before their line breaks are removed or their text is shortened.
fn split_legacy(v: &[String]) -> (Vec<String>, Moved) {
    let mut out = Vec::new();
    let mut all = Vec::new();
    for original in v {
        let mut prepared = String::new();
        for ch in original.chars() {
            if matches!(
                ch,
                '\n' | '\r' | '\u{2028}' | '\u{2029}' | '\u{85}' | '\u{b}' | '\u{c}'
            ) {
                prepared.push('\n');
            } else if ch == '\t' {
                prepared.push(' ');
            } else if !ch.is_control() {
                prepared.push(ch);
            }
        }
        let prepared = prepared.trim_start_matches(['-', '*', '•', ' ', '\n']);
        let (p, moved) = split_marked_private(prepared);
        if moved.is_empty() {
            let c = clean(
                original.trim_start_matches(['-', '*', '•', ' ']),
                MAX_ITEM_LEN,
            );
            if c.is_empty() {
                continue;
            }
            // Removing control characters can also join a marker together.
            let (public, m) = split_marked_private(&c);
            if m.is_empty() || !public.is_empty() {
                out.push(public);
            }
            all.extend(m);
        } else {
            let public = clean(&p, MAX_ITEM_LEN);
            let (public, m) = split_marked_private(&public);
            if !public.is_empty() {
                out.push(public);
            }
            all.extend(moved);
            all.extend(m);
        }
    }
    (out, all)
}

/// Whether a section shows any words. Markdown such as `---` or a bare link definition
/// renders to nothing, and must not leave an empty heading or entry.
fn visible(items: &[String], format: Option<&str>) -> bool {
    has_words(&crate::content::section(items, format))
}

fn has_words(html: &str) -> bool {
    let mut in_tag = false;
    html.chars().any(|c| match c {
        '<' => {
            in_tag = true;
            false
        }
        '>' => {
            in_tag = false;
            false
        }
        _ => !in_tag && !c.is_whitespace(),
    })
}

/// The public view of one published row, or None when it has nothing for players.
fn public_json(r: &EntryRow) -> Option<Value> {
    let format = r.10.as_deref();
    let section = |v: &[String]| -> (Vec<String>, String) {
        let v = &public_only(v, format);
        let html = crate::content::section(v, format);
        if has_words(&html) {
            (v.to_vec(), html)
        } else {
            (Vec::new(), String::new())
        }
    };
    let ((new, new_html), (changes, changes_html), (fixes, fixes_html)) =
        (section(&r.4), section(&r.5), section(&r.6));
    if new.is_empty() && changes.is_empty() && fixes.is_empty() {
        return None;
    }
    Some(json!({
        "area": r.1, "date": r.2.to_string(), "label": r.2.format("%-d %B %Y").to_string(),
        "version": r.3.as_deref().filter(|v| marked_private(&line_text(v)).is_none()), "new": new, "changes": changes, "fixes": fixes, "format": r.10,
        "new_html": new_html, "changes_html": changes_html, "fixes_html": fixes_html,
    }))
}

type EntryRow = (
    i64,
    String,
    NaiveDate,
    Option<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Option<DateTime<Utc>>,
    DateTime<Utc>,
    Option<String>,
    Option<String>,
);

const ENTRY_SQL: &str =
    "SELECT c.id, c.area, c.entry_date, c.version, c.new_items, c.changes, c.fixes,
        c.published_at, c.updated_at, u.handle, c.content_format
 FROM changelog_entries c LEFT JOIN users u ON u.id = c.updated_by";

fn entry_json(r: &EntryRow) -> Value {
    json!({
        "id": r.0, "area": r.1, "date": r.2.to_string(), "label": r.2.format("%-d %B %Y").to_string(),
        "version": r.3, "new": r.4, "changes": r.5, "fixes": r.6,
        "published_at": r.7, "updated_at": r.8, "updated_by": r.9, "format": r.10,
        "new_html": crate::content::section(&r.4, r.10.as_deref()),
        "changes_html": crate::content::section(&r.5, r.10.as_deref()),
        "fixes_html": crate::content::section(&r.6, r.10.as_deref()),
    })
}

/// `GET /api/v1/changelog`: published entries, newest first (the page pages them itself).
/// Reads `changelog_entries` only; the private log is a separate table.
async fn changelog_public(State(st): State<AppState>) -> ApiResult<impl IntoResponse> {
    let rows: Vec<EntryRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ENTRY_SQL} WHERE c.published_at IS NOT NULL
           AND cardinality(c.new_items) + cardinality(c.changes) + cardinality(c.fixes) > 0
         ORDER BY c.entry_date DESC, c.id DESC LIMIT 1000"
    )))
    .fetch_all(&st.db)
    .await?;
    let entries: Vec<Value> = rows.iter().filter_map(public_json).collect();
    Ok((
        [(header::CACHE_CONTROL, "public, max-age=60")],
        Json(json!({ "entries": entries })),
    ))
}

/// Admin entry JSON plus that entry's private notes.
async fn with_private(st: &AppState, rows: &[EntryRow]) -> ApiResult<Vec<Value>> {
    let ids: Vec<i64> = rows.iter().map(|r| r.0).collect();
    let notes: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT entry_id, category, body FROM changelog_private_items
         WHERE entry_id = ANY($1) ORDER BY id",
    )
    .bind(&ids)
    .fetch_all(&st.db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let mut v = entry_json(r);
            v["private"] = notes
                .iter()
                .filter(|n| n.0 == r.0)
                .map(|n| json!({ "category": n.1, "text": n.2 }))
                .collect();
            v
        })
        .collect())
}

#[derive(Deserialize)]
struct ListQ {
    #[serde(default)]
    offset: Option<i64>,
    #[serde(default)]
    q: Option<String>,
}

/// `GET /api/v1/admin/changelog?offset&q`: drafts and published, recently edited first.
async fn changelog_list(
    State(st): State<AppState>,
    s: Staff,
    Query(q): Query<ListQ>,
) -> ApiResult<impl IntoResponse> {
    s.need(Role::Admin)?;
    let off = q.offset.unwrap_or(0).max(0);
    let term = q.q.as_deref().map(|t| clean(t, 80)).unwrap_or_default();
    let pat = crate::admin::like_pattern(&term);
    let filter = "($1 = '' OR c.version ILIKE $2 OR array_to_string(c.new_items || c.changes || c.fixes, ' ') ILIKE $2)";
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM changelog_entries c WHERE {filter}"
    )))
    .bind(&term)
    .bind(&pat)
    .fetch_one(&st.db)
    .await?;
    let rows: Vec<EntryRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ENTRY_SQL} WHERE {filter} ORDER BY (c.published_at IS NULL) DESC, c.entry_date DESC, c.id DESC LIMIT {PAGE} OFFSET $3"
    )))
    .bind(&term)
    .bind(&pat)
    .bind(off)
    .fetch_all(&st.db)
    .await?;
    let drafts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM changelog_entries WHERE published_at IS NULL")
            .fetch_one(&st.db)
            .await?;
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(json!({
            "total": total, "drafts": drafts, "offset": off, "page_size": PAGE,
            "rows": with_private(&st, &rows).await?,
        })),
    ))
}

#[derive(Deserialize)]
struct LogQ {
    #[serde(default)]
    offset: Option<i64>,
    /// Markdown export only: notes with a larger id than this.
    #[serde(default)]
    after: Option<i64>,
    #[serde(default)]
    format: Option<String>,
}

type LogRow = (
    i64,
    Option<i64>,
    String,
    NaiveDate,
    Option<String>,
    String,
    String,
);

const LOG_SQL: &str = "SELECT id, entry_id, area, entry_date, version, category, body
     FROM changelog_private_items";

/// `GET /api/v1/admin/changelog/private`: the private log, newest first, in pages. With
/// `format=markdown`, `{markdown, last_id, more}` to append to the operator's own log.
async fn changelog_private_log(
    State(st): State<AppState>,
    s: Staff,
    Query(q): Query<LogQ>,
) -> ApiResult<impl IntoResponse> {
    s.need(Role::Admin)?;
    let no_store = (header::CACHE_CONTROL, "private, no-store");
    if q.format.as_deref() == Some("markdown") {
        // Oldest first and capped, so `after=<x-last-id>` can walk the whole log.
        // Waits for outstanding inserts (see PRIVATE_LOCK). The read is a separate statement,
        // so under read committed it sees what they committed.
        let mut tx = st.db.begin().await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT pg_advisory_xact_lock({PRIVATE_LOCK})"
        )))
        .execute(&mut *tx)
        .await?;
        let rows: Vec<LogRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{LOG_SQL} WHERE id > $1 ORDER BY id LIMIT {EXPORT_PAGE}"
        )))
        .bind(q.after.unwrap_or(0))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let mut out = String::new();
        let mut head = String::new();
        for r in &rows {
            let mut h = format!("## {} · {}", r.3, r.2);
            if let Some(v) = &r.4 {
                h.push_str(&format!(" · {v}"));
            }
            if h != head {
                out.push_str(&format!("\n{h}\n\n"));
                head = h;
            }
            out.push_str(&format!("- [{}] {}\n", r.5, r.6));
        }
        let last = rows.last().map(|r| r.0).or(q.after).unwrap_or(0);
        let more = rows.len() as i64 == EXPORT_PAGE;
        return Ok((
            [no_store],
            Json(json!({ "markdown": out, "last_id": last, "more": more })),
        ));
    }
    let off = q.offset.unwrap_or(0).max(0);
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM changelog_private_items")
        .fetch_one(&st.db)
        .await?;
    let rows: Vec<LogRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{LOG_SQL} ORDER BY entry_date DESC, id DESC LIMIT {PAGE} OFFSET $1"
    )))
    .bind(off)
    .fetch_all(&st.db)
    .await?;
    let rows: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({ "id": r.0, "entry_id": r.1, "area": r.2, "date": r.3.to_string(),
                    "version": r.4, "category": r.5, "text": r.6 })
        })
        .collect();
    Ok((
        [no_store],
        Json(json!({ "total": total, "offset": off, "page_size": PAGE, "rows": rows })),
    ))
}

#[derive(Deserialize)]
struct EntryReq {
    format: Option<String>,
    id: Option<i64>,
    area: String,
    date: String,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    new: Vec<String>,
    #[serde(default)]
    changes: Vec<String>,
    #[serde(default)]
    fixes: Vec<String>,
    /// Categorised bullets: public categories join the lists above, the rest are private.
    #[serde(default)]
    items: Option<Vec<ItemReq>>,
    /// Private notes. Everything here stays private, whatever its category says.
    #[serde(default)]
    private: Option<Vec<ItemReq>>,
}

#[derive(Deserialize)]
struct ItemReq {
    #[serde(default)]
    category: Option<String>,
    text: String,
}

/// Words that must never reach a public page.
fn banned_words(s: &str) -> bool {
    let l = s.to_lowercase();
    ["xfire", "xf1re"].iter().any(|w| l.contains(w))
}

fn items(v: &[String], what: &str, markdown: bool) -> ApiResult<Vec<String>> {
    let out: Vec<String> = if markdown {
        crate::content::source(&v.join("\n\n"))?;
        v.iter()
            .map(|s| crate::content::source(s))
            .collect::<ApiResult<Vec<_>>>()?
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        v.iter()
            .map(|i| clean(i.trim_start_matches(['-', '*', '•', ' ']), MAX_ITEM_LEN))
            .filter(|i| !i.is_empty())
            .collect()
    };
    if out.len() > MAX_ITEMS {
        return Err(bad(
            "too_many",
            &format!("{what}: at most {MAX_ITEMS} bullets per entry."),
        ));
    }
    if out.iter().any(|i| banned_words(i)) {
        return Err(bad(
            "banned_word",
            "That wording can't go on the public changelog.",
        ));
    }
    Ok(out)
}

/// `POST /api/v1/admin/changelog`: create (draft) or edit an entry.
async fn changelog_save(
    State(st): State<AppState>,
    s: Staff,
    Json(r): Json<EntryReq>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    if r.area != "App" && r.area != "Website" {
        return Err(bad("bad_area", "Pick App or Website."));
    }
    let date = NaiveDate::parse_from_str(r.date.trim(), "%Y-%m-%d")
        .map_err(|_| bad("bad_date", "Use a date like 2026-11-05."))?;
    let version = r
        .version
        .as_deref()
        .map(|v| clean(v, 40))
        .filter(|v| !v.is_empty());
    if version.as_deref().is_some_and(banned_words) {
        return Err(bad(
            "banned_word",
            "That wording can't go on the public changelog.",
        ));
    }
    crate::content::format_ok(r.format.as_deref())?;
    let md = r.format.as_deref() == Some("markdown");
    let (mut new, mut changes, mut fixes) = (r.new, r.changes, r.fixes);
    // None = the request says nothing about private notes, so an edit leaves them alone.
    let mut private: Option<Vec<(&'static str, String)>> =
        (r.items.is_some() || r.private.is_some()).then(Vec::new);
    for i in r.items.unwrap_or_default() {
        let list = match category(i.category.as_deref()) {
            Category::Feature => &mut new,
            Category::Improvement => &mut changes,
            Category::Fix => &mut fixes,
            Category::Private(c) => {
                private.get_or_insert_default().push((c, i.text));
                continue;
            }
        };
        let text = i.text.trim().trim_start_matches(['-', '*', '•', ' ']);
        if text.is_empty() {
            continue;
        }
        // A tag can only make an item more private: "[security]" or "[secrurity]" in a
        // "fix" item keeps it out of the public entry.
        if let Some(c) = marked_private(text) {
            private.get_or_insert_default().push((c, text.into()));
            continue;
        }
        list.push(if md { format!("- {text}") } else { text.into() });
    }
    for i in r.private.unwrap_or_default() {
        let c = match category(i.category.as_deref()) {
            Category::Private(c) => c,
            _ => "uncategorised",
        };
        private.get_or_insert_default().push((c, i.text));
    }
    if let Some(p) = private.as_mut() {
        for (_, text) in p.iter_mut() {
            *text = clean(text, MAX_PRIVATE_LEN);
        }
        p.retain(|(_, text)| !text.is_empty());
        if p.len() > MAX_PRIVATE {
            return Err(bad(
                "too_many",
                &format!("Private notes: at most {MAX_PRIVATE} per entry."),
            ));
        }
    }
    let (mut n, mut c, mut f) = (
        items(&new, "Features", md)?,
        items(&changes, "Improvements", md)?,
        items(&fixes, "Fixes", md)?,
    );
    // Every public field gets the same check as "items": the editor's own Features /
    // Improvements / Fixes boxes, and anything else sent through the API.
    let mut moved: Moved = Vec::new();
    for (list, original) in [(&mut n, &new), (&mut c, &changes), (&mut f, &fixes)] {
        let (public, m) = if md {
            split_list(list, Some("markdown"))
        } else {
            split_legacy(original)
        };
        moved.extend(m);
        *list = public;
    }
    // A request that sent no private notes keeps the entry's existing ones; these are added.
    let appended: Moved = match private.as_mut() {
        Some(p) => {
            p.extend(moved);
            if p.len() > MAX_PRIVATE {
                return Err(bad(
                    "too_many",
                    &format!("Private notes: at most {MAX_PRIVATE} per entry."),
                ));
            }
            Vec::new()
        }
        None => moved,
    };
    if version
        .as_deref()
        .and_then(|v| marked_private(v).or_else(|| marked_private(&line_text(v))))
        .is_some()
    {
        return Err(bad(
            "private_version",
            "That wording can't go on the public changelog.",
        ));
    }
    let format = r.format.as_deref();
    let has_public = visible(&n, format) || visible(&c, format) || visible(&f, format);
    let before = match r.id {
        Some(id) => Some(one(&st, id).await?),
        None => None,
    };
    let has_private = !appended.is_empty()
        || match (&private, &before) {
            (Some(p), _) => !p.is_empty(),
            (None, Some(b)) => b["private"].as_array().is_some_and(|p| !p.is_empty()),
            (None, None) => false,
        };
    if n.is_empty() && c.is_empty() && f.is_empty() && !has_private {
        return Err(bad("empty", "Add at least one bullet."));
    }
    let mut tx = st.db.begin().await?;
    let id: i64 = if let Some(id) = r.id {
        // The row lock taken here also serialises two saves changing the private notes.
        // An entry left with nothing public goes back to draft.
        sqlx::query_scalar(
            "UPDATE changelog_entries SET area = $2, entry_date = $3, version = $4, new_items = $5,
               changes = $6, fixes = $7, updated_at = now(), updated_by = $8, content_format = $9,
               published_at = CASE WHEN $10 THEN published_at END WHERE id = $1 RETURNING id",
        )
        .bind(id)
        .bind(&r.area)
        .bind(date)
        .bind(&version)
        .bind(&n)
        .bind(&c)
        .bind(&f)
        .bind(s.user.id)
        .bind(&r.format)
        .bind(has_public)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(AppError::not_found)?
    } else {
        sqlx::query_scalar(
            "INSERT INTO changelog_entries(area, entry_date, version, new_items, changes, fixes, created_by, updated_by, content_format)
             VALUES($1, $2, $3, $4, $5, $6, $7, $7, $8) RETURNING id",
        )
        .bind(&r.area)
        .bind(date)
        .bind(&version)
        .bind(&n)
        .bind(&c)
        .bind(&f)
        .bind(s.user.id)
        .bind(&r.format)
        .fetch_one(&mut *tx)
        .await?
    };
    // Every note of the entry follows its area, date and version.
    sqlx::query(
        "UPDATE changelog_private_items SET area = $2, entry_date = $3, version = $4 WHERE entry_id = $1",
    )
    .bind(id)
    .bind(&r.area)
    .bind(date)
    .bind(&version)
    .execute(&mut *tx)
    .await?;
    if let Some(p) = &private {
        // Unchanged notes keep their rows: the export walks by id, so a new id is a repeat.
        let mut old: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT id, category, body FROM changelog_private_items WHERE entry_id = $1 ORDER BY id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let mut added = Vec::new();
        for (cat, body) in p {
            match old.iter().position(|o| o.1 == *cat && o.2 == *body) {
                Some(i) => {
                    old.remove(i);
                }
                None => added.push((*cat, body)),
            }
        }
        let removed: Vec<i64> = old.iter().map(|o| o.0).collect();
        sqlx::query("DELETE FROM changelog_private_items WHERE id = ANY($1)")
            .bind(&removed)
            .execute(&mut *tx)
            .await?;
        // Taken before any id is allocated. It is the last lock a save waits for, and the
        // export holds no row locks, so the two can't deadlock.
        if !added.is_empty() {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT pg_advisory_xact_lock_shared({PRIVATE_LOCK})"
            )))
            .execute(&mut *tx)
            .await?;
        }
        for (cat, body) in added {
            sqlx::query(
                "INSERT INTO changelog_private_items(entry_id, area, entry_date, version, category, body, created_by)
                 VALUES($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(id)
            .bind(&r.area)
            .bind(date)
            .bind(&version)
            .bind(cat)
            .bind(body)
            .bind(s.user.id)
            .execute(&mut *tx)
            .await?;
        }
    }
    if !appended.is_empty() {
        let existing: i64 =
            sqlx::query_scalar("SELECT count(*) FROM changelog_private_items WHERE entry_id = $1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if existing as usize + appended.len() > MAX_PRIVATE {
            return Err(bad(
                "too_many",
                &format!("Private notes: at most {MAX_PRIVATE} per entry."),
            ));
        }
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT pg_advisory_xact_lock_shared({PRIVATE_LOCK})"
        )))
        .execute(&mut *tx)
        .await?;
        for (cat, body) in &appended {
            sqlx::query(
                "INSERT INTO changelog_private_items(entry_id, area, entry_date, version, category, body, created_by)
                 VALUES($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(id)
            .bind(&r.area)
            .bind(date)
            .bind(&version)
            .bind(cat)
            .bind(body)
            .bind(s.user.id)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    let entry = one(&st, id).await?;
    let action = if before.is_some() {
        "changelog.edit"
    } else {
        "changelog.create"
    };
    // The audit log is admin-only, like the private notes it records here.
    audit(
        &st,
        &s,
        action,
        &format!("changelog:{id}"),
        before.unwrap_or(Value::Null),
        json!({ "area": r.area, "date": date.to_string(), "version": version, "new": n,
                "changes": c, "fixes": f, "format": r.format, "private": entry["private"],
                "published_at": entry["published_at"] }),
    )
    .await?;
    Ok(Json(json!({ "ok": true, "entry": entry })))
}

async fn one(st: &AppState, id: i64) -> ApiResult<Value> {
    let r: Option<EntryRow> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{ENTRY_SQL} WHERE c.id = $1")))
            .bind(id)
            .fetch_optional(&st.db)
            .await?;
    let r = r.ok_or_else(AppError::not_found)?;
    with_private(st, std::slice::from_ref(&r))
        .await?
        .pop()
        .ok_or_else(AppError::not_found)
}

#[derive(Deserialize)]
struct PublishReq {
    publish: bool,
}

async fn changelog_publish(
    State(st): State<AppState>,
    s: Staff,
    Path(id): Path<i64>,
    Json(r): Json<PublishReq>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let before = one(&st, id).await?;
    let nothing_public = || {
        bad(
            "nothing_public",
            "This entry has only private notes, so there's nothing to publish.",
        )
    };
    let format = before["format"].as_str();
    let shows = |k: &str| {
        let list: Vec<String> = before[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        visible(&public_only(&list, format), format)
    };
    if r.publish && !(shows("new") || shows("changes") || shows("fixes")) {
        return Err(nothing_public());
    }
    // The count is checked again in the write, in case the entry was emptied meanwhile.
    let done = sqlx::query(
        "UPDATE changelog_entries SET published_at = CASE WHEN $2 THEN COALESCE(published_at, now()) END,
           updated_at = now(), updated_by = $3 WHERE id = $1
           AND (NOT $2 OR cardinality(new_items) + cardinality(changes) + cardinality(fixes) > 0)",
    )
    .bind(id)
    .bind(r.publish)
    .bind(s.user.id)
    .execute(&st.db)
    .await?;
    if done.rows_affected() == 0 {
        one(&st, id).await?; // deleted meanwhile: not found
        return Err(nothing_public());
    }
    let after = one(&st, id).await?;
    let action = if r.publish {
        "changelog.publish"
    } else {
        "changelog.unpublish"
    };
    audit(
        &st,
        &s,
        action,
        &format!("changelog:{id}"),
        json!({ "published_at": before["published_at"] }),
        json!({ "published_at": after["published_at"] }),
    )
    .await?;
    Ok(Json(json!({ "ok": true, "entry": after })))
}

#[derive(Deserialize)]
struct ConfirmWord {
    confirm: String,
}

async fn changelog_delete(
    State(st): State<AppState>,
    s: Staff,
    Path(id): Path<i64>,
    Json(r): Json<ConfirmWord>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    if !r.confirm.trim().eq_ignore_ascii_case("delete") {
        return Err(bad("confirm", "Type delete to confirm."));
    }
    let before = one(&st, id).await?;
    sqlx::query("DELETE FROM changelog_entries WHERE id = $1")
        .bind(id)
        .execute(&st.db)
        .await?;
    audit(
        &st,
        &s,
        "changelog.delete",
        &format!("changelog:{id}"),
        before,
        Value::Null,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Users: delete

#[derive(Deserialize)]
struct DeleteReq {
    confirm: String,
}

/// `POST /api/v1/admin/users/{id}/delete {confirm: handle}`: removes the account and
/// everything that belongs to it for good. Admins only; never staff, never yourself.
async fn user_delete(
    State(st): State<AppState>,
    s: Staff,
    Path(id): Path<Uuid>,
    Json(r): Json<DeleteReq>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let (handle, role, banned) = target(&st, id).await?;
    outranks(&s, id, role)?;
    if role.is_some() {
        return Err(bad(
            "is_staff",
            "Remove their staff role first. Staff accounts can't be deleted here.",
        ));
    }
    if !r.confirm.trim().eq_ignore_ascii_case(&handle) {
        return Err(bad("confirm", "Type the exact handle to confirm."));
    }
    let info: (String, DateTime<Utc>, bool) =
        sqlx::query_as("SELECT display_name, created_at, is_test FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(&st.db)
            .await?;
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(&st.db)
        .await?;
    crate::home::invalidate_public(&st);
    st.hub.kick(id);
    crate::avatars::remove_files(&st, id);
    audit(
        &st,
        &s,
        "user.delete",
        &format!("user:{handle}"),
        json!({ "id": id, "handle": handle, "display_name": info.0, "created_at": info.1, "is_test": info.2, "banned": banned }),
        Value::Null,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Hours checker

/// A session longer than this in one row is flagged (rows are capped at 24 h).
const LONG_SECS: i64 = 18 * 3600;
/// presence counts an open session only while its heartbeat is this fresh (play_sessions).
const LIVE_SECS: i64 = 150;

type SessRow = (
    Uuid,
    String,
    DateTime<Utc>,
    DateTime<Utc>,
    i32,
    String,
    DateTime<Utc>,
);

/// `GET /api/v1/admin/users/{id}/hours_check`: the person's week in their own time zone,
/// shown three ways (headline, daily bars, per game) plus a database cross-check and the
/// rolling 7-day profile figure, with the sessions behind them and anything that looks off.
async fn hours_check(
    State(st): State<AppState>,
    s: Staff,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Moderator)?;
    let (handle, role, _) = target(&st, id).await?;
    let tz_name = week::zone(&st, Some(id), None).await;
    let tz = week::parse_tz(&tz_name);
    let now = Utc::now();
    let w = week::window(tz, now);
    let data = week::load(&st, w.clone(), &[id], Some(id)).await?;
    let mine = data.user(id);
    let secs = mine.seconds();
    let head_t = week::tenths(secs);
    let day_s = mine.days();
    let day_t = week::apportion(head_t, &day_s);
    let shown = mine.shown(|_| true);
    let gids: Vec<String> = shown.games.iter().map(|g| g.game_id.clone()).collect();
    let names = crate::names::public_names(&st, &gids).await?;
    let name_of = |g: &str| {
        names
            .get(g)
            .cloned()
            .unwrap_or_else(|| st.games.detectable_name(g).unwrap_or_else(|| g.to_string()))
    };
    let (a, b) = (w.bounds[0], w.bounds[week::DAYS]);
    let sql_secs: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COALESCE(sum({}), 0)::bigint FROM play_sessions s WHERE s.user_id = $1 AND {}",
        week::secs_sql("$2", "$3"),
        week::in_window_sql("$2", "$3")
    )))
    .bind(id)
    .bind(a)
    .bind(b)
    .fetch_one(&st.db)
    .await?;
    let rolling_min: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(minutes_7d), 0)::bigint FROM user_game_stats WHERE user_id = $1",
    )
    .bind(id)
    .fetch_one(&st.db)
    .await?;

    let days: Vec<Value> = (0..week::DAYS)
        .map(|i| {
            json!({ "date": w.dates[i].to_string(), "label": w.dates[i].format("%a %-d %b").to_string(),
                    "seconds": day_s[i], "tenths": day_t[i] })
        })
        .collect();
    let games: Vec<Value> = shown
        .games
        .iter()
        .map(|g| json!({ "game_id": g.game_id, "name": name_of(&g.game_id), "seconds": g.seconds, "tenths": g.tenths }))
        .collect();
    let day_sum_s: i64 = day_s.iter().sum();
    let day_sum_t: i64 = day_t.iter().sum();
    let game_sum_s: i64 = shown.games.iter().map(|g| g.seconds).sum();
    let game_sum_t: i64 = shown.games.iter().map(|g| g.tenths).sum();

    // the sessions behind the week (stored rows; the open one is listed separately)
    let rows: Vec<SessRow> = sqlx::query_as(
        "SELECT id, game_id, started_at, ended_at, duration_s, source, uploaded_at FROM sessions
         WHERE user_id = $1 AND ended_at > to_timestamp($2::bigint) AND started_at < to_timestamp($3::bigint) + interval '1 day'
         ORDER BY started_at LIMIT 1000",
    )
    .bind(id)
    .bind(a)
    .bind(b)
    .fetch_all(&st.db)
    .await?;
    let mut sessions = Vec::with_capacity(rows.len());
    let mut problems = 0usize;
    let mut last_end: Option<DateTime<Utc>> = None;
    for r in &rows {
        let mut flags: Vec<&str> = Vec::new();
        if i64::from(r.4) > LONG_SECS {
            flags.push("long");
        }
        if r.3 > now + chrono::Duration::minutes(5) {
            flags.push("future");
        }
        if last_end.is_some_and(|e| r.2 < e) {
            flags.push("overlap");
        }
        if i64::from(r.4) > (r.3 - r.2).num_seconds() + 1 {
            flags.push("duration");
        }
        last_end = Some(last_end.map_or(r.3, |e| e.max(r.3)));
        problems += flags.len();
        sessions.push(json!({
            "id": r.0, "game_id": r.1, "name": name_of(&r.1), "started_at": r.2, "ended_at": r.3,
            "duration_s": r.4, "source": r.5, "uploaded_at": r.6, "flags": flags,
        }));
    }
    let open: Option<(String, DateTime<Utc>, DateTime<Utc>, String, bool)> = sqlx::query_as(
        "SELECT game_id, session_started_at, heartbeat_at, status, game_hidden FROM presence
         WHERE user_id = $1 AND session_started_at IS NOT NULL AND game_id IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    let open_json = open.map(|(g, start, hb, status, hidden)| {
        let stale = (now - hb).num_seconds() > LIVE_SECS || status == "offline";
        let end = now.min(hb + chrono::Duration::seconds(crate::presence::HEARTBEAT_GRACE_SECS));
        let stuck = stale;
        if stuck {
            problems += 1;
        }
        json!({
            "game_id": g, "name": name_of(&g), "started_at": start, "heartbeat_at": hb, "status": status,
            "hidden": hidden, "would_end_at": end, "seconds": (end - start).num_seconds().max(0),
            "stuck": stuck, "counting": !stuck && !hidden,
        })
    });

    let check = |key: &str, label: &str, a: i64, b: i64, unit: &str| json!({ "key": key, "label": label, "a": a, "b": b, "unit": unit, "ok": a == b });
    let checks = vec![
        check(
            "days_tenths",
            "Daily bars add up to the headline",
            day_sum_t,
            head_t,
            "tenths",
        ),
        check(
            "days_seconds",
            "Daily seconds add up to the week",
            day_sum_s,
            secs,
            "seconds",
        ),
        check(
            "games_tenths",
            "Per-game totals add up to the headline",
            game_sum_t,
            head_t,
            "tenths",
        ),
        check(
            "games_seconds",
            "Per-game seconds add up to the week",
            game_sum_s,
            secs,
            "seconds",
        ),
        check(
            "sql_seconds",
            "Database cross-check (leaderboards)",
            sql_secs,
            secs,
            "seconds",
        ),
    ];
    let mismatches = checks.iter().filter(|c| c["ok"] == false).count();
    Ok(Json(json!({
        "user": { "id": id, "handle": handle },
        "may_edit": may_edit_hours(&s, id, role).is_ok(),
        "zone": tz_name,
        "from": w.dates[0].to_string(), "to": w.dates[week::DAYS - 1].to_string(),
        "headline": { "seconds": secs, "tenths": head_t },
        "days": days,
        "games": games,
        "sql_seconds": sql_secs,
        "rolling_7d_minutes": rolling_min,
        "checks": checks,
        "mismatches": mismatches,
        "problems": problems,
        "sessions": sessions,
        "open_session": open_json,
    })))
}

#[derive(Deserialize)]
struct ReasonReq {
    reason: String,
    #[serde(default)]
    keep: bool,
}

fn reason(r: &str) -> ApiResult<String> {
    let r = clean(r, 300);
    if r.chars().count() < 3 {
        return Err(bad("reason", "Say why (a few words)."));
    }
    Ok(r)
}

/// `POST /api/v1/admin/users/{id}/sessions/{sid}/remove {reason}`: delete one bad session.
async fn session_remove(
    State(st): State<AppState>,
    s: Staff,
    Path((id, sid)): Path<(Uuid, Uuid)>,
    Json(r): Json<ReasonReq>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Moderator)?;
    let why = reason(&r.reason)?;
    let (handle, role, _) = target(&st, id).await?;
    may_edit_hours(&s, id, role)?;
    let row: Option<(String, DateTime<Utc>, DateTime<Utc>, i32, String)> = sqlx::query_as(
        "DELETE FROM sessions WHERE id = $1 AND user_id = $2
         RETURNING game_id, started_at, ended_at, duration_s, source",
    )
    .bind(sid)
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    let (g, a, b, d, src) = row.ok_or_else(AppError::not_found)?;
    audit(
        &st,
        &s,
        "hours.delete_session",
        &format!("user:{handle} session:{sid}"),
        json!({ "game_id": g, "started_at": a, "ended_at": b, "duration_s": d, "source": src }),
        json!({ "reason": why, "via": "hours_check" }),
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

/// `POST /api/v1/admin/users/{id}/open_session/close {reason, keep}`: end a session that
/// stayed open. `keep` stores it up to the last heartbeat (+45 s, as presence would);
/// otherwise it is dropped.
async fn open_session_close(
    State(st): State<AppState>,
    s: Staff,
    Path(id): Path<Uuid>,
    Json(r): Json<ReasonReq>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Moderator)?;
    let why = reason(&r.reason)?;
    let (handle, role, _) = target(&st, id).await?;
    may_edit_hours(&s, id, role)?;
    let open: Option<(String, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT game_id, session_started_at, heartbeat_at FROM presence
         WHERE user_id = $1 AND session_started_at IS NOT NULL AND game_id IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    let (g, start, hb) = open.ok_or_else(|| bad("no_open_session", "No open session."))?;
    let end = Utc::now().min(hb + chrono::Duration::seconds(crate::presence::HEARTBEAT_GRACE_SECS));
    if r.keep && end > start {
        crate::presence::record_live_session(&st, id, &g, start, end).await?;
    } else {
        sqlx::query(
            "UPDATE presence SET session_started_at = NULL WHERE user_id = $1 AND session_started_at = $2",
        )
        .bind(id)
        .bind(start)
        .execute(&st.db)
        .await?;
    }
    audit(
        &st,
        &s,
        "hours.close_session",
        &format!("user:{handle}"),
        json!({ "game_id": g, "started_at": start, "heartbeat_at": hb }),
        json!({ "kept": r.keep, "ended_at": r.keep.then_some(end), "reason": why }),
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Health

/// Where the dumps are. Only shown: the folder is closed to the web server.
const BACKUP_DIR: &str = "/var/backups/fraglink";
/// The nightly dump is late once the newest one is older than this.
const BACKUP_STALE_HOURS: i64 = 30;
/// The summary is a few hundred bytes; anything far bigger isn't ours.
const BACKUP_STATUS_MAX: u64 = 64 * 1024;

fn mtime(p: &std::path::Path) -> Option<DateTime<Utc>> {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .map(DateTime::<Utc>::from)
}

/// The summary `deploy/fraglink-backup.sh` writes after each successful run.
#[derive(Deserialize)]
struct BackupStatus {
    count: u64,
    newest: Option<BackupDump>,
    written_at: DateTime<Utc>,
}

#[derive(Deserialize, Serialize)]
struct BackupDump {
    name: String,
    modified: DateTime<Utc>,
    bytes: u64,
}

fn read_backup_status(path: &std::path::Path) -> Result<BackupStatus, String> {
    let why = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => "no backup summary yet".to_string(),
        std::io::ErrorKind::PermissionDenied => {
            "no permission to read the backup summary".to_string()
        }
        k => format!("can't read the backup summary: {k}"),
    };
    let meta = std::fs::metadata(path).map_err(why)?;
    if !meta.is_file() || meta.len() > BACKUP_STATUS_MAX {
        return Err("the backup summary isn't valid".into());
    }
    let text = std::fs::read(path).map_err(why)?;
    let s: BackupStatus =
        serde_json::from_slice(&text).map_err(|_| "the backup summary isn't valid".to_string())?;
    if s.count > 0 && s.newest.is_none() {
        return Err("the backup summary isn't valid".into());
    }
    Ok(s)
}

/// Newest database dump and how many there are. `readable: false` when the summary can't
/// be trusted; `stale` and `warning` when the newest dump is overdue.
fn backups(status: &std::path::Path, now: DateTime<Utc>) -> Value {
    let s = match read_backup_status(status) {
        Ok(s) => s,
        Err(why) => {
            return json!({ "dir": BACKUP_DIR, "readable": false, "error": why, "warning": why });
        }
    };
    let age = s.newest.as_ref().map(|n| now - n.modified);
    let stale = age.is_some_and(|a| a > chrono::Duration::hours(BACKUP_STALE_HOURS));
    let warning = match age {
        None => Some("no backup found".to_string()),
        Some(a) if stale => Some(format!("newest backup is {} hours old", a.num_hours())),
        Some(_) => None,
    };
    json!({ "dir": BACKUP_DIR, "readable": true, "count": s.count, "newest": s.newest,
            "written_at": s.written_at, "stale": stale, "warning": warning })
}

/// `GET /api/v1/admin/health`: one page to see whether the server is well.
async fn health(State(st): State<AppState>, s: Staff) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let exe = std::env::current_exe().ok();
    let binary_at = exe.as_deref().and_then(mtime);
    let site_at = mtime(&std::path::Path::new(&st.cfg.site_dir).join("index.html"));
    let jobs: Vec<(String, DateTime<Utc>, Option<DateTime<Utc>>, Option<String>)> =
        sqlx::query_as("SELECT job, last_run_at, last_ok_at, detail FROM job_runs ORDER BY job")
            .fetch_all(&st.db)
            .await?;
    let now = Utc::now();
    let mut jobs_json: Vec<Value> = jobs
        .iter()
        .map(|(j, run, ok, d)| {
            let failing = ok.is_none_or(|o| o < *run);
            // Only the daily games-list check is expected on a schedule. An old Steam
            // import is not "late": it runs when someone imports, and a missing row
            // means we have not recorded one. Never invent a healthy job.
            let scheduled = j == "games_list";
            json!({ "job": j, "last_run_at": run, "last_ok_at": ok, "detail": d,
                    "failing": failing, "scheduled": scheduled,
                    "stale": scheduled && (now - *run).num_hours() > 48 })
        })
        .collect();
    let migration: Option<(i64, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT version, description, installed_on FROM _sqlx_migrations ORDER BY version DESC LIMIT 1",
    )
    .fetch_optional(&st.db)
    .await
    .unwrap_or(None);
    let sent_24h: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM alert_log WHERE ok AND sent_at > now() - interval '24 hours'",
    )
    .fetch_one(&st.db)
    .await?;
    let failed_7d: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM alert_log WHERE NOT ok AND sent_at > now() - interval '7 days'",
    )
    .fetch_one(&st.db)
    .await?;
    let last_fail: Option<(String, Option<String>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT kind, error, sent_at FROM alert_log WHERE NOT ok ORDER BY sent_at DESC LIMIT 1",
    )
    .fetch_optional(&st.db)
    .await?;
    let last_ok: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT max(sent_at) FROM alert_log WHERE ok")
            .fetch_one(&st.db)
            .await?;
    let backups = backups(&st.cfg.backup_status, now);
    // HQ and Admin both count late jobs, so an overdue dump is also listed as one.
    if backups["stale"] == true {
        let at = &backups["newest"]["modified"];
        jobs_json.push(
            json!({ "job": "database_backup", "last_run_at": at, "last_ok_at": at,
                "detail": backups["warning"], "failing": false, "scheduled": true,
                "stale": true }),
        );
    }
    let errors = crate::admin::recent_errors().await;
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "started_at": crate::admin::STARTED.get().map(|t| now - chrono::Duration::from_std(t.elapsed()).unwrap_or_default()),
        "deploy": { "binary_at": binary_at, "site_at": site_at },
        "migration": migration.map(|(v, d, at)| json!({ "version": v, "description": d, "installed_on": at })),
        "backups": backups,
        "jobs": jobs_json,
        "errors": errors,
        "email": {
            "live": crate::mailer::live(&st),
            "enabled": st.cfg.mail_enabled,
            "provider": crate::mailer::provider_name(),
            "alerts_sent_24h": sent_24h,
            "alerts_failed_7d": failed_7d,
            "last_ok_at": last_ok,
            "last_failure": last_fail.map(|(k, e, at)| json!({ "kind": k, "error": e.map(|e| clean(&e, 200)), "at": at })),
        },
    })))
}

// ---------------------------------------------------------------------------
// Bulk status: read-only preview. Nothing is written here. Applying still goes
// through the single-game status endpoint, one audited change at a time.

const BULK_MAX: usize = 100;

#[derive(Deserialize)]
struct BulkPreviewReq {
    ids: Vec<String>,
    lifecycle: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    checked: bool,
}

fn bulk_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 120 && !id.chars().any(char::is_control)
}

/// `POST /api/v1/admin/bulk/preview`: what a status change would do, without doing it.
async fn bulk_preview(
    State(st): State<AppState>,
    s: Staff,
    Json(r): Json<BulkPreviewReq>,
) -> ApiResult<Json<Value>> {
    s.need(Role::Admin)?;
    let life = crate::game_status::parse_lifecycle(&r.lifecycle).ok_or_else(|| {
        bad(
            "bad_status",
            "Status must be live, beta, test, early access or ended.",
        )
    })?;
    let mut ids: Vec<String> = Vec::new();
    for id in r.ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !bulk_id_ok(id) {
            return Err(bad("bad_id", "One of those game ids isn't valid."));
        }
        if !ids.iter().any(|e| e == id) {
            ids.push(id.to_string());
        }
    }
    if ids.is_empty() {
        return Err(bad("empty", "Add at least one game id."));
    }
    if ids.len() > BULK_MAX {
        return Err(bad(
            "too_many",
            &format!("Preview at most {BULK_MAX} games at a time."),
        ));
    }
    let known: Vec<(String, String)> =
        sqlx::query_as("SELECT id, name FROM games WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(&st.db)
            .await?;
    let status: Vec<(String, String, Option<String>, Option<chrono::NaiveDate>)> = sqlx::query_as(
        "SELECT game_id, lifecycle, note, key_date FROM game_status WHERE game_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&st.db)
    .await?;
    let note = clean(&r.note, 500);
    let date = {
        let d = r.date.trim();
        if d.is_empty() {
            None
        } else {
            Some(
                NaiveDate::parse_from_str(d, "%Y-%m-%d")
                    .map_err(|_| bad("bad_date", "Use a date like 2026-11-08, or leave it empty."))?
                    .to_string(),
            )
        }
    };
    let rows: Vec<Value> = ids
        .iter()
        .map(|id| {
            let db = known.iter().find(|k| &k.0 == id);
            // Lists first (built-in, folder rules, downloaded list). A database
            // name covers Steam and approved programs that are not on those lists.
            let name = crate::names::list_name(&st, id).or_else(|| db.map(|r| r.1.clone()));
            let found = name.is_some();
            let cur = status.iter().find(|s| &s.0 == id);
            json!({
                "id": id,
                "found": found,
                "name": name.unwrap_or_else(|| id.clone()),
                "before": cur.map(|s| json!({
                    "lifecycle": s.1,
                    "note": s.2,
                    "date": s.3.map(|d| d.to_string()),
                })),
            })
        })
        .collect();
    Ok(Json(json!({
        "lifecycle": life,
        "date": date,
        "note": note,
        "checked": r.checked,
        "rows": rows,
        "missing": rows.iter().filter(|r| r["found"] == false).count(),
    })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn backup_summary_is_read_and_late_or_broken_ones_warn() {
        use chrono::{Duration, TimeZone, Utc};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("status.json");
        let now = Utc.with_ymd_and_hms(2026, 12, 30, 12, 0, 0).unwrap();
        let summary = |hours: i64| {
            let at = (now - Duration::hours(hours)).to_rfc3339();
            format!(
                r#"{{"count":14,"newest":{{"name":"fraglink-1.dump","modified":"{at}","bytes":2048}},"written_at":"{at}"}}"#
            )
        };
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            super::backups(&file, now)
        };

        let missing = super::backups(&file, now);
        assert_eq!(missing["readable"], false);
        assert_eq!(missing["error"], "no backup summary yet");

        let ok = read(&summary(9));
        assert_eq!(ok["readable"], true);
        assert_eq!(ok["count"], 14);
        assert_eq!(ok["newest"]["name"], "fraglink-1.dump");
        assert_eq!(ok["newest"]["bytes"], 2048);
        assert_eq!(ok["stale"], false);
        assert!(ok["warning"].is_null());
        assert_eq!(ok["dir"], "/var/backups/fraglink");

        assert_eq!(read(&summary(30))["stale"], false);
        let late = read(&summary(31));
        assert_eq!(late["stale"], true);
        assert_eq!(late["warning"], "newest backup is 31 hours old");

        for bad in [
            "",
            "{",
            "[]",
            r#"{"count":1,"newest":null,"written_at":"2026-12-30T00:00:00Z"}"#,
            r#"{"count":1,"newest":{"name":"a","modified":"yesterday","bytes":1},"written_at":"2026-12-30T00:00:00Z"}"#,
        ] {
            assert_eq!(read(bad)["readable"], false, "{bad}");
        }
        assert_eq!(read(&"x".repeat(70_000))["readable"], false);
        let none = read(r#"{"count":0,"newest":null,"written_at":"2026-12-30T00:00:00Z"}"#);
        assert_eq!(none["count"], 0);
        assert_eq!(none["warning"], "no backup found");
    }

    #[test]
    fn banned_words_are_caught() {
        assert!(super::banned_words("Now like XFire"));
        assert!(super::banned_words("xf1re"));
        assert!(!super::banned_words("Friends list loads faster"));
    }

    #[test]
    fn section_blocks_split_private_lines() {
        let split = super::split_marked_private;
        let (p, m) = split(
            "- A
- [security] S1
  continued
  - nested
- B",
        );
        assert_eq!(
            p,
            "- A
- B"
        );
        assert_eq!(
            m,
            vec![("security", "[security] S1 continued nested".to_string())]
        );

        for block in [
            "Server: SECRET",
            "- **Server:** SECRET",
            "1. [security] SECRET",
            "* [secrurity] SECRET",
            "> - [admin] SECRET",
            "- &#91;security&#93; SECRET",
            r"- \[security\] SECRET",
            "- \u{200B}[security] SECRET",
            "- Public
- [security] SECRET",
            "### Security
- SECRET
#### Fixes later
- SECRET2",
            "Security
---
- SECRET",
            "- [security] P
SECRET lazy",
        ] {
            let (p, m) = split(block);
            assert!(!p.contains("SECRET"), "{block:?} -> {p:?}");
            assert!(
                m.iter().any(|x| x.1.contains("SECRET")),
                "{block:?} -> {m:?}"
            );
        }
        let (p, _) = split(
            "### Security
- SECRET
### Fixes
- Shown",
        );
        assert_eq!(
            p,
            "### Fixes
- Shown"
        );

        for block in [
            "- Friends list loads faster",
            "- See [the guide](https://playfraglink.com/help)
- Reconnecting after a server restart",
            "- Playtime: shown in minutes
- [fix] Shown",
            "- [ ] Task
- [x] Done",
        ] {
            assert_eq!(split(block), (block.to_string(), vec![]), "{block}");
        }

        let long = format!("- [server] {}", "word ".repeat(450));
        let (p, m) = split(&long);
        assert!(p.is_empty());
        assert!(m.len() >= 3);
        assert!(m
            .iter()
            .all(|x| x.1.chars().count() <= super::MAX_PRIVATE_LEN));
        assert_eq!(
            m.iter().map(|x| x.1.matches("word").count()).sum::<usize>(),
            450
        );
    }

    #[test]
    fn tags_in_public_items_only_make_them_private() {
        let m = super::marked_private;
        assert_eq!(m("[security] Rotate signing credentials"), Some("security"));
        assert_eq!(
            m("[fix] [secrurity] Rotate signing credentials"),
            Some("uncategorised")
        );
        assert_eq!(m("Rotate signing credentials [HQ]"), Some("admin"));
        assert_eq!(m("**Server:** rotate signing credentials"), Some("server"));
        assert_eq!(m("[Internal] notes"), Some("uncategorised"));
        assert_eq!(m("[fix] Shown to players"), None);
        assert_eq!(m("See [the guide](https://playfraglink.com/help)"), None);
        assert_eq!(m("Friends list loads faster"), None);
        assert_eq!(m("Playtime: shown in minutes"), None);
    }
}
