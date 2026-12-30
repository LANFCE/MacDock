//! 扇形布局、卡片姿态和命中判定。屏幕坐标只在宿主边界做一次转换。
use super::Fan;
use crate::gfx::Surface;
use std::time::Instant;
use tiny_skia::{Point, Transform};
use windows::Win32::Foundation::{POINT, RECT};

const RADIUS: f32 = 640.0; // of the arc the cards' bottoms sit on
pub(super) const MAX_STEP: f32 = 12.0; // degrees between two cards
pub(super) const MAX_SPREAD: f32 = 64.0; // degrees from the first card to the last
const GAP: f32 = 18.0; // lowest card corner to the top of the icon
const LIFT: f32 = 30.0; // a hovered card moves out of the hand this far
const MARGIN: f32 = 44.0; // room for shadows and the lift around the cards

#[derive(Clone, Copy)]
pub(super) struct Pose {
    pub(super) x: f32, // window px of the card's centre line, at `cy` of its height (bottom: 1, middle: 0.5)
    pub(super) y: f32,
    cy: f32,
    pub(super) angle: f32,
    scale: f32,
    pub(super) alpha: f32,
}

pub(super) fn ease_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The angles of n cards, left to right, centred on 0.
pub(super) fn angles(n: usize) -> Vec<f32> {
    if n < 2 {
        return vec![0.0; n];
    }
    let step = MAX_STEP.min(MAX_SPREAD / (n - 1) as f32);
    (0..n).map(|i| (i as f32 - (n - 1) as f32 / 2.0) * step).collect()
}

/// How far a side dock's cards lean with the arc: mostly upright, so their titles read across.
const SIDE_TILT: f32 = 0.3;

/// Where a card at this angle on the arc around the pivot (radius r) sits, lifted (0..1) towards the
/// outside and turned a little upright. Above a bottom dock the cards stand on the arc like a hand of cards.
/// Beside a left or right dock the arc bows out sideways and the cards stay upright, leaning a little with it:
/// turned a quarter round with the arc, every title read from bottom to top.
pub(super) fn pose_on_arc(pivot: (f32, f32), r: f32, angle: f32, lift: f32, lift_px: f32, side: i8) -> Pose {
    let a = angle.to_radians();
    let d = r + lift * lift_px;
    let scale = 1.0 + 0.07 * lift;
    if side == 0 {
        let spin = angle * (1.0 - 0.3 * lift);
        return Pose { x: pivot.0 + d * a.sin(), y: pivot.1 - d * a.cos(), cy: 1.0, angle: spin, scale, alpha: 1.0 };
    }
    let dir = side as f32; // 1: out to the right, -1: out to the left
    let spin = dir * angle * SIDE_TILT * (1.0 - 0.3 * lift);
    Pose { x: pivot.0 + dir * d * a.cos(), y: pivot.1 + d * a.sin(), cy: 0.5, angle: spin, scale, alpha: 1.0 }
}

pub(super) fn transform(p: &Pose, w: f32, h: f32) -> Transform {
    Transform::from_translate(p.x, p.y)
        .pre_rotate(p.angle)
        .pre_scale(p.scale, p.scale)
        .pre_translate(-w / 2.0, -h * p.cy)
}

pub(super) fn corners(p: &Pose, w: f32, h: f32) -> [Point; 4] {
    let mut pts = [Point::from_xy(0.0, 0.0), Point::from_xy(w, 0.0), Point::from_xy(0.0, h), Point::from_xy(w, h)];
    transform(p, w, h).map_points(&mut pts);
    pts
}

impl Fan {
    pub(super) fn card_size(&self, i: usize) -> (f32, f32) {
        let c = &self.cards[i];
        (c.img.width() as f32, c.img.height() as f32)
    }

