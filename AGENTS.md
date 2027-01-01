# AGENTS.md

Fraglink: a Windows tray app (Tauri), a Rust server (`apps/server`, Axum + Postgres via sqlx) and a static website (`apps/site-web`). See `CLAUDE.md` for build and code conventions.

## Review guidelines

When reviewing a pull request, look for what breaks in production, not what a linter would catch. Skip style, naming and formatting preferences unless they hide a bug.

Flag as P1 (must fix before merge):
- Auth and sessions: anything touching sign-in, 2FA, tokens, password reset, account lock, ban or suspend. Every account-lock path must revoke sessions.
- Privacy: presence, hours, games or profile data shown to someone who shouldn't see it (private profiles, hidden games, invisible status, 18+ games, signed-out visitors, non-friends).
- Data deletion or bulk updates: wrong scope, missing `WHERE`, no way back.
- Injection: SQL built from strings, unescaped HTML in the website (XSS), unsafe URLs.
- Payments or anything that costs money.

Flag as P2 (should fix):
- Business logic errors and unhandled edge cases (empty lists, nulls, time zones, midnight and week boundaries, very large values).
- Concurrency and races: double submits, stale reads, two deploys or requests overlapping.
- Stale caches and missing invalidation.
- Performance on large tables: N+1 queries, missing indexes, unbounded queries, polling load.
- Website: layout shift, broken phone view, timers or listeners leaking across page changes, animations ignoring reduced motion.

Public text (UI copy, changelogs) must not contain internal dev notes, API limits or PR wording.
