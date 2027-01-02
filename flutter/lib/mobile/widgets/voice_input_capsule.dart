import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Floating bottom text capsule for Android IME voice dictation.
/// Opens the user's default system IME (WeChat / Sogou / iFlytek, etc.),
/// lets them review/edit recognized text, and commits it to the remote peer.
/// Uses a single-row pill in landscape and a compact two-row card in portrait.
class MobileVoiceInputCapsule extends StatelessWidget {
  static const double kCompactWidthThreshold = 540;

  final TextEditingController controller;
  final FocusNode focusNode;
  final void Function(String text, {required bool sendEnter}) onSend;
  final VoidCallback onSwitchIme;
  final VoidCallback onClose;
  final VoidCallback? onFocusRequested;

  const MobileVoiceInputCapsule({
    super.key,
    required this.controller,
    required this.focusNode,
    required this.onSend,
    required this.onSwitchIme,
    required this.onClose,
    this.onFocusRequested,
  });

  void _commit({required bool sendEnter}) {
    final text = controller.text;
    if (text.trim().isEmpty) return;
    onSend(text, sendEnter: sendEnter);
    controller.clear();
    focusNode.requestFocus();
  }

  void _reopenIme() {
    onFocusRequested?.call();
    focusNode.requestFocus();
    SystemChannels.textInput.invokeMethod<void>('TextInput.show');
  }

  Widget _buildMicButton() {
    return InkWell(
      key: const Key('voice-capsule-mic-btn'),
      customBorder: const CircleBorder(),
      onTap: _reopenIme,
      child: Container(
        width: 34,
        height: 34,
        decoration: const BoxDecoration(
          color: Color(0xFF2563EB),
          shape: BoxShape.circle,
        ),
        alignment: Alignment.center,
        child: const Icon(
          Icons.mic_rounded,
          size: 19,
          color: Colors.white,
        ),
      ),
    );
  }

  Widget _buildTextField({required int maxLines}) {
    return TextField(
      key: const Key('voice-capsule-text-field'),
      controller: controller,
      focusNode: focusNode,
      autofocus: true,
      minLines: 1,
      maxLines: maxLines,
      style: const TextStyle(
        color: Colors.white,
        fontSize: 14,
        height: 1.25,
      ),
      cursorColor: const Color(0xFF60A5FA),
      textInputAction: TextInputAction.send,
      onEditingComplete: () {},
      onSubmitted: (_) => _commit(sendEnter: true),
      decoration: InputDecoration(
        isDense: true,
        contentPadding: const EdgeInsets.symmetric(horizontal: 4, vertical: 6),
        border: InputBorder.none,
        hintText: '使用输入法语音说话，确认后发送...',
        hintStyle: TextStyle(
          color: Colors.white.withOpacity(0.48),
          fontSize: 13,
        ),
      ),
    );
  }

  Widget _buildCloseButton() {
    return InkWell(
      key: const Key('voice-capsule-close-btn'),
      customBorder: const CircleBorder(),
      onTap: onClose,
      child: Container(
        width: 30,
        height: 30,
        decoration: BoxDecoration(
          color: Colors.white.withOpacity(0.12),
          shape: BoxShape.circle,
        ),
        alignment: Alignment.center,
        child: const Icon(
          Icons.close_rounded,
          size: 16,
          color: Color(0xFFE2E8F0),
        ),
      ),
    );
  }

  Widget _buildClearButton() {
    return _pillButton(
      key: const Key('voice-capsule-clear-btn'),
      label: '清空',
      bg: Colors.white.withOpacity(0.10),
      fg: const Color(0xFFCBD5E1),
      onTap: () {
        controller.clear();
        focusNode.requestFocus();
      },
    );
  }

  Widget _buildSwitchImeButton() {
    return _pillButton(
      key: const Key('voice-capsule-ime-btn'),
      label: '切输入法',
      bg: Colors.white.withOpacity(0.10),
      fg: const Color(0xFFBAE6FD),
      borderColor: const Color(0xFF7DD3FC).withOpacity(0.45),
      onTap: onSwitchIme,
    );
  }

  Widget _buildSendTextButton(bool hasText) {
    return _pillButton(
      key: const Key('voice-capsule-send-text-btn'),
      label: '仅输入',
      bg: Colors.white.withOpacity(hasText ? 0.16 : 0.06),
      fg: hasText ? Colors.white : Colors.white.withOpacity(0.35),
      borderColor: Colors.white.withOpacity(hasText ? 0.45 : 0.14),
      onTap: hasText ? () => _commit(sendEnter: false) : null,
    );
  }

