//! System metrics sampling for Workforce (`monitor:sample`) — CPU load and
//! memory usage. The timer/consent/policy wiring lands with M5; this module
//! only provides the measurements.

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;

/// CPU sampler. `GetSystemTimes` reports cumulative counters, so a percentage
/// needs two samples; the first call primes the baseline.
#[derive(Default)]
pub struct CpuSampler {
    last: Option<(u64, u64)>, // (idle, total)
}

impl CpuSampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Busy fraction (0..1) since the previous call.
    pub fn cpu(&mut self) -> f64 {
        unsafe {
            let (mut idle, mut kernel, mut user): (FILETIME, FILETIME, FILETIME) =
                (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
                return 0.0;
            }
            let i = filetime(&idle);
            // Kernel time includes idle time.
            let total = filetime(&kernel) + filetime(&user);
            let previous = self.last.replace((i, total));
            let Some((last_idle, last_total)) = previous else {
                return 0.0;
            };
            let delta_total = total.saturating_sub(last_total);
            if delta_total == 0 {
                return 0.0;
            }
            let delta_idle = i.saturating_sub(last_idle);
            (1.0 - delta_idle as f64 / delta_total as f64).clamp(0.0, 1.0)
        }
    }
}

fn filetime(ft: &FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

pub struct SysMetrics {
    /// Busy fraction 0..1.
    pub cpu: f64,
    /// Memory load fraction 0..1.
    pub mem: f64,
}

impl SysMetrics {
    pub fn snapshot(&self) -> Value {
        json!({ "cpu": self.cpu, "mem": self.mem })
    }
}

pub fn sample(cpu: &mut CpuSampler) -> SysMetrics {
    let cpu = cpu.cpu();
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    let mem = if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
        status.dwMemoryLoad as f64 / 100.0
    } else {
        0.0
    };
    SysMetrics { cpu, mem }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_usage_is_a_fraction() {
        let mut sampler = CpuSampler::new();
        let m = sample(&mut sampler);
        assert!((0.0..=1.0).contains(&m.mem));
        assert!((0.0..=1.0).contains(&m.cpu));
    }

    #[test]
    fn cpu_sampling_primes_then_measures() {
        let mut sampler = CpuSampler::new();
        let _ = sampler.cpu(); // baseline
        let second = sampler.cpu();
        assert!((0.0..=1.0).contains(&second));
    }
}
