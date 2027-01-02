import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:provider/provider.dart';

const double kMobileLandscapeSideBarWidth = 56.0;

Color qualityDelayColor(int? delayMs) {
  if (delayMs == null) return const Color(0xFF94A3B8);
  if (delayMs <= 40) return const Color(0xFF34D399);
  if (delayMs <= 100) return const Color(0xFFFACC15);
  return const Color(0xFFF87171);
}

class MobileLandscapeRightBar extends StatelessWidget {
  final QualityMonitorModel qualityMonitorModel;
  final bool expanded;
  final VoidCallback onToggleExpanded;
  final Widget? rightClickButton;
  final Widget? annotateButton;
  final Widget? bottomMouseButton;
  final Widget? voiceInputButton;

  const MobileLandscapeRightBar({
    super.key,
    required this.qualityMonitorModel,
    required this.expanded,
    required this.onToggleExpanded,
    this.rightClickButton,
    this.annotateButton,
    this.bottomMouseButton,
    this.voiceInputButton,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      key: const Key('mobile-landscape-right-bar'),
      elevation: 10,
      color: MyTheme.accent,
      child: SizedBox(
        width: kMobileLandscapeSideBarWidth,
        child: LayoutBuilder(
          builder: (context, constraints) {
            final minHeight =
                constraints.maxHeight.isFinite ? constraints.maxHeight : 0.0;
            return SingleChildScrollView(
              child: ConstrainedBox(
                constraints: BoxConstraints(minHeight: minHeight),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [
                    Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        const SizedBox(height: 8),
                        _RightBarQualityTile(
                          qualityMonitorModel: qualityMonitorModel,
                          expanded: expanded,
                          onTap: onToggleExpanded,
                        ),
                        if (rightClickButton != null || annotateButton != null)
                          Padding(
                            padding: const EdgeInsets.symmetric(
                                horizontal: 10, vertical: 8),
                            child: Divider(
                              height: 1,
                              thickness: 1,
                              color: Colors.white.withOpacity(0.24),
                            ),
                          ),
                        if (rightClickButton != null) ...[
                          rightClickButton!,
                          Padding(
                            padding: const EdgeInsets.only(
                                top: 1, left: 4, right: 4),
                            child: FittedBox(
                              fit: BoxFit.scaleDown,
                              child: Text(
                                translate('Right Mouse'),
                                style: TextStyle(
                                  color: Colors.white.withOpacity(0.92),
                                  fontSize: 10,
                                  fontWeight: FontWeight.w600,
                                ),
                                maxLines: 1,
                              ),
                            ),
                          ),
                        ],
                        if (annotateButton != null) ...[
                          if (rightClickButton != null)
                            const SizedBox(height: 8),
                          annotateButton!,
                          Padding(
                            padding: const EdgeInsets.only(
                                top: 1, left: 4, right: 4),
                            child: FittedBox(
                              fit: BoxFit.scaleDown,
                              child: Text(
                                translate('Annotate'),
                                style: TextStyle(
                                  color: Colors.white.withOpacity(0.92),
                                  fontSize: 10,
                                  fontWeight: FontWeight.w600,
                                ),
                                maxLines: 1,
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                    if (bottomMouseButton != null || voiceInputButton != null)
                      Padding(
                        padding: const EdgeInsets.only(top: 8, bottom: 8),
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            if (bottomMouseButton != null) bottomMouseButton!,
                            if (bottomMouseButton != null &&
                                voiceInputButton != null)
                              const SizedBox(height: 6),
                            if (voiceInputButton != null) ...[
                              voiceInputButton!,
                              Padding(
                                padding: const EdgeInsets.only(
                                    top: 1, left: 4, right: 4),
                                child: FittedBox(
                                  fit: BoxFit.scaleDown,
                                  child: Text(
                                    '语音',
                                    style: TextStyle(
                                      color: Colors.white.withOpacity(0.92),
                                      fontSize: 10,
                                      fontWeight: FontWeight.w600,
                                    ),
                                    maxLines: 1,
                                  ),
                                ),
                              ),
                            ],
                          ],
                        ),
                      )
                    else
                      const SizedBox(height: 8),
                  ],
                ),
              ),
            );
          },
        ),
      ),
    );
  }
}

class _RightBarQualityTile extends StatelessWidget {
  final QualityMonitorModel qualityMonitorModel;
  final bool expanded;
  final VoidCallback onTap;

