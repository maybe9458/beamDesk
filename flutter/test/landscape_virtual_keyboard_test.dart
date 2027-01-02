import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/mobile/widgets/landscape_virtual_keyboard.dart';
import 'package:flutter_hbb/mobile/widgets/pinyin_engine.dart';
import 'package:flutter_hbb/models/input_model.dart';
import 'package:flutter_test/flutter_test.dart';

class _RecordingInputModel extends Fake implements InputModel {
  @override
  bool ctrl = false;
  @override
  bool alt = false;
  @override
  bool shift = false;
  @override
  bool command = false;

  final List<({String name, bool ctrl, bool alt, bool shift, bool command})>
      events = [];

  @override
  void inputKey(String name, {bool? down, bool? press}) {
    events.add((
      name: name,
      ctrl: ctrl,
      alt: alt,
      shift: shift,
      command: command,
    ));
  }
}

void main() {
  late PinyinEngine engine;

  setUpAll(() {
    final raw = File('assets/pinyin_dict.txt').readAsStringSync();
    engine = PinyinEngine.parse(raw);
  });

  test('PinyinEngine resolves phrases, jianpin, ü->v, and multi-syllable input',
      () {
    expect(engine.query('nihao').first.text, '你好');
    expect(engine.query('yuancheng').first.text, '远程');
    expect(engine.query('lvse').first.text, '绿色');
    expect(engine.query('yc').any((c) => c.text == '远程'), isTrue);

    final multi = engine.query('nihaoyuancheng');
    expect(multi.first.text, '你好远程');
    expect(multi.any((c) => c.text == '你好' && c.consumed == 5), isTrue);
    expect(engine.formatComposing('nihaoyuancheng'), "ni'hao'yuan'cheng");
  });

  testWidgets('landscape virtual keyboard fits compactly and sends combos',
      (tester) async {
    tester.view.physicalSize = const Size(800, 360);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final input = _RecordingInputModel();
    var imeSwitched = false;
    var closed = false;

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Align(
          alignment: Alignment.bottomCenter,
          child: LandscapeVirtualKeyboard(
            inputModel: input,
            peerPlatform: kPeerPlatformWindows,
            pinyinEngine: engine,
            onCommitText: (_) {},
            onSwitchToSystemIme: () => imeSwitched = true,
            onClose: () => closed = true,
          ),
        ),
      ),
    ));

    final kbSize = tester.getSize(find.byType(LandscapeVirtualKeyboard));
    expect(kbSize.height, lessThanOrEqualTo(180));
    expect(find.text('Home'), findsOneWidget);

    await tester.tap(find.text('Ctrl'));
    await tester.pump();
    await tester.tap(find.text('c'));
    await tester.pump();

    expect(input.events, hasLength(1));
    expect(input.events.single.name, 'VK_C');
    expect(input.events.single.ctrl, isTrue);
    expect(input.ctrl, isFalse);

    await tester.tap(find.byIcon(Icons.keyboard_alt_outlined));
    await tester.pump();
    expect(imeSwitched, isTrue);

    await tester.tap(find.byIcon(Icons.keyboard_hide_rounded));
    await tester.pump();
    expect(closed, isTrue);
  });

  testWidgets('landscape virtual keyboard supports built-in translucent Chinese Pinyin',
      (tester) async {
    tester.view.physicalSize = const Size(800, 360);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final input = _RecordingInputModel();
    final committed = <String>[];

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Align(
          alignment: Alignment.bottomCenter,
          child: LandscapeVirtualKeyboard(
            inputModel: input,
            peerPlatform: kPeerPlatformMacOS,
            pinyinEngine: engine,
            onCommitText: committed.add,
            onSwitchToSystemIme: () {},
            onClose: () {},
          ),
        ),
      ),
    ));

    // Toggle built-in Chinese Pinyin mode without opening system IME
    await tester.tap(find.text('英'));
    await tester.pump();
    expect(find.text('中'), findsOneWidget);

    for (final ch in ['n', 'i', 'h', 'a', 'o']) {
      await tester.tap(find.text(ch));
      await tester.pump();
    }

    // Height stays compact while candidate bar replaces top bar
    final kbSize = tester.getSize(find.byType(LandscapeVirtualKeyboard));
    expect(kbSize.height, lessThanOrEqualTo(180));
    expect(find.text('1.你好'), findsOneWidget);

    await tester.tap(find.text('1.你好'));
    await tester.pump();
    expect(committed, ['你好']);

    // Chinese punctuation commits directly
    await tester.tap(find.text('。'));
    await tester.pump();
    expect(committed, ['你好', '。']);
  });

  testWidgets('landscape virtual keyboard switches Fn and numeric layers',
      (tester) async {
    tester.view.physicalSize = const Size(800, 360);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final input = _RecordingInputModel();

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Align(
          alignment: Alignment.bottomCenter,
          child: LandscapeVirtualKeyboard(
            inputModel: input,
            peerPlatform: kPeerPlatformMacOS,
            pinyinEngine: engine,
            onCommitText: (_) {},
            onSwitchToSystemIme: () {},
            onClose: () {},
          ),
        ),
      ),
    ));

    expect(find.text('Cmd'), findsOneWidget);

    await tester.tap(find.text('Fn'));
    await tester.pump();
    await tester.tap(find.text('F5'));
    await tester.pump();
    expect(input.events.last.name, 'VK_F5');

    await tester.tap(find.text('123'));
    await tester.pump();
    await tester.tap(find.text('7'));
    await tester.pump();
    expect(input.events.last.name, 'VK_7');
  });

  test('parseLandscapeKeyboardPosition defaults invalid values to bottom', () {
    expect(parseLandscapeKeyboardPosition(null),
        LandscapeKeyboardPosition.bottom);
    expect(
        parseLandscapeKeyboardPosition(''), LandscapeKeyboardPosition.bottom);
    expect(parseLandscapeKeyboardPosition('center'),
        LandscapeKeyboardPosition.bottom);
    expect(
        parseLandscapeKeyboardPosition('top'), LandscapeKeyboardPosition.top);
    expect(
        parseLandscapeKeyboardPosition('left'), LandscapeKeyboardPosition.left);
    expect(parseLandscapeKeyboardPosition('right'),
        LandscapeKeyboardPosition.right);
  });

  testWidgets('landscape virtual keyboard switches top/bottom/left/right dock',
      (tester) async {
    tester.view.physicalSize = const Size(800, 360);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final input = _RecordingInputModel();
    var pos = LandscapeKeyboardPosition.bottom;

    await tester.pumpWidget(MaterialApp(
      home: StatefulBuilder(
        builder: (context, setState) {
          final isSide = pos == LandscapeKeyboardPosition.left ||
              pos == LandscapeKeyboardPosition.right;
          return Scaffold(
            body: Align(
              alignment: pos == LandscapeKeyboardPosition.top
                  ? Alignment.topCenter
                  : (pos == LandscapeKeyboardPosition.left
                      ? Alignment.bottomLeft
                      : (pos == LandscapeKeyboardPosition.right
                          ? Alignment.bottomRight
                          : Alignment.bottomCenter)),
              child: SizedBox(
                width: isSide ? 448 : 800,
                child: LandscapeVirtualKeyboard(
                  inputModel: input,
                  peerPlatform: kPeerPlatformMacOS,
                  pinyinEngine: engine,
                  position: pos,
                  onPositionChanged: (next) => setState(() => pos = next),
                  onCommitText: (_) {},
                  onSwitchToSystemIme: () {},
                  onClose: () {},
                ),
              ),
            ),
          );
        },
      ),
    ));

    await tester.tap(find.text('上'));
    await tester.pump();
    expect(pos, LandscapeKeyboardPosition.top);

    await tester.tap(find.text('左'));
    await tester.pump();
    expect(pos, LandscapeKeyboardPosition.left);
    expect(tester.getSize(find.byType(LandscapeVirtualKeyboard)).width, 448);

    await tester.tap(find.text('右'));
    await tester.pump();
    expect(pos, LandscapeKeyboardPosition.right);

    await tester.tap(find.text('下'));
    await tester.pump();
    expect(pos, LandscapeKeyboardPosition.bottom);
    expect(tester.getSize(find.byType(LandscapeVirtualKeyboard)).width, 800);
  });
}
