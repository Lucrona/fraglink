# Deploy

Production runs on a small Linux VPS behind Caddy (HTTPS). The server binary, unit
files, Caddyfile, backup timer and related helpers live under `deploy/` in this
repo. Day-to-day redeploys:

```sh
scripts/deploy.sh             # build, upload, restart, health check
scripts/deploy.sh --configs   # same, and reinstall files from deploy/
```

If the new binary fails its health check, the script restores the previous one.
Migrations run when the server starts; keep them backward compatible or plan a
forward fix.

Health check: `GET /api/v1/health` → `{"ok":true,"version":"…"}`.

Desktop auto-updates are served from the same host (`/updates/latest.json`). The website
Download button uses a stable copy of that installer at `/download/fraglink-setup.exe`
(`latest.json` and its signatures stay on the versioned filename). After
CI builds a tagged release:

```sh
scripts/publish-update.sh <ci-run-id>
```

Host-specific paths, SSH, secrets, backup restore and mail provider setup are
kept out of this public repo (operator runbook).

## Changelog

The public changelog only holds what players notice, under Features, Improvements and Fixes.

- **Website:** write the entry in Admin > Changelog and publish it. Don't edit
  `apps/site-web/pages/changelog.html`; it has no entries of its own. Server, infrastructure,
  security, deploy and admin/HQ work goes in **Private notes**, which only admins can read.
  An entry with nothing public is never published.
- **App releases:** `CHANGELOG.md` and GitHub release notes hold only player-facing notes, under
  Features, Improvements and Fixes. Internal notes go to the private log and are never committed.
- **GitHub release:** draft it by hand with the output of
  `python3 scripts/release_notes.py <version>` as the body. It only prints. Anything private,
  unknown or technical is left out and listed on stderr, so read the warnings.
- **Discord:** post with [`scripts/discord/post_changelog.py`](../scripts/discord/README.md). A post
  shows short lines for each change and links to the full changelog; later updates the same day edit it.
