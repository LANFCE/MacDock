//! 稳定分类键、自动分类、用户文件夹和分类的事务更新。
use super::{storage_result, t, Apps};

/// Stable keys for saved choices. Display order and matching priority are independent.
pub(super) const CATS: [(&str, &[&str]); 15] = [
    (
        "Utilities",
        &[
            "设置",
            "任务管理器",
            "任务计划",
            "资源管理器",
            "计算器",
            "记事本",
            "终端服务",
            "时钟",
            "工具",
            "清理",
            "截图",
            "控制面板",
            "系统",
            "查看器",
            "监视器",
            "注册表",
            "管理",
            "放大镜",
            "键盘",
            "讲述人",
            "运行",
            "备份",
            "安全中心",
            "远程",
            "快速助手",
            "字符映射",
            "驱动器",
            "诊断",
            "服务",
            "网盘",
            "空间盘",
            "共享",
            "配置",
            "实时字幕",
            "语音访问",
            "壁纸",
            "单击以执行",
            "步骤记录",
            "arke",
            "argus",
            "czkawka",
            "squirreldisk",
            "ropy",
            "translucenttb",
            "clash verge",
            "zoogvpn",
            "wallpaper engine",
            "anlink",
            "wegooswitch",
            "microsoft store",
            "personalstorage",
            "family",
            "iscsi",
            "dock settings",
            "settings",
            "control panel",
            "task manager",
            "calculator",
            "notepad",
            "explorer",
            "7-zip",
            "winrar",
            "everything",
            "powertoys",
            "security",
            "defender",
            "recovery",
            "disk",
            "registry",
            "device manager",
            "remote desktop",
            "magnifier",
            "narrator",
            "keyboard",
            "character map",
            "system",
            "windows tools",
            "nvidia",
            "amd",
            "intel",
            "msi",
            "asus",
            "armoury",
            "predator",
            "acer",
            "logitech",
            "razer",
            "corsair",
            "driver",
            "update",
            "backup",
            "vpn",
            "tailscale",
            "wireguard",
            "cpu-z",
            "hwinfo",
            "afterburner",
            "rufus",
            "snipping",
            "clock",
            "alarm",
            "print",
            "scan",
            "cleanup",
            "defrag",
            "odbc",
            "services",
            "event viewer",
            "performance",
            "resource monitor",
            "sense",
            "macdock",
            "bluetooth",
            "quick assist",
            "winget",
            "installer",
        ],
    ),
    (
        "Productivity & Finance",
        &[
            "便笺",
            "笔记",
            "邮件",
            "文档",
            "办公",
            "福昕",
            "日历",
            "power automate",
            "sticky notes",
            "word",
            "excel",
            "powerpoint",
            "outlook",
            "onenote",
            "office",
            "notion",
            "obsidian",
            "calendar",
            "mail",
            "to do",
            "todo",
            "acrobat",
            "pdf",
            "chrome",
            "edge",
            "firefox",
            "brave",
            "opera",
            "vivaldi",
            "arc",
            "zen",
            "browser",
            "claude",
            "chatgpt",
            "copilot",
            "gemini",
            "onedrive",
            "dropbox",
            "drive",
            "bank",
            "finance",
            "money",
            "wallet",
            "sticky",
            "teamviewer",
            "anydesk",
            "access",
            "publisher",
            "project",
            "visio",
            "libreoffice",
            "wps",
            "evernote",
            "trello",
            "todoist",
            "1password",
            "bitwarden",
            "keepass",
        ],
    ),
    (
        "Entertainment",
        &[
            "音乐",
            "抖音",
            "视频",
            "播放器",
            "哔哩",
            "bilibili",
            "酷狗",
            "喜马拉雅",
            "mineradio",
            "spotify",
            "netflix",
            "vlc",
            "media player",
            "music",
            "movies",
            "tv",
            "youtube",
            "prime video",
            "disney",
            "twitch",
            "potplayer",
            "mpv",
            "itunes",
            "apple music",
            "deezer",
            "tidal",
            "plex",
            "kodi",
            "jellyfin",
            "stremio",
            "podcast",
            "radio",
        ],
    ),
    (
        "Information & Reading",
        &[
            "天气",
            "资讯",
            "反馈中心",
            "获取帮助",
            "阅读",
            "翻译",
            "词典",
            "入门",
            "地图",
            "news",
            "weather",
            "maps",
            "books",
            "kindle",
            "reader",
            "wikipedia",
            "stocks",
            "tips",
            "get help",
            "feedback",
            "dictionary",
            "translate",
            "learn",
            "duolingo",
            "manual",
        ],
    ),
    (
        "Social",
        &[
            "微信",
            "腾讯会议",
            "钉钉",
            "飞书",
            "企业微信",
            "qq",
            "weixin",
            "会议",
            "聊天",
            "discord",
            "whatsapp",
            "telegram",
            "teams",
            "zoom",
            "slack",
            "skype",
            "messenger",
            "line",
            "signal",
            "instagram",
            "facebook",
            "threads",
            "phone link",
            "wechat",
            "viber",
            "people",
            "meet",
            "webex",
        ],
    ),
    (
        "Creativity",
        &[
            "剪映",
            "直播伴侣",
            "录音机",
            "相机",
            "画图",
            "照片",
            "绘图",
            "open design",
            "tapnow",
            "muse",
            "photoshop",
            "illustrator",
            "premiere",
            "after effects",
            "lightroom",
            "blender",
            "figma",
            "canva",
            "davinci",
            "resolve",
            "gimp",
            "krita",
            "inkscape",
            "paint",
            "photos",
            "clipchamp",
            "obs",
            "audacity",
            "capcut",
            "affinity",
            "camera",
            "fl studio",
            "ableton",
            "audition",
            "media encoder",
            "handbrake",
            "sound recorder",
            "voice recorder",
            "studio",
            "3d",
            "draw",
            "sketch",
            "cinema",
            "reaper",
        ],
    ),
    (
        "Developer Tools",
        &[
            "编程",
            "终端",
            "uvision",
            "命令提示符",
            "stm32",
            "st-link",
            "keil",
            "dev-c++",
            "mqttx",
            "antigravity",
            "trae",
            "qoder",
            "codearts",
            "zcode",
            "minimax code",
            "github copilot",
            "codex",
            "spyder",
            "node.js",
            "cc switch",
            "deepseek harness",
            "code",
            "visual studio",
            "git",
            "terminal",
            "powershell",
            "python",
            "node",
            "docker",
            "intellij",
            "pycharm",
            "webstorm",
            "rider",
            "clion",
            "cursor",
            "postman",
            "wsl",
            "ubuntu",
            "command prompt",
            "sublime",
            "notepad++",
            "jetbrains",
            "unity",
            "unreal",
            "godot",
            "rust",
            "ollama",
            "lm studio",
            "android studio",
            "xampp",
            "mysql",
            "postgres",
            "sql",
            "dbeaver",
            "putty",
            "winscp",
            "filezilla",
            "wireshark",
            "ghidra",
            "ida",
            "x64dbg",
            "debug",
            "sdk",
            "developer",
            "java",
            "neovim",
            "vim",
            "emacs",
            "insomnia",
            "anaconda",
            "jupyter",
            "kiro",
            "windsurf",
            "zed",
        ],
    ),
    (
        "Games",
        &[
            "游戏",
            "战网",
            "无畏契约",
            "守望先锋",
            "加速器",
            "竞技平台",
            "三角洲行动",
            "饥荒",
            "米塔",
            "鹰角",
            "渔力全开",
            "模拟器",
            "counter-strike",
            "left 4 dead",
            "原神",
            "崩坏",
            "绝区零",
            "明日方舟",
            "瓦罗兰特",
            "steam",
            "epic games",
            "game",
            "xbox",
            "minecraft",
            "riot",
            "valorant",
            "league of legends",
            "battle.net",
            "ubisoft",
            "ea app",
            "origin",
            "gog",
            "playnite",
            "roblox",
            "solitaire",
            "minecraft launcher",
            "genshin",
            "honkai",
            "rockstar",
            "nexus mods",
            "retroarch",
            "emulator",
            "yuzu",
            "ryujinx",
            "dolphin",
            "pcsx",
        ],
    ),
    (
        "AI Assistants",
        &[
            "chatgpt",
            "claude",
            "gemini",
            "cherry studio",
            "workbuddy",
            "豆包",
            "超级小爱",
            "ai管家",
            "deepseek",
            "copilot",
            "元宝",
            "kimi",
            "lm studio",
            "ollama",
        ],
    ),
    (
        "Browsers",
        &["chrome", "edge", "firefox", "brave", "opera", "vivaldi", "arc", "zen", "browser", "浏览器", "夸克"],
    ),
    (
        "Devices",
        &[
            "华硕",
            "天选姬",
            "armoury",
            "myasus",
            "asus",
            "nvidia",
            "intel",
            "realtek",
            "logitech",
            "lghub",
            "dolby",
            "aula",
            "m hub",
            "无线显示",
            "小米互联",
            "蓝牙",
            "打印机",
        ],
    ),
    (
        "System Tools",
        &[
            "任务计划",
            "注册表",
            "控制面板",
            "计算机管理",
            "系统配置",
            "系统信息",
            "驱动器",
            "监视器",
            "服务",
            "查看器",
            "防火墙",
            "安全中心",
            "内存诊断",
            "windows 工具",
            "windows 备份",
            "放大镜",
            "屏幕键盘",
            "讲述人",
            "语音访问",
            "实时字幕",
            "运行",
            "步骤记录",
            "odbc",
            "iscsi",
            "defender",
            "event viewer",
            "registry",
            "services",
            "recovery",
            "device manager",
        ],
    ),
    (
        "Files & Storage",
        &[
            "网盘",
            "空间盘",
            "磁盘",
            "资源管理器",
            "压缩",
            "arke",
            "czkawka",
            "squirreldisk",
            "personalstorage",
            "hi backup",
            "onedrive",
            "dropbox",
            "google drive",
            "7-zip",
            "winrar",
            "everything",
            "file explorer",
        ],
    ),
    (
        "Network Tools",
        &[
            "atrust",
            "远程",
            "快速助手",
            "clash",
            "vpn",
            "zoogvpn",
            "tailscale",
            "wireguard",
            "anydesk",
            "teamviewer",
            "remote desktop",
            "quick assist",
            "wegooswitch",
            "anlink",
        ],
    ),
    ("Other", &[]),
];
const OTHER: usize = CATS.len() - 1;

