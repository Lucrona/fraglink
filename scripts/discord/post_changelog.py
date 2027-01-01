#!/usr/bin/env python3
"""Post a changelog entry to Discord #changelog, keeping the private part private.

Only what players notice is posted: one short line per feature, improvement or fix, and a link
to the full changelog. One post per day (Sydney time) for Website and for App; later updates
edit that day's post. Everything else
(server,infrastructure, security, deploy, admin/HQ, and anything with a missing or unknown
category) is appended to the operator's private log and never sent anywhere.

    post_changelog.py ENTRY.json|ENTRY.md [--dry-run]

JSON: {"key": "optional", "title": "Fraglink website · 30 December 2026",
       "items": [{"category": "feature", "text": "..."}]}
Markdown (GitHub release notes): headings decide the category. A bullet is public only under a
public heading, or tagged public before any heading. Tags and odd Markdown only make things private.

This repository copy is the source; /workspace/srv/discord/post_changelog.py must be identical.

It posts through the webhook in FRAGLINK_CHANGELOG_WEBHOOK or --webhook-file, else the
"Fraglink Releases" webhook in webhooks.json next to this script (or --discord-dir), then
publishes to followers with the bot token in DISCORD_BOT_TOKEN. Standard library only to
send; publishing uses fl_discord.py from the same directory.
"""

import argparse
import contextlib
import datetime
import fcntl
import hashlib
import html
import http.client
import json
import os
import re
import sys
import time
import unicodedata
import urllib.error
import urllib.request
from zoneinfo import ZoneInfo

PRIVATE_DIR = "/workspace/fraglink-private"
PRIVATE_LOG = os.path.join(PRIVATE_DIR, "changelog-private.md")
STATE_FILE = os.path.join(PRIVATE_DIR, "changelog-post-state.json")
LIMIT = 2000  # Discord's message length
HOOK = "Fraglink Releases"
CHANGELOG_URL = "https://playfraglink.com/changelog"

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
# A heading or label naming any of these marks what it covers as private.
PRIVATE_HEADING = re.compile(r"\b(security|infrastructure|server|internal|deploy\w*|admin|hq)\b")
# Headings that only wrap the sections: the file's title and version lines. Any other heading
# that isn't a public one keeps its subheadings private too.
WRAPPER = re.compile(
    r"^(?:changelog|release notes|\[?unreleased\]?|(?:release )?\[?v?\d+(?:\.\d+)+"
    r"(?:-[0-9a-z.]+)?\]?(?: ?(?:[-\u2013\u2014] ?|\()\d{4}-\d{2}-\d{2}\)?)?)$")

# A leading "[tag]", known or not, possibly in bold, code or after punctuation or an emoji.
# A Markdown link isn't one.
TAG = re.compile(r"^(?:[^\w\[\]]|_)*\[+([^\[\]]*)\]+(?!\((?:https?://|/|#))[*_`~]*:?\s*")
ANY_TAG = re.compile(r"\[([^\[\]]*)\](?!\((?:https?://|/|#))")
# "Security: ..." or a bullet that is only the word
LABEL = re.compile(
    r"^(?:[^\w]|_)*(security|infrastructure|server|internal|deploy|deployment|admin|hq)"
    r"(?:[^\w:]|_)*(?::|$)", re.I)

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

# Markdown, line by line.
# A code fence, possibly opened on a list item's own line.
FENCE = re.compile(r"^(\s*)((?:(?:[-*+]|\d+[.)])\s+)*)(`{3,}|~{3,})(.*)$")
HEADING = re.compile(r"^ {0,3}(#{1,6})[ \t]+(.*)$")
BOLD_HEADING = re.compile(r"^()\*\*([^*]+)\*\*:?\s*$")
# Not headings in Markdown, but read as one: "###Security", 7 #s, indented, quoted.
# "#12" is a reference, not a heading.
LOOSE_HEADING = re.compile(r"^[ \t>]*(?:(?:[-*+]|\d+[.)])[ \t]+(?=#+[ \t]))?(#+)(?![#\d])(.*)$")
UNDERLINE = re.compile(r"^[ \t]*(=+|-+)[ \t]*$")
THEMATIC = re.compile(r"^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$")
LIST_ITEM = re.compile(r"^[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+")
# a dash bullet, or an indented one that may also be numbered
BULLET = re.compile(r"^((?=[-*+])|[ \t]+)(?:[-*+]|(?<=[ \t])\d+[.)])[ \t]+(.*)$")
CONTAINER = re.compile(r"^(?:[ \t>]|(?:[-*+]|\d+[.)])[ \t]+)*")
HTML_LINE = re.compile(r"<(?:/?[A-Za-z][A-Za-z0-9-]*(?=[ \t/>]|$)|[!?](?!--))")
HTML_SECTION = re.compile(r"<(?:h[1-6]|pre|script|style|textarea|details|summary|table)\b", re.I)
HTML_HEADING = re.compile(r"<h([1-6])\b[^>]*>(.*?)(?=</h\1|<h[1-6]\b|$)", re.I)
RAW_TAG = re.compile(r"<(pre|script|style|textarea)\b", re.I)
COMMENT = re.compile(r"<!--(?:-?>|.*?-->)")


