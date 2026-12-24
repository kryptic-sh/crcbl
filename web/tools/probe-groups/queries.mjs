// Groups AE, AF, AL: occlusion query, pass timestamp, and pass timestamp span.

/**
 * @param {object} ctx Shared driver helpers from `probe-groups.mjs`.
 */
export async function runQueries(ctx) {
  const { page, evaluate, until, check, group, TIMEOUT_MS } = ctx;

  // **THE QUERY GATE, AND THE EVIDENCE FOR THE DIVERGENCE ROW'S KIND.** Since
  // 2026-09-06 `Capability::OcclusionQuery` answers `Support::No` on every
  // backend and `create_query_set` refuses the kind — `crcbl_hal::CommandEncoder`
  // has no begin/end query verb, which `crcbl_hal::NO_OCCLUSION_QUERY_VERB`
  // spells out — and each backend carries an `Unwritten` divergence row for it.
  // This group is what makes WebGPU's row `Unwritten` rather than an
  // `ApiAbsence`: the browser and the replayer serve the whole spine below, so
  // the only missing piece is the seam verb, and that is a measurement rather
  // than a reading of the WebIDL. It writes to the stream directly, because the
  // device would refuse the set; `crates/crcbl-webgpu/src/probe.rs` carries the
  // Rust half of the same argument above `PROBE_OCCLUSION_QUERIES`.
  //
  // WHAT THE ROW CLAIMS, AND IT IS WORTH BEING EXACT: that the API can build a
  // `QueryKind::Occlusion` query set, and nothing more. The seam's whole query
  // vocabulary is the reset, the timestamp write and the resolve, so nothing a
  // caller records through it can ever *write* an occlusion query, here or on
  // any other backend. There is no count to be plausible about, and this group
  // does not pretend there is one.
  //
  // WHAT IT DOES: wasm records a 32-query occlusion set, a `QUERY_RESOLVE`
  // destination filled with a sentinel byte, the seam's `reset_query_set` over
  // the whole range (which WebGPU has no call for and the replayer records
  // nothing for), a `resolve_query_set` over that sentinel, a copy into a
  // host-readable buffer, and the readback — plus a `query_results` ask on the
  // same queries, which the replayer serves through a resolve, a copy and a map
  // of its own because a `GPUQuerySet` has no accessor. The page loop replays it,
  // and the 256 bytes that come back each way say what happened.
  //
  // **THE SENTINEL IS WHAT MAKES THE ZERO MEAN SOMETHING**, and that is the whole
  // design constraint: an unwritten query resolves to zero, and zero is also what
  // an untouched allocation reads as, so "all zero" on its own is the answer a
  // replayer that did nothing would give. Primed, the two readings mean two
  // things and only one is a pass:
  //
  //   every byte zero        the resolve ran, over a set the browser really
  //                          created, and overwrote the sentinel. The only pass.
  //   the sentinel survives  the resolve was dropped or refused. A WebGPU
  //                          validation error is reported out of band and the
  //                          copy still runs, so this is exactly what a refused
  //                          resolve looks like from here.
  //
  // **THE ZERO IS THE IMPLEMENTATION'S, NOT THE SPECIFICATION'S.**
  // `gpuweb/gpuweb#1072` opened the question of whether resolving a never-begun
  // query should be disallowed or should follow D3D12 and Metal in producing 0,
  // and `resolveQuerySet`'s published validation rules — a 256-aligned
  // `destinationOffset`, a `QUERY_RESOLVE` destination, a range inside the set —
  // say nothing about the value. This gate runs under Chromium on all three
  // platforms (`web/run-probe-e2e.sh` says so), so what it asserts is one
  // implementation's answer; a browser that answered otherwise fails here naming
  // the value it gave rather than passing quietly.
  //
  // AND THE SECOND PATH IS NOT A SECOND ASSERTION OF THE FIRST. The readback
  // reads bytes a resolve *wasm recorded* wrote into a buffer wasm owns; the
  // direct read is `Device::query_results`, which reaches the same queries
  // through machinery the replayer builds for itself. Two mechanisms agreeing on
  // one answer is what neither of them alone can say.
  //
  // WHERE IT BELONGS IN THE RUN: **before X**, groups AC and AD's reason exactly.
  // X, Y, Z and AA are expected to fail on Windows because the page has one
  // `GPUDevice` and therefore one queue, and X's stuck canvas readback strands
  // every `mapAsync` queued after it. This group reads bytes back — twice, since
  // the direct read is a `mapAsync` of the replayer's own — so behind X it would
  // be stranded too, and it is not in that platform's `--expect-fail` list. Ahead
  // of X it resolves like AC and AD do, and it makes X no worse: what strands the
  // canvas groups is their own present, not the number of submits before them.
  // Its letter is the next free one rather than its position, because renumbering
  // X onwards would rewrite an `--expect-fail` list that records a measurement.
  group('AE — an occlusion query set is built, resolved and read back');

  // `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_OCCLUSION_*`, spelled out here
  // rather than imported, as every expected value in this file is.
  const PROBE_OCCLUSION_QUERIES = 32;
  const PROBE_OCCLUSION_BYTES = PROBE_OCCLUSION_QUERIES * 8;
  const PROBE_OCCLUSION_SENTINEL = 0xa7;

  const occlusionStart = await evaluate(
    page,
    `(async () => {
     const { startOcclusionProbe } = await import('/engine/gpu-probe.js');
     const { exports } = globalThis.crcbl;
     return { started: startOcclusionProbe({ exports }) };
   })()`
  );
  // Poll across frames exactly as group AC does, and wait for BOTH answers: the
  // readback's poll settles on its own schedule and the direct read settles when
  // the replayer's map does, so a run that took only the first would report on
  // whichever arrived earlier.
  const occlusion = occlusionStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readOcclusionProbe, readOcclusionValues, pollOcclusionProbe,
                   OCCLUSION, OCCLUSION_VALUES } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readOcclusionProbe({ exports, memory: exports.memory });
           if (r.state === OCCLUSION.FAILED || r.state === OCCLUSION.UNDECODABLE) {
             const error = gpu.replayer.takeError();
             return { done: true, state: r.name, error: r.reason || error };
           }
           const v = readOcclusionValues({ exports, memory: exports.memory });
           if (r.state !== OCCLUSION.READY ||
               v.state !== OCCLUSION_VALUES.READY) {
             pollOcclusionProbe({ exports });
             return null;
           }
           // Both are in: classify every byte here rather than shipping 512 of
           // them out. Which of the two readings came back is the whole verdict,
           // so the counts are what crosses — a run that overwrote part of the
           // destination is a different failure from one that overwrote none of
           // it, and the message has to be able to say which.
           const classify = (bytes) => {
             let zero = 0;
             let sentinel = 0;
             let other = 0;
             let firstWrong = -1;
             for (let at = 0; at < bytes.length; at += 1) {
               if (bytes[at] === 0) zero += 1;
               else {
                 if (firstWrong < 0) firstWrong = at;
                 if (bytes[at] === ${PROBE_OCCLUSION_SENTINEL}) sentinel += 1;
                 else other += 1;
               }
             }
             return { len: bytes.length, zero, sentinel, other, firstWrong };
           };
           return {
             done: true,
             state: r.name,
             valuesState: v.name,
             readback: classify(r.bytes),
             values: classify(v.bytes),
             sample: [...r.bytes.slice(0, 8)],
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;
  check(
    'AE',
    'wasm encoded the occlusion setup frame — the set, the sentinel, the reset, the resolve, the copy, the request, and the direct read beside it',
    occlusionStart?.started === true,
    occlusionStart?.started
      ? 'the query set-and-resolve frame is on the stream'
      : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'AE',
    'the resolve reached the destination it named — every resolved byte is zero and none is the sentinel it was primed with',
    occlusion?.done === true &&
      occlusion.readback?.len === PROBE_OCCLUSION_BYTES &&
      occlusion.readback.zero === PROBE_OCCLUSION_BYTES,
    occlusion?.done !== true
      ? `no occlusion readback in ${TIMEOUT_MS} ms — the map never resolved or the reply never reached wasm`
      : occlusion.readback?.zero === PROBE_OCCLUSION_BYTES
        ? `${occlusion.readback.len} bytes, every one zero — the resolve overwrote all ${PROBE_OCCLUSION_QUERIES} queries' worth of the 0x${PROBE_OCCLUSION_SENTINEL.toString(16)} sentinel`
        : `state ${occlusion.state}, ${occlusion.readback?.len ?? 0} bytes: ` +
          `${occlusion.readback?.zero ?? 0} zero, ${occlusion.readback?.sentinel ?? 0} still the sentinel ` +
          '(the resolve was dropped or refused), ' +
          `${occlusion.readback?.other ?? 0} some other value; first wrong at byte ${occlusion.readback?.firstWrong ?? -1} ` +
          `(sample ${JSON.stringify(occlusion.sample)})` +
          `${occlusion.error ? ` — ${occlusion.error}` : ''}`
  );
  check(
    'AE',
    'Device::query_results read the same set the other way and answered the same values — one u64 per query, every one zero',
    occlusion?.done === true &&
      occlusion.values?.len === PROBE_OCCLUSION_BYTES &&
      occlusion.values.zero === PROBE_OCCLUSION_BYTES,
    occlusion?.done !== true
      ? `no direct read in ${TIMEOUT_MS} ms — the replayer's own map never resolved or the reply never reached wasm`
      : occlusion.values?.len === 0
        ? `state ${occlusion.valuesState} with no values, which is the only way a QueryResults reply says the read could not be served${occlusion.error ? ` — ${occlusion.error}` : ''}`
        : occlusion.values?.zero === PROBE_OCCLUSION_BYTES
          ? `${occlusion.values.len} bytes, every one zero — the same answer the resolve wrote, through machinery the replayer built for itself`
          : `state ${occlusion.valuesState}, ${occlusion.values?.len ?? 0} bytes: ` +
            `${occlusion.values?.zero ?? 0} zero, ${occlusion.values?.other ?? 0} something else; ` +
            `first wrong at byte ${occlusion.values?.firstWrong ?? -1}` +
            `${occlusion.error ? ` — ${occlusion.error}` : ''}`
  );

  // **THE TIMESTAMP GATE, AND THE ONLY EXERCISE `Capability::TimestampQuery` HAS
  // ON THIS BACKEND.** Group AE's standing exactly: the native seam suite's
  // `exercise_timestamp_query` holds the other backends to the same declaration
  // and cannot open this one, so without this group the `Support::Yes` is a
  // sentence nothing tests.
  //
  // WHAT IT IS ABOUT. This capability was refused on this backend until the seam
  // moved its timestamps into the pass descriptor, and the reason is worth
  // restating because it is what the checks below are shaped around: WebGPU
  // takes a timestamp **only** through a render or compute pass's
  // `timestampWrites`, and the seam used to have a free-standing
  // `write_timestamp` naming an arbitrary point in the command stream. A set
  // created for a verb that could never reach the browser is a handle a profiler
  // would fill with zeros and report as timings. So the failure this group has
  // to be able to see is not an error — it is **two zeros**.
  //
  // WHAT IT DOES: wasm records a two-query `'timestamp'` set, the seam's reset,
  // an empty compute pass whose descriptor names both queries, a submit, and a
  // `query_results` ask that reads them. The pass is empty on purpose — what is
  // being observed is whether the browser writes the two queries at all, not how
  // long anything took, and a pass with work in it would need a pipeline and a
  // shader the claim does not.
  //
  // WHAT THE VALUES MEAN. An unwritten query resolves to zero by specification,
  // so:
  //
  //   two non-zero ticks     the browser honoured `timestampWrites`. The pass.
  //   two zeros              the descriptor was taken and neither query written
  //                          — the outcome the refusal existed to prevent.
  //   no values at all       the replayer could not serve the read, which is the
  //                          only thing an empty `QueryResults` reply can mean.
  //
  // **THE ORDERING IS ASSERTED AND THE DURATION IS NOT.** `end >= start` is the
  // one relationship a clock obeys whatever it counts. A *strict* inequality is
  // not asserted here although the native suite asserts one, because a browser
  // is free to quantise its timestamp-query results for privacy and an empty
  // pass can then legitimately open and close inside one quantum and report the
  // same tick twice. The native suite times a pass that clears a megabyte on
  // hardware that does not quantise, and asserts the strict form there.
  //
  // WHAT WAS ACTUALLY MEASURED HERE, AND WHAT WAS NOT. Group AL's sweep on
  // 2026-08-23 found **no quantisation on either adapter of the machine it ran
  // on**: over 288 distinct ticks on SwiftShader the greatest common divisor of
  // the gaps between adjacent ones was 1 ns, over 320 on Chromium's
  // `amd rdna-3` every intra-frame value sat on a 40 ns grid, and no empty pass
  // in 152 samples reported zero. Passing
  // `--enable-dawn-features=timestamp_quantization` explicitly changed nothing.
  // **The mechanism was not established** — the suspicion is
  // `--enable-unsafe-webgpu`, which `browserFlags` passes on every platform and
  // every adapter mode, but only the outcome is known, and nothing here should
  // be read as a claim about which toggle decides it. Neither is any of this
  // measured on CI's runners, whose browsers may well quantise; that is why the
  // check below stays non-strict and why group AL compares two spans with each
  // other instead of either with a number.
  //
  // WHERE IT BELONGS IN THE RUN: beside AE and **before X**, for AE's reason —
  // the read is a `mapAsync` of the replayer's own making, so behind X's stuck
  // canvas readback it would be stranded, and it is not in any platform's
  // `--expect-fail` list.
  group('AF — a pass is timed through its own descriptor');

  const timestampStart = await evaluate(
    page,
    `(async () => {
     const { startTimestampProbe, timestampSupported } =
       await import('/engine/gpu-probe.js');
     const { exports } = globalThis.crcbl;
     // Supported first: it is what tells a browser that cannot serve a
     // timestamp set from a request that never happened.
     const supported = timestampSupported({ exports });
     return { supported, started: startTimestampProbe({ exports }) };
   })()`
  );
  const timestamp = timestampStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readTimestampProbe, TIMESTAMP } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readTimestampProbe({ exports, memory: exports.memory });
           if (r.state !== TIMESTAMP.READY) return null;
           // Read the two ticks here rather than shipping the bytes out: a
           // BigInt does not survive the DevTools JSON round trip, so they
           // cross as decimal strings and as the two facts asserted on.
           const view = new DataView(r.bytes.buffer, r.bytes.byteOffset,
                                     r.bytes.byteLength);
           const ticks = [];
           for (let at = 0; at + 8 <= r.bytes.byteLength; at += 8) {
             ticks.push(view.getBigUint64(at, true));
           }
           return {
             done: true,
             state: r.name,
             len: r.bytes.byteLength,
             ticks: ticks.map(String),
             bothNonZero: ticks.length === 2 && ticks.every((t) => t !== 0n),
             ordered: ticks.length === 2 && ticks[1] >= ticks[0],
             delta: ticks.length === 2 ? String(ticks[1] - ticks[0]) : null,
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;
  // **A BROWSER WITHOUT `timestamp-query` OWES THIS GROUP NOTHING.** The
  // capability is `NotOnThisDevice` there, which the seam treats as an honest
  // answer and not a refusal the backend chose — and CI's macOS runner is
  // exactly that browser, on a paravirtual Metal device that advertises no
  // counter set. Failing it would report a device's limit as this page's bug.
  //
  // The checks below keep their teeth everywhere the feature exists, which is
  // both other platforms this job runs on: SwiftShader grants it on Linux and
  // on Windows, and those two arms are what red-checking this group proves out.
  // A browser that grants the feature and then writes nothing still fails.
  const timestampAbsent = timestampStart?.supported === false;
  const absentDetail =
    "this browser opened a device without 'timestamp-query', so the capability " +
    'is NotOnThisDevice here and there is nothing to hold it to';
  check(
    'AF',
    "wasm encoded the timed frame — a 'timestamp' query set, the reset, and a compute pass naming both of its queries",
    timestampStart?.started === true || timestampAbsent,
    timestampStart?.started
      ? 'the timed pass and the read of its two queries are on the stream'
      : timestampStart?.supported === false
        ? "this browser opened a device without 'timestamp-query', so no GPUQuerySet of that " +
          'type could exist — the capability is declared NotOnThisDevice here and there is ' +
          'nothing this page can hold it to'
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'AF',
    'the browser wrote both queries the pass named — two ticks, and neither of them the zero an unwritten query resolves to',
    timestampAbsent ||
      (timestamp?.done === true &&
        timestamp.len === 16 &&
        timestamp.bothNonZero),
    timestampAbsent
      ? absentDetail
      : timestamp?.done !== true
        ? `no answer in ${TIMEOUT_MS} ms — the replayer's own map never resolved or the reply never reached wasm`
        : timestamp.len === 0
          ? `state ${timestamp.state} with no values, which is the only way a QueryResults reply says the read could not be served${timestamp.error ? ` — ${timestamp.error}` : ''}`
          : timestamp.bothNonZero
            ? `${timestamp.ticks[0]} then ${timestamp.ticks[1]}`
            : `the pass reported ${JSON.stringify(timestamp.ticks)} — a zero is a query nothing wrote, ` +
              'which is a pass whose timestampWrites were accepted and dropped' +
              `${timestamp.error ? ` — ${timestamp.error}` : ''}`
  );
  check(
    'AF',
    'and the closing tick is not before the opening one, so the two came from a clock',
    timestampAbsent || (timestamp?.done === true && timestamp.ordered),
    timestampAbsent
      ? absentDetail
      : timestamp?.done !== true
        ? 'no ticks to order'
        : timestamp.ordered
          ? `${timestamp.delta} ns between the two boundaries of an empty pass` +
            ' (a browser reports nanoseconds, quantised)'
          : `the pass opened at ${timestamp.ticks?.[0]} and closed at ${timestamp.ticks?.[1]}, ` +
            'which is a clock running backwards or two queries read in the wrong order'
  );

  // **THE CONTRAST GATE FOR `Features::TIMESTAMP_QUERY`, AND THE ONLY EXERCISE
  // ANYWHERE SHOWING THAT ITS NUMBERS TRACK WORK.** Group AF establishes that
  // the browser writes the two queries a pass names. It cannot go on to ask what
  // the *difference* between two ticks means, because it has one difference and
  // nothing to hold it against — so until this group the capability was declared
  // on the strength of two ticks that were merely present and ordered.
  //
  // WHAT IT DOES: wasm submits two submissions, each holding a run of empty
  // compute passes and a run of passes that dispatch PASS_SPAN_WORKGROUPS
  // workgroups of a dependent-arithmetic loop, every one timed through its own
  // descriptor — then reads every boundary back with one `query_results`. The
  // two kinds of pass differ in the dispatch and in nothing else: same label,
  // same set, same submission, adjacent in the same command buffer.
  //
  // **THE CLAIM IS A SEPARATION, NOT A DURATION, AND THAT IS THE WHOLE DESIGN.**
  // No nanosecond constant enters any assertion here. Every busy span is held
  // against every idle span *from the same frame*, so the two sides come off one
  // clock and a browser that rounds its timestamps for privacy rounds both. An
  // absolute figure — "at least a microsecond", "never zero" — would be a claim
  // about a browser's quantisation wearing this seam's clothes, and the empty
  // passes are exactly where a coarse quantiser lands on zero.
  //
  // WHAT WAS MEASURED, AND WHERE THE RUNG COMES FROM. Swept on 2026-08-23 over
  // workgroup counts 0…65535, eight passes of each kind per rung, on the two
  // adapters of one developer machine. At 4096 workgroups the smallest busy span
  // beat the largest idle span by **229×** on the hardware adapter (Chromium's
  // `amd rdna-3`, an RX 7900 XTX: idle 3360–3440 ns, busy 788040–789600 ns) and
  // by **38297×** on SwiftShader (idle 251–2705 ns, busy 103593401–109525860
  // ns). Those figures are the evidence for choosing 4096 and are checked by
  // nothing — the assertion compares the two sides and names no number. The rung
  // above it, 16384, buys a fatter hardware margin and costs SwiftShader 4.6 s
  // of wall clock, which is the wrong trade for the runner CI's Linux job has.
  //
  // **THE QUANTISATION ON CI'S RUNNERS IS UNMEASURED.** The same sweep found
  // none on either adapter it ran on — see group AF's comment for the numbers
  // and for what that does not establish — but those are two adapters on one
  // machine. A runner whose browser *does* quantise still passes the separation
  // check, because rounding moves both sides; what stops describing that runner
  // is the pair of margins above. The checks are the claim, the margins are
  // provenance, and nobody has read the margins off a runner.
  //
  // WHICH RUNNER TAKES WHICH BRANCH, read off the Pages run of `ab706a0` on
  // 2026-08-23 rather than reasoned about: **macOS opens a device without
  // `timestamp-query` and takes the absent branch every run**, Windows opens one
  // with it and takes the present branch, and Linux runs SwiftShader, which
  // grants it. That is a fact about runner images and about the Apple
  // Paravirtual device behind them, so it is dated — `ci.yml` already records
  // that macOS runner images differ between versions on exactly this kind of
  // question.
  //
  // Which is why the absent branch below is a **check and not an excuse**. It is
  // load-bearing here in a way group AK's is not: taken on a third of the
  // matrix, every run.
  //
  // WHERE IT BELONGS IN THE RUN: beside AF and **before X**, for AF's reason —
  // the read is a `mapAsync` of the replayer's own making, so behind X's stuck
  // canvas readback it would be stranded.
  group('AL — a pass that dispatches work outlasts the empty one beside it');

  // How many workgroups each busy pass dispatches. The one number in this group
  // chosen from a measurement rather than from an argument — see the block
  // above — and it is the driver's rather than wasm's for the reason
  // PROBE_BUFFER_BYTES is: a count fixed in `probe.rs` would be a constant
  // checked against itself.
  const PASS_SPAN_WORKGROUPS = 4096;

  const passSpanStart = await evaluate(
    page,
    `(async () => {
     const { startPassSpanProbe, passSpanSupported } =
       await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     // Supported first: it is what tells a device that withheld the feature
     // from a request that never happened.
     const supported = passSpanSupported({ exports });
     // **THE ABSENT BRANCH'S OWN CLAIM.** Ask the real device for the object
     // this whole probe is built on, inside a validation scope so the answer is
     // caught rather than reported as an uncaptured error. What a device without
     // the feature refuses is a 'timestamp' set of *any* size, so the smallest
     // one is what is asked for — the two-query set group AF creates. Either way
     // this is the browser answering, not wasm.
     const device = gpu.replayer.device;
     let refusal = null;
     let asked = false;
     if (device) {
       asked = true;
       device.pushErrorScope('validation');
       let set = null;
       try {
         set = device.createQuerySet({ type: 'timestamp', count: 2 });
       } catch (error) {
         refusal = String(error?.message ?? error);
       }
       const scoped = await device.popErrorScope();
       if (scoped) refusal = scoped.message;
       try {
         set?.destroy();
       } catch {
         // An invalid query set may refuse to be destroyed; it is going away
         // with the device either way and this is not what is under test.
       }
     }
     return {
       supported,
       asked,
       refusal,
       started: startPassSpanProbe({
         exports,
         workgroups: ${PASS_SPAN_WORKGROUPS},
       }),
     };
   })()`
  );
  const passSpan = passSpanStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(async () => {
           const { readPassSpanProbe, PASS_SPAN } =
             await import('/engine/gpu-probe.js');
           const { exports, gpu } = globalThis.crcbl;
           const r = readPassSpanProbe({ exports, memory: exports.memory });
           if (r.state !== PASS_SPAN.READY) return null;
           // Decimal strings, for group AF's reason: a BigInt does not survive
           // the DevTools JSON round trip.
           const view = new DataView(r.bytes.buffer, r.bytes.byteOffset,
                                     r.bytes.byteLength);
           const ticks = [];
           for (let at = 0; at + 8 <= r.bytes.byteLength; at += 8) {
             ticks.push(view.getBigUint64(at, true));
           }
           return {
             done: true,
             state: r.name,
             len: r.bytes.byteLength,
             ticks: ticks.map(String),
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;

  // The layout `probe_pass_span_query` lays down, read back: four runs in encode
  // order — the first submission's empty passes, its busy ones, then the second
  // submission's two runs — each holding one pair of boundaries per pass. Every
  // count comes off the array's own length, so nothing here restates a constant
  // `probe.rs` owns, and a probe that came back with a different number of
  // queries is read as the layout it actually sent.
  const PASS_SPAN_RUNS = [
    'submit 0 idle',
    'submit 0 busy',
    'submit 1 idle',
    'submit 1 busy',
  ];
  /** @param {{ ticks: Array<string> } | null} answer */
  function passSpanReading(answer) {
    if (answer?.done !== true || answer.ticks.length === 0) return null;
    const values = answer.ticks.map((tick) => BigInt(tick));
    if (values.length % (PASS_SPAN_RUNS.length * 2) !== 0) return null;
    const perRun = values.length / PASS_SPAN_RUNS.length;
    const idle = [];
    const busy = [];
    PASS_SPAN_RUNS.forEach((name, run) => {
      const slice = values.slice(run * perRun, (run + 1) * perRun);
      const spans = name.endsWith('busy') ? busy : idle;
      for (let at = 0; at + 1 < slice.length; at += 2) {
        spans.push(slice[at + 1] - slice[at]);
      }
    });
    // Non-decreasing over the WHOLE array, which is what makes this one claim
    // cover three things at once: the two boundaries of each pass, consecutive
    // passes inside a submission, and the submission boundary in the middle.
    let ordered = true;
    let firstBackwards = -1;
    for (let at = 1; at < values.length; at += 1) {
      if (values[at] < values[at - 1] && ordered) {
        ordered = false;
        firstBackwards = at;
      }
    }
    const max = (list) => list.reduce((a, b) => (b > a ? b : a));
    const min = (list) => list.reduce((a, b) => (b < a ? b : a));
    return {
      values,
      idle,
      busy,
      ordered,
      firstBackwards,
      idleMax: max(idle),
      idleMin: min(idle),
      busyMax: max(busy),
      busyMin: min(busy),
      separated: min(busy) > max(idle),
    };
  }
  const passSpanRead = passSpanReading(passSpan);

  // A browser without `timestamp-query` cannot be held to the two measurement
  // checks — there is no set to time a pass with — and CI's macOS runner is that
  // browser on every run. What it *is* held to is the last check in this group,
  // which runs everywhere and can fail on either side.
  const passSpanAbsent = passSpanStart?.supported === false;
  const passSpanAbsentDetail =
    "this browser opened a device without 'timestamp-query', so there is no " +
    'timestamp set to time a pass with — the last check in this group is what ' +
    'holds that answer to the browser rather than excusing it';
  check(
    'AL',
    'wasm encoded the measuring frame — two submissions, each of empty compute passes and passes that dispatch a loop, every one timed through its own descriptor',
    passSpanStart?.started === true || passSpanAbsent,
    passSpanStart?.started
      ? `the ${PASS_SPAN_WORKGROUPS}-workgroup frame and the read of every boundary are on the stream`
      : passSpanAbsent
        ? passSpanAbsentDetail
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'AL',
    'the browser timed the work — every pass that dispatched the loop spans more of its own clock than every empty pass in the same frame',
    passSpanAbsent || passSpanRead?.separated === true,
    passSpanAbsent
      ? passSpanAbsentDetail
      : passSpan?.done !== true
        ? `no answer in ${TIMEOUT_MS} ms — the replayer's own map never resolved or the reply never reached wasm`
        : passSpanRead === null
          ? `state ${passSpan.state} with ${passSpan.len} bytes, which is neither a whole set of boundaries nor a read this page can lay out${passSpan.error ? ` — ${passSpan.error}` : ''}`
          : passSpanRead.separated
            ? `${passSpanRead.busy.length} busy passes span ${passSpanRead.busyMin}–${passSpanRead.busyMax} and ${passSpanRead.idle.length} empty ones ${passSpanRead.idleMin}–${passSpanRead.idleMax}, so the smallest measured piece of work is ${passSpanRead.busyMin / passSpanRead.idleMax}× the largest measured piece of nothing`
            : `busy spans ${passSpanRead.busyMin}–${passSpanRead.busyMax} against empty ones ${passSpanRead.idleMin}–${passSpanRead.idleMax} — the two overlap, which is a clock that did not resolve the dispatch or a dispatch that did not happen` +
              `${passSpan.error ? ` — ${passSpan.error}` : ''}`
  );
  check(
    'AL',
    'and no boundary is before the one recorded ahead of it — across the two of a pass, across consecutive passes, and across the submission in the middle',
    passSpanAbsent || passSpanRead?.ordered === true,
    passSpanAbsent
      ? passSpanAbsentDetail
      : passSpanRead === null
        ? 'no boundaries to order'
        : passSpanRead.ordered
          ? `${passSpanRead.values.length} boundaries rise from ${passSpanRead.values[0]} to ${passSpanRead.values.at(-1)}, over two submissions`
          : `boundary ${passSpanRead.firstBackwards} reads ${passSpanRead.values[passSpanRead.firstBackwards]} after ${passSpanRead.values[passSpanRead.firstBackwards - 1]}, which is a clock running backwards or a set read in the wrong order`
  );
  // **THE CHECK THAT MAKES THE ABSENT BRANCH A CHECK**, on group AK's terms —
  // and unlike AK's, this one has a runner that really takes the absent side:
  // macOS, every run, as of the date in the block above. Every platform runs it
  // and it can fail on either side: a device that lacks the feature must refuse
  // the query set this probe is built on, and a device that has it must not. It
  // is what stops "not supported here" arriving as "passed".
  const passSpanRefused =
    passSpanStart?.refusal !== null && passSpanStart?.refusal !== undefined;
  check(
    'AL',
    "the browser's own answer about a 'timestamp' query set is the one wasm acted on — the real device refuses one where the feature is absent and accepts one where it is present",
    passSpanStart?.asked === true &&
      passSpanRefused === !passSpanStart?.supported,
    passSpanStart?.asked !== true
      ? 'no GPUDevice to ask — the replayer has not opened one, so this proves nothing and ' +
          'fails rather than being skipped'
      : passSpanRefused === !passSpanStart?.supported
        ? passSpanStart.supported
          ? 'the device has the feature, wasm encoded the frame, and createQuerySet accepted a ' +
            "'timestamp' set with no validation error"
          : 'the device lacks the feature, wasm encoded nothing, and createQuerySet was refused ' +
            `by the browser — ${passSpanStart.refusal}`
        : passSpanStart.supported
          ? 'wasm reports the device HAS timestamp-query and the browser refused a timestamp ' +
            `query set anyway — ${passSpanStart.refusal}`
          : 'wasm reports the device WITHOUT timestamp-query and the browser created a ' +
            'timestamp query set regardless, so the probe skipped a frame this device could ' +
            'have run — which is exactly the shape that reads as covered while proving nothing'
  );
}
