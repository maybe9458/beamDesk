import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/widgets/overlay.dart';
import 'package:flutter_hbb/generated_bridge.dart' show RustdeskImpl;
import 'package:flutter_hbb/mobile/widgets/bar_right_click_button.dart';
import 'package:flutter_hbb/mobile/widgets/landscape_right_bar.dart';
import 'package:flutter_hbb/mobile/widgets/voice_input_capsule.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:uuid/uuid.dart';

final _sessionId = UuidValue('00000000-0000-0000-0000-000000000000');

class _TestBinding extends Fake implements RustdeskImpl {
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
}

class _FakeFFI implements FFI {
  @override
  UuidValue get sessionId => _sessionId;

  @override
  late final FfiModel ffiModel = FfiModel(WeakReference(this));

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  setUpAll(() {
    platformFFI.setBindingForTesting(_TestBinding());
  });

  test('QualityMonitorModel formats traffic and tracks local/peer cellular',
      () {
    expect(formatTrafficRate(0), '0B/s');
    expect(formatTrafficRate(1536), '1.5KB/s');
    expect(formatTrafficRate(1468006), '1.4MB/s');
    expect(formatTrafficBytes(40475033), '38.6MB');
    expect(formatTrafficBytes(1610612736), '1.50GB');

    final ffi = _FakeFFI();
    final model = QualityMonitorModel(WeakReference(ffi));
    model.updateQualityStatus({
      'speed': '1433.60kB/s',
      'speed_bps': '1468006',
      'total_bytes': '40475033',
      'fps': '{"0": 60}',
      'delay': '18',
    });

    expect(model.isAnyCellular, isFalse);
    expect(model.cellularBadgeLabel, isNull);
    expect(model.formattedSpeed, '1.4MB/s');
    expect(model.formattedTotalTraffic, '38.6MB');
    expect(model.effectiveDelayMs, 18);

    model.updateLocalNetworkType('5g');
    model.updatePeerNetworkType('wifi');
    expect(model.isLocalCellular, isTrue);
    expect(model.isPeerCellular, isFalse);
    expect(model.cellularBadgeLabel, '5G');
    expect(model.networkLinkDescription, '本机5G → 被控Wi-Fi');

    model.updateLocalNetworkType('wifi');
    model.updatePeerNetworkType('4g');
    expect(model.isLocalCellular, isFalse);
    expect(model.isPeerCellular, isTrue);
    expect(model.cellularBadgeLabel, '对端4G');

    model.updateLocalNetworkType('5g');
    expect(model.cellularBadgeLabel, '5G/对端');

    model.resetSessionTraffic();
    expect(model.data.totalBytes, 0);
    expect(model.isPeerCellular, isFalse);
    expect(model.isLocalCellular, isTrue);
  });

