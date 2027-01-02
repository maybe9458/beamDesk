use super::{
    server::{send_feedback, EVENT_PROXY},
    Cursor, CustomEvent, Ripple,
};
use crate::annotation::{
    AnnotationAction, AnnotationCommand, AnnotationKind, AnnotationRole, AnnotationShape,
    AnnotationStore, HostDraftState, HostTool, HostToolbarState, PendingTextPin, ToolbarHit,
    WhiteboardFeedback, TOOLBAR_COLORS,
};
use core_graphics::context::CGContextRef;
use foreign_types::ForeignTypeRef;
use hbb_common::{bail, log, ResultType};
use objc::{class, msg_send, runtime::Object, sel, sel_impl};
use piet::{
    kurbo::{BezPath, Circle, Line, Point, Rect, RoundedRect},
    FontFamily, RenderContext, Text, TextLayout, TextLayoutBuilder,
};
use piet_coregraphics::{CoreGraphicsContext, CoreGraphicsTextLayout};
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    sync::Arc,
    time::{Duration, Instant},
};
use tao::{
    dpi::{LogicalPosition, LogicalSize, PhysicalPosition},
    event::{ElementState, Event, MouseButton, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder},
    keyboard::KeyCode,
    platform::macos::MonitorHandleExtMacOS,
    rwh_06::{HasWindowHandle, RawWindowHandle},
    window::{Window, WindowBuilder, WindowId},
};

const MAXIMUM_WINDOW_LEVEL: i64 = 2147483647;
const CURSOR_TEXT_FONT_SIZE: f64 = 14.0;
const CURSOR_TEXT_OFFSET: f64 = 20.0;

struct WindowState {
    window: Arc<Window>,
    display_index: i32,
    logical_size: LogicalSize<f64>,
    outer_position: PhysicalPosition<i32>,
    // A simple workaround to the (logical) cursor position.
    display_origin: (f64, f64),
}

struct CursorInfo {
    window_id: WindowId,
    text_key: (String, u32),
    cursor: Cursor,
}

fn set_window_properties(
    window: &Arc<Window>,
    ignores_mouse: bool,
    level: i64,
) -> ResultType<()> {
    let handle = window.window_handle()?;
    if let RawWindowHandle::AppKit(appkit_handle) = handle.as_raw() {
        unsafe {
            let ns_view = appkit_handle.ns_view.as_ptr() as *mut Object;
            if ns_view.is_null() {
                bail!("Ns view of the window handle is null.");
            }
            let ns_window: *mut Object = msg_send![ns_view, window];
            if ns_window.is_null() {
                bail!("Ns window of the ns view is null.");
            }
            let _: () = msg_send![ns_window, setOpaque: false];
            let _: () = msg_send![ns_window, setLevel: level];
            // NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorIgnoresCycle
            let _: () = msg_send![ns_window, setCollectionBehavior: 5];
            let current_style_mask: u64 = msg_send![ns_window, styleMask];
            // NSWindowStyleMaskNonactivatingPanel
            let new_style_mask = current_style_mask | (1 << 7);
            let _: () = msg_send![ns_window, setStyleMask: new_style_mask];
            let _: () = msg_send![ns_window, setIgnoresMouseEvents: ignores_mouse];
        }
    }
    Ok(())
}

fn set_view_needs_display(window: &Arc<Window>) {
    if let Ok(handle) = window.window_handle() {
        if let RawWindowHandle::AppKit(appkit_handle) = handle.as_raw() {
            unsafe {
                let ns_view = appkit_handle.ns_view.as_ptr() as *mut Object;
                if !ns_view.is_null() {
                    let _: () = msg_send![ns_view, setNeedsDisplay: true];
                }
            }
        }
    }
}

/// Tracks macOS views marked with `setNeedsDisplay:YES` so `tao`'s `ControlFlow::Wait`
/// wakes AppKit's `CA::Transaction` display pass (`drawRect:`) instead of sleeping while dirty.
#[derive(Debug)]
struct DisplayWakeState<Id: Eq + Hash> {
    dirty: HashSet<Id>,
    pending_wakes: u8,
}

impl<Id: Eq + Hash> Default for DisplayWakeState<Id> {
    fn default() -> Self {
        Self {
            dirty: HashSet::new(),
            pending_wakes: 0,
        }
    }
}

impl<Id: Eq + Hash> DisplayWakeState<Id> {
    fn mark_dirty(&mut self, id: Id) {
        self.dirty.insert(id);
        self.pending_wakes = 2;
    }

    fn clear_window(&mut self, id: &Id) {
        self.dirty.remove(id);
        if self.dirty.is_empty() {
            self.pending_wakes = 0;
        }
    }

    fn on_drawn(&mut self, id: &Id) {
        self.clear_window(id);
    }

    fn on_timer_wake(&mut self) {
        self.pending_wakes = self.pending_wakes.saturating_sub(1);
        if self.pending_wakes == 0 {
            self.dirty.clear();
        }
    }

    fn next_control_flow(&self, has_ripples: bool, now: Instant) -> ControlFlow {
        if has_ripples {
            ControlFlow::WaitUntil(now + Duration::from_millis(16))
        } else if self.pending_wakes > 0 {
            ControlFlow::WaitUntil(now + Duration::from_millis(4))
        } else {
            ControlFlow::Wait
        }
    }
}

fn mark_window_dirty(window: &Arc<Window>, wakes: &mut DisplayWakeState<WindowId>) {
    set_view_needs_display(window);
    wakes.mark_dirty(window.id());
}

