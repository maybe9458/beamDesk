import 'package:flutter/material.dart';

import '../../common.dart';

enum _P2pLogRangePreset {
  all,
  last10Minutes,
  last1Hour,
  today,
  custom,
}

class P2pLogExportSelection {
  final DateTime? since;

  const P2pLogExportSelection({this.since});
}

final _logTimestampRe = RegExp(
    r'^\[(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?\]');

String formatP2pLogDate(DateTime dt) {
  String two(int n) => n.toString().padLeft(2, '0');
  return '${dt.year}-${two(dt.month)}-${two(dt.day)}';
}

String formatP2pLogTime(DateTime dt) {
  String two(int n) => n.toString().padLeft(2, '0');
  return '${two(dt.hour)}:${two(dt.minute)}';
}

String formatP2pLogDateTime(DateTime dt) {
  String two(int n) => n.toString().padLeft(2, '0');
  return '${formatP2pLogDate(dt)} ${two(dt.hour)}:${two(dt.minute)}:${two(dt.second)}';
}

DateTime? _parseLogLineTimestamp(String line) {
  final m = _logTimestampRe.firstMatch(line);
  if (m == null) return null;
  final year = int.tryParse(m.group(1)!);
  final month = int.tryParse(m.group(2)!);
  final day = int.tryParse(m.group(3)!);
  final hour = int.tryParse(m.group(4)!);
  final minute = int.tryParse(m.group(5)!);
  final second = int.tryParse(m.group(6)!);
  final msRaw = m.group(7);
  final ms = msRaw == null ? 0 : int.tryParse(msRaw.padRight(3, '0')) ?? 0;
  if (year == null ||
      month == null ||
      day == null ||
      hour == null ||
      minute == null ||
      second == null) {
    return null;
  }
  return DateTime(year, month, day, hour, minute, second, ms);
}

bool _isSectionHeader(String line) =>
    line.startsWith('--- ') && line.endsWith(' ---');

/// Filters exported NextP2P diagnostic logs to entries at or after [since],
/// preserving report metadata headers, section titles, and status notes.
String filterP2pDiagLog(String content, DateTime? since) {
  if (since == null || content.isEmpty) {
    return content;
  }

  final hasTrailingNewline = content.endsWith('\n');
  final lines = content.split('\n');
  if (hasTrailingNewline && lines.isNotEmpty && lines.last.isEmpty) {
    lines.removeLast();
  }

  final sinceStr = formatP2pLogDateTime(since);
  final out = <String>[];
  var inSection = false;
  var insertedFilterMeta = false;
  var sectionHadTimestamped = false;
  var sectionKeptTimestamped = 0;
  bool? keepingCurrentEntry;
  final sectionLines = <String>[];

  void flushSection() {
    if (!inSection) return;
    if (sectionHadTimestamped && sectionKeptTimestamped == 0) {
      out.add('(no log entries after $sinceStr)');
    } else {
      out.addAll(sectionLines);
    }
    sectionLines.clear();
    sectionHadTimestamped = false;
    sectionKeptTimestamped = 0;
    keepingCurrentEntry = null;
  }

  for (var i = 0; i < lines.length; i++) {
    final line = lines[i];
    if (_isSectionHeader(line)) {
      flushSection();
      if (out.isNotEmpty && out.last.isNotEmpty) {
        out.add('');
      }
      inSection = true;
      out.add(line);
      continue;
    }

    if (!inSection) {
      // Preserve single blank line before section header via flush logic above.
      if (line.isEmpty && i + 1 < lines.length && _isSectionHeader(lines[i + 1])) {
        continue;
      }
      out.add(line);
      if (!insertedFilterMeta && line.startsWith('exported_at:')) {
        out.add('filter_since: $sinceStr');
        insertedFilterMeta = true;
      }
      continue;
    }

    if (line.isEmpty && i + 1 < lines.length && _isSectionHeader(lines[i + 1])) {
      continue;
    }

    final ts = _parseLogLineTimestamp(line);
    if (ts != null) {
      sectionHadTimestamped = true;
      final keep = !ts.isBefore(since);
      keepingCurrentEntry = keep;
      if (keep) {
        sectionKeptTimestamped++;
        sectionLines.add(line);
      }
    } else if (keepingCurrentEntry != null) {
      if (keepingCurrentEntry!) {
        sectionLines.add(line);
      }
    } else {
      sectionLines.add(line);
    }
  }

  flushSection();
  final joined = out.join('\n');
  return hasTrailingNewline ? '$joined\n' : joined;
}

Future<P2pLogExportSelection?> showP2pLogExportOptionsDialog(
    BuildContext context) {
  return showDialog<P2pLogExportSelection>(
    context: context,
    builder: (ctx) => const _P2pLogExportDialog(),
  );
}

class _P2pLogExportDialog extends StatefulWidget {
  const _P2pLogExportDialog();

  @override
  State<_P2pLogExportDialog> createState() => _P2pLogExportDialogState();
}

class _P2pLogExportDialogState extends State<_P2pLogExportDialog> {
  _P2pLogRangePreset _preset = _P2pLogRangePreset.all;
  late DateTime _customDateTime;

  @override
  void initState() {
    super.initState();
    final initial = DateTime.now().subtract(const Duration(minutes: 30));
    _customDateTime = DateTime(
      initial.year,
      initial.month,
      initial.day,
      initial.hour,
      initial.minute,
    );
  }

