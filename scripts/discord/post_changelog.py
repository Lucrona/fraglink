#!/usr/bin/env python3
"""Post a changelog entry to Discord #changelog, keeping the private part private.

Only what players notice is posted, under Features, Improvements and Fixes. Everything else
(server, infrastructure, security, deploy, admin/HQ, and anything with a missing or unknown
category) is appended to the operator's private log and never sent anywhere.

    post_changelog.py ENTRY.json|ENTRY.md [--dry-run]

JSON: {"key": "optional", "title": "Fraglink website · 30 December 2026",
       "items": [{"category": "feature", "text": "..."}]}
Markdown (GitHub release notes): headings decide the category, "- [security] text" overrides,
but a tag never makes anything under a private or unknown heading public.

This repository copy is the source; /workspace/srv/discord/post_changelog.py must be identical.

It posts through the webhook in FRAGLINK_CHANGELOG_WEBHOOK or --webhook-file, else the
"Fraglink Releases" webhook in webhooks.json next to this script (or --discord-dir), then
publishes to followers with the bot token in DISCORD_BOT_TOKEN. Standard library only to
send; publishing uses fl_discord.py from the same directory.
"""

import argparse
import contextlib
import fcntl
import hashlib
import http.client
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request

PRIVATE_DIR = "/workspace/fraglink-private"
PRIVATE_LOG = os.path.join(PRIVATE_DIR, "changelog-private.md")
STATE_FILE = os.path.join(PRIVATE_DIR, "changelog-post-state.json")
LIMIT = 2000  # Discord's message length
HOOK = "Fraglink Releases"

PUBLIC = {"feature": "Features", "improvement": "Improvements", "fix": "Fixes"}
PRIVATE = ("server", "infrastructure", "security", "deploy", "admin")

HEADINGS = {
    "new": "feature", "added": "feature", "features": "feature",
    "changed": "improvement", "changes": "improvement",
    "improved": "improvement", "improvements": "improvement",
    "fixed": "fix", "fixes": "fix", "bug": "fix", "bugs": "fix", "bug fixes": "fix",
    "security": "security", "infrastructure": "infrastructure", "server": "server",
    "internal": "uncategorised", "deploy": "deploy", "admin": "admin", "hq": "admin",
}
# A heading naming any of these keeps everything beneath it private, subheadings included.
PRIVATE_HEADING = re.compile(r"\b(security|infrastructure|server|internal|deploy\w*|admin|hq)\b")

# A leading "[tag]", known or not, possibly in bold or code. A Markdown link isn't one.
TAG = re.compile(r"^[*_`~]*\[([^\]]*)\](?!\((?:https?://|/|#))[*_`~]*:?\s*(.*)$")

# The old service is never named in public.
# At least every spelling fl_discord's cleaner catches, and repeated separators.
BANNED = re.compile(r"x[\s\-_.]*f[i1l!|]re", re.I)
# Development wording that players should never see.
INTERNAL = re.compile(
    r"#\d{2,}\b|\bPRs?\b|\bpull requests?\b|/pull/\d+|\bmock(s|ed|ups?|-ups?)?\b|\bcodex\b|\bclaude\b"
    r"|\bcommits?\b|\brefactor\w*|\bTODO\b|\bcod\d+\b"
    r"|\b(?=[0-9a-f]*[a-f])(?=[0-9a-f]*\d)[0-9a-f]{7,40}\b",
    re.I,
)
# Extra net for release notes, where the category is only implied by a heading.
TECHNICAL = re.compile(
    r"\bHQ\b|\badmins?\b|\bCSRF\b|\bdatabase\b|\bmigrations?\b|\bdeploy\w*|/api/|\bAPI\b"
    r"|\bendpoints?\b|\bbearer\b|\btokens?\b|\bcookies?\b|\bserver[- ]side\b|\binfrastructure\b"
    r"|\bbackups?\b|\bpostgres\w*|\bsqlx\b|\bcaddy\b|\bnginx\b|\bcloudflare\b|\bsystemd\b",
    re.I,
)
# A code fence, possibly opened on a list item's own line.
FENCE = re.compile(r"^(\s*)((?:(?:[-*+]|\d+[.)])\s+)*)(`{3,}|~{3,})(.*)$")


class Unsure(Exception):
    """A send may or may not have reached Discord."""


class Rejected(Exception):
    """Discord definitely did not take the message."""


def _category(value):
    c = str(value or "").strip().lower()
    return c if c in PUBLIC or c in PRIVATE else "uncategorised"