  Widget _buildSendEnterButton(bool hasText) {
    return _pillButton(
      key: const Key('voice-capsule-send-enter-btn'),
      label: '发送并回车',
      bg: hasText
          ? const Color(0xFF2563EB)
          : const Color(0xFF2563EB).withOpacity(0.38),
      fg: hasText ? Colors.white : Colors.white.withOpacity(0.5),
      onTap: hasText ? () => _commit(sendEnter: true) : null,
    );
  }

  Widget _buildSingleRowLayout() {
    return Row(
      children: [
        _buildMicButton(),
        const SizedBox(width: 8),
        Expanded(child: _buildTextField(maxLines: 2)),
        const SizedBox(width: 6),
        ValueListenableBuilder<TextEditingValue>(
          valueListenable: controller,
          builder: (context, value, _) {
            final hasText = value.text.trim().isNotEmpty;
            return Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (hasText) ...[
                  _buildClearButton(),
                  const SizedBox(width: 5),
                ],
                _buildSwitchImeButton(),
                const SizedBox(width: 5),
                _buildSendTextButton(hasText),
                const SizedBox(width: 5),
                _buildSendEnterButton(hasText),
                const SizedBox(width: 5),
                _buildCloseButton(),
              ],
            );
          },
        ),
      ],
    );
  }

  Widget _buildCompactTwoRowLayout() {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Row(
          crossAxisAlignment: CrossAxisAlignment.center,
          children: [
            _buildMicButton(),
            const SizedBox(width: 8),
            Expanded(child: _buildTextField(maxLines: 3)),
            const SizedBox(width: 6),
            _buildCloseButton(),
          ],
        ),
        const SizedBox(height: 6),
        Container(
          height: 1,
          color: Colors.white.withOpacity(0.10),
        ),
        const SizedBox(height: 6),
        ValueListenableBuilder<TextEditingValue>(
          valueListenable: controller,
          builder: (context, value, _) {
            final hasText = value.text.trim().isNotEmpty;
            return LayoutBuilder(
              builder: (context, rowConstraints) {
                return SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: ConstrainedBox(
                    constraints:
                        BoxConstraints(minWidth: rowConstraints.maxWidth),
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            if (hasText) ...[
                              _buildClearButton(),
                              const SizedBox(width: 6),
                            ],
                            _buildSwitchImeButton(),
                          ],
                        ),
                        const SizedBox(width: 8),
                        Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            _buildSendTextButton(hasText),
                            const SizedBox(width: 6),
                            _buildSendEnterButton(hasText),
                          ],
                        ),
                      ],
                    ),
                  ),
                );
              },
            );
          },
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    return Material(
      key: const Key('mobile-voice-input-capsule'),
      color: Colors.transparent,
      child: LayoutBuilder(
        builder: (context, constraints) {
          final isCompact = constraints.maxWidth < kCompactWidthThreshold;
          return ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 780),
            child: Container(
              padding: isCompact
                  ? const EdgeInsets.symmetric(horizontal: 10, vertical: 8)
                  : const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
              decoration: BoxDecoration(
                color: const Color(0xF00F1422),
                borderRadius: BorderRadius.circular(isCompact ? 20 : 26),
                border: Border.all(
                  color: const Color(0xFF3B82F6).withOpacity(0.9),
                  width: 1.5,
                ),
                boxShadow: const [
                  BoxShadow(
                    color: Color(0x66000000),
                    blurRadius: 14,
                    offset: Offset(0, 4),
                  ),
                ],
              ),
              child: isCompact
                  ? _buildCompactTwoRowLayout()
                  : _buildSingleRowLayout(),
            ),
          );
        },
      ),
    );
  }

  Widget _pillButton({
    required Key key,
    required String label,
    required Color bg,
    required Color fg,
    Color? borderColor,
    VoidCallback? onTap,
  }) {
    return InkWell(
      key: key,
      borderRadius: BorderRadius.circular(16),
      onTap: onTap,
      child: Container(
        height: 30,
        padding: const EdgeInsets.symmetric(horizontal: 10),
        decoration: BoxDecoration(
          color: bg,
          borderRadius: BorderRadius.circular(16),
          border: borderColor != null
              ? Border.all(color: borderColor, width: 1)
              : null,
        ),
        alignment: Alignment.center,
        child: Text(
          label,
          style: TextStyle(
            color: fg,
            fontSize: 12,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}
