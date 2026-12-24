// Replayer error types, error-scope filters, and DeviceErrorLog.

/**
 * The reason recorded when `requestAdapter()` grants nothing.
 *
 * A promise that resolves `null` carries no message of its own, and the reason
 * field must not be empty for the case that has the most to explain — a browser
 * with WebGPU and no GPU behind it is a real machine, and this string is what a
 * log line or a banner ends up showing.
 */
export const NO_ADAPTER_REASON =
  'navigator.gpu.requestAdapter() granted no adapter';

/**
 * How much of a refusal's reason is kept.
 *
 * The reason comes from another vendor's runtime, and the reply writer refuses a
 * field past the stream's cap by throwing — inside a promise callback, where the
 * throw would become an unhandled rejection and the reply would simply never be
 * queued, leaving wasm waiting for ever. Truncating is the cheap guard against
 * that; no real message comes anywhere near it.
 */
export const MAX_REASON_CHARS = 512;

/**
 * A command the stream carries and this replayer cannot execute yet.
 *
 * `sequence` is what makes it actionable: it names the command in the same
 * numbering wasm's own error attribution uses, so the Rust that encoded it can
 * be found again.
 */
export class ReplayError extends Error {
  /**
   * @param {string} command The `name` the decoder gave the command.
   * @param {bigint} sequence The sequence that command was assigned.
   */
  constructor(command, sequence) {
    super(
      `the replayer has no implementation for ${command} (command ${sequence})`
    );
    this.name = 'ReplayError';
    this.kind = 'Unimplemented';
    this.command = command;
    this.sequence = sequence;
  }
}

/**
 * A `CreateSurface` naming a canvas this page cannot present to.
 *
 * NOT A `ReplayError`, AND THE DIFFERENCE IS THE WHOLE POINT. That one means
 * the stream carried an opcode this replayer has no code for; this one means
 * the code ran and the page could not do it — the registry has no canvas under
 * that key, or the canvas will not give up a `webgpu` context because the
 * browser has none or something already took the canvas for a `2d` one. A
 * reader who cannot tell those apart cannot tell a slice that has not landed
 * from a page that is misconfigured.
 *
 * THROWN OUT OF `replay`, WHICH IS THE LOUDEST HONEST ANSWER AVAILABLE.
 * `create_surface` has no entry on the reply channel — wasm allocated the
 * handle and moved on — so there is no way to tell the far side, now or later,
 * and the two quieter options are both worse than a throw:
 *
 *   * Recording nothing and carrying on leaves a handle wasm believes in and
 *     this replayer has no context for. The failure then surfaces at the first
 *     command that presents to it, frames or slices away from the canvas id
 *     that was actually wrong.
 *   * Queueing a `DeviceFailed` would put a reply on the wire for a sequence
 *     nothing is waiting on. Wasm attributes replies by sequence, so that is
 *     not a loud failure but a wrong one.
 *
 * A throw stops the frame at the command that failed and names the canvas id it
 * could not resolve, which is the thing a person has to change.
 */
export class SurfaceError extends Error {
  /**
   * @param {'NoSuchCanvas'|'NoCanvasContext'} kind
   * @param {string} message
   * @param {bigint} sequence The sequence the failing command was assigned.
   * @param {number} canvasId The registry key it named.
   */
  constructor(kind, message, sequence, canvasId) {
    super(`${message} (command ${sequence})`);
    this.name = 'SurfaceError';
    this.kind = kind;
    this.sequence = sequence;
    this.canvasId = canvasId;
  }
}

/**
 * A device request that failed before the browser was even asked.
 *
 * Every one of these is something WebGPU cannot express and the seam can, so
 * refusing here is the only honest answer: passing the request on would open a
 * device that is missing what the caller said it needed, or attach it to
 * something that does not exist. It is caught by the replayer and answered as a
 * `DeviceFailed` reply — never left to reject a promise, because a dropped reply
 * is a command wasm waits on for ever.
 *
 * `unsupported` carries the `crcbl_hal::Features` bits that could not be
 * satisfied, `0n` when the refusal was not about features.
 */
export class DeviceRequestError extends Error {
  /**
   * @param {'UnsupportedFeatures'|'NoSuchAdapter'|'ForeignSurface'} kind
   * @param {string} message
   * @param {bigint} [unsupported]
   */
  constructor(kind, message, unsupported = 0n) {
    super(message);
    this.name = 'DeviceRequestError';
    this.kind = kind;
    this.unsupported = unsupported;
  }
}

/**
 * A capability query that cannot be answered.
 *
 * NEITHER A `ReplayError` NOR A `SurfaceError`, and the difference from the
 * second one is the interesting half. A `CreateSurface` that cannot resolve its
 * canvas throws out of `replay`, because that command has no reply on this
 * channel and there is no way to tell the far side at all. This one *does* have
 * a reply, so throwing would be choosing to lose the frame over an answer wasm
 * is waiting for — and `Instance::surface_caps` is the call adapter selection is
 * made of, where "no" is a routine answer rather than a fault. So this is thrown
 * only inside `#surfaceCaps` and never out of it: it is caught there and becomes
 * the `cause` of a `SurfaceCapsFailed` reply.
 *
 * `code` is one of `SURFACE_CAPS_FAILURE`, which is what the far side turns into
 * a `HalError`. There is one such code, and the constructor still takes it
 * rather than assuming it: the table is what the two languages have to agree on,
 * and a throw site that spelled the value itself would agree with nothing.
 */
export class SurfaceCapsError extends Error {
  /**
   * @param {number} code One of `SURFACE_CAPS_FAILURE`.
   * @param {string} message
   */
  constructor(code, message) {
    super(message);
    this.name = 'SurfaceCapsError';
    this.code = code;
  }
}

