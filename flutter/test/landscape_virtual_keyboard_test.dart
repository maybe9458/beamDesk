import 'package:flutter/material.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/mobile/widgets/landscape_virtual_keyboard.dart';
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

    await tester.tap(find.text('中/拼'));
    await tester.pump();
    expect(imeSwitched, isTrue);

    await tester.tap(find.byIcon(Icons.keyboard_hide_rounded));
    await tester.pump();
    expect(closed, isTrue);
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
}
