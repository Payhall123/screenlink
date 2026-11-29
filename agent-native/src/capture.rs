//! GDI screen capture — port of `agent/capture.js`.
//!
//! Pipeline: `EnumDisplayMonitors` → `BitBlt` (CAPTUREBLT then plain SRCCOPY,
//! rebuilt source DC on failure) → `GetDIBits` (top-down 32bpp BGRA) → FNV
//! change hash → BGRA→RGB → box-filter downscale → baseline JPEG 4:2:0.
//!
//! Everything runs in physical pixels: `SetProcessDPIAware` is called once so
//! capture, monitor bounds and `SetCursorPos` agree on one coordinate space.

use std::collections::HashMap;
use std::sync::{Mutex, Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{GetLastError, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDCW, CreateDIBSection, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetDC, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, SRCCOPY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SetProcessDPIAware, MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// One capture source. `virtual_screen` is the synthetic "All displays" entry
/// agent.js appends when more than one physical monitor exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
    pub virtual_screen: bool,
}

impl MonitorInfo {
    /// The JSON shape the console expects (`hello.monitors` / `frame.monitor`).
    /// `virtual` is present only on the synthetic combined display.
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "name": self.name,
            "x": self.x,
            "y": self.y,
            "width": self.width,
            "height": self.height,
            "primary": self.primary,
            "id": self.id,
        });
        if self.virtual_screen {
            v["virtual"] = json!(true);
        }
        v
    }
}

/// A captured, encoded frame ready to emit.
pub struct CapturedFrame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub monitor: String,
    pub monitor_name: String,
    /// Screen geometry of the source: `(x, y, width, height)`.
    pub bounds: (i32, i32, i32, i32),
    pub ts: u64,
}

static DPI: Once = Once::new();

/// Mark the process DPI aware (once). Must run before any capture/input call.
pub fn init() {
    DPI.call_once(|| unsafe {
        SetProcessDPIAware();
    });
}

/* ------------------------------------------------------------------ */
/* Monitor enumeration                                                 */
/* ------------------------------------------------------------------ */

pub fn list_monitors() -> Vec<MonitorInfo> {
    init();
    let mut found: Vec<MonitorInfo> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_monitor),
            &mut found as *mut Vec<MonitorInfo> as LPARAM,
        );
    }

    if found.is_empty() {
        let (x, y, width, height) = virtual_screen();
        found.push(MonitorInfo {
            id: String::new(),
            name: "Display".to_string(),
            x,
            y,
            width,
            height,
            primary: true,
            virtual_screen: false,
        });
    }
    for (i, m) in found.iter_mut().enumerate() {
        m.id = i.to_string();
    }

    // A single synthetic source spanning every display so a technician can
    // watch all screens at once and drag windows between them.
    if found.len() > 1 {
        let (x, y, width, height) = virtual_screen();
        found.push(MonitorInfo {
            id: "all".to_string(),
            name: "All displays".to_string(),
            x,
            y,
            width,
            height,
            primary: false,
            virtual_screen: true,
        });
    }

    // Primary first (that is the screen the employee is looking at), then the
    // rest left-to-right, then the combined display.
    let mut primary = Vec::new();
    let mut rest = Vec::new();
    let mut virt = Vec::new();
    for m in found {
        if m.primary {
            primary.push(m);
        } else if m.virtual_screen {
            virt.push(m);
        } else {
            rest.push(m);
        }
    }
    rest.sort_by_key(|m| m.x);
    primary.into_iter().chain(rest).chain(virt).collect()
}

unsafe extern "system" fn enum_monitor(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprc: *mut RECT,
    data: LPARAM,
) -> i32 {
    let out = &mut *(data as *mut Vec<MonitorInfo>);
    let mut mi: MONITORINFOEXW = std::mem::zeroed();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut mi.monitorInfo as *mut MONITORINFO) != 0 {
        let r = mi.monitorInfo.rcMonitor;
        let width = r.right - r.left;
        let height = r.bottom - r.top;
        if width > 0 && height > 0 {
            let mut name = device_name(&mi.szDevice);
            if name.is_empty() {
                name = format!("Display{}", out.len() + 1);
            }
            out.push(MonitorInfo {
                id: String::new(),
                name,
                x: r.left,
                y: r.top,
                width,
                height,
                primary: (mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
                virtual_screen: false,
            });
        }
    }
    1 // continue enumeration
}