def split(items, strict=False, warn=lambda m: None):
    """[(category, text)] -> ({heading: [text]}, [(category, text)]). `strict` for release notes."""
    public = {h: [] for h in PUBLIC.values()}
    private = []
    for category, text in items:
        category = _category(category)
        text = " ".join(str(text or "").split())
        if not text:
            continue
        if category in PUBLIC:
            why = None
            if BANNED.search(text):
                why = "names another service"
            elif INTERNAL.search(text):
                why = "has internal wording"
            elif strict and TECHNICAL.search(text):
                why = "reads as technical or staff-only"
            if why is None:
                public[PUBLIC[category]].append(text)
                continue
            warn(f"kept private, {why}: {text}")
            category = "uncategorised"
        private.append((category, text))
    return {h: v for h, v in public.items() if v}, private


def _heading_name(title):
    return " ".join(re.sub(r"[^a-z ]", " ", title.lower()).split())


def parse_release_notes(body):
    """Release notes in Markdown -> [(category, text)]."""
    items = []
    # current is None before the first heading; sticky = (heading level, category)
    current, sticky = None, None
    para = None  # where the paragraph being read starts in items
    bullet = None
    parents = []  # (column, category) of the list items the current line can be under
    fence = None  # (marker, deepest column that can close it, column of its list item)

    def flush():
        nonlocal bullet
        if bullet:
            items.append(tuple(bullet))
        bullet = None

    # a comment keeps any fence lines it spans, or a block could close early
    body = re.sub(r"<!--.*?-->", lambda m: "".join(
        "\n" + x for x in m[0].splitlines()[1:] if FENCE.match(x)), body or "", flags=re.S)
    for line in body.splitlines():
        start_of_para, para = para, None
        found = FENCE.match(line)
        if fence:
            marker, deepest, inside = fence
            column = len(line[:len(line) - len(line.lstrip())].expandtabs(4))
            if line.strip() and column < inside:
                # the list item ended without closing its block: nothing after it is public
                fence = (marker, -1, inside)
            elif (found and not found[2] and found[3].startswith(marker)
                    and not found[4].strip() and column <= deepest):
                fence = None
                continue
            items.append(("uncategorised", line))
            continue
        # backticks later on the line make it inline code, not a fence
        if found and not (found[3][0] == "`" and "`" in found[4]):
            column = len((found[1] + found[2]).expandtabs(4))
            listed = found[2] or (column >= 2 and parents)
            # 4+ spaces outside a list is an indented code block, not a fence
            if listed or column < 4:
                flush()
                fence = (found[3], column + 3 if listed else 3, column if listed else 0)
                continue
        head = re.match(r"^\s{0,3}(#{1,6})\s+(.*)$", line) or re.match(r"^()\*\*([^*]+)\*\*:?\s*$", line)
        # A paragraph underlined with === or --- is a heading too. This is only used to make
        # things more private: it never names a public category or ends a private section.
        under = None
        if start_of_para is not None and not sticky:
            under = re.match(r"^ {0,3}(=+|-+)\s*$", line)
            title = " ".join(text for _, text in items[start_of_para:])
            if HEADINGS.get(_heading_name(title)) in PUBLIC:
                under = None
        if head or under:
            flush()
            column = len(line) - len(line.lstrip())
            parents = [p for p in parents if p[0] < column]
            if under:
                level = 1 if under[1][0] == "=" else 2
                del items[start_of_para:]
            else:
                level, title = len(head[1]) or 7, head[2]
            name = _heading_name(title)
            if sticky and level <= sticky[0]:
                sticky = None
            if sticky:
                current = sticky[1]
            else:
                current = HEADINGS.get(name, "uncategorised")
                if PRIVATE_HEADING.search(name):
                    current = current if current in PRIVATE else "uncategorised"
                    sticky = (level, current)
            continue
        # numbers only mark a list item when indented under a bullet
        start = re.match(r"^()[-*+]\s+(.*)$", line) or re.match(r"^(\s+)(?:[-*+]|\d+[.)])\s+(.*)$", line)
        nested = bool(start and start.group(1))
        item = re.match(r"^(\s*)(?:[-*+]|\d+[.)])\s", line)
        if item:
            column = len(item[1].expandtabs(4))
            while parents and parents[-1][0] >= column:
                parents.pop()
            if not start:  # an unindented numbered item: kept private, so its children are too
                parents.append((column, "uncategorised"))
        tag = TAG.match(start.group(2)) if start else None
        # an indented bullet joins the one above, unless it has a tag of its own
        if start and (tag or not nested):
            flush()
            category, text = current or "uncategorised", start.group(2)
            if tag:
                category, text = _category(tag.group(1)), tag.group(2)
                if sticky:
                    category = sticky[1]
                elif parents and parents[-1][1] not in PUBLIC:
                    category = parents[-1][1]  # nothing under a private bullet goes public
                elif current and current not in PUBLIC and category in PUBLIC:
                    # nor does a tag under a private or unknown heading; with no heading
                    # at all, the tag is the only category there is, so it counts
                    category = current
            bullet = [category, text]
            parents.append((column, category))
        elif bullet and line[:1] in (" ", "\t") and line.strip():
            bullet[1] += " " + line.strip().lstrip("-*+ ")
        else:
            flush()
            if line.strip():
                para = len(items) if start_of_para is None else start_of_para
                items.append(("uncategorised", line.strip()))
    flush()
    return items


