//! Input injection — port of `agent/input.js`.
//!
//! Pointer coordinates are normalized (0..1) and mapped through the bounds of
//! the monitor currently being captured, so clicks land exactly where the
//! technician clicked on every display and on scaled desktops.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use serde_json::Value;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, mouse_event, BlockInput, GetKeyState, MapVirtualKeyW, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, PostMessageW, SetCursorPos, ShowCursor, WindowFromPoint, WM_CHAR, WM_KEYDOWN,
    WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

use crate::capture::MonitorInfo;

/// Parallel mode leaves the physical cursor in place and targets input at the
/// window under the technician's pointer where the application accepts it.
/// Primary clicks use synthetic touch first; that can activate the target
/// window, so Windows keyboard focus is still shared.
///
/// Shared mode (`false`) is the classic behaviour: `SetCursorPos` + `SendInput`
/// move the real cursor and take the real focus, which some applications need.
static PARALLEL: AtomicBool = AtomicBool::new(true);
/// Master switch: false while the technician does not hold control. Input is
/// dropped at the source so nothing is ever injected into a session that is
/// only being watched.
static ENABLED: AtomicBool = AtomicBool::new(true);
/// Window that receives posted keyboard input (last pointer target).
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// Last pointer position in virtual-screen pixels (for wheel targeting).
static LAST_POS: Mutex<(i32, i32)> = Mutex::new((0, 0));

/// Switch between parallel (default) and shared-cursor injection.
pub fn set_parallel(on: bool) {
    PARALLEL.store(on, Ordering::Relaxed);
}

/// Enable or drop injection entirely (control on/off, session end).
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    if !on {
        clear_target();
    }
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn is_parallel() -> bool {
    PARALLEL.load(Ordering::Relaxed)
}

/// Forget the last posted-input target (control released, session ended).
pub fn clear_target() {
    TARGET.store(0, Ordering::Relaxed);
    // Never leave a synthetic contact held down when control stops.
    if crate::touch::active() {
        let (x, y) = last_pos();
        crate::touch::up(x, y);
    }
}

fn mark_pos(x: i32, y: i32) {
    *LAST_POS.lock().unwrap_or_else(|e| e.into_inner()) = (x, y);
}

fn last_pos() -> (i32, i32) {
    *LAST_POS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Deepest window under a screen point (skips our click-through overlay).
fn window_at(x: i32, y: i32) -> HWND {
    unsafe { WindowFromPoint(POINT { x, y }) }
}

fn target_at(x: i32, y: i32) -> HWND {
    let hwnd = window_at(x, y);
    TARGET.store(hwnd as isize, Ordering::Relaxed);
    hwnd
}

fn target_window() -> HWND {
    let t = TARGET.load(Ordering::Relaxed);
    if t != 0 {
        return t as HWND;
    }
    let (x, y) = last_pos();
    window_at(x, y)
}

fn client_lparam(hwnd: HWND, x: i32, y: i32) -> isize {
    let mut pt = POINT { x, y };
    unsafe { ScreenToClient(hwnd, &mut pt) };
    ((pt.y as isize & 0xFFFF) << 16) | (pt.x as isize & 0xFFFF)
}

fn post_move(x: i32, y: i32) {
    let hwnd = target_at(x, y);
    if hwnd.is_null() {
        return;
    }
    let lp = client_lparam(hwnd, x, y);
    unsafe { PostMessageW(hwnd, WM_MOUSEMOVE, 0, lp) };
}

fn post_button(x: i32, y: i32, msg: u32, flags: usize) {
    let hwnd = target_at(x, y);
    if hwnd.is_null() {
        return;
    }
    let lp = client_lparam(hwnd, x, y);
    unsafe { PostMessageW(hwnd, msg, flags, lp) };
}

fn post_wheel(delta: i32) {
    let hwnd = target_window();
    if hwnd.is_null() {
        return;
    }
    let (x, y) = last_pos();
    let lp = ((y as isize & 0xFFFF) << 16) | (x as isize & 0xFFFF);
    let wp = (((delta & 0xFFFF) as usize) << 16) & 0xFFFF_0000;
    unsafe { PostMessageW(hwnd, WM_MOUSEWHEEL, wp, lp) };
}

fn post_char(ch: u32) {
    let hwnd = target_window();
    if hwnd.is_null() {
        return;
    }
    unsafe { PostMessageW(hwnd, WM_CHAR, ch as usize, 1) };
}

fn post_vk(down: bool, vk: u16) {
    let hwnd = target_window();
    if hwnd.is_null() {
        return;
    }
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as isize;
    let lp = 1 | (scan << 16) | if down { 0 } else { 0xC000_0000u32 as isize };
    let msg = if down { WM_KEYDOWN } else { WM_KEYUP };
    unsafe { PostMessageW(hwnd, msg, vk as usize, lp) };
}

fn button_msg(button: i32, down: bool) -> (u32, usize) {
    match button {
        2 => (
            if down { WM_RBUTTONDOWN } else { WM_RBUTTONUP },
            if down { MK_RBUTTON as usize } else { 0 },
        ),
        1 => (
            if down { WM_MBUTTONDOWN } else { WM_MBUTTONUP },
            if down { MK_MBUTTON as usize } else { 0 },
        ),
        _ => (
            if down { WM_LBUTTONDOWN } else { WM_LBUTTONUP },
            if down { MK_LBUTTON as usize } else { 0 },
        ),
    }
}

pub struct InputState {
    /// Captured-source geometry: `(x, y, width, height)`.
    pub bounds: (i32, i32, i32, i32),
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            bounds: (0, 0, 1280, 720),
        }
    }
}

