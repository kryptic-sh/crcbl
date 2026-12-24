// The JavaScript half of `crcbl-webgpu`'s command stream: a buffer in, plain
// command objects out.
//
// `crates/crcbl-webgpu/src/tag.rs` is the contract — the magic, the version,
// the caps, the opcode table and every enum code — and `src/reader.rs` is the
// reference decoder this file mirrors, error taxonomy included. Neither half
// can see the other, and no compiler anywhere reads both, so the pair is held
// together from outside: a Rust test freezes the canonical stream into
// `crates/crcbl-webgpu/tests/fixtures/canonical-stream.bin`, and
// `web/tools/stream-decode.mjs` decodes that same file here and asserts every
// field. A number changed on one side and not the other turns one of those two
// red.
//
// STRICT, FOR THE REASON THE RUST DECODER IS. Every read is bounds-checked
// against the buffer, every enum code is one the encoder wrote, every unclaimed
// bitflag bit is an error rather than a truncation, and a presence byte that is
// neither canonical value is refused rather than read as truthy. A replayer
// that guessed instead would turn a corrupt stream into WebGPU calls.
//
// THE DETACHED-VIEW RULE STILL APPLIES. In the browser the bytes are wasm's, so
// the caller builds the view immediately before the call from the pointer it
// was just handed, and nothing here outlives the call: no view is stored, and
// `PushConstants.data` is copied out rather than returned as a window onto the
// heap that the next allocation would detach. See `web/engine/wasm.js`.
//
// SIXTY-FOUR BITS, AND WHERE THEY WOULD OTHERWISE BE LOST. A JS number is an
// exact integer only to 2^53, and this format carries fields above that, so
// nothing 64-bit here is read as one:
//
//   * A handle decodes to `{ index, generation }`, two `u32`s, each exact as a
//     number — and that is `crcbl_core::Handle`'s own shape rather than a
//     repacking of it. `Handle::to_bits` puts the **generation in the high
//     half** and the index in the low half; read as a single number the packed
//     form is already wrong for any generation above 2^21, and wrong silently.
//     Splitting also means the two halves cannot be swapped by accident here,
//     because each is named.
//   * `CreateBuffer.size` and a stream's sequence numbers are `BigInt`. Size
//     carries `WHOLE_BUFFER` — `u64::MAX` — through verbatim, and a number
//     would round it to 18446744073709552000: a different size that still looks
//     enormous, so nothing downstream would question it. Sequence numbers are
//     64-bit precisely because they are never allowed to wrap within a session.
//   * `RequestDevice`'s two feature words are `BigInt` too. `crcbl_hal::Features`
//     is a 64-bit bitflags and the flags it has today all sit far below bit
//     53, so a number would be exact *for now* — which is the
//     worst of the three possibilities, since the day a flag is added past bit
//     53 nothing here would fail, and a required feature would quietly go
//     missing.
//
// Everything else on the wire is 32 bits or narrower and stays a number.

export { StreamDecodeError } from './gpu-stream/reader.js';
export { StreamReader, decodeStream } from './gpu-stream/decode.js';