    /// Card i's pose now: coming out of the icon while opening, lifted when hovered.
    pub(super) fn pose(&self, i: usize) -> Pose {
        let n = self.cards.len();
        let c = &self.cards[i];
        let rest = pose_on_arc(self.pivot, RADIUS * self.s, c.angle, c.lift, LIFT * self.s, self.side);
        // the outer cards trail a little behind the middle ones
        let mid = (n as f32 - 1.0) / 2.0;
        let lag = if n > 1 { (i as f32 - mid).abs() / mid.max(1.0) * 0.3 } else { 0.0 };
        let t = ease_out((self.open - lag) / (1.0 - 0.3));
        if t >= 1.0 {
            return rest;
        }
        let ax = (self.anchor.left + self.anchor.right) as f32 / 2.0 - self.pos.0 as f32;
        let ay = self.anchor.top as f32 + (self.anchor.bottom - self.anchor.top) as f32 * 0.5 - self.pos.1 as f32;
        Pose {
            x: lerp(ax, rest.x, t),
            y: lerp(ay, rest.y, t),
            cy: rest.cy,
            angle: rest.angle * t,
            scale: lerp(0.22, rest.scale, t),
            alpha: (t * 1.8).min(1.0),
        }
    }

    /// 绘图正序和命中逆序共用同一遍历。当前置顶卡片只在最后出现一次。
    pub(super) fn order(&self) -> impl DoubleEndedIterator<Item = usize> {
        let top = self.top.filter(|&i| i < self.cards.len());
        (0..self.cards.len()).filter(move |&i| Some(i) != top).chain(top)
    }

    /// Card i where it rests in the hand, not lifted.
    pub(super) fn rest_pose(&self, i: usize) -> Pose {
        pose_on_arc(self.pivot, RADIUS * self.s, self.cards[i].angle, 0.0, LIFT * self.s, self.side)
    }

    fn contains(&self, i: usize, p: &Pose, x: f32, y: f32, slack: f32) -> bool {
        let (w, h) = self.card_size(i);
        let Some(inv) = transform(p, w, h).invert() else { return false };
        let mut pt = Point::from_xy(x, y);
        inv.map_point(&mut pt);
        pt.x >= -slack && pt.x <= w + slack && pt.y >= -slack && pt.y <= h + slack
    }

    /// The card under a window point, as drawn now, topmost first; slack px around each card counts too.
    pub(super) fn card_at(&self, x: f32, y: f32, slack: f32) -> Option<usize> {
        self.order().rev().find(|&i| self.contains(i, &self.pose(i), x, y, slack))
    }

    /// The card to lift for a window point. Judged against the cards at rest, which do not move, so lifting
    /// one never decides the hover by itself: with the moving cards, a card lifted out from under the pointer
    /// left it on its neighbour, which lifted in turn, and the two swapped back and forth. The hovered card
    /// stays hovered while the pointer is on it at rest or where it is lifted to.
    pub(super) fn hover_at(&self, x: f32, y: f32) -> Option<usize> {
        if let Some(h) = self.hovered.filter(|&h| h < self.cards.len()) {
            if self.contains(h, &self.rest_pose(h), x, y, 0.0) || self.contains(h, &self.pose(h), x, y, 0.0) {
                return Some(h);
            }
        }
        (0..self.cards.len()).rev().find(|&i| self.contains(i, &self.rest_pose(i), x, y, 0.0))
    }

