use std::time::Duration;
use windows_sys::Win32::Foundation::{POINT, RECT, GetLastError};
use windows_sys::Win32::UI::Input::Pointer::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn main() {
    screenlink_agent::capture::init();
    let wide: Vec<u16> = "SLClickTest\0".encode_utf16().collect();
    let hwnd = unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) };
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(hwnd, &mut rc) };
    let (x, y) = ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
    println!("init={} err={}", unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) }, unsafe { GetLastError() });
    let mut ti: POINTER_TOUCH_INFO = unsafe { std::mem::zeroed() };
    ti.pointerInfo.pointerType = PT_TOUCH;
    ti.pointerInfo.pointerFlags = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    ti.pointerInfo.ptPixelLocation = POINT { x, y };
    ti.touchMask = TOUCH_MASK_CONTACTAREA;
    ti.rcContact = RECT { left: x - 2, top: y - 2, right: x + 2, bottom: y + 2 };
    ti.pressure = 32000;
    for attempt in 0..3 {
        let d = unsafe { InjectTouchInput(1, &ti) };
        println!("down attempt {attempt} = {d} err={}", unsafe { GetLastError() });
        std::thread::sleep(Duration::from_millis(150));
    }
    ti.pointerInfo.pointerFlags = POINTER_FLAG_UP;
    println!("up={} err={}", unsafe { InjectTouchInput(1, &ti) }, unsafe { GetLastError() });
    std::thread::sleep(Duration::from_millis(300));
}
