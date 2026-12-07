//! The classic Microsoft RDP client's fullscreen surface owns keyboard shortcuts. WinRust leaves the
//! original input to mstsc; the client's redirection setting still determines which host receives it.
use std::{cell::RefCell, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey},
        WindowsAndMessaging::*,
    },
};

fn window_class(hwnd: HWND, name: &mut [u16; 64]) -> &[u16] {
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) } as usize;
    &name[..len]
}

fn fullscreen_surface(fg: HWND) -> bool {
    let mut name = [0; 64];
    let class = window_class(fg, &mut name);
    let container = |class: &[u16]| class.iter().copied().eq("TscShellContainerClass".encode_utf16());
    let hwnd = if container(class) {
        fg
    } else if class.iter().copied().eq("BBarWindowClass".encode_utf16()) {
        // A focused connection bar can be a top-level window. Only follow it to the
        // actual mstsc container; independent dialogs and unrelated windows stay local.
        let owner = unsafe { GetAncestor(fg, GA_ROOTOWNER) };
        if !container(window_class(owner, &mut name)) {
            return false;
        }
        owner
    } else {
        return false;
    };
    let mut window = WINDOWINFO {
        cbSize: size_of::<WINDOWINFO>() as u32,
        ..Default::default()
    };
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetWindowInfo(hwnd, &mut window) == 0 || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL), &mut monitor) == 0 {
            return false;
        }
    }
    // The actual client area, not the maximized window's outer frame. It can span multiple monitors.
    let (client, screen) = (window.rcClient, monitor.rcMonitor);
    client.left <= screen.left && client.top <= screen.top && client.right >= screen.right && client.bottom >= screen.bottom
}

pub fn owns_foreground() -> bool {
    // mstsc decides whether the focused child gets the chord or redirects it to the session.
    fullscreen_surface(unsafe { GetForegroundWindow() })
}

struct Binding {
    id: i32,
    modifiers: u32,
    vk: u32,
    registered: bool,
}

struct Bindings {
    hwnd: HWND,
    remote: bool,
    keys: Vec<Binding>,
}

impl Bindings {
    fn sync(&mut self, remote: bool) {
        if self.remote == remote {
            return;
        }
        self.remote = remote;
        for key in &mut self.keys {
            if remote {
                if key.registered {
                    unsafe { UnregisterHotKey(self.hwnd, key.id) };
                    key.registered = false;
                }
            } else {
                key.registered = unsafe { RegisterHotKey(self.hwnd, key.id, key.modifiers, key.vk) } != 0;
            }
        }
    }
}

thread_local! { static LOCAL: RefCell<Option<Bindings>> = const { RefCell::new(None) }; }

unsafe extern "system" fn input_changed(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    if event == EVENT_OBJECT_LOCATIONCHANGE && (object != OBJID_WINDOW || child != 0 || hwnd.is_null()) {
        return;
    }
    let fg = unsafe { GetForegroundWindow() };
    if event == EVENT_OBJECT_LOCATIONCHANGE && hwnd != fg && hwnd != unsafe { GetAncestor(fg, GA_ROOTOWNER) } {
        return;
    }
    let remote = fullscreen_surface(fg);
    LOCAL.with(|state| {
        if let Some(keys) = state.borrow_mut().as_mut() {
            keys.sync(remote);
        }
    });
}

/// Suspend WinRust's RegisterHotKey bindings at the input source. Checking only WM_HOTKEY
/// would skip the local action but leave the chord registered. One scope per message-loop thread.
pub struct LocalHotkeys {
    watches: [HWINEVENTHOOK; 2],
}

impl LocalHotkeys {
    /// Pass a window on this thread, or null for thread messages.
    pub fn watch(hwnd: HWND) -> Self {
        let watches = [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_LOCATIONCHANGE]
            .map(|event| unsafe { SetWinEventHook(event, event, null_mut(), Some(input_changed), 0, 0, WINEVENT_OUTOFCONTEXT) });
        let remote = owns_foreground();
        LOCAL.with(|state| {
            assert!(state.borrow().is_none());
            *state.borrow_mut() = Some(Bindings {
                hwnd,
                remote,
                keys: Vec::new(),
            });
        });
        Self { watches }
    }

