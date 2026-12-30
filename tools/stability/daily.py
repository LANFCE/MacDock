"""Offline Windows day run. Use pythonw -B daily.py run DIRECTORY EXE REVISION."""
import csv
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import sys
import time
import traceback

import psutil

from daily_gpu import Gpu
from soak_probe import WindowsProcessProbe


def stamp(t):
    return dt.datetime.fromtimestamp(t).astimezone().isoformat(timespec="seconds")


def write(path, text):
    tmp = path.with_suffix(path.suffix + f".{os.getpid()}.tmp")
    tmp.write_text(text, encoding="utf-8-sig")
    tmp.replace(path)


def append(path, record):
    with path.open("a", encoding="utf8") as f:
        print(json.dumps(record, ensure_ascii=False), file=f)


def load(path):
    if not path.exists():
        return []
    rows = []
    for line in path.read_text(encoding="utf8").splitlines():
        try:
            rows.append(json.loads(line))
        except json.JSONDecodeError:
            continue  # 掉电时最后一行可能不完整。
    return rows


def groups(rows, interval):
    segments = []
    for r in rows:
        if not r.get("pid"):
            continue
        if (not segments or r["instance"] != segments[-1][-1]["instance"]
                or not 0 < r["t"] - segments[-1][-1]["t"] <= interval * 2):
            segments.append([])
        segments[-1].append(r)
    return segments


METRICS = {
    "handles": "句柄", "gdi": "GDI", "user": "USER", "threads": "线程",
    "private": "私有内存 MiB", "rss": "工作集 MiB", "cpu_pct_one_core": "CPU 单核 %",
    "dedicated": "独显内存 MiB", "shared": "共享显存 MiB", "busy_engine": "最忙 GPU 引擎 %",
}


def report(root, info, end, reason):
    rows = load(root / "samples.jsonl")
    events = sorted(load(root / "events.jsonl"), key=lambda x: x["t"])
    parts = groups(rows, info["interval"])
    valid = sum(p[-1]["t"] - p[0]["t"] for p in parts)
    summary = dict(info, end=end, reason=reason, valid_seconds=round(valid, 1),
                   samples=len(rows), segments=len(parts), events=len(events))
    write(root / "summary.json", json.dumps(summary, indent=2, ensure_ascii=False))
    lines = ["# MacDock 日用监测", "", f"{stamp(info['start'])} 至 {stamp(end)} · {reason}",
             f"版本 {info['revision']} · {len(rows)} 个样本 · 有效连续采样约 {valid/3600:.2f} 小时",
             f"未覆盖约 {max(0, end-info['start']-valid)/60:.1f} 分钟（含休眠、退出或采样中断）",
             "按进程和采样缺口分段。每小时变化剔除前五分钟预热，有效跨度不足半小时不外推。",
             "单段净增长不等于泄漏。GPU 无计数器时留空。", ""]
    with (root / "samples.csv").open("w", encoding="utf-8-sig", newline="") as f:
        fields = ["local", "t", "pid", "instance", *METRICS]
        w = csv.DictWriter(f, fields, extrasaction="ignore")
        w.writeheader()
        for r in rows:
            w.writerow(dict(r, local=stamp(r["t"])))
    for p in parts:
        lines += [f"## PID {p[0]['pid']} · {stamp(p[0]['t'])} – {stamp(p[-1]['t'])}",
                  "|指标|起始|峰值|峰值时间|结束|每小时净变化|", "|---|---:|---:|---|---:|---:|"]
        for k, label in METRICS.items():
            scale = 1048576 if k in ("rss", "private", "dedicated", "shared") else 1
            data = [(x["t"], x[k] / scale) for x in p if x.get(k) is not None]
            if not data:
                continue
            t, peak = max(data, key=lambda a: a[1])
            warm = [(a,b) for a,b in data if a >= p[0]["t"] + 300]
            hourly = "—"
            if warm and warm[-1][0] - warm[0][0] >= 1800 and "%" not in label:
                hourly = f"{(warm[-1][1]-warm[0][1])*3600/(warm[-1][0]-warm[0][0]):+.2f}"
            lines.append(f"|{label}|{data[0][1]:.2f}|{peak:.2f}|{stamp(t)}|{data[-1][1]:.2f}|{hourly}|")
        lines.append("")
    lines += ["## 事件及卡顿标记", ""]
    for event in events:
        t = event["t"]
        lines.append(f"- {stamp(t)} {event['kind']}")
        if event["kind"] == "手动标记卡顿":
            near = [r for r in rows if t-300 <= r["t"] <= t+120]
            for p in groups(near, info["interval"]):
                lines.append(f"  - PID {p[0]['pid']} 前5分钟至后2分钟共 {len(p)} 点，"
                             f"句柄峰值 {max(r['handles'] for r in p)}，"
                             f"私有内存峰值 {max(r['private'] for r in p)/1048576:.1f} MiB")
    write(root / "报告.md", "\n".join(lines) + "\n")


