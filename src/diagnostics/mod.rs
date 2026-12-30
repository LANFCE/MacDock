//! On-demand, read-only diagnostics. This process doesn't run Dock startup,
//! registry repair, appbars, hooks, network requests or settings migration.
//! Only fixed descriptions, numeric status codes and counts reach the UI/export.
pub(crate) mod hang;
#[cfg(test)]
mod soak_tests;
pub(crate) mod support;

use crate::{compat, config, i18n, menubar, music, shell, update};
use std::{
    io::{self, Write},
    path::Path,
    time::Duration,
};
use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{Com::*, Services::*},
        UI::{Controls::*, WindowsAndMessaging::*},
    },
};

type Check<T> = Result<T, u32>;
fn code(e: windows::core::Error) -> u32 {
    e.code().0 as u32
}
fn l(zh: &'static str, en: &'static str) -> &'static str {
    if i18n::lang() == i18n::Lang::ZhCn {
        zh
    } else {
        en
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Level {
    Good,
    Note,
    Review,
    Unknown,
}
impl Level {
    fn label(self) -> &'static str {
        match self {
            Self::Good => l("正常", "OK"),
            Self::Note => l("说明", "Note"),
            Self::Review => l("检查", "Review"),
            Self::Unknown => l("未确认", "Unknown"),
        }
    }
}
#[derive(Default)]
struct Report {
    rows: Vec<(Level, String)>,
}
impl Report {
    fn add(&mut self, level: Level, name: &str, text: impl AsRef<str>) {
        self.rows.push((level, format!("{name} · {}", text.as_ref())));
    }
    fn error(&mut self, name: &str, err: u32) {
        let (level, hint) = match err {
            5 | 0x80070005 => (
                Level::Unknown,
                l(
                    "拒绝读取，请核对当前账户权限或咨询管理员。",
                    "Access denied. Check account permissions or contact your administrator.",
                ),
            ),
            1060 | 0x80070424 => (
                Level::Review,
                l(
                    "Windows 未注册此服务。请核对系统版本和可选组件。",
                    "Service not installed. Check the Windows edition and optional components.",
                ),
            ),
            0x80040154 => (
                Level::Review,
                l(
                    "接口类未注册，请检查相关 Windows 组件。",
                    "Class not registered. Check the corresponding Windows component.",
                ),
            ),
            0x80070422 => (
                Level::Review,
                l(
                    "接口报告服务不可用，请结合服务项检查。",
                    "Windows reports a disabled service. Check the service entries.",
                ),
            ),
            1460 | 0x800705b4 => (Level::Unknown, l("查询超时，稍后重试。", "Query timed out. Retry later.")),
            _ => (Level::Unknown, l("读取失败，请重试并保留错误码。", "Read failed. Retry and keep this code.")),
        };
        self.add(level, name, format!("{hint} (0x{err:08X})"));
    }
    fn body(&self) -> String {
        let mut s = format!(
            "MacDock {} · Windows {} · {}\r\n",
            update::VERSION,
            compat::build_number(),
            std::env::consts::ARCH
        );
        for (level, row) in &self.rows {
            s.push_str(&format!("[{}] {row}\r\n", level.label()));
        }
        s.push_str(l("仅反映本次读取，无法判断由谁更改。手动或按需服务停止可以是正常状态。未更改系统设置。","Snapshot only. Cannot identify who changed a setting. An idle on-demand service can be normal. No system settings changed."));
        s
    }
    fn summary(&self) -> String {
        let mut rows = self.rows.iter().filter(|(level, _)| *level == Level::Review || *level == Level::Unknown);
        let mut s = rows.by_ref().take(3).map(|(_, v)| v.as_str()).collect::<Vec<_>>().join("\n");
        if s.is_empty() {
            s.push_str(l(
                "本次未发现明确异常。可展开查看可选组件与媒体会话。",
                "No definite problem detected. Expand details for optional components and media sessions.",
            ));
        } else if rows.next().is_some() {
            s.push_str(l("\n其余项目见详情。", "\nMore items in details."));
        }
        s.push_str(l(
            "\n\n只读检查，无法判断谁更改过设置。仅在你选择保存时生成文本，不自动上传。",
            "\n\nRead-only snapshot. It cannot identify who changed settings. Export is optional and never uploaded.",
        ));
        s
    }
}

