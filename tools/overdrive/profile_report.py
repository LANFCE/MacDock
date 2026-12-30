"""Summarize isolated arc frame timings. Report phases of real slow frames."""
from collections import Counter, defaultdict
import csv
import math
from pathlib import Path
import statistics
import sys


def parse(log):
    samples = []
    header = None
    for line in log.splitlines():
        if line.startswith("OD_HEADER,"):
            header = line.split(",")[1:]
        if line.startswith("OD_FRAME,"):
            if not header:
                raise ValueError("Missing OD_HEADER line")
            values = line.split(",")[1:]
            row = {k: (v if k == "mode" else int(v)) for k,v in zip(header, values, strict=True)}
            samples.append(row)
    if not samples or "1 passed; 0 failed" not in log:
        raise ValueError("No complete passing profile")
    if any(n != 100 for n in Counter(x["block"] for x in samples).values()):
        raise ValueError("Unexpected number of frames in block")
    return samples


def quantile(values, p):
    return sorted(values)[math.ceil(len(values)*p/100)-1]


def analyze(rows):
    phases = list(rows[0])
    phases = phases[phases.index("wall")+1:]
    sequences = defaultdict(list)
    poses = defaultdict(set)
    for sample in rows:
        sequences[sample["mode"]].append(sample)
        poses[sample["mode"]].add(tuple(sample[k] for k in ("frame","slot","x","y","w","h")))
        if abs(sum(sample[k] for k in phases)-sample["wall"]) > 200000:
            print(f"Unattributed interval over 200 us, block {sample['block']}, frame {sample['frame']}")
    if "C" in poses and poses["B"] != poses["C"]:
        raise ValueError("Comparison B/C has different target slots or card bounds")
    result = []
    for mode,samples in sorted(sequences.items()):
        slow = sorted(samples, key=lambda r: r["wall"], reverse=True)[:math.ceil(len(samples)*0.05)]
        top = Counter(max(phases, key=lambda k:r[k]) for r in slow)
        print(f"{mode}: {len(samples)} frames, slowest {len(slow)} dominated by {dict(top)}")
        breakdown = []
        for phase in ["wall", *phases]:
            values = [s[phase]/1000 for s in samples]
            tail = statistics.mean(s[phase] for s in slow)/1000
            pct = [round(quantile(values,q),3) for q in (50,95,99)]
            result.append((mode,len(samples),phase,*pct,round(tail,3),top[phase]))
            breakdown.append(f"{phase}={pct[0]:.1f}/{pct[1]:.1f}/{pct[2]:.1f}/{tail:.1f}")
        print(" ".join(breakdown))
    return result


if __name__ == "__main__":
    path = Path(sys.argv[1])
    results = analyze(parse(path.read_text(encoding="utf-8-sig")))
    with path.with_suffix(".csv").open("x",encoding="utf8",newline="") as out:
        writer = csv.writer(out)
        writer.writerow(["mode","n","phase","median_us","p95_us","p99_us","mean_at_slowest_5pct_us","dominant_count"])
        writer.writerows(results)
