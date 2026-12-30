use super::*;

/// cargo test --release genie_bench -- --ignored --nocapture
#[test]
#[ignore]
fn genie_bench() {
    let tex = Pixmap::new(1024, 640).unwrap();
    let win = R { x: 200.0, y: 100.0, w: 1800.0, h: 1100.0 };
    let icon = R { x: 1200.0, y: 1500.0, w: 64.0, h: 64.0 };
    let area = win.union(&icon);
    let (w, h) = (area.w as usize + 2, area.h as usize + 2);
    let mut buf = vec![0u8; w * h * 4];
    let frames = 60;
    let mut worst = 0.0f64;
    let t0 = Instant::now();
    for f in 0..frames {
        let p = f as f64 / (frames - 1) as f64;
        let rows = shape(win, icon, p);
        let s = Instant::now();
        raster(&mut buf, w, area.x, area.y, w, h, &rows, &tex);
        worst = worst.max(s.elapsed().as_secs_f64() * 1000.0);
    }
    let avg = t0.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    println!("raster avg {avg:.2} ms, worst {worst:.2} ms");
}

/// Cost of a shrunk and a full snapshot of a 1920x1040 area. cargo test --release grab_bench -- --ignored --nocapture
#[test]
#[ignore]
fn grab_bench() {
    let r = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
    for w in [1024, SNAP_W] {
        let _ = grab(r, w);
        let t = Instant::now();
        let n = 10;
        let mut px = 0;
        for _ in 0..n {
            px = grab(r, w).unwrap().width();
        }
        println!("max {w}: {px} px wide, {:.1} ms", t.elapsed().as_secs_f64() * 1e3 / n as f64);
    }
}

/// PrintWindow snapshots of every Windows Terminal window, covered or not; saves them to $OUT_DIR_SNAPS.
/// cargo test --release window_grab -- --ignored --nocapture
#[test]
#[ignore]
fn window_grab() {
    let out = std::env::var("OUT_DIR_SNAPS").unwrap_or(".".into());
    let mut wins: Vec<HWND> = Vec::new();
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
        let v = &mut *(l.0 as *mut Vec<HWND>);
        let mut c = [0u16; 64];
        let n = GetClassNameW(h, &mut c);
        if IsWindowVisible(h).as_bool() && String::from_utf16_lossy(&c[..n as usize]) == "CASCADIA_HOSTING_WINDOW_CLASS"
        {
            v.push(h);
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut wins as *mut _ as isize));
    }
    for (i, h) in wins.iter().enumerate() {
        let Some(r) = window_rect(*h) else { continue };
        let t = Instant::now();
        let img = grab_window(*h, r, SNAP_W);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        match img {
            Some(p) => {
                let f = format!("{out}/term{i}.png");
                crate::gfx::save_png(&f, p.width(), p.height(), p.data());
                println!("{i}: {}x{} in {ms:.1} ms -> {f}", p.width(), p.height());
            }
            None => println!("{i}: no image ({ms:.1} ms)"),
        }
    }
}

