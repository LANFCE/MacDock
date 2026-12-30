//! 仅在当前测试创建的临时目录内验证覆盖与清理。
use super::save_png;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const ORIGINAL: &[u8] = b"original bytes";

struct Sample {
    dir: PathBuf,
    file: String,
}

impl Sample {
    fn new() -> Self {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let dir = loop {
            let ticket = SERIAL.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("macdock-png-test-{pid}-{ticket}"));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("test directory creation failed: {e}"),
            }
        };
        let file = dir.join("保留 原图.png").into_os_string().into_string().unwrap();
        fs::write(&file, ORIGINAL).unwrap();
        Self { dir, file }
    }

    fn unchanged(&self) {
        assert_eq!(fs::read(&self.file).unwrap(), ORIGINAL);
        assert_eq!(fs::read_dir(&self.dir).unwrap().count(), 1, "temporary PNG left behind");
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.dir);
    }
}

#[test]
fn png_short_pixel_buffer_preserves_the_existing_file() {
    let sample = Sample::new();
    assert!(!save_png(&sample.file, 2, 2, &[255; 4]));
    sample.unchanged();
}

#[test]
fn png_invalid_dimensions_or_path_do_not_touch_the_target() {
    let sample = Sample::new();
    for (w, h) in [(0, 1), (1, 0), (65536, 65536), (u32::MAX, 4)] {
        assert!(!save_png(&sample.file, w, h, &[0; 4]));
    }
    for invalid in [
        format!("{}\0ignored", sample.file),
        format!("{}:alt", sample.file),
        sample.dir.to_str().unwrap().to_owned(),
        sample.dir.join("missing/child.png").to_str().unwrap().to_owned(),
    ] {
        assert!(!save_png(&invalid, 1, 1, &[0; 4]));
    }
    sample.unchanged();
}

#[test]
fn png_read_only_or_locked_file_cannot_be_replaced() {
    use std::os::windows::fs::OpenOptionsExt;

    let sample = Sample::new();
    let permissions = fs::metadata(&sample.file).unwrap().permissions();
    let mut locked = permissions.clone();
    locked.set_readonly(true);
    fs::set_permissions(&sample.file, locked).unwrap();
    let saved = save_png(&sample.file, 1, 1, &[255; 4]);
    fs::set_permissions(&sample.file, permissions).unwrap();
    assert!(!saved);
    sample.unchanged();

    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&sample.file).unwrap();
    let saved = save_png(&sample.file, 1, 1, &[255; 4]);
    drop(held);
    assert!(!saved);
    sample.unchanged();
}

#[test]
fn png_temp_creation_refuses_existing_entries_and_partial_writes_are_discarded() {
    let sample = Sample::new();
    let target = std::path::Path::new(&sample.file);
    super::with_wic(|_| {
        assert!(super::new_stream(target).is_none());
        let mut written = 0;
        let failed = super::replace_png(target, |stream| {
            let data = b"partial";
            // SAFETY: 写入的七个字节及输出计数在同步调用期间有效。
            unsafe {
                stream.Write(data.as_ptr().cast(), data.len() as u32, Some(&mut written)).ok()?;
            }
            Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
        });
        assert_eq!(written, 7);
        assert!(failed.is_none());
        Some(())
    })
    .unwrap();
    sample.unchanged();
}

#[test]
fn png_overlapping_saves_keep_the_complete_result_and_balance_com() {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    std::thread::spawn(|| {
        let sample = Sample::new();
        let pixels = [7, 117, 251, 255];
        let outer = super::with_wic(|_| {
            super::replace_png(std::path::Path::new(&sample.file), |_| {
                assert!(save_png(&sample.file, 1, 1, &pixels));
                Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
            })
        });
        assert!(outer.is_none());
        let image = super::image_file(&sample.file, 1).unwrap();
        assert_eq!(image.data(), pixels);
        assert_eq!(fs::read_dir(&sample.dir).unwrap().count(), 1);
        // SAFETY: 新工作线程在嵌套 MTA 调用后应当能切换到 STA，并保留调用者的初始化。
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().unwrap();
        let saved = save_png(&sample.file, 1, 1, &pixels);
        unsafe { CoUninitialize() };
        assert!(saved);
    })
    .join()
    .unwrap();
}
