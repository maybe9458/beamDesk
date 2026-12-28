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
    });
  }
}
