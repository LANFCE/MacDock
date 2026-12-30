import json
from pathlib import Path
import tempfile
import unittest
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import daily


class DailyTest(unittest.TestCase):
    def test_segment_on_gap_and_pid_reuse(self):
        rows = [dict(t=t, pid=7, instance=i, handles=100) for t,i in
                [(0,"a"), (15,"a"), (60,"a"), (75,"b"), (90,"b")]]
        self.assertEqual([len(s) for s in daily.groups(rows, 15)], [2, 1, 2])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for row in rows:
                daily.append(root / "samples.jsonl", row)
            daily.report(root, {"start": 0, "revision":"test", "interval":15}, 100, "测试")
            self.assertEqual(json.loads((root/"summary.json").read_text(encoding="utf-8-sig"))["valid_seconds"], 30)

    def test_no_samples(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            daily.report(root, {"start": 0, "revision":"test", "interval":15}, 100, "测试")
            self.assertIn("0 个样本", (root/"报告.md").read_text(encoding="utf-8-sig"))
