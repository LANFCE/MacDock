//! 每块显示器的窗口过滤选项。共用的固定项和全局布局归主配置所有。
use super::Dock;
use crate::display::Display;
use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_OK};

// Only presentation overrides are local. Pinned apps and global settings still sync.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(super) struct Profile {
    pub(super) size: Option<f64>,
    pub(super) zoom: Option<f64>,
    pub(super) inset: Option<f64>,
    pub(super) local: bool,
}
impl Profile {
    pub(super) fn key(display: Display) -> Option<String> {
        use windows::Win32::Graphics::Gdi::*;
        // SAFETY: Display 的句柄仅供同步查询，两个结构均已初始化大小，失效显示器返回 None。
        unsafe {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = std::mem::size_of_val(&info) as u32;
            if !GetMonitorInfoW(display.id, &mut info.monitorInfo).as_bool() {
                return None;
            }
            let mut dev = DISPLAY_DEVICEW::default();
            dev.cb = std::mem::size_of_val(&dev) as u32;
            let string = |v: &[u16]| String::from_utf16_lossy(&v[..v.iter().position(|x| *x == 0).unwrap_or(v.len())]);
            if EnumDisplayDevicesW(windows::core::PCWSTR(info.szDevice.as_ptr()), 0, &mut dev, 1).as_bool()
                && dev.DeviceID[0] != 0
            {
                return Some(string(&dev.DeviceID));
            }
            Some(string(&info.szDevice))
        }
    }
    pub(super) fn load(d: Display) -> Self {
        let local = Self::key(d)
            .and_then(|key| {
                crate::config::read_display_profiles()
                    .ok()
                    .flatten()
                    .and_then(|root| root.get(key)?.get("local")?.as_bool())
            })
            .unwrap_or_default();
        Self { local, ..Self::default() }
    }

    pub(super) fn save(self, d: Display) -> bool {
        let Some(key) = Self::key(d) else { return false };
        crate::config::update_display_profiles(|old| merge_local(old, &key, self.local)).is_ok()
    }
}

/// 只修改当前显示器的 local。保留其他屏、旧版展示参数和较新版本写入的所有未知字段。
/// 若未来版本修改了该项的数据类型，拒绝改写，避免覆盖无法解释的记录。
fn merge_local(old: Option<&serde_json::Value>, key: &str, local: bool) -> std::io::Result<serde_json::Value> {
    use serde_json::{Map, Value};
    use std::io::ErrorKind::InvalidData;
    let mut root = old.cloned().unwrap_or_else(|| Value::Object(Map::new()));
    let map = root.as_object_mut().ok_or(InvalidData)?;
    let record = map.entry(key).or_insert_with(|| Value::Object(Map::new()));
    let fields = record.as_object_mut().ok_or(InvalidData)?;
    if fields.get("local").is_some_and(|v| !v.is_boolean()) {
        return Err(InvalidData.into());
    }
    if local {
        fields.insert("local".to_owned(), Value::Bool(true));
    } else {
        fields.remove("local");
        if fields.is_empty() {
            map.remove(key);
        }
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::merge_local;
    use serde_json::json;

    #[test]
    fn display_switch_changes_only_the_current_monitors_owned_key() {
        let old = json!({"left":{"size":44, "custom":{"x":"保留"}}, "right":{"local":true}, "revision":3});
        let next = merge_local(Some(&old), "left", true).unwrap();
        assert_eq!(next["left"]["local"], true);
        assert_eq!(merge_local(Some(&next), "left", false).unwrap(), old);
        let only = merge_local(None, "single", true).unwrap();
        assert_eq!(only, json!({"single":{"local":true}}));
        assert_eq!(merge_local(Some(&only), "single", false).unwrap(), json!({}));
        assert_eq!(merge_local(Some(&old), "absent", false).unwrap(), old);
    }

    #[test]
    fn future_profile_formats_are_not_truncated() {
        for old in [json!([]), json!({"screen":"v2"}), json!({"screen":null}), json!({"screen":{"local":7}})] {
            assert_eq!(merge_local(Some(&old), "screen", true).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        }
    }
}

impl Dock {
    pub(super) fn toggle_local_windows(&mut self) {
        let mut next = self.profile;
        next.local = !next.local;
        if next.save(self.display) {
            self.profile = next;
            self.refresh(true);
            self.apply_display();
        } else {
            unsafe {
                MessageBoxW(self.hwnd, w!("显示器配置无法保存，已保留原设置。"), w!("程序坞"), MB_OK);
            }
        }
    }
}