// Unlike a byte array, this buffer is aligned for TOKEN_MANDATORY_LABEL.
pub(crate) fn integrity() -> Check<u32> {
    use windows::Win32::{
        Security::*,
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(code)?;
        let mut buf = [0usize; 32];
        let mut written = 0;
        let result = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            &mut written,
        );
        let _ = CloseHandle(token);
        result.map_err(code)?;
        if written < size_of::<TOKEN_MANDATORY_LABEL>() as u32 {
            return Err(13);
        }
        let sid = (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        if sid.0.is_null() || !IsValidSid(sid).as_bool() {
            return Err(13);
        }
        let index = (*GetSidSubAuthorityCount(sid)).checked_sub(1).ok_or(13u32)?;
        Ok(*GetSidSubAuthority(sid, index as u32))
    }
}

struct Service(SC_HANDLE);
impl Drop for Service {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}
fn service_state(scm: &Service, name: &str) -> (Check<u32>, Check<u32>) {
    let wide = shell::wide(name);
    let open = |rights| unsafe { OpenServiceW(scm.0, PCWSTR(wide.as_ptr()), rights) }.map(Service).map_err(code);
    // Status and config rights are independent. Never request START or CHANGE_CONFIG.
    let start = open(SERVICE_QUERY_CONFIG).and_then(|svc| unsafe {
        let mut buf = [0usize; 8192 / size_of::<usize>()];
        let cfg = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        QueryServiceConfigW(svc.0, Some(cfg), size_of_val(&buf) as u32, &mut 0).map_err(code)?;
        Ok((*cfg).dwStartType.0)
    });
    let state = open(SERVICE_QUERY_STATUS).and_then(|svc| unsafe {
        let mut s = SERVICE_STATUS::default();
        QueryServiceStatus(svc.0, &mut s).map_err(code)?;
        Ok(s.dwCurrentState.0)
    });
    (start, state)
}
fn describe_service(r: &mut Report, key: &str, start: Check<u32>, state: Check<u32>) {
    let running = state == Ok(SERVICE_RUNNING.0);
    match start {
        Ok(4) => {
            let text = if running {
                l(
                    "启动类型已禁用，当前仍在运行。重启后可能不可用。",
                    "Disabled but still running. May be unavailable after restart.",
                )
            } else {
                l("启动类型已禁用。", "Startup type is disabled.")
            };
            r.add(
                Level::Review,
                key,
                format!(
                    "{text} {}",
                    l(
                        "如需此功能，请在“服务”中核对启动类型，先确认原设置或组织策略。",
                        "If needed, review startup type in Services against your original settings or policy."
                    )
                ),
            );
        }
        Ok(n) => {
            let kind = match n {
                2 => l("自动", "automatic"),
                3 => l("手动或触发启动", "manual/trigger"),
                _ => l("其他", "other"),
            };
            match state {
                Ok(4) => r.add(Level::Good, key, format!("{kind} · {}", l("运行中", "running"))),
                Ok(1) => r.add(
                    Level::Note,
                    key,
                    format!(
                        "{kind} · {}",
                        l(
                            "已停止，未禁用。请在使用相应功能时复测。",
                            "stopped, not disabled. Recheck while the feature is in use."
                        )
                    ),
                ),
                Ok(v) => r.add(Level::Note, key, format!("{kind} · {} {v}", l("状态", "state"))),
                Err(e) => r.error(key, e),
            }
        }
        Err(e) => r.error(key, e),
    }
    if start == Ok(SERVICE_DISABLED.0) {
        if let Err(e) = state {
            r.error(key, e);
        }
    }
}