/// Several real Windows Terminal windows mid-genie in one GPU frame (as a dock minimize of the app draws
/// them), shown for a moment and grabbed off the screen to $SHOT.
/// cargo test --release multi_shot -- --ignored --nocapture
#[test]
#[ignore]
fn multi_shot() {
    let mut wins: Vec<HWND> = Vec::new();
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
        let v = &mut *(l.0 as *mut Vec<HWND>);
        let mut c = [0u16; 64];
        let n = GetClassNameW(h, &mut c);
        if IsWindowVisible(h).as_bool()
            && !IsIconic(h).as_bool()
            && String::from_utf16_lossy(&c[..n as usize]) == "CASCADIA_HOSTING_WINDOW_CLASS"
        {
            v.push(h);
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut wins as *mut _ as isize));
    }
    let order: Vec<isize> = front_first(&wins).iter().rev().map(|h| h.0 as isize).collect();
    let got = grab_windows(&order);
    let items: Vec<(Arc<Pixmap>, R)> =
        order.iter().filter_map(|k| got.iter().find(|g| g.0 == *k).map(|g| (Arc::new(g.1.clone()), g.2))).collect();
    println!("{} windows grabbed", items.len());
    let icon = R { x: 900.0, y: 1000.0, w: 64.0, h: 64.0 };
    let area = items.iter().fold(icon, |a, it| a.union(&it.1)).grow(MARGIN_MAX);
    let mut g = Gpu::new().expect("gpu");
    g.set_area(area.x as i32, area.y as i32, area.w as u32 + 2, area.h as u32 + 2).unwrap();
    let ps = [0.15, 0.4, 0.65];
    let ps = std::env::var("PS").ok().and_then(|v| v.parse::<f64>().ok()).map_or(ps, |v| [v; 3]);
    let looks: Vec<Look> = items.iter().map(|it| look_of(it.1)).collect();
    let rows: Vec<_> = items
        .iter()
        .zip(&looks)
        .enumerate()
        .map(|(i, (it, k))| shape(it.1.grow(k.margin as f64), icon, ps[i % 3]))
        .collect();
    let meshes: Vec<(&Arc<Pixmap>, &[(f64, f64, f64)], Look)> =
        items.iter().zip(&rows).zip(&looks).map(|((it, r), &k)| (&it.0, r.as_slice(), k)).collect();
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(400) {
        g.draw_many(&meshes, (area.x, area.y), 1.0, false).unwrap();
        unsafe {
            let _ = ShowWindow(g.hwnd, SW_SHOWNOACTIVATE);
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        }
    }
    let rc = RECT { left: area.x as i32, top: area.y as i32, right: area.right() as i32, bottom: area.bottom() as i32 };
    let shot = grab(rc, 4096).unwrap();
    let out = std::env::var("SHOT").unwrap_or("multi_shot.png".into());
    crate::gfx::save_png(&out, shot.width(), shot.height(), shot.data());
    println!("{}x{} -> {out}", shot.width(), shot.height());
}

