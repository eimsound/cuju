// Web Intl & LayoutDirection / Locale Bridge for Cuju.
// Syncs <html lang="..."> and dir="rtl"|"ltr" and provides LRU-cached wrappers around
// Intl.NumberFormat, Intl.DateTimeFormat, and Intl.PluralRules.

// Canonical RTL language subtags matching `protocol/schema.toml` `[rtl].languages`
// and `clever-i18n/runtime/src/locale.clvr`.
const RTL_LANGUAGES = new Set([
  'ar',
  'he',
  'iw',
  'fa',
  'ur',
  'ps',
  'sd',
  'ug',
  'yi',
  'ji',
  'dv',
  'ckb',
  'syr',
  'nqo',
  'arc',
  'azb',
  'glk',
  'mzn',
  'pnb',
  'prs',
]);

// Canonical ISO 15924 RTL script subtags matching `protocol/schema.toml` `[rtl].scripts`
// and `clever-i18n/runtime/src/locale.clvr`.
const RTL_SCRIPTS = new Set([
  'arab',
  'hebr',
  'syrc',
  'thaa',
  'nkoo',
  'adlm',
  'mand',
  'samr',
  'mend',
  'rohg',
  'tfng',
  'yezi',
]);

/**
 * Determines whether a BCP-47 locale tag defaults to Right-to-Left (RTL).
 * Checks explicit script subtags first (e.g. `ku-Latn` -> LTR, `uz-Arab` -> RTL),
 * then falls back to the primary language subtag.
 * @param {string} locale
 * @returns {boolean}
 */
export function isRtlLocale(locale) {
  if (!locale || typeof locale !== 'string') {
    return false;
  }
  const parts = locale.trim().replace(/_/g, '-').toLowerCase().split('-');
  if (parts.length === 0 || !parts[0]) {
    return false;
  }
  const primaryLanguage = parts[0];
  if (primaryLanguage.length < 2) {
    return false;
  }
  // Per BCP-47, an ISO 15924 4-letter script subtag can only appear immediately after
  // the primary language subtag (or after up to three 3-letter extlang subtags), never
  // after a region, variant, or 1-character singleton extension/private-use subtag.
  let index = 1;
  if (primaryLanguage.length === 2 || primaryLanguage.length === 3) {
    let extlangCount = 0;
    while (
      index < parts.length &&
      extlangCount < 3 &&
      parts[index].length === 3 &&
      /^[a-z]{3}$/.test(parts[index])
    ) {
      index++;
      extlangCount++;
    }
  }
  if (index < parts.length) {
    const candidateScript = parts[index];
    if (candidateScript.length === 4 && /^[a-z]{4}$/.test(candidateScript)) {
      return RTL_SCRIPTS.has(candidateScript);
    }
  }
  return RTL_LANGUAGES.has(primaryLanguage);
}

function stableOptionsKey(locale, options) {
  if (!options || typeof options !== 'object') {
    return locale;
  }
  const keys = Object.keys(options).sort();
  let result = locale;
  for (let i = 0; i < keys.length; i++) {
    const optionKey = keys[i];
    result += `|${optionKey}=${String(options[optionKey])}`;
  }
  return result;
}

class LruCache {
  constructor(capacity = 64) {
    this._capacity = Math.max(1, capacity);
    /** @type {Map<string, any>} */
    this._map = new Map();
    this.hits = 0;
    this.misses = 0;
  }

  get(key) {
    if (!this._map.has(key)) {
      this.misses++;
      return undefined;
    }
    const value = this._map.get(key);
    this._map.delete(key);
    this._map.set(key, value);
    this.hits++;
    return value;
  }

  set(key, value) {
    if (this._map.has(key)) {
      this._map.delete(key);
    } else if (this._map.size >= this._capacity) {
      const oldest = this._map.keys().next().value;
      this._map.delete(oldest);
    }
    this._map.set(key, value);
  }

  clear() {
    this._map.clear();
  }

  get size() {
    return this._map.size;
  }
}

/**
 * Synchronizes document/container `lang` and `dir` attributes and exposes LRU-cached
 * `Intl.NumberFormat`, `Intl.DateTimeFormat`, and `Intl.PluralRules` formatters.
 */
export class WebIntlBridge {
  /**
   * @param {object} [options]
   * @param {Document} [options.document]
   * @param {HTMLElement | null} [options.container]
   * @param {string} [options.locale]
   * @param {'ltr' | 'rtl' | null} [options.direction]
   * @param {number} [options.cacheCapacity=64]
   */
  constructor(options = {}) {
    this._document = options.document ?? (typeof document !== 'undefined' ? document : null);
    this._container = options.container ?? null;
    const defaultLocale =
      options.locale ??
      (typeof navigator !== 'undefined' && navigator.language ? navigator.language : 'en-US');

    const capacity = options.cacheCapacity ?? 64;
    this._numberCache = new LruCache(capacity);
    this._dateCache = new LruCache(capacity);
    this._pluralCache = new LruCache(capacity);

    this._locale = defaultLocale;
    this._directionOverride = options.direction ?? null;
    this._direction = this._directionOverride ?? (isRtlLocale(defaultLocale) ? 'rtl' : 'ltr');

    this._syncDomAttributes();
  }

