//! 保持同一应用内的窗口轮换顺序，不依赖窗口枚举顺序。
/// The window a click goes to from `cur`: the next one in the ring that is still there, round and round.
/// None when `cur` is not in the ring or no other window is left.
pub(super) fn next_in_ring(ring: &[isize], cur: isize, alive: impl Fn(isize) -> bool) -> Option<isize> {
    let at = ring.iter().position(|&h| h == cur)?;
    (1..ring.len()).map(|k| ring[(at + k) % ring.len()]).find(|&h| alive(h))
}

/// Keep `ring` to the windows that are still there, in the order it has them, with new ones at the end.
pub(super) fn update_ring(ring: &mut Vec<isize>, now: &[isize]) {
    ring.retain(|h| now.contains(h));
    for h in now {
        if !ring.contains(h) {
            ring.push(*h);
        }
    }
}

#[cfg(test)]
mod ring_tests {
    use super::{next_in_ring, update_ring};

    #[test]
    fn a_click_steps_through_every_window_and_comes_round() {
        let ring = [10, 20, 30];
        let all = |_| true;
        assert_eq!(next_in_ring(&ring, 10, all), Some(20));
        assert_eq!(next_in_ring(&ring, 20, all), Some(30));
        assert_eq!(next_in_ring(&ring, 30, all), Some(10));
        // a window that closed since the last refresh is stepped over
        assert_eq!(next_in_ring(&ring, 10, |h| h != 20), Some(30));
        // nothing else left, or the window in front is not one of them: no step
        assert_eq!(next_in_ring(&ring, 10, |h| h == 10), None);
        assert_eq!(next_in_ring(&ring, 99, all), None);
        assert_eq!(next_in_ring(&[10], 10, all), None);
    }

    #[test]
    fn the_ring_keeps_its_order_when_focus_reshuffles_the_windows() {
        let mut ring = Vec::new();
        update_ring(&mut ring, &[3, 2, 1]);
        assert_eq!(ring, [3, 2, 1]);
        // focus moved (z-order changed): same order
        update_ring(&mut ring, &[1, 3, 2]);
        assert_eq!(ring, [3, 2, 1]);
        // one closed, one opened: the new one goes last
        update_ring(&mut ring, &[4, 1, 3]);
        assert_eq!(ring, [3, 1, 4]);
        update_ring(&mut ring, &[]);
        assert!(ring.is_empty());
    }
}
