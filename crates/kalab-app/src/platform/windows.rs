//! Pure-Rust native Windows 10/11 Win32 backend for Kalab (`windows-sys`).
//!
//! Features:
//! - Per-Monitor DPI Awareness v2
//! - `DwmSetWindowAttribute` dark/light immersive title bar + caption/border/text tokens
//! - Live `WM_SETTINGCHANGE` (`ImmersiveColorSet`) OS theme switching
//! - `WM_DROPFILES` drag-and-drop image & `.cube` LUT opening
//! - Native `GetOpenFileNameW` / `GetSaveFileNameW` file dialogs
//! - `SetDIBitsToDevice` 32-bit top-down BGRA presenting & `GetMessageW` 0% idle CPU loop

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use kalab_codec::ExportFormat;
use kalab_core::theme::{Palette, ThemeMode};
use kalab_ui::input::{Key, Modifiers, MouseButton};
use kalab_ui::render::UiRenderer;
use kalab_ui::state::{DarkroomState, HostAction};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, DIB_RGB_COLORS, EndPaint, InvalidateRect,
    PAINTSTRUCT, SetDIBitsToDevice,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT,
    VK_MENU, VK_OEM_2, VK_OEM_5, VK_OEM_MINUS, VK_OEM_PLUS, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, IDC_ARROW,
    LoadCursorW, MSG, PostQuitMessage, RegisterClassExW, SW_SHOW, SetWindowLongPtrW,
    SetWindowTextW, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_RBUTTONDOWN, WM_SETTINGCHANGE, WM_SIZE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

use crate::theme::detect_theme_mode;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_CAPTION_COLOR: u32 = 35;
const DWMWA_TEXT_COLOR: u32 = 36;

struct WinApp {
    state: DarkroomState,
    renderer: UiRenderer,
    bgra: Vec<u8>,
    width: u32,
    height: u32,
    dpi: u32,
}

impl WinApp {
    fn scale(&self) -> f32 {
        (self.dpi as f32 / 96.0).clamp(1.0, 4.0)
    }

    fn handle_host_action(&mut self, hwnd: HWND, action: HostAction) {
        match action {
            HostAction::None => {}
            HostAction::Redraw => invalidate(hwnd),
            HostAction::Quit => {
                // SAFETY: Valid HWND posting quit on user Esc/Ctrl+W.
                unsafe { PostQuitMessage(0) };
            }
            HostAction::OpenImageDialog => {
                if let Some(p) = open_dialog(
                    hwnd,
                    "Images (*.jpg;*.jpeg;*.png;*.webp)\0*.jpg;*.jpeg;*.png;*.webp\0All Files\0*.*\0\0",
                ) {
                    if let Err(e) = self.state.open_path(&p) {
                        self.state.error_message = Some(e);
                    }
                    update_title(hwnd, &self.state.display_name);
                    invalidate(hwnd);
                }
            }
            HostAction::OpenLutDialog => {
                if let Some(p) = open_dialog(hwnd, "3D LUT (*.cube)\0*.cube\0All Files\0*.*\0\0") {
                    if let Err(e) = self.state.load_lut_file(&p) {
                        self.state.set_toast(e);
                    }
                    invalidate(hwnd);
                }
            }
            HostAction::ExportSaveDialog => {
                let (filter, ext) = match self.state.export_options.format {
                    ExportFormat::Jpeg => ("JPEG Image (*.jpg)\0*.jpg;*.jpeg\0\0", "jpg"),
                    ExportFormat::Png => ("PNG Image (*.png)\0*.png\0\0", "png"),
                };
                if let Some(p) = save_dialog(hwnd, filter, ext) {
                    if let Err(e) = self.state.export_current_image(&p) {
                        self.state.set_toast(e);
                    }
                    invalidate(hwnd);
                }
            }
            HostAction::BatchExportDirDialog => {
                if let Some(dir) = pick_dir_dialog(hwnd) {
                    if let Err(e) = self.state.batch_export_to_dir(&dir) {
                        self.state.set_toast(e);
                    }
                    invalidate(hwnd);
                }
            }
            HostAction::BakeLutSaveDialog => {
                if let Some(p) = save_dialog(hwnd, "3D LUT (*.cube)\0*.cube\0\0", "cube") {
                    if let Err(e) = self.state.export_baked_lut(&p) {
                        self.state.set_toast(e);
                    }
                    invalidate(hwnd);
                }
            }
        }
    }
}

