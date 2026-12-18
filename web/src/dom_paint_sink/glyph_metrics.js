// Text advance heuristics, browser measurement cache, and drift-based glyph span splitting.

/**
 * Splits a `DrawGlyphSpan` into one or more sub-spans whenever cumulative browser
 * text advance drifts from Clever's expected `advances[]` by more than `maxDriftPixels`.
 * @param {string} text
 * @param {readonly number[]} advances
 * @param {number} maxDriftPixels
 * @param {(text: string) => number} measureText
 * @returns {Array<{ offsetX: number, text: string }>}
 */
export function splitGlyphSpanByDrift(text, advances, maxDriftPixels, measureText) {
  if (!text) {
    return [];
  }
  if (!advances || advances.length === 0 || typeof measureText !== 'function' || maxDriftPixels <= 0) {
    return [{ offsetX: 0, text }];
  }

  const characters = Array.from(text);
  const count = Math.min(characters.length, advances.length);
  const segments = [];
  let segmentStart = 0;
  let segmentOriginX = 0;
  let expectedCumulativeX = 0;
  let segmentText = '';

  for (let i = 0; i < characters.length; i++) {
    const character = characters[i];
    const advance = i < count ? advances[i] : 0;
    const candidate = segmentText + character;

    if (segmentText.length > 0 && i < count) {
      const measuredSegmentWidth = measureText(segmentText);
      const expectedSegmentWidth = expectedCumulativeX - segmentOriginX;
      if (Math.abs(measuredSegmentWidth - expectedSegmentWidth) > maxDriftPixels) {
        segments.push({ offsetX: segmentOriginX, text: segmentText });
        segmentStart = i;
        segmentOriginX = expectedCumulativeX;
        segmentText = character;
        expectedCumulativeX += advance;
        continue;
      }
    }
    segmentText = candidate;
    expectedCumulativeX += advance;
  }

  if (segmentText.length > 0 || segmentStart < characters.length) {
    segments.push({ offsetX: segmentOriginX, text: segmentText });
  }
  return segments;
}

// Proportional sans-serif advance widths in 1/1000 em for ASCII 32..126
// (exact mirror of `uiCodepointAdvanceMilli` in `src/core/text/unicode/advance.clvr` and `protocol/schema.toml`).
export const ASCII_ADVANCE_MILLIS = [
  224, 323, 474, 555, 555, 921, 680, 278, 338, 338, 467, 555, 278, 347, 278, 392,
  555, 555, 555, 555, 555, 555, 555, 555, 555, 555, 278, 278, 555, 555, 555, 474,
  946, 608, 657, 638, 688, 589, 552, 689, 728, 293, 535, 646, 543, 812, 723, 742,
  633, 742, 635, 596, 599, 721, 575, 878, 573, 531, 603, 338, 392, 338, 555, 559,
  606, 563, 618, 510, 620, 554, 325, 564, 607, 275, 275, 552, 284, 926, 610, 606,
  620, 620, 388, 468, 377, 607, 521, 802, 498, 521, 475, 338, 270, 338, 555,
];

/** Exact mirror of `uiIsWideCodepoint` in `src/core/text/unicode/advance.clvr`. */
export function isWideCodepoint(codepoint) {
  return (
    (codepoint >= 0x1100 && codepoint <= 0x115f) ||
    (codepoint >= 0x2e80 && codepoint <= 0x3029) ||
    (codepoint >= 0x3030 && codepoint <= 0x3098) ||
    (codepoint >= 0x309b && codepoint <= 0x9fff) ||
    (codepoint >= 0xac00 && codepoint <= 0xd7a3) ||
    (codepoint >= 0xf900 && codepoint <= 0xfaff) ||
    (codepoint >= 0xfe10 && codepoint <= 0xfe1f) ||
    (codepoint >= 0xfe30 && codepoint <= 0xfe6f) ||
    (codepoint >= 0xff01 && codepoint <= 0xff60) ||
    (codepoint >= 0xffe0 && codepoint <= 0xffe6) ||
    (codepoint >= 0x20000 && codepoint <= 0x2ffff)
  );
}