def messages(title, public, limit=LIMIT):
    """The Discord message(s) for the public part; empty when there is nothing to say.

    A line longer than a message carries on in the next one; no text is dropped."""
    if not public:
        return []
    lines = [f"**{title}**"] if title else []
    for heading in PUBLIC.values():
        if public.get(heading):
            lines.append(f"**{heading}**")
            lines.extend(f"- {t}" for t in public[heading])
    out, cur = [], ""
    pieces = []
    for line in lines:
        while len(line) > limit:
            cut = line.rfind(" ", 0, limit + 1)
            if cut < limit // 2:  # no sensible space: cut mid-word
                cut = limit
            pieces.append(line[:cut].rstrip())
            line = line[cut:].lstrip()
        pieces.append(line)
    for line in pieces:
        if cur and len(cur) + 1 + len(line) > limit:
            out.append(cur)
            cur = line
        else:
            cur = f"{cur}\n{line}" if cur else line
    out.append(cur)
    return out


def load(path):
    """An input file -> (entry details, items, strict)."""
    with open(path, encoding="utf-8") as f:
        raw = f.read()
    if path.lower().endswith(".json"):
        data = json.loads(raw)
        items = [(i.get("category"), i.get("text")) for i in data.get("items", [])]
        return data, items, False
    return {}, parse_release_notes(raw), True


def entry_key(data, items):
    if data.get("key"):
        return str(data["key"])
    blob = json.dumps([data.get("title"), data.get("area"), data.get("date"), data.get("version"), items])
    return hashlib.sha256(blob.encode()).hexdigest()[:20]


