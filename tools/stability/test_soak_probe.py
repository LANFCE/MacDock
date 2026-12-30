"""tools/stability/soak_probe.py 的纯逻辑单元测试（不启动目标进程）。"""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import soak_probe  # noqa: E402


def _row(
    t: float,
    phase: str,
    *,
    handles: int = 400,
    gdi: int = 20,
    user: int = 18,
    threads: int = 12,
    private_mb: float = 80.0,
    rss_mb: float = 95.0,
    gpu: float | None = None,
    types: dict[str, int] | None = None,
) -> dict:
    return {
        "t": t,
        "pid": 4242,
        "phase": phase,
        "exe": r"D:\MacDock-Preview-V2\YearEnd\target-wt-a\release\macdock.exe",
        "handles": handles,
        "gdi": gdi,
        "user": user,
        "threads": threads,
        "private": int(private_mb * 1024 * 1024),
        "rss": int(rss_mb * 1024 * 1024),
        "cpu": 1.0 + t * 0.01,
        "cpu_delta": 0.02,
        "cpu_pct_one_core": 1.0,
        "gpu_util_pct": gpu,
        "types": types or {"28": handles - 50, "42": 50},
    }


class TestSoakProbe(unittest.TestCase):
    def test_validate_target_exe_blocks_daily_and_mismatch(self) -> None:
        daily = r"D:\MacDock-Preview-V2\macdock.exe"
        isolated = r"D:\MacDock-Preview-V2\YearEnd\target-wt-a\release\macdock.exe"

        with self.assertRaises(ValueError):
            soak_probe.validate_target_exe(daily, daily)
        with self.assertRaises(ValueError):
            soak_probe.validate_target_exe(isolated, daily)
        with self.assertRaises(ValueError):
            soak_probe.validate_target_exe(
                r"D:\MacDock-Preview-V2\YearEnd\target-wt-a\release\other.exe",
                r"D:\MacDock-Preview-V2\YearEnd\target-wt-a\release\other.exe",
            )
        # 隔离测试路径应正常通过
        soak_probe.validate_target_exe(isolated, isolated)
        # 额外禁止路径生效
        with self.assertRaises(ValueError):
            soak_probe.validate_target_exe(isolated, isolated, forbidden_paths=[isolated])

        # --allow-libtest 允许本地 macdock-*.exe，但永久拒绝日用 macdock.exe
        libtest = r"D:\MacDock-Preview-V2\YearEnd\target-wt-a\debug\deps\macdock-0123abcd.exe"
        with self.assertRaises(ValueError):
            soak_probe.validate_target_exe(libtest, libtest)
        soak_probe.validate_target_exe(libtest, libtest, allow_libtest=True)
        with self.assertRaises(ValueError):
            soak_probe.validate_target_exe(daily, daily, allow_libtest=True)
        with self.assertRaises(ValueError):
            soak_probe.validate_target_exe(daily, daily, allow_libtest=True, allow_daily=True)
        with self.assertRaises(ValueError):
            soak_probe.validate_target_exe(
                r"D:\MacDock-Preview-V2\YearEnd\target-wt-a\debug\deps\other-0123abcd.exe",
                r"D:\MacDock-Preview-V2\YearEnd\target-wt-a\debug\deps\other-0123abcd.exe",
                allow_libtest=True,
            )

    def test_gpu_typeperf_output_handles_non_utf8_bytes(self) -> None:
        from unittest import mock

        # 模拟中文 Windows GBK 字节（含 0xd5）的 typeperf 输出
        gbk_stdout = (
            b'"(PDH-CSV 4.0)","\\\\HOST\\GPU Engine(pid_4242_eng_0)\\\xd5\xfd\xb3\xa3"\r\n'
            b'"12/29/2026 12:00:00.000","1.25","2.50"\r\n'
        )
        fake_proc = mock.Mock(returncode=0, stdout=gbk_stdout)
        with mock.patch.object(soak_probe.subprocess, "run", return_value=fake_proc) as mocked:
            val = soak_probe._read_gpu_util_pct(4242)
            self.assertEqual(val, 3.75)
            self.assertFalse(mocked.call_args.kwargs.get("text", True))

        bad_proc = mock.Mock(returncode=0, stdout=b"\xd5\xff\xfe")
        with mock.patch.object(soak_probe.subprocess, "run", return_value=bad_proc):
            self.assertIsNone(soak_probe._read_gpu_util_pct(4242))

        none_proc = mock.Mock(returncode=0, stdout=None)
        with mock.patch.object(soak_probe.subprocess, "run", return_value=none_proc):
            self.assertIsNone(soak_probe._read_gpu_util_pct(4242))

    def test_summarize_and_phase_grouping(self) -> None:
        rows = [
            _row(0, "A", handles=400, private_mb=80),
            _row(10, "A", handles=410, private_mb=82),
            _row(20, "C", handles=600, private_mb=150),
            _row(30, "C", handles=520, private_mb=120),
        ]
        grouped = soak_probe.group_phases(rows)
        self.assertEqual([name for name, _ in grouped], ["A", "C"])
        c_stats = soak_probe.summarize_phase(grouped[1][1], "handles")
        self.assertEqual(c_stats, {"start": 600.0, "peak": 600.0, "end": 520.0, "delta": -80.0})

    def test_monotonic_rising_detection(self) -> None:
        rising = [
            _row(i * 10, "G", handles=400 + i * 30, private_mb=80 + i * 10)
            for i in range(6)
        ]
        self.assertTrue(soak_probe.is_monotonic_rising(rising, "handles", min_delta=50))
        self.assertTrue(soak_probe.is_monotonic_rising(rising, "private", min_delta=20 * 1024 * 1024))

        settled = [
            _row(0, "H", handles=900, private_mb=200),
            _row(30, "H", handles=700, private_mb=150),
            _row(60, "H", handles=450, private_mb=95),
            _row(120, "H", handles=430, private_mb=90),
            _row(150, "H", handles=432, private_mb=91),
        ]
        self.assertFalse(soak_probe.is_monotonic_rising(settled, "handles", min_delta=50))
        self.assertFalse(soak_probe.is_monotonic_rising(settled, "private", min_delta=20 * 1024 * 1024))

    def test_early_step_is_reported_separately(self):
        rows = [_row(i, "C", handles=h) for i,h in enumerate([328,348,398]+[428]*87)]
        self.assertIn("复核阶跃", soak_probe.trend_label(rows, "handles", 20))
        self.assertEqual(soak_probe.trend_label(rows[:1], "handles", 20), "样本不足")

    def test_warmup_jump_and_sparse_windows(self):
        rows = [_row(0, "A", handles=20)] + [_row(i, "B") for i in range(1, 8)]
        rows += [_row(8, "C"), _row(9, "D")]
        report = soak_probe.build_markdown_report(rows)
        self.assertIn("句柄总数持续单调上升：否", report)
        self.assertEqual(report.count("样本不足 | 样本不足"), 3)
        for i, row in enumerate(rows):
            row["handles"] = 400 + 20 * i
        self.assertIn("疑似泄漏", soak_probe.build_markdown_report(rows))
        self.assertIn("无法判定", soak_probe.build_markdown_report(rows[:2]))

    def test_plateau_calculation_and_insufficient_window(self) -> None:
        short = [_row(0, "H", handles=500), _row(60, "H", handles=420)]
        self.assertIsNone(soak_probe.compute_plateau(short, "handles", settle_seconds=120.0))

        full = [
            _row(100, "H", handles=800, private_mb=180),
            _row(160, "H", handles=520, private_mb=120),
            _row(220, "H", handles=430, private_mb=92),
            _row(250, "H", handles=434, private_mb=94),
        ]
        self.assertAlmostEqual(
            soak_probe.compute_plateau(full, "handles", settle_seconds=120.0) or 0.0,
            432.0,
            places=2,
        )

    def test_markdown_report_keeps_null_gpu_and_records_metadata(self) -> None:
        rows = [
            _row(0, "A", handles=400, gpu=None, types={"28": 300, "42": 100}),
            _row(20, "B", handles=460, gpu=None, types={"28": 350, "42": 110}),
            _row(40, "H", handles=410, gpu=None, types={"28": 305, "42": 105}),
            _row(170, "H", handles=405, gpu=None, types={"28": 302, "42": 103}),
        ]
        md = soak_probe.build_markdown_report(
            rows,
            version="v3-test",
            commit="d011f7d",
            condition="单元测试构造样本",
            settle_seconds=120.0,
        )
        self.assertIn("v3-test", md)
        self.assertIn("d011f7d", md)
        self.assertIn("不可用（显式记录为 null，未编造）", md)
        self.assertIn("句柄平台值：405.0", md)
        self.assertIn("| 28 | 300 | 302 | +2 |", md)

        with tempfile.TemporaryDirectory() as tmp:
            jpath = Path(tmp) / "s.jsonl"
            mpath = Path(tmp) / "r.md"
            jpath.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            rc = soak_probe.main(
                ["report", "--input", str(jpath), "--output", str(mpath), "--commit", "d011f7d"]
            )
            self.assertEqual(rc, 0)
            self.assertTrue(mpath.exists())
            self.assertIn("句柄平台值：405.0", mpath.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
