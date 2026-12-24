// Error-scope tracking, device-loss handling, and `TakeError` draining for
// `Replayer`.

import { MAX_DEVICE_ERRORS, SURFACE_CAPS_FAILURE } from '../gpu-reply.js';
import { ERROR_SCOPE_FILTERS, MAX_REASON_CHARS } from './errors.js';
import { replyNoAdapter } from './presentation.js';
import { pollReadback } from './transfers.js';

/**
 * Opens this flush's error scopes on the device, or answers `null`.
 *
 * WHAT THIS BUYS, AND WHAT IT DOES NOT. WebGPU reports its own validation and
 * out-of-memory failures **on the device rather than to the call**, so
 * `createBuffer` returns a plausible `GPUBuffer` and the refusal arrives
 * later with no currently-executing command to name — which is why
 * `Replayer#takeError`'s queue used to record every one of them as the
 * device's and unattributed. A scope around the flush changes what can be
 * said about them from nothing to a **range**: the failure came from one of
 * the commands between the first and last sequence this flush replayed.
 *
 * **IT IS STILL NOT SYNCHRONOUS WITH THE FAILING CALL, and per-command scopes
 * would not have been either.** `popErrorScope` hands back a promise, so the
 * attribution exists a round trip after the frame it belongs to whatever the
 * granularity. What per-command would buy over this is precision — one
 * sequence instead of a range — and
 * `web/tools/error-scope-bench.mjs` is what measured the price of that
 * precision.
 *
 * **A GPU-TIMELINE ERROR IS ATTRIBUTED TO THE FLUSH THAT ISSUED IT, NOT TO
 * WHICHEVER ONE HAPPENS TO BE OPEN WHEN IT SURFACES.** WebGPU routes an error
 * to the scope that was current when the operation was *issued*, so a
 * submission this flush made that fails after `replay` has returned still
 * lands in this flush's scope rather than in the next frame's.
 *
 * `null` — an unscoped flush — for the two states where there is nothing to
 * push onto: no device has opened yet, and a device that is already lost.
 * Both are exactly the states in which the commands are not reaching WebGPU
 * either, so there is no error for a scope to capture.
 *
 * @param {object} state The replayer's mutable state.
 * @returns {GPUDevice | null} The device the scopes were pushed on.
 */
export function openErrorScopes(state) {
  const device = state.device;
  if (device === null || state.lost !== null) return null;
  // Unguarded, for the reason `requestDevice` (`presentation.js`) registers
  // its listener unguarded: `pushErrorScope` is on every `GPUDevice`, and a
  // stub that has none should fail loudly rather than quietly stop
  // attributing.
  for (const filter of ERROR_SCOPE_FILTERS) device.pushErrorScope(filter);
  return device;
}

/**
 * Pops this flush's scopes and files whatever they caught, stamped with the
 * sequence range the flush covered.
 *
 * **THE CAPTURED ERRORS GO TO THE SAME LOG `uncapturederror` FEEDS, AND THAT
 * IS THE WHOLE POINT.** A scope is exclusive rather than additional: an error
 * it captures never reaches the listener `requestDevice` (`presentation.js`)
 * registered. So a `popErrorScope` whose result went anywhere but
 * `state.errors` would not merely fail to attribute — it would
 * make the device stop reporting altogether, on a path where every gate stays
 * green because nothing counts errors that were never delivered.
 * `web/tools/gpu-replay.mjs` holds the arms that fail when that path is cut.
 *
 * **THE ATTRIBUTED LINE ARRIVES AFTER THE REPLAYER'S OWN REFUSALS FROM THE
 * SAME FLUSH.** Those are pushed inside the call; this one is pushed when the
 * promise settles, a round trip later. The log's order is still "what went
 * wrong first is what caused the rest" for everything the replayer decided
 * itself, and the device's own answer about a flush lands after it — which is
 * the order it landed in before this existed, through the listener.
 *
 * A REJECTION IS NOT SWALLOWED. `popErrorScope` rejects when the device is
 * lost, which {@link loseDevice} has already recorded as the terminal
 * thing it is, so that case adds nothing; anything else is this replayer
 * having lost track of the scope stack and is filed as the fault it is.
 *
 * @param {object} state The replayer's mutable state.
 * @param {GPUDevice} device What {@link openErrorScopes} returned.
 * @param {bigint} baseSequence The sequence of the flush's first command.
 * @param {number} count How many commands it carried; at least one.
 */
