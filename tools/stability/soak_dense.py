"""在隔离桌面补采短阶段，只有真实执行的 C/D 操作才计入。"""
import argparse
import json
import os
from pathlib import Path
import re
import time

import psutil
import native
from soak_probe import WindowsProcessProbe, build_markdown_report


class DenseProbe(WindowsProcessProbe):
    # 高频补测只读目标 PID 的线程数，避免每个样本迭代全系统线程。
    def _query_thread_count(self):
        try:
            return psutil.Process(self.pid).num_threads()
        except psutil.Error:
            return None


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("exe", type=Path)
    cli.add_argument("output", type=Path)
    cli.add_argument("commit")
    args = cli.parse_args()
    exe = args.exe.resolve()
    case, = [n for n in native.registered(exe, []) if n.endswith("::multi_phase_resource_soak_live")]
    args.output.mkdir(parents=True, exist_ok=False)
    # 适配高速设备，缩短 C、D 采样间隔，H 另留 20 秒观察回落。
    for key, value in dict(IDLE_MS=1500, WINDOW_ITERS=3, SURFACE_ITERS=2000,
                           RESIZE_ITERS=800, SETTLE_MS=20000).items():
        os.environ["MACDOCK_SOAK_" + key] = str(value)
    samples = []
    trace = ""

    def observe(wait, process, pid, timeout, path):
        nonlocal trace
        until = time.monotonic() + timeout / 1000
        probe = DenseProbe(pid, exe, allow_libtest=True)
        try:
            with (args.output / "samples.jsonl").open("x", encoding="utf8") as out:
                while time.monotonic() < until:
                    status = wait(process, 20 if not samples or samples[-1]["phase"] != "H" else 250)
                    trace = Path(path).read_text(encoding="utf8", errors="replace")
                    if status != 258:
                        return status
                    phases = re.findall(r"SOAK_PHASE,([A-H]),(start|end)", trace)
                    if not phases or phases[-1][1] == "end":
                        continue
                    row = probe.read(phases[-1][0])
                    if row:
                        samples.append(row)
                        print(json.dumps(row), file=out, flush=True)
            return 258
        finally:
            probe.close()

    if native.isolate.run(exe, case, argparse.Namespace(observe=observe, host_memory=False)):
        raise RuntimeError("isolated fixture failed")
    (args.output / "fixture.log").write_text(trace, encoding="utf8")
    report = build_markdown_report(samples, commit=args.commit, condition="C/D 20ms 间隔目标，H 250ms 隔离短测", settle_seconds=10)
    (args.output / "report.md").write_text(report, encoding="utf8")
    if "thumbs_ok=2000" not in trace or "SOAK_PHASE,D,end" not in trace:
        raise RuntimeError("incomplete preview or restore work")
    for phase in "CD":
        rows = [r for r in samples if r["phase"] == phase]
        if len(rows) < 20:
            raise RuntimeError(f"{phase} only {len(rows)} samples")


if __name__ == "__main__":
    main()
