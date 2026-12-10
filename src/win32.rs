//! Everything cot asks of Windows: the frozen frame, the window list, the
//! clipboard, overlay windows that stay above the taskbar, and a way to
//! report errors when there is no console to print them to.

use std::error::Error;
use std::ffi::c_void;
use std::io;
use std::mem::{size_of, zeroed};
use std::ptr::{copy_nonoverlapping, null, null_mut};
use std::thread::sleep;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, RECT, S_OK, TRUE,
};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC, SRCCOPY,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::CF_DIB;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DrawIconEx, EnumWindows, GetClassNameW, GetCursorInfo, GetIconInfo,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible, MessageBoxW, SetForegroundWindow,
    SetWindowLongW, SetWindowPos, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, GWL_EXSTYLE, HWND_MESSAGE, HWND_TOPMOST,
    ICONINFO, MB_ICONERROR, MB_OK, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use crate::geometry::Rect;
use crate::image::Image;

/// A NUL-terminated UTF-16 string, as the `W` functions want.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Makes every coordinate Windows hands us physical pixels, so the frame
/// isn't captured at a lower resolution than the screen. GTK asks for the
/// same awareness when it starts; this only moves it earlier.
pub fn use_physical_pixels() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE) };
}

/// cot is a GUI program on Windows, so a keybind starts it without a console
/// window. Started from a terminal, it writes to that terminal instead.
/// Returns whether there is a terminal to write to.
pub fn attach_console() -> bool {
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 }
}

/// For errors that would otherwise go nowhere.
pub fn show_error(message: &str) {
    let (text, title) = (wide(message), wide("cot"));
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// The bounding box of every monitor, in physical pixels.
fn virtual_screen() -> Rect {
    unsafe {
        Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// Converts top-down BGRX rows, as `GetDIBits` writes them, to RGB.
fn bgrx_to_rgb(data: &[u8], width: u32, height: u32) -> Result<Image, String> {
    let expected = width as usize * height as usize * 4;
    if data.len() != expected {
        return Err(format!("expected {expected} bytes from Windows, got {}", data.len()));
    }
    let rgb = data.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
    Ok(Image { width, height, rgb })
}

/// Draws the cursor where it is, the way Windows draws it. `dc` holds an
/// image of `area`.
unsafe fn draw_cursor(dc: HDC, area: &Rect) {
    let mut info: CURSORINFO = zeroed();
    info.cbSize = size_of::<CURSORINFO>() as u32;
    if GetCursorInfo(&mut info) == 0 || info.flags & CURSOR_SHOWING == 0 || info.hCursor.is_null() {
        return;
    }
    let mut icon: ICONINFO = zeroed();
    if GetIconInfo(info.hCursor, &mut icon) == 0 {
        return;
    }
    // GetIconInfo hands over copies of the cursor's bitmaps, which we must free.
    for bitmap in [icon.hbmMask, icon.hbmColor] {
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
    }
    let x = info.ptScreenPos.x - icon.xHotspot as i32 - area.x;
    let y = info.ptScreenPos.y - icon.yHotspot as i32 - area.y;
    DrawIconEx(dc, x, y, info.hCursor, 0, 0, 0, null_mut(), DI_NORMAL);
}

/// Reads a bitmap that is not selected into any DC.
unsafe fn read_bitmap(dc: HDC, bitmap: HBITMAP, area: &Rect) -> Result<Image, String> {
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: area.w,
        // Negative means the first row is the top one.
        biHeight: -area.h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..zeroed()
    };
    let mut data = vec![0u8; area.w as usize * area.h as usize * 4];
    let rows = GetDIBits(dc, bitmap, 0, area.h as u32, data.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
    if rows != area.h {
        return Err(format!("could not read the screen: {}", io::Error::last_os_error()));
    }
    bgrx_to_rgb(&data, area.w as u32, area.h as u32)
}

/// Reads every monitor at once, before any window of ours exists.
pub fn capture(include_cursor: bool) -> Result<Image, Box<dyn Error>> {
    let area = virtual_screen();
    if area.w <= 0 || area.h <= 0 {
        return Err("Windows reports no screen to capture".into());
    }
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err(format!("could not read the screen: {}", io::Error::last_os_error()).into());
        }
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, area.w, area.h);
        let result = if memory.is_null() || bitmap.is_null() {
            Err(format!("could not allocate a {}x{} frame", area.w, area.h))
        } else {
            let previous = SelectObject(memory, bitmap);
            // CAPTUREBLT includes layered windows, such as menus and tooltips.
            let copied = BitBlt(memory, 0, 0, area.w, area.h, screen, area.x, area.y, SRCCOPY | CAPTUREBLT) != 0;
            if copied && include_cursor {
                draw_cursor(memory, &area);
            }
            SelectObject(memory, previous);
            if copied {
                read_bitmap(memory, bitmap, &area)
            } else {
                Err(format!("could not copy the screen: {}", io::Error::last_os_error()))
            }
        };
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !memory.is_null() {
            DeleteDC(memory);
        }
        ReleaseDC(null_mut(), screen);
        Ok(result?)
    }
}