// Chinese labels have no word separators. Latin tokens use boundaries so
// "Edge" won't match "Ledger" and "code" won't catch a video encoder.
pub(super) fn category(name: &str) -> usize {
    let n = name.to_lowercase();
    if n.contains("android studio") || n.starts_with("jetbrains ") || n == "windows sdk" || n.starts_with("rustup") {
        return 6;
    }
    if n.contains("powertoys") || n == "flow launcher" || n == "listary" {
        return 0;
    }
    if n.contains("网盘") {
        return 12;
    }
    if n.contains("libreoffice") {
        return 1;
    }
    if n.contains("visual studio installer") {
        return 0;
    }
    if n == "ollama" || n == "openai" {
        return 8;
    }
    if n == "windows terminal" || n == "windows 终端" {
        return 6;
    }
    if n.contains("lm studio") || n.contains("cherry studio") {
        return 8;
    }
    if n.contains("github copilot") {
        return 6;
    }
    if n.starts_with("keil ") || n.starts_with("stm32") {
        return 6;
    }
    let boundary = |c: char| !c.is_ascii_alphanumeric();
    let has = |key: &str| {
        if !key.is_ascii() {
            return n.contains(key);
        }
        n.match_indices(key).any(|(i, _)| {
            n[..i].chars().next_back().is_none_or(boundary) && n[i + key.len()..].chars().next().is_none_or(boundary)
        })
    };
    for c in [6usize, 8, 9, 10, 7, 4, 2, 5, 3, 12, 13, 11, 1, 0] {
        if CATS[c].1.iter().any(|k| has(k)) {
            return c;
        }
    }
    OTHER
}