class Unsure(Exception):
    """A send may or may not have reached Discord."""


class Rejected(Exception):
    """Discord definitely did not take the message."""


def _category(value):
    c = str(value or "").strip().lower()
    return c if c in PUBLIC or c in PRIVATE else "uncategorised"


def _lines_private(text):
    """A private marker on any line makes the whole structured item private, before the lines
    are joined into one."""
    for line in str(text or "").splitlines():
        line = _plain(line).strip()
        content = re.sub(r"^(?:(?:[-*+>•]+|[0-9]+[.)])[ ]+)+", "", line)
        marked = _marked_private(content)
        if marked:
            return marked
        heading = content.lstrip("#").strip()
        name = _heading_name(heading).lower()
        named = PRIVATE_HEADING.search(name)
        bold = len(heading) >= 4 and heading[:2] in ("**", "__") and heading[-2:] == heading[:2]
        if named and (content.startswith("#") or heading.endswith(":") or bold):
            word = named[1]
            if word in PRIVATE:
                return word
            if word.startswith("deploy"):
                return "deploy"
            return "admin" if word == "hq" else "uncategorised"
        # A heading that isn't a public category is never public in Markdown either.
        if content.startswith("#") and name not in HEADINGS:
            return "uncategorised"
    return None


def public_title(data, warn=None):
    title = " ".join(str(data.get("title") or "").split())
    if BANNED.search(title) or INTERNAL.search(title) or _lines_private(data.get("title")):
        if warn:
            warn("title left out of the public message")
        return ""
    return title


def split(items, strict=False, warn=lambda m: None):
    """[(category, text)] -> ({heading: [text]}, [(category, text)]). `strict` for release notes."""
    public = {h: [] for h in PUBLIC.values()}
    private = []
    for category, text in items:
        category = _category(category)
        line_marker = _lines_private(text)
        text = " ".join(str(text or "").split())
        if not text:
            continue
        if category in PUBLIC:
            category = line_marker or _marked_private(text) or category  # "[security]" in a "fix" item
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
    """A heading's words, lower case. Only emphasis, closing #s and a colon are ignored, so
    "Fixes (staff)" is not "Fixes"."""
    title = re.sub(r"\]\(https?://[^)\s]*\)", "]", title.strip())
    title = re.sub(r"[ \t]+#+$", "", title)
    return " ".join(title.strip("*_ \t").rstrip(":").strip("*_ \t").lower().split())


def _plain(text):
    """Text as a reader sees it, for spotting tags and headings: entities and escapes resolved,
    look-alike widths folded, invisible characters dropped."""
    text = unicodedata.normalize("NFKC", html.unescape(text))
    text = "".join(c if c == "\t" or not c.isspace() else " "
                   for c in text if unicodedata.category(c) != "Cf")
    return re.sub(r"\\(?=[\[\]#<>*_`~-])", "", text)


def _leading_tags(text):
    """(categories of the "[tag]"s the text starts with, the text after them)."""
    found = []
    while True:
        m = TAG.match(text)
        if not m:
            return found, text
        found.append(_category(m[1]))
        text = text[m.end():]


def _marked_private(text):
    """The private category that text marks itself with, or None. Never a public one."""
    plain = re.sub(r"</?[A-Za-z][^<>]*>", "", _plain(text))
    tags, words = _leading_tags(plain)
    if "uncategorised" in tags:
        return "uncategorised"
    for c in tags:
        if c in PRIVATE:
            return c
    # a private tag further along, or a "Security:" label in front
    named = [m for m in ANY_TAG.findall(plain) if PRIVATE_HEADING.search(m.lower())]
    label = LABEL.match(words)
    if named or label:
        word = (named[0] if named else label[1]).strip().lower()
        return word if word in PRIVATE else "uncategorised"
    return None


def _label_like(line, continuing):
    """Whether a line that is no Markdown heading would still be read as one."""
    s = line.strip()
    core = s.strip("*_`~[]()=-<> \t")
    if not core.strip(":") or HEADINGS.get(_heading_name(core)) in PUBLIC:
        return False
    named = PRIVATE_HEADING.search(core.lower()) and len(core.split()) <= 5
    marked = core.endswith(":") or s.endswith(":") or bool(
        re.match(r"^(\*\*|__|\*|_|\[).*(\*\*|__|\*|_|\]):?$", s))
    # a wrapped line of a bullet needs both, or "join a\n  game server" would count
    return bool(named and marked) if continuing else bool(named or marked)