fn device_name(sz: &[u16]) -> String {
    let end = sz.iter().position(|&c| c == 0).unwrap_or(sz.len());
    String::from_utf16_lossy(&sz[..end])
}

fn virtual_screen() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/* ------------------------------------------------------------------ */
/* Capture surfaces                                                    */
/* ------------------------------------------------------------------ */

struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    /// DIB section pixels; `BitBlt` writes straight into this memory, so no
    /// `GetDIBits` copy is needed (that copy alone cost ~100ms a frame).
    bits: *mut u8,
    len: usize,
}

// Raw GDI handles; all access goes through the SURFACES mutex, so a Surface is
// never touched concurrently. Capture runs on a blocking worker thread, which
// is why Send is required.
unsafe impl Send for Surface {}

impl Surface {
    /// Top-down 32bpp BGRA pixels of the last blit.
    fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, self.len) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

static SURFACES: OnceLock<Mutex<HashMap<(i32, i32), Surface>>> = OnceLock::new();

fn surfaces() -> &'static Mutex<HashMap<(i32, i32), Surface>> {
    SURFACES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn create_surface(w: i32, h: i32) -> Result<Surface, String> {
    unsafe {
        let src = GetDC(std::ptr::null_mut());
        if src.is_null() {
            return Err("GetDC failed".to_string());
        }
        let dc = CreateCompatibleDC(src);
        // A DIB section hands us the pixel memory directly, so the blit has no
        // extra copy afterwards.
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        ReleaseDC(std::ptr::null_mut(), src);
        if dc.is_null() || bmp.is_null() || bits.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !dc.is_null() {
                DeleteDC(dc);
            }
            return Err("could not create capture surface".to_string());
        }
        let old = SelectObject(dc, bmp);
        if old.is_null() {
            DeleteObject(bmp);
            DeleteDC(dc);
            return Err("could not select capture bitmap".to_string());
        }
        Ok(Surface {
            dc,
            bmp,
            bits: bits as *mut u8,
            len: (w as usize) * (h as usize) * 4,
        })
    }
}

/// Blit the screen region into `s`. A cached screen DC can go stale after a
/// display-mode change, an RDP reconnect or a session switch, after which every
/// `BitBlt` fails forever — so a failed blit is retried against a rebuilt
/// source DC (display DC, then a brand-new screen DC), with and without
/// CAPTUREBLT. Mirrors `blitScreen()` in capture.js.
unsafe fn blit(s: &Surface, w: i32, h: i32, x: i32, y: i32) -> Result<(), u32> {
    let rops = [SRCCOPY | CAPTUREBLT, SRCCOPY];

    let src = GetDC(std::ptr::null_mut());
    if !src.is_null() {
        for rop in rops {
            if BitBlt(s.dc, 0, 0, w, h, src, x, y, rop) != 0 {
                ReleaseDC(std::ptr::null_mut(), src);
                return Ok(());
            }
        }
        ReleaseDC(std::ptr::null_mut(), src);
    }
    let mut last_error = GetLastError();

    let display: Vec<u16> = "DISPLAY\0".encode_utf16().collect();
    let disp = CreateDCW(
        display.as_ptr(),
        std::ptr::null(),
        std::ptr::null(),
        std::ptr::null(),
    );
    if !disp.is_null() {
        for rop in rops {
            if BitBlt(s.dc, 0, 0, w, h, disp, x, y, rop) != 0 {
                DeleteDC(disp);
                return Ok(());
            }
        }
        DeleteDC(disp);
    }

    let fresh = GetDC(std::ptr::null_mut());
    if !fresh.is_null() {
        for rop in rops {
            if BitBlt(s.dc, 0, 0, w, h, fresh, x, y, rop) != 0 {
                ReleaseDC(std::ptr::null_mut(), fresh);
                return Ok(());
            }
        }
        ReleaseDC(std::ptr::null_mut(), fresh);
    }

    if last_error == 0 {
        last_error = GetLastError();
    }
    Err(if last_error == 0 { 1 } else { last_error })
}

