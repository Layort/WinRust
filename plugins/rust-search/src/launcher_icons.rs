//! Shell icons for a known physical row size, loaded off the UI thread.
use std::{ffi::c_void, mem::size_of, ptr::null_mut};
use windows_sys::{
    Win32::UI::{
        Controls::{ILD_NORMAL, ImageList_GetIcon, ImageList_GetIconSize},
        Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHGetImageList, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE},
        WindowsAndMessaging::HICON,
    },
    core::GUID,
};

pub struct ShellIcons(*mut c_void);

impl ShellIcons {
    pub unsafe fn for_size(px: i32) -> Option<Self> {
        const IID_IMAGE_LIST: GUID = GUID::from_u128(0x46eb5926_582e_4017_9fdf_e8998daa0950);
        for kind in [SHIL_LARGE, SHIL_EXTRALARGE, SHIL_JUMBO] {
            let mut list = null_mut();
            if unsafe { SHGetImageList(kind as i32, &IID_IMAGE_LIST, &mut list) } < 0 || list.is_null() { continue; }
            let source = Self(list);
            let (mut w, mut h) = (0, 0);
            if unsafe { ImageList_GetIconSize(list as isize, &mut w, &mut h) } != 0 && w.min(h) >= px {
                return Some(source);
            }
        }
        None
    }

    pub unsafe fn file(source: Option<&Self>, path: &[u16]) -> HICON {
        // Prefer the real file/shortcut. If it disappeared, keep the generic extension icon.
        for (attrs, flags) in [(0, 0), (0x80, SHGFI_USEFILEATTRIBUTES)] {
            let mut info = SHFILEINFOW::default();
            if let Some(s) = source {
                if unsafe { SHGetFileInfoW(path.as_ptr(), attrs, &mut info, size_of::<SHFILEINFOW>() as u32, flags | SHGFI_SYSICONINDEX) } != 0 {
                    let icon = unsafe { ImageList_GetIcon(s.0 as isize, info.iIcon, ILD_NORMAL) };
                    if !icon.is_null() { return icon; }
                }
            }
            unsafe { SHGetFileInfoW(path.as_ptr(), attrs, &mut info, size_of::<SHFILEINFOW>() as u32, flags | SHGFI_ICON | SHGFI_LARGEICON) };
            if !info.hIcon.is_null() { return info.hIcon; }
        }
        null_mut()
    }
}

impl Drop for ShellIcons {
    fn drop(&mut self) {
        #[repr(C)]
        struct Unknown {
            query_interface: usize,
            add_ref: usize,
            release: unsafe extern "system" fn(*mut c_void) -> u32,
        }
        unsafe { ((**self.0.cast::<*const Unknown>()).release)(self.0) };
    }
}