/** Exact mirror of `uiIsZeroWidthCodepoint` in `src/core/text/unicode/advance.clvr`. */
export function isZeroWidthCodepoint(codepoint) {
  return (
    (codepoint >= 0x0300 && codepoint <= 0x036f) ||
    (codepoint >= 0x1ab0 && codepoint <= 0x1aff) ||
    (codepoint >= 0x1dc0 && codepoint <= 0x1dff) ||
    (codepoint >= 0x200b && codepoint <= 0x200f) ||
    (codepoint >= 0x202a && codepoint <= 0x202e) ||
    (codepoint >= 0x2060 && codepoint <= 0x206f) ||
    (codepoint >= 0x20d0 && codepoint <= 0x20ff) ||
    (codepoint >= 0xfe00 && codepoint <= 0xfe0f) ||
    (codepoint >= 0xfe20 && codepoint <= 0xfe2f) ||
    codepoint === 0xfeff ||
    (codepoint >= 0xe0000 && codepoint <= 0xe007f) ||
    (codepoint >= 0xe0100 && codepoint <= 0xe01ef)
  );
}

/** Exact mirror of `unicodeIsCombiningMark` in `src/core/text/unicode/grapheme_data.clvr`. */
export function isCombiningMarkCodepoint(codepoint) {
  return (
    (codepoint >= 0x0300 && codepoint <= 0x036f) ||
    (codepoint >= 0x0483 && codepoint <= 0x0489) ||
    (codepoint >= 0x0591 && codepoint <= 0x05bd) ||
    codepoint === 0x05bf ||
    codepoint === 0x05c1 ||
    codepoint === 0x05c2 ||
    codepoint === 0x05c4 ||
    codepoint === 0x05c5 ||
    codepoint === 0x05c7 ||
    (codepoint >= 0x0610 && codepoint <= 0x061a) ||
    (codepoint >= 0x064b && codepoint <= 0x065f) ||
    codepoint === 0x0670 ||
    (codepoint >= 0x06d6 && codepoint <= 0x06dc) ||
    (codepoint >= 0x06df && codepoint <= 0x06e4) ||
    codepoint === 0x06e7 ||
    codepoint === 0x06e8 ||
    (codepoint >= 0x06ea && codepoint <= 0x06ed) ||
    codepoint === 0x093c ||
    (codepoint >= 0x0941 && codepoint <= 0x0948) ||
    codepoint === 0x094d ||
    codepoint === 0x0e31 ||
    (codepoint >= 0x0e34 && codepoint <= 0x0e3a) ||
    (codepoint >= 0x0e47 && codepoint <= 0x0e4e) ||
    (codepoint >= 0x1ab0 && codepoint <= 0x1aff) ||
    (codepoint >= 0x1dc0 && codepoint <= 0x1dff) ||
    (codepoint >= 0x20d0 && codepoint <= 0x20ff) ||
    (codepoint >= 0x302a && codepoint <= 0x302f) ||
    codepoint === 0x3099 ||
    codepoint === 0x309a ||
    (codepoint >= 0xfe00 && codepoint <= 0xfe0f) ||
    (codepoint >= 0xfe20 && codepoint <= 0xfe2f) ||
    (codepoint >= 0xe0100 && codepoint <= 0xe01ef)
  );
}

/** Exact mirror of `uiIsEmojiWideCodepoint` in `src/core/text/unicode/advance.clvr`. */
export function isEmojiWideCodepoint(codepoint) {
  return codepoint >= 0x1f300 && codepoint <= 0x1faff;
}

