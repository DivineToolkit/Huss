//! Windows facts without tasklist: which processes run, their top-level window titles and whether those hang, and
//! free disk space.

use std::path::Path;

pub struct ProcessWindows {
    pub running: bool,
    /// (title, hung) of each visible titled top-level window of the process, in Z order.
    pub windows: Vec<(String, bool)>,
}

#[cfg(windows)]
pub fn process_windows(exe_name: &str) -> ProcessWindows {
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible};
    use windows::core::BOOL;

    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut e).is_ok() {
                loop {
                    let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                    let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                    if name.eq_ignore_ascii_case(exe_name) {
                        pids.push(e.th32ProcessID);
                    }
                    if Process32NextW(snap, &mut e).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }
    if pids.is_empty() {
        return ProcessWindows { running: false, windows: Vec::new() };
    }

    struct Ctx {
        pids: Vec<u32>,
        out: Vec<(String, bool)>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let ctx = &mut *(lp.0 as *mut Ctx);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if ctx.pids.contains(&pid) && IsWindowVisible(hwnd).as_bool() {
                let n = GetWindowTextLengthW(hwnd);
                if n > 0 {
                    let mut buf = vec![0u16; n as usize + 1];
                    let got = GetWindowTextW(hwnd, &mut buf);
                    let title = String::from_utf16_lossy(&buf[..got.max(0) as usize]);
                    if !title.is_empty() {
                        ctx.out.push((title, IsHungAppWindow(hwnd).as_bool()));
                    }
                }
            }
            BOOL(1)
        }
    }
    let mut ctx = Ctx { pids, out: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ProcessWindows { running: true, windows: ctx.out }
}

#[cfg(not(windows))]
pub fn process_windows(_exe_name: &str) -> ProcessWindows {
    ProcessWindows { running: false, windows: Vec::new() }
}

/// Bytes free for this user on the drive holding `path`.
#[cfg(windows)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::PCWSTR;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut avail = 0u64;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut avail), None, None).ok()? };
    Some(avail)
}

#[cfg(not(windows))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_itself() {
        // the test runner is a process with no window
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_string_lossy().into_owned();
        assert!(super::process_windows(&name).running);
        assert!(!super::process_windows("no-such-process-huss.exe").running);
        // explorer usually has windows; just make sure enumeration works
        let _ = super::process_windows("explorer.exe");
    }
}