def parse_release_notes(body):
    """Release notes in Markdown -> [(category, text)], failing closed.

    A bullet is public only under a recognised public heading, or with a public tag before any
    heading. Tags, odd Markdown and anything not understood can only make things private."""
    items = []  # [category, text]
    current = None  # None until the first heading or anything doubtful
    sticky = None  # (level, category): a private section; level 0 lasts to the end
    bullet = None
    # list items the current line can be under: [column, content column, item, still open]
    parents = []
    fence = None  # (marker, deepest column that can close it, column of its list item)
    comment = None  # lines of an HTML comment still open
    raw_tag = None  # <pre> and friends, until closed
    in_html = False  # an HTML block runs to the next blank line
    para = []  # lines of the paragraph being read
    blank = False

    def flush():
        nonlocal bullet
        if bullet:
            marked = _marked_private(bullet[1])
            if marked and bullet[0] in PUBLIC:
                bullet[0] = marked  # in place: the items under it see this too
        bullet = None

    def hide(category="uncategorised", level=None):
        """Make what follows private; with a level, until a heading at that level or above."""
        nonlocal current, sticky
        if level is not None and (not sticky or level < sticky[0]):
            sticky = (level, category)
        current = sticky[1] if sticky else category

    def heading(level, title, strict):
        """A heading. Only a strict one can open a public section or end a private one."""
        nonlocal current, sticky
        name = _heading_name(title)
        category = HEADINGS.get(name, "uncategorised")
        if PRIVATE_HEADING.search(name) and category not in PRIVATE:
            category = "uncategorised"
        wrapper = bool(WRAPPER.match(name)) and not PRIVATE_HEADING.search(name)
        if not strict:
            if category not in PUBLIC:
                # a title or version line only ends "no heading yet"
                hide(category, None if wrapper else level)
            return
        if sticky and level <= sticky[0]:
            sticky = None
        if sticky:
            current = sticky[1]
        else:
            current = category
            if category not in PUBLIC and not wrapper:
                sticky = (level, category)

    def loose_heading(seen):
        """Apply a heading Markdown doesn't see. Returns whether the line looks like one."""
        found = LOOSE_HEADING.match(seen)
        if found:
            heading(min(len(found[1]), 7), found[2], False)
        return bool(found)

    def keep(text):
        """A line that is not a public bullet."""
        flush()
        if text.strip():
            items.append(["uncategorised", text.strip()])

    def close(column):
        """A line that is not a list item ends the lists it is not indented into."""
        for p in parents:
            if column == 0 or (blank and p[1] > column):
                p[3] = False

    text = (body or "").lstrip("\ufeff").replace("\r\n", "\n").replace("\r", "\n")
    for line in text.split("\n"):
        seen = _plain(line)
        indent = line[:len(line) - len(line.lstrip(" \t"))]
        column = len(indent.expandtabs(4))
        found = FENCE.match(line)
        if fence:
            marker, deepest, inside = fence
            if line.strip() and column < inside:
                # the list item ended without closing its block: nothing after it is public
                fence = (marker, -1, inside)
            # only spaces and tabs may surround a closing fence
            elif (found and not found[2] and found[3].startswith(marker)
                    and not (found[1] + found[4]).strip(" \t") and column <= deepest):
                fence = None
                continue
            keep(line)
            continue
        if comment is not None:
            loose_heading(seen)
            if FENCE.match(line):
                hide(level=0)  # it is unclear where such a block starts or ends
            comment.append(line)
            if "-->" in line:
                rest = line.split("-->", 1)[1]
                if "<!--" in COMMENT.sub("", rest):
                    hide(level=0)  # opened again on the closing line
                keep(rest)
                comment = None
            para = []
            continue
        if raw_tag:
            loose_heading(seen)
            if f"</{raw_tag}" in seen.lower():
                raw_tag = None
            keep(line)
            para = []
            continue

        opens_line = line.lstrip().startswith("<!--")
        if "<!--" in line:
            line = COMMENT.sub("", line)
            if "<!--" in line:
                if opens_line and column < 4:
                    keep(line.split("<!--", 1)[0])
                    comment = [line]
                    para = []
                    continue
                hide(level=0)  # a comment opened mid-line: it is unclear what it covers
            elif opens_line and line.strip():
                in_html = True  # the rest of a comment's own line is raw HTML
            seen = _plain(line)
            indent = line[:len(line) - len(line.lstrip(" \t"))]
            column = len(indent.expandtabs(4))
            found = FENCE.match(line)

        if not seen.strip():
            flush()
            para, in_html, blank = [], False, True
            continue
        item = LIST_ITEM.match(line)
        # odd spaces or invisible characters where Markdown expects plain indentation or a marker
        rest = line[len(indent):]
        if (rest[0].isspace() or unicodedata.category(rest[0]) == "Cf"
                or (not item and LIST_ITEM.match(seen))):
            if FENCE.match(seen):
                hide(level=0)
            if not loose_heading(seen) and not LIST_ITEM.match(seen) and _label_like(seen, False):
                hide(level=7)
            keep(line)
            # it may be meant as a parent: what is indented under it stays private
            parents[:] = [[0, 2, items[-1], True]]
            para, blank = [], False
            continue

        if in_html and found:
            hide(level=0)  # raw HTML to Markdown, so the next fence would be misread as closing it
        # backticks later on the line make it inline code, not a fence
        if found and not (found[3][0] == "`" and "`" in found[4]):
            at = len((found[1] + found[2]).expandtabs(4))
            listed = found[2] or (at >= 2 and parents)
            # 4+ spaces outside a list is an indented code block, not a fence
            if listed or at < 4:
                flush()
                if not found[2]:
                    close(at)
                fence = (found[3], at + 3 if listed else 3, at if listed else 0)
                para, blank = [], False
                continue

        if HTML_LINE.match(CONTAINER.sub("", seen)) or HTML_SECTION.search(seen):
            flush()
            close(column)
            hide()
            for level, title in HTML_HEADING.findall(seen):
                heading(int(level), re.sub(r"<[^>]*>", "", title), False)
            opened = RAW_TAG.search(seen)
            if opened and f"</{opened[1].lower()}" not in seen.lower():
                raw_tag = opened[1].lower()
            in_html = True
        if in_html:
            loose_heading(seen)
            keep(line)
            para, blank = [], False
            continue

        head = HEADING.match(line) or BOLD_HEADING.match(line)
        # a heading indented into a list item can only make things private
        if head and not any(p[3] and column >= p[1] for p in parents):
            flush()
            parents[:] = [p for p in parents if p[0] < column]
            heading(len(head[1]) or 7, head[2], True)
            para, blank = [], False
            continue
        if loose_heading(seen):
            close(column)
            keep(line)
            para, blank = [], False
            continue
        # A line underlined with === or --- is a heading too, but only ever a private one.
        under = UNDERLINE.match(seen)
        if under and (para or (bullet and column >= 2)):
            if para:
                title = " ".join(para)
                del items[-len(para):]  # it is the heading, not a note
            else:
                title = bullet[1]
                bullet[0] = _marked_private(title) or "uncategorised"
            flush()
            heading(1 if under[1][0] == "=" else 2, title, False)
            para, blank = [], False
            continue
        if THEMATIC.match(line):
            flush()
            close(column)
            para, blank = [], False
            continue

        content = 0
        if item:
            content = len(item[0].expandtabs(4))
            marker_end = len(item[0].rstrip().expandtabs(4))
            if content - marker_end > 4:  # Markdown then counts only one of the spaces
                content = marker_end + 1
            while parents and parents[-1][0] >= column:
                parents.pop()
            base = max((p[1] for p in parents if p[3]), default=0)
            if column >= base + 4:  # an indented code block, however much it looks like a list
                keep(line)
                parents.append([column, content, items[-1], True])
                para, blank = [], False
                continue
        # numbers only mark a list item when indented under a bullet
        start = BULLET.match(line)
        nested = bool(start and start[1])
        tags, words = _leading_tags(start[2]) if start else ([], "")
        marked = _marked_private(start[2]) if start else None
        # an indented bullet joins the one above, unless it has a tag or a mark of its own
        if start and (tags or marked or not nested):
            flush()
            if sticky:
                category = sticky[1]
                # a tag can name the kind of private note, never publish it
                if marked and category == "uncategorised":
                    category = marked
            elif parents and parents[-1][2][0] not in PUBLIC:
                category = parents[-1][2][0]  # nothing under a private bullet goes public
            elif marked:
                category = marked
            elif current is not None and current not in PUBLIC:
                category = current
            elif tags:
                category = tags[0]
            else:
                category = current or "uncategorised"
            bullet = [category, words]
            items.append(bullet)
            parents.append([column, content, bullet, True])
            para = []
        elif bullet and line[:1] in (" ", "\t"):
            if _label_like(seen, True):
                hide(level=7)
                keep(line)
            else:
                # only list markers: a leading "**" is the text's own bold
                joined = re.sub(r"^(?:[-*+](?:[ \t]+|$))+", "", line.strip())
                marked = _marked_private(joined)
                if marked and bullet[0] in PUBLIC:
                    bullet[0] = marked
                bullet[1] += " " + joined
        elif item and not start:  # an unindented numbered item: private, and so are its children
            keep(line)
            parents.append([column, content, items[-1], True])
            para = []
        else:
            if not item:
                close(column)
                if _label_like(seen, False):
                    hide(level=7)
            keep(line)
            para.append(line.strip())
        blank = False
    flush()
    if comment is not None:  # never closed: all of it stays private
        items += [["uncategorised", x.strip()] for x in comment if x.strip()]
    return [tuple(i) for i in items]


