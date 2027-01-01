import 'package:flutter/material.dart';
import 'package:flutter_svg/flutter_svg.dart';

const beaconBlue = Color(0xFF223EF4);

double beaconSidebarWidth(BuildContext context) =>
    (MediaQuery.sizeOf(context).width * .32).clamp(224.0, 340.0);

class BeaconWordmark extends StatelessWidget {
  final String name;
  final double size;

  const BeaconWordmark(this.name, {super.key, this.size = 40});

  @override
  Widget build(BuildContext context) {
    return FittedBox(
      fit: BoxFit.scaleDown,
      alignment: Alignment.centerLeft,
      child: Row(mainAxisSize: MainAxisSize.min, children: [
        SvgPicture.asset('assets/icon.svg', width: size, height: size),
        SizedBox(width: size / 4),
        Text(name,
            style: TextStyle(
                fontSize: size * .56,
                fontWeight: FontWeight.w800,
                letterSpacing: -.6)),
      ]),
    );
  }
}

class BeaconCoast extends StatelessWidget {
  final BoxFit fit;

  const BeaconCoast({super.key, this.fit = BoxFit.contain});

  @override
  Widget build(BuildContext context) {
    return Image.asset('assets/beacon_coast.png',
        fit: fit,
        alignment: Alignment.bottomLeft,
        excludeFromSemantics: true,
        color: beaconBlue);
  }
}

class BeaconIconButton extends StatefulWidget {
  final IconData icon;
  final String tooltip;
  final VoidCallback onPressed;
  final double size;

  const BeaconIconButton({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.onPressed,
    this.size = 16,
  });

  @override
  State<BeaconIconButton> createState() => _BeaconIconButtonState();
}

class _BeaconIconButtonState extends State<BeaconIconButton> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: widget.tooltip,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hover = true),
        onExit: (_) => setState(() => _hover = false),
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.onPressed,
          child: Container(
            width: 28,
            height: 28,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: _hover ? const Color(0xFFEEF2FF) : Colors.transparent,
              borderRadius: BorderRadius.circular(6),
            ),
            child: Icon(
              widget.icon,
              size: widget.size,
              color: _hover ? beaconBlue : const Color(0xFF6B7280),
            ),
          ),
        ),
      ),
    );
  }
}

class BeaconVersionBadge extends StatefulWidget {
  final String label;
  final String tooltip;
  final VoidCallback onTap;

  const BeaconVersionBadge({
    super.key,
    required this.label,
    required this.tooltip,
    required this.onTap,
  });

  @override
  State<BeaconVersionBadge> createState() => _BeaconVersionBadgeState();
}