fn services(r: &mut Report) {
    let scm = match unsafe { OpenSCManagerW(None, None, SC_MANAGER_CONNECT) } {
        Ok(m) => Service(m),
        Err(e) => {
            r.error("SCM", code(e));
            return;
        }
    };
    for (name, feature) in [
        ("Audiosrv", l("声音", "Audio")),
        ("AudioEndpointBuilder", l("音频设备", "Audio devices")),
        ("WlanSvc", "Wi-Fi"),
        ("bthserv", l("蓝牙", "Bluetooth")),
        ("Winmgmt", l("内屏亮度 WMI", "Internal brightness WMI")),
    ] {
        let (start, state) = service_state(&scm, name);
        describe_service(r, &format!("{feature} / {name}"), start, state);
    }
}

fn startup(r: &mut Report, command: Check<Option<String>>, flag: Check<Option<u8>>, current: &str) {
    let key = l("开机启动 / Run", "Startup / Run");
    match command {
        Err(e) => r.error(key, e),
        Ok(None) => r.add(Level::Note, key, l("未配置，无需处理。", "Not configured. No action needed.")),
        Ok(Some(s)) => {
            if menubar::matches_login(&s, current) {
                r.add(Level::Good, key, l("启动命令匹配当前程序。", "Command matches this copy."));
            } else {
                r.add(
                    Level::Review,
                    key,
                    l(
                        "命令不同或无法识别，可能使用另一份程序。请手动核对开机启动项。",
                        "Different or unrecognized command, possibly another copy. Review Startup apps.",
                    ),
                );
            }
            match flag {
                Ok(Some(3 | 7)) => r.add(
                    Level::Note,
                    "StartupApproved",
                    l(
                        "可能已关闭，请以任务管理器“启动应用”为准。",
                        "May be disabled. Verify in Task Manager → Startup apps.",
                    ),
                ),
                Ok(None | Some(2 | 6)) => {}
                Ok(Some(_)) => r.add(
                    Level::Unknown,
                    "StartupApproved",
                    l("标记未知，请查看启动应用。", "Unrecognized flag. See Startup apps."),
                ),
                Err(e) => r.error("StartupApproved", e),
            }
        }
    }
}

