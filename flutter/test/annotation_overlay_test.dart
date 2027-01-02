import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/widgets/annotation_overlay.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/generated_bridge.dart' show RustdeskImpl;
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:uuid/uuid.dart';

final _testSessionId = UuidValue('00000000-0000-0000-0000-000000000000');

class _TestBinding extends Fake implements RustdeskImpl {
  final List<Map<String, dynamic>> sentAnnotations = [];

  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;

  @override
  Future<void> sessionSendAnnotation(
      {required UuidValue sessionId,
      required String json,
      dynamic hint}) async {
    sentAnnotations.add(jsonDecode(json) as Map<String, dynamic>);
  }
}

class _FakeCanvasModel extends CanvasModel {
  _FakeCanvasModel(WeakReference<FFI> parent) : super(parent);

  @override
  double get x => 0.0;

  @override
  double get y => 0.0;

  @override
  double get scale => 1.0;

  @override
  int getDisplayWidth() => 400;

  @override
  int getDisplayHeight() => 300;
}

class _FakeAnnotationFFI implements FFI {
  @override
  UuidValue get sessionId => _testSessionId;

  @override
  late final FfiModel ffiModel = FfiModel(WeakReference(this));

  @override
  late final CanvasModel canvasModel = _FakeCanvasModel(WeakReference(this));

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  late _TestBinding testBinding;
  setUpAll(() {
    testBinding = _TestBinding();
    platformFFI.setBindingForTesting(testBinding);
  });
  testWidgets('slim toolbar stays compact (30px) and toggles tools/colors/actions',
      (WidgetTester tester) async {
    final controller = AnnotationSessionController();
    addTearDown(controller.dispose);
    controller.active.value = true;

    int undoCount = 0;
    int clearCount = 0;
    int closeCount = 0;

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Center(
            child: AnnotationSlimToolbar(
              controller: controller,
              onUndo: () => undoCount++,
              onClear: () => clearCount++,
              onClose: () => closeCount++,
            ),
          ),
        ),
      ),
    );

    final toolbarSize = tester.getSize(find.byType(AnnotationSlimToolbar));
    expect(toolbarSize.height, 30.0);

    await tester.tap(find.byKey(const Key('annotation-tool-passthrough')));
    await tester.pump();
    expect(controller.tool.value, AnnotationTool.passthrough);
    expect(controller.isInterceptingInput, isFalse);

    await tester.tap(find.byKey(const Key('annotation-tool-text')));
    await tester.pump();
    expect(controller.tool.value, AnnotationTool.text);
    expect(controller.isInterceptingInput, isTrue);

    await tester.tap(find.byKey(const Key('annotation-color-3')));
    await tester.pump();
    expect(controller.colorIndex.value, 3);
    expect(controller.currentColor, kAnnotationColors[3]);

    await tester.tap(find.byKey(const Key('annotation-action-undo')));
    await tester.tap(find.byKey(const Key('annotation-action-clear')));
    await tester.tap(find.byKey(const Key('annotation-action-close')));
    await tester.pump();
    expect(undoCount, 1);
    expect(clearCount, 1);
    expect(closeCount, 1);
  });

  test('controller and controlled annotations stay isolated on undo and sync', () {
    final controller = AnnotationSessionController();
    addTearDown(controller.dispose);
    final sent = <Map<String, dynamic>>[];
    void sendJson(String raw) => sent.add(jsonDecode(raw) as Map<String, dynamic>);

    controller.setActive(true, sendJson);
    expect(sent.last['action'], 'set_active');
    expect(sent.last['active'], true);

    controller.commitShape(
      const AnnotationShapeData(
        id: 'ctrl-1',
        kind: 'rect',
        role: 'controller',
        authorLabel: '主控',
        display: 0,
        color: 0xFFEF4444,
        points: [Offset(0.1, 0.2), Offset(0.4, 0.5)],
      ),
      sendJson,
      holdCommitGrace: false,
    );

    controller.handleIncomingEvent(jsonEncode({
      'action': 'upsert',
      'role': 'controlled',
      'shape': {
        'id': 'host-1',
        'kind': 'rect',
        'role': 'controlled',
        'author_label': '被控',
        'display': 0,
        'color': 0xFF22C55E,
        'points': [
          {'x': 0.5, 'y': 0.2},
          {'x': 0.8, 'y': 0.6}
        ],
      },
    }));

    expect(controller.syncedShapes.map((s) => s.id).toList(), ['ctrl-1', 'host-1']);

    // Controller undo must only remove ctrl-1, leaving host-1 intact.
    controller.sendUndo(sendJson);
    expect(sent.last['action'], 'undo');
    expect(sent.last['role'], 'controller');
    expect(controller.syncedShapes.map((s) => s.id).toList(), ['host-1']);

    // Pending text submission emits a text shape and clears pending position.
    controller.startTextInput(
        const Offset(120, 80), const AnnotationNormPoint(0, Offset(0.25, 0.3)));
    controller.submitPendingText('这里对齐很棒', sendJson,
        authorLabel: '主控', holdCommitGrace: false);
    expect(controller.pendingTextScreenPos.value, isNull);
    expect(sent.last['action'], 'upsert');
    expect(sent.last['shape']['kind'], 'text');
    expect(sent.last['shape']['text'], '这里对齐很棒');
    expect(sent.last['shape']['author_label'], '主控');

    controller.sendClearAll(sendJson);
    expect(controller.syncedShapes, isEmpty);
  });

  test('canvas coordinate normalization maps single and multi-display accurately', () {
    final norm = canvasOffsetToDisplayNorm(
      localPos: const Offset(300, 200),
      imageOrigin: const Offset(100, 50),
      scale: 0.5,
      displayWidth: 800,
      displayHeight: 600,
      currentDisplay: 1,
    );
    expect(norm, isNotNull);
    expect(norm!.display, 1);
    expect(norm.norm.dx, closeTo(0.5, 1e-6));
    expect(norm.norm.dy, closeTo(0.5, 1e-6));

    final back = displayNormToCanvasOffset(
      display: 1,
      norm: norm.norm,
      imageOrigin: const Offset(100, 50),
      scale: 0.5,
      displayWidth: 800,
      displayHeight: 600,
      currentDisplay: 1,
    );
    expect(back, const Offset(300, 200));

    // All-displays mode selects the second display on the right half.
    final displays = [
      Display()
        ..x = 0
        ..y = 0
        ..width = 1000
        ..height = 500,
      Display()
        ..x = 1000
        ..y = 0
        ..width = 1000
        ..height = 500,
    ];
    final multiNorm = canvasOffsetToDisplayNorm(
      localPos: const Offset(750, 125),
      imageOrigin: Offset.zero,
      scale: 0.5,
      displayWidth: 2000,
      displayHeight: 500,
      currentDisplay: kAllDisplayValue,
      displays: displays,
      allDisplaysRect: const Rect.fromLTWH(0, 0, 2000, 500),
    );
    expect(multiNorm, isNotNull);
    expect(multiNorm!.display, 1);
    expect(multiNorm.norm.dx, closeTo(0.5, 1e-6));
    expect(multiNorm.norm.dy, closeTo(0.5, 1e-6));
  });

  testWidgets(
      'AnnotationCanvasOverlay commits 4 consecutive rects and texts without layout or focus regressions',
      (WidgetTester tester) async {
    testBinding.sentAnnotations.clear();
    final ffi = _FakeAnnotationFFI();
    ffi.ffiModel.pi.platform = kPeerPlatformMacOS;
    ffi.ffiModel.pi.displays.add(Display()
      ..width = 400
      ..height = 300);

    final controller = AnnotationSessionController();
    addTearDown(controller.dispose);
    controller.active.value = true;
    controller.tool.value = AnnotationTool.rect;

    final focusTypingStates = <bool>[];
    var underlyingTaps = 0;

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ChangeNotifierProvider<CanvasModel>.value(
            value: ffi.canvasModel,
            child: SizedBox(
              width: 400,
              height: 300,
              child: Stack(
                children: [
                  Positioned.fill(
                    child: GestureDetector(
                      onTapDown: (_) => underlyingTaps++,
                      child: const SizedBox.expand(),
                    ),
                  ),
                  Positioned.fill(
                    child: AnnotationCanvasOverlay(
                      peerId: 'peer-1',
                      ffi: ffi,
                      controller: controller,
                      onTextInputFocusChanged: () {
                        focusTypingStates.add(
                            controller.pendingTextScreenPos.value != null);
                      },
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );

    // Draw 4 consecutive rectangles; none should stall or leak to underlying layer.
    for (var i = 0; i < 4; i++) {
      final start = Offset(40.0 + i * 20, 80.0);
      final gesture = await tester.startGesture(start);
      await tester.pump();
      await gesture.moveBy(const Offset(50, 40));
      await tester.pump();
      await gesture.up();
      await tester.pump(const Duration(milliseconds: 300));
    }
    expect(underlyingTaps, 0);
    expect(
      testBinding.sentAnnotations
          .where((e) => e['action'] == 'upsert' && e['shape']['kind'] == 'rect')
          .length,
      4,
    );

    // Place and submit 4 consecutive text annotations; focus callback sees typing=false on submit.
    controller.selectTool(AnnotationTool.text);
    await tester.pump();
    for (var i = 0; i < 4; i++) {
      await tester.tapAt(Offset(80.0 + i * 30, 140.0));
      await tester.pump();
      expect(find.byKey(const Key('annotation-inline-text-field')),
          findsOneWidget);
      await tester.enterText(
          find.byKey(const Key('annotation-inline-text-field')), 'note-$i');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pump(const Duration(milliseconds: 300));
      expect(controller.pendingTextScreenPos.value, isNull);
      expect(focusTypingStates.last, isFalse);
    }
    expect(
      testBinding.sentAnnotations
          .where((e) => e['action'] == 'upsert' && e['shape']['kind'] == 'text')
          .length,
      4,
    );
  });
}
