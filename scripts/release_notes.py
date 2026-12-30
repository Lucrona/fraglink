#!/usr/bin/env python3
"""Print the GitHub release body for a version: its player notes from CHANGELOG.md.

    release_notes.py VERSION

It uses the same fail-closed split as the Discord poster, so anything private, unknown or
technical is left out (and listed on stderr). It only prints: nothing is sent anywhere.
"""

import argparse
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "discord"))

import post_changelog as pc  # noqa: E402

CHANGELOG = os.path.join(HERE, "..", "CHANGELOG.md")
CANARY = "canary"


def section(changelog, version):
    """The "## [version]" section of the changelog. ValueError if it isn't plainly there."""
    text = changelog.replace("\r\n", "\n").replace("\r", "\n")
    head = re.compile(rf"^## \[{re.escape(version)}\](?: .*)?$", re.M)
    found = list(head.finditer(text))
    if len(found) != 1:
        raise ValueError(f"CHANGELOG.md has {len(found)} sections for {version}, not one")
    start = found[0].start()
    # An open comment, code fence or HTML block above would be lost by cutting the section
    # out, so check that a bullet put here would still be public.
    probe = f"{text[:start]}## [{version}]\n### Features\n- {CANARY}"
    if pc.parse_release_notes(probe)[-1] != ("feature", CANARY):
        raise ValueError(f"something above {version} is left open (a comment, code or HTML)")
    end = text.find("\n## ", found[0].end())
    return text[start:] if end < 0 else text[start:end]


def release_body(changelog, version, warn=lambda m: None):
    """The release body in Markdown, or "" when the version has nothing public."""
    items = pc.parse_release_notes(section(changelog, version))
    public, _ = pc.split(items, strict=True, warn=warn)
    return "\n\n".join(
        "\n".join([f"### {heading}", *(f"- {t}" for t in texts)]) for heading, texts in public.items()
    )


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("version", help='as in CHANGELOG.md, e.g. 0.3.0-beta.11.4 (a leading "v" is fine)')
    ap.add_argument("--changelog", default=CHANGELOG)
    a = ap.parse_args(argv)
    try:
        with open(a.changelog, encoding="utf-8-sig") as f:
            body = release_body(f.read(), a.version.removeprefix("v"),
                                lambda m: print("warning:", m, file=sys.stderr))
    except (OSError, ValueError) as e:
        print("error:", e, file=sys.stderr)
        return 2
    if not body:
        print("error: no player-facing notes for this version", file=sys.stderr)
        return 1
    print(body)
    return 0


if __name__ == "__main__":
    sys.exit(main())
