"""Compare deterministic Stage poses without recording user windows or pixels."""
import argparse
import csv
import math
import re
from pathlib import Path


def load(path):
    log = path.read_text(encoding="utf-8-sig")
    env = re.search(r"POSE_ENV,(\d+),(\d+)", log)
    if not env or "1 passed; 0 failed" not in log:
        raise ValueError("No complete trace")
    frames = [[] for _ in range(85)]
    track = []
    for line in log.splitlines():
        if not line.startswith("POSE,"):
            continue
        _, frame, group, x, y, w, h, alpha, scroll, spread = line.split(",")
        f = int(frame)
        if not 0 <= f < len(frames):
            raise ValueError(f"Unexpected frame {frame}")
        if (not 0 <= int(group) < 10 or min(int(w), int(h)) <= 0 or not 0 <= float(alpha) <= 1
                or not all(math.isfinite(float(v)) for v in (scroll, spread))):
            raise ValueError("Invalid fixture card")
        if not frames[f] and f != len(track):
            raise ValueError("Missing or out-of-order frame")
        frames[f].append((int(group), int(x), int(y), int(w), int(h), float(alpha)))
        if len(frames[f]) == 1:
            track.append((float(scroll), float(spread)))
        if track[f] != (float(scroll), float(spread)):
            raise ValueError("Inconsistent phase")
    for cards in frames:
        ids = {r[0] for r in cards}
        if len(cards) != 5 or len(ids) != 5 or 2 not in ids:
            raise ValueError("Window identity changed")
    return tuple(map(int, env.groups())), track, frames


def compare(before, after):
    size, times, a = load(before)
    size2, times2, b = load(after)
    if size != size2 or times != times2 or a[0] != b[0] or a[-1] != b[-1] or a == b:
        raise ValueError("Expected distinct trajectories, matched clocks and equal endpoints")
    for i, (x, y) in enumerate(zip(a, b)):
        if [r[0] for r in x] != [r[0] for r in y]:
            raise ValueError(f"Different groups at {i}")
    return size, times, a, b


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--csv", type=Path)
    args = parser.parse_args()
    size, events, a, b = compare(args.before, args.after)
    print("rail", size, "matched clocks and endpoint geometry")
    for name, frames in [("before", a), ("after", b)]:
        top = [next(c[2] for c in cards if c[0] == 2) for cards in frames]
        print(name, "frame 11/19 top and signed changes",
              [(top[i], top[i] - top[i-1]) for i in (11, 19)],
              "max absolute step", max(abs(x-y) for x,y in zip(top,top[1:])))
    if args.csv:
        with args.csv.open("x", encoding="utf8", newline="") as f:
            out = csv.writer(f, lineterminator="\n")
            out.writerow(["version","frame","fixture","left","top","width","height","alpha","scroll","spread"])
            for name, frames in [("before", a), ("after", b)]:
                for i, cards in enumerate(frames):
                    out.writerows([[name,i,*card,*events[i]] for card in cards])
