import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import fileSystem from 'node:fs';

import * as protocol from '../src/protocol.js';
import * as protocolConstants from '../src/protocol/constants.js';
import { isRtlLocale } from '../src/intl_bridge.js';
import { mapDomKeyToCujuKeyCode } from '../src/web_platform/dom_input.js';
import {
  ASCII_ADVANCE_MILLIS,
  EMOJI_SYMBOLS,
  MAX_ADVANCE_MILLIS,
  PROPORTIONAL_ADVANCE_CHARACTERS,
  boldCodepointAdvancePixels,
  heuristicCodepointAdvanceMilli,
  heuristicCodepointAdvancePixels,
  heuristicMonoCodepointAdvancePixels,
  isCombiningMarkCodepoint,
  isEmojiWideCodepoint,
  isExtendedPictographicLowCodepoint,
  isWideCodepoint,
  isZeroAdvanceCodepoint,
  isZeroWidthCodepoint,
  regularCodepointAdvancePixels,
  symbolAdvanceMilli,
} from '../src/dom_paint_sink/glyph_metrics.js';

const SCHEMA_PATH = new URL('../../protocol/schema.toml', import.meta.url);
const PORTAL_RS_PATH = new URL('../../native/cuju-services/src/portal.rs', import.meta.url);
const DTS_PATH = new URL('../types/cuju-web.d.ts', import.meta.url);
const INTL_BRIDGE_PATH = new URL('../src/intl_bridge.js', import.meta.url);
const DOM_INPUT_PATH = new URL('../src/web_platform/dom_input.js', import.meta.url);
const ADVANCE_CLVR_PATH = new URL('../../src/core/text/unicode/advance.clvr', import.meta.url);
const GRAPHEME_DATA_CLVR_PATH = new URL(
  '../../src/core/text/unicode/grapheme_data.clvr',
  import.meta.url
);
const SYMBOL_ADVANCE_CLVR_PATH = new URL(
  '../../src/core/text/unicode/symbol_advance.clvr',
  import.meta.url
);
const GLYPH_METRICS_JS_PATH = new URL('../src/dom_paint_sink/glyph_metrics.js', import.meta.url);

function bracketBalance(text) {
  let depth = 0;
  let inQuote = false;
  for (let i = 0; i < text.length; i += 1) {
    const character = text[i];
    if (character === '"' && text[i - 1] !== '\\') {
      inQuote = !inQuote;
    } else if (!inQuote) {
      if (character === '[') depth += 1;
      else if (character === ']') depth -= 1;
    }
  }
  return depth;
}

function parseArray(valueSource) {
  const inner = valueSource.slice(1, -1).trim();
  if (!inner) return [];
  if (inner.startsWith('[')) {
    const pairs = [];
    let cursor = inner;
    while (cursor.length > 0) {
      cursor = cursor.replace(/^[,\s]+/, '');
      if (!cursor) break;
      assert.ok(cursor.startsWith('['), `expected nested array in ${valueSource}`);
      const closeIndex = cursor.indexOf(']');
      assert.ok(closeIndex > 0, `unclosed nested array in ${valueSource}`);
      pairs.push(
        cursor
          .slice(1, closeIndex)
          .split(',')
          .map((part) => part.trim())
          .filter(Boolean)
          .map(parseScalar)
      );
      cursor = cursor.slice(closeIndex + 1);
    }
    return pairs;
  }
  return inner
    .split(',')
    .map((part) => part.trim())
    .filter(Boolean)
    .map(parseScalar);
}

/**
 * Minimal zero-dependency parser for `protocol/schema.toml`.
 * Supports `[section]` headers, integer/hex/BigInt scalars, quoted strings, and (nested) arrays.
 */
function parseSchemaToml(source) {
  const sections = {};
  let current = null;
  const lines = source.split(/\r?\n/);

  for (let i = 0; i < lines.length; i += 1) {
    const raw = stripComment(lines[i]).trim();
    if (!raw) continue;

    if (raw.startsWith('[') && raw.endsWith(']')) {
      const name = raw.slice(1, -1).trim();
      sections[name] = sections[name] ?? {};
      current = sections[name];
      continue;
    }

    const equalsIndex = raw.indexOf('=');
    assert.ok(equalsIndex > 0 && current !== null, `malformed schema line ${i + 1}: ${lines[i]}`);
    const key = raw.slice(0, equalsIndex).trim();
    let valueSource = raw.slice(equalsIndex + 1).trim();

    if (valueSource.startsWith('[')) {
      while (bracketBalance(valueSource) > 0 && i + 1 < lines.length) {
        i += 1;
        valueSource += ' ' + stripComment(lines[i]).trim();
      }
      current[key] = parseArray(valueSource);
    } else {
      current[key] = parseScalar(valueSource);
    }
  }
  return sections;
}

function stripComment(line) {
  let inQuote = false;
  for (let i = 0; i < line.length; i += 1) {
    const character = line[i];
    if (character === '"' && line[i - 1] !== '\\') {
      inQuote = !inQuote;
    } else if (character === '#' && !inQuote) {
      return line.slice(0, i);
    }
  }
  return line;
}

function parseScalar(source) {
  if (source.startsWith('"') && source.endsWith('"')) {
    return source.slice(1, -1);
  }
  const clean = source.replaceAll('_', '');
  const bigValue = BigInt(clean);
  if (bigValue <= BigInt(Number.MAX_SAFE_INTEGER)) {
    return Number(bigValue);
  }
  return bigValue;
}

function camelToScreamingSnake(name) {
  return name.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toUpperCase();
}

function assertPrefixedTableParity(schemaTable, prefix, label, options = {}) {
  const { excludePrefix = null, extraAllowed = {}, sourceMap = protocol } = options;
  const expectedNames = new Set();
  for (const [variant, value] of Object.entries(schemaTable)) {
    const constantName = `${prefix}${camelToScreamingSnake(variant)}`;
    expectedNames.add(constantName);
    assert.ok(
      Object.prototype.hasOwnProperty.call(sourceMap, constantName),
      `${label}: missing constant ${constantName}`
    );
    assert.equal(sourceMap[constantName], value, `${label}: ${constantName} differs from schema`);
  }
  for (const [name, value] of Object.entries(extraAllowed)) {
    expectedNames.add(name);
    assert.ok(
      Object.prototype.hasOwnProperty.call(sourceMap, name),
      `${label}: missing constant ${name}`
    );
    assert.equal(sourceMap[name], value, `${label}: ${name} differs from expected value`);
  }

  const actualNames = Object.keys(sourceMap).filter(
    (name) => name.startsWith(prefix) && (!excludePrefix || !name.startsWith(excludePrefix))
  );
  const extra = actualNames.filter((name) => !expectedNames.has(name));
  assert.deepEqual(
    extra,
    [],
    `${label}: unexpected constants not in schema: ${extra.join(', ')}`
  );
}

function assertExactPrefixParity(expectedEntries, prefix, label, sourceMap = protocol) {
  const expectedNames = new Set();
  for (const [constantName, value] of expectedEntries) {
    expectedNames.add(constantName);
    assert.ok(
      Object.prototype.hasOwnProperty.call(sourceMap, constantName),
      `${label}: missing constant ${constantName}`
    );
    assert.equal(sourceMap[constantName], value, `${label}: ${constantName} differs from schema`);
  }
  const actualNames = Object.keys(sourceMap).filter((name) => name.startsWith(prefix));
  const extra = actualNames.filter((name) => !expectedNames.has(name));
  assert.deepEqual(
    extra,
    [],
    `${label}: unexpected constants not in schema: ${extra.join(', ')}`
  );
  return expectedNames;
}

function parseDtsNumericConstants(source) {
  const constants = {};
  for (const line of source.split(/\r?\n/)) {
    const code = line.split('//')[0].trim();
    if (!code.startsWith('export const ')) continue;
    const rest = code.slice('export const '.length);
    const colonIndex = rest.indexOf(':');
    if (colonIndex <= 0) continue;
    const name = rest.slice(0, colonIndex).trim();
    const rawValue = rest.slice(colonIndex + 1).trim().replace(/;$/, '').trim();
    if (/^(0x[0-9a-fA-F_]+|\d[\d_]*)$/.test(rawValue)) {
      constants[name] = parseScalar(rawValue);
    }
  }
  return constants;
}

function parseJsStringSet(source, setName) {
  const needle = `const ${setName} = new Set([`;
  const start = source.indexOf(needle);
  assert.ok(start >= 0, `missing ${needle} in intl_bridge.js`);
  const after = source.slice(start + needle.length);
  const end = after.indexOf(']);');
  assert.ok(end >= 0, `unclosed Set ${setName} in intl_bridge.js`);
  const values = [];
  for (const line of after.slice(0, end).split(/\r?\n/)) {
    const code = line.split('//')[0].trim().replace(/,$/, '').trim();
    if (!code) continue;
    assert.ok(
      (code.startsWith("'") && code.endsWith("'")) || (code.startsWith('"') && code.endsWith('"')),
      `expected string literal in ${setName}, got ${code}`
    );
    values.push(code.slice(1, -1));
  }
  return values;
}

