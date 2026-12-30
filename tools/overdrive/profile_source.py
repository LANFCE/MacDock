"""Export local Stage test snapshots without changing the checkout or running them."""

import io
from pathlib import Path
import re
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[2]
STAGE = "src/stage/"
PINS = {
    "before": "574bf762d7dc2949e3b75fc7a8a39ffe2eeafc4e",
    "after": "3012d276f60ff3e44f82a2ce53994e6954873d51",
    "flow": "c6edd555f4ed2bc00c6bbb12661c07328997642b",
    "dpi": "e72a3dba2c0c920ee7df54f767656b195c1bb4cf",
}


def snapshot(name, pin, instrument):
    if not name.isalnum():
        raise ValueError("Use a new alphanumeric build ID")
    out = ROOT / "target" / ("od-" + name)
    if out.exists():
        raise FileExistsError(out)
    # Capture HEAD once. Accept no external sources, revision arguments or shell commands.
    commit = PINS[pin] if pin else subprocess.check_output(
        ["git", "rev-parse", "--verify", "HEAD"], cwd=ROOT, text=True
    ).strip()
    data = subprocess.check_output(
        ["git", "archive", "--format=zip", commit, "--", "src", "tests", "Cargo.toml", "Cargo.lock", "build.rs"],
        cwd=ROOT,
    )
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        def read(path):
            return archive.read(path).decode("utf8").replace("\r\n", "\n")

        # Reject missing or duplicate cut points before creating the output directory.
        edits = instrument(read)
        out.mkdir(parents=True, exist_ok=False)
        archive.extractall(out)
    for path, text in edits.items():
        (out / path).write_text(text, encoding="utf8")
    (out / "OD_REVISION.txt").write_text(commit + "\n", encoding="ascii")
    return out


def replace_code(source, anchor, replacement):
    """Match one short Rust code fragment, ignoring rustfmt whitespace and trailing commas."""
    tokens = re.findall(r"\w+|[^\w\s]", anchor)
    pattern = [re.escape(token) for token in tokens]
    for i, token in enumerate(tokens):
        if token in (")", "]") and i and tokens[i - 1] not in ("(", "[", ","):
            pattern[i] = r"(?:,\s*)?" + pattern[i]
    # Adjacent identifiers require a separator. Never match "let rows" inside "letrows".
    expr = pattern[0]
    for i in range(1, len(tokens)):
        gap = r"\s+" if tokens[i - 1].isidentifier() and tokens[i].isidentifier() else r"\s*"
        expr += gap + pattern[i]
    if tokens[0].isidentifier():
        expr = r"(?<!\w)" + expr
    if tokens[-1].isidentifier():
        expr += r"(?!\w)"
    matches = list(re.finditer(expr, source))
    if len(matches) != 1:
        raise ValueError(f"Expected one code marker for {anchor!r}, found {len(matches)}")
    hit = matches[0]
    code = replacement(hit.group()) if callable(replacement) else replacement
    return source[:hit.start()] + code + source[hit.end():]


def require_presentation(text, end, since):
    # Fail the generated probe outside the timing interval. A failed try_present still
    # advances the pose, and an early return can leave the preceding sample in TLS.
    check = """
        assert!(!rail.sidebar_dirty && rail.painted.is_some_and(|at| at >= %s),
            "Stage did not present a fresh frame");""" % since
    return replace_code(text, end, lambda code: code + check)


def inject_stage(read, mode):
    """The partitioned Stage shares cut points between the arc and flow probes."""
    root = read(STAGE + "mod.rs")
    paint = read(STAGE + "paint.rs")
    edits = {}
    if mode == "poses":
        state = "static OD_POSE_CLOCK: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };"
        paint = replace_code(
            paint, "self.paint_at(Instant::now())",
            "self.paint_at(super::OD_POSE_CLOCK.get().unwrap_or_else(Instant::now))"
        )
    elif mode == "flow":
        state = "static OD_FLOW: std::cell::Cell<[u64; 7]> = const { std::cell::Cell::new([0; 7]) };"
        paint = time_paint(paint, arc=False)
    else:
        state = """
    static OD_REMAP: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static OD_REMAP_NS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static OD_LAST: std::cell::Cell<[u64; 11]> = const { std::cell::Cell::new([0; 11]) };"""
        # Current remapping can occur in update or reframe. Enclose the method once,
        # including its early returns, so a measurement never leaks into another frame.
        layout = read(STAGE + "layout.rs")
        edits[STAGE + "layout.rs"] = replace_code(
            layout, "fn remap_hover(&self, ids: &[Option<Id>; LIMIT], lift: &mut [Spring; LIMIT]) {",
            lambda signature: signature + """
        if !super::OD_REMAP.get() { return; }
        let start = Instant::now();
        self.od_remap_hover(ids, lift);
        let elapsed = start.elapsed().as_nanos() as u64;
        super::OD_REMAP_NS.set(super::OD_REMAP_NS.get() + elapsed);
    }
    """ + signature.replace("remap_hover", "od_remap_hover")
        )
        paint = time_paint(paint, arc=True)

    edits[STAGE + "mod.rs"] = replace_code(root, "struct Rail {", "thread_local! {" + state + "\n}\nstruct Rail {")
    edits[STAGE + "paint.rs"] = paint
    return edits


def time_paint(paint, arc):
    start = "\n        let od_start = Instant::now();"
    if arc:
        start += "\n        super::OD_REMAP_NS.set(0);"
    paint = replace_code(paint, "fn paint_at(&mut self, now: Instant) {", lambda signature: signature + start)
    cuts = {
        "sources": "let matches = |fan: &Fan, e: &Entry|",
        "icons": "if self.icons.len() > LIMIT * 2 {",
        "draw": "let mut pm = sf.pixmap();",
        "layer": "self.sidebar_dirty = !sf.try_present(",
        "badge": "if let (Some(o), Some(b)) = (self.overlay, badges)",
        "commit": "if self.scene.as_ref().is_some_and(",
    }
    if arc:
        cuts.update(row="let folded =", surface="let mut badges = self.overlay", finish="self.cards = cards;")
    for name, anchor in cuts.items():
        paint = replace_code(paint, anchor, lambda code: f"let od_{name} = Instant::now();\n        " + code)

    tail = """
        let stop = Instant::now();
        let ns = |a: Instant, b: Instant| (b - a).as_nanos() as u64;"""
    if arc:
        tail += """
        let remap = super::OD_REMAP_NS.get();
        super::OD_LAST.set([ns(od_start, od_row), remap, ns(od_row, od_sources).saturating_sub(remap),
            ns(od_sources, od_icons), ns(od_icons, od_surface), ns(od_surface, od_draw), ns(od_draw, od_layer),
            ns(od_layer, od_badge), ns(od_badge, od_commit), ns(od_commit, od_finish), ns(od_finish, stop)]);"""
    else:
        tail += """
        super::OD_FLOW.set([ns(od_start, od_sources), ns(od_sources, od_icons), ns(od_icons, od_draw),
            ns(od_draw, od_layer), ns(od_layer, od_badge), ns(od_badge, od_commit), ns(od_commit, stop)]);"""
    return replace_code(paint, "unsafe { let _ = ShowWindow(self.host, SW_SHOWNOACTIVATE); }", lambda end: end + tail)
