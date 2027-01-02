use crate::annotation::{
    AnnotationKind, AnnotationShape, HostDraftState, HostTool, HostToolbarState, PendingTextPin,
    ToolbarHit, TOOLBAR_COLORS,
};
use hbb_common::{bail, ResultType};
use tiny_skia::{FillRule, Paint, PathBuilder, PixmapMut, Point, Rect, Stroke, Transform};
use ttf_parser::Face;

// A helper struct to bridge `ttf-parser` and `tiny-skia`.
struct PathBuilderWrapper<'a> {
    path_builder: &'a mut PathBuilder,
    transform: Transform,
}

impl ttf_parser::OutlineBuilder for PathBuilderWrapper<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let mut pt = Point::from_xy(x, y);
        self.transform.map_point(&mut pt);
        self.path_builder.move_to(pt.x, pt.y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let mut pt = Point::from_xy(x, y);
        self.transform.map_point(&mut pt);
        self.path_builder.line_to(pt.x, pt.y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let mut pt1 = Point::from_xy(x1, y1);
        self.transform.map_point(&mut pt1);
        let mut pt = Point::from_xy(x, y);
        self.transform.map_point(&mut pt);
        self.path_builder.quad_to(pt1.x, pt1.y, pt.x, pt.y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let mut pt1 = Point::from_xy(x1, y1);
        self.transform.map_point(&mut pt1);
        let mut pt2 = Point::from_xy(x2, y2);
        self.transform.map_point(&mut pt2);
        let mut pt = Point::from_xy(x, y);
        self.transform.map_point(&mut pt);
        self.path_builder
            .cubic_to(pt1.x, pt1.y, pt2.x, pt2.y, pt.x, pt.y);
    }

    fn close(&mut self) {
        self.path_builder.close();
    }
}

/// Softbuffer on Windows/Linux expects BGRA byte order inside tiny-skia's RGBA buffer.
#[inline]
fn bgra_paint(r: u8, g: u8, b: u8, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(b, g, r, a);
    p.anti_alias = true;
    p
}

#[inline]
fn argb_paint(argb: u32) -> Paint<'static> {
    let (r, g, b, a) = super::argb_to_rgba(argb);
    bgra_paint(r, g, b, a)
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.min(w * 0.5).min(h * 0.5);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

fn fill_circle(pixmap: &mut PixmapMut, cx: f32, cy: f32, r: f32, paint: &Paint) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    if let Some(path) = pb.finish() {
        pixmap.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn stroke_circle(pixmap: &mut PixmapMut, cx: f32, cy: f32, r: f32, width: f32, paint: &Paint) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    if let Some(path) = pb.finish() {
        let mut stroke = Stroke::default();
        stroke.width = width;
        pixmap.stroke_path(&path, paint, &stroke, Transform::identity(), None);
    }
}

fn stroke_line(
    pixmap: &mut PixmapMut,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    width: f32,
    paint: &Paint,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    if let Some(path) = pb.finish() {
        let mut stroke = Stroke::default();
        stroke.width = width;
        pixmap.stroke_path(&path, paint, &stroke, Transform::identity(), None);
    }
}

pub(super) struct FontSet {
    pub primary: Option<Face<'static>>,
    pub cjk: Option<Face<'static>>,
}

impl FontSet {
    pub fn load() -> Self {
        let mut font_db = fontdb::Database::new();
        font_db.load_system_fonts();
        let primary = load_face_from_db(
            &font_db,
            &[fontdb::Family::SansSerif, fontdb::Family::Monospace],
        )
        .ok();
        let cjk = load_face_from_db(
            &font_db,
            &[
                fontdb::Family::Name("Microsoft YaHei"),
                fontdb::Family::Name("Microsoft YaHei UI"),
                fontdb::Family::Name("SimHei"),
                fontdb::Family::Name("Noto Sans CJK SC"),
                fontdb::Family::Name("Source Han Sans SC"),
                fontdb::Family::Name("WenQuanYi Micro Hei"),
                fontdb::Family::Name("Droid Sans Fallback"),
            ],
        )
        .ok();
        Self { primary, cjk }
    }

    fn face_for_char(&self, ch: char) -> Option<&Face<'static>> {
        if let Some(ref f) = self.primary {
            if f.glyph_index(ch).map(|g| g.0 != 0).unwrap_or(false) {
                return Some(f);
            }
        }
        if let Some(ref cjk) = self.cjk {
            if cjk.glyph_index(ch).map(|g| g.0 != 0).unwrap_or(false) {
                return Some(cjk);
            }
        }
        self.primary.as_ref().or(self.cjk.as_ref())
    }

    fn measure_text(&self, text: &str, font_size: f32) -> (f32, f32, f32) {
        let mut width = 0.0f32;
        let mut max_ascent = font_size * 0.8;
        let mut max_descent = font_size * 0.2;
        for ch in text.chars() {
            if let Some(face) = self.face_for_char(ch) {
                let scale = font_size / (face.units_per_em().max(1) as f32);
                max_ascent = max_ascent.max(face.ascender() as f32 * scale);
                max_descent = max_descent.max((-face.descender()) as f32 * scale);
                let gid = face.glyph_index(ch).unwrap_or_default();
                if let Some(adv) = face.glyph_hor_advance(gid) {
                    width += adv as f32 * scale;
                }
            } else {
                width += font_size * 0.6;
            }
        }
        (width, max_ascent, max_ascent + max_descent)
    }

    fn fill_text(
        &self,
        pixmap: &mut PixmapMut,
        text: &str,
        x: f32,
        baseline_y: f32,
        font_size: f32,
        paint: &Paint,
    ) {
        let mut cur_x = 0.0f32;
        let mut pb = PathBuilder::new();
        for ch in text.chars() {
            let Some(face) = self.face_for_char(ch) else {
                cur_x += font_size * 0.6;
                continue;
            };
            let scale = font_size / (face.units_per_em().max(1) as f32);
            let gid = face.glyph_index(ch).unwrap_or_default();
            let transform = Transform::from_translate(x + cur_x, baseline_y).pre_scale(scale, -scale);
            let mut wrapper = PathBuilderWrapper {
                path_builder: &mut pb,
                transform,
            };
            face.outline_glyph(gid, &mut wrapper);
            if let Some(adv) = face.glyph_hor_advance(gid) {
                cur_x += adv as f32 * scale;
            }
        }
        if let Some(path) = pb.finish() {
            pixmap.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
        }
    }
}

