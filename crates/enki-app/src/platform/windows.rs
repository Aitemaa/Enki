//! Native Win32 client: per-monitor DPI, themed title bar, DIB frames, and a sleeping message loop.

use std::cell::RefCell;
use std::ffi::OsString;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use enki_codec::config::Config;
use enki_core::theme::{Palette, ThemeMode};
use enki_core::{APP_NAME, APP_SHORT_NAME};
use enki_ui::input::{Key, Modifiers, MouseButton};
use enki_ui::jobs::{Done, Outbox};
use enki_ui::render::UiRenderer;
use enki_ui::state::{CursorKind, DarkroomState, Dialog, DialogKind, DialogSpec, HostAction};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, DIB_RGB_COLORS, EndPaint, InvalidateRect,
    PAINTSTRUCT, SetDIBitsToDevice,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    ToUnicode, TrackMouseEvent, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LCONTROL,
    VK_LEFT, VK_LMENU, VK_MENU, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::{
    BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, DragAcceptFiles, DragFinish,
    DragQueryFileW, HDROP, SHBrowseForFolderW, SHGetPathFromIDListW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW,
    HTCLIENT, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, KillTimer, LoadCursorW, LoadIconW, MINMAXINFO, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, SPI_GETWORKAREA, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    SystemParametersInfoW, TranslateMessage, WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ENDSESSION, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE,
    WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

use crate::theme::detect_theme_mode;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_CAPTION_COLOR: u32 = 35;
const DWMWA_TEXT_COLOR: u32 = 36;

const DEFAULT_SIZE: (i32, i32) = (1360, 840);
const MIN_SIZE: (i32, i32) = (760, 500);
const WM_WAKE: u32 = WM_APP + 1;
const TIMER: usize = 1;
/// Resource id of the icon embedded by `build.rs`.
const ICON_ID: usize = 1;

struct WinApp {
    state: DarkroomState,
    renderer: UiRenderer,
    bgra: Vec<u8>,
    title: String,
    cursor: CursorKind,
    tracking_leave: bool,
    /// First half of a character typed as two UTF-16 units.
    high_surrogate: Option<u16>,
}

/// Work done after the app is released, because these calls send messages back to the window.
#[derive(Default)]
struct After {
    title: Option<String>,
    theme: Option<ThemeMode>,
    capture: Option<bool>,
    bounds: Option<RECT>,
    close: bool,
}

pub fn run_gui(paths: &[PathBuf]) -> Result<(), String> {
    // SAFETY: plain calls made before any window exists.
    let hinstance = unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        GetModuleHandleW(null())
    };
    let class_name = to_wide("EnkiMainWindowClass");
    // SAFETY: `class_name` outlives registration, and a missing icon is only a null handle.
    let registered = unsafe {
        let icon = LoadIconW(hinstance, ICON_ID as *const u16);
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class_name.as_ptr(),
            ..zeroed()
        })
    };
    if registered == 0 {
        return Err("Windows refused to register the window class".to_string());
    }

    let title = to_wide(APP_NAME);
    // SAFETY: the class is registered and both strings are NUL-terminated.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            DEFAULT_SIZE.0,
            DEFAULT_SIZE.1,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        )
    };
    if hwnd.is_null() {
        return Err("Windows refused to create the window".to_string());
    }

    let theme = detect_theme_mode();
    let mut state = DarkroomState::with_config(theme, Config::load());
    let target = hwnd as isize;
    state.jobs.set_waker(Arc::new(move || {
        // SAFETY: posting to a window that has closed fails without side effects.
        unsafe { PostMessageW(target as HWND, WM_WAKE, 0, 0) };
    }));
    if !paths.is_empty() {
        state.open_or_report(paths);
    }

    let app = Box::new(RefCell::new(WinApp {
        state,
        renderer: UiRenderer::new(),
        bgra: Vec::new(),
        title: APP_NAME.to_string(),
        cursor: CursorKind::Default,
        tracking_leave: false,
        high_surrogate: None,
    }));

    apply_dwm_theme(hwnd, theme);
    // SAFETY: `app` is boxed and outlives the message loop, which ends once the window is gone.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&raw const *app) as isize);
        DragAcceptFiles(hwnd, 1);
        fit_to_monitor(hwnd);
        ShowWindow(hwnd, SW_SHOW);
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    app.borrow_mut().state.request_quit();
    Ok(())
}

