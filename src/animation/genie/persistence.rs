//! 单个编码工作线程负责发布和撤销磁盘快照。调用方不能直接改动写入队列。
use super::*;

pub(super) struct WriteJob {
    pub(super) key: isize,
    pub(super) pid: u32,
    pub(super) file: String,
    pub(super) img: Arc<Pixmap>,
}

// One short-lived encoder. A rapid reversal invalidates the write before
// publication; the window fan can never open a partially encoded PNG.
#[derive(Default)]
struct Writes {
    published: HashMap<isize, std::sync::Weak<Pixmap>>,
    running: bool,
    active: Option<isize>,
    pending: std::collections::VecDeque<WriteJob>,
}

impl Writes {
    fn cancel(&mut self, key: isize) {
        if self.active == Some(key) {
            self.active = None;
        }
        self.pending.retain(|j| j.key != key);
        self.published.remove(&key);
    }

    fn durable(&self, key: isize, img: &Arc<Pixmap>) -> bool {
        self.published.get(&key).is_some_and(|p| std::ptr::eq(p.as_ptr(), Arc::as_ptr(img)))
    }
    fn enqueue(&mut self, job: WriteJob) {
        self.cancel(job.key);
        self.pending.push_back(job);
        while self.pending.len() > 4
            || (self.pending.len() > 1 && self.pending.iter().map(|j| j.img.data().len()).sum::<usize>() > 24 << 20)
        {
            self.pending.pop_front();
        }
    }
}

static WRITES: std::sync::LazyLock<Mutex<Writes>> = std::sync::LazyLock::new(Default::default);

pub(super) fn queue_write(job: WriteJob) {
    let Ok(mut q) = WRITES.lock() else { return };
    q.enqueue(job);
    if q.running {
        return;
    }
    q.running = true;
    if std::thread::Builder::new().name("persist".into()).spawn(write_snapshots).is_err() {
        *q = Writes::default();
    }
}

fn write_snapshots() {
    let dir = snap_dir();
    let _ = std::fs::create_dir_all(&dir);
    let tmp = std::path::Path::new(&dir).join("encoding.part");
    loop {
        let job = {
            let Ok(mut q) = WRITES.lock() else { return };
            let Some(j) = q.pending.pop_front() else {
                q.running = false;
                return;
            };
            q.active = Some(j.key);
            j
        };
        let img = &job.img;
        let saved = crate::gfx::save_png(&tmp.to_string_lossy(), img.width(), img.height(), img.data());
        let old = snap_files(job.key);
        let Ok(mut q) = WRITES.lock() else { return };
        let valid = q.active.take() == Some(job.key) && shell::window_pid(hwnd_of(job.key)) == job.pid;
        if saved && valid && std::fs::rename(&tmp, &job.file).is_ok() {
            q.published.retain(|_, v| v.strong_count() > 0);
            q.published.insert(job.key, Arc::downgrade(img));
            drop(q);
            for path in old {
                if path != std::path::Path::new(&job.file) {
                    let _ = std::fs::remove_file(path);
                }
            }
        } else {
            drop(q);
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[test]
fn snapshot_queue_cancels_stale_and_bounds_backlog() {
    let mut q = Writes { active: Some(1), ..Default::default() };
    let img = Arc::new(Pixmap::new(1, 1).unwrap());
    for key in [1, 2, 3, 4, 5, 3] {
        q.enqueue(WriteJob { key, pid: 1, file: String::new(), img: img.clone() });
    }
    assert_eq!(q.active, None);
    assert_eq!(q.pending.iter().map(|j| j.key).collect::<Vec<_>>(), [2, 4, 5, 3]);
    q.published.insert(5, Arc::downgrade(&img));
    assert!(q.durable(5, &img));
    assert!(!q.durable(5, &Arc::new(img.as_ref().clone())));
    q.cancel(5);
    assert!(!q.durable(5, &img));
    assert_eq!(q.pending.len(), 3);
}

pub(super) fn snap_dir() -> String {
    if cfg!(test) {
        return format!("{}\\snaps", crate::config::dir());
    }
    format!("{}\\MacDock-Preview-V2\\snaps", std::env::var("LOCALAPPDATA").unwrap_or_default())
}

pub(super) fn snap_files(h: isize) -> Vec<std::path::PathBuf> {
    let prefix = format!("{h}_");
    std::fs::read_dir(snap_dir())
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name().is_some_and(|n| {
                        let n = n.to_string_lossy();
                        n.starts_with(&prefix)
                            && n.strip_suffix(".png").is_some_and(|stem| {
                                stem.split('_').count() == 6 && stem.split('_').all(|v| v.parse::<i64>().is_ok())
                            })
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn forget(h: isize) {
    if let Ok(mut q) = WRITES.lock() {
        q.cancel(h);
    }
    for f in snap_files(h) {
        let _ = std::fs::remove_file(f);
    }
}

/// 帧循环不能为编码器等待。None 表示下轮再试，false 表示此图尚未发布。
pub(super) fn take_published(key: isize, img: &Arc<Pixmap>) -> Option<bool> {
    let mut writes = WRITES.try_lock().ok()?;
    if !writes.durable(key, img) {
        return Some(false);
    }
    writes.published.remove(&key);
    Some(true)
}
