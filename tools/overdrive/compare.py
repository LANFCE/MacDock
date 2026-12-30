"""Compare trusted local Stage test executables. No app launch or desktop switching."""
import argparse
import csv
import hashlib
from pathlib import Path
import re
import subprocess
import sys

CASE = "stage::overdrive::native_arc"
DRIVER = Path(__file__).with_name("isolate.py")


def sample(binary, log, allow_repro):
    result = subprocess.run([sys.executable, "-B", str(DRIVER), str(binary), CASE],
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    log.write_bytes(result.stdout)
    text = result.stdout.decode("utf-8", errors="replace")
    dimensions = re.search(r"screen=(\d+x\d+) scale=([0-9.]+)", text)
    times = re.search(r"paint_submit n=(\d+) p50_ms=([\d.]+) p95_ms=([\d.]+) p99_ms=([\d.]+) max_ms=([\d.]+)", text)
    counts = re.search(r"page_crossings=(\d+) incorrect_lift=(\d+)", text)
    cycles = re.findall(r"cycle=\d+ GDI_USER=\((\d+), (\d+)\)", text)
    if not dimensions or not times or not counts or len(cycles) != 3:
        raise ValueError(f"Incomplete run, inspect {log}")
    crossings, wrong = map(int, counts.groups())
    if crossings != 300 or int(times[1]) != 240:
        raise ValueError(f"Unexpected workload, inspect {log}")
    ok = result.returncode == 0 and wrong == 0 and "1 passed; 0 failed" in text
    reproduced = (allow_repro and result.returncode == 101 and wrong == 150
                  and re.search(r"left: 150\s+right: 0", text) and "1 failed" in text)
    if not (ok or reproduced):
        raise ValueError(f"Test failed, inspect {log}")
    print(log.stem, "wrong", wrong, "p95", times[3], "p99", times[4])
    return [*dimensions.groups(), crossings, wrong, *times.groups(), *cycles[-1], result.returncode]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("new_directory", type=Path)
    parser.add_argument("--reverse", action="store_true", help="Use BAABBA to counterbalance ABBAAB")
    parser.add_argument("--reproduce-79fb6a6", action="store_true",
                        help="Expect the known failing baseline, never accepted for the candidate")
    args = parser.parse_args()
    files = {"A": args.before.resolve(), "B": args.after.resolve()}
    hashes = {key: hashlib.sha256(path.read_bytes()).hexdigest() for key, path in files.items()}
    if hashes["A"] == hashes["B"]:
        parser.error("Two different test builds are required")
    out = args.new_directory
    out.mkdir(exist_ok=False)
    size = None
    with (out / "runs.csv").open("x", encoding="utf-8", newline="") as report:
        writer = csv.writer(report)
        writer.writerow(["order", "build", "sha256", "screen", "scale", "crossings", "wrong",
                         "n", "p50_ms", "p95_ms", "p99_ms", "max_ms", "gdi", "user", "exit"])
        sequence = "BAABBA" if args.reverse else "ABBAAB"
        for i, key in enumerate(sequence, 1):
            data = sample(files[key], out / f"{i}-{key}.log", key == "A" and args.reproduce_79fb6a6)
            if size is not None and data[:2] != size:
                raise ValueError("Desktop metrics changed, discard this comparison")
            size = data[:2]
            if key == "A" and args.reproduce_79fb6a6 and data[3] != 150:
                raise ValueError("Expected a reproduction on A")
            writer.writerow([i, key, hashes[key], *data])
            report.flush()


if __name__ == "__main__":
    main()
