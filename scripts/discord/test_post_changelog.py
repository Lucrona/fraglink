"""Offline tests: python3 -m unittest discover -s scripts/discord"""

import contextlib
import io
import json
import os
import sys
import tempfile
import unittest

import post_changelog as pc

LINK = "Full changelog: https://playfraglink.com/changelog"

NOTES = """## [1.2.0] - 2026-12-30
### New
- Friends can see the track you play
- HQ admin sessions for owners
### Changed
- Faster game list
  on small screens
### Fixes
- Pictures show again
- Fixed the thing from PR #12
### Security
- Signs out other browsers
#### Fixes
- Token check tightened
### Something else
- Mystery line
"""


class Split(unittest.TestCase):
    def test_unknown_and_missing_categories_are_private(self):
        public, private = pc.split([("feature", "A"), ("secrurity", "B"), (None, "C"), ("admin", "D")])
        self.assertEqual(public, {"Features": ["A"]})
        self.assertEqual(private, [("uncategorised", "B"), ("uncategorised", "C"), ("admin", "D")])

    def test_banned_and_internal_wording_never_public(self):
        texts = ["Like XFire", "Matches the approved mockups", "From commit 3ee2d48", "See #107", "Codex pass"]
        public, private = pc.split([("fix", t) for t in texts])
        self.assertEqual(public, {})
        self.assertEqual(len(private), len(texts))

    def test_banned_spellings(self):
        for name in ["xfire", "XFire", "x-fire", "x fire", "x_fire", "x.fire", "xf1re", "xflre",
                     "xf!re", "xf|re", "x - fire"]:
            self.assertEqual(pc.split([("fix", f"Like {name} did")])[0], {}, name)

    def test_release_notes(self):
        public, private = pc.split(pc.parse_release_notes(NOTES), strict=True)
        self.assertEqual(public, {
            "Features": ["Friends can see the track you play"],
            "Improvements": ["Faster game list on small screens"],
            "Fixes": ["Pictures show again"],
        })
        self.assertIn(("security", "Token check tightened"), private)
        self.assertIn(("uncategorised", "Mystery line"), private)

    def test_fenced_blocks_stay_private(self):
        blocks = [
            "```\n- SECRET\n```",
            "~~~\n- SECRET\n~~~",
            "~~~sh `x`\n- SECRET\n~~~~",
            "```\n~~~\n- SECRET\n~~~\n```",
            "~~~\n```\n- SECRET\n```\n~~~",
            "````\n```\n- SECRET\n```\n````",
            "~~~~\n~~~\n- SECRET\n~~~~",
            "```\n``` not a closer\n- SECRET\n```",
            "~~~\n    ~~~\n- SECRET\n~~~",
            "- ~~~\n  - SECRET\n  ~~~",
            "1. ```\n   - SECRET\n   ```",
            "~~~\n<!--\n~~~\n-->",
            "    ```\n```\n- SECRET\n```",
            "  ~~~\n     ~~~\n- SECRET\n~~~",
        ]
        for block in blocks:
            public, private = pc.split(
                pc.parse_release_notes(f"### Features\n{block}\n- Shown"), strict=True)
            self.assertEqual(public, {"Features": ["Shown"]}, block)
        # never closed, closed only after its list item ended, or unclear where it is. The
        # comment case used to expect "Shown" to be public, but Markdown puts it in a code block.
        for block in ["~~~\n- SECRET", "```\n- SECRET\n~~~", "- ~~~\n- a\n~~~\n- SECRET",
                      "- a\n  ~~~\n- b\n~~~\n- SECRET", "<!--\n~~~\n-->\n- SECRET\n~~~"]:
            public, _ = pc.split(pc.parse_release_notes(f"### Features\n{block}"), strict=True)
            self.assertNotIn("SECRET", str(public), block)

    def test_inline_backticks_do_not_open_a_fence(self):
        notes = "### Features\n```x``` explained\n```\n- SECRET\n```\n- Shown"
        public, _ = pc.split(pc.parse_release_notes(notes), strict=True)
        self.assertEqual(public, {"Features": ["Shown"]})

    def test_unknown_inline_tags_are_private(self):
        for tag in ["[secrurity]", "[security fix]", "[sec-urity]", "[]", "**[secrurity]**",
                    "`[secrurity]`", "[secrurity]:"]:
            public, private = pc.split(
                pc.parse_release_notes(f"### Features\n- {tag} Rotate signing credentials"), strict=True)
            self.assertEqual(public, {}, tag)
            self.assertEqual(private, [("uncategorised", "Rotate signing credentials")], tag)

    def test_known_tags_and_links(self):
        notes = ("### Features\n- [fix] Pictures show again\n- [Security] Rotated a key\n"
                 "- [Friends](https://playfraglink.com/friends) load faster\n"
                 "### Security\n- [feature] Stays here")
        public, private = pc.split(pc.parse_release_notes(notes), strict=True)
        self.assertEqual(public, {
            "Features": ["[Friends](https://playfraglink.com/friends) load faster"],
            "Fixes": ["Pictures show again"],
        })
        self.assertEqual(private, [("security", "Rotated a key"), ("security", "Stays here")])

    def test_tags_cannot_publish_under_private_or_unknown_headings(self):
        for heading in ["### Secrurity", "## [Unreleased]", "# Changelog", "**Secrurity**",
                        "### Security", "Secrurity\n---------"]:
            for tag in ["feature", "improvement", "fix"]:
                for body in [f"- [{tag}] Rotate", f"- [server] P\n- [{tag}] Rotate",
                             f"- P\n  - [{tag}] Rotate"]:
                    notes = f"### Fixes\n{heading}\n{body}"
                    public, _ = pc.split(pc.parse_release_notes(notes), strict=True)
                    self.assertEqual(public, {}, notes)
        public, private = pc.split(pc.parse_release_notes("### Secrurity\n- [server] Worker"))
        self.assertEqual((public, private), ({}, [("server", "Worker")]))

    def test_public_subheadings_work_under_wrapper_headings(self):
        for wrapper in ["# Changelog", "## [Unreleased]", "## [0.3.0-beta.11.4] - 2026-12-25",
                        "Release 1.2\n==========="]:
            notes = f"{wrapper}\n### New\n- A\n### Changes\n- B\n### Fixes\n- [fix] C"
            public, private = pc.split(pc.parse_release_notes(notes), strict=True)
            self.assertEqual(public, {"Features": ["A"], "Improvements": ["B"], "Fixes": ["C"]}, wrapper)
            self.assertEqual(private, [], wrapper)

    def test_unknown_headings_keep_their_subheadings_private(self):
        # "## Secrurity" above "### Fixes" used to publish, which wasn't fail-closed
        for heading in ["## Secrurity", "## Staff only", "## Fixes (staff)", "## 1.2 security",
                        "Secrurity\n===", "<h2>Secrurity</h2>", "<h2>\nSecrurity\n</h2>"]:
            self.assertNoLeak(f"{heading}\n\n### Fixes\n- [fix] Rotate signing credentials")

    def test_tag_counts_before_any_heading(self):
        public, private = pc.split(pc.parse_release_notes("- [fix] Shown\n- Untagged"))
        self.assertEqual((public, private), ({"Fixes": ["Shown"]}, [("uncategorised", "Untagged")]))

    def test_underlined_headings(self):
        for heading in ["Security\n--------", "Security\n===", "Security\nchanges\n---"]:
            notes = f"### Fixes\n- A\n\n{heading}\n- Rotate"
            public, private = pc.split(pc.parse_release_notes(notes), strict=True)
            self.assertEqual(public, {"Fixes": ["A"]}, heading)
            self.assertEqual([text for _, text in private], ["Rotate"], heading)
        # an underline never opens a public section or ends a private one
        for notes in ["### Security\n- A\nfixes\n---\n- Rotate", "## Security\nfoo\n---\n### Fixes\n- Rotate",
                      "### Secrurity\n\nFixes\n---\n- Rotate"]:
            self.assertEqual(pc.split(pc.parse_release_notes(notes), strict=True)[0], {}, notes)
        # a rule after a blank line or a bullet is not an underline
        public, _ = pc.split(pc.parse_release_notes("### Fixes\n- A\n---\n- B\n\n---\n- C"))
        self.assertEqual(public, {"Fixes": ["A", "B", "C"]})

    def test_tagged_sub_bullets_keep_their_own_category(self):
        notes = ("### Features\n- Game list\n  - with icons\n  - [secrurity] Rotate signing credentials\n"
                 "  1. [security] Rotated a key\n"
                 "- [server] Worker\n  - [fix] Restarts cleanly")
        public, private = pc.split(pc.parse_release_notes(notes), strict=True)
        self.assertEqual(public, {"Features": ["Game list with icons"]})
        self.assertEqual(private, [("uncategorised", "Rotate signing credentials"),
                                   ("security", "Rotated a key"), ("server", "Worker"), ("server", "Restarts cleanly")])

    def public_bullets(self, body):
        return pc.split(pc.parse_release_notes(f"### Features\n{body}"), strict=True)[0]

    def test_nothing_under_a_private_bullet_goes_public(self):
        child = "[fix] Rotate signing credentials"
        for body in [
            f"- Parent\n  - [security] P\n    - {child}",
            f"- Parent\n  - [security] P\n    - untagged\n      - [feature] deeper\n        - {child}",
            f"- Parent\n  - [security] P\n    - [feature] a\n    - {child}",
            f"- Parent\n\t- [security] P\n\n\t\t- {child}",
            f"- Parent\n  - [security] P\n\n    Note\n\n    - {child}",
            f"- [security] P\n  ## Fixes\n  - {child}",
            f"1. [security] P\n   - {child}",
            f"- Parent\n  1. [security] P\n     - {child}",
            f"- Parent\n  - [security] P\n    ```\n    x\n    ```\n    - {child}",
        ]:
            self.assertNotIn("Rotate", str(self.public_bullets(body)), body)

    def test_siblings_after_a_private_nested_bullet_resume(self):
        body = ("- Parent\n  - [security] P\n    - [fix] hidden\n  - [fix] Sibling\n"
                "    - [improvement] Grandchild\n\t- [security] Q\n\n\t- [fix] Tabbed\n- Next")
        self.assertEqual(self.public_bullets(body), {
            "Features": ["Parent", "Next"],
            "Improvements": ["Grandchild"],
            "Fixes": ["Sibling", "Tabbed"],
        })

    def assertNoLeak(self, notes):
        public, _ = pc.split(pc.parse_release_notes(notes), strict=True)
        self.assertNotIn("Rotate", str(public), repr(notes))

    def assertNoLeakUnderFeatures(self, *bodies):
        for body in bodies:
            self.assertNoLeak(f"### Features\n{body}")

    def test_second_tags_and_labels_make_private(self):
        secret = "Rotate signing credentials"
        for start in ["[fix] [security]", "[fix] [secrurity]", "[fix][server]", "**[fix]** **[admin]**",
                      "[fix] - [security]", "[[security]]", "\\[security\\]", "&#91;security&#93;",
                      "［security］", "[secu\u200brity]", "\u200b[security]", "<b>[security]</b>",
                      "Security:", "**Server:**", "[fix] HQ:"]:
            self.assertNoLeakUnderFeatures(f"- {start} {secret}")
        for notes in [f"- {secret} [security]", f"- {secret}\n  [secrurity] too",
                      f"- {secret}\n  and more [server]", f"- Internal\n  - [fix] {secret}",
                      f"- **Security**\n  - {secret}", f"- [fix] [security] P\n  - [fix] {secret}"]:
            self.assertNoLeakUnderFeatures(notes)
        public, _ = pc.split([("fix", f"[security] {secret}"), ("fix", f"[secrurity] {secret}")])
        self.assertEqual(public, {})

    def test_tabs_and_mixed_indentation(self):
        child = "- [fix] Rotate signing credentials"
        for indent in ["\t", " \t", "  \t", "\t  ", "\t\t", "    "]:
            self.assertNoLeakUnderFeatures(f"- [security] P\n{indent}{child}",
                                           f"- P\n  - [security] Q\n{indent}\t{child}")

    def test_fences_of_every_shape(self):
        secret = "- [fix] Rotate signing credentials"
        for mark in ["```", "~~~", "`````", "~~~~~~~"]:
            self.assertNoLeakUnderFeatures(
                f"{mark}\n{secret}\n{mark}", f"{mark} sh title\n{secret}\n{mark}",
                f"   {mark}\n{secret}\n   {mark}", f"- a\n\n  {mark}md\n  {secret}\n  {mark}",
                f"{mark}\n{secret}", f"{mark}\n{mark}\u00a0\n{secret}", f"{mark}\n\u00a0{mark}\n{secret}",
                f"\u00a0{mark}\n{mark}\n{secret}\n{mark}",
                f"<div>\n{mark}\n\n{mark}\n### Fixes\n{secret}\n{mark}")

    def test_indented_code_is_private(self):
        secret = "[fix] Rotate signing credentials"
        for body in [f"\n    - {secret}", f"\t- {secret}", f"\n\t- {secret}",
                     f"- A\n\nText\n\n    - {secret}", f"- A\n\n          - {secret}",
                     f"-      x\n\n        - {secret}"]:
            self.assertNoLeakUnderFeatures(body)
        self.assertNoLeak(f"    - {secret}")

    def test_setext_headings_only_make_private(self):
        secret = "- [fix] Rotate signing credentials"
        for heading in ["Secrurity\n===", "Secrurity\n---", "**Secrurity** notes\n---",
                        "- Secrurity\n  ---"]:
            self.assertNoLeakUnderFeatures(f"\n{heading}\n{secret}")
        for heading in ["### Security\nFeatures\n===", "### Secrurity\n\nFixes\n---",
                        "## [Unreleased]\nFixes\n==="]:
            self.assertNoLeak(f"{heading}\n{secret}")

    def test_comments(self):
        secret = "- [fix] Rotate signing credentials"
        for body in [f"<!--\n{secret}", f"<!--\n{secret}\n-->", f"<!--\n\n{secret}",
                     f"  <!-- note\n{secret}", f"- A <!--\n{secret}", f"text <!--\n\n{secret}",
                     f"<!-- x -->{secret}", f"<!--\n--> <!--\n{secret}",
                     f"<!--\n### Security\n-->\n{secret}"]:
            self.assertNoLeakUnderFeatures(body)
        self.assertNoLeak(f"<!--\n{secret}")
        self.assertNoLeak(f"### Security\n<!--\n### Fixes\n-->\n{secret}")
        public, _ = pc.split(pc.parse_release_notes(
            "<!-- generated -->\n\n### Fixes\n<!-- a\nb -->\n- Shown <!-- c -->"), strict=True)
        self.assertEqual(public, {"Fixes": ["Shown"]})

    def test_html(self):
        secret = "- [fix] Rotate signing credentials"
        for body in [f"<pre>\n{secret}\n</pre>", f"<pre>\n\n{secret}", f"- A\n<div>\n{secret}\n</div>",
                     f"<h3>Security</h3>\n\n{secret}", f"- <h3>Security</h3>\n{secret}",
                     f"<h2>Secrurity</h2>\n\n### Fixes\n{secret}", f"<b>Security</b>\n{secret}",
                     f"<details><summary>Security</summary>\n\n{secret}\n</details>"]:
            self.assertNoLeakUnderFeatures(body)
        self.assertNoLeak(f"<div>\n{secret}")
        self.assertNoLeak(f"### <span>Security</span>\n{secret}")

    def test_lines_read_as_headings_only_make_private(self):
        secret = "- [fix] Rotate signing credentials"
        for heading in ["###Security", "####### Security", "    ### Security", "\t### Security",
                        "> ### Security", "- ### Security", "###\u00a0Security", "\u00a0\u00a0### Security",
                        "\u200b### Security", "### Secu\u200brity", "\ufeff\u200b### Security",
                        "＃＃＃ Security", "Security:", "__Security__", "**Security:**", "[Internal]",
                        "Server notes"]:
            self.assertNoLeakUnderFeatures(f"{heading}\n{secret}")
            self.assertNoLeak(f"### Security\n{heading.replace('Security', 'Fixes')}\n{secret}")
        self.assertNoLeak(f"    ## [Unreleased]\n{secret}")

    def test_odd_spaces_in_a_parent_keep_children_private(self):
        child = "\n  - [fix] Rotate signing credentials"
        for parent in ["\u00a0- [security] P", "-\u00a0[security] P", "\u200b- [security] P"]:
            self.assertNoLeakUnderFeatures(parent + child)

    def test_line_endings(self):
        notes = "### Features\n- Shown\n### Security\n- [fix] Rotate signing credentials"
        for end in ["\r\n", "\r"]:
            public, _ = pc.split(pc.parse_release_notes(notes.replace("\n", end)), strict=True)
            self.assertEqual(public, {"Features": ["Shown"]}, repr(end))

    def test_the_real_changelog_still_has_public_notes(self):
        with open(os.path.join(os.path.dirname(__file__), "..", "..", "CHANGELOG.md"),
                  encoding="utf-8") as f:
            section = f.read().split("## [0.3.0-beta.11.4]")[1].split("\n## [")[0]
        public, _ = pc.split(pc.parse_release_notes(section), strict=True)
        self.assertEqual(sorted(public), ["Features", "Fixes", "Improvements"])

    def test_oversized_lines_are_split_not_cut(self):
        words = " ".join(f"word{i}" for i in range(700))
        out = pc.messages("T", {"Fixes": [words, "last"]})
        self.assertGreater(len(out), 2)
        self.assertTrue(all(len(m) <= pc.LIMIT for m in out))
        self.assertEqual(" ".join(out).split(),
                         f"**T** **Fixes** - {words} - last {LINK}".split())
        # nothing to break on: cut mid-word, still losing nothing
        solid = "q" * 4500
        out = pc.messages("", {"Fixes": [solid]})
        self.assertTrue(all(len(m) <= pc.LIMIT for m in out))
        self.assertEqual("".join(out).count("q"), len(solid))

    def test_empty_headings_hidden_and_long_messages_split(self):
        out = pc.messages("T", {"Fixes": ["x" * 900] * 3})
        self.assertEqual(len(out), 2)
        self.assertTrue(all(len(m) <= pc.LIMIT for m in out))
        self.assertNotIn("Features", out[0])
        self.assertEqual(pc.messages("T", {}), [])
        self.assertEqual(pc.messages("T", {"Fixes": []}), [])

    def test_highlight_counts(self):
        def make(features=0, improvements=0, fixes=0):
            counts = {"Features": features, "Improvements": improvements, "Fixes": fixes}
            return {h: [f"{h} {i}" for i in range(n)] for h, n in counts.items() if n}

        for public, shown, plus in [
            (make(), 0, ""),
            (make(fixes=1), 1, ""),
            (make(features=3), 3, ""),
            (make(2, 2, 2), 6, ""),
            (make(fixes=6), 6, ""),
            (make(fixes=7), 6, "Plus 1 more fix"),
            (make(fixes=8), 6, "Plus 2 more fixes"),
            (make(features=7), 6, "Plus 1 more feature"),
            (make(features=8), 6, "Plus 2 more features"),
            (make(improvements=7), 6, "Plus 1 more improvement"),
            (make(6, 1), 6, "Plus 1 more improvement"),
            (make(6, 2, 3), 6, "Plus 2 more improvements and 3 fixes"),
            (make(4, 3, 1), 6, "Plus 1 more improvement and 1 fix"),
            (make(7, 2, 3), 6, "Plus 1 more feature, 2 more improvements and 3 fixes"),
            (make(8, 0, 1), 6, "Plus 2 more features and 1 fix"),
        ]:
            lines = pc.highlight_lines(public)
            self.assertEqual(sum(x.startswith("- ") for x in lines), shown, public)
            self.assertEqual([x for x in lines if x.startswith("Plus ")], [plus] if plus else [])
            if shown:
                self.assertEqual(lines[-1], LINK)
            else:
                self.assertEqual(lines, [])

    def test_highlight_order_and_message(self):
        public = {"Fixes": ["f1", "f2"], "Features": ["a", "b", "c"], "Improvements": ["i1", "i2"]}
        self.assertEqual(pc.messages("T", public), [
            "**T**\n**Features**\n- a\n- b\n- c\n**Improvements**\n- i1\n- i2\n**Fixes**\n- f1\n"
            f"Plus 1 more fix\n{LINK}"])

    def test_nested_bold_keeps_its_markers(self):
        notes = "### Fixes\n- Games:\n  - **Civilization VII** fixed"
        public, _ = pc.split(pc.parse_release_notes(notes), strict=True)
        self.assertEqual(public, {"Fixes": ["Games: **Civilization VII** fixed"]})
        notes = "### Fixes\n- Parent\n  - **Security:** Rotate signing credentials"
        self.assertNotIn("Rotate", str(pc.split(pc.parse_release_notes(notes), strict=True)[0]))

    def test_every_real_changelog_bullet_is_public(self):
        """CHANGELOG.md holds only player notes: nothing under another heading, tag or label."""
        with open(os.path.join(os.path.dirname(__file__), "..", "..", "CHANGELOG.md"),
                  encoding="utf-8") as f:
            sections = f.read().split("\n## [")[1:]
        for section in sections:
            public, _ = pc.split(pc.parse_release_notes("## [" + section))
            # sub-bullets join the one above, so only unindented ones count
            self.assertEqual(sum(map(len, public.values())),
                             sum(x.startswith("- ") for x in section.split("\n")),
                             section.split("\n")[0])


