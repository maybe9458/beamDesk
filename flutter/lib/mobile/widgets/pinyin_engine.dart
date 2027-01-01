import 'package:flutter/services.dart';

class PinyinCandidate {
  final String text;
  final int consumed;

  const PinyinCandidate(this.text, this.consumed);
}

class PinyinEngine {
  final Map<String, String> _charsBySyllable;
  final Map<String, List<String>> _phrasesByPinyin;
  final Map<String, List<String>> _phrasesByInitials;
  final List<String> _sortedSyllables;
  final List<String> _sortedPhraseKeys;

  static Future<PinyinEngine>? _cachedFuture;
  static PinyinEngine? _cachedInstance;

  PinyinEngine._({
    required Map<String, String> charsBySyllable,
    required Map<String, List<String>> phrasesByPinyin,
    required Map<String, List<String>> phrasesByInitials,
    required List<String> sortedSyllables,
    required List<String> sortedPhraseKeys,
  })  : _charsBySyllable = charsBySyllable,
        _phrasesByPinyin = phrasesByPinyin,
        _phrasesByInitials = phrasesByInitials,
        _sortedSyllables = sortedSyllables,
        _sortedPhraseKeys = sortedPhraseKeys;

  static PinyinEngine? get instance => _cachedInstance;

  static Future<PinyinEngine> load() {
    if (_cachedInstance != null) {
      return Future.value(_cachedInstance!);
    }
    return _cachedFuture ??= rootBundle
        .loadString('assets/pinyin_dict.txt')
        .then((raw) {
      final engine = PinyinEngine.parse(raw);
      _cachedInstance = engine;
      return engine;
    });
  }

  factory PinyinEngine.parse(String raw) {
    final charsBySyllable = <String, String>{};
    final phrasesByPinyin = <String, List<String>>{};
    var section = '';

    for (final line in raw.split('\n')) {
      final trimmed = line.trim();
      if (trimmed.isEmpty || trimmed.startsWith('#')) continue;
      if (trimmed == '[chars]') {
        section = 'chars';
        continue;
      }
      if (trimmed == '[phrases]') {
        section = 'phrases';
        continue;
      }
      final spaceIdx = trimmed.indexOf(' ');
      if (spaceIdx <= 0) continue;
      final key = trimmed.substring(0, spaceIdx);
      final value = trimmed.substring(spaceIdx + 1).trim();
      if (value.isEmpty) continue;
      if (section == 'chars') {
        charsBySyllable[key] = value;
      } else if (section == 'phrases') {
        phrasesByPinyin[key] =
            value.split(' ').where((w) => w.isNotEmpty).toList();
      }
    }

    final sortedSyllables = charsBySyllable.keys.toList()..sort();
    final sortedPhraseKeys = phrasesByPinyin.keys.toList()..sort();

    // Build Jianpin (initials) index automatically from segmented phrase keys.
    final phrasesByInitials = <String, List<String>>{};
    for (final entry in phrasesByPinyin.entries) {
      final segs = _segmentRaw(entry.key, charsBySyllable);
      if (segs.length >= 2 && segs.every(charsBySyllable.containsKey)) {
        final initials = segs.map((s) => s[0]).join();
        final bucket = phrasesByInitials.putIfAbsent(initials, () => []);
        for (final word in entry.value) {
          if (bucket.length < 12 && !bucket.contains(word)) {
            bucket.add(word);
          }
        }
      }
    }

    return PinyinEngine._(
      charsBySyllable: charsBySyllable,
      phrasesByPinyin: phrasesByPinyin,
      phrasesByInitials: phrasesByInitials,
      sortedSyllables: sortedSyllables,
      sortedPhraseKeys: sortedPhraseKeys,
    );
  }

  static List<String> _segmentRaw(
      String input, Map<String, String> validSyllables) {
    final segments = <String>[];
    var i = 0;
    while (i < input.length) {
      var matched = 0;
      final maxLen = (input.length - i).clamp(1, 6);
      for (var len = maxLen; len >= 1; len--) {
        final sub = input.substring(i, i + len);
        if (validSyllables.containsKey(sub)) {
          // Avoid splitting e.g. "xian" as "xi"+"an" when "xian" is valid,
          // and avoid consuming a trailing 'n'/'g' that belongs to the next
          // syllable's initial (e.g. "fangan" -> "fang"+"an" vs "fan"+"gan").
          if (len > 1 && i + len < input.length) {
            final rem = input.substring(i + len);
            if (!_canStartSyllable(rem, validSyllables)) {
              continue;
            }
          }
          matched = len;
          break;
        }
      }
      if (matched > 0) {
        segments.add(input.substring(i, i + matched));
        i += matched;
      } else {
        // Keep trailing incomplete prefix as one tail chunk (e.g. "zh", "zho").
        segments.add(input.substring(i));
        break;
      }
    }
    return segments;
  }

  static bool _canStartSyllable(
      String rem, Map<String, String> validSyllables) {
    final maxLen = rem.length.clamp(1, 6);
    for (var len = maxLen; len >= 1; len--) {
      if (validSyllables.containsKey(rem.substring(0, len))) {
        return true;
      }
    }
    // Also allow incomplete valid prefixes at the tail (e.g. "zh", "ch", "sh").
    for (final syl in validSyllables.keys) {
      if (syl.startsWith(rem)) return true;
    }
    return false;
  }

