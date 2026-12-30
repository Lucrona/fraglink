"""Offline tests: python3 -m unittest discover -s scripts/discord"""

import contextlib
import io
import json
import os
import sys
import tempfile
import unittest

import post_changelog as pc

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

    def test_empty_headings_hidden_and_long_messages_split(self):
        out = pc.messages("T", {"Fixes": ["x" * 900] * 3})
        self.assertEqual(len(out), 2)
        self.assertTrue(all(len(m) <= pc.LIMIT for m in out))
        self.assertNotIn("Features", out[0])
        self.assertEqual(pc.messages("T", {}), [])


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


if __name__ == "__main__":
    unittest.main()