EMOJI = {"Features": "✨", "Improvements": "🛠️", "Fixes": "🐛"}
FOOTER = f"[Full changelog](<{CHANGELOG_URL}>)"
CHANNEL_ID = "1556128637319647315"
API = "https://discord.com/api/v10"
OPERATOR_DIR = "/workspace/srv/discord"
HERE = os.path.dirname(os.path.abspath(__file__))
# The repository and the operator have copies of this script; both use one daily record.
DAILY_STATE = os.environ.get("FRAGLINK_CHANGELOG_DAILY_STATE") or os.path.join(
    OPERATOR_DIR if os.path.isdir(OPERATOR_DIR) else HERE, "changelog-daily.json")
SEED = {"2027-01-01/Website": "1588418126075138189"}
MONTHS = ("Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec")


def today():
    return datetime.datetime.now(ZoneInfo("Australia/Sydney")).date()


def short_line(text):
    """A few words from an already filtered public change; the full text stays on the site."""
    s = re.sub(r"!\[[^\]]*\]\([^)]*\)", "", str(text or ""))
    s = re.sub(r"\[([^\]]+)\]\([^)]*\)", r"\1", s)
    s = re.sub(r"<[^>]+>", "", s)
    s = re.sub(r"https?://\S+", "", s)
    s = " ".join(s.replace("**", "").replace("__", "").replace("`", "").split())
    s = re.sub(r"^(?:[-*+•]|✨|🛠️?|🐛)\s*", "", s).strip()
    for m in re.finditer(r"(?<=[.!?])\s+(?=[A-Z])", s):
        before = s[:m.start()]
        if before.count('"') % 2 == 0 and before.count("“") == before.count("”"):
            s = before
            break
    s = s.rstrip(" .;,:")
    s = re.sub(r'\.(["”])$', r"\1", s)
    if len(s.split()) > 15 or len(s) > 110:
        prefix, colon, rest = s.partition(": ")
        if colon and len(rest.split()) >= 1:
            if len(prefix.split()) >= 3:
                s = prefix
            else:
                s = s.replace("; ", ", ")
        if len(s.split()) > 15 or len(s) > 110:
            m = re.search(r"\s+when\s+", s)
            if m and len(s[:m.start()].split()) >= 5 and s[:m.start()].count('"') % 2 == 0 and ": " not in s[:m.start()]:
                s = s[:m.start()]
            # Prefer the first complete clause, unless it is too short to say anything.
            for m in re.finditer(r",\s+(?:with|including|so|when|while|instead|where|which)\s+|;\s+|\s+[—–]\s+", s):
                first = s[:m.start()]
                if len(first.split()) >= 3 and first.count('"') % 2 == 0:
                    s = first
                    break
    words = s.split()
    out = []
    for w in words:
        candidate = " ".join(out + [w])
        if len(out) >= 15 or len(candidate) > 110:
            break
        out.append(w)
    if not out and s:
        out = [s[:100]]
    if len(out) < len(words):
        trailing = {"a", "an", "and", "as", "at", "by", "for", "from", "in", "including", "of",
                    "on", "or", "the", "to", "with", "your", "when", "while", "no", "not", "longer"}
        while len(out) > 1 and out[-1].lower().strip(",;:") in trailing:
            out.pop()
    if len(out) < len(words):
        # Don't end halfway through a phrase when an earlier clause already makes sense.
        for i in range(len(out) - 1, 3, -1):
            if out[i].lower() in ("and", "while", "when", "with", "so", "because"):
                out = out[:i]
                break
    cut = len(out) < len(words)
    prefix = s.partition(": ")[0]
    if cut and ": " in s and 1 <= len(prefix.split()) <= 4:
        first = s.split(", ", 1)[0]
        if first != s and len(first.split()) <= 16 and len(first) <= 110 and first.count('"') % 2 == 0:
            return first.rstrip(" ,;:.-")
        return prefix
    s = " ".join(out).rstrip(" ,;:.-")
    if s.count("(") > s.count(")"):
        s = s[:s.rfind("(")].rstrip(" ,;:") or s.replace("(", "")
    if s.count('"') % 2:
        s = s[:s.rfind('"')].rstrip(" ,;:.-") or s.replace('"', "")
    if s.count("“") > s.count("”"):
        s = s[:s.rfind("“")].rstrip(" ,;:.-") or s.replace("“", "")
    return s + ("…" if cut else "")