#[derive(Clone, Debug)]
struct Client {
    rect: Rect,
    visible: bool,
    minimized: bool,
    /// Hidden by the system while still "visible", such as windows on other
    /// virtual desktops and suspended store apps.
    cloaked: bool,
    /// Clicks go through it, so it can't be what the user points at.
    click_through: bool,
    class: String,
}

/// The taskbars, and the desktop behind every window. A whole monitor is
/// already a Ctrl+click away.
const SHELL_CLASSES: [&str; 4] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Progman", "WorkerW"];

/// Picks what can be snapped to from a topmost-first list, and returns it in
/// the overlay's coordinates: `origin` is where the virtual screen's corner
/// lands there, and `scale` is physical pixels per overlay coordinate.
fn snappable(topmost_first: Vec<Client>, screen: &Rect, origin: (i32, i32), scale: f64) -> Vec<Rect> {
    let logical = |v: i32| (f64::from(v) / scale).round() as i32;
    topmost_first
        .into_iter()
        .filter(|c| c.visible && !c.minimized && !c.cloaked && !c.click_through)
        .filter(|c| !SHELL_CLASSES.contains(&c.class.as_str()))
        .filter(|c| c.rect.w > 0 && c.rect.h > 0)
        .map(|c| {
            let x = logical(c.rect.x - screen.x);
            let y = logical(c.rect.y - screen.y);
            Rect {
                x: origin.0 + x,
                y: origin.1 + y,
                w: logical(c.rect.right() - screen.x) - x,
                h: logical(c.rect.bottom() - screen.y) - y,
            }
        })
        .collect()
}

unsafe fn describe(window: HWND) -> Client {
    let mut cloaked: u32 = 0;
    let cloaked = DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4) == S_OK
        && cloaked != 0;
    // The window rect includes invisible resize borders; the frame bounds
    // are what is actually drawn.
    let mut bounds: RECT = zeroed();
    let found = DwmGetWindowAttribute(
        window,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        (&raw mut bounds).cast(),
        size_of::<RECT>() as u32,
    ) == S_OK;
    if !found {
        GetWindowRect(window, &mut bounds);
    }
    let mut class = [0u16; 64];
    let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
    Client {
        rect: Rect { x: bounds.left, y: bounds.top, w: bounds.right - bounds.left, h: bounds.bottom - bounds.top },
        visible: IsWindowVisible(window) != 0,
        minimized: IsIconic(window) != 0,
        cloaked,
        click_through: GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0,
        class: String::from_utf16_lossy(&class[..length]),
    }
}

unsafe extern "system" fn collect(window: HWND, clients: LPARAM) -> i32 {
    let clients = &mut *(clients as *mut Vec<Client>);
    clients.push(describe(window));
    TRUE
}

/// The windows on screen, topmost first, in the overlay's coordinates. GTK
/// puts the corner of the monitor layout at `origin`.
pub fn window_stack(scale: f64, origin: (i32, i32)) -> Result<Vec<Rect>, Box<dyn Error>> {
    let mut clients: Vec<Client> = Vec::new();
    // EnumWindows walks the top-level windows in z-order, topmost first.
    if unsafe { EnumWindows(Some(collect), (&raw mut clients) as LPARAM) } == 0 {
        return Err(format!("could not list windows: {}", io::Error::last_os_error()).into());
    }
    Ok(snappable(clients, &virtual_screen(), origin, scale))
}

/// Keeps an overlay out of the taskbar and Alt+Tab. Must come before the
/// window is shown, or the taskbar keeps its button.
pub fn hide_from_taskbar(window: *mut c_void) {
    unsafe {
        let style = GetWindowLongW(window, GWL_EXSTYLE) as u32;
        SetWindowLongW(window, GWL_EXSTYLE, ((style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW) as i32);
    }
}

/// Lifts a shown overlay above other always-on-top windows, the taskbar
/// among them, and optionally gives it the keyboard.
pub fn raise_overlay(window: *mut c_void, take_focus: bool) {
    unsafe {
        SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        if take_focus {
            SetForegroundWindow(window);
        }
    }
}

/// Lays out a 24-bit bottom-up DIB, the image format every Windows program
/// can paste.
fn dib_of(image: &Image) -> Vec<u8> {
    let (width, height) = (image.width as usize, image.height as usize);
    let stride = (width * 3).div_ceil(4) * 4;
    let mut dib = Vec::with_capacity(40 + stride * height);
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(width as i32).to_le_bytes());
    dib.extend_from_slice(&(height as i32).to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&24u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&((stride * height) as u32).to_le_bytes());
    dib.extend_from_slice(&[0; 16]); // resolution and palette: unused
    for row in image.rgb.chunks_exact(width * 3).rev() {
        let start = dib.len();
        dib.extend(row.as_chunks::<3>().0.iter().flat_map(|p| [p[2], p[1], p[0]]));
        dib.resize(start + stride, 0);
    }
    dib
}