class _BeaconVersionBadgeState extends State<BeaconVersionBadge> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: widget.tooltip,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hover = true),
        onExit: (_) => setState(() => _hover = false),
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.onTap,
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 4),
            decoration: BoxDecoration(
              color: _hover ? const Color(0xFFEAE7E2) : Colors.transparent,
              borderRadius: BorderRadius.circular(6),
            ),
            child: Text(
              widget.label,
              style: TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w500,
                color: _hover ? beaconBlue : const Color(0xFF525866),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class BeamDeskAboutDialog extends StatelessWidget {
  final String appName;
  final String version;
  final String buildDate;
  final String myId;
  final String fingerprint;
  final String aboutTitle;
  final String description;
  final String buildDateLabel;
  final String myIdLabel;
  final String fingerprintLabel;
  final String copyLabel;
  final String okLabel;
  final VoidCallback onCopy;

  const BeamDeskAboutDialog({
    super.key,
    required this.appName,
    required this.version,
    required this.buildDate,
    required this.myId,
    required this.fingerprint,
    required this.aboutTitle,
    required this.description,
    required this.buildDateLabel,
    required this.myIdLabel,
    required this.fingerprintLabel,
    required this.copyLabel,
    required this.okLabel,
    required this.onCopy,
  });

  Widget _infoRow(String label, String value, {bool bold = false}) {
    return Row(
      children: [
        Text(
          label,
          style: const TextStyle(fontSize: 12, color: Color(0xFF84878F)),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Tooltip(
            message: value,
            child: Text(
              value,
              textAlign: TextAlign.right,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 12,
                fontWeight: bold ? FontWeight.w600 : FontWeight.w400,
                color: bold
                    ? const Color(0xFF111318)
                    : const Color(0xFF4B5563),
              ),
            ),
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    return Dialog(
      backgroundColor: Colors.transparent,
      elevation: 0,
      insetPadding: const EdgeInsets.all(24),
      child: Container(
        width: 440,
        decoration: BoxDecoration(
          color: Colors.white,
          borderRadius: BorderRadius.circular(12),
          boxShadow: const [
            BoxShadow(
              color: Color(0x330F172A),
              blurRadius: 36,
              offset: Offset(0, 14),
            ),
          ],
        ),
        foregroundDecoration: BoxDecoration(
          borderRadius: BorderRadius.circular(12),
          border: Border.all(color: const Color(0xFFE7E4DF)),
        ),
        clipBehavior: Clip.antiAlias,
        child: IntrinsicHeight(
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Container(
                width: 148,
                padding: const EdgeInsets.symmetric(
                    horizontal: 14, vertical: 22),
                decoration: const BoxDecoration(
                  color: Color(0xFFF6F4F2),
                  border: Border(
                    right: BorderSide(color: Color(0xFFE6E3DF)),
                  ),
                ),
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    SvgPicture.asset('assets/icon.svg', width: 42, height: 42),
                    const SizedBox(height: 10),
                    Text(
                      appName,
                      style: const TextStyle(
                        fontSize: 16,
                        fontWeight: FontWeight.w800,
                        letterSpacing: -0.4,
                        color: Color(0xFF111318),
                      ),
                    ),
                    if (version.isNotEmpty) ...[
                      const SizedBox(height: 6),
                      Container(
                        padding: const EdgeInsets.symmetric(
                            horizontal: 9, vertical: 2),
                        decoration: BoxDecoration(
                          color: const Color(0xFFEEF2FF),
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: Text(
                          'v$version',
                          style: const TextStyle(
                            fontSize: 11.5,
                            fontWeight: FontWeight.w600,
                            color: beaconBlue,
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(18, 14, 14, 14),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: Text(
                              aboutTitle,
                              style: const TextStyle(
                                fontSize: 13.5,
                                fontWeight: FontWeight.w600,
                                color: Color(0xFF111318),
                              ),
                            ),
                          ),
                          BeaconIconButton(
                            icon: Icons.close,
                            tooltip: okLabel,
                            size: 15,
                            onPressed: () => Navigator.of(context).pop(),
                          ),
                        ],
                      ),
                      const SizedBox(height: 4),
                      Text(
                        description,
                        style: const TextStyle(
                          fontSize: 12,
                          height: 1.5,
                          color: Color(0xFF667085),
                        ),
                      ),
                      const SizedBox(height: 14),
                      if (buildDate.isNotEmpty) ...[
                        _infoRow(buildDateLabel, buildDate),
                        const SizedBox(height: 6),
                      ],
                      if (myId.isNotEmpty) ...[
                        _infoRow(myIdLabel, myId, bold: true),
                        const SizedBox(height: 6),
                      ],
                      if (fingerprint.isNotEmpty)
                        _infoRow(fingerprintLabel, fingerprint),
                      const Spacer(),
                      const SizedBox(height: 16),
                      Row(
                        mainAxisAlignment: MainAxisAlignment.end,
                        children: [
                          SizedBox(
                            height: 29,
                            child: OutlinedButton(
                              style: OutlinedButton.styleFrom(
                                foregroundColor: const Color(0xFF4B5563),
                                side:
                                    const BorderSide(color: Color(0xFFDCDFE4)),
                                padding:
                                    const EdgeInsets.symmetric(horizontal: 12),
                                shape: RoundedRectangleBorder(
                                    borderRadius: BorderRadius.circular(6)),
                                textStyle: const TextStyle(
                                    fontSize: 12, fontWeight: FontWeight.w500),
                              ),
                              onPressed: onCopy,
                              child: Text(copyLabel),
                            ),
                          ),
                          const SizedBox(width: 8),
                          SizedBox(
                            height: 29,
                            child: ElevatedButton(
                              style: ElevatedButton.styleFrom(
                                backgroundColor: beaconBlue,
                                foregroundColor: Colors.white,
                                elevation: 0,
                                padding:
                                    const EdgeInsets.symmetric(horizontal: 14),
                                shape: RoundedRectangleBorder(
                                    borderRadius: BorderRadius.circular(6)),
                                textStyle: const TextStyle(
                                    fontSize: 12, fontWeight: FontWeight.w500),
                              ),
                              onPressed: () => Navigator.of(context).pop(),
                              child: Text(okLabel),
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class BeaconConnectBar extends StatelessWidget {
  final Widget field;
  final String label;
  final VoidCallback onConnect;
  final Widget? menu;

  const BeaconConnectBar({
    super.key,
    required this.field,
    required this.label,
    required this.onConnect,
    this.menu,
  });

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(builder: (context, constraints) {
      final compact = constraints.maxWidth < 400;
      return IntrinsicHeight(
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Expanded(child: field),
            const SizedBox(width: 10),
            Material(
              color: beaconBlue,
              borderRadius: BorderRadius.circular(7),
              clipBehavior: Clip.antiAlias,
              child: IconTheme(
                data: const IconThemeData(color: Colors.white, size: 20),
                child: IconButtonTheme(
                  data: IconButtonThemeData(
                    style: IconButton.styleFrom(
                      minimumSize: Size.zero,
                      padding: EdgeInsets.zero,
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    ),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (compact)
                        SizedBox(
                          width: 44,
                          child: IconButton(
                            tooltip: label,
                            onPressed: onConnect,
                            icon: const Icon(Icons.arrow_forward),
                          ),
                        )
                      else
                        TextButton(
                          style: TextButton.styleFrom(
                            foregroundColor: Colors.white,
                            minimumSize: const Size(92, 0),
                            padding: const EdgeInsets.symmetric(horizontal: 16),
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          ),
                          onPressed: onConnect,
                          child: ConstrainedBox(
                            constraints: BoxConstraints(
                                maxWidth: constraints.maxWidth * .3),
                            child: Text(label,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(
                                    fontSize: 16,
                                    fontWeight: FontWeight.w600)),
                          ),
                        ),
                      if (menu != null) ...[
                        const VerticalDivider(width: 1, color: Colors.white38),
                        SizedBox(width: 40, child: menu),
                      ],
                    ],
                  ),
                ),
              ),
            ),
          ],
        ),
      );
    });
  }
}