/// A white window with a grey 1 px border over a light backdrop, dressed (corners, shadow) at progress
/// $PS, grabbed off the screen to $SHOT, to look at the corners and the shadow up close.
#[test]
#[ignore]
fn look_shot() {
    let solid = |w: u32, h: u32, c: u8, border: bool| {
        let mut pm = Pixmap::new(w, h).unwrap();
        let d = pm.data_mut();
        for y in 0..h {
            for x in 0..w {
                let e = border && (x == 0 || y == 0 || x == w - 1 || y == h - 1);
                let v = if e { 150 } else { c };
                let i = ((y * w + x) * 4) as usize;
                d[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        Arc::new(pm)
    };
    let win = R { x: 400.0, y: 200.0, w: 800.0, h: 500.0 };
    let icon = R { x: 760.0, y: 1000.0, w: 64.0, h: 64.0 };
    let area = win.union(&icon).grow(MARGIN_MAX);
    let (bg, img) = (solid(area.w as u32, area.h as u32, 225, false), solid(800, 500, 255, true));
    let p = std::env::var("PS").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    let k = look_of(win);
    println!("{k:?}");
    let back = vec![(area.x, area.right(), area.y), (area.x, area.right(), area.bottom())];
    let rows = shape(win.grow(k.margin as f64), icon, p);
    let mut g = Gpu::new().expect("gpu");
    g.set_area(area.x as i32, area.y as i32, area.w as u32, area.h as u32).unwrap();
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(400) {
        g.draw_many(&[(&bg, &back, Look::flat(area.w, area.h)), (&img, &rows, k)], (area.x, area.y), 1.0, false)
            .unwrap();
        unsafe {
            let _ = ShowWindow(g.hwnd, SW_SHOWNOACTIVATE);
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        }
    }
    let rc = RECT { left: area.x as i32, top: area.y as i32, right: area.right() as i32, bottom: area.bottom() as i32 };
    let shot = grab(rc, 4096).unwrap();
    let out = std::env::var("SHOT").unwrap_or("look_shot.png".into());
    crate::gfx::save_png(&out, shot.width(), shot.height(), shot.data());
    println!("{}x{} -> {out}", shot.width(), shot.height());
}

/// Frame steps of the DWM refresh clock against Instant::now(), both sampled after DwmFlush plus some
/// uneven work, as the main loop does. cargo test --release vblank_steps -- --ignored --nocapture
#[test]
#[ignore]
fn vblank_steps() {
    let (mut vs, mut is) = (Vec::new(), Vec::new());
    for i in 0..240 {
        unsafe {
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        }
        let spin = Instant::now();
        while spin.elapsed() < Duration::from_micros((i * 7919 % 2500) as u64) {}
        vs.push(next_vblank().unwrap().0);
        is.push(Instant::now());
    }
    let per = next_vblank().unwrap().1 * 1e3;
    let dev = |d: Vec<f64>| {
        let m = d.iter().map(|x| (x - per).abs()).fold(0.0, f64::max);
        let skips = d.iter().filter(|x| **x > per * 1.5).count();
        (m, skips)
    };
    let v = dev(vs.windows(2).map(|w| (w[1] - w[0]) * 1e3).collect());
    let i = dev(is.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1e3).collect());
    println!(
        "refresh {per:.3} ms; vblank clock: max step error {:.3} ms ({} skips); Instant: {:.3} ms ({} skips)",
        v.0, v.1, i.0, i.1
    );
}

/// Puts a GPU genie frame (p = 0.35) on screen for a moment and saves a screen grab of it.
/// cargo test --release gpu_shot -- --ignored --nocapture
#[test]
#[ignore]
fn gpu_shot() {
    let mut tex = Pixmap::new(512, 320).unwrap();
    for (i, px) in tex.data_mut().chunks_mut(4).enumerate() {
        let (x, y) = (i % 512, i / 512);
        let check = ((x / 32 + y / 32) % 2) as u8 * 120;
        px.copy_from_slice(&[(x / 2) as u8, check + 60, (y * 255 / 320) as u8, 255]);
    }
    let img = Arc::new(match std::env::var("SNAP") {
        Ok(f) => unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
            crate::gfx::image_file(&f, 4096).unwrap()
        },
        Err(_) => tex,
    });
    let win = R { x: 0.0, y: 29.0, w: 2560.0, h: 1473.0 };
    let icon = R { x: 1100.0, y: 1500.0, w: 80.0, h: 80.0 };
    let area = win.union(&icon);
    let mut g = Gpu::new().expect("gpu");
    g.set_area(area.x as i32, area.y as i32, area.w as u32 + 2, area.h as u32 + 2).unwrap();
    let t = Instant::now();
    let mut n = 0;
    while t.elapsed() < Duration::from_millis(400) {
        g.draw(&img, &shape(win, icon, 0.35), (area.x, area.y), 1.0).unwrap();
        unsafe {
            let _ = ShowWindow(g.hwnd, SW_SHOWNOACTIVATE);
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        }
        n += 1;
    }
    println!("{n} frames in 400 ms");
    let rc = RECT { left: area.x as i32, top: area.y as i32, right: area.right() as i32, bottom: area.bottom() as i32 };
    let shot = grab(rc, 4096).unwrap();
    let out = std::env::var("SHOT").unwrap_or("gpu_shot.png".into());
    std::fs::write(&out, shot.data()).unwrap();
    println!("{}x{}", shot.width(), shot.height());
    println!("saved {out}");
}

/// At p = 0 the mesh is the window itself: output must match the texture scaled 1:1.
#[test]
fn identity_matches_texture() {
    let mut tex = Pixmap::new(64, 32).unwrap();
    for (i, px) in tex.data_mut().chunks_mut(4).enumerate() {
        px.copy_from_slice(&[(i % 64 * 4) as u8, (i / 64 * 8) as u8, 77, 255]);
    }
    let win = R { x: 10.0, y: 20.0, w: 64.0, h: 32.0 };
    let icon = R { x: 30.0, y: 200.0, w: 16.0, h: 16.0 };
    let rows = shape(win, icon, 0.0);
    let (w, h) = (100usize, 80usize);
    let mut buf = vec![0u8; w * h * 4];
    raster(&mut buf, w, 0.0, 0.0, w, h, &rows, &tex);
    for (x, y) in [(10usize, 20usize), (40, 30), (73, 51), (20, 45)] {
        let o = (y * w + x) * 4;
        let t = ((y - 20) * 64 + (x - 10)) * 4;
        for c in 0..4 {
            assert!(
                (buf[o + c] as i32 - tex.data()[t + c] as i32).abs() <= 1,
                "({x},{y}) c{c}: {} vs {}",
                buf[o + c],
                tex.data()[t + c]
            );
        }
    }
    assert_eq!(&buf[(19 * w + 40) * 4..(19 * w + 40) * 4 + 4], &[0, 0, 0, 0]);
}