pub(super) type Categories = std::collections::BTreeMap<String, String>;
pub(super) const MAX_FOLDERS: usize = 70;

fn categories(value: Option<serde_json::Value>) -> std::io::Result<Categories> {
    Ok(value.map(serde_json::from_value).transpose()?.unwrap_or_default())
}

pub(super) fn load_categories() -> Option<Categories> {
    storage_result("read categories", crate::config::LauncherMap::Categories.read().and_then(categories))
}

pub(super) fn set_category(spec: &str, key: Option<String>) -> Option<Categories> {
    let mut saved = None;
    let result = crate::config::LauncherMap::Categories.update(|disk| {
        // 菜单会运行嵌套消息循环。只在提交时重读并修改目标应用，不能写回打开时的旧快照。
        let mut data = categories(disk.cloned())?;
        if let Some(key) = key {
            if key.starts_with("folder:") && !data.values().any(|v| v == &key) {
                let folders: std::collections::HashSet<_> =
                    data.values().filter(|v| v.starts_with("folder:")).collect();
                if folders.len() >= MAX_FOLDERS {
                    return Err(std::io::ErrorKind::InvalidInput.into());
                }
            }
            data.insert(spec.to_owned(), key);
        } else {
            data.remove(spec);
        }
        let value = serde_json::to_value(&data)?;
        saved = Some(data);
        Ok(value)
    });
    storage_result("save categories", result).and(saved)
}

