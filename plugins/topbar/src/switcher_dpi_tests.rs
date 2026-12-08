use super::*;

#[test]
fn switcher_layout_matches_the_destination_monitor_dpi() {
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};

    unsafe {
        let original = GetThreadDesktop(GetCurrentThreadId());
        let name = wide(&format!("WinRust-dpi-test-{}", std::process::id()));
        let desk = CreateDesktopW(name.as_ptr(), null(), null(), 0, DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS, null());
        assert!(!desk.is_null());
        assert_ne!(SetThreadDesktop(desk), 0);
        let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hi = GetModuleHandleW(null());
        let class = wide("WinRust_DpiSwitcherTest");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(sw_proc), hInstance: hi, lpszClassName: class.as_ptr(), ..zeroed() });
        let sw = CreateWindowExW(WS_EX_NOACTIVATE, class.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null());
        assert!(!sw.is_null());
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..zeroed() };
        assert_ne!(GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi), 0);
        let screens = [mi.rcMonitor].into_iter().chain(second::others().into_iter().map(|[left, top, right, bottom]| RECT { left, top, right, bottom }));

        // Exercise the production layout on every physical monitor without painting over the user's windows.
        SW.set((vec![sw], 0));
        for screen in screens {
            SW_MON.set(screen);
            sw_layout(sw);
            let w = SW_CARDS.with_borrow(|(cards, _)| cards[0].left);
            assert_eq!(w, ((thumbs::GAP + 4) as f32 * window_scale(sw)) as i32);
            assert_eq!(SW_SCALE.get(), window_scale(sw));
            eprintln!("{}x{} @ {}%: switcher card inset {w}px", screen.right - screen.left, screen.bottom - screen.top, SW_SCALE.get() * 100.0);
            ShowWindow(sw, SW_HIDE);
        }
        let (_, mut icons) = SW_CARDS.take();
        thumbs::unregister(sw, &mut icons);
        DestroyWindow(sw);
        UnregisterClassW(class.as_ptr(), hi);
        if !previous.is_null() { SetThreadDpiAwarenessContext(previous); }
        assert_ne!(SetThreadDesktop(original), 0);
        CloseDesktop(desk);
    }
}
