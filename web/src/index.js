// Public ES Module entry point for the zero-dependency Cuju Web Native DOM runtime.

export * from './protocol.js';
export {
  CujuTrapError,
  CujuWasmHost,
  TRAP_SHADOW_STACK_OVERFLOW,
  createDefaultEnvImports,
  describeTrapStatus,
} from './wasm_host.js';
export { DomPaintSink, splitGlyphSpanByDrift } from './dom_paint_sink.js';
export {
  NativeTextFieldHost,
  defaultShouldInterceptTextFieldKey,
  utf16OffsetToUtf8ByteOffset,
  utf8ByteOffsetToUtf16Offset,
} from './native_text_field.js';
export {
  IndexedDbStorageAdapter,
  LocalStorageAdapter,
  MemoryStorageAdapter,
  WebEffectExecutor,
} from './effects.js';
export { WebIntlBridge, isRtlLocale } from './intl_bridge.js';
export {
  CujuWebRuntime,
  extractKeyModifiers,
  mapDomKeyToCujuKeyCode,
  mapDomPointerButton,
  mountCujuApp,
} from './web_platform.js';