impl InputState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep pointer mapping locked to the display that is actually captured
    /// (agent.js `input.setMonitor`). Invalid geometry is ignored.
    pub fn set_monitor(&mut self, monitor: &MonitorInfo) {
        if monitor.width > 0 && monitor.height > 0 {
            self.bounds = (monitor.x, monitor.y, monitor.width, monitor.height);
        }
    }

    pub fn to_abs(&self, nx: f64, ny: f64) -> (i32, i32) {
        let (x, y, w, h) = self.bounds;
        let px = (x as f64 + nx.clamp(0.0, 1.0) * w as f64).round() as i32;
        let py = (y as f64 + ny.clamp(0.0, 1.0) * h as f64).round() as i32;
        (px, py)
    }
}

pub fn mouse_move(nx: f64, ny: f64, st: &InputState) {
    let (x, y) = st.to_abs(nx, ny);
    mark_pos(x, y);
    if is_parallel() {
        // A held synthetic contact follows the pointer (drag).
        if crate::touch::drag_to(x, y) {
            return;
        }
        post_move(x, y);
    } else {
        unsafe { SetCursorPos(x, y) };
    }
}

fn button_flags(button: i32) -> (u32, u32) {
    match button {
        2 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        1 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
    }
}

pub fn mouse_down(nx: f64, ny: f64, button: i32, st: &InputState) {
    let (x, y) = st.to_abs(nx, ny);
    mark_pos(x, y);
    if is_parallel() {
        target_at(x, y);
        // Synthetic touch gives a real click in apps that ignore posted mouse
        // messages, and it never moves the physical cursor. Only the primary
        // button maps to a contact.
        if button == 0 && crate::touch::down(x, y) {
            return;
        }
        post_move(x, y);
        let (msg, flags) = button_msg(button, true);
        post_button(x, y, msg, flags);
        return;
    }
    mouse_move(nx, ny, st);
    let (down, _) = button_flags(button);
    unsafe { mouse_event(down, 0, 0, 0, 0) };
}

pub fn mouse_up(nx: f64, ny: f64, button: i32, st: &InputState) {
    let (x, y) = st.to_abs(nx, ny);
    mark_pos(x, y);
    if is_parallel() {
        if button == 0 && crate::touch::up(x, y) {
            return;
        }
        let (msg, flags) = button_msg(button, false);
        post_button(x, y, msg, flags);
        return;
    }
    mouse_move(nx, ny, st);
    let (_, up) = button_flags(button);
    unsafe { mouse_event(up, 0, 0, 0, 0) };
}

