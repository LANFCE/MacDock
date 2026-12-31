//! 底部程序坞控制条几何布局、展开/抬升计算与命中测试。

use super::Button::{self, Desktop, Lock, Next, Overview, PlayPause, Previous, Snip, System};

// Leave the capsule's curved end clear, including both crossfade frames.
pub(in crate::dock) const MENU_SEGMENT: usize = 6;

#[derive(Clone, Copy)]
pub(in crate::dock) struct Layout {
    pub(super) left: f64,
    pub(super) right: f64,
    pub(super) cy: f64,
    pub(super) pitch: f64,
    pub(super) height: f64,
    pub(super) free: f64,
    pub(super) room: f64,
    pub(super) extra: f64,
    pub(super) wing: f64,
    pub(super) rise: f64,
    pub(super) compact: bool,
    pub(super) weights: [f32; 4],
    pub(super) status: f64,
    pub(super) solo: bool,
}

impl Layout {
    pub(in crate::dock) fn new(width: f64, cy: f64, plate_h: f64, free: f64) -> Option<Self> {
        let height = plate_h.clamp(34., 64.);
        let pitch = (height - 4.).min(44.);
        let inset = ((free - 3. * pitch - 12.) * 0.32).clamp(12., 22.);
        if free < inset + 3. * pitch + 26. {
            return None;
        }
        let anchor = free - 8.;
        Some(Self {
            left: anchor - 3. * pitch - 12.,
            right: width - anchor,
            cy,
            pitch,
            height,
            free,
            room: free - 3. * pitch - 36.,
            extra: 0.,
            wing: 0.,
            rise: 0.,
            compact: false,
            weights: [1.; 4],
            status: 0.,
            solo: false,
        })
    }

    pub(in crate::dock) fn for_dock(
        width: f64,
        cy: f64,
        h: f64,
        free: f64,
        weights: [f32; 4],
        status: bool,
    ) -> Option<Self> {
        if !status {
            return Self::new(width, cy, h, free).map(|l| l.actions(weights));
        }
        if free < 88. {
            return None;
        }
        let mut l = Self::new(width, cy, h, free.max(220.))?;
        l.solo = Self::new(width, cy, h, free).is_none();
        l.free = free;
        l.right = width - free + 8.;
        l.weights = weights;
        let buttons = weights.iter().filter(|&&v| v > 0.).count().min(2) as f64 * l.pitch;
        l.status = if free >= 242. + buttons { 212. } else { 58. };
        if free < l.status + buttons + 30. {
            l.weights = [0.; 4];
        }
        Some(l)
    }
    pub(in crate::dock) fn music_controls(mut self, visible: bool) -> Self {
        // Reuse the right-only layout used on a narrow screen. Enabling the
        // setting must not force the player onto a screen where it won't fit.
        self.solo |= !visible;
        self
    }

    pub(in crate::dock) fn compact_status(self) -> bool {
        self.status < 100.
    }
    pub(in crate::dock) fn segment_center(self, index: usize) -> f64 {
        self.right
            + if self.compact_status() || index == 0 {
                44. // 折叠入口复用时钟区域。
            } else {
                79. + 30. * (index - 1) as f64
            }
    }
    pub(in crate::dock) fn segment(self, x: f64) -> usize {
        if x - self.right < 24. {
            return MENU_SEGMENT;
        }
        if self.compact_status() {
            return 0;
        }
        (((x - self.right - 64.) / 30.).floor() as i32 + 1).clamp(0, 5) as usize
    }
    pub fn wave_visible(self) -> bool {
        self.extra >= 118. && self.height >= 43.
    }

    pub(in crate::dock) fn can_expand(self) -> bool {
        self.room >= 48.
    }

    pub(in crate::dock) fn expanded(mut self, available: bool) -> Self {
        if self.solo {
            return self;
        }
        if !available {
            self.compact = true;
            self.left += self.pitch * 0.54;
        }
        if available && self.can_expand() {
            self.extra = self.room.min(172.);
            self.left -= self.extra;
        }
        self
    }

    pub(in crate::dock) fn actions(mut self, weights: [f32; 4]) -> Self {
        self.weights = weights;
        self
    }
    pub(super) fn spaces(self) -> [f32; 4] {
        let mut n = 0;
        self.weights.map(|v| {
            if v > 0. {
                n += 1;
            }
            if n <= 2 {
                v
            } else {
                v * (self.wing as f32 * 2. - (n - 3) as f32).clamp(0., 1.)
            }
        })
    }
    pub fn extend(mut self, t: f32) -> Self {
        if self.free >= self.status + self.weights.iter().filter(|&&x| x > 0.).count() as f64 * self.pitch + 36. {
            self.wing = t.clamp(0., 1.025) as f64;
        }
        self
    }

