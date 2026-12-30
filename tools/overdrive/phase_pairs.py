"""Summarize matched groups of four tests in the pinned arc profiler."""
import argparse
import csv
from pathlib import Path
import re
from statistics import median

from profile_report import parse, quantile

# Each mode occupies each position once. Every ordered pair of different
# modes occurs once within these four groups, excluding group boundaries.
ROWS = ["ABDC", "BCAD", "CDBA", "DACB"]
ORDERS = ["".join(order[i:] + order[:i])
          for order in (ROWS, ROWS[::-1]) for i in range(4)]


def analyze(folder):
    rows, envs = [], set()
    for run, order in enumerate(ORDERS, 1):
        log = (folder / f"{run}-{order}.log").read_text(encoding="utf-8-sig")
        env = re.findall(r"OD_ENV w=(\d+) h=(\d+) scale=([\d.]+) projected=(\d+)", log)
        if len(env) != 1 or env[0][-1] != "5":
            raise ValueError(f"Missing projection in run {run}")
        envs.add(env[0])
        samples = parse(log)
        if len(samples) != 1600:
            raise ValueError(f"Expected 1600 frames in run {run}")
        for block, mode in enumerate(order):
            group = samples[block * 100:(block+1) * 100]
            if any((r["block"], r["mode"], r["frame"]) != (block, mode, j)
                   for j, r in enumerate(group, 20)):
                raise ValueError("Unexpected block or repeated frame")
            if block % 4 == 0:
                poses = {}
            poses[mode] = [tuple(r[k] for k in ("slot","x","y","w","h")) for r in group]
            if block % 4 == 3 and poses["B"] != poses["C"]:
                raise ValueError("Unmatched B/C card geometry")
            wall = [r["wall"] for r in group]
            if any(r["remap"] < 0 or r["wall"] < r["remap"] for r in group):
                raise ValueError("Inconsistent remap measurement")
            without = [r["wall"] - r["remap"] for r in group]
            slow = sorted(group, key=lambda r: r["wall"], reverse=True)[:5]
            phases = list(group[0])[list(group[0]).index("wall")+1:]
            rows.append(dict(
                run=run, block=block, mode=mode, n=len(group),
                p50_us=quantile(wall, 50)/1000, p95_us=quantile(wall, 95)/1000,
                p99_us=quantile(wall, 99)/1000,
                draw_p95_us=quantile([r["draw"] for r in group], 95)/1000,
                draw_dominant_in_slowest_5=sum(max(phases, key=r.get)=="draw" for r in slow),
                remap_p95_us=quantile([r["remap"] for r in group], 95)/1000,
                remap_peak_us=max(r["remap"] for r in group)/1000,
                removed_p95_us=(quantile(wall,95) - quantile(without,95))/1000,
            ))
    if len(envs) != 1:
        raise ValueError("Desktop changed between runs")
    print("fixed geometry", envs.pop())
    return rows


def describe(rows):
    for mode in "ABCD":
        blocks = [r for r in rows if r["mode"] == mode]
        print(mode, "blocks", len(blocks), "block medians in us",
              *(f"{key}={median(r[key] for r in blocks):.2f}"
                for key in ("p50_us","p95_us","p99_us","remap_p95_us","removed_p95_us")),
              "max_remap", max(r["remap_peak_us"] for r in blocks),
              "max_removed_p95", max(r["removed_p95_us"] for r in blocks),
              "draw_dominant", sum(r["draw_dominant_in_slowest_5"] for r in blocks))
    groups = [{r["mode"]: r for r in rows[i:i+4]} for i in range(0,len(rows),4)]
    for a, b in ("AB", "CB", "AC"):
        delta = [g[b]["p95_us"]-g[a]["p95_us"] for g in groups]
        print(f"{b}-{a} paired P95 us", round(median(delta),2),
              "lower",sum(v<0 for v in delta),"of",len(delta),
              "median by process", [round(median(delta[i:i+4]),2) for i in range(0,len(delta),4)])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, nargs="?")
    parser.add_argument("--csv", type=Path)
    args = parser.parse_args()
    if args.folder is None:
        print(*ORDERS, sep="\n")
    else:
        data = analyze(args.folder)
        describe(data)
        if args.csv:
            with args.csv.open("x", encoding="utf8", newline="") as out:
                writer = csv.DictWriter(out,fieldnames=data[0].keys(),lineterminator="\n")
                writer.writeheader()
                writer.writerows(data)