  List<String> segment(String input) {
    final py = _normalizeInput(input);
    if (py.isEmpty) return const [];
    return _segmentRaw(py, _charsBySyllable);
  }

  String formatComposing(String input) {
    final segs = segment(input);
    if (segs.isEmpty) return input;
    return segs.join("'");
  }

  String _normalizeInput(String raw) {
    return raw.toLowerCase().replaceAll(RegExp(r'[^a-z]'), '');
  }

  String? _topCharForPrefix(String prefix) {
    final exact = _charsBySyllable[prefix];
    if (exact != null && exact.isNotEmpty) {
      return exact[0];
    }
    for (final syl in _sortedSyllables) {
      if (syl.startsWith(prefix)) {
        final chars = _charsBySyllable[syl];
        if (chars != null && chars.isNotEmpty) {
          return chars[0];
        }
      }
    }
    return null;
  }

  String? _synthesizeSentence(List<String> segs) {
    if (segs.length < 2) return null;
    final buf = StringBuffer();
    var idx = 0;
    while (idx < segs.length) {
      String? chunk;
      final maxSpan = (segs.length - idx).clamp(1, 4);
      for (var span = maxSpan; span >= 2; span--) {
        final key = segs.sublist(idx, idx + span).join();
        final phrases = _phrasesByPinyin[key];
        if (phrases != null && phrases.isNotEmpty) {
          chunk = phrases.first;
          idx += span;
          break;
        }
      }
      if (chunk == null) {
        final single = _topCharForPrefix(segs[idx]);
        if (single == null) return null;
        chunk = single;
        idx += 1;
      }
      buf.write(chunk);
    }
    return buf.toString();
  }

  List<PinyinCandidate> query(String rawInput, {int limit = 24}) {
    final py = _normalizeInput(rawInput);
    if (py.isEmpty) return const [];

    final results = <PinyinCandidate>[];
    final seen = <String>{};

    void addCandidate(String text, int consumed) {
      if (results.length >= limit || text.isEmpty) return;
      if (seen.add(text)) {
        results.add(PinyinCandidate(text, consumed));
      }
    }

    // 1. Exact phrase matches for full input
    final exactPhrases = _phrasesByPinyin[py];
    if (exactPhrases != null) {
      for (final word in exactPhrases) {
        addCandidate(word, py.length);
      }
    }

    // 2. Exact single-syllable characters
    final exactChars = _charsBySyllable[py];
    if (exactChars != null) {
      for (var i = 0; i < exactChars.length && results.length < limit; i++) {
        addCandidate(exactChars[i], py.length);
      }
    }

    // 3. Multi-syllable segmentation: full sentence + partial phrase prefixes + first syllable
    final segs = _segmentRaw(py, _charsBySyllable);
    if (segs.length >= 2) {
      final synthesized = _synthesizeSentence(segs);
      if (synthesized != null) {
        addCandidate(synthesized, py.length);
      }

      // Partial multi-syllable phrase matches (longest prefix first)
      final maxPrefixSpan = (segs.length - 1).clamp(1, 4);
      for (var span = maxPrefixSpan; span >= 2; span--) {
        final prefixKey = segs.sublist(0, span).join();
        final phrases = _phrasesByPinyin[prefixKey];
        if (phrases != null) {
          for (final word in phrases.take(4)) {
            addCandidate(word, prefixKey.length);
          }
        }
      }
    }

    // 4. Jianpin (initials) matches when typing abbreviations like "nh", "yc", "wj"
    if (py.length >= 2) {
      final initPhrases = _phrasesByInitials[py];
      if (initPhrases != null) {
        for (final word in initPhrases.take(6)) {
          addCandidate(word, py.length);
        }
      }
    }

    // 5. Phrase prefix completion (e.g. "nih" -> "你好", "yuanche" -> "远程")
    if (results.length < limit && py.length >= 2) {
      var addedPrefix = 0;
      for (final key in _sortedPhraseKeys) {
        if (key.length > py.length && key.startsWith(py)) {
          final words = _phrasesByPinyin[key];
          if (words != null) {
            for (final word in words.take(2)) {
              addCandidate(word, py.length);
              addedPrefix++;
              if (addedPrefix >= 6 || results.length >= limit) break;
            }
          }
          if (addedPrefix >= 6 || results.length >= limit) break;
        }
      }
    }

    // 6. First syllable single-character fallback (allows char-by-char picking)
    if (segs.isNotEmpty && results.length < limit) {
      final first = segs.first;
      final firstChars = _charsBySyllable[first];
      if (firstChars != null) {
        for (var i = 0; i < firstChars.length && results.length < limit; i++) {
          addCandidate(firstChars[i], first.length);
        }
      }
    }

    // 7. Single-syllable prefix completion (e.g. "z", "zh", "zho")
    if (results.length < limit && exactChars == null) {
      for (final syl in _sortedSyllables) {
        if (syl.startsWith(py)) {
          final chars = _charsBySyllable[syl];
          if (chars != null) {
            for (var i = 0; i < chars.length && i < 3; i++) {
              addCandidate(chars[i], py.length);
              if (results.length >= limit) break;
            }
          }
          if (results.length >= limit) break;
        }
      }
    }

    return results;
  }
}
