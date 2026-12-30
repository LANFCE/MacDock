// Compiled only by profile_build.py, with per-frame timings in the generated snapshot.
#[test]
#[ignore = "Win32 isolated measurements"]
fn native_profile() {
    let (mut rail, clients) = fixture(9);
    assert!(rail.wide());
    rail.open = true;
    rail.reveal.v = 1.;
    rail.expanded = true;
    rail.spread.v = 1.;
    rail.scroll.at = 2.;
    rail.paint();
    assert_eq!(rail.visible, 5);
    let target = rail.rows.ids[2].unwrap();
    println!(
        "OD_ENV w={} h={} scale={} projected={}",
        width(rail.screen),
        height(rail.screen),
        rail.scale,
        rail.thumbs.iter().filter(|t| t.plane.is_some()).count()
    );
    // C pre-positions the same pose as B before timing, without running the remap.
    // D moves on the same page, controlling thumbnail creation and release.
    let mut samples = Vec::new();
    let order = std::env::var("OD_ORDER").unwrap_or_else(|_| "ABCDDCBABADCCADB".into());
    for (block, mode) in order.chars().enumerate() {
        assert!("ABCD".contains(mode));
        rail.scroll.at = 2.49;
        rail.scroll.goal = 2.49;
        rail.paint();
        rail.lift = Default::default();
        rail.lift[2] = Spring {
            v: 0.71,
            speed: 1.5,
        };
        OD_REMAP.set(mode == 'B');
        for i in 0..120 {
            let upper = i % 2 == 0;
            rail.scroll.at = if !upper {
                2.49
            } else if mode == 'D' {
                2.47
            } else {
                2.51
            };
            rail.scroll.goal = rail.scroll.at;
            if mode == 'C' {
                rail.lift = Default::default();
                rail.lift[if upper { 1 } else { 2 }] = Spring {
                    v: 0.71,
                    speed: 1.5,
                };
            }
            let start = Instant::now();
            rail.paint();
            let total = start.elapsed().as_nanos();
            let slot = rail
                .rows
                .ids
                .iter()
                .position(|&id| id == Some(target))
                .unwrap();
            assert_eq!(rail.sources[slot], target);
            let pose = rail.slot(slot);
            let bad = rail.lift[slot].v != 0.71;
            assert_eq!(bad, mode == 'A' && upper);
            if i >= 20 {
                samples.push((block, mode, i, slot, pose, total, OD_LAST.get()));
            }
            pump(0);
        }
    }
    println!("OD_HEADER,block,mode,frame,slot,x,y,w,h,wall,layout,remap,row,sources,icons,surface,draw,layer,badge,commit,finish");
    for (block, mode, i, slot, r, total, ns) in samples {
        println!(
            "OD_FRAME,{block},{mode},{i},{slot},{},{},{},{},{total},{}",
            r.left,
            r.top,
            width(r),
            height(r),
            ns.map(|t| t.to_string()).join(",")
        );
    }
    rail.collapse();
    finish(rail, clients);
}