/** Exact mirror of `unicodeIsExtendedPictographic` in 0x2300..0x2BFF excluding 0x2600..0x27BF. */
export function isExtendedPictographicLowCodepoint(codepoint) {
  return (
    codepoint === 0x231a ||
    codepoint === 0x231b ||
    codepoint === 0x2328 ||
    codepoint === 0x23cf ||
    (codepoint >= 0x23e9 && codepoint <= 0x23f3) ||
    (codepoint >= 0x23f8 && codepoint <= 0x23fa) ||
    codepoint === 0x24c2 ||
    codepoint === 0x25aa ||
    codepoint === 0x25ab ||
    codepoint === 0x25b6 ||
    codepoint === 0x25c0 ||
    (codepoint >= 0x25fb && codepoint <= 0x25fe) ||
    codepoint === 0x2934 ||
    codepoint === 0x2935 ||
    (codepoint >= 0x2b05 && codepoint <= 0x2b07) ||
    codepoint === 0x2b1b ||
    codepoint === 0x2b1c ||
    codepoint === 0x2b50 ||
    codepoint === 0x2b55
  );
}

// A bit for each of U+2600 .. U+27BF, set where the emoji font draws it.
export const EMOJI_SYMBOLS = [
  0x2132401f, 0x0700c44d, 0x800fff05, 0xc8000169, 0x1afc0000, 0x60030c83, 0x801ac130,
  0x27bf0600, 0x2054bf24, 0x00180102, 0x00b85090, 0x00000018, 0x00e00000, 0x80010002,
];

function isEmojiCodepoint(codepoint) {
  if (codepoint < 0x2300) return false;
  if (codepoint >= 0x2600 && codepoint <= 0x27bf) {
    const bitOffset = codepoint - 0x2600;
    return ((EMOJI_SYMBOLS[bitOffset >> 5] >>> (bitOffset & 31)) & 1) !== 0;
  }
  if (codepoint < 0x2c00) {
    return isExtendedPictographicLowCodepoint(codepoint);
  }
  return isEmojiWideCodepoint(codepoint);
}

/** Exact mirror of `isZeroAdvanceCodepoint` in `src/core/text/unicode/symbol_advance.clvr`. */
export function isZeroAdvanceCodepoint(codepoint) {
  return (
    isZeroWidthCodepoint(codepoint) ||
    isCombiningMarkCodepoint(codepoint) ||
    (codepoint >= 0x1f3fb && codepoint <= 0x1f3ff)
  );
}

/** Exact mirror of `symbolAdvanceMilli` in `src/core/text/unicode/symbol_advance.clvr`. */
export function symbolAdvanceMilli(codepoint) {
  if (codepoint === 0xa0) return 224;
  if (codepoint === 0xad) return 0;
  if (codepoint < 0x300) return null;
  if (isZeroAdvanceCodepoint(codepoint)) return 0;
  if (codepoint >= 0x1f1e6 && codepoint <= 0x1f1ff) return 622;
  if (isEmojiCodepoint(codepoint)) return 1245;
  if (codepoint === 0x2212) return 555;
  if (codepoint >= 0x2190 && codepoint <= 0x22ff) return 1000;
  if (codepoint >= 0x2460 && codepoint <= 0x25ff) return 1000;
  if (codepoint >= 0x2600 && codepoint <= 0x2bff) return 900;
  if (codepoint >= 0xff61 && codepoint <= 0xffdc) return 500;
  if (codepoint >= 0x1f000 && codepoint <= 0x1f2ff) return 1000;
  return null;
}

export function heuristicCodepointAdvanceMilli(codepoint) {
  if (codepoint === 9) return 896;
  if (codepoint < 32) return 0;
  if (codepoint <= 126) return ASCII_ADVANCE_MILLIS[codepoint - 32];
  if (isZeroAdvanceCodepoint(codepoint)) return 0;
  if (codepoint === 0x2014) return 1000;
  if (codepoint === 0x2013) return 500;
  if (codepoint === 0x2022) return 420;
  if (codepoint === 0x2026) return 834;
  if (isWideCodepoint(codepoint)) return 1000;
  return symbolAdvanceMilli(codepoint) ?? 550;
}

