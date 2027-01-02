use base::message_proto::{
    annotation_message::Action as ProtoAction,
    annotation_shape::{AuthorRole as ProtoRole, Kind as ProtoKind},
    AnnotationMessage, AnnotationPoint as ProtoPoint, AnnotationShape as ProtoShape,
};
use hbb_common::ResultType;
use serde_derive::{Deserialize, Serialize};

pub const MAX_ANNOTATION_SHAPES: usize = 256;
pub const MAX_FREEHAND_POINTS: usize = 512;
pub const MAX_TEXT_CHARS: usize = 512;

pub const COLOR_RED: u32 = 0xFFEF4444;
pub const COLOR_BLUE: u32 = 0xFF3B82F6;
pub const COLOR_YELLOW: u32 = 0xFFFACC15;
pub const COLOR_GREEN: u32 = 0xFF22C55E;

pub const TOOLBAR_COLORS: [u32; 4] = [COLOR_RED, COLOR_BLUE, COLOR_YELLOW, COLOR_GREEN];

pub const DEFAULT_CONTROLLER_COLOR: u32 = COLOR_RED;
pub const DEFAULT_CONTROLLED_COLOR: u32 = COLOR_GREEN;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnnotationPoint {
    pub x: f32,
    pub y: f32,
}

impl AnnotationPoint {
    pub fn sanitized(self) -> Self {
        let x = if self.x.is_finite() {
            self.x.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let y = if self.y.is_finite() {
            self.y.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Rect,
    Arrow,
    Freehand,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationRole {
    Controller,
    Controlled,
}

impl AnnotationRole {
    pub fn default_label(self) -> &'static str {
        match self {
            Self::Controller => "主控",
            Self::Controlled => "被控",
        }
    }

    pub fn badge_color(self) -> u32 {
        match self {
            Self::Controller => DEFAULT_CONTROLLER_COLOR,
            Self::Controlled => DEFAULT_CONTROLLED_COLOR,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationShape {
    pub id: String,
    pub kind: AnnotationKind,
    pub role: AnnotationRole,
    #[serde(default)]
    pub author_label: String,
    #[serde(default)]
    pub display: i32,
    #[serde(default = "default_shape_color")]
    pub color: u32,
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f32,
    #[serde(default)]
    pub points: Vec<AnnotationPoint>,
    #[serde(default)]
    pub text: String,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
}

fn default_shape_color() -> u32 {
    DEFAULT_CONTROLLER_COLOR
}

fn default_stroke_width() -> f32 {
    2.5
}

fn default_font_size() -> f32 {
    14.0
}

impl AnnotationShape {
    pub fn sanitized(mut self) -> Self {
        if self.author_label.trim().is_empty() {
            self.author_label = self.role.default_label().to_string();
        } else {
            self.author_label = self.author_label.chars().take(24).collect();
        }
        self.stroke_width = if self.stroke_width.is_finite() {
            self.stroke_width.clamp(1.0, 12.0)
        } else {
            default_stroke_width()
        };
        self.font_size = if self.font_size.is_finite() {
            self.font_size.clamp(10.0, 48.0)
        } else {
            default_font_size()
        };
        if self.color == 0 {
            self.color = self.role.badge_color();
        }
        let max_pts = match self.kind {
            AnnotationKind::Freehand => MAX_FREEHAND_POINTS,
            AnnotationKind::Text => 1,
            AnnotationKind::Rect | AnnotationKind::Arrow => 2,
        };
        if self.points.len() > max_pts {
            if self.kind == AnnotationKind::Freehand {
                self.points = downsample_points(&self.points, max_pts);
            } else {
                self.points.truncate(max_pts);
            }
        }
        for pt in &mut self.points {
            *pt = pt.sanitized();
        }
        if self.text.chars().count() > MAX_TEXT_CHARS {
            self.text = self.text.chars().take(MAX_TEXT_CHARS).collect();
        }
        self
    }

    pub fn is_valid(&self) -> bool {
        if self.id.is_empty() {
            return false;
        }
        match self.kind {
            AnnotationKind::Rect | AnnotationKind::Arrow => self.points.len() >= 2,
            AnnotationKind::Freehand => self.points.len() >= 2,
            AnnotationKind::Text => !self.points.is_empty() && !self.text.trim().is_empty(),
        }
    }

    pub fn from_proto(p: &ProtoShape) -> Self {
        let kind = match p.kind.enum_value_or(ProtoKind::Rect) {
            ProtoKind::Rect => AnnotationKind::Rect,
            ProtoKind::Arrow => AnnotationKind::Arrow,
            ProtoKind::Freehand => AnnotationKind::Freehand,
            ProtoKind::Text => AnnotationKind::Text,
        };
        let role = match p.role.enum_value_or(ProtoRole::Controller) {
            ProtoRole::Controller => AnnotationRole::Controller,
            ProtoRole::Controlled => AnnotationRole::Controlled,
        };
        let points = p
            .points
            .iter()
            .map(|pt| AnnotationPoint { x: pt.x, y: pt.y })
            .collect();
        Self {
            id: p.id.clone(),
            kind,
            role,
            author_label: p.author_label.clone(),
            display: p.display,
            color: p.color,
            stroke_width: p.stroke_width,
            points,
            text: p.text.clone(),
            font_size: p.font_size,
        }
        .sanitized()
    }

    pub fn to_proto(&self) -> ProtoShape {
        let mut p = ProtoShape::new();
        p.id = self.id.clone();
        p.kind = match self.kind {
            AnnotationKind::Rect => ProtoKind::Rect,
            AnnotationKind::Arrow => ProtoKind::Arrow,
            AnnotationKind::Freehand => ProtoKind::Freehand,
            AnnotationKind::Text => ProtoKind::Text,
        }
        .into();
        p.role = match self.role {
            AnnotationRole::Controller => ProtoRole::Controller,
            AnnotationRole::Controlled => ProtoRole::Controlled,
        }
        .into();
        p.author_label = self.author_label.clone();
        p.display = self.display;
        p.color = self.color;
        p.stroke_width = self.stroke_width;
        p.points = self
            .points
            .iter()
            .map(|pt| {
                let mut pp = ProtoPoint::new();
                pp.x = pt.x;
                pp.y = pt.y;
                pp
            })
            .collect();
        p.text = self.text.clone();
        p.font_size = self.font_size;
        p
    }
}

fn downsample_points(points: &[AnnotationPoint], max_pts: usize) -> Vec<AnnotationPoint> {
    if points.len() <= max_pts || max_pts < 2 {
        return points.to_vec();
    }
    let last_idx = points.len() - 1;
    let mut out = Vec::with_capacity(max_pts);
    for i in 0..max_pts {
        let idx = (i * last_idx) / (max_pts - 1);
        out.push(points[idx]);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationAction {
    Upsert,
    Undo,
    ClearMine,
    ClearAll,
    SetActive,
    Sync,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationCommand {
    pub action: AnnotationAction,
    #[serde(default = "default_role")]
    pub role: AnnotationRole,
    #[serde(default)]
    pub shape: Option<AnnotationShape>,
    #[serde(default)]
    pub shapes: Vec<AnnotationShape>,
    #[serde(default)]
    pub active: bool,
}

fn default_role() -> AnnotationRole {
    AnnotationRole::Controller
}

impl AnnotationCommand {
    pub fn from_proto(msg: &AnnotationMessage) -> Self {
        let action = match msg.action.enum_value_or(ProtoAction::Upsert) {
            ProtoAction::Upsert => AnnotationAction::Upsert,
            ProtoAction::Undo => AnnotationAction::Undo,
            ProtoAction::ClearMine => AnnotationAction::ClearMine,
            ProtoAction::ClearAll => AnnotationAction::ClearAll,
            ProtoAction::SetActive => AnnotationAction::SetActive,
            ProtoAction::Sync => AnnotationAction::Sync,
        };
        let role = match msg.role.enum_value_or(ProtoRole::Controller) {
            ProtoRole::Controller => AnnotationRole::Controller,
            ProtoRole::Controlled => AnnotationRole::Controlled,
        };
        let shape = msg.shape.as_ref().map(AnnotationShape::from_proto);
        let shapes = msg
            .shapes
            .iter()
            .take(MAX_ANNOTATION_SHAPES)
            .map(AnnotationShape::from_proto)
            .filter(AnnotationShape::is_valid)
            .collect();
        Self {
            action,
            role,
            shape,
            shapes,
            active: msg.active,
        }
    }

    pub fn to_proto(&self) -> AnnotationMessage {
        let mut msg = AnnotationMessage::new();
        msg.action = match self.action {
            AnnotationAction::Upsert => ProtoAction::Upsert,
            AnnotationAction::Undo => ProtoAction::Undo,
            AnnotationAction::ClearMine => ProtoAction::ClearMine,
            AnnotationAction::ClearAll => ProtoAction::ClearAll,
            AnnotationAction::SetActive => ProtoAction::SetActive,
            AnnotationAction::Sync => ProtoAction::Sync,
        }
        .into();
        msg.role = match self.role {
            AnnotationRole::Controller => ProtoRole::Controller,
            AnnotationRole::Controlled => ProtoRole::Controlled,
        }
        .into();
        if let Some(shape) = &self.shape {
            msg.shape = Some(shape.to_proto()).into();
        }
        msg.shapes = self.shapes.iter().map(AnnotationShape::to_proto).collect();
        msg.active = self.active;
        msg
    }

    pub fn from_json(json: &str) -> ResultType<Self> {
        Ok(serde_json::from_str(json)?)
    }

    pub fn to_json(&self) -> ResultType<String> {
        Ok(serde_json::to_string(self)?)
    }
}

#[derive(Debug, Default, Clone)]
pub struct AnnotationStore {
    pub shapes: Vec<AnnotationShape>,
}

impl AnnotationStore {
    pub fn apply(&mut self, cmd: &AnnotationCommand) -> bool {
        match cmd.action {
            AnnotationAction::Upsert => {
                let Some(shape) = cmd.shape.clone().map(AnnotationShape::sanitized) else {
                    return false;
                };
                if !shape.is_valid() {
                    return false;
                }
                if let Some(existing) = self.shapes.iter_mut().find(|s| s.id == shape.id) {
                    *existing = shape;
                } else {
                    if self.shapes.len() >= MAX_ANNOTATION_SHAPES {
                        self.shapes.remove(0);
                    }
                    self.shapes.push(shape);
                }
                true
            }
            AnnotationAction::Undo => {
                if let Some(pos) = self.shapes.iter().rposition(|s| s.role == cmd.role) {
                    self.shapes.remove(pos);
                    true
                } else {
                    false
                }
            }
            AnnotationAction::ClearMine => {
                let before = self.shapes.len();
                self.shapes.retain(|s| s.role != cmd.role);
                self.shapes.len() != before
            }
            AnnotationAction::ClearAll => {
                if self.shapes.is_empty() {
                    false
                } else {
                    self.shapes.clear();
                    true
                }
            }
            AnnotationAction::Sync => {
                self.shapes = cmd
                    .shapes
                    .iter()
                    .take(MAX_ANNOTATION_SHAPES)
                    .cloned()
                    .map(AnnotationShape::sanitized)
                    .filter(AnnotationShape::is_valid)
                    .collect();
                true
            }
            AnnotationAction::SetActive => false,
        }
    }

    pub fn snapshot_command(&self, role: AnnotationRole, active: bool) -> AnnotationCommand {
        AnnotationCommand {
            action: AnnotationAction::Sync,
            role,
            shape: None,
            shapes: self.shapes.clone(),
            active,
        }
    }
}

/// Messages sent from the `--whiteboard` desktop overlay process back to the host server / CM.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c")]
pub enum WhiteboardFeedback {
    HostCommand(AnnotationCommand),
    RequestHostText {
        display: i32,
        x: f32,
        y: f32,
        color: u32,
    },
    ToolbarExpanded(bool),
}

/// Compact 30px desktop host toolbar geometry and state machine (shared across Win/Mac/Linux).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostTool {
    Passthrough,
    Rect,
    Arrow,
    Freehand,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarHit {
    ExpandCollapsed,
    Tool(HostTool),
    Color(usize),
    Undo,
    ClearAll,
    Collapse,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolbarButtonRect {
    pub hit: ToolbarHit,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const HOST_COLLAPSED_WIDTH: f32 = 76.0;
pub const HOST_COLLAPSED_HEIGHT: f32 = 24.0;
pub const HOST_EXPANDED_WIDTH: f32 = 360.0;
pub const HOST_EXPANDED_HEIGHT: f32 = 30.0;

#[derive(Debug, Clone)]
pub struct HostToolbarState {
    pub visible: bool,
    pub expanded: bool,
    pub tool: HostTool,
    pub color_idx: usize,
    pub has_remote_activity: bool,
}

impl Default for HostToolbarState {
    fn default() -> Self {
        Self {
            visible: false,
            expanded: false,
            tool: HostTool::Passthrough,
            color_idx: 3, // Default green for controlled host
            has_remote_activity: false,
        }
    }
}

impl HostToolbarState {
    pub fn current_color(&self) -> u32 {
        TOOLBAR_COLORS
            .get(self.color_idx)
            .copied()
            .unwrap_or(DEFAULT_CONTROLLED_COLOR)
    }

    pub fn is_canvas_interactive(&self) -> bool {
        self.visible && self.expanded && self.tool != HostTool::Passthrough
    }

    pub fn current_size(&self) -> (f32, f32) {
        if self.expanded {
            (HOST_EXPANDED_WIDTH, HOST_EXPANDED_HEIGHT)
        } else {
            (HOST_COLLAPSED_WIDTH, HOST_COLLAPSED_HEIGHT)
        }
    }

    pub fn expanded_buttons() -> [ToolbarButtonRect; 12] {
        // 360x30 slim capsule:
        // [0..52] "• 被控" badge | [56] divider | [62..194] 5 tool buttons (24x24, gap 3)
        // | [198] divider | [204..266] 4 color dots (slot 15x24) | [270] divider
        // | [276..354] 3 action buttons (24x24, gap 3)
        let y = 3.0;
        let bs = 24.0;
        let step = 27.0;
        [
            ToolbarButtonRect {
                hit: ToolbarHit::Tool(HostTool::Passthrough),
                x: 62.0,
                y,
                w: bs,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Tool(HostTool::Rect),
                x: 62.0 + step,
                y,
                w: bs,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Tool(HostTool::Arrow),
                x: 62.0 + step * 2.0,
                y,
                w: bs,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Tool(HostTool::Freehand),
                x: 62.0 + step * 3.0,
                y,
                w: bs,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Tool(HostTool::Text),
                x: 62.0 + step * 4.0,
                y,
                w: bs,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Color(0),
                x: 204.0,
                y,
                w: 15.0,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Color(1),
                x: 220.0,
                y,
                w: 15.0,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Color(2),
                x: 236.0,
                y,
                w: 15.0,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Color(3),
                x: 252.0,
                y,
                w: 15.0,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Undo,
                x: 276.0,
                y,
                w: bs,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::ClearAll,
                x: 276.0 + step,
                y,
                w: bs,
                h: bs,
            },
            ToolbarButtonRect {
                hit: ToolbarHit::Collapse,
                x: 276.0 + step * 2.0,
                y,
                w: bs,
                h: bs,
            },
        ]
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<ToolbarHit> {
        if !self.visible {
            return None;
        }
        if !self.expanded {
            if (0.0..=HOST_COLLAPSED_WIDTH).contains(&x)
                && (0.0..=HOST_COLLAPSED_HEIGHT).contains(&y)
            {
                return Some(ToolbarHit::ExpandCollapsed);
            }
            return None;
        }
        for btn in Self::expanded_buttons() {
            if x >= btn.x && x <= btn.x + btn.w && y >= btn.y && y <= btn.y + btn.h {
                return Some(btn.hit);
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct PendingTextPin {
    pub display: i32,
    pub x: f32,
    pub y: f32,
    pub color: u32,
}

#[derive(Debug, Default)]
pub struct HostDraftState {
    pub active_shape: Option<AnnotationShape>,
    pub text_pin: Option<PendingTextPin>,
    seq: u64,
}

impl HostDraftState {
    pub fn next_id(&mut self) -> String {
        self.seq = self.seq.wrapping_add(1);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        format!("host-{}-{}", ts, self.seq)
    }

    pub fn begin_drag(
        &mut self,
        tool: HostTool,
        display: i32,
        norm_x: f32,
        norm_y: f32,
        color: u32,
    ) -> Option<WhiteboardFeedback> {
        let pt = AnnotationPoint {
            x: norm_x,
            y: norm_y,
        }
        .sanitized();
        match tool {
            HostTool::Passthrough => None,
            HostTool::Text => {
                self.active_shape = None;
                self.text_pin = Some(PendingTextPin {
                    display,
                    x: pt.x,
                    y: pt.y,
                    color,
                });
                Some(WhiteboardFeedback::RequestHostText {
                    display,
                    x: pt.x,
                    y: pt.y,
                    color,
                })
            }
            HostTool::Rect | HostTool::Arrow | HostTool::Freehand => {
                self.text_pin = None;
                let kind = match tool {
                    HostTool::Rect => AnnotationKind::Rect,
                    HostTool::Arrow => AnnotationKind::Arrow,
                    HostTool::Freehand => AnnotationKind::Freehand,
                    _ => unreachable!(),
                };
                let id = self.next_id();
                self.active_shape = Some(AnnotationShape {
                    id,
                    kind,
                    role: AnnotationRole::Controlled,
                    author_label: AnnotationRole::Controlled.default_label().to_string(),
                    display,
                    color,
                    stroke_width: 2.5,
                    points: vec![pt, pt],
                    text: String::new(),
                    font_size: 14.0,
                });
                None
            }
        }
    }

    pub fn update_drag(&mut self, norm_x: f32, norm_y: f32) -> bool {
        let Some(shape) = self.active_shape.as_mut() else {
            return false;
        };
        let pt = AnnotationPoint {
            x: norm_x,
            y: norm_y,
        }
        .sanitized();
        match shape.kind {
            AnnotationKind::Rect | AnnotationKind::Arrow => {
                if shape.points.len() >= 2 {
                    shape.points[1] = pt;
                } else {
                    shape.points.push(pt);
                }
                true
            }
            AnnotationKind::Freehand => {
                if let Some(last) = shape.points.last() {
                    let dx = pt.x - last.x;
                    let dy = pt.y - last.y;
                    if dx * dx + dy * dy < 0.000015 {
                        return false;
                    }
                }
                if shape.points.len() < MAX_FREEHAND_POINTS {
                    shape.points.push(pt);
                    true
                } else {
                    false
                }
            }
            AnnotationKind::Text => false,
        }
    }

    pub fn finish_drag(&mut self) -> Option<AnnotationShape> {
        let shape = self.active_shape.take()?;
        let sanitized = shape.sanitized();
        if !sanitized.is_valid() {
            return None;
        }
        match sanitized.kind {
            AnnotationKind::Rect | AnnotationKind::Arrow => {
                let dx = (sanitized.points[1].x - sanitized.points[0].x).abs();
                let dy = (sanitized.points[1].y - sanitized.points[0].y).abs();
                if dx < 0.004 && dy < 0.004 {
                    return None;
                }
            }
            AnnotationKind::Freehand => {
                if sanitized.points.len() < 2 {
                    return None;
                }
            }
            AnnotationKind::Text => {}
        }
        Some(sanitized)
    }

    pub fn cancel(&mut self) {
        self.active_shape = None;
        self.text_pin = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_rect(id: &str, role: AnnotationRole) -> AnnotationShape {
        AnnotationShape {
            id: id.to_string(),
            kind: AnnotationKind::Rect,
            role,
            author_label: role.default_label().to_string(),
            display: 0,
            color: role.badge_color(),
            stroke_width: 2.5,
            points: vec![
                AnnotationPoint { x: 0.1, y: 0.2 },
                AnnotationPoint { x: 0.4, y: 0.5 },
            ],
            text: String::new(),
            font_size: 14.0,
        }
    }

    #[test]
    fn undo_is_scoped_to_author_role() {
        let mut store = AnnotationStore::default();
        assert!(store.apply(&AnnotationCommand {
            action: AnnotationAction::Upsert,
            role: AnnotationRole::Controller,
            shape: Some(make_rect("c1", AnnotationRole::Controller)),
            shapes: vec![],
            active: true,
        }));
        assert!(store.apply(&AnnotationCommand {
            action: AnnotationAction::Upsert,
            role: AnnotationRole::Controlled,
            shape: Some(make_rect("h1", AnnotationRole::Controlled)),
            shapes: vec![],
            active: true,
        }));
        assert!(store.apply(&AnnotationCommand {
            action: AnnotationAction::Upsert,
            role: AnnotationRole::Controller,
            shape: Some(make_rect("c2", AnnotationRole::Controller)),
            shapes: vec![],
            active: true,
        }));

        // Controller undo must remove c2, preserving h1 and c1.
        assert!(store.apply(&AnnotationCommand {
            action: AnnotationAction::Undo,
            role: AnnotationRole::Controller,
            shape: None,
            shapes: vec![],
            active: true,
        }));
        let ids: Vec<&str> = store.shapes.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["c1", "h1"]);

        // Controlled undo must remove h1, preserving c1.
        assert!(store.apply(&AnnotationCommand {
            action: AnnotationAction::Undo,
            role: AnnotationRole::Controlled,
            shape: None,
            shapes: vec![],
            active: true,
        }));
        let ids: Vec<&str> = store.shapes.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["c1"]);
    }

    #[test]
    fn clear_mine_preserves_peer_shapes_while_clear_all_empties() {
        let mut store = AnnotationStore::default();
        store.apply(&AnnotationCommand {
            action: AnnotationAction::Upsert,
            role: AnnotationRole::Controller,
            shape: Some(make_rect("c1", AnnotationRole::Controller)),
            shapes: vec![],
            active: true,
        });
        store.apply(&AnnotationCommand {
            action: AnnotationAction::Upsert,
            role: AnnotationRole::Controlled,
            shape: Some(make_rect("h1", AnnotationRole::Controlled)),
            shapes: vec![],
            active: true,
        });

        assert!(store.apply(&AnnotationCommand {
            action: AnnotationAction::ClearMine,
            role: AnnotationRole::Controller,
            shape: None,
            shapes: vec![],
            active: true,
        }));
        assert_eq!(store.shapes.len(), 1);
        assert_eq!(store.shapes[0].id, "h1");

        assert!(store.apply(&AnnotationCommand {
            action: AnnotationAction::ClearAll,
            role: AnnotationRole::Controlled,
            shape: None,
            shapes: vec![],
            active: true,
        }));
        assert!(store.shapes.is_empty());
    }

    #[test]
    fn proto_and_json_roundtrip_preserves_shape_and_role() {
        let mut text_shape = make_rect("t1", AnnotationRole::Controlled);
        text_shape.kind = AnnotationKind::Text;
        text_shape.points = vec![AnnotationPoint { x: 0.35, y: 0.65 }];
        text_shape.text = "收到，这里已确认通过".to_string();
        text_shape.author_label = "被控".to_string();

        let cmd = AnnotationCommand {
            action: AnnotationAction::Upsert,
            role: AnnotationRole::Controlled,
            shape: Some(text_shape),
            shapes: vec![],
            active: true,
        };
        let proto = cmd.to_proto();
        let from_proto = AnnotationCommand::from_proto(&proto);
        assert_eq!(from_proto, cmd);

        let json = cmd.to_json().expect("serialize");
        let from_json = AnnotationCommand::from_json(&json).expect("deserialize");
        assert_eq!(from_json, cmd);
    }

    #[test]
    fn host_toolbar_hit_testing_matches_collapsed_and_expanded_states() {
        let mut state = HostToolbarState::default();
        assert_eq!(state.hit_test(10.0, 10.0), None);

        state.visible = true;
        assert_eq!(state.hit_test(30.0, 12.0), Some(ToolbarHit::ExpandCollapsed));
        assert!(!state.is_canvas_interactive());

        state.expanded = true;
        assert_eq!(
            state.hit_test(95.0, 15.0),
            Some(ToolbarHit::Tool(HostTool::Rect))
        );
        assert_eq!(state.hit_test(258.0, 15.0), Some(ToolbarHit::Color(3)));
        assert_eq!(state.hit_test(338.0, 15.0), Some(ToolbarHit::Collapse));

        state.tool = HostTool::Rect;
        assert!(state.is_canvas_interactive());
        state.tool = HostTool::Passthrough;
        assert!(!state.is_canvas_interactive());
    }

    #[test]
    fn host_draft_state_commits_rect_and_requests_text_pin() {
        let mut draft = HostDraftState::default();
        assert!(draft
            .begin_drag(HostTool::Rect, 0, 0.2, 0.3, COLOR_GREEN)
            .is_none());
        assert!(draft.update_drag(0.6, 0.7));
        let shape = draft.finish_drag().expect("valid rect");
        assert_eq!(shape.kind, AnnotationKind::Rect);
        assert_eq!(shape.role, AnnotationRole::Controlled);
        assert_eq!(shape.author_label, "被控");
        assert_eq!(shape.points.len(), 2);

        let fb = draft
            .begin_drag(HostTool::Text, 1, 0.4, 0.5, COLOR_GREEN)
            .expect("text mode emits feedback");
        assert_eq!(
            fb,
            WhiteboardFeedback::RequestHostText {
                display: 1,
                x: 0.4,
                y: 0.5,
                color: COLOR_GREEN,
            }
        );
        assert!(draft.text_pin.is_some());
        draft.cancel();
        assert!(draft.text_pin.is_none());
    }
}