    /// Like RegisterHotKey while local; while remote, defer registration until the local desktop returns.
    pub fn register(id: i32, modifiers: u32, vk: u32) -> bool {
        let remote = owns_foreground();
        LOCAL.with(|state| {
            let mut state = state.borrow_mut();
            let keys = state.as_mut().expect("hotkeys need their message-loop scope");
            keys.sync(remote);
            let registered = !remote && unsafe { RegisterHotKey(keys.hwnd, id, modifiers, vk) } != 0;
            if remote || registered {
                keys.keys.push(Binding {
                    id,
                    modifiers,
                    vk,
                    registered,
                });
                true
            } else {
                false
            }
        })
    }

    pub fn unregister(id: i32) {
        LOCAL.with(|state| {
            let mut state = state.borrow_mut();
            let keys = state.as_mut().expect("hotkeys need their message-loop scope");
            if let Some(index) = keys.keys.iter().position(|key| key.id == id) {
                if keys.keys.remove(index).registered {
                    unsafe { UnregisterHotKey(keys.hwnd, id) };
                }
            }
        });
    }

    /// Last observed scope on this message-loop thread. Hooks that see ordinary typing can
    /// use this without asking Win32 about the foreground window on each character.
    pub fn suspended() -> bool {
        LOCAL.with(|state| state.borrow().as_ref().is_some_and(|keys| keys.remote))
    }
}

impl Drop for LocalHotkeys {
    fn drop(&mut self) {
        for watch in self.watches {
            if !watch.is_null() {
                unsafe { UnhookWinEvent(watch) };
            }
        }
        LOCAL.with(|state| {
            if let Some(mut keys) = state.borrow_mut().take() {
                keys.sync(true);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_F22},
    };

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

    #[test]
    fn yields_only_to_the_fullscreen_mstsc_surface() {
        unsafe {
            let (mstsc, bar, other) = (wide("TscShellContainerClass"), wide("BBarWindowClass"), wide("STATIC"));
            for class in [&mstsc, &bar] {
                let wc = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), lpszClassName: class.as_ptr(), ..Default::default() };
                assert_ne!(RegisterClassW(&wc), 0);
            }
            let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            assert_ne!(GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut monitor), 0);
            let r = monitor.rcMonitor;
            let window = |class: &[u16], style, owner| {
                let h = CreateWindowExW(0, class.as_ptr(), null(), style, r.left, r.top, r.right - r.left, r.bottom - r.top,
                    owner, null_mut(), null_mut(), null());
                assert!(!h.is_null());
                h
            };
            let client = window(&mstsc, WS_POPUP, null_mut());
            let toolbar = window(&bar, WS_POPUP, client);
            let framed = window(&mstsc, WS_OVERLAPPEDWINDOW, null_mut());
            let ordinary = window(&other, WS_POPUP, null_mut());
            assert!(fullscreen_surface(client));
            assert!(fullscreen_surface(toolbar));
            assert!(!fullscreen_surface(framed));
            assert!(!fullscreen_surface(ordinary));
            assert_ne!(SetWindowPos(client, null_mut(), r.left, r.top, r.right - r.left - 100, r.bottom - r.top - 100,
                SWP_NOZORDER | SWP_NOACTIVATE), 0);
            assert!(!fullscreen_surface(client)); // same HWND after leaving fullscreen
            assert!(!fullscreen_surface(toolbar));
            for h in [toolbar, client, framed, ordinary] { DestroyWindow(h); }
            for class in [&bar, &mstsc] { UnregisterClassW(class.as_ptr(), null_mut()); }
        }
    }

    #[test]
    fn releases_and_restores_native_hotkeys() {
        unsafe {
            // Keep the test registration off the user's input desktop.
            let original = GetThreadDesktop(GetCurrentThreadId());
            let name = wide(&format!("WinRust-hotkey-test-{}", std::process::id()));
            let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS, null());
            assert!(!desktop.is_null());
            assert_ne!(SetThreadDesktop(desktop), 0);
            let scope = LocalHotkeys::watch(null_mut());
            let mods = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
            let vk = VK_F22 as u32;
            let competing = || RegisterHotKey(null_mut(), 2, mods, vk);
            let set_remote = |remote| LOCAL.with(|state| state.borrow_mut().as_mut().unwrap().sync(remote));
            assert!(LocalHotkeys::register(1, mods, vk));
            assert_eq!(competing(), 0);
            set_remote(true);
            assert!(LocalHotkeys::suspended());
            assert_ne!(competing(), 0);
            assert_ne!(UnregisterHotKey(null_mut(), 2), 0);
            set_remote(false);
            assert!(!LocalHotkeys::suspended());
            assert_eq!(competing(), 0);
            drop(scope);
            assert_ne!(SetThreadDesktop(original), 0);
            assert_ne!(CloseDesktop(desktop), 0);
        }
    }
}