impl Apps {
    pub(super) fn group_label(&self, c: usize) -> &str {
        if c < CATS.len() {
            t(CATS[c].0)
        } else {
            self.folders.get(c - CATS.len()).map(String::as_str).unwrap_or("")
        }
    }
    pub(super) fn assign_group(&mut self, spec: String, key: String) {
        let Some(data) = set_category(&spec, Some(key)) else { return };
        self.overrides = data;
        self.naming = None;
        self.cat = None;
        self.query.clear();
        self.chip_scroll = 0.;
        self.sort_out();
    }
    pub(super) fn sort_out(&mut self) {
        // 最后一个项目移出文件夹时，排序后的同一数字可能已经指向另一个文件夹。
        let selected_folder =
            self.cat.and_then(|c| c.checked_sub(CATS.len())).and_then(|i| self.folders.get(i).cloned());
        self.folders = self.overrides.values().filter_map(|v| v.strip_prefix("folder:").map(String::from)).collect();
        self.folders.sort();
        self.folders.dedup();
        self.folders.truncate(MAX_FOLDERS);
        if let Some(name) = selected_folder {
            self.cat = self.folders.iter().position(|f| f == &name).map(|i| i + CATS.len());
        }
        self.cat_of = self
            .apps
            .iter()
            .map(|a| {
                self.overrides
                    .get(&a.spec)
                    .and_then(|key| {
                        CATS.iter().position(|c| c.0 == key).or_else(|| {
                            let name = key.strip_prefix("folder:")?;
                            self.folders.iter().position(|s| s == name).map(|i| i + CATS.len())
                        })
                    })
                    .unwrap_or_else(|| category(&a.name))
            })
            .collect();
        self.cats = [8, 6, 9, 1, 4, 7, 2, 5, 12, 13, 10, 0, 11, 3, OTHER]
            .into_iter()
            .filter(|c| self.cat_of.contains(c))
            .collect();
        self.cats.splice(0..0, (CATS.len()..CATS.len() + self.folders.len()).filter(|c| self.cat_of.contains(c)));
        if self.cat.is_some_and(|c| !self.cats.contains(&c)) {
            self.cat = None;
        }
        self.filter();
    }
}
