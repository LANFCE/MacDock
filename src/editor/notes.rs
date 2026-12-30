//! Single main-thread editor. No borrowed state survives a Win32 call.
use crate::{i18n::t, shell::wide, widget_data};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::EM_SETLIMITTEXT,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL},
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};
thread_local! {
    static HOST:Cell<HWND>=Cell::new(HWND::default());
    static EDIT:Cell<HWND>=Cell::new(HWND::default());
    static FONT:Cell<HFONT>=Cell::new(HFONT::default());
    static BASE:RefCell<Option<String>>=const{RefCell::new(None)};
    static DIRTY:Cell<bool>=const{Cell::new(false)};
    static IME:Cell<bool>=const{Cell::new(false)};
    static LAST_DRAFT:RefCell<Option<PathBuf>>=const{RefCell::new(None)};
}
fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) if s.contains('\0') => Err(io::ErrorKind::InvalidData.into()),
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn encode(base: &str, edit: &str) -> String {
    let mut s = edit.replace("\r\n", "\n");
    if base.contains("\r\n") || !base.contains('\n') {
        s = s.replace('\n', "\r\n");
    }
    if base.starts_with('\u{feff}') {
        s.insert(0, '\u{feff}');
    }
    s
}
fn write_new(path: &Path, s: &str) -> io::Result<()> {
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(s.as_bytes())?;
    f.sync_all()
}
fn commit(path: &Path, base: Option<&str>, text: &str) -> io::Result<()> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;

    static COMMIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _process_guard = COMMIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
    ));
    if let Err(e) = write_new(&tmp, text) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            let _ = fs::remove_file(&tmp);
        }
        return Err(e);
    }
    let result = (|| {
        if let Some(expected) = base {
            // Windows FILE_SHARE_READ | FILE_SHARE_DELETE：拒绝与外部写入交错，同时允许同目录原子替换。
            const SHARE_READ_DELETE: u32 = 0x1 | 0x4;
            let mut source = fs::OpenOptions::new().read(true).share_mode(SHARE_READ_DELETE).open(path)?;
            source.try_lock().map_err(io::Error::from)?;
            let meta = source.metadata()?;
            if meta.permissions().readonly() || fs::symlink_metadata(path)?.is_symlink() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let mut current = String::new();
            source.read_to_string(&mut current)?;
            if current.contains('\0') {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if current != expected {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(&tmp, path)
        } else {
            // On Windows rename without REPLACE_EXISTING also works on FAT/exFAT.
            if fs::symlink_metadata(path).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            use std::os::windows::ffi::OsStrExt;
            #[link(name = "kernel32")]
            extern "system" {
                fn MoveFileW(from: *const u16, to: *const u16) -> i32;
            }
            let from: Vec<u16> = tmp.as_os_str().encode_wide().chain([0]).collect();
            let to: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn caption(h: HWND, label: &str) {
    unsafe {
        let _ = SetWindowTextW(h, PCWSTR(wide(t(label)).as_ptr()));
    }
}
fn editor_text() -> Option<String> {
    if IME.get() {
        return None;
    }
    read_edit(EDIT.get())
}

fn read_edit(edit: HWND) -> Option<String> {
    if edit.is_invalid() {
        return None;
    }
    // SAFETY: 仅从编辑器所属线程同步读取，缓冲区在调用结束前有效。
    // 两个 API 的零返回值也可能表示读取失败，不能把失效窗口误判为用户清空了便签。
    unsafe {
        SetLastError(ERROR_SUCCESS);
        let len = usize::try_from(GetWindowTextLengthW(edit)).ok()?;
        if len == 0 && GetLastError() != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u16; len.checked_add(1)?];
        SetLastError(ERROR_SUCCESS);
        let n = usize::try_from(GetWindowTextW(edit, &mut buf)).ok()?;
        if n != len || (n == 0 && GetLastError() != ERROR_SUCCESS) {
            return None;
        }
        String::from_utf16(&buf[..n]).ok()
    }
}

fn message(text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(wide(t(text)).as_ptr()),
            PCWSTR(wide(t("Notes")).as_ptr()),
            flags | MB_TOPMOST,
        )
    }
}

fn copy_source() -> Option<String> {
    if IME.get() {
        return None;
    }
    if DIRTY.get() {
        return editor_text();
    }
    let raw = read(&note_path()).ok()?.unwrap_or_default();
    Some(raw.trim_start_matches('\u{feff}').to_owned())
}

pub fn copy_all(owner: HWND) {
    match copy_source() {
        Some(s) if s.is_empty() => {
            message("The note is already empty.", MB_OK);
        }
        Some(s) if crate::shell::copy_text_owned(owner, &s) => {}
        _ => {
            message("Could not copy the note. Try again.", MB_OK | MB_ICONWARNING);
        }
    }
}

fn clear_with(confirm: impl FnOnce() -> bool) -> io::Result<()> {
    let h = HOST.get();
    let path = note_path();
    let original = read(&path)?;
    let check = || io::Error::from(io::ErrorKind::WouldBlock);
    let draft = || if h.is_invalid() { Ok(None) } else { editor_text().map(Some).ok_or_else(check) };
    let before = draft()?;
    if original.as_deref().unwrap_or("").is_empty() && before.as_deref().unwrap_or("").is_empty() {
        return Ok(());
    }
    // Pause autosave while the confirmation pumps window messages.
    if !h.is_invalid() {
        unsafe {
            let _ = KillTimer(h, 1);
        }
    }
    let accepted = confirm();
    schedule();
    if !accepted {
        return Ok(());
    }
    // The modal dialog pumps messages. Do not erase a changed draft or a newer disk revision.
    if HOST.get() != h || draft()? != before || (!h.is_invalid() && BASE.with_borrow(|v| *v != original)) {
        return Err(check());
    }
    commit(&path, original.as_deref(), "")?;
    if !h.is_invalid() {
        unsafe {
            SetWindowTextW(EDIT.get(), w!("")).map_err(|_| check())?;
            let _ = KillTimer(h, 1);
        }
        BASE.set(Some(String::new()));
        DIRTY.set(false);
        caption(h, "Notes");
    }
    widget_data::notes_saved();
    Ok(())
}

pub fn clear() {
    if clear_with(|| {
        message(
            "Clear all text from every Notes widget? The widgets will stay on your desktop.",
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    })
    .is_err()
    {
        message("Could not clear the note. Check the file or editor for changes.", MB_OK | MB_ICONWARNING);
    }
}

enum Saved {
    Original,
    Draft,
}

fn persist(path: &Path, base: Option<&str>, data: &str, composing: bool, exiting: bool) -> io::Result<Saved> {
    // IME 尚未结束时只能抢救 EDIT 已公开的文本。候选框里的拼音不属于正式便签。
    if !composing {
        match commit(path, base, data) {
            Ok(()) => return Ok(Saved::Original),
            Err(e) if !exiting => return Err(e),
            Err(_) => {}
        }
    } else if !exiting {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    // 关机查询、结束会话和主循环退出可能连续到达。复用未被更改的恢复文件，
    // 但不清除 DIRTY，因为系统仍可能取消关机。
    let last = LAST_DRAFT.with_borrow(Clone::clone);
    if let Some(file) = last.filter(|file| file.parent() == path.parent()) {
        if read(&file).ok().flatten().as_deref() == Some(data) {
            return Ok(Saved::Draft);
        }
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let id = windows::core::GUID::new().map_err(io::Error::other)?;
    let file = path.with_file_name(format!("notes-draft-{stamp}-{id:?}.txt"));
    commit(&file, None, data)?;
    LAST_DRAFT.set(Some(file));
    Ok(Saved::Draft)
}

fn save(exiting: bool) -> bool {
    if !DIRTY.get() {
        return true;
    }
    if IME.get() && !exiting {
        return false;
    }
    let h = HOST.get();
    let path = note_path();
    let Some(text) = read_edit(EDIT.get()) else {
        return false;
    };
    let original = BASE.with_borrow(|s| s.clone());
    let data = encode(original.as_deref().unwrap_or(""), &text);
    match persist(&path, original.as_deref(), &data, IME.get(), exiting) {
        Ok(Saved::Original) => {}
        Ok(Saved::Draft) => return true,
        Err(_) => {
            caption(h, "Not saved. Check notes.txt or copy your draft.");
            return false;
        }
    }
    BASE.set(Some(data));
    DIRTY.set(false);
    caption(h, "Notes");
    widget_data::notes_saved();
    true
}
fn schedule() {
    if DIRTY.get() && !IME.get() {
        unsafe {
            SetTimer(HOST.get(), 1, 600, None);
        }
    }
}
unsafe extern "system" fn input(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    match m {
        WM_IME_STARTCOMPOSITION => {
            IME.set(true);
            let _ = KillTimer(HOST.get(), 1);
        }
        WM_IME_ENDCOMPOSITION => {
            let r = DefSubclassProc(h, m, w, l);
            IME.set(false);
            schedule();
            return r;
        }
        WM_KEYDOWN if w.0 == 0x53 && GetKeyState(VK_CONTROL.0 as i32) < 0 => {
            save(false);
            return LRESULT(0);
        }
        WM_CHAR if w.0 == 19 => return LRESULT(0),
        _ => {}
    }
    DefSubclassProc(h, m, w, l)
}
unsafe fn layout(h: HWND) {
    let edit = EDIT.get();
    if edit.is_invalid() {
        return;
    }
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    let pad = (GetDpiForWindow(h) as i32 / 6).max(8);
    let _ = MoveWindow(edit, pad, pad, (r.right - 2 * pad).max(1), (r.bottom - 2 * pad).max(1), true);
}
unsafe fn font(h: HWND) {
    let mut lf = LOGFONTW::default();
    lf.lfHeight = -(GetDpiForWindow(h) as i32 / 6);
    let name = wide("Segoe UI");
    lf.lfFaceName[..name.len()].copy_from_slice(&name);
    let f = CreateFontIndirectW(&lf);
    if !f.is_invalid() {
        SendMessageW(EDIT.get(), WM_SETFONT, WPARAM(f.0 as usize), LPARAM(1));
        let old = FONT.replace(f);
        if !old.is_invalid() {
            let _ = DeleteObject(old);
        }
    }
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_COMMAND if (w.0 >> 16) as u32 == EN_CHANGE && l.0 != 0 && l.0 == EDIT.get().0 as isize => {
            DIRTY.set(true);
            schedule();
        }
        WM_TIMER if w.0 == 1 => {
            let _ = KillTimer(h, 1);
            save(false);
        }
        WM_SIZE => layout(h),
        WM_DPICHANGED if l.0 != 0 => {
            let r = *(l.0 as *const RECT);
            font(h);
            let _ = MoveWindow(h, r.left, r.top, r.right - r.left, r.bottom - r.top, true);
        }
        WM_SETFOCUS if !EDIT.get().is_invalid() => {
            let _ = SetFocus(EDIT.get());
        }
        WM_CLOSE if !save(false) => return LRESULT(0),
        WM_QUERYENDSESSION => {
            shutdown();
            return LRESULT(1);
        }
        WM_ENDSESSION if w.0 != 0 => {
            shutdown();
        }
        WM_NCDESTROY => {
            let f = FONT.take();
            if !f.is_invalid() {
                let _ = DeleteObject(f);
            }
            HOST.take();
            EDIT.take();
            BASE.take();
            LAST_DRAFT.take();
            IME.set(false);
            DIRTY.set(false);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
pub fn shutdown() {
    if !HOST.get().is_invalid() {
        unsafe {
            let _ = SetFocus(HWND::default());
        }
        save(true);
    }
}
#[cfg(not(test))]
fn note_path() -> PathBuf {
    PathBuf::from(widget_data::notes_path())
}
#[cfg(test)]
fn note_path() -> PathBuf {
    std::env::temp_dir().join(format!("macdock-editor-fixture-{}", std::process::id())).join("fixture.txt")
}
pub fn open() {
    unsafe {
        let h = HOST.get();
        if !h.is_invalid() {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
            let _ = SetFocus(EDIT.get());
            return;
        }
        let path = note_path().to_string_lossy().into_owned();
        let Ok(base) = read(Path::new(&path)) else {
            crate::shell::launch(&path);
            return;
        };
        let text =
            base.as_deref().unwrap_or("").trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\n', "\r\n");
        let Ok(inst) = GetModuleHandleW(None) else {
            return;
        };
        let class = w!("MacDockNotes");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..Default::default()
        });
        let Ok(h) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("MacDock"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            430,
            340,
            None,
            None,
            inst,
            None,
        ) else {
            return;
        };
        HOST.set(h);
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(wide(&text).as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
            0,
            0,
            1,
            1,
            h,
            None,
            inst,
            None,
        ) else {
            let _ = DestroyWindow(h);
            return;
        };
        if !SetWindowSubclass(edit, Some(input), 1, 0).as_bool()
            || GetWindowTextLengthW(edit) as usize != text.encode_utf16().count()
        {
            let _ = DestroyWindow(h);
            crate::shell::launch(&path);
            return;
        }
        EDIT.set(edit);
        BASE.set(base);
        SendMessageW(edit, EM_SETLIMITTEXT, WPARAM(0), LPARAM(0));
        caption(h, "Notes");
        font(h);
        layout(h);
        if crate::compat::desktop().rounded {
            use windows::Win32::Graphics::Dwm::*;
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        }
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        let _ = SetFocus(edit);
    }
}
#[test]
fn composition_on_exit_preserves_draft_without_publishing_it() {
    let path = PathBuf::from(crate::config::dir()).join("ime-recovery").join("notes.txt");
    let draft = "已输入中文🙂\r\n尚未保存";
    commit(&path, None, "base").unwrap();
    assert!(persist(&path, Some("base"), draft, true, false).is_err());
    assert!(matches!(persist(&path, Some("base"), draft, true, true), Ok(Saved::Draft)));
    let first = LAST_DRAFT.with_borrow(Clone::clone).unwrap();
    assert_eq!(read(&first).unwrap().as_deref(), Some(draft));
    assert!(matches!(persist(&path, Some("base"), draft, true, true), Ok(Saved::Draft)));
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    assert_eq!(read(&path).unwrap().as_deref(), Some("base"));
    fs::write(&path, "external").unwrap();
    assert!(matches!(persist(&path, Some("base"), "new", false, true), Ok(Saved::Draft)));
    let second = LAST_DRAFT.take().unwrap();
    assert_ne!(first, second);
    assert_eq!(read(&second).unwrap().as_deref(), Some("new"));
    assert_eq!(read(&first).unwrap().as_deref(), Some(draft));
    assert_eq!(read(&path).unwrap().as_deref(), Some("external"));
    for file in [path, first, second] {
        fs::remove_file(file).unwrap();
    }
}

#[test]
fn locked_or_readonly_note_preserves_original_and_saves_draft_on_exit() {
    use std::os::windows::fs::OpenOptionsExt;

    let path = PathBuf::from(crate::config::dir()).join("lock-guard").join("notes.txt");
    let _ = fs::remove_dir_all(path.parent().unwrap());
    commit(&path, None, "original").unwrap();

    // 外部独占打开时拒绝提交，退出路径仍将草稿安全落盘。
    let locked = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    assert!(commit(&path, Some("original"), "updated").is_err());
    assert!(matches!(persist(&path, Some("original"), "updated", false, true), Ok(Saved::Draft)));
    let draft = LAST_DRAFT.take().unwrap();
    assert_eq!(read(&draft).unwrap().as_deref(), Some("updated"));
    drop(locked);
    assert_eq!(read(&path).unwrap().as_deref(), Some("original"));

    // 只读文件不得被替换。
    let mut perm = fs::metadata(&path).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&path, perm.clone()).unwrap();
    let ro_err = commit(&path, Some("original"), "readonly-update").is_err();
    // 恢复当前测试临时设置的只读属性，以便正常清理临时夹具目录。
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    fs::set_permissions(&path, perm).unwrap();
    assert!(ro_err);
    assert_eq!(read(&path).unwrap().as_deref(), Some("original"));

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn encoding_and_conflict() {
    let p = PathBuf::from(crate::config::dir()).join("note-test.txt");
    let first = "\u{feff}中文\n🙂";
    assert_eq!(encode(first, "中文\r\n🙂"), first);
    assert_eq!(encode("a\r\n", "b\nc"), "b\r\nc");
    commit(&p, None, first).unwrap();
    fs::write(&p, "external").unwrap();
    assert!(commit(&p, Some(first), "new").is_err());
    assert_eq!(read(&p).unwrap().unwrap(), "external");
    commit(&p, Some("external"), "new").unwrap();
    assert_eq!(read(&p).unwrap().unwrap(), "new");
}

#[test]
#[ignore = "temporary real Windows EDIT with an isolated notes.txt"]
fn notes_live() {
    let p = note_path();
    assert!(p.starts_with(std::env::temp_dir()));
    assert_eq!(p.file_name().unwrap(), "fixture.txt");
    fs::create_dir(p.parent().unwrap()).unwrap();
    clear_with(|| panic!("missing note")).unwrap();
    assert!(!p.exists());
    write_new(&p, "\u{feff}中文\n🙂").unwrap();
    assert_eq!(copy_source().as_deref(), Some("中文\n🙂"));
    clear_with(|| false).unwrap();
    assert_eq!(read(&p).unwrap().as_deref(), Some("\u{feff}中文\n🙂"));
    clear_with(|| true).unwrap();
    assert_eq!(read(&p).unwrap().as_deref(), Some(""));
    fs::write(&p, "original").unwrap();
    unsafe {
        open();
        let h = HOST.get();
        let e = EDIT.get();
        assert!(!e.is_invalid());
        open();
        assert_eq!(HOST.get(), h);
        let set = |s: &str| {
            SendMessageW(e, 0xB1, WPARAM(0), LPARAM(-1));
            SendMessageW(e, 0xC2, WPARAM(1), LPARAM(wide(s).as_ptr() as isize));
        };
        let pump = || {
            let start = std::time::Instant::now();
            while start.elapsed().as_millis() < 750 {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        SendMessageW(e, WM_IME_STARTCOMPOSITION, WPARAM(0), LPARAM(0));
        set("中文🙂");
        pump();
        assert_eq!(read(&p).unwrap().unwrap(), "original");
        assert!(save(true));
        assert!(DIRTY.get());
        let draft = LAST_DRAFT.with_borrow(Clone::clone).unwrap();
        assert_eq!(read(&draft).unwrap().as_deref(), Some("中文🙂"));
        assert_eq!(read(&p).unwrap().as_deref(), Some("original"));
        SendMessageW(e, WM_IME_ENDCOMPOSITION, WPARAM(0), LPARAM(0));
        pump();
        assert_eq!(read(&p).unwrap().unwrap(), "中文🙂");
        set("draft 中文");
        assert_eq!(copy_source().as_deref(), Some("draft 中文"));
        clear_with(|| false).unwrap();
        assert_eq!(editor_text().as_deref(), Some("draft 中文"));
        clear_with(|| true).unwrap();
        pump();
        assert_eq!(read(&p).unwrap().as_deref(), Some(""));
        assert_eq!(editor_text().as_deref(), Some(""));
        assert!(!DIRTY.get());
        set("conflict");
        assert!(clear_with(|| {
            fs::write(&p, "external").unwrap();
            true
        })
        .is_err());
        assert_eq!(editor_text().as_deref(), Some("conflict"));
        SendMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        assert!(IsWindow(h).as_bool());
        assert_eq!(read(&p).unwrap().unwrap(), "external");
        shutdown();
        assert!(fs::read_dir(p.parent().unwrap()).unwrap().flatten().any(|x| x
            .file_name()
            .to_string_lossy()
            .starts_with("notes-draft-")
            && fs::read_to_string(x.path()).unwrap() == "conflict"));
        DestroyWindow(h).unwrap();
        assert!(HOST.get().is_invalid());
    }
}
