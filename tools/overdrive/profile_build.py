"""Create a test-only timing build below target. No edits to real source files."""
import argparse
from pathlib import Path

from profile_source import STAGE, inject_stage, replace_code, require_presentation, snapshot


def replace(text, anchor, replacement):
    hits = text.count(anchor)
    if hits != 1:
        raise ValueError(f"Expected one marker ({hits} found) for {anchor!r}")
    return text.replace(anchor, replacement)


def instrument(text):
    # Keep all measurement cut points in a generated test fixture. No timers in production.
    text = replace(text, "struct Rail{", """
thread_local! {
    static OD_REMAP:std::cell::Cell<bool> = const {std::cell::Cell::new(true)};
    static OD_CLOCK:std::cell::Cell<Option<Instant>> = const {std::cell::Cell::new(None)};
    static OD_LAST:std::cell::Cell<[u64;11]> = const {std::cell::Cell::new([0;11])};
}

struct Rail{""")
    text = replace(text, "let shift=(n as f32-prev.ids.iter().flatten().count() as f32)*0.5;", """
            let shift=(n as f32-prev.ids.iter().flatten().count() as f32)*0.5;
            if n!=prev.ids.iter().flatten().count(){
                println!("OD_ROWS before={} after={} prefix_same={} shift={} active_before={}",
                    prev.ids.iter().flatten().count(),n,prev.ids[..n]==ids[..n],shift,prev.start.is_some());
            }""")
    text = replace(text, "self.rows.update(ids,Instant::now(),glide,",
                   "self.rows.update(ids,OD_CLOCK.get().unwrap_or_else(Instant::now),glide,")
    text = replace(text, "if self.expanded{self.rows.remap_hover", """
        let od_remap=Instant::now();
        if self.expanded && OD_REMAP.get(){self.rows.remap_hover""")
    text = replace(text, "let glide=self.wide()", "let od_remapped=Instant::now();let glide=self.wide()")
    text = replace(text, "fn paint(&mut self){", "fn paint(&mut self){let od_start=Instant::now();")
    # Relative intervals make it possible to explain the slowest frames without summing percentiles.
    points = [
        ("if !self.sources.iter().copied().eq(entries.iter()", "sources"),
        ("// Keep a bounded set of recently visible icons", "icons"),
        ("let mut badges=self.overlay.and_then", "surface"),
        ("let mut pm=sf.pixmap();", "draw"),
        ("        sf.present(self.host,self.area.left,self.area.top);\n        if let (Some(o),Some(b))", "layer"),
        ("if let (Some(o),Some(b))=(self.overlay,badges)", "badge"),
        ("if self.scene.as_ref().is_some_and(|c|unsafe{c.dev.Commit()", "commit"),
        ("if self.rows.start.is_some() || self.spread.speed", "finish"),
    ]
    for marker, name in points:
        text = replace(text, marker, f"let od_{name}=Instant::now();\n        " + marker)
    terminal = "unsafe{let _=ShowWindow(self.host,SW_SHOWNOACTIVATE);}\n    }\n    fn wallpaper"
    text = replace(text, terminal, """unsafe{let _=ShowWindow(self.host,SW_SHOWNOACTIVATE);}
        let stop=Instant::now();
        let ns=|a:Instant,b:Instant|(b-a).as_nanos() as u64;
        OD_LAST.set([ns(od_start,od_remap),ns(od_remap,od_remapped),ns(od_remapped,od_sources),
            ns(od_sources,od_icons),ns(od_icons,od_surface),ns(od_surface,od_draw),ns(od_draw,od_layer),
            ns(od_layer,od_badge),ns(od_badge,od_commit),ns(od_commit,od_finish),ns(od_finish,stop)]);
    }
    fn wallpaper""")
    # Observe the existing assertion. A controlled run changes only the clock of rows in
    # the final synthetic frame loop. It never waits longer, frees anything or skips a check.
    text = replace(text, """let t=Instant::now();
            for n in 0..40 {""", """let t=Instant::now();
            let clocked=std::env::var_os("OD_SYNC_CLOCK").is_some();
            let mut od_step=0_u64;
            let mut od_next=|| {
                od_step+=1;
                if clocked{OD_CLOCK.set(Some(t+std::time::Duration::from_millis(16*od_step)));}
            };
            println!("OD_HOVER_START clocked={clocked} age={:?} offsets={:?}",r.rows.start.map(|x|x.elapsed()),r.rows.offset);
            for n in 0..40 {
                od_next();""")
    text = replace(text, "for _ in 0..25 {\n                pump(1);", """for _ in 0..25 {
                od_next();
                pump(1);""")
    text = replace(text, "assert!(r.scratch.is_none());", """OD_CLOCK.set(None);
            println!("OD_RELEASE actual_ms={:.3} steps={} simulated_ms={} row_age={:?} offsets={:?} opacity={:?} hot={:?} lift={:?} spread={:?} scroll={:?} reveal={:?} scratch={}",
                t.elapsed().as_secs_f64()*1e3,od_step,od_step*16,r.rows.start.map(|v|v.elapsed()),r.rows.offset,r.rows.opacity,r.hot,
                r.lift.iter().map(|s|(s.v,s.speed)).collect::<Vec<_>>(),(r.spread.v,r.spread.speed),
                (r.scroll.at,r.scroll.goal,r.scroll.velocity),(r.reveal.v,r.reveal.speed),r.scratch.is_some());
            assert!(r.scratch.is_none());""")
    return text


def build_snapshot(read, pin=None, poses=False):
    if pin:
        source = read("src/stage.rs")
        if poses:
            clock = "thread_local! {static OD_POSE_CLOCK:std::cell::Cell<Option<Instant>>=const{std::cell::Cell::new(None)};}"
            source = replace(source, "struct Rail{", clock + "\nstruct Rail{")
            source = replace(source, "self.rows.update(ids,Instant::now(),glide,",
                             "self.rows.update(ids,OD_POSE_CLOCK.get().unwrap_or_else(Instant::now),glide,")
        else:
            source = instrument(source)
        edits = {"src/stage.rs": source}
    else:
        edits = inject_stage(read, "poses" if poses else "arc")

    code = "sample_positions.rs" if poses else "profile_arc.rs"
    fixture = Path(__file__).with_name(code).read_text(encoding="utf8")
    if not pin:
        if poses:
            fixture = replace_code(fixture, "rail.visibility(i, id)", "row_opacity(&rail, i, id)")
            fixture = require_presentation(fixture, "assert_eq!(rail.visible, 5);", "OD_POSE_CLOCK.get().unwrap()")
        else:
            fixture = require_presentation(fixture, "let total = start.elapsed().as_nanos();", "start")
    edits[STAGE + "overdrive.rs"] = read(STAGE + "overdrive.rs") + "\n" + fixture
    return edits


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("name", help="New alphanumeric ID below target/")
    probe = parser.add_mutually_exclusive_group()
    probe.add_argument("--pinned", action="store_true", help="Replay the historical 574bf76 timing experiment")
    probe.add_argument("--poses", choices=["current", "before", "after"],
                       help="Record fold geometry from HEAD, 574bf76 or 3012d27 respectively")
    args = parser.parse_args()
    pin = args.poses if args.poses in ("before", "after") else None
    if args.pinned:
        pin = "before"
    print(snapshot(args.name, pin, lambda read: build_snapshot(read, pin, bool(args.poses))))


if __name__ == "__main__":
    main()