    /// Lay the hand out in screen px with its pivot under the icon, lifted clear of it, kept on the monitor;
    /// sizes the window and resets the animation.
    pub(super) fn layout(&mut self, monitor: RECT) {
        let (s, anchor) = (self.s, self.anchor);
        // lay the hand out in screen px with its pivot under the icon, then lift it clear of the icon
        let rr = RADIUS * s;
        let side = self.side;
        let ax = (anchor.left + anchor.right) as f32 / 2.0;
        let ay = (anchor.top + anchor.bottom) as f32 / 2.0;
        let mut pivot = if side == 0 { (ax, rr) } else { (ax, ay) };
        let all = |pivot: (f32, f32), lift: f32| -> Vec<Point> {
            self.cards
                .iter()
                .flat_map(|c| {
                    corners(
                        &pose_on_arc(pivot, rr, c.angle, lift, LIFT * s, side),
                        c.img.width() as f32,
                        c.img.height() as f32,
                    )
                })
                .collect()
        };
        if side == 0 {
            let low = all(pivot, 0.0).iter().map(|p| p.y).fold(f32::MIN, f32::max);
            pivot.1 += anchor.top as f32 - GAP * s - low;
        } else if side > 0 {
            let edge = all(pivot, 0.0).iter().map(|p| p.x).fold(f32::MAX, f32::min);
            pivot.0 += anchor.right as f32 + GAP * s - edge;
        } else {
            let edge = all(pivot, 0.0).iter().map(|p| p.x).fold(f32::MIN, f32::max);
            pivot.0 += anchor.left as f32 - GAP * s - edge;
        }
        let mut pts = all(pivot, 0.0);
        pts.extend(all(pivot, 1.0));
        let m = MARGIN * s;
        let (mut l, mut t, mut rt, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in &pts {
            (l, t, rt, b) = (l.min(p.x), t.min(p.y), rt.max(p.x), b.max(p.y));
        }
        (l, t, rt, b) = (l - m, t - m, rt + m, b + m);
        // keep it on the monitor
        let shift = if l < monitor.left as f32 {
            monitor.left as f32 - l
        } else if rt > monitor.right as f32 {
            monitor.right as f32 - rt
        } else {
            0.0
        };
        (l, rt) = (l + shift, rt + shift);
        pivot.0 += shift;
        if side != 0 {
            // beside the dock the hand reaches up and down from the icon: keep it on the monitor that way too
            let v = if t < monitor.top as f32 {
                monitor.top as f32 - t
            } else if b > monitor.bottom as f32 {
                (monitor.bottom as f32 - b).max(monitor.top as f32 - t)
            } else {
                0.0
            };
            (t, b) = (t + v, b + v);
            pivot.1 += v;
        }
        t = t.max(monitor.top as f32);
        self.low = anchor.top as f32 - GAP * s;
        self.pos = (l.floor() as i32, t.floor() as i32);
        self.size = ((rt - l).ceil().max(1.0) as u32, (b - t).ceil().max(1.0) as u32);
        self.pivot = (pivot.0 - self.pos.0 as f32, pivot.1 - self.pos.1 as f32);
        self.open = if self.motion { 0.0 } else { 1.0 };
        self.closing = false;
        self.hovered = None;
        self.top = None;
        self.off_since = None;
        self.last = Instant::now();
        self.surface = Surface::new(self.size.0, self.size.1);
        self.drawn = false;
    }

    /// The pointer is on the fan, the icon, or the way from one to the other.
    pub(super) fn pointer_near(&self, p: POINT) -> bool {
        let s = self.s;
        let a = &self.anchor;
        let (x, y) = (p.x as f32, p.y as f32);
        let pad = 6.0 * s;
        if x >= a.left as f32 - pad
            && x <= a.right as f32 + pad
            && y >= a.top as f32 - pad
            && y <= a.bottom as f32 + pad
        {
            return true;
        }
        let lane = 24.0 * s;
        let along = match self.side {
            1 => {
                x >= a.right as f32
                    && x <= a.right as f32 + lane + 80.0 * s
                    && y >= a.top as f32 - lane
                    && y <= a.bottom as f32 + lane
            }
            -1 => {
                x <= a.left as f32
                    && x >= a.left as f32 - lane - 80.0 * s
                    && y >= a.top as f32 - lane
                    && y <= a.bottom as f32 + lane
            }
            _ => {
                x >= a.left as f32 - lane && x <= a.right as f32 + lane && y >= self.low - 40.0 * s && y <= a.top as f32
            }
        };
        if along {
            return true;
        }
        self.card_at(x - self.pos.0 as f32, y - self.pos.1 as f32, 18.0 * s).is_some()
    }
}
