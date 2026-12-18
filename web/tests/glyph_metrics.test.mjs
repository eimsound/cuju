import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import {
  PROPORTIONAL_ADVANCE_CHARACTERS,
  boldCodepointAdvancePixels,
  heuristicCodepointAdvanceMilli,
  heuristicCodepointAdvancePixels,
  heuristicMonoCodepointAdvancePixels,
  isUniformHeuristicAdvances,
  isWideCodepoint,
  isZeroAdvanceCodepoint,
  isZeroWidthCodepoint,
  regularCodepointAdvancePixels,
  symbolAdvanceMilli,
} from '../src/dom_paint_sink/glyph_metrics.js';

describe('glyph_metrics proportional symbol, emoji, and zero-width alignment', () => {
  it('measures zero-width marks, combining half marks, skin tones, and soft hyphen as 0', () => {
    const zeroWidthCodepoints = [
      0x00ad, // soft hyphen
      0x0301, // combining acute accent
      0x094d, // Devanagari virama (Mn)
      0x200d, // ZWJ
      0xfe0f, // VS16
      0xfe20, // combining ligature left half
      0xfe2f, // combining cyrillic titlo right half
      0x1f3fb, // skin tone light
      0x1f3fd, // skin tone medium
      0x1f3ff, // skin tone dark
    ];
    for (const codepoint of zeroWidthCodepoints) {
      assert.equal(
        symbolAdvanceMilli(codepoint),
        0,
        `expected symbolAdvanceMilli(0x${codepoint.toString(16)}) === 0`
      );
      assert.equal(
        heuristicCodepointAdvancePixels(codepoint, 10),
        0,
        `expected heuristic advance 0 for U+${codepoint.toString(16)}`
      );
    }
    assert.equal(isWideCodepoint(0xfe1f), true);
    assert.equal(isWideCodepoint(0xfe20), false);
    assert.equal(isWideCodepoint(0xfe2f), false);
    assert.equal(isWideCodepoint(0xfe30), true);
  });

  it('measures emoji, extended pictographs, flags, and symbol blocks accurately', () => {
    // Emoji & Extended_Pictographic
    assert.equal(symbolAdvanceMilli(0x1f600), 1245); // 😀
    assert.equal(symbolAdvanceMilli(0x2764), 1245); // ❤ (EMOJI_SYMBOLS bitmap)
    assert.equal(symbolAdvanceMilli(0x231a), 1245); // ⌚ (Extended_Pictographic 0x2300..0x2BFF)
    assert.equal(symbolAdvanceMilli(0x2b50), 1245); // ⭐
    assert.equal(heuristicCodepointAdvancePixels(0x1f600, 10), 10 * (1245 * 0.001));
    assert.equal(heuristicCodepointAdvancePixels(0x2764, 10), 10 * (1245 * 0.001));

    // Regional indicator flag halves
    assert.equal(symbolAdvanceMilli(0x1f1e9), 622);
    assert.equal(heuristicCodepointAdvancePixels(0x1f1e9, 10), 10 * (622 * 0.001));

    // Common symbols, arrows, math, geometric shapes, halfwidth kana, NBSP
    assert.equal(symbolAdvanceMilli(0x00a0), 224);
    assert.equal(symbolAdvanceMilli(0x2212), 555);
    assert.equal(symbolAdvanceMilli(0x2192), 1000);
    assert.equal(symbolAdvanceMilli(0x25a0), 1000);
    assert.equal(symbolAdvanceMilli(0x2713), 900);
    assert.equal(symbolAdvanceMilli(0x2605), 900);
    assert.equal(symbolAdvanceMilli(0xff71), 500);
    assert.equal(symbolAdvanceMilli(0x1f004), 1000);

    // Regular letters stay null so they fall through to font/default advances
    assert.equal(symbolAdvanceMilli(0x00e9), null);
    assert.equal(heuristicCodepointAdvancePixels(0x00e9, 10), 5.5);
  });

  it('keeps symbols, emoji, and zero-width marks out of host regular/bold fallback index 100', () => {
    const hostRegular = Array.from({ length: PROPORTIONAL_ADVANCE_CHARACTERS.length }, () => 610);
    const hostBold = Array.from({ length: PROPORTIONAL_ADVANCE_CHARACTERS.length }, () => 700);

    // With host regularAdvances
    assert.equal(regularCodepointAdvancePixels(0x1f600, 10, hostRegular), 10 * (1245 * 0.001));
    assert.equal(regularCodepointAdvancePixels(0x2713, 10, hostRegular), 10 * (900 * 0.001));
    assert.equal(regularCodepointAdvancePixels(0x1f1e9, 10, hostRegular), 10 * (622 * 0.001));
    assert.equal(regularCodepointAdvancePixels(0x0301, 10, hostRegular), 0);
    assert.equal(regularCodepointAdvancePixels(0x200d, 10, hostRegular), 0);
    assert.equal(regularCodepointAdvancePixels(0x1f3fd, 10, hostRegular), 0);
    assert.equal(regularCodepointAdvancePixels(0xfe20, 10, hostRegular), 0);
    assert.equal(regularCodepointAdvancePixels(0x00ad, 10, hostRegular), 0);
    assert.equal(regularCodepointAdvancePixels(0x00a0, 10, hostRegular), 10 * (224 * 0.001));
    assert.equal(regularCodepointAdvancePixels(0x00e9, 10, hostRegular), 10 * (610 * 0.001));
    assert.equal(regularCodepointAdvancePixels(0x4e2d, 10, hostRegular), 10 * (610 * 0.001));

    // With host boldAdvances
    assert.equal(boldCodepointAdvancePixels(0x1f600, 10, hostBold), 10 * (1245 * 0.001));
    assert.equal(boldCodepointAdvancePixels(0x2713, 10, hostBold), 10 * (900 * 0.001));
    assert.equal(boldCodepointAdvancePixels(0x1f1e9, 10, hostBold), 10 * (622 * 0.001));
    assert.equal(boldCodepointAdvancePixels(0x0301, 10, hostBold), 0);
    assert.equal(boldCodepointAdvancePixels(0xfe20, 10, hostBold), 0);
    assert.equal(boldCodepointAdvancePixels(0x1f3fd, 10, hostBold), 0);
    assert.equal(boldCodepointAdvancePixels(0x00ad, 10, hostBold), 0);
    assert.equal(boldCodepointAdvancePixels(0x00e9, 10, hostBold), 10 * (700 * 0.001));
    assert.equal(boldCodepointAdvancePixels(0x4e2d, 10, hostBold), 10 * (700 * 0.001));

    // Without host boldAdvances (estimated bold: symbols/emoji/marks do not inflate by 43/40)
    assert.equal(boldCodepointAdvancePixels(0x1f600, 10, null), 10 * (1245 * 0.001));
    assert.equal(boldCodepointAdvancePixels(0x2713, 10, null), 10 * (900 * 0.001));
    assert.equal(boldCodepointAdvancePixels(0x0301, 10, null), 0);
    assert.equal(boldCodepointAdvancePixels(0x00e9, 10, null), 10 * (591 * 0.001));

    // isUniformHeuristicAdvances recognizes core advances containing emoji, symbols, and marks
    const sampleText = 'e\u0301 😀 ✓';
    const expectedRegular = Array.from(sampleText, (character) =>
      regularCodepointAdvancePixels(character.codePointAt(0) ?? 0, 14, hostRegular)
    );
    const expectedBold = Array.from(sampleText, (character) =>
      boldCodepointAdvancePixels(character.codePointAt(0) ?? 0, 14, hostBold)
    );
    assert.equal(
      isUniformHeuristicAdvances(sampleText, expectedRegular, 14, false, hostBold, hostRegular),
      true
    );
    assert.equal(
      isUniformHeuristicAdvances(sampleText, expectedBold, 14, true, hostBold, hostRegular),
      true
    );
  });

  it('measures CJK combining marks (U+3099..U+309A, U+302A..U+302F) as 0 across all modes', () => {
    const hostRegular = Array.from({ length: PROPORTIONAL_ADVANCE_CHARACTERS.length }, () => 610);
    const hostBold = Array.from({ length: PROPORTIONAL_ADVANCE_CHARACTERS.length }, () => 700);
    const cjkCombiningMarks = [0x3099, 0x309a, 0x302a, 0x302e, 0x302f];

    for (const codepoint of cjkCombiningMarks) {
      assert.equal(isWideCodepoint(codepoint), false, `U+${codepoint.toString(16)} must not be wide`);
      assert.equal(isZeroAdvanceCodepoint(codepoint), true);
      assert.equal(symbolAdvanceMilli(codepoint), 0);
      assert.equal(heuristicCodepointAdvanceMilli(codepoint), 0);
      assert.equal(heuristicCodepointAdvancePixels(codepoint, 10), 0);
      assert.equal(regularCodepointAdvancePixels(codepoint, 10, hostRegular), 0);
      assert.equal(boldCodepointAdvancePixels(codepoint, 10, hostBold), 0);
      assert.equal(boldCodepointAdvancePixels(codepoint, 10, null), 0);
      assert.equal(heuristicMonoCodepointAdvancePixels(codepoint, 10), 0);
    }

    // Neighbors of excluded CJK combining ranges remain wide
    for (const wideNeighbor of [0x3029, 0x3030, 0x3098, 0x309b, 0x304b]) {
      assert.equal(isWideCodepoint(wideNeighbor), true, `U+${wideNeighbor.toString(16)} should remain wide`);
      assert.equal(heuristicCodepointAdvanceMilli(wideNeighbor), 1000);
    }

    // NFD Japanese "か" + U+3099 measures to a single kana width in all modes
    const nfdKana = '\u304b\u3099';
    const sumWidth = (text, measureCodepoint) =>
      Array.from(text).reduce((total, character) => total + measureCodepoint(character.codePointAt(0) ?? 0), 0);
    assert.equal(sumWidth(nfdKana, (codepoint) => heuristicCodepointAdvancePixels(codepoint, 10)), 10);
    assert.equal(
      sumWidth(nfdKana, (codepoint) => regularCodepointAdvancePixels(codepoint, 10, hostRegular)),
      10 * (610 * 0.001)
    );
    assert.equal(
      sumWidth(nfdKana, (codepoint) => boldCodepointAdvancePixels(codepoint, 10, hostBold)),
      10 * (700 * 0.001)
    );
    assert.equal(sumWidth(nfdKana, (codepoint) => heuristicMonoCodepointAdvancePixels(codepoint, 10)), 12);
  });

  it('measures subdivision flag TAG characters (U+E0000..U+E007F) as 0 across all modes', () => {
    const hostRegular = Array.from({ length: PROPORTIONAL_ADVANCE_CHARACTERS.length }, () => 610);
    const hostBold = Array.from({ length: PROPORTIONAL_ADVANCE_CHARACTERS.length }, () => 700);
    const tagCodepoints = [0xe0000, 0xe0001, 0xe0067, 0xe007f];

    assert.equal(isZeroWidthCodepoint(0xdffff), false);
    assert.equal(isZeroWidthCodepoint(0xe0080), false);
    for (const codepoint of tagCodepoints) {
      assert.equal(isZeroWidthCodepoint(codepoint), true);
      assert.equal(isZeroAdvanceCodepoint(codepoint), true);
      assert.equal(symbolAdvanceMilli(codepoint), 0);
      assert.equal(heuristicCodepointAdvanceMilli(codepoint), 0);
      assert.equal(heuristicCodepointAdvancePixels(codepoint, 10), 0);
      assert.equal(regularCodepointAdvancePixels(codepoint, 10, hostRegular), 0);
      assert.equal(boldCodepointAdvancePixels(codepoint, 10, hostBold), 0);
      assert.equal(boldCodepointAdvancePixels(codepoint, 10, null), 0);
      assert.equal(heuristicMonoCodepointAdvancePixels(codepoint, 10), 0);
    }

    // England, Scotland, and Wales subdivision flags each measure as a single emoji glyph
    const subdivisionFlags = [
      String.fromCodePoint(0x1f3f4, 0xe0067, 0xe0062, 0xe0065, 0xe006e, 0xe0067, 0xe007f),
      String.fromCodePoint(0x1f3f4, 0xe0067, 0xe0062, 0xe0073, 0xe0063, 0xe0074, 0xe007f),
      String.fromCodePoint(0x1f3f4, 0xe0067, 0xe0062, 0xe0077, 0xe006c, 0xe0073, 0xe007f),
    ];
    const expectedEmojiPixels = 10 * (1245 * 0.001);
    const sumWidth = (text, measureCodepoint) =>
      Array.from(text).reduce((total, character) => total + measureCodepoint(character.codePointAt(0) ?? 0), 0);

    for (const flag of subdivisionFlags) {
      assert.equal(
        sumWidth(flag, (codepoint) => heuristicCodepointAdvancePixels(codepoint, 10)),
        expectedEmojiPixels
      );
      assert.equal(
        sumWidth(flag, (codepoint) => regularCodepointAdvancePixels(codepoint, 10, hostRegular)),
        expectedEmojiPixels
      );
      assert.equal(
        sumWidth(flag, (codepoint) => boldCodepointAdvancePixels(codepoint, 10, hostBold)),
        expectedEmojiPixels
      );
      assert.equal(
        sumWidth(flag, (codepoint) => boldCodepointAdvancePixels(codepoint, 10, null)),
        expectedEmojiPixels
      );
      assert.equal(sumWidth(flag, (codepoint) => heuristicMonoCodepointAdvancePixels(codepoint, 10)), 12);
    }
  });

  it('matches Clever combining-mark tables instead of JS \\p{Mn}/\\p{Me} regexes', () => {
    // Codepoints that are Mn/Me in Unicode but intentionally absent from Clever's unicodeIsCombiningMark
    for (const codepoint of [0x09c1, 0x0a01, 0x17b4, 0x1885, 0x11001, 0x1d167]) {
      assert.equal(isZeroAdvanceCodepoint(codepoint), false);
      assert.equal(symbolAdvanceMilli(codepoint), null);
      assert.equal(heuristicCodepointAdvanceMilli(codepoint), 550);
    }
  });
});
