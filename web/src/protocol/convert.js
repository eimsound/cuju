// Scalar value conversions: f32 bit patterns and CSS colour strings.

const scratchFloat32Buffer = new ArrayBuffer(4);
const scratchFloat32View = new DataView(scratchFloat32Buffer);

/** @param {number} value @returns {number} */
export function f32ToBits(value) {
  scratchFloat32View.setFloat32(0, value, true);
  return scratchFloat32View.getUint32(0, true);
}

/** @param {number} bits @returns {number} */
export function bitsToF32(bits) {
  scratchFloat32View.setUint32(0, bits >>> 0, true);
  return scratchFloat32View.getFloat32(0, true);
}

/**
 * Converts a packed 0xRRGGBBAA u32 into a CSS `rgba(...)` string.
 * @param {number} rgba8
 * @returns {string}
 */
export function rgba8ToCss(rgba8) {
  const unsignedValue = rgba8 >>> 0;
  const r = (unsignedValue >>> 24) & 0xff;
  const g = (unsignedValue >>> 16) & 0xff;
  const b = (unsignedValue >>> 8) & 0xff;
  const a = unsignedValue & 0xff;
  if (a === 255) {
    return `rgb(${r}, ${g}, ${b})`;
  }
  const alpha = Math.round((a / 255) * 10000) / 10000;
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

/**
 * Converts straight-alpha `[r, g, b, a]` in `0..1` into a CSS `rgb`/`rgba` string.
 * @param {readonly [number, number, number, number]} color
 * @returns {string}
 */
export function colorF32ToCss(color) {
  const r = Math.round(Math.min(1, Math.max(0, color[0])) * 255);
  const g = Math.round(Math.min(1, Math.max(0, color[1])) * 255);
  const b = Math.round(Math.min(1, Math.max(0, color[2])) * 255);
  const a = Math.min(1, Math.max(0, color[3]));
  if (a >= 0.9999) {
    return `rgb(${r}, ${g}, ${b})`;
  }
  const alpha = Math.round(a * 10000) / 10000;
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}
