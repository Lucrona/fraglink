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
- **App releases:** in `CHANGELOG.md`, keep player-facing bullets under New, Changes and Fixes,
  and everything else under `### Internal`.
- **Discord:** post with [`scripts/discord/post_changelog.py`](../scripts/discord/README.md).
