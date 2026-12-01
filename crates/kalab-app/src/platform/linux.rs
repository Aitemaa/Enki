//! Pure-Rust native Linux Wayland client for Kalab (CachyOS / Niri first-class).
//!
//! Zero C libraries (`ldd` links only `libc` / `libgcc_s`). Uses:
//! - `wayrs-client` + `wayrs-protocols` over `$WAYLAND_DISPLAY`
//! - Double-buffered `wl_shm` (`Format::Argb8888`) backed by `rustix::fs::memfd_create` + `mmap`
//! - `xdg-decoration-unstable-v1` requesting `ServerSide` (so Niri `prefer-no-csd` tiles cleanly)
//! - `wp_fractional_scale_v1` + `wp_viewporter` for sharp 1:1 HiDPI rendering
//! - `wp_cursor_shape_v1` native compositor cursors
//! - `poll(2)` idle sleep loop (`0.0%` idle CPU)

use std::ffi::{CStr, CString};
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::NonNull;
use std::slice;

use kalab_codec::ExportFormat;
use kalab_core::APP_ID;
use kalab_ui::input::{Key, Modifiers, MouseButton};
use kalab_ui::render::UiRenderer;
use kalab_ui::state::{DarkroomState, HitTarget, HostAction};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};
use wayrs_client::protocol::{
    WlBuffer, WlCompositor, WlKeyboard, WlPointer, WlSeat, WlShm, WlShmPool, WlSurface, wl_buffer,
    wl_keyboard, wl_pointer, wl_seat, wl_shm,
};
use wayrs_client::{Connection, EventCtx, IoMode};
use wayrs_protocols::cursor_shape_v1::{
    WpCursorShapeDeviceV1, WpCursorShapeManagerV1, wp_cursor_shape_device_v1,
};
use wayrs_protocols::fractional_scale_v1::{
    WpFractionalScaleManagerV1, WpFractionalScaleV1, wp_fractional_scale_v1,
};
use wayrs_protocols::viewporter::{WpViewport, WpViewporter};
use wayrs_protocols::xdg_decoration_unstable_v1::{
    ZxdgDecorationManagerV1, ZxdgToplevelDecorationV1, zxdg_toplevel_decoration_v1,
};
use wayrs_protocols::xdg_shell::{
    XdgSurface, XdgToplevel, XdgWmBase, xdg_surface, xdg_toplevel, xdg_wm_base,
};

use crate::theme::detect_theme_mode;

const DEFAULT_W: u32 = 1360;
const DEFAULT_H: u32 = 840;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

struct ShmSlot {
    width: u32,
    height: u32,
    byte_len: usize,
    ptr: NonNull<u8>,
    _fd: OwnedFd,
    pool: WlShmPool,
    buffer: WlBuffer,
    busy: bool,
}

impl ShmSlot {
    fn new(
        conn: &mut Connection<WaylandApp>,
        shm: WlShm,
        width: u32,
        height: u32,
        slot_index: usize,
    ) -> Result<Self, String> {
        let stride = width
            .checked_mul(4)
            .ok_or_else(|| "framebuffer stride overflow".to_string())?;
        let byte_len = (stride as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "framebuffer byte length overflow".to_string())?;
        let alloc_len = byte_len.max(4);

        let name: &CStr = c"kalab-shm";
        let fd = memfd_create(name, MemfdFlags::CLOEXEC)
            .map_err(|e| format!("memfd_create failed: {e}"))?;
        ftruncate(&fd, alloc_len as u64).map_err(|e| format!("ftruncate failed: {e}"))?;

        // SAFETY: `fd` is a valid anonymous memfd sized to `alloc_len` bytes; mapping it RW/SHARED
        // produces a valid aligned allocation owned by `ShmSlot` until unmapped in `Drop`.
        let raw_ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                alloc_len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &fd,
                0,
            )
        }
        .map_err(|e| format!("mmap failed: {e}"))?;

        let ptr = NonNull::new(raw_ptr.cast::<u8>())
            .ok_or_else(|| "mmap returned null pointer".to_string())?;

        let dup_fd = fd
            .try_clone()
            .map_err(|e| format!("fd clone failed: {e}"))?;
        let pool = shm.create_pool(conn, dup_fd, alloc_len as i32);
        let buffer = pool.create_buffer_with_cb(
            conn,
            0,
            width as i32,
            height as i32,
            stride as i32,
            wl_shm::Format::Argb8888,
            move |ctx| {
                if let wl_buffer::Event::Release = ctx.event
                    && let Some(slot) = ctx.state.shm_slots.get_mut(slot_index)
                {
                    slot.busy = false;
                }
            },
        );

        Ok(Self {
            width,
            height,
            byte_len: alloc_len,
            ptr,
            _fd: fd,
            pool,
            buffer,
            busy: false,
        })
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: `ptr` is a valid RW mmap of `byte_len` bytes exclusively borrowed via `&mut self`.
        unsafe { slice::from_raw_parts_mut(self.ptr.as_ptr(), self.byte_len) }
    }

    fn destroy_wl(self, conn: &mut Connection<WaylandApp>) {
        self.buffer.destroy(conn);
        self.pool.destroy(conn);
    }
}

