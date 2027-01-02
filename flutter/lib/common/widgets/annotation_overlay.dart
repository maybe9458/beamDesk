import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';

import '../../common.dart';
import '../../consts.dart';
import '../../models/model.dart';
import '../../models/platform_model.dart';

enum AnnotationTool {
  passthrough,
  rect,
  arrow,
  freehand,
  text,
}

const List<Color> kAnnotationColors = [
  Color(0xFFEF4444), // Red (default controller)
  Color(0xFF3B82F6), // Blue
  Color(0xFFFACC15), // Yellow
  Color(0xFF22C55E), // Green (default controlled)
];

const int kAnnotationRoleController = 0;
const int kAnnotationRoleControlled = 1;

class AnnotationShapeData {
  final String id;
  final String kind; // 'rect' | 'arrow' | 'freehand' | 'text'
  final String role; // 'controller' | 'controlled'
  final String authorLabel;
  final int display;
  final int color;
  final double strokeWidth;
  final List<Offset> points;
  final String text;
  final double fontSize;

  const AnnotationShapeData({
    required this.id,
    required this.kind,
    required this.role,
    required this.authorLabel,
    required this.display,
    required this.color,
    this.strokeWidth = 2.5,
    required this.points,
    this.text = '',
    this.fontSize = 14.0,
  });

  bool get isController => role == 'controller';

  Color get badgeColor =>
      isController ? kAnnotationColors[0] : kAnnotationColors[3];

  AnnotationShapeData copyWith({
    List<Offset>? points,
    String? text,
  }) {
    return AnnotationShapeData(
      id: id,
      kind: kind,
      role: role,
      authorLabel: authorLabel,
      display: display,
      color: color,
      strokeWidth: strokeWidth,
      points: points ?? this.points,
      text: text ?? this.text,
      fontSize: fontSize,
    );
  }

  Map<String, dynamic> toJson() => {
        'id': id,
        'kind': kind,
        'role': role,
        'author_label': authorLabel,
        'display': display,
        'color': color,
        'stroke_width': strokeWidth,
        'points': points.map((p) => {'x': p.dx, 'y': p.dy}).toList(),
        'text': text,
        'font_size': fontSize,
      };

  static AnnotationShapeData? fromJson(Map<String, dynamic>? map) {
    if (map == null) return null;
    final id = map['id']?.toString() ?? '';
    final kind = map['kind']?.toString() ?? 'rect';
    if (id.isEmpty) return null;
    final role = map['role']?.toString() == 'controlled'
        ? 'controlled'
        : 'controller';
    final rawPoints = (map['points'] as List?) ?? const [];
    final pts = <Offset>[];
    for (final p in rawPoints) {
      if (p is Map) {
        final x = (p['x'] as num?)?.toDouble();
        final y = (p['y'] as num?)?.toDouble();
        if (x != null && y != null && x.isFinite && y.isFinite) {
          pts.add(Offset(x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)));
        }
      }
    }
    final defaultColor = role == 'controlled'
        ? kAnnotationColors[3].value
        : kAnnotationColors[0].value;
    return AnnotationShapeData(
      id: id,
      kind: kind,
      role: role,
      authorLabel: map['author_label']?.toString() ?? '',
      display: (map['display'] as num?)?.toInt() ?? 0,
      color: (map['color'] as num?)?.toInt() ?? defaultColor,
      strokeWidth: (map['stroke_width'] as num?)?.toDouble() ?? 2.5,
      points: pts,
      text: map['text']?.toString() ?? '',
      fontSize: (map['font_size'] as num?)?.toDouble() ?? 14.0,
    );
  }
}

class AnnotationNormPoint {
  final int display;
  final Offset norm;

  const AnnotationNormPoint(this.display, this.norm);
}

/// Maps a local position inside the remote canvas stack into `(displayIdx, normalized 0..1)`.
AnnotationNormPoint? canvasOffsetToDisplayNorm({
  required Offset localPos,
  required Offset imageOrigin,
  required double scale,
  required double displayWidth,
  required double displayHeight,
  required int currentDisplay,
  List<Display> displays = const [],
  Rect? allDisplaysRect,
}) {
  if (scale <= 0 || displayWidth <= 0 || displayHeight <= 0) {
    return null;
  }
  final renderedW = displayWidth * scale;
  final renderedH = displayHeight * scale;
  final relX = (localPos.dx - imageOrigin.dx) / renderedW;
  final relY = (localPos.dy - imageOrigin.dy) / renderedH;
  if (relX < -0.02 || relX > 1.02 || relY < -0.02 || relY > 1.02) {
    return null;
  }

  if (currentDisplay == kAllDisplayValue &&
      displays.length > 1 &&
      allDisplaysRect != null &&
      allDisplaysRect.width > 0 &&
      allDisplaysRect.height > 0) {
    final imgX = allDisplaysRect.left + relX.clamp(0.0, 1.0) * allDisplaysRect.width;
    final imgY = allDisplaysRect.top + relY.clamp(0.0, 1.0) * allDisplaysRect.height;
    for (var i = 0; i < displays.length; i++) {
      final d = displays[i];
      if (d.width <= 0 || d.height <= 0) continue;
      if (imgX >= d.x &&
          imgX <= d.x + d.width &&
          imgY >= d.y &&
          imgY <= d.y + d.height) {
        return AnnotationNormPoint(
          i,
          Offset(
            ((imgX - d.x) / d.width).clamp(0.0, 1.0),
            ((imgY - d.y) / d.height).clamp(0.0, 1.0),
          ),
        );
      }
    }
    return AnnotationNormPoint(
        0, Offset(relX.clamp(0.0, 1.0), relY.clamp(0.0, 1.0)));
  }

  final displayIdx = currentDisplay < 0 ? 0 : currentDisplay;
  return AnnotationNormPoint(
    displayIdx,
    Offset(relX.clamp(0.0, 1.0), relY.clamp(0.0, 1.0)),
  );
}

