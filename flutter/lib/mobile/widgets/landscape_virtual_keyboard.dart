import 'dart:async';

import 'package:flutter/material.dart';

import '../../common.dart';
import '../../consts.dart';
import '../../models/input_model.dart';

enum _KbLayer { alpha, numeric, symbols }

class LandscapeVirtualKeyboard extends StatefulWidget {
  final InputModel inputModel;
  final String peerPlatform;
  final VoidCallback onSwitchToSystemIme;
  final VoidCallback onClose;

  const LandscapeVirtualKeyboard({
    Key? key,
    required this.inputModel,
    required this.peerPlatform,
    required this.onSwitchToSystemIme,
    required this.onClose,
  }) : super(key: key);

  @override
  State<LandscapeVirtualKeyboard> createState() =>
      _LandscapeVirtualKeyboardState();
}

class _LandscapeVirtualKeyboardState extends State<LandscapeVirtualKeyboard> {
  static const _alphaRow1 = ['Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P'];
  static const _alphaRow2 = ['A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L'];
  static const _alphaRow3 = ['Z', 'X', 'C', 'V', 'B', 'N', 'M', ',', '.'];

  static const _numRow1 = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0'];
  static const _numRow2 = ['-', '/', ':', ';', '(', ')', '\$', '&', '@'];
  static const _numRow3 = ['.', ',', '?', '!', '\'', '"', '_', '\\', '='];

  static const _symRow1 = ['[', ']', '{', '}', '#', '%', '^', '*', '+', '='];
  static const _symRow2 = ['_', '\\', '|', '~', '<', '>', '`', '@', '&'];
  static const _symRow3 = ['.', ',', '?', '!', '\'', '"', '-', '/', ';'];

  static const _symbolVkMap = <String, String>{
    ',': 'VK_COMMA',
    '/': 'VK_SLASH',
    ';': 'VK_SEMICOLON',
    '\'': 'VK_QUOTE',
    '[': 'VK_LBRACKET',
    ']': 'VK_RBRACKET',
    '\\': 'VK_BACKSLASH',
    '-': 'VK_MINUS',
    '=': 'VK_PLUS',
  };

  _KbLayer _layer = _KbLayer.alpha;
  bool _fnMode = false;
  bool _showOpacitySlider = false;
  double _opacity = 0.72;
  Timer? _repeatDelayTimer;
  Timer? _repeatTickTimer;

  InputModel get _input => widget.inputModel;
  bool get _isMacPeer => widget.peerPlatform == kPeerPlatformMacOS;

  @override
  void dispose() {
    _stopRepeat();
    super.dispose();
  }

  void _stopRepeat() {
    _repeatDelayTimer?.cancel();
    _repeatDelayTimer = null;
    _repeatTickTimer?.cancel();
    _repeatTickTimer = null;
  }

  void _startRepeat(VoidCallback action) {
    _stopRepeat();
    action();
    _repeatDelayTimer = Timer(const Duration(milliseconds: 360), () {
      _repeatTickTimer = Timer.periodic(const Duration(milliseconds: 65), (_) {
        if (!mounted) {
          _stopRepeat();
          return;
        }
        action();
      });
    });
  }

  void _clearOneShotModifiers() {
    if (_input.ctrl || _input.alt || _input.shift || _input.command) {
      setState(() {
        _input.ctrl = false;
        _input.alt = false;
        _input.shift = false;
        _input.command = false;
      });
    }
  }

  void _sendVk(String vk, {bool clearModifiers = true}) {
    _input.inputKey(vk);
    if (clearModifiers) {
      _clearOneShotModifiers();
    }
  }

  void _sendAlphaKey(String key) {
    if (key == ',') {
      _sendVk('VK_COMMA');
      return;
    }
    if (key == '.') {
      _input.inputKey('.');
      _clearOneShotModifiers();
      return;
    }
    _sendVk('VK_$key');
  }