impl Drop for ShmSlot {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` and `self.byte_len` match the original `mmap` call in `ShmSlot::new`.
        let _ = unsafe { munmap(self.ptr.as_ptr().cast(), self.byte_len) };
    }
}

struct WaylandApp {
    shm: WlShm,
    surface: WlSurface,
    viewport: Option<WpViewport>,
    _frac_scale: Option<WpFractionalScaleV1>,
    _xdg_surface: XdgSurface,
    xdg_toplevel: XdgToplevel,
    _decoration: Option<ZxdgToplevelDecorationV1>,
    cursor_mgr: Option<WpCursorShapeManagerV1>,
    cursor_device: Option<WpCursorShapeDeviceV1>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    shm_slots: Vec<ShmSlot>,

    logical_w: u32,
    logical_h: u32,
    scale_120: u32, // 120 == 1.0x fractional scale
    configured: bool,
    needs_redraw: bool,
    running: bool,
    pending_host_action: HostAction,
    mods: Modifiers,
    pointer_serial: u32,

    state: DarkroomState,
    renderer: UiRenderer,
}

impl WaylandApp {
    fn scale_f32(&self) -> f32 {
        (self.scale_120 as f32 / 120.0).clamp(1.0, 4.0)
    }

    fn phys_dims(&self) -> (u32, u32) {
        let s = self.scale_f32();
        (
            ((self.logical_w as f32 * s).round() as u32).max(1),
            ((self.logical_h as f32 * s).round() as u32).max(1),
        )
    }

    fn apply_action(&mut self, action: HostAction) {
        match action {
            HostAction::None => {}
            HostAction::Redraw => self.needs_redraw = true,
            HostAction::Quit => self.running = false,
            other => {
                self.pending_host_action = other;
            }
        }
    }

    fn draw_frame(&mut self, conn: &mut Connection<WaylandApp>) -> Result<(), String> {
        if !self.configured {
            return Ok(());
        }
        let (pw, ph) = self.phys_dims();

        // Pick a free slot matching `(pw, ph)` or reallocate one.
        let slot_idx = if let Some(idx) = self
            .shm_slots
            .iter()
            .position(|s| !s.busy && s.width == pw && s.height == ph)
        {
            idx
        } else if self.shm_slots.len() < 2 {
            let idx = self.shm_slots.len();
            let slot = ShmSlot::new(conn, self.shm, pw, ph, idx)?;
            self.shm_slots.push(slot);
            idx
        } else if let Some(idx) = self.shm_slots.iter().position(|s| !s.busy) {
            let old = std::mem::replace(
                &mut self.shm_slots[idx],
                ShmSlot::new(conn, self.shm, pw, ph, idx)?,
            );
            old.destroy_wl(conn);
            idx
        } else {
            return Ok(());
        };

        let scale = self.scale_f32();
        let slot = &mut self.shm_slots[slot_idx];
        self.renderer
            .render_into_bgra8(slot.as_mut_slice(), pw, ph, scale, &mut self.state);
        slot.busy = true;
        let buffer = slot.buffer;

        if let Some(vp) = self.viewport {
            vp.set_destination(conn, self.logical_w as i32, self.logical_h as i32);
        }
        self.surface.attach(conn, Some(buffer), 0, 0);
        self.surface.damage_buffer(conn, 0, 0, pw as i32, ph as i32);
        self.surface.commit(conn);
        self.needs_redraw = false;

        let title = format!("Kalab — {}", self.state.display_name);
        self.xdg_toplevel.set_title(conn, to_cstring(&title));
        Ok(())
    }

    fn update_cursor(&mut self, conn: &mut Connection<WaylandApp>) {
        let Some(dev) = self.cursor_device else {
            return;
        };
        let shape = if self.state.drag.is_some() {
            wp_cursor_shape_device_v1::Shape::Grabbing
        } else if self.state.hovered == Some(HitTarget::SplitDivider) {
            wp_cursor_shape_device_v1::Shape::EwResize
        } else if self.state.space_held {
            wp_cursor_shape_device_v1::Shape::Grab
        } else if matches!(
            self.state.hovered,
            Some(HitTarget::CurveCanvas | HitTarget::GradingWheel(_))
        ) {
            wp_cursor_shape_device_v1::Shape::Crosshair
        } else if matches!(
            self.state.hovered,
            Some(
                HitTarget::TopOpen
                    | HitTarget::TopZoomToggle
                    | HitTarget::TopBeforeAfter
                    | HitTarget::TopSplitWipe
                    | HitTarget::TopClipping
                    | HitTarget::TopUndo
                    | HitTarget::TopRedo
                    | HitTarget::TopExport
                    | HitTarget::TopHelp
                    | HitTarget::ToolRail(_)
                    | HitTarget::Slider(_)
                    | HitTarget::LightSubTab(_)
                    | HitTarget::CurveMode(_)
                    | HitTarget::CurvePreset(_)
                    | HitTarget::ColorSubTab(_)
                    | HitTarget::GradingView(_)
                    | HitTarget::HslChannel(_)
                    | HitTarget::HslBwToggle
                    | HitTarget::LutBuiltin(_)
                    | HitTarget::LutLoadCube
                    | HitTarget::LutBakeCube
                    | HitTarget::LutNone
                    | HitTarget::LutPlacement(_)
                    | HitTarget::AspectPreset(_)
                    | HitTarget::RotateCcw
                    | HitTarget::RotateCw
                    | HitTarget::FlipH
                    | HitTarget::FlipV
                    | HitTarget::ResetCrop
                    | HitTarget::AutoTone
                    | HitTarget::AutoWb
                    | HitTarget::CopySettings
                    | HitTarget::PasteSettings
                    | HitTarget::CopyMaskToggle(_)
                    | HitTarget::SaveUserPreset
                    | HitTarget::ApplyBuiltinPreset(_)
                    | HitTarget::ApplyUserPreset(_)
                    | HitTarget::DeleteUserPreset(_)
                    | HitTarget::SaveVersionSnapshot
                    | HitTarget::RestoreOriginalVersion
                    | HitTarget::RestoreVersion(_)
                    | HitTarget::DeleteVersion(_)
                    | HitTarget::ResetActivePanel
                    | HitTarget::ExportScope(_)
                    | HitTarget::ExportConfirm
                    | HitTarget::ExportFormat(_)
                    | HitTarget::ExportLongEdge(_)
                    | HitTarget::FilmstripItem(_)
            )
        ) {
            wp_cursor_shape_device_v1::Shape::Pointer
        } else {
            wp_cursor_shape_device_v1::Shape::Default
        };
        dev.set_shape(conn, self.pointer_serial, shape);
    }

    fn run_pending_host_action(&mut self) {
        let action = std::mem::replace(&mut self.pending_host_action, HostAction::None);
        match action {
            HostAction::OpenImageDialog => {
                if let Some(p) =
                    pick_file_dialog("Open Image — Kalab", &["*.jpg *.jpeg *.png *.webp"])
                {
                    if let Err(e) = self.state.open_path(&p) {
                        self.state.error_message = Some(e);
                    }
                    self.needs_redraw = true;
                }
            }
            HostAction::OpenLutDialog => {
                if let Some(p) = pick_file_dialog("Load 3D .cube LUT — Kalab", &["*.cube *.CUBE"])
                {
                    if let Err(e) = self.state.load_lut_file(&p) {
                        self.state.set_toast(e);
                    }
                    self.needs_redraw = true;
                }
            }
            HostAction::ExportSaveDialog => {
                let ext = match self.state.export_options.format {
                    ExportFormat::Jpeg => "jpg",
                    ExportFormat::Png => "png",
                };
                let suggested = default_export_name(&self.state.display_name, ext);
                if let Some(p) = save_file_dialog("Export Image — Kalab", &suggested) {
                    if let Err(e) = self.state.export_current_image(&p) {
                        self.state.set_toast(e);
                    }
                    self.needs_redraw = true;
                }
            }
            HostAction::BatchExportDirDialog => {
                if let Some(dir) = pick_dir_dialog("Select Batch Export Folder — Kalab") {
                    if let Err(e) = self.state.batch_export_to_dir(&dir) {
                        self.state.set_toast(e);
                    }
                    self.needs_redraw = true;
                }
            }
            HostAction::BakeLutSaveDialog => {
                let suggested = default_export_name(&self.state.display_name, "cube");
                if let Some(p) = save_file_dialog("Export 33³ .cube LUT — Kalab", &suggested) {
                    if let Err(e) = self.state.export_baked_lut(&p) {
                        self.state.set_toast(e);
                    }
                    self.needs_redraw = true;
                }
            }
            _ => {}
        }
    }
}

pub fn run_gui(initial_path: Option<&Path>) -> Result<(), String> {
    let mut conn: Connection<WaylandApp> =
        Connection::connect().map_err(|e| format!("cannot connect to Wayland display: {e}"))?;
    conn.blocking_roundtrip()
        .map_err(|e| format!("Wayland initial roundtrip failed: {e}"))?;

    let compositor: WlCompositor = conn
        .bind_singleton(4..=6)
        .map_err(|e| format!("missing wl_compositor: {e}"))?;
    let shm: WlShm = conn
        .bind_singleton(1..=2)
        .map_err(|e| format!("missing wl_shm: {e}"))?;
    let xdg_wm_base: XdgWmBase = conn
        .bind_singleton_with_cb(1..=6, |ctx: EventCtx<WaylandApp, XdgWmBase>| {
            if let xdg_wm_base::Event::Ping(serial) = ctx.event {
                ctx.proxy.pong(ctx.conn, serial);
            }
        })
        .map_err(|e| format!("missing xdg_wm_base: {e}"))?;

    let viewporter: Option<WpViewporter> = conn.bind_singleton(1..=1).ok();
    let frac_mgr: Option<WpFractionalScaleManagerV1> = conn.bind_singleton(1..=1).ok();
    let deco_mgr: Option<ZxdgDecorationManagerV1> = conn.bind_singleton(1..=1).ok();
    let cursor_mgr: Option<WpCursorShapeManagerV1> = conn.bind_singleton(1..=1).ok();

    let _seat: Option<WlSeat> = conn.bind_singleton_with_cb(1..=9, on_seat_event).ok();

    let surface = compositor.create_surface(&mut conn);
    let viewport = viewporter.map(|vp| vp.get_viewport(&mut conn, surface));
    let frac_scale = frac_mgr.map(|fm| {
        fm.get_fractional_scale_with_cb(&mut conn, surface, |ctx| {
            if let wp_fractional_scale_v1::Event::PreferredScale(scale_120) = ctx.event
                && scale_120 >= 60
                && ctx.state.scale_120 != scale_120
            {
                ctx.state.scale_120 = scale_120;
                ctx.state.needs_redraw = true;
            }
        })
    });

    let xdg_surface = xdg_wm_base.get_xdg_surface_with_cb(&mut conn, surface, |ctx| {
        if let xdg_surface::Event::Configure(serial) = ctx.event {
            ctx.proxy.ack_configure(ctx.conn, serial);
            ctx.state.configured = true;
            ctx.state.needs_redraw = true;
        }
    });

    let xdg_toplevel = xdg_surface.get_toplevel_with_cb(&mut conn, |ctx| match ctx.event {
        xdg_toplevel::Event::Configure(args) => {
            if args.width > 0 && args.height > 0 {
                let w = args.width as u32;
                let h = args.height as u32;
                if ctx.state.logical_w != w || ctx.state.logical_h != h {
                    ctx.state.logical_w = w;
                    ctx.state.logical_h = h;
                    ctx.state.needs_redraw = true;
                }
            }
        }
        xdg_toplevel::Event::Close => {
            ctx.state.running = false;
        }
        _ => {}
    });

    xdg_toplevel.set_app_id(&mut conn, to_cstring(APP_ID));
    xdg_toplevel.set_title(&mut conn, to_cstring("Kalab"));
    xdg_toplevel.set_min_size(&mut conn, 760, 500);

    let decoration = deco_mgr.map(|dm| {
        let dec = dm.get_toplevel_decoration(&mut conn, xdg_toplevel);
        dec.set_mode(&mut conn, zxdg_toplevel_decoration_v1::Mode::ServerSide);
        dec
    });

    surface.commit(&mut conn);

    // Overlap image decode while compositor processes initial configure!
    let mut state = DarkroomState::new(detect_theme_mode());
    if let Some(p) = initial_path
        && let Err(e) = state.open_path(p)
    {
        state.error_message = Some(e);
    }

    let mut app = WaylandApp {
        shm,
        surface,
        viewport,
        _frac_scale: frac_scale,
        _xdg_surface: xdg_surface,
        xdg_toplevel,
        _decoration: decoration,
        cursor_mgr,
        cursor_device: None,
        pointer: None,
        keyboard: None,
        shm_slots: Vec::with_capacity(2),
        logical_w: DEFAULT_W,
        logical_h: DEFAULT_H,
        scale_120: 120,
        configured: false,
        needs_redraw: true,
        running: true,
        pending_host_action: HostAction::None,
        mods: Modifiers::default(),
        pointer_serial: 0,
        state,
        renderer: UiRenderer::new(),
    };

    conn.flush(IoMode::Blocking)
        .map_err(|e| format!("Wayland initial flush failed: {e}"))?;

    // Pure `poll(2)` event loop — sleeps indefinitely when idle (0.0% idle CPU).
    while app.running {
        if app.configured && app.needs_redraw {
            app.draw_frame(&mut conn)?;
        }
        let _ = conn.flush(IoMode::Blocking);

        // SAFETY: `conn` outlives `conn_fd` within this loop iteration.
        let conn_fd = unsafe { BorrowedFd::borrow_raw(conn.as_raw_fd()) };
        let mut fds = [PollFd::new(&conn_fd, PollFlags::IN)];
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(format!("poll failed: {e}")),
        }

        if let Err(e) = conn.recv_events(IoMode::NonBlocking)
            && e.kind() != std::io::ErrorKind::WouldBlock
        {
            return Err(format!("Wayland recv error: {e}"));
        }
        conn.dispatch_events(&mut app);
        app.run_pending_host_action();
    }

    Ok(())
}

fn on_seat_event(ctx: EventCtx<WaylandApp, WlSeat>) {
    if let wl_seat::Event::Capabilities(caps) = ctx.event {
        if caps.contains(wl_seat::Capability::Pointer) && ctx.state.pointer.is_none() {
            let ptr = ctx.proxy.get_pointer_with_cb(ctx.conn, on_pointer_event);
            if let Some(mgr) = ctx.state.cursor_mgr {
                ctx.state.cursor_device = Some(mgr.get_pointer(ctx.conn, ptr));
            }
            ctx.state.pointer = Some(ptr);
        }
        if caps.contains(wl_seat::Capability::Keyboard) && ctx.state.keyboard.is_none() {
            let kb = ctx.proxy.get_keyboard_with_cb(ctx.conn, on_keyboard_event);
            ctx.state.keyboard = Some(kb);
        }
    }
}

fn on_pointer_event(ctx: EventCtx<WaylandApp, WlPointer>) {
    match ctx.event {
        wl_pointer::Event::Enter(args) => {
            ctx.state.pointer_serial = args.serial;
            let action = ctx.state.state.on_pointer_move(
                args.surface_x.as_f64() as f32,
                args.surface_y.as_f64() as f32,
            );
            ctx.state.apply_action(action);
            ctx.state.update_cursor(ctx.conn);
        }
        wl_pointer::Event::Motion(args) => {
            let action = ctx.state.state.on_pointer_move(
                args.surface_x.as_f64() as f32,
                args.surface_y.as_f64() as f32,
            );
            ctx.state.apply_action(action);
            ctx.state.update_cursor(ctx.conn);
        }
        wl_pointer::Event::Button(args) => {
            let btn = match args.button {
                BTN_LEFT => MouseButton::Left,
                BTN_RIGHT => MouseButton::Right,
                BTN_MIDDLE => MouseButton::Middle,
                _ => return,
            };
            let lx = ctx.state.state.pointer_x;
            let ly = ctx.state.state.pointer_y;
            let action = match args.state {
                wl_pointer::ButtonState::Pressed => ctx.state.state.on_pointer_down(btn, lx, ly),
                wl_pointer::ButtonState::Released => ctx.state.state.on_pointer_up(btn),
                _ => HostAction::None,
            };
            ctx.state.apply_action(action);
            ctx.state.update_cursor(ctx.conn);
        }
        wl_pointer::Event::Axis(args) if args.axis == wl_pointer::Axis::VerticalScroll => {
            let action = ctx.state.state.on_scroll(args.value.as_f64() as f32);
            ctx.state.apply_action(action);
        }
        _ => {}
    }
}

fn on_keyboard_event(ctx: EventCtx<WaylandApp, WlKeyboard>) {
    match ctx.event {
        wl_keyboard::Event::Modifiers(m) => {
            // Standard XKB depressed modifier bitmask: Shift=1, Ctrl=4, Alt=8.
            ctx.state.mods.shift = (m.mods_depressed & 0x01) != 0;
            ctx.state.mods.ctrl = (m.mods_depressed & 0x04) != 0;
            ctx.state.mods.alt = (m.mods_depressed & 0x08) != 0;
            ctx.state.state.shift_held = ctx.state.mods.shift;
            ctx.state.state.ctrl_held = ctx.state.mods.ctrl;
        }
        wl_keyboard::Event::Key(k) => {
            let Some(key) = evdev_to_key(k.key, ctx.state.mods.shift) else {
                return;
            };
            match k.state {
                wl_keyboard::KeyState::Pressed => {
                    let action = ctx.state.state.on_key_down(key, ctx.state.mods);
                    ctx.state.apply_action(action);
                }
                wl_keyboard::KeyState::Released => {
                    ctx.state.state.on_key_up(key);
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// Maps Linux evdev keycodes (from `input-event-codes.h`) to `kalab_ui::input::Key`.
fn evdev_to_key(code: u32, shift: bool) -> Option<Key> {
    match code {
        1 => Some(Key::Escape),
        11 => Some(Key::Zero),
        12 => Some(Key::Minus),
        13 => Some(Key::Plus),
        14 => Some(Key::Backspace),
        15 => Some(Key::Tab),
        28 => Some(Key::Enter),
        57 => Some(Key::Space),
        103 => Some(Key::Up),
        105 => Some(Key::Left),
        106 => Some(Key::Right),
        108 => Some(Key::Down),
        2 => Some(Key::Char('1')),
        3 => Some(Key::Char('2')),
        4 => Some(Key::Char('3')),
        5 => Some(Key::Char('4')),
        6 => Some(Key::Char('5')),
        17 => Some(Key::Char('w')),
        18 => Some(Key::Char('e')),
        19 => Some(Key::Char('r')),
        21 => Some(Key::Char('y')),
        22 => Some(Key::Char('u')),
        24 => Some(Key::Char('o')),
        25 => Some(Key::Char('p')),
        33 => Some(Key::Char('f')),
        36 => Some(Key::Char('j')),
        38 => Some(Key::Char('l')),
        43 => Some(Key::Char('\\')),
        44 => Some(Key::Char('z')),
        45 => Some(Key::Char('x')),
        46 => Some(Key::Char('c')),
        50 => Some(Key::Char('m')),
        53 => Some(if shift {
            Key::Char('?')
        } else {
            Key::Char('/')
        }),
        _ => None,
    }
}

fn default_export_name(display_name: &str, ext: &str) -> String {
    let stem = Path::new(display_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("kalab_export");
    format!("{stem}_kalab.{ext}")
}

fn pick_file_dialog(title: &str, patterns: &[&str]) -> Option<PathBuf> {
    let filter = patterns.join(" ");
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--title",
            title,
            "--file-filter",
            &filter,
        ])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", ".", &filter, "--title", title])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

fn save_file_dialog(title: &str, suggested_name: &str) -> Option<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--save",
            "--confirm-overwrite",
            "--title",
            title,
            "--filename",
            suggested_name,
        ])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    if let Ok(out) = Command::new("kdialog")
        .args(["--getsavefilename", suggested_name, "--title", title])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

fn pick_dir_dialog(title: &str) -> Option<PathBuf> {
    if let Ok(out) = Command::new("zenity")
        .args(["--file-selection", "--directory", "--title", title])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    if let Ok(out) = Command::new("kdialog")
        .args(["--getexistingdirectory", ".", "--title", title])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

fn to_cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_else(|_| CString::new("Kalab").unwrap())
}
