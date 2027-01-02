import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/models/desktop_render_texture.dart';
import 'package:flutter_hbb/utils/image.dart';
import 'package:flutter_test/flutter_test.dart';

class _RecordingCanvas implements Canvas {
  Paint? lastPaint;

  @override
  void scale(double sx, [double? sy]) {}

  @override
  void drawImage(ui.Image image, Offset offset, Paint paint) {
    lastPaint = paint;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('DesktopGpuTextureRenderer routes macOS lifecycle via MethodChannel',
      () async {
    final calls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(kMacosGpuTextureChannel, (call) async {
      calls.add(call);
      switch (call.method) {
        case 'registerTexture':
          return 42;
        case 'output':
          return 1001;
        case 'unregisterTexture':
          return null;
      }
      return null;
    });
    addTearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(kMacosGpuTextureChannel, null);
    });

    final renderer = DesktopGpuTextureRenderer(useMacosChannel: true);
    final textureId = await renderer.registerTexture();
    expect(textureId, 42);
    final outputPtr = await renderer.output(textureId!);
    expect(outputPtr, 1001);
    await renderer.unregisterTexture(textureId);

    expect(calls.map((c) => c.method).toList(), [
      'registerTexture',
      'output',
      'unregisterTexture',
    ]);
    expect(calls[1].arguments, {'id': 42});
    expect(calls[2].arguments, {'id': 42});
  });

  test('ImagePainter uses FilterQuality.low instead of medium when scaling',
      () async {
    final recorder = ui.PictureRecorder();
    final picCanvas = Canvas(recorder);
    picCanvas.drawRect(
      const Rect.fromLTWH(0, 0, 4, 4),
      Paint()..color = const Color(0xFFFFFFFF),
    );
    final image = await recorder.endRecording().toImage(4, 4);
    addTearDown(image.dispose);

    final canvas = _RecordingCanvas();
    final painter = ImagePainter(image: image, x: 0, y: 0, scale: 0.75);
    painter.paint(canvas, const Size(100, 100));

    expect(canvas.lastPaint, isNotNull);
    expect(canvas.lastPaint!.filterQuality, FilterQuality.low);
  });

  test('DesktopGpuTextureRenderer routes Android lifecycle via MethodChannel',
      () async {
    final calls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(kAndroidVideoTextureChannel, (call) async {
      calls.add(call);
      switch (call.method) {
        case 'registerGpuTexture':
          return {'textureId': 77, 'handle': 9};
        case 'output':
          return 9;
        case 'unregisterGpuTexture':
          return null;
      }
      return null;
    });
    addTearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(kAndroidVideoTextureChannel, null);
    });

    final renderer = DesktopGpuTextureRenderer(useAndroidChannel: true);
    final textureId = await renderer.registerTexture();
    expect(textureId, 77);
    final outputHandle = await renderer.output(textureId!);
    expect(outputHandle, 9);
    await renderer.unregisterTexture(textureId);

    expect(calls.map((c) => c.method).toList(), [
      'registerGpuTexture',
      'output',
      'unregisterGpuTexture',
    ]);
    expect(calls[1].arguments, {'id': 77});
    expect(calls[2].arguments, {'id': 77});
  });
}