@contextlib.contextmanager
def locked_state(path):
    """The state dict, under an exclusive lock so two runs can't both post."""
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    with open(path + ".lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        try:
            with open(path, encoding="utf-8") as f:
                state = json.load(f)
        except FileNotFoundError:
            state = {}

        def save():
            with open(path + ".tmp", "w", encoding="utf-8") as f:
                json.dump(state, f, indent=1)
                f.flush()
                os.fsync(f.fileno())
            os.replace(path + ".tmp", path)

        yield state, save


def append_private(path, key, title, private):
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    with open(path, "a", encoding="utf-8") as f:
        f.write(f"\n## {title or 'Changelog'} ({key}, logged {time.strftime('%Y-%m-%d')})\n\n")
        f.writelines(f"- [{c}] {t}\n" for c, t in private)


def webhook_sender(url, agent="changelog-poster/1.0"):
    """send(text or webhook payload) -> message id. Never retries an unclear failure."""
    def send(content):
        # checked first: urllib's own complaint would print the URL, which is a secret
        if not url.startswith("https://"):
            raise Rejected("no usable webhook: set FRAGLINK_CHANGELOG_WEBHOOK or --webhook-file")
        payload = {"content": content} if isinstance(content, str) else content
        body = json.dumps({**payload, "allowed_mentions": {"parse": []}}).encode()
        sep = "&" if "?" in url else "?"
        req = urllib.request.Request(
            url + sep + "wait=true", body,
            {"Content-Type": "application/json", "User-Agent": agent},
        )
        for _ in range(4):
            try:
                with urllib.request.urlopen(req, timeout=30) as r:
                    return json.load(r).get("id")
            except urllib.error.HTTPError as e:
                if e.code == 429:
                    time.sleep(min(float(e.headers.get("Retry-After") or 5), 60))
                    continue
                if e.code < 500:
                    raise Rejected(f"Discord refused the message (HTTP {e.code})") from None
                raise Unsure(f"Discord answered HTTP {e.code}") from None
            except (OSError, ValueError, http.client.HTTPException) as e:
                # the URL holds the secret, so only the kind of error is reported
                raise Unsure(f"no clear answer from Discord ({type(e).__name__})") from None
        raise Rejected("Discord kept rate limiting")

    return send


def post(data, items, send, *, strict=False, state_file=STATE_FILE, private_log=PRIVATE_LOG,
         retry_pending=False, force=False, render=messages, publish=None,
         warn=lambda m: print("warning:", m, file=sys.stderr)):
    """Log the private part, post the public part once. Returns "posted", "nothing" or "already".

    `render(title, public)` builds what `send` gets. `publish(message_id)` runs once for each
    message, also on a later run if it failed. `force` posts again but never logs twice."""
    key = entry_key(data, items)
    title = " ".join(str(data.get("title") or "").split())
    if BANNED.search(title) or INTERNAL.search(title):
        warn("title left out of the public message")
        title = ""
    public, private = split(items, strict, warn)
    parts = render(title, public) if public else []
    with locked_state(state_file) as (state, save):
        rec = state.setdefault(key, {"sent": 0, "ids": []})
        if force:
            rec.update(sent=0, ids=[], done=False, pending=False, published=[])

        def publish_sent():
            done = rec.setdefault("published", [])
            for message_id in rec["ids"]:
                if publish and message_id not in done:
                    publish(message_id)
                    done.append(message_id)
                    save()

        if private and not rec.get("logged"):
            append_private(private_log, key, data.get("title"), private)
            rec["logged"] = True
            save()
        if rec.get("done"):
            publish_sent()
            return "already"
        if not parts:
            return "nothing"
        if rec.get("pending") and not retry_pending:
            raise Unsure(f"an earlier send of {key} may have arrived. Check #changelog, then run "
                         "again with --retry-pending, or mark it done in the state file")
        for part in parts[rec["sent"]:]:
            rec["pending"] = True
            save()
            try:
                message_id = send(part)
            except Rejected:
                rec["pending"] = False
                save()
                raise
            rec["pending"] = False
            rec["sent"] += 1
            rec["ids"].append(message_id)
            save()
        rec["done"] = True
        save()
        publish_sent()
    return "posted"


def discord_tools(directory):
    """fl_discord from the Discord tooling directory (webhooks.json, crosspost)."""
    sys.path.insert(0, directory)
    try:
        import fl_discord
    except ImportError as e:
        raise Rejected(f"fl_discord.py not usable from {directory} ({e.name}); "
                       "use --discord-dir") from None
    finally:
        sys.path.remove(directory)
    return fl_discord


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("input", help="entry .json, or release notes .md")
    ap.add_argument("--dry-run", action="store_true", help="show the split; send and write nothing")
    ap.add_argument("--title", help="heading for the public message")
    ap.add_argument("--key", help="idempotency key, e.g. a release tag")
    ap.add_argument("--webhook-file", help="file holding the webhook URL")
    ap.add_argument("--discord-dir", default=os.path.dirname(os.path.abspath(__file__)),
                    help="directory with fl_discord.py and webhooks.json")
    ap.add_argument("--no-crosspost", action="store_true", help="don't publish to followers")
    ap.add_argument("--state", default=os.environ.get("FRAGLINK_CHANGELOG_STATE", STATE_FILE))
    ap.add_argument("--private-log", default=os.environ.get("FRAGLINK_CHANGELOG_PRIVATE", PRIVATE_LOG))
    ap.add_argument("--retry-pending", action="store_true",
                    help="send again after an unclear failure, once you have checked the channel")
    a = ap.parse_args(argv)
    data, items, strict = load(a.input)
    data = {**data, **{k: v for k, v in (("title", a.title), ("key", a.key)) if v}}

    if a.dry_run:
        public, private = split(items, strict, lambda m: print("warning:", m, file=sys.stderr))
        title = " ".join(str(data.get("title") or "").split())
        if BANNED.search(title) or INTERNAL.search(title):
            title = ""
        print("--- public ---")
        print("\n\n".join(messages(title, public)) or "(nothing to post)")
        print("--- private (not posted) ---")
        print("\n".join(f"- [{c}] {t}" for c, t in private) or "(none)")
        return 0

    try:
        url = os.environ.get("FRAGLINK_CHANGELOG_WEBHOOK", "")
        if a.webhook_file:
            with open(a.webhook_file, encoding="utf-8") as f:
                url = f.read().strip()
        publish = None
        # nothing public: no webhook or token needed, only the private log
        if split(items, strict)[0] and not (url and a.no_crosspost):
            tools = discord_tools(a.discord_dir)
            hook = tools.webhook(HOOK)
            url = url or hook["url"]
            if not a.no_crosspost:
                publish = lambda message_id: tools.crosspost(hook["channel_id"], message_id)
        result = post(data, items, webhook_sender(url), strict=strict, state_file=a.state,
                      private_log=a.private_log, retry_pending=a.retry_pending, publish=publish)
    except (Unsure, Rejected) as e:
        print("error:", e, file=sys.stderr)
        return 2
    except (RuntimeError, OSError) as e:  # crosspost; the message itself is recorded
        # type only for OSError: network errors can carry URLs
        detail = e if isinstance(e, RuntimeError) else type(e).__name__
        print(f"error: {detail}. Run the same command again to finish.", file=sys.stderr)
        return 2
    print({"posted": "Posted.", "nothing": "Nothing public: nothing posted.",
           "already": "Already posted: nothing sent."}[result])
    return 0


if __name__ == "__main__":
    sys.exit(main())