/// Scales the first window size to the monitor's DPI without outgrowing the desktop.
fn fit_to_monitor(hwnd: HWND) {
    let dpi = dpi_of(hwnd) as i32;
    let mut work = RECT {
        left: 0,
        top: 0,
        right: i32::MAX,
        bottom: i32::MAX,
    };
    // SAFETY: `work` is a valid RECT for SPI_GETWORKAREA, and `hwnd` is alive.
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work).cast(), 0);
        let w = (DEFAULT_SIZE.0 * dpi / 96).min(work.right.saturating_sub(work.left));
        let h = (DEFAULT_SIZE.1 * dpi / 96).min(work.bottom.saturating_sub(work.top));
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, null_mut(), 0, 0, w, h, flags);
    }
}

fn dpi_of(hwnd: HWND) -> u32 {
    // SAFETY: returns 0 for an invalid window.
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 96,
        d => d,
    }
}

fn scale_of(hwnd: HWND) -> f32 {
    (dpi_of(hwnd) as f32 / 96.0).clamp(0.5, 4.0)
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: holds null or the pointer `run_gui` stored, which stays valid until the loop ends.
    let app =
        unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<WinApp>).as_ref() };
    let mut after = After::default();
    // Windows can call back in the middle of a handler; those nested messages take the defaults.
    let handled = match app.map(RefCell::try_borrow_mut) {
        Some(Ok(mut app)) => {
            let handled = app.handle(hwnd, msg, wp, lp, &mut after);
            app.settle(hwnd, &mut after);
            handled
        }
        _ => None,
    };
    after.run(hwnd);
    // SAFETY: forwards the message Windows delivered.
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

impl After {
    fn run(self, hwnd: HWND) {
        // SAFETY: `hwnd` is the window receiving messages on this thread.
        unsafe {
            match self.capture {
                Some(true) => _ = SetCapture(hwnd),
                Some(false) => _ = ReleaseCapture(),
                None => {}
            }
            if let Some(t) = self.title {
                SetWindowTextW(hwnd, to_wide(&t).as_ptr());
            }
            if let Some(r) = self.bounds {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                SetWindowPos(hwnd, null_mut(), r.left, r.top, w, h, flags);
            }
        }
        if let Some(theme) = self.theme {
            apply_dwm_theme(hwnd, theme);
        }
        if self.close {
            // SAFETY: ends the window on its own thread; WM_DESTROY then stops the loop.
            unsafe { DestroyWindow(hwnd) };
        }
    }
}

