//! 底层 UTF-16 与 ASCII 忽略大小写比较原语。

/// 将 UTF-8 字符串编码为以 NUL 结尾的 UTF-16 缓冲区。
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// 从可能以 NUL 结尾的 UTF-16 切片解码字符串（首个 NUL 之前）。
pub(crate) fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// 按 ASCII 忽略大小写比较两个字符串。
pub(crate) fn eq_ic(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

#[cfg(test)]
mod tests {
    use super::{eq_ic, from_wide, wide};

    #[test]
    fn wide_roundtrip_and_nul_termination() {
        let samples = ["", "MacDock", "程序坞", "a\u{1F600}b"];
        for s in samples {
            let w = wide(s);
            assert_eq!(w.last(), Some(&0));
            assert_eq!(from_wide(&w), s);
        }
        // 无 NUL 结尾时解码整个切片
        let raw: Vec<u16> = "hi".encode_utf16().collect();
        assert_eq!(from_wide(&raw), "hi");
        // 遇到首个 NUL 截断
        let with_tail: Vec<u16> = "ok\0ignored".encode_utf16().collect();
        assert_eq!(from_wide(&with_tail), "ok");
        // 非法代理项安全替换为 U+FFFD
        assert_eq!(from_wide(&[0xD800, 0]), "\u{FFFD}");
    }

    #[test]
    fn eq_ic_ascii_only() {
        assert!(eq_ic("Chrome.exe", "chrome.EXE"));
        assert!(!eq_ic("a", "b"));
        assert!(eq_ic("程序坞", "程序坞"));
        // 非 ASCII 大小写不做 Unicode 折叠，保持与 eq_ignore_ascii_case 一致
        assert!(!eq_ic("Ä", "ä"));
    }
}
