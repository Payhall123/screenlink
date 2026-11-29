//! Click-injection probe for the parallel input path.
//!
//! `cargo run --example post_click -- 0 0 SLClickTest` walks the real path:
//! resolve the window under a screen point and post the button messages.
//! `... SLClickTest child` posts straight to the form's button control, which
//! separates "does the control accept posted mouse messages" from "which window
//! is on top right now".

use std::time::Duration;

use screenlink_agent::input::{self, Action, InputState};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::System::SystemServices::MK_LBUTTON;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetClassNameW, GetClientRect, GetWindowRect, PostMessageW,
    SetWindowPos, HWND_TOPMOST, SWP_SHOWWINDOW, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), 256) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn main() {
    // The agent runs DPI aware; the example must too or every coordinate is
    // virtualized and lands somewhere else on scaled desktops.
    screenlink_agent::capture::init();

    let args: Vec<String> = std::env::args().collect();
    let mut x: f64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(500.0);
    let mut y: f64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(420.0);

    if let Some(title) = args.get(3) {
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) };
        if hwnd.is_null() {
            eprintln!("window not found: {title}");
            std::process::exit(2);
        }
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 100, 100, 600, 450, SWP_SHOWWINDOW) };
        std::thread::sleep(Duration::from_millis(400));
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(hwnd, &mut rc) };
        x = ((rc.left + rc.right) / 2) as f64;
        y = ((rc.top + rc.bottom) / 2) as f64;
        println!(
            "window {title}: {}x{} at {},{}",
            rc.right - rc.left,
            rc.bottom - rc.top,
            rc.left,
            rc.top
        );

        if args.get(4).map(String::as_str) == Some("tapchild") {
            // End-to-end: touch tap (through input::apply) on the real button.
            let mut child: HWND = std::ptr::null_mut();
            loop {
                child = unsafe { FindWindowExW(hwnd, child, std::ptr::null(), std::ptr::null()) };
                if child.is_null() {
                    break;
                }
                if class_name(child).to_ascii_uppercase().contains("BUTTON") {
                    break;
                }
            }
            let mut crc: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(child, &mut crc) };
            let bx = ((crc.left + crc.right) / 2) as f64;
            let by = ((crc.top + crc.bottom) / 2) as f64;
            println!("button {} at {bx},{by}", class_name(child));
            let mut st = InputState::new();
            st.bounds = (0, 0, 3840, 2160);
            input::set_parallel(true);
            let cursor_before = input::get_cursor();
            input::apply(
                Action::Click {
                    x: bx / 3840.0,
                    y: by / 2160.0,
                    button: 0,
                },
                &st,
            );
            let cursor_after = input::get_cursor();
            println!(
                "tapped through input::apply; physical cursor {cursor_before:?} -> {cursor_after:?}"
            );
            if cursor_before != cursor_after {
                eprintln!("parallel click moved the physical cursor");
                std::process::exit(4);
            }
            return;
        }

        if args.get(4).map(String::as_str) == Some("child") {
            let mut child: HWND = std::ptr::null_mut();
            loop {
                child = unsafe { FindWindowExW(hwnd, child, std::ptr::null(), std::ptr::null()) };
                if child.is_null() {
                    break;
                }
                if class_name(child).to_ascii_uppercase().contains("BUTTON") {
                    break;
                }
            }
            if child.is_null() {
                eprintln!("no button control found");
                std::process::exit(3);
            }
            let mut crc: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetClientRect(child, &mut crc) };
            let cx = (crc.right - crc.left) / 2;
            let cy = (crc.bottom - crc.top) / 2;
            let lp = (((cy as isize) & 0xFFFF) << 16) | ((cx as isize) & 0xFFFF);
            println!(
                "posting to child {} at client {},{}",
                class_name(child),
                cx,
                cy
            );
            if args.iter().any(|a| a == "focus") {
                let ok = unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd)
                };
                println!("SetForegroundWindow -> {ok}");
                std::thread::sleep(Duration::from_millis(300));
            }
            unsafe {
                let a = PostMessageW(child, WM_LBUTTONDOWN, MK_LBUTTON as usize, lp);
                let _ = windows_sys::Win32::Foundation::GetLastError();
                std::thread::sleep(Duration::from_millis(60));
                let b = PostMessageW(child, WM_LBUTTONUP, 0, lp);
                println!("post results: down={a} up={b}");
            }
            println!("posted direct click to control");
            return;
        }
    }

    let mut st = InputState::new();
    st.bounds = (0, 0, 3840, 2160);
    let nx = x / 3840.0;
    let ny = y / 2160.0;

    input::set_parallel(true);
    input::apply(Action::Move { x: nx, y: ny }, &st);
    std::thread::sleep(Duration::from_millis(200));

    let under = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::WindowFromPoint(POINT {
            x: x as i32,
            y: y as i32,
        })
    };
    println!("under point: {} ({under:p})", class_name(under));

    input::apply(
        Action::Click {
            x: nx,
            y: ny,
            button: 0,
        },
        &st,
    );
    println!("posted click at {x},{y}");
}