def highlight_lines(public):
    """One short line per public change; empty when there is nothing public."""
    lines = []
    for heading in PUBLIC.values():
        for t in public.get(heading) or []:
            s = short_line(t)
            line = f"{EMOJI[heading]} {s}"
            if s and line not in lines:
                lines.append(line)
    if lines:
        lines.append(FOOTER)
    return lines


def entry_area(data):
    explicit = str(data.get("area") or "").strip().lower()
    if explicit:
        if explicit not in ("website", "app"):
            raise Rejected("area must be Website or App")
        return "App" if explicit == "app" else "Website"
    key = str(data.get("key") or "")
    title = str(data.get("title") or "")
    if key.startswith("release:") or data.get("version") or re.search(r"\b(app|beta\.\d+)\b", title, re.I):
        return "App"
    return "Website"


def daily_heading(data, day):
    area = entry_area(data)
    if area == "App":
        source = " ".join(str(data.get(k) or "") for k in ("version", "title", "key"))
        beta = re.search(r"\bbeta\.\d+(?:\.\d+)*", source)
        version = beta.group(0) if beta else None
        if not version:
            m = re.search(r"\bv?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)\b", source)
            version = m.group(1) if m else None
        if version and public_title({"title": version}):
            return f"**App · {version}**"
        return f"**App · {day.day} {MONTHS[day.month - 1]} {day.year}**"
    return f"**Website · {day.day} {MONTHS[day.month - 1]} {day.year}**"


def daily_key(data, day):
    return f"{day.isoformat()}/{entry_area(data)}"