    pub fn lift(mut self, t: f32) -> Self {
        let room = (self.cy - self.height * 0.5 - 4.).min(94.);
        if room >= 58. && self.extra > 0. && self.height >= 43. {
            self.rise = room * t.clamp(0., 1.) as f64;
        }
        self
    }

    // Reserve the bottom row for controls, including their hover and hit areas.
    pub(super) fn player_header(self) -> (f32, Option<(f32, f32)>) {
        let room = (self.cy - self.height * 0.5 - 4.).clamp(58., 94.) as f32;
        let scale = ((room - 13.) / 78.).min(1.);
        let y = self.rise as f32 - 9.;
        let alpha = ((y - 76. * scale) / 2.).clamp(0., 1.);
        (scale, (alpha > 0.).then_some((y, alpha)))
    }

    pub(super) fn spacing(self, idx: usize) -> f64 {
        if idx == 0 && self.compact {
            self.pitch * 0.82
        } else if idx == 0 && self.extra > 0. {
            self.pitch.min(((self.pitch * 3. + self.extra - 2. * self.height) / 3.).max(24.))
        } else {
            self.pitch
        }
    }

    pub(super) fn width(self, idx: usize) -> f64 {
        if idx == 0 {
            12. + (if self.extra > 0. { self.pitch } else { self.spacing(0) }) * 3. + self.extra
        } else {
            let n = self.spaces().iter().sum::<f32>() as f64;
            if self.status > 0. {
                self.status + 12. + self.pitch * n
            } else {
                12. * n.min(1.) + self.pitch * n
            }
        }
    }

    pub fn over_heart(self, x: f64, y: f64) -> bool {
        self.extra > 0. && (x - self.left - self.width(0) + self.height * 0.46).hypot(y - self.cy) <= self.height * 0.37
    }

    pub fn over_song(self, x: f64, y: f64) -> bool {
        self.extra > 0.
            && (self.cy - self.height * 0.5 - self.rise..=self.cy + self.height * 0.5).contains(&y)
            && (self.left..=self.free - 8.).contains(&x)
    }

    /// 显示时保留两翼和通往主托板的短间隙。按钮禁用、播放器未连接
    /// 或刚从下沿滑出时也能停留，实际点击仍只认当前按钮和能力。
    pub(in crate::dock) fn holds_open(self, x: f64, y: f64, plate: (f64, f64), bottom: f64) -> bool {
        if y > bottom {
            return false;
        }
        if y < self.cy - self.height * 0.5 {
            return self.over_song(x, y);
        }
        (!self.solo && (self.left..=plate.0).contains(&x))
            || (self.width(1) > 0. && (plate.1..=self.right + self.width(1)).contains(&x))
    }

    pub fn light_at(self, x: f64, y: f64) -> Option<(usize, f32, f32)> {
        if self.over_song(x, y) {
            return Some((0, (x - self.left) as f32, (y - self.cy + self.height * 0.5 + self.rise) as f32));
        }
        if (y - self.cy).abs() > self.height * 0.5 {
            return None;
        }
        for (idx, (start, _)) in self.groups().into_iter().enumerate() {
            if idx == 0 && self.solo {
                continue;
            }
            let left = if idx == 0 { self.left } else { start };
            let width = self.width(idx);
            if (left..=left + width).contains(&x) {
                return Some((idx, (x - left) as f32, (y - self.cy + self.height * 0.5) as f32));
            }
        }
        None
    }

    pub(super) fn transport(self) -> f64 {
        if self.extra == 0. {
            0.
        } else {
            (self.width(0) - 12. - 3. * self.spacing(0)) * 0.5
        }
    }

