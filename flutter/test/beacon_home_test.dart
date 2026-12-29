import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/widgets/beacon_home.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  for (final width in [300.0, 600.0]) {
    testWidgets('Connect at width $width uses the entered ID', (tester) async {
      final id = TextEditingController();
      addTearDown(id.dispose);
      String? connected;
      var opened = false;
      await tester.pumpWidget(MaterialApp(
        home: Scaffold(
          body: SizedBox(
            width: width,
            child: Column(children: [
              const BeaconWordmark('BeamDesk'),
              BeaconConnectBar(
                field: TextField(controller: id),
                label: 'Connect',
                onConnect: () => connected = id.text,
                menu: width > 400
                    ? IconButton(
                        onPressed: () => opened = true,
                        icon: const Icon(Icons.keyboard_arrow_down))
                    : null,
              ),
            ]),
          ),
        ),
      ));
      await tester.pumpAndSettle();
      expect(find.text('BeamDesk'), findsOneWidget);
      await tester.enterText(find.byType(TextField), '123 456 789');
      if (width > 400) {
        await tester.tap(find.byIcon(Icons.keyboard_arrow_down));
        expect(opened, isTrue);
        expect(connected, isNull);
      }
      await tester
          .tap(width > 400 ? find.text('Connect') : find.byTooltip('Connect'));
      expect(connected, '123 456 789');
      final fieldSize = tester.getSize(find.byType(TextField));
      final buttonSize = tester.getSize(find.descendant(
        of: find.byType(BeaconConnectBar),
        matching: find.byWidgetPredicate(
          (w) => w is Material && w.color == beaconBlue,
        ),
      ));
      expect(buttonSize.height, fieldSize.height);
    });
  }

  testWidgets('BeaconIconButton fires onPressed and shows tooltip',
      (tester) async {
    var tapped = false;
    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: BeaconIconButton(
          icon: Icons.copy_outlined,
          tooltip: 'Copy',
          onPressed: () => tapped = true,
        ),
      ),
    ));
    await tester.tap(find.byTooltip('Copy'));
    expect(tapped, isTrue);
  });

  testWidgets('BeamDeskAboutDialog renders version info and handles copy/ok',
      (tester) async {
    var copied = false;
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => Scaffold(
          body: BeaconVersionBadge(
            label: 'v2.0.6',
            tooltip: 'About',
            onTap: () => showDialog<void>(
              context: context,
              builder: (_) => BeamDeskAboutDialog(
                appName: 'BeamDesk',
                version: '2.0.6',
                buildDate: '2026-12-28 07:22',
                myId: '11 724 560',
                fingerprint: 'f400 3719',
                aboutTitle: 'About',
                description: 'Pure P2P encrypted remote desktop.',
                buildDateLabel: 'Build Date',
                myIdLabel: 'My ID',
                fingerprintLabel: 'Fingerprint',
                copyLabel: 'Copy',
                okLabel: 'OK',
                onCopy: () => copied = true,
              ),
            ),
          ),
        ),
      ),
    ));
    await tester.tap(find.text('v2.0.6'));
    await tester.pumpAndSettle();
    expect(find.text('BeamDesk'), findsOneWidget);
    await tester.tap(find.text('Copy'));
    expect(copied, isTrue);
    await tester.tap(find.text('OK'));
    await tester.pumpAndSettle();
    expect(find.text('BeamDesk'), findsNothing);
  });
}