  void _sendDigitOrSymbol(String ch) {
    if (ch.length == 1 && ch.codeUnitAt(0) >= 48 && ch.codeUnitAt(0) <= 57) {
      _sendVk('VK_$ch');
      return;
    }
    final vk = _symbolVkMap[ch];
    if (vk != null && (_input.ctrl || _input.alt || _input.command)) {
      _sendVk(vk);
      return;
    }
    _input.inputKey(ch);
    _clearOneShotModifiers();
  }

  void _sendCopyPaste(String vk) {
    final oldCtrl = _input.ctrl;
    final oldCmd = _input.command;
    if (_isMacPeer) {
      _input.command = true;
    } else {
      _input.ctrl = true;
    }
    _input.inputKey(vk);
    _input.ctrl = oldCtrl;
    _input.command = oldCmd;
  }

  Color get _panelBg => Color.fromRGBO(15, 19, 28, _opacity);

  Color get _keyBg =>
      Color.fromRGBO(32, 38, 52, (_opacity + 0.14).clamp(0.45, 0.96));

  Color get _keyBorder => const Color(0x24FFFFFF);

  Widget _buildKey({
    String? label,
    IconData? icon,
    required VoidCallback onTap,
    bool repeatable = false,
    bool active = false,
    bool accent = false,
    int flex = 10,
    double? width,
    double height = 28,
    double fontSize = 12,
  }) {
    final bg = active || accent ? MyTheme.accent.withOpacity(0.92) : _keyBg;
    final border = active || accent ? const Color(0x8860A5FA) : _keyBorder;
    final content = Container(
      width: width,
      height: height,
      alignment: Alignment.center,
      padding: width == null
          ? const EdgeInsets.symmetric(horizontal: 4)
          : EdgeInsets.zero,
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(5),
        border: Border.all(color: border, width: 0.8),
      ),
      child: icon != null
          ? Icon(icon, size: 15, color: Colors.white)
          : Text(
              label ?? '',
              maxLines: 1,
              overflow: TextOverflow.clip,
              style: TextStyle(
                color: Colors.white,
                fontSize: fontSize,
                fontWeight: FontWeight.w500,
              ),
            ),
    );

