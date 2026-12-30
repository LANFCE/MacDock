use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use super::task_file::{parse_tasks, set_task};
use super::weather::{enc, fetch_weather};
use super::{describe, tasks, tasks_path, toggle_task};

// 使用配置层提供的进程独立路径。各用例串行，避免争用同一任务测试文件。
fn with_tasks(run: impl FnOnce(&str)) {
    use std::fs;
    static SERIAL: Mutex<()> = Mutex::new(());
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let path = tasks_path();
    assert!(path.contains("macdock-test-"));
    fs::create_dir_all(crate::config::dir()).unwrap();
    run(&path);
    for name in [&path, &format!("{path}.lock")] {
        if std::path::Path::new(name).exists() {
            fs::remove_file(name).unwrap();
        }
    }
}

#[test]
fn stale_task_click_does_not_replace_an_external_edit() {
    use std::fs;
    with_tasks(|path| {
        fs::write(path, "[ ] old").unwrap();
        let (_, shown) = tasks();
        let stamp = fs::metadata(path).unwrap().modified().unwrap();
        fs::write(path, "[ ] new").unwrap();
        fs::File::options().write(true).open(path).unwrap().set_modified(stamp).unwrap();
        toggle_task(0, shown);
        assert_eq!(fs::read_to_string(path).unwrap(), "[ ] new");
        let (rows, fresh) = tasks();
        assert_eq!(rows, [(false, "new".into())]);
        assert_ne!(fresh, shown);
        toggle_task(0, shown);
        assert_eq!(fs::read_to_string(path).unwrap(), "[ ] new");
        toggle_task(0, fresh);
        assert_eq!(fs::read_to_string(path).unwrap(), "[x] new");
    });
}

#[test]
fn daily_task_reset_is_bounded_and_preserves_format() {
    use std::fs;
    with_tasks(|path| {
        let old = "\u{feff}# 保留\n  * [X] 完成  \r\n- 下一项\n";
        fs::write(path, old).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(2 * 86400)).unwrap();
        drop(file);
        let lock = fs::File::create(format!("{path}.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(tasks().0[0].0);
        drop(lock);
        let original = fs::metadata(path).unwrap().permissions();
        let mut protected = original.clone();
        protected.set_readonly(true);
        fs::set_permissions(path, protected).unwrap();
        assert!(tasks().0[0].0);
        assert_eq!(fs::read_to_string(path).unwrap(), old);
        fs::set_permissions(path, original).unwrap();
        let writer = fs::File::options().write(true).open(path).unwrap();
        assert!(tasks().0[0].0);
        drop(writer);
        assert_eq!(tasks().0, [(false, "完成".into()), (false, "下一项".into())]);
        assert_eq!(fs::read_to_string(path).unwrap(), "\u{feff}# 保留\n  * [ ] 完成  \r\n- 下一项\n");
    });
}

#[test]
fn broken_or_deleted_task_file_cannot_be_replaced_by_a_click() {
    use std::fs;
    with_tasks(|path| {
        for content in [&[0xff][..], b"[x] broken\0".as_slice()] {
            fs::write(path, "[ ] Task").unwrap();
            let (_, shown) = tasks();
            fs::write(path, content).unwrap();
            toggle_task(0, shown);
            assert_eq!(fs::read(path).unwrap(), content);
        }
        fs::write(path, "[ ] Task").unwrap();
        let (_, shown) = tasks();
        fs::remove_file(path).unwrap();
        toggle_task(0, shown);
        assert!(!std::path::Path::new(path).exists());
        assert!(tasks().0.is_empty());
    });
}

#[test]
fn tasks_parse_and_tick() {
    let text = "# header\r\n[x] Walk\r\n- Read\r\n\r\n[ ] Code\r\nStretch";
    let t = parse_tasks(text);
    assert_eq!(
        t,
        vec![(true, "Walk".into()), (false, "Read".into()), (false, "Code".into()), (false, "Stretch".into())]
    );
    let ticked = set_task(text, Some(1), true);
    assert_eq!(parse_tasks(&ticked)[1], (true, "Read".to_string()));
    assert!(ticked.starts_with("# header\r\n[x] Walk\r\n[x] Read\r\n\r\n[ ] Code"));
    let cleared = set_task(&ticked, None, false);
    assert!(parse_tasks(&cleared).iter().all(|t| !t.0));
}

#[test]
fn weather_codes_and_urls() {
    assert_eq!(describe(0).1, 0);
    assert_eq!(describe(63).0, "Rain");
    assert_eq!(describe(96).1, 6);
    assert_eq!(enc("New York"), "New%20York");
    assert_eq!(enc("São"), "S%C3%A3o");
}

/// Live check against Open-Meteo (cargo test weather_live -- --ignored --nocapture).
#[test]
#[ignore]
fn weather_live() {
    let w = fetch_weather("Tangerang", "en").unwrap();
    println!("{w:?}");
    assert!(w.temp > -60.0 && w.temp < 60.0);
}
