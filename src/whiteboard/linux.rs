use super::{
    server::{get_display_rects, send_feedback, Ripple, EVENT_PROXY},
    win_linux::{
        canvas_point_to_display_norm, draw_annotations, draw_host_toolbar, draw_text, FontSet,
    },
    Cursor, CustomEvent,
};
use crate::annotation::{
    AnnotationAction, AnnotationCommand, AnnotationKind, AnnotationRole, AnnotationStore,
    HostDraftState, HostTool, HostToolbarState, ToolbarHit, WhiteboardFeedback,
};
use hbb_common::{bail, log, tokio::sync::mpsc::unbounded_channel, ResultType};
use softbuffer::{Context, Surface};
use std::{
    collections::HashMap,
    ffi::{c_int, c_short, c_ulong, c_ushort},
    num::NonZeroU32,
    sync::Arc,
    time::Instant,
};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, PixmapMut, Stroke, Transform};
use winit::raw_window_handle::{
    DisplayHandle, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    platform::x11::{WindowAttributesExtX11, WindowType},
    window::{Window, WindowId, WindowLevel},
};

enum _XDisplay {}
type Display = _XDisplay;

type XID = c_ulong;
type XserverRegion = XID;

#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct XRectangle {
    pub x: c_short,
    pub y: c_short,
    pub width: c_ushort,
    pub height: c_ushort,
}

#[link(name = "Xfixes")]
extern "C" {
    fn XFixesCreateRegion(
        dpy: *mut Display,
        rectangles: *mut XRectangle,
        nrectangles: c_int,
    ) -> XserverRegion;
    fn XFixesDestroyRegion(dpy: *mut Display, region: XserverRegion) -> ();
    fn XFixesSetWindowShapeRegion(
        dpy: *mut Display,
        win: XID,
        shape_kind: c_int,
        x_off: c_int,
        y_off: c_int,
        region: XserverRegion,
    ) -> ();
}

const SHAPE_INPUT: std::ffi::c_int = 2;

fn set_x11_passthrough(window: &Arc<Window>, passthrough: bool) {
    let (Ok(display), Ok(rwh)) = (window.display_handle(), window.window_handle()) else {
        return;
    };
    if let (RawWindowHandle::Xlib(xlib_window), RawDisplayHandle::Xlib(xlib_display)) =
        (rwh.as_raw(), display.as_raw())
    {
        unsafe {
            let xwindow = xlib_window.window;
            if let Some(display_ptr) = xlib_display.display {
                let xdisplay = display_ptr.as_ptr() as *mut Display;
                let region = if passthrough {
                    XFixesCreateRegion(xdisplay, std::ptr::null_mut(), 0)
                } else {
                    let sz = window.inner_size();
                    let mut rect = XRectangle {
                        x: 0,
                        y: 0,
                        width: sz.width.min(u16::MAX as u32) as c_ushort,
                        height: sz.height.min(u16::MAX as u32) as c_ushort,
                    };
                    XFixesCreateRegion(xdisplay, &mut rect, 1)
                };
                if region != 0 {
                    XFixesSetWindowShapeRegion(xdisplay, xwindow, SHAPE_INPUT, 0, 0, region);
                    XFixesDestroyRegion(xdisplay, region);
                }
            }
        }
    }
    let _ = window.set_cursor_hittest(!passthrough);
}

fn get_display_from_xwayland() -> Option<String> {
    if let Ok(output) = crate::platform::run_cmds("pgrep -a Xwayland") {
        if output.contains("Xwayland") {
            if let Some(display) = output.split_whitespace().nth(2) {
                if display.starts_with(':') {
                    return Some(display.to_string());
                }
            }
        }
    }
    None
}

fn preset_env() -> bool {
    if crate::platform::is_x11() {
        return true;
    }
    if let Some(display) = get_display_from_xwayland() {
        std::env::set_var("DISPLAY", display);
        std::env::remove_var("WAYLAND_DISPLAY");
        return true;
    }
    false
}

pub fn is_supported() -> bool {
    crate::platform::is_x11() || get_display_from_xwayland().is_some()
}