/// Maps `(displayIdx, normalized 0..1)` back to local canvas coordinates for rendering.
Offset? displayNormToCanvasOffset({
  required int display,
  required Offset norm,
  required Offset imageOrigin,
  required double scale,
  required double displayWidth,
  required double displayHeight,
  required int currentDisplay,
  List<Display> displays = const [],
  Rect? allDisplaysRect,
}) {
  if (scale <= 0 || displayWidth <= 0 || displayHeight <= 0) {
    return null;
  }
  if (currentDisplay == kAllDisplayValue &&
      displays.length > 1 &&
      allDisplaysRect != null &&
      allDisplaysRect.width > 0 &&
      allDisplaysRect.height > 0) {
    final idx = display.clamp(0, displays.length - 1);
    final d = displays[idx];
    final imgX = d.x + norm.dx * d.width;
    final imgY = d.y + norm.dy * d.height;
    final relX = (imgX - allDisplaysRect.left) / allDisplaysRect.width;
    final relY = (imgY - allDisplaysRect.top) / allDisplaysRect.height;
    return Offset(
      imageOrigin.dx + relX * displayWidth * scale,
      imageOrigin.dy + relY * displayHeight * scale,
    );
  }
  final activeDisplay = currentDisplay < 0 ? 0 : currentDisplay;
  if (display != activeDisplay) {
    return null;
  }
  return Offset(
    imageOrigin.dx + norm.dx * displayWidth * scale,
    imageOrigin.dy + norm.dy * displayHeight * scale,
  );
}

class AnnotationSessionController {
  final RxBool active = false.obs;
  final Rx<AnnotationTool> tool = AnnotationTool.rect.obs;
  final RxInt colorIndex = 0.obs;
  final RxBool peerActive = false.obs;
  final Rx<AnnotationShapeData?> draft = Rx<AnnotationShapeData?>(null);
  final Rx<AnnotationShapeData?> recentlyCommitted =
      Rx<AnnotationShapeData?>(null);
  final RxList<AnnotationShapeData> syncedShapes = <AnnotationShapeData>[].obs;

  final Rx<Offset?> pendingTextScreenPos = Rx<Offset?>(null);
  Offset? pendingTextNorm;
  int pendingTextDisplay = 0;

  Timer? _commitGraceTimer;
  int _seq = 0;

  Color get currentColor =>
      kAnnotationColors[colorIndex.value.clamp(0, kAnnotationColors.length - 1)];

  bool get isInterceptingInput =>
      active.value && tool.value != AnnotationTool.passthrough;

  String nextShapeId() {
    _seq += 1;
    return 'ctrl-${DateTime.now().millisecondsSinceEpoch}-$_seq';
  }

  void setActive(bool value, void Function(String json) sendJson) {
    if (active.value == value) return;
    active.value = value;
    if (value) {
      if (tool.value == AnnotationTool.passthrough) {
        tool.value = AnnotationTool.rect;
      }
      peerActive.value = false;
    } else {
      cancelDraftAndText();
    }
    sendJson(jsonEncode({
      'action': 'set_active',
      'role': 'controller',
      'active': value,
    }));
  }

  void selectTool(AnnotationTool next) {
    tool.value = next;
    if (next != AnnotationTool.text) {
      clearPendingText();
    }
    if (next == AnnotationTool.passthrough) {
      draft.value = null;
    }
  }

  void selectColor(int index) {
    colorIndex.value = index.clamp(0, kAnnotationColors.length - 1);
  }

  void cancelDraftAndText() {
    draft.value = null;
    clearPendingText();
  }

  void clearPendingText() {
    pendingTextScreenPos.value = null;
    pendingTextNorm = null;
  }

  void startTextInput(Offset screenPos, AnnotationNormPoint normPt) {
    draft.value = null;
    pendingTextScreenPos.value = screenPos;
    pendingTextNorm = normPt.norm;
    pendingTextDisplay = normPt.display;
  }

