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
use hbb_common::{anyhow::anyhow, log, ResultType};
use softbuffer::{Context, Surface};
use std::{collections::HashMap, num::NonZeroU32, sync::Arc, time::Instant};
use tao::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, Event, MouseButton, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    keyboard::KeyCode,
    platform::windows::WindowBuilderExtWindows,
    window::{Window, WindowBuilder},
};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, PixmapMut, Stroke, Transform};

fn sync_toolbar_window(
    toolbar_win: &Option<Arc<Window>>,
    canvas_win: &Arc<Window>,
    toolbar: &HostToolbarState,
    origin: (i32, i32),
    primary_rect: (i32, i32, u32, u32),
) {
    let interactive = toolbar.is_canvas_interactive();
    if let Err(e) = canvas_win.set_ignore_cursor_events(!interactive) {
        log::error!("Failed to toggle canvas cursor passthrough: {}", e);
    }
    let Some(win) = toolbar_win else {
        return;
    };
    if !toolbar.visible {
        win.set_visible(false);
        return;
    }
    let scale = win.scale_factor().max(1.0);
    let (tw, th) = toolbar.current_size();
    let pw = (tw as f64 * scale).round() as u32;
    let ph = (th as f64 * scale).round() as u32;
    win.set_inner_size(PhysicalSize::new(pw.max(1), ph.max(1)));
    let px = origin.0 + primary_rect.0 + ((primary_rect.2 as i32 - pw as i32) / 2);
    let py = origin.1 + primary_rect.1 + (8.0 * scale) as i32;
    win.set_outer_position(PhysicalPosition::new(px, py));
    win.set_visible(true);
    let _ = win.set_ignore_cursor_events(false);
    win.request_redraw();
}

