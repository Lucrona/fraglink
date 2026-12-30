"""Offline tests for scripts/release_notes.py."""

import contextlib
import io
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import release_notes as rn  # noqa: E402

LOG = """# Changelog

## [Unreleased]

### Features
- Not out yet

## [1.2.0] - 2026-12-30

Internal intro SECRET.

### Features
- Friends can see the track you play
- HQ admin sessions SECRET
### Changed
- Faster game list
  on small screens
### Server
- SECRET migration
#### Fixes
- SECRET under server
### Fixes
- Pictures show again
- [security] SECRET key
- Fixed SECRET from PR #12
### Staff only
- SECRET

## [1.1.0] - 2026-12-01

### Internal
- SECRET only
"""


class ReleaseNotes(unittest.TestCase):
    def test_only_the_player_notes_of_that_version(self):
        self.assertEqual(rn.release_body(LOG, "1.2.0"), (
            "### Features\n- Friends can see the track you play\n\n"
            "### Improvements\n- Faster game list on small screens\n\n"
            "### Fixes\n- Pictures show again"))

    def test_nothing_public(self):
        self.assertEqual(rn.release_body(LOG, "1.1.0"), "")

    def test_missing_partial_or_repeated_version(self):
        for text, version in [(LOG, "1.2"), (LOG, "9.9.9"), (LOG + "\n## [1.2.0]\n", "1.2.0")]:
            with self.assertRaises(ValueError):
                rn.release_body(text, version)

    def test_refuses_a_section_inside_something_left_open(self):
        for opener in ["<!--", "```", "~~~", "<pre>"]:
            text = f"# C\n\n{opener}\n## [1.0.0]\n### Features\n- SECRET\n"
            with self.assertRaises(ValueError, msg=opener):
                rn.release_body(text, "1.0.0")

    def test_command_prints_or_fails(self):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            self.assertEqual(rn.main(["v0.3.0-beta.11.4"]), 0)
            self.assertEqual(rn.main(["9.9.9"]), 2)
        self.assertTrue(out.getvalue().startswith("### Features\n- "))


if __name__ == "__main__":
    unittest.main()