pub fn mouse_click(nx: f64, ny: f64, button: i32, st: &InputState) {
    if is_parallel() && button == 0 {
        let (x, y) = st.to_abs(nx, ny);
        mark_pos(x, y);
        target_at(x, y);
        if crate::touch::tap(x, y) {
            return;
        }
    }
    mouse_down(nx, ny, button, st);
    mouse_up(nx, ny, button, st);
}

static WHEEL_REMAINDER: Mutex<f64> = Mutex::new(0.0);

/// Trackpads send many small deltas; the OS expects wheel notches. Accumulate
/// until at least one notch is reached so scrolling feels native (agent.js
/// `wheel()`).
pub fn wheel(delta_y: f64) {
    let mut d = delta_y;
    if d == 0.0 || !d.is_finite() {
        return;
    }
    // Line/page deltas (Firefox reports lines) are converted to pixels.
    if d.abs() <= 24.0 {
        d *= 16.0;
    }
    let mut rem = WHEEL_REMAINDER.lock().unwrap_or_else(|e| e.into_inner());
    *rem += d;
    let notches = (*rem / 100.0).trunc() as i32;
    if notches == 0 {
        return;
    }
    *rem -= notches as f64 * 100.0;
    let steps = notches.clamp(-5, 5);
    for _ in 0..steps.abs() {
        if is_parallel() {
            post_wheel(if notches > 0 { -120 } else { 120 });
        } else {
            unsafe { mouse_event(MOUSEEVENTF_WHEEL, 0, 0, -120, 0) };
        }
    }
}

/// `event.ctrlKey/altKey/metaKey` as sent by the console.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

impl Modifiers {
    pub fn from_event(event: &Value) -> Self {
        Self {
            ctrl: event["ctrlKey"].as_bool().unwrap_or(false),
            alt: event["altKey"].as_bool().unwrap_or(false),
            meta: event["metaKey"].as_bool().unwrap_or(false),
        }
    }

    fn any(self) -> bool {
        self.ctrl || self.alt || self.meta
    }
}

/// One console input event, decoded from the socket payload. Keeping the
/// switch pure makes the `agent.js` mapping unit-testable without touching
/// the Windows input APIs.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Move {
        x: f64,
        y: f64,
    },
    Down {
        x: f64,
        y: f64,
        button: i32,
    },
    Up {
        x: f64,
        y: f64,
        button: i32,
    },
    Click {
        x: f64,
        y: f64,
        button: i32,
    },
    Wheel {
        delta_y: f64,
    },
    Key {
        down: bool,
        key: String,
        code: Option<String>,
        modifiers: Modifiers,
    },
    Text {
        text: String,
    },
}

/// Decode a console `input` payload (agent.js `socket.on('input')`). Unknown
/// or malformed events return `None` and are ignored, like agent.js's
/// `default: break`.
pub fn parse(event: &Value) -> Option<Action> {
    let ty = event["type"].as_str()?;
    let x = event["x"].as_f64().unwrap_or(0.0);
    let y = event["y"].as_f64().unwrap_or(0.0);
    let button = event["button"].as_f64().unwrap_or(0.0) as i32;
    Some(match ty {
        "move" => Action::Move { x, y },
        "down" => Action::Down { x, y, button },
        "up" => Action::Up { x, y, button },
        "click" => Action::Click { x, y, button },
        "wheel" => Action::Wheel {
            delta_y: event["deltaY"].as_f64().unwrap_or(0.0),
        },
        "key" => Action::Key {
            down: event["action"].as_str() == Some("down"),
            key: event["key"].as_str().unwrap_or("").to_string(),
            code: event["code"].as_str().map(str::to_string),
            modifiers: Modifiers::from_event(event),
        },
        "text" => Action::Text {
            text: event["text"].as_str().unwrap_or("").to_string(),
        },
        _ => return None,
    })
}