function parseJsLocalNumericConstants(source) {
  const constants = {};
  for (const line of source.split(/\r?\n/)) {
    const code = line.split('//')[0].trim();
    if (!code.startsWith('const ')) continue;
    const rest = code.slice('const '.length);
    const equalsIndex = rest.indexOf('=');
    if (equalsIndex <= 0) continue;
    const name = rest.slice(0, equalsIndex).trim();
    const rawValue = rest.slice(equalsIndex + 1).trim().replace(/;$/, '').trim();
    if (/^(0x[0-9a-fA-F_]+|\d[\d_]*)$/.test(rawValue)) {
      constants[name] = parseScalar(rawValue);
    }
  }
  return constants;
}

function parseCleverIntegerLiteral(raw) {
  const cleaned = raw.trim().replace(/(?:u32|u64|i32|i64|u8)$/i, '').replaceAll('_', '');
  return Number(BigInt(cleaned));
}

function parseCodepointRangeExpression(expressionText, equalityOperator) {
  const ranges = [];
  const pattern =
    equalityOperator === '==='
      ? /codepoint\s*>=\s*(0x[0-9a-fA-F_]+|\d[\d_]*)\s*&&\s*codepoint\s*<=\s*(0x[0-9a-fA-F_]+|\d[\d_]*)|codepoint\s*===\s*(0x[0-9a-fA-F_]+|\d[\d_]*)/g
      : /codepoint\s*>=\s*(0x[0-9a-fA-F_]+u?\d*|\d[\d_]*u?\d*)\s*&&\s*codepoint\s*<=\s*(0x[0-9a-fA-F_]+u?\d*|\d[\d_]*u?\d*)|codepoint\s*==\s*(0x[0-9a-fA-F_]+u?\d*|\d[\d_]*u?\d*)/g;
  for (const match of expressionText.matchAll(pattern)) {
    if (match[1] !== undefined && match[2] !== undefined) {
      ranges.push([parseCleverIntegerLiteral(match[1]), parseCleverIntegerLiteral(match[2])]);
    } else if (match[3] !== undefined) {
      const value = parseCleverIntegerLiteral(match[3]);
      ranges.push([value, value]);
    }
  }
  return ranges;
}

function parseCleverCodepointRanges(source, functionName) {
  const needle = `fun ${functionName}(`;
  const start = source.indexOf(needle);
  assert.ok(start >= 0, `missing ${needle} in Clever source`);
  const lines = source.slice(start).split(/\r?\n/).slice(1);
  const bodyLines = [];
  for (const line of lines) {
    if (line.trim() === '') break;
    const code = line.split('//')[0].trim();
    if (code === '') continue;
    if (code === '}') break;
    bodyLines.push(code);
  }
  return parseCodepointRangeExpression(bodyLines.join('\n'), '==');
}

function parseCleverU32Array(source, constantName) {
  const needle = `const ${constantName}:`;
  const start = source.indexOf(needle);
  assert.ok(start >= 0, `missing ${needle} in Clever source`);
  const after = source.slice(start + needle.length);
  const openBracket = after.indexOf('[');
  const closeBracket = after.indexOf(']', openBracket + 1);
  assert.ok(openBracket >= 0 && closeBracket > openBracket, `malformed array ${constantName}`);
  return after
    .slice(openBracket + 1, closeBracket)
    .split(',')
    .map((part) => part.split('//')[0].trim())
    .filter(Boolean)
    .map(parseCleverIntegerLiteral);
}

function parseCleverExtendedPictographic(source) {
  const needle = 'fun unicodeIsExtendedPictographic(';
  const start = source.indexOf(needle);
  assert.ok(start >= 0, `missing ${needle} in grapheme_data.clvr`);
  const lines = source.slice(start).split(/\r?\n/).slice(1);
  let excludedRange = null;
  const includedRanges = [];
  for (const line of lines) {
    const code = line.split('//')[0].trim();
    if (code === '}') break;
    if (!code) continue;
    const lineRanges = parseCodepointRangeExpression(code, '==');
    if (code.includes('return false')) {
      assert.equal(lineRanges.length, 1, 'expected single skin-tone exclusion range');
      excludedRange = lineRanges[0];
    } else {
      includedRanges.push(...lineRanges);
    }
  }
  assert.ok(excludedRange !== null, 'missing skin-tone exclusion in unicodeIsExtendedPictographic');
  return { excludedRange, includedRanges };
}

function parseCleverSymbolAdvanceSpec(source) {
  const needle = 'fun symbolAdvanceMilli(';
  const start = source.indexOf(needle);
  assert.ok(start >= 0, `missing ${needle} in symbol_advance.clvr`);
  const lines = source.slice(start).split(/\r?\n/).slice(1);
  const ranges = [];
  let emojiAdvance = null;
  let sawZeroAdvance = false;
  for (const line of lines) {
    const code = line.split('//')[0].trim();
    if (code === '}') break;
    if (code.includes('isZeroAdvanceCodepoint(codepoint)') && code.includes('return Some(0u32)')) {
      sawZeroAdvance = true;
      continue;
    }
    if (code.includes('isEmojiCodepoint(codepoint)')) {
      const valueMatch = code.match(/Some\(([^)]+)\)/);
      assert.ok(valueMatch, `missing emoji advance value in ${code}`);
      emojiAdvance = parseCleverIntegerLiteral(valueMatch[1]);
      continue;
    }
    if (!code.startsWith('if (codepoint') || !code.includes('return Some(')) continue;
    const valueMatch = code.match(/Some\(([^)]+)\)/);
    assert.ok(valueMatch, `missing symbol advance value in ${code}`);
    const parsedRanges = parseCodepointRangeExpression(code, '==');
    assert.equal(parsedRanges.length, 1, `expected single codepoint/range in ${code}`);
    ranges.push([parsedRanges[0][0], parsedRanges[0][1], parseCleverIntegerLiteral(valueMatch[1])]);
  }
  assert.ok(sawZeroAdvance, 'symbolAdvanceMilli in symbol_advance.clvr must check isZeroAdvanceCodepoint');
  assert.ok(emojiAdvance !== null, 'symbolAdvanceMilli in symbol_advance.clvr must check isEmojiCodepoint');
  return { ranges, emojiAdvance };
}

function parseCleverSpecialAdvances(source) {
  const needle = 'fun uiCodepointAdvanceMilli(';
  const start = source.indexOf(needle);
  assert.ok(start >= 0, `missing ${needle} in advance.clvr`);
  const lines = source.slice(start).split(/\r?\n/).slice(1);
  const table = new Map();
  for (const line of lines) {
    const code = line.split('//')[0].trim();
    if (code === '}') break;
    const match = code.match(/^if\s*\(\s*codepoint\s*==\s*([^)]+)\)\s*\{\s*return\s+([^}\s]+)\s*\}/);
    if (!match) continue;
    table.set(parseCleverIntegerLiteral(match[1]), parseCleverIntegerLiteral(match[2]));
  }
  return table;
}

function parseCleverAsciiAdvances(source) {
  const table = new Map();
  for (const functionName of ['asciiSymbolAdvanceMilli', 'asciiLetterAdvanceMilli']) {
    const needle = `fun ${functionName}(`;
    const start = source.indexOf(needle);
    assert.ok(start >= 0, `missing ${needle} in advance.clvr`);
    const lines = source.slice(start).split(/\r?\n/).slice(1);
    for (const line of lines) {
      const code = line.split('//')[0].trim();
      if (code === '}') break;
      const match = code.match(/^(\d+u32)\s*->\s*(\d+u32)$/);
      if (!match) continue;
      table.set(parseCleverIntegerLiteral(match[1]), parseCleverIntegerLiteral(match[2]));
    }
  }
  assert.equal(table.size, 95, 'expected 95 ASCII advance entries (32..126)');
  const advances = [];
  for (let codepoint = 32; codepoint <= 126; codepoint += 1) {
    advances.push(table.get(codepoint));
  }
  return advances;
}

function parseJsCodepointRanges(source, functionName) {
  const needle = `function ${functionName}(`;
  const start = source.indexOf(needle);
  assert.ok(start >= 0, `missing ${needle} in glyph_metrics.js`);
  const after = source.slice(start);
  const end = after.indexOf('}');
  assert.ok(end > 0, `unclosed ${needle} in glyph_metrics.js`);
  return parseCodepointRangeExpression(after.slice(0, end), '===');
}

