use windows::Win32::Foundation::RECT;
/// Detect a maximized borderless window that sized itself to `work` (width and height)
/// but anchored its top-left at `mon.top` instead of `work.top` when a top AppBar exists
/// (e.g. Sunlogin / AweSun `OrayUI`: top overlaps the menu bar and bottom leaves a matching gap).
pub(crate) fn top_appbar_shifted_rect(
    frame: RECT,
    mon: RECT,
    work: RECT,
    zoomed: bool,
    has_caption: bool,
) -> Option<RECT> {
    if !zoomed || has_caption || work.top <= mon.top {
        return None;
    }
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;
    let win_w = frame.right - frame.left;
    let win_h = frame.bottom - frame.top;
    let same = |a: i32, b: i32| (a - b).abs() <= 2;
    if same(frame.left, work.left) && same(frame.top, mon.top) && same(win_w, work_w) && same(win_h, work_h) {
        Some(work)
    } else {
        None
    }
}

// 仅供隔离评估。正式构建不链接此模块。记录由调用方按窗口、最大化周期持有，
// 不因位置回弹、SetWindowPos 失败或窗口短暂不可见而重置。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Request {
    hwnd: windows::Win32::Foundation::HWND,
    pid: u32,
    original: RECT,
    target: RECT,
}

#[derive(Default)]
struct Trial(Option<Request>);

impl Trial {
    fn submit(&mut self, request: Request, send: impl FnOnce(Request) -> bool) -> Option<bool> {
        if self
            .0
            .is_some_and(|prev| prev.hwnd == request.hwnd && prev.pid == request.pid && prev.target == request.target)
        {
            return None;
        }
        self.0 = Some(request);
        Some(send(request))
    }
}

#[test]
fn refused_or_reverted_request_is_not_reissued() {
    let work = RECT { top: 45, right: 1920, bottom: 1080, ..Default::default() };
    let mon = RECT { top: 0, ..work };
    let original = RECT { bottom: 1035, ..mon };
    let target = top_appbar_shifted_rect(original, mon, work, true, false).unwrap();
    let r = Request { hwnd: windows::Win32::Foundation::HWND(1usize as _), pid: 2, original, target };
    for result in [true, false] {
        let mut trial = Trial::default();
        assert_eq!(trial.submit(r, |_| result), Some(result));
        for _ in 0..100 {
            assert_eq!(trial.submit(r, |_| panic!()), None);
        }
        assert_eq!(trial.submit(Request { pid: 3, ..r }, |_| true), Some(true));
        let mut next_cycle = Trial::default();
        assert_eq!(next_cycle.submit(r, |_| true), Some(true));
    }
}