/// Apply a decoded action through the Win32 input APIs.
pub fn apply(action: Action, st: &InputState) {
    if !is_enabled() {
        return;
    }
    match action {
        Action::Move { x, y } => mouse_move(x, y, st),
        Action::Down { x, y, button } => mouse_down(x, y, button, st),
        Action::Up { x, y, button } => mouse_up(x, y, button, st),
        Action::Click { x, y, button } => mouse_click(x, y, button, st),
        Action::Wheel { delta_y } => wheel(delta_y),
        Action::Key {
            down,
            key,
            code,
            modifiers,
        } => {
            if down {
                key_down(&key, code.as_deref(), modifiers);
            } else {
                key_up(&key, code.as_deref(), modifiers);
            }
        }
        Action::Text { text } => type_text(&text),
    }
}

/// `key.length === 1` in agent.js counts UTF-16 code units, so a non-BMP
/// character (emoji) is *not* printable-key input there.
fn is_printable_key(key: &str, modifiers: Modifiers) -> bool {
    key.encode_utf16().count() == 1 && !modifiers.any()
}

pub fn key_down(key: &str, code: Option<&str>, modifiers: Modifiers) {
    let printable = is_printable_key(key, modifiers);
    if printable {
        let ch = key.chars().next().map(|c| c as u32).unwrap_or(0);
        if is_parallel() {
            post_char(ch);
            return;
        }
        unsafe { keybd_event(0, (ch & 0xff) as u8, KEYEVENTF_UNICODE, 0) };
        return;
    }
    let vk = vk_for(key, code);
    if vk != 0 {
        if is_parallel() {
            post_vk(true, vk);
            return;
        }
        unsafe { keybd_event(vk as u8, 0, 0, 0) };
    }
}

pub fn key_up(key: &str, code: Option<&str>, modifiers: Modifiers) {
    let printable = is_printable_key(key, modifiers);
    if printable {
        // `WM_CHAR` already carried the character; a release has no message.
        if is_parallel() {
            return;
        }
        let ch = key.chars().next().map(|c| c as u32).unwrap_or(0);
        unsafe { keybd_event(0, (ch & 0xff) as u8, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, 0) };
        return;
    }
    let vk = vk_for(key, code);
    if vk != 0 {
        if is_parallel() {
            post_vk(false, vk);
            return;
        }
        unsafe { keybd_event(vk as u8, 0, KEYEVENTF_KEYUP, 0) };
    }
}

pub fn type_text(text: &str) {
    if is_parallel() {
        for ch in text.chars() {
            post_char(ch as u32);
        }
        return;
    }
    for ch in text.chars() {
        let code = (ch as u32 & 0xff) as u8;
        unsafe {
            keybd_event(0, code, KEYEVENTF_UNICODE, 0);
            keybd_event(0, code, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, 0);
        }
    }
}

pub fn get_cursor() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// `GetKeyState` for a virtual-key code (used for modifier tracking).
pub fn key_state(vk: i32) -> i16 {
    unsafe { GetKeyState(vk) }
}

pub fn block_input(block: bool) {
    unsafe { BlockInput(if block { 1 } else { 0 }) };
}

