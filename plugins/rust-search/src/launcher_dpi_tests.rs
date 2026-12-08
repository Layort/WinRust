use super::*;
use windows_sys::core::BOOL;
use windows_sys::Win32::{
    Graphics::GdiPlus::GdiplusShutdown,
    System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::HiDpi::{AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetWindowDpiAwarenessContext},
};

unsafe fn physical_size(h: HWND) -> (i32, i32) {
    let mut rc = RECT::default();
    assert_ne!(GetClientRect(h, &mut rc), 0);
    (rc.right, rc.bottom)
}

/// Render through the normal GDI/GDI+ drawing functions without capturing the user's desktop.
unsafe fn capture(h: HWND, name: &str, draw: impl FnOnce(HDC, i32, i32)) {
    let Some(dir) = std::env::var_os("WINRUST_DPI_EVIDENCE_DIR") else { return };
    let (w, height) = physical_size(h);
    let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -height, biPlanes: 1, biBitCount: 32,
        ..Default::default()
    }, ..Default::default() };
    let dc = CreateCompatibleDC(null_mut());
    let mut bits = null_mut();
    let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    assert!(!dib.is_null());
    let old = SelectObject(dc, dib);
    draw(dc, w, height);
    GdiFlush();
    let bytes = std::slice::from_raw_parts(bits.cast::<u8>(), (w * height * 4) as usize);
    let mut bmp = Vec::with_capacity(54 + bytes.len());
    bmp.extend(b"BM");
    for field in [(54 + bytes.len()) as u32, 0, 54, 40, w as u32, (-height) as u32, 32 << 16 | 1, 0, bytes.len() as u32, 0, 0, 0, 0] {
        bmp.extend(field.to_le_bytes());
    }
    bmp.extend(bytes);
    SelectObject(dc, old);
    DeleteObject(dib);
    DeleteDC(dc);
    fs::write(std::path::Path::new(&dir).join(format!("{name}.bmp")), bmp).unwrap();
}

unsafe fn assert_search(h: HWND, monitor: HMONITOR, run: bool) {
    assert_eq!(MonitorFromWindow(h, MONITOR_DEFAULTTONULL), monitor);
    let dpi = GetDpiForWindow(h);
    assert_ne!(dpi, 0);
    assert_eq!(st(|s| s.scale), dpi::scale(dpi));
    assert_eq!(st(|s| s.run), run);
    assert_eq!(physical_size(h).0, (680 * dpi as i32 + 48) / 96);
    let mut font: LOGFONTW = zeroed();
    assert_ne!(GetObjectW(st(|s| s.fonts[F_INPUT]) as _, size_of::<LOGFONTW>() as i32, (&mut font as *mut LOGFONTW).cast()), 0);
    assert_eq!(font.lfHeight, -(22 * dpi as i32 + 48) / 96);
    assert_eq!(font.lfQuality, ANTIALIASED_QUALITY as u8);
}

unsafe fn assert_store(h: HWND, mon: HMONITOR, dpi: u32) {
    assert_eq!(MonitorFromWindow(h, MONITOR_DEFAULTTONULL), mon);
    assert_eq!(GetDpiForWindow(h), dpi);
    let scale = dpi::scale(dpi);
    assert_eq!(physical_size(h), (dpi::px(940, scale), dpi::px(700, scale)));
    let mut r = RECT::default();
    GetWindowRect(h, &mut r);
    let hit = |x: i32| {
        let point = (((r.top + 5) as u16 as u32) << 16) | (r.left + x) as u16 as u32;
        SendMessageW(h, WM_NCHITTEST, 0, point as isize)
    };
    let min_left = dpi::px(940 - 92, scale);
    assert_eq!(hit(min_left - 1), HTCAPTION as isize);
    assert_eq!(hit(min_left), HTCLIENT as isize);
}