fn permissions(r: &mut Report) {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_ADD_FILE, FILE_FLAG_BACKUP_SEMANTICS};
    let key = l("进程完整性", "Integrity");
    match integrity() {
        Ok(v) if v < 0x2000 => r.add(
            Level::Review,
            key,
            l(
                "低完整性可能限制设置保存和桌面保留区域。请从正常的本地文件夹启动。",
                "Low integrity may block settings and AppBars. Launch from a normal local folder.",
            ),
        ),
        Ok(v) if v >= 0x3000 => r.add(
            Level::Note,
            key,
            l(
                "已提升。建议以普通权限运行，避免拖放权限不同。",
                "Elevated. Use normal permissions to avoid drag-and-drop mismatches.",
            ),
        ),
        Ok(_) => r.add(
            Level::Good,
            key,
            l("普通权限。高权限窗口可能拒绝控制。", "Normal. Elevated windows may reject control."),
        ),
        Err(e) => r.error(key, e),
    }
    match crate::genie::saved_animation() {
        Ok(Some(on)) => {
            let text = if !on {
                l("用户偏好为关闭。此项不代表动画故障。", "User preference is off. This does not imply a fault.")
            } else if crate::genie::system_animation() == Some(false) {
                l(
                    "当前暂时关闭。MacDock 吸入动画也会临时关闭系统动画。",
                    "Temporarily off. MacDock Genie can suppress it during use.",
                )
            } else {
                l("用户偏好为开启。", "Saved preference is on.")
            };
            r.add(Level::Note, "MinAnimate", text);
        }
        Ok(None) => r.add(Level::Note, "MinAnimate", l("未设置，遵循系统默认。", "No explicit preference.")),
        Err(e) => r.error("MinAnimate", e),
    }
    let key = l("配置目录", "Settings folder");
    // OPEN_EXISTING on the directory checks the right to add files. No
    // temporary file or data write. This does not promise atomic replacement.
    match std::fs::File::options()
        .access_mode(FILE_ADD_FILE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(config::dir())
    {
        Ok(_) => {
            r.add(Level::Good, key, l("允许添加文件，未试写。", "Add-file permission present, no write attempted."))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => r.add(Level::Note, key, l("尚未创建。", "Not created yet.")),
        Err(e) => r.error(key, e.raw_os_error().unwrap_or(0) as u32),
    }
    match std::fs::metadata(config::path()) {
        Ok(m) if m.permissions().readonly() => r.add(
            Level::Review,
            "config.json",
            l("只读，请先备份并检查文件属性。", "Read-only. Back up and check file properties."),
        ),
        Ok(m) if m.len() <= 4 * 1024 * 1024 && !config::read_disk().is_some_and(|v| v.is_object()) => r.add(
            Level::Review,
            "config.json",
            l(
                "无法读取或格式异常，请先备份，检查权限和 JSON 格式。",
                "Unreadable or invalid. Back up before checking permissions and JSON.",
            ),
        ),
        Err(e) if e.kind() != io::ErrorKind::NotFound => r.error("config.json", e.raw_os_error().unwrap_or(0) as u32),
        _ => {}
    }
}

fn components(r: &mut Report) {
    use windows::Win32::Graphics::{Dwm::DwmIsCompositionEnabled, Imaging::*};
    let wic: windows::core::Result<IWICImagingFactory> =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) };
    match wic {
        Ok(_) => r.add(Level::Good, "WIC", l("图片解码组件可用。", "Image factory available.")),
        Err(e) => r.error("WIC", code(e)),
    }
    match unsafe { DwmIsCompositionEnabled() } {
        Ok(v) if v.as_bool() => r.add(Level::Good, "DWM", l("桌面合成已启用。", "Desktop composition is enabled.")),
        Ok(_) => r.add(
            Level::Review,
            "DWM",
            l(
                "未检测到合成，请检查当前会话和显卡驱动。",
                "Composition unavailable. Check this desktop session and display driver.",
            ),
        ),
        Err(e) => r.error("DWM", code(e)),
    }
    match windows::Graphics::Capture::GraphicsCaptureSession::IsSupported() {
        Ok(true) => r.add(
            Level::Good,
            "Windows Graphics Capture",
            l("接口支持，未抓取画面。", "Supported. No capture performed."),
        ),
        Ok(false) => r.add(
            Level::Note,
            "Windows Graphics Capture",
            l("当前环境不支持，检查系统版本、会话和策略。", "Unavailable. Review Windows version, session and policy."),
        ),
        Err(e) => r.error("Windows Graphics Capture", code(e)),
    }
    if !compat::desktop().borderless {
        r.add(
            Level::Note,
            "Glass",
            l("当前系统使用兼容玻璃背景。", "Compatibility glass path for this Windows build."),
        );
    }
    if let Ok(sys) = crate::shell::system_directory() {
        for (name, path) in
            [("winsqlite3.dll", r"winsqlite3.dll"), ("Windows PowerShell", r"WindowsPowerShell\v1.0\powershell.exe")]
        {
            match sys.join(path).try_exists() {
                Ok(true) => r.add(Level::Good, name, l("系统文件存在，未执行。", "System file present, not run.")),
                Ok(false) => r.add(
                    Level::Review,
                    name,
                    if name.starts_with("win") {
                        l(
                            "未找到，部分角标不可用。请检查 Windows 组件。",
                            "Missing. Some badges may fail. Review Windows components.",
                        )
                    } else {
                        l(
                            "未找到，更新助手可能不可用。请核对系统组件。",
                            "Missing. The updater may be unavailable. Review Windows components.",
                        )
                    },
                ),
                Err(e) => r.error(name, e.raw_os_error().unwrap_or(0) as u32),
            }
        }
    } else {
        r.add(Level::Unknown, "System32", l("无法确定系统目录。", "System directory unavailable."));
    }
    if let Ok(exe) = std::env::current_exe() {
        startup(r, menubar::login_command(), menubar::startup_flag(), &exe.to_string_lossy());
        if let Some(root) = exe.parent() {
            let dir = root.join("fonts");
            let ok = ["Inter.ttf", "SourceHanSansCN-Regular.otf", "PlateDisplay.ttf", "PlateText.ttf"]
                .iter()
                .all(|f| dir.join(f).is_file());
            if ok {
                r.add(Level::Good, "fonts", l("随附字体文件齐全。", "Bundled files present."));
            } else {
                r.add(
                    Level::Note,
                    "fonts",
                    l(
                        "未找到全部字体文件，会使用回退字体。请完整解压发行包。",
                        "Some files not found. Fallback fonts will be used. Extract the entire package.",
                    ),
                );
            }
        }
    }
}

