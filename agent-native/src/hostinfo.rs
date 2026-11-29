//! Host facts reported to the server — port of `agent/hostinfo.js` /
//! the `os`-derived fields in `agent/agent.js`.

use serde_json::{json, Value};

use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    GAA_FLAG_SKIP_UNICAST, IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;
use windows_sys::Win32::System::SystemInformation::{
    ComputerNameDnsHostname, GetComputerNameExW, GlobalMemoryStatusEx, MEMORYSTATUSEX,
    OSVERSIONINFOW,
};

/// Snapshot of the host that the agent reports to the server.
pub struct HostInfo {
    pub name: String,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    pub user: String,
    pub mac: Option<String>,
    pub kind: String,
    pub version: String,
    pub cpus: u32,
    pub memory: u64,
    pub unattended: bool,
    pub org: Option<Value>,
    pub background: bool,
}

impl HostInfo {
    /// Collect host info. `cli_name` (from `--name`) wins, then
    /// `config.name`, then the hostname — same precedence as agent.js.
    pub fn gather(
        cli_name: Option<&str>,
        config: &crate::config::AgentConfig,
        unattended: bool,
        background: bool,
    ) -> Self {
        let hostname = hostname();
        let name = cli_name
            .map(str::to_string)
            .filter(|s| !s.is_empty())
            .or_else(|| config.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| hostname.clone());
        Self {
            name,
            hostname,
            os: os_version(),
            arch: node_arch(),
            user: std::env::var("USERNAME").unwrap_or_else(|_| "unknown".to_string()),
            mac: first_mac(),
            kind: "native".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            cpus: std::thread::available_parallelism()
                .map(|n| n.get() as u32)
                .unwrap_or(1),
            memory: total_memory(),
            unattended,
            org: config.org_consent.clone(),
            background,
        }
    }

    /// The `auth.info` payload sent in the socket.io handshake (agent.js
    /// `auth.info`). Field set and naming must match exactly — the server
    /// reads `unattended`, `mac`, `org` and `kind` from it.
    pub fn auth_info(&self) -> Value {
        json!({
            "name": self.name,
            "hostname": self.hostname,
            "os": self.os,
            "arch": self.arch,
            "unattended": self.unattended,
            "mac": self.mac,
            "kind": self.kind,
            "user": self.user,
            "org": self.org,
            "background": self.background,
        })
    }

    /// The `hello` payload emitted on every (re)connect (agent.js `hello`).
    pub fn hello(&self, monitors: &[crate::capture::MonitorInfo]) -> Value {
        json!({
            "name": self.name,
            "hostname": self.hostname,
            "os": self.os,
            "arch": self.arch,
            "user": self.user,
            "cpus": self.cpus,
            "memory": self.memory,
            "monitors": monitors.iter().map(|m| m.to_json()).collect::<Vec<_>>(),
            "org": self.org,
            "background": self.background,
            "version": self.version,
        })
    }
}

/// `os.hostname()`: the DNS hostname, falling back to `COMPUTERNAME`.
fn hostname() -> String {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok =
        unsafe { GetComputerNameExW(ComputerNameDnsHostname, buf.as_mut_ptr(), &mut len) } != 0;
    if ok && len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows endpoint".to_string())
    }
}

/// `${os.type()} ${os.release()}` — RtlGetVersion reports the real build even
/// when the process has no manifest (GetVersionEx would lie on Windows 8.1+).
fn os_version() -> String {
    let mut vi: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    vi.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
    let status = unsafe { RtlGetVersion(&mut vi) };
    if status >= 0 {
        format!(
            "Windows_NT {}.{}.{}",
            vi.dwMajorVersion, vi.dwMinorVersion, vi.dwBuildNumber
        )
    } else {
        "Windows_NT".to_string()
    }
}

/// `os.arch()` naming (`x64`, `arm64`, ...), not Rust's target triple arch.
fn node_arch() -> String {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        other => other,
    }
    .to_string()
}

fn total_memory() -> u64 {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
        status.ullTotalPhys
    } else {
        0
    }
}

/// First non-internal, non-zero MAC — `firstMac()` in agent.js.
///
/// Uses `GetAdaptersAddresses` instead of spawning a helper process. Adapters
/// that are down or loopback are skipped, matching `os.networkInterfaces()`
/// (which reports `internal: true` for loopback).
fn first_mac() -> Option<String> {
    let flags = GAA_FLAG_SKIP_UNICAST
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    for _ in 0..4 {
        // u64 words keep the buffer 8-byte aligned for IP_ADAPTER_ADDRESSES_LH.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let ret = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                flags,
                std::ptr::null(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            )
        };
        if ret == ERROR_BUFFER_OVERFLOW {
            continue; // `size` now holds the required length.
        }
        if ret != NO_ERROR {
            return None;
        }
        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let adapter = unsafe { &*cur };
            let len = adapter.PhysicalAddressLength.min(8) as usize;
            if adapter.OperStatus == IfOperStatusUp
                && adapter.IfType != IF_TYPE_SOFTWARE_LOOPBACK
                && len >= 6
            {
                let mac = adapter.PhysicalAddress[..6]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(":");
                if mac != "00:00:00:00:00:00" {
                    return Some(mac);
                }
            }
            cur = adapter.Next;
        }
        return None;
    }
    None
}