export function heuristicCodepointAdvancePixels(codepoint, fontSize) {
  return fontSize * (heuristicCodepointAdvanceMilli(codepoint) * 0.001);
}

/** Exact mirror of `uiMonoCodepointAdvanceMilli` with `monoAdvancesDefault()` (600 / 1200 / 1200). */
export function heuristicMonoCodepointAdvancePixels(codepoint, fontSize) {
  if (codepoint === 9) return fontSize * 2.4;
  if (codepoint < 32 || codepoint === 0x7f || isZeroAdvanceCodepoint(codepoint)) return 0;
  if (isEmojiWideCodepoint(codepoint)) return fontSize * 1.2;
  if (isWideCodepoint(codepoint)) return fontSize * 1.2;
  return fontSize * 0.6;
}

// Code points whose proportional advances the core takes, in the order of its `BOLD_ADVANCE_COUNT`.
export const PROPORTIONAL_ADVANCE_CHARACTERS = [
  ...Array.from({ length: 95 }, (_, index) => String.fromCharCode(32 + index)),
  ...'–—•…中é',
];
export const MAX_ADVANCE_MILLIS = 4000;

function proportionalAdvanceIndex(codepoint) {
  if (codepoint >= 32 && codepoint <= 126) return codepoint - 32;
  if (codepoint === 0x2013) return 95;
  if (codepoint === 0x2014) return 96;
  if (codepoint === 0x2022) return 97;
  if (codepoint === 0x2026) return 98;
  if (isWideCodepoint(codepoint)) return 99;
  return 100;
}

export function regularCodepointAdvancePixels(codepoint, fontSize, regularAdvances) {
  if (regularAdvances && regularAdvances.length === PROPORTIONAL_ADVANCE_CHARACTERS.length) {
    if (codepoint === 9) return fontSize * ((regularAdvances[0] * 4) * 0.001);
    if (codepoint < 32) return 0;
    if (isZeroAdvanceCodepoint(codepoint)) return 0;
    if (!isWideCodepoint(codepoint)) {
      const symbolAdvance = symbolAdvanceMilli(codepoint);
      if (symbolAdvance !== null) return fontSize * (symbolAdvance * 0.001);
    }
    return fontSize * (regularAdvances[proportionalAdvanceIndex(codepoint)] * 0.001);
  }
  return heuristicCodepointAdvancePixels(codepoint, fontSize);
}

export function boldCodepointAdvancePixels(codepoint, fontSize, boldAdvances) {
  if (boldAdvances && boldAdvances.length === PROPORTIONAL_ADVANCE_CHARACTERS.length) {
    if (codepoint === 9) return fontSize * ((boldAdvances[0] * 4) * 0.001);
    if (codepoint < 32) return 0;
    if (isZeroAdvanceCodepoint(codepoint)) return 0;
    if (!isWideCodepoint(codepoint)) {
      const symbolAdvance = symbolAdvanceMilli(codepoint);
      if (symbolAdvance !== null) return fontSize * (symbolAdvance * 0.001);
    }
    return fontSize * (boldAdvances[proportionalAdvanceIndex(codepoint)] * 0.001);
  }
  const regularMilli = heuristicCodepointAdvanceMilli(codepoint);
  const boldMilli =
    isZeroAdvanceCodepoint(codepoint) ||
    isWideCodepoint(codepoint) ||
    symbolAdvanceMilli(codepoint) !== null
      ? regularMilli
      : Math.floor((regularMilli * 43) / 40);
  return fontSize * (boldMilli * 0.001);
}

