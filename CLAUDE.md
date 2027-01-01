# Fraglink

Read and follow [AGENTS.md](AGENTS.md), including its Lessons and Review guidelines sections.

Fraglink is a gaming hours tracker: a Windows tray app, a Rust server and the website
[playfraglink.com](https://playfraglink.com). It tracks play time across launchers and shows
friends who is online and what they're playing. Slogan: **"Time well played."**
Never mention Xfire in public copy.

## Layout

- `apps/desktop/`: Tauri 2 Windows tray app. Rust code is in `src-tauri/`, the UI in `ui/`, and the World of Warcraft addon in `addon/`.
- `apps/server/`: axum + sqlx + PostgreSQL API and website backend. Database migrations are in `apps/server/migrations/`.
- `apps/site-web/`: static website. Edit `pages/`, `layout.html` and `static/`; `build.py` generates `dist/`.
- `apps/site-coming-soon/`: retired coming-soon site, kept for old cached pages and links.
- `crates/fraglink-core/`: game detection, tracking, local SQLite database, export and simulator.
- `crates/fraglink-sync/`: sync client between the desktop app and server.
- `packages/signatures/`: game detection signatures and folder rules.
- `deploy/`, `scripts/`: server deployment and release helpers.
- `docs/`: roadmap, design decisions, specification, privacy and deployment notes.
- `.github/workflows/`: CI and the Claude Code issue pipeline.

## Build, test and lint

Prerequisites: Rust stable (1.94+) with rustfmt and clippy, and Node 20+.
On Windows: WebView2 and MSVC build tools.
On Linux, install the Tauri system libraries:

```bash
sudo apt-get update
sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev
```

`cargo test` and `cargo clippy` at the root only cover the core and sync crates unless you pass
`--workspace`. Server tests need a throwaway PostgreSQL database; `sqlx::test` creates a database per test.

Linux, matching [`.github/workflows/ci.yml`](.github/workflows/ci.yml), from the repository root:

```bash
# Start a local database first, e.g. docker compose up -d db
export DATABASE_URL=postgres://fraglink:fraglink@localhost:5432/fraglink

node --test apps/site-web/tests/*.test.cjs
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p fraglink-core --bin fraglink-sim -- --fast --export sim-export
```

Use `cargo fmt --all` to fix formatting. Don't commit `sim-export/`.

Windows CI runs:

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p fraglink-core -p fraglink-sync
cd apps/desktop
npm ci
npx tauri build --ci
```

Website and local development:

```bash
python3 apps/site-web/build.py     # or, from apps/site-web/, python3 build.py
cargo run -p fraglink-server       # http://localhost:8787, needs DATABASE_URL
cd apps/desktop && npm ci && npm run dev:sim
```

The desktop app connects to the live server by default. Set `FRAGLINK_SERVER` to a local server
when running it for development.

## Conventions

- Read [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`docs/decisions.md`](docs/decisions.md) before changing product behaviour.
- Use Rust edition 2021 and follow the existing style. The website is plain HTML, CSS and JavaScript with no framework.
- Add or update tests for behaviour changes. Make database changes as new, backward-compatible migrations; don't rewrite migrations that have already shipped.
- For game signatures, edit `packages/signatures/tools/build_games_json.py` and regenerate `games.json`, following `CONTRIBUTING.md`.
- Privacy is a hard rule: no game-memory reads, injection, hooks, overlays or keyloggers. No network calls or telemetry without an explicit opt-in milestone.
- Use small, descriptive commits. Update `CHANGELOG.md` under *Unreleased* for user-facing changes.
- `CHANGELOG.md` and GitHub release notes hold only player-facing notes, under Features, Improvements and Fixes. Internal notes (server, security, deploy, admin) go to the private log and are never committed.

## Rules

- Work on a branch and open a pull request against `main`. Never push directly to `main`, force-push, merge your own PR or deploy. Lucrona reviews and merges.
- Keep changes scoped to the issue. Don't include unrelated refactoring.
- Run fmt, clippy and tests before submitting. If a check can't run, say so in the PR.
- For website changes, build the site and check the affected pages on mobile and other small screens, including with large text, as well as on desktop. Say in the PR what you checked.
- In the PR body, link the issue and clearly list each change and fix, plus the tests run and their results.
- Never commit, print or expose secrets, tokens, credentials or `.env` files. This repository is public.

## GitHub issue pipeline

When Lucrona adds the `ready` label to an open issue, [`claude-ready.yml`](.github/workflows/claude-ready.yml)
runs Claude Code and opens a PR against `main`. Lucrona can comment with `@claude` on the original
issue or on the generated PR to request follow-up changes.

CI starts automatically on the generated branch, and each generated PR links to those CI runs.
GitHub may also show a separate pull-request CI run waiting for approval, because the PR was created by GitHub Actions.