  void commitShape(
    AnnotationShapeData shape,
    void Function(String json) sendJson, {
    bool holdCommitGrace = true,
  }) {
    draft.value = null;
    _upsertSynced(shape);
    if (holdCommitGrace) {
      _commitGraceTimer?.cancel();
      recentlyCommitted.value = shape;
      _commitGraceTimer = Timer(const Duration(milliseconds: 260), () {
        recentlyCommitted.value = null;
      });
    }
    sendJson(jsonEncode({
      'action': 'upsert',
      'role': 'controller',
      'shape': shape.toJson(),
      'active': true,
    }));
  }

  void submitPendingText(String rawText, void Function(String json) sendJson,
      {required String authorLabel, bool holdCommitGrace = true}) {
    final trimmed = rawText.trim();
    final norm = pendingTextNorm;
    final display = pendingTextDisplay;
    clearPendingText();
    if (trimmed.isEmpty || norm == null) return;
    final shape = AnnotationShapeData(
      id: nextShapeId(),
      kind: 'text',
      role: 'controller',
      authorLabel: authorLabel,
      display: display,
      color: currentColor.value,
      points: [norm],
      text: trimmed,
      fontSize: 14.0,
    );
    commitShape(shape, sendJson, holdCommitGrace: holdCommitGrace);
  }

  void sendUndo(void Function(String json) sendJson) {
    cancelDraftAndText();
    final idx = syncedShapes.lastIndexWhere((s) => s.role == 'controller');
    if (idx >= 0) {
      syncedShapes.removeAt(idx);
    }
    sendJson(jsonEncode({
      'action': 'undo',
      'role': 'controller',
      'active': active.value,
    }));
  }

  void sendClearAll(void Function(String json) sendJson) {
    cancelDraftAndText();
    recentlyCommitted.value = null;
    syncedShapes.clear();
    sendJson(jsonEncode({
      'action': 'clear_all',
      'role': 'controller',
      'active': active.value,
    }));
  }

  void handleIncomingEvent(String rawJson) {
    if (rawJson.isEmpty) return;
    try {
      final decoded = jsonDecode(rawJson);
      if (decoded is! Map<String, dynamic>) return;
      final action = decoded['action']?.toString() ?? '';
      final role = decoded['role']?.toString() == 'controlled'
          ? 'controlled'
          : 'controller';
      switch (action) {
        case 'upsert':
          final shape = AnnotationShapeData.fromJson(
              decoded['shape'] as Map<String, dynamic>?);
          if (shape != null) {
            _upsertSynced(shape);
            if (!active.value && role == 'controlled') {
              peerActive.value = true;
            }
          }
          break;
        case 'undo':
          final idx = syncedShapes.lastIndexWhere((s) => s.role == role);
          if (idx >= 0) syncedShapes.removeAt(idx);
          break;
        case 'clear_mine':
          syncedShapes.removeWhere((s) => s.role == role);
          break;
        case 'clear_all':
          syncedShapes.clear();
          recentlyCommitted.value = null;
          break;
        case 'sync':
          final list = (decoded['shapes'] as List?) ?? const [];
          final parsed = <AnnotationShapeData>[];
          for (final item in list) {
            if (item is Map<String, dynamic>) {
              final s = AnnotationShapeData.fromJson(item);
              if (s != null) parsed.add(s);
            }
          }
          syncedShapes.assignAll(parsed);
          break;
        case 'set_active':
          if (role == 'controlled' && decoded['active'] == true && !active.value) {
            peerActive.value = true;
          }
          break;
      }
    } catch (e) {
      debugPrint('Failed to handle incoming annotation event: $e');
    }
  }

  void _upsertSynced(AnnotationShapeData shape) {
    final idx = syncedShapes.indexWhere((s) => s.id == shape.id);
    if (idx >= 0) {
      syncedShapes[idx] = shape;
    } else {
      if (syncedShapes.length >= 256) {
        syncedShapes.removeAt(0);
      }
      syncedShapes.add(shape);
    }
  }

  void dispose() {
    _commitGraceTimer?.cancel();
    _commitGraceTimer = null;
  }
}

/// Ultra-compact pure-icon pill toolbar (30px tall on desktop, 34px on mobile).
class AnnotationSlimToolbar extends StatelessWidget {
  final AnnotationSessionController controller;
  final VoidCallback onUndo;
  final VoidCallback onClear;
  final VoidCallback onClose;
  final bool compactTouch;