/** Whether `advances` are the core's own estimates, or the host-reported advances it was told. */
export function isUniformHeuristicAdvances(
  text,
  advances,
  fontSize,
  bold,
  boldAdvances,
  regularAdvances
) {
  if (!advances || advances.length === 0 || fontSize <= 0) {
    return true;
  }
  const tolerance = 0.05;
  let allProportional = true;
  let allMonospace = true;
  let i = 0;
  for (const character of text) {
    if (i >= advances.length) break;
    const codepoint = character.codePointAt(0) ?? 0;
    const expectedProportional = bold
      ? boldCodepointAdvancePixels(codepoint, fontSize, boldAdvances)
      : regularCodepointAdvancePixels(codepoint, fontSize, regularAdvances);
    if (Math.abs(advances[i] - expectedProportional) > tolerance) {
      allProportional = false;
    }
    const expectedMonospace = heuristicMonoCodepointAdvancePixels(codepoint, fontSize);
    if (Math.abs(advances[i] - expectedMonospace) > tolerance) {
      allMonospace = false;
    }
    if (!allProportional && !allMonospace) {
      return false;
    }
    i++;
  }
  return i > 0;
}

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class GlyphMetricsMethods {
  _measureProportionalAdvances(bold) {
    const advanceMillis = PROPORTIONAL_ADVANCE_CHARACTERS.map((character) =>
      Math.round(this._measureTextWidth(character, this._defaultFontFamily, 1000, bold, false))
    );
    const measured =
      (this._customMeasureText || this._measureContext) &&
      advanceMillis.every((advance) => advance > 0 && advance <= MAX_ADVANCE_MILLIS);
    return measured ? advanceMillis : null;
  }

  /**
   * Proportional regular advances of the default font in 1/1000 em, for the `RegularAdvances`
   * input event; `null` where text cannot be measured.
   * @returns {number[] | null}
   */
  regularAdvances() {
    if (this._regularAdvances === undefined) {
      this._regularAdvances = this._measureProportionalAdvances(false);
    }
    return this._regularAdvances;
  }

  /**
   * Proportional bold advances of the default font in 1/1000 em, for the `BoldAdvances` input
   * event; `null` where text cannot be measured.
   * @returns {number[] | null}
   */
  boldAdvances() {
    if (this._boldAdvances === undefined) {
      this._boldAdvances = this._measureProportionalAdvances(true);
    }
    return this._boldAdvances;
  }

  _measureTextWidth(text, fontFamily, fontSize, bold, italic) {
    const key = `${fontFamily}|${fontSize}|${bold ? 1 : 0}|${italic ? 1 : 0}|${text}`;
    const cached = this._metricsCache.get(key);
    if (cached !== undefined) {
      return cached;
    }
    const fontSpecification = `${italic ? 'italic ' : ''}${bold ? '700 ' : '400 '}${fontSize}px ${fontFamily}`;
    let width;
    if (this._customMeasureText) {
      width = this._customMeasureText(text, fontSpecification, fontSize, bold);
    } else {
      width = this._measureTextFallback(text, fontSpecification, fontSize);
    }
    if (this._metricsCache.size > 4096) {
      this._metricsCache.clear();
    }
    this._metricsCache.set(key, width);
    return width;
  }

  _measureTextFallback(text, fontSpecification, fontSize) {
    // In browsers, use a tiny 1x1 offscreen canvas strictly for text metric measurement
    // (never attached to DOM, never full-screen).
    if (!this._measureContext && typeof this._document.createElement === 'function') {
      try {
        const probe = this._document.createElement('canvas');
        if (probe && typeof probe.getContext === 'function') {
          probe.width = 1;
          probe.height = 1;
          this._measureContext = probe.getContext('2d');
        }
      } catch {
        this._measureContext = null;
      }
    }
    if (this._measureContext && typeof this._measureContext.measureText === 'function') {
      this._measureContext.font = fontSpecification;
      return this._measureContext.measureText(text).width;
    }
    // Headless heuristic matching Cuju's core proportional/wide advance estimate
    let width = 0;
    for (const character of text) {
      const codepoint = character.codePointAt(0) ?? 0;
      width += heuristicCodepointAdvancePixels(codepoint, fontSize);
    }
    return width;
  }
}
