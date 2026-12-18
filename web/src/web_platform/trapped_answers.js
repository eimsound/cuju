// Answers to the app's requests that came in a frame the app trapped in.

const ANSWER_TYPES = new Set(['ImageDecoded', 'FileDialogResult']);

/**
 * Keeps those answers for the app, whose restored state still waits for them.
 *
 * Each is given once more, in front of a later frame's inputs. One that traps again is dropped:
 * the app cannot handle it.
 */
export class TrappedAnswers {
  constructor() {
    this._held = [];
    this._retrying = false;
  }

  /** Takes the inputs of a frame that trapped and keeps the answers among them. */
  afterTrap(events) {
    const unseen = this._retrying ? events.slice(1) : events;
    this._retrying = false;
    this._held.push(...unseen.filter((event) => ANSWER_TYPES.has(event?.type)));
  }

  /**
   * The answer the next frame has to start with, once a frame has worked.
   * @returns {object | undefined}
   */
  afterGoodFrame() {
    const answer = this._held.shift();
    this._retrying = answer !== undefined;
    return answer;
  }
}
