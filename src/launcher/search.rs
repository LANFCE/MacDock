//! 应用名、别名、首字母及设置页的检索排序。只计算候选分数，不改面板状态。
use super::catalog::App;
use crate::i18n::t;

// A small offline dictionary for common localized names, without a background indexer.
pub(super) fn alias_match(name: &str, query: &str) -> bool {
    if query.len() < 2 {
        return false;
    }
    const GROUPS: &[&[&str]] = &[
        &["微信", "wechat", "weixin", "wx"],
        &["企业微信", "wecom", "qywx"],
        &["飞书", "feishu", "lark", "fs"],
        &["钉钉", "dingding", "dingtalk"],
        &["浏览器", "browser"],
        &["谷歌浏览器", "chrome", "guge"],
        &["火狐", "firefox"],
        &["微软浏览器", "edge"],
        &["记事本", "notepad", "jishiben", "jsb"],
        &["计算器", "calculator", "jisuanqi", "jsq"],
        &["截图工具", "snipping tool", "jietu", "jtgj"],
        &["文件资源管理器", "file explorer", "zyglq"],
        &["任务管理器", "task manager", "rwglq"],
        &["终端", "terminal", "zhongduan"],
        &["设置", "settings", "shezhi"],
        &["网易云音乐", "netease cloud music", "wyy"],
        &["哔哩哔哩", "bilibili", "b站"],
        &["visual studio code", "vscode"],
        &["chatgpt", "openai", "gpt"],
        &["百度网盘", "baidunetdisk", "bdwp"],
        &["剪映", "jianying", "capcut"],
        &["画图", "paint", "huatu"],
        &["照片", "photos", "zhaopian"],
    ];
    GROUPS.iter().any(|g| {
        g.iter().any(|a| a.starts_with(query))
            && g.iter().any(|a| {
                name == *a || name.strip_prefix("microsoft ") == Some(*a) || name.strip_prefix("google ") == Some(*a)
            })
    })
}

pub(super) fn swapped_prefix(name: &str, q: &str) -> bool {
    if !q.is_ascii() || q.len() < 4 {
        return false;
    }
    let Some(n) = name.as_bytes().get(..q.len()) else { return false };
    let q = q.as_bytes();
    let Some(i) = n.iter().zip(q).position(|(a, b)| a != b) else { return false };
    i + 1 < q.len() && n[i] == q[i + 1] && n[i + 1] == q[i] && n[i + 2..] == q[i + 2..]
}

impl App {
    pub(super) fn search_rank(&self, query: &str) -> Option<u8> {
        let original = rank(&self.name, query).or_else(|| {
            let name = self.name.to_lowercase();
            if alias_match(&name, query) {
                Some(2)
            } else if swapped_prefix(&name, query) {
                Some(4)
            } else {
                None
            }
        });
        if self.spec == "macdock:settings" {
            original.into_iter().chain(rank(&self.display_name().to_lowercase(), query)).min()
        } else {
            original
        }
    }

    pub(super) fn display_name(&self) -> &str {
        if self.spec == "macdock:settings" {
            t("Dock Settings")
        } else {
            &self.name
        }
    }
}

/// How well an app name matches a search (lower case), best first: the name starts with it (0), a word in it
/// does (1), its initials do ("vsc" for Visual Studio Code, "ps" for PowerShell) (2), it is anywhere in the name
/// (3), or its letters come in order and close together ("chrme" for Chrome, a typo that drops a letter) (4).
pub(super) fn rank(name: &str, q: &str) -> Option<u8> {
    let n = name.to_lowercase();
    if q.is_empty() {
        return None;
    }
    if n.starts_with(q) {
        return Some(0);
    }
    if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        return Some(1);
    }
    if q.chars().count() >= 2 && initials(name).starts_with(q) {
        return Some(2);
    }
    if n.contains(q) {
        return Some(3);
    }
    if q.chars().count() >= 3 && subsequence_span(&n, q).is_some_and(|span| span <= q.chars().count() * 2) {
        return Some(4);
    }
    None
}

/// The first letter of every word, lower case. A word starts after a space or punctuation, at a capital that
/// follows a small letter (PowerShell), and at a digit that follows a letter.
pub(super) fn initials(name: &str) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in name.chars() {
        let start = match prev {
            None => c.is_alphanumeric(),
            Some(p) => {
                c.is_alphanumeric()
                    && (!p.is_alphanumeric()
                        || (c.is_uppercase() && p.is_lowercase())
                        || (c.is_ascii_digit() && !p.is_ascii_digit()))
            }
        };
        if start {
            out.extend(c.to_lowercase());
        }
        prev = Some(c);
    }
    out
}

/// How many characters of `n` the letters of `q` span when found in order (the tightest match from each start).
fn subsequence_span(n: &str, q: &str) -> Option<usize> {
    let n: Vec<char> = n.chars().collect();
    let q: Vec<char> = q.chars().collect();
    let mut best: Option<usize> = None;
    for start in 0..n.len() {
        if n[start] != q[0] {
            continue;
        }
        let (mut i, mut j) = (start, 0);
        while i < n.len() && j < q.len() {
            if n[i] == q[j] {
                j += 1;
            }
            i += 1;
        }
        if j == q.len() {
            let span = i - start;
            best = Some(best.map_or(span, |b: usize| b.min(span)));
        }
    }
    best
}