  const _RightBarQualityTile({
    required this.qualityMonitorModel,
    required this.expanded,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return ChangeNotifierProvider.value(
      value: qualityMonitorModel,
      child: Consumer<QualityMonitorModel>(
        builder: (context, qm, _) {
          final delayMs = qm.effectiveDelayMs;
          final delayColor = qualityDelayColor(delayMs);
          final delayText = delayMs != null ? '${delayMs}ms' : '--ms';
          final fpsText = (qm.data.fps != null && qm.data.fps!.isNotEmpty)
              ? '${qm.data.fps}fps'
              : '--fps';
          final cellularBadge = qm.cellularBadgeLabel;

          return Padding(
            padding: const EdgeInsets.symmetric(horizontal: 4),
            child: Material(
              color: Colors.transparent,
              child: InkWell(
                key: const Key('mobile-right-bar-quality-card'),
                borderRadius: BorderRadius.circular(10),
                onTap: onTap,
                child: Container(
                  width: double.infinity,
                  padding:
                      const EdgeInsets.symmetric(horizontal: 4, vertical: 6),
                  decoration: BoxDecoration(
                    color: const Color(0xFF0E163E)
                        .withOpacity(expanded ? 0.82 : 0.62),
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(
                      color: cellularBadge != null
                          ? const Color(0xFFFBBF24)
                          : Colors.white.withOpacity(expanded ? 0.85 : 0.45),
                      width: 1,
                    ),
                  ),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      FittedBox(
                        fit: BoxFit.scaleDown,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Container(
                              width: 6,
                              height: 6,
                              decoration: BoxDecoration(
                                color: delayColor,
                                shape: BoxShape.circle,
                              ),
                            ),
                            const SizedBox(width: 3),
                            Text(
                              delayText,
                              style: const TextStyle(
                                color: Colors.white,
                                fontSize: 11,
                                fontWeight: FontWeight.w700,
                                height: 1.15,
                              ),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(height: 2),
                      FittedBox(
                        fit: BoxFit.scaleDown,
                        child: Text(
                          fpsText,
                          style: const TextStyle(
                            color: Color(0xFFCDDEFF),
                            fontSize: 10,
                            fontWeight: FontWeight.w600,
                            height: 1.15,
                          ),
                        ),
                      ),
                      if (cellularBadge != null) ...[
                        Padding(
                          padding: const EdgeInsets.symmetric(vertical: 4),
                          child: Divider(
                            height: 1,
                            thickness: 1,
                            color: Colors.white.withOpacity(0.24),
                          ),
                        ),
                        Container(
                          padding: const EdgeInsets.symmetric(
                              horizontal: 4, vertical: 1.5),
                          decoration: BoxDecoration(
                            color: const Color(0xFFF59E0B),
                            borderRadius: BorderRadius.circular(5),
                          ),
                          child: FittedBox(
                            fit: BoxFit.scaleDown,
                            child: Text(
                              cellularBadge,
                              style: const TextStyle(
                                color: Color(0xFF140E04),
                                fontSize: 9.5,
                                fontWeight: FontWeight.w800,
                                height: 1.1,
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(height: 3),
                        FittedBox(
                          fit: BoxFit.scaleDown,
                          child: Text(
                            qm.formattedSpeed,
                            style: const TextStyle(
                              color: Color(0xFFFDE08A),
                              fontSize: 9.5,
                              fontWeight: FontWeight.w700,
                              height: 1.15,
                            ),
                          ),
                        ),
                        FittedBox(
                          fit: BoxFit.scaleDown,
                          child: Text(
                            qm.formattedTotalTraffic,
                            style: const TextStyle(
                              color: Color(0xFFFBBF24),
                              fontSize: 9.5,
                              fontWeight: FontWeight.w700,
                              height: 1.15,
                            ),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}

class MobileQualityHudPill extends StatelessWidget {
  final QualityMonitorModel qualityMonitorModel;
  final bool expanded;
  final bool alwaysVisible;
  final VoidCallback onToggleExpanded;

  const MobileQualityHudPill({
    super.key,
    required this.qualityMonitorModel,
    required this.expanded,
    required this.alwaysVisible,
    required this.onToggleExpanded,
  });

  @override
  Widget build(BuildContext context) {
    return ChangeNotifierProvider.value(
      value: qualityMonitorModel,
      child: Consumer<QualityMonitorModel>(
        builder: (context, qm, _) {
          if (!alwaysVisible && !qm.show && !qm.isAnyCellular) {
            return const SizedBox.shrink();
          }
          final delayMs = qm.effectiveDelayMs;
          final delayColor = qualityDelayColor(delayMs);
          final delayText = delayMs != null ? '${delayMs}ms' : '--ms';
          final fpsText = (qm.data.fps != null && qm.data.fps!.isNotEmpty)
              ? '${qm.data.fps}fps'
              : '--fps';
          final cellularBadge = qm.cellularBadgeLabel;

          return Column(
            crossAxisAlignment: CrossAxisAlignment.end,
            mainAxisSize: MainAxisSize.min,
            children: [
              Material(
                color: Colors.transparent,
                child: InkWell(
                  key: const Key('mobile-quality-hud-pill'),
                  borderRadius: BorderRadius.circular(16),
                  onTap: onToggleExpanded,
                  child: Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
                    decoration: BoxDecoration(
                      color: const Color(0xFF0E1118).withOpacity(0.82),
                      borderRadius: BorderRadius.circular(16),
                      border: Border.all(
                        color: cellularBadge != null
                            ? const Color(0xFFF59E0B)
                            : Colors.white.withOpacity(0.32),
                        width: 1,
                      ),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Container(
                          width: 7,
                          height: 7,
                          decoration: BoxDecoration(
                            color: delayColor,
                            shape: BoxShape.circle,
                          ),
                        ),
                        const SizedBox(width: 5),
                        Text(
                          '$delayText · $fpsText',
                          style: const TextStyle(
                            color: Colors.white,
                            fontSize: 12,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        if (cellularBadge != null) ...[
                          Container(
                            width: 1,
                            height: 12,
                            margin: const EdgeInsets.symmetric(horizontal: 7),
                            color: Colors.white.withOpacity(0.28),
                          ),
                          Container(
                            padding: const EdgeInsets.symmetric(
                                horizontal: 5, vertical: 1.5),
                            decoration: BoxDecoration(
                              color: const Color(0xFFF59E0B),
                              borderRadius: BorderRadius.circular(5),
                            ),
                            child: Text(
                              cellularBadge,
                              style: const TextStyle(
                                color: Color(0xFF140E04),
                                fontSize: 10.5,
                                fontWeight: FontWeight.w800,
                              ),
                            ),
                          ),
                          const SizedBox(width: 5),
                          Text(
                            '${qm.formattedSpeed} · ${qm.formattedTotalTraffic}',
                            style: const TextStyle(
                              color: Color(0xFFFDE08A),
                              fontSize: 11.5,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ],
                        const SizedBox(width: 4),
                        Icon(
                          expanded
                              ? Icons.keyboard_arrow_up_rounded
                              : Icons.keyboard_arrow_down_rounded,
                          size: 16,
                          color: Colors.white.withOpacity(0.82),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              if (expanded) ...[
                const SizedBox(height: 6),
                MobileQualityDetailCard(qualityMonitorModel: qm),
              ],
            ],
          );
        },
      ),
    );
  }
}

class MobileQualityDetailCard extends StatelessWidget {
  final QualityMonitorModel qualityMonitorModel;

  const MobileQualityDetailCard({
    super.key,
    required this.qualityMonitorModel,
  });

  Widget _detailRow(String label, String value, {Color? valueColor}) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 2.5),
      child: Row(
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        children: [
          Text(
            label,
            style: const TextStyle(
              color: Color(0xFFB2BCCE),
              fontSize: 12,
            ),
          ),
          const SizedBox(width: 14),
          Flexible(
            child: Text(
              value,
              textAlign: TextAlign.right,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: valueColor ?? Colors.white,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final qm = qualityMonitorModel;
    final delayMs = qm.effectiveDelayMs;
    final banner = qm.cellularBannerText;
    final codec = qm.data.codecFormat ?? '-';
    final chroma = qm.data.chroma ?? '-';
    final linkDesc = qm.networkLinkDescription;

    return Container(
      key: const Key('mobile-quality-detail-card'),
      width: 248,
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: const Color(0xFF0E1118).withOpacity(0.90),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(
          color: banner != null
              ? const Color(0xFFF59E0B).withOpacity(0.85)
              : Colors.white.withOpacity(0.28),
          width: 1,
        ),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (banner != null)
            Container(
              width: double.infinity,
              margin: const EdgeInsets.only(bottom: 7),
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
              decoration: BoxDecoration(
                color: const Color(0xFFF59E0B).withOpacity(0.20),
                borderRadius: BorderRadius.circular(6),
                border: Border.all(
                  color: const Color(0xFFF59E0B).withOpacity(0.65),
                  width: 1,
                ),
              ),
              child: Text(
                banner,
                style: const TextStyle(
                  color: Color(0xFFFDD366),
                  fontSize: 11,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ),
          _detailRow(
            translate('Speed'),
            qm.formattedSpeed,
            valueColor: qm.isAnyCellular ? const Color(0xFFFDE08A) : null,
          ),
          _detailRow(
            '本次已用流量',
            qm.formattedTotalTraffic,
            valueColor: qm.isAnyCellular ? const Color(0xFFFBBF24) : null,
          ),
          _detailRow(
            '延迟 (Delay)',
            delayMs != null ? '$delayMs ms' : '- ms',
            valueColor: qualityDelayColor(delayMs),
          ),
          _detailRow(
            translate('FPS'),
            qm.data.fps != null ? '${qm.data.fps} fps' : '-',
          ),
          _detailRow(
            '目标码率',
            qm.data.targetBitrate != null
                ? '${qm.data.targetBitrate} kbps'
                : '-',
          ),
          _detailRow('编码 / 色度', '$codec · $chroma'),
          if (linkDesc != '-')
            _detailRow(
              '网络链路',
              linkDesc,
              valueColor: const Color(0xFFBAE6FD),
            ),
        ],
      ),
    );
  }
}
