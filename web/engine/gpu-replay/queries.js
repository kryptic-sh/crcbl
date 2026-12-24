// Query-set reset, resolve, and direct readback handlers for `Replayer`.

import {
  GPU_MAP_READ,
  QUERY_RESOLVE_BUFFER_ALIGNMENT,
  QUERY_RESULT_BYTES,
} from './copy.js';
import { GPU_BUFFER_USAGE } from './usage.js';

/**
 * The documented no-op: **WebGPU has no query reset**, so this records
 * nothing.
 *
 * A `GPUQuerySet` is not a pool a caller re-arms, and the specification defines
 * an unwritten query to resolve as zero — so there is nothing for a reset to do
 * and nothing it could break. The seam requires every caller to record one all
 * the same, because Vulkan forbids reading a pool that was never reset and
 * making everybody call it keeps the Vulkan path from being the special case.
 *
 * **What it does do is check**, and that is the reason the command crosses at
 * all: `CommandEncoder::reset_query_set` returns `()`, so a range naming a set
 * this replayer does not hold — or running past that set's `count` — has
 * nowhere else to be reported. Recording nothing and checking nothing would be
 * indistinguishable from the command never having been sent.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ set: { index: number, generation: number }, firstQuery: number,
 *           queryCount: number }} command
 */
export function resetQuerySet(state, sequence, command) {
  const named = `a query reset (command ${sequence})`;
  if (!state.currentEncoder) {
    state.errors.push(`${named} ran with no command encoder open`);
    return;
  }
  resolveQueryRange(state, named, command);
}

/**
 * Copies a query range into a buffer — `resolveQuerySet(querySet, firstQuery,
 * queryCount, destination, destinationOffset)`.
 *
 * **ON THE ENCODER, NOT A PASS.** `resolveQuerySet` is a `GPUCommandEncoder`
 * method, so a stream that reached it with a pass still open is a malformed
 * recording; it goes to the error queue rather than throwing, which is
 * `setScissor`'s (`passes.js`) judgement about a mid-frame ordering fault.
 *
 * **TWO VALIDATION RULES ARE REFUSED BY NAME HERE**, and both are WebGPU's
 * rather than this stream's:
 *
 *   * `destinationOffset` must be a multiple of
 *     {@link QUERY_RESOLVE_BUFFER_ALIGNMENT}. `wgpu-core`'s
 *     `command::query::resolve_query_set` checks
 *     `destination_offset.is_multiple_of(QUERY_RESOLVE_BUFFER_ALIGNMENT)`
 *     before anything else about the call.
 *   * `destination` must carry `GPUBufferUsage.QUERY_RESOLVE`. The same
 *     function calls `check_usage(BufferUsages::QUERY_RESOLVE)` on it, and
 *     `GPUBuffer.usage` is readable here so the check needs nothing the
 *     browser has not already published.
 *
 * Both would otherwise be a WebGPU validation error reported on the device — a
 * frame later, attributed to no command — so naming them at the command that
 * carried them is what makes the diagnosis the recording rather than the
 * device.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ set: { index: number, generation: number }, firstQuery: number,
 *           queryCount: number, dst: { index: number, generation: number },
 *           dstOffset: bigint }} command
 */
export function resolveQuerySet(state, sequence, command) {
  const named = `a query resolve (command ${sequence})`;
  if (!state.currentEncoder) {
    state.errors.push(`${named} ran with no command encoder open`);
    return;
  }
  if (state.currentPass || state.currentComputePass) {
    state.errors.push(
      `${named} ran inside an open pass, and resolveQuerySet is a GPUCommandEncoder method`
    );
    return;
  }
  const entry = resolveQueryRange(state, named, command);
  if (!entry) return;
  const dst = state.buffers.get(command.dst);
  if (dst === undefined) {
    state.errors.push(
      `${named} resolves into buffer ${command.dst.index}.${command.dst.generation}, which this ` +
        'replayer holds no live buffer under'
    );
    return;
  }
  if (command.dstOffset % QUERY_RESOLVE_BUFFER_ALIGNMENT !== 0n) {
    state.errors.push(
      `${named} resolves at destination offset ${command.dstOffset}, which WebGPU requires to ` +
        `be a multiple of ${QUERY_RESOLVE_BUFFER_ALIGNMENT}`
    );
    return;
  }
  if ((dst.usage & GPU_BUFFER_USAGE.QUERY_RESOLVE) === 0) {
    state.errors.push(
      `${named} resolves into a buffer whose usage ${dst.usage} does not include ` +
        `QUERY_RESOLVE (${GPU_BUFFER_USAGE.QUERY_RESOLVE})`
    );
    return;
  }
  state.currentEncoder.resolveQuerySet(
    entry.set,
    command.firstQuery,
    command.queryCount,
    dst,
    Number(command.dstOffset)
  );
}

/**
 * Resolves a command's query set and checks its range against that set's
 * `count`.
 *
 * Shared by the reset, the resolve and the direct read because all three name a
 * range of one set and all three are wrong in the same two ways — and because
 * an out-of-range range is what WebGPU reports out of band, so each of them
 * needs the same sentence at the command rather than a device error a frame
 * later.
 *
 * @param {object} state The replayer's mutable state.
 * @param {string} named
 * @param {{ set: { index: number, generation: number }, firstQuery: number,
 *           queryCount: number }} command
 * @returns {{ set: GPUQuerySet, count: number } | null} The entry, or `null`
 *   once the reason is on the error queue.
 */