fn endpoint(r: &mut Report) {
    use windows::Win32::Media::Audio::{eCapture, eRender};
    for (name, flow) in
        [(l("输出音量", "Output endpoint"), eRender), (l("麦克风音量", "Microphone endpoint"), eCapture)]
    {
        // Same default endpoint and role as Control Center. Never open an audio stream.
        match crate::sysctl::endpoint_probe(flow).and_then(|ep| unsafe { ep.GetMasterVolumeLevelScalar() }) {
            Ok(_) => r.add(Level::Good, name, l("默认设备音量可读。", "Default device volume is readable.")),
            Err(e) if code(e.clone()) == 0x80070490 => r.add(
                Level::Note,
                name,
                l("无默认设备，请检查“系统 → 声音”。", "No default device. Check System → Sound."),
            ),
            Err(e) => r.error(name, code(e)),
        }
    }
}

#[derive(Default)]
struct Media {
    total: u32,
    native: u32,
    playing: u32,
    netease: u32,
    unreadable: u32,
}
impl Media {
    fn record(&mut self, id: &str, kind: Option<windows::Media::MediaPlaybackType>, playing: bool) {
        if music::music_kind(id, kind) == Some(true) {
            self.native += 1;
            self.playing += playing as u32;
            self.netease += crate::widget_data::netease(id) as u32;
        }
    }
    fn describe(&self, r: &mut Report) {
        let hint = if self.total == 0 {
            l(
                "当前无媒体会话。播放音乐并检查播放器的系统媒体控制后重试。",
                "No sessions. Play music and check system media controls in the player, then retry.",
            )
        } else if self.native == 0 {
            l(
                "未发现自动匹配的音乐会话。浏览器和视频会被过滤，检查播放器选择。",
                "No auto-matched music session. Browsers/videos are filtered. Check the player selection.",
            )
        } else {
            l(
                "可自动匹配音乐。会话存在不保证歌曲信息已就绪。",
                "Auto-match available. Track metadata may still be pending.",
            )
        };
        let level = if self.unreadable > 0 {
            Level::Unknown
        } else if self.native == 0 {
            Level::Note
        } else {
            Level::Good
        };
        r.add(
            level,
            "SMTC",
            format!(
                "{} {} / {} {} / {} {} / {} {} / {} {}. {hint}",
                l("共", "total"),
                self.total,
                l("音乐", "music"),
                self.native,
                l("播放中", "playing"),
                self.playing,
                l("网易云", "NetEase"),
                self.netease,
                l("未读到", "unreadable"),
                self.unreadable
            ),
        );
    }
}

