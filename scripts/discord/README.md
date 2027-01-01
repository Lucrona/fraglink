# Posting the changelog to Discord

`post_changelog.py` is the one poster for #changelog, for website entries and app releases.
It posts only **Features**, **Improvements** and **Fixes**. Server, infrastructure, security,
deploy, admin/HQ and uncategorised items go to the private log and are never sent. Nothing is
posted when there's nothing public.

**What a post shows.** A heading such as **Website · 1 Jan 2027** or **App · beta.13**, then one
short line per change: ✨ for features, 🛠️ for improvements and 🐛 for fixes. It ends with
the full changelog link and suppresses link previews. JSON items can add `"short"` to supply a
shorter Discord line; the full text stays on the website.

There is one post per day (Sydney time) for each of Website and App. Later updates that day edit
the same post. If everything would not fit in one Discord message, shorten the changes instead.
`changelog-daily.json` maps the date and area to the message id.

```python
day = post_changelog.today()
public, _ = post_changelog.split(items, strict=True)
payload = post_changelog.daily_payload({"area": "Website"}, public, day=day)  # None if nothing public
```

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

Markdown input (release notes) **fails closed**: a bullet is public only if it is under a public
heading, or has a public tag (`[feature]`, `[improvement]`, `[fix]`) and comes before any heading.
Everything else is private. Check `--dry-run` before posting.

**Headings.** New / Added / Features, Changed / Changes / Improved / Improvements and
Fixed / Fixes / Bug / Bugs / Bug fixes are public. They must be the whole heading
(`### Fixes (staff)` is not `### Fixes`). Security, Infrastructure, Server, Internal, Deploy, Admin,
HQ and any unknown heading are private, **including their subheadings**: `### Fixes` under
`## Secrurity` stays private. Only the title and version lines (`# Changelog`, `## [Unreleased]`,
`## [1.2.0] - 2026-12-30`, `Release 1.2`) may wrap public subheadings; a bullet directly under one
of them is private.

**Tags and labels** can only make a bullet more private. Any unknown or private tag in front
(`[fix] [security]`, `[secrurity]`), a private tag later in the text, or a `Security:` / `Server:`
label makes it private.

**Nesting.** Nothing indented under a private bullet is public.

**Markdown that only ever makes things private:**

- Fenced and indented code blocks.
- Underlined (`===`, `---`) headings, and lines a reader would take for a heading (`###Security`,
  seven `#`s, indented or quoted headings, `Security:`, `Server notes`).
- Odd spaces or invisible characters in indentation or markers.
- HTML: what follows is private until the next Markdown heading, or for good after an unclosed
  `<pre>`, `<script>`, `<style>` or `<textarea>`. This includes a tag named in inline code if it is
  `<pre>`, `<table>`, `<details>` and the like.
- HTML comments: closed ones are dropped. An unclosed one, one opened mid-line and left open, or
  one containing a code fence makes the rest private.

Public text that reads as technical or staff-only, names another service or has development
wording (PR numbers, mockups, commit hashes and so on) is also kept private with a warning.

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