pub fn run() {
    if !preset_env() {
        return;
    }

    let event_loop = match EventLoop::<(String, CustomEvent)>::with_user_event().build() {
        Ok(el) => el,
        Err(e) => {
            log::error!("Failed to create event loop: {}", e);
            return;
        }
    };

    let event_loop_proxy = event_loop.create_proxy();
    EVENT_PROXY.write().unwrap().replace(event_loop_proxy);

    let (tx_exit, rx_exit) = unbounded_channel();
    std::thread::spawn(move || {
        super::server::start_ipc(rx_exit);
    });

    let mut app = match WhiteboardApplication::new(&event_loop) {
        Ok(app) => app,
        Err(e) => {
            log::error!("Failed to create whiteboard application: {}", e);
            tx_exit.send(()).ok();
            return;
        }
    };

    if let Err(e) = event_loop.run_app(&mut app) {
        log::error!("Failed to run app: {}", e);
        tx_exit.send(()).ok();
        return;
    }
}

struct WindowState {
    window: Arc<Window>,
    // NOTE: This surface must be dropped before the `Window`.
    surface: Surface<DisplayHandle<'static>, Arc<Window>>,
    ripples: Vec<Ripple>,
    last_cursors: HashMap<String, Cursor>,
}

struct ToolbarWindowState {
    window: Arc<Window>,
    surface: Surface<DisplayHandle<'static>, Arc<Window>>,
}

struct WhiteboardApplication {
    windows: Vec<WindowState>,
    toolbar_win: Option<ToolbarWindowState>,
    // Drawing context.
    context: Option<Context<DisplayHandle<'static>>>,
    fonts: FontSet,
    display_rects: Vec<(i32, i32, u32, u32)>,
    canvas_origin: (i32, i32),
    annotations: AnnotationStore,
    toolbar: HostToolbarState,
    draft: HostDraftState,
    last_canvas_pos: (f32, f32),
    last_toolbar_pos: (f32, f32),
    close_requested: bool,
}

impl WhiteboardApplication {
    fn new<T>(event_loop: &EventLoop<T>) -> ResultType<Self> {
        let context = match Context::new(unsafe {
            std::mem::transmute::<DisplayHandle<'_>, DisplayHandle<'static>>(
                event_loop.display_handle()?,
            )
        }) {
            Ok(ctx) => Some(ctx),
            Err(e) => {
                bail!("Failed to create context: {}", e);
            }
        };
        let fonts = FontSet::load();
        Ok(Self {
            windows: Vec::new(),
            toolbar_win: None,
            context,
            fonts,
            display_rects: Vec::new(),
            canvas_origin: (0, 0),
            annotations: AnnotationStore::default(),
            toolbar: HostToolbarState::default(),
            draft: HostDraftState::default(),
            last_canvas_pos: (0.0, 0.0),
            last_toolbar_pos: (0.0, 0.0),
            close_requested: false,
        })
    }

    fn sync_toolbar(&mut self) {
        let interactive = self.toolbar.is_canvas_interactive();
        if let Some(state) = self.windows.first() {
            set_x11_passthrough(&state.window, !interactive);
        }
        let Some(tw) = self.toolbar_win.as_ref() else {
            return;
        };
        if !self.toolbar.visible {
            tw.window.set_visible(false);
            return;
        }
        let scale = tw.window.scale_factor().max(1.0);
        let (bw, bh) = self.toolbar.current_size();
        let pw = (bw as f64 * scale).round() as u32;
        let ph = (bh as f64 * scale).round() as u32;
        let _ = tw.window.request_inner_size(PhysicalSize::new(pw.max(1), ph.max(1)));
        let primary = self.display_rects.first().copied().unwrap_or((0, 0, 1280, 720));
        let px = self.canvas_origin.0 + primary.0 + ((primary.2 as i32 - pw as i32) / 2);
        let py = self.canvas_origin.1 + primary.1 + (8.0 * scale) as i32;
        tw.window.set_outer_position(PhysicalPosition::new(px, py));
        tw.window.set_visible(true);
        let _ = tw.window.set_cursor_hittest(true);
        tw.window.request_redraw();
    }
}