def _length(s):
    return len(s.encode("utf-16-le")) // 2


def daily_payload(data, public, existing=None, day=None):
    """One message containing the existing lines of today followed by the new ones."""
    added = highlight_lines(public)
    if not added:
        return None
    day = day or today()
    lines = []
    if existing:
        content = existing.get("content") or ""
        old_lines = content.splitlines()
        if not content:
            for e in existing.get("embeds") or []:
                old_lines += (e.get("description") or "").splitlines()
        legacy = None
        for raw in old_lines:
            line = raw.strip()
            if not line:
                continue
            if line in ("**Features**", "**Improvements**", "**Fixes**"):
                legacy = line[2:-2]
                continue
            found = next((h for h, e in EMOJI.items()
                          if line.startswith(e + " ") or line.startswith(e.replace("\ufe0f", "") + " ")), None)
            if found:
                lines.append(line)
            elif legacy and line.startswith("- "):
                category = next(c for c, h in PUBLIC.items() if h == legacy)
                public_old, _ = split([(category, line[2:])])
                lines += highlight_lines(public_old)[:-1]
    for line in added[:-1]:
        body = line.split(" ", 1)[1].casefold()
        if not any(x.split(" ", 1)[-1].casefold() == body for x in lines):
            lines.append(line)
    order = {h: i for i, h in enumerate(PUBLIC.values())}

    def rank(line):
        for h, e in EMOJI.items():
            if line.startswith(e) or line.startswith(e.replace("\ufe0f", "")):
                return order[h]
        return 3

    lines.sort(key=rank)
    content = "\n".join([daily_heading(data, day), *lines, FOOTER])
    if BANNED.search(content):
        raise Rejected("the Discord message contains a banned name")
    if _length(content) > LIMIT:
        raise Rejected("today's Discord post would exceed 2000 characters; shorten the changes and try again")
    return {"content": content, "flags": 4, "embeds": [], "allowed_mentions": {"parse": []}}


def read_daily(path=None):
    path = path or DAILY_STATE
    try:
        with open(path, encoding="utf-8") as f:
            state = json.load(f)
    except FileNotFoundError:
        state = dict(SEED)
    if not isinstance(state, dict):
        raise Rejected(f"invalid daily state in {path}")
    return state


def messages(title, public, limit=LIMIT):
    """Kept for callers that only format text."""
    lines = highlight_lines(public)
    if not lines:
        return []
    if title:
        lines.insert(0, f"**{title}**")
    return ["\n".join(lines)]

def chunk(lines, limit=LIMIT):
    """Lines packed into texts of at most `limit` characters.

    A longer line carries on in the next one; no text is dropped."""
    if not lines:
        return []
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
        f.flush()
        os.fsync(f.fileno())  # the state file records it as logged, so it must be on disk


def _discord_request(method, url, payload=None, token=None, agent="changelog-poster/1.0"):
    headers = {"Content-Type": "application/json", "User-Agent": agent}
    if token:
        headers["Authorization"] = f"Bot {token}"
    body = json.dumps(payload).encode() if payload is not None else None
    req = urllib.request.Request(url, body, headers, method=method)
    for _ in range(4):
        try:
            with urllib.request.urlopen(req, timeout=30) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            if e.code == 429:
                try:
                    wait = float(e.headers.get("Retry-After") or 5)
                except (TypeError, ValueError):
                    wait = 5
                time.sleep(min(wait, 60))
                continue
            if method == "GET" or e.code < 500:
                raise Rejected(f"Discord refused the request (HTTP {e.code})") from None
            raise Unsure(f"Discord answered HTTP {e.code}") from None
        except (OSError, ValueError, http.client.HTTPException) as e:
            raise Unsure(f"no clear answer from Discord ({type(e).__name__})") from None
    raise Rejected("Discord kept rate limiting")


def read_daily_message(message_id, url=""):
    """Read only: used before editing and by dry runs."""
    token = os.environ.get("DISCORD_BOT_TOKEN", "").strip()
    if token:
        msg = _discord_request("GET", f"{API}/channels/{CHANNEL_ID}/messages/{message_id}", token=token)
    elif url.startswith("https://"):
        base, sep, query = url.partition("?")
        msg = _discord_request("GET", f"{base}/messages/{message_id}" + (sep + query if sep else ""))
    else:
        raise Rejected("DISCORD_BOT_TOKEN is needed to read today's Discord message")
    if msg.get("channel_id") and str(msg["channel_id"]) != CHANNEL_ID:
        raise Rejected("the recorded message is not in #changelog")
    return msg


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

    def edit(message_id, msg, payload):
        # A webhook can edit only its own messages. The bot edits the ones it posted itself.
        if msg.get("webhook_id"):
            if not url.startswith("https://"):
                raise Rejected("no usable webhook: set FRAGLINK_CHANGELOG_WEBHOOK or --webhook-file")
            base, sep, query = url.partition("?")
            target = f"{base}/messages/{message_id}" + (sep + query if sep else "")
            _discord_request("PATCH", target, payload, agent=agent)
        else:
            token = os.environ.get("DISCORD_BOT_TOKEN", "").strip()
            if not token:
                raise Rejected("DISCORD_BOT_TOKEN is needed to edit today's Discord message")
            # Only SUPPRESS_EMBEDS is editable here.
            _discord_request("PATCH", f"{API}/channels/{CHANNEL_ID}/messages/{message_id}",
                             payload, token=token, agent=agent)
        return message_id

    send.read = lambda message_id: read_daily_message(message_id, url)
    send.edit = edit
    return send