pub fn run_gui(initial_path: Option<&Path>) -> Result<(), String> {
    // SAFETY: Setting process DPI awareness before creating any window.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let class_name = to_wide("KalabMainWindowClass");
    let title = to_wide("Kalab");

    // SAFETY: Standard Win32 window class registration for current module.
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };

    // SAFETY: `wc` is fully initialized with valid class name pointer.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        return Err("RegisterClassExW failed".to_string());
    }

    let theme = detect_theme_mode();
    let mut state = DarkroomState::new(theme);
    if let Some(p) = initial_path
        && let Err(e) = state.open_path(p)
    {
        state.error_message = Some(e);
    }

    let mut app = Box::new(WinApp {
        state,
        renderer: UiRenderer::new(),
        bgra: Vec::new(),
        width: 1360,
        height: 840,
        dpi: 96,
    });

    // SAFETY: Creating standard top-level Win32 window.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1360,
            840,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err("CreateWindowExW failed".to_string());
    }

    // SAFETY: `hwnd` is valid; storing heap-allocated `WinApp` pointer in GWLP_USERDATA.
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        if dpi > 0 {
            app.dpi = dpi;
        }
        let ptr = Box::into_raw(app);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        DragAcceptFiles(hwnd, 1);
        apply_dwm_theme(hwnd, (*ptr).state.theme);
        update_title(hwnd, &(*ptr).state.display_name);
        ShowWindow(hwnd, SW_SHOW);
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: Standard Win32 message loop sleeping with 0% CPU when idle.
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // SAFETY: Reclaim `WinApp` allocated before `ShowWindow`.
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WinApp;
        if !ptr.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
        }
    }

    Ok(())
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` holds either null (before init/after drop) or a valid `*mut WinApp`.
    let app_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WinApp };
    if app_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = unsafe { &mut *app_ptr };

    match msg {
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            let mut rc: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetClientRect(hwnd, &mut rc) };
            app.width = (rc.right - rc.left).max(1) as u32;
            app.height = (rc.bottom - rc.top).max(1) as u32;
            invalidate(hwnd);
            0
        }
        WM_DPICHANGED => {
            app.dpi = (wparam & 0xFFFF) as u32;
            invalidate(hwnd);
            0
        }
        WM_SETTINGCHANGE => {
            let next = detect_theme_mode();
            if app.state.theme != next {
                app.state.theme = next;
                apply_dwm_theme(hwnd, next);
                invalidate(hwnd);
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let w = app.width.max(1);
            let h = app.height.max(1);
            let needed = (w as usize) * (h as usize) * 4;
            if app.bgra.len() != needed {
                app.bgra.resize(needed, 0);
            }
            let scale = app.scale();
            app.renderer
                .render_into_bgra8(&mut app.bgra, w, h, scale, &mut app.state);

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // Top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [unsafe { std::mem::zeroed() }],
            };
            // SAFETY: `app.bgra` holds `w * h * 4` bytes matching top-down 32-bit BGRA `bmi`.
            unsafe {
                SetDIBitsToDevice(
                    hdc,
                    0,
                    0,
                    w,
                    h,
                    0,
                    0,
                    0,
                    h,
                    app.bgra.as_ptr().cast(),
                    &bmi,
                    DIB_RGB_COLORS,
                );
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_MOUSEMOVE => {
            let (lx, ly) = pointer_logical(lparam, app.scale());
            let action = app.state.on_pointer_move(lx, ly);
            app.handle_host_action(hwnd, action);
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            unsafe { SetCapture(hwnd) };
            let (lx, ly) = pointer_logical(lparam, app.scale());
            let action = app.state.on_pointer_down(MouseButton::Left, lx, ly);
            app.handle_host_action(hwnd, action);
            0
        }
        WM_LBUTTONUP => {
            unsafe { ReleaseCapture() };
            let action = app.state.on_pointer_up(MouseButton::Left);
            app.handle_host_action(hwnd, action);
            0
        }
        WM_MBUTTONDOWN => {
            unsafe { SetCapture(hwnd) };
            let (lx, ly) = pointer_logical(lparam, app.scale());
            let action = app.state.on_pointer_down(MouseButton::Middle, lx, ly);
            app.handle_host_action(hwnd, action);
            0
        }
        WM_MBUTTONUP => {
            unsafe { ReleaseCapture() };
            let action = app.state.on_pointer_up(MouseButton::Middle);
            app.handle_host_action(hwnd, action);
            0
        }
        WM_RBUTTONDOWN => {
            let (lx, ly) = pointer_logical(lparam, app.scale());
            let action = app.state.on_pointer_down(MouseButton::Right, lx, ly);
            app.handle_host_action(hwnd, action);
            0
        }
        WM_MOUSEWHEEL => {
            let wheel_delta = ((wparam >> 16) as i16) as f32;
            let action = app.state.on_scroll(-wheel_delta / 120.0);
            app.handle_host_action(hwnd, action);
            0
        }
        WM_KEYDOWN => {
            let mods = current_modifiers();
            if let Some(key) = vk_to_key(wparam as u16, mods.shift) {
                let action = app.state.on_key_down(key, mods);
                app.handle_host_action(hwnd, action);
            }
            0
        }
        WM_KEYUP => {
            if let Some(key) = vk_to_key(wparam as u16, false) {
                app.state.on_key_up(key);
            }
            0
        }
        WM_DROPFILES => {
            let hdrop = wparam as HDROP;
            let mut buf = [0u16; 1024];
            // SAFETY: Valid HDROP from `WM_DROPFILES`; querying index 0 path.
            let len = unsafe { DragQueryFileW(hdrop, 0, buf.as_mut_ptr(), buf.len() as u32) };
            unsafe { DragFinish(hdrop) };
            if len > 0 {
                let path = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("cube"))
                {
                    if let Err(e) = app.state.load_lut_file(&path) {
                        app.state.set_toast(e);
                    }
                } else {
                    if let Err(e) = app.state.open_path(&path) {
                        app.state.error_message = Some(e);
                    }
                    update_title(hwnd, &app.state.display_name);
                }
                invalidate(hwnd);
            }
            0
        }
        WM_CLOSE | WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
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

fn invalidate(hwnd: HWND) {
    // SAFETY: Standard Win32 invalidation request on active HWND.
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

fn update_title(hwnd: HWND, display_name: &str) {
    let wide = to_wide(&format!("Kalab — {display_name}"));
    // SAFETY: Valid NUL-terminated UTF-16 string passed to `SetWindowTextW`.
    unsafe {
        SetWindowTextW(hwnd, wide.as_ptr());
    }
}

fn pointer_logical(lparam: LPARAM, scale: f32) -> (f32, f32) {
    let px = (lparam & 0xFFFF) as i16 as f32;
    let py = ((lparam >> 16) & 0xFFFF) as i16 as f32;
    (px / scale, py / scale)
}

fn current_modifiers() -> Modifiers {
    // SAFETY: `GetKeyState` queries current thread keyboard state safely.
    unsafe {
        Modifiers {
            ctrl: (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0,
            shift: (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0,
            alt: (GetKeyState(VK_MENU as i32) as u16 & 0x8000) != 0,
        }
    }
}

fn vk_to_key(vk: u16, shift: bool) -> Option<Key> {
    match vk {
        x if x == VK_ESCAPE => Some(Key::Escape),
        x if x == VK_RETURN => Some(Key::Enter),
        x if x == VK_TAB => Some(Key::Tab),
        x if x == VK_SPACE => Some(Key::Space),
        x if x == VK_LEFT => Some(Key::Left),
        x if x == VK_RIGHT => Some(Key::Right),
        x if x == VK_UP => Some(Key::Up),
        x if x == VK_DOWN => Some(Key::Down),
        x if x == VK_BACK => Some(Key::Backspace),
        x if x == VK_OEM_PLUS => Some(Key::Plus),
        x if x == VK_OEM_MINUS => Some(Key::Minus),
        x if x == VK_OEM_5 => Some(Key::Char('\\')),
        x if x == VK_OEM_2 => Some(if shift {
            Key::Char('?')
        } else {
            Key::Char('/')
        }),
        0x30 => Some(Key::Zero),
        0x31..=0x39 => Some(Key::Char(vk as u8 as char)),
        0x41..=0x5A => Some(Key::Char((vk as u8).to_ascii_lowercase() as char)),
        _ => None,
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_dialog(hwnd: HWND, filter_nul: &str) -> Option<PathBuf> {
    let filter: Vec<u16> = filter_nul.encode_utf16().collect();
    let mut file_buf = vec![0u16; 1024];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST;

    // SAFETY: `ofn` buffers live for the duration of the modal `GetOpenFileNameW` call.
    if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
        let len = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some(PathBuf::from(OsString::from_wide(&file_buf[..len])))
    } else {
        None
    }
}

fn save_dialog(hwnd: HWND, filter_nul: &str, default_ext: &str) -> Option<PathBuf> {
    let filter: Vec<u16> = filter_nul.encode_utf16().collect();
    let ext = to_wide(default_ext);
    let mut file_buf = vec![0u16; 1024];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrDefExt = ext.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT;

    // SAFETY: `ofn` buffers live for the duration of the modal `GetSaveFileNameW` call.
    if unsafe { GetSaveFileNameW(&mut ofn) } != 0 {
        let len = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some(PathBuf::from(OsString::from_wide(&file_buf[..len])))
    } else {
        None
    }
}

fn pick_dir_dialog(hwnd: HWND) -> Option<PathBuf> {
    let title = to_wide("Select Batch Export Folder — Kalab");
    let filter: Vec<u16> = "Folder\0*.*\0\0".encode_utf16().collect();
    let mut file_buf = vec![0u16; 1024];
    let placeholder = to_wide("Select_Export_Folder");
    file_buf[..placeholder.len()].copy_from_slice(&placeholder);

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrTitle = title.as_ptr();
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.Flags = OFN_EXPLORER;

    // SAFETY: `ofn` buffers live for the duration of the modal `GetSaveFileNameW` call.
    if unsafe { GetSaveFileNameW(&mut ofn) } != 0 {
        let len = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
        let chosen = PathBuf::from(OsString::from_wide(&file_buf[..len]));
        if chosen.is_dir() {
            Some(chosen)
        } else {
            chosen.parent().map(Path::to_path_buf)
        }
    } else {
        None
    }
}