  const AnnotationSlimToolbar({
    Key? key,
    required this.controller,
    required this.onUndo,
    required this.onClear,
    required this.onClose,
    this.compactTouch = false,
  }) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final double barHeight = compactTouch ? 34 : 30;
    final double btnSize = compactTouch ? 26 : 24;
    final double iconSize = compactTouch ? 15 : 14;
    return Obx(() {
      final currentTool = controller.tool.value;
      final currentColorIdx = controller.colorIndex.value;
      return Material(
        color: Colors.transparent,
        child: Container(
          height: barHeight,
          padding: const EdgeInsets.symmetric(horizontal: 6),
          decoration: BoxDecoration(
            color: const Color(0xE8181C26),
            borderRadius: BorderRadius.circular(barHeight / 2),
            border: Border.all(
              color: Colors.white.withOpacity(0.18),
              width: 1,
            ),
            boxShadow: const [
              BoxShadow(
                color: Color(0x55000000),
                blurRadius: 10,
                offset: Offset(0, 3),
              ),
            ],
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              _toolButton(
                key: const Key('annotation-tool-passthrough'),
                icon: Icons.near_me_outlined,
                tooltip: translate('Passthrough'),
                selected: currentTool == AnnotationTool.passthrough,
                size: btnSize,
                iconSize: iconSize,
                onTap: () => controller.selectTool(AnnotationTool.passthrough),
              ),
              _toolButton(
                key: const Key('annotation-tool-rect'),
                icon: Icons.crop_square_rounded,
                tooltip: translate('Rectangle'),
                selected: currentTool == AnnotationTool.rect,
                size: btnSize,
                iconSize: iconSize,
                onTap: () => controller.selectTool(AnnotationTool.rect),
              ),
              _toolButton(
                key: const Key('annotation-tool-arrow'),
                icon: Icons.north_east_rounded,
                tooltip: translate('Arrow'),
                selected: currentTool == AnnotationTool.arrow,
                size: btnSize,
                iconSize: iconSize,
                onTap: () => controller.selectTool(AnnotationTool.arrow),
              ),
              _toolButton(
                key: const Key('annotation-tool-freehand'),
                icon: Icons.edit_rounded,
                tooltip: translate('Freehand'),
                selected: currentTool == AnnotationTool.freehand,
                size: btnSize,
                iconSize: iconSize,
                onTap: () => controller.selectTool(AnnotationTool.freehand),
              ),
              _toolButton(
                key: const Key('annotation-tool-text'),
                icon: Icons.title_rounded,
                tooltip: translate('Text'),
                selected: currentTool == AnnotationTool.text,
                size: btnSize,
                iconSize: iconSize,
                onTap: () => controller.selectTool(AnnotationTool.text),
              ),
              _divider(),
              for (var i = 0; i < kAnnotationColors.length; i++)
                _colorDot(
                  key: Key('annotation-color-$i'),
                  color: kAnnotationColors[i],
                  selected: currentColorIdx == i,
                  onTap: () => controller.selectColor(i),
                ),
              _divider(),
              _actionButton(
                key: const Key('annotation-action-undo'),
                icon: Icons.undo_rounded,
                tooltip: translate('Undo'),
                size: btnSize,
                iconSize: iconSize,
                color: const Color(0xFFD4DCE8),
                onTap: onUndo,
              ),
              _actionButton(
                key: const Key('annotation-action-clear'),
                icon: Icons.delete_outline_rounded,
                tooltip: translate('Clear'),
                size: btnSize,
                iconSize: iconSize,
                color: const Color(0xFFD4DCE8),
                onTap: onClear,
              ),
              _actionButton(
                key: const Key('annotation-action-close'),
                icon: Icons.close_rounded,
                tooltip: translate('Close'),
                size: btnSize,
                iconSize: iconSize,
                color: const Color(0xFFF87171),
                onTap: onClose,
              ),
            ],
          ),
        ),
      );
    });
  }

  Widget _divider() => Container(
        width: 1,
        height: 14,
        margin: const EdgeInsets.symmetric(horizontal: 5),
        color: Colors.white.withOpacity(0.18),
      );

  Widget _toolButton({
    required Key key,
    required IconData icon,
    required String tooltip,
    required bool selected,
    required double size,
    required double iconSize,
    required VoidCallback onTap,
  }) {
    return Tooltip(
      message: tooltip,
      waitDuration: const Duration(milliseconds: 250),
      child: InkWell(
        key: key,
        customBorder: const CircleBorder(),
        onTap: onTap,
        child: Container(
          width: size,
          height: size,
          margin: const EdgeInsets.symmetric(horizontal: 1),
          decoration: BoxDecoration(
            color: selected ? const Color(0xFF2563EB) : Colors.transparent,
            shape: BoxShape.circle,
          ),
          alignment: Alignment.center,
          child: Icon(
            icon,
            size: iconSize,
            color: selected ? Colors.white : const Color(0xFFD4DCE8),
          ),
        ),
      ),
    );
  }

  Widget _actionButton({
    required Key key,
    required IconData icon,
    required String tooltip,
    required double size,
    required double iconSize,
    required Color color,
    required VoidCallback onTap,
  }) {
    return Tooltip(
      message: tooltip,
      waitDuration: const Duration(milliseconds: 250),
      child: InkWell(
        key: key,
        customBorder: const CircleBorder(),
        onTap: onTap,
        child: SizedBox(
          width: size,
          height: size,
          child: Icon(icon, size: iconSize, color: color),
        ),
      ),
    );
  }

  Widget _colorDot({
    required Key key,
    required Color color,
    required bool selected,
    required VoidCallback onTap,
  }) {
    return InkWell(
      key: key,
      customBorder: const CircleBorder(),
      onTap: onTap,
      child: SizedBox(
        width: 18,
        height: 24,
        child: Center(
          child: Container(
            width: selected ? 13 : 10,
            height: selected ? 13 : 10,
            decoration: BoxDecoration(
              color: color,
              shape: BoxShape.circle,
              border: selected
                  ? Border.all(color: Colors.white, width: 1.6)
                  : null,
            ),
          ),
        ),
      ),
    );
  }
}

