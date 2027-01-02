import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/shared_state.dart';
import 'package:flutter_hbb/common/widgets/toolbar.dart';
import 'package:flutter_hbb/desktop/widgets/remote_toolbar.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  const peerId = 'os_pwd_peer';

  setUp(() {
    PeerScreenLockState.init(peerId);
  });

  tearDown(() {
    PeerScreenLockState.delete(peerId);
  });

  test('PeerScreenLockState treats only explicit unlocked state as unlocked',
      () {
    expect(PeerScreenLockState.isUnlocked(peerId), isFalse);

    PeerScreenLockState.find(peerId).value = 'locked';
    expect(PeerScreenLockState.isUnlocked(peerId), isFalse);

    PeerScreenLockState.find(peerId).value = 'unlocked';
    expect(PeerScreenLockState.isUnlocked(peerId), isTrue);

    PeerScreenLockState.find(peerId).value = 'unknown';
    expect(PeerScreenLockState.isUnlocked(peerId), isFalse);
  });

  testWidgets(
      'mobile PopupMenuItem disables OS Password send while edit icon stays clickable',
      (tester) async {
    var sendTapped = false;
    var editTapped = false;

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Builder(
          builder: (context) => TextButton(
            onPressed: () {
              final item = TTextMenu(
                child: const Text('OS Password'),
                trailingIcon: IconButton(
                  onPressed: () {
                    Navigator.pop(context);
                    editTapped = true;
                  },
                  icon: const Icon(Icons.edit),
                ),
                onPressed: null,
              );
              showMenu<int>(
                context: context,
                position: const RelativeRect.fromLTRB(40, 40, 40, 40),
                items: [
                  PopupMenuItem<int>(
                    enabled: item.onPressed != null,
                    value: 0,
                    child: item.getChild(),
                  ),
                ],
              ).then((v) {
                if (v == 0) sendTapped = true;
              });
            },
            child: const Text('Open'),
          ),
        ),
      ),
    ));

    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();

    await tester.tap(find.text('OS Password'));
    await tester.pumpAndSettle();
    expect(sendTapped, isFalse);
    expect(find.text('OS Password'), findsOneWidget);

    await tester.tap(find.byIcon(Icons.edit));
    await tester.pumpAndSettle();
    expect(editTapped, isTrue);
    expect(sendTapped, isFalse);
  });

  testWidgets(
      'desktop MenuButton disables OS Password send while edit icon stays clickable',
      (tester) async {
    var editTapped = false;

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: MenuBar(
          children: [
            SubmenuButton(
              menuChildren: [
                MenuButton(
                  onPressed: null,
                  trailingIcon: IconButton(
                    onPressed: () => editTapped = true,
                    icon: const Icon(Icons.edit),
                  ),
                  child: const Text('OS Password'),
                ),
              ],
              child: const Text('Actions'),
            ),
          ],
        ),
      ),
    ));

    await tester.tap(find.text('Actions'));
    await tester.pumpAndSettle();

    final menuItem =
        tester.widget<MenuItemButton>(find.byType(MenuItemButton));
    expect(menuItem.onPressed, isNull);

    await tester.tap(find.byIcon(Icons.edit));
    await tester.pumpAndSettle();
    expect(editTapped, isTrue);
  });
}