/// Hands a copy of `bytes` to the clipboard, which then owns it.
unsafe fn put(format: u32, bytes: &[u8]) -> Result<(), String> {
    let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if memory.is_null() {
        return Err("out of memory for the clipboard".into());
    }
    let target = GlobalLock(memory);
    if target.is_null() {
        GlobalFree(memory);
        return Err("could not write to the clipboard".into());
    }
    copy_nonoverlapping(bytes.as_ptr(), target.cast::<u8>(), bytes.len());
    GlobalUnlock(memory);
    if SetClipboardData(format, memory).is_null() {
        GlobalFree(memory);
        return Err(format!("could not write to the clipboard: {}", io::Error::last_os_error()));
    }
    Ok(())
}

/// Another program may hold the clipboard for a moment, so this retries.
unsafe fn open_clipboard(owner: HWND) -> Result<(), String> {
    for _ in 0..20 {
        if OpenClipboard(owner) != 0 {
            return Ok(());
        }
        sleep(Duration::from_millis(25));
    }
    Err(format!("the clipboard is in use by another program: {}", io::Error::last_os_error()))
}

/// Offers the image both as PNG, which keeps it exact, and as a DIB, which
/// every program understands. Windows keeps both after cot exits.
pub fn copy_to_clipboard(png: &[u8], image: &Image) -> Result<(), Box<dyn Error>> {
    let dib = dib_of(image);
    let class = wide("STATIC");
    let png_format = wide("PNG");
    unsafe {
        // Clipboard data needs an owner window, and this one is never shown.
        let owner = CreateWindowExW(
            0,
            class.as_ptr(),
            null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            null(),
        );
        if owner.is_null() {
            return Err(format!("could not reach the clipboard: {}", io::Error::last_os_error()).into());
        }
        let result = open_clipboard(owner).and_then(|()| {
            let written = if EmptyClipboard() == 0 {
                Err(format!("could not clear the clipboard: {}", io::Error::last_os_error()))
            } else {
                put(RegisterClipboardFormatW(png_format.as_ptr()), png).and_then(|()| put(u32::from(CF_DIB), &dib))
            };
            CloseClipboard();
            written
        });
        DestroyWindow(owner);
        Ok(result?)
    }
}

/// Held for the life of the process, so that a second press of the keybind
/// doesn't capture the first run's overlay.
pub struct InstanceLock(HANDLE);

impl Drop for InstanceLock {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// `None` if cot is already running in this session.
pub fn acquire_instance_lock() -> io::Result<Option<InstanceLock>> {
    let name = wide("Local\\cot");
    unsafe {
        let handle = CreateMutexW(null(), 0, name.as_ptr());
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            return Ok(None);
        }
        Ok(Some(InstanceLock(handle)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(x: i32) -> Client {
        Client {
            rect: Rect { x, y: 0, w: 100, h: 100 },
            visible: true,
            minimized: false,
            cloaked: false,
            click_through: false,
            class: "Notepad".into(),
        }
    }

    const SCREEN: Rect = Rect { x: 0, y: 0, w: 1920, h: 1080 };

    #[test]
    fn converts_bgrx_to_rgb() {
        let image = bgrx_to_rgb(&[3, 2, 1, 0, 30, 20, 10, 0], 2, 1).unwrap();
        assert_eq!(image.rgb, [1, 2, 3, 10, 20, 30]);
    }

    #[test]
    fn refuses_a_short_frame() {
        assert!(bgrx_to_rgb(&[0; 7], 2, 1).is_err());
    }

    #[test]
    fn keeps_the_stacking_order() {
        let xs: Vec<i32> = snappable(vec![client(2), client(1)], &SCREEN, (0, 0), 1.0).iter().map(|r| r.x).collect();
        assert_eq!(xs, [2, 1]);
    }

    #[test]
    fn leaves_out_what_cannot_be_seen_or_clicked() {
        let windows = vec![
            Client { visible: false, ..client(1) },
            Client { minimized: true, ..client(2) },
            Client { cloaked: true, ..client(3) },
            Client { click_through: true, ..client(4) },
            Client { class: "Shell_TrayWnd".into(), ..client(5) },
            Client { rect: Rect { x: 6, y: 0, w: 0, h: 10 }, ..client(6) },
            client(7),
        ];
        assert_eq!(snappable(windows, &SCREEN, (0, 0), 1.0), [Rect { x: 7, y: 0, w: 100, h: 100 }]);
    }

    #[test]
    fn maps_physical_pixels_to_the_overlay() {
        // A monitor left of the primary one puts the virtual screen at -1920.
        let screen = Rect { x: -1920, y: 0, w: 3840, h: 1080 };
        let window = Client { rect: Rect { x: -1720, y: 40, w: 300, h: 100 }, ..client(0) };
        assert_eq!(snappable(vec![window], &screen, (0, 0), 2.0), [Rect { x: 100, y: 20, w: 150, h: 50 }]);
    }

    #[test]
    fn a_dib_is_bottom_up_bgr_with_padded_rows() {
        let image = Image { width: 1, height: 2, rgb: vec![1, 2, 3, 4, 5, 6] };
        let dib = dib_of(&image);
        assert_eq!(dib.len(), 40 + 2 * 4);
        assert_eq!(&dib[40..], [6, 5, 4, 0, 3, 2, 1, 0]);
    }
}