  testWidgets(
      'MobileLandscapeRightBar places quality tile above right-click and shows 4G/5G traffic',
      (tester) async {
    final ffi = _FakeFFI();
    final model = QualityMonitorModel(WeakReference(ffi));
    model.updateQualityStatus({
      'speed_bps': '1468006',
      'total_bytes': '40475033',
      'fps': '{"0": 60}',
      'delay': '18',
    });
    model.updateLocalNetworkType('wifi');
    model.updatePeerNetworkType('wifi');

    var toggleCount = 0;
    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Align(
          alignment: Alignment.centerRight,
          child: SizedBox(
            height: 390,
            child: MobileLandscapeRightBar(
              qualityMonitorModel: model,
              expanded: false,
              onToggleExpanded: () => toggleCount++,
              rightClickButton: MobileBarRightClickButton(
                large: true,
                onSyncCursor: () async {},
                onRightDown: () async {},
                onRightUp: () async {},
              ),
              annotateButton: const Icon(
                Icons.draw_rounded,
                key: Key('mobile-toolbar-annotate-btn'),
              ),
              voiceInputButton: const Icon(
                Icons.mic_rounded,
                key: Key('mobile-right-bar-voice-btn'),
              ),
            ),
          ),
        ),
      ),
    ));

    final cardFinder = find.byKey(const Key('mobile-right-bar-quality-card'));
    final rightClickFinder = find.byType(MobileBarRightClickButton);
    final annotateFinder = find.byKey(const Key('mobile-toolbar-annotate-btn'));
    final voiceFinder = find.byKey(const Key('mobile-right-bar-voice-btn'));
    expect(cardFinder, findsOneWidget);
    expect(rightClickFinder, findsOneWidget);
    expect(annotateFinder, findsOneWidget);
    expect(voiceFinder, findsOneWidget);
    expect(find.text('18ms'), findsOneWidget);
    expect(find.text('60fps'), findsOneWidget);
    expect(find.text('1.4MB/s'), findsNothing);

    final cardRect = tester.getRect(cardFinder);
    final rightClickRect = tester.getRect(rightClickFinder);
    final annotateRect = tester.getRect(annotateFinder);
    final voiceRect = tester.getRect(voiceFinder);
    expect(cardRect.bottom, lessThan(rightClickRect.top));
    expect(rightClickRect.bottom, lessThan(annotateRect.top));
    expect(annotateRect.bottom, lessThan(voiceRect.top));

    await tester.tap(cardFinder);
    await tester.pump();
    expect(toggleCount, 1);

    model.updateLocalNetworkType('5g');
    await tester.pump();
    expect(find.text('5G'), findsOneWidget);
    expect(find.text('1.4MB/s'), findsOneWidget);
    expect(find.text('38.6MB'), findsOneWidget);

    model.updateLocalNetworkType('wifi');
    model.updatePeerNetworkType('4g');
    await tester.pump();
    expect(find.text('对端4G'), findsOneWidget);
  });

  testWidgets(
      'QualityMonitor and MobileQualityHudPill auto-show when peer is on 4G/5G',
      (tester) async {
    final ffi = _FakeFFI();
    final model = QualityMonitorModel(WeakReference(ffi));
    model.updateQualityStatus({
      'speed_bps': '870400',
      'total_bytes': '19293798',
      'fps': '{"0": 45}',
      'delay': '42',
    });

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Column(
          children: [
            QualityMonitor(model),
            MobileQualityHudPill(
              qualityMonitorModel: model,
              expanded: false,
              alwaysVisible: false,
              onToggleExpanded: () {},
            ),
          ],
        ),
      ),
    ));

    expect(find.byKey(const Key('mobile-quality-hud-pill')), findsNothing);
    expect(find.text('18.4MB'), findsNothing);

    model.updatePeerNetworkType('4g');
    await tester.pump();

    expect(find.byKey(const Key('mobile-quality-hud-pill')), findsOneWidget);
    expect(find.textContaining('对端4G'), findsNWidgets(2));
    expect(find.text('18.4MB'), findsOneWidget);
  });

  testWidgets(
      'MobileVoiceInputCapsule sends text with/without Enter, switches IME, and stays ready',
      (tester) async {
    final textController = TextEditingController();
    final focusNode = FocusNode();
    addTearDown(() {
      textController.dispose();
      focusNode.dispose();
    });

    final sent = <(String, bool)>[];
    var imePickerCount = 0;
    var closeCount = 0;

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Align(
          alignment: Alignment.bottomCenter,
          child: SizedBox(
            width: 740,
            child: MobileVoiceInputCapsule(
              controller: textController,
              focusNode: focusNode,
              onSend: (text, {required bool sendEnter}) =>
                  sent.add((text, sendEnter)),
              onSwitchIme: () => imePickerCount++,
              onClose: () => closeCount++,
            ),
          ),
        ),
      ),
    ));

    expect(find.byKey(const Key('voice-capsule-clear-btn')), findsNothing);

    await tester.enterText(
        find.byKey(const Key('voice-capsule-text-field')), '今晚八点发版');
    await tester.pump();
    expect(find.byKey(const Key('voice-capsule-clear-btn')), findsOneWidget);

    await tester.tap(find.byKey(const Key('voice-capsule-send-text-btn')));
    await tester.pump();
    expect(sent, [('今晚八点发版', false)]);
    expect(textController.text, isEmpty);

    await tester.enterText(
        find.byKey(const Key('voice-capsule-text-field')), '收到，马上处理');
    await tester.pump();
    await tester.tap(find.byKey(const Key('voice-capsule-send-enter-btn')));
    await tester.pump();
    expect(sent, [('今晚八点发版', false), ('收到，马上处理', true)]);
    expect(textController.text, isEmpty);

    await tester.tap(find.byKey(const Key('voice-capsule-ime-btn')));
    await tester.tap(find.byKey(const Key('voice-capsule-close-btn')));
    await tester.pump();
    expect(imePickerCount, 1);
    expect(closeCount, 1);
  });

  testWidgets(
      'MobileVoiceInputCapsule switches to two-row compact layout in portrait width without overflow',
      (tester) async {
    final textController = TextEditingController();
    final focusNode = FocusNode();
    addTearDown(() {
      textController.dispose();
      focusNode.dispose();
    });

    final sent = <(String, bool)>[];
    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Align(
          alignment: Alignment.bottomCenter,
          child: SizedBox(
            width: 360,
            child: MobileVoiceInputCapsule(
              controller: textController,
              focusNode: focusNode,
              onSend: (text, {required bool sendEnter}) =>
                  sent.add((text, sendEnter)),
              onSwitchIme: () {},
              onClose: () {},
            ),
          ),
        ),
      ),
    ));

    await tester.enterText(
        find.byKey(const Key('voice-capsule-text-field')), '竖屏语音测试');
    await tester.pump();

    final textFieldRect =
        tester.getRect(find.byKey(const Key('voice-capsule-text-field')));
    final imeBtnRect =
        tester.getRect(find.byKey(const Key('voice-capsule-ime-btn')));
    final sendEnterRect =
        tester.getRect(find.byKey(const Key('voice-capsule-send-enter-btn')));

    expect(imeBtnRect.top, greaterThanOrEqualTo(textFieldRect.bottom));
    expect(sendEnterRect.top, greaterThanOrEqualTo(textFieldRect.bottom));
    expect(tester.takeException(), isNull);

    await tester.tap(find.byKey(const Key('voice-capsule-send-enter-btn')));
    await tester.pump();
    expect(sent, [('竖屏语音测试', true)]);
  });
}
