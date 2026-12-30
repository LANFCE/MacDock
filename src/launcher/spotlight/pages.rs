//! 系统设置页的本地化检索词和匹配顺序。

use crate::i18n::t;
use crate::launcher::search::rank;

/// A Windows settings page: its name (English, shown through `t`), its ms-settings: address, and more words
/// that find it (English, Indonesian and Chinese).
pub(super) struct Page {
    pub(super) name: &'static str,
    pub(super) uri: &'static str,
    words: &'static str,
}

pub(super) const PAGES: &[Page] = &[
    Page { name: "Wi-Fi", uri: "ms-settings:network-wifi", words: "wifi wireless internet jaringan nirkabel 无线网络 无线网" },
    Page { name: "Bluetooth & devices", uri: "ms-settings:bluetooth", words: "bluetooth devices perangkat headset earbuds 蓝牙 耳机 设备" },
    Page { name: "Network & internet", uri: "ms-settings:network-status", words: "network internet jaringan ethernet lan 以太网 网络 互联网" },
    Page { name: "VPN", uri: "ms-settings:network-vpn", words: "vpn 虚拟专用网络" },
    Page { name: "Mobile hotspot", uri: "ms-settings:network-mobilehotspot", words: "hotspot tethering 热点 网络共享" },
    Page { name: "Airplane mode", uri: "ms-settings:network-airplanemode", words: "airplane flight pesawat 飞行" },
    Page { name: "Proxy", uri: "ms-settings:network-proxy", words: "proxy 代理服务器" },
    Page { name: "Display", uri: "ms-settings:display", words: "display screen monitor resolution brightness scale layar resolusi kecerahan skala 显示 屏幕 亮度 分辨率 缩放" },
    Page { name: "Night light", uri: "ms-settings:nightlight", words: "night light blue cahaya malam 护眼 夜间 蓝光" },
    Page { name: "Graphics", uri: "ms-settings:display-advancedgraphics", words: "graphics gpu grafis 显卡 图形设置" },
    Page { name: "Sound", uri: "ms-settings:sound", words: "sound audio volume speaker microphone suara 音频 声音 扬声器" },
    Page { name: "Volume mixer", uri: "ms-settings:apps-volume", words: "volume mixer 音量 混音器" },
    Page { name: "Notifications", uri: "ms-settings:notifications", words: "notifications notifikasi pemberitahuan focus fokus 消息 通知 专注" },
    Page { name: "Power & battery", uri: "ms-settings:powersleep", words: "power battery sleep energy daya baterai tidur hemat 睡眠 电源 电池 节电" },
    Page { name: "Storage", uri: "ms-settings:storagesense", words: "storage disk space penyimpanan ruang 磁盘 空间 存储" },
    Page { name: "Multitasking", uri: "ms-settings:multitasking", words: "multitasking snap multitugas 分屏 贴靠" },
    Page { name: "Clipboard", uri: "ms-settings:clipboard", words: "clipboard papan klip 复制 粘贴 剪贴板" },
    Page { name: "Remote Desktop", uri: "ms-settings:remotedesktop", words: "remote rdp jarak jauh 远程桌面" },
    Page { name: "Activation", uri: "ms-settings:activation", words: "activation license aktivasi lisensi 许可证 激活" },
    Page { name: "Recovery", uri: "ms-settings:recovery", words: "recovery reset pemulihan 重置 恢复" },
    Page { name: "Troubleshoot", uri: "ms-settings:troubleshoot", words: "troubleshoot fix masalah 排障 故障排除" },
    Page { name: "About", uri: "ms-settings:about", words: "about specs pc name tentang spesifikasi 硬件配置 关于 电脑名称" },
    Page { name: "Personalization", uri: "ms-settings:personalization", words: "personalization personalisasi tampilan 个性化 外观" },
    Page { name: "Background", uri: "ms-settings:personalization-background", words: "background wallpaper latar 壁纸 桌面背景" },
    Page { name: "Colors", uri: "ms-settings:colors", words: "colors dark mode light accent warna gelap terang 深色模式 浅色模式 主题色 强调色" },
    Page { name: "Themes", uri: "ms-settings:themes", words: "themes tema 主题" },
    Page { name: "Lock screen", uri: "ms-settings:lockscreen", words: "lock screen kunci 锁屏" },
    Page { name: "Taskbar", uri: "ms-settings:taskbar", words: "taskbar bilah tugas 任务栏" },
    Page { name: "Fonts", uri: "ms-settings:fonts", words: "fonts huruf 字体" },
    Page { name: "Installed apps", uri: "ms-settings:appsfeatures", words: "apps uninstall programs aplikasi hapus copot 卸载 应用程序" },
    Page { name: "Default apps", uri: "ms-settings:defaultapps", words: "default apps browser bawaan 浏览器 默认应用" },
    Page { name: "Startup apps", uri: "ms-settings:startupapps", words: "startup boot login 开机启动 启动项" },
    Page { name: "Optional features", uri: "ms-settings:optionalfeatures", words: "optional features fitur 可选功能" },
    Page { name: "Your info", uri: "ms-settings:yourinfo", words: "account profile akun 账号 账户 个人资料" },
    Page { name: "Sign-in options", uri: "ms-settings:signinoptions", words: "sign password pin hello fingerprint sandi masuk 密码 指纹 登录" },
    Page { name: "Date & time", uri: "ms-settings:dateandtime", words: "date time clock timezone tanggal waktu jam zona 时间 时区 时钟" },
    Page { name: "Language & region", uri: "ms-settings:regionlanguage", words: "language region bahasa wilayah 地区 语言" },
    Page { name: "Keyboard", uri: "ms-settings:keyboard", words: "keyboard typing papan ketik 键盘 输入 打字" },
    Page { name: "Mouse", uri: "ms-settings:mousetouchpad", words: "mouse cursor pointer kursor 鼠标 光标 指针" },
    Page { name: "Touchpad", uri: "ms-settings:devices-touchpad", words: "touchpad trackpad gestures gestur 触控板 手势" },
    Page { name: "Printers & scanners", uri: "ms-settings:printers", words: "printers scanners printer pemindai cetak 打印 扫描" },
    Page { name: "Game Mode", uri: "ms-settings:gaming-gamemode", words: "game gaming permainan 游戏" },
    Page { name: "Accessibility", uri: "ms-settings:easeofaccess", words: "accessibility aksesibilitas 无障碍" },
    Page { name: "Text size", uri: "ms-settings:easeofaccess-display", words: "text size font ukuran teks 字号 字体大小" },
    Page { name: "Privacy & security", uri: "ms-settings:privacy", words: "privacy security privasi keamanan 隐私 安全" },
    Page { name: "Camera", uri: "ms-settings:privacy-webcam", words: "camera webcam kamera 摄像头 相机" },
    Page { name: "Microphone", uri: "ms-settings:privacy-microphone", words: "microphone mic mikrofon 麦克风 话筒" },
    Page { name: "Location", uri: "ms-settings:privacy-location", words: "location gps lokasi 定位 位置" },
    Page { name: "Windows Update", uri: "ms-settings:windowsupdate", words: "update upgrade pembaruan 系统更新 升级" },
];

/// How well a settings page matches: as an app name would (its English or shown name), or 1 when each word of
/// the search starts one of its words ("dark mode", "layar").
pub(super) fn page_rank(p: &Page, q: &str) -> Option<u8> {
    let by_name = [rank(p.name, q), rank(t(p.name), q)].into_iter().flatten().min().filter(|&r| r <= 3);
    let by_word = (q.chars().count() >= 2
        && q.split_whitespace().all(|qw| p.words.split(' ').any(|w| w.starts_with(qw))))
    .then_some(1);
    [by_name, by_word].into_iter().flatten().min()
}