class Post(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.kw = {"state_file": os.path.join(d.name, "state.json"),
                   "private_log": os.path.join(d.name, "private.md"), "warn": lambda m: None}
        self.sent = []

    def send(self, content):
        self.sent.append(content)
        return str(len(self.sent))

    def log(self):
        with open(self.kw["private_log"], encoding="utf-8") as f:
            return f.read()

    def test_retry_neither_reposts_nor_relogs(self):
        items = [("fix", "Pictures show again"), ("server", "Restarted the worker")]
        self.assertEqual(pc.post({"key": "a"}, items, self.send, **self.kw), "posted")
        self.assertEqual(pc.post({"key": "a"}, items, self.send, **self.kw), "already")
        self.assertEqual(len(self.sent), 1)
        self.assertNotIn("worker", self.sent[0])
        self.assertEqual(self.log().count("Restarted the worker"), 1)

    def test_every_part_of_a_long_item_is_sent_once(self):
        text = " ".join(["word"] * 1000) + " the-end"
        for expected in ["posted", "already"]:
            self.assertEqual(pc.post({"key": "long"}, [("fix", text)], self.send, **self.kw), expected)
        self.assertGreater(len(self.sent), 1)
        self.assertTrue(self.sent[-1].endswith(f"the-end\n{LINK}"))
        self.assertEqual(" ".join(self.sent).split().count("word"), 1000)

    def test_private_only_posts_nothing(self):
        self.assertEqual(pc.post({}, [("security", "Patched")], self.send, **self.kw), "nothing")
        self.assertEqual(self.sent, [])
        self.assertIn("Patched", self.log())

    def test_unclear_failure_needs_a_human_and_refusal_does_not(self):
        def refuse(_):
            raise pc.Rejected("no")

        def vanish(_):
            raise pc.Unsure("timeout")

        items = [("fix", "A")]
        with self.assertRaises(pc.Rejected):
            pc.post({"key": "b"}, items, refuse, **self.kw)
        with self.assertRaises(pc.Unsure):
            pc.post({"key": "b"}, items, vanish, **self.kw)
        with self.assertRaises(pc.Unsure):
            pc.post({"key": "b"}, items, self.send, **self.kw)
        self.assertEqual(self.sent, [])
        self.assertEqual(pc.post({"key": "b"}, items, self.send, retry_pending=True, **self.kw), "posted")

    def test_force_and_failed_publish(self):
        items = [("fix", "A"), ("server", "B")]
        published = []

        def fail(_):
            raise RuntimeError("crosspost failed")

        with self.assertRaises(RuntimeError):
            pc.post({"key": "c"}, items, self.send, publish=fail, **self.kw)
        # the retry publishes the recorded message without sending it again
        for _ in range(2):
            self.assertEqual(pc.post({"key": "c"}, items, self.send, publish=published.append, **self.kw), "already")
        self.assertEqual((len(self.sent), published), (1, ["1"]))
        pc.post({"key": "c"}, items, self.send, force=True, **self.kw)
        self.assertEqual(len(self.sent), 2)
        self.assertEqual(self.log().count("- [server] B"), 1)


class Command(unittest.TestCase):
    """main() with a stand-in for the Discord directory."""

    def test_posts_publishes_once_and_hides_the_webhook(self):
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "fl_discord.py"), "w") as f:
                f.write("published = []\n"
                        "def webhook(name): return {'url': 'https://x.invalid/SECRET', 'channel_id': '9'}\n"
                        "def crosspost(channel, message): published.append((channel, message))\n")
            entry = os.path.join(d, "entry.json")
            with open(entry, "w") as f:
                json.dump({"key": "k", "items": [{"category": "fix", "text": "A"}]}, f)
            args = [entry, "--discord-dir", d, "--state", os.path.join(d, "s.json"),
                    "--private-log", os.path.join(d, "p.md")]
            sent, real = [], pc.webhook_sender
            pc.webhook_sender = lambda url: lambda content: sent.append(content) or "1"
            env = os.environ.pop("FRAGLINK_CHANGELOG_WEBHOOK", None)
            out = io.StringIO()
            try:
                with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
                    self.assertEqual(pc.main(args + ["--dry-run"]), 0)
                    self.assertFalse(os.path.exists(os.path.join(d, "s.json")))
                    self.assertEqual((pc.main(args), pc.main(args)), (0, 0))
                self.assertEqual(sys.modules["fl_discord"].published, [("9", "1")])
                self.assertEqual(len(sent), 1)
                self.assertNotIn("SECRET", out.getvalue())
            finally:
                pc.webhook_sender = real
                sys.modules.pop("fl_discord", None)
                if env is not None:
                    os.environ["FRAGLINK_CHANGELOG_WEBHOOK"] = env


