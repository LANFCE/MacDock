//! 临时接管 Windows 最小化动画。正常退出仅恢复本进程持有的设置。
use super::*;

// The animation toggle is transient and process-owned. A failure to read a
// preference is never permission to turn it on. Do not alter the user's profile.
static SUPPRESSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn system_animation() -> Option<bool> {
    let mut ai = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
    unsafe {
        SystemParametersInfoW(
            SPI_GETANIMATION,
            ai.cbSize,
            Some((&mut ai as *mut ANIMATIONINFO).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    Some(ai.iMinAnimate != 0)
}

pub(crate) fn saved_animation() -> Result<Option<bool>, u32> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 8];
    let mut len = size_of_val(&buf) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\Desktop\\WindowMetrics"),
            w!("MinAnimate"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if result.0 == 2 {
        return Ok(None);
    }
    if result.is_err() {
        return Err(result.0);
    }
    match &buf[..len as usize / 2] {
        [48, 0] => Ok(Some(false)),
        [49, 0] => Ok(Some(true)),
        _ => Err(13),
    }
}

fn may_resume(owned: bool, current: Option<bool>, saved: Result<Option<bool>, u32>) -> bool {
    owned && current == Some(false) && matches!(saved, Ok(None | Some(true)))
}

pub(super) fn suppress() {
    if system_animation() == Some(true) && set_min_animate(false) {
        SUPPRESSED.store(true, Ordering::Release);
    }
}

fn restore_owned(
    owned: &std::sync::atomic::AtomicBool,
    current: impl FnOnce() -> Option<bool>,
    saved: impl FnOnce() -> Result<Option<bool>, u32>,
    apply: impl FnOnce() -> bool,
) {
    if !owned.swap(false, Ordering::AcqRel) {
        return;
    }
    let current = current();
    if current == Some(true) {
        return;
    }
    let saved = saved();
    if saved == Ok(Some(false)) {
        return;
    }
    // 读取偏好失败不能解释为同意开启动画。失败时保留所有权，以便退出时再尝试一次。
    if !may_resume(true, current, saved) || !apply() {
        owned.store(true, Ordering::Release);
    }
}

pub(crate) fn restore_system_animation() {
    restore_owned(&SUPPRESSED, system_animation, saved_animation, || set_min_animate(true));
}

// Only the explicit --restore command can restore without process ownership.
pub(crate) fn recover_saved_animation() {
    if let (Ok(Some(saved)), Some(current)) = (saved_animation(), system_animation()) {
        if saved != current {
            set_min_animate(saved);
        }
    }
}

fn set_min_animate(on: bool) -> bool {
    let mut ai = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: on as i32 };
    unsafe {
        SystemParametersInfoW(SPI_SETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SPIF_SENDCHANGE).is_ok()
    }
}

#[test]
fn animation_cleanup_respects_ownership() {
    assert!(!may_resume(false, Some(false), Ok(Some(true))));
    assert!(!may_resume(true, Some(false), Ok(Some(false))));
    assert!(!may_resume(true, None, Ok(Some(true))));
    assert!(!may_resume(true, Some(true), Ok(None)));
    assert!(may_resume(true, Some(false), Ok(Some(true))));
    assert!(!may_resume(true, Some(false), Err(5)));
    assert!(may_resume(true, Some(false), Ok(None)));
}

#[test]
fn failed_animation_restore_keeps_ownership_until_a_confirmed_result() {
    use std::sync::atomic::AtomicBool;
    let owned = AtomicBool::new(true);
    for (current, saved) in [(None, Ok(None)), (Some(false), Err(5)), (Some(false), Err(13))] {
        restore_owned(&owned, || current, || saved, || panic!("unknown preference"));
        assert!(owned.load(Ordering::Acquire));
    }
    restore_owned(&owned, || Some(false), || Ok(Some(true)), || false);
    assert!(owned.load(Ordering::Acquire));
    restore_owned(&owned, || Some(false), || Ok(Some(true)), || true);
    assert!(!owned.load(Ordering::Acquire));
    restore_owned(&owned, || panic!("unowned"), || panic!("unowned"), || panic!("unowned"));
    owned.store(true, Ordering::Release);
    restore_owned(&owned, || Some(false), || Ok(Some(false)), || panic!("user disabled"));
    assert!(!owned.load(Ordering::Acquire));
}
