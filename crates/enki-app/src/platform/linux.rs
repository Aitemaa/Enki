//! Native Wayland client: shared-memory frames, layout-aware keys, drag-and-drop, and an idle `poll`.

use std::collections::HashMap;
use std::ffi::{CStr, CString, OsString};
use std::fs::File;
use std::io::Read;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::slice;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use enki_codec::config::Config;
use enki_codec::recipe_io::{default_data_dir, presets_dir};
use enki_core::{APP_ID, APP_NAME};
use enki_ui::input::{Key, Modifiers, MouseButton};
use enki_ui::jobs::Done;
use enki_ui::render::UiRenderer;
use enki_ui::state::{CursorKind, DarkroomState, HostAction};
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};
use rustix::pipe::{PipeFlags, pipe_with};
use wayrs_client::object::Proxy;
use wayrs_client::protocol::{
    WlBuffer, WlCompositor, WlDataDevice, WlDataDeviceManager, WlDataOffer, WlKeyboard, WlPointer,
    WlSeat, WlShm, WlShmPool, WlSurface, wl_buffer, wl_data_device, wl_data_device_manager,
    wl_data_offer, wl_keyboard, wl_pointer, wl_seat, wl_shm, wl_surface,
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

use super::dialogs;
use super::keymap::{Keymap, Press};
use crate::theme::detect_theme_mode;

const DEFAULT_W: u32 = 1360;
const DEFAULT_H: u32 = 840;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

/// Smooth-scroll distance that counts as one wheel notch.
const NOTCH: f32 = 15.0;
const URI_LIST: &CStr = c"text/uri-list";

/// Notices edits and presets that another Enki process saves.
struct SaveWatch {
    fd: OwnedFd,
    /// Folder of the open photo, where sidecars appear.
    folder: Option<(PathBuf, i32)>,
}

impl SaveWatch {
    const EVENTS: WatchFlags = WatchFlags::MOVED_TO.union(WatchFlags::DELETE);

    fn new() -> Option<Self> {
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok()?;
        for dir in [default_data_dir().join("edits"), presets_dir()] {
            let _ = std::fs::create_dir_all(&dir);
            let _ = inotify::add_watch(&fd, &dir, Self::EVENTS);
        }
        Some(Self { fd, folder: None })
    }

    fn follow(&mut self, photo: Option<&Path>) {
        let dir = photo.and_then(Path::parent);
        if dir == self.folder.as_ref().map(|(d, _)| d.as_path()) {
            return;
        }
        if let Some((_, wd)) = self.folder.take() {
            let _ = inotify::remove_watch(&self.fd, wd);
        }
        self.folder = dir.and_then(|d| {
            let at = if d.as_os_str().is_empty() {
                Path::new(".")
            } else {
                d
            };
            let wd = inotify::add_watch(&self.fd, at, Self::EVENTS).ok()?;
            Some((d.to_path_buf(), wd))
        });
    }

    /// Empties the queue; returns whether any edit or preset file changed.
    fn saved(&self) -> bool {
        let mut buf = [MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&self.fd, &mut buf);
        let mut any = false;
        while let Ok(e) = events.next() {
            let name = e.file_name().map(CStr::to_bytes).unwrap_or_default();
            any |= name.ends_with(b".json") || e.events().contains(ReadFlags::QUEUE_OVERFLOW);
        }
        any
    }
}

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

        let name: &CStr = c"enki-shm";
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
            wl_shm::Format::Xrgb8888,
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

/// Key repeat of the held key.
struct Repeat {
    code: u32,
    press: Press,
    next: Instant,
}

#[derive(Default)]
struct Axis {
    distance: [f32; 2],
    notches: [f32; 2],
}

/// The newest data offer: a drag, or a clipboard selection that is dropped unread.
struct Drag {
    offer: WlDataOffer,
    files: bool,
}

struct WaylandApp {
    shm: WlShm,
    surface: WlSurface,
    viewport: Option<WpViewport>,
    frac_scale: Option<WpFractionalScaleV1>,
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
    /// Fractional scale in 120ths.
    scale_120: u32,
    configured: bool,
    needs_redraw: bool,
    /// The compositor has not asked for another frame yet.
    frame_pending: bool,
    running: bool,
    title: String,

    pointer_serial: u32,
    cursor: Option<CursorKind>,
    axis: Axis,

    keymap: Keymap,
    raw_mods: u32,
    group: u32,
    mods: Modifiers,
    held: HashMap<u32, Key>,
    repeat: Option<Repeat>,
    repeat_every: Option<Duration>,
    repeat_delay: Duration,

    drag: Option<Drag>,
    /// Offer being read, and whether its data has fully arrived.
    dropped: Option<(WlDataOffer, Arc<AtomicBool>)>,

    state: DarkroomState,
    renderer: UiRenderer,
}

impl WaylandApp {
    fn scale(&self) -> f32 {
        (self.scale_120 as f32 / 120.0).clamp(0.5, 4.0)
    }

    fn phys_dims(&self) -> (u32, u32) {
        let px = |v: u32| ((v as f32 * self.scale()).round() as u32).max(1);
        (px(self.logical_w), px(self.logical_h))
    }

    fn apply(&mut self, action: HostAction) {
        match action {
            HostAction::None => {}
            HostAction::Redraw => self.needs_redraw = true,
            HostAction::Quit => self.running = false,
            HostAction::Dialog(d) => {
                let spec = self.state.dialog_spec(d);
                dialogs::show(d, spec, self.state.jobs.outbox());
            }
        }
    }

    fn free_slot(&mut self, conn: &mut Connection<Self>) -> Result<Option<usize>, String> {
        let (w, h) = self.phys_dims();
        let fits = |s: &ShmSlot| !s.busy && s.width == w && s.height == h;
        if let Some(i) = self.shm_slots.iter().position(fits) {
            return Ok(Some(i));
        }
        if self.shm_slots.len() < 2 {
            let i = self.shm_slots.len();
            self.shm_slots.push(ShmSlot::new(conn, self.shm, w, h, i)?);
            return Ok(Some(i));
        }
        let Some(i) = self.shm_slots.iter().position(|s| !s.busy) else {
            return Ok(None);
        };
        let slot = ShmSlot::new(conn, self.shm, w, h, i)?;
        std::mem::replace(&mut self.shm_slots[i], slot).destroy_wl(conn);
        Ok(Some(i))
    }

    fn draw_frame(&mut self, conn: &mut Connection<Self>) -> Result<(), String> {
        let Some(i) = self.free_slot(conn)? else {
            return Ok(());
        };
        self.needs_redraw = false;
        let (w, h) = self.phys_dims();
        let scale = self.scale();
        let slot = &mut self.shm_slots[i];
        self.renderer
            .render_into_bgra8(slot.as_mut_slice(), w, h, scale, &mut self.state);
        slot.busy = true;
        let buffer = slot.buffer;

        if let Some(vp) = self.viewport {
            vp.set_destination(conn, self.logical_w as i32, self.logical_h as i32);
        }
        self.surface
            .frame_with_cb(conn, |ctx| ctx.state.frame_pending = false);
        self.frame_pending = true;
        self.surface.attach(conn, Some(buffer), 0, 0);
        self.surface.damage_buffer(conn, 0, 0, w as i32, h as i32);
        self.surface.commit(conn);

        let title = self.state.window_title();
        if title != self.title {
            self.xdg_toplevel.set_title(conn, to_cstring(&title));
            self.title = title;
        }
        self.update_cursor(conn);
        Ok(())
    }

    fn update_cursor(&mut self, conn: &mut Connection<Self>) {
        use wp_cursor_shape_device_v1::Shape;
        let kind = self.state.cursor();
        let (Some(device), Some(pointer)) = (self.cursor_device, self.pointer) else {
            return;
        };
        if self.pointer_serial == 0 || self.cursor == Some(kind) {
            return;
        }
        self.cursor = Some(kind);
        let shape = match kind {
            CursorKind::Hidden => {
                pointer.set_cursor(conn, self.pointer_serial, None, 0, 0);
                return;
            }
            CursorKind::Default => Shape::Default,
            CursorKind::Pointer => Shape::Pointer,
            CursorKind::Crosshair => Shape::Crosshair,
            CursorKind::Grab => Shape::Grab,
            CursorKind::Grabbing => Shape::Grabbing,
            CursorKind::ResizeH => Shape::EwResize,
            CursorKind::ResizeV => Shape::NsResize,
            CursorKind::ResizeNwSe => Shape::NwseResize,
            CursorKind::ResizeNeSw => Shape::NeswResize,
            CursorKind::Text => Shape::Text,
        };
        device.set_shape(conn, self.pointer_serial, shape);
    }

    fn pointer_at(&mut self, x: f64, y: f64) {
        let action = self.state.on_pointer_move(x as f32, y as f32);
        self.apply(action);
    }

    fn send_key(&mut self, press: Press, repeat: bool) {
        if let Some(key) = press.key {
            let action = self.state.on_key_down(key, self.mods, repeat);
            self.apply(action);
        }
        if let Some(c) = press.text.filter(|_| !self.mods.ctrl && !self.mods.alt) {
            let action = self.state.on_text(c.encode_utf8(&mut [0; 4]));
            self.apply(action);
        }
    }

    fn release_keys(&mut self) {
        self.repeat = None;
        self.held.clear();
        self.raw_mods = 0;
        self.mods = Modifiers::default();
        self.state.on_focus_lost();
        self.needs_redraw = true;
    }

    /// Runs expired timers and returns how long the loop may sleep.
    fn run_timers(&mut self) -> Option<Duration> {
        let now = Instant::now();
        if self.state.tick(now) {
            self.needs_redraw = true;
        }
        if let (Some(r), Some(every)) = (&mut self.repeat, self.repeat_every)
            && r.next <= now
        {
            r.next = now + every;
            let press = r.press;
            self.send_key(press, true);
        }
        let repeat = self.repeat.as_ref().map(|r| r.next);
        let next = [self.state.next_deadline(), repeat]
            .into_iter()
            .flatten()
            .min();
        next.map(|t| t.saturating_duration_since(Instant::now()))
    }

    fn finish_drop(&mut self, conn: &mut Connection<Self>) {
        if self
            .dropped
            .as_ref()
            .is_some_and(|(_, done)| done.load(Ordering::Acquire))
            && let Some((offer, _)) = self.dropped.take()
        {
            offer.finish(conn);
            offer.destroy(conn);
        }
    }
}

pub fn run_gui(paths: &[PathBuf]) -> Result<(), String> {
    let mut conn: Connection<WaylandApp> = Connection::connect().map_err(|e| {
        format!("cannot connect to a Wayland display: {e}. Enki needs a Wayland session")
    })?;
    conn.blocking_roundtrip()
        .map_err(|e| format!("Wayland roundtrip failed: {e}"))?;

    let missing = |name: &str| {
        let name = name.to_string();
        move |e| format!("the compositor does not support {name}: {e}")
    };
    let compositor: WlCompositor = conn
        .bind_singleton(4..=6)
        .map_err(missing("wl_compositor"))?;
    let shm: WlShm = conn.bind_singleton(1..=1).map_err(missing("wl_shm"))?;
    let xdg_wm_base: XdgWmBase = conn
        .bind_singleton_with_cb(1..=6, |ctx: EventCtx<WaylandApp, XdgWmBase>| {
            if let xdg_wm_base::Event::Ping(serial) = ctx.event {
                ctx.proxy.pong(ctx.conn, serial);
            }
        })
        .map_err(missing("xdg_wm_base"))?;
    let viewporter: Option<WpViewporter> = conn.bind_singleton(1..=1).ok();
    let frac_mgr: Option<WpFractionalScaleManagerV1> = conn.bind_singleton(1..=1).ok();
    let deco_mgr: Option<ZxdgDecorationManagerV1> = conn.bind_singleton(1..=1).ok();
    let cursor_mgr: Option<WpCursorShapeManagerV1> = conn.bind_singleton(1..=1).ok();
    let seat: Option<WlSeat> = conn.bind_singleton_with_cb(5..=9, on_seat_event).ok();
    let data_mgr: Option<WlDataDeviceManager> = conn.bind_singleton(3..=3).ok();
    if let (Some(mgr), Some(seat)) = (data_mgr, seat) {
        mgr.get_data_device_with_cb(&mut conn, seat, on_data_event);
    }

    let surface = compositor.create_surface_with_cb(&mut conn, |ctx| {
        if let wl_surface::Event::PreferredBufferScale(n) = ctx.event
            && ctx.state.frac_scale.is_none()
            && ctx.state.viewport.is_some()
        {
            ctx.state.scale_120 = n.max(1) as u32 * 120;
            ctx.state.needs_redraw = true;
        }
    });
    let viewport = viewporter.map(|vp| vp.get_viewport(&mut conn, surface));
    let frac_scale = frac_mgr.filter(|_| viewport.is_some()).map(|fm| {
        fm.get_fractional_scale_with_cb(&mut conn, surface, |ctx| {
            if let wp_fractional_scale_v1::Event::PreferredScale(s) = ctx.event {
                ctx.state.scale_120 = s.max(60);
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
        xdg_toplevel::Event::Configure(c) if c.width > 0 && c.height > 0 => {
            ctx.state.logical_w = c.width as u32;
            ctx.state.logical_h = c.height as u32;
        }
        xdg_toplevel::Event::Close => {
            let action = ctx.state.state.request_quit();
            ctx.state.apply(action);
        }
        _ => {}
    });
    xdg_toplevel.set_app_id(&mut conn, to_cstring(APP_ID));
    xdg_toplevel.set_title(&mut conn, to_cstring(APP_NAME));
    xdg_toplevel.set_min_size(&mut conn, 760, 500);
    let decoration = deco_mgr.map(|dm| {
        let dec = dm.get_toplevel_decoration(&mut conn, xdg_toplevel);
        dec.set_mode(&mut conn, zxdg_toplevel_decoration_v1::Mode::ServerSide);
        dec
    });
    surface.commit(&mut conn);

    let wake_fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)
        .map_err(|e| format!("eventfd failed: {e}"))?;
    let remote = wake_fd
        .try_clone()
        .map_err(|e| format!("eventfd clone failed: {e}"))?;
    let mut state = DarkroomState::with_config(detect_theme_mode(), Config::load());
    state.jobs.set_waker(Arc::new(move || {
        let _ = rustix::io::write(&remote, &1u64.to_ne_bytes());
    }));
    if !paths.is_empty() {
        state.open_or_report(paths);
    }

    let mut app = WaylandApp {
        shm,
        surface,
        viewport,
        frac_scale,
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
        frame_pending: false,
        running: true,
        title: APP_NAME.to_string(),
        pointer_serial: 0,
        cursor: None,
        axis: Axis::default(),
        keymap: Keymap::default(),
        raw_mods: 0,
        group: 0,
        mods: Modifiers::default(),
        held: HashMap::new(),
        repeat: None,
        repeat_every: Some(Duration::from_millis(33)),
        repeat_delay: Duration::from_millis(400),
        drag: None,
        dropped: None,
        state,
        renderer: UiRenderer::new(),
    };

    let result = event_loop(&mut conn, &mut app, &wake_fd);
    app.state.request_quit();
    result
}

fn event_loop(
    conn: &mut Connection<WaylandApp>,
    app: &mut WaylandApp,
    wake: &OwnedFd,
) -> Result<(), String> {
    let mut watch = SaveWatch::new();
    while app.running {
        if let Some(w) = &mut watch {
            w.follow(app.state.current_path.as_deref());
        }
        let sleep = app.run_timers();
        if app.configured && app.needs_redraw && !app.frame_pending {
            app.draw_frame(conn)?;
        }
        app.update_cursor(conn);
        conn.flush(IoMode::Blocking)
            .map_err(|e| format!("lost the Wayland connection: {e}"))?;

        // Painting can start timers, e.g. the delayed full-detail pass.
        let sleep = match (sleep, app.state.next_deadline()) {
            (a, Some(t)) => {
                let b = t.saturating_duration_since(Instant::now());
                Some(a.map_or(b, |a| a.min(b)))
            }
            (a, None) => a,
        };
        let timeout = sleep.map(|d| {
            let d = d + Duration::from_micros(500);
            Timespec {
                tv_sec: d.as_secs() as _,
                tv_nsec: d.subsec_nanos() as _,
            }
        });
        // SAFETY: `conn` stays open and is not replaced while `conn_fd` is in use.
        let conn_fd = unsafe { BorrowedFd::borrow_raw(conn.as_raw_fd()) };
        let mut fds = vec![
            PollFd::new(&conn_fd, PollFlags::IN),
            PollFd::from_borrowed_fd(wake.as_fd(), PollFlags::IN),
        ];
        fds.extend(watch.iter().map(|w| PollFd::new(&w.fd, PollFlags::IN)));
        match poll(&mut fds, timeout.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(format!("poll failed: {e}")),
        }
        if !fds[1].revents().is_empty() {
            let _ = rustix::io::read(wake, &mut [0u8; 8]);
            if app.state.on_wake() {
                app.needs_redraw = true;
            }
            app.finish_drop(conn);
        }
        let saved = fds.get(2).is_some_and(|f| !f.revents().is_empty());
        if saved && watch.as_ref().is_some_and(SaveWatch::saved) && app.state.sync_from_disk() {
            app.needs_redraw = true;
        }
        match conn.recv_events(IoMode::NonBlocking) {
            Ok(()) => conn.dispatch_events(app),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(format!("lost the Wayland connection: {e}")),
        }
    }
    Ok(())
}

fn on_seat_event(ctx: EventCtx<WaylandApp, WlSeat>) {
    let wl_seat::Event::Capabilities(caps) = ctx.event else {
        return;
    };
    let app = ctx.state;
    if !caps.contains(wl_seat::Capability::Pointer) {
        if let Some(d) = app.cursor_device.take() {
            d.destroy(ctx.conn);
        }
        if let Some(p) = app.pointer.take() {
            p.release(ctx.conn);
        }
    } else if app.pointer.is_none() {
        let p = ctx.proxy.get_pointer_with_cb(ctx.conn, on_pointer_event);
        app.cursor_device = app.cursor_mgr.map(|m| m.get_pointer(ctx.conn, p));
        app.pointer = Some(p);
    }
    if !caps.contains(wl_seat::Capability::Keyboard) {
        if let Some(k) = app.keyboard.take() {
            k.release(ctx.conn);
            app.release_keys();
        }
    } else if app.keyboard.is_none() {
        let k = ctx.proxy.get_keyboard_with_cb(ctx.conn, on_keyboard_event);
        app.keyboard = Some(k);
    }
}

fn on_pointer_event(ctx: EventCtx<WaylandApp, WlPointer>) {
    let app = ctx.state;
    match ctx.event {
        wl_pointer::Event::Enter(a) => {
            app.pointer_serial = a.serial;
            app.cursor = None;
            app.pointer_at(a.surface_x.as_f64(), a.surface_y.as_f64());
        }
        wl_pointer::Event::Leave(_) => {
            let action = app.state.on_pointer_leave();
            app.apply(action);
        }
        wl_pointer::Event::Motion(a) => {
            app.pointer_at(a.surface_x.as_f64(), a.surface_y.as_f64());
        }
        wl_pointer::Event::Button(a) => {
            let button = match a.button {
                BTN_LEFT => MouseButton::Left,
                BTN_RIGHT => MouseButton::Right,
                BTN_MIDDLE => MouseButton::Middle,
                _ => return,
            };
            let action = match a.state {
                wl_pointer::ButtonState::Pressed => app.state.on_pointer_down(button),
                _ => app.state.on_pointer_up(),
            };
            app.apply(action);
        }
        wl_pointer::Event::Axis(a) => {
            let i = (a.axis == wl_pointer::Axis::VerticalScroll) as usize;
            app.axis.distance[i] += a.value.as_f64() as f32;
        }
        wl_pointer::Event::AxisDiscrete(a) => {
            let i = (a.axis == wl_pointer::Axis::VerticalScroll) as usize;
            app.axis.notches[i] += a.discrete as f32;
        }
        wl_pointer::Event::AxisValue120(a) => {
            let i = (a.axis == wl_pointer::Axis::VerticalScroll) as usize;
            app.axis.notches[i] += a.value120 as f32 / 120.0;
        }
        wl_pointer::Event::Frame => {
            let a = std::mem::take(&mut app.axis);
            let steps = |i: usize| match a.notches[i] {
                0.0 => a.distance[i] / NOTCH,
                n => n,
            };
            let action = app.state.on_scroll(steps(0), steps(1));
            app.apply(action);
        }
        _ => {}
    }
}

fn on_keyboard_event(ctx: EventCtx<WaylandApp, WlKeyboard>) {
    let app = ctx.state;
    match ctx.event {
        wl_keyboard::Event::Keymap(k) if k.format == wl_keyboard::KeymapFormat::XkbV1 => {
            if let Some(text) = read_keymap(&k.fd, k.size as usize) {
                app.keymap = Keymap::parse(&text);
            }
        }
        wl_keyboard::Event::Enter(_) => {
            let theme = detect_theme_mode();
            if app.state.theme != theme {
                app.state.theme = theme;
                app.needs_redraw = true;
            }
            app.needs_redraw |= app.state.sync_from_disk();
        }
        wl_keyboard::Event::Leave(_) => app.release_keys(),
        wl_keyboard::Event::RepeatInfo(r) => {
            app.repeat_every = (r.rate > 0).then(|| Duration::from_secs_f32(1.0 / r.rate as f32));
            app.repeat_delay = Duration::from_millis(r.delay.max(0) as u64);
        }
        wl_keyboard::Event::Modifiers(m) => {
            app.raw_mods = m.mods_depressed | m.mods_latched | m.mods_locked;
            app.group = m.group;
            app.mods = Modifiers {
                shift: app.raw_mods & 1 != 0,
                ctrl: app.raw_mods & 4 != 0,
                alt: app.raw_mods & 8 != 0,
            };
            let action = app.state.set_modifiers(app.mods);
            app.apply(action);
        }
        wl_keyboard::Event::Key(k) if k.state == wl_keyboard::KeyState::Pressed => {
            let press = app.keymap.press(k.key, app.raw_mods, app.group);
            if let Some(key) = press.key {
                app.held.insert(k.key, key);
            }
            app.repeat = (press.key.is_some() || press.text.is_some()).then(|| Repeat {
                code: k.key,
                press,
                next: Instant::now() + app.repeat_delay,
            });
            app.send_key(press, false);
        }
        wl_keyboard::Event::Key(k) if k.state == wl_keyboard::KeyState::Released => {
            if app.repeat.as_ref().is_some_and(|r| r.code == k.key) {
                app.repeat = None;
            }
            if let Some(key) = app.held.remove(&k.key) {
                let action = app.state.on_key_up(key);
                app.apply(action);
            }
        }
        _ => {}
    }
}

/// Copies the NUL-terminated keymap out of the compositor's shared memory.
fn read_keymap(fd: &OwnedFd, size: usize) -> Option<String> {
    if size == 0 || size > 16 << 20 {
        return None;
    }
    let mut bytes = vec![0u8; size];
    let mut done = 0;
    while done < size {
        match rustix::io::pread(fd, &mut bytes[done..], done as u64) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return None,
        }
    }
    let end = bytes[..done].iter().position(|b| *b == 0).unwrap_or(done);
    Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

fn on_data_event(ctx: EventCtx<WaylandApp, WlDataDevice>) {
    use wl_data_device_manager::DndAction;
    let app = ctx.state;
    match ctx.event {
        wl_data_device::Event::DataOffer(offer) => {
            let new = Drag {
                offer,
                files: false,
            };
            if let Some(old) = app.drag.replace(new) {
                old.offer.destroy(ctx.conn);
            }
            ctx.conn.set_callback_for(offer, |ctx| {
                if let wl_data_offer::Event::Offer(mime) = ctx.event
                    && mime.as_c_str() == URI_LIST
                    && let Some(d) = ctx.state.drag.as_mut().filter(|d| d.offer == ctx.proxy)
                {
                    d.files = true;
                }
            });
        }
        wl_data_device::Event::Enter(e) => {
            if let Some(d) = app.drag.as_ref().filter(|d| Some(d.offer.id()) == e.id) {
                let mime = d.files.then(|| URI_LIST.to_owned());
                d.offer.accept(ctx.conn, e.serial, mime);
                if d.files {
                    let copy = DndAction::Copy;
                    d.offer.set_actions(ctx.conn, copy, copy);
                }
            }
        }
        wl_data_device::Event::Leave => {
            if let Some(d) = app.drag.take() {
                d.offer.destroy(ctx.conn);
            }
        }
        wl_data_device::Event::Drop => {
            let Some(d) = app.drag.take() else {
                return;
            };
            if !d.files || app.dropped.is_some() {
                d.offer.destroy(ctx.conn);
                return;
            }
            let Ok((reader, writer)) = pipe_with(PipeFlags::CLOEXEC) else {
                d.offer.destroy(ctx.conn);
                return;
            };
            d.offer.receive(ctx.conn, URI_LIST.to_owned(), writer);
            let done = Arc::new(AtomicBool::new(false));
            app.dropped = Some((d.offer, done.clone()));
            let out = app.state.jobs.outbox();
            thread::spawn(move || {
                let mut text = Vec::new();
                let _ = File::from(reader).take(1 << 20).read_to_end(&mut text);
                done.store(true, Ordering::Release);
                out.send(Done::Dropped(parse_uri_list(&text)));
            });
        }
        wl_data_device::Event::Selection(_) => {
            if let Some(d) = app.drag.take() {
                d.offer.destroy(ctx.conn);
            }
        }
        _ => {}
    }
}

/// Local paths from a `text/uri-list` payload.
fn parse_uri_list(text: &[u8]) -> Vec<PathBuf> {
    text.split(|b| *b == b'\n')
        .filter_map(|line| {
            let line = line.trim_ascii();
            let rest = line.strip_prefix(b"file://")?;
            let path = &rest[rest.iter().position(|b| *b == b'/')?..];
            let mut out = Vec::with_capacity(path.len());
            let mut i = 0;
            while i < path.len() {
                let hex = path.get(i + 1..i + 3).filter(|_| path[i] == b'%');
                let byte = hex
                    .and_then(|h| std::str::from_utf8(h).ok())
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                out.push(byte.unwrap_or(path[i]));
                i += if byte.is_some() { 3 } else { 1 };
            }
            Some(PathBuf::from(OsString::from_vec(out)))
        })
        .collect()
}

fn to_cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_uris_become_paths() {
        let list =
            b"# comment\r\nfile:///a%20b/%E5%A4%8F.jpg\r\nfile://host/c%zz.png\r\nhttps://x/y\r\n";
        let got = parse_uri_list(list);
        let want = ["/a b/夏.jpg", "/c%zz.png"].map(PathBuf::from);
        assert_eq!(got, want);
    }
}