export function closeErrorScopes(state, device, baseSequence, count) {
  const last = BigInt.asUintN(64, baseSequence + BigInt(count - 1));
  const during =
    last === baseSequence
      ? `during command ${baseSequence}`
      : `during commands ${baseSequence}–${last}`;
  for (let i = 0; i < ERROR_SCOPE_FILTERS.length; i += 1) {
    device.popErrorScope().then(
      (error) => {
        // Null is the ordinary answer: a scope that caught nothing. Only a
        // `GPUError` is worth a line.
        if (!error) return;
        state.errors.push(
          `the device reported ${String(error.message ?? error)} ${during}`
        );
      },
      (reason) => {
        if (state.lost !== null) return;
        state.errors.push(
          `the device's error scope ${during} could not be popped: ${String(reason)}`
        );
      }
    );
  }
}

/**
 * Records that `GPUDevice.lost` settled, and settles everything waiting on the
 * device with it.
 *
 * **A LOSS IS NOT AN ERROR ON A WORKING DEVICE**, which is why this does not
 * simply push a line and return. `lost` settles once and every object made on
 * that device is unusable from then on, so the loss is written to
 * `state.lost` — the state `Replayer#replay` consults before
 * every command — and the queue gets it once, as the *first* thing a reader
 * sees, rather than once per call that then failed for a reason of its own.
 *
 * **A DELIBERATE DESTROY IS NOT A FAILURE AND IS NOT REPORTED AS ONE.**
 * `GPUDeviceLostReason` is exactly `'destroyed'` and `'unknown'`, and the
 * specification reaches `'destroyed'` down one path only — the page calling
 * `GPUDevice.destroy()`. Nothing in this engine calls it: teardown is
 * `demo.js`'s `pagehide` handler, which runs `shutdown()` and lets the page
 * go, and the specification says a device merely collected never settles
 * `lost` at all. So a `'destroyed'` loss is somebody tearing down on purpose,
 * and putting it on the error queue would hand `Engine::acquire` a reason to
 * report a failure on every ordinary page close. It is still terminal — a
 * destroyed device serves nothing either — so it is recorded, and the
 * commands and readbacks behind it are answered exactly as any other loss is.
 *
 * **THE READBACKS IN FLIGHT ARE FAILED HERE, WITH THE LOSS.** WebGPU rejects
 * an outstanding `mapAsync` with an `AbortError` when the device goes, and
 * that name says nothing about why; the reason the caller needs is this one.
 *
 * **AND SO ARE THE ONES A REJECTION HAS ALREADY CLAIMED, WHICH IS THE HALF
 * THAT CANNOT BE LEFT TO ORDERING.** The specification's "lose the device"
 * resolves `lost` before it completes "any outstanding steps that are waiting
 * until device becomes lost", so a rejection *caused by the loss* arrives
 * after this and `requestReadback`'s (`transfers.js`) handler leaves it alone.
 * `GPUDevice.destroy()` does not follow that route: it cancels an outstanding
 * map through the *buffer*, and Chromium was watched rejecting one with
 * "Buffer was unmapped before mapping was resolved" a whole task ahead of
 * `lost`. So `rejected` — set by that handler, and true only of a reason a map
 * rejection wrote — is re-filed here too, and the entry ends up saying the
 * same thing whichever of the two the browser settled first.
 *
 * A rejection this replaces was pushed to the error queue when it landed and
 * cannot be taken back, so on that one path the queue reads the browser's
 * sentence before this one. `docs/browser.md` records what closing that
 * would take.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ reason?: string, message?: string }} info The `GPUDeviceLostInfo`
 *   the promise resolved with.
 */
export function loseDevice(state, info) {
  // `lost` settles once, so a second call is a stub or a browser repeating
  // itself; the first loss is the one that explains the rest either way.
  if (state.lost !== null) return;
  const reason = String(info?.reason ?? 'unknown');
  const message = String(info?.message ?? '');
  state.lost = {
    reason,
    message,
    text: `the device was lost: ${reason}: ${message}`,
  };
  if (reason !== 'destroyed') state.errors.push(state.lost.text);
  for (const [, entry] of state.readbacks.entries()) {
    if (entry.state !== 'mapping' && !entry.rejected) continue;
    entry.state = 'failed';
    entry.reason = state.lost.text;
    entry.rejected = false;
  }
}