def locate(exe):
    for p in psutil.process_iter(["name"]):
        if (p.info["name"] or "").lower() != "macdock.exe":
            continue
        try:
            if Path(p.exe()) == exe:
                return p
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            continue
    return None


def run(root, exe, revision, duration=86400, interval=15):
    root.mkdir(exist_ok=True)
    start = time.time()
    info = dict(start=start, deadline=start+duration, revision=revision, interval=interval,
                sha256=hashlib.sha256(exe.read_bytes()).hexdigest(), monitor=os.getpid())
    with (root / "run.json").open("x", encoding="utf8") as file:
        json.dump(info, file)
    gpu = Gpu()
    probe = None
    instance = ""
    previous = None
    next_gpu = burst = count = 0
    reason = "到时自动结束"

    def event(kind):
        append(root / "events.jsonl", dict(t=time.time(), kind=kind))

    try:
        while time.time() < info["deadline"]:
            now = time.time()
            if (root / "STOP").exists():
                reason = "手动结束"
                break
            if previous and now - previous > interval * 2:
                event(f"采样间隔 {now-previous:.0f} 秒，可能休眠或暂停")
            previous = now
            if (root / "MARK").exists():
                (root / "MARK").unlink(missing_ok=True)
                burst = now + 120
            try:
                if probe is None:
                    p = locate(exe)
                    if p:
                        instance = f"{p.pid}@{stamp(p.create_time())}"
                        probe = WindowsProcessProbe(p.pid, exe, allow_daily=True)
                        event(f"接入 {instance}")
                row = probe.read("daily") if probe else None
                if row:
                    row.pop("exe", None)
                    row["instance"] = instance
                    if now >= next_gpu:
                        row.update(gpu.read(probe.pid))
                        next_gpu = now + 60
                    append(root / "samples.jsonl", row)
                    count += 1
                elif probe:
                    event(f"进程退出 {instance}")
                    probe.close()
                    probe = None
                    next_gpu = 0
            except (OSError, psutil.Error, ValueError) as error:
                event(f"采样异常 {type(error).__name__}")
                if probe:
                    probe.close()
                    probe = None
            status = f"{instance} 正在监测" if probe else "等待同路径 MacDock 启动"
            write(root / "状态.txt", f"{status}\n更新 {stamp(now)}\n预计结束 {stamp(info['deadline'])}\n已记录 {count} 点\n")
            wake = min(info["deadline"], now + (min(3, interval) if now < burst else interval))
            while (delay := wake-time.time()) > 0 and not any((root / n).exists() for n in ("MARK","STOP")):
                time.sleep(min(2, delay))
    except Exception:
        reason = "异常结束，见 error.log"
        raise
    finally:
        if probe:
            probe.close()
        gpu.close()
        end = min(info["deadline"], time.time())
        event(reason)
        report(root, info, end, reason)
        write(root / "状态.txt", f"{reason} · {count} 点\n报告保存在 {root}\n")


def main():
    action, folder, *args = sys.argv[1:]
    root = Path(folder).resolve()
    if action == "run":
        run(root, Path(args[0]).resolve(), args[1])
    elif action == "report":
        report(root, json.loads((root / "run.json").read_text()), time.time(), "手动汇总")
    elif action in ("stop", "mark") and not (root / "summary.json").exists():
        if action == "mark":
            append(root / "events.jsonl", dict(t=time.time(), kind="手动标记卡顿"))
        (root / action.upper()).touch()


if __name__ == "__main__":
    try:
        main()
    except Exception:
        (Path(sys.argv[2]) / "error.log").write_text(traceback.format_exc(), encoding="utf8")
        raise