def use_short_text(data, public, strict=False):
    """JSON items may give a short Discord line in "short". Both versions must be public."""
    replacements = {}
    for item in data.get("items") or []:
        if not isinstance(item, dict) or not item.get("short"):
            continue
        category = item.get("category")
        original, _ = split([(category, item.get("text"))], strict)
        shortened, hidden = split([(category, item.get("short"))], strict)
        for heading, texts in original.items():
            if shortened.get(heading) and not hidden:
                replacements[(heading, texts[0])] = shortened[heading][0]
    return {h: [replacements.get((h, t), t) for t in texts] for h, texts in public.items()}


def daily_preview(data, items, *, strict=False, daily_file=None, warn=lambda m: None, url=""):
    public, private = split(items, strict, warn)
    public = use_short_text(data, public, strict)
    day = today()
    dk = daily_key(data, day)
    mid = read_daily(daily_file).get(dk)
    existing = None
    if public and isinstance(mid, dict):
        raise Unsure(f"an earlier send for {dk} may have arrived. Check #changelog before retrying")
    if public and mid:
        existing = read_daily_message(mid, url)
    return daily_payload(data, public, existing, day), mid, private


def post(data, items, send, *, strict=False, state_file=STATE_FILE, private_log=PRIVATE_LOG,
         retry_pending=False, force=False, render=None, publish=None,
         warn=lambda m: print("warning:", m, file=sys.stderr), daily_file=None):
    """Log private notes and add public notes to today's one message for this area.

    The daily lock covers both the website and release posters. Even a forced rerun edits
    the existing message rather than creating another one."""
    daily_file = daily_file or DAILY_STATE
    os.makedirs(os.path.dirname(os.path.abspath(daily_file)), exist_ok=True)
    with open(daily_file + ".lock", "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        return _post(data, items, send, strict=strict, state_file=state_file,
                     private_log=private_log, retry_pending=retry_pending, force=force,
                     publish=publish, warn=warn, daily_file=daily_file)