    pub(super) fn groups(self) -> [(f64, &'static [Button]); 2] {
        [
            (self.left + self.transport(), &[Previous, PlayPause, Next]),
            (
                self.right,
                if self.wing > 0. || self.weights != [1.; 4] {
                    &[Desktop, Overview, Snip, Lock]
                } else {
                    &[Desktop, Overview]
                },
            ),
        ]
    }

    pub(in crate::dock) fn hit(self, x: f64, y: f64) -> Option<Button> {
        if (y - self.cy).abs() > self.height * 0.5 - 2. {
            return None;
        }
        for (idx, (start, buttons)) in self.groups().into_iter().enumerate() {
            if idx == 0 && self.solo {
                continue;
            }
            if idx == 1 && self.status > 0. && x >= start && x < start + self.status + 6. {
                return Some(System);
            }
            let dx = x - start - 6. - if idx == 1 { self.status } else { 0. };
            if dx >= 0. {
                if idx == 1 {
                    let mut end = 0.;
                    for (i, space) in self.spaces().into_iter().enumerate() {
                        end += space as f64 * self.pitch;
                        if dx < end {
                            return buttons.get(i).copied().filter(|_| {
                                space >= 0.99
                                    && (i < 2
                                        || self.wing >= 0.99
                                        || self.weights[..i].iter().filter(|&&x| x > 0.).count() < 2)
                            });
                        }
                    }
                    continue;
                }
                let i = (dx / self.spacing(idx)) as usize;
                if let Some(&b) = buttons.get(i) {
                    return Some(b);
                }
            }
        }
        None
    }
}

#[test]
fn system_strip_layout() {
    for (free, compact) in [(96., true), (240., true), (360., false)] {
        let l = Layout::for_dock(1920., 64., 53., free, [1.; 4], true).unwrap().extend(1.);
        assert_eq!(l.compact_status(), compact);
        assert!(l.right + l.width(1) <= 1920.);
        assert_eq!(l.hit(l.right + 15., 64.), Some(System));
        assert_eq!(l.segment(l.right + 15.), MENU_SEGMENT);
        assert_eq!(l.segment(l.right + 24.), 0);
        assert_eq!(l.hit(l.right + 24., 64.), Some(System));
        for i in 0..=5 {
            assert_eq!(l.segment(l.segment_center(i)), if compact { 0 } else { i });
        }
        assert_eq!(l.segment_center(2), l.right + if compact { 44. } else { 109. });
    }
}

#[test]
fn expanded_track_keeps_hit_boxes_aligned() {
    let panel = Layout::new(1920., 80., 61., 350.).unwrap().expanded(true);
    assert!(panel.extra > 150.);
    for free in 216..=350 {
        let l = Layout::new(1920., 80., 61., free as f64).unwrap().expanded(true);
        assert!(l.extra > 0. && l.left >= 0.);
        assert!(l.left + l.width(0) <= free as f64);
        for (j, btn) in [Previous, PlayPause, Next].into_iter().enumerate() {
            let x = l.left + l.transport() + 6. + l.spacing(0) * (j as f64 + 0.5);
            assert_eq!(l.hit(x, 80.), Some(btn));
            assert!(!l.over_heart(x, 80.));
        }
    }
    assert!(panel.over_heart(panel.left + panel.width(0) - panel.height * 0.46, 80.));
    assert!(!panel.over_heart(panel.left + panel.transport() + 6., 80.));
    assert!(panel.over_song(panel.left + 16., 80.));
    assert!(!panel.over_song(960., 80.));
    assert_eq!(panel.left + panel.extra + 12. + 3. * panel.pitch, 1920. - panel.right);
    assert_eq!(panel.hit(panel.left + panel.transport() + 6. + 2.5 * panel.pitch, 80.), Some(Next));
    assert_eq!(panel.hit(panel.left + 16., 80.), None);
    assert_eq!(panel.hit(panel.left + panel.transport() + 6. + 1.5 * panel.pitch, 80.), Some(PlayPause));
    assert!(panel.left + panel.extra + 12. + 3. * panel.pitch < 350.);
    assert_eq!(Layout::new(1280., 80., 61., 200.).unwrap().expanded(true).extra, 0.);
}

#[test]
fn extra_actions_follow_visible_glass() {
    let p = Layout::new(1920., 80., 61., 320.).unwrap();
    for (i, btn) in [Desktop, Overview, Snip, Lock].into_iter().enumerate() {
        let x = p.right + 6. + (i as f64 + 0.5) * p.pitch;
        assert_eq!(p.extend(1.).hit(x, 80.), Some(btn));
        assert_eq!(p.extend(0.7).hit(x, 80.), (i < 2).then_some(btn));
        assert!(p.extend(1.).light_at(x, 80.).is_some());
    }
    assert_eq!(Layout::new(1280., 80., 61., 200.).unwrap().extend(1.).wing, 0.);
    let q = p.expanded(false);
    assert!(q.width(0) < p.width(0));
    assert_eq!(q.hit(q.left + q.width(0) / 2., 80.), Some(PlayPause));
}

#[test]
fn all_right_masks_pack_and_hit() {
    for mask in 0..16 {
        let p = Layout::new(1600., 80., 61., 360.)
            .unwrap()
            .actions(std::array::from_fn(|i| ((mask >> i) & 1) as f32))
            .extend(1.);
        let mut n = 0;
        for (i, b) in [Desktop, Overview, Snip, Lock].into_iter().enumerate() {
            if mask & (1 << i) != 0 {
                assert_eq!(p.hit(p.right + 6. + (n as f64 + 0.5) * p.pitch, 80.), Some(b));
                n += 1;
            }
        }
        assert_eq!(p.width(1), if n == 0 { 0. } else { 12. + p.pitch * n as f64 });
    }
}

#[test]
fn buttons_match_drawn_positions_and_fold_on_narrow_screens() {
    assert!(Layout::new(1280., 80., 61., 110.).is_none());
    let p = Layout::new(1920., 80., 61., 320.).unwrap();
    for (start, buttons) in p.groups() {
        for (i, &button) in buttons.iter().enumerate() {
            let x = start + 6. + (i as f64 + 0.5) * p.pitch;
            assert_eq!(p.hit(x, 80.), Some(button));
            assert_eq!(p.hit(x, 51.), None);
        }
    }
    assert_eq!(p.hit(960., 80.), None);
}

#[test]
fn controls_hold_auto_hide_even_when_no_action_is_available() {
    for free in [198., 330.] {
        let base = Layout::new(1200., 110., 62., free).unwrap();
        let plate = (free + 80., 1200. - free - 80.);
        for l in [base.expanded(false), base.expanded(true).lift(1.)] {
            for i in 0..3 {
                let x = l.left + l.transport() + 6. + (i as f64 + 0.5) * l.spacing(0);
                assert!(l.holds_open(x, 110., plate, 148.));
                assert!(l.holds_open(x, 147., plate, 148.));
                assert!(!l.holds_open(x, 149., plate, 148.));
            }
            let gap = (l.left + l.width(0) + plate.0) * 0.5;
            assert!(l.holds_open(gap, 110., plate, 148.));
            assert_eq!(l.hit(gap, 110.), None);
            assert!(l.holds_open(l.right + 2., 110., plate, 148.));
            assert!(!l.holds_open(l.left - 4., 110., plate, 148.));
            assert!(!l.holds_open(gap, 70., plate, 148.));
            assert!(!l.music_controls(false).holds_open(gap, 110., plate, 148.));
            assert!(!l.actions([0.; 4]).holds_open(l.right, 110., plate, 148.));
        }
    }
}

#[test]
fn player_progress_clears_hover_and_hit_area() {
    for height in 43..=64 {
        for room in 58..=94 {
            let h = height as f64;
            let base = Layout::new(1200., room as f64 + 4. + h * 0.5, h, 330.).unwrap().expanded(true);
            for i in 0..=40 {
                let l = base.lift(i as f32 / 40.);
                let (scale, bar) = l.player_header();
                if i == 40 {
                    assert!(bar.is_some());
                }
                if let Some((y, _)) = bar {
                    assert!(y >= 76. * scale);
                    let bottom = l.cy - h * 0.5 - l.rise + y as f64 + 3.;
                    assert_eq!(l.hit(l.left + l.width(0) * 0.5, bottom), None);
                    let radius = if h >= 46. { h * 0.262 + 0.35 } else { (l.spacing(0) - 6.) * 0.56 };
                    for dpi in [1.0_f64, 1.25, 1.5, 1.75, 2., 2.5, 3.] {
                        assert!(((l.cy - 1.7 - radius) * dpi).floor() - (bottom * dpi).ceil() >= 4.);
                    }
                }
            }
        }
    }
}

#[test]
fn player_lift_preserves_transport_and_heart() {
    let l = Layout::new(1200., 122., 61., 330.).unwrap().expanded(true);
    let x = l.left + l.width(0) * 0.5;
    for i in 0..=20 {
        let a = l.lift(i as f32 / 20.);
        assert_eq!(a.hit(x, l.cy), Some(PlayPause));
        assert!(a.over_heart(l.left + l.width(0) - 28., l.cy));
        assert!(a.over_song(x, l.cy - a.rise));
        assert!(a.cy - a.rise - l.height * 0.5 >= 4.);
        assert_eq!(a.hit(x, l.cy - 42.), None);
    }
}
