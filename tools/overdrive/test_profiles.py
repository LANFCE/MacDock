"""Regression checks for local snapshots. No Git history, compiler or desktop required."""
import unittest
from unittest.mock import patch

import profile_build
import profile_flow
from profile_source import ROOT, STAGE, replace_code, snapshot


def read(path):
    return (ROOT / path).read_text(encoding="utf8")


class SnapshotTest(unittest.TestCase):
    def test_whitespace_and_trailing_commas(self):
        text = "let sample = self\n    .call(\n        x,\n        y,\n    );"
        anchor = "self.call(x,y)"
        self.assertEqual(replace_code(text, anchor, "probe()"), "let sample = probe();")
        self.assertEqual(replace_code(text, anchor, lambda hit: hit), text)

    def test_refuse_ambiguous_or_missing_cut_points(self):
        for text in ("run();run();", "rerun();", "run_more();"):
            with self.subTest(text=text), self.assertRaises(ValueError):
                replace_code(text, "run()", "probe()")

        with self.assertRaises(ValueError):
            replace_code("letrows = 0;", "let rows =", "test")

    def test_reject_paths_before_exporting(self):
        with patch("profile_source.subprocess.check_output") as git:
            for invalid in ("", "../escape", "two words", "D:/outside", r"other\file", "--help"):
                with self.subTest(name=invalid), self.assertRaises(ValueError):
                    snapshot(invalid, None, None)
            git.assert_not_called()

    def test_arc_and_pose_fixtures_use_partitioned_sources(self):
        arc = profile_build.build_snapshot(read)
        poses = profile_build.build_snapshot(read, poses=True)
        self.assertIn("fn native_profile()", arc[STAGE + "overdrive.rs"])
        self.assertIn("fn od_remap_hover", arc[STAGE + "layout.rs"])
        self.assertEqual(arc[STAGE + "paint.rs"].count("OD_LAST.set"), 1)
        self.assertIn("fn native_trace()", poses[STAGE + "overdrive.rs"])
        self.assertIn("row_opacity(&rail, i, id)", poses[STAGE + "overdrive.rs"])
        self.assertIn("OD_POSE_CLOCK.get()", poses[STAGE + "paint.rs"])
        self.assertNotIn("OD_REMAP", poses[STAGE + "mod.rs"])
        for probe in (arc, poses):
            self.assertIn("!rail.sidebar_dirty && rail.painted.is_some_and", probe[STAGE + "overdrive.rs"])

    def test_flow_with_and_without_synthetic_display(self):
        for dpi in (False, True):
            with self.subTest(dpi=dpi):
                flow = profile_flow.build_snapshot(read, dpi=dpi)
                self.assertEqual(flow[STAGE + "paint.rs"].count("OD_FLOW.set"), 1)
                self.assertIn("OD_CARD.set(info)", flow[STAGE + "card.rs"])
                replay = flow[STAGE + "overdrive/flow.rs"]
                self.assertIn("OD_FLOW.get()", replay)
                self.assertIn("!rail.sidebar_dirty && rail.painted.is_some_and", replay)
                self.assertEqual("OD_DISPLAY" in replay, dpi)


if __name__ == "__main__":
    unittest.main()
