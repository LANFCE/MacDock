//! Test rail state without creating a desktop window or touching a live DWM handle.
use super::*;

fn rail() -> Rail {
    Rail::for_host(
        HWND::default(),
        display::Display { id: Default::default(), rect: rect(-1920, 0, 1920, 1080), scale: 1.25, primary: false },
    )
}

fn preview() -> Fan {
    Fan { plane: None, parts: Vec::new(), source: (800, 600), last: None, retry_after: None }
}

fn cached_preview(rail: &mut Rail, id: Id) {
    rail.sources.push(id);
    rail.thumbs.push(preview());
    rail.icons.push((id, tiny_skia::Pixmap::new(16, 16)));
}

#[test]
fn removing_the_last_preview_releases_resources_before_collapse() {
    let mut r = rail();
    r.open = true;
    let id = Id(HWND::default(), 1);
    cached_preview(&mut r, id);
    assert!(r.prepare_previews(1, false));
    assert_eq!(r.sources, [id]);
    assert_eq!(r.thumbs.len(), 1);
    assert!(!r.prepare_previews(0, false));
    assert!(r.open);
    assert!(r.thumbs.is_empty() && r.sources.is_empty() && r.icons.is_empty());
    assert!(!r.prepare_previews(0, false));
    assert!(r.prepare_previews(1, false));
}

#[test]
fn icon_mode_drops_live_previews_but_keeps_visible_icons() {
    let mut r = rail();
    cached_preview(&mut r, Id(HWND::default(), 2));
    assert!(!r.prepare_previews(1, true));
    assert!(r.thumbs.is_empty() && r.sources.is_empty());
    assert!(r.icons[0].1.is_some());
    assert!(!r.prepare_previews(0, true));
    assert!(r.icons.is_empty());
}

fn entry(n: u32) -> Entry {
    Entry {
        id: Id(HWND::default(), n),
        bounds: rect(0, 0, 800, 600),
        title: format!("窗口 {n}"),
        app: n.to_string(),
        layout: None,
    }
}

#[test]
fn stable_icon_sidebar_needs_no_live_registration_or_repaint() {
    let mut r = rail();
    r.open = true;
    r.groups = vec![vec![entry(1)], vec![entry(2)]];
    r.rows.ids[0] = Some(r.groups[0][0].id);
    r.rows.ids[1] = Some(r.groups[1][0].id);
    assert!(r.sources.is_empty());
    assert!(!r.sidebar_needs_paint(true));
    assert!(r.sidebar_needs_paint(false));
    r.groups.swap(0, 1);
    assert!(r.sidebar_needs_paint(true));
    r.groups.swap(0, 1);
    r.groups[0][0].id.1 = 42;
    assert!(r.sidebar_needs_paint(true));
    r.groups[0][0].id.1 = 1;
    r.sidebar_dirty = true;
    assert!(r.sidebar_needs_paint(true));
    r.sidebar_dirty = false;
    r.hot = Some(0);
    assert!(r.sidebar_needs_paint(true));
}

#[test]
fn portrait_sidebar_checks_only_the_rows_that_fit() {
    let mut r = rail();
    r.open = true;
    r.screen = rect(0, 0, 480, 600);
    r.scale = 1.;
    r.groups = (1..=4).map(|n| vec![entry(n)]).collect();
    assert_eq!(r.sidebar_capacity(), 3);
    assert_eq!(r.compact_count(), 3);
    let target = r.return_slot();
    assert_eq!((target.top + target.bottom) / 2, 300 - r.pitch());
    for (id, g) in r.rows.ids.iter_mut().take(3).zip(&r.groups) {
        *id = Some(g[0].id);
        r.sources.push(g[0].id);
    }
    assert!(!r.sidebar_needs_paint(true));
    assert!(!r.sidebar_needs_paint(false));
    r.groups.remove(1);
    assert!(r.sidebar_needs_paint(true));
    assert!(r.sidebar_needs_paint(false));
}

#[test]
fn title_bounds_and_group_count_invalidate_icon_labels() {
    let mut groups = vec![vec![entry(1)]];
    let mut window = entry(1);
    assert!(!reconcile(&mut groups, vec![window.clone()]));
    window.bounds = rect(-250, 20, 800, 600);
    assert!(!reconcile(&mut groups, vec![window.clone()]));
    assert_eq!(groups[0][0].bounds, window.bounds);
    window.title.push('!');
    assert!(reconcile(&mut groups, vec![window.clone()]));
    window.bounds.right += 1;
    assert!(reconcile(&mut groups, vec![window.clone()]));
    let mut peer = entry(2);
    peer.app.clone_from(&window.app);
    assert!(reconcile(&mut groups, vec![window.clone(), peer]));
    assert_eq!(groups.len(), 1);
    assert!(reconcile(&mut groups, vec![window.clone()]));
    assert!(!reconcile(&mut groups, vec![window]));
}

