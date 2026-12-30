# Contributing

Fraglink is proprietary software in public beta, built by a solo developer. The source is publicly viewable, with all rights reserved (see [`LICENSE`](LICENSE)).

## Outside contributions

Outside contributions are not accepted unless the contributor has first signed a written copyright assignment to Lucrona. Outside code is never merged without one.

## Feedback through issues

Bug reports and game-detection fixes from testers are very welcome through the [issue templates](https://github.com/Lucrona/fraglink/issues/new/choose). This means feedback in an issue: say what went wrong, or which game was missed or misdetected and the name of its program file. Please don't include code or open a pull request without a signed assignment.

## Working in this repository

- **Build:** see the README ("Build from source").
- **Before pushing:** run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`. CI runs the same checks and builds the Windows installer.
- **Game signatures:** edit the table in `packages/signatures/tools/build_games_json.py` and regenerate `games.json`. Only list exe names, path fragments and Steam app ids. Never copy other products' detection lists or bundle artwork. Mark anything unverified as `uncertain`.
- **Hard rules:** no game-memory reads, injection, hooks, overlays or keyloggers. No network calls or telemetry without an explicit, opt-in milestone for it.
- **Third-party notices:** after changing `Cargo.lock` or the app fonts, run `python3 scripts/gen-third-party-notices.py`.
- **Commits:** small, descriptive commits. Update `CHANGELOG.md` under *Unreleased* with what players notice, under Features, Improvements or Fixes. `CHANGELOG.md` and release notes hold only player-facing notes; internal ones (server, security, deploy, admin) go to the private log and are never committed.