    final interactive = repeatable
        ? GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapDown: (_) => _startRepeat(onTap),
            onTapUp: (_) => _stopRepeat(),
            onTapCancel: _stopRepeat,
            child: content,
          )
        : Material(
            color: Colors.transparent,
            child: InkWell(
              borderRadius: BorderRadius.circular(5),
              splashColor: Colors.white24,
              highlightColor: Colors.white12,
              onTap: onTap,
              child: content,
            ),
          );

    if (width != null) {
      return interactive;
    }
    return Expanded(flex: flex, child: interactive);
  }

  Widget _buildTopBar() {
    if (_showOpacitySlider) {
      return SizedBox(
        height: 26,
        child: Row(
          children: [
            const Icon(Icons.opacity_rounded, size: 15, color: Colors.white70),
            const SizedBox(width: 6),
            Text(
              '${(_opacity * 100).round()}%',
              style: const TextStyle(
                color: Colors.white,
                fontSize: 11.5,
                fontWeight: FontWeight.w500,
              ),
            ),
            Expanded(
              child: SliderTheme(
                data: SliderTheme.of(context).copyWith(
                  trackHeight: 2.5,
                  thumbShape:
                      const RoundSliderThumbShape(enabledThumbRadius: 6),
                  overlayShape:
                      const RoundSliderOverlayShape(overlayRadius: 12),
                  activeTrackColor: MyTheme.accent,
                  inactiveTrackColor: Colors.white24,
                  thumbColor: Colors.white,
                ),
                child: Slider(
                  value: _opacity,
                  min: 0.35,
                  max: 0.95,
                  onChanged: (v) => setState(() => _opacity = v),
                ),
              ),
            ),
            _buildKey(
              icon: Icons.check_rounded,
              width: 32,
              height: 24,
              accent: true,
              onTap: () => setState(() => _showOpacitySlider = false),
            ),
          ],
        ),
      );
    }

    final topButtons = <Widget>[
      if (_fnMode) ...[
        _buildKey(
          label: 'Fn',
          width: 36,
          height: 24,
          fontSize: 11,
          active: true,
          onTap: () => setState(() => _fnMode = false),
        ),
        for (var i = 1; i <= 12; i++) ...[
          const SizedBox(width: 4),
          _buildKey(
            label: 'F$i',
            width: 36,
            height: 24,
            fontSize: 11,
            onTap: () => _sendVk('VK_F$i'),
          ),
        ],
      ] else ...[
        _buildKey(
          label: 'Esc',
          width: 38,
          height: 24,
          fontSize: 11,
          onTap: () => _sendVk('VK_ESCAPE'),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'Tab',
          width: 38,
          height: 24,
          fontSize: 11,
          onTap: () => _sendVk('VK_TAB'),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'Ctrl',
          width: 40,
          height: 24,
          fontSize: 11,
          active: _input.ctrl,
          onTap: () => setState(() => _input.ctrl = !_input.ctrl),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'Alt',
          width: 36,
          height: 24,
          fontSize: 11,
          active: _input.alt,
          onTap: () => setState(() => _input.alt = !_input.alt),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: _isMacPeer ? 'Cmd' : 'Win',
          width: 42,
          height: 24,
          fontSize: 11,
          active: _input.command,
          onTap: () => setState(() => _input.command = !_input.command),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'Del',
          width: 36,
          height: 24,
          fontSize: 11,
          onTap: () => _sendVk('VK_DELETE'),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'Home',
          width: 44,
          height: 24,
          fontSize: 11,
          onTap: () => _sendVk('VK_HOME'),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'End',
          width: 38,
          height: 24,
          fontSize: 11,
          onTap: () => _sendVk('VK_END'),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'PgUp',
          width: 42,
          height: 24,
          fontSize: 11,
          onTap: () => _sendVk('VK_PRIOR'),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'PgDn',
          width: 42,
          height: 24,
          fontSize: 11,
          onTap: () => _sendVk('VK_NEXT'),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'Ins',
          width: 34,
          height: 24,
          fontSize: 11,
          onTap: () => _sendVk('VK_INSERT'),
        ),
        const SizedBox(width: 4),
        _buildKey(
          label: 'Fn',
          width: 34,
          height: 24,
          fontSize: 11,
          onTap: () => setState(() => _fnMode = true),
        ),
      ],
    ];

    return SizedBox(
      height: 26,
      child: Row(
        children: [
          Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(children: topButtons),
            ),
          ),
          const SizedBox(width: 6),
          _buildKey(
            icon: Icons.opacity_rounded,
            width: 28,
            height: 24,
            onTap: () => setState(() => _showOpacitySlider = true),
          ),
          const SizedBox(width: 4),
          _buildKey(
            label: '中/拼',
            width: 44,
            height: 24,
            fontSize: 11,
            accent: true,
            onTap: widget.onSwitchToSystemIme,
          ),
          const SizedBox(width: 4),
          _buildKey(
            icon: Icons.keyboard_hide_rounded,
            width: 28,
            height: 24,
            onTap: widget.onClose,
          ),
        ],
      ),
    );
  }

  Widget _buildKeyRow(List<Widget> children) {
    final spaced = <Widget>[];
    for (var i = 0; i < children.length; i++) {
      if (i > 0) spaced.add(const SizedBox(width: 3));
      spaced.add(children[i]);
    }
    return Row(children: spaced);
  }

  @override
  Widget build(BuildContext context) {
    final row1Keys = _layer == _KbLayer.alpha
        ? _alphaRow1
        : (_layer == _KbLayer.numeric ? _numRow1 : _symRow1);
    final row2Keys = _layer == _KbLayer.alpha
        ? _alphaRow2
        : (_layer == _KbLayer.numeric ? _numRow2 : _symRow2);
    final row3Keys = _layer == _KbLayer.alpha
        ? _alphaRow3
        : (_layer == _KbLayer.numeric ? _numRow3 : _symRow3);

    void onCharTap(String k) {
      if (_layer == _KbLayer.alpha) {
        _sendAlphaKey(k);
      } else {
        _sendDigitOrSymbol(k);
      }
    }

    String displayAlpha(String k) {
      if (_layer != _KbLayer.alpha) return k;
      return _input.shift ? k.toUpperCase() : k.toLowerCase();
    }

    return Container(
      decoration: BoxDecoration(
        color: _panelBg,
        border: const Border(
          top: BorderSide(color: Color(0x2EFFFFFF), width: 0.8),
        ),
      ),
      padding: const EdgeInsets.fromLTRB(6, 4, 6, 5),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          _buildTopBar(),
          const SizedBox(height: 3),
          _buildKeyRow([
            for (final k in row1Keys)
              _buildKey(label: displayAlpha(k), onTap: () => onCharTap(k)),
            _buildKey(
              icon: Icons.backspace_outlined,
              flex: 15,
              repeatable: true,
              onTap: () => _sendVk('VK_BACK', clearModifiers: false),
            ),
          ]),
          const SizedBox(height: 3),
          _buildKeyRow([
            for (final k in row2Keys)
              _buildKey(label: displayAlpha(k), onTap: () => onCharTap(k)),
            _buildKey(
              label: 'Enter',
              flex: 16,
              accent: true,
              fontSize: 11.5,
              onTap: () => _sendVk('VK_ENTER'),
            ),
          ]),
          const SizedBox(height: 3),
          _buildKeyRow([
            if (_layer == _KbLayer.alpha)
              _buildKey(
                label: 'Shift',
                flex: 15,
                fontSize: 11.5,
                active: _input.shift,
                onTap: () => setState(() => _input.shift = !_input.shift),
              )
            else
              _buildKey(
                label: _layer == _KbLayer.numeric ? '#+=' : '123',
                flex: 15,
                fontSize: 11.5,
                onTap: () => setState(() {
                  _layer = _layer == _KbLayer.numeric
                      ? _KbLayer.symbols
                      : _KbLayer.numeric;
                }),
              ),
            for (final k in row3Keys)
              _buildKey(label: displayAlpha(k), onTap: () => onCharTap(k)),
            _buildKey(
              icon: Icons.keyboard_arrow_up_rounded,
              flex: 11,
              repeatable: true,
              onTap: () => _sendVk('VK_UP', clearModifiers: false),
            ),
          ]),
          const SizedBox(height: 3),
          _buildKeyRow([
            _buildKey(
              label: _layer == _KbLayer.alpha ? '123' : 'ABC',
              flex: 15,
              fontSize: 11.5,
              onTap: () => setState(() {
                _layer = _layer == _KbLayer.alpha
                    ? _KbLayer.numeric
                    : _KbLayer.alpha;
              }),
            ),
            _buildKey(
              label: _isMacPeer ? '⌘C' : 'C+C',
              flex: 12,
              fontSize: 11,
              onTap: () => _sendCopyPaste('VK_C'),
            ),
            _buildKey(
              label: _isMacPeer ? '⌘V' : 'C+V',
              flex: 12,
              fontSize: 11,
              onTap: () => _sendCopyPaste('VK_V'),
            ),
            _buildKey(
              label: 'Space',
              flex: 38,
              fontSize: 11.5,
              onTap: () => _sendVk('VK_SPACE'),
            ),
            _buildKey(
              icon: Icons.keyboard_arrow_left_rounded,
              flex: 11,
              repeatable: true,
              onTap: () => _sendVk('VK_LEFT', clearModifiers: false),
            ),
            _buildKey(
              icon: Icons.keyboard_arrow_down_rounded,
              flex: 11,
              repeatable: true,
              onTap: () => _sendVk('VK_DOWN', clearModifiers: false),
            ),
            _buildKey(
              icon: Icons.keyboard_arrow_right_rounded,
              flex: 11,
              repeatable: true,
              onTap: () => _sendVk('VK_RIGHT', clearModifiers: false),
            ),
          ]),
        ],
      ),
    );
  }
}