class AnnotationCanvasPainter extends CustomPainter {
  final List<AnnotationShapeData> shapes;
  final Offset imageOrigin;
  final double scale;
  final double displayWidth;
  final double displayHeight;
  final int currentDisplay;
  final List<Display> displays;
  final Rect? allDisplaysRect;

  AnnotationCanvasPainter({
    required this.shapes,
    required this.imageOrigin,
    required this.scale,
    required this.displayWidth,
    required this.displayHeight,
    required this.currentDisplay,
    required this.displays,
    required this.allDisplaysRect,
  });

  Offset? _mapPoint(int display, Offset norm) => displayNormToCanvasOffset(
        display: display,
        norm: norm,
        imageOrigin: imageOrigin,
        scale: scale,
        displayWidth: displayWidth,
        displayHeight: displayHeight,
        currentDisplay: currentDisplay,
        displays: displays,
        allDisplaysRect: allDisplaysRect,
      );

  @override
  void paint(Canvas canvas, Size size) {
    for (final shape in shapes) {
      final color = Color(shape.color);
      final paint = Paint()
        ..color = color
        ..strokeWidth = shape.strokeWidth.clamp(1.5, 10.0)
        ..style = PaintingStyle.stroke
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round
        ..isAntiAlias = true;

      switch (shape.kind) {
        case 'rect':
          if (shape.points.length < 2) continue;
          final p1 = _mapPoint(shape.display, shape.points[0]);
          final p2 = _mapPoint(shape.display, shape.points[1]);
          if (p1 == null || p2 == null) continue;
          final rect = Rect.fromPoints(p1, p2);
          canvas.drawRRect(
            RRect.fromRectAndRadius(rect, const Radius.circular(6)),
            paint,
          );
          _drawBadge(canvas, rect.left, rect.top, shape.authorLabel,
              shape.badgeColor);
          break;
        case 'arrow':
          if (shape.points.length < 2) continue;
          final p1 = _mapPoint(shape.display, shape.points[0]);
          final p2 = _mapPoint(shape.display, shape.points[1]);
          if (p1 == null || p2 == null) continue;
          final angle = math.atan2(p2.dy - p1.dy, p2.dx - p1.dx);
          final headLen = math.max(13.0, paint.strokeWidth * 4.5);
          const headAngle = 0.45;
          final bx = p2.dx - headLen * 0.72 * math.cos(angle);
          final by = p2.dy - headLen * 0.72 * math.sin(angle);
          canvas.drawLine(p1, Offset(bx, by), paint);
          final headPath = Path()
            ..moveTo(p2.dx, p2.dy)
            ..lineTo(p2.dx - headLen * math.cos(angle - headAngle),
                p2.dy - headLen * math.sin(angle - headAngle))
            ..lineTo(p2.dx - headLen * math.cos(angle + headAngle),
                p2.dy - headLen * math.sin(angle + headAngle))
            ..close();
          canvas.drawPath(
            headPath,
            Paint()
              ..color = color
              ..style = PaintingStyle.fill
              ..isAntiAlias = true,
          );
          _drawBadge(canvas, p1.dx, p1.dy, shape.authorLabel, shape.badgeColor);
          break;
        case 'freehand':
          if (shape.points.length < 2) continue;
          final path = Path();
          var started = false;
          for (final norm in shape.points) {
            final pt = _mapPoint(shape.display, norm);
            if (pt == null) continue;
            if (!started) {
              path.moveTo(pt.dx, pt.dy);
              started = true;
            } else {
              path.lineTo(pt.dx, pt.dy);
            }
          }
          if (started) {
            canvas.drawPath(path, paint);
          }
          break;
        case 'text':
          if (shape.points.isEmpty || shape.text.trim().isEmpty) continue;
          final pt = _mapPoint(shape.display, shape.points.first);
          if (pt == null) continue;
          final tp = TextPainter(
            text: TextSpan(
              text: shape.text,
              style: TextStyle(
                color: Colors.white,
                fontSize: shape.fontSize.clamp(11.0, 32.0),
                fontWeight: FontWeight.w500,
              ),
            ),
            textDirection: TextDirection.ltr,
          )..layout(maxWidth: math.max(160.0, size.width * 0.5));
          const padX = 9.0;
          const padY = 6.0;
          final bw = tp.width + padX * 2;
          final bh = tp.height + padY * 2;
          final left = pt.dx
              .clamp(6.0, math.max(6.0, size.width - bw - 6.0))
              .toDouble();
          final top = pt.dy
              .clamp(22.0, math.max(22.0, size.height - bh - 6.0))
              .toDouble();
          final rrect = RRect.fromRectAndRadius(
            Rect.fromLTWH(left, top, bw, bh),
            const Radius.circular(6),
          );
          canvas.drawRRect(
            rrect,
            Paint()
              ..color = const Color(0xDE121620)
              ..style = PaintingStyle.fill,
          );
          canvas.drawRRect(
            rrect,
            Paint()
              ..color = color
              ..strokeWidth = 1.8
              ..style = PaintingStyle.stroke,
          );
          tp.paint(canvas, Offset(left + padX, top + padY));
          _drawBadge(canvas, left, top, shape.authorLabel, shape.badgeColor);
          break;
      }
    }
  }