  DateTime? _resolveSince() {
    final now = DateTime.now();
    switch (_preset) {
      case _P2pLogRangePreset.all:
        return null;
      case _P2pLogRangePreset.last10Minutes:
        return now.subtract(const Duration(minutes: 10));
      case _P2pLogRangePreset.last1Hour:
        return now.subtract(const Duration(hours: 1));
      case _P2pLogRangePreset.today:
        return DateTime(now.year, now.month, now.day);
      case _P2pLogRangePreset.custom:
        return _customDateTime;
    }
  }

  Future<void> _pickDate() async {
    final now = DateTime.now();
    final picked = await showDatePicker(
      context: context,
      initialDate: _customDateTime,
      firstDate: DateTime(2020),
      lastDate: DateTime(now.year + 1, 12, 31),
      builder: (ctx, child) => Theme(
        data: Theme.of(ctx).copyWith(
          colorScheme: Theme.of(ctx).colorScheme.copyWith(
                primary: MyTheme.accent,
              ),
        ),
        child: child ?? const SizedBox.shrink(),
      ),
    );
    if (picked == null || !mounted) return;
    setState(() {
      _preset = _P2pLogRangePreset.custom;
      _customDateTime = DateTime(
        picked.year,
        picked.month,
        picked.day,
        _customDateTime.hour,
        _customDateTime.minute,
      );
    });
  }

  Future<void> _pickTime() async {
    final picked = await showTimePicker(
      context: context,
      initialTime: TimeOfDay.fromDateTime(_customDateTime),
      builder: (ctx, child) => Theme(
        data: Theme.of(ctx).copyWith(
          colorScheme: Theme.of(ctx).colorScheme.copyWith(
                primary: MyTheme.accent,
              ),
        ),
        child: child ?? const SizedBox.shrink(),
      ),
    );
    if (picked == null || !mounted) return;
    setState(() {
      _preset = _P2pLogRangePreset.custom;
      _customDateTime = DateTime(
        _customDateTime.year,
        _customDateTime.month,
        _customDateTime.day,
        picked.hour,
        picked.minute,
      );
    });
  }

  Widget _buildOption(_P2pLogRangePreset value, String label) {
    final selected = _preset == value;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return InkWell(
      borderRadius: BorderRadius.circular(8),
      onTap: () => setState(() => _preset = value),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
        decoration: BoxDecoration(
          color: selected
              ? MyTheme.accent.withOpacity(isDark ? 0.22 : 0.08)
              : Colors.transparent,
          borderRadius: BorderRadius.circular(8),
          border: Border.all(
            color: selected
                ? MyTheme.accent
                : (isDark ? const Color(0xFF333947) : const Color(0xFFE5E7EB)),
          ),
        ),
        child: Row(
          children: [
            Icon(
              selected
                  ? Icons.radio_button_checked_rounded
                  : Icons.radio_button_off_rounded,
              size: 18,
              color: selected ? MyTheme.accent : MyTheme.darkGray,
            ),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                label,
                style: TextStyle(
                  fontSize: 13.5,
                  fontWeight: selected ? FontWeight.w600 : FontWeight.w400,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildPickerChip({
    required IconData icon,
    required String label,
    required VoidCallback onTap,
  }) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Expanded(
      child: InkWell(
        borderRadius: BorderRadius.circular(8),
        onTap: onTap,
        child: Container(
          height: 36,
          padding: const EdgeInsets.symmetric(horizontal: 10),
          decoration: BoxDecoration(
            color: isDark ? const Color(0xFF252A36) : const Color(0xFFF8FAFC),
            borderRadius: BorderRadius.circular(8),
            border: Border.all(
              color: MyTheme.accent.withOpacity(0.55),
            ),
          ),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(icon, size: 15, color: MyTheme.accent),
              const SizedBox(width: 6),
              Flexible(
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    fontSize: 13,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
      title: Text(
        translate('Export P2P log'),
        style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
      ),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 340),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _buildOption(_P2pLogRangePreset.all, translate('All logs')),
              const SizedBox(height: 6),
              _buildOption(_P2pLogRangePreset.last10Minutes,
                  translate('Last 10 minutes')),
              const SizedBox(height: 6),
              _buildOption(
                  _P2pLogRangePreset.last1Hour, translate('Last 1 hour')),
              const SizedBox(height: 6),
              _buildOption(_P2pLogRangePreset.today, translate('Today')),
              const SizedBox(height: 6),
              _buildOption(_P2pLogRangePreset.custom,
                  translate('After date & time')),
              if (_preset == _P2pLogRangePreset.custom) ...[
                const SizedBox(height: 10),
                Text(
                  translate('Start date & time'),
                  style: const TextStyle(fontSize: 12, color: MyTheme.darkGray),
                ),
                const SizedBox(height: 6),
                Row(
                  children: [
                    _buildPickerChip(
                      icon: Icons.calendar_today_outlined,
                      label: formatP2pLogDate(_customDateTime),
                      onTap: _pickDate,
                    ),
                    const SizedBox(width: 8),
                    _buildPickerChip(
                      icon: Icons.access_time_rounded,
                      label: formatP2pLogTime(_customDateTime),
                      onTap: _pickTime,
                    ),
                  ],
                ),
              ],
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(null),
          child: Text(translate('Cancel')),
        ),
        ElevatedButton(
          style: ElevatedButton.styleFrom(
            backgroundColor: MyTheme.accent,
            foregroundColor: Colors.white,
            elevation: 0,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(8),
            ),
          ),
          onPressed: () => Navigator.of(context).pop(
            P2pLogExportSelection(since: _resolveSince()),
          ),
          child: Text(translate('Export')),
        ),
      ],
    );
  }
}