def _save_daily(path, daily):
    with open(path + ".tmp", "w", encoding="utf-8") as f:
        json.dump(daily, f, indent=2, ensure_ascii=False)
        f.write("\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(path + ".tmp", path)


def _post(data, items, send, *, strict, state_file, private_log, retry_pending, force,
          publish, warn, daily_file):
    key = entry_key(data, items)
    public, private = split(items, strict, warn)
    public = use_short_text(data, public, strict)
    day = today()
    dk = daily_key(data, day)
    with locked_state(state_file) as (state, save):
        daily = read_daily(daily_file)
        rec = state.setdefault(key, {"sent": 0, "ids": []})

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

        # Recover if a previous run saved the daily record and stopped before saving this entry.
        if not force and rec.get("daily_pending"):
            previous_day = rec["daily_pending"]
            mid = daily.get(previous_day)
            if isinstance(mid, str) and mid:
                msg = send.read(mid)
                added = highlight_lines(public)[:-1]
                present = set((msg.get("content") or "").splitlines())
                heading = daily_heading(data, datetime.date.fromisoformat(previous_day.split("/")[0]))
                if heading in present and all(line in present for line in added):
                    rec.update(sent=1, ids=[mid], done=True, pending=False, published=[])
                    rec.pop("daily_pending", None)
                    if msg.get("flags", 0) & 1:
                        rec["published"] = [mid]
                    save()

        if rec.get("done") and not force:
            publish_sent()
            return "already"
        if not public:
            return "nothing"
        mid = daily.get(dk)
        if (isinstance(mid, dict) or rec.get("pending")) and not retry_pending:
            raise Unsure(f"an earlier send of {key if not isinstance(mid, dict) else dk} may have arrived. "
                         "Check #changelog, then run again with --retry-pending, or mark it done in the state file")
        if isinstance(mid, dict):
            mid = None

        if mid:
            msg = send.read(mid)
            payload = daily_payload(data, public, msg, day)
            rec["daily_pending"] = dk
            save()
            send.edit(mid, msg, payload)
            message_id = mid
            result = "edited"
            already_published = bool(msg.get("flags", 0) & 1)
        else:
            payload = daily_payload(data, public, None, day)
            daily[dk] = {"pending": True, "key": key}
            _save_daily(daily_file, daily)
            rec["pending"] = True
            rec["daily_pending"] = dk
            save()
            try:
                message_id = send(payload)
                if not message_id:
                    raise Unsure("Discord did not return a message id")
            except Rejected:
                daily.pop(dk, None)
                if not os.path.exists(daily_file) or daily != read_daily(daily_file):
                    _save_daily(daily_file, daily)
                rec["pending"] = False
                rec.pop("daily_pending", None)
                save()
                raise
            daily[dk] = str(message_id)
            _save_daily(daily_file, daily)
            result = "posted"
            already_published = False

        rec.update(pending=False, sent=1, ids=[str(message_id)], done=True,
                   published=[str(message_id)] if already_published else [])
        rec.pop("daily_pending", None)
        save()
        publish_sent()
    return result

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


def read_text(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("input", help="entry .json, or release notes .md")
    ap.add_argument("--dry-run", action="store_true", help="show the split; send and write nothing")
    ap.add_argument("--title", help="heading for the public message")
    ap.add_argument("--key", help="idempotency key, e.g. a release tag")
    ap.add_argument("--webhook-file", help="file holding the webhook URL")
    ap.add_argument("--discord-dir", default=None,
                    help="directory with fl_discord.py and webhooks.json")
    ap.add_argument("--daily-state", default=None,
                    help="JSON file mapping date/area to the Discord message id")
    ap.add_argument("--area", choices=["Website", "App"], help="which daily post to add to")
    ap.add_argument("--no-crosspost", action="store_true", help="don't publish to followers")
    ap.add_argument("--state", default=os.environ.get("FRAGLINK_CHANGELOG_STATE", STATE_FILE))
    ap.add_argument("--private-log", default=os.environ.get("FRAGLINK_CHANGELOG_PRIVATE", PRIVATE_LOG))
    ap.add_argument("--retry-pending", action="store_true",
                    help="send again after an unclear failure, once you have checked the channel")
    a = ap.parse_args(argv)
    data, items, strict = load(a.input)
    data = {**data, **{k: v for k, v in (("title", a.title), ("key", a.key), ("area", a.area)) if v}}
    if not a.input.lower().endswith(".json") and not data.get("area"):
        data["area"] = "App"
        if not data.get("version"):
            first = read_text(a.input)
            m = re.search(r"^#{1,2}\s+\[?v?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)", first, re.M)
            if m:
                data["version"] = m.group(1)

    discord_dir = a.discord_dir or HERE
    daily_file = a.daily_state or DAILY_STATE
    if not a.daily_state and a.discord_dir and not os.environ.get("FRAGLINK_CHANGELOG_DAILY_STATE"):
        daily_file = os.path.join(a.discord_dir, "changelog-daily.json")

    try:
        url = os.environ.get("FRAGLINK_CHANGELOG_WEBHOOK", "")
        if a.dry_run:
            dry_url = url
            if a.webhook_file and not os.environ.get("DISCORD_BOT_TOKEN"):
                with open(a.webhook_file, encoding="utf-8") as f:
                    dry_url = f.read().strip()
            if not dry_url and not os.environ.get("DISCORD_BOT_TOKEN"):
                try:
                    dry_url = discord_tools(discord_dir).webhook(HOOK)["url"]
                except (Rejected, KeyError, OSError):
                    pass
            payload, mid, private = daily_preview(
                data, items, strict=strict, daily_file=daily_file, url=dry_url,
                warn=lambda m: print("warning:", m, file=sys.stderr))
            try:
                with open(a.state, encoding="utf-8") as f:
                    done = json.load(f).get(entry_key(data, items), {}).get("done", False)
            except FileNotFoundError:
                done = False
            print("--- public ---")
            print(json.dumps(payload, indent=2, ensure_ascii=False) if payload else "(nothing to post)")
            print("--- private (not posted) ---")
            print("\n".join(f"- [{c}] {t}" for c, t in private) or "(none)")
            action = "skip (already posted)" if done else (
                "post nothing" if not payload else (f"edit message {mid}" if mid else "post a new message"))
            print(f"[dry-run] would {action}; nothing sent or written")
            return 0

        if a.webhook_file:
            with open(a.webhook_file, encoding="utf-8") as f:
                url = f.read().strip()
        publish = None
        # nothing public: no webhook or token needed, only the private log
        if split(items, strict)[0] and not (url and a.no_crosspost):
            tools = discord_tools(discord_dir)
            hook = tools.webhook(HOOK)
            url = url or hook["url"]
            if not a.no_crosspost:
                publish = lambda message_id: tools.crosspost(hook["channel_id"], message_id)
        result = post(data, items, webhook_sender(url), strict=strict, state_file=a.state,
                      private_log=a.private_log, retry_pending=a.retry_pending, publish=publish,
                      daily_file=daily_file)
    except (Unsure, Rejected) as e:
        print("error:", e, file=sys.stderr)
        return 2
    except (RuntimeError, OSError) as e:  # crosspost; the message itself is recorded
        # type only for OSError: network errors can carry URLs
        detail = e if isinstance(e, RuntimeError) else type(e).__name__
        print(f"error: {detail}. Run the same command again to finish.", file=sys.stderr)
        return 2
    print({"posted": "Posted.", "nothing": "Nothing public: nothing posted.",
           "edited": "Updated today's post.",
           "already": "Already posted: nothing sent."}[result])
    return 0


if __name__ == "__main__":
    sys.exit(main())
