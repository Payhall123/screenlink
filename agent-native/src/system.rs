//! System actions and file helpers used by in-session commands — the parts of
//! `agent/agent.js` that run as one-shot side effects (uninstall, restart,
//! download/save files). Full wiring lands with M5.

use std::fs;
use std::path::PathBuf;
use std::process::{exit, Command};

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

/// Open a URL/file with the shell (`start "" <uri>`).
pub fn open_uri(uri: &str) {
    let _ = Command::new("cmd").args(["/C", "start", "", uri]).spawn();
}

/// Run a shell command detached.
pub fn run_command(cmd: &str) {
    let _ = Command::new("cmd").args(["/C", cmd]).spawn();
}

pub fn kill_process(pid: u32) {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            let _ = TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

pub fn list_processes() -> Vec<(String, u32)> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let end = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                out.push((
                    String::from_utf16_lossy(&pe.szExeFile[..end]),
                    pe.th32ProcessID,
                ));
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

pub fn download_file(url: &str, dest: &str) -> Result<String, String> {
    let temp = std::env::temp_dir();
    let fname = url.rsplit('/').next().unwrap_or("file");
    let tmp = temp.join(fname);
    let tmp_s = tmp.to_string_lossy().into_owned();
    let status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("Invoke-WebRequest -UseBasicParsing -Uri '{url}' -OutFile '{tmp_s}'"),
        ])
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("download failed".to_string());
    }
    if let Some(parent) = PathBuf::from(dest).parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string())
}

pub fn save_file(path: &str, data: &[u8]) -> Result<String, String> {
    if let Some(parent) = PathBuf::from(path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(path, data).map_err(|e| e.to_string())?;
    Ok(path.to_string())
}

pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| e.to_string())
}

pub fn run_uninstall() {
    let root = std::env::var("PROGRAMDATA").unwrap_or_default();
    let dir = PathBuf::from(&root).join("ScreenLink");
    let script = dir.join("uninstall.ps1");
    if script.exists() {
        let _ = Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script.to_string_lossy(),
            ])
            .status();
    }
    exit(0);
}

pub fn restart_agent() {
    let exe = std::env::current_exe().unwrap_or_default();
    let _ = Command::new(&exe).spawn();
    exit(0);
}