#[test]
#[ignore = "requires an interactive Windows session; cross-monitor moves need different DPIs"]
fn launcher_and_store_use_their_monitors_dpi() {
    unsafe extern "system" fn monitor(mon: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        unsafe { (*(list as *mut Vec<HMONITOR>)).push(mon) };
        1
    }
    unsafe {
        // Use the live monitor topology without putting a launcher over the user's windows.
        let original = GetThreadDesktop(GetCurrentThreadId());
        let desktop = CreateDesktopW(
            wide(&format!("WinRustLauncherTest-{}", std::process::id())).as_ptr(),
            null(), null(), 0, DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS, null(),
        );
        assert!(!desktop.is_null());
        assert_ne!(SetThreadDesktop(desktop), 0);
        let mut monitors: Vec<HMONITOR> = Vec::new();
        assert_ne!(EnumDisplayMonitors(null_mut(), null(), Some(monitor), (&mut monitors as *mut Vec<HMONITOR>) as isize), 0);
        let (mut token, input) = (0, GdiplusStartupInput { GdiplusVersion: 1, ..zeroed() });
        assert_eq!(GdiplusStartup(&mut token, &input, null_mut()), 0);
        let card = create_card();
        assert!(!card.is_null());
        assert_ne!(AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(card), DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2), 0);
        let mut samples: Vec<(HMONITOR, u32)> = Vec::new();
        for mon in monitors {
            reveal_card(card, false, mon);
            assert_search(card, mon, false);
            let dpi = GetDpiForWindow(card);
            assert_eq!(physical_size(card).1, (64 * dpi as i32 + 48) / 96);
            let store = store_win::create(card, mon);
            assert!(!store.is_null());
            assert_store(store, mon, dpi);
            let search_size = physical_size(card);
            capture(card, &format!("search-{dpi}dpi"), |dc, w, h| draw(dc, w, h, &paint_view()));
            reveal_card(card, true, mon);
            assert_search(card, mon, true);
            capture(card, &format!("run-{dpi}dpi"), |dc, w, h| draw(dc, w, h, &paint_view()));
            capture(store, &format!("store-{dpi}dpi"), |dc, w, h| store_win::draw(dc, w, h));
            println!("monitor work={:?}, dpi={dpi}: search={search_size:?}, run={:?}, store={:?}", {
                let b = dpi::work_area(mon);
                (b.left, b.top, b.right, b.bottom)
            }, physical_size(card), physical_size(store));
            assert_ne!(DestroyWindow(store), 0);
            samples.push((mon, dpi));
        }
        let (from, from_dpi) = samples[0];
        if let Some(&(to, to_dpi)) = samples.iter().find(|&&(_, dpi)| dpi != from_dpi) {
            reveal_card(card, false, from);
            st(|s| s.text = "DPI test".encode_utf16().collect());
            let store = store_win::create(card, from);
            assert!(!store.is_null());
            let (cx, cy) = dpi::center(dpi::work_area(to));
            let (w, height) = physical_size(card);
            dpi::resize(card, cx - w / 2, cy - height / 2, w, height);
            assert_search(card, to, false);
            assert_eq!(st(|s| String::from_utf16_lossy(&s.text)), "DPI test");
            step(card);
            assert_search(card, to, false); // the next animation frame must not use the old monitor anchor
            let (w, height) = physical_size(store);
            dpi::resize(store, cx - w / 2, cy - height / 2, w, height);
            assert_store(store, to, to_dpi);
            println!("live HWND move {from_dpi}->{to_dpi}: search state/font/animation anchor and store title hits preserved");
            assert_ne!(DestroyWindow(store), 0);
        } else {
            println!("No second DPI in this session; cross-monitor moves not exercised");
        }
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let px = dpi::px(ICON, dpi::scale(samples.iter().map(|&(_, dpi)| dpi).max().unwrap()));
        let source = icons::ShellIcons::for_size(px).expect("sized shell icon list");
        let path = std::path::Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\notepad.exe");
        let icon = icons::ShellIcons::file(Some(&source), &wide(&path.to_string_lossy()));
        let mut data: ICONINFO = zeroed();
        assert_ne!(GetIconInfo(icon, &mut data), 0);
        let mut bitmap: BITMAP = zeroed();
        assert_ne!(GetObjectW(data.hbmColor, size_of::<BITMAP>() as i32, (&mut bitmap as *mut BITMAP).cast()), 0);
        assert!(bitmap.bmWidth >= px && bitmap.bmHeight >= px);
        println!("scaled result icon: {px}px drawn from {}x{} Shell pixels", bitmap.bmWidth, bitmap.bmHeight);
        DeleteObject(data.hbmColor);
        DeleteObject(data.hbmMask);
        DestroyIcon(icon);
        drop(source);
        CoUninitialize();
        assert_ne!(DestroyWindow(card), 0);
        GdiplusShutdown(token);
        assert_ne!(SetThreadDesktop(original), 0);
        CloseDesktop(desktop);
    }
}
