# Posting the changelog to Discord

`post_changelog.py` is the one poster for #changelog, for website entries and app releases.
It posts only **Features**, **Improvements** and **Fixes**. Server, infrastructure, security,
deploy, admin/HQ and uncategorised items go to the private log and are never sent. Nothing is
posted when there's nothing public.

```sh
python3 scripts/discord/post_changelog.py entry.json --dry-run   # show the split, write nothing
python3 scripts/discord/post_changelog.py entry.json --discord-dir /path/to/discord
python3 -m unittest discover -s scripts/discord                  # offline tests
```

```json
{ "key": "web-2026-12-30", "title": "Fraglink website · 30 December 2026",
  "items": [
    { "category": "feature", "text": "What players can now do" },
    { "category": "server", "text": "Stays in the private log" }
  ] }
```

Categories are `feature`, `improvement` and `fix` (public), and `server`, `infrastructure`,
`security`, `deploy` and `admin` (private). A missing or misspelt one is private.

Markdown input (release notes) takes its categories from the headings: New / Added / Features,
Changed / Changes / Improved / Improvements, and Fixed / Fixes / Bug are public. Security,
Infrastructure, Server, Internal, Deploy, Admin, HQ and any other heading are private. A bullet
under a public heading that reads as technical or staff-only is also kept private, with a
warning, so check `--dry-run` first. `- [security] text` sets one bullet's category; an unknown tag
such as `[secrurity]` makes the bullet private. A tag never makes a bullet public under a private or
unknown heading (`### Secrurity`, or a tagged bullet directly under `## [Unreleased]`). A recognised
public subheading such as `### Fixes` under an unknown heading works as usual, and before the first
heading a bullet's tag is its category.

Public text that names another service or has development wording (PR numbers, mockups,
commit hashes and so on) is kept private with a warning.

## Sending

It posts through the "Fraglink Releases" webhook from `webhooks.json` and publishes to followers
with `DISCORD_BOT_TOKEN`, using `fl_discord.py` from the operator's Discord directory (by default
the script's own directory). `--no-crosspost` skips publishing. `FRAGLINK_CHANGELOG_WEBHOOK` or
`--webhook-file` override the webhook; it must still be for #changelog.

The operator's Discord directory holds a copy of `post_changelog.py`. This one is the source:
copy it there after any change. `post_release.py` there uses the same parser and split for app
releases.

## Retries

Posted keys are recorded in `/workspace/fraglink-private/changelog-post-state.json`, so running
the same entry again sends nothing (it only finishes a failed publish). Give every entry a `key`
(a release tag, say). Without one the key comes from the content, and edited text counts as a new
entry. If a send times out, the poster can't tell whether it arrived: check the channel, then use
`--retry-pending` if it didn't.

The private log is `/workspace/fraglink-private/changelog-private.md`. Notes written in
Admin > Changelog stay in the server's private log; Admin > Changelog > Private log >
Copy as Markdown (or `GET /api/v1/admin/changelog/private?format=markdown&after=<last_id>`
with an admin token) exports them for appending to that file.