fn load_face_from_db(
    font_db: &fontdb::Database,
    families: &[fontdb::Family<'_>],
) -> ResultType<Face<'static>> {
    let query = fontdb::Query {
        families,
        ..fontdb::Query::default()
    };
    let Some(font_id) = font_db.query(&query) else {
        bail!("No matching font found");
    };
    let Some((font_source, face_index)) = font_db.face_source(font_id) else {
        bail!("No face found for font");
    };
    let font_data: &'static [u8] = Box::leak(match font_source {
        fontdb::Source::File(path) => std::fs::read(path)?.into_boxed_slice(),
        fontdb::Source::Binary(data) => data.as_ref().as_ref().to_vec().into_boxed_slice(),
        fontdb::Source::SharedFile(path, _) => std::fs::read(path)?.into_boxed_slice(),
    });
    Ok(Face::parse(font_data, face_index)?)
}

// Draws a string of text with the white background rectangle onto the pixmap.
pub(super) fn draw_text(
    pixmap: &mut PixmapMut,
    face: &Face,
    text: &str,
    x: f32,
    y: f32,
    paint: &Paint,
    font_size: f32,
) {
    let units_per_em = face.units_per_em() as f32;
    let scale = font_size / units_per_em;

    let mut total_width = 0.0;
    for ch in text.chars() {
        let glyph_id = face.glyph_index(ch).unwrap_or_default();
        if let Some(h_advance) = face.glyph_hor_advance(glyph_id) {
            total_width += h_advance as f32 * scale;
        }
    }

    let font_height = (face.ascender() - face.descender()) as f32 * scale;
    let ascent = face.ascender() as f32 * scale;
    let padding = 3.0;

    let mut bg_filled = false;
    if let Some(bg_rect) = Rect::from_xywh(
        x - padding,
        y - ascent - padding,
        total_width + 2.0 * padding,
        font_height + 2.0 * padding,
    ) {
        if let Some(path) =
            rounded_rect_path(bg_rect.x(), bg_rect.y(), bg_rect.width(), bg_rect.height(), 5.0)
        {
            let bg_paint = bgra_paint(255, 255, 255, 255);
            pixmap.fill_path(&path, &bg_paint, FillRule::Winding, Transform::identity(), None);
            bg_filled = true;
        }
    }

    let transform = Transform::from_translate(x, y).pre_scale(scale, -scale);
    let mut path_builder = PathBuilder::new();
    let mut current_x = 0.0;

    for ch in text.chars() {
        let glyph_id = face.glyph_index(ch).unwrap_or_default();
        let mut builder = PathBuilderWrapper {
            path_builder: &mut path_builder,
            transform: transform.post_translate(current_x, 0.0),
        };
        face.outline_glyph(glyph_id, &mut builder);
        if let Some(h_advance) = face.glyph_hor_advance(glyph_id) {
            current_x += h_advance as f32 * scale;
        }
    }

    if let Some(path) = path_builder.finish() {
        if bg_filled {
            let text_paint = bgra_paint(0, 0, 0, 255);
            pixmap.fill_path(&path, &text_paint, FillRule::Winding, Transform::identity(), None);
        } else {
            pixmap.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
        }
    }
}