impl ApplicationHandler<(String, CustomEvent)> for WhiteboardApplication {
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, (k, evt): (String, CustomEvent)) {
        match evt {
            CustomEvent::Cursor(cursor) => {
                if let Some(state) = self.windows.first_mut() {
                    if cursor.btns != 0 {
                        state.ripples.push(Ripple {
                            x: cursor.x,
                            y: cursor.y,
                            start_time: Instant::now(),
                        });
                    }
                    state.last_cursors.insert(k, cursor);
                    state.window.request_redraw();
                }
            }
            CustomEvent::Annotation(cmd) => {
                if matches!(cmd.action, AnnotationAction::Upsert)
                    && cmd
                        .shape
                        .as_ref()
                        .map(|s| s.kind == AnnotationKind::Text && s.role == AnnotationRole::Controlled)
                        .unwrap_or(false)
                {
                    self.draft.text_pin = None;
                }
                if matches!(cmd.action, AnnotationAction::ClearAll) {
                    self.draft.cancel();
                }
                self.annotations.apply(&cmd);
                if let Some(state) = self.windows.first() {
                    state.window.request_redraw();
                }
            }
            CustomEvent::HostToolbar {
                visible,
                expanded,
                has_remote_activity,
            } => {
                self.toolbar.visible = visible;
                self.toolbar.expanded = expanded;
                self.toolbar.has_remote_activity = has_remote_activity;
                if !visible || !expanded {
                    self.toolbar.tool = HostTool::Passthrough;
                    self.draft.cancel();
                }
                self.sync_toolbar();
            }
            CustomEvent::ClearTextPin => {
                self.draft.text_pin = None;
            }
            CustomEvent::Clear => {
                if k.ends_with("-annotation") {
                    self.annotations.shapes.clear();
                    self.draft.cancel();
                    self.toolbar.visible = false;
                    self.toolbar.expanded = false;
                    self.toolbar.tool = HostTool::Passthrough;
                    self.sync_toolbar();
                } else if let Some(state) = self.windows.first_mut() {
                    state.last_cursors.remove(&k);
                }
            }
            CustomEvent::Exit => {
                self.close_requested = true;
            }
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let ((x, y, w, h), rects) = match get_display_rects() {
            Ok(r) => r,
            Err(err) => {
                log::error!("Failed to get displays rect: {}", err);
                self.close_requested = true;
                return;
            }
        };
        self.canvas_origin = (x, y);
        self.display_rects = rects;

        let window_attributes = Window::default_attributes()
            .with_title("RustDesk whiteboard")
            .with_inner_size(PhysicalSize::new(w, h))
            .with_position(PhysicalPosition::new(x, y))
            .with_decorations(false)
            .with_transparent(true)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_x11_window_type(vec![WindowType::Dock])
            .with_override_redirect(true);

        let window = match event_loop.create_window(window_attributes) {
            Ok(window) => Arc::new(window),
            Err(e) => {
                log::error!("Failed to create window: {}", e);
                self.close_requested = true;
                return;
            }
        };

        set_x11_passthrough(&window, true);

        let Some(ctx) = self.context.as_ref() else {
            self.close_requested = true;
            return;
        };

        let surface = match Surface::new(ctx, window.clone()) {
            Ok(s) => s,
            Err(e) => {
                log::error!("Failed to create surface: {}", e);
                self.close_requested = true;
                return;
            }
        };

        let state = WindowState {
            window,
            surface,
            ripples: Vec::new(),
            last_cursors: HashMap::new(),
        };

        self.windows.push(state);

        let (tw, th) = self.toolbar.current_size();
        let tb_attrs = Window::default_attributes()
            .with_title("RustDesk annotation toolbar")
            .with_inner_size(PhysicalSize::new(tw as u32, th as u32))
            .with_decorations(false)
            .with_transparent(true)
            .with_visible(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_x11_window_type(vec![WindowType::Dock])
            .with_override_redirect(true);
        if let Ok(tb_win) = event_loop.create_window(tb_attrs) {
            let tb_win = Arc::new(tb_win);
            if let Ok(tb_surface) = Surface::new(ctx, tb_win.clone()) {
                self.toolbar_win = Some(ToolbarWindowState {
                    window: tb_win,
                    surface: tb_surface,
                });
            }
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let is_toolbar = self
            .toolbar_win
            .as_ref()
            .map(|t| t.window.id() == window_id)
            .unwrap_or(false);

        match event {
            WindowEvent::CloseRequested => {
                self.close_requested = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                if is_toolbar {
                    let scale = self
                        .toolbar_win
                        .as_ref()
                        .map(|t| t.window.scale_factor().max(1.0))
                        .unwrap_or(1.0);
                    self.last_toolbar_pos =
                        ((position.x / scale) as f32, (position.y / scale) as f32);
                } else {
                    self.last_canvas_pos = (position.x as f32, position.y as f32);
                    if self.draft.active_shape.is_some() {
                        if let Some(state) = self.windows.first() {
                            let sz = state.window.inner_size();
                            let (_, nx, ny) = canvas_point_to_display_norm(
                                &self.display_rects,
                                self.last_canvas_pos.0,
                                self.last_canvas_pos.1,
                                sz.width,
                                sz.height,
                            );
                            if self.draft.update_drag(nx, ny) {
                                state.window.request_redraw();
                            }
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if is_toolbar {
                    if state == ElementState::Pressed {
                        if let Some(hit) = self
                            .toolbar
                            .hit_test(self.last_toolbar_pos.0, self.last_toolbar_pos.1)
                        {
                            match hit {
                                ToolbarHit::ExpandCollapsed => {
                                    self.toolbar.expanded = true;
                                    self.toolbar.has_remote_activity = false;
                                    self.sync_toolbar();
                                    send_feedback(WhiteboardFeedback::ToolbarExpanded(true));
                                }
                                ToolbarHit::Tool(t) => {
                                    self.toolbar.tool = t;
                                    if t == HostTool::Passthrough {
                                        self.draft.cancel();
                                    }
                                    self.sync_toolbar();
                                }
                                ToolbarHit::Color(idx) => {
                                    self.toolbar.color_idx = idx;
                                    if let Some(tw) = &self.toolbar_win {
                                        tw.window.request_redraw();
                                    }
                                }
                                ToolbarHit::Undo => {
                                    let cmd = AnnotationCommand {
                                        action: AnnotationAction::Undo,
                                        role: AnnotationRole::Controlled,
                                        shape: None,
                                        shapes: vec![],
                                        active: true,
                                    };
                                    self.annotations.apply(&cmd);
                                    send_feedback(WhiteboardFeedback::HostCommand(cmd));
                                }
                                ToolbarHit::ClearAll => {
                                    self.draft.cancel();
                                    let cmd = AnnotationCommand {
                                        action: AnnotationAction::ClearAll,
                                        role: AnnotationRole::Controlled,
                                        shape: None,
                                        shapes: vec![],
                                        active: true,
                                    };
                                    self.annotations.apply(&cmd);
                                    send_feedback(WhiteboardFeedback::HostCommand(cmd));
                                }
                                ToolbarHit::Collapse => {
                                    self.draft.cancel();
                                    self.toolbar.expanded = false;
                                    self.toolbar.tool = HostTool::Passthrough;
                                    self.sync_toolbar();
                                    send_feedback(WhiteboardFeedback::ToolbarExpanded(false));
                                }
                            }
                        }
                    }
                } else if self.toolbar.is_canvas_interactive() {
                    if let Some(win_state) = self.windows.first() {
                        let sz = win_state.window.inner_size();
                        let (display, nx, ny) = canvas_point_to_display_norm(
                            &self.display_rects,
                            self.last_canvas_pos.0,
                            self.last_canvas_pos.1,
                            sz.width,
                            sz.height,
                        );
                        match state {
                            ElementState::Pressed => {
                                if let Some(fb) = self.draft.begin_drag(
                                    self.toolbar.tool,
                                    display,
                                    nx,
                                    ny,
                                    self.toolbar.current_color(),
                                ) {
                                    send_feedback(fb);
                                }
                                win_state.window.request_redraw();
                            }
                            ElementState::Released => {
                                if let Some(shape) = self.draft.finish_drag() {
                                    let cmd = AnnotationCommand {
                                        action: AnnotationAction::Upsert,
                                        role: AnnotationRole::Controlled,
                                        shape: Some(shape),
                                        shapes: vec![],
                                        active: true,
                                    };
                                    self.annotations.apply(&cmd);
                                    send_feedback(WhiteboardFeedback::HostCommand(cmd));
                                }
                                win_state.window.request_redraw();
                            }
                        }
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
                    && self.toolbar.tool != HostTool::Passthrough
                {
                    self.draft.cancel();
                    self.toolbar.tool = HostTool::Passthrough;
                    self.sync_toolbar();
                }
            }
            WindowEvent::RedrawRequested => {
                if is_toolbar {
                    if self.toolbar.visible {
                        if let Some(tw) = self.toolbar_win.as_mut() {
                            let sz = tw.window.inner_size();
                            if let (Some(w), Some(h)) =
                                (NonZeroU32::new(sz.width), NonZeroU32::new(sz.height))
                            {
                                if tw.surface.resize(w, h).is_ok() {
                                    if let Ok(mut buf) = tw.surface.buffer_mut() {
                                        if let Some(mut pixmap) = PixmapMut::from_bytes(
                                            bytemuck::cast_slice_mut(&mut buf),
                                            w.get(),
                                            h.get(),
                                        ) {
                                            pixmap.fill(Color::TRANSPARENT);
                                            draw_host_toolbar(
                                                &mut pixmap,
                                                &self.fonts,
                                                &self.toolbar,
                                                tw.window.scale_factor() as f32,
                                            );
                                        }
                                        tw.window.pre_present_notify();
                                        let _ = buf.present();
                                    }
                                }
                            }
                        }
                    }
                    return;
                }
                let interactive = self.toolbar.is_canvas_interactive();
                let Some(state) = self.windows.iter_mut().find(|w| w.window.id() == window_id)
                else {
                    log::error!("No window found for id: {:?}", window_id);
                    return;
                };
                if let Err(err) = state.draw(
                    &self.fonts,
                    &self.display_rects,
                    &self.annotations.shapes,
                    &self.draft,
                    interactive,
                ) {
                    log::error!("Failed to draw window: {}", err);
                }
            }
            _ => (),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if !self.close_requested {
            for state in self.windows.iter() {
                state.window.request_redraw();
            }
            if self.toolbar.visible {
                if let Some(tw) = &self.toolbar_win {
                    tw.window.request_redraw();
                }
            }
        } else {
            event_loop.exit();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.toolbar_win = None;
        self.windows.clear();
        self.context = None;
    }
}

impl WindowState {
    fn draw(
        &mut self,
        fonts: &FontSet,
        display_rects: &[(i32, i32, u32, u32)],
        shapes: &[crate::annotation::AnnotationShape],
        draft: &HostDraftState,
        interactive: bool,
    ) -> ResultType<()> {
        let (width, height) = {
            let size = self.window.inner_size();
            (size.width, size.height)
        };

        let (Some(width), Some(height)) = (NonZeroU32::new(width), NonZeroU32::new(height)) else {
            bail!("Invalid window size, {width}x{height}")
        };
        if let Err(e) = self.surface.resize(width, height) {
            bail!("Failed to resize surface: {}", e);
        }

        let mut buffer = match self.surface.buffer_mut() {
            Ok(buf) => buf,
            Err(e) => {
                bail!("Failed to get buffer: {}", e);
            }
        };

        let Some(mut pixmap) = PixmapMut::from_bytes(
            bytemuck::cast_slice_mut(&mut buffer),
            width.get(),
            height.get(),
        ) else {
            bail!("Failed to create pixmap from buffer");
        };
        pixmap.fill(Color::TRANSPARENT);

        Ripple::retain_active(&mut self.ripples);
        for ripple in &self.ripples {
            let (radius, alpha) = ripple.get_radius_alpha();

            let mut ripple_paint = Paint::default();
            // Note: The real color is bgra here.
            ripple_paint.set_color_rgba8(64, 64, 255, (alpha * 128.0) as u8);
            ripple_paint.anti_alias = true;

            let mut ripple_pb = PathBuilder::new();
            ripple_pb.push_circle(ripple.x, ripple.y, radius);
            if let Some(path) = ripple_pb.finish() {
                pixmap.fill_path(
                    &path,
                    &ripple_paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }

        for cursor in self.last_cursors.values() {
            let (x, y) = (cursor.x, cursor.y);
            let size = 1.5f32;

            let mut pb = PathBuilder::new();
            pb.move_to(x, y);
            pb.line_to(x, y + 16.0 * size);
            pb.line_to(x + 4.0 * size, y + 13.0 * size);
            pb.line_to(x + 7.0 * size, y + 20.0 * size);
            pb.line_to(x + 9.0 * size, y + 19.0 * size);
            pb.line_to(x + 6.0 * size, y + 12.0 * size);
            pb.line_to(x + 11.0 * size, y + 12.0 * size);
            pb.close();

            if let Some(path) = pb.finish() {
                let mut arrow_paint = Paint::default();
                let rgba = super::argb_to_rgba(cursor.argb);
                arrow_paint.set_color_rgba8(rgba.2, rgba.1, rgba.0, rgba.3);
                arrow_paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &arrow_paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );

                let mut black_paint = Paint::default();
                black_paint.set_color_rgba8(0, 0, 0, 255);
                black_paint.anti_alias = true;
                let mut stroke = Stroke::default();
                stroke.width = 1.0f32;
                pixmap.stroke_path(&path, &black_paint, &stroke, Transform::identity(), None);

                if let Some(face) = fonts.primary.as_ref() {
                    draw_text(
                        &mut pixmap,
                        face,
                        &cursor.text,
                        x + 24.0 * size,
                        y + 24.0 * size,
                        &arrow_paint,
                        14.0f32,
                    );
                }
            }
        }

        draw_annotations(&mut pixmap, fonts, display_rects, shapes, draft);

        self.window.pre_present_notify();

        if let Err(e) = buffer.present() {
            log::error!("Failed to present buffer: {}", e);
        }

        self.window.set_cursor_hittest(interactive).ok();

        Ok(())
    }
}
