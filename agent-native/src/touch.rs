//! Synthetic touch pointer.
//!
//! Windows has one mouse cursor, so "a second pointer that does not fight the
//! user's" has to be a second *touch* pointer. `InjectTouchInput` creates one:
//! it never moves the physical cursor, it reaches whatever window is under the
//! contact point, and Windows promotes the contact to mouse input for windows
//! that are not touch aware (classic Win32 and WinForms included).
//!
//! Feedback is disabled on purpose: the employee must not see the technician's
//! pointer or any ring where it lands. The only thing the employee notices is
//! the application reacting to the click — same as a silent background action.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::UI::Input::Pointer::{
    InitializeTouchInjection, InjectTouchInput, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT,
    POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_TOUCH_INFO,
    TOUCH_FEEDBACK_NONE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PT_TOUCH, TOUCH_FLAG_NONE, TOUCH_MASK_CONTACTAREA,
};

static READY: OnceLock<bool> = OnceLock::new();
static CONTACT: AtomicBool = AtomicBool::new(false);
static LOCK: Mutex<()> = Mutex::new(());

/// True while a synthetic contact is held down (a drag is in progress).
pub fn active() -> bool {
    CONTACT.load(Ordering::Relaxed)
}

fn ready() -> bool {
    *READY.get_or_init(|| unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) != 0 })
}

fn contact(x: i32, y: i32, flags: u32) -> POINTER_TOUCH_INFO {
    let mut ti: POINTER_TOUCH_INFO = unsafe { std::mem::zeroed() };
    ti.pointerInfo.pointerType = PT_TOUCH;
    ti.pointerInfo.pointerId = 0;
    ti.pointerInfo.pointerFlags = flags;
    ti.pointerInfo.ptPixelLocation = POINT { x, y };
    ti.touchFlags = TOUCH_FLAG_NONE;
    ti.touchMask = TOUCH_MASK_CONTACTAREA;
    ti.rcContact = RECT {
        left: x - 2,
        top: y - 2,
        right: x + 2,
        bottom: y + 2,
    };
    ti.pressure = 32000;
    ti
}

fn submit(x: i32, y: i32, flags: u32) -> bool {
    if !ready() {
        return false;
    }
    let info = contact(x, y, flags);
    unsafe { InjectTouchInput(1, &info) != 0 }
}

/// Press the synthetic pointer down. Returns false when injection is not
/// available so the caller can fall back to posted window messages.
pub fn down(x: i32, y: i32) -> bool {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if CONTACT.swap(true, Ordering::Relaxed) {
        // Already down: treat it as a move so a lost release cannot wedge us.
        return submit(
            x,
            y,
            POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
        );
    }
    let ok = submit(
        x,
        y,
        POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
    );
    if !ok {
        CONTACT.store(false, Ordering::Relaxed);
    }
    ok
}

pub fn up(x: i32, y: i32) -> bool {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !CONTACT.load(Ordering::Relaxed) {
        return false;
    }
    let ok = submit(x, y, POINTER_FLAG_UP);
    if ok {
        CONTACT.store(false, Ordering::Relaxed);
    }
    ok
}

/// Move a held contact (drag). No-op when no contact is down.
pub fn drag_to(x: i32, y: i32) -> bool {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !CONTACT.load(Ordering::Relaxed) {
        return false;
    }
    submit(
        x,
        y,
        POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
    )
}

/// Full press/release cycle.
pub fn tap(x: i32, y: i32) -> bool {
    if !down(x, y) {
        return false;
    }
    std::thread::sleep(Duration::from_millis(45));
    up(x, y)
}