/// KeyboardEvent.key/code → virtual-key code (agent.js `vkFor`).
fn vk_for(key: &str, code: Option<&str>) -> u16 {
    let named = match key {
        "Backspace" => 0x08,
        "Tab" => 0x09,
        "Enter" => 0x0d,
        "Shift" => 0x10,
        "Control" => 0x11,
        "Alt" => 0x12,
        "Pause" => 0x13,
        "CapsLock" => 0x14,
        "Escape" => 0x1b,
        "Space" => 0x20,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "End" => 0x23,
        "Home" => 0x24,
        "ArrowLeft" => 0x25,
        "ArrowUp" => 0x26,
        "ArrowRight" => 0x27,
        "ArrowDown" => 0x28,
        "PrintScreen" => 0x2c,
        "Insert" => 0x2d,
        "Delete" => 0x2e,
        "Meta" => 0x5b,
        "ContextMenu" => 0x5d,
        "Numpad0" => 0x60,
        "Numpad1" => 0x61,
        "Numpad2" => 0x62,
        "Numpad3" => 0x63,
        "Numpad4" => 0x64,
        "Numpad5" => 0x65,
        "Numpad6" => 0x66,
        "Numpad7" => 0x67,
        "Numpad8" => 0x68,
        "Numpad9" => 0x69,
        "NumpadMultiply" => 0x6a,
        "NumpadAdd" => 0x6b,
        "NumpadSubtract" => 0x6d,
        "NumpadDecimal" => 0x6e,
        "NumpadDivide" => 0x6f,
        "NumLock" => 0x90,
        "ScrollLock" => 0x91,
        "Semicolon" => 0xba,
        "Equal" => 0xbb,
        "Comma" => 0xbc,
        "Minus" => 0xbd,
        "Period" => 0xbe,
        "Slash" => 0xbf,
        "Backquote" => 0xc0,
        "BracketLeft" => 0xdb,
        "Backslash" => 0xdc,
        "BracketRight" => 0xdd,
        "Quote" => 0xde,
        "F1" => 0x70,
        "F2" => 0x71,
        "F3" => 0x72,
        "F4" => 0x73,
        "F5" => 0x74,
        "F6" => 0x75,
        "F7" => 0x76,
        "F8" => 0x77,
        "F9" => 0x78,
        "F10" => 0x79,
        "F11" => 0x7a,
        "F12" => 0x7b,
        _ => 0,
    };
    if named != 0 {
        return named;
    }
    if let Some(code) = code {
        if let Some(rest) = code.strip_prefix("Key") {
            if rest.len() == 1 {
                return rest.as_bytes()[0] as u16;
            }
        }
        if let Some(rest) = code.strip_prefix("Digit") {
            if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() {
                return rest.as_bytes()[0] as u16;
            }
        }
    }
    if key.chars().count() == 1 {
        let upper = key.to_uppercase();
        let c = upper.chars().next().unwrap_or('\0');
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return c as u16;
        }
        if let Some(vk) = punct(key) {
            return vk;
        }
        if let Some(base) = shifted(key) {
            if let Some(vk) = punct(base) {
                return vk;
            }
            // Shifted digits ("!" -> "1", "@" -> "2", ...) resolve to the
            // digit's virtual-key code, like agent.js `charCodeAt`.
            let b = base.chars().next().unwrap_or('\0');
            if b.is_ascii_digit() {
                return b as u16;
            }
        }
    }
    0
}

fn punct(key: &str) -> Option<u16> {
    Some(match key {
        ";" => 0xba,
        "=" => 0xbb,
        "," => 0xbc,
        "-" => 0xbd,
        "." => 0xbe,
        "/" => 0xbf,
        "`" => 0xc0,
        "[" => 0xdb,
        "\\" => 0xdc,
        "]" => 0xdd,
        "'" => 0xde,
        _ => return None,
    })
}

