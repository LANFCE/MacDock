"""Discovery must fail closed if a move drops or duplicates a native test."""
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import native


class TestNative(unittest.TestCase):
    def test_names_follow_directory_moves(self):
        tests = ["new::nested::" + name for name in native.GROUPS["dock"]]
        self.assertEqual(native.select(tests, ["dock", "dock"]), tests)

    def test_missing_or_ambiguous_fails(self):
        with self.assertRaises(ValueError):
            native.select([], ["dock"])
        with self.assertRaises(ValueError):
            native.select(["old::apps_context_live", "new::apps_context_live"], ["app-menu"])

    def test_names_are_unique_across_the_groups(self):
        tests = [name for group in native.GROUPS.values() for name in group]
        self.assertEqual(len(tests), len(set(tests)))
        self.assertEqual(native.select(tests, list(native.GROUPS)), tests)

    def test_new_isolated_safety_groups_resolve_uniquely(self):
        for group, expected in [
            ("widget-safety", (
                "widget_context_menu_and_drag_reject_external_layout_changes",
                "widget_editor_rejects_external_layout_replacement",
                "hidden_widget_primary_handoff_live",
                "stack_drag_after_rotation_live",
            )),
            ("tray-accounting", ("native_tray_pixels_live",)),
            ("settings-layout", ("stage_preview_switch_fits_with_the_widget_editor",)),
        ]:
            self.assertEqual(native.GROUPS[group], expected)
            qualified = ["mod::" + name for name in expected]
            self.assertEqual(native.select(qualified, [group]), qualified)

    def test_gui_and_old_pointer_fixture_are_never_started(self):
        with tempfile.TemporaryDirectory() as folder, patch("native.subprocess.run") as run:
            exe = Path(folder, "test.exe")
            for content in [b"wrong", b"MZ", b"MZtest-threads ime_native_anchor_live"]:
                exe.write_bytes(content)
                with self.assertRaises(ValueError):
                    native.registered(exe, ["app-menu"])
            run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
