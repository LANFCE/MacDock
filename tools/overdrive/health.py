"""Summarize the private Stage endurance trace. Partial runs stay labelled."""
import argparse
import csv
from pathlib import Path
import re
from statistics import median


def read_trace(path):
    # The isolated child appends a complete line after each idle interval.
    log = path.read_text(encoding="utf-8-sig")
    lines = log.splitlines()
    if not log.endswith("\n"):
        lines = lines[:-1]
    headers = [line for line in lines if line.startswith("HEALTH_HEADER,")]
    if not headers:
        raise ValueError("Missing warm-up baseline")
    columns = headers[0].split(",")[1:]
    samples = [dict(zip(columns, map(float, line.split(",")[1:]), strict=True))
               for line in lines if line.startswith("HEALTH,")]
    if len(samples) < 2 or [r["index"] for r in samples] != list(range(len(samples))):
        raise ValueError("No complete interval or non-contiguous block IDs")
    if any(b["wall_s"] <= a["wall_s"] or b["total_cpu_ms"] < a["total_cpu_ms"]
           for a, b in zip(samples, samples[1:])):
        raise ValueError("Trace clock regression")
    done = re.search(r"endurance_done=(\d+) expected=(\d+) total_sampled_frames=(\d+)", log)
    complete = (done and int(done[1]) == int(done[2]) == len(samples)-1
                and int(done[3]) == 240 * (len(samples)-1) and "1 passed; 0 failed" in log)
    return samples, bool(complete)


def summarize(samples, complete):
    first, last = samples[0], samples[-1]
    rows = samples[1:]
    print("complete" if complete else "PARTIAL", "blocks", len(rows), "frames", len(rows)*240,
          "seconds", last["wall_s"], "idle_s", round(sum(r["idle_s"] for r in rows), 2))
    print("total CPU ms", last["total_cpu_ms"]-first["total_cpu_ms"],
          "idle CPU ms", sum(r["idle_cpu_ms"] for r in rows),
          "queue wakeups", int(sum(r["queue_wakes"] for r in rows)),
          "unexpected reveal timers", int(sum(r["reveal_timers"] for r in rows)))
    for key in ["handles", "gdi", "user", "working_bytes", "private_bytes", "peak_working_bytes"]:
        values = [r[key] for r in rows]
        # Compare equal numbers of complete 8-block scale/backend cycles.
        n = max(1, min(64, (len(values)//16)*8))
        print(key, "baseline", int(first[key]), "range", int(min(values)), int(max(values)),
              "last", int(last[key]), "first/last", n, "block medians",
              int(median(values[:n])), int(median(values[-n:])))
    if any(r["reveal_timers"] for r in rows):
        raise ValueError("Stale animation wake-up")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--csv", type=Path)
    args = parser.parse_args()
    samples, complete = read_trace(args.log)
    summarize(samples, complete)
    if args.csv:
        if not complete:
            parser.error("Cannot export an incomplete run as a passing trace")
        with args.csv.open("x", encoding="utf-8", newline="") as out:
            writer = csv.DictWriter(out, fieldnames=list(samples[0]),lineterminator="\n")
            writer.writeheader()
            writer.writerows(samples)