function parseJsSymbolAdvanceSpec(source) {
  const needle = 'function symbolAdvanceMilli(';
  const start = source.indexOf(needle);
  assert.ok(start >= 0, `missing ${needle} in glyph_metrics.js`);
  const after = source.slice(start);
  const end = after.indexOf('}');
  assert.ok(end > 0, `unclosed ${needle} in glyph_metrics.js`);
  const lines = after.slice(0, end).split(/\r?\n/).slice(1);
  const ranges = [];
  let emojiAdvance = null;
  let sawZeroAdvance = false;
  for (const line of lines) {
    const code = line.split('//')[0].trim();
    if (code.includes('isZeroAdvanceCodepoint(codepoint)') && code.includes('return 0;')) {
      sawZeroAdvance = true;
      continue;
    }
    if (code.includes('isEmojiCodepoint(codepoint)')) {
      const valueMatch = code.match(/return\s+([^;\s]+)\s*;/);
      assert.ok(valueMatch, `missing emoji advance return in ${code}`);
      emojiAdvance = parseCleverIntegerLiteral(valueMatch[1]);
      continue;
    }
    if (!code.startsWith('if (codepoint') || code.includes('return null')) continue;
    const valueMatch = code.match(/return\s+([^;\s]+)\s*;/);
    assert.ok(valueMatch, `missing symbol advance return in ${code}`);
    const parsedRanges = parseCodepointRangeExpression(code, '===');
    assert.equal(parsedRanges.length, 1, `expected single codepoint/range in ${code}`);
    ranges.push([parsedRanges[0][0], parsedRanges[0][1], parseCleverIntegerLiteral(valueMatch[1])]);
  }
  assert.ok(sawZeroAdvance, 'symbolAdvanceMilli in glyph_metrics.js must check isZeroAdvanceCodepoint');
  assert.ok(emojiAdvance !== null, 'symbolAdvanceMilli in glyph_metrics.js must check isEmojiCodepoint');
  return { ranges, emojiAdvance };
}

function buildRangeMembershipTable(ranges) {
  const table = new Uint8Array(0x110000);
  for (const [low, high] of ranges) {
    for (let codepoint = low; codepoint <= high; codepoint += 1) {
      table[codepoint] = 1;
    }
  }
  return table;
}

function rangesOverlap(first, second) {
  return first[0] <= second[1] && second[0] <= first[1];
}

function parseRustFileDialogModes(source) {
  const start = source.indexOf('pub const fn from_wire(mode: u32) -> Self');
  assert.ok(start >= 0, 'missing FileDialogMode::from_wire in native/cuju-services/src/portal.rs');
  const end = source.indexOf('\n    }', start);
  assert.ok(end > start, 'unclosed FileDialogMode::from_wire in portal.rs');
  const body = source.slice(start, end);
  const table = {};
  for (const match of body.matchAll(/(\d+)\s*=>\s*Self::([A-Za-z0-9_]+)/g)) {
    table[match[2]] = Number(match[1]);
  }
  assert.ok(Object.keys(table).length > 0, 'failed to parse FileDialogMode arms from portal.rs');
  return table;
}

