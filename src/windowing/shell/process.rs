//! 进程查询只借用一次句柄。所有返回值复制到 Rust，缓存不占用系统句柄。
use super::from_wide;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: 只封装 OpenProcess 成功返回的句柄，不克隆或转交所有权。
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Process {
    fn open(pid: u32) -> Option<Self> {
        if pid == 0 {
            return None;
        }
        // SAFETY: 不继承句柄，只申请读取映像路径所需的有限查询权限。
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok().map(Self)
    }

    fn image_path(&self) -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: 仅同步写入传入的 UTF-16 缓冲区。调用失败时长度不能用作切片下标。
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
        Some(from_wide(buf.get(..len as usize)?))
    }

    fn aumid(&self) -> Option<String> {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        // SAFETY: 句柄与数组均覆盖整个调用。不支持应用 ID 的进程可单独返回路径。
        if unsafe { GetApplicationUserModelId(self.0, &mut len, PWSTR(buf.as_mut_ptr())) }.is_err() {
            return None;
        }
        Some(from_wide(buf.get(..len as usize)?))
    }
}

pub(crate) fn query_process(pid: u32) -> (Option<String>, Option<String>) {
    let Some(process) = Process::open(pid) else {
        return (None, None);
    };
    (process.image_path(), process.aumid())
}

/// File name of the current process image for the supplied PID, uncached.
pub(crate) fn exe_name(pid: u32) -> Option<String> {
    let path = Process::open(pid)?.image_path()?;
    Some(path.rsplit('\\').next()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_lookup_accepts_our_image_and_rejects_an_absent_owner() {
        assert_eq!(query_process(0), (None, None));
        assert_eq!(exe_name(0), None);
        let pid = std::process::id();
        let own = std::env::current_exe().unwrap();
        assert_eq!(exe_name(pid).unwrap(), own.file_name().unwrap().to_string_lossy());
        let image = query_process(pid).0.expect("current process image");
        assert_eq!(std::path::Path::new(&image).file_name(), own.file_name());
    }
}
