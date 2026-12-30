//! 回收站是一个 Explorer 虚拟文件夹。只比较当前显示视图的 PIDL，
//! Arke 不提供 Explorer 视图，必须同时匹配进程和精确标题。不读取目录内容。
use crate::platform::window_class::ShellClass;
use windows::{
    core::{Interface, VARIANT},
    Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider, CLSCTX_LOCAL_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::{
            Shell::{
                Common::ITEMIDLIST, FOLDERID_RecycleBinFolder, IFolderView, ILIsEqual, IPersistFolder2, IShellBrowser,
                IShellWindows, SHGetKnownFolderIDList, SID_STopLevelBrowser, ShellWindows,
            },
            WindowsAndMessaging::{GetAncestor, IsHungAppWindow, IsIconic, IsWindowVisible, GA_ROOT},
        },
    },
};

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: 两种来源都由 COM 任务分配器分配。每个非空返回值仅归一个 Pidl 所有。
        unsafe {
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}

enum Source {
    Explorer(isize),
    Arke(String),
}

fn arke_matches(exe: &str, title: &str, expected: &str) -> bool {
    exe.eq_ignore_ascii_case("arke.exe") && title == expected && expected.ends_with(" - Arke")
}

fn alternate_view() -> Option<RecycleView> {
    use windows::{core::PCWSTR, Win32::UI::WindowsAndMessaging::FindWindowW};
    let local = super::display_name("shell:RecycleBinFolder");
    for name in local.as_deref().into_iter().chain(["回收站", "Recycle Bin"]) {
        let title = format!("{name} - Arke");
        let wide = super::wide(&title);
        // SAFETY: 只查询完全匹配的顶层标题；完整进程名及窗口归属由 window 复核。
        if let Ok(root) = unsafe { FindWindowW(None, PCWSTR(wide.as_ptr())) } {
            let view = RecycleView { root: root.0 as isize, source: Source::Arke(title), pid: super::window_pid(root) };
            if view.window().is_some() {
                return Some(view);
            }
        }
    }
    None
}

#[test]
fn ordinary_files_and_lookalikes_cannot_capture_the_bin_click() {
    let expected = "回收站 - Arke";
    assert!(arke_matches("Arke.exe", expected, expected));
    assert!(!arke_matches("Arke.exe", "下载 - Arke", expected));
    assert!(!arke_matches("Arke.exe", "副本 回收站 - Arke", expected));
    assert!(!arke_matches("editor.exe", expected, expected));
}

pub(crate) struct RecycleView {
    root: isize,
    source: Source,
    pid: u32,
}

impl RecycleView {
    pub(crate) fn window(&self) -> Option<HWND> {
        let root = HWND(self.root as _);
        // SAFETY: 异步结果可能迟到。重新核对进程、父子关系、活动标签与当前桌面。
        unsafe {
            if self.pid == 0
                || super::window_pid(root) != self.pid
                || !IsWindowVisible(root).as_bool()
                || IsHungAppWindow(root).as_bool()
            {
                return None;
            }
            match &self.source {
                Source::Explorer(child) => {
                    let view = HWND(*child as _);
                    if GetAncestor(view, GA_ROOT) != root
                        || ShellClass::of(root) != ShellClass::FileExplorer
                        || !IsWindowVisible(view).as_bool()
                    {
                        return None;
                    }
                }
                Source::Arke(expected) => {
                    let mut buf = [0u16; 256];
                    let n = windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(root, &mut buf).max(0) as usize;
                    if !arke_matches(&super::exe_name(self.pid)?, &String::from_utf16_lossy(&buf[..n]), expected) {
                        return None;
                    }
                }
            }
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(root, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).ok()?;
            (cloaked == 0).then_some(root)
        }
    }
}

unsafe fn match_view(list: &IShellWindows, index: i32, bin: &Pidl) -> Option<RecycleView> {
    let service: IServiceProvider = list.Item(&VARIANT::from(index)).ok()?.cast().ok()?;
    let browser: IShellBrowser = service.QueryService(&SID_STopLevelBrowser).ok()?;
    let view = browser.QueryActiveShellView().ok()?;
    let child = view.GetWindow().ok()?;
    let root = GetAncestor(child, GA_ROOT);
    let result =
        RecycleView { root: root.0 as isize, source: Source::Explorer(child.0 as isize), pid: super::window_pid(root) };
    result.window()?;
    let folder: IPersistFolder2 = view.cast::<IFolderView>().ok()?.GetFolder().ok()?;
    let current = Pidl(folder.GetCurFolder().ok()?);
    (!current.0.is_null() && ILIsEqual(current.0, bin.0).as_bool()).then_some(result)
}

fn rank(front: bool, minimized: bool) -> u8 {
    if minimized {
        1
    } else if front {
        3
    } else {
        2
    }
}

/// 在一次性 STA 上运行，慢速 Explorer 不阻塞动画。只返回值类型，严禁跨线程传递 COM 接口。
pub(crate) fn recycle_view(front: isize) -> Option<RecycleView> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    // SAFETY: 只在成功初始化 STA 后构造 Apartment；所有接口在销毁它之前释放。
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apt = Apartment;
        let alternate = alternate_view();
        if alternate.as_ref().is_some_and(|v| v.root == front) {
            return alternate;
        }
        let bin = Pidl(SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None).ok()?);
        if bin.0.is_null() {
            return None;
        }
        let Ok(list): windows::core::Result<IShellWindows> = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)
        else {
            return alternate;
        };
        let mut score = alternate.as_ref().map_or(0, |v| rank(false, IsIconic(HWND(v.root as _)).as_bool()));
        let mut best = alternate;
        for i in 0..list.Count().unwrap_or_default() {
            let Some(view) = match_view(&list, i, &bin) else { continue };
            let value = rank(view.root == front, IsIconic(HWND(view.root as _)).as_bool());
            if value > score {
                score = value;
                best = Some(view);
            }
            if value == 3 {
                break;
            }
        }
        best
    }
}

#[test]
fn focused_bin_beats_another_open_or_minimized_instance() {
    assert!(rank(true, false) > rank(false, false));
    assert!(rank(false, false) > rank(false, true));
}

#[test]
#[ignore = "interactive Explorer with a test Recycle Bin view already open; lookup only"]
fn recycle_view_live() {
    let start = std::time::Instant::now();
    let h = recycle_view(0).and_then(|v| v.window()).expect("active Explorer Recycle Bin view");
    println!("recycle view lookup {:?}, minimized={}", start.elapsed(), unsafe { IsIconic(h).as_bool() });
}
