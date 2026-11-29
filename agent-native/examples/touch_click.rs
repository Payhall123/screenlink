//! Taps the centre of a window with synthetic touch input.
//!
//! `cargo run --example touch_click -- SLClickTest`
//!
//! Touch injection creates a second pointer device: it never moves the physical
//! mouse cursor and it reaches the window under the contact point.

use std::time::Duration;

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::UI::Input::Pointer::{
    InitializeTouchInjection, InjectTouchInput, POINTER_TOUCH_INFO, POINTER_FLAG_DOWN,
    POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowRect, PT_TOUCH, TOUCH_FLAG_NONE, TOUCH_MASK_CONTACTAREA,
    TOUCH_MASK_ORIENTATION, TOUCH_MASK_PRESSURE,
};

fn contact(x: i32, y: i32, flags: u32) -> POINTER_TOUCH_INFO {
    let mut ti: POINTER_TOUCH_INFO = unsafe { std::mem::zeroed() };
    ti.pointerInfo.pointerType = PT_TOUCH;
    ti.pointerInfo.pointerId = 0;
    ti.pointerInfo.pointerFlags = flags;
    ti.pointerInfo.ptPixelLocation = POINT { x, y };
    ti.pointerInfo.ptPixelLocationRaw = POINT { x, y };
    ti.touchFlags = TOUCH_FLAG_NONE;
    ti.touchMask = TOUCH_MASK_CONTACTAREA | TOUCH_MASK_ORIENTATION | TOUCH_MASK_PRESSURE;
    ti.rcContact = RECT {
        left: x - 3,
        top: y - 3,
        right: x + 3,
        bottom: y + 3,
    };
    ti.orientation = 90;
    ti.pressure = 32000;
    ti
}

fn main() {
    screenlink_agent::capture::init();

    let title = std::env::args().nth(1).unwrap_or_else(|| "SLClickTest".into());
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let hwnd = unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) };
    if hwnd.is_null() {
        eprintln!("window not found: {title}");
        std::process::exit(2);
    }
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(hwnd, &mut rc) };
    let x = (rc.left + rc.right) / 2;
    let y = (rc.top + rc.bottom) / 2;
    println!("tapping {title} at {x},{y}");

    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(
        hwnd,
        windows_sys::Win32::UI::WindowsAndMessaging::HWND_TOPMOST,
        rc.left,
        rc.top,
        0,
        0,
        windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
            | windows_sys::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
    ) };
    std::thread::sleep(Duration::from_millis(300));

    let ok = unsafe {
        InitializeTouchInjection(1, windows_sys::Win32::UI::Input::Pointer::TOUCH_FEEDBACK_DEFAULT)
    };
    println!("InitializeTouchInjection -> {ok}");

    let down = contact(x, y, POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT);
    let injected = unsafe { InjectTouchInput(1, &down) };
    println!("InjectTouchInput(down) -> {injected}");
    std::thread::sleep(Duration::from_millis(80));
    let up = contact(x, y, POINTER_FLAG_UP | POINTER_FLAG_INRANGE);
    let injected = unsafe { InjectTouchInput(1, &up) };
    println!("InjectTouchInput(up) -> {injected}");
    std::thread::sleep(Duration::from_millis(200));
    println!("touch tap finished");
}
