import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/widgets/p2p_log_export.dart';
import 'package:flutter_hbb/generated_bridge.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';

class _TestBinding extends Fake implements RustdeskImpl {
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
}

const _sampleReport = '''=== RustDeskNext NextP2P Diagnostic Log ===
exported_at: 2026-12-31 19:55:00.000 +08:00
version: 2.1.3 (macos/aarch64)

--- Client / UI Process Log ---
[2026-12-31 18:10:00.100][pid=10][connect] old attempt
  old multiline detail
[2026-12-31 19:30:00.000][pid=10][connect] exact boundary attempt
  boundary multiline detail
[2026-12-31 19:45:12.500][pid=10][connect] recent attempt

--- Background Service Process Log ---
[2026-12-31 17:00:00.000][pid=20][accept] very old service line
''';

void main() {
  setUpAll(() {
    platformFFI.setBindingForTesting(_TestBinding());
  });

  test('filterP2pDiagLog returns original text when since is null', () {
    expect(filterP2pDiagLog(_sampleReport, null), _sampleReport);
  });

  test('filterP2pDiagLog keeps entries at or after cutoff and multiline details',
      () {
    final since = DateTime(2026, 12, 31, 19, 30, 0);
    final filtered = filterP2pDiagLog(_sampleReport, since);

    expect(filtered, contains('exported_at: 2026-12-31 19:55:00.000 +08:00'));
    expect(filtered, contains('filter_since: 2026-12-31 19:30:00'));
    expect(filtered, isNot(contains('old attempt')));
    expect(filtered, isNot(contains('old multiline detail')));
    expect(filtered, contains('exact boundary attempt'));
    expect(filtered, contains('boundary multiline detail'));
    expect(filtered, contains('recent attempt'));
    expect(filtered, isNot(contains('very old service line')));
    expect(filtered, contains('(no log entries after 2026-12-31 19:30:00)'));
  });

  test('filterP2pDiagLog preserves status notes in sections without timestamps',
      () {
    const androidReport = '''=== RustDeskNext NextP2P Diagnostic Log ===
exported_at: 2026-12-31 19:55:00.000 +08:00

--- Client / UI Process Log ---
[2026-12-31 19:40:00.000][pid=1][connect] mobile connect

--- Background Service Process Log ---
(same process as Client / UI on Android)
''';
    final filtered =
        filterP2pDiagLog(androidReport, DateTime(2026, 12, 31, 19, 0, 0));
    expect(filtered, contains('mobile connect'));
    expect(filtered, contains('(same process as Client / UI on Android)'));
  });

  testWidgets('dialog allows choosing custom date & time cutoff',
      (tester) async {
    P2pLogExportSelection? result;
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () async {
              result = await showP2pLogExportOptionsDialog(context);
            },
            child: const Text('open'),
          ),
        ),
      ),
    ));

    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();

    await tester.tap(find.text('After date & time'));
    await tester.pumpAndSettle();
    expect(find.byIcon(Icons.calendar_today_outlined), findsOneWidget);
    expect(find.byIcon(Icons.access_time_rounded), findsOneWidget);

    await tester.tap(find.text('Export'));
    await tester.pumpAndSettle();
    expect(result, isNotNull);
    expect(result!.since, isNotNull);
  });
}