  void _drawBadge(
      Canvas canvas, double x, double y, String label, Color bgColor) {
    if (label.trim().isEmpty) return;
    final tp = TextPainter(
      text: TextSpan(
        text: label,
        style: const TextStyle(
          color: Colors.white,
          fontSize: 10,
          fontWeight: FontWeight.w600,
        ),
      ),
      textDirection: TextDirection.ltr,
    )..layout();
    final bw = math.max(24.0, tp.width + 10.0);
    final bh = math.max(15.0, tp.height + 4.0);
    final bx = math.max(4.0, x);
    final by = math.max(4.0, y - bh - 2.0);
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(bx, by, bw, bh),
        const Radius.circular(4),
      ),
      Paint()..color = bgColor.withOpacity(0.92),
    );
    tp.paint(canvas, Offset(bx + (bw - tp.width) / 2, by + (bh - tp.height) / 2));
  }

  @override
  bool shouldRepaint(covariant AnnotationCanvasPainter oldDelegate) => true;
}

/// Overlay layered inside desktop & mobile RemotePage stacks.
/// When inactive, renders nothing so existing remote input paths stay untouched.
class AnnotationCanvasOverlay extends StatefulWidget {
  final String peerId;
  final FFI ffi;
  final AnnotationSessionController controller;
  final bool isMobileLayout;
  final VoidCallback? onTextInputFocusChanged;

  const AnnotationCanvasOverlay({
    Key? key,
    required this.peerId,
    required this.ffi,
    required this.controller,
    this.isMobileLayout = false,
    this.onTextInputFocusChanged,
  }) : super(key: key);

  @override
  State<AnnotationCanvasOverlay> createState() =>
      _AnnotationCanvasOverlayState();
}

class _AnnotationCanvasOverlayState extends State<AnnotationCanvasOverlay> {
  final TextEditingController _textController = TextEditingController();
  final FocusNode _textFocusNode = FocusNode();

  @override
  void initState() {
    super.initState();
    _textFocusNode.addListener(_onFocusChange);
    HardwareKeyboard.instance.addHandler(_handleEscapeKey);
  }

  void _onFocusChange() {
    widget.onTextInputFocusChanged?.call();
  }

  bool _handleEscapeKey(KeyEvent event) {
    if (event is! KeyDownEvent) return false;
    if (event.logicalKey != LogicalKeyboardKey.escape) return false;
    if (!widget.controller.active.value) return false;
    if (widget.controller.pendingTextScreenPos.value != null) {
      _cancelText();
      return true;
    }
    if (widget.controller.tool.value != AnnotationTool.passthrough) {
      widget.controller.selectTool(AnnotationTool.passthrough);
      return true;
    }
    return false;
  }

  @override
  void dispose() {
    HardwareKeyboard.instance.removeHandler(_handleEscapeKey);
    _textFocusNode.removeListener(_onFocusChange);
    _textFocusNode.dispose();
    _textController.dispose();
    super.dispose();
  }

  void _sendJson(String json) {
    bind.sessionSendAnnotation(sessionId: widget.ffi.sessionId, json: json);
  }

  bool get _peerUsesDesktopWhiteboard {
    final platform = widget.ffi.ffiModel.pi.platform;
    return platform == kPeerPlatformWindows ||
        platform == kPeerPlatformMacOS ||
        platform == kPeerPlatformLinux;
  }

  Offset _resolveImageOrigin(CanvasModel c) {
    if (c.imageOverflow.isTrue && c.scrollStyle != ScrollStyle.scrollauto) {
      final sx = c.scrollHorizontal.hasClients ? c.scrollHorizontal.offset : 0.0;
      final sy = c.scrollVertical.hasClients ? c.scrollVertical.offset : 0.0;
      return Offset(-sx, -sy);
    }
    return Offset(c.x, c.y);
  }

