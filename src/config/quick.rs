//! 快捷应用轮盘（Quick Switcher）的配置结构、校验与 JSON 编解码。
//! 独立于 `dock::quick` 交互层，避免 `config -> dock` 反向依赖。

use serde_json::{json, Value};

/// 支持的触发快捷键数量（含 0 = 关闭）。须与 `dock::quick::KEYS` 长度一致。
pub(crate) const TRIGGER_COUNT: usize = 9;

/// 校验快捷轮盘槽位是否指向合法的应用标识或绝对路径可执行/快捷方式文件。
pub(crate) fn valid_spec(spec: &str) -> bool {
    let s = spec.to_lowercase();
    !s.contains(['"', '\r', '\n', '\0'])
        && ((s.starts_with("shell:appsfolder\\") && s.len() > 17)
            || (std::path::Path::new(spec).is_absolute() && (s.ends_with(".exe") || s.ends_with(".lnk"))))
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Prefs {
    pub trigger: u8,
    pub(crate) tap: bool,
    pub(crate) slots: Option<[String; 8]>,
}

impl Prefs {
    pub fn read(v: Value) -> Self {
        let trigger = v["trigger"].as_u64().filter(|&k| k < TRIGGER_COUNT as u64).unwrap_or(0) as u8;
        let slots = v["apps"].as_array().map(|a| {
            std::array::from_fn(|i| {
                a.get(i).and_then(Value::as_str).filter(|s| valid_spec(s)).unwrap_or_default().to_owned()
            })
        });
        Self { trigger, slots, tap: v["tap_previous"].as_bool().unwrap_or(false) }
    }

    pub fn json(&self) -> Value {
        json!({"trigger": self.trigger, "apps": self.slots, "tap_previous": self.tap})
    }

    pub(crate) fn seed(&mut self, pins: &[String]) -> &mut [String; 8] {
        self.slots.get_or_insert_with(|| {
            let mut it = pins.iter().filter(|s| valid_spec(s));
            std::array::from_fn(|_| it.next().cloned().unwrap_or_default())
        })
    }
}
