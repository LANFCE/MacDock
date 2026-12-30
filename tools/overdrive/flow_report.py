"""Check and summarize the six-rate replay or 240 Hz instrumented sample."""
from collections import Counter, defaultdict
import csv
import math
from pathlib import Path
import re
import statistics as stats
import sys

HEADER = "round hz mode pages hits over n p50_ms p95_ms p99_ms max_ms".split()
PHASES = "layout sources setup draw host badge commit".split()
CARDS = "shortened boundary clipped background invisible saved find short_time slow_time invisible_time".split()
DETAIL = "round hz frame mode crossing spread scroll wall".split() + PHASES + CARDS


def quantile(samples, q):
    return sorted(samples)[math.ceil(len(samples)*q/100)-1]


def details(log):
    groups = defaultdict(list)
    for line in log.splitlines():
        if not line.startswith("FLOW,"):
            continue
        sample = dict(zip(DETAIL, line.split(",")[1:], strict=True))
        if sample["hz"] != "240":
            raise ValueError("Expected a 240 Hz profile")
        for key in ["wall", *PHASES, *CARDS]:
            sample[key] = int(sample[key])
        groups[sample["mode"]].append(sample)
    if not groups:
        return
    if set(groups) != {"fast", "full"}:
        raise ValueError("Both paths are required")
    for mode, samples in groups.items():
        keys = {(int(s["round"]), int(s["frame"])) for s in samples}
        if len(samples) != 1920 or keys != {(r, j) for r in range(4) for j in range(1, 481)}:
            raise ValueError("Incomplete or duplicated frame profile")
        slow = sorted(samples,key=lambda x:x["wall"],reverse=True)[:96]
        print(mode, "n", len(samples), "ms p50 p95 p99", *[
            round(quantile([s["wall"] for s in samples],q)/1e6,4) for q in (50,95,99)])
        print("largest phase at slowest 5%",dict(Counter(max(PHASES,key=lambda k:s[k]) for s in slow)))
        for tag, rows in [("all",samples),("tail",slow)]:
            means = {k:stats.mean(s[k] for s in rows) for k in ["wall",*PHASES,*CARDS]}
            print(tag, "ms", " ".join(f"{k}={means[k]/1e6:.4f}" for k in
                  ["wall",*PHASES,"find","short_time","slow_time","invisible_time"]))
            if mode == "fast":
                print("mean counts", " ".join(f"{k}={means[k]:.2f}" for k in CARDS[:6]))
    fast=groups["fast"]
    for k,criterion in [("turn",lambda s:s["crossing"]=="true"),
                        ("settling",lambda s:float(s["spread"])>=0.99),
                        ("edge",lambda s:s["background"]+s["clipped"]+s["boundary"]>=3)]:
        for flag in [True,False]:
            subset=[s for s in fast if criterion(s)==flag]
            if subset:
                print(k,flag,"n",len(subset),"over",sum(s["wall"]*240>1e9 for s in subset),
                      "median,p95",*[round(quantile([s["wall"] for s in subset],p)/1e6,4) for p in (50,95)])


def clocks(log):
    matches = re.findall(r"^same_time hz=(\d+)/(\d+) cards=(\d+) edge_px=(\d+) neutral_px=(\d+) opacity=([\d.]+)$", log, re.MULTILINE)
    if not matches and "same_time" not in log:
        return
    rates = (60, 90, 120, 144, 165, 240)
    expected = {(a, b) for a in rates for b in rates if a < b}
    if len(matches) != len(expected) or {(int(m[0]), int(m[1])) for m in matches} != expected:
        raise ValueError("Expected all clock pairs")
    for a, b, n, _, neutral, opacity in matches:
        if int(n) != 10 * math.gcd(int(a), int(b)) or int(neutral)>1 or not 0 <= float(opacity)<1/255:
            raise ValueError("Unexpected counts or different underlying motion")
    print("clock pairs",len(matches),"cards",sum(int(m[2]) for m in matches),
          "max edge px",max(int(m[3]) for m in matches),"without hover",max(int(m[4]) for m in matches),
          "max opacity error",max(float(m[5]) for m in matches))


def runs(log):
    if "1 passed; 0 failed" not in log:
        raise ValueError("Expected one successful replay")
    rows = []
    for line in log.splitlines():
        if "flow round=" not in line:
            continue
        row = dict(re.findall(r"(\w+)=([\w.]+)", line))
        if set(row)!=set(HEADER) or int(row["n"])!=2*int(row["hz"]):
            raise ValueError(f"Unexpected sample {line}")
        times = [float(row[k]) for k in HEADER[-4:]]
        if not (0 <= int(row["over"]) <= int(row["n"]) and times == sorted(times)
                and all(math.isfinite(x) and x >= 0 for x in times)):
            raise ValueError("Inconsistent timing values")
        rows.append(row)
    expected = {240} if "FLOW," in log else {60,90,120,144,165,240}
    rounds = 4 if "FLOW," in log else 2
    pairs = 2 * sum(expected) * rounds
    if log.count(f"matched_frames={pairs} inputs=21 ") != 1:
        raise ValueError("Unverified pose pairing or unexpected input count")
    if len(rows)!=len(expected)*rounds*2:
        raise ValueError("Incomplete set of rates")
    for hz in sorted(expected):
        at=[r for r in rows if int(r["hz"])==hz]
        if {(int(r["round"]),r["mode"]) for r in at}!={(i,m) for m in ("full","fast") for i in range(rounds)}:
            raise ValueError("Missing or duplicated path")
        if len({(r["pages"],r["hits"]) for r in at})!=1:
            raise ValueError("Motion or hit test differed")
        for mode in ["full","fast"]:
            series=[x for x in at if x["mode"]==mode]
            print(hz,mode,"n",sum(int(x["n"]) for x in series),"over",sum(int(x["over"]) for x in series),
                  "p95",*[x["p95_ms"] for x in series])
    return rows


if __name__=="__main__":
    path=Path(sys.argv[1])
    log=path.read_text(encoding="utf-8-sig")
    result=runs(log)
    clocks(log)
    details(log)
    if len(sys.argv)>2:
        with Path(sys.argv[2]).open("x",encoding="utf-8",newline="") as f:
            w=csv.DictWriter(f,fieldnames=HEADER,lineterminator="\n")
            w.writeheader()
            w.writerows(result)