function resolveQueryRange(state, named, command) {
  const entry = state.querySets.get(command.set);
  if (entry === undefined) {
    state.errors.push(
      `${named} names query set ${command.set.index}.${command.set.generation}, which this ` +
        'replayer holds no live query set under'
    );
    return null;
  }
  if (command.firstQuery + command.queryCount > entry.count) {
    state.errors.push(
      `${named} covers queries ${command.firstQuery}..` +
        `${command.firstQuery + command.queryCount} of a ${entry.count}-query set`
    );
    return null;
  }
  return entry;
}

/**
 * Answers a direct query read — the values, on the reply channel.
 *
 * **WEBGPU CANNOT READ A `GPUQuerySet` AT ALL**, which is the whole shape of
 * this function: there is no accessor, so the only way to a value is to resolve
 * the range into a buffer, copy that into a mappable one and map it. Three
 * objects and a submit for what the seam calls a read, and it is not an
 * extravagance — it is what the API offers.
 *
 * ANSWERED LATER, like `enumerateAdapters` (`presentation.js`) and unlike
 * `pollReadback` (`transfers.js`): the map is a promise, so the reply is queued
 * when it settles rather than inside this call. The far side's
 * `Device::query_results` reports that the answer is not here yet and asks
 * again next frame, which is the same protocol `Device::take_error` runs.
 *
 * **EXACTLY ONE REPLY ON EVERY PATH, AND AN EMPTY ONE MEANS FAILED.**
 * `Reply::QueryResults` has no failed counterpart, and a sequence nobody
 * answers stays registered on the far side for ever — so a read this replayer
 * cannot serve is answered with an empty `values` list and its reason goes on
 * the error queue. Empty is unambiguous because the seam never asks for zero
 * values: `Device::query_results` with an empty `out` is answered without
 * touching the wire.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ set: { index: number, generation: number }, firstQuery: number,
 *           queryCount: number }} command
 */
export function queryResults(state, sequence, command) {
  const named = `a query read (command ${sequence})`;
  if (!state.device) {
    failQueryResults(
      state,
      sequence,
      command,
      `${named} ran before any device opened`
    );
    return;
  }
  const entry = state.querySets.get(command.set);
  if (entry === undefined) {
    failQueryResults(
      state,
      sequence,
      command,
      `${named} names query set ${command.set.index}.${command.set.generation}, which this ` +
        'replayer holds no live query set under'
    );
    return;
  }
  if (command.firstQuery + command.queryCount > entry.count) {
    failQueryResults(
      state,
      sequence,
      command,
      `${named} covers queries ${command.firstQuery}..` +
        `${command.firstQuery + command.queryCount} of a ${entry.count}-query set`
    );
    return;
  }
  const bytes = command.queryCount * QUERY_RESULT_BYTES;
  let resolved;
  let mapped;
  try {
    // Both are this replayer's own and neither outlives the read: the scratch
    // one exists because `resolveQuerySet` needs a QUERY_RESOLVE destination
    // and the mappable one because MAP_READ may not be combined with it.
    resolved = state.device.createBuffer({
      label: 'crcbl query resolve',
      size: bytes,
      usage: GPU_BUFFER_USAGE.QUERY_RESOLVE | GPU_BUFFER_USAGE.COPY_SRC,
    });
    mapped = state.device.createBuffer({
      label: 'crcbl query readback',
      size: bytes,
      usage: GPU_BUFFER_USAGE.COPY_DST | GPU_BUFFER_USAGE.MAP_READ,
    });
    const encoder = state.device.createCommandEncoder({
      label: 'crcbl query read',
    });
    encoder.resolveQuerySet(
      entry.set,
      command.firstQuery,
      command.queryCount,
      resolved,
      0
    );
    encoder.copyBufferToBuffer(resolved, 0, mapped, 0, bytes);
    state.device.queue.submit([encoder.finish()]);
  } catch (error) {
    resolved?.destroy();
    mapped?.destroy();
    failQueryResults(
      state,
      sequence,
      command,
      `${named} could not be recorded: ${String(error)}`
    );
    return;
  }
  state.inFlight += 1;
  mapped
    .mapAsync(GPU_MAP_READ, 0, bytes)
    .then(() => {
      // A fresh copy for `getMappedRange`'s reason — the view is onto memory
      // the destroy below reclaims — and a `BigUint64Array` because a resolved
      // query is a `u64` and the reply writer takes `BigInt`s.
      const values = [
        ...new BigUint64Array(mapped.getMappedRange(0, bytes).slice(0)),
      ];
      state.replies.queryResults(
        sequence,
        command.set,
        command.firstQuery,
        values
      );
      state.queued = true;
    })
    .catch((error) => {
      failQueryResults(
        state,
        sequence,
        command,
        `${named} could not be mapped: ${String(error)}`
      );
    })
    .finally(() => {
      resolved.destroy();
      mapped.destroy();
      state.inFlight -= 1;
    });
}

/**
 * Answers a query read that cannot be served: an empty value list, and the
 * reason on the error queue.
 *
 * Both destinations, for `requestReadback`'s (`transfers.js`) reason — the
 * error queue is what tells the engine its device is unwell, and the reply is
 * what stops the one caller waiting on *these values* from waiting for ever.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ set: { index: number, generation: number }, firstQuery: number }} command
 * @param {string} reason
 */
function failQueryResults(state, sequence, command, reason) {
  state.errors.push(reason);
  state.replies.queryResults(sequence, command.set, command.firstQuery, []);
  state.queued = true;
}