fn sessions() -> Check<Media> {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    let op = Manager::RequestAsync().map_err(code)?;
    let m = music::wait_result(op, 1200)?;
    let list = m.GetSessions().map_err(code)?;
    let n = list.Size().map_err(code)?;
    let mut result = Media { total: n, ..Default::default() };
    for i in 0..n.min(128) {
        let item = list.GetAt(i).and_then(|s| {
            let id = s.SourceAppUserModelId()?;
            let info = s.GetPlaybackInfo()?;
            let status = info.PlaybackStatus()?;
            if status != Status::Closed {
                result.record(
                    &id.to_string(),
                    info.PlaybackType().and_then(|v| v.Value()).ok(),
                    status == Status::Playing,
                );
            }
            Ok(())
        });
        if item.is_err() {
            result.unreadable += 1;
        }
    }
    result.unreadable += n.saturating_sub(128);
    Ok(result)
}

fn inspect(mut emit: impl FnMut(Report)) {
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    let mut r = Report::default();
    permissions(&mut r);
    emit(std::mem::take(&mut r));
    services(&mut r);
    emit(std::mem::take(&mut r));
    let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    if let Err(e) = init {
        r.error("COM / WinRT", code(e));
    } else {
        components(&mut r);
        emit(std::mem::take(&mut r));
        endpoint(&mut r);
        emit(std::mem::take(&mut r));
        match sessions() {
            Ok(v) => v.describe(&mut r),
            Err(e) => r.error("SMTC", e),
        }
        unsafe {
            RoUninitialize();
        }
    }
    emit(r);
}

// Keep completed sections if a COM provider or driver stops answering.
// This lives in the short-lived diagnostics process, never in the Dock.
fn collect(rx: std::sync::mpsc::Receiver<Report>, budget: Duration) -> Report {
    let mut r = Report::default();
    let start = std::time::Instant::now();
    loop {
        match rx.recv_timeout(budget.saturating_sub(start.elapsed())) {
            Ok(part) => r.rows.extend(part.rows),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                r.error("Windows", 1460);
                break;
            }
            Err(_) => {
                if r.rows.is_empty() {
                    r.error("Windows", 31);
                }
                break;
            }
        }
    }
    r
}

fn export(path: &Path, body: &str) -> io::Result<()> {
    let mut f = std::fs::File::create_new(path)?;
    f.write_all(b"\xEF\xBB\xBF")?;
    f.write_all(body.as_bytes())?;
    f.flush()
}

fn save_as(body: &str) -> io::Result<()> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::Win32::UI::Controls::Dialogs::*;
    let mut file = shell::wide("MacDock-diagnostics.txt");
    file.resize(32768, 0);
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: w!("Text (*.txt)\0*.txt\0"),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrDefExt: w!("txt"),
        Flags: OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT | OFN_NOTESTFILECREATE,
        ..Default::default()
    };
    unsafe {
        if !GetSaveFileNameW(&mut dialog).as_bool() {
            if CommDlgExtendedError().0 == 0 {
                return Ok(());
            }
            return Err(io::ErrorKind::Other.into());
        }
    }
    let end = file.iter().position(|v| *v == 0).unwrap_or(file.len());
    let mut path = std::path::PathBuf::from(OsString::from_wide(&file[..end]));
    if !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("txt")) {
        path.as_mut_os_string().push(".txt");
    }
    export(&path, body)
}

fn notice(text: &str) {
    let msg = shell::wide(text);
    unsafe {
        MessageBoxW(None, PCWSTR(msg.as_ptr()), w!("MacDock"), MB_OK | MB_ICONINFORMATION);
    }
}