/**
 * Answers one command against a device that is gone.
 *
 * **THE SAME SENTENCE EVERY TIME.** Every reply this queues carries
 * `state.lost.text`, so a caller draining a frame's answers reads
 * one cause rather than a different downstream symptom per call. The loss
 * itself reached the error queue once, in {@link loseDevice}, and is
 * not pushed again here: identical repeats would fill
 * `MAX_PENDING_ERRORS` (`errors.js`) and then be counted as dropped, which
 * reads as a flood of errors rather than the single event it was.
 *
 * **ONLY THE COMMANDS THAT OWE A REPLY APPEAR BELOW.** A `CreateBuffer` or a
 * `Draw` answers nothing on a healthy device either — its failures go to the
 * error queue, which already holds the loss — so there is nothing for it to
 * say here. The ones named are the ones a sequence is registered against on
 * the far side, and leaving any of them unanswered would strand that sequence
 * for ever, which is the one outcome worse than a failure.
 *
 * A name this replayer does not know is dropped rather than refused, unlike
 * `Replayer#replay`'s `default`: the opcode check exists to stop a
 * stream being executed wrongly, and past a loss nothing is executed at all.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ name: string }} command
 */
export function answerLost(state, sequence, command) {
  const reason = state.lost.text;
  switch (command.name) {
    case 'EnumerateAdapters':
      // The adapter may well still be there — but a replayer that granted one
      // would then be asked to open a device on it, and this one is holding a
      // corpse. `NoAdapter` is the honest answer with the loss as its reason.
      replyNoAdapter(state, sequence, reason);
      break;
    case 'RequestDevice':
      state.replies.deviceFailed(
        sequence,
        reason.slice(0, MAX_REASON_CHARS),
        0n
      );
      state.queued = true;
      break;
    case 'SurfaceCaps':
      state.replies.surfaceCapsFailed(
        sequence,
        reason.slice(0, MAX_REASON_CHARS),
        SURFACE_CAPS_FAILURE.BACKEND
      );
      state.queued = true;
      break;
    case 'RequestReadback':
      // Filed rather than ignored, for `failReadback`'s (`transfers.js`)
      // reason: a request that recorded nothing leaves the poll below looking
      // at an absent handle. The reason is not pushed to the error queue —
      // the loss that caused it is already there.
      state.readbacks.insert(command.readback, {
        buffer: null,
        offset: 0,
        size: 0,
        state: 'failed',
        bytes: null,
        reason,
        abandoned: false,
      });
      break;
    case 'PollReadback':
      // The ordinary poll, because it already answers from the state the loss
      // left: `'failed'` with this reason for anything that was in flight or
      // has been asked for since. A readback that had already been copied out
      // still answers `Ready` with its bytes — they are in JS memory and a
      // dead device does not unmake them.
      pollReadback(state, sequence, command);
      break;
    case 'QueryResults':
      // An empty value list, which is what a query read that cannot be served
      // answers — see `failQueryResults` (`queries.js`). The reason goes
      // nowhere new: this command's reason channel is the error queue, and the
      // loss is already the first thing in it.
      state.replies.queryResults(sequence, command.set, command.firstQuery, []);
      state.queued = true;
      break;
    case 'TakeError':
      // The one command that must still run: it is how the loss crosses to
      // wasm at all, and on a deliberate destroy it is how the far side hears
      // the queue is empty and nothing is wrong.
      takeErrorCommand(state, sequence);
      break;
    default:
      break;
  }
}

/**
 * Answers a `TakeError`: the errors the device reported since wasm last asked.
 *
 * ANSWERED WITHIN THE CALL, and answered even when there is nothing to say —
 * an empty list. Silence is not an option: one command is answered exactly
 * once, and a sequence that is never answered stays registered on the far side
 * for ever. This command is asked again every time the engine's own queue runs
 * dry, so a replayer that stayed quiet on a healthy page would fill wasm's
 * waiting set and stop it asking anything at all.
 *
 * AT MOST `MAX_DEVICE_ERRORS`, AND THE REST ARE KEPT, NOT DROPPED. The cursor
 * only moves for the messages that go into this reply, so anything past the
 * cap is the next ask's — which is a frame later, and a frame later is what
 * this whole channel already is.
 *
 * The cursor is the `'wasm'` one, so nothing taken here is taken from
 * `Replayer#takeError` — see `DeviceErrorLog` (`errors.js`).
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 */
export function takeErrorCommand(state, sequence) {
  const messages = [];
  while (messages.length < MAX_DEVICE_ERRORS) {
    const message = state.errors.take('wasm');
    if (message === null) break;
    messages.push(message);
  }
  state.replies.deviceErrors(sequence, messages);
  state.queued = true;
}
