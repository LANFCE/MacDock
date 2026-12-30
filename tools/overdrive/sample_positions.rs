// See profile_build.py --poses. The two source snapshots share only a
// synthetic time source. No real window IDs or screen pixels are exported.
#[test]
#[ignore = "isolated desktop only"]
fn native_trace() {
    let (mut rail, clients) = fixture(10);
    let epoch = Instant::now();
    rail.open = true;
    rail.expanded = true;
    rail.reveal.v = 1.;
    rail.spread.v = 1.;
    rail.scroll.at = 3.;
    rail.scroll.goal = 3.;
    OD_POSE_CLOCK.set(Some(epoch));
    rail.paint();
    let watched = rail.rows.ids[1].unwrap();
    assert_eq!(rail.groups[2][0].id, watched);
    rail.lift[1].v = 0.7;
    println!("POSE_ENV,{},{}", width(rail.area), height(rail.area));
    for frame in 0..=84 {
        let dt = 1. / 120.;
        if frame == 1 {
            rail.fold();
        }
        if frame == 19 {
            rail.expanded = true;
            rail.scroll.wheel(-120, rail.available());
        }
        if frame > 0 {
            rail.scroll.step(dt, false);
            rail.spread.step_spread(rail.expanded, dt, false);
            for (i, lift) in rail.lift.iter_mut().enumerate() {
                lift.step(
                    rail.expanded && rail.rows.ids[i] == Some(watched),
                    dt * 0.87,
                    false,
                );
            }
        }
        OD_POSE_CLOCK.set(Some(epoch + Duration::from_secs_f64(frame as f64 / 120.)));
        rail.paint();
        assert_eq!(rail.visible, 5);
        assert!(rail.flight.is_none());
        for i in 0..rail.visible {
            let id = rail.rows.ids[i].unwrap();
            assert_eq!(rail.sources[i], id);
            let group = clients.iter().position(|x| x.id == id).unwrap();
            assert_eq!(group == 2, id == watched);
            let s = rail.slot(i);
            let alpha = rail.visibility(i, id);
            println!(
                "POSE,{frame},{group},{},{},{},{},{alpha:.6},{:.6},{:.6}",
                s.left,
                s.top,
                width(s),
                height(s),
                rail.scroll.at,
                rail.spread.v
            );
        }
        pump(0);
    }
    assert_eq!(rail.scroll.at, 3.);
    assert_eq!(rail.spread.v, 1.);
    finish(rail, clients);
}