fn draw_author_badge(
    pixmap: &mut PixmapMut,
    fonts: &FontSet,
    x: f32,
    y: f32,
    label: &str,
    role_color: u32,
) {
    if label.is_empty() {
        return;
    }
    let font_size = 11.0;
    let (tw, ascent, th) = fonts.measure_text(label, font_size);
    let pad_x = 5.0;
    let pad_y = 2.5;
    let bw = (tw + pad_x * 2.0).max(26.0);
    let bh = (th + pad_y * 2.0).max(16.0);
    let bx = x.max(4.0);
    let by = (y - bh - 2.0).max(4.0);
    if let Some(path) = rounded_rect_path(bx, by, bw, bh, 4.0) {
        let (r, g, b, _) = super::argb_to_rgba(role_color);
        let fill = bgra_paint(r, g, b, 235);
        pixmap.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);
    }
    let white = bgra_paint(255, 255, 255, 255);
    fonts.fill_text(pixmap, label, bx + pad_x, by + pad_y + ascent, font_size, &white);
}

fn draw_single_shape(
    pixmap: &mut PixmapMut,
    fonts: &FontSet,
    shape: &AnnotationShape,
    ox: f32,
    oy: f32,
    w: f32,
    h: f32,
) {
    let paint = argb_paint(shape.color);
    let stroke_w = shape.stroke_width.clamp(1.5, 10.0);
    let badge_color = shape.role.badge_color();
    match shape.kind {
        AnnotationKind::Rect => {
            if shape.points.len() < 2 {
                return;
            }
            let x1 = ox + shape.points[0].x * w;
            let y1 = oy + shape.points[0].y * h;
            let x2 = ox + shape.points[1].x * w;
            let y2 = oy + shape.points[1].y * h;
            let min_x = x1.min(x2);
            let min_y = y1.min(y2);
            let rw = (x1 - x2).abs();
            let rh = (y1 - y2).abs();
            if let Some(path) = rounded_rect_path(min_x, min_y, rw, rh, 6.0) {
                let mut stroke = Stroke::default();
                stroke.width = stroke_w;
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
            draw_author_badge(pixmap, fonts, min_x, min_y, &shape.author_label, badge_color);
        }
        AnnotationKind::Arrow => {
            if shape.points.len() < 2 {
                return;
            }
            let x1 = ox + shape.points[0].x * w;
            let y1 = oy + shape.points[0].y * h;
            let x2 = ox + shape.points[1].x * w;
            let y2 = oy + shape.points[1].y * h;
            let angle = (y2 - y1).atan2(x2 - x1);
            let head_len = 13.0f32.max(stroke_w * 4.5);
            let head_angle = 0.45f32;
            let bx = x2 - head_len * 0.72 * angle.cos();
            let by = y2 - head_len * 0.72 * angle.sin();
            stroke_line(pixmap, x1, y1, bx, by, stroke_w, &paint);
            let mut pb = PathBuilder::new();
            pb.move_to(x2, y2);
            pb.line_to(
                x2 - head_len * (angle - head_angle).cos(),
                y2 - head_len * (angle - head_angle).sin(),
            );
            pb.line_to(
                x2 - head_len * (angle + head_angle).cos(),
                y2 - head_len * (angle + head_angle).sin(),
            );
            pb.close();
            if let Some(path) = pb.finish() {
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
            draw_author_badge(pixmap, fonts, x1, y1, &shape.author_label, badge_color);
        }
        AnnotationKind::Freehand => {
            if shape.points.len() < 2 {
                return;
            }
            let mut pb = PathBuilder::new();
            pb.move_to(ox + shape.points[0].x * w, oy + shape.points[0].y * h);
            for pt in &shape.points[1..] {
                pb.line_to(ox + pt.x * w, oy + pt.y * h);
            }
            if let Some(path) = pb.finish() {
                let mut stroke = Stroke::default();
                stroke.width = stroke_w;
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        AnnotationKind::Text => {
            let Some(pt) = shape.points.first() else {
                return;
            };
            if shape.text.trim().is_empty() {
                return;
            }
            let font_size = shape.font_size.clamp(12.0, 36.0);
            let (tw, ascent, th) = fonts.measure_text(&shape.text, font_size);
            let pad_x = 9.0;
            let pad_y = 6.0;
            let bw = tw + pad_x * 2.0;
            let bh = th + pad_y * 2.0;
            let left = (ox + pt.x * w).clamp(ox + 6.0, (ox + w - bw - 6.0).max(ox + 6.0));
            let top = (oy + pt.y * h).clamp(oy + 22.0, (oy + h - bh - 6.0).max(oy + 22.0));
            if let Some(path) = rounded_rect_path(left, top, bw, bh, 6.0) {
                let bg = bgra_paint(18, 22, 32, 222);
                pixmap.fill_path(&path, &bg, FillRule::Winding, Transform::identity(), None);
                let mut stroke = Stroke::default();
                stroke.width = 1.8;
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
            let white = bgra_paint(255, 255, 255, 255);
            fonts.fill_text(
                pixmap,
                &shape.text,
                left + pad_x,
                top + pad_y + ascent,
                font_size,
                &white,
            );
            draw_author_badge(pixmap, fonts, left, top, &shape.author_label, badge_color);
        }
    }
}

fn draw_text_pin(pixmap: &mut PixmapMut, pin: &PendingTextPin, ox: f32, oy: f32, w: f32, h: f32) {
    let x = ox + pin.x * w;
    let y = oy + pin.y * h;
    let paint = argb_paint(pin.color);
    stroke_circle(pixmap, x, y, 7.0, 2.0, &paint);
    stroke_line(pixmap, x, y - 10.0, x, y + 10.0, 2.0, &paint);
}

fn display_rect_for(
    display_rects: &[(i32, i32, u32, u32)],
    display_idx: i32,
    fallback_w: u32,
    fallback_h: u32,
) -> (f32, f32, f32, f32) {
    if let Some(&(dx, dy, dw, dh)) = display_rects.get(display_idx.max(0) as usize) {
        (dx as f32, dy as f32, dw.max(1) as f32, dh.max(1) as f32)
    } else if let Some(&(dx, dy, dw, dh)) = display_rects.first() {
        (dx as f32, dy as f32, dw.max(1) as f32, dh.max(1) as f32)
    } else {
        (0.0, 0.0, fallback_w.max(1) as f32, fallback_h.max(1) as f32)
    }
}

pub(super) fn canvas_point_to_display_norm(
    display_rects: &[(i32, i32, u32, u32)],
    px: f32,
    py: f32,
    fallback_w: u32,
    fallback_h: u32,
) -> (i32, f32, f32) {
    for (idx, &(dx, dy, dw, dh)) in display_rects.iter().enumerate() {
        let fx = dx as f32;
        let fy = dy as f32;
        let fw = dw.max(1) as f32;
        let fh = dh.max(1) as f32;
        if px >= fx && px <= fx + fw && py >= fy && py <= fy + fh {
            return (idx as i32, ((px - fx) / fw).clamp(0.0, 1.0), ((py - fy) / fh).clamp(0.0, 1.0));
        }
    }
    let fw = fallback_w.max(1) as f32;
    let fh = fallback_h.max(1) as f32;
    (0, (px / fw).clamp(0.0, 1.0), (py / fh).clamp(0.0, 1.0))
}

pub(super) fn draw_annotations(
    pixmap: &mut PixmapMut,
    fonts: &FontSet,
    display_rects: &[(i32, i32, u32, u32)],
    shapes: &[AnnotationShape],
    draft: &HostDraftState,
) {
    let fw = pixmap.width();
    let fh = pixmap.height();
    for shape in shapes {
        let (ox, oy, w, h) = display_rect_for(display_rects, shape.display, fw, fh);
        draw_single_shape(pixmap, fonts, shape, ox, oy, w, h);
    }
    if let Some(active) = &draft.active_shape {
        let (ox, oy, w, h) = display_rect_for(display_rects, active.display, fw, fh);
        draw_single_shape(pixmap, fonts, active, ox, oy, w, h);
    }
    if let Some(pin) = &draft.text_pin {
        let (ox, oy, w, h) = display_rect_for(display_rects, pin.display, fw, fh);
        draw_text_pin(pixmap, pin, ox, oy, w, h);
    }
}

pub(super) fn draw_host_toolbar(
    pixmap: &mut PixmapMut,
    fonts: &FontSet,
    toolbar: &HostToolbarState,
    scale: f32,
) {
    let s = scale.max(1.0);
    let (tw, th) = toolbar.current_size();
    let w = tw * s;
    let h = th * s;

    if let Some(pill) = rounded_rect_path(0.5 * s, 0.5 * s, w - s, h - s, h * 0.5) {
        let bg = bgra_paint(24, 28, 38, 232);
        pixmap.fill_path(&pill, &bg, FillRule::Winding, Transform::identity(), None);
        let border = if !toolbar.expanded && toolbar.has_remote_activity {
            bgra_paint(34, 197, 94, 235)
        } else {
            bgra_paint(255, 255, 255, 58)
        };
        let mut st = Stroke::default();
        st.width = 1.0 * s;
        pixmap.stroke_path(&pill, &border, &st, Transform::identity(), None);
    }

    let green = bgra_paint(34, 197, 94, 255);
    let light = bgra_paint(226, 232, 240, 248);

    if !toolbar.expanded {
        fill_circle(pixmap, 13.0 * s, h * 0.5, 3.6 * s, &green);
        let (_, ascent, th_t) = fonts.measure_text("标注", 11.0 * s);
        fonts.fill_text(
            pixmap,
            "标注",
            22.0 * s,
            (h - th_t) * 0.5 + ascent,
            11.0 * s,
            &light,
        );
        let chev = bgra_paint(200, 210, 225, 235);
        stroke_line(pixmap, 57.0 * s, h * 0.5 - 2.0 * s, 60.5 * s, h * 0.5 + 2.0 * s, 1.4 * s, &chev);
        stroke_line(pixmap, 60.5 * s, h * 0.5 + 2.0 * s, 64.0 * s, h * 0.5 - 2.0 * s, 1.4 * s, &chev);
        return;
    }

    let cy = h * 0.5;
    fill_circle(pixmap, 13.0 * s, cy, 3.5 * s, &green);
    let (_, ascent, th_t) = fonts.measure_text("被控", 11.0 * s);
    fonts.fill_text(
        pixmap,
        "被控",
        21.0 * s,
        (h - th_t) * 0.5 + ascent,
        11.0 * s,
        &light,
    );

    let div = bgra_paint(255, 255, 255, 50);
    for dx in [56.0, 198.0, 270.0] {
        stroke_line(pixmap, dx * s, 7.0 * s, dx * s, h - 7.0 * s, 1.0 * s, &div);
    }

    let blue_active = bgra_paint(37, 99, 235, 248);
    let white = bgra_paint(255, 255, 255, 255);
    let icon_muted = bgra_paint(212, 220, 232, 235);
    let red_close = bgra_paint(248, 113, 113, 245);

    for btn in HostToolbarState::expanded_buttons() {
        let cx = (btn.x + btn.w * 0.5) * s;
        let cby = (btn.y + btn.h * 0.5) * s;
        match btn.hit {
            ToolbarHit::Tool(t) => {
                let active = toolbar.tool == t;
                if active {
                    fill_circle(pixmap, cx, cby, 11.0 * s, &blue_active);
                }
                let fg = if active { &white } else { &icon_muted };
                draw_tool_icon(pixmap, t, cx, cby, s, fg);
            }
            ToolbarHit::Color(idx) => {
                if toolbar.color_idx == idx {
                    stroke_circle(pixmap, cx, cby, 6.5 * s, 1.4 * s, &white);
                }
                fill_circle(pixmap, cx, cby, 4.6 * s, &argb_paint(TOOLBAR_COLORS[idx]));
            }
            ToolbarHit::Undo => {
                stroke_line(pixmap, cx - 1.0 * s, cby - 4.5 * s, cx - 5.0 * s, cby - 1.0 * s, 1.5 * s, &icon_muted);
                stroke_line(pixmap, cx - 5.0 * s, cby - 1.0 * s, cx - 1.0 * s, cby + 2.5 * s, 1.5 * s, &icon_muted);
                stroke_line(pixmap, cx - 4.5 * s, cby - 1.0 * s, cx + 3.5 * s, cby - 1.0 * s, 1.5 * s, &icon_muted);
                stroke_line(pixmap, cx + 3.5 * s, cby - 1.0 * s, cx + 3.5 * s, cby + 4.5 * s, 1.5 * s, &icon_muted);
                stroke_line(pixmap, cx + 3.5 * s, cby + 4.5 * s, cx - 1.0 * s, cby + 4.5 * s, 1.5 * s, &icon_muted);
            }
            ToolbarHit::ClearAll => {
                stroke_line(pixmap, cx - 5.0 * s, cby - 3.2 * s, cx + 5.0 * s, cby - 3.2 * s, 1.4 * s, &icon_muted);
                stroke_line(pixmap, cx - 2.0 * s, cby - 5.2 * s, cx + 2.0 * s, cby - 5.2 * s, 1.4 * s, &icon_muted);
                if let Some(p) = rounded_rect_path(cx - 3.6 * s, cby - 3.2 * s, 7.2 * s, 8.0 * s, 1.0 * s) {
                    let mut st = Stroke::default();
                    st.width = 1.4 * s;
                    pixmap.stroke_path(&p, &icon_muted, &st, Transform::identity(), None);
                }
            }
            ToolbarHit::Collapse => {
                stroke_line(pixmap, cx - 4.2 * s, cby - 4.2 * s, cx + 4.2 * s, cby + 4.2 * s, 1.6 * s, &red_close);
                stroke_line(pixmap, cx + 4.2 * s, cby - 4.2 * s, cx - 4.2 * s, cby + 4.2 * s, 1.6 * s, &red_close);
            }
            ToolbarHit::ExpandCollapsed => {}
        }
    }
}

fn draw_tool_icon(pixmap: &mut PixmapMut, tool: HostTool, cx: f32, cy: f32, s: f32, fg: &Paint) {
    match tool {
        HostTool::Passthrough => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 4.0 * s, cy - 5.5 * s);
            pb.line_to(cx - 4.0 * s, cy + 4.8 * s);
            pb.line_to(cx - 0.8 * s, cy + 2.2 * s);
            pb.line_to(cx + 1.8 * s, cy + 5.6 * s);
            pb.line_to(cx + 3.4 * s, cy + 4.6 * s);
            pb.line_to(cx + 0.8 * s, cy + 1.2 * s);
            pb.line_to(cx + 4.5 * s, cy + 1.2 * s);
            pb.close();
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, fg, FillRule::Winding, Transform::identity(), None);
            }
        }
        HostTool::Rect => {
            if let Some(p) = rounded_rect_path(cx - 5.5 * s, cy - 4.4 * s, 11.0 * s, 8.8 * s, 1.5 * s) {
                let mut st = Stroke::default();
                st.width = 1.5 * s;
                pixmap.stroke_path(&p, fg, &st, Transform::identity(), None);
            }
        }
        HostTool::Arrow => {
            stroke_line(pixmap, cx - 4.8 * s, cy + 4.8 * s, cx + 4.8 * s, cy - 4.8 * s, 1.5 * s, fg);
            stroke_line(pixmap, cx - 0.5 * s, cy - 4.8 * s, cx + 4.8 * s, cy - 4.8 * s, 1.5 * s, fg);
            stroke_line(pixmap, cx + 4.8 * s, cy - 4.8 * s, cx + 4.8 * s, cy + 0.5 * s, 1.5 * s, fg);
        }
        HostTool::Freehand => {
            stroke_line(pixmap, cx - 4.5 * s, cy + 4.5 * s, cx + 4.5 * s, cy - 4.5 * s, 1.6 * s, fg);
            stroke_line(pixmap, cx + 2.0 * s, cy - 4.8 * s, cx + 4.8 * s, cy - 2.0 * s, 1.5 * s, fg);
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 5.5 * s, cy + 5.5 * s);
            pb.line_to(cx - 2.5 * s, cy + 4.8 * s);
            pb.line_to(cx - 4.8 * s, cy + 2.5 * s);
            pb.close();
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, fg, FillRule::Winding, Transform::identity(), None);
            }
        }
        HostTool::Text => {
            stroke_line(pixmap, cx - 4.8 * s, cy - 4.5 * s, cx + 4.8 * s, cy - 4.5 * s, 1.6 * s, fg);
            stroke_line(pixmap, cx, cy - 4.5 * s, cx, cy + 5.0 * s, 1.6 * s, fg);
            stroke_line(pixmap, cx - 2.2 * s, cy + 5.0 * s, cx + 2.2 * s, cy + 5.0 * s, 1.4 * s, fg);
        }
    }
}