impl WinApp {
    /// Handles one message; `None` leaves it to Windows.
    fn handle(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        after: &mut After,
    ) -> Option<LRESULT> {
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => self.paint(hwnd),
            WM_SIZE => invalidate(hwnd),
            WM_DPICHANGED => {
                // SAFETY: `lp` points to the suggested window RECT for the new DPI.
                after.bounds = Some(unsafe { *(lp as *const RECT) });
                invalidate(hwnd);
            }
            WM_GETMINMAXINFO => {
                let dpi = dpi_of(hwnd) as i32;
                // SAFETY: `lp` points to a MINMAXINFO that Windows reads back.
                let info = unsafe { &mut *(lp as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT {
                    x: MIN_SIZE.0 * dpi / 96,
                    y: MIN_SIZE.1 * dpi / 96,
                };
            }
            WM_SETTINGCHANGE => {
                let next = detect_theme_mode();
                if self.state.theme != next {
                    self.state.theme = next;
                    after.theme = Some(next);
                    invalidate(hwnd);
                }
                return None;
            }

            WM_WAKE => {
                if self.state.on_wake() {
                    invalidate(hwnd);
                }
            }
            WM_TIMER => {
                if self.state.tick(Instant::now()) {
                    invalidate(hwnd);
                }
            }

            WM_MOUSEMOVE => {
                self.pointer_to(hwnd, lp, after);
                self.track_leave(hwnd);
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                let action = self.state.on_pointer_leave();
                self.apply(hwnd, action, after);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => self.press(hwnd, MouseButton::Left, lp, after),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => self.press(hwnd, MouseButton::Middle, lp, after),
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => self.press(hwnd, MouseButton::Right, lp, after),
            WM_LBUTTONUP | WM_MBUTTONUP => {
                self.pointer_to(hwnd, lp, after);
                let action = self.state.on_pointer_up();
                self.apply(hwnd, action, after);
                after.capture = Some(false);
            }
            WM_CAPTURECHANGED => {
                let action = self.state.on_pointer_up();
                self.apply(hwnd, action, after);
            }
            WM_MOUSEWHEEL => {
                let action = self.state.on_scroll(0.0, -wheel_notches(wp));
                self.apply(hwnd, action, after);
            }
            WM_MOUSEHWHEEL => {
                let action = self.state.on_scroll(wheel_notches(wp), 0.0);
                self.apply(hwnd, action, after);
            }
            WM_SETCURSOR if (lp & 0xFFFF) as u32 == HTCLIENT => {
                self.cursor = self.state.cursor();
                show_cursor(self.cursor);
                return Some(1);
            }

            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let repeat = lp & (1 << 30) != 0;
                let mods = modifiers();
                let action = match key_of(wp as u16, lp, mods) {
                    Some(key) if msg == WM_KEYDOWN => self.state.on_key_down(key, mods, repeat),
                    _ => self.state.set_modifiers(mods),
                };
                self.apply(hwnd, action, after);
                // Alt alone would open the hidden system menu; Alt+F4 and Alt+Space still work.
                if msg == WM_SYSKEYDOWN && wp as u16 != VK_MENU {
                    return None;
                }
            }
            WM_KEYUP | WM_SYSKEYUP => {
                let mods = modifiers();
                let action = match key_of(wp as u16, lp, mods) {
                    Some(key) => self.state.on_key_up(key),
                    None => self.state.set_modifiers(mods),
                };
                self.apply(hwnd, action, after);
                if msg == WM_SYSKEYUP && wp as u16 != VK_MENU {
                    return None;
                }
            }
            WM_CHAR => {
                if let Some(c) = self.typed(wp as u16) {
                    let action = self.state.on_text(c.encode_utf8(&mut [0; 4]));
                    self.apply(hwnd, action, after);
                }
            }
            WM_SETFOCUS => {
                if self.state.sync_from_disk() {
                    invalidate(hwnd);
                }
            }
            WM_KILLFOCUS => {
                self.state.on_focus_lost();
                invalidate(hwnd);
            }

            WM_DROPFILES => {
                let paths = dropped_paths(wp as HDROP);
                self.state.accept_dropped(&paths);
                invalidate(hwnd);
            }
            WM_CLOSE => {
                let action = self.state.request_quit();
                self.apply(hwnd, action, after);
            }
            WM_ENDSESSION => {
                self.state.finish_drag();
                self.state.flush_save();
            }
            // SAFETY: plain call that ends this thread's message loop.
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            _ => return None,
        }
        Some(0)
    }

    fn apply(&mut self, hwnd: HWND, action: HostAction, after: &mut After) {
        match action {
            HostAction::None => {}
            HostAction::Redraw => invalidate(hwnd),
            HostAction::Quit => after.close = true,
            HostAction::Dialog(d) => {
                let spec = self.state.dialog_spec(d);
                show_dialog(hwnd, d, spec, self.state.jobs.outbox());
                invalidate(hwnd);
            }
        }
    }

    /// Brings the title, cursor, and wake-up timer in line with the state.
    fn settle(&mut self, hwnd: HWND, after: &mut After) {
        let title = self.state.window_title();
        if title != self.title {
            after.title = Some(title.clone());
            self.title = title;
        }
        let cursor = self.state.cursor();
        if cursor != self.cursor && self.tracking_leave {
            self.cursor = cursor;
            show_cursor(cursor);
        }
        // SAFETY: the timer belongs to this window; setting it again replaces the old one.
        unsafe {
            match self.state.next_deadline() {
                Some(t) => {
                    let wait = t.saturating_duration_since(Instant::now());
                    let ms = (wait + Duration::from_millis(1)).as_millis();
                    SetTimer(hwnd, TIMER, ms.min(60_000) as u32, None);
                }
                None => _ = KillTimer(hwnd, TIMER),
            }
        }
    }

    fn pointer_to(&mut self, hwnd: HWND, lp: LPARAM, after: &mut After) {
        let s = scale_of(hwnd);
        let x = (lp & 0xFFFF) as i16 as f32 / s;
        let y = ((lp >> 16) & 0xFFFF) as i16 as f32 / s;
        let action = self.state.on_pointer_move(x, y);
        self.apply(hwnd, action, after);
    }

    fn press(&mut self, hwnd: HWND, button: MouseButton, lp: LPARAM, after: &mut After) {
        self.state.set_modifiers(modifiers());
        self.pointer_to(hwnd, lp, after);
        let action = self.state.on_pointer_down(button);
        self.apply(hwnd, action, after);
        if self.state.drag.is_some() {
            after.capture = Some(true);
        }
    }

    fn track_leave(&mut self, hwnd: HWND) {
        if self.tracking_leave {
            return;
        }
        let mut request = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: `request` is fully initialized and only read during the call.
        self.tracking_leave = unsafe { TrackMouseEvent(&mut request) } != 0;
    }

    /// Joins the UTF-16 units of `WM_CHAR` into characters.
    fn typed(&mut self, unit: u16) -> Option<char> {
        if (0xD800..0xDC00).contains(&unit) {
            self.high_surrogate = Some(unit);
            return None;
        }
        let high = self.high_surrogate.take();
        let units = high.into_iter().chain([unit]);
        char::decode_utf16(units).last()?.ok()
    }

    fn paint(&mut self, hwnd: HWND) {
        // SAFETY: BeginPaint and EndPaint pair up, and `bgra` holds exactly `w * h` BGRA pixels.
        unsafe {
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = ((rc.right - rc.left) as u32, (rc.bottom - rc.top) as u32);
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if w > 0 && h > 0 {
                self.bgra.resize(w as usize * h as usize * 4, 0);
                let s = scale_of(hwnd);
                self.renderer
                    .render_into_bgra8(&mut self.bgra, w, h, s, &mut self.state);
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    // Negative height means the first row is the top one.
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..zeroed()
                };
                let bits = self.bgra.as_ptr().cast();
                SetDIBitsToDevice(hdc, 0, 0, w, h, 0, 0, 0, h, bits, &info, DIB_RGB_COLORS);
            }
            EndPaint(hwnd, &ps);
        }
    }
}