class StructuredPrivateMarkers(unittest.TestCase):
    def test_every_line_of_a_structured_item_is_checked(self):
        for private in ["- [security] SECRET", "Server: SECRET", "1. [unknown] SECRET",
                        "### Security", "Internal:", "**Admin**", "### Something else"]:
            with self.subTest(private=private), tempfile.TemporaryDirectory() as d:
                f = os.path.join(d, "entry.json")
                body = chr(10).join(["Wrapped public text", private, "SECRET details"])
                with open(f, "w") as out:
                    json.dump({"items": [
                        {"category": "fix", "text": body},
                        {"category": "feature", "text": chr(10).join(["Friends list", "loads faster"])},
                    ]}, out)
                _, items, strict = pc.load(f)
                public, hidden = pc.split(items, strict, warn=lambda m: None)
                self.assertEqual(public, {"Features": ["Friends list loads faster"]})
                self.assertEqual(len(hidden), 1)
                self.assertIn("SECRET details", hidden[0][1])

    def test_marked_title_is_not_posted(self):
        for title in ["[security] SECRET", "Server: SECRET", "[unknown] SECRET"]:
            with self.subTest(title=title), tempfile.TemporaryDirectory() as d:
                sent = []
                pc.post({"title": title, "key": "k"}, [("fix", "Fixed a crash")],
                        lambda m: sent.append(m) or "1",
                        state_file=os.path.join(d, "s.json"),
                        private_log=os.path.join(d, "p.md"), warn=lambda m: None)
                self.assertTrue(sent)
                self.assertNotIn("SECRET", str(sent))
                self.assertEqual(pc.public_title({"title": "Fraglink website"}), "Fraglink website")


if __name__ == "__main__":
    unittest.main()