fn mark_windows_dirty(windows: &[WindowState], wakes: &mut DisplayWakeState<WindowId>) {
    for w in windows {
        mark_window_dirty(&w.window, wakes);
    }
}

fn set_ignores_mouse_events(window: &Arc<Window>, ignores_mouse: bool) {
    if let Ok(handle) = window.window_handle() {
        if let RawWindowHandle::AppKit(appkit_handle) = handle.as_raw() {
            unsafe {
                let ns_view = appkit_handle.ns_view.as_ptr() as *mut Object;
                if !ns_view.is_null() {
                    let ns_window: *mut Object = msg_send![ns_view, window];
                    if !ns_window.is_null() {
                        let _: () = msg_send![ns_window, setIgnoresMouseEvents: ignores_mouse];
                    }
                }
            }
        }
    }
}

fn create_windows(event_loop: &EventLoop<(String, CustomEvent)>) -> ResultType<Vec<WindowState>> {
    let mut windows = Vec::new();
    let displays = crate::server::display_service::try_get_displays()?;
    let map_displays: HashMap<_, _> = displays
        .into_iter()
        .enumerate()
        .map(|(idx, display)| (display.name(), (idx as i32, display.origin())))
        .collect();
    // We can't use `crate::server::display_service::try_get_displays()` here.
    // Because the `display` returned by `crate::server::display_service::try_get_displays()`:
    // 1. `display.origin()` is the logic position.
    // 2. `display.width()` and `display.height()` are the physical size.
    for monitor in event_loop.available_monitors() {
        let Some(&(display_index, origin)) = map_displays.get(&monitor.native_id().to_string())
        else {
            // unreachable!
            bail!(
                "Failed to find display origin for monitor: {}",
                monitor.native_id()
            );
        };

        let window_builder = WindowBuilder::new()
            .with_title("RustDesk whiteboard")
            .with_transparent(true)
            .with_decorations(false)
            .with_position(monitor.position())
            .with_inner_size(monitor.size());

        let window = Arc::new(window_builder.build::<(String, CustomEvent)>(event_loop)?);
        set_window_properties(&window, true, MAXIMUM_WINDOW_LEVEL - 1)?;

        let mut scale_factor = window.scale_factor();
        if scale_factor == 0.0 {
            scale_factor = 1.0;
        }
        let physical_size = window.inner_size();
        let logical_size = physical_size.to_logical::<f64>(scale_factor);
        let inner_position = window.inner_position()?;
        let outer_position = inner_position;
        windows.push(WindowState {
            window,
            display_index,
            logical_size,
            outer_position,
            display_origin: (origin.0 as f64, origin.1 as f64),
        });
    }
    Ok(windows)
}

fn create_toolbar_window(
    event_loop: &EventLoop<(String, CustomEvent)>,
    primary: Option<&WindowState>,
) -> Option<Arc<Window>> {
    let (w, h) = HostToolbarState::default().current_size();
    let (pos_x, pos_y) = if let Some(p) = primary {
        (
            p.display_origin.0 + (p.logical_size.width - w as f64) * 0.5,
            p.display_origin.1 + 32.0,
        )
    } else {
        (200.0, 32.0)
    };
    let builder = WindowBuilder::new()
        .with_title("RustDesk annotation toolbar")
        .with_transparent(true)
        .with_decorations(false)
        .with_visible(false)
        .with_position(LogicalPosition::new(pos_x, pos_y))
        .with_inner_size(LogicalSize::new(w as f64, h as f64));
    match builder.build::<(String, CustomEvent)>(event_loop) {
        Ok(win) => {
            let win = Arc::new(win);
            if let Err(e) = set_window_properties(&win, false, MAXIMUM_WINDOW_LEVEL) {
                log::error!("Failed to configure annotation toolbar window: {}", e);
            }
            Some(win)
        }
        Err(e) => {
            log::error!("Failed to create annotation toolbar window: {}", e);
            None
        }
    }
}

fn sync_toolbar_window(
    toolbar_win: &Option<Arc<Window>>,
    windows: &[WindowState],
    toolbar: &HostToolbarState,
    wakes: &mut DisplayWakeState<WindowId>,
) {
    let interactive = toolbar.is_canvas_interactive();
    for w in windows {
        set_ignores_mouse_events(&w.window, !interactive);
    }
    let Some(win) = toolbar_win else {
        return;
    };
    if !toolbar.visible {
        win.set_visible(false);
        wakes.clear_window(&win.id());
        return;
    }
    let (tw, th) = toolbar.current_size();
    win.set_inner_size(LogicalSize::new(tw as f64, th as f64));
    if let Some(primary) = windows
        .iter()
        .find(|w| w.display_index == 0)
        .or_else(|| windows.first())
    {
        let x = primary.display_origin.0 + (primary.logical_size.width - tw as f64) * 0.5;
        let y = primary.display_origin.1 + 32.0;
        win.set_outer_position(LogicalPosition::new(x, y));
    }
    win.set_visible(true);
    set_ignores_mouse_events(win, false);
    mark_window_dirty(win, wakes);
}

#[inline]
fn argb_to_piet(argb: u32) -> piet::Color {
    let (r, g, b, a) = super::argb_to_rgba(argb);
    piet::Color::rgba8(r, g, b, a)
}