fn wheel_notches(wp: WPARAM) -> f32 {
    ((wp >> 16) & 0xFFFF) as i16 as f32 / 120.0
}

fn show_cursor(kind: CursorKind) {
    let shape = match kind {
        CursorKind::Hidden => {
            // SAFETY: a null cursor hides the pointer.
            unsafe { SetCursor(null_mut()) };
            return;
        }
        CursorKind::Default => IDC_ARROW,
        CursorKind::Pointer => IDC_HAND,
        CursorKind::Crosshair => IDC_CROSS,
        CursorKind::Grab | CursorKind::Grabbing => IDC_SIZEALL,
        CursorKind::ResizeH => IDC_SIZEWE,
        CursorKind::ResizeV => IDC_SIZENS,
        CursorKind::ResizeNwSe => IDC_SIZENWSE,
        CursorKind::ResizeNeSw => IDC_SIZENESW,
        CursorKind::Text => IDC_IBEAM,
    };
    // SAFETY: system cursors are shared and never freed.
    unsafe { SetCursor(LoadCursorW(null_mut(), shape)) };
}

fn invalidate(hwnd: HWND) {
    // SAFETY: marks the whole client area for the next WM_PAINT.
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn from_wide(buf: &[u16]) -> PathBuf {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    PathBuf::from(OsString::from_wide(&buf[..len]))
}

// --- Keyboard ---

fn held(vk: u16) -> bool {
    // SAFETY: reads this thread's keyboard state.
    unsafe { GetKeyState(vk as i32) < 0 }
}

/// AltGr arrives as Ctrl+Alt but only selects characters, so it counts as neither.
fn modifiers() -> Modifiers {
    let alt_gr = held(VK_RMENU) && held(VK_LCONTROL);
    Modifiers {
        ctrl: if alt_gr {
            held(VK_RCONTROL)
        } else {
            held(VK_CONTROL)
        },
        shift: held(VK_SHIFT),
        alt: held(VK_MENU) && !alt_gr,
    }
}

fn key_of(vk: u16, lp: LPARAM, mods: Modifiers) -> Option<Key> {
    Some(match vk {
        VK_ESCAPE => Key::Escape,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_SPACE => Key::Space,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        0x41..=0x5A if !held(VK_RMENU) => Key::Char((vk as u8).to_ascii_lowercase() as char),
        0x30..=0x39 if mods.ctrl => Key::Char(vk as u8 as char),
        _ => Key::Char(layout_char(vk, (lp >> 16) as u32 & 0xFF, mods.ctrl)?),
    })
}

/// Character a key types in the current layout, ignoring Ctrl unless it is part of AltGr.
fn layout_char(vk: u16, scan: u32, ctrl: bool) -> Option<char> {
    /// Leaves dead-key state alone, so `WM_CHAR` still composes accents.
    const KEEP_STATE: u32 = 1 << 2;
    let mut keys = [0u8; 256];
    let mut out = [0u16; 8];
    // SAFETY: `keys` and `out` match the sizes the calls expect.
    let n = unsafe {
        GetKeyboardState(keys.as_mut_ptr());
        if ctrl {
            for k in [
                VK_CONTROL,
                VK_LCONTROL,
                VK_RCONTROL,
                VK_MENU,
                VK_LMENU,
                VK_RMENU,
            ] {
                keys[k as usize] = 0;
            }
        }
        let len = out.len() as i32;
        ToUnicode(
            vk as u32,
            scan,
            keys.as_ptr(),
            out.as_mut_ptr(),
            len,
            KEEP_STATE,
        )
    };
    if n < 1 {
        return None;
    }
    let c = char::from_u32(out[0] as u32)?;
    (!c.is_control()).then(|| c.to_lowercase().next().unwrap_or(c))
}

// --- Files ---

fn dropped_paths(drop: HDROP) -> Vec<PathBuf> {
    // SAFETY: `drop` comes from WM_DROPFILES; each buffer is sized from the reported length.
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
        let paths = (0..count)
            .map(|i| {
                let len = DragQueryFileW(drop, i, null_mut(), 0) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32);
                from_wide(&buf)
            })
            .collect();
        DragFinish(drop);
        paths
    }
}

