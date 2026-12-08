//! Reuse Shell icon indices, but rasterize into an image list sized for the current window.
use std::{cell::RefCell, collections::HashMap};
use windows::Win32::UI::{Controls::IImageList, Shell::{SHGetImageList, SHIL_EXTRALARGE, SHIL_LARGE, SHIL_SMALL}};
use windows_sys::Win32::{Foundation::HWND, UI::{Controls::*, WindowsAndMessaging::{CopyImage, DestroyIcon, HICON, IMAGE_ICON}}};

struct Icons {
    list: HIMAGELIST,
    source: IImageList,
    source_px: i32,
    px: i32,
    indices: HashMap<i32, i32>,
}

impl Drop for Icons {
    fn drop(&mut self) { unsafe { ImageList_Destroy(self.list) }; }
}

thread_local! {
    static ICONS: RefCell<Option<Icons>> = const { RefCell::new(None) };
}

/// Shell stock list sizes can differ from the current window DPI. Pick the smallest list
/// with enough source pixels (or the largest available non-jumbo icon).
fn source(px: i32) -> Option<(IImageList, i32)> {
    let mut best = None;
    for size in [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE] {
        let Ok(list) = (unsafe { SHGetImageList::<IImageList>(size as i32) }) else { continue };
        let (mut w, mut h) = (0, 0);
        if unsafe { list.GetIconSize(&mut w, &mut h) }.is_err() { continue; }
        let usable = w.min(h);
        best = Some((list, usable));
        if usable >= px { break; }
    }
    best
}

pub fn attach(list: HWND, slot: u32, px: i32) {
    if ICONS.with_borrow(|current| current.as_ref().is_some_and(|i| i.px == px)) { return; }
    let Some((source, source_px)) = source(px) else { return };
    let images = unsafe { ImageList_Create(px, px, ILC_COLOR32 | ILC_MASK, 64, 64) };
    if images == 0 { return; }
    let old = ICONS.replace(Some(Icons { list: images, source, source_px, px, indices: HashMap::new() }));
    super::put(list, LVM_SETIMAGELIST, slot as usize, images);
    drop(old);
}

pub fn index(system_index: i32) -> i32 {
    if system_index < 0 { return I_IMAGENONE; }
    ICONS.with_borrow_mut(|current| {
        let Some(icons) = current else { return I_IMAGENONE };
        if let Some(&idx) = icons.indices.get(&system_index) { return idx; }
        let Ok(icon) = (unsafe { icons.source.GetIcon(system_index, ILD_NORMAL as u32) }) else { return I_IMAGENONE };
        let icon = icon.0;
        let scaled = if icons.source_px == icons.px {
            std::ptr::null_mut()
        } else {
            unsafe { CopyImage(icon as _, IMAGE_ICON, icons.px, icons.px, 0) as HICON }
        };
        let idx = unsafe {
            let idx = ImageList_ReplaceIcon(icons.list, -1, if scaled.is_null() { icon } else { scaled });
            if !scaled.is_null() { DestroyIcon(scaled); }
            DestroyIcon(icon);
            idx
        };
        if idx >= 0 { icons.indices.insert(system_index, idx); idx } else { I_IMAGENONE }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_icons_render_in_a_custom_size_list() {
        let controls = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES };
        unsafe { InitCommonControlsEx(&controls) };
        attach(std::ptr::null_mut(), LVSIL_NORMAL, 27);
        let idx = index(0);
        assert!(idx >= 0);
        ICONS.with_borrow(|icons| unsafe {
            let list = icons.as_ref().expect("custom image list").list;
            let (mut w, mut h) = (0, 0);
            assert_ne!(ImageList_GetIconSize(list, &mut w, &mut h), 0);
            assert_eq!((w, h), (27, 27));
            let icon = ImageList_GetIcon(list, idx, ILD_NORMAL as u32);
            assert!(!icon.is_null());
            DestroyIcon(icon);
        });
    }
}
