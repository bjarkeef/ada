//! The frame Windows draws around Ada. It stays Windows' own, so snapping, resizing and the window menu keep working.

use tauri::{Theme, WebviewWindow, window::Color};
use windows::Win32::{
    Foundation::{COLORREF, HWND, LPARAM, WPARAM},
    Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute},
    UI::Controls::{SetWindowThemeAttribute, WTA_NONCLIENT, WTA_OPTIONS, WTNCA_NODRAWCAPTION, WTNCA_NODRAWICON},
    UI::WindowsAndMessaging::{CreateIcon, ICON_SMALL, SendMessageW, WM_SETICON},
};

/// Windows 10 has no colours for the frame and refuses them. It then only follows dark and light.
pub fn color(window: &WebviewWindow, dark: Option<bool>, canvas: Color, edge: Color) {
    let _ = window.set_theme(dark.map(|dark| if dark { Theme::Dark } else { Theme::Light }));
    let Ok(hwnd) = window.hwnd() else { return };
    set(hwnd, DWMWA_CAPTION_COLOR, canvas);
    set(hwnd, DWMWA_BORDER_COLOR, edge);
}

/// Leaves out the name and icon, which the screen below shows already. The taskbar keeps both. Call it once.
pub fn hide_title(window: &WebviewWindow) {
    let Ok(hwnd) = window.hwnd() else { return };
    let hidden = WTNCA_NODRAWCAPTION | WTNCA_NODRAWICON;
    let options = WTA_OPTIONS {
        dwFlags: hidden,
        dwMask: hidden,
    };
    // SAFETY: the pointer and size describe `options`, which outlives the call.
    let _ = unsafe {
        SetWindowThemeAttribute(
            hwnd,
            WTA_NONCLIENT,
            (&raw const options).cast(),
            size_of_val(&options) as u32,
        )
    };
    // Windows 11 draws the icon anyway, so the small one becomes a single clear pixel. The taskbar uses the large one.
    // SAFETY: a mask one pixel wide takes two bytes, and the icon is kept for as long as the window.
    unsafe {
        if let Ok(clear) = CreateIcon(None, 1, 1, 1, 1, [0xff, 0xff].as_ptr(), [0, 0].as_ptr()) {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(clear.0 as isize)),
            );
        }
    }
}

fn set(hwnd: HWND, what: DWMWINDOWATTRIBUTE, Color(r, g, b, _): Color) {
    let color = COLORREF(u32::from_le_bytes([r, g, b, 0]));
    // SAFETY: the pointer and size describe `color`, which outlives the call.
    let _ = unsafe { DwmSetWindowAttribute(hwnd, what, (&raw const color).cast(), size_of_val(&color) as u32) };
}
