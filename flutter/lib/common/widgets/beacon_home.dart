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
  const BeaconCoast({super.key});

  @override
  Widget build(BuildContext context) {
    return Image.asset('assets/beacon_coast.png',
        fit: BoxFit.contain,
        alignment: Alignment.bottomLeft,
        excludeFromSemantics: true,
        color: beaconBlue);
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
      return Row(children: [
        Expanded(child: field),
        const SizedBox(width: 10),
        Material(
          color: beaconBlue,
          borderRadius: BorderRadius.circular(7),
          clipBehavior: Clip.antiAlias,
          child: IconTheme(
            data: const IconThemeData(color: Colors.white, size: 20),
            child: SizedBox(
              height: 46,
              child: Row(mainAxisSize: MainAxisSize.min, children: [
                if (compact)
                  IconButton(
                    tooltip: label,
                    onPressed: onConnect,
                    icon: const Icon(Icons.arrow_forward),
                  )
                else
                  TextButton(
                    style: TextButton.styleFrom(
                        foregroundColor: Colors.white,
                        minimumSize: const Size(92, 46)),
                    onPressed: onConnect,
                    child: ConstrainedBox(
                      constraints:
                          BoxConstraints(maxWidth: constraints.maxWidth * .3),
                      child: Text(label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                              fontSize: 16, fontWeight: FontWeight.w600)),
                    ),
                  ),
                if (menu != null) ...[
                  const VerticalDivider(width: 1, color: Colors.white38),
                  SizedBox(width: 40, child: menu),
                ],
              ]),
            ),
          ),
        ),
      ]);
    });
  }
}