fn shifted(key: &str) -> Option<&'static str> {
    Some(match key {
        "!" => "1",
        "@" => "2",
        "#" => "3",
        "$" => "4",
        "%" => "5",
        "^" => "6",
        "&" => "7",
        "*" => "8",
        "(" => "9",
        ")" => "0",
        "_" => "-",
        "+" => "=",
        "{" => "[",
        "}" => "]",
        "|" => "\\",
        ":" => ";",
        "\"" => "'",
        "<" => ",",
        ">" => ".",
        "?" => "/",
        "~" => "`",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_pointer_maps_through_monitor_bounds() {
        let mut st = InputState::new();
        st.bounds = (100, 50, 1000, 500);
        assert_eq!(st.to_abs(0.0, 0.0), (100, 50));
        assert_eq!(st.to_abs(1.0, 1.0), (1100, 550));
        assert_eq!(st.to_abs(0.5, 0.5), (600, 300));
        // Out-of-range coordinates are clamped.
        assert_eq!(st.to_abs(-1.0, 2.0), (100, 550));
    }

    #[test]
    fn set_monitor_ignores_invalid_geometry() {
        let mut st = InputState::new();
        st.bounds = (1, 2, 3, 4);
        let mut m = MonitorInfo {
            id: "0".into(),
            name: "x".into(),
            x: 0,
            y: 0,
            width: 0,
            height: 1080,
            primary: true,
            virtual_screen: false,
        };
        st.set_monitor(&m);
        assert_eq!(st.bounds, (1, 2, 3, 4));
        m.width = 1920;
        st.set_monitor(&m);
        assert_eq!(st.bounds, (0, 0, 1920, 1080));
    }
}

/// Hide the mouse cursor on the screen.
///
/// Calls `ShowCursor(false)` twice — the first call decrements the internal
/// counter, the second actually hides the cursor.
pub fn hide_cursor() {
    unsafe {
        ShowCursor(0);
        ShowCursor(0);
    }
}

/// Show the mouse cursor on the screen.
///
/// Calls `ShowCursor(true)` twice — the first call increments the counter,
/// the second actually shows the cursor again.
pub fn show_cursor() {
    unsafe {
        ShowCursor(1);
        ShowCursor(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_console_input_payloads() {
        assert_eq!(
            parse(&serde_json::json!({ "type": "move", "x": 0.25, "y": 0.75 })),
            Some(Action::Move { x: 0.25, y: 0.75 })
        );
        assert_eq!(
            parse(&serde_json::json!({ "type": "down", "x": 0.5, "y": 0.5, "button": 2 })),
            Some(Action::Down {
                x: 0.5,
                y: 0.5,
                button: 2
            })
        );
        // Missing button defaults to the left button (agent.js `|| 0`).
        assert_eq!(
            parse(&serde_json::json!({ "type": "up", "x": 0.0, "y": 0.0 })),
            Some(Action::Up {
                x: 0.0,
                y: 0.0,
                button: 0
            })
        );
        assert_eq!(
            parse(&serde_json::json!({ "type": "wheel", "deltaY": -120 })),
            Some(Action::Wheel { delta_y: -120.0 })
        );
        assert_eq!(
            parse(&serde_json::json!({
                "type": "key", "action": "down", "key": "a", "code": "KeyA", "ctrlKey": true
            })),
            Some(Action::Key {
                down: true,
                key: "a".into(),
                code: Some("KeyA".into()),
                modifiers: Modifiers {
                    ctrl: true,
                    alt: false,
                    meta: false
                }
            })
        );
        assert_eq!(
            parse(&serde_json::json!({ "type": "key", "action": "up", "key": "Shift" })),
            Some(Action::Key {
                down: false,
                key: "Shift".into(),
                code: None,
                modifiers: Modifiers::default()
            })
        );
        assert_eq!(
            parse(&serde_json::json!({ "type": "text", "text": "héllo" })),
            Some(Action::Text {
                text: "héllo".into()
            })
        );
        // Unknown/missing types are ignored like agent.js's `default: break`.
        assert_eq!(parse(&serde_json::json!({ "type": "bogus" })), None);
        assert_eq!(parse(&serde_json::json!({})), None);
    }

    #[test]
    fn printable_key_parity_with_js_length() {
        // One UTF-16 unit is printable text; ctrl/alt/meta force a real key.
        assert!(is_printable_key("a", Modifiers::default()));
        assert!(is_printable_key("é", Modifiers::default()));
        assert!(!is_printable_key(
            "a",
            Modifiers {
                ctrl: true,
                ..Default::default()
            }
        ));
        // Non-BMP chars are two UTF-16 units in JS, so they are not printable
        // key input (they arrive through `text` instead).
        assert!(!is_printable_key("😀", Modifiers::default()));
        assert!(!is_printable_key("", Modifiers::default()));
    }

    #[test]
    fn virtual_keys_match_agent_js() {
        assert_eq!(vk_for("Enter", None), 0x0d);
        assert_eq!(vk_for("ArrowLeft", None), 0x25);
        assert_eq!(vk_for("F12", None), 0x7b);
        assert_eq!(vk_for("a", Some("KeyA")), b'A' as u16);
        assert_eq!(vk_for("7", Some("Digit7")), b'7' as u16);
        assert_eq!(vk_for(";", None), 0xba);
        assert_eq!(vk_for("!", None), 0x31); // shifted digit resolves to its base key
        assert_eq!(vk_for("?", None), 0xbf); // shifted punctuation
        assert_eq!(vk_for("é", None), 0);
    }
}