/* ------------------------------------------------------------------ */
/* Change detection                                                    */
/* ------------------------------------------------------------------ */

static LAST_HASH: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();

fn last_hash() -> &'static Mutex<HashMap<String, u32>> {
    LAST_HASH.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A paused stream, a new viewer or a monitor switch must always deliver a
/// fresh frame even when the desktop has not changed since last time.
pub fn reset_change_detection() {
    if let Some(map) = LAST_HASH.get() {
        map.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// FNV-1a over every `step`-th byte, exactly as `hash()` in capture.js
/// (`step = max(4, floor(len / 8192))`).
fn fnv(buf: &[u8]) -> u32 {
    let step = (buf.len() / 8192).max(4);
    let mut h: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < buf.len() {
        h ^= buf[i] as u32;
        h = h.wrapping_mul(0x0100_0193);
        i += step;
    }
    h
}

/// True when the frame differs from the last one for this source. The detector
/// is per capture source so switching displays is never mistaken for "nothing
/// changed".
fn changed(monitor_id: &str, buf: &[u8]) -> bool {
    let h = fnv(buf);
    let mut map = last_hash().lock().unwrap_or_else(|e| e.into_inner());
    if map.get(monitor_id) == Some(&h) {
        false
    } else {
        map.insert(monitor_id.to_string(), h);
        true
    }
}

/* ------------------------------------------------------------------ */
/* Frame pipeline                                                      */
/* ------------------------------------------------------------------ */

pub fn capture_frame(
    monitor: &MonitorInfo,
    max_width: u32,
    quality: u32,
) -> Result<Option<CapturedFrame>, String> {
    init();
    let max_width = max_width.clamp(320, 3840);
    let quality = quality.clamp(20, 95) as u8;
    let w = monitor.width;
    let h = monitor.height;
    if w <= 0 || h <= 0 {
        return Err("capture source has no area".to_string());
    }

    let out_w;
    let out_h;
    let mut jpeg = Vec::new();
    {
        let mut map = surfaces().lock().unwrap_or_else(|e| e.into_inner());
        let s = match map.entry((w, h)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(create_surface(w, h)?),
        };

        if let Err(err) = unsafe { blit(s, w, h, monitor.x, monitor.y) } {
            return Err(format!(
                "screen capture unavailable (Win32 error {err}); the session may be locked or disconnected"
            ));
        }

        let pixels = s.pixels();

        if !changed(&monitor.id, pixels) {
            return Ok(None);
        }

        let scale = (max_width as f64 / w as f64).min(1.0);
        out_w = ((w as f64 * scale).round() as u32).max(1);
        out_h = ((h as f64 * scale).round() as u32).max(1);

        // A photo-heavy screen at a high quality setting can encode to over a
        // megabyte, which takes seconds on a slow uplink and makes the viewer
        // feel stuck. Cap the payload and trade quality for latency instead:
        // one extra encode only when the frame is actually too big.
        const MAX_FRAME_BYTES: usize = 420_000;
        let rgb = if out_w < w as u32 || out_h < h as u32 {
            Some(resize_box_bgra(pixels, w as usize, h as usize, out_w, out_h))
        } else {
            None
        };
        let mut q = quality;
        let mut tries = 0;
        loop {
            jpeg.clear();
            let mut encoder = Encoder::new(&mut jpeg, q);
            // 4:4:4 keeps coloured text and thin UI lines sharp; the usual
            // 4:2:0 smears them, which is most of what made the stream look
            // soft.
            encoder.set_sampling_factor(SamplingFactor::F_1_1);
            let encoded = match &rgb {
                // One pass: BGRA source -> box-filtered RGB (no intermediate
                // full-size RGB copy).
                Some(rgb) => encoder.encode(rgb, out_w as u16, out_h as u16, ColorType::Rgb),
                // No scaling: let the encoder read the BGRA surface directly.
                None => encoder.encode(pixels, w as u16, h as u16, ColorType::Bgra),
            };
            encoded.map_err(|e| format!("jpeg encode failed: {e}"))?;
            if jpeg.len() <= MAX_FRAME_BYTES || q <= 45 || tries >= 2 {
                break;
            }
            q = q.saturating_sub(15).max(45);
            tries += 1;
        }
    }

    Ok(Some(CapturedFrame {
        jpeg,
        width: out_w,
        height: out_h,
        monitor: monitor.id.clone(),
        monitor_name: monitor.name.clone(),
        bounds: (monitor.x, monitor.y, w, h),
        ts: now_ms(),
    }))
}

/// Area-average (box filter) downscale of a 32bpp BGRA surface into an RGB
/// buffer. Precomputes the source span of every destination column/row and
/// uses fixed-point reciprocals, so the inner loop is only loads and adds.
fn resize_box_bgra(src: &[u8], sw: usize, sh: usize, dw: u32, dh: u32) -> Vec<u8> {
    let dw = dw as usize;
    let dh = dh as usize;
    if dw >= sw || dh >= sh || dw == 0 || dh == 0 {
        // Callers only take this path when scaling down.
        let mut rgb = Vec::with_capacity(sw * sh * 3);
        for i in (0..sw * sh * 4).step_by(4) {
            rgb.push(src[i + 2]);
            rgb.push(src[i + 1]);
            rgb.push(src[i]);
        }
        return rgb;
    }
    let xs: Vec<(usize, usize)> = (0..dw)
        .map(|dx| {
            let x0 = dx * sw / dw;
            let x1 = ((dx + 1) * sw).div_ceil(dw).min(sw).max(x0 + 1);
            (x0, x1)
        })
        .collect();
    let ys: Vec<(usize, usize)> = (0..dh)
        .map(|dy| {
            let y0 = dy * sh / dh;
            let y1 = ((dy + 1) * sh).div_ceil(dh).min(sh).max(y0 + 1);
            (y0, y1)
        })
        .collect();
    let max_n = xs.iter().map(|(a, b)| b - a).max().unwrap_or(1)
        * ys.iter().map(|(a, b)| b - a).max().unwrap_or(1);
    let recip: Vec<u64> = (0..=max_n)
        .map(|n| {
            if n == 0 {
                0
            } else {
                (1u64 << 32).div_ceil(n as u64)
            }
        })
        .collect();

    let mut out = vec![0u8; dw * dh * 3];
    for (dy, &(y0, y1)) in ys.iter().enumerate() {
        let out_row = dy * dw * 3;
        for (dx, &(x0, x1)) in xs.iter().enumerate() {
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for y in y0..y1 {
                let row = y * sw * 4;
                for x in x0..x1 {
                    let i = row + x * 4;
                    b += src[i] as u32;
                    g += src[i + 1] as u32;
                    r += src[i + 2] as u32;
                }
            }
            let inv = recip[(x1 - x0) * (y1 - y0)];
            let o = out_row + dx * 3;
            out[o] = (((r as u64 * inv) >> 32) & 0xff) as u8;
            out[o + 1] = (((g as u64 * inv) >> 32) & 0xff) as u8;
            out[o + 2] = (((b as u64 * inv) >> 32) & 0xff) as u8;
        }
    }
    out
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_samples_every_fourth_byte_on_small_buffers() {
        // step = max(4, len/8192) = 4 for short buffers: only index 0 matters.
        assert_eq!(fnv(&[1, 2, 3]), fnv(&[1, 9, 9]));
        assert_ne!(fnv(&[1, 2, 3]), fnv(&[2, 2, 3]));
        // Stable across calls.
        let buf: Vec<u8> = (0..10_000).map(|i| (i % 251) as u8).collect();
        assert_eq!(fnv(&buf), fnv(&buf));
    }

    #[test]
    fn resize_box_averages_pixels() {
        // 2x2 red/green/blue/white BGRA surface → 1x1 RGB average.
        let src = [
            0, 0, 255, 255, // red
            0, 255, 0, 255, // green
            255, 0, 0, 255, // blue
            255, 255, 255, 255, // white
        ];
        let out = resize_box_bgra(&src, 2, 2, 1, 1);
        assert_eq!(out.len(), 3);
        assert_eq!(out, vec![127, 127, 127]);
    }

    #[test]
    fn resize_box_keeps_dimensions_in_sync() {
        let src = vec![10u8; 4 * 4 * 4];
        let out = resize_box_bgra(&src, 4, 4, 2, 2);
        assert_eq!(out.len(), 2 * 2 * 3);
        assert!(out.iter().all(|&b| b == 10));
        // Enlargement is not performed; the source is converted 1:1 instead.
        assert_eq!(resize_box_bgra(&src, 4, 4, 8, 8).len(), 4 * 4 * 3);
    }

    #[test]
    fn monitor_json_only_marks_virtual_display() {
        let real = MonitorInfo {
            id: "0".into(),
            name: "Display1".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: true,
            virtual_screen: false,
        };
        let v = real.to_json();
        assert!(v.get("virtual").is_none());
        assert_eq!(v["id"], "0");
        assert_eq!(v["primary"], true);

        let all = MonitorInfo {
            id: "all".into(),
            virtual_screen: true,
            ..real
        };
        assert_eq!(all.to_json()["virtual"], true);
    }

    /// Manual smoke test against the real desktop (needs an interactive
    /// session): `cargo test --lib -- --ignored captures_a_real_frame`.
    /// Writes `%TEMP%\screenlink-frame.jpg` for visual inspection.
    #[test]
    #[ignore]
    fn captures_a_real_frame() {
        let monitors = list_monitors();
        assert!(!monitors.is_empty(), "no monitors enumerated");
        let monitor = monitors.iter().find(|m| m.primary).unwrap();
        reset_change_detection();
        let started = std::time::Instant::now();
        let frame = capture_frame(monitor, 1600, 60)
            .expect("capture failed")
            .expect("first frame must not be suppressed by change detection");
        let first_ms = started.elapsed().as_millis();
        assert_eq!(&frame.jpeg[..2], &[0xFF, 0xD8], "JPEG SOI missing");
        assert!(frame.jpeg.len() > 1_000, "suspiciously small JPEG");
        assert!(frame.width <= 1600);
        let path = std::env::temp_dir().join("screenlink-frame.jpg");
        std::fs::write(&path, &frame.jpeg).unwrap();
        // Steady-state cost of a changed frame (surface already cached).
        let started = std::time::Instant::now();
        let _ = capture_frame(monitor, 1600, 60).expect("second capture failed");
        let second_ms = started.elapsed().as_millis();
        eprintln!(
            "wrote {} ({}x{} from {}x{}, {} bytes) to {}; first {}ms, steady {}ms",
            frame.monitor_name,
            frame.width,
            frame.height,
            monitor.width,
            monitor.height,
            frame.jpeg.len(),
            path.display(),
            first_ms,
            second_ms
        );
    }

    /// Manual phase benchmark: `cargo test --release --lib -- --ignored
    /// capture_phase_bench --nocapture`. Not part of the normal suite.
    #[test]
    #[ignore]
    fn capture_phase_bench() {
        let src = vec![120u8; 1920 * 1080 * 4];
        let t = std::time::Instant::now();
        let out = resize_box_bgra(&src, 1920, 1080, 1600, 900);
        eprintln!("resize: {}ms", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        let mut jpeg = Vec::new();
        let mut enc = Encoder::new(&mut jpeg, 60);
        enc.set_sampling_factor(SamplingFactor::F_2_2);
        enc.encode(&out, 1600, 900, ColorType::Rgb).unwrap();
        eprintln!(
            "encode: {}ms ({} bytes)",
            t.elapsed().as_millis(),
            jpeg.len()
        );
        let m = list_monitors().into_iter().find(|m| m.primary).unwrap();
        reset_change_detection();
        let t = std::time::Instant::now();
        let _ = capture_frame(&m, 1600, 60).unwrap();
        eprintln!("capture total: {}ms", t.elapsed().as_millis());
        reset_change_detection();
        let t = std::time::Instant::now();
        let _ = capture_frame(&m, 3840, 60).unwrap();
        eprintln!("capture no-resize: {}ms", t.elapsed().as_millis());
    }

    #[test]
    fn change_detection_is_per_source() {
        reset_change_detection();
        let buf = vec![7u8; 4096];
        assert!(changed("test-a", &buf));
        assert!(!changed("test-a", &buf));
        // Same pixels on a different source must still be delivered.
        assert!(changed("test-b", &buf));
        reset_change_detection();
        assert!(changed("test-a", &buf));
        reset_change_detection();
    }
}
