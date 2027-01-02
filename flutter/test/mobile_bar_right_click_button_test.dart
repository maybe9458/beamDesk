import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/mobile/widgets/bar_right_click_button.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  testWidgets('quick tap sends sync, right down, and right up', (tester) async {
    final events = <String>[];
    final syncCompleter = Completer<void>();

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Center(
          child: MobileBarRightClickButton(
            tooltip: 'Right Mouse',
            onSyncCursor: () {
              events.add('sync');
              return syncCompleter.future;
            },
            onRightDown: () async => events.add('down'),
            onRightUp: () async => events.add('up'),
          ),
        ),
      ),
    ));

    final gesture = await tester.startGesture(
      tester.getCenter(find.byType(MobileBarRightClickButton)),
    );
    await tester.pump();
    expect(events, ['sync']);

    // Release while cursor sync is still in flight.
    await gesture.up();
    await tester.pump();

    syncCompleter.complete();
    await tester.pump();
    expect(events, ['sync', 'down']);

    await tester.pump(const Duration(milliseconds: 50));
    expect(events, ['sync', 'down', 'up']);
  });

  testWidgets('hold keeps right button down until release', (tester) async {
    final events = <String>[];

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Center(
          child: MobileBarRightClickButton(
            large: true,
            tooltip: 'Right Mouse',
            onSyncCursor: () async => events.add('sync'),
            onRightDown: () async => events.add('down'),
            onRightUp: () async => events.add('up'),
          ),
        ),
      ),
    ));

    final gesture = await tester.startGesture(
      tester.getCenter(find.byType(MobileBarRightClickButton)),
    );
    await tester.pump(const Duration(milliseconds: 200));
    expect(events, ['sync', 'down']);

    await gesture.up();
    await tester.pump();
    expect(events, ['sync', 'down', 'up']);
  });

  testWidgets('disposing while held releases right button', (tester) async {
    final events = <String>[];

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Center(
          child: MobileBarRightClickButton(
            tooltip: 'Right Mouse',
            onSyncCursor: () async => events.add('sync'),
            onRightDown: () async => events.add('down'),
            onRightUp: () async => events.add('up'),
          ),
        ),
      ),
    ));

    await tester.startGesture(
      tester.getCenter(find.byType(MobileBarRightClickButton)),
    );
    await tester.pump();
    expect(events, ['sync', 'down']);

    await tester.pumpWidget(const MaterialApp(home: Scaffold()));
    await tester.pump();
    expect(events, ['sync', 'down', 'up']);
  });

  testWidgets('floating landscape button sends right click on tap',
      (tester) async {
    final events = <String>[];

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Align(
          alignment: Alignment.bottomRight,
          child: MobileBarRightClickButton(
            large: true,
            floating: true,
            tooltip: 'Right Mouse',
            onSyncCursor: () async => events.add('sync'),
            onRightDown: () async => events.add('down'),
            onRightUp: () async => events.add('up'),
          ),
        ),
      ),
    ));

    final gesture = await tester.startGesture(
      tester.getCenter(find.byType(MobileBarRightClickButton)),
    );
    await tester.pump();
    await gesture.up();
    await tester.pump();
    expect(events, ['sync', 'down', 'up']);
  });
}