  AnnotationNormPoint? _mapLocalToNorm(Offset localPos) {
    final c = widget.ffi.canvasModel;
    final pi = widget.ffi.ffiModel.pi;
    return canvasOffsetToDisplayNorm(
      localPos: localPos,
      imageOrigin: _resolveImageOrigin(c),
      scale: c.scale,
      displayWidth: c.getDisplayWidth().toDouble(),
      displayHeight: c.getDisplayHeight().toDouble(),
      currentDisplay: pi.currentDisplay,
      displays: pi.displays,
      allDisplaysRect: widget.ffi.ffiModel.displaysRect(),
    );
  }

  String get _controllerLabel => translate('Controller');

  void _cancelText() {
    _textController.clear();
    widget.controller.clearPendingText();
    _textFocusNode.unfocus();
    widget.onTextInputFocusChanged?.call();
  }

  void _submitText() {
    final text = _textController.text;
    _textController.clear();
    widget.controller.submitPendingText(
      text,
      _sendJson,
      authorLabel: _controllerLabel,
      holdCommitGrace: _peerUsesDesktopWhiteboard,
    );
    _textFocusNode.unfocus();
    widget.onTextInputFocusChanged?.call();
  }

  void _onPanStart(DragStartDetails details) {
    final tool = widget.controller.tool.value;
    if (tool == AnnotationTool.passthrough || tool == AnnotationTool.text) {
      return;
    }
    final normPt = _mapLocalToNorm(details.localPosition);
    if (normPt == null) return;
    final kind = switch (tool) {
      AnnotationTool.rect => 'rect',
      AnnotationTool.arrow => 'arrow',
      AnnotationTool.freehand => 'freehand',
      _ => 'rect',
    };
    widget.controller.draft.value = AnnotationShapeData(
      id: widget.controller.nextShapeId(),
      kind: kind,
      role: 'controller',
      authorLabel: _controllerLabel,
      display: normPt.display,
      color: widget.controller.currentColor.value,
      points: [normPt.norm, normPt.norm],
    );
  }

  void _onPanUpdate(DragUpdateDetails details) {
    final cur = widget.controller.draft.value;
    if (cur == null) return;
    final normPt = _mapLocalToNorm(details.localPosition);
    if (normPt == null) return;
    if (cur.kind == 'freehand') {
      final pts = List<Offset>.from(cur.points);
      if (pts.isNotEmpty) {
        final last = pts.last;
        final dx = normPt.norm.dx - last.dx;
        final dy = normPt.norm.dy - last.dy;
        if (dx * dx + dy * dy < 0.000015) return;
      }
      if (pts.length < 512) {
        pts.add(normPt.norm);
        widget.controller.draft.value = cur.copyWith(points: pts);
      }
    } else {
      widget.controller.draft.value =
          cur.copyWith(points: [cur.points.first, normPt.norm]);
    }
  }

  void _onPanEnd(DragEndDetails details) {
    final cur = widget.controller.draft.value;
    if (cur == null) return;
    widget.controller.draft.value = null;
    if (cur.points.length < 2) return;
    if (cur.kind == 'rect' || cur.kind == 'arrow') {
      final dx = (cur.points[1].dx - cur.points[0].dx).abs();
      final dy = (cur.points[1].dy - cur.points[0].dy).abs();
      if (dx < 0.004 && dy < 0.004) return;
    }
    widget.controller.commitShape(
      cur,
      _sendJson,
      holdCommitGrace: _peerUsesDesktopWhiteboard,
    );
  }