fn show(report: &Report) {
    let title = shell::wide(i18n::t("System diagnostics"));
    let summary = shell::wide(&report.summary());
    let body = report.body();
    let details = shell::wide(&body);
    let more = shell::wide(l("查看检查详情", "Show checks"));
    let less = shell::wide(l("收起详情", "Hide checks"));
    let save = shell::wide(l("导出报告…", "Export report…"));
    let button = TASKDIALOG_BUTTON { nButtonID: 101, pszButtonText: PCWSTR(save.as_ptr()) };
    let cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        dwCommonButtons: TDCBF_CLOSE_BUTTON,
        pszWindowTitle: w!("MacDock"),
        pszMainInstruction: PCWSTR(title.as_ptr()),
        pszContent: PCWSTR(summary.as_ptr()),
        pszExpandedInformation: PCWSTR(details.as_ptr()),
        pszCollapsedControlText: PCWSTR(more.as_ptr()),
        pszExpandedControlText: PCWSTR(less.as_ptr()),
        pButtons: &button,
        cButtons: 1,
        nDefaultButton: IDCLOSE.0,
        cxWidth: 360,
        ..Default::default()
    };
    loop {
        let mut answer = 0;
        if unsafe { TaskDialogIndirect(&cfg, Some(&mut answer), None, None) }.is_err() {
            let alt = shell::wide(&format!("{body}\n\n{}?", l("导出报告", "Export report")));
            if unsafe { MessageBoxW(None, PCWSTR(alt.as_ptr()), w!("MacDock"), MB_YESNO | MB_DEFBUTTON2) } != IDYES {
                return;
            }
        } else if answer != 101 {
            return;
        }
        match save_as(&body) {
            Ok(()) => return,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                notice(l("文件已存在，请另选名称。", "File exists. Choose a different name."))
            }
            Err(_) => notice(l(
                "未能保存，请检查文件夹权限与可用空间。",
                "Could not save. Check folder permissions and free space.",
            )),
        }
    }
}

pub fn open() {
    // Isolate driver/COM stalls, with no resident helper and no background polling.
    if std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg("--diagnostics").spawn()).is_err() {
        notice(l(
            "无法打开环境诊断。请检查程序文件和启动权限。",
            "Could not open diagnostics. Check the application file and permissions.",
        ));
    }
}

