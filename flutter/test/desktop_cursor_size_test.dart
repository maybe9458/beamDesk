import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_hbb/common/shared_state.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/desktop/pages/remote_page.dart';
import 'package:flutter_hbb/mobile/pages/remote_page.dart' as mobile_remote;
import 'package:flutter_hbb/models/input_model.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/native/custom_cursor.dart';
import 'package:flutter_hbb/utils/image.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:image/image.dart' as img;
import 'package:provider/provider.dart';

class _Canvas extends ChangeNotifier implements CanvasModel {
  @override
  final viewStyle = ViewStyle(
      style: kRemoteViewStyleAdaptive,
      width: 200,
      height: 160,
      displayWidth: 400,
      displayHeight: 320);
  @override
  final devicePixelRatio = 1.0;
  @override
  double scale = 0.5;
  @override
  final imageOverflow = false.obs;
  @override
  bool get cursorEmbedded => false;
  @override
  Size get size => const Size(200, 160);
  @override
  double get x => 10;
  @override
  double get y => 20;
  @override
  double getAdjustY() => 0;
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Image extends ChangeNotifier implements ImageModel {
  @override
  bool get useTextureRender => false;
  @override
  ui.Image? get image => null;
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Input extends Fake implements InputModel {
  @override
  final relativeMouseMode = false.obs;
}

class _Peer extends ChangeNotifier implements FfiModel {
  @override
  final pi = PeerInfo()..platform = kPeerPlatformWindows;
  @override
  bool get isPeerLinux => false;
  @override
  bool get isPeerWindows => true;
  @override
  bool get viewOnly => false;
  @override
  bool get keyboard => true;
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _FFI extends Fake implements FFI {
  _FFI(this.canvasModel);
  @override
  final CanvasModel canvasModel;
  @override
  final ffiModel = _Peer();
  @override
  final inputModel = _Input();
  @override
  var id = 'peer';
}

class _Cursor extends CursorModel {
  _Cursor(this.cache, FFI ffi, String cursorId, {this.testImage})
      : super(WeakReference(ffi)) {
    id = cursorId;
  }
  @override
  final CursorData cache;
  final ui.Image? testImage;
  @override
  ui.Image? get image => testImage;
  @override
  double get x => 100;
  @override
  double get y => 200;
  @override
  double get hotx => 4;
  @override
  double get hoty => 6;
}

CursorData _cursorData(String id, int side) {
  final image = img.Image(width: side, height: side, numChannels: 4);
  for (final pixel in image) {
    pixel.setRgba(64, 32, 16, 255);
  }
  return CursorData(
      peerId: 'peer',
      id: id,
      image: image,
      scale: 1.0,
      data: Platform.isWindows
          ? image.getBytes(order: img.ChannelOrder.bgra)
          : Uint8List.fromList(img.encodePng(image)),
      hotxOrigin: 4,
      hotyOrigin: 4,
      width: side,
      height: side);
}

Future<ui.Image> _solidImage(int side) async {
  final recorder = ui.PictureRecorder();
  final canvas = Canvas(recorder);
  canvas.drawRect(
    Rect.fromLTWH(0, 0, side.toDouble(), side.toDouble()),
    Paint()..color = const Color(0xFF000000),
  );
  final picture = recorder.endRecording();
  final image = await picture.toImage(side, side);
  picture.dispose();
  return image;
}

Future<void> _disposeCursor(CursorModel cursor) async {
  for (final key in cursor.cachedKeys) {
    await deleteCustomCursor(key);
  }
  cursor.dispose();
}

Widget _wrapImagePaint(FFI ffi, CanvasModel canvas, CursorModel cursor) {
  return MediaQuery(
    data: const MediaQueryData(devicePixelRatio: 1.0),
    child: MultiProvider(
      providers: [
        ChangeNotifierProvider<ImageModel>(create: (_) => _Image()),
        ChangeNotifierProvider<CanvasModel>.value(value: canvas),
        ChangeNotifierProvider<CursorModel>.value(value: cursor),
      ],
      child: ImagePaint(
        ffi: ffi,
        id: 'peer',
        zoomCursor: false.obs,
        cursorOverImage: true.obs,
        keyboardEnabled: true.obs,
        remoteCursorMoved: false.obs,
      ),
    ),
  );
}

void main() {
  final binding = TestWidgetsFlutterBinding.ensureInitialized();
  final channel = Platform.isWindows
      ? SystemChannels.mouseCursor
      : const MethodChannel('flutter_custom_cursor');
  final registrations = <Map<dynamic, dynamic>>[];

  setUp(() {
    registrations.clear();
    CursorSizeState.current.value = kCursorSizeNormal;
    binding.defaultBinaryMessenger.setMockMethodCallHandler(channel,
        (call) async {
      if (!call.method.startsWith('createCustomCursor')) return null;
      final args = call.arguments as Map<dynamic, dynamic>;
      registrations.add(args);
      return args['name'];
    });
  });

  tearDown(() {
    CursorSizeState.current.value = kCursorSizeNormal;
    binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, null);
  });

  test('normalizes option values and returns expected scale factors', () {
    expect(CursorSizeState.normalize(null), kCursorSizeNormal);
    expect(CursorSizeState.normalize(''), kCursorSizeNormal);
    expect(CursorSizeState.normalize('other'), kCursorSizeNormal);
    expect(CursorSizeState.normalize(kCursorSizeSmall), kCursorSizeSmall);
    expect(CursorSizeState.normalize(kCursorSizeLarge), kCursorSizeLarge);

    expect(CursorSizeState.scaleFactor(kCursorSizeSmall), 0.75);
    expect(CursorSizeState.scaleFactor(kCursorSizeNormal), 1.0);
    expect(CursorSizeState.scaleFactor(kCursorSizeLarge), 1.5);
  });

  testWidgets(
      'normal keeps native system cursor while small and large scale it',
      (tester) async {
    const standardBasicId = '9007199254740737';
    final canvas = _Canvas();
    final ffi = _FFI(canvas);
    final cursor = _Cursor(_cursorData(standardBasicId, 32), ffi, standardBasicId);
    addTearDown(() => _disposeCursor(cursor));
    addTearDown(canvas.dispose);

    await tester.pumpWidget(_wrapImagePaint(ffi, canvas, cursor));
    expect(tester.widget<MouseRegion>(find.byType(MouseRegion)).cursor,
        SystemMouseCursors.basic);
    expect(registrations, isEmpty);

    CursorSizeState.current.value = kCursorSizeSmall;
    await tester.pump();
    expect(registrations.last['width'], 24);
    expect(registrations.last['height'], 24);

    CursorSizeState.current.value = kCursorSizeLarge;
    await tester.pump();
    expect(registrations.last['width'], 48);
    expect(registrations.last['height'], 48);

    CursorSizeState.current.value = kCursorSizeNormal;
    await tester.pump();
    expect(tester.widget<MouseRegion>(find.byType(MouseRegion)).cursor,
        SystemMouseCursors.basic);
  });

  testWidgets('small and large scale custom cursors relative to normal',
      (tester) async {
    const customId = 'custom_cursor_1';
    final canvas = _Canvas();
    final ffi = _FFI(canvas);
    final cursor = _Cursor(_cursorData(customId, 32), ffi, customId);
    addTearDown(() => _disposeCursor(cursor));
    addTearDown(canvas.dispose);

    await tester.pumpWidget(_wrapImagePaint(ffi, canvas, cursor));
    expect(registrations.last['width'], 32);
    expect(registrations.last['height'], 32);

    CursorSizeState.current.value = kCursorSizeSmall;
    await tester.pump();
    expect(registrations.last['width'], 24);
    expect(registrations.last['height'], 24);

    CursorSizeState.current.value = kCursorSizeLarge;
    await tester.pump();
    expect(registrations.last['width'], 48);
    expect(registrations.last['height'], 48);
  });

  testWidgets('mobile CursorPaint scales cursor while preserving hotspot',
      (tester) async {
    final canvas = _Canvas();
    final ffi = _FFI(canvas);
    final uiImage = await _solidImage(32);
    final cursor = _Cursor(_cursorData('mobile_1', 32), ffi, 'mobile_1',
        testImage: uiImage);
    ShowRemoteCursorState.init('peer');
    addTearDown(() {
      ShowRemoteCursorState.delete('peer');
      uiImage.dispose();
    });
    addTearDown(() => _disposeCursor(cursor));
    addTearDown(canvas.dispose);

    await tester.pumpWidget(MultiProvider(
      providers: [
        ChangeNotifierProvider<FfiModel>.value(value: ffi.ffiModel),
        ChangeNotifierProvider<CanvasModel>.value(value: canvas),
        ChangeNotifierProvider<CursorModel>.value(value: cursor),
      ],
      child: mobile_remote.CursorPaint('peer'),
    ));

    ImagePainter readPainter() =>
        tester.widget<CustomPaint>(find.byType(CustomPaint)).painter
            as ImagePainter;

    final normal = readPainter();
    expect(normal.scale, closeTo(0.5, 1e-6));
    expect((normal.x + cursor.hotx) * normal.scale, closeTo(60, 1e-6));
    expect((normal.y + cursor.hoty) * normal.scale, closeTo(120, 1e-6));

    CursorSizeState.current.value = kCursorSizeSmall;
    await tester.pump();
    final small = readPainter();
    expect(small.scale, closeTo(0.375, 1e-6));
    expect((small.x + cursor.hotx) * small.scale, closeTo(60, 1e-6));
    expect((small.y + cursor.hoty) * small.scale, closeTo(120, 1e-6));

    CursorSizeState.current.value = kCursorSizeLarge;
    await tester.pump();
    final large = readPainter();
    expect(large.scale, closeTo(0.75, 1e-6));
    expect((large.x + cursor.hotx) * large.scale, closeTo(60, 1e-6));
    expect((large.y + cursor.hoty) * large.scale, closeTo(120, 1e-6));
  });
}
