//! Exact-size Windows icons stay native; resize other fixed-size taskbar icons once.
use std::{cell::RefCell, collections::HashMap, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{
        CreateIconIndirect, DI_NORMAL, DestroyIcon, DrawIconEx, GetIconInfo, HICON, ICONINFO,
    },
};

struct Handle(HICON);

impl Handle {
    fn new(icon: HICON) -> Option<Self> { (!icon.is_null()).then_some(Self(icon)) }
    fn get(&self) -> HICON { self.0 }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() { unsafe { DestroyIcon(self.get()); } }
    }
}

const CACHE_CAPACITY: usize = 256;
thread_local! {
    static SCALED: RefCell<HashMap<(HICON, i32), Option<Handle>>> = RefCell::new(HashMap::new());
}

/// Call before an owned icon is replaced; old cache keys must not outlive reused handles.
pub(super) fn forget(icon: HICON) {
    SCALED.with_borrow_mut(|cache| cache.retain(|&(raw, _), _| raw != icon));
}

pub(super) unsafe fn destroy(icon: HICON) {
    forget(icon);
    DestroyIcon(icon);
}

pub(super) unsafe fn draw(dc: HDC, x: i32, y: i32, icon: HICON, px: i32) {
    DrawIconEx(dc, x, y, at_size(icon, px), px, px, 0, null_mut(), DI_NORMAL);
}

unsafe fn at_size(icon: HICON, px: i32) -> HICON {
    if icon.is_null() || px <= 0 { return icon; }
    SCALED.with_borrow_mut(|cache| {
        let key = (icon, px);
        if let Some(entry) = cache.get(&key) {
            return entry.as_ref().map_or(icon, Handle::get);
        }
        if cache.len() >= CACHE_CAPACITY { cache.clear(); }
        let resized = dimensions(icon).and_then(|(w, h)| {
            if (w, h) == (px, px) { return None; }
            let pixels = read_pixels(icon, w, h)?;
            create_icon(&resize(&pixels, w as usize, h as usize, px as usize), px)
        });
        let result = resized.as_ref().map_or(icon, Handle::get);
        cache.insert(key, resized);
        result
    })
}

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    len: usize,
}

impl Dib {
    unsafe fn new(w: i32, h: i32) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h,
                biPlanes: 1, biBitCount: 32, ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() { return None; }
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bmp);
        Some(Self { dc, bmp, old, bits: bits.cast(), len: (w * h) as usize })
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.len) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

unsafe fn dimensions(icon: HICON) -> Option<(i32, i32)> {
    let mut info = ICONINFO::default();
    if GetIconInfo(icon, &mut info) == 0 { return None; }
    let color = !info.hbmColor.is_null();
    let mut bm = BITMAP::default();
    let read = GetObjectW(
        if color { info.hbmColor } else { info.hbmMask },
        size_of::<BITMAP>() as i32,
        (&mut bm as *mut BITMAP).cast(),
    ) != 0;
    DeleteObject(info.hbmColor);
    DeleteObject(info.hbmMask);
    // A monochrome icon stores AND and XOR masks above one another in a single bitmap.
    let (w, h) = (bm.bmWidth, bm.bmHeight / if color { 1 } else { 2 });
    (read && w > 0 && h > 0 && w <= 512 && h <= 512).then_some((w, h))
}

// Drawing over both mattes recovers premultiplied color and alpha through Windows' own icon
// renderer, including ordinary mask icons. A legacy XOR pixel that inverts the background
// can't be represented by alpha, so that icon continues to use the native drawing path.
unsafe fn read_pixels(icon: HICON, w: i32, h: i32) -> Option<Vec<u32>> {
    let mut dib = Dib::new(w, h)?;
    let draw = |dib: &mut Dib, matte| {
        dib.pixels().fill(matte);
        let ok = DrawIconEx(dib.dc, 0, 0, icon, w, h, 0, null_mut(), DI_NORMAL) != 0;
        GdiFlush();
        ok
    };
    if !draw(&mut dib, 0) { return None; }
    let mut black = dib.pixels().to_vec();
    if !draw(&mut dib, 0x00ffffff) { return None; }
    for (b, &white) in black.iter_mut().zip(dib.pixels().iter()) {
        let rgb = b.to_le_bytes();
        let white = white.to_le_bytes();
        let [db, dg, dr] = [0, 1, 2].map(|i| i16::from(white[i]) - i16::from(rgb[i]));
        let min = db.min(dg).min(dr);
        let max = db.max(dg).max(dr);
        if min < 0 || max - min > 1 { return None; }
        let a = (255 - min) as u8;
        *b = u32::from_le_bytes([rgb[0].min(a), rgb[1].min(a), rgb[2].min(a), a]);
    }
    Some(black)
}

