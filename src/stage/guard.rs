//! Survive a native failure while opening the first live preview on a display.
//! The UI thread arms this once, never for icons-only mode or an empty sidebar.
//! Even an abrupt process exit (where no Rust panic hook runs) leaves a clue.
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
const MARKER: &[u8] = b"MacDock stage preview v1\n";
static RECOVERED: AtomicBool = AtomicBool::new(false);

fn path() -> PathBuf {
    PathBuf::from(crate::config::dir()).join("stage-preview.pending")
}

pub(super) fn recovered() -> bool {
    RECOVERED.load(Ordering::Relaxed)
}

fn interrupted(path: &Path) -> bool {
    let mut bytes = [0u8; 64];
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    file.read(&mut bytes).ok().and_then(|n| bytes.get(..n)) == Some(MARKER)
}

// 未能持久化时继续保留崩溃线索。配置文件可能暂时被锁定或损坏，此时
// 本次启动也要进入保护模式，而下次启动仍有机会再次完成恢复。
fn resolve(path: &Path, persist: impl FnOnce() -> bool) -> bool {
    if !interrupted(path) {
        return false;
    }
    if persist() && interrupted(path) {
        let _ = fs::remove_file(path);
    }
    true
}

pub(crate) fn recover_interrupted(cfg: &mut crate::config::Config) {
    if resolve(&path(), || cfg.save_stage_fallback()) {
        RECOVERED.store(true, Ordering::Relaxed);
    }
}

/// 仅在用户主动从保护模式切回实时预览时调用。若初次恢复未落盘，
/// 重新确认用户选择已经写入，避免旧标志在下次启动时覆盖新选择。
pub(super) fn acknowledge_live_choice() {
    if recovered() {
        resolve(&path(), || crate::config::save_key("StageIconsOnly", false.into()));
    }
}

#[derive(Default)]
pub(super) struct Probe {
    attempted: bool,
}

pub(super) struct Guard(PathBuf);
impl Probe {
    pub(super) fn begin(&mut self, live: bool) -> Option<Guard> {
        if !live || self.attempted {
            return None;
        }
        self.attempted = true;
        Guard::arm(path())
    }
}

impl Guard {
    fn arm(path: PathBuf) -> Option<Self> {
        let mut f = fs::OpenOptions::new().create_new(true).write(true).open(&path).ok()?;
        let guard = Self(path);
        f.write_all(MARKER).ok()?;
        Some(guard)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_first_frame_is_detected_once() {
        let dir = std::env::temp_dir().join(format!("MacDock-preview-probe-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("stage-preview.pending");
        drop(Guard::arm(file.clone()).unwrap());
        assert!(!resolve(&file, || panic!("没有有效标志时不能写配置")));
        // A separate process exits while the first live draw is armed.
        // A normal return would run the destructor and remove the marker.
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "stage::guard::tests::interrupted_preview_child", "--ignored"])
            .env("MACDOCK_PREVIEW_TEST_ROOT", &dir)
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(64));
        assert!(resolve(&file, || false));
        assert_eq!(fs::read(&file).unwrap(), MARKER);
        assert!(resolve(&file, || true));
        assert!(!resolve(&file, || panic!("没有有效标志时不能写配置")));
        fs::write(&file, b"not a preview marker").unwrap();
        assert!(Guard::arm(file.clone()).is_none());
        assert!(!resolve(&file, || panic!("没有有效标志时不能写配置")));
        assert_eq!(fs::read(&file).unwrap(), b"not a preview marker");
        fs::remove_file(&file).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
    #[test]
    #[ignore = "test subprocess only"]
    fn interrupted_preview_child() {
        let Some(dir) = std::env::var_os("MACDOCK_PREVIEW_TEST_ROOT") else {
            return;
        };
        let _guard = Guard::arm(PathBuf::from(dir).join("stage-preview.pending")).unwrap();
        std::process::exit(64);
    }

    #[test]
    fn empty_or_compatible_paint_never_arms() {
        let mut p = Probe::default();
        assert!(p.begin(false).is_none() && !p.attempted);
        p.attempted = true;
        assert!(p.begin(true).is_none());
    }
}
