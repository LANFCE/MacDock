"""Build test-only per-frame timing of the continuous arc replay from HEAD or a pinned revision."""
import argparse

from profile_build import replace
from profile_source import STAGE, inject_stage as inject_current_stage, replace_code, require_presentation, snapshot


def inject_stage(text):
    text = replace(text, 'struct Rail{', '''thread_local!{
    static OD_FLOW:std::cell::Cell<[u64;7]>=const{std::cell::Cell::new([0;7])};
}
struct Rail{''')
    text = replace(text,'fn paint(&mut self){', 'fn paint(&mut self){let od_start=Instant::now();')
    cuts = [
        ('if !self.sources.iter().copied().eq(entries.iter()', 'sources'),
        ('// Keep a bounded set of recently visible icons','icons'),
        ('let mut pm=sf.pixmap();','draw'),
        ('        sf.present(self.host,self.area.left,self.area.top);\n        if let (Some(o),Some(b))','layer'),
        ('if let (Some(o),Some(b))=(self.overlay,badges)','badge'),
        ('if self.scene.as_ref().is_some_and(|c|unsafe{c.dev.Commit()', 'commit'),
    ]
    for marker, tag in cuts:
        text = replace(text,marker, f'let od_{tag}=Instant::now();\n        '+marker)
    anchor='unsafe{let _=ShowWindow(self.host,SW_SHOWNOACTIVATE);}\n    }\n    fn wallpaper'
    return replace(text,anchor,'''unsafe{let _=ShowWindow(self.host,SW_SHOWNOACTIVATE);}
        let stop=Instant::now();
        let ns=|a:Instant,b:Instant|(b-a).as_nanos() as u64;
        OD_FLOW.set([ns(od_start,od_sources),ns(od_sources,od_icons),ns(od_icons,od_draw),
                     ns(od_draw,od_layer),ns(od_layer,od_badge),ns(od_badge,od_commit),ns(od_commit,stop)]);
    }
    fn wallpaper''')


def inject_card(text):
    text = replace_code(text, "#[cfg(test)] thread_local! {", """thread_local! {
    pub(super) static OD_CARD:std::cell::Cell<[u64;10]>=const{std::cell::Cell::new([0;10])};
    static REASON:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
}
#[cfg(test)]
thread_local! {""")
    text = replace_code(text, 'let band = if self.wide {','''REASON.set(0);
        let od_start=std::time::Instant::now();
        let band = if self.wide {''')
    text = replace_code(text, 'self.draw(pm, band);','''let mut info=OD_CARD.get();
        let reason=REASON.get();
        info[reason]+=1;
        info[4]+=u64::from(self.reveal==0.);
        info[5]+=band.as_ref().map_or(0,|b|b.skip as u64);
        info[6]+=od_start.elapsed().as_nanos() as u64;
        self.draw(pm, band);
        info[7+usize::from(reason!=0)]+=od_start.elapsed().as_nanos() as u64;
        info[9]+=if self.reveal==0.{od_start.elapsed().as_nanos() as u64}else{0};
        OD_CARD.set(info);''')
    for reason, marker in enumerate(['end > pm.height() as i32 {','r.top < tail + tilt.abs().ceil() as i32 {','if &data[at..at + width] != line {'],1):
        text = replace_code(text, marker, marker + f' REASON.set({reason});')
    return text


def inject_flow(text, dpi=False):
    text = replace_code(text, 'let mut crossings = 0;', '''let mut rows = Vec::new();
    let mut crossings = 0;''')
    text = replace_code(text, 'let before = Instant::now();','''card::OD_CARD.set([0;10]);
        let before = Instant::now();''')
    text = replace_code(text, 'samples.push(before.elapsed());','''samples.push(before.elapsed());
        rows.push((frame,page!=rail.page,rail.spread.v,rail.scroll.at,samples.last().unwrap().as_nanos(),OD_FLOW.get(),card::OD_CARD.get()));''')
    text = replace_code(text, 'rail.block(true);','''    for (frame,page,v,at,total,t,c) in rows{
        let data=t.iter().chain(&c).map(|n|n.to_string()).collect::<Vec<_>>().join(",");
        println!("FLOW,{round},{hz},{frame},{mode},{page},{v:.5},{at:.5},{total},{data}");
    }
    rail.block(true);''')
    text = replace_code(text, 'let mut rates = [60, 90, 120, 144, 165, 240];','let mut rates = [240];')
    text = replace_code(text, 'let full = round == 0;', 'let full = round%2==0;')
    if dpi:
        text = replace_code(text, 'let baseline = gui_counts();', '''    // Only substitute Stage's input geometry, never OS display settings.
    let (w, h, scale) = match std::env::var("OD_DISPLAY").as_deref() {
        Ok("720") => (1280, 720, 1.5),
        Ok("1080") => (1920, 1080, 1.),
        Ok("1440") => (2560, 1440, 1.5),
        Ok("2160") => (3840, 2160, 2.),
        Ok("2880") => (5120, 2880, 2.5),
        _ => panic!("set OD_DISPLAY to 720, 1080, 1440, 2160 or 2880"),
    };
    rail.scale = scale;
    rail.screen = rect(0, 0, w, h);
    println!("OD_DISPLAY w={w} h={h} scale={scale}");
    let baseline = gui_counts();''')
    return replace_code(text, 'for round in 0..2 {','for round in 0..4 {')


def build_snapshot(read, pin=None, dpi=False):
    if pin:
        edits = {"src/stage.rs": inject_stage(read("src/stage.rs"))}
    else:
        edits = inject_current_stage(read, "flow")
    edits[STAGE + "card.rs"] = inject_card(read(STAGE + "card.rs"))
    replay = inject_flow(read(STAGE + "overdrive/flow.rs"), dpi)
    if not pin:
        replay = require_presentation(replay, "samples.push(before.elapsed());", "before")
    edits[STAGE + "overdrive/flow.rs"] = replay
    return edits


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("name", help="New alphanumeric ID below target/")
    parser.add_argument("--dpi", action="store_true", help="Read OD_DISPLAY for synthetic Stage geometry")
    parser.add_argument("--pinned", action="store_true", help="Replay c6edd55 or e72a3db (--dpi) instead of HEAD")
    args = parser.parse_args()
    pin = ("dpi" if args.dpi else "flow") if args.pinned else None
    print(snapshot(args.name, pin, lambda read: build_snapshot(read, pin, args.dpi)))


if __name__ == "__main__":
    main()