describe('protocol/schema.toml cross-language JS parity', () => {
  const schema = parseSchemaToml(fileSystem.readFileSync(SCHEMA_PATH, 'utf8'));

  it('matches all wire and CJEF effect header constants', () => {
    const wire = schema.wire;
    assert.equal(protocol.CUJU_PROTOCOL_VERSION, wire.protocol_version);
    assert.equal(protocol.CUJU_SCENE_MAGIC, wire.scene_magic);
    assert.equal(protocol.CUJU_SCENE_VERSION, wire.scene_version);
    assert.equal(protocol.CUJU_NO_NEXT_FRAME, wire.no_next_frame);
    assert.equal(protocol.FRAME_HEADER_BYTES, wire.frame_header_bytes);
    assert.equal(protocol.RECORD_HEADER_BYTES, wire.record_header_bytes);
    assert.equal(protocol.RENDER_MODE_GPU_SCENE, wire.render_mode_gpu_scene);
    assert.equal(protocol.RENDER_MODE_PAINT_SINK, wire.render_mode_paint_sink);
    assert.equal(protocol.RENDER_MODE_MASK, wire.render_mode_mask);
    assert.equal(protocol.RENDER_FLAG_DISABLE_MEMO, wire.render_flag_disable_memo);
    assert.equal(protocol.RENDER_FLAG_DISABLE_PATCH, wire.render_flag_disable_patch);
    assert.equal(protocol.RENDER_FLAG_FORCE_FULL_REBUILD, wire.render_flag_force_full_rebuild);
    assert.equal(protocol.FRAME_FLAG_HAS_CHANGES, wire.frame_flag_has_changes);
    assert.equal(protocol.FRAME_FLAG_FULL_REDRAW, wire.frame_flag_full_redraw);
    assert.equal(protocol.FRAME_FLAG_QUIT_REQUESTED, wire.frame_flag_quit_requested);
    assert.equal(protocol.FRAME_FLAG_HAS_A11Y_DIFF, wire.frame_flag_has_a11y_diff);

    const effectWire = schema.effect_wire;
    assert.equal(protocol.TASK_ID_INVALID, BigInt(effectWire.task_id_invalid));
    assert.equal(protocol.TASK_ID_FIRST, BigInt(effectWire.task_id_first));
    assert.equal(protocol.EFFECT_WIRE_MAGIC, effectWire.magic);
    assert.equal(protocol.EFFECT_WIRE_VERSION, effectWire.version);
    assert.equal(protocol.EFFECT_BATCH_CMD, effectWire.batch_cmd);
    assert.equal(protocol.EFFECT_BATCH_EVENT, effectWire.batch_event);
    assert.equal(protocol.EFFECT_WIRE_HEADER_BYTES, effectWire.header_bytes);
    assert.equal(protocol.EFFECT_MIN_RECORD_BYTES, effectWire.min_record_bytes);
    assert.equal(protocol.EFFECT_MAX_BATCH_ITEMS, effectWire.max_batch_items);

    const notificationWire = schema.notification_wire;
    assert.equal(protocol.NOTIFICATION_WIRE_MAGIC, notificationWire.magic);
    assert.equal(protocol.NOTIFICATION_WIRE_VERSION, notificationWire.version);
    assert.equal(protocol.NOTIFICATION_MAX_ACTIONS, notificationWire.max_actions);
  });

  it('matches all 6 TLV opcode tables and shared wire enums bidirectionally across JS and d.ts', () => {
    const dtsConstants = parseDtsNumericConstants(fileSystem.readFileSync(DTS_PATH, 'utf8'));

    assertPrefixedTableParity(schema['opcodes.input_event'], 'OP_INPUT_', 'InputEvent');
    assertPrefixedTableParity(schema['opcodes.paint_op'], 'OP_PAINT_', 'PaintOp');
    assertPrefixedTableParity(schema['opcodes.platform_cmd'], 'OP_PLAT_', 'PlatformCmd');
    assertPrefixedTableParity(schema['opcodes.a11y_diff'], 'OP_A11Y_', 'A11yDiffOp');
    assertPrefixedTableParity(schema['opcodes.effect_cmd'], 'EFFECT_OP_', 'EffectCmd');
    assertPrefixedTableParity(schema['opcodes.effect_event'], 'EFFECT_EVT_OP_', 'EffectEvent');

    assertPrefixedTableParity(schema['enums.pointer_button'], 'POINTER_BTN_', 'PointerButton');
    assertPrefixedTableParity(
      schema['enums.native_text_event_kind'],
      'NATIVE_TEXT_EVENT_',
      'NativeTextEventKind'
    );
    assertPrefixedTableParity(schema['enums.cursor_shape'], 'CURSOR_', 'CursorShape');
    assertPrefixedTableParity(schema['enums.window_action'], 'WINDOW_ACTION_', 'WindowAction');
    assertPrefixedTableParity(
      schema['enums.window_material'],
      'WINDOW_MATERIAL_',
      'WindowMaterial'
    );
    assertPrefixedTableParity(schema['enums.a11y_role'], 'A11Y_ROLE_', 'A11yRole');
    assertPrefixedTableParity(schema['enums.a11y_flag'], 'A11Y_FLAG_', 'A11yFlag');
    assertPrefixedTableParity(schema['enums.a11y_action'], 'A11Y_ACTION_', 'A11yAction');

    // X10: PathFillRule (`PATH_FILL_RULE_*`) across JS and d.ts
    const pathFillRuleSchema = schema['enums.path_fill_rule'];
    assert.equal(Object.keys(pathFillRuleSchema).length, 2);
    const pathFillRuleEntries = [
      ['PATH_FILL_RULE_NONZERO', pathFillRuleSchema.NonZero],
      ['PATH_FILL_RULE_EVEN_ODD', pathFillRuleSchema.EvenOdd],
    ];
    assertExactPrefixParity(pathFillRuleEntries, 'PATH_FILL_RULE_', 'constants.js PathFillRule');
    assertExactPrefixParity(
      pathFillRuleEntries,
      'PATH_FILL_RULE_',
      'cuju-web.d.ts PathFillRule',
      dtsConstants
    );

    // X11/X13: Popup placement sides/bitfield/flags and native text field flags across JS and d.ts
    assertPrefixedTableParity(schema['enums.popup_side'], 'POPUP_PLACE_', 'constants.js PopupSide');
    assertPrefixedTableParity(schema['enums.popup_side'], 'POPUP_PLACE_', 'cuju-web.d.ts PopupSide', {
      sourceMap: dtsConstants,
    });
    const popupPlacementBits = schema.popup_placement_bits;
    assert.equal(Object.keys(popupPlacementBits).length, 5);
    const popupPlacementEntries = [
      ['POPUP_PLACEMENT_SIDE_MASK', popupPlacementBits.side_mask],
      ['POPUP_PLACEMENT_ALIGN_SHIFT', popupPlacementBits.align_shift],
      ['POPUP_PLACEMENT_ALIGN_MASK', popupPlacementBits.align_mask],
      ['POPUP_PLACEMENT_ADJUSTMENTS_SHIFT', popupPlacementBits.adjustments_shift],
      ['POPUP_PLACEMENT_ADJUSTMENTS_MASK', popupPlacementBits.adjustments_mask],
    ];
    assertExactPrefixParity(
      popupPlacementEntries,
      'POPUP_PLACEMENT_',
      'constants.js PopupPlacementBits'
    );
    assertExactPrefixParity(
      popupPlacementEntries,
      'POPUP_PLACEMENT_',
      'cuju-web.d.ts PopupPlacementBits',
      dtsConstants
    );
    assertPrefixedTableParity(schema['enums.popup_flag'], 'POPUP_FLAG_', 'constants.js PopupFlag');
    assertPrefixedTableParity(schema['enums.popup_flag'], 'POPUP_FLAG_', 'cuju-web.d.ts PopupFlag', {
      sourceMap: dtsConstants,
    });
    assertPrefixedTableParity(
      schema['enums.text_field_flag'],
      'TEXT_FIELD_FLAG_',
      'constants.js TextFieldFlag'
    );
    assertPrefixedTableParity(
      schema['enums.text_field_flag'],
      'TEXT_FIELD_FLAG_',
      'cuju-web.d.ts TextFieldFlag',
      { sourceMap: dtsConstants }
    );

    // X12: RequestImageDecode kind (`IMAGE_DECODE_KIND_*`) across JS and d.ts
    assertPrefixedTableParity(
      schema['enums.image_decode_kind'],
      'IMAGE_DECODE_KIND_',
      'constants.js ImageDecodeKind'
    );
    assertPrefixedTableParity(
      schema['enums.image_decode_kind'],
      'IMAGE_DECODE_KIND_',
      'cuju-web.d.ts ImageDecodeKind',
      { sourceMap: dtsConstants }
    );

    // X16: DrawGlyphSpan flags & font family ids across JS and d.ts
    assertPrefixedTableParity(
      schema['enums.glyph_span_flag'],
      'GLYPH_SPAN_FLAG_',
      'constants.js GlyphSpanFlag'
    );
    assertPrefixedTableParity(
      schema['enums.glyph_span_flag'],
      'GLYPH_SPAN_FLAG_',
      'cuju-web.d.ts GlyphSpanFlag',
      { sourceMap: dtsConstants }
    );
    assertPrefixedTableParity(
      schema['enums.glyph_font_id'],
      'GLYPH_FONT_ID_',
      'constants.js GlyphFontId'
    );
    assertPrefixedTableParity(
      schema['enums.glyph_font_id'],
      'GLYPH_FONT_ID_',
      'cuju-web.d.ts GlyphFontId',
      { sourceMap: dtsConstants }
    );

    // CJNT system notification command, urgency, and event kinds across JS and d.ts
    assertPrefixedTableParity(
      schema['enums.notification_cmd_kind'],
      'NOTIFICATION_CMD_',
      'constants.js NotificationCmdKind'
    );
    assertPrefixedTableParity(
      schema['enums.notification_cmd_kind'],
      'NOTIFICATION_CMD_',
      'cuju-web.d.ts NotificationCmdKind',
      { sourceMap: dtsConstants }
    );
    assertPrefixedTableParity(
      schema['enums.notification_urgency'],
      'NOTIFICATION_URGENCY_',
      'constants.js NotificationUrgency'
    );
    assertPrefixedTableParity(
      schema['enums.notification_urgency'],
      'NOTIFICATION_URGENCY_',
      'cuju-web.d.ts NotificationUrgency',
      { sourceMap: dtsConstants }
    );
    assertPrefixedTableParity(
      schema['enums.notification_event_kind'],
      'NOTIFICATION_EVENT_',
      'constants.js NotificationEventKind'
    );
    assertPrefixedTableParity(
      schema['enums.notification_event_kind'],
      'NOTIFICATION_EVENT_',
      'cuju-web.d.ts NotificationEventKind',
      { sourceMap: dtsConstants }
    );

    // FileDialogMode wire values against canonical Rust FileDialogMode::from_wire in portal.rs
    const fileDialogModes = parseRustFileDialogModes(fileSystem.readFileSync(PORTAL_RS_PATH, 'utf8'));
    assertPrefixedTableParity(
      fileDialogModes,
      'FILE_DIALOG_MODE_',
      'constants.js FileDialogMode'
    );
    assertPrefixedTableParity(
      fileDialogModes,
      'FILE_DIALOG_MODE_',
      'cuju-web.d.ts FileDialogMode',
      { sourceMap: dtsConstants }
    );

    // Exhaustive sweep: every single exported constant in `web/src/protocol/constants.js` must be
    // accounted for by schema-backed parity checks and declared in `web/types/cuju-web.d.ts`.
    const guardedPrefixes = [
      'OP_INPUT_',
      'OP_PAINT_',
      'OP_PLAT_',
      'OP_A11Y_',
      'EFFECT_OP_',
      'EFFECT_EVT_OP_',
      'KEY_',
      'POINTER_BTN_',
      'CURSOR_',
      'POPUP_PLACE_',
      'POPUP_PLACEMENT_',
      'POPUP_FLAG_',
      'WINDOW_ACTION_',
      'WINDOW_MATERIAL_',
      'IMAGE_DECODE_KIND_',
      'FILE_DIALOG_MODE_',
      'NOTIFICATION_CMD_',
      'NOTIFICATION_URGENCY_',
      'NOTIFICATION_EVENT_',
      'TEXT_FIELD_FLAG_',
      'NATIVE_TEXT_EVENT_',
      'PATH_FILL_RULE_',
      'GLYPH_SPAN_FLAG_',
      'GLYPH_FONT_ID_',
      'A11Y_ROLE_',
      'A11Y_FLAG_',
      'A11Y_ACTION_',
    ];
    const guardedExact = new Set([
      'CUJU_PROTOCOL_VERSION',
      'CUJU_SCENE_MAGIC',
      'CUJU_SCENE_VERSION',
      'CUJU_NO_NEXT_FRAME',
      'FRAME_HEADER_BYTES',
      'RECORD_HEADER_BYTES',
      'RENDER_MODE_GPU_SCENE',
      'RENDER_MODE_PAINT_SINK',
      'RENDER_MODE_MASK',
      'RENDER_FLAG_DISABLE_MEMO',
      'RENDER_FLAG_DISABLE_PATCH',
      'RENDER_FLAG_FORCE_FULL_REBUILD',
      'FRAME_FLAG_HAS_CHANGES',
      'FRAME_FLAG_FULL_REDRAW',
      'FRAME_FLAG_QUIT_REQUESTED',
      'FRAME_FLAG_HAS_A11Y_DIFF',
      'TASK_ID_INVALID',
      'TASK_ID_FIRST',
      'EFFECT_WIRE_MAGIC',
      'EFFECT_WIRE_VERSION',
      'EFFECT_BATCH_CMD',
      'EFFECT_BATCH_EVENT',
      'EFFECT_WIRE_HEADER_BYTES',
      'EFFECT_MIN_RECORD_BYTES',
      'EFFECT_MAX_BATCH_ITEMS',
      'NOTIFICATION_WIRE_MAGIC',
      'NOTIFICATION_WIRE_VERSION',
      'NOTIFICATION_MAX_ACTIONS',
    ]);
    const unguarded = Object.keys(protocolConstants).filter(
      (name) => !guardedExact.has(name) && !guardedPrefixes.some((prefix) => name.startsWith(prefix))
    );
    assert.deepEqual(
      unguarded,
      [],
      `web/src/protocol/constants.js has unguarded constants not covered by schema parity: ${unguarded.join(', ')}`
    );

    const dtsSource = fileSystem.readFileSync(DTS_PATH, 'utf8');
    for (const [name, value] of Object.entries(protocolConstants)) {
      if (typeof value === 'bigint') {
        assert.ok(
          dtsSource.includes(`export const ${name}: bigint;`),
          `web/types/cuju-web.d.ts missing bigint declaration for ${name}`
        );
      } else {
        assert.equal(
          dtsConstants[name],
          value,
          `web/types/cuju-web.d.ts ${name} (${dtsConstants[name]}) != constants.js (${value})`
        );
      }
    }
  });

  it('encodes every live JS stream variant with the exact opcode byte in protocol/schema.toml', () => {
    const bounds = [0, 0, 10, 10];
    const color = [1, 1, 1, 1];

    const inputSamples = [
      { type: 'PointerMove', x: 0, y: 0, mods: 0 },
      { type: 'PointerDown', x: 0, y: 0, button: 1, clickCount: 1, mods: 0 },
      { type: 'PointerUp', x: 0, y: 0, button: 1, mods: 0 },
      { type: 'PointerLeave' },
      { type: 'PointerCancel' },
      { type: 'Scroll', x: 0, y: 0, dx: 0, dy: 0, mods: 0 },
      { type: 'KeyDown', keyCode: 65, mods: 0, repeat: false },
      { type: 'KeyUp', keyCode: 65, mods: 0 },
      { type: 'TextInput', text: 'a' },
      { type: 'ImePreedit', cursorStart: 0, cursorEnd: 0, text: '' },
      { type: 'Resize', widthPx: 100, heightPx: 100, scale: 1 },
      { type: 'Focus', focused: true },
      { type: 'Appearance', dark: false, highContrast: false, reducedMotion: false, accentRgba8: 0 },
      { type: 'ClipboardData', text: '' },
      { type: 'NativeTextFieldEvent', fieldId: 1n, kind: 1, selStart: 0, selEnd: 0, text: '' },
      { type: 'Tick', timestampMs: 1n },
      { type: 'A11yAction', nodeId: 1n, action: 1, value: '' },
      { type: 'CloseRequested' },
      { type: 'FileDialogResult', reqId: 1, accepted: false, path: '' },
      { type: 'ImageDecoded', reqId: 1, bitmapId: 1, width: 1, height: 1, ok: true },
      { type: 'FontMetrics', regular: 500, regularWide: 1000, bold: 500, boldWide: 1000, emoji: 1000 },
      { type: 'BoldAdvances', milli: [500] },
      { type: 'RegularAdvances', milli: [500] },
      { type: 'ImeDeleteSurrounding', beforeBytes: 0, afterBytes: 0 },
    ];
    assert.equal(inputSamples.length, Object.keys(schema['opcodes.input_event']).length);
    for (const event of inputSamples) {
      const wire = protocol.encodeInputEvents([event]);
      assert.equal(wire[0], schema['opcodes.input_event'][event.type], `InputEvent.${event.type}`);
    }

    const paintSamples = [
      { type: 'Reset' },
      { type: 'FrameClear', rgba8: 0, scale: 1, widthPx: 1, heightPx: 1 },
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 1, height: 1, testId: '' },
      { type: 'EndNode' },
      { type: 'RetainNode', nodeId: 1n, x: 0, y: 0 },
      { type: 'DropNode', nodeId: 1n },
      { type: 'FillQuad', bounds, background: color, borderColor: color, borderWidths: bounds, radii: bounds },
      { type: 'DrawShadow', bounds, radii: bounds, offset: [0, 0], sigma: 1, spread: 0, color, inset: false },
      { type: 'DrawUnderline', bounds, color, thickness: 1, wavy: false },
      { type: 'PushClip', bounds, radii: bounds },
      { type: 'PopClip' },
      { type: 'PushLayer', opacity: 1, bounds, radii: bounds, blurSigma: 0 },
      { type: 'PopLayer' },
      { type: 'PushTransform', scale: 1, tx: 0, ty: 0, pivotX: 0, pivotY: 0 },
      { type: 'PopTransform' },
      { type: 'DrawGlyphSpan', x: 0, y: 0, fontId: 0, size: 14, colorRgba8: 0, spanFlags: 0, text: '', advances: [] },
      { type: 'DefinePath', pathId: 1, fillRule: 0, viewbox: bounds, svg: '' },
      { type: 'DrawPath', pathId: 1, bounds, isStroke: false, strokeWidth: 1, colorRgba8: 0 },
      { type: 'DrawImage', bitmapId: 1, src: bounds, dst: bounds, radii: bounds, tintRgba8: 0, nearest: false },
      { type: 'ReleaseBitmap', bitmapId: 1 },
      { type: 'PlaceTextField', fieldId: 1n, bounds, fieldFlags: 0, selStart: 0, selEnd: 0, fontSize: 14, textColorRgba8: 0, text: '' },
    ];
    assert.equal(paintSamples.length, Object.keys(schema['opcodes.paint_op']).length);
    for (const operation of paintSamples) {
      const wire = protocol.encodePaintOps([operation]);
      assert.equal(wire[0], schema['opcodes.paint_op'][operation.type], `PaintOp.${operation.type}`);
    }

    const platformSamples = [
      { type: 'SetCursor', shape: 0 },
      { type: 'SetTitle', title: '' },
      { type: 'SetClipboard', text: '' },
      { type: 'RequestClipboard' },
      { type: 'SetImeEnabled', enabled: false, x: 0, y: 0, width: 0, height: 0 },
      { type: 'OpenPopup', popupId: 1n, anchor: bounds, width: 10, height: 10, placement: 0 },
      { type: 'ClosePopup', popupId: 1n },
      { type: 'WindowAction', action: 0, edgeFlags: 0 },
      { type: 'OpenFileDialog', reqId: 1, mode: 0, title: '' },
      { type: 'RequestImageDecode', reqId: 1, kind: 0, widthPx: 0, heightPx: 0, data: new Uint8Array() },
      { type: 'SetWindowMaterial', material: 0, blurRadius: 0 },
      { type: 'SetFontConfig', family: '', monoFamily: '' },
      { type: 'ReleaseBitmap', bitmapId: 1 },
    ];
    assert.equal(platformSamples.length, Object.keys(schema['opcodes.platform_cmd']).length);
    for (const command of platformSamples) {
      const wire = protocol.encodePlatformCmds([command]);
      assert.equal(wire[0], schema['opcodes.platform_cmd'][command.type], `PlatformCmd.${command.type}`);
    }

    const a11ySamples = [
      { type: 'SetRoot', rootId: 1n, focusId: 0n },
      { type: 'UpsertNode', nodeId: 1n, parentId: 0n, role: 0, flags: 0, bounds, children: [], label: '', value: '' },
      { type: 'RemoveNode', nodeId: 1n },
      { type: 'SetFocus', nodeId: 1n },
    ];
    assert.equal(a11ySamples.length, Object.keys(schema['opcodes.a11y_diff']).length);
    for (const operation of a11ySamples) {
      const wire = protocol.encodeA11yDiff([operation]);
      assert.equal(wire[0], schema['opcodes.a11y_diff'][operation.type], `A11yDiffOp.${operation.type}`);
    }

    const effectCommandSamples = [
      { type: 'Delay', taskId: 1n, delayMs: 1n },
      { type: 'HttpRequest', taskId: 1n, method: 'GET', url: 'https://example.invalid', headers: '', body: new Uint8Array() },
      { type: 'ReadFile', taskId: 1n, path: '' },
      { type: 'WriteFile', taskId: 1n, path: '', data: new Uint8Array() },
      { type: 'OpenUrl', taskId: 1n, url: '' },
      { type: 'StorageGet', taskId: 1n, key: '' },
      { type: 'StorageSet', taskId: 1n, key: '', value: new Uint8Array() },
      { type: 'StorageRemove', taskId: 1n, key: '' },
      { type: 'CancelTask', taskId: 1n, targetTaskId: 1n },
      { type: 'OpenWindow', taskId: 1n, windowId: 1n, parentWindowId: 0n, widthPx: 100, heightPx: 100, modal: false, title: '' },
      { type: 'CloseWindow', taskId: 1n, windowId: 1n },
      { type: 'Notification', taskId: 1n, payload: new Uint8Array() },
    ];
    assert.equal(effectCommandSamples.length, Object.keys(schema['opcodes.effect_cmd']).length);
    const effectHeaderBytes = schema.effect_wire.header_bytes;
    for (const command of effectCommandSamples) {
      const wire = protocol.encodeEffectBatch([command]);
      assert.equal(wire[effectHeaderBytes], schema['opcodes.effect_cmd'][command.type], `EffectCmd.${command.type}`);
    }

    const effectEventSamples = [
      { type: 'TimerFired', taskId: 1n },
      { type: 'HttpResponse', taskId: 1n, statusCode: 200, body: new Uint8Array() },
      { type: 'FileData', taskId: 1n, data: new Uint8Array() },
      { type: 'StorageValue', taskId: 1n, found: false, key: '', value: new Uint8Array() },
      { type: 'TaskOk', taskId: 1n },
      { type: 'TaskError', taskId: 1n, errorCode: 1, message: '' },
      { type: 'FilesDropped', taskId: 0n, paths: '' },
      { type: 'UrlNavigated', taskId: 0n, urlPath: '' },
      { type: 'Notification', taskId: 1n, change: 0, interactive: false, actionId: '' },
    ];
    assert.equal(effectEventSamples.length, Object.keys(schema['opcodes.effect_event']).length);
    for (const event of effectEventSamples) {
      const wire = protocol.encodeEffectEventBatch([event]);
      assert.equal(wire[effectHeaderBytes], schema['opcodes.effect_event'][event.type], `EffectEvent.${event.type}`);
    }
  });

  it('matches [font_metrics] across schema, Clever sources, and glyph_metrics.js with zero drift', () => {
    const metrics = schema.font_metrics;
    const advanceClever = fileSystem.readFileSync(ADVANCE_CLVR_PATH, 'utf8');
    const graphemeDataClever = fileSystem.readFileSync(GRAPHEME_DATA_CLVR_PATH, 'utf8');
    const symbolAdvanceClever = fileSystem.readFileSync(SYMBOL_ADVANCE_CLVR_PATH, 'utf8');
    const metricsJsSource = fileSystem.readFileSync(GLYPH_METRICS_JS_PATH, 'utf8');

    assert.equal(
      metricsJsSource.includes('\\p{'),
      false,
      'glyph_metrics.js must not rely on runtime \\p{...} Unicode regexes'
    );

    assert.equal(MAX_ADVANCE_MILLIS, metrics.max_advance_milli);
    assert.equal(PROPORTIONAL_ADVANCE_CHARACTERS.length, metrics.proportional_advance_count);
    assert.deepEqual(ASCII_ADVANCE_MILLIS, metrics.ascii_advance_milli);
    assert.deepEqual(EMOJI_SYMBOLS, metrics.emoji_symbol_bitmap);
    assert.deepEqual(
      PROPORTIONAL_ADVANCE_CHARACTERS.slice(95).map((character) => character.codePointAt(0)),
      metrics.bold_advance_extra_codepoints
    );

    // Clever source tables match protocol/schema.toml SSOT
    assert.deepEqual(parseCleverAsciiAdvances(advanceClever), metrics.ascii_advance_milli);
    assert.deepEqual(parseCleverCodepointRanges(advanceClever, 'uiIsWideCodepoint'), metrics.wide_cjk_ranges);
    assert.deepEqual(parseCleverCodepointRanges(advanceClever, 'uiIsEmojiWideCodepoint'), [
      metrics.emoji_wide_range,
    ]);
    assert.deepEqual(
      parseCleverCodepointRanges(advanceClever, 'uiIsZeroWidthCodepoint'),
      metrics.zero_width_ranges
    );
    assert.deepEqual(
      parseCleverCodepointRanges(graphemeDataClever, 'unicodeIsCombiningMark'),
      metrics.combining_mark_ranges
    );
    const cleverExtendedPictographic = parseCleverExtendedPictographic(graphemeDataClever);
    assert.deepEqual(cleverExtendedPictographic.excludedRange, metrics.skin_tone_modifier_range);
    const [bitmapLow, bitmapHigh] = metrics.emoji_symbol_bitmap_range;
    const cleverExtendedPictographicLow = cleverExtendedPictographic.includedRanges.filter(
      ([low, high]) => low >= 0x2300 && high < 0x2c00 && !(low === bitmapLow && high === bitmapHigh)
    );
    assert.deepEqual(cleverExtendedPictographicLow, metrics.extended_pictographic_low_ranges);
    assert.deepEqual(
      parseCleverU32Array(symbolAdvanceClever, 'EMOJI_SYMBOLS'),
      metrics.emoji_symbol_bitmap
    );
    assert.deepEqual(parseCleverCodepointRanges(symbolAdvanceClever, 'isZeroAdvanceCodepoint'), [
      metrics.skin_tone_modifier_range,
    ]);
    assert.deepEqual(parseCleverCodepointRanges(symbolAdvanceClever, 'isEmojiCodepoint'), [
      metrics.emoji_symbol_bitmap_range,
    ]);
    const cleverSymbolSpec = parseCleverSymbolAdvanceSpec(symbolAdvanceClever);
    assert.deepEqual(cleverSymbolSpec.ranges, metrics.symbol_advance_ranges);
    assert.equal(cleverSymbolSpec.emojiAdvance, metrics.emoji_advance_milli);

    const cleverSpecialAdvances = parseCleverSpecialAdvances(advanceClever);
    assert.equal(cleverSpecialAdvances.size, metrics.special_advance_milli.length);
    for (const [codepoint, advanceMilli] of metrics.special_advance_milli) {
      assert.equal(cleverSpecialAdvances.get(codepoint), advanceMilli);
    }

    // JS source tables match protocol/schema.toml SSOT
    assert.deepEqual(parseJsCodepointRanges(metricsJsSource, 'isWideCodepoint'), metrics.wide_cjk_ranges);
    assert.deepEqual(parseJsCodepointRanges(metricsJsSource, 'isEmojiWideCodepoint'), [
      metrics.emoji_wide_range,
    ]);
    assert.deepEqual(
      parseJsCodepointRanges(metricsJsSource, 'isZeroWidthCodepoint'),
      metrics.zero_width_ranges
    );
    assert.deepEqual(
      parseJsCodepointRanges(metricsJsSource, 'isCombiningMarkCodepoint'),
      metrics.combining_mark_ranges
    );
    assert.deepEqual(
      parseJsCodepointRanges(metricsJsSource, 'isExtendedPictographicLowCodepoint'),
      metrics.extended_pictographic_low_ranges
    );
    assert.deepEqual(parseJsCodepointRanges(metricsJsSource, 'isZeroAdvanceCodepoint'), [
      metrics.skin_tone_modifier_range,
    ]);
    assert.deepEqual(parseJsCodepointRanges(metricsJsSource, 'isEmojiCodepoint'), [
      metrics.emoji_symbol_bitmap_range,
    ]);
    const jsSymbolSpec = parseJsSymbolAdvanceSpec(metricsJsSource);
    assert.deepEqual(jsSymbolSpec.ranges, metrics.symbol_advance_ranges);
    assert.equal(jsSymbolSpec.emojiAdvance, metrics.emoji_advance_milli);

    // Structural disjointness: wide_cjk_ranges must not overlap zero-width, combining marks, skin tones, emoji, or symbol ranges
    for (const wideRange of metrics.wide_cjk_ranges) {
      assert.equal(rangesOverlap(wideRange, metrics.skin_tone_modifier_range), false);
      assert.equal(rangesOverlap(wideRange, metrics.emoji_wide_range), false);
      for (const zeroRange of metrics.zero_width_ranges) {
        assert.equal(rangesOverlap(wideRange, zeroRange), false);
      }
      for (const markRange of metrics.combining_mark_ranges) {
        assert.equal(rangesOverlap(wideRange, markRange), false);
      }
      for (const [symbolLow, symbolHigh] of metrics.symbol_advance_ranges) {
        assert.equal(rangesOverlap(wideRange, [symbolLow, symbolHigh]), false);
      }
    }

    // Every CJK wide range boundary matches advance.clvr SSOT (and non-wide neighbors stay false)
    for (const [low, high] of metrics.wide_cjk_ranges) {
      assert.equal(isWideCodepoint(low), true, `expected wide at 0x${low.toString(16)}`);
      assert.equal(isWideCodepoint(high), true, `expected wide at 0x${high.toString(16)}`);
      assert.equal(isWideCodepoint(low - 1), false, `expected narrow before 0x${low.toString(16)}`);
      assert.equal(isWideCodepoint(high + 1), false, `expected narrow after 0x${high.toString(16)}`);
    }
    // Regression checks for excluded combining mark ranges inside CJK blocks
    for (const nonWide of [0x302a, 0x302f, 0x3099, 0x309a, 0xa000, 0xfe20, 0xfe2f, 0xff00]) {
      assert.equal(isWideCodepoint(nonWide), false, `expected narrow for U+${nonWide.toString(16)}`);
    }
    assert.equal(isWideCodepoint(0x2ffff), true);

    // Emoji wide range applies to monospace (1.2em) and proportional emoji advance (1.245em)
    const [emojiLow, emojiHigh] = metrics.emoji_wide_range;
    assert.equal(isEmojiWideCodepoint(emojiLow), true);
    assert.equal(isEmojiWideCodepoint(emojiHigh), true);
    assert.equal(isEmojiWideCodepoint(emojiLow - 1), false);
    assert.equal(isEmojiWideCodepoint(emojiHigh + 1), false);
    assert.equal(isWideCodepoint(0x1f600), false);
    assert.equal(heuristicCodepointAdvancePixels(0x1f600, 10), 10 * (metrics.emoji_advance_milli * 0.001));
    assert.equal(heuristicCodepointAdvancePixels(0xfe20, 10), 0);

    // Every zero-width range boundary matches advance.clvr SSOT (and neighbors stay false)
    for (const [low, high] of metrics.zero_width_ranges) {
      assert.equal(isZeroWidthCodepoint(low), true, `expected zero-width at 0x${low.toString(16)}`);
      assert.equal(isZeroWidthCodepoint(high), true, `expected zero-width at 0x${high.toString(16)}`);
      assert.equal(
        isZeroWidthCodepoint(low - 1),
        false,
        `expected non-zero-width before 0x${low.toString(16)}`
      );
      assert.equal(
        isZeroWidthCodepoint(high + 1),
        false,
        `expected non-zero-width after 0x${high.toString(16)}`
      );
      assert.equal(heuristicMonoCodepointAdvancePixels(low, 10), 0);
      assert.equal(heuristicMonoCodepointAdvancePixels(high, 10), 0);
    }

    // Combining mark and extended-pictographic-low predicates match schema ranges
    for (const [low, high] of metrics.combining_mark_ranges) {
      assert.equal(isCombiningMarkCodepoint(low), true);
      assert.equal(isCombiningMarkCodepoint(high), true);
      assert.equal(isZeroAdvanceCodepoint(low), true);
      assert.equal(isZeroAdvanceCodepoint(high), true);
    }
    for (const [low, high] of metrics.extended_pictographic_low_ranges) {
      assert.equal(isExtendedPictographicLowCodepoint(low), true);
      assert.equal(isExtendedPictographicLowCodepoint(high), true);
    }

    // Special proportional advances (tab, en dash, em dash, bullet, ellipsis) match schema SSOT
    for (const [codepoint, advanceMilli] of metrics.special_advance_milli) {
      assert.equal(
        heuristicCodepointAdvancePixels(codepoint, 10),
        10 * (advanceMilli * 0.001),
        `expected special advance ${advanceMilli} milli for U+${codepoint.toString(16).toUpperCase()}`
      );
    }

    // Monospace heuristic matches advance.clvr: narrow=0.6em, wide/emoji=1.2em, zero-width=0
    assert.equal(heuristicMonoCodepointAdvancePixels(0x41, 10), 10 * (metrics.mono_default_narrow_milli * 0.001));
    assert.equal(heuristicMonoCodepointAdvancePixels(0x4e2d, 10), 10 * (metrics.mono_default_wide_milli * 0.001));
    assert.equal(heuristicMonoCodepointAdvancePixels(0x1f600, 10), 10 * (metrics.mono_default_emoji_milli * 0.001));
    assert.equal(isZeroWidthCodepoint(0x0301), true);
    assert.equal(isZeroWidthCodepoint(0x200d), true);
    assert.equal(heuristicMonoCodepointAdvancePixels(0x0301, 10), 0);
    assert.equal(heuristicMonoCodepointAdvancePixels(0x200d, 10), 0);
  });

  it('achieves exhaustive 0..0x10FFFF parity between parsed Clever unicode advance logic and JS glyph_metrics', () => {
    const advanceClever = fileSystem.readFileSync(ADVANCE_CLVR_PATH, 'utf8');
    const graphemeDataClever = fileSystem.readFileSync(GRAPHEME_DATA_CLVR_PATH, 'utf8');
    const symbolAdvanceClever = fileSystem.readFileSync(SYMBOL_ADVANCE_CLVR_PATH, 'utf8');

    const cleverWideTable = buildRangeMembershipTable(
      parseCleverCodepointRanges(advanceClever, 'uiIsWideCodepoint')
    );
    const cleverZeroWidthTable = buildRangeMembershipTable(
      parseCleverCodepointRanges(advanceClever, 'uiIsZeroWidthCodepoint')
    );
    const cleverEmojiWideTable = buildRangeMembershipTable(
      parseCleverCodepointRanges(advanceClever, 'uiIsEmojiWideCodepoint')
    );
    const cleverCombiningMarkTable = buildRangeMembershipTable(
      parseCleverCodepointRanges(graphemeDataClever, 'unicodeIsCombiningMark')
    );
    const cleverSkinToneTable = buildRangeMembershipTable(
      parseCleverCodepointRanges(symbolAdvanceClever, 'isZeroAdvanceCodepoint')
    );
    const cleverExtendedPictographic = parseCleverExtendedPictographic(graphemeDataClever);
    const cleverExtendedPictographicTable = buildRangeMembershipTable(
      cleverExtendedPictographic.includedRanges
    );
    for (
      let codepoint = cleverExtendedPictographic.excludedRange[0];
      codepoint <= cleverExtendedPictographic.excludedRange[1];
      codepoint += 1
    ) {
      cleverExtendedPictographicTable[codepoint] = 0;
    }

    const cleverEmojiSymbols = parseCleverU32Array(symbolAdvanceClever, 'EMOJI_SYMBOLS');
    const [cleverBitmapLow, cleverBitmapHigh] = parseCleverCodepointRanges(
      symbolAdvanceClever,
      'isEmojiCodepoint'
    )[0];
    const cleverSymbolSpec = parseCleverSymbolAdvanceSpec(symbolAdvanceClever);
    const cleverAsciiAdvances = parseCleverAsciiAdvances(advanceClever);
    const cleverSpecialAdvances = parseCleverSpecialAdvances(advanceClever);

    function cleverIsZeroAdvance(codepoint) {
      return (
        cleverZeroWidthTable[codepoint] === 1 ||
        cleverCombiningMarkTable[codepoint] === 1 ||
        cleverSkinToneTable[codepoint] === 1
      );
    }

    function cleverIsEmoji(codepoint) {
      if (codepoint < 0x2300) return false;
      if (codepoint >= cleverBitmapLow && codepoint <= cleverBitmapHigh) {
        const bitOffset = codepoint - cleverBitmapLow;
        return ((cleverEmojiSymbols[bitOffset >> 5] >>> (bitOffset & 31)) & 1) !== 0;
      }
      if (codepoint < 0x2c00) {
        return cleverExtendedPictographicTable[codepoint] === 1;
      }
      return cleverEmojiWideTable[codepoint] === 1;
    }

    function cleverSymbolAdvanceMilli(codepoint) {
      if (codepoint === 0xa0) return 224;
      if (codepoint === 0xad) return 0;
      if (codepoint < 0x300) return null;
      if (cleverIsZeroAdvance(codepoint)) return 0;
      if (codepoint >= 0x1f1e6 && codepoint <= 0x1f1ff) return 622;
      if (cleverIsEmoji(codepoint)) return cleverSymbolSpec.emojiAdvance;
      for (const [low, high, advanceMilli] of cleverSymbolSpec.ranges) {
        if (low < 0x2190) continue;
        if (codepoint >= low && codepoint <= high) return advanceMilli;
      }
      return null;
    }

    function cleverCodepointAdvanceMilli(codepoint) {
      if (codepoint === 9) return cleverSpecialAdvances.get(9);
      if (codepoint < 32) return 0;
      if (codepoint <= 126) return cleverAsciiAdvances[codepoint - 32];
      if (cleverIsZeroAdvance(codepoint)) return 0;
      const specialAdvance = cleverSpecialAdvances.get(codepoint);
      if (specialAdvance !== undefined) return specialAdvance;
      if (cleverWideTable[codepoint] === 1) return 1000;
      return cleverSymbolAdvanceMilli(codepoint) ?? 550;
    }

    function cleverMonoAdvancePixels(codepoint, fontSize) {
      if (codepoint === 9) return fontSize * 2.4;
      if (codepoint < 32 || codepoint === 0x7f || cleverIsZeroAdvance(codepoint)) return 0;
      if (cleverEmojiWideTable[codepoint] === 1) return fontSize * 1.2;
      if (cleverWideTable[codepoint] === 1) return fontSize * 1.2;
      return fontSize * 0.6;
    }

    function cleverBoldAdvanceIndex(codepoint) {
      if (codepoint >= 32 && codepoint <= 126) return codepoint - 32;
      if (codepoint === 0x2013) return 95;
      if (codepoint === 0x2014) return 96;
      if (codepoint === 0x2022) return 97;
      if (codepoint === 0x2026) return 98;
      if (cleverWideTable[codepoint] === 1) return 99;
      return 100;
    }

    const hostRegular = Array.from(
      { length: PROPORTIONAL_ADVANCE_CHARACTERS.length },
      (_, index) => 300 + index * 7
    );
    const hostBold = Array.from(
      { length: PROPORTIONAL_ADVANCE_CHARACTERS.length },
      (_, index) => 350 + index * 9
    );
    const fontSize = 10;

    let mismatchCount = 0;
    let firstMismatch = null;

    for (let codepoint = 0; codepoint <= 0x10ffff; codepoint += 1) {
      const expectedSymbol = cleverSymbolAdvanceMilli(codepoint);
      const actualSymbol = symbolAdvanceMilli(codepoint);
      if (actualSymbol !== expectedSymbol) {
        mismatchCount += 1;
        firstMismatch ??= `symbolAdvanceMilli(U+${codepoint.toString(16)}): JS=${actualSymbol}, Clever=${expectedSymbol}`;
        continue;
      }

      const expectedHeuristic = cleverCodepointAdvanceMilli(codepoint);
      const actualHeuristic = heuristicCodepointAdvanceMilli(codepoint);
      if (actualHeuristic !== expectedHeuristic) {
        mismatchCount += 1;
        firstMismatch ??= `heuristicCodepointAdvanceMilli(U+${codepoint.toString(16)}): JS=${actualHeuristic}, Clever=${expectedHeuristic}`;
        continue;
      }

      const expectedMono = cleverMonoAdvancePixels(codepoint, fontSize);
      const actualMono = heuristicMonoCodepointAdvancePixels(codepoint, fontSize);
      if (actualMono !== expectedMono) {
        mismatchCount += 1;
        firstMismatch ??= `heuristicMonoCodepointAdvancePixels(U+${codepoint.toString(16)}): JS=${actualMono}, Clever=${expectedMono}`;
        continue;
      }

      let expectedRegularMilli;
      if (codepoint === 9) {
        expectedRegularMilli = hostRegular[0] * 4;
      } else if (codepoint < 32 || cleverIsZeroAdvance(codepoint)) {
        expectedRegularMilli = 0;
      } else if (cleverWideTable[codepoint] === 0 && expectedSymbol !== null) {
        expectedRegularMilli = expectedSymbol;
      } else {
        expectedRegularMilli = hostRegular[cleverBoldAdvanceIndex(codepoint)];
      }
      const expectedRegularPixels = fontSize * (expectedRegularMilli * 0.001);
      const actualRegularPixels = regularCodepointAdvancePixels(codepoint, fontSize, hostRegular);
      if (actualRegularPixels !== expectedRegularPixels) {
        mismatchCount += 1;
        firstMismatch ??= `regularCodepointAdvancePixels(U+${codepoint.toString(16)}): JS=${actualRegularPixels}, Clever=${expectedRegularPixels}`;
        continue;
      }

      let expectedBoldMilli;
      if (codepoint === 9) {
        expectedBoldMilli = hostBold[0] * 4;
      } else if (codepoint < 32 || cleverIsZeroAdvance(codepoint)) {
        expectedBoldMilli = 0;
      } else if (cleverWideTable[codepoint] === 0 && expectedSymbol !== null) {
        expectedBoldMilli = expectedSymbol;
      } else {
        expectedBoldMilli = hostBold[cleverBoldAdvanceIndex(codepoint)];
      }
      const expectedBoldPixels = fontSize * (expectedBoldMilli * 0.001);
      const actualBoldPixels = boldCodepointAdvancePixels(codepoint, fontSize, hostBold);
      if (actualBoldPixels !== expectedBoldPixels) {
        mismatchCount += 1;
        firstMismatch ??= `boldCodepointAdvancePixels(U+${codepoint.toString(16)}, hostBold): JS=${actualBoldPixels}, Clever=${expectedBoldPixels}`;
        continue;
      }

      const expectedEstimatedBoldMilli =
        cleverIsZeroAdvance(codepoint) || cleverWideTable[codepoint] === 1 || expectedSymbol !== null
          ? expectedHeuristic
          : Math.floor((expectedHeuristic * 43) / 40);
      const expectedEstimatedBoldPixels = fontSize * (expectedEstimatedBoldMilli * 0.001);
      const actualEstimatedBoldPixels = boldCodepointAdvancePixels(codepoint, fontSize, null);
      if (actualEstimatedBoldPixels !== expectedEstimatedBoldPixels) {
        mismatchCount += 1;
        firstMismatch ??= `boldCodepointAdvancePixels(U+${codepoint.toString(16)}, null): JS=${actualEstimatedBoldPixels}, Clever=${expectedEstimatedBoldPixels}`;
      }
    }

    assert.equal(mismatchCount, 0, `found ${mismatchCount} Clever<->JS mismatches (first: ${firstMismatch})`);
  });

  it('matches [keys.virtual_codes], [keys.host_virtual_codes], and [enums.key_modifier] across JS, d.ts, and dom_input.js', () => {
    const virtualKeys = schema['keys.virtual_codes'];
    const hostVirtualKeys = schema['keys.host_virtual_codes'];
    const keyModifiers = schema['enums.key_modifier'];
    const dtsConstants = parseDtsNumericConstants(fileSystem.readFileSync(DTS_PATH, 'utf8'));

    assertPrefixedTableParity(virtualKeys, 'KEY_', 'constants.js KEY_*', {
      excludePrefix: 'KEY_MOD_',
    });
    assertPrefixedTableParity(keyModifiers, 'KEY_MOD_', 'constants.js KEY_MOD_*', {
      extraAllowed: { KEY_MOD_NONE: 0 },
    });

    assertPrefixedTableParity(virtualKeys, 'KEY_', 'cuju-web.d.ts KEY_*', {
      excludePrefix: 'KEY_MOD_',
      sourceMap: dtsConstants,
    });
    assertPrefixedTableParity(keyModifiers, 'KEY_MOD_', 'cuju-web.d.ts KEY_MOD_*', {
      extraAllowed: { KEY_MOD_NONE: 0 },
      sourceMap: dtsConstants,
    });

    // Verify dom_input.js local DOM_KEY_* constants and live mapping match schema
    const domInputSource = fileSystem.readFileSync(DOM_INPUT_PATH, 'utf8');
    const domInputConstants = parseJsLocalNumericConstants(domInputSource);
    for (const [variant, constantName] of [
      ['Shift', 'DOM_KEY_SHIFT'],
      ['Control', 'DOM_KEY_CONTROL'],
      ['Alt', 'DOM_KEY_ALT'],
      ['CapsLock', 'DOM_KEY_CAPS_LOCK'],
      ['Insert', 'DOM_KEY_INSERT'],
      ['Meta', 'DOM_KEY_META'],
      ['F1', 'DOM_KEY_F1'],
      ['NumLock', 'DOM_KEY_NUM_LOCK'],
    ]) {
      assert.equal(
        domInputConstants[constantName],
        hostVirtualKeys[variant],
        `dom_input.js ${constantName} mismatch vs schema`
      );
    }

    assert.equal(mapDomKeyToCujuKeyCode({ key: 'ContextMenu' }), virtualKeys.ContextMenu);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'F4' }), virtualKeys.F4);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'F10' }), virtualKeys.F10);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'y' }), virtualKeys.Y);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'z' }), virtualKeys.Z);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Shift' }), hostVirtualKeys.Shift);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Control' }), hostVirtualKeys.Control);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Alt' }), hostVirtualKeys.Alt);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'CapsLock' }), hostVirtualKeys.CapsLock);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Insert' }), hostVirtualKeys.Insert);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Meta' }), hostVirtualKeys.Meta);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'NumLock' }), hostVirtualKeys.NumLock);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'F1' }), hostVirtualKeys.F1);
  });

  it('matches [rtl] scripts and languages in intl_bridge.js bidirectionally', () => {
    const rtl = schema.rtl;
    const intlBridgeSource = fileSystem.readFileSync(INTL_BRIDGE_PATH, 'utf8');
    const actualScripts = parseJsStringSet(intlBridgeSource, 'RTL_SCRIPTS');
    const actualLanguages = parseJsStringSet(intlBridgeSource, 'RTL_LANGUAGES');

    assert.equal(new Set(actualScripts).size, actualScripts.length, 'duplicate RTL_SCRIPTS entry');
    assert.equal(
      new Set(actualLanguages).size,
      actualLanguages.length,
      'duplicate RTL_LANGUAGES entry'
    );
    assert.deepEqual([...actualScripts].sort(), [...rtl.scripts].sort());
    assert.deepEqual([...actualLanguages].sort(), [...rtl.languages].sort());

    // Live isRtlLocale verification for every schema script and language
    for (const script of rtl.scripts) {
      const titleScript = script[0].toUpperCase() + script.slice(1);
      assert.equal(isRtlLocale(`xx-${titleScript}`), true, `expected RTL for script ${script}`);
    }
    for (const language of rtl.languages) {
      assert.equal(isRtlLocale(language), true, `expected RTL for language ${language}`);
    }

    // Previously drifted locales must remain LTR unless given an explicit RTL script subtag
    for (const nonRtl of ['ku', 'ha', 'khw', 'ks', 'pbt', 'tfng', 'en', 'en-US', 'ar-Latn']) {
      assert.equal(isRtlLocale(nonRtl), false, `expected LTR for ${nonRtl}`);
    }
  });
});