/// Area coverage when shrinking, linear interpolation when enlarging.
fn weights(src: usize, dst: usize) -> Vec<Vec<(usize, f32)>> {
    let ratio = src as f32 / dst as f32;
    (0..dst).map(|i| {
        if src <= dst {
            let x = ((i as f32 + 0.5) * ratio - 0.5).clamp(0.0, (src - 1) as f32);
            let j = x.floor() as usize;
            let f = x.fract();
            vec![(j, 1.0 - f), ((j + 1).min(src - 1), f)]
        } else {
            let (l, r) = (i as f32 * ratio, (i + 1) as f32 * ratio);
            (l.floor() as usize..(r.ceil() as usize).min(src)).map(|j| {
                (j, (r.min(j as f32 + 1.0) - l.max(j as f32)) / ratio)
            }).collect()
        }
    }).collect()
}

fn resize(pixels: &[u32], w: usize, h: usize, px: usize) -> Vec<u32> {
    let (xs, ys) = (weights(w, px), weights(h, px));
    let mut out = Vec::with_capacity(px * px);
    for row in &ys {
        for col in &xs {
            let mut sums = [0.0; 4];
            for &(y, wy) in row {
                for &(x, wx) in col {
                    for (sum, c) in sums.iter_mut().zip(pixels[y * w + x].to_le_bytes()) {
                        *sum += f32::from(c) * wx * wy;
                    }
                }
            }
            out.push(u32::from_le_bytes(sums.map(|c| c.round() as u8)));
        }
    }
    out
}

unsafe fn create_icon(pixels: &[u32], px: i32) -> Option<Handle> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: px,
            biHeight: -px,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = null_mut();
    let color = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if color.is_null() { return None; }
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
    let n = px as usize;
    let stride = n.div_ceil(16) * 2; // monochrome CreateBitmap rows are WORD aligned
    let mut and = vec![0u8; stride * n];
    for (i, &c) in pixels.iter().enumerate() {
        if c >> 24 == 0 {
            let (x, y) = (i % n, i / n);
            and[y * stride + x / 8] |= 0x80 >> (x % 8);
        }
    }
    let mask = CreateBitmap(px, px, 1, 1, and.as_ptr().cast());
    let icon = if mask.is_null() { None } else {
        Handle::new(CreateIconIndirect(&ICONINFO { fIcon: 1, hbmMask: mask, hbmColor: color, ..Default::default() }))
    };
    DeleteObject(mask);
    DeleteObject(color);
    icon
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache_contains(icon: HICON, size: i32) -> bool {
        SCALED.with_borrow(|c| c.contains_key(&(icon, size)))
    }

    #[test]
    fn resizes_premultiplied_pixels_without_darkening_the_edge() {
        // One opaque red pixel beside transparency. Both color and coverage must move together.
        let source = [0xffff0000, 0];
        assert_eq!(resize(&source, 2, 1, 1), [0x80800000]);
        assert_eq!(&resize(&source, 2, 1, 4)[..4], &[0xffff0000, 0xbfbf0000, 0x40400000, 0]);
    }

    unsafe fn monochrome_icon(inverts: bool) -> Handle {
        let mut bits = [0u8; 32]; // WORD-aligned rows; 8 AND rows followed by 8 XOR rows
        for y in 0..8 {
            bits[2 * y] = 0x3f; // black, white, then the transparent pixels
            bits[16 + 2 * y] = if inverts { 0x60 } else { 0x40 };
        }
        let mask = CreateBitmap(8, 16, 1, 1, bits.as_ptr().cast());
        let raw = CreateIconIndirect(&ICONINFO { fIcon: 1, hbmMask: mask, ..Default::default() });
        DeleteObject(mask);
        Handle::new(raw).unwrap()
    }

    #[test]
    fn exact_sizes_stay_native_and_mask_icons_keep_their_semantics() {
        unsafe {
            let icon = monochrome_icon(false);
            assert_eq!(at_size(icon.get(), 8), icon.get());
            assert_eq!(&read_pixels(icon.get(), 8, 8).unwrap()[..4], &[0xff000000, 0xffffffff, 0, 0]);
            let scaled = at_size(icon.get(), 12);
            assert_ne!(scaled, icon.get());
            assert_eq!(dimensions(scaled), Some((12, 12)));
            assert_eq!(at_size(icon.get(), 12), scaled);
            assert_eq!(read_pixels(scaled, 12, 12).unwrap()[11], 0);
            let invert = monochrome_icon(true);
            assert_eq!(at_size(invert.get(), 12), invert.get());
            forget(icon.get());
            assert!(!cache_contains(icon.get(), 12));
            forget(invert.get());
        }
    }
}