#[test]
fn member_changes_refresh_both_modes_without_replacing_the_representative() {
    let mut r = rail();
    let lead = entry(1);
    let peer = entry(2);
    r.open = true;
    r.groups = vec![vec![lead.clone(), peer.clone()]];
    r.rows.ids[0] = Some(lead.id);
    cached_preview(&mut r, lead.id);
    r.sync_groups(vec![lead.clone(), peer.clone()]);
    for icons_only in [true, false] {
        assert!(!r.sidebar_needs_paint(icons_only));
    }
    r.sync_groups(vec![lead.clone()]);
    for icons_only in [true, false] {
        assert!(r.sidebar_needs_paint(icons_only));
    }
    r.sidebar_dirty = false;
    r.absent.push(Absent { id: peer.id, bounds: peer.bounds, layout: peer.layout, peer: Some(lead.id) });
    r.sync_groups(vec![lead.clone(), peer]);
    assert!(r.absent.is_empty());
    assert_eq!(r.groups.len(), 1);
    assert_eq!(r.groups[0].len(), 2);
    assert_eq!(r.sources, [lead.id]);
    for icons_only in [true, false] {
        assert!(r.sidebar_needs_paint(icons_only));
    }
}

#[test]
fn inserted_and_cached_previews_match_every_visible_row_in_one_pass() {
    fn tagged(e: &Entry) -> Fan {
        let mut fan = preview();
        fan.source.0 = e.id.1 as i32;
        fan
    }

    fn permutations(rows: &mut [Entry], at: usize) {
        if at < rows.len() {
            for next in at..rows.len() {
                rows.swap(at, next);
                permutations(rows, at + 1);
                rows.swap(at, next);
            }
            return;
        }
        for kept in 1..rows.len() {
            let cached: Vec<_> = (1..=kept as u32).map(entry).collect();
            let mut sources: Vec<_> = cached.iter().map(|e| e.id).collect();
            let mut thumbs: Vec<_> = cached.iter().map(tagged).collect();
            order_previews(&mut sources, &mut thumbs, rows.iter(), |e| {
                assert!(e.id.1 > kept as u32, "re-registered an existing preview");
                Some(tagged(e))
            });
            assert!(sources.iter().copied().eq(rows.iter().map(|e| e.id)));
            assert_eq!(thumbs.len(), rows.len());
            for (fan, e) in thumbs.iter().zip(rows.iter()) {
                assert_eq!(fan.source.0, e.id.1 as i32);
            }
        }
    }

    // 例如只保留 A 时，先追加 B、C 再交换 A 会把 [B,C,A] 排成 [C,B,A]。
    for count in 3..=6 {
        let mut rows: Vec<_> = (1..=count).map(entry).collect();
        permutations(&mut rows, 0);
    }
}

#[test]
fn lost_sources_and_deferred_previews_keep_their_distinct_slots() {
    let rows = [entry(1), entry(2), entry(2), entry(3)];
    let mut sources = vec![entry(4).id, rows[3].id];
    let mut thumbs = vec![preview(), preview()];
    order_previews(&mut sources, &mut thumbs, rows.iter(), |e| match e.id.1 {
        1 => None,
        2 => Some(Fan::deferred(Instant::now())),
        _ => panic!("existing registration must be reused"),
    });
    assert_eq!(sources, [rows[1].id, rows[3].id]);
    assert_eq!(thumbs.len(), 2);
    assert!(thumbs[0].retry_after.is_some());
    assert!(thumbs[1].retry_after.is_none());
}

#[test]
fn only_the_failed_preview_switches_to_a_flat_surface() {
    let mut r = rail();
    cached_preview(&mut r, entry(1).id);
    cached_preview(&mut r, entry(2).id);
    let now = Instant::now();
    let mut fallback = preview();
    fallback.source = (320, 240);
    assert!(r.thumbs[0].submit(now, |fan| fan.source == (320, 240), || Some(fallback)));
    assert_eq!(r.thumbs[0].source, (320, 240));
    assert!(r.thumbs[0].retry_after.is_none());
    assert!(r.thumbs[0].submit(now, |_| true, || panic!("unexpected second fallback")));
    assert_eq!(r.thumbs[1].source, (800, 600));
    assert!(r.thumbs[1].retry_after.is_none());
}

#[test]
fn unavailable_previews_clear_the_cache_and_wait_before_retrying() {
    let now = Instant::now();
    for fallback in [None, Some(preview())] {
        let mut fan = preview();
        fan.last = Some((rect(0, 0, 40, 40), 0, 255));
        assert!(!fan.submit(now, |_| false, || fallback));
        assert!(fan.last.is_none());
        assert!(fan.parts.is_empty());
        assert!(!fan.retry_due(now));
        assert!(!fan.submit(now, |_| panic!("premature paint"), || panic!("early retry")));
        assert!(fan.retry_due(now + Fan::RETRY_DELAY));
    }
}

#[test]
fn live_sidebar_retries_on_the_next_event_after_the_deadline() {
    let mut r = rail();
    r.open = true;
    r.groups = vec![vec![entry(1)]];
    cached_preview(&mut r, entry(1).id);
    assert!(!r.sidebar_needs_paint(false));
    r.thumbs[0].retry_after = Some(Instant::now());
    assert!(r.sidebar_needs_paint(false));
    r.thumbs[0] = preview();
    assert!(!r.sidebar_needs_paint(false));
}

#[test]
fn invalid_registration_and_empty_previews_never_report_success() {
    assert!(Thumb::owned(0).is_none());
    assert!(!valid_rect(rect(-5, 3, 0, 10)));
    assert!(!valid_rect(rect(0, 3, 2, -1)));
    let destination = rect(-30, 3, 20, 10);
    assert!(valid_rect(destination));
    let mut fan = preview();
    fan.last = Some((destination, 0, 255));
    assert!(!fan.show(destination, 0., 255));
}
