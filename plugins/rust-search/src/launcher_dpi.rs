//! Coordinates passed to a per-monitor top-level window are physical pixels.
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::{GetCursorPos, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos}},
};

pub fn scale(dpi: u32) -> f32 {
    dpi as f32 / 96.0
}

pub fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

pub unsafe fn window_scale(h: HWND) -> f32 {
    scale(unsafe { GetDpiForWindow(h) })
}

pub unsafe fn cursor_monitor() -> HMONITOR {
    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor); MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY) }
}

pub unsafe fn work_area(mon: HMONITOR) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(mon, &mut info) };
    info.rcWork
}

pub fn center(work: RECT) -> (i32, i32) {
    (work.left + (work.right - work.left) / 2, work.top + (work.bottom - work.top) / 2)
}

pub unsafe fn resize(h: HWND, x: i32, y: i32, width: i32, height: i32) {
    unsafe { SetWindowPos(h, null_mut(), x, y, width, height, SWP_NOACTIVATE | SWP_NOZORDER) };
}