/// `Name\0*.a;*.b\0All files\0*.*\0\0`
fn dialog_filter(spec: &DialogSpec) -> Vec<u16> {
    let globs: Vec<_> = spec.extensions.iter().map(|e| format!("*.{e}")).collect();
    let mut text = format!("{}\0{}\0", spec.filter_name, globs.join(";"));
    if spec.kind == DialogKind::Open {
        text.push_str("All files\0*.*\0");
    }
    to_wide(&text)
}

fn file_dialog(owner: HWND, spec: &DialogSpec) -> Result<Option<PathBuf>, String> {
    let filter = dialog_filter(spec);
    let title = to_wide(&format!("{} - {APP_SHORT_NAME}", spec.title));
    let ext = to_wide(spec.extensions.first().copied().unwrap_or_default());
    let save = spec.kind == DialogKind::Save;
    let folder = if save {
        spec.start.parent().unwrap_or(&spec.start)
    } else {
        &spec.start
    };
    let folder: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut path = vec![0u16; 4096];
    if save && let Some(name) = spec.start.file_name() {
        for (d, s) in path.iter_mut().take(4095).zip(name.encode_wide()) {
            *d = s;
        }
    }
    let flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_HIDEREADONLY;
    // SAFETY: every pointer in `ofn` refers to a buffer that outlives the modal call.
    unsafe {
        let mut ofn: OPENFILENAMEW = zeroed();
        ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = path.as_mut_ptr();
        ofn.nMaxFile = path.len() as u32;
        ofn.lpstrInitialDir = folder.as_ptr();
        ofn.lpstrTitle = title.as_ptr();
        let ok = if save {
            ofn.lpstrDefExt = ext.as_ptr();
            ofn.Flags = flags | OFN_OVERWRITEPROMPT;
            GetSaveFileNameW(&mut ofn)
        } else {
            ofn.Flags = flags | OFN_FILEMUSTEXIST;
            GetOpenFileNameW(&mut ofn)
        };
        match (ok, CommDlgExtendedError()) {
            (0, 0) => Ok(None),
            (0, code) => Err(format!("The file dialog failed (code {code:#x})")),
            _ => Ok(Some(from_wide(&path))),
        }
    }
}

