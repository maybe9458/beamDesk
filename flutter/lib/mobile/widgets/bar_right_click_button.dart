import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../common.dart';

/// Dedicated mouse right-click button for the mobile remote control bar.
/// Supports both quick right-clicks and hold-to-drag with the other hand.
class MobileBarRightClickButton extends StatefulWidget {
  final Future<void> Function() onSyncCursor;
  final Future<void> Function() onRightDown;
  final Future<void> Function() onRightUp;
  final bool large;
  final bool floating;
  final String? tooltip;

  const MobileBarRightClickButton({
    super.key,
    required this.onSyncCursor,
    required this.onRightDown,
    required this.onRightUp,
    this.large = false,
    this.floating = false,
    this.tooltip,
  });

  @override
  State<MobileBarRightClickButton> createState() =>
      _MobileBarRightClickButtonState();
}

class _MobileBarRightClickButtonState extends State<MobileBarRightClickButton> {
  int? _activePointer;
  Object? _pressToken;
  bool _pressed = false;
  bool _remoteDown = false;
  bool _pendingUpAfterDown = false;

  void _handlePointerDown(PointerDownEvent event) {
    if (_activePointer != null) return;
    if (_remoteDown) {
      _remoteDown = false;
      unawaited(widget.onRightUp());
    }
    _activePointer = event.pointer;
    final token = Object();
    _pressToken = token;
    _pendingUpAfterDown = false;
    setState(() => _pressed = true);
    HapticFeedback.lightImpact();

    () async {
      await widget.onSyncCursor();
      if (!mounted || !identical(_pressToken, token)) return;
      _remoteDown = true;
      await widget.onRightDown();
      if (!mounted || !identical(_pressToken, token)) {
        if (_remoteDown) {
          _remoteDown = false;
          unawaited(widget.onRightUp());
        }
        return;
      }
      if (_pendingUpAfterDown) {
        _pendingUpAfterDown = false;
        await Future.delayed(const Duration(milliseconds: 40));
        if (identical(_pressToken, token) && _remoteDown) {
          _remoteDown = false;
          await widget.onRightUp();
        }
      }
    }();
  }

  void _handlePointerEnd(int pointer) {
    if (_activePointer != pointer) return;
    _activePointer = null;
    if (mounted) {
      setState(() => _pressed = false);
    }
    if (_remoteDown) {
      _remoteDown = false;
      _pendingUpAfterDown = false;
      unawaited(widget.onRightUp());
    } else if (_pressToken != null) {
      _pendingUpAfterDown = true;
    }
  }

  @override
  void dispose() {
    _pressToken = null;
    _activePointer = null;
    _pendingUpAfterDown = false;
    if (_remoteDown) {
      _remoteDown = false;
      unawaited(widget.onRightUp());
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final hitSize = widget.large ? 44.0 : 40.0;
    final pillSize = widget.large ? 36.0 : 30.0;
    final iconSize = widget.large ? 22.0 : 19.0;
    final fg = _pressed ? MyTheme.accent : Colors.white;
    final bg = _pressed
        ? Colors.white
        : (widget.floating
            ? MyTheme.accent.withOpacity(0.88)
            : Colors.white.withOpacity(0.18));
    final borderColor = _pressed
        ? (widget.floating ? MyTheme.accent : Colors.white)
        : Colors.white.withOpacity(widget.floating ? 0.85 : 0.8);

    final button = Listener(
      behavior: HitTestBehavior.opaque,
      onPointerDown: _handlePointerDown,
      onPointerUp: (e) => _handlePointerEnd(e.pointer),
      onPointerCancel: (e) => _handlePointerEnd(e.pointer),
      child: SizedBox(
        width: hitSize,
        height: hitSize,
        child: Center(
          child: AnimatedScale(
            scale: _pressed ? 0.92 : 1.0,
            duration: const Duration(milliseconds: 80),
            child: Container(
              width: pillSize,
              height: pillSize,
              decoration: BoxDecoration(
                color: bg,
                borderRadius: BorderRadius.circular(widget.large ? 10 : 8),
                border: Border.all(color: borderColor, width: 1.4),
                boxShadow: widget.floating
                    ? const [
                        BoxShadow(
                          color: Color(0x40000000),
                          blurRadius: 8,
                          offset: Offset(0, 2),
                        ),
                      ]
                    : null,
              ),
              alignment: Alignment.center,
              child: CustomPaint(
                size: Size.square(iconSize),
                painter: _RightClickMousePainter(color: fg),
              ),
            ),
          ),
        ),
      ),
    );

    final label = widget.tooltip ?? translate('Right Mouse');
    return Semantics(
      button: true,
      label: label,
      child: Tooltip(
        message: label,
        child: button,
      ),
    );
  }
}

class _RightClickMousePainter extends CustomPainter {
  final Color color;

  const _RightClickMousePainter({required this.color});

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width;
    final h = size.height;
    final bodyLeft = w * 0.21;
    final bodyRight = w * 0.79;
    final bodyTop = h * 0.08;
    final bodyBottom = h * 0.92;
    final bodyRect = Rect.fromLTRB(bodyLeft, bodyTop, bodyRight, bodyBottom);
    final radius = Radius.circular((bodyRight - bodyLeft) * 0.5);
    final bodyRRect = RRect.fromRectAndRadius(bodyRect, radius);
    final midX = w * 0.5;
    final splitY = bodyTop + (bodyBottom - bodyTop) * 0.45;

    canvas.save();
    canvas.clipRRect(bodyRRect);
    final fillPaint = Paint()
      ..color = color
      ..style = PaintingStyle.fill;
    canvas.drawRect(
      Rect.fromLTRB(midX, bodyTop, bodyRight, splitY),
      fillPaint,
    );
    canvas.restore();

    final strokePaint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = (w * 0.085).clamp(1.3, 2.0)
      ..strokeCap = StrokeCap.round;

    canvas.drawRRect(bodyRRect, strokePaint);
    canvas.drawLine(Offset(bodyLeft, splitY), Offset(bodyRight, splitY),
        strokePaint..strokeWidth = (w * 0.068).clamp(1.1, 1.6));
    canvas.drawLine(Offset(midX, bodyTop), Offset(midX, splitY), strokePaint);
  }

  @override
  bool shouldRepaint(covariant _RightClickMousePainter oldDelegate) =>
      oldDelegate.color != color;
}
