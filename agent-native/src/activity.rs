//! Lightweight Windows activity probe for the Workforce feature — port of
//! `agent/activity.js`. Returns idle time plus the foreground window
//! title/process. It does not log keystrokes, clipboard contents, or anything
//! else.

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};

/// Seconds since the last keyboard/mouse input (0 when unavailable).
pub fn idle_seconds() -> u64 {
    unsafe {
        let mut info: LASTINPUTINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<LASTINPUTINFO>() as u32;
        if GetLastInputInfo(&mut info) == 0 {
            return 0;
        }
        let now = GetTickCount64();
        // dwTime is a 32-bit millisecond tick; wrap-safe subtraction
        // (`(now - lastInput) >>> 0` in agent.js).
        let elapsed = now.wrapping_sub(info.dwTime as u64) & 0xffff_ffff;
        elapsed / 1000
    }
}

#[derive(Default, Debug, Clone)]
pub struct Foreground {
    pub app: Option<String>,
    pub title: Option<String>,
    pub pid: u32,
}

/// Foreground window title + owning process name.
pub fn foreground() -> Foreground {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return Foreground::default();
        }
        let mut buf = [0u16; 1024];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let title = if len > 0 {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            None
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        Foreground {
            app: process_name(pid),
            title,
            pid,
        }
    }
}

/// Executable name for a PID. Uses a ToolHelp snapshot instead of spawning
/// `tasklist.exe` (same output, no per-sample process creation).
fn process_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut result = None;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                if pe.th32ProcessID == pid {
                    let end = pe
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(pe.szExeFile.len());
                    result = Some(String::from_utf16_lossy(&pe.szExeFile[..end]));
                    break;
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        result
    }
}

/// The `monitor:sample` activity payload (agent.js `snapshot()`).
pub fn snapshot(hostname: &str, idle_threshold_seconds: u64) -> Value {
    let idle = idle_seconds();
    let fg = foreground();
    json!({
        "idleSeconds": idle,
        "active": is_active(idle, idle_threshold_seconds),
        "foregroundApp": fg.app,
        "foregroundTitle": fg.title,
        "hostname": hostname,
    })
}

/// Below the idle threshold the employee counts as active. The threshold is
/// floored at 30s so a policy can never flag normal reading/thinking pauses.
fn is_active(idle_seconds: u64, threshold_seconds: u64) -> bool {
    idle_seconds < threshold_seconds.max(30)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_has_agent_js_shape() {
        let v = snapshot("PC-1", 300);
        for key in [
            "idleSeconds",
            "active",
            "foregroundApp",
            "foregroundTitle",
            "hostname",
        ] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
        assert_eq!(v["hostname"], "PC-1");
    }

    #[test]
    fn idle_threshold_is_floored_at_30_seconds() {
        // A 0/5s threshold still treats anything under 30s as active.
        assert!(is_active(0, 0));
        assert!(is_active(29, 0));
        assert!(!is_active(30, 0));
        assert!(!is_active(300, 5));
        assert!(is_active(299, 300));
        assert!(!is_active(300, 300));
    }
}