fn draw_author_badge(
    context: &mut CoreGraphicsContext,
    x: f64,
    y: f64,
    label: &str,
    role_color: u32,
) {
    if label.is_empty() {
        return;
    }
    let text = context.text();
    let Ok(layout) = text
        .new_text_layout(label.to_string())
        .font(FontFamily::SYSTEM_UI, 10.5)
        .text_color(piet::Color::WHITE)
        .build()
    else {
        return;
    };
    let bounds = layout.image_bounds();
    let w = (bounds.width() + 10.0).max(26.0);
    let h = (bounds.height() + 5.0).max(16.0);
    let bx = x.max(4.0);
    let by = (y - h - 2.0).max(4.0);
    let bg = RoundedRect::new(bx, by, bx + w, by + h, 4.0);
    let (r, g, b, _) = super::argb_to_rgba(role_color);
    context.fill(bg, &piet::Color::rgba8(r, g, b, 235));
    context.draw_text(
        &layout,
        Point::new(bx + 5.0 - bounds.x0, by + 2.5 - bounds.y0),
    );
}

fn draw_single_shape(
    context: &mut CoreGraphicsContext,
    shape: &AnnotationShape,
    width: f64,
    height: f64,
) {
    let color = argb_to_piet(shape.color);
    let stroke_w = (shape.stroke_width as f64).clamp(1.5, 10.0);
    let badge_color = shape.role.badge_color();
    match shape.kind {
        AnnotationKind::Rect => {
            if shape.points.len() < 2 {
                return;
            }
            let x1 = shape.points[0].x as f64 * width;
            let y1 = shape.points[0].y as f64 * height;
            let x2 = shape.points[1].x as f64 * width;
            let y2 = shape.points[1].y as f64 * height;
            let min_x = x1.min(x2);
            let min_y = y1.min(y2);
            let max_x = x1.max(x2);
            let max_y = y1.max(y2);
            let rr = RoundedRect::new(min_x, min_y, max_x, max_y, 6.0);
            context.stroke(rr, &color, stroke_w);
            draw_author_badge(context, min_x, min_y, &shape.author_label, badge_color);
        }
        AnnotationKind::Arrow => {
            if shape.points.len() < 2 {
                return;
            }
            let x1 = shape.points[0].x as f64 * width;
            let y1 = shape.points[0].y as f64 * height;
            let x2 = shape.points[1].x as f64 * width;
            let y2 = shape.points[1].y as f64 * height;
            let angle = (y2 - y1).atan2(x2 - x1);
            let head_len = 13.0_f64.max(stroke_w * 4.5);
            let head_angle = 0.45;
            let bx = x2 - head_len * 0.72 * angle.cos();
            let by = y2 - head_len * 0.72 * angle.sin();
            context.stroke(Line::new((x1, y1), (bx, by)), &color, stroke_w);
            let mut head = BezPath::new();
            head.move_to((x2, y2));
            head.line_to((
                x2 - head_len * (angle - head_angle).cos(),
                y2 - head_len * (angle - head_angle).sin(),
            ));
            head.line_to((
                x2 - head_len * (angle + head_angle).cos(),
                y2 - head_len * (angle + head_angle).sin(),
            ));
            head.close_path();
            context.fill(head, &color);
            draw_author_badge(context, x1, y1, &shape.author_label, badge_color);
        }
        AnnotationKind::Freehand => {
            if shape.points.len() < 2 {
                return;
            }
            let mut path = BezPath::new();
            path.move_to((
                shape.points[0].x as f64 * width,
                shape.points[0].y as f64 * height,
            ));
            for pt in &shape.points[1..] {
                path.line_to((pt.x as f64 * width, pt.y as f64 * height));
            }
            context.stroke(path, &color, stroke_w);
        }
        AnnotationKind::Text => {
            let Some(pt) = shape.points.first() else {
                return;
            };
            if shape.text.trim().is_empty() {
                return;
            }
            let x = pt.x as f64 * width;
            let y = pt.y as f64 * height;
            let font_size = (shape.font_size as f64).clamp(11.0, 36.0);
            let text = context.text();
            let Ok(layout) = text
                .new_text_layout(shape.text.clone())
                .font(FontFamily::SYSTEM_UI, font_size)
                .text_color(piet::Color::WHITE)
                .build()
            else {
                return;
            };
            let bounds = layout.image_bounds();
            let pad_x = 9.0;
            let pad_y = 6.0;
            let box_w = bounds.width() + pad_x * 2.0;
            let box_h = bounds.height() + pad_y * 2.0;
            let left = x.clamp(6.0, (width - box_w - 6.0).max(6.0));
            let top = y.clamp(22.0, (height - box_h - 6.0).max(22.0));
            let bg = RoundedRect::new(left, top, left + box_w, top + box_h, 6.0);
            context.fill(bg, &piet::Color::rgba8(18, 22, 32, 222));
            context.stroke(bg, &color, 1.8);
            context.draw_text(
                &layout,
                Point::new(left + pad_x - bounds.x0, top + pad_y - bounds.y0),
            );
            draw_author_badge(context, left, top, &shape.author_label, badge_color);
        }
    }
}

fn draw_text_pin(context: &mut CoreGraphicsContext, pin: &PendingTextPin, width: f64, height: f64) {
    let x = pin.x as f64 * width;
    let y = pin.y as f64 * height;
    let color = argb_to_piet(pin.color);
    context.stroke(Circle::new((x, y), 7.0), &color, 2.0);
    context.stroke(Line::new((x, y - 10.0), (x, y + 10.0)), &color, 2.0);
}