/**
 * How many out-of-band errors are held before the queue stops growing.
 *
 * `uncapturederror` can fire once a frame for as long as a page is open, and a
 * reader may be slow or absent, so an unbounded queue is a leak on a page that
 * is doing badly. The first errors are the ones worth keeping: what went wrong
 * first is what caused the rest. Nothing past the cap is *lost* silently,
 * though; see {@link DeviceErrorLog#take}.
 *
 * Independent of `MAX_DEVICE_ERRORS`, which bounds one *reply* rather than this
 * queue — the two are equal today, so a single `TakeError` empties a full log,
 * but neither number follows the other.
 */
export const MAX_PENDING_ERRORS = 64;

/**
 * The names of the two things that drain the error log.
 *
 * TWO READERS OVER ONE LOG, AND NEITHER TAKES WHAT THE OTHER NEEDS. The errors
 * are captured in one place — {@link Replayer#deviceError} — and read by two:
 * the engine, through a `TakeError` command that carries them to
 * `Device::take_error` in wasm, and this file's own callers, through
 * {@link Replayer#takeError}, which is how `web/tools/gpu-replay.mjs` and the
 * browser parity gate assert that a scene produced no device errors at all.
 *
 * A single shared queue would break that gate the day wasm started draining it:
 * the engine would eat the errors mid-frame and the gate would then prove
 * nothing, silently and while still passing. So each reader has its own cursor
 * into the same log, every message is delivered to both, and a message is
 * dropped only once *both* have taken it.
 */
const ERROR_READERS = Object.freeze(['gate', 'wasm']);

/**
 * The filters one flush's nested error scopes cover, outermost first.
 *
 * ALL THREE, BECAUSE A SCOPE IS EXCLUSIVE RATHER THAN ADDITIONAL. An error a
 * scope captures never reaches `uncapturederror`; an error no open scope's
 * filter matches propagates outward and does. So partial coverage loses nothing
 * — a flush that pushed only `'validation'` would attribute validation failures
 * and go on receiving the other two on the listener, unattributed — but it is
 * incomplete for no saving worth having, since the cost of a flush's scopes is
 * paid once per flush however many there are.
 *
 * These are `GPUErrorFilter`'s whole domain, so between them every error the
 * device reports on the content timeline is attributed rather than merely
 * delivered. Should WebGPU grow a fourth error type, errors of it would fall
 * through to the listener exactly as they do now: unattributed, not lost.
 *
 * The filters are disjoint, so the nesting order decides nothing about which
 * scope an error lands in; it is fixed only so that the pops can be spelled as
 * the reverse of the pushes.
 */
export const ERROR_SCOPE_FILTERS = Object.freeze([
  'internal',
  'out-of-memory',
  'validation',
]);

/**
 * The device's out-of-band errors, oldest first, with one cursor per reader.
 *
 * `Device::take_error`'s queue on this side of the seam: each reader is handed
 * each message exactly once, in the order the device reported them, which is the
 * order that says which failure caused the rest.
 */
export class DeviceErrorLog {
  /**
   * Messages at least one reader has not taken yet, oldest first.
   *
   * @type {string[]}
   */
  #messages = [];
  /**
   * How many of {@link DeviceErrorLog#messages} each reader has taken. Indexes
   * into that array, so trimming it moves these down with it.
   *
   * @type {Record<string, number>}
   */
  #taken = Object.fromEntries(ERROR_READERS.map((reader) => [reader, 0]));
  /** How many messages were refused for want of room, ever. */
  #dropped = 0;
  /**
   * How much of {@link DeviceErrorLog##dropped} each reader has been told about.
   * A running total rather than a flag, so a second flood is reported again and
   * one reader being told does not hide it from the other.
   *
   * @type {Record<string, number>}
   */
  #droppedReported = Object.fromEntries(
    ERROR_READERS.map((reader) => [reader, 0])
  );

  /**
   * Records what the device reported.
   *
   * @param {string} message
   */
  push(message) {
    if (this.#messages.length >= MAX_PENDING_ERRORS) {
      this.#dropped += 1;
      return;
    }
    this.#messages.push(message);
  }

  /**
   * How many messages `reader` has not taken yet.
   *
   * @param {string} reader One of {@link ERROR_READERS}.
   */
  pending(reader) {
    return this.#messages.length - this.#taken[reader];
  }

  /**
   * The oldest message `reader` has not taken, or `null`.
   *
   * The last thing out, once that reader has emptied the log, is a synthesised
   * line naming how many were refused for want of room — so a page that
   * produced more than {@link MAX_PENDING_ERRORS} learns that it did rather
   * than being told the first few were all there was.
   *
   * @param {string} reader One of {@link ERROR_READERS}.
   * @returns {string | null}
   */
  take(reader) {
    const at = this.#taken[reader];
    if (at < this.#messages.length) {
      const message = this.#messages[at];
      this.#taken[reader] = at + 1;
      this.#forgetWhatEveryReaderHasTaken();
      return message;
    }
    if (this.#droppedReported[reader] === this.#dropped) return null;
    const dropped = this.#dropped - this.#droppedReported[reader];
    this.#droppedReported[reader] = this.#dropped;
    return `and ${dropped} further device error(s) were dropped: this replayer holds ${MAX_PENDING_ERRORS} and they were not taken in time`;
  }

  /**
   * Drops the messages every reader has already had, which is what keeps the
   * log from growing for the life of a page.
   */
  #forgetWhatEveryReaderHasTaken() {
    const behind = Math.min(
      ...ERROR_READERS.map((reader) => this.#taken[reader])
    );
    if (behind === 0) return;
    this.#messages.splice(0, behind);
    for (const reader of ERROR_READERS) this.#taken[reader] -= behind;
  }
}