  void _onTapUp(TapUpDetails details) {
    if (widget.controller.tool.value != AnnotationTool.text) return;
    final normPt = _mapLocalToNorm(details.localPosition);
    if (normPt == null) return;
    _textController.clear();
    widget.controller.startTextInput(details.localPosition, normPt);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        _textFocusNode.requestFocus();
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final canvasModel = Provider.of<CanvasModel>(context);
    return Obx(() {
      final isActive = widget.controller.active.value;
      final draft = widget.controller.draft.value;
      final recent = widget.controller.recentlyCommitted.value;
      final textPos = widget.controller.pendingTextScreenPos.value;
      final renderSynced = !_peerUsesDesktopWhiteboard;
      final shapesToPaint = <AnnotationShapeData>[
        if (renderSynced) ...widget.controller.syncedShapes,
        if (!renderSynced && recent != null) recent,
        if (draft != null) draft,
      ];

      if (!isActive && shapesToPaint.isEmpty) {
        return const SizedBox.shrink();
      }

      final pi = widget.ffi.ffiModel.pi;
      final intercepting = widget.controller.isInterceptingInput;
      final tool = widget.controller.tool.value;

      return Stack(
        fit: StackFit.expand,
        children: [
          if (shapesToPaint.isNotEmpty)
            Positioned.fill(
              key: const ValueKey('annotation-paint-layer'),
              child: IgnorePointer(
                child: CustomPaint(
                  painter: AnnotationCanvasPainter(
                    shapes: shapesToPaint,
                    imageOrigin: _resolveImageOrigin(canvasModel),
                    scale: canvasModel.scale,
                    displayWidth: canvasModel.getDisplayWidth().toDouble(),
                    displayHeight: canvasModel.getDisplayHeight().toDouble(),
                    currentDisplay: pi.currentDisplay,
                    displays: pi.displays,
                    allDisplaysRect: widget.ffi.ffiModel.displaysRect(),
                  ),
                ),
              ),
            ),
          if (intercepting)
            Positioned.fill(
              key: const ValueKey('annotation-input-layer'),
              child: MouseRegion(
                cursor: tool == AnnotationTool.text
                    ? SystemMouseCursors.text
                    : SystemMouseCursors.precise,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onPanStart: tool == AnnotationTool.text ? null : _onPanStart,
                  onPanUpdate:
                      tool == AnnotationTool.text ? null : _onPanUpdate,
                  onPanEnd: tool == AnnotationTool.text ? null : _onPanEnd,
                  onPanCancel: tool == AnnotationTool.text
                      ? null
                      : () => widget.controller.draft.value = null,
                  onTapUp: tool == AnnotationTool.text ? _onTapUp : null,
                  child: const SizedBox.expand(),
                ),
              ),
            ),
          if (isActive && textPos != null)
            Positioned.fill(
              key: const ValueKey('annotation-text-input-layer'),
              child: LayoutBuilder(
                builder: (context, constraints) {
                  const boxW = 220.0;
                  final left = textPos.dx
                      .clamp(8.0, math.max(8.0, constraints.maxWidth - boxW - 8.0))
                      .toDouble();
                  final top = textPos.dy
                      .clamp(48.0, math.max(48.0, constraints.maxHeight - 52.0))
                      .toDouble();
                  return Stack(
                    children: [
                      Positioned(
                        left: left,
                        top: top,
                        child: Material(
                          color: Colors.transparent,
                          child: Container(
                            width: boxW,
                            padding: const EdgeInsets.symmetric(
                                horizontal: 8, vertical: 4),
                            decoration: BoxDecoration(
                              color: const Color(0xE6121620),
                              borderRadius: BorderRadius.circular(6),
                              border: Border.all(
                                color: widget.controller.currentColor,
                                width: 1.6,
                              ),
                              boxShadow: const [
                                BoxShadow(
                                  color: Color(0x66000000),
                                  blurRadius: 8,
                                  offset: Offset(0, 2),
                                ),
                              ],
                            ),
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Expanded(
                                  child: TextField(
                                    key: const Key('annotation-inline-text-field'),
                                    controller: _textController,
                                    focusNode: _textFocusNode,
                                    autofocus: true,
                                    style: const TextStyle(
                                      color: Colors.white,
                                      fontSize: 13,
                                    ),
                                    cursorColor: widget.controller.currentColor,
                                    decoration: InputDecoration(
                                      isDense: true,
                                      contentPadding:
                                          const EdgeInsets.symmetric(
                                              vertical: 4),
                                      border: InputBorder.none,
                                      hintText: translate('Enter annotation text'),
                                      hintStyle: TextStyle(
                                        color: Colors.white.withOpacity(0.45),
                                        fontSize: 12,
                                      ),
                                    ),
                                    textInputAction: TextInputAction.done,
                                    onSubmitted: (_) => _submitText(),
                                  ),
                                ),
                                InkWell(
                                  onTap: _submitText,
                                  child: const Padding(
                                    padding: EdgeInsets.all(2),
                                    child: Icon(Icons.check_rounded,
                                        size: 16, color: Color(0xFF4ADE80)),
                                  ),
                                ),
                                InkWell(
                                  onTap: _cancelText,
                                  child: const Padding(
                                    padding: EdgeInsets.all(2),
                                    child: Icon(Icons.close_rounded,
                                        size: 15, color: Color(0xFFF87171)),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ],
                  );
                },
              ),
            ),
          if (isActive)
            Positioned(
              key: const ValueKey('annotation-toolbar-layer'),
              top: widget.isMobileLayout ? 8 : 10,
                left: 0,
                right: 0,
                child: SafeArea(
                  bottom: false,
                  child: Center(
                    child: AnnotationSlimToolbar(
                      controller: widget.controller,
                      compactTouch: widget.isMobileLayout,
                      onUndo: () => widget.controller.sendUndo(_sendJson),
                      onClear: () => widget.controller.sendClearAll(_sendJson),
                      onClose: () =>
                          widget.controller.setActive(false, _sendJson),
                    ),
                  ),
                ),
              ),
        ],
      );
    });
  }
}
