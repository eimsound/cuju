// Clever `--trap=return` status codes and the `CujuTrapError` raised for them.

export const TRAP_SHADOW_STACK_OVERFLOW = 14;

/**
 * Human-readable description for Clever `--trap=return` status codes
 * (`Clever/Backend/C.lean` `TrapReason.status` and `statusResetRequired = 255`).
 * @param {number} status
 * @returns {string}
 */
export function describeTrapStatus(status) {
  switch (status) {
    case 0:
      return 'OK';
    case 1:
      return 'Integer overflow';
    case 2:
      return 'Division by zero';
    case 3:
      return 'Index out of bounds';
    case 4:
      return 'Shift amount out of range';
    case 5:
      return 'Unreachable';
    case 6:
      return 'Precondition failed';
    case 7:
      return 'Overlapping borrows';
    case 8:
      return 'Loop measure exceeded';
    case 9:
      return 'Recursion measure exceeded';
    case 10:
      return 'Unwrapped an empty value';
    case 11:
      return 'Out of memory';
    case 12:
      return 'Deadlock';
    case 13:
      return 'Invalid value at a boundary';
    case TRAP_SHADOW_STACK_OVERFLOW:
      return 'Shadow stack overflow';
    case 255:
      return 'Trapped, reset required';
    case -1:
      return 'WebAssembly RuntimeError';
    default:
      return `Clever trap (code ${status})`;
  }
}

export class CujuTrapError extends Error {
  /**
   * @param {number} trapStatus
   * @param {string} operation
   * @param {string} [detail]
   * @param {unknown} [cause]
   */
  constructor(trapStatus, operation, detail, cause) {
    const description = describeTrapStatus(trapStatus);
    const message = detail
      ? `Wasm trap during ${operation}: ${description} (${detail})`
      : `Wasm trap during ${operation}: ${description}`;
    super(message, cause !== undefined ? { cause } : undefined);
    this.name = 'CujuTrapError';
    this.trapStatus = trapStatus;
    this.operation = operation;
    this.recovered = false;
  }
}