pub fn run() {
    use windows::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    };
    let handle = unsafe { CreateMutexW(None, false, w!("Local\\MacDock.OnDemand.Diagnostics")) };
    if handle.is_ok() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if let Ok(h) = handle {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
        return;
    }
    let language = std::fs::metadata(config::path())
        .ok()
        .filter(|m| m.len() <= 4 * 1024 * 1024)
        .and_then(|_| config::read_disk())
        .and_then(|v| v.get("Language")?.as_str().map(String::from));
    i18n::set(language.as_deref().unwrap_or("auto"));
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("diagnostics".into()).spawn(move || {
        inspect(|part| {
            let _ = tx.send(part);
        });
    });
    let r = collect(rx, Duration::from_secs(7));
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    show(&r);
    if com.is_ok() {
        unsafe {
            CoUninitialize();
        }
    }
    if let Ok(h) = handle {
        unsafe {
            let _ = CloseHandle(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_stopped_missing_and_inaccessible_are_distinct() {
        let mut r = Report::default();
        for (start, state) in [
            (Ok(3), Ok(1)),
            (Ok(4), Ok(1)),
            (Ok(4), Ok(4)),
            (Err(5), Ok(4)),
            (Err(0x80070424), Err(0x80070424)),
            (Ok(2), Err(5)),
            (Ok(2), Ok(4)),
        ] {
            describe_service(&mut r, "Fixture", start, state);
        }
        use Level::*;
        assert_eq!(
            r.rows.iter().map(|v| v.0).collect::<Vec<_>>(),
            [Note, Review, Review, Unknown, Review, Unknown, Good]
        );
        assert_ne!(r.rows[1].1, r.rows[2].1);
        assert!(r.rows[3].1.contains("0x00000005"));
        assert!(r.rows[4].1.contains("0x80070424"));
    }

    #[test]
    fn media_is_anonymous_and_no_sessions_is_inconclusive() {
        use windows::Media::MediaPlaybackType as Kind;
        let mut r = Report::default();
        let mut counts = Media::default();
        counts.describe(&mut r);
        assert_eq!(r.rows[0].0, Level::Note);
        counts.total = 5;
        counts.record(r"C:\private\cloudmusic.exe", None, true);
        counts.record("SpotifyAB.SpotifyMusic_private!app", None, false);
        counts.record("chrome.exe", Some(Kind::Music), true);
        counts.record("QQMusic.exe", Some(Kind::Video), true);
        counts.record("private-unknown-id", Some(Kind::Music), true);
        counts.describe(&mut r);
        assert_eq!((counts.native, counts.netease, counts.playing), (3, 1, 2));
        assert!(!r.body().contains("private"));
        counts.unreadable = 1;
        counts.describe(&mut r);
        assert_eq!(r.rows[2].0, Level::Unknown);
    }

    #[test]
    fn startup_paths_never_escape_and_unavailable_is_not_disabled() {
        let path = r"C:\My Private Folder\macdock.exe";
        for cmd in [path, r#""c:\my private folder\macdock.exe" --quick"#] {
            assert!(menubar::matches_login(cmd, path));
        }
        for cmd in ["", r#""C:\My Private Folder\macdock.exe"extra"#, r"\\server\user\macdock.exe"] {
            assert!(!menubar::matches_login(cmd, path));
        }
        let mut report = Report::default();
        startup(&mut report, Ok(Some(path.into())), Err(5), path);
        assert_eq!(report.rows[0].0, Level::Good);
        assert_eq!(report.rows[1].0, Level::Unknown);
        startup(&mut report, Ok(Some(r#""D:\Private\macdock.exe" --token example"#.into())), Ok(Some(3)), path);
        assert_eq!(report.rows[2].0, Level::Review);
        for text in [report.body(), report.summary()] {
            assert!(!text.contains("Private") && !text.contains("example") && !text.contains(":\\"));
        }
    }

    #[test]
    fn stalled_probe_keeps_completed_sections() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut r = Report::default();
        r.add(Level::Good, "fixture", "ok");
        tx.send(r).ok().unwrap();
        let r = collect(rx, Duration::ZERO);
        assert_eq!(r.rows.len(), 2);
        assert_eq!(r.rows[0].0, Level::Good);
        assert_eq!(r.rows[1].0, Level::Unknown);
    }

    #[test]
    fn export_is_utf8_and_create_only() {
        let name = std::env::temp_dir().join(format!("macdock-export-{}.txt", std::process::id()));
        export(&name, "测试").unwrap();
        assert_eq!(export(&name, "overwrite").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&name).unwrap(), "\u{feff}测试");
        std::fs::remove_file(name).unwrap();
    }

    #[test]
    #[ignore = "read-only Windows services, registry, COM and SMTC; export in test profile only"]
    fn system_diagnostics_live() {
        let command = menubar::login_command();
        let flag = menubar::startup_flag();
        let profile = std::fs::read(config::path()).ok();
        let started = std::time::Instant::now();
        let mut r = Report::default();
        inspect(|part| r.rows.extend(part.rows));
        assert!(r.rows.len() >= 6);
        let text = r.body();
        assert!(text.contains("SMTC") || text.contains("COM / WinRT"));
        assert!(text.contains("Audiosrv") || text.contains("SCM"));
        assert!(!text.contains(":\\") && !text.contains("://") && !text.contains('@'));
        assert!(menubar::login_command() == command && menubar::startup_flag() == flag);
        assert!(profile == std::fs::read(config::path()).ok());
        let f = std::env::temp_dir().join(format!("macdock-test-report-{}.txt", std::process::id()));
        export(&f, &text).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap().trim_start_matches('\u{feff}'), text);
        std::fs::remove_file(f).unwrap();
        println!("read-only check and export {:?}\n{text}", started.elapsed());
    }
}