fn draw_toolbar_window(window: &Arc<Window>, toolbar: &HostToolbarState) -> bool {
    if !toolbar.visible {
        return false;
    }
    let (tw, th) = toolbar.current_size();
    let (w, h) = (tw as f64, th as f64);
    if let Ok(handle) = window.window_handle() {
        if let RawWindowHandle::AppKit(_) = handle.as_raw() {
            unsafe {
                let current_context: *mut Object =
                    msg_send![class!(NSGraphicsContext), currentContext];
                if !current_context.is_null() {
                    let cg_context_ptr: *mut std::ffi::c_void =
                        msg_send![current_context, CGContext];
                    if !cg_context_ptr.is_null() {
                        let cg_context_ref =
                            CGContextRef::from_ptr_mut(cg_context_ptr as *mut _);
                        let mut ctx =
                            CoreGraphicsContext::new_y_up(cg_context_ref, h, None);
                        ctx.clear(None, piet::Color::TRANSPARENT);

                        let pill = RoundedRect::new(0.5, 0.5, w - 0.5, h - 0.5, h * 0.5);
                        ctx.fill(pill, &piet::Color::rgba8(24, 28, 38, 232));
                        let border_color = if !toolbar.expanded && toolbar.has_remote_activity {
                            piet::Color::rgba8(34, 197, 94, 235)
                        } else {
                            piet::Color::rgba8(255, 255, 255, 58)
                        };
                        ctx.stroke(pill, &border_color, 1.0);

                        if !toolbar.expanded {
                            // 76x24 collapsed edge pill: green dot + "标注" + down chevron
                            ctx.fill(
                                Circle::new((13.0, h * 0.5), 3.6),
                                &piet::Color::rgba8(34, 197, 94, 255),
                            );
                            let text = ctx.text();
                            if let Ok(layout) = text
                                .new_text_layout("标注".to_string())
                                .font(FontFamily::SYSTEM_UI, 11.0)
                                .text_color(piet::Color::rgba8(240, 245, 252, 255))
                                .build()
                            {
                                let b = layout.image_bounds();
                                ctx.draw_text(
                                    &layout,
                                    Point::new(22.0 - b.x0, (h - b.height()) * 0.5 - b.y0),
                                );
                            }
                            let mut chev = BezPath::new();
                            chev.move_to((57.0, h * 0.5 - 2.0));
                            chev.line_to((60.5, h * 0.5 + 2.0));
                            chev.line_to((64.0, h * 0.5 - 2.0));
                            ctx.stroke(chev, &piet::Color::rgba8(200, 210, 225, 235), 1.4);
                        } else {
                            // 360x30 expanded slim icon toolbar
                            let cy = h * 0.5;
                            ctx.fill(
                                Circle::new((13.0, cy), 3.5),
                                &piet::Color::rgba8(34, 197, 94, 255),
                            );
                            let text = ctx.text();
                            if let Ok(layout) = text
                                .new_text_layout("被控".to_string())
                                .font(FontFamily::SYSTEM_UI, 11.0)
                                .text_color(piet::Color::rgba8(226, 232, 240, 250))
                                .build()
                            {
                                let b = layout.image_bounds();
                                ctx.draw_text(
                                    &layout,
                                    Point::new(21.0 - b.x0, (h - b.height()) * 0.5 - b.y0),
                                );
                            }
                            let div_col = piet::Color::rgba8(255, 255, 255, 50);
                            for dx in [56.0, 198.0, 270.0] {
                                ctx.stroke(Line::new((dx, 7.0), (dx, h - 7.0)), &div_col, 1.0);
                            }

                            for btn in HostToolbarState::expanded_buttons() {
                                let bx = btn.x as f64;
                                let by = btn.y as f64;
                                let bw = btn.w as f64;
                                let bh = btn.h as f64;
                                let cx = bx + bw * 0.5;
                                let cby = by + bh * 0.5;
                                match btn.hit {
                                    ToolbarHit::Tool(t) => {
                                        let active = toolbar.tool == t;
                                        if active {
                                            ctx.fill(
                                                Circle::new((cx, cby), 11.0),
                                                &piet::Color::rgba8(37, 99, 235, 248),
                                            );
                                        }
                                        let fg = if active {
                                            piet::Color::WHITE
                                        } else {
                                            piet::Color::rgba8(212, 220, 232, 235)
                                        };
                                        draw_tool_icon(&mut ctx, t, cx, cby, &fg);
                                    }
                                    ToolbarHit::Color(idx) => {
                                        let col = TOOLBAR_COLORS[idx];
                                        if toolbar.color_idx == idx {
                                            ctx.stroke(
                                                Circle::new((cx, cby), 6.5),
                                                &piet::Color::WHITE,
                                                1.4,
                                            );
                                        }
                                        ctx.fill(Circle::new((cx, cby), 4.6), &argb_to_piet(col));
                                    }
                                    ToolbarHit::Undo => {
                                        let fg = piet::Color::rgba8(212, 220, 232, 235);
                                        let mut p = BezPath::new();
                                        p.move_to((cx - 1.0, cby - 4.5));
                                        p.line_to((cx - 5.0, cby - 1.0));
                                        p.line_to((cx - 1.0, cby + 2.5));
                                        ctx.stroke(p, &fg, 1.5);
                                        let mut p2 = BezPath::new();
                                        p2.move_to((cx - 4.5, cby - 1.0));
                                        p2.line_to((cx + 2.5, cby - 1.0));
                                        p2.quad_to((cx + 5.5, cby - 1.0), (cx + 5.5, cby + 2.2));
                                        p2.quad_to((cx + 5.5, cby + 5.0), (cx + 2.0, cby + 5.0));
                                        p2.line_to((cx - 1.0, cby + 5.0));
                                        ctx.stroke(p2, &fg, 1.5);
                                    }
                                    ToolbarHit::ClearAll => {
                                        let fg = piet::Color::rgba8(212, 220, 232, 235);
                                        ctx.stroke(
                                            Line::new((cx - 5.0, cby - 3.2), (cx + 5.0, cby - 3.2)),
                                            &fg,
                                            1.4,
                                        );
                                        ctx.stroke(
                                            Line::new((cx - 2.0, cby - 5.2), (cx + 2.0, cby - 5.2)),
                                            &fg,
                                            1.4,
                                        );
                                        ctx.stroke(
                                            Rect::new(cx - 3.6, cby - 3.2, cx + 3.6, cby + 4.8),
                                            &fg,
                                            1.4,
                                        );
                                    }
                                    ToolbarHit::Collapse => {
                                        let fg = piet::Color::rgba8(248, 113, 113, 245);
                                        ctx.stroke(
                                            Line::new((cx - 4.2, cby - 4.2), (cx + 4.2, cby + 4.2)),
                                            &fg,
                                            1.6,
                                        );
                                        ctx.stroke(
                                            Line::new((cx + 4.2, cby - 4.2), (cx - 4.2, cby + 4.2)),
                                            &fg,
                                            1.6,
                                        );
                                    }
                                    ToolbarHit::ExpandCollapsed => {}
                                }
                            }
                        }
                        if let Err(e) = ctx.finish() {
                            log::error!("Failed to draw annotation toolbar: {}", e);
                        }
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn draw_tool_icon(ctx: &mut CoreGraphicsContext, tool: HostTool, cx: f64, cy: f64, fg: &piet::Color) {
    match tool {
        HostTool::Passthrough => {
            let mut p = BezPath::new();
            p.move_to((cx - 4.0, cy - 5.5));
            p.line_to((cx - 4.0, cy + 4.8));
            p.line_to((cx - 0.8, cy + 2.2));
            p.line_to((cx + 1.8, cy + 5.6));
            p.line_to((cx + 3.4, cy + 4.6));
            p.line_to((cx + 0.8, cy + 1.2));
            p.line_to((cx + 4.5, cy + 1.2));
            p.close_path();
            ctx.fill(p, fg);
        }
        HostTool::Rect => {
            ctx.stroke(
                RoundedRect::new(cx - 5.5, cy - 4.4, cx + 5.5, cy + 4.4, 1.5),
                fg,
                1.5,
            );
        }
        HostTool::Arrow => {
            ctx.stroke(Line::new((cx - 4.8, cy + 4.8), (cx + 4.8, cy - 4.8)), fg, 1.5);
            let mut h = BezPath::new();
            h.move_to((cx - 0.5, cy - 4.8));
            h.line_to((cx + 4.8, cy - 4.8));
            h.line_to((cx + 4.8, cy + 0.5));
            ctx.stroke(h, fg, 1.5);
        }
        HostTool::Freehand => {
            ctx.stroke(Line::new((cx - 4.5, cy + 4.5), (cx + 4.5, cy - 4.5)), fg, 1.6);
            ctx.stroke(Line::new((cx + 2.0, cy - 4.8), (cx + 4.8, cy - 2.0)), fg, 1.5);
            let mut tip = BezPath::new();
            tip.move_to((cx - 5.5, cy + 5.5));
            tip.line_to((cx - 2.5, cy + 4.8));
            tip.line_to((cx - 4.8, cy + 2.5));
            tip.close_path();
            ctx.fill(tip, fg);
        }
        HostTool::Text => {
            ctx.stroke(Line::new((cx - 4.8, cy - 4.5), (cx + 4.8, cy - 4.5)), fg, 1.6);
            ctx.stroke(Line::new((cx, cy - 4.5), (cx, cy + 5.0)), fg, 1.6);
            ctx.stroke(Line::new((cx - 2.2, cy + 5.0), (cx + 2.2, cy + 5.0)), fg, 1.4);
        }
    }
}

fn draw_cursors(
    windows: &Vec<WindowState>,
    window_id: WindowId,
    window_ripples: &mut HashMap<WindowId, Vec<Ripple>>,
    last_cursors: &HashMap<String, CursorInfo>,
    map_cursor_text: &mut HashMap<(String, u32), CoreGraphicsTextLayout>,
    annotations: &AnnotationStore,
    draft: &HostDraftState,
) -> bool {
    for window in windows.iter() {
        if window.window.id() != window_id {
            continue;
        }

        if let Ok(handle) = window.window.window_handle() {
            if let RawWindowHandle::AppKit(_) = handle.as_raw() {
                unsafe {
                    let current_context: *mut Object =
                        msg_send![class!(NSGraphicsContext), currentContext];
                    if !current_context.is_null() {
                        let cg_context_ptr: *mut std::ffi::c_void =
                            msg_send![current_context, CGContext];
                        if !cg_context_ptr.is_null() {
                            let cg_context_ref =
                                CGContextRef::from_ptr_mut(cg_context_ptr as *mut _);
                            let mut context = CoreGraphicsContext::new_y_up(
                                cg_context_ref,
                                window.logical_size.height,
                                None,
                            );
                            context.clear(None, piet::Color::TRANSPARENT);

                            if let Some(ripples) = window_ripples.get_mut(&window_id) {
                                Ripple::retain_active(ripples);
                                for ripple in ripples.iter() {
                                    let (radius, alpha) = ripple.get_radius_alpha();
                                    let color = piet::Color::rgba(1.0, 0.25, 0.25, alpha * 0.5);
                                    let circle =
                                        piet::kurbo::Circle::new((ripple.x, ripple.y), radius);
                                    context.stroke(circle, &color, 2.0);
                                }
                            }

                            for info in last_cursors.values() {
                                if info.window_id != window.window.id() {
                                    continue;
                                }
                                let cursor = &info.cursor;

                                let (x, y) = (cursor.x as f64, cursor.y as f64);
                                let size = 1.0;

                                let mut pb = BezPath::new();
                                pb.move_to((x, y));
                                pb.line_to((x, y + 16.0 * size));
                                pb.line_to((x + 4.0 * size, y + 13.0 * size));
                                pb.line_to((x + 7.0 * size, y + 20.0 * size));
                                pb.line_to((x + 9.0 * size, y + 19.0 * size));
                                pb.line_to((x + 6.0 * size, y + 12.0 * size));
                                pb.line_to((x + 11.0 * size, y + 12.0 * size));

                                let rgba = super::argb_to_rgba(cursor.argb);
                                let color = piet::Color::rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
                                context.fill(pb, &color);

                                let pos =
                                    (x + CURSOR_TEXT_OFFSET * size, y + CURSOR_TEXT_OFFSET * size);
                                let get_rounded_rect = |layout: &CoreGraphicsTextLayout| {
                                    let text_pos = Point::new(pos.0, pos.1);
                                    let padded_bounds = (layout.image_bounds()
                                        + text_pos.to_vec2())
                                    .inflate(3.0, 3.0);
                                    padded_bounds.to_rounded_rect(5.0)
                                };

                                if let Some(layout) = map_cursor_text.get(&info.text_key) {
                                    context.fill(get_rounded_rect(layout), &piet::Color::WHITE);
                                    context.draw_text(layout, pos);
                                } else {
                                    let text = context.text();
                                    let color = piet::Color::rgba8(0, 0, 0, 255);
                                    if let Ok(layout) = text
                                        .new_text_layout(cursor.text.clone())
                                        .font(FontFamily::SYSTEM_UI, CURSOR_TEXT_FONT_SIZE)
                                        .text_color(color)
                                        .build()
                                    {
                                        context
                                            .fill(get_rounded_rect(&layout), &piet::Color::WHITE);
                                        context.draw_text(&layout, pos);
                                        map_cursor_text.insert(info.text_key.clone(), layout);
                                    }
                                }
                            }

                            let w = window.logical_size.width;
                            let h = window.logical_size.height;
                            for shape in &annotations.shapes {
                                if shape.display == window.display_index {
                                    draw_single_shape(&mut context, shape, w, h);
                                }
                            }
                            if let Some(active) = &draft.active_shape {
                                if active.display == window.display_index {
                                    draw_single_shape(&mut context, active, w, h);
                                }
                            }
                            if let Some(pin) = &draft.text_pin {
                                if pin.display == window.display_index {
                                    draw_text_pin(&mut context, pin, w, h);
                                }
                            }

                            if let Err(e) = context.finish() {
                                log::error!("Failed to draw cursor: {}", e);
                            }
                            return true;
                        } else {
                            log::warn!("CGContext is null");
                        }
                    }
                }
            }
        }
    }
    false
}

pub(super) fn create_event_loop() -> ResultType<()> {
    crate::platform::hide_dock();
    let event_loop = EventLoopBuilder::<(String, CustomEvent)>::with_user_event().build();

    let windows = create_windows(&event_loop)?;
    let toolbar_win = create_toolbar_window(
        &event_loop,
        windows
            .iter()
            .find(|w| w.display_index == 0)
            .or_else(|| windows.first()),
    );
    let toolbar_win_id = toolbar_win.as_ref().map(|w| w.id());

    let proxy = event_loop.create_proxy();
    EVENT_PROXY.write().unwrap().replace(proxy);
    let _call_on_ret = crate::common::SimpleCallOnReturn {
        b: true,
        f: Box::new(move || {
            let _ = EVENT_PROXY.write().unwrap().take();
        }),
    };

    let mut window_ripples: HashMap<WindowId, Vec<Ripple>> = HashMap::new();
    let mut last_cursors: HashMap<String, CursorInfo> = HashMap::new();
    let mut map_cursor_text: HashMap<(String, u32), CoreGraphicsTextLayout> = HashMap::new();
    let mut annotations = AnnotationStore::default();
    let mut toolbar = HostToolbarState::default();
    let mut draft = HostDraftState::default();
    let mut last_pointer: HashMap<WindowId, (f64, f64)> = HashMap::new();
    let mut wakes: DisplayWakeState<WindowId> = DisplayWakeState::default();

    event_loop.run(move |event, _, control_flow| {
        match event {
            Event::NewEvents(StartCause::Init) => {
                for window in windows.iter() {
                    window.window.set_outer_position(window.outer_position);
                }
                mark_windows_dirty(&windows, &mut wakes);
                crate::platform::hide_dock();
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                wakes.on_timer_wake();
            }
            Event::WindowEvent {
                window_id, event, ..
            } => match event {
                WindowEvent::CloseRequested => {
                    *control_flow = ControlFlow::Exit;
                }
                WindowEvent::CursorMoved { position, .. } => {
                    let scale = if Some(window_id) == toolbar_win_id {
                        toolbar_win
                            .as_ref()
                            .map(|w| w.scale_factor().max(1.0))
                            .unwrap_or(1.0)
                    } else {
                        windows
                            .iter()
                            .find(|w| w.window.id() == window_id)
                            .map(|w| w.window.scale_factor().max(1.0))
                            .unwrap_or(1.0)
                    };
                    let lx = position.x / scale;
                    let ly = position.y / scale;
                    last_pointer.insert(window_id, (lx, ly));
                    if Some(window_id) != toolbar_win_id && draft.active_shape.is_some() {
                        if let Some(ws) = windows.iter().find(|w| w.window.id() == window_id) {
                            let nx = (lx / ws.logical_size.width.max(1.0)) as f32;
                            let ny = (ly / ws.logical_size.height.max(1.0)) as f32;
                            if draft.update_drag(nx, ny) {
                                mark_window_dirty(&ws.window, &mut wakes);
                            }
                        }
                    }
                }
                WindowEvent::MouseInput {
                    state,
                    button: MouseButton::Left,
                    ..
                } => {
                    if Some(window_id) == toolbar_win_id {
                        if state == ElementState::Pressed {
                            if let Some(&(lx, ly)) = last_pointer.get(&window_id) {
                                if let Some(hit) = toolbar.hit_test(lx as f32, ly as f32) {
                                    match hit {
                                        ToolbarHit::ExpandCollapsed => {
                                            toolbar.expanded = true;
                                            toolbar.has_remote_activity = false;
                                            sync_toolbar_window(
                                                &toolbar_win,
                                                &windows,
                                                &toolbar,
                                                &mut wakes,
                                            );
                                            send_feedback(WhiteboardFeedback::ToolbarExpanded(
                                                true,
                                            ));
                                        }
                                        ToolbarHit::Tool(t) => {
                                            toolbar.tool = t;
                                            if t == HostTool::Passthrough {
                                                draft.cancel();
                                                mark_windows_dirty(&windows, &mut wakes);
                                            }
                                            sync_toolbar_window(
                                                &toolbar_win,
                                                &windows,
                                                &toolbar,
                                                &mut wakes,
                                            );
                                        }
                                        ToolbarHit::Color(idx) => {
                                            toolbar.color_idx = idx;
                                            if let Some(tw) = &toolbar_win {
                                                mark_window_dirty(tw, &mut wakes);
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
                                            annotations.apply(&cmd);
                                            mark_windows_dirty(&windows, &mut wakes);
                                            send_feedback(WhiteboardFeedback::HostCommand(cmd));
                                        }
                                        ToolbarHit::ClearAll => {
                                            draft.cancel();
                                            let cmd = AnnotationCommand {
                                                action: AnnotationAction::ClearAll,
                                                role: AnnotationRole::Controlled,
                                                shape: None,
                                                shapes: vec![],
                                                active: true,
                                            };
                                            annotations.apply(&cmd);
                                            mark_windows_dirty(&windows, &mut wakes);
                                            send_feedback(WhiteboardFeedback::HostCommand(cmd));
                                        }
                                        ToolbarHit::Collapse => {
                                            draft.cancel();
                                            toolbar.expanded = false;
                                            toolbar.tool = HostTool::Passthrough;
                                            mark_windows_dirty(&windows, &mut wakes);
                                            sync_toolbar_window(
                                                &toolbar_win,
                                                &windows,
                                                &toolbar,
                                                &mut wakes,
                                            );
                                            send_feedback(WhiteboardFeedback::ToolbarExpanded(
                                                false,
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    } else if toolbar.is_canvas_interactive() {
                        if let Some(ws) = windows.iter().find(|w| w.window.id() == window_id) {
                            let (lx, ly) = last_pointer.get(&window_id).copied().unwrap_or((0.0, 0.0));
                            let nx = (lx / ws.logical_size.width.max(1.0)) as f32;
                            let ny = (ly / ws.logical_size.height.max(1.0)) as f32;
                            match state {
                                ElementState::Pressed => {
                                    if let Some(fb) = draft.begin_drag(
                                        toolbar.tool,
                                        ws.display_index,
                                        nx,
                                        ny,
                                        toolbar.current_color(),
                                    ) {
                                        send_feedback(fb);
                                    }
                                    mark_window_dirty(&ws.window, &mut wakes);
                                }
                                ElementState::Released => {
                                    if let Some(shape) = draft.finish_drag() {
                                        let cmd = AnnotationCommand {
                                            action: AnnotationAction::Upsert,
                                            role: AnnotationRole::Controlled,
                                            shape: Some(shape),
                                            shapes: vec![],
                                            active: true,
                                        };
                                        annotations.apply(&cmd);
                                        send_feedback(WhiteboardFeedback::HostCommand(cmd));
                                    }
                                    mark_window_dirty(&ws.window, &mut wakes);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    if event.state == ElementState::Pressed
                        && event.physical_key == KeyCode::Escape
                        && toolbar.tool != HostTool::Passthrough
                    {
                        draft.cancel();
                        toolbar.tool = HostTool::Passthrough;
                        mark_windows_dirty(&windows, &mut wakes);
                        sync_toolbar_window(&toolbar_win, &windows, &toolbar, &mut wakes);
                    }
                }
                _ => {}
            },
            Event::RedrawRequested(window_id) => {
                let drawn = if Some(window_id) == toolbar_win_id {
                    toolbar_win
                        .as_ref()
                        .map(|tw| draw_toolbar_window(tw, &toolbar))
                        .unwrap_or(false)
                } else {
                    draw_cursors(
                        &windows,
                        window_id,
                        &mut window_ripples,
                        &last_cursors,
                        &mut map_cursor_text,
                        &annotations,
                        &draft,
                    )
                };
                if drawn {
                    wakes.on_drawn(&window_id);
                }
            }
            Event::MainEventsCleared => {
                for window in windows.iter() {
                    if window_ripples
                        .get(&window.window.id())
                        .map(|r| !r.is_empty())
                        .unwrap_or(false)
                    {
                        mark_window_dirty(&window.window, &mut wakes);
                    }
                }
            }
            Event::UserEvent((k, evt)) => match evt {
                CustomEvent::Cursor(cursor) => {
                    for window in windows.iter() {
                        let (l, t, r, b) = (
                            window.display_origin.0,
                            window.display_origin.1,
                            window.display_origin.0 + window.logical_size.width,
                            window.display_origin.1 + window.logical_size.height,
                        );
                        if (cursor.x as f64) < l
                            || (cursor.x as f64) > r
                            || (cursor.y as f64) < t
                            || (cursor.y as f64) > b
                        {
                            continue;
                        }

                        if cursor.btns != 0 {
                            let window_id = window.window.id();
                            let ripple = Ripple {
                                x: (cursor.x as f64 - window.display_origin.0),
                                y: (cursor.y as f64 - window.display_origin.1),
                                start_time: Instant::now(),
                            };
                            if let Some(ripples) = window_ripples.get_mut(&window_id) {
                                ripples.push(ripple);
                            } else {
                                window_ripples.insert(window_id, vec![ripple]);
                            }
                        }
                        last_cursors.insert(
                            k,
                            CursorInfo {
                                window_id: window.window.id(),
                                text_key: (cursor.text.clone(), cursor.argb),
                                cursor: Cursor {
                                    x: (cursor.x - window.display_origin.0 as f32),
                                    y: (cursor.y - window.display_origin.1 as f32),
                                    ..cursor
                                },
                            },
                        );
                        mark_window_dirty(&window.window, &mut wakes);
                        break;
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
                        draft.text_pin = None;
                    }
                    if matches!(cmd.action, AnnotationAction::ClearAll) {
                        draft.cancel();
                    }
                    annotations.apply(&cmd);
                    mark_windows_dirty(&windows, &mut wakes);
                }
                CustomEvent::HostToolbar {
                    visible,
                    expanded,
                    has_remote_activity,
                } => {
                    let changed = toolbar.visible != visible
                        || toolbar.expanded != expanded
                        || toolbar.has_remote_activity != has_remote_activity;
                    if changed {
                        toolbar.visible = visible;
                        toolbar.expanded = expanded;
                        toolbar.has_remote_activity = has_remote_activity;
                        if !visible || !expanded {
                            toolbar.tool = HostTool::Passthrough;
                            draft.cancel();
                        }
                        sync_toolbar_window(&toolbar_win, &windows, &toolbar, &mut wakes);
                    }
                }
                CustomEvent::ClearTextPin => {
                    draft.text_pin = None;
                    mark_windows_dirty(&windows, &mut wakes);
                }
                CustomEvent::Clear => {
                    if k.ends_with("-annotation") {
                        annotations.shapes.clear();
                        draft.cancel();
                        toolbar.visible = false;
                        toolbar.expanded = false;
                        toolbar.tool = HostTool::Passthrough;
                        sync_toolbar_window(&toolbar_win, &windows, &toolbar, &mut wakes);
                    } else {
                        last_cursors.remove(&k);
                    }
                    mark_windows_dirty(&windows, &mut wakes);
                }
                CustomEvent::Exit => {
                    *control_flow = ControlFlow::Exit;
                }
            },
            _ => (),
        }

        if *control_flow != ControlFlow::Exit {
            let has_ripples = window_ripples.values().any(|r| !r.is_empty());
            *control_flow = wakes.next_control_flow(has_ripples, Instant::now());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_wake_state_wakes_and_settles_for_every_consecutive_annotation() {
        let mut wakes: DisplayWakeState<u32> = DisplayWakeState::default();
        let now = Instant::now();
        assert_eq!(wakes.next_control_flow(false, now), ControlFlow::Wait);

        // Simulate 4 consecutive annotations (odd and even must behave identically).
        for _ in 0..4 {
            wakes.mark_dirty(1);
            assert!(matches!(
                wakes.next_control_flow(false, now),
                ControlFlow::WaitUntil(_)
            ));
            wakes.on_timer_wake();
            wakes.on_drawn(&1);
            assert_eq!(wakes.next_control_flow(false, now), ControlFlow::Wait);
        }
    }

    #[test]
    fn display_wake_state_stops_waking_hidden_window_after_two_ticks() {
        let mut wakes: DisplayWakeState<u32> = DisplayWakeState::default();
        let now = Instant::now();
        wakes.mark_dirty(99);
        assert!(matches!(
            wakes.next_control_flow(false, now),
            ControlFlow::WaitUntil(_)
        ));
        wakes.on_timer_wake();
        assert!(matches!(
            wakes.next_control_flow(false, now),
            ControlFlow::WaitUntil(_)
        ));
        wakes.on_timer_wake();
        assert_eq!(wakes.next_control_flow(false, now), ControlFlow::Wait);
    }
}
