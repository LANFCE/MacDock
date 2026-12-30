"""只用内存夹具检查 V2 范围与调查表约定，不依赖工作台、账号或网络。"""

import json
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import control_center as cc


def fixture():
    files = {
        "AGENTS.md": "",
        "src/config/AGENTS.md": "",
        "src/dock/AGENTS.md": "",
        "src/config.rs": "",
        "src/config/storage.rs": "",
        "src/dock/mod.rs": "",
        "src/dock/events.rs": "",
        cc.MAP: json.dumps({
            "src/dock.rs": ["src/dock/mod.rs", "src/dock/events.rs"],
            "src/config.rs": ["src/config.rs", "src/config/storage.rs"],
        }),
        "docs/issues.md": (
            "|编号|级别|影响|原因|状态|\n|---|---|---|---|---|\n"
            f"|[#9]({cc.PROJECT}/issues/9)|P2|候选框|坐标偏移|待实测|\n"
        ),
        "docs/pr-review.md": (
            "| PR、作者与头提交 | 范围 | 结论 | 冲突 |\n|---|---|---|---|\n"
            f"| [#12]({cc.PROJECT}/pull/12) contributor abc1234 | [#9]({cc.PROJECT}/issues/9) | 已有 | apps.rs |\n"
            "\n| 旧文件 | PR |\n|---|---|\n| apps.rs | #12 |"
        ),
    }
    return SimpleNamespace(sha="a" * 40, files=files, read=files.__getitem__)


class TestControlCenter(unittest.TestCase):
    def test_pinned_git_blobs_ignore_links_and_worktree(self):
        sha = "a" * 40
        tree = b"100644 blob abc\tREADME.md\0" + b"120000 blob def\tlink\0"
        with patch.object(cc, "git", side_effect=[sha.encode(), tree, b"pinned"]) as run:
            head = cc.Head()
            self.assertEqual(head.read("README.md"), "pinned")
            with self.assertRaises(ValueError):
                head.read("link")
            self.assertEqual(run.call_args_list[1].args, ("ls-tree", "-rz", sha))
            run.assert_called_with("cat-file", "blob", "abc")

    def test_old_and_new_ranges_remain_distinct(self):
        current = ["src/dock/events.rs", "src/config.rs"]
        result = cc.scope(fixture(), ["src/dock.rs", "src/config.rs"], current)
        self.assertEqual(result["old_candidates"]["src/dock.rs"][0], "src/dock/mod.rs")
        self.assertEqual(result["current"], current)
        self.assertEqual(result["possible_overlap"], sorted(current))
        self.assertEqual(result["current_rules"], ["AGENTS.md", "src/dock/AGENTS.md"])
        self.assertIn("src/config/AGENTS.md", result["candidate_rules"])

    def test_reject_unknown_moved_and_ambiguous_current_paths(self):
        for name in ("src/Config.rs", "src/*.rs", "src/dock.rs", "src/../config.rs",
                     r"src\config.rs", "/src/config.rs", "x:y", ""):
            with self.subTest(name=name), self.assertRaises(ValueError):
                cc.scope(fixture(), [], [name])
        with self.assertRaises(ValueError):
            cc.scope(fixture(), ["src/unknown.rs"], [])
        with self.assertRaises(ValueError):
            cc.scope(fixture(), [], ["src/config.rs"] * 2)

    def test_stale_or_duplicate_mappings_fail(self):
        for text in ('{"old":[]}', '{"old":["missing"]}', '{"old":"src/config.rs"}',
                     '{"old":["src/config.rs"],"old":["src/config.rs"]}',
                     '{"old":["src/config.rs","src/config.rs"]}'):
            head = fixture()
            head.files[cc.MAP] = text
            with self.subTest(text=text), self.assertRaises(ValueError):
                cc.scope(head, [], [])

    def test_issue_and_pr_keep_distinct_ids_and_evidence(self):
        lines = [line for line in cc.report(fixture()).splitlines() if line.startswith("|[#")]
        self.assertEqual([line.count("|") for line in lines], [5, 6])
        self.assertIn("[#9 候选框]", lines[0])
        self.assertIn("P2 · 待实测", lines[0])
        self.assertIn("docs/issues.md#L3", lines[0])
        self.assertIn("[#12 contributor abc1234]", lines[1])
        self.assertIn("#9 · 已有", lines[1])
        self.assertIn("General 冲突 apps.rs", lines[1])

    def test_nested_links_keep_issue_number_and_reject_mismatches(self):
        link = f"[#10 第 8 项]({cc.PROJECT}/issues/10)"
        self.assertEqual(cc.references(link), "#10 第 8 项")
        for bad in (link.replace("/10)", "/11)"), link.replace("/10)", "/1)"),
                    link.replace("Yuniuy", "Other")):
            with self.assertRaises(ValueError):
                cc.references(bad)

    def test_reject_changed_layout_wrong_repo_and_duplicate_ids(self):
        head = fixture()
        text = head.read("docs/issues.md")
        row = text.splitlines()[-1]
        for bad in (text.replace("P2|", "P2|新增列|"), text.replace("/9)", "/8)"),
                    text.replace("Yuniuy", "Other"), text + row, text + "\n" + row,
                    text.replace("issues/", "pull/"), text.replace("P2", "P9")):
            head.files["docs/issues.md"] = bad
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                cc.report(head)


if __name__ == "__main__":
    unittest.main()
