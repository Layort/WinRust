//! Rasterize text and font icons for the bar's transparent surface. Use grayscale coverage:
//! colored ClearType fringes cannot be composited onto an unknown background.
use std::{cell::RefCell, collections::HashMap, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::{
        Gdi::{DT_CENTER, DT_RIGHT, GetCurrentObject, HDC, OBJ_FONT},
        GdiPlus::*,
    },
};

#[derive(Default)]
struct TextResources {
    fonts: HashMap<usize, *mut GpFont>,
    format: *mut GpStringFormat,
    brush: *mut GpSolidFill,
}

impl TextResources {
    fn clear_fonts(&mut self) {
        for (_, font) in self.fonts.drain() { unsafe { GdipDeleteFont(font); } }
    }
}

impl Drop for TextResources {
    fn drop(&mut self) {
        self.clear_fonts();
        unsafe {
            if !self.format.is_null() { GdipDeleteStringFormat(self.format); }
            if !self.brush.is_null() { GdipDeleteBrush(self.brush.cast()); }
        }
    }
}

thread_local! { static RESOURCES: RefCell<TextResources> = RefCell::new(TextResources::default()); }

// Font handles may be reused after bar_fonts replaces its GDI fonts.
pub(super) fn clear_fonts() {
    RESOURCES.with_borrow_mut(TextResources::clear_fonts);
}

pub(super) unsafe fn draw(dc: HDC, label: &[u16], rc: RECT, color: u32, flags: u32) -> bool {
    if rc.right <= rc.left || rc.bottom <= rc.top { return true; }
    RESOURCES.with_borrow_mut(|res| {
        let key = GetCurrentObject(dc, OBJ_FONT as u32) as usize;
        let font = if let Some(&font) = res.fonts.get(&key) { font } else {
            let mut font = null_mut();
            if GdipCreateFontFromDC(dc, &mut font) != 0 { return false; }
            res.fonts.insert(key, font);
            font
        };
        if res.format.is_null() {
            if GdipCreateStringFormat(StringFormatFlagsNoWrap, 0, &mut res.format) != 0 { return false; }
            GdipSetStringFormatLineAlign(res.format, StringAlignmentCenter);
            GdipSetStringFormatTrimming(res.format, StringTrimmingEllipsisCharacter);
        }
        if res.brush.is_null() && GdipCreateSolidFill(0, &mut res.brush) != 0 { return false; }
        let align = if flags & DT_CENTER != 0 { StringAlignmentCenter }
            else if flags & DT_RIGHT != 0 { StringAlignmentFar } else { StringAlignmentNear };
        GdipSetStringFormatAlign(res.format, align);
        let argb = 0xff00_0000 | (color & 255) << 16 | (color & 0xff00) | (color >> 16 & 255);
        GdipSetSolidFillColor(res.brush, argb);

        let mut graphics = null_mut();
        if GdipCreateFromHDC(dc, &mut graphics) != 0 { return false; }
        GdipSetPageUnit(graphics, UnitPixel);
        GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);
        let bounds = RectF {
            X: rc.left as f32, Y: rc.top as f32,
            Width: (rc.right - rc.left) as f32, Height: (rc.bottom - rc.top) as f32,
        };
        let ok = GdipDrawString(graphics, label.as_ptr(), -1, font, &bounds, res.format, res.brush.cast()) == 0;
        GdipDeleteGraphics(graphics);
        ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::zeroed;
    use windows_sys::Win32::Graphics::Gdi::*;

    #[test]
    fn small_text_has_gray_edges_for_translucent_composition() {
        unsafe {
            let mut input: GdiplusStartupInput = zeroed();
            input.GdiplusVersion = 1;
            let mut gdip = 0;
            assert_eq!(GdiplusStartup(&mut gdip, &input, null_mut()), 0);
            let dc = CreateCompatibleDC(null_mut());
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = 80;
            info.bmiHeader.biHeight = -24;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bmp.is_null());
            let original = SelectObject(dc, bmp);
            let font = CreateFontW(-12, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, crate::wide("Segoe UI").as_ptr());
            assert!(!font.is_null());
            let previous = SelectObject(dc, font);
            PatBlt(dc, 0, 0, 80, 24, BLACKNESS);
            assert!(draw(dc, &crate::wide("12:45"), RECT { left: 0, top: 0, right: 80, bottom: 24 }, 0xff_ffff, DT_CENTER));
            GdiFlush();
            let mut edge = false;
            for y in 0..24 {
                for x in 0..80 {
                    let color = GetPixel(dc, x, y);
                    let gray = color & 255;
                    assert_eq!(color, gray * 0x01_01_01);
                    edge |= gray != 0 && gray != 255;
                }
            }
            assert!(edge);
            SelectObject(dc, previous);
            DeleteObject(font);
            SelectObject(dc, original);
            DeleteObject(bmp);
            DeleteDC(dc);
            RESOURCES.set(TextResources::default());
            GdiplusShutdown(gdip);
        }
    }
}