fn folder_dialog(owner: HWND, spec: &DialogSpec) -> Option<PathBuf> {
    let title = to_wide(spec.title);
    let mut path = [0u16; 260];
    // SAFETY: OLE is set up on this thread, and the returned id list is freed exactly once.
    unsafe {
        OleInitialize(null());
        let mut info: BROWSEINFOW = zeroed();
        info.hwndOwner = owner;
        info.lpszTitle = title.as_ptr();
        info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let list = SHBrowseForFolderW(&info);
        let ok = !list.is_null() && SHGetPathFromIDListW(list, path.as_mut_ptr()) != 0;
        CoTaskMemFree(list.cast());
        OleUninitialize();
        ok.then(|| from_wide(&path))
    }
}

/// Runs the dialog on its own thread so the window keeps painting behind it.
fn show_dialog(hwnd: HWND, dialog: Dialog, spec: DialogSpec, out: Outbox) {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let owner = hwnd as isize;
    let fallback = out.clone();
    let run = move || {
        let owner = owner as HWND;
        let answer = match spec.kind {
            DialogKind::Folder => Ok(folder_dialog(owner, &spec)),
            _ => file_dialog(owner, &spec),
        };
        OPEN.store(false, Ordering::Release);
        out.send(match answer {
            Ok(path) => Done::Dialog(dialog, path),
            Err(e) => Done::Notice(e),
        });
    };
    if thread::Builder::new().spawn(run).is_err() {
        OPEN.store(false, Ordering::Release);
        fallback.send(Done::Notice("The file dialog could not start.".to_string()));
    }
}

fn apply_dwm_theme(hwnd: HWND, mode: ThemeMode) {
    let pal = Palette::for_mode(mode);
    let dark: u32 = if mode == ThemeMode::Dark { 1 } else { 0 };
    let caption = pal.panel.to_colorref();
    let border = pal.line.to_colorref();
    let text = pal.text.to_colorref();

    // SAFETY: Passing 4-byte `u32` attributes matching DWM attribute contracts.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&text as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}
