"""Read two immutable Git snapshots and summarize MacDock source ownership offline."""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from io import BytesIO
import json
from pathlib import PurePosixPath
import re
import tarfile

from control_center import MAP, git, unique


def snapshot(revision):
    sha = git("rev-parse", "--verify", "--end-of-options", revision + "^{commit}").decode().strip()
    files = {}
    # Read a tar stream in memory. Never check out a branch, run a build or extract files.
    with tarfile.open(fileobj=BytesIO(git("archive", "--format=tar", sha, "--", "src"))) as archive:
        for item in archive:
            if item.isfile() and item.name.endswith(".rs"):
                files[item.name] = archive.extractfile(item).read().decode("utf-8-sig")
    if "src/main.rs" not in files:
        raise ValueError("Missing Rust main module")
    return sha, files


def area(path):
    top = PurePosixPath(path).parts[1]
    return top.removesuffix(".rs")


def roots(text, entry_modules=()):
    """Count explicit crate paths, including nested use groups. Not a compiler call graph."""
    # Ignore ordinary comments and literals in examples and most format strings.
    clean = re.sub(r'//[^\n]*|/\*.*?\*/|(?:br|r)(#*)".*?"\1|"(?:\\.|[^"\\])*"', " ", text, flags=re.S)
    names = set(re.findall(r"\bcrate\s*::\s*(\w+)", clean))
    if entry_modules:
        # Before the move, main.rs could use child modules without the crate prefix.
        entry = re.sub(r"(?m)^\s*use\s+[^;]+;", " ", clean)
        names.update(set(re.findall(r"\b(\w+)\s*::", entry)).intersection(entry_modules))
    for match in re.finditer(r"\bcrate\s*::\s*\{", clean):
        depth = 1
        first = True
        for token in re.findall(r"[a-zA-Z_]\w*|[{},;]", clean[match.end():].split(";", 1)[0]):
            if token == "}":
                depth -= 1
                if not depth:
                    break
            elif token == "{":
                depth += 1
            elif depth == 1 and token == ",":
                first = True
            elif depth == 1 and first:
                names.add(token)
                first = False
    return names


def graph(files, aliases):
    edges = defaultdict(set)
    unknown = set()
    for path, text in files.items():
        source = aliases.get(area(path), area(path))
        for name in roots(text, aliases if path == "src/main.rs" else ()):
            if name not in aliases:
                unknown.add(name)
            elif aliases[name] != source:
                edges[source].add(aliases[name])
    pairs = [(a, b) for a in sorted(edges) for b in sorted(edges[a]) if a < b and a in edges.get(b, set())]
    return {
        "directed": sum(map(len, edges.values())),
        "mutual": pairs,
        "unknown": sorted(unknown),
        "outgoing": {a: sorted(b) for a, b in sorted(edges.items())},
    }


def inventory(files):
    lines = {p: len(t.splitlines()) for p, t in files.items()}
    totals = Counter()
    counts = Counter()
    for path, size in lines.items():
        totals[area(path)] += size
        counts[area(path)] += 1
    return {
        "files": len(lines),
        "lines": sum(lines.values()),
        "nonblank": sum(bool(s.strip()) for t in files.values() for s in t.splitlines()),
        "largest": sorted(lines.items(), key=lambda entry: (-entry[1], entry[0]))[:20],
        "areas": {a: [counts[a], totals[a]] for a in sorted(counts)},
    }


def aliases_for_entry(source, modules):
    """Map the binary's historical root exports onto their actual owners."""
    aliases = dict(modules)
    for zone, names in re.findall(r"^use\s+(\w+)::(\{[^}]+\}|\w+);", source, re.M):
        if zone in modules:
            for name in names.strip("{}").split(","):
                name = name.strip()
                if name.isidentifier():
                    aliases[name] = modules[zone]
    return aliases


def comparison(before, after, paths):
    candidates = {p for group in paths.values() for p in group}
    missing = set(before) - paths.keys()
    stale = {p for p in candidates if p.endswith(".rs")} - after.keys()
    if missing or stale:
        raise ValueError(f"Missing origins {sorted(missing)} or stale targets {sorted(stale)}")
    before_aliases = {}
    for p in sorted(before):
        if len(PurePosixPath(p).parts) == 2:
            before_aliases[area(p)] = area(paths[p][0])
    if "runtime" in {area(p) for p in after}:
        # Lifecycle and event helpers formerly lived in the binary root.
        before_aliases["main"] = "runtime"
        for name in ("EVENTS", "Ev", "class_of", "desktop_raised", "ensure_no_activate",
                     "is_desktop", "push", "system_desktop", "toggle_desktop"):
            before_aliases[name] = "runtime"
    after_aliases = aliases_for_entry(after["src/main.rs"], {area(p): area(p) for p in after})
    old = inventory(before)
    new = inventory(after)
    old["dependencies"] = graph(before, before_aliases)
    new["dependencies"] = graph(after, after_aliases)
    return {
        "baseline": old,
        "current": new,
        "top_changes": [
            [p, n, paths[p][0], len(after[paths[p][0]].splitlines()), len(paths[p])]
            for p, n in old["largest"]
        ],
        "unmapped_current": sorted(after.keys() - candidates),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", default="local/general-baseline")
    parser.add_argument("--ref", default="HEAD")
    args = parser.parse_args()
    base, before = snapshot(args.base)
    ref, after = snapshot(args.ref)
    paths = json.loads(git("show", f"{ref}:{MAP}").decode("utf-8-sig"), object_pairs_hook=unique)
    report = comparison(before, after, paths)
    print(json.dumps({"base": base, "ref": ref, **report}, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
