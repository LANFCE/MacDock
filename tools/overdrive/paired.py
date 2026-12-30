"""Summarize complete counterbalanced compare.py runs. No benchmark replay here."""
import argparse
import csv
from pathlib import Path
import re
import statistics

TIMES = ("p50_ms", "p95_ms", "p99_ms", "max_ms", "cpu_ms")


def collect(folders):
    if not folders or len(folders) % 2:
        raise ValueError("Need ABBAAB and BAABBA pairs")
    builds = {}
    dimensions = set()
    samples = []
    for block, folder in enumerate(folders):
        with (folder / "runs.csv").open(encoding="utf-8-sig", newline="") as fh:
            runs = list(csv.DictReader(fh))
        order = "BAABBA" if block % 2 else "ABBAAB"
        if "".join(r["build"] for r in runs) != order:
            raise ValueError(f"Unexpected or incomplete order in {folder}")
        for i, row in enumerate(runs, 1):
            if (int(row["order"]), int(row["crossings"]), int(row["n"]),
                    int(row["wrong"]), int(row["exit"])) != (i, 300, 240, 0, 0):
                raise ValueError(f"Invalid workload in {folder}, row {i}")
            label = row["build"]
            if builds.setdefault(label, row["sha256"]) != row["sha256"]:
                raise ValueError(f"Changed executable for {label}")
            dimensions.add((row["screen"], row["scale"]))
            raw = (folder / f"{i}-{label}.log").read_text(encoding="utf-8-sig")
            cpu = re.findall(r"^isolated_process .* cpu_ms=([0-9.]+)$", raw, re.MULTILINE)
            if len(cpu) != 1 or "1 passed; 0 failed" not in raw:
                raise ValueError(f"Missing process time or success marker in {folder}, row {i}")
            row["cpu_ms"] = cpu[0]
            samples.append(dict(block=block+1, **row))
    if len(dimensions) != 1 or len(set(builds.values())) != 2:
        raise ValueError("Expected two builds and one desktop geometry")
    return samples


def summarize(rows):
    for name in "AB":
        data = [r for r in rows if r["build"] == name]
        print(f"{name} n={len(data)} {data[0]['sha256']}")
        print(" ".join(f"{k}={statistics.median(float(x[k]) for x in data):.4f}" for k in TIMES))
    for key in TIMES:
        deltas = []
        for i in range(0, len(rows), 2):
            pair = {r["build"]: float(r[key]) for r in rows[i:i+2]}
            deltas.append(pair["B"] - pair["A"])
        print(f"{key} paired median delta={statistics.median(deltas):.4f}, "
              f"B lower in {sum(d < 0 for d in deltas)}/{len(deltas)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folders", type=Path, nargs="+")
    parser.add_argument("--csv", type=Path, help="New combined CSV, must not already exist")
    args = parser.parse_args()
    rows = collect(args.folders)
    summarize(rows)
    if args.csv:
        with args.csv.open("x", encoding="utf-8", newline="") as out:
            writer = csv.DictWriter(out, fieldnames=rows[0].keys(), lineterminator="\n")
            writer.writeheader()
            writer.writerows(rows)