  get locale() {
    return this._locale;
  }

  get direction() {
    return this._direction;
  }

  get isRtl() {
    return this._direction === 'rtl';
  }

  /**
   * Updates active locale and optionally overrides layout direction (`'ltr' | 'rtl' | null`).
   * Syncs `<html lang="...">` and `dir="..."` (plus container if attached).
   * @param {string} locale
   * @param {'ltr' | 'rtl' | null} [directionOverride=null]
   */
  setLocale(locale, directionOverride = null) {
    this._locale = locale || 'en-US';
    this._directionOverride = directionOverride ?? null;
    this._direction = this._directionOverride ?? (isRtlLocale(this._locale) ? 'rtl' : 'ltr');
    this._syncDomAttributes();
  }

  /**
   * Explicitly overrides layout direction (`'ltr'` or `'rtl'`).
   * @param {'ltr' | 'rtl' | boolean} direction
   */
  setDirection(direction) {
    if (typeof direction === 'boolean') {
      this._direction = direction ? 'rtl' : 'ltr';
    } else {
      this._direction = direction === 'rtl' ? 'rtl' : 'ltr';
    }
    this._directionOverride = this._direction;
    this._syncDomAttributes();
  }

  _syncDomAttributes() {
    const htmlElement = this._document?.documentElement;
    if (htmlElement && typeof htmlElement.setAttribute === 'function') {
      htmlElement.setAttribute('lang', this._locale);
      htmlElement.setAttribute('dir', this._direction);
    }
    if (this._container && typeof this._container.setAttribute === 'function') {
      this._container.setAttribute('lang', this._locale);
      this._container.setAttribute('dir', this._direction);
    }
  }

  /**
   * Formats a number using an LRU-cached `Intl.NumberFormat`.
   * @param {number} value
   * @param {Intl.NumberFormatOptions} [options]
   * @param {string} [locale]
   * @returns {string}
   */
  formatNumber(value, options, locale = this._locale) {
    const key = stableOptionsKey(locale, options);
    let formatter = this._numberCache.get(key);
    if (!formatter) {
      formatter = new Intl.NumberFormat(locale, options);
      this._numberCache.set(key, formatter);
    }
    return formatter.format(value);
  }

  /**
   * Formats a currency value using an LRU-cached `Intl.NumberFormat`.
   * @param {number} value
   * @param {string} currency ISO 4217 currency code (e.g. 'USD', 'EUR', 'JPY')
   * @param {Intl.NumberFormatOptions} [options]
   * @param {string} [locale]
   * @returns {string}
   */
  formatCurrency(value, currency, options = {}, locale = this._locale) {
    return this.formatNumber(value, { ...options, style: 'currency', currency }, locale);
  }

  /**
   * Formats a percentage value (`0.75` -> `'75%'`) using an LRU-cached `Intl.NumberFormat`.
   * @param {number} value
   * @param {Intl.NumberFormatOptions} [options]
   * @param {string} [locale]
   * @returns {string}
   */
  formatPercent(value, options = {}, locale = this._locale) {
    return this.formatNumber(value, { ...options, style: 'percent' }, locale);
  }

  /**
   * Formats a Date or epoch timestamp using an LRU-cached `Intl.DateTimeFormat`.
   * @param {Date | number} value
   * @param {Intl.DateTimeFormatOptions} [options]
   * @param {string} [locale]
   * @returns {string}
   */
  formatDate(value, options, locale = this._locale) {
    const key = stableOptionsKey(locale, options);
    let formatter = this._dateCache.get(key);
    if (!formatter) {
      formatter = new Intl.DateTimeFormat(locale, options);
      this._dateCache.set(key, formatter);
    }
    return formatter.format(value);
  }

  /**
   * Selects the CLDR plural category (`zero`, `one`, `two`, `few`, `many`, `other`)
   * using an LRU-cached `Intl.PluralRules`.
   * @param {number} count
   * @param {Intl.PluralRulesOptions} [options]
   * @param {string} [locale]
   * @returns {Intl.LDMLPluralRule}
   */
  selectPlural(count, options, locale = this._locale) {
    const key = stableOptionsKey(locale, options);
    let rules = this._pluralCache.get(key);
    if (!rules) {
      rules = new Intl.PluralRules(locale, options);
      this._pluralCache.set(key, rules);
    }
    return rules.select(count);
  }

  getCacheStats() {
    return {
      number: {
        size: this._numberCache.size,
        hits: this._numberCache.hits,
        misses: this._numberCache.misses,
      },
      date: {
        size: this._dateCache.size,
        hits: this._dateCache.hits,
        misses: this._dateCache.misses,
      },
      plural: {
        size: this._pluralCache.size,
        hits: this._pluralCache.hits,
        misses: this._pluralCache.misses,
      },
    };
  }

  clearCache() {
    this._numberCache.clear();
    this._dateCache.clear();
    this._pluralCache.clear();
  }
}