pub(super) fn create_event_loop() -> ResultType<()> {
    let fonts = FontSet::load();

    let event_loop = EventLoopBuilder::<(String, CustomEvent)>::with_user_event().build();
    let mut window_builder = WindowBuilder::new()
        .with_title("RustDesk whiteboard")
        .with_transparent(true)
        .with_always_on_top(true)
        .with_skip_taskbar(true)
        .with_decorations(false);

    let mut final_size = None;
    let mut canvas_origin = (0i32, 0i32);
    let mut display_rects: Vec<(i32, i32, u32, u32)> = Vec::new();
    if let Ok(((x, y, w, h), rects)) = get_display_rects() {
        display_rects = rects;
        canvas_origin = (x, y);
        if w > 0 && h > 0 {
            final_size = Some(PhysicalSize::new(w, h));
            window_builder = window_builder
                .with_position(PhysicalPosition::new(x, y))
                .with_inner_size(PhysicalSize::new(1, 1));
        } else {
            window_builder =
                window_builder.with_fullscreen(Some(tao::window::Fullscreen::Borderless(None)));
        }
    } else {
        window_builder =
            window_builder.with_fullscreen(Some(tao::window::Fullscreen::Borderless(None)));
    }

    let window = Arc::new(window_builder.build::<(String, CustomEvent)>(&event_loop)?);
    window.set_ignore_cursor_events(true)?;

    let (init_tw, init_th) = HostToolbarState::default().current_size();
    let toolbar_win = WindowBuilder::new()
        .with_title("RustDesk annotation toolbar")
        .with_transparent(true)
        .with_always_on_top(true)
        .with_skip_taskbar(true)
        .with_decorations(false)
        .with_visible(false)
        .with_inner_size(LogicalSize::new(init_tw as f64, init_th as f64))
        .build::<(String, CustomEvent)>(&event_loop)
        .ok()
        .map(Arc::new);
    let toolbar_win_id = toolbar_win.as_ref().map(|w| w.id());

    let context = Context::new(window.clone()).map_err(|e| {
        log::error!("Failed to create context: {}", e);
        anyhow!(e.to_string())
    })?;
    let mut surface = Surface::new(&context, window.clone()).map_err(|e| {
        log::error!("Failed to create surface: {}", e);
        anyhow!(e.to_string())
    })?;

    let mut toolbar_surface = toolbar_win
        .as_ref()
        .and_then(|tw| Surface::new(&context, tw.clone()).ok());

    let proxy = event_loop.create_proxy();
    EVENT_PROXY.write().unwrap().replace(proxy);
    let _call_on_ret = crate::common::SimpleCallOnReturn {
        b: true,
        f: Box::new(move || {
            let _ = EVENT_PROXY.write().unwrap().take();
        }),
    };

    let mut ripples: Vec<Ripple> = Vec::new();
    let mut last_cursors: HashMap<String, Cursor> = HashMap::new();
    let mut resized = final_size.is_none();
    let mut annotations = AnnotationStore::default();
    let mut toolbar = HostToolbarState::default();
    let mut draft = HostDraftState::default();
    let mut last_canvas_pos = (0.0f32, 0.0f32);
    let mut last_toolbar_pos = (0.0f32, 0.0f32);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Poll;

        match event {
            Event::WindowEvent {
                window_id, event, ..
            } => match event {
                WindowEvent::CloseRequested => {
                    *control_flow = ControlFlow::Exit;
                }
                WindowEvent::CursorMoved { position, .. } => {
                    if Some(window_id) == toolbar_win_id {
                        let scale = toolbar_win
                            .as_ref()
                            .map(|w| w.scale_factor().max(1.0))
                            .unwrap_or(1.0);
                        last_toolbar_pos = ((position.x / scale) as f32, (position.y / scale) as f32);
                    } else {
                        last_canvas_pos = (position.x as f32, position.y as f32);
                        if draft.active_shape.is_some() {
                            let sz = window.inner_size();
                            let (_, nx, ny) = canvas_point_to_display_norm(
                                &display_rects,
                                last_canvas_pos.0,
                                last_canvas_pos.1,
                                sz.width,
                                sz.height,
                            );
                            if draft.update_drag(nx, ny) {
                                window.request_redraw();
                            }
                        }
                    }
                }
                WindowEvent::MouseInput {
                    state,
                    button: MouseButton::Left,
                    ..
                } => {
                    let primary_rect = display_rects.first().copied().unwrap_or_else(|| {
                        let sz = window.inner_size();
                        (0, 0, sz.width.max(1), sz.height.max(1))
                    });
                    if Some(window_id) == toolbar_win_id {
                        if state == ElementState::Pressed {
                            if let Some(hit) =
                                toolbar.hit_test(last_toolbar_pos.0, last_toolbar_pos.1)
                            {
                                match hit {
                                    ToolbarHit::ExpandCollapsed => {
                                        toolbar.expanded = true;
                                        toolbar.has_remote_activity = false;
                                        sync_toolbar_window(
                                            &toolbar_win,
                                            &window,
                                            &toolbar,
                                            canvas_origin,
                                            primary_rect,
                                        );
                                        send_feedback(WhiteboardFeedback::ToolbarExpanded(true));
                                    }
                                    ToolbarHit::Tool(t) => {
                                        toolbar.tool = t;
                                        if t == HostTool::Passthrough {
                                            draft.cancel();
                                        }
                                        sync_toolbar_window(
                                            &toolbar_win,
                                            &window,
                                            &toolbar,
                                            canvas_origin,
                                            primary_rect,
                                        );
                                    }
                                    ToolbarHit::Color(idx) => {
                                        toolbar.color_idx = idx;
                                        if let Some(tw) = &toolbar_win {
                                            tw.request_redraw();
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
                                        send_feedback(WhiteboardFeedback::HostCommand(cmd));
                                    }
                                    ToolbarHit::Collapse => {
                                        draft.cancel();
                                        toolbar.expanded = false;
                                        toolbar.tool = HostTool::Passthrough;
                                        sync_toolbar_window(
                                            &toolbar_win,
                                            &window,
                                            &toolbar,
                                            canvas_origin,
                                            primary_rect,
                                        );
                                        send_feedback(WhiteboardFeedback::ToolbarExpanded(false));
                                    }
                                }
                            }
                        }
                    } else if toolbar.is_canvas_interactive() {
                        let sz = window.inner_size();
                        let (display, nx, ny) = canvas_point_to_display_norm(
                            &display_rects,
                            last_canvas_pos.0,
                            last_canvas_pos.1,
                            sz.width,
                            sz.height,
                        );
                        match state {
                            ElementState::Pressed => {
                                if let Some(fb) = draft.begin_drag(
                                    toolbar.tool,
                                    display,
                                    nx,
                                    ny,
                                    toolbar.current_color(),
                                ) {
                                    send_feedback(fb);
                                }
                                window.request_redraw();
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
                                window.request_redraw();
                            }
                            _ => {}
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
                        let primary_rect = display_rects.first().copied().unwrap_or_else(|| {
                            let sz = window.inner_size();
                            (0, 0, sz.width.max(1), sz.height.max(1))
                        });
                        sync_toolbar_window(
                            &toolbar_win,
                            &window,
                            &toolbar,
                            canvas_origin,
                            primary_rect,
                        );
                    }
                }
                _ => {}
            },
            Event::RedrawRequested(window_id) => {
                if Some(window_id) == toolbar_win_id {
                    if toolbar.visible {
                        if let (Some(tw), Some(ts)) = (&toolbar_win, toolbar_surface.as_mut()) {
                            let size = tw.inner_size();
                            if let (Some(w), Some(h)) =
                                (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                            {
                                if ts.resize(w, h).is_ok() {
                                    if let Ok(mut buf) = ts.buffer_mut() {
                                        if let Some(mut pixmap) = PixmapMut::from_bytes(
                                            bytemuck::cast_slice_mut(&mut buf),
                                            w.get(),
                                            h.get(),
                                        ) {
                                            pixmap.fill(Color::TRANSPARENT);
                                            draw_host_toolbar(
                                                &mut pixmap,
                                                &fonts,
                                                &toolbar,
                                                tw.scale_factor() as f32,
                                            );
                                        }
                                        let _ = buf.present();
                                    }
                                }
                            }
                        }
                    }
                    return;
                }

                if !resized {
                    if let Some(size) = final_size.take() {
                        window.set_inner_size(size);
                    }
                    resized = true;
                    return;
                }

                let (width, height) = {
                    let size = window.inner_size();
                    (size.width, size.height)
                };

                let (Some(width), Some(height)) = (NonZeroU32::new(width), NonZeroU32::new(height))
                else {
                    return;
                };
                if let Err(e) = surface.resize(width, height) {
                    log::error!("Failed to resize surface: {}", e);
                    return;
                }

                let mut buffer = match surface.buffer_mut() {
                    Ok(buf) => buf,
                    Err(e) => {
                        log::error!("Failed to get buffer: {}", e);
                        return;
                    }
                };
                let Some(mut pixmap) = PixmapMut::from_bytes(
                    bytemuck::cast_slice_mut(&mut buffer),
                    width.get(),
                    height.get(),
                ) else {
                    log::error!("Failed to create pixmap from buffer");
                    return;
                };
                pixmap.fill(Color::TRANSPARENT);

                Ripple::retain_active(&mut ripples);
                for ripple in &ripples {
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

                for cursor in last_cursors.values() {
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
                        let rgba = super::argb_to_rgba(cursor.argb);
                        let mut arrow_paint = Paint::default();
                        // Note: The real color is bgra here.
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
                        pixmap.stroke_path(
                            &path,
                            &black_paint,
                            &stroke,
                            Transform::identity(),
                            None,
                        );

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

                draw_annotations(&mut pixmap, &fonts, &display_rects, &annotations.shapes, &draft);

                if let Err(e) = buffer.present() {
                    log::error!("Failed to present surface: {}", e);
                    return;
                }
            }
            Event::MainEventsCleared => {
                window.request_redraw();
                if toolbar.visible {
                    if let Some(tw) = &toolbar_win {
                        tw.request_redraw();
                    }
                }
            }
            Event::UserEvent((k, evt)) => match evt {
                CustomEvent::Cursor(cursor) => {
                    if cursor.btns != 0 {
                        ripples.push(Ripple {
                            x: cursor.x,
                            y: cursor.y,
                            start_time: Instant::now(),
                        });
                    }
                    last_cursors.insert(k, cursor);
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
                    window.request_redraw();
                }
                CustomEvent::HostToolbar {
                    visible,
                    expanded,
                    has_remote_activity,
                } => {
                    toolbar.visible = visible;
                    toolbar.expanded = expanded;
                    toolbar.has_remote_activity = has_remote_activity;
                    if !visible || !expanded {
                        toolbar.tool = HostTool::Passthrough;
                        draft.cancel();
                    }
                    let primary_rect = display_rects.first().copied().unwrap_or_else(|| {
                        let sz = window.inner_size();
                        (0, 0, sz.width.max(1), sz.height.max(1))
                    });
                    sync_toolbar_window(
                        &toolbar_win,
                        &window,
                        &toolbar,
                        canvas_origin,
                        primary_rect,
                    );
                }
                CustomEvent::ClearTextPin => {
                    draft.text_pin = None;
                }
                CustomEvent::Clear => {
                    if k.ends_with("-annotation") {
                        annotations.shapes.clear();
                        draft.cancel();
                        toolbar.visible = false;
                        toolbar.expanded = false;
                        toolbar.tool = HostTool::Passthrough;
                        let primary_rect = display_rects.first().copied().unwrap_or_else(|| {
                            let sz = window.inner_size();
                            (0, 0, sz.width.max(1), sz.height.max(1))
                        });
                        sync_toolbar_window(
                            &toolbar_win,
                            &window,
                            &toolbar,
                            canvas_origin,
                            primary_rect,
                        );
                    } else {
                        last_cursors.remove(&k);
                    }
                }
                CustomEvent::Exit => {
                    *control_flow = ControlFlow::Exit;
                }
            },
            _ => (),
        }
    });
}
