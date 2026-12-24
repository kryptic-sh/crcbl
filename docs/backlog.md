# Backlog

Being moved to [backlog/](backlog/README.md), part by part; what is still here
has not been moved.

What was raised and not finished. A changelog says what shipped; this says what
did not, and why. Delete an entry when it ships — `git log` is the history.

## Two deferred backends keep their own copy of the image rules (2026-08-24)

`crcbl-mtl` (`device.rs`) and `crcbl-dx12` (`validate.rs`) still carry their own
copy of the image rules instead of calling `ImageDesc::check`; both backends are
DEFERRED, so consolidating them is one slice per backend when work resumes. The
audit that found how the copies had drifted is in docs/notes/backends.md under
the same heading.

**Until then there is no agnostic test for the image rules**, and that is the
real cost. One asserting the shared wording would redden `crcbl-mtl` and
`crcbl-dx12`; one asserting only `InvalidDescriptor` would still redden them on
the mip case, because neither refuses it. So the rules are covered against the
null backend, `crcbl-webgpu` and `crcbl-vk` separately, and the suite that
exists to stop exactly this kind of divergence cannot yet be pointed at them.

## The browser leak check watches occupancy, not just totals (2026-08-24)

Check I in `web/tools/browser-e2e.mjs` now asks whether a kind climbs across
every one of four windows rather than one. Three false failures on two demos,
the ring arithmetic that explains each, and the per-kind ceilings that were
declined are in docs/notes/browser.md under the same heading. What is left to
decide and build:

**What the "better fix" actually costs, read 2026-09-02 before starting it.**
This entry and the code both name it as `liveObjects()` reporting each kind's
bound. That is harder than it sounds: `liveObjects` is `Replayer#liveObjects` in
`web/engine/gpu-replay.js`, and it works by walking `Replayer.prototype`'s
getters for `HandleTable`s and reporting `table.size`. **The replayer has no
idea what a bound is** — `CullStatsRing`'s depth is an engine fact on the wasm
side, and nothing in the command stream declares it. So that fix needs a new
channel from the engine to the page saying "this kind is bounded at N", which is
a change to the stream's contract, not a change to a JS check.

**There is a cheaper discriminator, and this file already argues for it.** The
comment above the constants says a leak that mints one object per frame "moves
the count by the window size". That is the separation, and it needs no engine
constants at all: a **ring** is bounded by its depth, which is single digits,
while a **leak** grows by roughly `FRAMES_WATCHED` per window. So a rule like
"flag only a kind whose total growth reaches the window size" excludes every
ring by construction — six can never reach twenty — and still trips instantly on
the acquire-path leak this check was written for, which climbs at 581 per
second.

The trade is real and should be weighed rather than assumed: today's rule
catches _any_ monotone growth, so it would also catch a leak slower than one
object per frame, and a magnitude rule would not. A combined rule — monotone
across every window **and** total growth of at least the window size — keeps
most of that and still excludes rings. Not built; the choice between "declare
the bound properly" and "separate by magnitude" is the thing to decide first.

**This is the third occurrence, which is the trigger this entry set for the
better fix.** It says a per-kind bound reported by the engine is "worth doing
only if a second question wants the same thing" — three false failures on two
demos is that. A `liveObjects()` that carried each kind's own ceiling would let
the check compare against the bound directly rather than inferring saturation
from the shape of a curve, and would not need a window count tuned against CI
load at all. Adding a window is a stopgap and should be labelled one.

Not fixed, and the reason this took a bisect to see: **`liveObjects()` reports
totals with no way to say which kinds are ring-shaped.** A kind that carried its
own bound would let the check compare against it directly instead of inferring
from the shape of the curve. Worth doing only if a second question wants the
same thing.

## The WSI swapchain-format check has no e2e, and WebGPU has no check (2026-08-24)

`SwapchainDesc::format` "must be one of `SurfaceCaps::formats`" is now refused
by `crcbl-vk` on both its paths (`check_swapchain_format` in
`crcbl-vk/src/swapchain.rs`, called from `build_offscreen_ring` and from
`build_swapchain`), joining the null, Metal and D3D12 backends. Two gaps are
left, and neither is a bug in what shipped:

- **The WSI call site is not reached by any test.** The agnostic
  `a_swapchain_format_the_surface_does_not_offer_is_refused` in
  `crates/crcbl/tests/hal_seam_e2e.rs` runs against an offscreen surface,
  because that suite is offscreen by construction; `run-wayland-e2e.sh` and
  `run-x11-e2e.sh` do reach a real surface but only ever with a format that
  passes. So the shared helper is unit-tested
  (`a_format_the_surface_does_not_offer_is_refused_by_name`) and the WSI arm is
  one line calling it against `surface_formats`, the same function
  `build_surface_caps` uses — which is why it was extracted rather than
  re-derived. Covering it properly means a windowed harness that asks for a
  format it knows the surface lacks, which is a new mode on those scripts.

## What the three `crcbl-shell` fixes left uncovered (2026-08-23)

The X11 `wait_events` sleep, the Wayland `global_remove` gap and the uncapped
clipboard copies are fixed. Four things around them are not, and the first is a
correction a later reader needs.

- **The X11 mechanism needs its round-trip clause.** A burst on its own does
  _not_ reach the bug: libxcb reads the socket a buffer at a time, so the
  remainder stays _on the socket_ where a descriptor poll finds it. It takes a
  **round trip** — libxcb queues every event it reads on the way to a reply — to
  get more than a pump's worth decoded at once. Measured: with the round trip
  and without the fix, `wait_events(Some(2s))` slept 2.002 s. The e2e test
  carries the round trip for that reason, and a reader who drops it will
  conclude the bug is unreachable.
- **The `SourceSend` cap is covered end to end now**, by
  `a_peer_asking_past_the_pending_write_cap_is_answered_with_nothing`: a second
  `Session` issues `MAX_PENDING_CLIPBOARD_WRITES + 1` reads before either client
  pumps, and the assertions are the bytes the peer gets back — every accepted
  one whole, the refused one an empty `Bytes` (not `Empty`, not `Unavailable`)
  arriving before any full one, and a paste after the storm whole again. What it
  still does not reach: a peer asking hundreds past the cap, a storm mixing mime
  types, this cap pressed together with `Offer::MAX_OFFER_MIMES` or
  `Device::MAX_PENDING_OFFERS`.

  **The same audit on the X11 side found a defect rather than a gap**, now
  fixed: `convert_target` pushed an `INCR` transfer — a full copy of the offer —
  onto `X11Shell::writes` with no cap, and one `MULTIPLE` request could start
  one per `ATOM_PAIR`, a list bounded only by `MAX_BYTES`.
  `selection::MAX_PENDING_WRITES` caps it at eight and
  `a_requestor_asking_past_the_pending_write_cap_is_refused_rather_than_held`
  drives cap + 1 pairs at a 300 KB offer. What that leaves:
  - **`answer_multiple`'s pair list is still bounded only by `MAX_BYTES`**, so a
    peer can force a 64 MiB `GetProperty` and its `Vec<u32>` copy per request.
    Transient — freed when the call returns — and ICCCM says nothing about what
    an owner should do with pairs past a cap, so capping it needs a policy
    decision rather than a patch. Untested.
  - The incoming `TARGETS` list is the same shape, and `choose_target` scans it
    linearly per candidate.
  - **The cap is global, not per requestor**, on both backends: one greedy peer
    can hold all eight slots and get a well-behaved peer refused until the
    timeout. The refusal is an answer, so a retry works; nothing tests the
    retry.
  - The plain (non-`MULTIPLE`) repetition is not driven — the harness peer
    tracks one outstanding read — and the requestor-vanishes-mid-`INCR` reaping
    path is read and reasoned rather than exercised.

  Two premises hold the Wayland test up and both were shown load-bearing by
  sabotage: the payload must exceed a pipe (64 KiB — a small one completes on
  the owner's first pass and frees the slot, and the test then fails with the
  refused request carrying bytes), and the two `roundtrip`s are what make the
  order between the connections a fact rather than a race.

- **The compositor half of a withdrawal is unexercised.** sway removes nothing
  but `wl_output` and `wl_seat`, so the e2e test pushes the two registry events
  into the decoded queue itself; the proxies, the rebind and the compositor's
  reply are real, and only libwayland's decoding of those two events is skipped.
  A full test needs a scriptable compositor.
- **Latched caps stay stale after a withdrawal.** `POINTER_LOCK`, `DRAG_DROP`
  and friends stay set while the global is gone, and those calls quietly do
  nothing — the same as the inert proxy did before. `withdraw_singleton`'s doc
  says so. Not fixed because the seam requires a capability set that does not
  move under a caller; changing that is a seam decision, not a backend one.

## The 2026-08-01 full-workspace review, aggregated (2026-08-22)

The review document is deleted and everything from it that survived verification
against the tree is here. Nothing above Low severity is still live; the intro,
the findings that became documented decisions, and the account of what the
aggregation itself verified are in docs/notes/process.md under the same heading.

### What is still live, all Low

- **`fill_audio` still writes only the front pair on a wider device**
  (`crates/crcbl-audio/src/lib.rs`). No longer silent — `AudioStream::open`
  warns with the channel count and how many stay quiet, the docs say why, and
  `a_wider_device_gets_the_stereo_pair_and_documented_silence` pins it — but a
  5.1 or 7.1 output still plays a stereo image with four dead speakers. Real
  fan-out is a **decision, not an omission**: `cpal` reports a channel _count_
  and no layout, so nothing in the process knows which index is the centre or
  the LFE. Doing it properly means either a platform-specific layout query
  (`WAVEFORMATEXTENSIBLE`'s channel mask on Windows,
  `kAudioDevicePropertyPreferredChannelLayout` on macOS, ALSA/PulseAudio channel
  maps on Linux) or a user-facing speaker-layout setting the mixer pans into.
  Nobody has asked for surround yet.
- **X11 monitor enumeration is unexercised on any harness here.** The per-CRTC
  screen-resources round trip is gone — `read_crtcs` harvests the mode table
  from the reply it already holds, and the refresh arithmetic is a pure function
  with tests — but under Xvfb the RandR path is never taken at all:
  `enumerate_monitors` falls back to the single `screen` monitor with a zero
  refresh, so nothing in `read_crtcs`, `read_output_name` or the mode lookup
  runs in the x11 e2e. Exercising it needs an X server with a RandR provider
  that reports CRTCs, which no harness here has.

- **`optimal_buffer_copy_offset_alignment` is read by nothing**
  (`crates/crcbl-hal/src/caps.rs`), which is correct rather than a gap: it is a
  preference, not a ceiling, and a copy that ignores it is slower and never
  wrong. What would use it is a staging allocator that rounds each copy's offset
  up to it; nothing does. The two range limits beside it are enforced now, in
  the null backend and in `crcbl-vk`.
- Assorted DRY/YAGNI survivors: `destroy_offer(&data::Offer)` taking a
  throwaway; `crcbl-vk`'s three independent teardown sweeps (`destroy_trash`,
  `Drop`, `build_swapchain`'s `unwind`) — note the _bug_ under that bullet is
  fixed by `take_owned`; `crcbl-hal`'s hand-written handle marker/alias pairs
  and `ObjectKind`'s three parallel lists;
  `ConditionSimulator::send_reliable`/`send_unreliable`;
  `RenderGraph::physical_buffer_count` (now zero callers, not even tests);
  `AudioEvent::range`; the inert `Schedule::debug_draw` path; the discarded
  `_start_tick` in `FileTransport::open` (`crcbl-store/src/replay.rs`);
  `ClipboardContent::into_bytes`. **Two names this bullet used to carry did not
  resolve** and were dropped 2026-08-23: a Wayland `data_device_mut` chain,
  which has never appeared in a `.rs` file in this repository's history, and
  `ReplayReader`, which does not exist — `replay.rs` defines `ReplayWriter` and
  `FileTransport`. A citation that sends a reader to nothing is worse than no
  citation, because it reads as verified.
- **Five wall-clock `thread::sleep` timing assertions**
  (`crates/crcbl-net/src/condition.rs`) will flake on a loaded runner.

### Caveats worth keeping

- **The 24 `crcbl-wgpu` findings are DEAD, not fixed.** That crate was deleted
  (`6b5e17a`). `crcbl-webgpu` is a different design — a command-stream encoder
  with a JS mirror, not a `wgpu` hal impl — so none of them transfer. Two
  otherwise-live findings elsewhere cited `crcbl-wgpu` paths as their
  counter-example; both are fixed anyway.
- **A grep by name is not proof of deletion.** The review's own citations outran
  two renames: `mime_for_target` moved from `xselection.rs` into `Atoms`, and
  `X11Shell::pointer_button` became `keys::button` + `evdev_of`. Both read as
  removals to a name search and are not.
- **Nothing in the review was wrong when it was written**, as far as three
  independent passes could reconstruct — several fixes restate the original bug
  almost verbatim in a comment, which is unusually good corroboration for a
  review of that size.
- **Not re-checked**: `query.rs`'s absolute-`f64::EPSILON` parallelism threshold
  (the original site is gone, but `solve_quadratic` still tests
  `a <= f64::EPSILON`, so the scale-dependence class may survive under a new
  name), the `add_collider_to_world`/`sync_collider_from_cached` destructure,
  and `PhysicsWorld::closest_hit`/`closest_swept`, verified at symbol level
  only.

## Steamworks: four decisions, all taken (2026-08-22, settled 2026-09-23)

**All four are answered and built; nothing here waits on the user.** The first
option trees are in `docs/notes/simulation.md` under this heading, and the rules
that came out of them, with every other call the plan defaulted and its
alternative, in `docs/notes/backends.md` under _What the deleted 42-steam plan
left behind_. The open Steam work is the entry _Steamworks: every slice but 13
built and merged, nothing verified against Steam_. As they stand:

- **The binding route: hand-written flat-API declarations, loaded at runtime,
  with a drift gate** (ratified 2026-09-06), not `steamworks-rs`. The gate reads
  the SDK's **header text**, not `steam_api.json` as the 2026-09-06 wording had
  it — the JSON lacks the lifecycle functions, `CallbackMsg_t` and every size —
  so no JSON dependency was added. It runs locally only; CI never fetches the
  SDK.
- **Cloud: the `ISteamRemoteStorage` backend is required** (EW, 2026-09-22),
  overriding the ratified "Auto-Cloud first": the Steam client resolves an
  Auto-Cloud conflict in its own dialog before launch and tells the game
  nothing, and EW needs the conflict surfaced. That was the ratification's own
  trigger ("only if per-file control … is wanted"). Built as `SteamCloudStorage`
  over the backend-neutral `crcbl_store::synced`.
- **Steam Input is in scope** (2026-09-22), reversing "only if the Deck is
  targeted": it feeds the shared gamepad seam as the same `GamepadEvent`s a
  native backend produces, not `Binding::Virtual`, which is the
  on-screen-control path.
- **No app id of crcbl's own** (the user, 2026-09-23): crcbl tests on 480
  (Spacewar) permanently, with mechanism-only smoke tests that never assert a
  value read back, since 480's data is shared by everyone. The owner does not
  plan to publish crcbl on Steam; per-app configuration — achievements, stats,
  Auto-Cloud, rich presence, depots — belongs to a game that ships with crcbl,
  under its own app id.

**History, kept so it is not misread.** 2026-08-30 deferred all four "until
Steam is in scope"; 2026-09-06 ratified the plan's defaults and kept them
deferred; 2026-09-22 brought "the full Steam API" into scope and changed the
cloud and input answers above. The plan's early doubt whether SDK 1.64 existed
is settled: the Steamworks.NET mirror moved to 1.64 on 2026-03-13 and to 1.65 on
2026-07-26 (1.65a on 2026-08-07), and every declaration is read from the 1.65
mirror. What is still unverified is the same mirror standing in for Valve's
login-gated zip; re-reading from a real SDK is the drift-gate gap in the open
entry.

## Four source files are past the size where anyone can hold them (2026-08-22)

Measured with `git ls-files '*.rs' | xargs wc -l`, not estimated. Re-measured
2026-09-02, and **the ordering has changed**:
`crates/crcbl-render/src/forward.rs` and `crates/crcbl/src/engine.rs` have each
grown by roughly half again and both now sit above
`crates/crcbl-dx12/src/device.rs`, which is the one file this entry used to
excuse because `crcbl-dx12` is DEFERRED. That excuse now covers the smallest of
the four. `crates/crcbl-webgpu/src/probe.rs` is still the largest, but only just
— `forward.rs` is within a few per cent of it now.
`crates/crcbl/tests/hal_seam_e2e.rs` and `apps/horde/src/game.rs` have since
joined the same size class.

**`engine.rs`'s and `screenshot.rs`'s splits are in
[plan 65](plan/65-file-splits-engine.md),** `forward.rs`'s in
[plan 64](plan/64-file-splits-render.md), and `device.rs`'s and
`hal_seam_e2e.rs`'s in [plan 66](plan/66-file-splits-native-gpu.md). `probe.rs`
has an argument attached, below.

**`probe.rs`'s split-or-delete question is answered in
[plan 63](plan/63-file-splits-webgpu.md), and waits for the owner.** It reads
who calls what: every export is driven by the probe gate, so the plan splits the
file and deletes only its copy of `SurfaceCapsProbe`.

## What the windowed swapchain e2e still does not reach (2026-08-22)

`crates/crcbl/tests/windowed_e2e.rs` closes the gap `hal_seam_e2e.rs` admitted
in its own doc — that the windowed path was "covered only by each backend's own
unit tests over a fabricated `SurfaceCaps`". It puts a real `crcbl-vk` swapchain
on a real X11 window and asserts at the seam: the surface reports a
`current_extent` where the offscreen ring reports `None`, the acquired frame
carries both semaphores where the offscreen arm returns neither, the extent is
clamped rather than echoed, a run longer than the ring rotates through its
images with a clean validation report, and a resize from outside forces a
reconfigure at the new size.

The clamp assertion is the one that could only be made here, and the claim under
it was measured rather than assumed: with the clamp sabotaged the layer printed
`currentExtent = (640, 480), minImageExtent = (640, 480), maxImageExtent = (640, 480)`
— the single legal point X11 reports, confirmed by `vulkaninfo` on the same
display.

Four things it does **not** reach:

- **`VkPresentIdKHR` is still unreached, on this hardware and on CI's.** The
  fixture wires the chain — a `present_id` on every present and a
  `wait_until_presented` behind it — but llvmpipe under Xvfb offers no
  `VK_KHR_present_wait`, so the device never gets `Features::PRESENT_FEEDBACK`
  and `crcbl-vk`'s `present` skips the `push_next`. The suite prints
  `present feedback unavailable, so presents go unnumbered` on every run, so the
  gap is visible rather than silent. Closing it needs a driver that advertises
  the extension, and none is reachable from CI.
- **`pending_suboptimal` is not asserted.** Nothing in these runs produces
  `VK_SUBOPTIMAL_KHR`: the resize test reconfigures at the shell's new size
  immediately, so no acquire lands on a surface that has moved. Provoking it
  means presenting to a swapchain whose surface has already resized and racing
  the server, which was judged not worth a flaky assertion.
- **`SurfaceError::OutOfDate` recovery is not exercised.** `Windowed::acquire`
  panics naming the error rather than reconfiguring and retrying, deliberately:
  every acquire in the file is made where the fixture has already established
  that window and swapchain agree, so an `OutOfDate` there is a finding, not a
  condition to handle.
- **The per-slot acquire fence is observed only through the validation layer.**
  Nothing at the seam says "the fence was waited on". The 32-frame run is what
  makes the slot reuse happen at all — it is dead code on any run shorter than
  the image count — and the clean report is what would catch it going wrong.

## What the windowed-sample gate does not reach (2026-08-22)

`tools/run-samples-windowed.sh` closes the "no sample has ever been run in a
window" gap: every windowed sample runs without `--headless` on `crcbl-vk` under
Xvfb, and the summary line it prints on exit is the assertion — frames, shell,
extent, effective mode. Red-checked by forcing `--headless`, which the shell
assertion catches; note that the frame count and the extent both still matched,
so that assertion is the only thing standing between this gate and a run that
opened no window at all.

What it does **not** reach, stated rather than left to be discovered:

- **Windowed-only, `vk`-only, one pass.** No `--fullscreen`, no F11, no window
  manager, no null backend. `run-x11-e2e.sh` covers those shapes for the
  `sandbox` and for nothing else, so a sample whose fullscreen path broke would
  still fail no job.
- **`sandbox` stays out on purpose**: `run-x11-e2e.sh` already drives it
  windowed and asserts more of it.
- **The model `viewer` opens is a generated triangle, not a real-world `.glb`.**
  `crcbl-scene`'s `gltf-fixture` feature writes the same one-triangle document
  that crate's own tests import — no textures, no skins, no animations, no
  `MSFT_lod`, one material. So the gate proves `viewer` reaches a swapchain on
  X11 with a document loaded, and proves nothing about the Blender, Sketchfab
  and Khronos files the sample exists for.
- **Nothing `viewer` is actually for is exercised.** No orbit, no `I` listing,
  no `W`/`N` views, no F11, no re-export watch: it runs the same fixed frame
  count every other sample in the gate does and exits.
- **In CI the adapter is still lavapipe, not a real one.** Under Xvfb Mesa
  reports no DRI3, a hardware driver refuses to present and the run falls back
  to `llvmpipe`, and the gate deliberately asserts nothing about which adapter
  was chosen. On a developer machine, `CRCBL_E2E_X11_SERVER=xwayland` (see
  `tools/x11-display.sh`) puts the gate on Xwayland under headless sway, which
  has DRI3 through glamor: on the office laptop (2026-10-22) all 23 samples, 25
  runs with the autoexec pair, presented their frames windowed on the Intel
  RPL-U (`CRCBL_ADAPTER=integrated`, `WLR_RENDER_DRM_DEVICE` its render node)
  and again on the MX550 (`CRCBL_ADAPTER=discrete`), nothing left alive and
  validation silent, every run naming the adapter asked for. Runtime is not the
  risk it looked like: with the binaries already built, the whole eight-sample
  pass takes 12.6s of wall time against `lvp_icd.json` locally, so what the
  job's 30-minute budget actually buys is the cold compile.

## What the deleted WebGPU plan left behind (2026-08-22)

`docs/plan/ROADMAP.md`'s "Replacing `wgpu` with our own WebGPU path" section was
deleted because the work shipped; every entry in it was re-verified against the
tree first. The settled `suboptimal: false` finding is in docs/notes/browser.md
under the same heading. What is still open:

- **The browser gate renders at one size, and a second was deliberately
  blessed.** `render_e2e.rs` has `EXTENT_ODD` at 97×61 with three goldens,
  blessed precisely because a 256-byte row-pitch rule made every width that was
  a multiple of 64 pass. The browser harness runs at a fixed 256×192 only, so
  "every scene is compared in a browser" is true and "every scene at every
  blessed extent" is not — the odd size is covered natively and nowhere else.

- **The plan's slice 4i did not land, and it is unclear whether it was
  superseded or dropped.** It asked for the stream to be drained by "a loop the
  backend owns rather than `demo.js`'s", and for the probe module and its
  exports to be deleted once the HAL path worked. Neither happened:
  `web/engine/demo.js`'s frame loop is still the only drain, and
  `crcbl-webgpu`'s `probe` module is not only alive but is the primary browser
  gate, now running groups G through AM. Plan
  [63](plan/63-file-splits-webgpu.md) recommends keeping the module, since its
  exports hold single commands to exact values; the drain question stays open.
  `web/engine/demo.js` contains a comment reading as though the split were
  deliberate. Say which it is — if `hal/channel` superseded the requirement, the
  plan's version should not be resurrected from git by the next reader.

## The published site went 15 commits stale, and three causes did it (2026-09-02)

**DECIDED 2026-09-06 —** `deploy` keeps waiting on every demo. A
partially-verified site is worse than a late one, and publishing only from a
fully verified build is the strongest claim this pipeline makes; that is what
the current arrangement buys and what the record below cost. Precedent: a
release pipeline gates its publish on its whole check set. The cancellation half
is answered separately, under "`pages.yml` cancels the verification jobs it is
not deploying". Work: diagnose `shard`'s variance, and make a run that cannot
deploy say so where someone will see it.

The three causes, the four-run wall-time measurement and the `shard` job's own
spread are in docs/notes/ci.md under the same heading. What that spread leaves
owed:

That still bounds the decision, and more tightly than the bimodal reading did: a
timeout has to sit above 49 to avoid failing a healthy run, which is more than
twice the fastest observed, so it would police almost nothing. **Nobody has
looked at what `shard` does differently in a slow run** — that is the unasked
question under option 3, and it is cheap to answer next time one is caught, by
diffing the render step's own log against a fast run. A _diagnosis_ needs none
of the decisions below: it would say whether the variance is a defect or the
demo's honest cost, which is what makes options 1 and 3 different questions.

**A run that cannot deploy should say so where someone will see it** — nothing
today distinguishes "published" from "built and discarded".

## `pages.yml` cancels the verification jobs it is not deploying (2026-08-22)

**DECIDED 2026-08-30, confirmed 2026-09-06 — split the verification legs into
their own workflow.** A new `verify.yml` carries the three verification legs
with `cancel-in-progress: false`, leaving `pages.yml` a fast deploy pipeline
whose cancellation applies to the deploy alone; the repo already has this shape
in `cron.yml` for `miri`. Precedent: separating a publish pipeline from its
verification pipeline is what every project does once a burst of pushes starts
cancelling the checks. Work: not done, and it is slice C2 of
[plan 70](plan/70-file-splits-web-and-ci.md). `pages.yml` still sets
`cancel-in-progress` at the workflow level and there is no separate verification
workflow. The measurement that sharpened the choice, the three-hour Windows leg
that is fixed, and the four options are in docs/notes/ci.md under the same
heading.

**What is still not known** is which handle held node's event loop open. It was
never identified, and no local reproduction ever succeeded — holding a
keep-alive socket across `close()` does not do it, because Node ≥ 19 already
drops idle connections. That is a gap, not a task: the watchdog in `main()`
bounds any recurrence to `EXIT_DEADLINE_MS` and names itself in the log, so if
it comes back it says so cheaply. Nothing further is worth doing until it does.

## Findings the roadmap carried that nothing else did (2026-08-22)

Folding `docs/plan/ROADMAP.md`'s three sample-findings sections and its
sample-seam survey left five things that were live in that document and had no
entry here. They are recorded now because the roadmap is no longer where an open
item lives.

- **RenderDoc capture has never been verified by hand.** Every object and pass
  carries a debug label and `DEBUG_MARKERS` is requested, so the capture is
  expected to be legible — but nobody has taken one. There is no RenderDoc
  harness anywhere in `tools/` or in any crate's tests, and there is no
  automated way to check this: a capture is looked at, not asserted on. Stated
  as a coverage gap rather than a task, because the honest form of it is "not
  verified".

- **Nobody has listened to the mixer's output.** Every claim about it is
  numeric, and the numeric coverage is real — this entry replaces one that said
  no golden audio existed at all, which was wrong and was written from a search
  of `crates/crcbl-audio/tests/` rather than from opening the crate.
  `mixer.rs`'s own tests hold `golden_buffer_dc_sum` (two DC voices at known
  volumes, exact sums, then silence and a zero voice count),
  `two_voices_playing_at_once_sum_into_the_same_output_buffer`, per-channel ITD
  delay, fractional-tap interpolation, pan re-aiming and pitch channel
  separation; `tests/spatial_chain.rs` drives a 220 Hz tone through
  `compute_cue` → `SoundBank` → `Mixer` and asserts centre symmetry, right pans
  right, and that an orbit hashes the same twice and differently reversed. What
  is genuinely absent is a human ear: no artifact anyone can play, so a
  regression that keeps every invariant and still sounds wrong — a click at a
  block boundary, an artefact in the resampler — would pass. Same shape as the
  RenderDoc gap, and the same honest form: this is a coverage gap, not a task,
  because "listen to it" is not something a runner can assert.

- **`crcbl_audio::CueDeck` — the seam under the samples' audio plumbing.** The
  stream-open-with-null-fallback, the unknown-id guard and the cue→`VoiceMix`
  conversion repeat in `apps/{asteroids,breakout,flappy,horde}/src/audio.rs`.
  The `plays` counter with its `id - 1` indexing repeats in **three** of those
  four — **breakout has none**, which is the drift the earlier sample-findings
  lists predicted and is why breakout's cues cannot be asserted about. That
  asymmetry is an argument for the seam rather than against it: the copy that
  was never made is the one with no coverage. **Not the sound design**, which is
  supposed to differ, and not the per-sample debug sections. The parameter the
  deck was waiting on is gone — `Mixer::cue(emitter)` since 2026-09-06 — so the
  seam is buildable as it stands.

- **Two nodes in lantern's graph now share the label `base-colour-page`.** The
  frame holds two `ForwardRenderer`s, each owning its own page, and both import
  under `ForwardRenderer::BASE_COLOR_PAGE_LABEL`. Labels are not keys and
  nothing misbehaves — the dump simply shows six read declarations, three per
  renderer, and a reader cannot tell the room's page from the monitor's. A
  per-renderer label would fix the dump and reintroduce the string a caller has
  to match, which is what the constant exists to remove. Left as it is.
- **`ImportedImage` carries no layer count.** An import's tracker is seeded
  `Subrect::UNBOUNDED`, so a whole-image read covers every layer and a
  subresource copy splits it correctly. The consequence is that `compile`'s
  `SubresourceOutOfRange` check — which only runs for `ImageSource::Transient` —
  cannot catch a caller naming a page layer that does not exist; that lands on
  the backend's validation instead of on the graph's own check.
- **`apps/lantern` still draws its monitor with a second `ForwardRenderer`,
  though one renderer can now serve two views** (re-checked 2026-09-24). This
  bullet used to say one could not: `add_passes` took `&'a mut self` against the
  graph's lifetime and `begin_frame` froze one camera and one effect set, so a
  second view cost a second copy of the geometry and cluster pools, the material
  table, the page, the instance ring and the shadow atlas. The view parameter it
  asked for landed 2026-09-15 as `ForwardRenderer::create_view` / `begin_view` /
  `add_passes_with_views`
  ([what views still lack](backlog/rendering-secondary-view-gaps.md)). lantern's
  `Gpu::monitor` and its doc comment in `apps/lantern/src/gpu.rs` still argue
  the old shape; porting the monitor onto a view drops the second residency.
- **`OffscreenSetup` renders one view per run.** The headless path opens one
  offscreen ring at one extent, so the golden suite's monitor claims are made by
  rendering the monitor's view _as if it were the frame_ at
  `room::MONITOR_EXTENT` and reading it directly, rather than by reading the
  monitor's texels out of a composed frame at the composed frame's resolution.
  The composed claim is made separately against the screen quad — see
  `the_screen_in_the_room_shows_the_room_and_matches_its_golden` — so nothing is
  unchecked, but the two halves are two runs and a divergence between them would
  read as a pixel difference rather than as a named failure.

## Owed

What is left below has no phase attached to it. The six findings the second game
produced are all closed and are not repeated here; `docs/plan/ROADMAP.md`'s
retrospective on the three sample findings lists says which seam closed each.

- **`rect` and `uv` are both `[f32; 4]` and adjacent in `Sprite::new`, and
  nothing but a picture catches a swap.** This is the hazard `SheetDesc`'s doc
  comment names — "two adjacent `u32`s that can be swapped at the call site are
  a bug the compiler cannot see" — reintroduced knowingly when `Sprite` gained a
  constructor, because the alternative (defaulting `uv` to the whole sheet)
  trades a swapped-argument wrong picture for a silently-whole-sheet one. What
  catches it today: `an_instance_is_four_float4s_in_the_order_the_shader_reads`
  (`crates/crcbl-render/src/sprite_pass.rs`) asserts the two lanes at their byte
  offsets from distinct values — built through `Sprite::new`, so the swap it
  guards against is the constructor's own — and the sprite goldens catch it at
  any call site the golden scenes reach. **A call site no golden covers is not
  covered** — every sample's `art.rs` is in that set.

  The real fix is newtypes — a `WorldRect` and a `SheetUv`, so the compiler
  refuses the swap — and it ripples through every `[f32; 4]`-returning helper in
  the samples, which is why it was not attempted inside an API refactor. Worth
  doing when something else is already touching those helpers.

- **`SheetDesc` was considered for the same treatment and declined.** Its own
  doc argues it is already the safe form: five named fields is what a positional
  constructor would be a regression from, and its `label`/`pixels` borrow `'a`,
  so a `new` would carry the lifetime into a builder chain for nothing. The
  measurement agrees — every construction names all five fields, so there is no
  "the default is fine here" population for `with_*` to serve. The half worth
  having is `#[non_exhaustive]` **alone**, and that is a decision to take when a
  sixth field (a mip count, a swizzle) is actually proposed; taking it now would
  break every call site to buy nothing today.

- **`SpriteInstance` in `crcbl_render::sprite_pass` is the same public-literal
  exposure, on the GPU-side twin.** It cannot take `#[non_exhaustive]` without
  thought, because its `bytemuck::Pod` derive and the `..Default` idiom around
  it are load-bearing. Nothing constructs one outside `crcbl-render` today.
  Noted, not investigated.

- **Nothing has listened to the migrated cues on a real device.** Every sample's
  audio was rewritten onto `crcbl_audio::mixer` and the checks are all
  structural: buffer shapes, pan ordering, voice counts, loop seams. Two
  audible-only risks are unverified. Asteroids' engine changed from a pulsed
  one-shot to a continuous loop at `ENGINE_GAIN` = 0.25 against the one-shots'
  0.5, and that ratio was chosen by reasoning rather than by hearing it. The
  loop seam is asserted to be a bare tone with no envelope, which is the right
  property, but nobody has heard whether ten joins a second is inaudible in
  practice. Both want a person with headphones.

- **How many props a view holds is not pinned by anything.** The count over the
  whole arena is —
  `game::tests::the_scatter_is_sparse_and_never_pens_the_player_in` asserts it
  lands between 30 and 70 over 64 seeds — and so is the fact that the layer is
  culled, but the number a 960 × 720 window actually shows is only observable
  from `SceneStats::props` in a running frame. A test in the shape of
  `the_visible_ground_is_bounded_by_the_view_and_not_the_arena` would pin it and
  would make `PROP_DENSITY`'s "a handful in a view" checkable rather than
  asserted. Not written because the honest bound is wide — the scatter is random
  and the player's own glade sits in the first view — and a wide bound on one
  seed is a weak test.

## The samples depend on `crcbl` and `std` — met, with one exception

Reached on 2026-08-03: every one of
`apps/{bare,breakout,flappy,asteroids,horde,sandbox}/Cargo.toml` names `crcbl`
and nothing else under `[dependencies]` — the nine simulation crates are
re-exported, `glam` is `crcbl::math` and `log` is `crcbl::log`. What is left:

- **The `crcbl-sprite`/`bake` build-dependency is the one exception, and it was
  taken rather than decided.** The four game manifests carry
  `crcbl-sprite = { features = ["bake"] }` under `[build-dependencies]`, with
  the reason written in each: `crcbl` re-exports the `.crpix` _reader_ and not
  the PNG _encoder_, and cargo's `resolver = "3"` keeps the bake feature out of
  the shipped binary because build-dependency features resolve separately. The
  alternative — making the umbrella's heavy re-exports optional so a build
  script can take `default-features = false, features = ["bake"]` — buys a
  literal zero-exception rule at the price of a feature matrix on the umbrella's
  public surface. **Still a decision nobody has made**; the exception is
  defensible and is what ships today.

## Frame pacing sleeps on the monotonic clock, which is not what a display does

`crcbl::engine::Pacing` chooses a present mode (`Auto`/`Vsync` → `Fifo`,
`Adaptive` → `FifoRelaxed`/`Mailbox`, `Off` → `Mailbox`/`Immediate`; `Auto` may
then rebuild onto `Adaptive`'s once the display has been read) and `FramePacer`
paces the loop on a deadline grid, on `std::time` — `Clock::Real` in
`crates/crcbl/src/engine.rs`, with the browser skipping `requestAnimationFrame`
ticks to the same grid. That is the whole mechanism, and it is open loop: it
never learns when a frame was actually shown.

**The seam, the engine wiring and the Vulkan backend now exist.**
`Features::PRESENT_FEEDBACK`, `PresentInfo::present_id` and
`Device::wait_until_presented` are the capability-named seam the note below
asked for, and `Presenter::acquire` calls the wait for the present
`FRAMES_IN_FLIGHT` behind the frame it is about to start
(`Presenter::present_to_wait_for` is the arithmetic, tested without a GPU). A
device that does not advertise the flag answers `Ok(())` immediately, which is
what lets the call site have no branch on which backend is underneath.
`crcbl-vk` answers it with `vkWaitForPresentKHR` where the driver has
`VK_KHR_present_id` + `VK_KHR_present_wait`, `crcbl-mtl` from its
`addPresentedHandler:` block and `crcbl-dx12` from the swapchain's waitable
object; the null and WebGPU devices are still the immediate answer, and
`FrameLimit` is untouched and still the only thing pacing a loop on a device
without the capability.

What is still owed:

- **`vkWaitForPresentKHR` is verified on radv, NVIDIA and Intel's ANV only, and
  CI does not run it at all.** `VK_KHR_present_wait` is a driver-conditional
  extension: this developer's radv exposes it, lavapipe does not (`vulkaninfo`
  lists it under both RADV devices and under neither llvmpipe entry), and
  lavapipe is what CI runs for both `vk e2e` and the wayland sandbox pass. So
  every CI leg exercises the _absent-capability_ path and proves nothing about
  the wait. `run_sandbox` in `crates/crcbl-shell/tests/run-wayland-e2e.sh` says
  so on stderr rather than passing quietly, and asserts the two halves agree
  when the extensions are there — the backend's own
  `vkWaitForPresentKHR on present` line has to appear, which is the only thing
  that tells a real wait from the immediate `Ok(())`. On the office laptop
  (2026-10-24, headless sway on the Intel GPU) it passed on both its adapters:
  the MX550 (NVIDIA 615.78) and, with `VK_DRIVER_FILES` naming `intel_icd.json`,
  the Intel RPL-U (Mesa 26.2.5). On each, the windowed and fullscreen sandbox
  paced 120 frames on `vkWaitForPresentKHR`, its unpresented-id probe answered
  at once, and horde paced on it too. Closing this needs a CI leg with a driver
  that has the pair; nothing else will do it.

- **The windowed half of the `wait_until_presented` id check now has a check.**
  `run-wayland-e2e.sh` runs the sandbox with `--wait-unpresented`: on its first
  tick the sandbox calls `Device::wait_until_presented` with `u64::MAX` on its
  real swapchain and logs whether the device answered at once, and the
  present-feedback block asserts the success line. Falsified on radv: with the
  id guard removed, the wait blocks the whole 60 s timeout and the pass goes
  red; with it, it answers in microseconds. What is still not independently
  checkable is the offscreen guard alone — an offscreen entry never records an
  id, so the id guard answers for it, and the vk e2e
  (`the_offscreen_ring_answers_a_present_wait_with_no_swapchain_to_wait_on`)
  only goes red when **both** are removed (removing both segfaults radv on a
  `VK_NULL_HANDLE` swapchain).

- **Metal's `addPresentedHandler:` path is verified by nothing, on any
  machine.** This is the wider of the two coverage holes in present feedback,
  because unlike Vulkan's it is not driver-conditional — it is simply that no
  automated run anywhere has a drawable. `crcbl_mtl::swapchain`'s
  `attach_presented_handler` is the only code in the capability that is not
  plain Rust, and the only test that reaches it is
  `a_layer_swapchain_acquires_a_drawable_and_presents_it`, which numbers each
  present and waits for its number. That test is `#[ignore]`d **and** excluded
  by name from the `mtl-e2e` job's filter, because a headless runner's detached
  `CAMetalLayer` vends no drawable at all — so the job says nothing about it and
  never will.

  What would close it: **a person on a real Mac running
  `crates/crcbl-mtl/tests/run-mtl-e2e.sh`**, which needs a window server. That
  is the only thing that has ever executed a Metal present at all. Two outcomes
  are worth writing down when someone does. If it passes, the handler fires for
  a _detached_ layer and the capability is confirmed end to end. If it times out
  on the first wait, the handler does **not** fire for a layer outside a view
  hierarchy — which would be a real constraint, not a bug in the ledger, and
  would mean the test needs an `NSWindow` rather than a detached layer. Neither
  is known today; nothing has run it.

  Everything on this side of the callback _is_ covered and runs on every host:
  `crcbl_mtl::present`'s tests pin the immediate answers, the strictly
  increasing id, the out-of-order report, the reset across a reconfigure, the
  lapsed timeout, and that a blocked wait is genuinely woken rather than left to
  time out and re-check its condition. That module is compiled off macOS under
  `cfg(test)` for exactly that reason.

- **`Condvar::wait_timeout_while` reports success after a timeout it should have
  failed, and that is not a Metal fact.** Found while falsifying
  `crcbl_mtl::present`: with `record_shown`'s `notify_all` removed, every
  present wait still returned `Ok`, because `wait_timeout_while` re-tests its
  condition _after_ the deadline lapses and reports "not timed out" when it has
  since become true. A missing wake-up therefore costs a whole
  `PRESENT_WAIT_TIMEOUT` per frame and raises no error anywhere. The test now
  bounds the elapsed time from above as well as below, which is what catches it.
  Audited for the rest of the workspace on 2026-08-06: the only other condvar is
  `crcbl-jobs`' pool, and it calls the bare `Condvar::wait` with **no timeout**
  — a missed wake-up there is throughput, never a reported success — so this is
  the only `wait_timeout` pairing in the tree and no other instance needs the
  bound.

- **Read the real present mode with `VK_EXT_present_timing`.** The seam, the
  Vulkan backend and the engine's use of them now exist; **what no run has
  produced is an answer other than `Unknown`.** `DisplayTiming` and
  `display_timing_from_refresh_nanos` in `crcbl_hal::swapchain`,
  `Features::PRESENT_TIMING` and `Device::display_timing` are the capability-
  named seam; `crcbl_vk::present_timing` is the hand-written FFI (`ash` still
  has no bindings — rechecked against the pinned 0.38.0+1.3.281);
  `Presenter::settle_pacing` in `crates/crcbl-app/src/present.rs` is the caller,
  asking once after the first present and resolving `Pacing::Auto` against the
  answer with `Pacing::resolve`. The extension is **ratified**, not provisional
  as this entry previously said: `supported="vulkan" ratified="vulkan"` in
  `vk.xml`, revision 3, which is what `/usr/include/vulkan/vulkan_core.h`
  declares and what RADV exposes here.

  Still owed:
  - **Only the `Unknown` arm has ever executed against a driver, and that is now
    a measured result rather than an untested path.**
    `crates/crcbl-shell/tests/run-wayland-e2e.sh` drives the sandbox on RADV (RX
    7900 XTX, Mesa 26.1.6) against a nested headless sway 1.12. The chain
    negotiates —
    `crcbl-vk: present timing enabled (VK_EXT_present_timing + VK_KHR_present_id2)`
    — the query reaches the driver after the first present, and the answer is
    `hal: display timing Unknown; asked for Auto, pacing Vsync`, in both display
    modes. `Fixed`, `Variable` and `Stepped` are still covered by unit tests on
    the pure mapping and by **nothing else on any machine**. The script asserts
    only that the engine _asked_; it shouts when the arm is `Unknown` rather
    than asserting a cadence nobody has seen.
  - **The pacing resolution therefore runs on one input everywhere it runs for
    real.** `Pacing::resolve` in `crates/crcbl/src/engine.rs` maps (requested,
    observed) to the pacing in force, and
    `auto_is_the_only_pacing_the_display_can_change` walks all sixteen pairs —
    but only `(Auto, Unknown)` has ever executed against a driver, on any
    machine. Everything the `Variable`/`Stepped` branch claims (that the rebuild
    onto `FifoRelaxed`/`Mailbox` is right, that it improves anything on a real
    VRR panel, that one rebuild during start-up is not visible as a hitch) is
    argued, not measured. A VRR panel driven by a compositor that reports a
    cadence is what would settle it, and that is the same missing machine the
    entry above needs.
  - **That `Stepped` resolves to `Adaptive` is a judgement call, not a measured
    one.** The reasoning is in `Pacing::resolve`'s doc comment: a quantised
    cycle is not a fixed one, so a fixed-vblank wait is wrong there in the same
    way it is on a free-running panel. No driver here has ever emitted `Stepped`
    at all (see the mapping gap below), so nothing distinguishes this from the
    other choice — pacing a stepped panel on vsync at its current multiple —
    except the argument.
  - **Why RADV answers `Unknown` there is partly determined.** Verified: that
    sway session advertises `wp_presentation` and neither
    `wp_commit_timing_manager_v1` nor `wp_fifo_manager_v1` (`wayland-info` on
    the session the script starts), while `libvulkan_radeon.so` contains
    bindings for both of those names — so the Wayland WSI looks for protocols
    this compositor does not offer. **Not determined:** whether
    `vkGetSwapchainTimingPropertiesEXT` returned `VK_NOT_READY` or `SUCCESS`
    with zeroed figures, since `crcbl-vk` maps both to `Unknown` and logs only
    the mapped arm; and whether RADV would report a real cadence on a compositor
    that does advertise those protocols. Hyprland 0.56.2 (installed here)
    implements both, but it cannot be nested inside sway for a safe headless
    experiment — it demands `xdg_wm_base` v6 and sway 1.12 offers v5 — and
    running it on DRM would take over this machine's console. A DRM-backed
    session, or the same run under a compositor with commit-timing, is what
    would settle it.
  - **Under a compositor that offers both protocols, both of the office laptop's
    drivers still report nothing (2026-10-22).** The release sandbox in
    `hyprland-session.sh`'s nested Hyprland 0.56.2, which advertises
    `wp_presentation` v2, `wp_fifo_manager_v1` and `wp_commit_timing_manager_v1`
    with both outputs at 60 Hz (`wayland-info`), on Intel RPL-U (Mesa 26.2.5,
    ANV) and the MX550 (NVIDIA 615.78), each exposing `VK_EXT_present_timing`
    revision 3. A temporary build logged the raw result of
    `vkGetSwapchainTimingPropertiesEXT` on every one of 180 frames instead of
    once: `VK_SUCCESS` with `refreshDuration` and `refreshInterval` both 0,
    every frame, on both drivers — so the one-shot query in
    `Presenter::settle_pacing` is not what keeps the answer `Unknown`, and
    `VK_NOT_READY` never occurred. Creating the swapchain with
    `VK_SWAPCHAIN_CREATE_PRESENT_TIMING_BIT_EXT` (`0x200`) changed nothing.
    **The rest of the extension was then tried, temporarily, the same day**: the
    swapchain created with that bit, `vkSetSwapchainPresentTimingQueueSizeEXT`
    at 256 (`SUCCESS` on both drivers), and a `VkPresentTimingsInfoEXT` asking
    for the queue-operations-end and first-pixel-out stages chained to every
    present. Both drivers took all 180 timed presents (at a queue of 8 the ninth
    failed with `VK_ERROR_PRESENT_TIMING_QUEUE_FULL_EXT`, the queue never being
    drained) and still answered `refreshDuration` and `refreshInterval` 0 on
    every frame. So on these two drivers under a nested Hyprland, nothing this
    extension offers makes the swapchain report a refresh. Untried: a Hyprland
    on DRM rather than nested in another compositor, and
    `vkGetPastPresentationTimingEXT`, which would read what each present did
    rather than the properties.
  - **The four-state reading of `refreshDuration`/`refreshInterval` is taken
    from the proposal text, not from a driver.** In particular the `Stepped`
    case (interval non-zero, not `UINT64_MAX`, not equal to the duration) is a
    shape no driver here has been observed to emit, and the contradictory-input
    arm — an interval that does not divide the duration, mapped conservatively
    to `Unknown` — is a guess about driver bugs rather than a response to one.
  - **One present may not be enough on some platform, and the engine will never
    find out.** The query is one-shot by design — the extension may answer
    `VK_NOT_READY` until an image has been presented, and a driver that answers
    `Unknown` forever must not be re-queried forever — so a platform that needs
    _two_ presents before it will speak reads `Unknown` here and stays on
    `Pacing::Vsync`. No such platform is known; the alternative (retry until it
    answers, or until some count) was declined because the count would be a
    number nobody could justify and the failure it guards against has never been
    seen. A caller on such a platform asks for `Pacing::Adaptive` by name.
  - **The observation is not refreshed, ever.** A window dragged from a fixed
    panel to a VRR one, or a laptop entering power saving, keeps the pacing
    start-up settled on. Declined for this slice: re-reading on every
    reconfigure is the per-frame query on any driver that answers `Unknown` (it
    would re-run on every resize), and a panel that flaps between cadences would
    rebuild the swapchain each time. `GpuContext::set_pacing` is the escape
    hatch, and a game with a monitor-changed event of its own can call it.

  Note that `wait_until_presented` deliberately does **not** return a timestamp
  — a caller that needs one needs a second method, and `VK_EXT_present_timing`'s
  `vkGetPastPresentationTimingEXT` is where it would come from. Only
  `vkGetSwapchainTimingPropertiesEXT` is bound today.

Considered and declined while shaping the seam, so it is not re-argued: having
the wait return an enum distinguishing "waited" from "this device cannot observe
presents". The distinction has exactly one consumer — a log line — and
`caps().features` already answers it once at start-up, where the engine now logs
it. Also declined: refusing with `HalError::Unsupported` on a device without the
capability. It was tried as a falsification and the engine's frame loop fails
every frame under it, which is the argument against it in one line.

## What the viewer's shelf slice left (2026-08-30, re-scoped 2026-09-06)

The viewer's milestone 4, the PBR showcase, is built: the native drop, the
shelf, and — since 2026-09-06, with both halves of the survey's §2 rung 3 — the
full metallic-roughness set, so a shelf model's `metallicRoughnessTexture`,
`occlusionTexture` and `emissiveTexture` all reach a page and all four material
maps draw. What is left is the shelf slice's own leftovers, none of them about
the material set:

- **The browser gate's `playing` and `deforming` checks read the _dropped_
  document.** The page opens on Suzanne, which has no skin, so
  `web/tools/browser-e2e.mjs`'s `riggedPairGlb()` is the only rigged document a
  browser run sees; `web/run-browser-e2e.sh` guards the check _names_, not the
  document. If that fixture ever loses its rig, the only browser-side proof that
  GPU skinning reaches a picture goes with it.
- **`tools/run-samples-windowed.sh`'s `generate_viewer_model`** writes a `.glb`
  at run time because the repository had no model to point the viewer at. It has
  Suzanne now; the helper can go in favour of the shelf. Left as is — the gate
  is green.
- **CI fetches 138 MB uncached** in the `linux` job. `actions/cache` keyed on
  `apps/viewer/assets/shelf.sha256` is the fix if it shows in run times.
- **Not verified:** nothing in the shelf slice ran on macOS, Windows or real
  WebGPU hardware, and `tools/fetch-shelf.sh`'s `shasum -a 256` branch has never
  executed (no macOS here).

## The v2 vertex layout: what is left to spend it (2026-08-30)

`crcbl_shaders::mesh::MeshVertex` is the two-stream layout of topic 43 §2
(`docs/notes/rendering.md`), and the pool, the three shader copies and every
constructor use it. Left behind, each its own slice:

- **The mesh-shader path still reads a whole vertex for depth.**
  `crcbl_render::forward`'s `MeshModules::depth_pipeline` names `mesh.slang`'s
  `depthVertexMain` only on the raster arm; where the device has a mesh stage it
  names `mesh_cluster.slang`'s geometry stage, the same one the colour pipeline
  runs, which decodes the attribute region and builds a motion vector for a
  fragment stage the depth pipeline does not bind. A depth-only mesh stage is a
  second entry point in that module **and** a second `VertexOutput` for it to
  emit, which is why it was not folded into the raster rung. Verified 2026-08-31
  by reading `depth_pipeline`'s two arms.
- **The depth-only rung is priced on two tiers, not three.** `mesh_e2e` does not
  run in the browser, so the depth passes have no measurement there. And the win
  is not measurable on the desktop tier at any scene size tried:
  `crates/crcbl/tests/mesh_e2e/depth_only.rs`'s price test on an RX 7900 XTX
  reads 0.073-0.074 ms for the depth prepass over a field of 144 dunes patches
  whether the pipeline names `depthVertexMain` or `vertexMain` (two runs each,
  200 recorded frames, 640x480), while the lavapipe delta is real and repeatable
  at about 13%.
- **The price test asserts an ordering the realistic regression does not break,
  and that is deliberate.** `the_price_of_the_depth_only_passes` asserts the
  depth prepass is cheaper than the forward pass and that all three passes were
  measured; pointing the depth pipeline back at `vertexMain` keeps that true on
  both tiers. A threshold test on the 13% lavapipe delta was considered and
  declined: it is a duration, and a duration is a property of the machine. What
  guards that regression instead is `crcbl_render::forward`'s
  `the_depth_pipeline_names_the_depth_only_vertex_stage_and_the_colour_one_does_not`,
  on the null device, which reads back the entry point each pipeline named.
- **`uv1` is reserved and unwritten.** The lanes are in the layout, every
  constructor writes zero, the importer reads `TEXCOORD_0` alone and reports a
  material sampling `TEXCOORD_1` as skipped, and no shader declares a second
  coordinate. The importer that fills them and the material row that says which
  set a page samples are one change.
- **`QTangent` accepts any four lanes** — the field is public so the byte
  writers can read it, so `QTangent([0; 4])` decodes to `NaN`. Declined: a
  checked constructor for a value that today only comes out of `encode` is an
  accessor nobody calls. Revisit when a `QTangent` is first read off disk.
- **Coverage gap:** `UvRange::MAX_RELATIVE_ERROR` is relative to a range's
  _extent_; a range whose offset dwarfs its extent (coordinates near 10000
  spanning a hundredth of a unit) is dominated by `f32` spacing at that
  magnitude and was not swept. Not believed to matter for real UVs.

## The generalised page allocator: what row (d) left (2026-09-06)

Topic 43 §2's row (d) landed in two commits: `GpuMaterial::NO_PAGE` went out of
band at `0xFFFF`, and `crcbl_render::scene::PageDesc` became a table over
`PageKind` with an extent and a layer list per kind. What it left:

- **The placeholder texel is never read, so nothing asserts its colour.** A
  `PageKind` with no layers gets a 1×1 image of `crcbl_render::forward`'s
  `PAGE_PLACEHOLDER_TEXEL` — magenta — and every path that could sample it
  early-outs first: `mesh.slang`'s `base_color_texel` discards the fetch with a
  select and `shading_normal_of` returns before it fetches. The image itself is
  covered by goldens after all, contrary to what the design expected:
  `apps/alcove`, `apps/sundial` and `apps/quarry` name no page of either kind,
  so their base-colour binding is the placeholder, and every scene in the tree
  without a normal map binds it for that kind. What no test does is _drive_ a
  read of it deliberately — the value's whole job is to make a shader regression
  loud in a frame, and the frame that would show it is one nobody has drawn.
  Deliberate: a fixture that sampled it would need a shader built wrong on
  purpose, which is a sabotage rather than a test.
- **No caller sizes a page after pushing into it, and `set_extent` panics if one
  tries.** The alternative — an extent inferred from the first layer's length —
  was considered and declined: a layer's byte count does not determine a square
  extent (a 4-byte layer is 1×1, a 64-byte one is 4×4 only if it is square), and
  a page whose extent came from its first layer would refuse the second with a
  message about a number nobody wrote.
- **Coverage gap: no e2e draws a document whose two pages differ in extent.**
  `crcbl_scene::gltf_render`'s `a_document_sizes_each_page_from_its_own_images`
  is a host test over the description, and `crates/crcbl/tests/gltf_e2e.rs`
  builds no glTF with a `normalTexture` at all (the entry below records that
  gap, which row (d) did not close). So the two-extent path reaches a device
  only through `crcbl_render::forward`'s
  `an_app_page_and_table_reach_the_device_whole`, on the null recorder.

## The packed and emissive pages: what rung 3's device half left (2026-09-06)

Topic 43 §2's rung 3 landed on the device: `crcbl_render::scene::PageKind` has
`MetallicRoughnessOcclusion` and `Emissive`, `mesh.slang` binds `mro_textures`
at 30 and `emissive_textures` at 31 and reads them through `mro_texel` and
`emissive_texel`, and the fragment stage applies glTF's three products. What it
left:

- **`occlusionTexture.strength` is not carried anywhere, and the shader shades
  at a strength of one.** glTF 2.0 §3.9.5 is
  `mix(colour, colour * texel.r, strength)`; `GpuMaterial` has no field for the
  factor and `mesh.slang` multiplies the indirect terms by `mro.r` outright. The
  glTF default is `1.0`, so a document that never sets it is already correct —
  what is dropped is a document that dials the channel back. Filling it wants a
  `f32` on `GpuMaterial` (the row is 64 bytes with no spare word, so it would
  have to share one, the way the page columns do) and an importer that reads
  `occlusionTexture.strength`. **Still open after the importer half landed
  2026-09-06**: `crcbl_scene::gltf_import`'s `occlusion_textures` reports the
  image and the UV set and nothing else, and the slot's `strength` is read
  nowhere in the workspace — a document that writes one loses it with no `Skip`
  saying so, which is the honest gap here. Checked 2026-09-06 against the nine
  shelf models' `.gltf` files: none writes an `occlusionTexture.strength` at
  all, so nothing in this tree is drawn wrong by it today.
- **The environment specular is not occluded by this channel, and neither is the
  screen-space one.** `mesh.slang` applies `mro.r` to the flat ambient, the sky
  and the probe grid — the terms `ssao`'s own factor already scales — and the
  reflection arrives later, from `ssr.slang` through `ssr_blur.slang`, which
  reads neither occlusion channel. So a fully occluded metal still reflects the
  room. That is the _existing_ arrangement rather than a new gap: the
  screen-space channel has never reached the reflection either, and closing it
  would mean a channel in the reflectivity attachment for the reflection pass to
  reload. Considered and declined for this slice: it changes what a reflection
  is worth on every scene in the tree, which is a rung with its own goldens.
- **The packed page reaches a device only through hand-authored layers.** The
  importer half landed 2026-09-06 and `crcbl/tests/gltf_e2e.rs`'s
  `an_imported_emissive_texture_lights_the_half_of_the_quad_it_covers` draws an
  imported `emissiveTexture`, but there is no equivalent for the packed page:
  the device evidence for occlusion, roughness and metalness is still
  `crcbl/tests/mesh_e2e/mro_page.rs`, whose layers are written by hand, and
  `crcbl_scene::gltf_render`'s host tests over the packed bytes. What is
  therefore unproven end to end is the **separate-image** arrangement —
  SciFiHelmet's, where the occlusion image's `r` is resampled into the
  metallic-roughness image's — reaching a frame. One `gltf_e2e` document with a
  metallic-roughness map whose `b` splits the quad would close it, on the
  emissive fixture's shape; deliberately left because the arithmetic each
  channel does is already measured on the device and the packing is measured on
  the host.
- **The packed page's mip filter has no fixture of its own.**
  `crcbl_render::mip::linear_chain` is a third filter beside `chain` and
  `normal_chain` — a plain box mean, no transfer curve, no alpha weight, no
  renormalise — and `mip.rs`'s own unit tests cover `resample` and
  `normal_resample`'s behaviour. Nothing draws a _minified_ packed page on a
  device the way `normal_map.rs`'s
  `a_minified_normal_page_lights_by_the_renormalised_average` does for the
  normal one. The arithmetic is the simplest of the three, which is why it was
  not worth a tiled quad here; if the filter ever grows a case, that fixture is
  what it wants.
- **Not verified anywhere but Vulkan.** The two new bindings are `t16`/`t17` on
  D3D12 and `texture(8)`/`texture(9)` in MSL by inspection of the committed
  artifacts and by `crcbl-dx12`'s transcribed register table; no Metal or D3D12
  device ran the shader. This machine has neither.

## Normal maps: what the tangent and page rungs left (2026-08-30)

Topic 43 §2's rung 1 and the normal half of its rung 2 landed: the importer
reads `TANGENT` and `normalTexture`, `GpuMesh` carries `MESH_AUTHORED_TANGENTS`,
`GpuMaterial` is 64 bytes, and the normal page perturbs the shading normal
through a vertex frame or a screen-space one. What they left:

- **No tangent generator.** A primitive with no `TANGENT` accessor takes the
  fragment stage's screen-space frame (`derivative_frame` in `mesh.slang`), and
  that frame is always right-handed about the normal by construction — it
  applies the sign of the UV Jacobian's determinant rather than inheriting it,
  because that sign also carries the target's screen-space `y` direction and the
  backends disagree about that. So a **mirrored UV shell lights inside out**
  through it, which is most of the left half of most characters.

  **DECIDED 2026-09-06 —** the generator is MikkTSpace, taken through
  `bevy_mikktspace`, a pure-Rust port of the reference implementation. glTF's
  own specification names MikkTSpace as the tangent generator when tangents are
  absent, which makes it the interoperable answer rather than a choice. Work:
  the new dependency lands with the slice that builds the generator, and the
  importer runs it for a primitive with a `normalTexture` and no `TANGENT`.
  Between here and there the answer is "author tangents in the exporter", which
  every DCC tool does by default.

- **Two of the four material columns were laid out and dead; both are wired
  now.** `GpuMaterial::metallic_roughness_occlusion_texture` and
  `emissive_texture` are read by `mesh.slang` since §2 rung 3 landed on
  2026-09-06 — see "The packed and emissive pages: what rung 3's device half
  left" for what that rung still owes. `alpha_cutoff` and `flags` were never
  among them: the importer carries glTF's `alphaMode` and `alphaCutoff` into the
  row and `mesh.slang` reads them through `ALPHA_MODE_MASK`, `DOUBLE_SIDED` and
  `depthMaskedFragmentMain`, which is §2 rung 4.

- **The normal mip chain throws away the length it averaged.**
  `crcbl_render::mip::normal_resample` averages the decoded vectors and
  renormalises, so a mip level over a busy region is a unit vector with no
  record of how much the normals disagreed. That disagreement is exactly the
  signal Toksvig and LEAN mapping turn into roughness, and without it a
  normal-mapped surface sparkles as it minifies. Topic 44's rung 4, specular AA,
  was where it would have been spent, and that rung landed without it:
  `mesh.slang`'s `specular_aa_kernel` takes the screen-space derivatives of the
  shading normal, which says nothing about what the mip chain averaged away.
  Keeping the pre-normalise length and folding it into the roughness the MRO
  page will carry is still unspent, and now wants a home of its own.

  **DECIDED 2026-09-06 —** keep the pre-normalise length and fold it into the
  MRO page's roughness mips at bake time — Toksvig's
  normal-variance-to-roughness (Toksvig 2005), which is Unreal's
  composite-texture roughness and Frostbite's specular-AA input. Work:
  `crcbl_render::mip::normal_resample` keeps the length it averaged, and the
  bake writes it into the roughness channel of the packed page's mip chain.

- **Coverage gap: the frame's winding is proved on Vulkan only.** The claim that
  applying the determinant's sign makes the derivative frame agree with the
  vertex frame was measured on radv and on lavapipe — both quads read
  `0.20495605`, identical to the bit. There is no D3D12 or Metal hardware here
  (see the section below), so the other two backends' screen-space `y`
  convention is asserted by
  `an_unmarked_mesh_takes_the_derivative_frame_and_agrees_with_the_marked_one`
  running in CI on WARP and the macOS paravirtual device, and by nothing else.
  The test's bound is one eight-bit page level, which a wrong frame misses by
  the whole tilt rather than by rounding, so a disagreement would be loud.
- **The normal chain is observed at its bottom level only.**
  `tests/mesh_e2e/normal_map.rs`'s
  `a_minified_normal_page_lights_by_the_renormalised_average` tiles a quad's UVs
  256 times so the LOD lands past the last level of a `PAGE_EXTENT`-wide page
  and the sampler clamps there — so what a device now checks is one
  `normal_resample` of four texels into one, against a page whose texels lean
  +0.9 and −0.6 in `u`. What it does not reach is the _recursive_ half of
  `normal_chain`: level `n` resampled from level `n − 1` rather than from level
  0, which still has only the host test
  `a_normal_chain_keeps_a_flat_map_flat_and_every_level_unit` behind it. A page
  built at a larger extent in that file, read at two tilings, would reach an
  intermediate level; nothing in the tree needs one today.
- **The importer's own normal resample has no device reading.**
  `crcbl_scene::gltf_render` resizes a `normalTexture` onto the page extent
  through `crcbl_render::mip::normal_resample` — a second call site the
  minifying frame above does not cover, because it hands `PageDesc` a layer that
  is already the page's size. `crates/crcbl/tests/gltf_e2e.rs` builds no glTF
  with a `normalTexture` at all (grep of that file, 2026-09-05), so no e2e reads
  a normal map through the importer.

## Metal: the hardware-proof rows stay parked (2026-08-30)

**The constraint, stated by the user:** no Apple machine is available, so every
`owed` cell of the capabilities plan's feature matrix that needs a real Metal
device to prove (Metal mesh shading and its ray-query row) is parked. CI's macOS
paravirtual device is the only verdict that backend gets, and a capability a
software device cannot exercise is not owed until hardware is. D3D12 mesh
shading left this section on 2026-10-28, proved on WARP and an RX 7900 XTX.
D3D12's and Vulkan's ray-query rows wait on `crcbl-hal`'s missing
acceleration-structure API, not on a machine.

## The frame pacer: what was accepted rather than fixed (2026-08-30)

Left behind by the grid-pacer slice. None of these is a defect; each is here so
it is not re-derived or filed as a bug.

- **Switching to `FrameLimit::unlimited` mid-run still costs the frame in
  hand.** `FramePacer::wait` answers off the deadline alone and `set_limit`
  leaves the deadline standing, so the frame after the change waits out the old
  period and only `start` then clears it. Documented on `FramePacer::set_limit`.
  At the rates `apps/options`'s row offers this is at most one old period; at
  `FrameLimit::fps(1)` it is a second. Clearing the deadline inside `set_limit`
  when the new limit is unlimited would remove it in one line; not done because
  the slice's brief specified the "deadline in hand stands" rule and no caller
  has felt it.
- **A browser cap just under the display's rate drops a tick periodically, and
  that is correct.** Simulated while writing
  `a_browser_cap_at_the_display_rate_keeps_every_tick_and_a_lower_one_thins_them`:
  rAF ticks every 16.6 ms against a 60 fps period (`FrameLimit::period`
  truncates to whole nanoseconds) skip once each time the drift accumulates to a
  whole tick — three skips in 600 ticks. The display is offering more ticks a
  second than the cap asks for, so some have to go. Only the "ticks at the
  display's own rate, jittered" case is asserted; the drift case is described
  here instead.
- **`SPIN_GUARD` was chosen, not swept.** 100 µs, on the argument in its doc
  comment. The write agent's one measurement (not re-run by the reviewer):
  against a build with `spin_until` removed, the spin costs 0.10 s of user CPU
  over a 10.4 s run at `--fps 144` and takes the interval stdev from 13.5 µs to
  0.6 µs. Nobody swept 50/100/200 µs to see whether a smaller guard holds the
  same jitter for less CPU.
- **Verified on Linux only.** `RealClock::wait_for_deadline` relies on
  sub-millisecond sleeps being honoured. The Windows argument is the standard
  library's `high_precision_sleep`, cited in `sleep`'s docs and not exercised
  here; macOS and Windows verdicts come from CI. The `wasm32` arms of `sleep`
  and `spin_until` are no-ops that no test executes — a real clock on that
  target panics in `Instant::now` before reaching either.

## Windows opened on the live display during a session (2026-08-30)

The user saw `apps/sandbox` appear on their screen, repeatedly, while work was
in flight. **The test harnesses are not the leak**: `run-wayland-e2e.sh` and
`run-cli-e2e.sh` run on a private sway with `WLR_BACKENDS=headless`
(`crates/crcbl-shell/tests/sway-session.sh` unsets `WAYLAND_DISPLAY` and
`DISPLAY` first), and `run-x11-e2e.sh`, `run-windowed-e2e.sh`,
`tools/run-samples-windowed.sh` and the browser gate run on a private Xvfb
(`tools/x11-display.sh`). Every `#[ignore]`d windowed test names its harness.
The leak was a hand-run measurement of the frame limiter —
`target/release/sandbox --fps 144 --pacing off --frames 1600`, windowed on the
session's own `WAYLAND_DISPLAY` — because there is no other way to observe the
limiter: `--headless` builds `Clock::Manual`, which never waits, so the real
clock is only ever paced behind a real surface.

**The rule, now:** nothing a test, gate or measurement opens may reach the
user's display. A windowed run goes through `sway-session.sh` or
`tools/x11-display.sh` — `run_sandbox_paced` in `run-wayland-e2e.sh` is the
shape for a limiter measurement — and a script that needs a window sources one
of those two rather than inheriting the session's display.

**A paced headless mode — DECIDED 2026-09-06:** build `--paced`, an opt-in that
pairs `--headless` with `Clock::Real` over the offscreen ring so the limiter can
be measured without a compositor at all. It costs headless determinism for that
run only — tick counts become wall-clock dependent — which the flag declares
rather than hides; the manual clock stays the headless default "by construction"
(`Clock` docs). Precedent: every engine's benchmark mode runs the real clock
headless and says so. Work: the flag, the clock selection, and the per-machine
perf baseline (_Profiling: five of the eight gaps are still open_) as its second
consumer.

**On Windows, `crcbl-dx12 --run-ignored all` used to reach the display
(2026-11-04).** Four `swapchain::tests` give DXGI a real, visible window
(`TestWindow`, shown with `SW_SHOWNOACTIVATE`) under the same `#[ignore]` reason
as the offscreen device tests beside them, and a local hardware run showed it
several times before anyone noticed. `TestWindow` now opens only where `CI` or
`CRCBL_DESKTOP_TESTS` is set and fails the test by name everywhere else, so a
local run reports four red tests instead of putting windows on the screen. Local
hardware runs still exclude the four by name to keep the run green.

## `--pacing` and `--fps` reach the engine; three quarters of what they can ask for is unexercised

`crcbl::args::Common::pacing` and `::limit` carry the two values,
`Common::gpu()` hands the first to `GpuContextDesc` through `GpuOptions`, and
`Common::loop_config()` hands the second to `Loop::new`, which applies it to the
clock. `run_sandbox_paced` in `crates/crcbl-shell/tests/run-wayland-e2e.sh`
proves the whole path on a real Vulkan swapchain — the flag, the present mode,
the logged limit and the measured frame time. What that leaves:

- **The `adaptive` e2e pass runs in CI, and proves only that the present mode is
  reachable.** `run_sandbox_paced` takes the pacing and its expected present
  mode, and the wayland suite opens a second pass with `--pacing adaptive`,
  asserting `asked for Adaptive, pacing Adaptive` and a `FifoRelaxed` swapchain
  — the mode a VRR panel wants, which no run had ever opened one on (its
  coverage was unit tests and nothing else). What is still a missing machine,
  tracked in the `Pacing::resolve` entry above, is whether adaptive _improves_
  anything on a real VRR panel — this pass proves only that the present mode is
  reachable.

- **`--fps` is observed on the wayland leg and in unit tests, and nowhere as a
  rate in a browser.** The limiter _waits_ on `Clock::Real` alone, so a headless
  run takes the flag, stores it and correctly does nothing with it — the macOS,
  Windows and null-backend legs still say nothing about the wait. The browser is
  no longer in that list the way it was: `Clock::Manual` now holds the limit,
  `crcbl::web::App::frame` applies it by skipping `requestAnimationFrame` ticks,
  and `a_capped_page_draws_on_the_ticks_its_grid_claims` in
  `crates/crcbl/src/web.rs` covers the skip, the un-stepped clock and the
  whole-gap step on the frame that follows. What no gate observes is a measured
  _rate_ in a real browser: `web/run-browser-e2e.sh` drives the real page but
  asserts nothing about how many rAF ticks were drawn on. `run_sandbox_paced` on
  the wayland leg is still the only place a measured frame time is asserted.

- **`apps/sandbox` duplicates a growing share of `Common`'s flags.** Its parser
  is deliberately its own (`crates/crcbl/src/args.rs`'s module docs make the
  case, and it is a real one: the sandbox takes `--camera` and `--title` and no
  `--seed`). The cost is that the sandbox is also the **only** sample the
  Wayland and X11 harnesses drive, so every flag added to `Common` is either
  written twice or untestable against a window system. `--pacing` and `--fps`
  were written twice. Worth deciding once: either `apps/sandbox` consumes
  `Common::consume` for the shared set and keeps its own arms for the rest, or a
  `Common`-consuming sample joins the harness scripts. Not attempted here
  because either is a change to what the harness runs, which is not something to
  do inside a flag slice.

## P5B — the job system, and the two decisions in front of it

**DECIDED 2026-08-30 — the `CRCBL_TARGET` build script (four lines,
`cargo::rustc-env` from `TARGET`) is taken; the mode-comparison limit stays a
documented limit.** Filed as work; not done yet. `crates/crcbl-jobs` carries the
spawn seam (`Spawn`, `Threads`, `Inline`, `Workers`, `default_spawner`), the
design's two communication primitives — `mailbox` (latest-wins triple buffer,
for states) and `ring` (bounded SPSC, for streams) — and the work-stealing
`pool` with `par_for` in both modes. The order is forced: the spawn seam and its
single-threaded fallback came first (a pool on `std::thread` would silently have
no browser story — spawning _compiles_ on wasm32 and returns
`UNSUPPORTED_PLATFORM` at run time), then the pool, then adoption, and the
browser's `Workers` backend behind the same seam last. The adoption slice found
**one consumer, not four**, and that is a fact about the samples rather than a
shortfall: `apps/horde`'s `steer_enemies` is on `par_for`, and every other
candidate collection is smaller than a single chunk — breakout has forty bricks,
asteroids at most forty-four rocks — so a `par_for` over them would be the
serial loop plus a pool. **The "two samples freeze a seam" rule has therefore
not been met**, and `Spawn::threaded` returning a `bool` is still the most
likely thing to give.

Still owed at that boundary: `PhysicsSystem::sweep_body` has no shared mirror
and `EntityOverlapQueries` has no entity-level sweep exclusion — both need
`bodies`, `transforms` and `entity_to_collider` widened into the view, which is
most of the system's state and was deferred for want of a caller. `sweep_bolts`
(the obvious first adopter) reduces into a shared hit list in an order the
scheduler would choose, so it still needs a design decision before it needs an
API. And `PhysicsWorld` has no `overlap_aabb_into` on the `&mut self` side, so
that owned form still allocates a `Vec` per call — `overlap_sphere_into` is the
precedent for fixing it when something runs it per body per tick.

- **`STEER_CHUNK` was chosen by argument, and the instrument to settle it now
  exists.** Sixty-four enemies a chunk keeps the split independent of the worker
  count and stays under the pool's queue capacity well past any crowd horde
  draws. `crcbl bench --scenario jobs --chunk N` sweeps the same shape of pass
  against the pool in isolation. **A debug-build sweep is not the answer**: at
  10 000 items on this machine, 32, 64 and 128 sit within noise of each other
  while 16 and 1024 are clearly worse, which says the current value is in the
  flat part of the curve and nothing more. Settling it wants a `--release`
  sweep, on more than one machine, against a workload shaped like the real
  separation pass rather than a synthetic mix.

The Miri and aarch64 evidence behind these orderings, the two corrections this
entry carried, and the pool's non-defect records are in docs/notes/simulation.md
under the same heading.

**The pool's own gaps still owed:**

- **The lost-wakeup window is argued, not tested.** A worker reads the
  submission count under the lock, searches once more, and only then sleeps
  while that count is unchanged; the second search is what closes the gap
  between the first search and the read. Making a test land inside that window
  needs an injection point the pool does not have. It is bounded rather than
  frightening: **waking a worker is throughput, never correctness** — the
  driving thread runs the chunks itself until they are gone, so a missed wakeup
  costs parallelism for one call and cannot hang it.
- **The pool is benchmarked in isolation now, and what is missing is a
  baseline.** `crcbl bench --scenario jobs` times `par_for` over a fixed
  synthetic workload, reports p50/p95/p99/max with the pool's own counters
  beside them, and refuses a percentile below the sample count at which a
  nearest-rank p95 is just the maximum. What it does not do is compare: there is
  no stored baseline, no `--compare`, and no threshold — separate rows of the
  profiling entry's list (_Profiling: five of the eight gaps are still open_).
  Until those land, two runs are compared by a person reading two blocks of
  output.
- **The bench's environment block has no target triple.** A binary cannot read
  one — Cargo hands `TARGET` to build scripts and nothing else, and `std` offers
  only `ARCH`, `OS` and `FAMILY`, which is what the block reports. A build
  script in `crcbl-cli` emitting `cargo::rustc-env=CRCBL_TARGET=$TARGET` is the
  four-line fix, and it was left out of the slice that would otherwise have
  introduced the first build script in that crate. It matters the moment
  `--compare` exists, because refusing a baseline from different hardware is one
  of the plan's decisions and `ARCH`/`OS` is a coarser key than a triple.

**The seam has one consumer, and one is not two.** `apps/horde` has used the
spawn seam without asking for anything back, which is evidence and not the two
samples this workspace's rule wants before a seam is frozen. `Spawn::threaded`
returning a `bool` rather than a richer capability is still the most likely
thing to give — horde works around it by handing `Pool::with_workers` an
`Inline` spawner when `--workers 0` is asked for, which is a caller saying
"threads, but none" through the only channel there is.

- **Cross-origin isolation is proved locally, and one page now uses it.**
  `web/jobs/index.html`, driven by `web/run-jobs-e2e.sh`, is the consumer: it
  constructs a shared `WebAssembly.Memory`, which is refused outright without
  the pair. The isolation half was already done: `web/tools/serve.mjs` sends
  `Cross-Origin-Opener-Policy: same-origin` and
  `Cross-Origin-Embedder-Policy: require-corp`, `web/build.sh --serve` runs it,
  and `run-browser-e2e.sh` refuses a run whose output does not contain the
  `crossOriginIsolated === true` check by name. Two cautions for whoever next
  touches the gate: the browser readback table in `web/run-browser-e2e.sh` was
  measured on Chromium 150 and this machine has 151, where the `Xvfb` +
  SwiftShader row no longer holds — **re-measure it before concluding the gate
  is broken**; and the Pages question is deliberately still open (GitHub Pages
  cannot set either header, `coi-serviceworker` is third-party JS) — if the shim
  is declined, the demos run single-threaded through `Inline` and the roadmap's
  `crossOriginIsolated` gate should be struck rather than left unmeetable.

- **`WORKER_STACK_BYTES` is 1 MiB by argument and nothing has measured it.** It
  was chosen to match the stack the linker gives the main thread. Each worker
  leaks one, and the TLS block beside it, on purpose — a pool worker's loop
  never returns, so there is no moment at which either could be freed. A
  subsystem thread with deep recursion or a large frame is the case that would
  find the number wrong, and the failure would look like the `__stack_pointer`
  one: corruption, not a clean overflow.

- **`spawn` cannot report a host-side refusal, and this is in the seam's
  grain.** A queued request that the page then fails to turn into a `Worker`
  cannot be reported: `Spawn::spawn` has returned `Ok` long before. The honest
  question stays `Spawn::threaded`, asked once at startup, which on wasm is
  false until `__crcbl_web_jobs_host_ready` has been called. What is **not**
  covered is a host that announces itself and then cannot deliver — the queue
  grows and nothing complains.

- **Only horde is driven on the threaded site, and every other demo is built for
  it and loaded by nothing.** `web/build.sh --threads` assembles every sample
  into `target/site-threaded/` with the worker-capable artifact and
  `wasm-loader-threads.js` beside it, because leaving any of them out would mean
  a second `DEMOS` list; only horde has a pass on the job pool, so only horde
  has anything to assert. The six that existed then were checked by hand once,
  2026-08-23 — each reaches "Playing." on the threaded site in Chromium, which
  is what the three shared-buffer fixes in the shared shim
  (`web/engine/wasm.js`, `demo.js`, `gpu-stream.js`) buy them — but **nothing
  re-checks it**, so a regression there is found by whoever next runs
  `./web/build.sh --threads --serve` and clicks through. Widening
  `run-horde-threads-e2e.sh` to boot each of them would cost a browser launch
  per demo and assert only "it plays", which `run-browser-e2e.sh` already does
  far better on the published artifacts.

- **`Options::default()` in `apps/horde` reads a process-global, which is a
  surprise where a reader does not expect one.** `crcbl::impl_web_pending!`
  opens a browser game with `<Options>::default()` and a page has no other way
  in, so `__crcbl_horde_prefill` parks the count in `args::REQUESTED_PREFILL`
  and the `Default` impl reads it back. Nothing native writes it, and `parse`
  overwrites the field from the command line, so no native behaviour depends on
  it — but a `Default` that is not a constant is the kind of thing a later
  reader will "simplify". The alternative was an argument on
  `WebPending::request`, which is a signature in `crates/crcbl` every sample
  would have to follow; declined for this slice's write set, and worth
  revisiting if a second sample ever needs to be configured from a page.

- **`game::STEER_THREADS` only grows, and can undercount but never overcount.**
  It is a process-global that is never reset, so a pool dropped and rebuilt
  contributes its threads to the total — which is what
  `__crcbl_horde_sim_threads`'s "has this ever left the calling thread" question
  wants and is wrong for any question about _now_. `STEER_COUNTED`, the
  thread-local flag that stops a thread being counted twice, is also what makes
  a build with broken TLS report one thread however many ran; that is the safe
  direction (the gate goes red) and it is the reason the counter is a flag
  rather than the stack-address scheme `web_worker_gate.rs` needs. Not covered
  by any native test: both statics are shared by every test in the binary and
  `cargo test` runs them in parallel, so any assertion on them races. The
  browser gate is the only thing that reads them.

- **The threaded loader's `setInterval` drain never stops.** `Spawn::spawn`
  queues and returns, and a pool's workers are spawned inside `boot()` — long
  after the loader has handed its exports back — so `wasm-loader-threads.js`
  polls `__crcbl_web_jobs_pending` every 16 ms for the life of the page. One
  integer call per tick, and `globalThis.crcblWorkers.stop()` clears it, but
  nothing calls that: the demo's own teardown is in `web/engine/demo.js`, which
  knows nothing about workers. Harmless on a gate that closes the tab; worth a
  hook if a threaded site ever becomes something a person leaves open.

- **The threaded loader announces four workers and the number is a guess.**
  `DEFAULT_WORKERS` in `web/tools/wasm-loader-threads.js`, overridable with
  `?workers=N`. It is deliberately not `navigator.hardwareConcurrency` — on this
  machine that is 32, and a pool sized to it is 31 `Worker`s each holding the
  megabyte of stack `workers::WORKER_STACK_BYTES` leaks on purpose — but nothing
  has measured what horde's steering pass actually wants, or where the browser
  starts refusing to start workers.

- **Both browser gates cover one engine on one platform.** `web/run-jobs-e2e.sh`
  runs `web/jobs/` in headless Chromium and asserts a chunk ran on a thread that
  is not the driver, on its own stack and with its own thread-locals — plus the
  four things node cannot reach (a `Worker` taking a cloned
  `WebAssembly.Module`, the shared memory existing at all, the main thread
  driving the pool, and a non-threaded artifact being refused workers).
  `web/run-horde-threads-e2e.sh` runs the horde demo on the threaded site, under
  Xvfb because it needs a WebGPU device, and asserts
  `__crcbl_horde_sim_threads() >= 2`. Measured on **Chromium 151, Linux, this
  machine only**: horde steered on four threads with a pool of three workers,
  and on one thread with a pool of none on the published artifact.

  Not covered, stated as gaps rather than excused: **Firefox and WebKit** — the
  structured clone of a `WebAssembly.Module` into a `Worker` and the
  `Atomics.wait` main-thread rule are the two places engines have differed, and
  neither has been tried; **macOS and Windows** — `browser-launch.mjs` handles
  both and nothing has run there. Pointing it at another browser is one
  environment variable (`CRCBL_CHROMIUM`), so the Firefox answer is cheap and
  worth having before anyone relies on the backend.

- **`check-exports.mjs` still does not see `web/jobs/main.js`.** The tool scans
  `web/engine` (its `JS_SHARED`) plus the demo's own `main.js` for `.__crcbl_…`
  uses and fails when one is missing from the artifact. The host half moved into
  `web/engine/` when the demo loader started needing it, so the
  `__crcbl_web_jobs_*` symbols `jobs.js` and `jobs-worker.js` call are now
  asserted against every demo artifact — the "strictly larger check" this entry
  used to propose, taken for free. `web/jobs/main.js` calls two more of them
  (`__crcbl_web_jobs_host_ready` directly, for its `force-host-ready` red
  switch, and `__crcbl_web_jobs_pending`) and is still outside the scan; a typo
  there fails the browser gate loudly and immediately, so nothing is silently
  uncovered.

- **Neither `web_worker_gate.wasm` has `check-exports.mjs` over it, and
  `--gate-only` is where that becomes visible.** `check-exports.mjs --threads`
  runs once per _demo_ inside `web/build.sh --threads`; the gate example has
  never been one of its subjects, and `--gate-only` skips the demo loop, so a
  `web/run-jobs-e2e.sh` run reaches the browser having export-checked nothing.
  What covers the threaded one instead is `worker-gate.mjs`, which `--gate-only`
  does still run: it refuses an artifact that does not import a shared
  `env.memory` and then _uses_ `__stack_pointer`, `__wasm_init_tls`,
  `__tls_size` and `__tls_align`, so every symbol the link arguments ask for is
  exercised rather than merely listed. The plain artifact — the negative control
  — is covered by nothing but the page loading it; if its `gate_*` exports
  stopped being emitted the failure would read as "the refusal check is wrong"
  rather than "the artifact is empty".

- **`crcbl_jobs::workers`'s module docs still name only the node gate.** The
  last line of that module's header says "`web/tools/worker-gate.mjs` is that
  sequence, run against a real artifact"; `web/run-jobs-e2e.sh` is now that
  sequence in a browser and `web/run-horde-threads-e2e.sh` is a real sample
  running on it, and both should be named beside it. Its "a browser has no demo
  driving this" framing is out of date for the same reason. Not done here or in
  the slice before it, both times because the write set excluded `crates/`.

- **`--max-memory` is passed and only reachable as the maximum the gate reads
  back out of the import.** Unchanged from when `--threads` landed.

- **`+mutable-globals` is asserted and cannot be made to fail.** Dropping it
  from `-C target-feature` changes nothing — the artifact still exports a
  `__stack_pointer` JS can write. Forcing the opposite, `-mutable-globals`,
  makes `rust-lld` refuse to link:
  `mutable global exported but 'mutable-globals' feature not present in inputs: __stack_pointer`.
  With `--no-check-features` added to suppress that, the global is still mutable
  and still writable. The check's _mechanism_ has teeth — writing an immutable
  global throws `TypeError: Can't set the value of an immutable global`,
  verified against `__tls_size` — but on this toolchain no flag combination was
  found that makes `__stack_pointer` fail it. Belt and braces, not a guard.

- **`--shared-memory` cannot be dropped on its own.** Without it `rust-lld` does
  not synthesise `__wasm_init_tls`, `__tls_size` or `__tls_align` at all, so the
  link fails on the `--export` of them before an artifact exists. The isolated
  red check meant dropping those three exports as well, and then the gate
  reports the unshared memory by name. The flags are not independent.

- **Both threaded gates are wired into CI, in one job, and neither has ever run
  on another OS.** `ci.yml`'s `jobs-worker-e2e` installs `nightly-2026-07-02`
  with `components: rust-src` and runs `web/run-jobs-e2e.sh` and then
  `web/run-horde-threads-e2e.sh`. One job rather than two because the
  `-Z build-std` output is the expensive half and a second job would rebuild
  std. What is **not** covered: the runner is `ubuntu-latest` and the browser is
  whatever Chrome the image ships, so the two engine questions below — Firefox's
  and WebKit's structured clone of a `WebAssembly.Module`, and their
  `Atomics.wait` main-thread rule — are as untried as they were.

## A weekly job that goes red is invisible, and it happened twice at once

`cron.yml`'s miri job was failing from 2026-08-17 to 2026-08-23 and nothing said
so. All three causes are fixed and `cargo miri test --tests -p crcbl-jobs` now
runs per commit in `ci.yml`; the three causes are in docs/notes/ci.md under the
same heading. What is not fixed:

**The third one generalises, and nothing guards it:** any test landing in one of
the six interpreted crates that runs for seconds natively can push this job past
its timeout, and the only thing that would say so is the weekly run itself.

**The other five crates stay weekly**, for the reason `cron.yml` gives:
interpreting the full list is minutes per PR. What changed on 2026-09-25 is that
a red scheduled run is no longer silent: `cron.yml`'s `report` job opens an
issue titled "Cron: a weekly check failed", or comments on the open one, so a
failure reaches a notification. Chosen over moving the census per-PR, running it
nightly, or accepting it. Not yet seen to fire: it needs a scheduled run that
fails.

## What the scaffold's gate does not cover

`crcbl new`'s template now hosts `crcbl::engine::Loop`, and the scaffold e2e
compiles it, lints it, runs its three unit tests, runs it headless, and — since
the sway start-up moved into `crates/crcbl-shell/tests/sway-session.sh` — runs
it **windowed** against a private headless compositor, asserting the summary
reports the wayland shell at the size the template asks for. Against the null
backend by default and against lavapipe in CI (`CRCBL_CLI_E2E_BACKEND=vk`). What
is left:

- **Nobody has looked at the scaffold.** The windowed pass asserts the window is
  the size it asked for and that frames were presented; it does not assert what
  is _in_ them. Whether the pause menu, the fullscreen toggle and the debug
  panel look right in a generated project is still `cargo run` on a desktop,
  then `ESC`, `F11`, `F3`. Same class as every other "nothing has looked at it"
  entry in _Coverage gaps_.

- **Vulkan validation is not gated on it.** Run by hand against lavapipe with
  `CRCBL_VK_VALIDATION=1 CRCBL_VK_SYNC_VALIDATION=1`, the template's graph is
  clean — 30 frames, no layer messages. It is not in CI because a validation
  error only _logs_: `crcbl run` still exits zero, so the step would be a check
  that cannot fail. Gating it needs the scaffold e2e to read the child's stderr
  for layer messages, or `crcbl-vk` to grow a "fail on validation error" mode
  the sample harnesses could share.

Every combination of {born borderless, toggled with `F11`, imposed by the window
system} × {honoured, refused} is now executed by a harness on both Wayland
(`run-wayland-e2e.sh`) and X11 (`run-x11-e2e.sh`, with and without
`CRCBL_E2E_X11_WM`) — and the X11 F11 pass asserts the summary line's extent
after a clean `WM_DELETE_WINDOW` close as well as the engine's own mode line.
`crates/crcbl-shell/tests/bin/send_key_wayland.rs` and `send_key_x11.rs` are
what drive `F11` at a running sample from outside its process. What is still
uncovered:

- **The null GPU backend is excluded from every mode assertion, and correctly.**
  It presents by doing nothing, so no `wl_buffer` is attached, so the surface
  never maps: `swaymsg -t get_tree` lists no `app_id` for a null-backend run
  where a Vulkan one lists `sh.kryptic.crcbl.sandbox` — observed, not inferred.
  An unmapped surface gets no fullscreen configure, so any mode assertion there
  would be checking a window the compositor does not have.
- **`F11` is only pressed at the sandbox, never at one of the four games.** The
  games take the same engine-owned path (`crcbl::engine::FULLSCREEN_KEY`), but
  no harness presses the key at a running game — only at the sandbox, on both
  platforms.
- **macOS and Windows have shell backends now, and neither has a game-level mode
  pass.** P5C built both, and each has an end-to-end suite that opens a window,
  flips its mode and reports injected input — but that is the _shell_ being
  driven directly. Nobody presses `F11` at a running sample on either, the way
  `run-wayland-e2e.sh` does: Windows would need the key sender pointed at a game
  rather than at the suite's own window, and macOS has no renderer to run a game
  with until `crcbl-mtl` can present — permanently so, since the 2026-08-05
  decision makes Metal the only Apple path. See the platform sections below.

## What the deleted 15-windowing plan left unbuilt (2026-09-24)

The plan's rules — bindings not frameworks, the two display modes, the display
catalogue, the seam and its capabilities, the clipboard mime set, files-in
drag-and-drop — are in `docs/notes/backends.md` under _What the deleted
15-windowing plan left behind_. The unread display keys are
[quality settings](backlog/rendering-quality-preset-rows.md), HDR output under
_HDR display output_, render scale in
[the upscale pass](backlog/rendering-upscale-pass.md), and IME pre-edit under
the Win32 and AppKit sections below. Two things had no entry.

### Letterboxing is a sample's job, not the engine's

The plan made letterboxing in the renderer the **universal fallback** that must
always work: tiling window managers and compositors can force any size, and
Wayland has no aspect hint at all (`ShellCaps::ASPECT_HINT_HONORED` is clear
there). No engine code letterboxes a frame. `apps/asteroids/src/gpu.rs` and
`apps/breakout/src/gpu.rs` each compute their own viewport, and neither calls
`crcbl_shell::AspectRatio::fit`, the shared letterbox computation whose doc
comment exists so nobody writes it twice; `crcbl_render::atlas_view` letterboxes
only a debug view. Verified 2026-09-24 by grepping for letterbox and pillarbox
across `crates/` and `apps/`.

**What it would take:** an engine-owned letterbox from the aspect in a window's
`SizeConstraints` to a viewport and clear bars, then moving the two samples onto
it. Golden frames of letterbox correctness belong with it (next entry).

### Shell soak and DPI-matrix suites

The plan's testing section asked for three things against the real backends
under a nested compositor (sway headless, Xvfb) in CI: resize-storm and
mode-flip **soak** tests, letterbox golden frames, and a DPI matrix in which
scale-factor changes mid-session (a simulated monitor drag) never leak a
wrong-size swapchain.

What exists, by test name (2026-09-24): `win32_e2e.rs` has a resize storm that
must arrive as one event; the Wayland and X11 suites each switch mode and resize
from outside once per test; `seam_from_outside.rs` drives a resize storm, a
scale change and a mode switch against `HeadlessShell` only. **Done on Wayland
(2026-10-22):** `run-wayland-e2e.sh`'s `run_sandbox_soak` puts one sandbox
through four F11 round trips, eight resizes from outside and the output's scale
set to 2 and back, each reaching the swapchain as a reconfigure at the size it
implies, and the run closes clean (green on the office laptop's Intel iGPU under
headless sway). **Owed:** the same loop on X11, and any letterbox golden (there
is no engine letterbox to photograph yet).

## What the Win32 backend has and has not been run against

The whole of `crates/crcbl-shell/src/win32/` and its e2e suite were written on a
Linux machine and are cross-checked with
`cargo check`/`cargo clippy --target x86_64-pc-windows-msvc`, which do not link
and do not run — **a cross-check proves the code typechecks and nothing more**.
The e2e suite has since run on `windows-latest` in CI (W1–W4 and the rounds
after), so the window lifecycle, input, clipboard and mode flips are executed;
everything below is what those runs still do not reach.

The runner's own character — a real, non-idle 1024x768 desktop with a contested
foreground and messages this process did not cause — is in docs/notes/ci.md
under the same heading, and it binds any Windows test written from now on.

### Unverified, in the order it would hurt

- **The hand-declared Win32 structure layouts are witnessed on x64 only.**
  `crates/crcbl-shell/src/win32/ffi/sdk_layout.rs`, and the `sdk_layout` modules
  of `crates/crcbl-shell/tests/bin/send_input_win32.rs` and
  `crates/crcbl-shell/tests/win32_e2e.rs`, check every structure declared there
  against the `windows` crate's declaration of it, which is generated from
  Windows' own metadata (the rows are explained in
  `crates/crcbl-shell/src/win32/sdk_witness.rs`): size, alignment, every field's
  offset, and every field's type — signedness included, with a newtype compared
  by its inner primitive — down each arm of a union the Rust side flattens. The
  C-probe numbers stay for offsets and widths: `ffi`'s
  `the_structures_match_the_c_layout`, which runs on every host, and the test
  programs' const blocks. Still not checked: any Windows target other than x64,
  since CI builds no other (`APPBARDATA` is `pack(1)` on x86 in the SDK);
  `WndClassExW::lpfn_wnd_proc` beyond its offset and width, because the SDK
  spells the procedure's signature in newtypes; an arm the Rust side leaves out
  (`RAWHID`, `HARDWAREINPUT`, `DEVMODEW`'s printer arm), which only the union's
  size covers; and the `windows` crate's own metadata, which the witness trusts.
  `DropFiles` is 4-aligned against the SDK's `pack(1)` on purpose, and the
  witness asserts that difference rather than equality.
- **`WM_INPUT`'s absolute path has only met injected reports.** On 2026-09-22,
  on the RX 7900 XTX desktop, a `SendInput` move with
  `MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE` arrived as a raw report with
  `usFlags = MOUSE_MOVE_ABSOLUTE` and the normalized coordinates in
  `lLastX`/`lLastY` (measured with temporary logging, since removed), so
  `win32_e2e`'s `an_injected_absolute_move_is_differenced_into_raw_motion` now
  drives `pointer::RawMotion`'s absolute branch through
  `input::absolute_screen`. Still not run: the `MOUSE_VIRTUAL_DESKTOP` space
  (the sender never sets `MOUSEEVENTF_VIRTUALDESK`), a report from a real
  absolute device (a remote-desktop session or a tablet), and the test on
  `windows-latest`, whose first CI run is what says whether that image delivers
  injected absolute moves as absolute.
- **`ClipCursor` and `SetCursorPos` are restricted to the foreground process.**
  The two pointer tests call `SetForegroundWindow` first; if a GitHub runner
  refuses the foreground, both fail — a finding about the runner, not the
  backend.
- **`MapVirtualKeyW(.., MAPVK_VK_TO_CHAR)` is assumed to answer the uppercase
  letter**, which `input::unshifted` then lowercases so a rebind menu reads the
  same as on Linux; if the call already answers lowercase, the lowercasing is a
  no-op and nothing changes. The test asserts the lowercase result either way.
- **The `ShowCursor` balance is asserted through the count itself**
  (`cursor_display_count` reads it by moving it and putting it back). That test
  is the only thing standing between this backend and an invisible cursor for
  the rest of a session, so it is the one to keep rather than relax.
- **Clipboard contention is covered by timing, and one outcome by a log line.**
  `crcbl-e2e-win32-clip hold <ms>` keeps the clipboard open from another
  process. `a_clipboard_another_process_holds_briefly_is_waited_for` holds it
  for a fraction of `win32::clipboard::OPEN_BUDGET` and finds `Opened::After`
  only through the `debug!` line `read_clipboard` logs, so rewording that line
  breaks the test. A round whose read starts after the hold has ended is
  retried, up to the test's own round limit. The write under a short hold is
  asserted to succeed, not to have waited.
  `a_clipboard_another_process_will_not_release_is_refused_within_the_budget`
  holds it far past the budget and gets `Unavailable` and the `Backend` error.
  Both were run on the RX 7900 XTX desktop only; CI has not run them yet. The
  clipboard tests also share the desktop's clipboard, so two Windows suites in
  parallel would interfere, which is why the e2e suite is `--test-threads 1`.
- **No sample-level pass in CI.** The Linux suites run the sandbox and press F11
  at it, and `samples-windowed` runs every sample in a window; Windows has
  neither in CI. `tools/run-samples-windowed.ps1 -Backend vk|dx12` is the
  Windows port of `tools/run-samples-windowed.sh`. It reads `SAMPLES`,
  `SAMPLE_FRAMES`, `VIEWER_MODEL` and the `AUTOEXEC_*` constants out of the bash
  script, so there is one table and `tools/check-windowed-samples.sh` guards
  both scripts. It asserts exit 0, the frame count, the win32 shell, the
  requested extent and `windowed`, and no teardown-leak line. It also runs the
  autoexec pair. What is still open:
  - **No CI step, by decision, on cost.** Measured on 2026-09-22 on the RX 7900
    XTX desktop (32 logical processors). Against the lavapipe build
    `vk-e2e-windows` pins (Mesa 26.1.5, `GALLIVM_PERF=nopt`, no validation
    layer), the 23-sample loop took **196 s** and the whole script **240 s**.
    Per sample it ranged from 0.2 s (`bare`) to 37.7 s (`tumble`); `lantern`
    took 20.9 s, plus 21.8 s and 21.3 s for the two autoexec runs. Linux's
    `samples-windowed` step took **640 s** on CI (run 35721821179). A Windows
    runner is slower than this desktop and adds the layer and the self-test run,
    so a lavapipe step is well past the five-minute budget.
  - **WARP, measured 2026-09-25 — the decision input for a dx12 step.**
    `GpuContext` now honours `CRCBL_ADAPTER`, so
    `CRCBL_ADAPTER=cpu tools/run-samples-windowed.ps1 -Backend dx12` runs every
    sample on the Microsoft Basic Render Driver (each sample's `hal:` line read
    `pinned by CRCBL_ADAPTER=cpu`). Same desktop, no D3D12 debug layer
    installed, so validation was not checked: all 23 samples and both autoexec
    runs passed, the 23-sample loop took **309.8 s** and the whole script,
    including its build step, **422.9 s**. Per sample it ranged from 2.2 s
    (`bare`) to **122.1 s (`shard`)**, then 40.4 s (`tumble`), 17.5 s
    (`lantern`, plus 14.9 s and 15.5 s for the autoexec pair) and 16.5 s
    (`quarry`); everything else was under 12 s. So WARP is slower than lavapipe
    here (309.8 s against 196 s), and `shard` alone is over a third of the loop.
    As it stands a WARP step is also past the five-minute budget; the options
    are a step that skips or shortens `shard` (and `tumble`), or a trial step
    with `continue-on-error` on `dx12-e2e` to measure a runner. Still unchecked:
    that WARP is what `windows-latest` enumerates for dx12. **Decided
    2026-09-25: no windowed WARP step for now.** Skipping `shard` and `tumble`
    would leave the step proving least where the samples are heaviest, and a
    `continue-on-error` trial adds minutes to every push to produce a number
    nobody gates on. The headless dx12 suites already run on WARP in CI; revisit
    when the samples' own cost drops or a faster runner is available.
  - **dx12 validation grading has never run against a debug layer.**
    `crcbl-dx12` now logs `crcbl-dx12: validation enabled (` once a device's
    info queue is reachable (`debug::attach`), and `debug::TeardownLog`, the
    last field of `DeviceInner`, reads the queue after everything else the
    device owns is released and logs each kept message from `crcbl_dx12::debug`
    as `dx12 validation: …` at error or warn, then the
    `crcbl-dx12: validation messages read at device teardown` line with the
    counts. It reads without clearing, so `debug::Validated` in the device tests
    still sees every message. `tools/run-samples-windowed.ps1 -Backend dx12`
    sets `CRCBL_DX12_VALIDATION=1` and grades each sample with
    `crcbl_dx12_validation_saw_nothing` in `tools/vk-validation-log.sh`, which
    also refuses a log with no teardown line (a device never dropped never read
    its queue). Checked: `teardown_lines` unit tests, the helper's dx12 fixture
    logs in `tools/vk-validation-log-test.sh`, the helper called through Git
    Bash from PowerShell on a fixture, and a mutant of each check going red. Not
    checked: no machine here has the Graphics Tools feature, so no real
    debug-layer message has been seen in a log, the script has not been run with
    dx12 validation on, and whether every sample drops its device before exit
    (which the teardown line requires) is unverified. There is no dx12 self-test
    pass either: `crcbl-dx12` has no switch that commits a violation in a
    running binary, as `CRCBL_VK_VALIDATION_PROVOKE` does for vk, so the check
    has never gone red on a real log. Adding one would be the next step.
  - **The vk validation half has never run against a layer.** No layer is
    installed on the desktop, so every local vk run used `-NoValidation`.
    `crcbl_validation_saw_nothing` and `crcbl_validation_layer_checked` are
    called through Git Bash, which is found through `git --exec-path`. That
    plumbing was checked against fixture logs (clean, complaining, no layer,
    provoked and unprovoked). With validation on and no layer, a run fails on
    the first sample with "never loaded the layer". The self-test pass, which
    must go red on an injected message, has not run anywhere.
  - **The autoexec root moves through `USERPROFILE`, not `APPDATA`.** Measured
    with `dirs` 7.0.0 on Windows 11 26200: `dirs::config_dir` is
    `SHGetKnownFolderPath(FOLDERID_RoamingAppData)`, and `APPDATA` in the
    child's environment moved nothing, alone or with `LOCALAPPDATA`. Setting
    `USERPROFILE` does move it, because the known folder is stored as
    `%USERPROFILE%\AppData\Roaming` under `HKCU\...\Explorer\User Shell Folders`
    and is expanded against the process's environment. If that directory does
    not exist, `config_dir()` answers `None`. The script reads the registry
    value rather than assuming it, and fails on a machine whose AppData is not
    under `%USERPROFILE%`. It builds every sample first and starts the binaries
    directly, because `USERPROFILE` would also move `cargo`'s and `rustup`'s
    homes. Fault injection confirmed both new refusals fire: a seed equal to the
    default fails the seeded run, and a control profile with no `Roaming`
    directory fails the control run. Considered and not built: a
    `CRCBL_CONFIG_DIR` override in `NativeStorage::config_root`. It would be
    platform-independent and would not depend on shell folder behaviour, but it
    is a new public knob in `crcbl-store`, and `USERPROFILE` works without one.
    Build it if the `USERPROFILE` route breaks, for example on a runner with
    redirected folders.

  **What has been run:** on 2026-09-15, on a Windows 11 desktop with an AMD
  Radeon RX 9060 XT, every sample ran windowed for 120 frames on both backends,
  by hand. On 2026-09-22 the script ran green on the RX 7900 XTX desktop (driver
  32.0.21036.18): `-Backend dx12` in 33.2 s and 37.1 s for the 23-sample loop,
  and `-Backend vk -NoValidation` in 60.8 s, the autoexec pair passing on both.
  Neither validation layer was installed, so none of these runs says anything
  about validation.

### The shell suites on a real desktop (2026-09-21)

`run-win32-e2e.ps1` and the ordinary `crcbl-shell` sweep were run by hand on a
Windows 11 (build 26200) desktop with an AMD Radeon RX 7900 XTX (driver
32.0.21036.18). The first run turned up two real findings, both about the suite
rather than the backend:

- **The wheel test assumed the default scroll direction.** This desktop has
  Settings' "Scroll direction" reversed (`ReverseMouseWheelDirection = 1` under
  `HKCU\Control Panel\Mouse`), and Windows applies that before any window sees
  the message, `SendInput` included, so an injected notch away from the user
  arrived as `Lines { y: -1.0 }`. The backend was right to pass the sign
  through; the test now reads the setting (`desktop::wheel_reversed`). CI's
  runner has no such value, so its expectation is unchanged. It failed 4 of 4
  runs before the fix.
- **Three `#[ignore]`d pointer-clip tests had been running nowhere.** Their
  ignore reason and docs/notes/ci.md both said the harness runs them, but its
  `--test win32_e2e` selection left out the library binary they live in. The
  harness now selects `binary(win32_e2e) | test(/^win32::shell::tests::/)`.

After both fixes: **48 of 48** under the harness (16 e2e plus the 32 in-crate
`win32::shell::tests`, the three pointer-clip tests included), and the ordinary
sweep's **279 of 279**.

**One failure, since explained:** the held-key test (then
`a_second_injected_press_of_a_held_key_produces_no_second_event`) failed once in
the first full run. The per-device id work later showed that Windows reports a
second injected down of a held key as an auto-repeat whenever a raw keyboard
registration is active, and drops it otherwise (ten of ten each way). The likely
cause of that one run is another program on the desktop registering raw keyboard
input; not verified. The test now accepts either system answer and is renamed
`a_second_injected_press_of_a_held_key_is_never_a_fresh_press`.

Still true after this run: the input was all injected, since nothing typed on a
real keyboard is part of any test, and the IME and real drag cases above are
unchanged.

### Real keyboard, mouse and drag, by hand (2026-09-21)

`tests/bin/hands_on_win32.rs` (`crcbl-e2e-win32-hands-on`, `win32-e2e` feature)
prompts a person through each step in its window's title bar and checks what the
shell reports. It is never run by CI. Run once by the user on the RX 7900 XTX
desktop, with a MonsGeek keyboard and a VID 3710 mouse, it passed all 13 steps:

- Real scancodes arrive as `keys::scancode` expects, the extended ones included:
  `A` is `0x1E`, `ArrowUp` `0xE048`, right Ctrl `0xE01D`. So do the key code,
  the keysym, and the `TextCommit` that `TranslateMessage` builds.
- The driver's typematic repeat: a two-second hold of `J` gave 60 repeats, the
  first 500 ms after the press and then every 31 ms (the median). That is
  Windows' default repeat delay and rate, measured from the events' own
  `GetMessageTime` stamps, so the timestamps do belong to the message being
  dispatched.
- Left, right, middle and Back buttons press and release at client coordinates,
  and one wheel notch away from the user reads `Lines { y: -1 }` under that
  desktop's reversed scroll setting.
- Raw relative motion from a real mouse, and a real drag of a file from Explorer
  (`DroppedFile` with an existing path and a client position).

Still not covered by it: a real Forward button (the prompt asks only for Back;
`win32_e2e`'s
`the_back_and_forward_buttons_clicked_by_another_process_are_told_apart` injects
both since 2026-09-22) and a real absolute raw device.

### Touch on Win32: what was measured and what was not (2026-09-21)

`ShellCaps::TOUCH` is set, from `WM_POINTER*` messages for `PT_TOUCH` pointers.
`win32_e2e` injects contacts with `InitializeTouchInjection`/`InjectTouchInput`
from the sender process. The machine it passed on has **no touchscreen**
(`SM_DIGITIZER` and `SM_MAXIMUMTOUCHES` both 0), so injection needs no
digitizer. CI's `windows-latest` image allows it too: `win32 e2e (real desktop)`
passed with both touch tests on `fb4266c0` (run 35596202377).

- **A pinch is promoted to a synthesized Ctrl key, so secondary contacts are
  kept from `DefWindowProc`.** With every pointer message passed to the default
  handler, two fingers moving apart delivered `ControlLeft` pressed and released
  (a key nobody pressed) and no click for the first finger: Windows' legacy
  promotion turns a pinch into the Ctrl+wheel that means "zoom". The backend now
  answers non-primary touch messages itself (see `POINTER_MESSAGE_FLAG_PRIMARY`
  in `win32::proc`). The two-finger test failed with the Ctrl events before that
  and passes after.
- **Not measured:** a real finger, so real digitizer timing, palm rejection, and
  whether a real edge swipe arrives as the `Cancelled` this maps it to (a
  cancelled `WM_POINTERUP` or a `WM_POINTERCAPTURECHANGED`). Press-and-hold,
  which Windows promotes to a right click for the primary contact, is left to
  `DefWindowProc` and untested. `DeviceId` for touch is a constant
  (`input::TOUCH_DEVICE`), like the keyboard and pointer ones.
- **Flakes seen in the same session, not reproduced:** one full harness run in
  seven failed `a_pointer_driven_by_another_process_moves_clicks_and_scrolls`
  (its message was not captured), and one ordinary sweep in seven failed
  `the_pointer_enters_moves_clicks_scrolls_and_leaves` ("WM_MOUSEMOVE is not raw
  motion") and `wait_events_genuinely_blocks`. Twelve targeted reruns of the
  touch tests followed by the pointer test passed, as did every later run. The
  user confirmed they were using the machine during some of these runs, and real
  mouse input on the same desktop explains all three, so they are not counted as
  defects. If one recurs on CI, where nobody is at the desk, suspect leftover
  state from injected touch first. The same applies to the held-key failure
  recorded in the entry above.

### Owed on the Win32 backend

- **A long load on the loop thread: what `Shell::keep_alive` leaves open.** EW
  reported the ghosting on 2026-09-22 (a 15 s asset load under contention, no
  pump). The seam now has `Shell::keep_alive`, which lets the window system run
  and keeps every event for the next pump, and `Booted`'s docs tell a loader to
  call it. `a_load_that_keeps_the_window_alive_is_never_hung_and_loses_nothing`
  in `win32_e2e.rs` checks it with `IsHungAppWindow`: the same load without the
  calls is judged hung, and with them it is not. Still open:
  - **EW has to call it.** The fix is a seam, not a behaviour change, so the
    report closes only when EW's loader takes the turns.
  - **What `ForwardRenderer::with_scene_serviced` leaves.** EW's scene start was
    one `with_scene` call (821–906 ms measured by EW); the serviced variant now
    calls back between uploads and before each pipeline batch, and `apps/viewer`
    passes `keep_alive`. Measured on the RX 7900 XTX with the viewer on EW's
    `heist-sandbox.gltf`: pipeline creation is the cost (about 90% of a 2.2–2.4
    s cold-shader-cache build; about 0.1 s of uploads either way), and the
    longest gap left is one forward colour pipeline, 313 ms on vk and 361 ms on
    dx12 cold. Still open:
    - `with_scene_on_path` has no serviced variant (lantern, alcove, quarry,
      sundial and tide call it); add one when a caller needs it.
    - `ForwardRenderer::add_view` and the browser start path pass a no-op, so
      they are not serviced. The viewer's reloads no longer need it: they build
      on a worker (below).
    - `DrawGen::new` builds its compute pipelines in one gap (167 ms cold);
      splitting it changes a public signature nobody needs yet.
    - The floor is one pipeline compile. Lower needs asynchronous or cached
      pipeline compilation — considered and declined for now.
    - Not measured: EW's own scenes, and any machine under real contention (the
      8x EW saw is extrapolated). AMD caches compiled shaders per executable, so
      a renamed exe is how a cold build is reproduced.
  - **The engine's own start-up is not covered.** `wait_for_configure` pumps,
    but a game's `Gpu::open` (device, swapchain, pipelines) gets the shell as
    `&S` and cannot take a turn. Nobody has measured it past five seconds, even
    under contention. If it is, that path needs `&mut S`, or a device open that
    returns control between steps the way `PolledBoot` does.
  - **A close request cannot stop the load.** `keep_alive` keeps the request for
    the first frame, so the window stays open until the load finishes. A loader
    that wants to abort has to pump and handle events itself. No helper offers
    that yet.
  - **Loading on a worker: the viewer does it, the engine has no helper.**
    `apps/viewer`'s `Gpu::build_in_background` reads and converts a document and
    builds its renderer on a worker through `crcbl_jobs::Spawn`, on a clone of
    the device from `GpuContext::shared_device`, and installs it from `draw`
    while the old document keeps drawing under an "Opening …" panel
    (`apps/viewer/src/opening.rs`). That covers the viewer's re-export,
    window-drop and shelf opens. Not covered: the viewer's start-up (`Gpu::open`
    still builds on the loop thread, serviced by `keep_alive`) and the browser
    (no thread there can reach the device). Not done: an engine helper or a
    sample other games can copy, and EW's loader has not moved. Verified by
    `a_document_opened_in_the_background_is_built_off_the_calling_thread` on the
    null device, which goes red when the build runs inline. **Measured on
    Linux** by office-crcbl, 2026-11-04 (NVIDIA MX550, Vulkan): a re-export's
    worst frame was 163–173 ms at v0.17.1 and 16.9–17.5 ms at `ce452ab5`.
    Whether the 17 ms left is the install on the loop thread is a guess, not
    checked. Not measured: Windows, and a driver that serialises pipeline
    compiles.
  - **Only the Win32 half is verified.** The Wayland, X11 and AppKit versions
    are the steps each backend's `pump` already ran, split out. They were
    checked with cross-target clippy only. The Wayland `pong` it relies on is in
    `process_raw`. X11 advertises no `_NET_WM_PING`, so no window manager pings
    it.
  - `DisableProcessWindowsGhosting` would hide the symptom (the window stops
    greying, but clicks still queue unanswered). Considered and declined as a
    fix.
- **The log file's loose ends** (`crcbl_store::enable_log_file`,
  `crcbl_core::log::attach_file`). The file itself shipped; these did not:
  - **A hook set after `attach_file` replaces the log file's panic hook** unless
    it chains to `std::panic::take_hook`'s result. `attach_file` chains to
    whatever was set before it, but a game setting its own hook later silently
    drops the file line. Separately, `take_hook` and `set_hook` are not one
    atomic step, so a hook set on another thread between the two is lost
    (`std::panic::update_hook` would fix that; it is unstable). Not verified
    beyond reading the std API. Opting out is
    `crcbl_core::log::attach_file_without_panic_hook`.
  - **No `--log-file` flag, only `CRCBL_LOG_FILE=1`.** `run_front_end` receives
    an already-parsed, game-generic `Invocation<O>`, so a `Common` flag would
    need every sample to act on it or `run_front_end` to see `Common`. A game
    with its own parser maps its own flag onto `enable_log_file` in one line.
  - **The size cap stops the file rather than rotating it**, keeping the start
    of the run and losing the end. Deliberate for now (see `log::file` docs); a
    runaway run past `LOG_FILE_MAX_BYTES` loses its final lines.
  - **The macOS arm of `NativeStorage::log_root` (`~/Library/Logs/<app>`) has
    only been through cross-target clippy**, and the Linux arm only through
    Linux clippy; the test `the_log_root_is_named_per_platform_and_not_created`
    ran on Windows alone.
  - A second instance of the same game rotates the first's open file to
    `<app>.1.log`, where the first keeps writing (std opens files with
    `FILE_SHARE_DELETE` on Windows, and Unix renames open files freely). Not a
    bug, but the two runs' files are then misnamed.
- **An exe icon and version resource helper — declined for now.** EW asked
  whether the engine should provide one; embedding a `.res` needs either
  `rc.exe` from the Windows SDK at build time or a new build dependency
  (`embed-resource`, `winres`), and a new dependency is the user's call. EW owns
  it in its own `build.rs`; revisit if a second game wants the same.

- **Drag feedback: there is only a drop, never a conversation.** `WM_DROPFILES`
  is a notification; `DragEnter`/`DragOver`, a drop cursor, non-file formats and
  copy-versus-move all need `RegisterDragDrop` and an `IDropTarget` — COM, with
  `OleInitialize` on the pumping thread and an apartment this crate does not
  own. Considered and declined for W3 (it buys feedback rather than drops, and
  `ShellEvent::DroppedFile` is what the seam actually names); owed before the
  editor's asset browser wants a drop target that looks like one (P12).
- **A real Explorer paste of files the engine copied has not been watched.** A
  `MimeType::UriList` offer publishes `CF_HDROP` and a `Preferred DropEffect` of
  `DROPEFFECT_COPY` beside the registered `text/uri-list` (see
  `win32::clipboard`'s module docs). `win32_e2e`'s
  `files_we_copied_as_a_uri_list_are_a_file_list_another_process_reads` proves
  another process reads the file list with `DragQueryFileW` and sees the copy
  effect, which is what Explorer calls; nobody has yet pressed Ctrl+V in an
  Explorer window over real files the engine copied, so Explorer's own handling
  (including whether it honours the effect as a copy) is unverified by hand.
- **A uri-list offer publishes no `CF_HDROP` when none of its URIs names a
  Windows file.** Deliberate (an empty file list is a paste of nothing), and
  covered by the same e2e test; recorded because a caller offering only `https:`
  URLs or POSIX paths will find Explorer's Paste greyed out, and
  `clipboard_offer` still succeeds on the registered format alone.
- **A `CF_HDROP` name that is not valid Unicode has no URI.** An unpaired
  surrogate cannot be percent-encoded as UTF-8, so the name is left out of the
  uri-list and logged.
- **A clipboard payload whose last bytes are NUL loses them.** Payloads are
  written NUL-terminated and read back with trailing NULs trimmed, which is what
  makes a `GlobalSize` larger than the request harmless — and what would
  truncate an `Other("image/png")` offer ending in NUL. Recorded in
  `win32::clipboard`'s module docs as well.
- **The Win32 input method is verified against the Japanese IME only.**
  `an_input_method_composition_is_a_pre_edit_and_its_result_a_commit` runs in
  the weekly `win32-ime` job in `cron.yml` since 2026-10-23, after
  `Install-Language ja-JP` (32 minutes on the runner, which is why it is weekly
  and not per push; an IME regression surfaces within a week rather than on the
  push that made it): it composes `か` as a pre-edit with its cursor, commits it
  from `GCS_RESULTSTR`, ends the composition once, reads the composition
  window's placement back at the caret area, and asserts no
  `MSCTFIME Composition` window is showing. Main's code failed that last check
  (pikr's report: the reading appeared twice), and the fix keeps
  `WM_IME_STARTCOMPOSITION` and `WM_IME_COMPOSITION` from `DefWindowProc`. Why
  it never passed on the RX 7900 XTX desktop (2026-09-21 and 2026-10-06,
  injected keys arrived as plain `Key` and `TextCommit`) is still unexplained;
  the runner has no such trouble. **Not verified:** a Chinese or Korean input
  method, the candidate list's placement (nothing reads it back), a partial
  commit that keeps composing, and whether `desktop::ThreadLocalInput` is still
  needed.

- **Per-device ids: what is not verified.** `win32::devices` attributes each
  key, button and wheel message to the raw report that produced it, and keys ids
  by interface path. Unit tests cover the matching and the table; the hands-on
  check covers one real keyboard against one real mouse. Not verified: **two
  devices of the same kind** (no desk here has two mice or keyboards), the
  `WM_INPUT_DEVICE_CHANGE` removal path and a replug keeping its id, and how a
  keyboard's own mouse collection (the MonsGeek exposes one) is reported. Touch
  keeps its constant (`devices::TOUCH_DEVICE`): `WM_POINTER*` does not name the
  digitizer, and `GetPointerInfo`'s `sourceDevice` could be the way to fix that.
- **A modal drag-resize accumulates raw motion.** `WM_INPUT` keeps arriving
  while Windows runs its own message loop, so a three-second edge drag delivers
  a few thousand `PointerMotion` events in one `pump`. Bounded, not a leak, and
  the two obvious fixes are both wrong: coalescing loses the per-event timing
  the action layer's patterns are defined over, and dropping needs a "we are
  inside a modal loop" flag nobody else would consume.
- **No automated test covers the exact refresh rate on a physical display.**
  `win32::monitors` reads it from `QueryDisplayConfig`, and on 2026-09-21 a
  windowed `sandbox` run logged `180000 mHz` at 180 Hz and `59940 mHz` in a
  temporarily switched 1920x1080 "59 Hz" mode, where the integer `DEVMODEW` path
  says 59. Asserting it needs a mode switch on a physical display, which CI's
  virtual display cannot do (it reports a placeholder 1 mHz that
  `MIN_PLAUSIBLE_REFRESH_MHZ` refuses) and a developer's desktop should not have
  done to it unasked. The `win32: exact refresh for …` info line is the only
  record of which path a machine took.
- **A window frozen during a user drag-resize is accepted, not fixed.** Windows
  runs its own modal loop between `WM_ENTERSIZEMOVE` and `WM_EXITSIZEMOVE`, so
  no frame renders until the mouse is released. The usual fix — `SetTimer` plus
  a frame rendered from `WM_TIMER` — cannot be built in this crate: the shell
  deliberately has no `Shell::run(closure)`. Closing it needs a second seam,
  "render one frame now", which is a decision above `crcbl-shell`.

## What the AppKit backend has and has not been run against

`crates/crcbl-shell/src/appkit/` was written on a Linux machine and
cross-checked with `cargo check`/`cargo clippy --target aarch64-apple-darwin`,
which do not link and do not run — **a cross-check proves the code typechecks
and nothing more**. The window lifecycle and the injected-input suite have since
run on `macos-latest` through `tests/appkit_session.rs`; everything below is
what that pass still does not reach.

The rule that binds every macOS test — a `#[test]` can never drive an AppKit
window, and what the session target covers instead — is in docs/notes/process.md
under the same heading, and the ideas considered and declined on this backend
are in docs/notes/backends.md.

### Uncovered, and why each one is uncovered

- **`Borderless { monitor: Some(..) }` lands on the named screen's origin by
  construction and not by observation.** The runner has one display, so a
  backend that ignored the named monitor entirely would pass every assertion.
  Needs a two-display machine.
- **`injection_skipped` is written and unrun**, because the runner granted
  activation. It stays for the case that produced it — a developer running this
  as a background process on their own machine — and prints the `Activation`
  evidence rather than a bare timeout if it is ever taken.
- **The harness, not the backend, asks for activation.** A GitHub macOS runner
  will not hand the foreground to the cooperative `-[NSApplication activate]`
  the backend is right to be limited to; `frontmost::ask` in the session uses
  `-[NSRunningApplication activateWithOptions:]` with
  `NSApplicationActivateIgnoringOtherApps`. That split — a harness may arrange a
  precondition a backend must never arrange for itself — is the same shape as
  Win32's `desktop::take_foreground`.
- **The sample-level F11 pass.** Needs a renderer, and macOS has no Vulkan at
  all — permanently, per the 2026-08-05 decision that Apple platforms are Metal
  only. It no longer waits on `crcbl-mtl` reaching a swapchain: that landed the
  same day, and `create_swapchain`/`surface_caps` are live. It waits on a runner
  with a window server. `ci.yml` holds
  `a_layer_swapchain_acquires_a_drawable_and_presents_it` out of `mtl-e2e` for
  exactly that reason — a detached `CAMetalLayer` in a headless container has no
  surface to vend a drawable from.
- **A real drag and drop.** A drag needs a _source_ application with a mouse
  held down over a Finder item, which `CGEventPost` alone does not provide;
  `performDragOperation:` and the real `draggingLocation`/pasteboardItems
  conversion have never been watched. What M4 adds is that the registration is
  read back off the real window (`-[NSView registeredDraggedTypes]`), so the
  gate is a mechanism rather than a promise.
- **Only `public.file-url` is read.** `NSFilenamesPboardType` and
  `com.apple.pasteboard.promised-file-url` are not; the promised form needs the
  receiver to name a destination directory, which the seam has no way to ask
  for. Closing it is a seam question ("where should a promised drop land?"), to
  be answered once for every platform that has the concept.
- **macOS 15's pasteboard-access prompt has not been met.** It gates _reads_,
  not writes, and it does not turn a read into an error — but if a future runner
  image shows it, the session's `clipboard()` would block rather than fail,
  which reads as a hang. Recorded so a mysterious ten-second timeout in
  `paste()` is diagnosed rather than rediscovered.
- **IME composition is unverified.** The view conforms to `NSTextInputClient`
  and every key goes through `interpretKeyEvents:`, which is the structural
  standard Wayland is held to; that a Japanese input method actually commits
  through it is unverified, because a GitHub runner has no IME installed.
- **The horizontal scroll sign.** Vertical is settled; horizontal is passed
  through on the same reasoning without a trackpad to confirm it. If a
  two-finger swipe right turns out to scroll left, the fix is one negation in
  `pointer::scroll` and the test beside it.
- **Reference counting is reasoned, not observed.** `releasedWhenClosed` is
  turned off and `appkit::shell::release_window` is the single matching release
  for the window and the layer; there is no leak check anywhere in this
  workspace and Instruments is not in CI.
- **`AXIsProcessTrusted()` is not called**, although it would say outright
  whether TCC is the reason for a failed injection. It lives in
  `ApplicationServices`, which this crate does not link; if the first run's
  diagnosis is ever ambiguous, that is the next instrument to add. (TCC does
  **not** gate `CGEventPost` back to the posting process — settled by
  observation — so the `postEvent:atStart:` fallback should not be written.)
- **The `NSTrackingArea` is still a structural claim.** The posted pointer
  motion goes to the key window through `mouseMoved:` rather than through a
  tracking crossing, so nothing yet _requires_ the tracking area to have been
  registered.
- **Every type encoding on `CrcblView`'s methods.** The runtime reads them only
  when it forwards a method through an `NSInvocation`, which nothing in this
  crate does; a wrong one is a wrong-width read in a path CI never enters. The
  mitigation is that the encodings are written from one place (`ffi::ENC_RANGE`,
  `ENC_RECT`, `ENC_POINT`) rather than spelled out per method.

## Not covered on either backend

- **A window manager that does not respect the requested size.** `openbox` with
  the packaged default theme decorates around the client area, so the client
  keeps the size it asked for. One that shrinks the client, or a tiling manager
  that ignores the request entirely, would break the sandbox passes' extent
  assertions — a real configuration, not exercised.
- **An X11 window kept on a head that is then unplugged.** The `xorg_` tests
  (`run-x11-xorg-e2e.sh`, Xorg's dummy driver) cover enumeration, unplugging,
  replugging, and a borderless window sent to the second head — refused with no
  window manager, filling exactly that head under openbox — and CI runs them
  both ways. Where a window manager moves a window whose head goes away, and
  what the backend reports for it, is not asserted.
- **Pixels.** Every display-mode assertion on both backends is a summary line, a
  log line, or the compositor's own tree. That a fullscreen frame is _composed_
  at the new extent, rather than merely built at it, is unchecked.

## What the import-state check does not reach

`ImportedImage::initial` is enforced now — `TransientPool` records what each
executed graph left every `InitialClaim::Tracked` import in, and `compile`
answers `GraphError::ImportStateMismatch` when the next frame's declaration
disagrees. What it still does not cover:

- **The buffer half is checked but not compiler-enforced, and that asymmetry is
  the thing to know.** `ImportedBuffer` is now validated the same way, against
  its own ledger and `GraphError::BufferImportStateMismatch` — but it gained no
  field, so unlike the image half **nothing fails to compile** when a new buffer
  import is added with a wrong `initial`. It is caught only when a test actually
  executes two frames against one `TransientPool`. What carries it today:
  `cull_stats`, `crcbl::screenshot`'s null-backend replay, the forward e2e and
  the draw-gen e2e. A buffer import on a path none of those reach is declared on
  trust.

- **A buffer arriving behind external synchronisation would need `InitialClaim`
  extended to buffers.** It is unconditional today because no buffer in this
  tree comes from behind an acquire semaphore — verified against every import
  site: `DrawGen::add_passes`, `ForwardRenderer::add_passes`' selection ring and
  probe table, `LightGrid::add_pass`, `CullStatsRing::add_copy_pass`. If one
  ever does — a buffer shared with another API, or a WebGPU import — the answer
  is to give `ImportedBuffer` a claim field, **not** to weaken
  `validate_imports`. The reasoning lives in `ImportedBuffer`'s and
  `InitialClaim`'s doc comments; this only records what would trigger revisiting
  it.

- **A first frame cannot be checked at all**, by construction: there is nothing
  recorded to contradict. The check catches drift between frames, not a wrong
  declaration on the first one.

Ledger growth is bounded in practice rather than by anything in the code: one
entry per distinct tracked `ImageHandle`, pruned only at
`TransientPool::destroy`. Tracked imports are long-lived (the shadow atlas, the
placeholders) and `Acquired` swapchain handles are never recorded, so nothing
here grows it — but an app creating a fresh tracked image every frame would.

**The exemption is the part to watch in review.** `InitialClaim::Acquired` opts
an import out of the check entirely, so an owned image marked `Acquired` to make
a struct literal compile is silently unguarded again, which is the exact failure
the check exists to prevent. There is no way to detect that from inside the
graph: an acquire semaphore is not something it can see.

**Coverage note, still true:** `crcbl_render::forward`'s
`the_shadow_atlas_enters_each_frame_in_the_state_the_last_one_left_it` replays
the null backend's recorded stream over several laps and asserts each barrier's
`from` equals what the previous one left, so the engine's own atlas is guarded
on any machine without a GPU.

**Naming, unresolved:** `InitialClaim::Tracked` shares a word with the private
`Tracked` struct in `graph.rs`, which is the per-physical-resource compile
tracker. The compiler never confuses them, but a reader of `graph.rs` meets the
word in two senses. Rename either side when something else is already in that
file.

## This machine's validation layer cannot see the two-submission hazard

`crcbl-vk`'s offscreen-ring write-after-read (fixed — see `CHANGELOG.md`) was
reported by the layer CI ran then (1.3.275) and by nothing here, and the
difference is the **layer**, not the ICD. Measured under CI's own ICD, so the
ICD is ruled out: `CRCBL_VK_ICD=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`
(which the script resolves to Arch's `lvp_icd.json`), adapter
`llvmpipe (Mesa 26.1.6-arch1.1 (LLVM 22.1.8))`, layer
`VK_LAYER_KHRONOS_validation spec 1.4.357` — and
`synchronisation_validation_catches_a_missing_barrier` still reports
`record-time=yes one-submission=yes cross-submission=no`.

`syncval_submit_time_validation` **defaults to true** in that layer build (read
out of `/usr/share/vulkan/explicit_layer.d/VkLayer_khronos_validation.json`),
and setting it explicitly through `VK_LAYER_SETTINGS_PATH` and through the
`VK_KHRONOS_VALIDATION_*` environment form both left the measured reach
unchanged. So the switch is not the explanation and there is no known way to
widen it here. What that costs: the **two-submission** instance of this bug is
observed neither here nor in CI today
(`docs/backlog/ci-vulkan-cross-submission-reach.md`).

The instrument that stands in for it locally, the CPU wait that was tried and
does not work, and the `crcbl-wgpu` control are in docs/notes/backends.md under
the same heading.

**Worth knowing before the next investigation**: `CRCBL_VK_SYNC_VALIDATION` is
what turns sync validation on for `crcbl-vk`, and with it unset the vk test
above stays green with the fix removed — the suite says
`CRCBL_VK_SYNC_VALIDATION is not set; skipping the sync-hazard probe`, which is
easy to run past. `run-vk-e2e.sh` defaults it to `1`; a raw
`cargo test`/test-binary invocation does not.

## The demo site's social preview is blank

No `og:image`, so every link posted to Slack, Discord or a Mastodon timeline
renders as a bare title and description. `web/templates/layout.html` is where
the tag would go and the site already carries `og:title`, `og:description`,
`og:type`, `og:url` and `og:site_name`, so the tag itself is one line — the
missing half is the image. It cannot be the `favicon.svg`: the platforms that
matter want a raster of about 1200×630, and several ignore SVG entirely.

Deliberately not invented here, because the choice is a design one: a rendered
frame of a demo, a wordmark on the site's own background, or a per-demo card.
Whatever it is has to be baked from a committed source the way
`crates/crcbl-render/assets/menu.crpix` is, not a PNG dropped into `web/` with
no way to regenerate it.

## The sprite system, and what is left of the retrofit

The pipeline is joined up end to end for both games: each of `apps/flappy` and
`apps/breakout` authors `.crpix` text under `assets/`, a `build.rs` bakes it,
and an `art::Scene` draws it through `SpriteRenderer` on a layer stack. What is
left:

- **The tick rate is one constant now, and the guard around it is still weak in
  three of the five.** `bake_dir` writes `ART_TICK_HZ` into the generated table,
  so the loader reads the rate the art was actually baked at and the `build.rs`
  value is its only source — the two halves cannot disagree, and the five
  hand-written copies beside the loaders are gone. What survives is the
  _conversion_ pair: a `.crpix` counts holds in ticks, a sidecar counts
  milliseconds, and each game's `the_art_bakes_to_the_sheets_it_declares`
  asserts an authored hold makes the round trip. **Breakout's, asteroids' and
  `crcbl-render`'s are weaker than flappy's and horde's**, because nothing they
  draw is animated: they can only assert the default hold of one tick, which
  survives a fairly wide range of wrong arithmetic. Asteroids' ship and rocks
  _turn_, which is a rotation applied to a still frame and not a clip, so it
  does not help. Each gets real the moment that game has a clip.

- **Breakout's paddle is a plain frame, not a nine-slice.**
  `game::PADDLE_HALF_WIDTH` is a `const` and nothing shadows it, so the paddle
  is 10 world units across on every tick of every run and a stretch would have
  had no caller. If a widening power-up is ever added, `assets/paddle.crpix`
  wants `nine: 12 12 0 0` and `art::paddle_rect` already produces the target
  rectangle `expand` would take.

- **`Sprite::rotation` has no pivot offset, and that was a decision.** The angle
  turns the quad about the centre of its own `rect` and there is no way to name
  another point. Considered and declined: the sheet lane has exactly one
  component left, an offset needs two, and the case it would serve is
  expressible without it — a rectangle rotated about an outside point is the
  same rectangle rotated about its own centre and then translated, so a caller
  wanting an orbit computes the translated `rect` and gets it exactly. Reopen it
  if something wants a pivot that is _animated_ independently of position, which
  is the one shape the translation trick makes awkward; it would need a fifth
  `float4` on the instance, taking it from 64 bytes to 80.

- **A nine-slice cannot be rotated, and neither can a menu or a button skin.**
  `NineQuads::sprites` hard-codes `rotation: 0.0` with a comment saying why: the
  nine quads are stretched against each other, so turning each about its own
  centre opens a gap at every band boundary, and turning the frame as a whole
  needs one pivot shared by all nine — which is a different feature from
  `Sprite::rotation`, and would be `expand`'s job rather than the instance's.
  Nothing has asked for it. If something does, the shape is a rotation on
  `NineSliceSource::expand`'s target that it applies to all nine quads about the
  target's centre, which needs the per-sprite pivot above or a rect-plus-angle
  that is not the rect's own centre.

- **The angle a sample interpolates is the sample's own, and the third one will
  copy it.** Asteroids answered the open question — `game::lerp_angle`, a
  shortest-arc scalar lerp between the previous tick's angle and this one,
  driven by `FrameClock::alpha` — but it answered it _in the sample_. Nothing in
  `crcbl-render` or `crcbl-client` offers it: `Client::interpolate` lerps
  `Transform`s, whose `DQuat` no sprite path reads, and `crcbl-phys` still has
  no angular velocity, so game code owns every angle. The next sample that turns
  something writes the same twenty lines. Worth promoting only when there is a
  second caller — the shape would be a `lerp_angle` in `crcbl-core`'s math, or a
  `Sprite` that could take the pair and the alpha, and the second is a much
  bigger claim than it looks.

## The debug overlay, and what is left of it

The modular panel is built and every sample switches it on with F3 (or
`--debug-overlay`): `crcbl_ui::debug` owns `DebugPanel`, `DebugSection`,
`DebugModule`, `FrameStats` and `DebugOverlay`; `crcbl-render` contributes the
`gpu` section by implementing `DebugModule` for `FrameTimings`. The network
module is the netgraph, built 2026-10-04 in `crcbl::lan` (its decisions are in
its module docs, and what it left in
[the netgraph's gaps](backlog/ui-debug-tools-gaps.md)). What is left:

- **The overlay starts hidden in a release wasm build.** The default is
  `cfg!(debug_assertions)`, which is sample rule 4's "on by default in dev
  builds" taken literally; the demos on `crcbl.kryptic.sh` are release builds,
  so a visitor has to press F3. Whether the published demos should default it on
  is a product decision nobody has made. This used to say `web.rs` builds an
  `Options::default()` and turning it on there is one field. It does not —
  `crates/crcbl/src/web.rs` names no such type, and the `Options` structs that
  do exist belong to the apps, one per `src/args.rs`. The switch is
  `Common::debug_overlay` in `crates/crcbl/src/args.rs`, which each app sets for
  itself, so turning it on for the published demos is a change per app rather
  than one field.

## Coverage gaps

- **The mixer adoption was not verified by ear, and two of its choices are
  audible-only.** See the entry under _Owed_ above. Structurally everything is
  pinned; nothing has been listened to.

- **The `wasm32` audio path is not built by the local verification loop.**
  `AudioStream::open` on `wasm32` goes through `web::install`, and the blanket
  `impl AudioSource for Arc<T>` is what makes an `Arc<Mixer>` acceptable there
  too. The browser gate (`web/run-browser-e2e.sh --build`) covers every demo end
  to end, which is the only place that path runs.

- **Subresource Integrity is deliberately absent, and nothing checks for it.**
  This used to say `html-validate` reports `require-sri` and is being ignored;
  that tool is not wired into this repository at all, so nothing reports it. The
  reasoning for not wanting it stands. Subresource Integrity guards a resource
  served by someone else; the stylesheet and the demo shims are same-origin
  files this repo builds in the same step as the page that names them, and a
  hash pinned in the layout would have to be regenerated on every edit to
  `style.css`. Recorded so the next person to run the validator does not
  re-litigate it.
- **No visual regression baseline for the site.** The browser gate captures the
  _canvas_ — deliberately, since the page's chrome is not what it tests — so a
  stylesheet or template change that breaks the layout around the canvas would
  pass every check. The screenshots taken during the 2026-08-02 audit were
  looked at by a human and thrown away.
- **The menu golden cannot see an inset larger than the one authored.**
  `menu_frame_two_sizes` compares the two panels' corner blocks pixel for pixel,
  which catches a corner that _scaled_ with the target — measured: making the
  panel's insets a function of the target width failed it. It cannot catch an
  inset that grew uniformly, because `menu.crpix`'s panel is uniform fill past
  texel 3 on both axes, so a `nine` of 6 draws exactly the same picture as a
  `nine` of 4. That number is pinned instead by
  `crcbl_render::menu::the_shipped_art_has_the_insets_the_layout_assumes` and by
  the layout tests, both of which go red on it.
- **The golden's reference is weak on small-area art changes.** The image is
  416×576, so recolouring a one-texel band moves under 1% of the pixels and
  compares inside `Tolerance::RASTERISER` — measured: swapping the panel's
  shadow colour for its own channels reversed passed the reference. The pixel
  assertions carry that weight instead (`assert_menu_pixels` samples the
  highlight and the shadow on all four edges, and that _did_ catch it). Worth
  knowing before adding a claim to this golden that only the reference would
  hold.
- **Nothing has looked at a menu over a real game.** The golden renders the menu
  over a flat clear colour on an offscreen ring; no test composites one over
  breakout's brick grid or flappy's course, and no human has confirmed the scrim
  reads well over either. The browser gate reaches a paused demo but only counts
  HUD lines. The browser gate's canvas capture is the closest thing there is,
  and it happens to fire while the pause menu is up — a human has now looked at
  it for both demos and it reads fine, but nothing asserts it.
- **Flappy's swept-sphere collision is exercised, not demonstrated.**
  `game::fatal` sweeps the bird's path with `PhysicsSystem::sweep_sphere`
  because that is the correct query, but at this game's speeds a point test at
  the end of the tick catches every pipe the swept one does — measured, down to
  a tick rate of 3 Hz, where the bird still ends each tick inside the pipe it
  would have tunnelled through. Tunnelling needs a step wider than a pipe plus a
  bird (2.3 units, so under about 2.6 Hz), which is not a rate this game is
  coherent at. Closing it honestly means a faster consumer, not a contrived test
  here.
- **The debug overlay has never been looked at, and every golden turns it off on
  purpose.** Its tests are draw-list strings and rectangles; the layout maths
  (value column past the longest label, panel inside the screen at two sizes) is
  asserted and the _appearance_ is not. The sample goldens that run a sample
  binary cannot close it, because `--no-debug-overlay` is part of every one of
  their invocations: the overlay is on by default in a debug build and it draws
  frame times, so a golden of a frame with `0.007 ms` written on it fails on the
  next machine. Each of those `golden.rs` files says so under "Why the debug
  overlay is off".

  So closing this needs the overlay to be **deterministic under a flag** — a
  pinned frame-time string, or a golden that masks the numeric region and
  compares the panel around it — not another golden. Until then nobody has seen
  the panel over a lit scene or a bright sprite background.

- **Nobody has _looked_ at a fullscreen window.** The mechanism is gated end to
  end now — see _Display-mode coverage_ — but every assertion is a summary line
  or a compositor's tree, not a picture. That the frame is composed correctly at
  the new extent, rather than merely built at it, is unchecked, and is the same
  gap as every other "nothing has looked at it" entry here.
- **The browser's fullscreen path has never been exercised.**
  `web/tools/browser-e2e.mjs` covers focus and pause in a real browser — it
  blurs the canvas, checks the status becomes `STATUS_PAUSED` and that the HUD
  heartbeat stops, and that Escape brings it back — but not F11. Headless
  Chromium's fullscreen behaviour under Xvfb is its own question, and
  `Input.dispatchKeyEvent` is not a user gesture for the purposes of
  `requestFullscreen`, so the check would need `Browser.setPermission` or a
  headed run to mean anything. What is covered instead is the seam:
  `crcbl-shell`'s `fullscreen_is_the_pages_answer_not_the_engines_request` and
  `the_mode_is_right_whichever_order_the_resize_and_the_change_arrive_in` drive
  `__crcbl_web_fullscreen` directly, and `check-exports.mjs` confirms the symbol
  ships and that the shim calls it.
- **Nothing has looked at `MenuKind::Paused` over live art.** The other menu
  states are pixel-checked now: breakout's golden asserts the panel at `MENU_AT`
  is `MENU_OVER_FIELD` times brighter than the field behind it, and asteroids'
  asserts the title card drew over the drifting rocks at all. What none of them
  reach is the pause scrim over a **playing** field — breakout's golden is taken
  before the ball launches and flappy's and asteroids' on their title screens,
  so the dim in those pictures lies over a resting scene.

  `MenuKind::Paused` is therefore still asserted only as draw-list strings: the
  heading and the first hint line reaching the UI pass. Nothing has confirmed
  the full-frame dim reads as a dim rather than as a bug over moving art.

  **horde is where this is cheapest to close**, and its `golden.rs` already
  explains why: a default headless run never leaves its title screen, so that
  golden is deliberately of a _prefilled_ run with the arena, the enemy field
  and the props in it. A second capture of the same prefilled state with the
  pause menu up would be the first picture of the scrim over live art. (The
  entry this replaces named `draw_pause_menu`, which no longer exists — each
  sample's `menu.rs` owns a `MenuKind` now.)

  Partly closed 2026-09-07: `crates/crcbl/tests/sprite_e2e/menu.rs`'s
  `the_menu_dims_the_hud_and_leaves_the_overlay_alone` reads back a real frame
  and asserts the scrim dims a HUD rectangle under it while leaving an overlay
  rectangle at full white. What is still open is the picture over _live art_ in
  a sample golden, which is what the horde capture above buys.

- **Declined: backfilling the changelog before 2026-08-01.** `CHANGELOG.md`
  starts mid-project and says so; 0.1.0 is the first release, so no reader of a
  release is missing entries, and `git log` is the record before it.

## What `crcbl-phys` owes, found by writing asteroids

`apps/asteroids` is the P6 physics slice's first consumer. Two of the questions
P6 left open are answered below and no longer open; the rest are what building
against the crate turned up.

**Answered — the wrap's broadphase rule.** P6 left "when is a move a teleport"
to whoever wrote the wrap. Asteroids' `teleport` (in
`apps/asteroids/src/game.rs`) chose: **a wrap is a teleport, and a teleport is a
remove-and-re-insert**, done by calling `PhysicsSystem::set_collider` again,
applied uniformly to everything in the broadphase with no distance threshold —
"did the position change discontinuously" is what a wrap knows and a threshold
would only guess at it.

**Corrected — the wrap is not a correctness bug.** The old entry here said a
teleported body "leaves its ancestors' bounds stretched across the whole field",
implying collisions break. They do not, and this was checked by falsification:
swapping `set_collider` for `set_transform` in that function leaves the whole of
`apps/asteroids`' 49-test suite green, because `Bvh::update_aabb` refits every
ancestor on the way to the root and a stretched ancestor is a conservative
_superset_ — bigger than it should be, never smaller, so it prunes nothing. What
it costs is **tree quality**, not answers.

- **The per-entity routes exist now, and `PhysicsSystem` still has no per-entity
  providers.** `DampingForce::world_force(velocity, mass, dt)` and
  `DragForce::world_force(velocity)` joined `ThrustForce::world_force`, and
  asteroids' hand-rolled `damping_force` — `-k·v` plus the `mass/dt` clamp,
  written out because a provider is global — is deleted. What was **not** taken
  is the other option that entry named: letting `PhysicsSystem` hold providers
  that apply to one entity rather than to every body. Three `world_force`
  methods is the cheaper shape and it stops being so the moment a fourth force
  wants one, or a game wants several forces on one entity and has to call each
  by hand every tick.

  A trap worth keeping, found while testing it: `apply` **delegates** to
  `world_force`, so a test asserting the two agree cannot fail — deleting the
  cap from `world_force` left it green. The test asserts the model written out
  (`-velocity * min(k, m/dt)`) and, in the capped regime, that one step lands
  the velocity exactly on zero. Measured: that version goes red.

- **There is no "what does entity E overlap" query.**
  `PhysicsSystem::overlap_sphere` takes a free centre and radius, so an entity
  that is only ever the _subject_ of overlap tests has no reason to be in the
  broadphase at all — asteroids' ship carries no collider, because a leaf no
  query is allowed to return would have needed filtering back out of every
  result by entity id. That is fine here and will not be for a game where two
  things test against each other. What is wanted is an entity-shaped overlap
  that excludes the subject, the way `sweep_body` now does: the exclusion has to
  reach `PhysicsWorld`, because filtering above it would drop the hit rather
  than fall through to the next one. `sweep_sphere_excluding` is the shape to
  copy.

- **No benchmark, and no rebuild policy.** Churn cost was measured as tree
  _depth_, not as time: the claim "insert/remove beats a rebuild" is an
  algorithmic one (one root-to-leaf path against `O(n log n)`) and was not
  timed. There is also no policy that ever rebuilds a churned tree — the AVL
  bound is what makes one unnecessary, but a bulk build still produces a tighter
  tree by surface area than incremental insertion does, and nobody has measured
  the query-cost difference between the two. The horde sample (P8, 10k bodies)
  is where that stops being academic.

## What `crcbl-phys` owes at scale, found by writing horde

`apps/horde` runs `N` broadphase overlap queries per tick — one per enemy, for
separation — plus one for contact damage and one for aiming, so it is the first
consumer where the _per-query overhead_ rather than the query's answer is the
cost. The numbers and their conditions are in `docs/notes/samples.md` under
_horde (03): the scale push, measured_; both entries below sit in front of them
and neither was taken, because either is an API change to `crcbl-phys` and this
slice was the sample.

- **The allocations are gone and nobody has measured what they cost.**
  `overlap_sphere_into` runs through all three layers now, and the pass
  allocates nothing once its buffers have grown: `steer_enemies` keeps one
  `QueryScratch` and one neighbour list per thread in a `thread_local!`, which
  is what a `par_for` closure can reach, and the `&mut self` callers still use
  the `QueryScratch` on `PhysicsSystem` and `PhysicsWorld`. It used to be
  **three** `Vec`s per enemy per tick — `overlap_sphere`'s own,
  `PhysicsWorld::overlap_sphere`'s, and `Bvh::traverse_aabb`'s — which at the
  plan's ten thousand is 1.8 million allocations a second, every one dropped
  immediately.

  **What is not known is whether it mattered.** No before/after number exists,
  for the reason under _What horde still owes_: ten thousand enemies kill the
  player in under a second, so a wall-clock run measures a simulation that has
  stopped, and this repository has no allocation counter and no benchmark
  harness. The change is justified by the count, not by a measurement, and
  anybody quoting it as a speed-up is quoting something nobody ran.

- **A broadphase query costs what its _answer_ costs, so the tick's cost tracks
  local density rather than entity count.** The same ten thousand enemies cost
  14.66 ms a tick spread over the arena and 84.09 ms after eight seconds of
  converging on the player — measured, both columns, in horde's scale
  measurement in `docs/notes/samples.md`. This is not a complaint about
  `crcbl-phys`; it is the fact any budget stated in "N agents" is wrong about,
  and it is why 18a's provisional 8–9k figure was both too optimistic (it never
  let the crowd converge) and taken on a fixture that at ten thousand described
  a field larger than the arena. **Anything that quotes a per-agent cost for
  this crate has to say what the neighbourhoods looked like.**

- **The neighbour sum's order is the BVH's traversal order, and horde chose to
  live with it.** Floating-point addition is not associative, so the separation
  vector depends on the order `overlap_sphere` returns neighbours in. That order
  is deterministic — the tree is a pure function of the insert/remove sequence,
  which is a pure function of the seed and the script, and
  `the_same_script_replays_bit_identically` covers it — but it is deterministic
  _because of the tree_, not independently of it. Sorting each neighbourhood by
  entity id would make it independent, at the price of a sort per enemy per
  tick. **Declined** for that reason. It becomes a real question the moment the
  tree's build order stops being reproducible — a parallel insert, or a rebuild
  policy that depends on timing — and whoever adds either should read this
  first.

## What horde still owes

S3 is done — the core loop, the art and progression, and now audio, the longest
run, the browser demo and the scale measurement. `docs/notes/samples.md` carries
the numbers and their conditions (_horde (03): the scale push, measured_); this
is what was raised and not finished. Entries the measurement closed have been
deleted rather than annotated.

- **`--prefill` starts its own run, and that coupling is not obvious.**
  `assemble` in `apps/horde/src/app.rs` queues a start edge when
  `options.prefill > 0`, because the scale fixture would otherwise measure a
  `run_tick` that returns on its second line. It is one call beside
  `Game::stage_field` and `a_prefilled_run_does_not_wait_at_the_title_screen`
  holds it. Anything else that stages a board before the first frame — a replay
  header, a future demo mode — has to do the same or it will measure nothing and
  say it measured everything.

- **The plan's exit criteria are internally inconsistent and need rewriting, not
  answering.** "10 000 enemies at 60 Hz tick" is true of a crowd spread over the
  arena (14.66 ms of a 16.67 ms budget) and false of the same crowd converged on
  the player (84.09 ms). The difference is a factor of 5.7 at a fixed count,
  because separation is a broadphase query whose cost is the size of its answer;
  a horde converges by construction, so the second number is the one the game
  spends its time at. Those two are single-threaded; the 2026-08-10 threaded
  re-measure put both inside the budget at sixteen workers (3.5 and 7.9 ms, on a
  faster machine), so the tick half passes either way today — but a criterion
  stated as a count still has to say **which crowd**, and the plan's did not.

- **"Playable and mildly fun for 5 minutes" cannot be true of this arena at the
  plan's count.** Ten thousand enemies in 96 × 72 units is 0.82 units apart,
  several inside `PLAYER_RADIUS` on frame zero, and contact damage is a rate
  summed over everything touching — so `--prefill 5000` and above kills the
  player in under a second. A default run, spawner only, dies at about 24
  seconds with 46 things on the field. Two ways out and neither is obviously
  right: **a bigger arena** (the density falls as the area grows, and the follow
  camera and `clamp_to_arena` already handle any size, but a 300 × 225 arena
  changes what the game _is_ — the walls are what makes kiting finite), or
  **admit the count is a benchmark target** and let the exit criterion carry two
  numbers, one for the budget and one for the game. Nobody has decided.

- **The CPU cull is still per-sprite and still `N` per frame**, and it is now
  measured: 28 µs at ten thousand, of a 16.67 ms budget. That is the work P7's
  GPU culling exists to delete, and the measurement says deleting it is worth
  0.17 % of a frame to this sample. Keep it as the reason P7 exists for _other_
  scenes; it is not the reason it exists for this one.

- **`crcbl-audio`'s voice budget does the minimum.** `Mixer::set_voice_budget`,
  `Voice::with_priority` and `Mixer::try_play` landed 2026-09-23: a full mixer
  steals the lowest-priority, oldest voice when the new priority is `>=` its own
  (an equal cue takes the oldest's place), or refuses, all under the voice lock,
  and a stolen voice fades over one block. `apps/horde` uses it (`MAX_VOICES`,
  `priority`), with `dropped` and `stolen` rows on its debug panel. Still
  missing, verified:
  - **Releasing voices sit outside the budget** for the one block they fade, so
    per-block work is the budget plus steals per block.
  - **A finished voice holds its slot until the next `fill`** reaps it.
  - **The audio thread still frees memory**: `fill` drops finished voices and
    may free the last `Arc` of their sample data. `tests/fill_allocation.rs`
    counts allocations only, and the plan's lock-free audio thread is not built.
  - EW's `ClientAudio::play` still caps itself; migration is
    `set_voice_budget(Some(32))` plus `try_play`, and its bound test's last
    assertion must change because an equal-priority 33rd cue now steals.

- **Nothing has listened to the five cues**, on any device. They are synthesised
  deterministically from a fixed seed, so a golden buffer is possible and there
  is not one. What the tests assert is that each cue fires, that it carries the
  position of the thing that raised it, that the listener is the player rather
  than the origin, and that the level cue actually sweeps in pitch. No test can
  tell a good kill sound from a bad one.

- **The HUD line can still outgrow its backdrop at extreme settings.**
  `the_hud_fits_the_panel_it_is_drawn_on` measures both lines through the real
  `FontAtlas` at a stated worst case — a five-minute run at the shipped enemy
  cap, level 18, 2 048 kills — and requires them inside `HUD_PANEL_RIGHT`. It
  does **not** bound `--max-enemies 10000` with a twenty-minute soak behind it:
  five-digit fields are wider than the panel and the text would run off the end
  of it, which is what the browser gate's canvas capture caught the last time
  the panel was too narrow. A real fix is a HUD that measures itself and sizes
  its own backdrop, which is a `crcbl-ui` widget rather than a `DrawList::rect`.

- **Nothing enforces that the arena is a plane.** Positions are `DVec3`,
  everything the game produces sits at `z = 0`, and `clamp_to_arena` passes `z`
  through untouched. A body given a non-zero `z` would separate in depth and
  never be brought back — which a test fixture using `DVec3::splat` did, and
  which is how this was noticed. Either clamp `z` too or make the fact a type.
  Not a live bug: no production path can produce one.

- **The horde does not avoid the walls, it is pushed into them.** Seek is a
  straight line to the player and separation knows nothing about the arena, so a
  crowd chasing a player along an edge piles into it and the clamp holds it
  there. It reads acceptably and it is not pathfinding — which is a hard
  non-goal — but "walk around the obstacle" is the first thing a player will
  expect if props ever land in the arena.

- **Contact damage has no invulnerability frames**, by choice: it is a damage
  _rate_ summed over whatever is touching, so a stack of enemies is worse than
  one and there is no per-enemy timer on the hot path. The consequence is now
  measured rather than predicted — see the density entry above — and it is what
  makes the plan's count unplayable in this arena.

- **Nothing pulls a gem towards the player.** `Upgrade::Magnet` widens the
  radius the collection query runs at, so a gem inside it is banked on the tick
  it comes into range and one outside it is not. The genre's version drifts the
  gem to the player, which reads far better and which would be `P` steering
  updates a tick on top of the `N` the sample measures. Left out deliberately:
  the point of this slice's pool is that each upgrade is one line.

- **A gem that is never collected is lost, silently.** `MAX_PICKUPS` is 512 and
  a kill on a full field drops nothing; `Game::pickups_dropped` counts the
  refusals and nothing shows them. It is bounded and deterministic, which is
  what it was for, and a player kiting away from a heap of loot in a long run
  will not be told why their level-ups stopped. A HUD line, or dropping the
  _oldest_ gem instead of refusing the newest, would both fix it. **A potion is
  refused by the same ceiling**, which is worse than losing a gem — the rarest
  drop in the game can be eaten by a field of litter and the player is told
  nothing. `drop_pickup` says why it is not special-cased: a kind that could
  jump the queue is an unbounded population wearing a bound. Dropping the oldest
  gem would fix this half too, and is the option to weigh first.

- **Nothing on screen tells a potion from a gem before you reach it, except the
  picture.** There is no minimap, no pickup outline and no HUD line;
  `art::tests::a_potion_is_not_a_gem` is what says the two silhouettes are
  distinguishable at all, and it measures the baked frames rather than what a
  player at a distance can resolve. Nobody has looked at a field of both on a
  real display. The claim being made is about shape, not colour, precisely
  because red-against-green is the one pair a large minority of players cannot
  use — but that reasoning has not been checked against a simulated deficiency
  either.

- **A potion always lands beside a gem, and both are taken together.** A brute
  drops both, one pickup diameter apart, so a player who walks over one almost
  always takes the other in the same tick — the collection radius is wider than
  the gap. Nothing is lost by that (both pay out) and it does mean the potion is
  never a separate decision to walk to, which is half of what a rare pickup is
  for. Placing it further out would need a bound nobody has stated against
  `clamp_to_arena` and against a brute dying in a corner.

- **`POTION_DROP_CHANCE` was tuned against the autopilot, not against a
  player.** The kiting `autopilot` in `game::tests` walks a fixed circle and
  takes steady chip damage, which is not how a run is actually lost; the rate
  was settled by finding where `a_long_run_leaks_nothing` stops reaching a death
  (one brute in ten survives the whole soak on single-figure hit points, one in
  twenty dies and restarts). That makes the number defensible and not the same
  as playtested. Nobody has played a run with potions in it.

- **The level-up screen has no way out but forwards.** There is no "skip", and a
  choice out of range is ignored, so a run that reached `LevelUp` stays there
  until one of the three digits is pressed. The loop's Escape still pauses over
  it and the death menu cannot be reached from it — nothing can kill the player
  while the field is frozen, so this is not a soft-lock, but it does mean a
  browser demo left on the level-up screen looks stopped. `browser-e2e.mjs`
  watches the once-a-second `[HUD]` heartbeat, which keeps firing, so the gate
  itself is fine. Headless runs reach past the screen with `--choose <N>`, which
  is what took the potion-drop measurements out of `game::tests`.

- **The upgrade pool is repeatable without limit.** `RapidFire` has a floor
  (`FIRE_COOLDOWN_FLOOR`) and the other five do not, so a very long run has an
  unbounded weapon range, walk speed and hit-point ceiling. It is a five-minute
  game and nobody has played it for twenty; caps are a balance decision, not a
  bug, and they are not there.

- **Enemies do not turn to face anything.** Every silhouette is deliberately
  non-directional — a lump, a four-legged X, a horned slab — so no sprite
  rotation is needed and no `atan2` runs per enemy per frame. It is the right
  trade at 10k and it does mean the crowd has no sense of heading. The _player_
  turns, and it does it by reversing the frame's `u` range (`art::mirrored`)
  rather than by rotating — which would cost nothing per enemy either, if a
  future enemy ever wants a heading.

- **The wizard's walk cycle has never been watched.** `art::mirrored`'s reversal
  is now rasterised — `crates/crcbl/tests/sprite_e2e/sprite/mirror.rs` renders a
  frame and its mirror and compares the two images column-reversed, bit-exact on
  radv, which is the shader-side evidence the older entry asked for. What is
  still unverified is the _animation_: nobody has seen the walk cycle play in a
  running window, and the browser gate's canvas capture that a human looked at
  predates the flip.

- **A wizard walking into a wall keeps walking on the spot.**
  `RenderState::player_walking` is the intent, not the velocity after
  `clamp_to_arena`, so a player holding a direction against the arena edge
  animates while going nowhere. Deliberate — it is what the player is doing, and
  taking it from the velocity would make the wizard freeze mid-stride against
  every wall — but it is the one place the animation and the movement disagree,
  and it is worth knowing before someone "fixes" it.

- **Not measured, not reviewed: the windowed native path.** The reason recorded
  here used to be "there is no display in this environment", and that is wrong:
  `crates/crcbl-shell/tests/run-x11-e2e.sh` brings up Xvfb — and, with
  `CRCBL_E2E_X11_WM=openbox`, a window manager — and CI runs it. Its
  `run_sandbox vk` passes already put a real `crcbl-vk` swapchain on a real X11
  window, windowed and fullscreen, and toggle between them with F11. Measured
  2026-08-22 by hand: `horde --frames 120` under that same Xvfb presents 120
  frames through a `960x720 Bgra8UnormSrgb FIFO, 4 image(s)` swapchain and
  exits 0.

  So what is left is narrower than the entry claimed, and it is two things.
  **What gates it asserts a line, not a picture:**
  `tools/run-samples-windowed.sh` runs every sample without `--headless` under
  `ci.yml`'s `samples-windowed` job and reads back the frames, the shell, the
  extent and the effective mode from the summary line, so a sample that stopped
  opening a window fails a job now — but the follow camera, the sprite pass, the
  three menus and the HUD layout are still checked only by test, by argument,
  and by the browser gate's canvas capture. **And Xvfb is not a GPU:** it
  advertises no DRI3, so a hardware driver refuses to present and CI's run falls
  back to `llvmpipe`. A windowed present on a real adapter is made only by a
  developer running the gate with `CRCBL_E2E_X11_SERVER=xwayland`, which the
  office laptop did on both its GPUs on 2026-10-22; no runner has a GPU to do
  it.

- **Every scale number was taken on an offscreen image ring, not a swapchain.**
  `--headless` gives `crcbl-vk` a `SurfaceTarget::Offscreen` rotation of images,
  which exists precisely so that it is the same acquire/record/submit/present
  path — but it is not a windowed present, it is not vsynced, and it is 960
  × 720. A windowed 1440p run would raise the sprite pass's fill by about four
  times, which on a 0.023 ms pass is still nothing, and nobody has taken it.

- **Nothing checks that a `.crpix` texel lands on a whole screen pixel.** At
  `TEXELS_PER_UNIT` = 20 and a 720-pixel-high view of 28 world units, one texel
  is 1.286 screen pixels, so `SampleMode::Pixel`'s nearest sampling drops and
  doubles rows as the camera moves. Every sample has this and none of them
  addresses it; the fix is an integer-scaled render target, which is a renderer
  feature nobody has asked for.

## What asteroids itself still owes

S2 is done — simulation, art, audio, persistence and the browser demo. What is
not:

- **The cues are pinned now, but not to their bytes — and that is a fact about
  the generator.** `a_one_shot_is_a_sinusoid_and_not_just_the_right_shape` and
  `a_looped_tone_is_a_sinusoid_at_the_frequency_it_steps` hold `sine` and
  `looped_sine` to `x[n+1] = 2cos(w)x[n] - x[n-1]`, which every sinusoid and no
  other shape satisfies; a triangle wave at the same amplitude and fade passed
  every previous assertion and violates this one by 2.0e-2 against thresholds of
  1e-5 and 2e-4.

  The burst took two attempts. A digest of every sample's `f32::to_bits` passed
  locally and **failed on macOS and on Windows the first time CI ran it** (run
  32569734803). That is the generator's fault, not the runner's: `noise_burst`'s
  splitmix64 source is integer and `white` divides by a power of two, so that
  half is exact everywhere, but the samples then go through a one-pole filter
  and `(-decay * t).exp()`, and `exp` is libm's. glibc, Apple's and the MSVC
  runtime differ in the last bit and the recursion carries it forward. **Windows
  failing is what rules out an architecture cause** — it is `x86_64` like the
  Linux runner, so it is the maths library, not the instruction set. `synth`'s
  module doc claimed byte-identical output across builds; that claim is now
  corrected rather than repeated.

  `a_burst_is_the_waveform_that_shipped` replaced it with eight probe samples at
  a 1e-5 absolute tolerance plus total energy at 1e-6 relative, and **that is
  now a per-sample comparison instead** (2026-08-22). `crcbl_audio::wav` gained
  an `encode` to match the IEEE-float decoder it already had, and
  `crates/crcbl-audio/tests/burst-reference.wav` holds the burst — mono, because
  the generator is mono-in-stereo, so one channel halves the file and drops no
  claim. The test decodes it through the crate's own decoder and checks every
  frame, so the 30,718 samples that used to sit between the probes are covered.

  The energy assertion stayed alongside it rather than being retired as
  redundant, and the reason is measured: a thousandth of a percent on
  `NOISE_AMPLITUDE` leaves the worst frame at 2.31e-6 — four times inside the
  per-frame tolerance — and moves the energy twenty times outside its own. A
  per-frame bound cannot see a small coherent drift; only the total can.

  **The listening gap is now possible to close and still is not closed.** The
  fixture reads as `IEEE Float, mono 48000 Hz` and plays anywhere, so anyone
  with the repo can hear the explosion — but nobody has, and no test can tell a
  good explosion from a bad one. What is gone is the excuse that there was
  nothing to play. Note also that a _passing_ run measures nothing about drift:
  the fixture was written by this machine, so the worst deviation here is
  exactly zero and the tolerance's real headroom is only exercised on the macOS
  and Windows runners.

- **The 10-minute soak in the exit criteria was not run.** What runs in CI is
  `hundreds_of_spawns_and_deaths_leak_nothing`: 18,000 ticks (five minutes of
  simulated play), 337 rocks spawned, 1,221 bullets fired, six waves cleared,
  checking the entity and collider accounting on **every** tick. Ten minutes of
  wall-clock soak with the inspector open, and the "no stale-handle panics with
  entities selected as they die" criterion, both need an entity inspector on the
  debug panel: `Ui::inspector` exists, but no sample hosts one over live
  entities. What closing it takes is in
  [soaks and harnesses](backlog/samples-soak-and-harness-gaps.md).
- **The overlap query does not know about the seam.** Ship-versus-rock is a
  single `overlap_sphere` at the ship's position, so a ship straddling an edge
  does not see a rock straddling the opposite one until one of them has wrapped.
  A full answer queries up to four offset positions. Deliberately not done: it
  costs four broadphase queries a tick to fix a one-tick artefact at a boundary
  both bodies cross constantly, and no test could tell the difference without
  being written to.

## Deferred decisions

**CONFIRMED 2026-09-06 —** every answer in this block was reviewed and stands as
taken, so the block itself is a record now and lives in docs/notes/process.md
under the same heading. One item inside it is real work rather than a decision:

- **The samples besides asteroids still test through the null stream.**
  `Audio::new(true)` opens `AudioStream::open_null`, whose polling thread drains
  the same `Mixer` every five milliseconds, so a test that plays a cue and then
  reads the mixer races it for any voice short enough to be played out first.
  Asteroids no longer does: its tests build `Audio::without_output`, which opens
  nothing, render blocks through `AudioSource::fill` themselves, and its spatial
  checks measure left against right in the rendered audio —
  `a_bare_audio_renders_only_when_asked_and_the_same_every_time` fails against
  the null-stream `Audio`, on both the voice count after a pause and the
  rendered blocks. The same split has not been made in breakout, flappy, horde
  or options, whose tests still build the `Audio` the game builds:
  - breakout: `an_unknown_cue_is_ignored`,
    `the_camera_is_the_listener_from_the_first_cue`,
    `where_a_cue_happens_changes_how_it_sounds` (reads `Mixer::voice_mixes`).
  - flappy: `an_unknown_cue_is_ignored_rather_than_underflowing`,
    `a_cue_stays_counted_after_its_voice_is_gone`,
    `the_audio_section_counts_each_cue_separately`,
    `where_a_cue_happens_changes_how_it_sounds` (`voice_mixes`),
    `the_listener_is_behind_the_play_plane_from_the_first_cue`,
    `where_the_camera_is_changes_how_a_fixed_cue_sounds` (`voice_mixes`).
  - horde: every test in `apps/horde/src/audio.rs` that builds
    `Audio::new(true)`, the budget ones included —
    `a_full_mixer_holds_its_budget_and_still_counts_the_cue` and
    `the_death_cue_survives_sixteen_kills_on_the_same_tick` count voices the
    null thread can reap mid-test — and
    `where_a_cue_happens_and_where_the_player_stands_both_change_how_it_sounds`
    (`voice_mixes`).
  - options: the `headless` helper in `apps/options/src/audio.rs`'s tests, which
    every test there goes through; its constructor also takes the bus gains.

  Taking asteroids' shape in each is the fix: a stream-less constructor the
  game's `new` wires an output onto. A spatial check converted to rendered audio
  must hold the bearing fixed for its distance half, as asteroids' does —
  rendered energy multiplies the pan law into the rolloff, and a test comparing
  a cue off to one side against one dead ahead passed with the rolloff removed.
  No flake of these has been traced; the race is read from the code.

## What the horde Pages flake left behind

The lesson the flake left — a check that passes in the failure mode is not a
control — is in docs/notes/process.md under the same heading. The coverage gap:

- **Coverage gap: the title-screen inset test is horde's alone.**
  `a_focusing_click_off_every_button_leaves_the_game_paused` exists in all four
  games; `a_focusing_click_off_every_button_leaves_the_title_screen_up` is in
  `apps/horde/src/app.rs` only, because horde is the one game whose start-screen
  first item is destructive. The other three would need it if a start screen
  grew one.

## Considered and declined

The list itself is in docs/notes/samples.md under the same heading. Its one open
finding — that `crcbl_ui::hud` had no consumer — is stale (re-verified
2026-09-25): `crates/crcbl-ui/src/hud.rs` now holds only `Anchor`, which the
debug overlay places itself with, and the `Label` the finding wanted a colour on
no longer exists. Nothing is left to decide.

## What MTL1 left open on the Metal backend

- **The engine has never stated a minimum macOS version.** `adapter.rs` sends
  `supportsBCTextureCompression` among others, which dates the floor to macOS
  11; `objc2` does not gate on availability, so an older system raises an
  unrecognised-selector exception rather than answering wrongly. Loud, but
  undecided — the same question the AppKit shell backend has been carrying
  unstated since P5C. **Decided 2026-09-25: macOS 11 is the floor**, and
  `crcbl_mtl::MACOS_FLOOR` states it and `MetalInstance::open` checks it. Still
  owed: `LSMinimumSystemVersion` in a packaged bundle, once the engine packages
  one.
- **`DeviceType::Virtual` is unreachable on Metal.** There is no virtualisation
  query, so a paravirtual GPU answers every question exactly as the built-in one
  and enumerates as `Integrated`. Stated as a gap, not fixed.

## What MTL2 left open on the Metal backend

- **Metal validates descriptors by raising, not by returning nil**, and an
  Objective-C exception crossing into Rust aborts the process. `create_image`
  guards the rules confirmable from the headers and deliberately invents no rule
  that could not be confirmed — **so a caller passing `HostUpload` for a depth
  image could abort rather than receive an `Err`.** How far descriptor
  pre-validation should go on this backend is undecided, and it is a question
  the other backends do not have.

## `render_area` does not exist in Metal, and clears diverge because of it

**The closest thing to a seam leak the Metal backend has hit.** Found in MTL3,
not fixed, and `crcbl-hal` was deliberately not changed.
`MTLRenderPassDescriptor` has no render-area rectangle, so `crcbl-mtl` turns
`render_area` into the render encoder's **scissor**, set only when it is a
genuine sub-rect. The consequence is a real behaviour difference: **a
`LoadOp::Clear` clears the whole attachment on Metal, where Vulkan clears only
the render area.** Nothing above the seam depends on it today (the render graph
always passes the full attachment), so this is latent rather than broken.

**DECIDED 2026-09-06 — option 1, with the scissor.** `render_area` scissors
rasterisation on every backend, and a `LoadOp::Clear` is whole-attachment on all
four: Metal and WebGPU cannot do otherwise, and wgpu documents a render pass's
clears as whole-attachment. Vulkan's partial clear is narrowed to match, so the
seam promises the weaker guarantee rather than paying for a backend to emulate
the stronger one with a draw. Work: say so in `RenderPassDesc`'s and
`LoadOp::Clear`'s docs, narrow `crcbl-vk` to clear the whole attachment, and
re-verify both backends. The three options as they were written are in
docs/notes/backends.md under the same heading.

## What MTL3 left open

- **The GPU-side wait is not proven to gate.** The test proves a wait does not
  wedge the queue and that an unsatisfiable wait is refused up front. Proving
  the wait actually orders two submissions needs an observation _between_ them,
  which is a race rather than an assertion, so it is not attempted. Stated as a
  gap.
- **Query sets are built, and read closed on the CI Mac.** `create_query_set`
  builds an `MTLCounterSampleBuffer` for both timestamp and pipeline-statistics
  kinds, and the adapter reports each feature off real `counterSets` /
  `supportsCounterSampling` queries. What stays unmeasured is that runner: CI's
  Mac advertises no `counterSets`, so both features read clear there and every
  Metal timing this project has is absent rather than zero.
- **`device.rs`'s split is in [plan 66](plan/66-file-splits-native-gpu.md).**
- **`DepthStencilAttachment::read_only` is read and deliberately not acted on.**
  Metal has no image layouts, so there is nothing to set.

## What MTL4 left open

Most of MTL4's blocking list is closed by later slices — bind groups exist as
flat argument tables, compute pipelines build, index buffers bind, and the
engine's own `triangle.slang` draws through a bind group (it is one of the
quarantined draw tests above). What remains:

- **The pipeline object is only half of `GraphicsPipelineDesc`.** An
  `MTLRenderPipelineState` carries the shaders, the colour attachment formats
  and blending — and **not** cull mode, winding, fill mode, depth clip, depth
  bias, the depth/stencil state, or the primitive topology. Those are encoder or
  draw-call state in Metal; `crcbl-mtl` stores them in a `RasterState` beside
  the pipeline and replays them at bind. A future slice that binds pipelines
  through a different path has to replay them too, or half the descriptor
  silently stops applying.

## What MTL5 left open on the swapchain

- **`nextDrawable` and `presentDrawable:` are proven by nothing automated.**
  Everything else in the layer path runs on CI, because a detached
  `CAMetalLayer` needs no window server, `NSView` or run loop; acquiring an
  actual drawable does. That one test is behind `mtl-e2e` and `#[ignore]`, so a
  person on a Mac is the only thing that has ever run it. Whether a detached
  layer vends a drawable on the current hosted image is an open question, cheap
  to settle in a throwaway workflow the way the shader question was.
- **`surface_caps` can never return the `Unsupported` branch its own contract
  requires** — on Metal every device can drive any layer, so the branch is
  unreachable and **the contract is untested here by construction**, not merely
  untested. `crcbl-vk` is where that path is exercised.
- **`CompositeAlpha::PreMultiplied` is offered only for a transparent window's
  layer** (since 2026-10-17, `crates/crcbl-mtl/src/alpha.rs`). What is verified
  is the layer's `opaque` after a configure, on a detached layer; how the window
  server blends it is not, since no test reads the screen.

## What MTL6 settled, and what it leaves for a decision

Metal's last planned slice. **The backend still reports Tier B**, and the reason
moved rather than went away:

- **Needs the user: `dispatch` is blocked on the seam, not on Metal.**
  `MTLComputeCommandEncoder` is otherwise ready. Metal takes
  `threadsPerThreadgroup` at `dispatchThreadgroups:threadsPerThreadgroup:`, but
  SPIR-V, DXIL and WGSL bake the workgroup size **into the shader**, so MSL
  declares it nowhere and `ComputePipelineDesc` carries no field for it. There
  is no number the backend could pass that is not a guess about the kernel, and
  a wrong one runs the shader with the wrong thread count rather than failing.
  **Resolved**: `ComputePipelineDesc` carries `workgroup_size`, sourced from the
  `WORKGROUP_SIZE` constant `crcbl-shaders` publishes beside each compute
  shader, so no caller restates a number the `.slang` already declares.

- **`block2` is a direct dependency of `crcbl-mtl` — DECIDED 2026-09-06,
  ratified.** `objc2-metal` types the `addPresentedHandler:` parameter as a
  `block2::DynBlock` and re-exports nothing, so the callback the seam needs
  cannot be written without naming the type; `block2` was already in
  `Cargo.lock` as an `objc2` sibling, so the edge adds no package to the graph.
  The case is argued next to the edge in `crates/crcbl-mtl/Cargo.toml`. Nothing
  owed.

- **A partially filled bind group leaves its unfilled argument-table slots
  holding whatever the previous bind put there.** Not checked, because
  `update_bind_group` makes create-then-fill a legal pattern. Vulkan leaves the
  same hazard to its validation layer.

## WARP clears the bindless bar — measured, 2026-08-05

The measurement, the two DX1 decisions a later slice may have to undo, and the
LUID rule are in docs/notes/backends.md under the same heading. Deferred inside
DX4, each with what it would take:

- **The shader-visible descriptor heaps do not grow.** One heap per type at a
  fixed capacity, and `HalError::OutOfDeviceMemory` past it, because a bind
  group's GPU handle is an address inside the heap it came from. A real
  suballocator is a slice of its own.

## `Format::ALL` cannot be made airtight on stable

**DECLINED 2026-08-30 — no proc-macro dependency for this.** The test as it
stands catches the realistic miss. The seam owns the canonical format list as
`Format::ALL` in `crcbl-hal::format`, and all three backends — `crcbl-vk`,
`crcbl-dx12` and `crcbl-mtl` — now drive their injectivity tests off it rather
than a copy each kept beside the mapping. What is left is one thing.

**The list is hand-maintained, and the gap that remains is a variant appended to
the enum and not to `ALL`.** `the_format_table_is_in_declaration_order` compares
each entry's discriminant against its index, so an entry inserted or duplicated
anywhere but the very end is caught. An appended one is not, and **nothing on
stable Rust can count an enum's variants**. Closing it properly needs either a
declarative macro generating the enum and the list from one source, or a
proc-macro dependency — and a new dependency is the user's call, so this is
recorded rather than decided. Both `ALL`'s doc comment and the test say this
outright rather than implying full coverage.

The same shape applies to `Command`'s list in `crcbl-hal/src/null/record.rs`,
except that there an exhaustive `match` in the test forces an author who adds a
variant to visit the file — which is the mitigation `Format` cannot have,
because its list lives in a different crate from its consumers.

**DECIDED 2026-09-06 — a declarative macro, when `Format` next grows.** The enum
and `ALL` are generated from one source by a `macro_rules!`, so a variant
appended to the enum cannot miss the list; no proc-macro dependency is taken for
it. Precedent: a declarative macro is the stable-Rust answer to an
enum-and-its-list pair, and this workspace declines proc-macros elsewhere for
the same reason. Work: fold the pair into one macro invocation the next time a
variant is added, not before.

## Vulkan's cross-submission barriers need a layer CI no longer runs

`run-vk-e2e.sh` reports its own reach, and with the installed layer a local run
prints
`sync-validation reach: record-time=yes one-submission=yes cross-submission=no`.
So a green local run says nothing about a missing barrier _between_ submissions,
which is the class every missing cross-frame barrier falls into — but the
missing half is the layer build, not the machine, and it can be fetched. See
"Reproducing a lavapipe CI hazard locally" above. CI runs no such layer now:
`docs/backlog/ci-vulkan-cross-submission-reach.md`.

The full `crates/crcbl-vk/tests/run-vk-e2e.sh` also requires the reach marker
from `validation_gate::synchronisation_validation_catches_a_missing_barrier`. A
filtered invocation excluding that deliberate hazard test was observed to refuse
its missing marker even though the selected tests passed. Keep the full harness
as the gate. An additional direct nextest selection can exclude the intentional
violation tests to inspect clean positive paths, but cannot measure validation
reach. Declined weakening the marker requirement to permit that filtered shell
invocation; absence of the measurement must remain visible.

Neither environment subsumes the other: the local run has a real driver, a
discrete GPU and a real async-compute queue that CI has never had. Treat "green
locally with the installed layer" as insufficient for anything touching
barriers, and rely on `cargo nextest run -p crcbl-render` for that class — it
compiles consecutive frames against one pool and needs no layer.

## What DX2 left open

The device-and-resources slice. Everything below is in `crates/crcbl-dx12`.

- **`create_image` does not check `mip_levels` against the extent.** More mips
  than the extent admits reaches D3D12 as `E_INVALIDARG` and surfaces as
  `HalError::Backend` rather than the `InvalidDescriptor` it is. Every other
  descriptor rule in the slice is checked up front precisely because the
  `Create*View` calls return `void`; this one was left to the runtime.

- **`max_sample_count` is still at the seam's floor**, and the format table DX2
  added is what would lift it: the D3D12 query answers per format. Note this
  applies to that limit alone. `max_storage_buffer_range` is at the floor for an
  unrelated reason `adapter.rs` states and which still holds — D3D12's cap is a
  _texel_ count exponent, and the byte range it implies depends on a view's
  element stride that no adapter query knows.

- **The rest of `device.rs`'s split is in
  [plan 66](plan/66-file-splits-native-gpu.md).**

- **The slice runs on WARP and nowhere else.** Its whole suite passed on
  `windows-latest` on the first attempt, which is a behavioural result and not a
  compile: `D3D12CreateDevice`, the DIRECT queue, `CreateCommittedResource`, the
  four `Create*View` calls, the descriptor-heap strides, `Map`/`Unmap` and the
  fence wait all did what the code assumed. **What that does not cover is
  hardware.** WARP is one implementation with one set of tolerances, and the
  `Create*View` calls return `void` — a descriptor a real driver rejects and
  WARP accepts fails as a dead view, silently, on the machine nobody tested. No
  D3D12 code in this workspace has run on a GPU.

- **The concurrent-`wait_idle` ordering is not provable by test.**
  `concurrent_waits_each_signal_once_and_all_return` pins that every call
  signals exactly once, which is deterministic. It does not pin that the signals
  reach the queue in increasing order — that is what the lock ordering the
  signals exists for, and its failure mode is a hang caught by `slow-timeout`,
  not a red assertion. The value they are driven towards is
  `DeviceState::next_fence_value`; this entry named it
  `DeviceInner::idle_value`, which no longer resolves, and `DeviceInner`'s own
  doc records the move. A passing run is not evidence the race cannot happen.

## What DX3 left open

The command-list, render-pass and clear slice. All in `crates/crcbl-dx12`.

- **`StoreOp::Discard` is recorded as a store.** `OMSetRenderTargets` has no
  store op; the API that has one is
  `ID3D12GraphicsCommandList4::BeginRenderPass`, plus `DiscardResource` with its
  own state constraints. Correct but slower than it needs to be, and
  `crcbl_dx12::command`'s module docs say what it does rather than what it
  should do.

- **Descriptor-heap slots are not retired, and the belief behind that is
  unverified.** The encoder retains an attachment's _resource_ but not its
  RTV/DSV slot, on the reading that D3D12 consumes those descriptors at record
  time. If that is wrong, a `destroy_image_view` followed by a new view while
  work is in flight overwrites a descriptor the GPU is still reading. Nothing
  tests it and WARP without the debug layer may not object either way.

- **`pipeline_barrier` skips transitions on host-visible buffers**, because
  upload and readback heap resources are pinned to one state for their lifetime
  and recording a transition on them is illegal. The seam has no vocabulary for
  that, and neither Vulkan nor Metal needs it. There is **no test**: no
  deterministic observable for a skipped barrier was found.

- **`ReadbackState::Pending` is never exercised.** Every test waits before
  requesting, so `poll_readback` is `Ready` on its first poll. Forcing `Pending`
  needs work genuinely in flight, which is a race rather than a test.

- **The retire queue's "does not release early" half has no device-level test.**
  After `submit` the fence may already have passed, so asserting `pending() > 0`
  would be racy. The device tests pin the two deterministic halves — the bytes
  arrive despite a destroy, and the queue drains to empty when idle — and the
  _ordering_ is pinned by `retire.rs`'s pure unit tests instead.

- **A WARP that hangs while executing still fails as a timeout, not a named
  stage.** The test helper panics with `stage=finish`, `stage=submit` or
  `stage=wait_idle`, and the readback poll has its own deadline — but a hang
  inside execution blocks in `wait_idle`'s `INFINITE` fence wait, so it surfaces
  as nextest's SLOW-then-SIGKILL. The test name identifies it; the stage marker
  does not.

## What the DX12 swapchain and present-feedback slice left open

Surfaces, a flip-model swapchain, acquire/present/reconfigure, and
`Device::wait_until_presented`. `crcbl_dx12::present` holds everything that is
arithmetic (host-testable, and its tests run on any `cargo test`);
`crcbl_dx12::swapchain` holds everything that needs DXGI.

- **Whether the pacing wait genuinely blocks is measured, not asserted.**
  `a_windowed_swapchain_presents_paces_and_resizes_on_a_real_hwnd` prints
  whether each `wait_until_presented` returned or lapsed, and accepts either,
  because a window nobody is looking at is a state the compositor may retire
  frames differently for and the seam calls `SurfaceError::Timeout` expected
  traffic. Any _other_ error fails. Closing this needs a run whose output is
  read: if the waits return promptly there, the tolerance can become an
  assertion.

- **A present id is matched against a count, and the mapping is deliberately
  coarse.** DXGI's waitable object answers "fewer than `SetMaximumFrameLatency`
  presents are outstanding" and carries no id, so `PresentLedger` records only
  the highest id this swapchain object was given and a wait for any id at or
  below it blocks **once**. The seam licenses exactly this — its guarantee is
  "the weakest of the three" and it names this shape — but the consequence is
  worth writing down: a caller asking about a frame far back blocks as long as
  one asking about the frame before last, and the first `frame_latency` waits on
  a fresh swapchain return immediately because the object starts signalled that
  many times. An exact id→completion map would need a bounded ring of in-flight
  ids and a soundness argument about how many presents DXGI can have
  outstanding; it was **considered and declined** for this slice as machinery
  ahead of a caller that needs it.

- **The sRGB-through-the-view path is the one place this backend performs the
  differing-format cast `create_image_view` refuses**, and it is legal only
  because a flip-model back buffer is the case D3D12 permits it on. DX2's entry
  about that refusal is unaffected — it still applies to every image a caller
  creates — but the two now disagree in the same crate, and the "needs a
  decision before the bind-group slice" note should be read with this in mind.

- **`MakeWindowAssociation(DXGI_MWA_NO_ALT_ENTER)` is called per swapchain, on
  the caller's window.** It stops DXGI's own message hook taking Alt+Enter into
  a fullscreen transition nothing above the seam can see. It is a window-global
  side effect a HAL backend arguably should not have; nothing above the seam
  asked for it and nothing can turn it off.

- **No CI run hands a `crcbl-shell` window to this backend.** The registry half
  of this bullet closed — `crcbl`'s `backend` module opens
  `crcbl_dx12::Dx12Instance` under `GpuBackend::Dx12`, registered and never
  automatic — and `SurfaceTarget::Offscreen` is built (a ring of plain
  `ID3D12Resource` textures, `SwapchainEntry::raw` `None`), which is what lets
  the WARP render step draw at all. What is still true is that every D3D12 run
  in CI is offscreen: nothing drives a real win32 window through it, so the
  win32 shell e2e is not an end-to-end D3D12 path. By hand it has run: on
  2026-09-15 every sample in `tools/run-samples-windowed.sh`'s table ran
  windowed on `--backend dx12` on an RX 9060 XT desktop (see "What the Win32
  backend has and has not been run against").

## Raised 2026-08-09 and not finished

New gaps and deferrals from the planning session. The plan docs carry the
decisions; these are the things nobody has done.

The deferred browser-multiplayer-over-WebRTC route is in
docs/notes/simulation.md under its own heading.

### Coverage gaps and unbuilt things the plan assumes

- **Persistent mapped buffers are a native-only design principle**, and the
  browser path had no stated answer until now. `00-overview.md`'s first core
  principle names them alongside bindless and multi-draw-indirect, and it has an
  answer now: WebGPU has no always-mapped storage buffer, so a browser buffer is
  mapped for one transfer and unmapped again. Every browser upload is a staging
  copy. Nobody has measured what that costs.
- **Wasm modules lose NaN canonicalization and fuel in a browser.** The
  equivalence gate ("bit-identical native _and in-browser_") is unguarded
  against NaN payload divergence, and hostile-module containment has no browser
  equivalent. Survivable because untrusted modules run server-side on native; a
  browser-hosted single-player game with mods has no containment. See
  `16-wasm-modules.md`.
- **DXIL gets structural validation and nothing more.** `spirv-val` runs on the
  SPIR-V, the WGSL has `crates/crcbl-shaders/tests/wgsl_validation.rs`, the
  macOS leg compiles every committed MSL artifact with `xcrun metal`, and
  `crates/crcbl-shaders/tools/compile-shaders.sh`'s `require_signed_dxil`
  refuses any container `libdxil` did not sign, which it signs only after its
  validator passes. What no gate checks is the DXIL's meaning against the other
  targets'; see "The differential render gate does not reach D3D12" below.
- **L0's heightfield collider does not exist.** The physics plan put static
  trimesh and heightfield colliders in L0 (MVP); the ROADMAP marks "P3 L0" done
  against a narrower list. `TriangleMesh` landed on 2026-09-23 with the contact
  solver's rung 5, so only the heightfield form is owed (_Static trimesh /
  heightfield colliders with a BVH midphase_), and the character controller has
  not been tested on a mesh end to end.
- **`DeviceId` is per-kind on two backends of four** — X11 and AppKit — which
  blocks the local-multiplayer device assignment the input plan said was
  supported "from day one". Wayland allocates one id per `wl_seat`
  (`crates/crcbl-shell/src/wayland/mod.rs`) and Win32 one per physical device
  (`win32::devices`, since 2026-09-21), so a distinguishability test would pass
  vacuously on two. No such test exists: nothing brings up a second seat, and no
  desk here has two keyboards or mice.
- **`21-jobs.md`'s threaded-wasm finding is reproducible again** since
  `rust-src` was installed on `nightly-2026-07-02` (2026-08-22). Re-verified by
  running finding 1's build; the P5B entry above carries the command, its
  output, and what the future threaded-wasm CI job will have to ask for.

### Owed by the shader guardrails

- **The differential render gate does not reach D3D12.** Rule 5 asks for every
  backend. The vk↔wgpu comparison this bullet used to name went with
  `crcbl-wgpu` on 2026-08-21; its heir is `web/run-cross-backend-e2e.sh`, which
  holds the browser against vk on Linux and against Metal on macOS, so Metal is
  inside the gate now and D3D12 is what is left outside it. A `sprite.slang` or
  `ui.slang` that means something different on DXIL is caught by the shared
  goldens and by nothing that compares two implementations directly.

- **The cross-backend CI job's timeout was left at 30 minutes while its work
  tripled** (4 renders to 12). The renders are seconds on lavapipe and the
  compile dominates, but that is a local timing judgement, not a runner
  measurement. If that job ever times out, this is the first thing to look at
  rather than the last.

- **The declaration-order lint is stricter than the rule it guards.** Metal
  assigns indices per argument _table_; the lint asserts one global ascending
  order across all sets. So it can ask for a move that would have been harmless
  — swapping two resources in different tables trips it without changing any
  Metal index. Deliberate and documented in the module header: the per-table
  rule needs the lint to model Slang's table assignment, which is more of
  Slang's behaviour than is worth encoding for a guard whose false positives
  cost one declaration move. Reopen if a real shader finds it costly.

### Metal compute works, confirmed on hardware

The confirmation run and the six pre-existing draw tests that fault on that
runner are in docs/notes/backends.md under the same heading. What it leaves:

**A wrong workgroup size is caught on Vulkan and nowhere else.**
`crcbl_vk::spirv::require_workgroup_size` reads `OpExecutionMode … LocalSize`
and refuses a descriptor that disagrees with the shader. Metal cannot (MSL
declares no thread count, which is why the field exists). Safe only while every
compute shader is also run under Vulkan, which is true today and will not always
be.

### A cross-backend composition seam: considered and declined (2026-11-04)

Asked while planning Vulkan transparency on Win32 for pikr: would a composition
layer be useful on macOS and Linux too, as a seam every backend implements?
**Not for transparency.** On Wayland and X11 the swapchain's composite alpha is
the whole mechanism (`crcbl-vk`'s `create_surface` ignores `transparent` there),
and on macOS a non-opaque `CAMetalLayer` is (`crcbl-mtl/src/alpha.rs`). Windows
alone needs a DirectComposition visual for per-pixel alpha with a flip-model
swapchain, and that stays inside the backend, behind the seam that already
exists: `SurfaceTarget`'s `transparent` in, `CompositeAlpha::PreMultiplied`
offered in `SurfaceCaps` and chosen in `SwapchainDesc`. A wider seam — several
layers per window (video planes, a UI layer composited apart from the 3D,
Wayland subsurfaces, `CALayer` trees) — has no user in the tree or in lyr's,
pikr's or EW's requests. Revisit when one of those arrives.

### Vulkan on a transparent Win32 window: what was measured, and what is left

`crcbl-vk` presents to a transparent Win32 window since 2026-11-04
(`crate::composed`): frames render into textures a D3D11 device shares through
NT handles (`crcbl_dcomp::SharedPresenter`), and D3D11 copies each into a
composition swapchain on the window's visual. It was built to be kept only if it
beat D3D12, and it did.

**Measured by pikr on 2026-11-04**, RX 7900 XTX at 2560x1440, release build, 5
interleaved rounds each of dmenu and drun, total CPU 1.8% before the run with
the other sessions paused. Vulkan against D3D12, medians: `Presenter::open`
125.5 / 130.2 ms against 328.1 / 334.4 ms; first paint 167.6 / 174.3 ms against
370.4 / 382.2 ms; present 1.79 / 1.83 ms against 2.46 / 2.54 ms (worst case
2.10–2.85 against 2.84–4.45). Frame build was the same on both. Every Win32
check pikr runs on D3D12 passed on Vulkan too: see-through rounded corners with
the window-region clip and hit test, a `SetWindowPos` resize, a live 100% → 125%
→ 100% DPI change, the Microsoft Japanese IME's candidate list, and Alt-Tab.

**pikr stays on D3D12 regardless (2026-11-05, the owner's call, pikr 9a61227):**
D3D12 falls back to WARP on a machine with no usable GPU, where Vulkan needs the
vendor's driver, and hardware reach outweighed the start-up gain. So no shipping
app exercises the composed path today. **It stays, as a supported feature (the
owner, 2026-11-05):** other crcbl consumers may want a Vulkan transparent
window, so it is to be covered by automated tests like any other path.

**Left:**

- **CI covers the D3D11 half only; `crcbl-vk`'s composed ring runs nowhere
  automated.** On WARP, CI now runs `crcbl-dcomp`'s `shared::tests`: the
  headless image and fence round trip in the `windows` job, and
  `a_shared_presenter_presents_a_renderer_s_frames_to_a_transparent_window` (a
  `SharedPresenter` on a real transparent window: bind, present, reconfigure,
  refusals, rebind) in `dx12 e2e`. A second D3D11 device stands in for Vulkan.
  The Vulkan side — `crcbl-vk`'s `composed` module: `build_composed_ring`,
  `acquire_composed`, `present_composed`, `reconfigure_composed` — has run only
  by hand in pikr, and `a_shared_texture_cleared_by_vulkan_reads_back_in_d3d11`
  (both fences, both ways) only on a developer's GPU with `--run-ignored`. No CI
  driver can run them, both probed: lavapipe (Mesa 26.1.5, the `vk-e2e-windows`
  runner, 2026-11-04) lists neither Win32 interop extension; Mesa's dozen
  (`dzn-x64-26.1.5.zip` from the same `jakoch/rasterizers` release, run here on
  WARP with `DZN_DEBUG=warp` and the Windows SDK's `dxil.dll` beside it,
  2026-11-05) lists both, but reports Vulkan 1.2.354 and no `maintenance4`, so
  `VkDevice::open` refuses it. Options: a self-hosted Windows runner with a GPU
  (the owner's call: cost and upkeep), or a windowed `crcbl-vk` test kept
  `#[ignore]`d for developer machines, which would still need someone to run it.
- **On WARP, a D3D11 read queued ahead of its `ready` signal stalls the other
  device too** (seen 2026-11-05 writing the test above: the read blocked in
  `Map`, the renderer's draw on a second device never landed, and the test hung
  until nextest's timeout). So the WARP tests draw before they read, and whether
  the copy waits for `ready` is checked only by the Vulkan test on real
  hardware. Not a defect in the path: Vulkan never runs on WARP here.
- **One driver.** AMD's only; NVIDIA and Intel are unverified.
- **A one-frame flash during a resize is not ruled out**: pikr's screenshot came
  800 ms after it.
- **Not measured:** what the composed path's 125 ms is made of.
- **Linux is unaffected, measured 2026-11-04** by office-crcbl (Arch, Hyprland,
  NVIDIA MX550 on Vulkan, load 0.54–1.11, interleaved): the viewer's launch to
  first present had a median of 0.397 s at v0.17.1 against 0.407 s at
  `ce452ab5`, inside a 0.09 s run-to-run spread, and steady frame and present
  times stayed within noise. Every composed-path item is behind
  `cfg(target_os = "windows")`; the Intel iGPU was not measured.
- The first-ever Vulkan launch took 1254 ms in `Presenter::open`, the next 156
  ms: driver and shader caches warming, not this path.

### The validation layer crashes the viewer's suite on Windows (SDK 1.4.357)

`apps/viewer`'s lib tests on Vulkan crash about half the time on the RX 7900 XTX
desktop with the Vulkan SDK 1.4.357 validation layer loaded:
`STATUS_ACCESS_VIOLATION`. **Caught under cdb on 2026-11-04**: the fault is
inside `VkLayer_khronos_validation`'s bundled mimalloc, `_mi_subproc`
dereferencing null at `+0x18`, from `mi_thread_init` →
`threadsafety::RegisterCurrentThread` → `GetWin32ThreadDescription` — the first
call a `crcbl_jobs` pool worker makes into the layer (`create_shader_module`,
from `crcbl_render::pipeline_batch::in_parallel`). **It is the layer's, not
crcbl's:** the same binary crashed in 7 of 12 runs with validation on (a debug
build turns it on when `CRCBL_VK_VALIDATION` is unset) and in 0 of 12 with
`CRCBL_VK_VALIDATION=0`. The guess, not checked: those worker threads exist
before the layer's DLL loads, so mimalloc never set up its per-thread state for
them. Turning the layer's thread-safety checker off
(`VK_KHRONOS_VALIDATION_THREAD_SAFETY=false`) did not help: 6 of 12 runs still
crashed, so the checker is only where the first allocation happened to be
(whether the layer honoured the setting was not checked).

This is a different crash from the one the lavapipe CI job hit, which was the
Vulkan loader race that `crcbl-vk`'s `loader` lock fixed (40 clean CI passes).
**Left:** reporting it to KhronosGroup/Vulkan-ValidationLayers with this stack
(an outward-facing step for the owner to decide), and trying another SDK's
layer. Locally, run the viewer's Vulkan suite with `CRCBL_VK_VALIDATION=0`, or
accept the flake, until then.

### Vulkan on Windows: the loader ignores its environment when elevated

The loader's own diagnosis, the registry fix and the retraction are in
docs/notes/ci.md under the same heading. What is left:

**An access violation in lavapipe's JIT code, on Zen 3 runners only
(2026-10-23).** `crcbl::hal_seam_e2e`'s
`every_declared_capability_behaves_the_way_it_was_declared` aborts with
`0xc0000005` in the `vk-e2e-windows` job, inside `exercise_stencil_reference`
(the crashed process's last line names the stencil target, `D32FloatS8Uint`).
**What settles where:** a vectored exception handler in the test (throwaway
branch) reported the fault at an address in no module, at offset `0x2d5` of a
page that moves every run, reading `0xffffffffffffffff` — llvmpipe's
JIT-compiled shader code — with only `ntdll`'s dispatcher above it, since JIT
frames carry no unwind data. **What settles when:** four parallel runs printed
the runner's CPU; both on an `AMD EPYC 7763` (Zen 3) crashed, on the third loop
each, and both on an `AMD EPYC 9V45` (Zen 5) passed every loop. That also
explains every earlier result: crashing runs were Zen 3 hosts, and the passes
under `cdb`, with checkpoints, and the RX 7900 XTX desktop's 765 local runs
(Zen 4) were hosts with AVX-512, where LLVM takes a different vector path.
Windows Error Reporting and a procdump post-mortem debugger wrote no dump
because nextest's job object kills the process first.
`LP_NATIVE_VECTOR_WIDTH=256` to force the narrower path locally makes lavapipe
refuse to load (`ERROR_INCOMPATIBLE_DRIVER`). **Not settled:** whether crcbl
hands the draw something (an out-of-range index, a descriptor) that only
llvmpipe's non-AVX-512 path dereferences, or llvmpipe miscompiles; the
validation layer reports nothing. **Decided:** the step excludes that one test
by name, so `main` is not red on whichever host it lands, and it runs everywhere
else. To settle it: a minimal Vulkan program drawing with a stencil reference
against a `D32_SFLOAT_S8_UINT` attachment on a Zen 3 host (or with LLVM's
AVX-512 features masked), then the next lavapipe release; **reporting it to
Mesa** is outward-facing and needs the owner's say-so.

**Still unknown after this fix:** whether the goldens hold.
`Tolerance::RASTERISER` was calibrated radv-versus-one-lavapipe and this is a
second, Windows Mesa build — unmeasured between two lavapipes.

### Owed by GPU-driven draw generation

§3.3 is wired end to end — `cull` → `draw-args` → `forward` — and every golden
is bit-identical through it. What is not settled:

- **Metal and D3D12 run `draw_gen.slang` but not the arm Metal degrades to.**
  This bullet used to say nothing had executed it, and that stopped being true:
  `ForwardRenderer::add_passes` calls `DrawGen::add_passes` unconditionally, and
  both `Draw a frame through ForwardRenderer on WARP` and
  `Draw a frame through ForwardRenderer on Metal` in `ci.yml` draw a frame
  through it. What is still unproven is the selector — `IndirectPerBatch` is
  proven **on Vulkan hardware, not on Metal** — and a forced selector on one
  backend is not the same evidence as the backend that actually degrades to it.
- **radv appears to ignore `drawCount == 0`.** Seen while falsifying:
  `vkCmdDrawIndexedIndirect` with `draw_count: 0` still drew the geometry, and
  only removing the call blanked the frame. Nothing depends on it — the
  per-batch arm always passes 1 and relies on `instance_count == 0` — but a
  future empty-draw optimisation must not assume the count is honoured. Not
  investigated further; unknown whether it is radv, the loader, or our own
  recording.
- **`GeometryPath::MeshShader` has no tail** (§3.5). It degrades to an indirect
  one and logs, exercised on the null backend only.
- **Per-bucket capacity is the whole instance capacity**, so _N_ buckets cost
  _N_ × 16K × 4 bytes per frame slot. §3.3's own correction wants scene-stat
  sizing plus an overflow counter before the bucket table grows.
- **The mesh→bucket lookup is a linear scan** in `draw_gen.slang` — correct at
  any size, O(buckets) per instance. A mesh→bucket map is what a large table
  wants.
- **The three counters are host-visible only because the seam allows a fill
  outside a pass and the graph has no fill step.** A graph-level fill, or a tiny
  clear dispatch, would let them be device-local.
- **The browser will take `IndirectPerBatch`** — WebGPU has neither indirect
  feature — and that has not been tested there. The native backends select
  `IndirectCount`, so the browser's arm is not the one CI exercises.
- **A golden is not sufficient for this stage.** Breaking `first_index` to zero
  left the cube golden **bit-identical** and was caught only by the argument
  readback. Worth remembering before treating an unchanged picture as proof that
  a draw-generation change was correct.
- Incidental: `mesh.png` has only **4 distinct colours** (flat-shaded faces),
  which is why the cross-path anti-vacuity floor is `> 4` and not the
  cross-backend script's 16.

### Owed by the GPU cull pass

- **Dead instance slots.** `InstancePool::remove` does not rewrite the element
  and the pass iterates `0..instance_count`, so a removed slot is culled on
  stale contents. The liveness bit is `GpuInstance::LIVE`, which `crcbl-shaders`
  now defines alongside `BASE_VERTEX_OVERRIDE` and the `MATERIAL_MODE_*` field —
  so the word exists and the pass does not read it for this. Today the count is
  still the caller's problem.

  dispatches `cull.wgsl` now that `DrawGen` consumes the survivor list, so the
  pass does execute under WGSL — but only as part of a rendered frame, compared
  as pixels. Nothing compares the pass's own output across backends, and that
  harness will be wanted again for every later compute pass.

- `cull.slang` **re-declares** `GpuInstance` and `GpuMesh` because the compile
  script hashes one source per artifact and there is no shared header. A drift
  test compares the field lines of both files; a shared-include mechanism would
  remove the need for it.

### Owed by the GPU mesh table

The table (`MeshPool::table_buffer`) is what §3.3's cull pass will build
indirect draws from, so these two are due before a compute pass walks it, not
after.

- **A mesh id is a bare `u32` with no generation.** Freeing clears the entry to
  the empty range, so a _freed_ id resolves to `index_count == 0` and draws
  nothing. A **reused** slot is the gap: a stale id then names whichever mesh
  took the space, silently and plausibly. `MeshHandle` is the generational type;
  the id that reaches the GPU is not. Fix by putting a generation in the id or
  an epoch word in the entry — the choice interacts with how wide the cull pass
  wants its instance record, so decide them together.
- **The table has no resident bit.** Residency is a CPU gate today
  (`MeshPool::mesh`, `MeshPool::table_index`), which suffices only because the
  CPU records every draw. Once a compute pass reads the table itself, an entry
  written at upload but not yet flushed is reachable, and `index_count == 0` is
  the only signal it has.
- `crcbl-vk`'s `depth_probe` hand-builds a one-entry mesh table, so any further
  binding added to `mesh.slang` has to be mirrored there. A second hand-built
  copy of a layout is the kind of thing that drifts; worth folding into a shared
  test helper the next time either moves.

### Owed by the mesh-shader path

- **Slang's Metal backend materialises every global shader parameter in every
  entry point, and that once broke `main`.** Worth keeping because it constrains
  how any future shader here is written, and because the first diagnosis was
  wrong.

  Slang 2026.14 builds a `KernelContext` struct holding a pointer to every
  global shader parameter, and materialises it — with **all** of its globals —
  in every entry point, used or not. `mesh_shader.slang` had no global shader
  parameter until a `StructuredBuffer<Vertex>` was added for the vertex pull;
  that switched the machinery on, which dragged the module-scope
  `groupshared Amplification` into all four entry points including the fragment
  one, and `xcrun metal` refuses a threadgroup declaration in a fragment
  function. Fixed by making the payload a **local** in `taskMain` so no
  `groupshared` global exists for the context to carry. Slang lowers that to the
  same `TaskPayloadWorkgroupEXT` storage class in SPIR-V and to a stack payload
  `dxc` accepts.

  **The hypothesis recorded here first — that the fragment entry point sharing
  the vertex struct was the cause — was wrong**, and was falsified by trying it:
  a separate fragment input struct leaves the declaration exactly where it was.
  So were reordering the globals and function-local `groupshared` (which Slang
  rejects outright, `E31201`). Recorded so the wrong lead is not followed twice.

  **The rule that falls out:** a module-scope `groupshared` in a file that also
  has any global shader parameter is invalid on Metal. Nothing checks this — the
  `xcrun metal` CI step catches it after the fact, which is how it was found.

- **Slang's Metal backend miscompiles any module with two amplification entry
  points, and the damage lands on the one you did not touch.** Found on
  2026-08-21 while adding a second task stage to `mesh_shader.slang` for the
  D3D12 WARP bisect; it constrains every future mesh shader here, which is why
  it is written down rather than worked around silently.

  Slang 2026.14 emits **every** `[[object]]` function in such a module with its
  payload and `mesh_grid_properties` parameters listed twice — a redefined
  parameter, which `xcrun metal` will not take:

  ```
  [[object]] void taskMain(Amplification_0 object_data* _slang_mesh_payload
    [[payload]], mesh_grid_properties _slang_mgp, Amplification_0 object_data*
    _slang_mesh_payload [[payload]], mesh_grid_properties _slang_mgp, …)
  ```

  Reduced to a standalone file to confirm it is the second amplification entry
  point rather than `SV_GroupID`: two payload-less-parameter task entry points
  reproduce it exactly. Giving the second one its own payload struct removes the
  duplication and produces a **different** defect instead — both `[[object]]`
  functions declare the first payload type, and the second then assigns a value
  of the other type through it.

  **The rule that falls out:** one amplification entry point per `.slang`
  module. A new task stage goes in a new file, as
  `shaders/zero_dispatch_probe.slang` does. That costs nothing on D3D12, which
  resolves each stage's DXIL container separately, so a pipeline can still pair
  a task stage from one module with mesh and fragment stages from another.
  Nothing checks this either; the `xcrun metal` CI step is what catches it, and
  the breakage appears in an entry point the change never mentions.

- **Not reproduced: a lavapipe SIGSEGV in CI that does not occur locally.**
  `retire::two_submissions_referencing_one_destroyed_buffer_keep_it_alive`
  segfaulted on CI's lavapipe during the same run, in a test unrelated to mesh
  shaders. The same commit runs 62/62 on this machine's lavapipe (Mesa 26.1.6,
  LLVM 22.1.8), so CI's Mesa build differs. Unexplained, seen once. If it recurs
  it is a real bug and the driver version is the first thing to compare — **CI's
  lavapipe is as unpinned as its `spirv-val` was.**

- **`crcbl-vk`'s absent-capability refusal is unexercised.** Both drivers here
  report `MESH_SHADER`, so only the null backend takes that arm. The e2e
  falsifies what any device can refuse instead — a mesh pipeline naming a
  fragment entry point as its mesh stage.

### Owed by the capability work (P7)

- **What the null backend still cannot express, and what the engine therefore
  cannot be tested on without a GPU.** Found while giving the log lines tests.
  Each is a `crcbl-hal` null limitation rather than an engine one, and closing
  one is a small change to `crates/crcbl-hal/src/null/`. What is left:
  `SurfaceCaps::current_extent` is hardcoded `None`, so the "surface reports X
  but the shell configured Y" path is unreachable — **though that one is worth
  less than the list makes it look**: read at `crcbl/src/engine.rs`'s
  `start_device`, the engine's whole handling of the disagreement is one
  `log::info!` naming both sizes before it uses the shell's, so an injector
  there buys a test of a log line rather than of a behaviour. Worth doing when
  something branches on it, and not before;. That is the only one left.

  **The closed ones are the worked examples for the rest.**
  `AcquiredFrame::suboptimal` is `Recorder::report_suboptimal_acquires`, and the
  lapsed present wait is `report_present_wait_timeouts` plus
  `NullInstance::with_present_feedback` — that pair had to land together,
  because the seam _requires_ an immediate `Ok(())` from a device without
  `PRESENT_FEEDBACK`, so a null timeout was illegal until a null device could
  claim the capability.

  The part worth copying is not the plumbing but the question each forced:
  whether the injector _latches_ or _runs out_, and the two answered it for
  different reasons. Suboptimal runs out because the engine answers it by
  reconfiguring, so a latch would rebuild every frame and a test driving that
  loop would hang instead of failing. The present wait runs out because nothing
  would ever clear a latch — no caller action makes a stalled compositor catch
  up — and because the seam calls the recovery part of the policy, which a latch
  makes unobservable. The adapter walk answered it a third way and **latched**:
  a pairing with no path to a display does not acquire one, and a count would be
  spent by the very walk it steers, since `start_device` asks each adapter once
  and the chosen one is asked again on every resize. Any injector still owed
  answers the same question first.

  **One arm of that walk is defensive code and stays unreachable,
  deliberately.** `start_device`'s
  `None => Unusable("no adapter can present to this window")` is not the
  no-adapters case — an empty list returns `Unusable("no adapter")` before the
  loop. `None` is reached only if _every_ adapter answered `Ok(caps)` whose
  `preferred_format()` is `None`, and `SurfaceCaps::formats` obliges every
  backend to offer at least one sRGB format, with `preferred_format` documenting
  that `None` "means the backend should have failed earlier" and `crcbl-vk`
  rejecting the `formats: []` encoding by name. So an injector for it would make
  the reference backend break the rule it exists to police — the same argument
  that kept a null present-wait timeout illegal until a null device could claim
  `PRESENT_FEEDBACK`. Collapsing the arm is an engine change nobody has asked
  for; leaving it unreachable is the honest state.

- **The observed half of the pacing line is pinned to `Unknown` in every test.**
  `NullDevice::display_timing` returns `Unknown` unconditionally, and no driver
  in this project has ever answered anything else — so `Fixed`, `Variable` and
  `Stepped` reach `settle_pacing` nowhere. The tests distinguish outcomes by the
  _requested_ and _resulting_ halves instead, which proves the line is not a
  constant but leaves three of four observed arms unexercised end to end. Same
  missing machine as the `VK_EXT_present_timing` entry elsewhere in this file.

- **No local driver reports the mesh/ray capabilities absent, so the degradation
  path is unexercised here.** `crcbl-vk` now reports `MESH_SHADER`,
  `TASK_SHADER`, `RAY_QUERY`, `RAY_TRACING_PIPELINE` and
  `ACCELERATION_STRUCTURE` from the real device — and **lavapipe reports all
  five too** (Mesa 26.1 implements `VK_EXT_mesh_shader` and the whole ray
  tracing set), which was not expected: the software rasteriser was assumed to
  be the negative case and is not. So on this machine and in CI's `vk e2e`,
  `GeometryPath::MeshShader` and `LightingPath::RayTraced` are what gets
  selected, and the fallbacks are compiled and unrun on the Vulkan backend. The
  unit tests cover the mapping; nothing covers a real device that lacks the
  extensions. Same shape as the Tier B indirect-draw arms recorded elsewhere in
  this file — an assumption about which driver is the weak one, that turned out
  to be wrong.

- **`accelerationStructure` is enabled without forcing `bufferDeviceAddress`.**
  Checked against the installed `validusage.json`: no VUID requires them
  co-enabled, and it is validation-clean on radv. Recorded because an
  acceleration-structure _build_ slice will need `BUFFER_DEVICE_ADDRESS`
  regardless — build infos take device addresses — so the pairing question
  returns the moment anything uses the capability rather than reporting it.

- **Only the downgrade line is asserted; the engine's other decision lines are
  not.** `crcbl-core`'s logger can now be captured in a test
  (`crcbl_core::log::capture`), and `crcbl`'s device-open path asserts both that
  it names a downgrade and that it stays silent when nothing was lost. The
  mechanism exists for the rest and nothing uses it yet: the pacing resolution
  (`asked for Auto, pacing Vsync`), the present-feedback capability line, and
  Win32's `exact refresh for …` are each the **only** record that a decision was
  taken, and each could be deleted with every test staying green.

  Two limits of the capture, both documented in the code: it is thread-local, so
  a test cannot see what a worker thread logged; and a `capture()` racing an
  `init_logging()` from outside the API can still lose its probe. Neither occurs
  in the workspace today.

- **"Tier" vocabulary survives in inline comments across the backends.** The
  type is gone and the doc comments are cleaned, but narrative comments,
  `.expect()` strings and test names still say Tier A/B in `crcbl-render`,
  `crcbl-mtl`, `crcbl-vk` and `crcbl-dx12`. Two caveats before anyone sweeps it:
  `crcbl-render`'s references were about the `ui.slang`/`ui_tier_b.slang`
  **shader permutation**, which no longer exists — that fork is deleted, so
  those are now simply dead words; and much of `crcbl-dx12`'s is real D3D12
  `ResourceBindingTier` vocabulary that must stay.

- **Every path selector value must be executed by something.** A `GeometryPath`,
  `BindingModel` or `LightingPath` value no device in CI selects is compiled and
  unrun. The existing instance is the Tier B arm of the indirect-draw tests:
  lavapipe reports the higher capability, so the fallback has never run
  anywhere. This is the risk most likely to be realised.
- **The downgrade log line must be asserted**, not admired — an e2e that forces
  a feature off has to see the engine say so.
- **`required` must be shown to fail.** A device request naming a feature the
  null backend does not report must produce the named error; a `required` that
  cannot fail is not a gate.

## Test-file names: what the rename slice left, and one rename declined

The declined `appkit_session.rs` rename and the stale path references that are
now fixed are in docs/notes/process.md under the same heading. What is left:

**Test _names_ inside these files were not touched.** The naming rule in
`docs/notes/process.md` (_What the deleted 12-testing plan left behind_) records
six crates as drifted below the prose-sentence-name convention — `crcbl-ecs`,
`crcbl-net`, `crcbl-input`, `crcbl-phys`, `crcbl-audio` and `crcbl-store`. Two
of the renamed files sit in that set and show it:
`crates/crcbl-audio/tests/spatial_chain.rs` still has
`centre_position_is_symmetric` and `right_position_pans_to_right`, and
`orbit_cue_changes_over_time` now names a fixture the file is no longer named
after. Renaming the functions is a separate task and stays unclaimed.

### Exact test-name collisions still open between non-backend crates

Measured over every crate under `crates/` with the same detector used for the
backend rename — a name defined under `#[test]` in more than one crate. What
remains is below, all outside the four backend crates and so outside that task's
paths. The `debug_format` bullet this list used to open with is **resolved** —
the name is defined nowhere in the tree now, as
`### What the non-backend test-name rename left behind` already recorded, and
this entry went on claiming five copies for months after.

- `automatic_selection_reports_what_it_tried` (`crcbl`, `crcbl-shell`),
  `messages_name_the_specific_problem` (`crcbl-hal`, `crcbl-shell`),
  `the_seam_is_also_usable_generically` (`crcbl-hal`, `crcbl-shell`),
  `placeholder_compatibility_is_refused` (`crcbl-client`, `crcbl-server`),
  `sweep_removes_dead_entities` (`crcbl-ecs`, `crcbl-phys`),
  `the_entry_points_answer_zero_until_a_source_is_installed` (`crcbl-audio`,
  `crcbl-store`), `the_frames_corners_do_not_grow_with_the_menu`
  (`crcbl-render`, `crcbl-ui`).

`a_device_outlives_the_instance_that_made_it` **collides again, and this entry's
own criterion is what says so.** It reads here as deliberately unqualified — the
seam's obligation checked on `NullBackend` from outside the crate, which
`docs/notes/process.md` calls the backend-agnostic shape — on the grounds that
the bare name belonged to the one test genuinely about no backend. It no longer
does: `crates/crcbl/tests/hal_seam_e2e.rs`, the cross-backend seam suite written
after this entry, defines the same name under `#[test]`, so there are two
(checked 2026-08-23; the `crcbl` copy also carries `#[ignore]` for a real GPU).

Whether that is worth renaming is a judgement this entry should not pre-empt:
the two are the _same obligation_ asked of the null backend and of every real
one, so the shared name arguably reads correctly and the collision is cosmetic.
What is not defensible is the paragraph above claiming the collision does not
exist.

## What the mtl/dx12 `#[ignore]` placement slice left open (2026-08-10)

The slice marked every `crcbl-mtl` and `crcbl-dx12` test that opens a real
device, instance or adapter with `#[ignore]`, and narrowed both harnesses from
running the whole crate to `--run-ignored only`, so the count each guards on is
the number of device tests. The placement rule in `docs/notes/process.md` (_What
the deleted 12-testing plan left behind_) records what landed. What it did not
settle:

### The Metal device-test count is a source reading, not a measured run

`run-mtl-e2e.sh` should select 71 tests (the mtl CI job filters
`a_layer_swapchain_acquires_a_drawable_and_presents_it` out, so it should report
70). **That number comes from classifying the test bodies, not from watching
nextest select them** — `cargo nextest list --run-ignored only` is empty off
macOS because every device test lives in a `#[cfg(target_os = …)]` module
nothing else compiles. A number well below it means an `#[ignore]` did not land
where it was thought to, and a number above means the classification missed a
device path.

The D3D12 count is measured, on 2026-09-22 on Windows:
`cargo nextest list --locked -p crcbl-dx12 --all-features --run-ignored only`
selects **89** of the crate's **262** tests (the same without `--all-features`,
which is how `run-dx12-e2e.sh` invokes it; the crate has no features). The
harness then excludes whatever `crates/crcbl-dx12/tests/known-red.txt` names
from the run itself. The 73 this entry used to give came from the classification
below, not from this command.

The classification traced `instance::tests::open`, `device::tests::open_device`
and `instance::tests::pinned_adapter` transitively through each module's local
helpers, then every test the trace called pure was read. **A test that reaches a
device by some route none of those three names would have been missed**, and
nothing in the tree would report it: it would simply keep running in the
`--workspace --all-features` sweep on the macOS/Windows runners and fail there
rather than in the harness.

`.github/workflows/ci.yml`'s `dx12 e2e` job still records "the HAL suite above
passed **155/155 on WARP**" from runs on `dc846ff` and `0354eec`. That is a
dated account and correct for those runs; a reader comparing it against the 89
the harness now selects should read the drop as the selection narrowing, not as
tests disappearing.

### The workspace sweep deliberately did not gain `--run-ignored all`

The slice brief asked for `--run-ignored all` on both
`cargo nextest run --workspace --all-features --locked --profile ci` lines in
`ci.yml`, so the ordinary sweeps would keep running the newly-ignored tests.
**That was not done, on the authority of the harness rules** in
`docs/notes/process.md` (_What the deleted 12-testing plan left behind_), which
reserve that run as the one that deliberately does not execute the ignored set
so it stays green on a machine with no compositor and no GPU. Measured rather
than argued, and re-derived on 2026-08-21 after `crcbl-wgpu` went:
`cargo nextest list --workspace --all-features --run-ignored only` on Linux
selects `crcbl-vk::vk_e2e`, `crcbl-shell`'s `wayland_e2e` and `x11_e2e`, the
agnostic `crcbl::*_e2e` suites, the samples' device goldens — `lantern`,
`alcove` and `sundial` among them — and `crcbl-cli::cli_e2e`. The per-suite
counts are deliberately not written out — the list this replaced had rotted by
more than the deleted suite alone. `--all-features` compiles the Vulkan and
render suites on the macOS and Windows runners too, so the flag would have those
jobs open a Vulkan device on a runner with no loader.

What that leaves is a **pairing nothing enforces**: `crcbl-mtl`'s device
coverage now exists only in the `mtl e2e` job and `crcbl-dx12`'s only in the
`dx12 e2e` job plus the `windows` job's "DX12 adapter report" step. Delete or
disable any of those and the crate's device tests stop running everywhere, with
every remaining job still green — the harnesses' zero-count guards cannot fire
for a harness nobody invoked. The obvious fix is a required-job list the
workflow checks against itself; it was out of scope here.

### The pure/device split is not checked by anything

Nothing fails when a newly written test opens a device and forgets `#[ignore]`,
or when an existing one stops needing a device and keeps it. The first shape is
caught late (the test runs in the sweep on a runner without the hardware and
fails); the second is never caught at all — the test simply stops being run by
anything except the harness. A lint would have to know which helpers open a
device, which is the same trace this slice did by hand; recorded as a gap rather
than attempted.

What the non-backend test-name rename left behind, and the duplicate-name census
that explains why most of the 115 shared names stay, are in
docs/notes/process.md under the same headings.

### Fixed sleeps left in tests the assert-nothing slice did not own

The slice that gave the assert-nothing tests real assertions removed two fixed
sleeps as part of the work — `absurd_latency_and_jitter_do_not_panic`'s 50 ms in
`crcbl-net/src/condition.rs` and
`the_null_stream_fills_its_source_until_it_is_dropped`'s 20 ms in
`crcbl-audio/src/lib.rs`, both now poll-with-deadline. Its brief named those two
tests, so the neighbours that sleep the same way were left alone and are
recorded here rather than left to be re-derived:

- **`the_latency_only_constructor_delays_delivery_and_still_delivers`** and
  **`a_message_under_latency_does_not_arrive_until_the_delay_has_passed`**
  (`crcbl-net/src/condition.rs`) sleep past a configured latency and then assert
  delivery. These are the honest use of a sleep — the thing being tested is a
  wall-clock delay — but they still cost their sleep on every run and would fail
  on a machine that stalls past the margin. `ConditionSimulator` schedules
  against `Instant::now()` with no injectable clock, so making them poll would
  mean either a clock seam in the simulator (a production change) or a poll loop
  that spins until the message arrives. Neither was in scope.

Also not touched: the frame-poll rule in `docs/notes/process.md` is prose, and
nothing enforces it. A grep for `thread::sleep` under `crates/*/src` and
`crates/*/tests` is the whole of the available check.

## What the deleted 12-testing plan left unbuilt (2026-09-24)

The plan's conventions — harness rules, naming, placement, blessing, the anchor
list — are the standing test rules in `docs/notes/process.md` (_What the deleted
12-testing plan left behind_). Its other open items already have entries:
_Coverage gates one workspace floor, not per-crate thresholds_, the undo
property test under _The editor: slices 1 to 3 landed, and what they leave_,
_The determinism smoke test has no input script_, _Coverage the testing plan
asks for and nothing provides_ below, the frame-poll paragraph closing _Fixed
sleeps left in tests the assert-nothing slice did not own_, and the terse test
names under _Test-file names: what the rename slice left, and one rename
declined_.

### The churn soak runs without replication

The anchor list asks `crcbl-ecs` and `crcbl-net` for a churn soak with a leak
assert: spawn and despawn over many ticks **with replication running**, then
assert that pools, baselines and per-sector stores return to size.
`crates/crcbl-ecs/tests/churn_soak.rs` is the ECS half and is thorough — id
recycling, component rows against the sparse map, the deferred-destruction
queue, stale handles. Nothing drives the same churn through a `Server`, an
`InMemoryTransport` and a `Client` (verified 2026-09-24 by reading that file and
listing `crates/crcbl-net/tests`, `crcbl-server/tests` and `crcbl-client`; no
soak exists there). What it would take: the soak's seeded churn run through
`crates/crcbl-server/tests/client_server_session.rs`'s fixture, asserting after
each tick that the client's entity count matches the server's and, at the end,
that `SessionManager`'s per-sector baseline stores and the client's baselines
hold no entry for a despawned entity. Name the observable for each store before
writing the loop, as the ECS half does, and break one (skip a baseline removal)
to see the test go red.

## What the coverage audit found and this session did not fix

Audited 2026-08-10 across five angles: tests that cannot fail, the seam's
documented obligations, backend parity, backend-agnostic coverage, and crates
with thin coverage. The "tests that cannot fail" findings all shipped — see
`git log` for the thirteen. What is below is what did not, each with the
evidence that produced it, so the next session does not re-derive it.

One result is deliberately recorded as a **non**-gap, because it looks like one
and re-auditing it costs a day: the "ECS replication roundtrip" the test anchor
list in `docs/notes/process.md` asks for exists already, as
`a_lossless_run_leaves_the_clients_state_hash_equal_to_the_servers` in
`crates/crcbl-net/tests/replication.rs`, with loss and reorder variants beside
it.

### Obligations tested on exactly one backend

- **Deferred driver-object destruction** (`crcbl-hal/src/device.rs`, the
  obligation that `destroy_surface` invalidates the handle at once while the
  driver object lives until the last swapchain dies) is properly tested only on
  Vulkan, by `a_surface_with_a_live_swapchain_defers_its_driver_object` and the
  two negatives beside it. `crcbl-dx12` has the survival half
  (`a_dxgi_swapchain_keeps_working_after_its_surface_handle_is_destroyed`) and
  not the deferral half. `crcbl-mtl` has neither:
  `crates/crcbl-mtl/src/swapchain.rs` argues the obligation is discharged more
  simply because Metal has no separate surface object, which is plausible and is
  a claim rather than a test.

- **Clamp-and-report** (a swapchain clamps the shell's requested extent into the
  platform range and reports the result on `AcquiredFrame::extent`) is tested on
  Vulkan and Metal and not on D3D12. On D3D12 the platform does pin the range on
  a real `HWND`, so this is a real gap; the fixture
  `a_windowed_swapchain_presents_paces_and_resizes_on_a_real_hwnd` already
  builds the window a test would need.

- **A caller renders at `AcquiredFrame::extent`** — **half closed on
  2026-08-23.** `crcbl_hal::null::Recorder::clamp_acquired_extent_to` makes the
  acquired and configured extents disagree on the null backend, where they used
  to be equal by construction, and
  `a_compositors_own_extent_is_adopted_and_then_agreed_with` drives an acquire
  through it and checks that the engine adopts the answer into both
  `configured_extent` and `config`, then stops re-adopting once they agree.

  What is still unasserted is the second half: that the **recorded render area**
  is that extent. `crates/crcbl-hal/src/swapchain.rs` states it as a caller
  obligation and says using the requested size instead is the bug the field
  exists to prevent.

  **The fixture is now sound for it, which it was not at first.** The render
  area is not a number a caller passes: `crcbl_render`'s graph derives it from
  the _attachment image's_ extent and refuses a pass whose attachments disagree.
  A clamp applied only to what `acquire_next_frame` reports would have left the
  ring holding images of the configured size, so any mismatch a test saw would
  have been the fixture's rather than the engine's. The injector therefore
  clamps where a platform does — in `build_ring`, so the images are created at
  that size and the swapchain records it — and both come from one variable
  there.

  So what is left is only the driven frame: render through a clamped swapchain
  and assert the recorded `BeginRenderPass` area is the acquired extent. The
  null recorder keeps the command, so nothing new has to be built for it.

### No runner has two native backends, so nothing compares them directly

**Half of this closed on `41b6e61`**, differently from how it was framed. The
entry used to say MSL and DXIL were compared against nothing, because
`run-cross-backend-e2e.sh` renders every scene on Vulkan and wgpu and on nothing
else. That is no longer the gap: `crates/crcbl/tests/render_e2e.rs` now draws
`Cube`, `Sprite` and `Ui` on whichever backend `CRCBL_GPU` names, so Metal and
D3D12 compare all three against the same lavapipe-blessed references the other
two do. Both matched on their first run, at max channel delta 1.

What is left is narrower and worth stating precisely. A job that compares two
backends' output **to each other** catches a divergence neither has a golden
for; the golden path compares each backend to a _reference_, which catches a
backend drifting from what was blessed. Those are different checks. The
vk-versus-wgpu job this entry was written about went with `crcbl-wgpu` on
2026-08-21; `web/run-cross-backend-e2e.sh` is its heir and holds the browser
against vk on Linux and against Metal on macOS, so the direct comparison still
exists and is now browser-versus-native. Extending it to two _native_ backends
would mean running both in one process on one machine, and no runner has both
Metal and D3D12.

So the remaining gap is structural rather than owed: a Metal-versus-D3D12
comparison has nowhere to run. The golden path is the substitute and is already
in place. **A Windows machine does have two native backends**, D3D12 and Vulkan:
the `windows-latest` runner has WARP and lavapipe, and the RX 7900 XTX desktop
has both on hardware. A direct D3D12-versus-Vulkan comparison could run there;
not built, because D3D12 already matches the lavapipe-blessed references in
`render_e2e`, which is the same comparison spread across jobs, and a direct one
would add only scenes that have no golden.

### Coverage the testing plan asks for and nothing provides

- **Most samples own no golden frame.** `breakout`, `flappy`, `hud`, `asteroids`
  and `horde` each compare a real frame, `lantern`, `alcove` and `sundial` have
  theirs by their own route, and `quarry` owns committed goldens — three
  geometry paths at two dolly stops — compared by
  `apps/quarry/tests/device/goldens.rs` and cross-compared by
  `the_three_paths_committed_goldens_agree_at_both_dolly_stops`. `viewer`,
  `orbit`, `puppet`, `sparks`, `breach`, `shard`, `bracket` and `options` have
  no `tests/` directory at all. `viewer` is a tool rather than a demo, so the
  question is whether the anchor rule reaches it; the other seven have no such
  argument.
- **No sample runs an input-script determinism check.** The anchor list asks
  every sample for one beside its golden. `apps/breakout/tests/headless.rs` and
  `apps/sandbox/tests/headless.rs` run the real binary headless and compare tick
  counts and a summary line, and the samples' golden scripts
  (`apps/*/tests/run-*-golden.sh`) hold a frame; none replays scripted input and
  asserts a state hash, because there is no input-script format to replay —
  `crcbl sim` takes `--seed` only (_The determinism smoke test has no input
  script_). This lands after the script format does.

## What the three-scene `render_e2e` does and does not prove

`docs/backlog.md`'s "Decided: the four-backend compare is more scenes in
`render_e2e`, not a new job" is implemented: `crates/crcbl/tests/render_e2e.rs`
now has one `#[test]` per `Scene` — cube, sprite and UI — each with its own
golden under `crates/crcbl/tests/golden/`. What follows is what that run did not
settle.

**Metal and D3D12 remain unverified.** Both goldens were blessed on lavapipe and
hold bit-identically on `CRCBL_GPU=vk` against that ICD; the `CRCBL_GPU=wgpu`
half of that evidence no longer reproduces, because `crcbl-wgpu` was deleted on
2026-08-21. The `mtl-e2e` and `dx12-e2e` jobs are the first time `sprite.slang`
and `ui.slang` will be compared against anything on MSL or DXIL, and nobody has
seen those frames. A large pixel delta there is a tolerance question; a
structural mismatch or a failed slot assertion is a finding about the backend.
The comparison prints enough to tell them apart, and
`every_sprite_slot_is_painted_and_the_gaps_are_not` is the assertion that names
the `SV_InstanceID` failure mode directly rather than as a summary number.

**`max_channel_delta` was left at 2, and the local run says it cannot go
lower.** `crcbl-vk`'s `sprite_rotation` golden reports
`125 pixel(s) differ at all (0.2543%), max channel delta 2, 0 over tolerance`
against lavapipe. Dropping the delta to 1 turns those 125 drifting pixels into
125 failing ones — 0.2543%, two and a half times the ratio in force when this
was measured — so the two knobs could not both be tightened. Considered and
declined for that reason, with the measurement rather than a guess behind it.
The ratio has since been relaxed to `Tolerance::RASTERISER`'s 1% by the scoring
split, so the arithmetic wants re-taking before the decline is leant on again.

**The per-scene anti-vacuity checks are the part with real headroom, and the
colour floors are not.** The three floors are the cross-backend harness's own
`CRCBL_CROSS_MIN_COLORS_*` numbers; measured on the blessed frames at 256x192,
the sprite scene has 17 distinct colours against a floor of 16 and the UI scene
has 7 against 6. One colour of headroom each is deliberate — that is how those
floors were calibrated — but it means a scene edit that removes a colour trips
the floor before it reaches the golden, which is what happened while proving the
checks can fail.

**The four CI steps are still named "Draw a frame through ForwardRenderer".**
Three frames now, through three renderers, and only the cube's goes through
`ForwardRenderer`. The step comments were corrected; the names were left alone
because they are the labels a run's history is read by and nothing greps them.
Rename them if the churn is ever worth it.

## The material table has both halves; what is still missing from a material

`crcbl_render::MaterialTable` is stage 3 §3.2's material table SSBO,
`crcbl_shaders::mesh::GpuMaterial` is a row, `mesh.slang` binding 6 is where the
fragment stage reads one, and binding 7 is the `Texture2DArray` page a row's
`base_color_texture` selects a layer of. The texture-indices half of this entry
is done and has been deleted. What is still deliberately not there, and what it
would take:

**All four page slots are wired on the device since 2026-09-06.** A row has a
factor and a page layer for each: `base_color_textures`, `normal_textures`,
`mro_textures` and `emissive_textures` in `mesh.slang`, one `PageKind` apiece,
with `forward::the_page_formats_split_colour_from_number` as the guard on the
colour-space half. What is _not_ wired is the importer: `crcbl_scene`'s glTF
reader still fills only the base-colour and normal columns, so no document in
the tree reaches the two new pages. That half is §2's next slice.

**A page is one image, which is the limit `Bindless` exists to lift.** Every
layer of a kind shares that kind's extent, format and mip count, so two textures
of different sizes cannot share a page. Row (d) gave each `PageKind` its own
extent — `PageDesc::set_extent(kind, extent)`, asserted against the recorded
copies by `forward`'s `an_app_page_and_table_reach_the_device_whole`, which
uploads a base-colour page and a normal page at two different sizes — but a
kind's layers are still all one extent. Real content does not look like that.
See "The base-colour page is still `ArrayPages`" below for what stands between
here and the bindless form.

\*\*glTF base-colour and normal import landed; metallic-roughness and emissive
are

**glTF import now reaches all four page kinds.** `crcbl-scene`'s `gltf_render`
decodes the `baseColorTexture` and `normalTexture` of every material that names
one, and since 2026-09-06 the `metallicRoughnessTexture`, `occlusionTexture` and
`emissiveTexture` too — resampled onto each page kind's own square extent (its
largest image, clamped to `MAX_PAGE_EXTENT`) with an alpha-weighted box filter
in linear light, handed back as a `PageDesc` sized per kind plus the
per-material layer indices. `GpuMaterial::NO_PAGE` is what a material with no
texture — or one that would not decode — keeps, so the surface shades by its
factors rather than black, and every skip is logged. What the columns still
cannot hold is a second UV set (`uv1` is reserved and unwritten) and
`occlusionTexture.strength`; both are recorded under the §2 rung entries above.

**A material is a start-up write.** `MaterialTable` is one host-visible buffer
with no ring — the mesh table's shape, not `InstancePool`'s — because nothing
rewrites a row between frames. `MaterialTable::set` therefore carries the same
caveat `MeshPool::upload` does, stated in its docs: called while a frame is in
flight it is a read-after-write hazard across submissions. **The first animated
material is what makes this a ring**, and it is the moment
`instance_pool::DirtyRanges` becomes worth sharing, because there would then be
two callers that coalesce runs rather than one that writes single rows.

## The debug-overlay retrofit: what was rejected, and one engine doc that is now stale

What was considered and left out of the retrofit is in docs/notes/samples.md
under the same heading. What is not fixed:

Two findings that are **not** fixed:

- **Debug row labels still share one namespace across modules.** The panel is a
  flat list of `label: value` rows and a reader tells two of the same label
  apart by the section heading above them; nothing else does. What is fixed is
  the half that was silent: `row_value`, in each of the six samples' `app.rs`,
  now refuses a label the panel drew twice instead of reading whichever came
  first — which immediately turned up a live one, the viewer drawing an
  `instances` row in both its listing panel and its overlay section, with a test
  reading across the two. That test scopes itself to the listing now. What
  stands: the helper is one text copied into every sample — the blocker that
  used to sit here ("extracting it needs a new crate") is gone, since
  `apps/crcbl-sample-test` is that crate and is reachable from a `src/app.rs`
  test module as a dev-dependency; the hoist is owed under "The demo seam" — and
  a panel with two same-named rows is still legible only by heading.

## `apps/hud` milestone 1: what was deliberately left out

`docs/plan/sample/04-hud.md` names milestone 1 as "P4 skeleton: HUD page with
the slice-1 primitives", and that is all that was built. Everything below was in
scope for the sample overall and is not in the tree.

**Waited on the styling system when it was written; that system has since landed
(re-checked 2026-09-24).** The CSS subset and its `.css` files, the ≥2 themes
and their runtime switcher, the widget gallery page, the UI inspector, the
live-restyle hot-reload showcase, and the per-theme golden frames in CI. All of
them are P10 in the sample's own doc, and when milestone 1 shipped all of them
rested on a layout/styling engine that did not exist. It does now: `crcbl-ui`
has the `tree` (Taffy flexbox), `style` (stylesheets, selectors, the cascade,
polled reload), the widget set and the inspector, while the old `Hud` and
`HudPanel` are deleted and only `Anchor` is left of them. Little of it is in hud
yet beyond the vitals panel, the minimap frame and the wave banner —
[plan sample/04](plan/sample/04-hud.md) owns the rest of the port.

**Sample rule 7 is met now** — hud has a `web.rs`, a `cdylib` lib named
`crcbl_hud`, polled `PolledGpu`/`PendingLoop` bring-up, and an entry at every
registration site. It is the smallest wasm artifact of any sample at **2 720 934
bytes**, against breakout 2 947 252, flappy 2 937 308, asteroids 2 970 845 and
horde 3 028 644, which is the measurement this entry said was worth having.

Four things that slice found in the shared web tooling and did not fix, none of
them hud's:

The Chrome 151 readback investigation, the unexplained 2D-canvas workaround and
the `--hardware`-under-Xvfb behaviour are in docs/notes/browser.md under the
same heading.

- **No standing regression guard for the null adapter.** Nothing patches
  `requestAdapter` to resolve `null` and asserts the message a visitor would
  see. Making it permanent means a group-A sub-check that does exactly that,
  which is a real change to a harness with a documented one-demo-per-run shape —
  left out rather than decided unilaterally. The double that reproduced the old
  `crcbl-wgpu` double-guard race lived in a scratchpad and went with that crate.

- **Demos still pass `savedLabel: 'Nothing'`** (sixteen of them), which reads
  "Nothing saved."; `web/engine/demo.js` now shows nothing for an empty label
  (2026-09-23), so switching them to `''` finishes it.
- **`web/templates/demo-window.html` is one copy for every demo**, so hud's
  canvas is labelled `aria-label="HUD game"` and the page carries a note about
  browsers not starting audio until you interact. hud is neither a game nor
  audible.

**Sample rule 8 (spatial audio through `crcbl-audio`) is not met, and this may
be an honest exemption rather than a gap.** The rule is about _positional game
events_, and hud has none — no world, no listener, no position. UI click sounds
would be an audio system this sample invented for the rule's sake rather than
because anything needs them, and the sample's own scope ("fake data only — no
server simulation beyond a trivial ticker") does not reach for them. Recorded as
a decision to confirm rather than one taken: if the answer is that hud should be
silent, rule 8 should say so the way rule 11 already names hud's exemption.

**No game input, considered and declined.** Binding number keys to fire the
ability slots early was designed and dropped: the ticker already drives every
slot through ready and cooling states, the doc's scope says the page is driven
by "a scripted loop", and a second way to fire an ability would be a second
thing for the determinism script to have to cover. The consequence is that
`HostedGame::key_event` is empty for this sample. If a later milestone wants a
pointer-driven gallery, that is where input arrives.

**The samples' `build.rs` bake half is still copied per sample**, as recorded
above — hud does not add a fourth copy only because it is rule-11 exempt and has
no `build.rs` at all. Nothing changed about that finding.

**Not verified:** the sample has never been run in a real window. Every check
was headless — the null backend, and lavapipe through `--backend vk` — so the
page's colours, spacing and legibility at a real size are unreviewed, and
nothing in CI would catch a page that is correct in the draw list and ugly on
screen. The per-theme golden frames the exit criteria call for are what would
close that, and they are P10.

### `crcbl-assets` after stage 6 task 2

`AssetId`, `AssetHandle`, the `Loading | Ready | Failed` state machine,
`AssetSource` and `DirSource` landed in `crates/crcbl-assets`. What did not, and
what was decided along the way.

**`AssetId` is still hash-of-path, which the plan's own correction says is
wrong.** `AssetId::from_path` derives the id from the canonical key, so renaming
`props/crate.glb` gives it a different id and orphans every reference. The
corrected model (_What the deleted 06-assets-scenes plan left behind_, in
`docs/notes/tooling.md`) is a sidecar `crate.glb.meta.ron` carrying a random
128-bit GUID, created on first import. Nothing could create one when this crate
landed — first import is the importer, task 3, which has since landed as
`crcbl_scene::import_gltf` — so the type was made 128 bits wide and given
`AssetId::from_bits` so a sidecar GUID drops in without the type changing. What
is missing is the sidecar reader, a writer that mints a GUID, and a registry
path that prefers the sidecar's id over the path's. Do it in the same slice as
the importer, before any content exists to be renamed.

**No `FetchSource` asset source, deliberately.** Stage 10 owns the browser asset
path. `crates/crcbl-assets/src/source.rs` shows the whole implementation in its
module docs — a newtype over `crcbl_store::web::FetchSource` delegating `read` —
because that type already canonicalises the key, already enqueues on a miss and
already answers `StorageError::Pending`. It is not written because a wrapper
with no consumer is a wrapper nobody has exercised. The claim that it needs no
caller changes is a design argument, **not** something a test proves: the
browser fetch wrapper is still absent. `MemorySource` now implements
`AssetSource`, and `apps/viewer/src/model.rs::load_bytes` inserts caller-owned
bytes into it before passing it through `load_from` to the importer. This
resident-byte path does not verify asynchronous fetch behavior.

**A blanket `impl<S: StorageSource> AssetSource for S` was considered and
declined.** It would have made every storage backend an asset source for free,
and it is recorded here because it will look obvious to the next reader. Two
reasons against: an asset source must not be writable, and coherence — a blanket
impl claims the trait for every present and future `StorageSource`, so
`PackSource` (a baked blob, not directory-shaped storage) could not implement
`AssetSource` on its own terms.

**Asset keys are restricted to `[A-Za-z0-9._-]` and `/`, on native too.**
`DirSource` runs `crcbl_store::web::canonical_key` before touching the
filesystem, so `my asset.png` and `café.png` are refused even though the
filesystem would serve them. Deliberate: those load natively and 404 over HTTP,
and the failure would surface at the point it is hardest to fix. The cost is
that an artist cannot name a file with a space. If that becomes a real
complaint, the fix is percent-encoding in the fetch backend, not a second key
rule here — two rules is how the two backends drift apart.

**No `Unloaded` state, a `Reloading` one, and the GPU retire is the renderer's
(decided 2026-10-06).** The plan lists `Unloaded → Loading → Ready | Failed`;
the last three are built, and nothing can produce `Unloaded` — an unrequested
asset has no entry and a released one is removed. Hot reload was expected to
bring it back by turning a `Ready` entry into one with no bytes; texture reload
keeps the bytes instead (`AssetState::Reloading` holds the old and the new until
the consumer commits or refuses), so the frame never draws a hole, and
`Unloaded` stays out. The GPU retire is not the registry's: the registry holds
bytes and the device copy is the consumer's, so `ForwardRenderer::replace_page`
retires a replaced page once no frame slot names it. See _Asset hot reload: the
watch, per-chunk scene reload and texture reload are built; shaders are not_.

**`Failed` is terminal, and `Ready` until a reload, with no retry.** A failed
asset stays failed until a caller releases and re-requests it, and a reload of
one is refused: there is no old asset to keep. No backoff, no retry budget, no
distinction between a 404 and a transient network error — the last of those
would matter for a browser source and does not exist yet.

**The IO seam has consumers; registry adoption remains separate.**
`crates/crcbl/Cargo.toml` and `crates/crcbl-scene/Cargo.toml` depend on
`crcbl-assets`, and the umbrella re-exports it as `crcbl::assets`. The viewer
loads resident documents through `MemorySource`. These consumers invalidate the
old claim that the crate has no dependents; they do not establish a frame
workload for `AssetRegistry::poll`. `docs/backlog/perf-candidates-loading.md`
retains that registry-specific adoption and measurement gap. Since 2026-10-06
the registry has one consumer, `apps/viewer`'s texture watch
(`apps/viewer/src/textures.rs`): a registry per open document over the image
files beside it, polled once a frame. The glTF importer still reads those images
itself rather than through it, so each is read twice when a document opens;
routing the importer's image reads through a registry it is handed would make
that one read.

**Not reviewed or built:** the exit criterion "no synchronous IO anywhere in
engine crates (CI: deny `std::fs` outside `DirSource` + tooling)". There is no
such CI gate, and `crcbl-assets` did not add one — `DirSource` reaches the
filesystem through `crcbl_store::NativeStorage` rather than calling `std::fs`
itself, so a lint written literally against `std::fs` would not name the crate
the criterion is about. Whoever writes that gate has to decide what it actually
forbids.

**Not reviewed:** thread-safety. `AssetSource` requires only `Debug`, where
`crcbl_store::StorageSource` requires `Send`. Nothing loads assets off the frame
thread today and `crcbl-jobs` has not been pointed at this seam, so the bound
was left off rather than guessed at. Adding it later is a breaking change for
any implementor that is not `Send`.

**Not reviewed:** budgets. The registry has no size cap, no eviction and no
limit on how many loads can be outstanding; `poll` walks every `Loading` entry
every call, which is fine for tens and unmeasured for thousands.

### glTF import: what the first half left, and what it found upstream

`crcbl_scene::import_gltf` parses and `gltf_render::build_render_scene` turns
the result into a `SceneDesc` the renderer draws — `apps/viewer` is the caller.
Written down here because each item below is a decision or a gap rather than a
line of work someone can pick up from the code alone.

**`gltf` 1.4.1 panics on malformed input, in two places, and both were
reproduced rather than inferred.** `gltf_json::mesh::primitive_validate_hook`
indexes `root.accessors` with the primitive's `POSITION` index directly, after
the derive has already _reported_ that index as out of bounds — so
`gltf::Gltf::from_slice` aborts on a file it was called to reject
(`index out of bounds`). `gltf::binary::Glb::from_slice` computes
`header.length as usize - 12` before checking anything, so a `.glb` declaring a
total length below its own header subtracts with overflow. Both are debug-build
panics and release-build silent wrongness. The consequence is structural:
`crcbl_scene::gltf_check` exists because upstream validation cannot be trusted
to return, and `Gltf::from_slice_without_validation` is what the importer calls.
If either is fixed upstream, the argument in that module's header is what to
re-read before deleting anything — and the checks would still be needed, because
several of them (buffer views inside their buffers, accessor spans inside their
views, indices inside their own vertex array) are things `gltf` never checked at
all. Not reported upstream yet; that is the open action.

**A scaled glTF node is passed through with its scale, and reported.** The
importer preserves the scale deliberately — dropping it here would take the
choice away — and `build_render_scene` emits a `Skip` naming the node and logs
it. Baking at import was rejected because it loses instancing of one mesh at
several scales, and refusing the node outright would fail files that are
otherwise fine, which is the opposite of what the viewer needs.

**Both defects the skip was written for are now closed in the shaders, and the
skip stayed for the third.** Shading is exact under any affine transform, since
both mesh shaders take the normal through `normal_basis`, the cofactor matrix;
and no cluster facing the camera can be rejected, since `cluster_survives` skips
the normal-cone test unless the transform preserves angles. What is left is
throughput — such an instance is culled by its bounding sphere alone — which is
what the skip now says, and what "What a scaled instance still costs the mesh
path" carries the bound for. A per-instance normal matrix, once considered the
fix here, is **not** needed: the cofactor is computed in the shader from the
transform already uploaded.

**Malformed files are `StorageError::Other(String)`.** That is deliberate reuse
— a second error enum beside `StorageError` would make every caller of the
importer match twice — but it means a caller cannot tell "this file is corrupt"
from "the disk is on fire" except by reading the message. The smallest addition
that would change it is one variant, `StorageError::Malformed { key, reason }`,
in `crcbl-store`; it is not there because no caller branches on the difference.
Revisit when one does (a hot-reload path that wants to keep the last good
version is the likely first).

**`data:` URI buffers and sparse accessors are refused, not implemented.** The
first needs a base64 decoder; the `gltf` crate's is only reachable through its
`import` feature, which is the feature that also does blocking file IO and pulls
in `image`, so enabling it is not an option and the decode would be ours.
Blender exports "glTF Embedded" this way, so a real asset will eventually hit
it. Sparse accessors are refused partly on YAGNI and partly because `gltf`'s
sparse iterator has the same `count - 1` underflow the dense one has, in three
more places.

**Real-world glTF is covered by import only** (re-checked 2026-09-24). The unit
fixtures are hand-assembled in `crates/crcbl-scene/src/gltf_fixture.rs` — one
triangle, one material, two nodes — which is what makes the malformed cases
readable in a diff. Real exporter output reaches the importer through the
viewer's shelf: the committed Khronos CC0 Suzanne, and the rest of the Khronos
subset fetched at a pinned commit (`tools/fetch-shelf.sh`) and walked by
`every_shelf_model_imports_as_this_manifest_says` against
`apps/viewer/assets/shelf.expect`. So the corpus answers "does it import"; what
nothing answers yet is whether a real document still looks right (_No golden
over a real glTF document_).

### What the backend validation gates do not cover

`crcbl-dx12` and `crcbl-mtl` now assert a clean validation report at every
device test's teardown, the line `crcbl-vk` has always held. What that does and
does not buy, per backend, because the three are not equivalent and a reader
should not assume they are.

**Metal's is genuinely weaker, and not parity.** Metal has no queryable
validation channel. `MTL_DEBUG_LAYER` is read when the framework loads, before
any of this code runs, so nothing in `crcbl-mtl` can turn it on for itself; an
API misuse is printed to stderr and then handled per
`MTL_DEBUG_LAYER_ERROR_MODE`, with no message list, no callback and no count. So
`assert_clean` there asserts two things only: that Metal interposed the layer on
this device, and that no command buffer it submitted ended in
`MTLCommandBufferStatus::Error`. **An API misuse never reaches the second**, and
the first is read from a private detail — the layer replaces the device object's
class with `MTLDebugDevice`, and `layer_wrapped_device` reads that name. If a
macOS release renames the wrapper the assertion fails naming the class it saw,
which is diagnosable, but it is the one fragile assumption in that crate.

**There is no Metal deliberate-violation gate**, unlike the other two, and that
is a finding rather than an omission: a violation aborts the process, so there
is nothing to assert against. The fault half of the teardown guard is therefore
exercised by nothing today — only a real GPU fault would prove it fires.

**`MTL_SHADER_VALIDATION` is asked for and reported, never asserted.** Whether
it took is not knowable in-process. `MTLShaderValidation::Enabled` exists
per-pipeline-descriptor in `objc2-metal` 0.3.2 and is the programmatic
alternative, but it still cannot be read back.

**Metal's extra validations are off**: `MTL_DEBUG_LAYER_VALIDATE_LOAD_ACTIONS`
and `_STORE_ACTIONS` catch reading an attachment nothing wrote and are the
reasonable next step once the base layer is known green. `_UNRETAINED_RESOURCES`
is irrelevant here — the command buffers are retained.

**D3D12's info queue has a message-count limit (1024 by default) and nothing
clears it any more**, now that `diagnosis` reads rather than drains — which is
what stops a validation error quoted in a `HalError` from consuming the one that
should fail teardown. A healthy run stores zero messages, so this is
theoretical; a device producing more than the limit would start dropping _new_
ones. `attach` could raise it with `SetMessageCountLimit`. Left alone as
premature.

**Never executed anywhere:** whether the 89 D3D12 and 71 Metal device tests are
actually clean under their layers, whether the D3D12 gate's message really names
`CreateCommittedResource`, whether the Metal suite survives `abort` on warnings,
and whether the paravirtual device supports shader validation at all. The layer
itself is confirmed present — a `main` run reports `debug layer=true` on
`windows-latest` — but none of these crates executes on this machine.

### Metal's debug layer is on `nslog`, and `assert` is the follow-up

The first run of the Metal suite under `MTL_DEBUG_LAYER` set both mode variables
to `abort`, and all 71 tests died with

```
Assertion failed: (0), function MTLGetEnvCase, file MTLUtils_Internal.h, line 100.
```

**That was not the layer finding 71 problems.** `abort` is not a value Metal
accepts, and Metal does not ignore a value it does not recognise —
`MTLGetEnvCase` asserts, so every device creation aborted before any test ran.
The accepted set is `ignore`, `assert`, `nslog`.

Both are `nslog` now, which reports each finding to stderr and lets the process
continue. That is what a first run needs — the suite has never executed under
this layer and the job is to read what it says. **It also means an API misuse
does not fail anything today**: it is a line in a log nobody's assertion reads.
`assert` is where this should end up once the log is clean, and moving it is the
follow-up. Until then the enforced half on Metal is what the backend can observe
in-process — that the layer interposed, and that no command buffer ended in
error — which is already recorded as weaker than Vulkan's and D3D12's.

### Metal's debug layer warns on every bind, and the mesh suite pays for it

Found on 2026-09-06 when `mtl e2e (macos-latest)` on `c335f2e` was cancelled by
its own 45-minute cap with every step green: "Draw the lit mesh on Metal" ran 37
minutes, after 22, 25 and 29 on the three `main` runs before it, where the same
`run-mesh-e2e.sh` finishes in two minutes on lavapipe. The cap is 90 minutes for
now (`.github/workflows/ci.yml`, `mtl-e2e`), and this is what the log says the
time is going to.

**Two warning classes, at about a million log lines a minute.** With both mode
variables on `nslog` the layer prints each finding and then a full descriptor
dump of the texture, buffer or sampler it concerns. Counted in the job's log:
the render step (57 tests, 3.7 minutes) carried 57,860 "Set Vertex Texture
Validation", 45,373 "Set Fragment Buffers Validation", 23,144 "Set Vertex Buffer
Validation", 22,640 "Set Fragment Bytes Validation", 11,572 "Set Vertex Sampler
State Validation" and 8,921 "Set Fragment Sampler State Validation" findings —
6.9 million lines for one step — and the first twenty minutes of the mesh step,
eighteen of its 93 tests, 161,289 / 105,089 / 64,516 / 52,545 / 32,258 / 21,018
of the same six. The two texts under them are

```
Set Vertex Texture Validation
unused binding in encoder at Texture index 7.
redundant setting of <AppleParavirtTexture: 0x8291b0f00>
    label = probe visibility placeholder
```

So `crcbl-mtl` re-sets a texture, buffer or sampler that is already bound on the
encoder, and binds slots the pipeline's shader never reads (the placeholder
pages), on every draw. Both are the backend's own work, not the device's:
`setVertexTexture:atIndex:` is called with what was already there.

**What the time is, and what is verified.** Verified: the counts above, the step
durations, and that the slow tests are the frame-counting ones —
`area_light::the_price_of_a_froxel_full_of_area_lights` took 80 s,
`debug_draw::the_price_of_the_debug_draw_layer` 39 s and
`depth_only::the_price_of_the_depth_only_passes` passed nextest's 60 s slow
mark, each of which draws many frames and therefore pays the per-bind print many
times. Not verified: that the printing is the whole of the slowdown rather than
the paravirtual device itself; the way to know is one run of the mesh step with
`MTL_DEBUG_LAYER_WARNING_MODE=ignore`, which nobody has taken because the
warnings are the point of the step.

**Half (1) is built and measured; half (2) and the mode move are open.**
`crcbl-mtl`'s encoder tracks what is bound per stage and slot and skips a `set*`
whose argument is already there — `crcbl_mtl::bind_cache`, landed 2026-09-06 in
`63c035c`, recorded in `docs/notes/backends.md`. The first
`mtl e2e (macos-latest)` run carrying it, on `5b0fe2f`, is the measurement: the
whole job took 6 minutes 19 seconds against 33 to 46 before, the mesh step 2
minutes 27 seconds against 22 to 37, the render step 1 minute 32 against 3 to 4,
and the job log 1.2 million lines against more than 30 million. Every "Set
Vertex Texture", "Set Fragment Buffers", "Set Vertex Buffer" and sampler finding
— the "redundant setting" class — is gone from the log. The cap is back at 45
minutes in `.github/workflows/ci.yml`, seven times the measured job.

**What the log still says, counted in the mesh step of that run**, in the order
worth reading:

- **`Fragment Function(fragmentMain): missing Buffer binding` and
  `unused binding in encoder at Buffer index N` — both addressed 2026-09-07 and
  measured on the first run carrying it, `11d0506`: 20 and 140 findings against
  about 4,000 and 23,000 on `5b0fe2f`.** The open question was whether
  `mesh.slang`'s fragment stage reads `draw`, `meshes` or `visible_instances`;
  it does not. `crcbl-shaders`'
  `the_mesh_fragment_stage_stores_the_geometry_globals_without_reading_them`
  reads the committed MSL and holds all five geometry globals to "declared,
  stored into `KernelContext`, never dereferenced". The fix is both halves at
  once: `crcbl_render::forward` declares bindings 1 to 5 fragment-visible so
  nothing is missing, and `crcbl_mtl::binding_mask` reads
  `MTLPipelineOption::BindingInfo` reflection so only the slots `isUsed` reports
  are bound. `docs/notes/backends.md`'s "Metal binds by reflection" carries the
  design. **What the residue is, read from that job's log:**
  - The 20 `missing` findings are four draws in `run-forward-e2e.sh`, each
    naming all five of indices 1 to 5; they land in the output of
    `depth_probe::the_reflectivity_target_carries_the_bound_material_row_and_no_reflection_where_nothing_drew`
    and `antialiasing::an_unconfigured_run_draws_the_rung_its_settings_resolve`.
    Every other draw in the job is silent, so these four bind under a mask that
    reports the five unread while the layer's own check reports them read — the
    "why 3, 4 and 5 and not 1 and 2" question, now asked of four draws instead
    of all of them. Which pipeline needs `isUsed` read on a device.
  - The 140 `unused` findings are 137 in `run-mesh-e2e.sh`, all in the output of
    `shadow_tiles::a_demoted_rig_costs_no_more_in_the_shadow_pass_than_a_whole_cell_one`,
    at **vertex** buffer indices 0 and 5 (the frame block and
    `forward draw counts and mesh dispatch args`), plus 3 in `hal_seam_e2e`'s
    `an_indirect_dispatch_reads_its_workgroup_count_from_the_buffer`. A
    `Set Vertex Buffer Validation` finding fires at the `set*`, so this is a
    bind issued under a mask that says the slot is read by a pipeline whose
    functions do not read it. **The `BindingMask::all()` fallback is ruled
    out**: `missing_reflection` was raised to `warn` in `08b5900`, the job's
    filter admits `warn`, and the `mtl e2e` log on `ca27002` carries no such
    line while the four counts above are identical to the run before. So every
    pipeline in the job had a reflection, and for these draws the reflection's
    `isUsed` and the layer's own check disagree about the same slots — which is
    the question above again, and it needs `MTLBinding` read on a device.
    **Stopped here deliberately**: `crcbl-mtl` is deferred by the roadmap's
    Status section, the flood that cost the job twenty minutes is gone, and what
    is left is 160 lines in a log nobody reads until the mode moves to `assert`.

- **`previous setViewport was unused` / `previous setScissorRect was unused`** —
  610 each: a viewport and scissor set and then set again before any draw used
  them, so the first pair was wasted. Cheap to fold into the same per-encoder
  cache as a "last set, not yet drawn with" pair.
- **`redundant setTriangleFillMode`, `setFrontFacingWinding`,
  `setDepthClipMode`, `setDepthBias`** — 72 each, the raster state re-applied
  with the pipeline; the same cache can hold them.
- **The viewport/scissor and raster-setter findings stay open, deliberately.**
  They were considered for the reflection slice and left out because neither is
  an argument-table slot and `crcbl_mtl::bind_cache` has no place for them.
  `previous setViewport was unused` needs a "set but not yet drawn with" pair
  invalidated at every draw, which is a different lifetime from a table mirror;
  the `redundant setTriangleFillMode` family needs a fourth cache of
  non-resource encoder state applied at `BindPipeline`. Both are cleanly
  separable and each is its own small slice.

Once the log is clean, `MTL_DEBUG_LAYER_WARNING_MODE` goes to `assert` per
"Metal's debug layer is on `nslog`, and `assert` is the follow-up" above, and
the "price" tests on Metal become a number worth reading.

### `a_copy_d3d12_cannot_place_is_refused_by_name` provokes a real layer error

Recorded because it is the one D3D12 test whose validation report is dirty on
purpose, and a future reader will otherwise try to "fix" it.

The refusal it asserts is **D3D12's own**: the seam does not reject a 252-byte
row pitch before the call, so the copy reaches the driver and the debug layer
says so. It calls `defuse()`, exactly as `crcbl-vk`'s gate tests decline to call
`Headless::finish`. The first run with teardown assertions enabled found this
and nothing else across all 75 tests — one deliberate provocation, correctly
flagged.

### Metal GPU validation changes the UI frame, which points at an out-of-bounds read

Found on the first run of `MTL_SHADER_VALIDATION=1` against the render e2e, and
it is the most interesting thing the validation work turned up.

With shader validation on — Metal logs it as `Metal GPU Validation Enabled` —
the `Ui` scene came back with **five distinct colours against a floor of six**,
so something that draws stopped drawing. The floor is not arbitrary: it is the
measured count `run-cross-backend-e2e.sh` records for that scene, and the same
frame passes on vk, wgpu and D3D12.

**Why this reads as a real defect rather than a quirk of the switch.** GPU
validation traps an out-of-bounds shader access instead of letting it return
whatever happened to be in memory. A frame that changes when the trap is turned
on is a frame that was relying on the untrapped read. The obvious shapes are an
index past a bound array or a sampler reading outside its texture in the UI
path.

**What narrows it usefully:** the Metal HAL suite runs _with_ shader validation
and is clean at 71 tests and zero failed submissions. So whatever this is lives
in the renderer's path — `ui_pass`, `ui.slang`, or what the pass binds — and not
in `crcbl-mtl` itself. The cube and sprite scenes fail the same step, but their
failure may be a consequence of the UI test's rather than independent; nobody
has separated them.

**Not diagnosed here**, because it needs a Mac: nothing in this repository can
run Metal, and the CI job's output is a colour count rather than a message —
Metal names no offending access in `nslog` mode for this. The step therefore
runs with API validation and **without** shader validation, so it keeps gating
the picture; turning `MTL_SHADER_VALIDATION` back on in
`.github/workflows/ci.yml` is how the investigation starts, and the first thing
worth trying is `MTL_DEBUG_LAYER_ERROR_MODE=assert` to see whether Metal will
name it.

## The material lookup moved to the fragment stage, and what that probe learned

`mesh.slang` reads binding 6 in `fragmentMain` now. `VertexOutput` carries
`nointerpolation uint material : TEXCOORD0` and the vertex stage writes
`vertex.color` untinted. The move was made on its own, with no texture beside
it, because a flat integer varying is the third integer this file hands across
the stage boundary and the other two — `SV_InstanceID`, `SV_VertexID` — both
lowered differently per target and were both caught by rendering rather than by
reading the emitted code.

**Vulkan is looser, and where it is loose depends on who is listening.** The
pipeline is created and draws the correct frame either way, but the layer emits
`VUID-VkGraphicsPipelineCreateInfo-layout-07988` — which `run-render-e2e.sh`
only logs, and which `crcbl_vk::debug` escalates to a panic. So
`crates/crcbl-vk/tests/run-vk-e2e.sh` reports
`12/74 tests run: 11 passed, 1 failed`, failing
`depth_probe::reversed_z_puts_the_nearer_surface_in_front_and_standard_z_would_not`
and cancelling the rest — the depth probe's layout, not the renderer's.

**A workspace `cargo nextest run` catches neither** — it was
`2980 tests run: 2980 passed, 168 skipped` with the shader changed and the
layouts not. Nothing below the GPU seam checks a bind-group layout's visibility
against the module bound to it.

What the probe actually found — that all four targets emit the flat qualifier,
that dropping `nointerpolation` cannot redden a golden, and what the cube scene
can and cannot detect — is in docs/notes/rendering.md under the same heading.

### D3D12 allow-list: two entries, and what retires each

`crcbl_dx12::debug::ALLOWED` is a table of message ids the validation gate
passes over, each with the argument for it, consulted only for
`Severity::Warning` — the same id arriving as an error or corruption fails as
before, and allowed messages are counted and named so "silent" and "answered
for" stay distinct.

**Id 820, `CLEARRENDERTARGETVIEW_MISMATCHINGCLEARVALUE`.** The layer files two
different things under this number: "you passed no optimized clear value"
(advisory) and "the value you promised is not the one you cleared to" (a real
defect). This backend passes `None` for `pOptimizedClearValue`, so today only
the first can occur. **The entry is safe only while that stays true** — the
moment `Device::create_image` passes a value, this allowance hides the defect.
Removing it needs a clear-value field on `crcbl_hal::ImageDesc` and a decision
about what a pass that clears to a different colour should do, since the promise
is per-resource and the colour arrives per-pass at `begin_render_pass`.

**Id 1361, `CREATE_SAMPLER_COMPARISON_FUNC_IGNORED`.** `create_sampler` writes
`D3D12_COMPARISON_FUNC_ALWAYS` as filler when `SamplerDesc::compare` is `None`.
The right value is `D3D12_COMPARISON_FUNC_NONE` — zero, the enumerant that says
exactly what the seam means, and the old comment claiming zero is "a sampler
feedback value" was wrong and is corrected. **Not switched**, because this
backend asks for `D3D_FEATURE_LEVEL_11_0` and it is not established which
runtimes accept a zero in a classic `D3D12_SAMPLER_DESC` rather than filing
`CREATE_SAMPLER_INVALID`; that would trade an advisory for an error on machines
nothing here can test, and the CI runner being Windows Server 2025 would prove
nothing about older ones. Settle that and this entry goes.

## Bindless is a Vulkan-only path now, so what does P7 owe?

Stage 3 §3.2's texture half is implemented as one `Texture2DArray` page —
`crcbl_render::forward`'s `base_color_page`, bound at `mesh.slang` binding 7,
with `GpuMaterial::base_color_texture` selecting a layer.
`BindingModel::Bindless` — one runtime-sized array _of descriptors_, indexed per
fragment — is not implemented, and `docs/plan/ROADMAP.md`'s P7 row still owes a
bindless page.

**The reason it is owed has changed, and the change is what needs a decision.**
When the row was written the blocker was a backend defect in `crcbl-wgpu`, which
could not fill an array binding at all; that crate was deleted 2026-08-21 and
the defect with it. What replaced it is not a defect and cannot be fixed:
`crcbl-webgpu`'s `Capability::BindlessDescriptorArray` answers
`Support::No("WebGPU has no binding arrays at all")`
(`crates/crcbl-webgpu/src/hal/device.rs`), because a `GPUBindGroupLayoutEntry`
carries a binding, a visibility and one resource layout, and no count.
`crcbl_hal::DIVERGENCES` carries it as `DivergenceKind::ApiAbsence`, which
`is_blocker()` answers `false` for — so it is not a parity blocker and never
becomes one; it is a permanent absence. `crcbl-vk` reports it gated on
`Features::DESCRIPTOR_INDEXING`.

So under the Vulkan-and-WebGPU-only rule, a bindless slice builds a path that
one of the two active backends can never take, and the other backend's frame
would be produced by different code — which is the arrangement the parity
mechanism exists to avoid.

**What bindless actually buys**, because that is what any replacement has to
deliver: a page is one image, so its layers share an extent, a format and a mip
count. Real imported content does not. Every option below is judged on whether
it lifts those three.

**DECIDED 2026-09-06 — option C: several `ArrayPages`, bucketed by size class.**
One `Texture2DArray` binding per bucket in `mesh.slang`, with
`GpuMaterial::base_color_texture` splitting into a bucket and a layer, so the
frame stays one code path on both active backends and the existing cross-backend
goldens keep their meaning. Precedent: size-class atlas buckets are what an
engine without a bindless floor uses, and `BindingModel::Bindless` stays a seam
capability with no renderer path (option A is refused: the browser is the
platform whose content is most likely to be imported and it is the one that
could never take that path). Long-term, sparse virtual texturing — a page cache
plus an indirection table — is the WebGPU-compatible answer to "any texture";
recorded, not scheduled. Work, in order: **measure first** — how many distinct
extent/format/mip classes the shelf glTFs produce, and what the samples and
`crates/crcbl/tests/render_e2e.rs` fixtures feed the page today — then set the
bucket count from that number and check it against a real adapter's reported
`maxSampledTexturesPerShaderStage` (`mesh.slang` already declares eight sampled
bindings and WebGPU's default limit is 16, so the headroom is the narrow half of
this).

The three options as they were argued are in docs/notes/backends.md under the
same heading.

## What the shadow LOD bias left, and two stale docs

- **The shadow atlas's contents were never compared for a DAG mesh.**
  `the_shadow_atlas_is_written_rather_than_left_at_its_clear_value` uses the box
  scene, which has no DAG, so the bias's effect on actual atlas depths is
  inferred from the cut readback plus bit-identical colour frames rather than
  measured on the atlas itself.
- **`SHADOW_LOD_BIAS` is one constant for every cascade.** An early shadow plan
  suggested +1/+2 stepping by cascade, and a per-cascade factor would be sound —
  the monotonicity argument only needs one constant per _pass_, and each cascade
  is its own pass with its own `DrawGen` and its own history. Not done because
  nothing yet shows the near cascade wants a different figure from the far one.

## Mobile input: what it decided, and the bugs it found

Flappy taps to flap and breakout's paddle follows a finger. **Horde's half has
since shipped too** (corrected 2026-08-15): `apps/horde/src/controls.rs` gives
it a floating `crcbl::ui::TouchStick` and the engine's `PauseControl`, wired
through `Binding::Virtual`, so the heading this entry carried — "horde does not"
— and its paragraph calling horde "still keyboard-only" were both out of date,
as was the claim that on-screen controls were topic 19's post-MVP row. What
survives is everything below: the decisions, and the bugs the survey did not
predict.

**Asteroids is deliberately excluded**: rotate, thrust and fire are three
concurrent controls with no room on a phone screen, and every layout for that
shape is worse than the keyboard one; it would want a redesigned control scheme,
not buttons bolted on.

**The survey that preceded this work was wrong about the cheap half.** It said
single touch already reached the engine and that only bindings and page
ergonomics were missing. Touch reached the _shell_, but the loop swallowed every
pointer event — `Pending::observe` returned `Handled::Loop` for
`ShellEvent::Button` and `HostedGame` had only `key_event`, so no binding in any
sample could ever have fired. `HostedGame::pointer_event` and the routing in
`Loop::frame_body` are new. Worth remembering as a shape: "the events arrive"
was true and told us nothing about whether anything consumed them.

The decisions taken and the three touch bugs the survey did not predict are in
docs/notes/browser.md under the same heading.

### What is left

- **The gate now drives touch, and closing that gap found the feature did not
  work.** Group F in `web/tools/browser-e2e.mjs` uses `Input.dispatchTouchEvent`
  and `Emulation.setTouchEmulationEnabled`. It caught three defects that shipped
  green, and the first two are worth remembering as a class:
  - **A tap on a menu button did nothing, so no demo could be started at all on
    a phone.** For a touch pointer the browser fires `pointerleave` in the same
    pump as `pointerup`; the shim reported it as a focus loss,
    `Pending::pointer` became `None`, and `PointerCapture::resolve` hit-tested
    the release against a position that was already gone. The identical click
    with a mouse worked.
  - **`pointercancel` handling was inert.** The spec gives it `button: -1`,
    which became a `PointerButton::Other` the engine ignores, so the release was
    dropped and the game stayed holding the button — exactly the failure the
    handler existed to prevent. The shim remembers the button that went down.
  - **The coarse-pointer copy swap did nothing**: `.key-row { display: flex }`
    ties on specificity with `.touch-only`/`.pointer-only` and won on source
    order, so every desktop saw the keyboard row and every phone saw `Esc`,
    `F11` and `F3`. Both blocks only hide now, with the class doubled.

- **Both pointer defects were fixed in the web shim, and both are really the
  engine's seam.** A release that arrives with a leave, and a cancel that names
  no button, are what any touch platform does — an Android or iOS backend would
  hit the same two. **DECIDED 2026-09-06 — fix them in the seam:**
  `PointerCapture::resolve` treats a release-with-leave as a release, and
  `Pending::observe` remembers the button that went down so a cancel naming
  `button: -1` still releases it. Precedent: the Pointer Events specification
  makes both of these the platform's normal behaviour, so a per-backend
  workaround would be written once per backend. Work: move both fixes out of
  `web/engine/shell.js` into `crcbl-shell`'s pointer handling, keeping the
  shim's behaviour identical.

- **`touch-action` coverage is Chromium-under-emulation, not a phone.** The
  check is behavioural rather than a stylesheet read — with the declaration
  overridden to `auto` the same drag delivers 1 move of 8, raises a
  `pointercancel` and scrolls the page 233px, and all three are asserted. But it
  proves Chromium's gesture recogniser honours the rule, not a real phone's.
  **Nothing here has run on a phone.**
- **The paddle is read out of the rendered frame, not the HUD.** Breakout's HUD
  carries `Ball x` and `reset_ball` pins the ball while it is unlaunched, so no
  logged value moves with the paddle; the check counts blue pixels in the bottom
  band instead, measured 1:1 against the touch x. Worth knowing before someone
  looks for a HUD line that does not exist.
- **Every demo with touch controls has a PAUSE button**; asteroids and hud stay
  out on purpose. It is `crcbl::engine::PauseControl`, shared rather than three
  copies: size, margin, corner, palette, the appear-condition, the hit-test and
  the tap-take are one piece of knowledge, and moving the corner would otherwise
  be three edits. It lives in `crcbl` rather than `crcbl-ui` because it needs
  `TouchUpdate`/`PointerUpdate` and owns the extent, so a sample needs no extent
  field and no pixel conversion of its own.
- **The finger pressing the pause button is also the emulated pointer**, so
  without a guard it flapped in flappy and served in breakout on the way to
  pausing. `PauseControl::takes_pointer` answers that, and it forced the loop to
  deliver **contacts before the pointer** — a sample cannot say "that pointer
  press was my control's" until it has heard about the finger, and the first tap
  of a run always arrived pointer-first.
- **A mouse click on the drawn pause button is swallowed but does not pause.**
  The keyboard has Escape, so this is cosmetic rather than a lockout, but it is
  an inconsistency someone will notice.
- **The seam carries contacts now.**
  `ShellEvent::Touch { contact, phase, position }` with `ContactId` and
  `TouchPhase`, routed to `HostedGame::touch_event`. Decisions taken:
  - **A touchscreen produces both streams**: every contact as `Touch`, and the
    _primary_ contact additionally as the emulated pointer. That is the
    browser's own compatibility rule, and it is now an obligation on any backend
    that sets `ShellCaps::TOUCH`. The engine deliberately does **not**
    synthesize the pointer itself — the browser already does it correctly,
    including "a second finger does not move the mouse", and doing it again a
    layer up gives two answers to "where is the pointer" that agree until they
    do not. A game bound only to `Binding::MouseButton` sees exactly what it saw
    before.
  - **A contact id is unique among contacts that are down together and reused
    afterwards.** State keyed on one must be dropped when the contact ends or
    the next finger inherits it — said on `ContactId`. The numbering is the
    platform's, passed through rather than renumbered.
  - **`Cancelled` is not `Ended`.** The system took the gesture; the position is
    the last one the platform knew rather than a place anyone chose, so a
    consumer undoes rather than commits. All they share is that the contact is
    over, which is `ends_contact()`.
  - **A menu does not claim contacts.** A menu is hit-tested against a position
    the loop knows; an on-screen stick is the game's own widget, and handing the
    game fewer contacts than the screen has takes the decision away from the
    only code that can make it.
  - **`Pending` lost `Copy`** (contacts are a `Vec`, appended rather than
    merged, because a tap is a `Began` and an `Ended` in one pump). No app
    needed a change.
  - **Contacts carry no pressure, radius or tilt.** No consumer, and the
    platforms disagree about what they mean.

- **No desktop backend implements touch, and none claims to.**
  `ShellCaps::TOUCH` is clear on all of them, and `caps.rs` names the path each
  would have to write — `XI_TouchBegin`, `wl_touch`, `WM_POINTERDOWN`, `NSTouch`
  — and says the bit is clear because the code is not written, not because the
  platform lacks it. `HeadlessShell::touch` returns `Unsupported` without the
  cap, so a test cannot script a finger on a shell modelling a touchless
  backend.
- **The browser gate reads contacts out of the engine's Debug log**, because no
  demo draws an on-screen control yet and the pointer is the only other place a
  contact surfaces. That is a deliberate coupling to `ShellEvent`'s `Debug`
  shape: it will fail loudly if the variant is reshaped, which is the intended
  behaviour, but it is not a contract anyone declared.
- **Horde's on-screen controls landed**: `crcbl_ui::touch`'s `TouchStick` and
  `TouchButton` are widgets acting as a virtual device, and `Binding::Virtual`
  is what `ActionMap` binds them through — topic 19's design, built. Decisions:
  - **The stick floats**, appearing where the thumb lands. Held two-handed every
    fixed position is wrong for some grip, and a floating origin reads exactly
    `(0, 0)` on the frame the finger lands, so the widget needs no dead zone.
  - **A stick's deflection lands in the same accumulator `Wasd` uses**, so a key
    and a stick sum inside the unit disc rather than to twice the speed.
    `Binding::Virtual` on an `Axis1` is inert and a test pins that: a stick has
    no way to choose one axis.
  - **First come, first served, and a second finger on a held control is
    refused** and passed to the next control. The button is offered first
    because it has a rectangle and can decline; the stick claims whatever is
    left, so the whole field is somewhere to put a thumb.
  - **Controls appear once a contact has arrived**, not on `ShellCaps::TOUCH` —
    a desktop with a touchscreen sets that too. A desktop player sees nothing
    change, and no golden can move because a headless golden never touches
    glass.
  - **`Cancelled` and `Ended` agree for a stick** and the code says so in one
    arm: a stick has nothing latched, its value _is_ the command, and it is zero
    the moment the contact goes. The distinction is real for the button, which
    is where the code branches.
  - **Horde got a PAUSE button as well as a stick**, because pause is the loop's
    and not a game action, so a phone could start a run and never stop it. It
    needed `HostedGame::take_pending_pause`, modelled on
    `take_pending_frame_limit`.

- **Both fixed: a second finger can work a menu while the first holds a control,
  and a refused control re-grabs.** The lockout fix landed in the _menu's_
  hit-testing, driven from the loop's contact routing — contacts are a second
  device driving the same widgets, exactly as `MENU_ACTIVATE_KEY` is. Not in the
  shim, which would fix one platform and contradict the browser's own "a second
  finger does not move the mouse"; and not in the pointer routing, which is
  `7ce0f2b`'s decision and stayed untouched. A contact is the menu's only if its
  `Began` latched a button, one at a time, and the contact carrying the emulated
  pointer is skipped — without that skip a one-finger tap fires twice.

- **Contact primacy is re-derived in the loop rather than carried by the seam**:
  the contact down while no other is, which is the Pointer Events rule the shim
  already documents. **DECIDED 2026-09-06 — `ShellEvent::Touch` gains
  `primary`**, so the platform's own answer is carried rather than
  reconstructed; it touches `crcbl-shell` and `shell.js`. Precedent: the browser
  already computes primacy and every touch platform has the notion.

- **Horde's in-frame HUD still says "WASD to move" on a phone.**
- **`web/engine/shell.js` is the one web file prettier would rewrite**, and it
  was already so before any of this work — `demo.js`, `style.css` and the
  templates all pass. Reformatting it is a whole-file diff unrelated to whatever
  change happens to touch it, so it is hand-matched to the existing style
  instead, and the drift grows with every edit. Worth deciding once,
  deliberately; measure it with `prettier` rather than trusting a figure written
  here, because it moves. Note the local wrapper prints
  `Prettier: All files formatted correctly` **while exiting 1** — read the exit
  code, not the line.

## What `crcbl lod` left owed

- **`preview` needs a scene that can draw an imported mesh, and none exists.**
  `crcbl::screenshot::Scene` is a closed enum of built-in scenes and
  `OffscreenSetup::open` takes one of them, so "render this glTF at this level"
  is a new capability rather than a delta on `crcbl screenshot`. That is the
  prerequisite, and it is also what a golden frame per LOD level would need.
  `apps/viewer` draws an imported file and could be the place this lands
  instead, at the cost of a windowed app in a bake tool's path.
- **`stats` only reports nodes the scene draws.** A mesh no node instantiates is
  invisible to it; `--node` reaches any node in the table.
- **`gen` writes one DAG per file**, so a multi-primitive mesh takes one run per
  primitive.
- **The asset-key rule bites on the command line.**
  `crcbl lod stats "my model.gltf"` is refused because a file name must match
  `[A-Za-z0-9._-]`. The message explains it, but for a bake tool pointed at
  artist output that is real friction and worth revisiting.
- **The stall fixture is empirical**: `grid(56)` stalls twice on this decimator
  where `grid(48)` and `grid(64)` do not. The test says so and says to pick
  another fixture rather than delete the check if the decimator changes.

## What the light list left owed

The list, the froxel grid and the sun-as-a-row landed; the decisions behind them
are recorded in `docs/notes/rendering.md` under _What the deleted 44-lighting
plan left behind_. What is left:

- **`spot_cone` is a linear ramp in cosine space, not a smoothstep** — worth
  knowing before someone "fixes" the falloff to match a description that was
  never in the code.
- **`mesh.png`, `mesh_ortho.png` and `mesh_second.png` differ from what this
  machine's lavapipe produces** by exactly one channel level across 80–96 % of
  pixels, comfortably inside tolerance. **Pre-existing** — identical before and
  after the light work — so those three were presumably blessed on a slightly
  different driver. `mesh_clusters.png` matches exactly.
- **`mesh.png` is written by two different tests in one run**, so a bless is
  last-writer-wins and the file is not a stable baseline. That is why the
  bit-identical check above compared captured output rather than re-blessing.

## What a scaled instance still costs the mesh path (2026-08-23)

`GpuInstance::transform`'s "must be rigid" claim is gone: both mesh shaders take
a normal through `normal_basis`, the cofactor matrix, so any affine transform
shades correctly, and the cone cull no longer drops clusters that face the
camera. What is left is one performance gap and one level-of-detail gap.

- **A non-similarity instance gets no cone cull at all.** The unsafe half is
  fixed — `cluster_survives` and `crcbl_render::cull::cluster_cull_verdict` both
  skip the cone test unless the transform preserves angles, so a scaled instance
  can no longer lose a cluster that faces the camera. What is left is
  performance: those instances are culled by the bounding sphere alone.

  Closing _that_ needs a bound on how far a cone opens under a linear map. Two
  were tried and rejected here — `tan θ' ≤ κ tan θ` (exact only when the axis
  lies along a singular direction, never shown in general) and
  `tan θ' ≤ κ sin θ / (cos θ − κ sin θ)` (provable, but degenerate for real
  cluster angles and not reducing to `θ' = θ` at `κ = 1`).

  **The right one is the tangent half-angle bound**, found 2026-08-23:

  ```text
  tan(θ'/2) ≤ κ · tan(θ/2),   κ = σ_max/σ_min
  ```

  It reduces to `θ' = θ` at `κ = 1` exactly, is linear in κ for small angles
  rather than degenerate, and it is the classical angular-distortion bound for
  an invertible linear map rather than something invented here. **Checked
  numerically before being written down**: 200 000 random (matrix, vector pair)
  trials with singular values spread over `e^±2.5` gave a maximum
  `tan(θ'/2) / (κ tan(θ/2))` of **0.9994**, so it holds and is tight rather than
  loose. A second run sampled a million normals inside random cones, carried
  them through the **cofactor** matrix — normals are covectors, and
  `κ(cofactor) = κ(B)` because the cofactor's singular values are
  `|det B| / σ_i` — and found **zero** violations of the widened cone, the worst
  case landing 0.0016 rad inside it.

  What is left is engineering, not mathematics:
  - **κ in the shader.** Only `σ_max` is cheap today (`max_stretch`).
    `σ_max³/|det B|` bounds κ from above and needs nothing new, but it is weak
    where it matters: a 2:1 scale has `κ = 2` and that estimate says `8/2 = 4`,
    which widens a 30° cone to 94° — past the 90° where a cone test can refuse
    anything at all. The exact κ from the eigenvalues of `BᵀB` (closed-form
    symmetric 3×3) keeps the same cone at 56°, which still culls. Measured over
    20 000 random bases with singular values spread over `e^±1.2`: the cheap
    estimate widens a 30° cone past 90° in **66.6%** of them, while the exact κ
    still refuses something in **57.8%**.
  - **The eigen-solve has to over-estimate, not just be accurate.** Smith's
    trigonometric closed form in `f32` came within `5.5e-3` relative on the
    eigenvalues and `2.7e-3` on κ over that same sweep — accurate, but a κ that
    lands _under_ the true one widens the cone too little and drops geometry
    that faces the camera, which is the defect this whole entry exists to have
    fixed. Whoever implements it inflates κ by a margin covering that error and
    says which measurement the margin came from.
  - **Where to compute it.** `cluster_survives` runs per (cluster, instance) and
    the basis is per instance, so the eigen-solve either repeats per cluster —
    tens of flops against traffic already being paid — or moves to `draw_gen`,
    which already runs once per visible instance and would have to carry the
    number across in a buffer.
  - **The axis must go through the cofactor**, not the bare 3×3 it uses now.
    `normal_basis` already exists in `mesh_cluster.slang`; the current spelling
    is correct only because the similarity gate makes the two agree up to scale.

  `crcbl_scene::gltf_render`'s `scale` skip should stop warning about missing
  geometry once that lands.

  **Coverage:** the fix is exercised by the oracle's own test and by the text
  test holding the shader's `SIMILARITY_TOLERANCE` to `crcbl-shaders`'. No GPU
  test drives a non-similarity instance through the amplification stage, because
  every scaled instance in the tree is an axis-aligned scale on axis-aligned
  normals, where the old rule was already right.

- **`select_level` now judges a scaled instance at the size it is drawn**, and
  the parenthetical this entry used to carry — that changing it "moves every
  level-of-detail golden" — was **wrong**: every DAG instance in the tree is at
  the identity, where `max_stretch` is exactly `1.0`, and all 26 render-e2e
  goldens matched with zero channels differing. What the fix left uncovered:
  - **The radius half is held by text equality alone.** Measured while
    red-checking: reverting `group.radius * stretch` to `group.radius` while
    leaving the error scaled leaves
    `a_scaled_instance_of_the_patch_selects_a_finer_level` **green**, and so it
    is at 400, 200, 120 and 80 units back as well — the dunes DAG has four
    levels, and the radius term never moves the projection far enough to cross a
    threshold at any distance where both guard rails hold. So what catches a
    dropped radius scaling is
    `the_two_shaders_bound_a_stretched_length_with_one_function`'s call-site
    assertion and `GroupCost::scaled`'s own test, not the device. A DAG with
    more levels, or a near camera where the sphere dominates the distance, would
    be what closes it.
  - **Only a uniform scale.** Every new test scales uniformly, where the bound
    is exact; the over-estimate branch on a shear is untested end to end.
  - The **mesh path** is covered now, not only the uniform cut: `crcbl-vk`'s
    `the_gpu_descends_a_scaled_instance_at_the_size_it_draws` reads the
    amplification stage's own cut for a 4x instance and holds it to
    `ClusterDag::cut` at `eye/4`, and asserts that answer differs from the cut
    at the mesh's own size — 28 clusters over levels 2-4 against 16 over 3-5,
    both mixed, at 400 units back under a 32-pixel budget swept for that
    property. Shown red by reverting the shader fix: the stage then chose 19
    clusters over levels 3-5.
  - **The device oracle leans on an f32 identity.** The scaled instance's
    expected level is `ClusterDag::uniform_level(eye / 4)`, which is the same
    judgement only in exact arithmetic; the stretch is a power of two so it held
    bit for bit on radv, but a threshold landing within an ulp could disagree on
    another adapter.
  - **WGSL is reasoned, not run.** `draw_gen.wgsl` carries `max_stretch` and
    naga accepts it, but nothing has executed it in a browser, and Slang emits
    the Gram product as `basis * transpose(basis)` under its transposed WGSL
    matrix storage.

**Coverage gap from the shading change itself.** The MSL and DXIL artifacts were
regenerated and are unexercised locally — the vk/RADV leg is what ran here (mesh
e2e 9/9, render e2e 26/26, both goldens unmoved). `--check` proves the artifacts
came from the pinned tools, not that Metal and D3D12 render them identically,
and the two backends are deferred, so nothing will prove it soon.

## One primitive shades black on Windows lavapipe, intermittently

**This is now the tree's only open intermittent failure**, and two things this
entry claimed are false as of 2026-08-20. Its sibling — an asteroids audio test
that dropped a voice's release block — was closed by `777abb1` on 2026-08-17 and
sat here claiming to be undiagnosed for three days; its hypothesis (a timing
assumption under load) was wrong, the real cause being two consumers of one
mixer. "Only under load" pointed at the wrong thing once already.

**Correction 1: it has not cost a CI run since 2026-08-14.** All five
occurrences fall in one ~8-hour burst — `e8d3dab` 16:19 through `bfc270c` 00:31
— and this entry's "it now costs multiple CI runs per push" has been false ever
since. Counted rather than felt: **79** completed CI runs on `main` between then
and 2026-08-18 with the test still on that job, and of the 14 that failed, none
was `vk e2e (lavapipe, windows)`. The one Windows-lavapipe failure in that
window was four _mesh golden_ tests on `32079964500`, which is a different
thing.

**Correction 2, and it is why the silence since is worth nothing.** `ba0c49f`
moved `depth_probe` into the agnostic `crates/crcbl/tests/forward_e2e/` on
2026-08-18, and **`run-forward-e2e.sh` has no Vulkan-on-Windows arm**: it runs
on `windows-latest` under **dx12/WARP**, on `ubuntu-latest` under vk, and on
`macos-latest` under Metal. The `vk e2e (lavapipe, windows)` job runs
`run-vk-e2e.sh` and nothing else, so the test name appears **zero** times in its
log. The burst had already stopped four days before the move, so the move did
not cause the quiet — but from 2026-08-18 onward this configuration cannot
report the failure at all, and any future "it has not recurred" is a closed
channel rather than evidence.

**DECIDED 2026-08-20 — `vk-e2e-windows` runs the forward suite again.** The
channel is reopened, so a recurrence is reportable rather than invisible.

What made it the safe suite to add: `forward_e2e` calls `crcbl_golden::compare`
**zero** times and names no `Tolerance` — its five mentions of "golden" are all
prose in doc comments — so the "references blessed against another Mesa build"
risk that job's header names does not reach it. It is 13 counted-property
checks, and they pass on lavapipe, measured on Linux lavapipe before the step
was written.

Two details worth keeping. The step names **no ICD**: the lavapipe install step
above it writes `CRCBL_VK_ICD`, `VK_DRIVER_FILES` and `VK_ICD_FILENAMES` into
`GITHUB_ENV` from the manifest it actually found inside the archive, so naming a
path would be a second copy of a discovered value — the opposite of the Linux
arm, where the distribution's path is known. And `shell: bash` is not new risk
on `windows-latest`: the dx12 job runs three of these harnesses that way, and
`crcbl_pin_vk_icd` already converts the manifest through `cygpath` under MSYS,
which `crates/crcbl-vk/tests/vulkan-icd.sh` records as a fight already had.

**It went green on its first run**, `32384457918`, 13 of 13 in 40 seconds on
`llvmpipe (LLVM 22.1.8) type=Cpu`. The channel really is open, checked the way
this file keeps telling people to check: the test's own name appears **twice**
in that job's log, where it appeared zero times before. One green run is not a
verdict on the flake — five occurrences in one evening against one clean run —
but it is the difference between a test that can fail and a test that is not
there.

`draw_gen_e2e`, `hal_seam_e2e`, `gltf_e2e` and the tiling suite, golden-free on
the same measurement, joined it on 2026-10-22, each as its own step. The
remaining three — `render_e2e`, `sprite_e2e`, `mesh_e2e` — **do** call
`crcbl_golden::compare`, and this job's header warns its Mesa build differs from
the one the references were blessed on. Those need the re-blessing question
answered first and are a different decision.

**What is still not known is why the burst happened.** Nothing about the cause
was learned — this only restores the configuration that can report it. If it
fires again, what follows is what would settle it, and the depth-attachment
readback is still the diagnostic nobody has built.

**Read any recurrence after 2026-09-22 against a changed driver setting.** From
that date the Windows job sets `GALLIVM_PERF: nopt`, so llvmpipe compiles
without LLVM's optimisation passes (the reason is the comment on that variable
in `.github/workflows/ci.yml`). The `depth_probe` test in the forward step runs
under that setting too. A burst, or a quiet spell, after that date says
something about unoptimised codegen, not about the configuration that showed the
five occurrences.

`depth_probe::reversed_z_puts_the_nearer_surface_in_front_and_standard_z_would_not`
fails on `vk e2e (lavapipe, windows)` with `[0, 0, 0, 255]` at the centre pixel,
while the same test passes on Linux lavapipe and radv.

**Five occurrences**: `e8d3dab`, `0b10832`, `e875e44`, `c22f7d5`, and `bfc270c`
**twice in a row** — the first time a re-run has not cleared it on the first
retry. A third attempt on that commit was green, and the change under it cannot
reach this test (`depth_probe` never constructs a `ForwardRenderer` and its only
mentions of the scene API are comments), so it is still the flake and not a
regression. But it now costs multiple CI runs per push, where it used to cost
one.

**The diagnostics have narrowed it to one primitive, and the arithmetic is
exact.** On both `bfc270c` attempts the frame-wide count read **9776 pixels
differ from the corner**. The far quad reaches 60 pixels from the centre and the
near one 34, so their footprints are 14400 and 4624 — and 14400 − 4624 is 9776
exactly. A correct frame measures 14400, confirmed locally by forcing the
assertion.

So the failing picture is the far quad drawn normally with a hole punched in it
exactly the near quad's size. **The near quad wins the depth test** — which is
why the blue does not show through — **and then shades to the clear colour.**
That is a shading failure on one primitive. It is not a lost submission, not a
mis-projection, not a readback race, and not an empty frame, which is what this
entry claimed for its first four occurrences.

What the earlier diagnostics ruled out, each from the job log alone:

- **No `0xa5` anywhere**, so the copy landed and the bytes are a real frame's.
- **`wait_idle: Ok`**, so the device was never lost.
- **`validation: enabled=true, 0 error(s), 0 warning(s)`** — and that silence is
  evidence rather than an absent channel, because the same log carries a VUID
  from `validation_gate`'s deliberate violation.

**What would settle it**, and none of it has been done: read the depth
attachment back to confirm the near quad wrote depth (it needs `TRANSFER_SRC` on
the shared `scene_depth` descriptor, which is a production change for a test's
benefit — see the assertion's own note); or dump the near quad's fragment
inputs; or bisect lavapipe's version on that runner. The Linux legs have never
reproduced it, so this is a Windows-lavapipe-only investigation.

The rest of this entry records how the diagnosis got here, and stands:

- every readback destination is filled with `harness::POISON` before it is
  polled, so a copy that never landed reads back as `0xa5` instead of as the
  zeroes a legitimately black frame also produces. `depth_probe::render_probe`
  asserts on that case by name, ahead of the colour assertions — `POISON` is
  above the threshold the first of those uses, so left to them it would have
  been diagnosed as a projection failure.
- `Headless` has a `Drop` that fires only when the thread is panicking and
  prints what `finish` would have asserted on: `wait_idle`'s answer, naming
  `VK_ERROR_DEVICE_LOST` when that is what comes back, and the validation
  report's counts and summary. `finish` is the last line of a test, so before
  this the device's verdict and the layer's were discarded on exactly the runs
  that went red.
- `harness::instance` installs `crcbl_core::log::init_logging`, so the debug
  messenger's `log::error!`/`log::warn!` reach stderr when the layer emits them.

**Two claims in the previous version of this entry were wrong.** Both were ours
and neither survived checking:

- The Linux leg does **not** take "single-digit seconds". Read out of the two
  jobs' own logs, the same 95 tests take 142.05s on `vk e2e (lavapipe, windows)`
  against 32.35s on `vk e2e (lavapipe)` — 4.39x, not the order of magnitude the
  entry implied. The single-digit figure was the `run-render-e2e.sh` step, which
  is a different suite.
- "An empty frame is what a readback that outran the render looks like" is
  contradicted by those timings: the failing frames were not slow, and the two
  failing runs' totals bracket the green one. The theory is dropped rather than
  carried forward; it was never more than a shape.

**Not a regression from the cluster-radius fix**, and that is checkable rather
than assumed: `depth_probe` draws through `mesh.slang`'s vertex and fragment
stages with no amplification stage, so `mesh_cluster.slang`'s `cluster_survives`
is not compiled into the path at all. Every instance it draws is at identity, so
the radius scaling is `1.0` besides.

## The vk e2e suites report nothing the validation layer says

Fixed for `crcbl-vk`, still open everywhere else, and worth stating on its own
because it is a hole in a suite whose module doc opens with "Every test asserts
a clean validation report".

`crcbl_vk::debug::messenger_body` routes every message the layer emits into
`log::error!`/`log::warn!` as well as into the counting sink. Nothing in the vk
e2e test tree installed a `log::Log`, so the facade dropped all of it: the whole
66,836-line Windows job log contained no VUID text anywhere, **including from
`validation_gate::a_deliberate_violation_is_caught_by_the_layer`, whose entire
job is to provoke one**. "The layer was silent" was therefore never evidence —
the channel was closed. `harness::instance` now installs the engine's own
`crcbl_core::log` sink, and the counting sink was always independent of this, so
no assertion changes; what changes is that a message is readable at the moment
it is emitted rather than only as a count at teardown.

Still open, and not touched here:

- **Closed for `crcbl-dx12` and `crcbl-mtl`.** Both now call
  `crcbl_core::log::init_logging()` in their `instance::tests::open`, which is
  the single funnel every device test in each crate opens through — the one line
  `crcbl-vk`'s `harness::instance` carries. **The check named here was the wrong
  one and found nothing for that reason:** neither crate has an e2e tree under
  `tests/` at all (only a `run-*-e2e.sh`), because their device tests live in
  `#[cfg(test)] mod tests` inside `src/`. Grep a crate for `log::error!` to find
  whether it has a channel, then for `init_logging` to find whether anything is
  listening.

  **Unverified, and it cannot be verified here:** both funnels are on
  platform-gated code, so the evidence is a cross-target
  `cargo clippy --all-targets --all-features` on `aarch64-apple-darwin` and
  `x86_64-pc-windows-msvc` — which type-checks the call and says nothing about
  what reaches a job log. The observable is a D3D12 info-queue message or a
  Metal command-buffer failure appearing in the `dx12 e2e` / `mtl e2e` output;
  read one of those runs to close it.

  `crcbl-webgpu` is **not** in this hole: it emits no `log::error!` or
  `log::warn!` anywhere, so there is no channel to leave closed.

- **The messenger asks the layer for `ERROR` and `WARNING` only**
  (`debug::messenger_create_info`), so `INFO`/`VERBOSE` never arrive whatever
  `CRCBL_LOG` says. Deliberate — the comment there explains that `INFO` is where
  the loader narrates its manifest search — but it means `CRCBL_LOG=trace` buys
  nothing from the layer itself.

## Where the Windows vk e2e leg's time goes, and the one measurement nobody has taken

Where the 4.39x goes (GPU time at parity, the loader's debug output ruled out,
and the serial-execution cause that is fixed) is in docs/notes/ci.md under the
same heading.

**Measured 2026-09-22: synchronisation validation is not the cost, so it stays
on, per the 2026-09-06 decision.** The measurement ran locally rather than as
the one-off CI edit this entry planned. It used the same binaries the job
installs: `VkLayer_khronos_validation.dll` extracted from the LunarG SDK
1.4.357.0 installer, and `lavapipe-x64-26.1.5.zip`. The process tree was pinned
to four logical CPUs, with `-j 4` and `LP_NUM_THREADS=4`. The probe printed the
same reach as the Windows leg:
`sync-validation reach: record-time=yes one-submission=yes cross-submission=no`.
Readings from the `crcbl-vk` `vk_e2e` suite's summary line, 64 tests:

- `CRCBL_VK_SYNC_VALIDATION=1`: 39.1 s and 40.8 s, all passed.
- `CRCBL_VK_SYNC_VALIDATION=0`: 37.7 s and 37.6 s, all passed. Sync validation
  is 3–8% of the suite.
- `CRCBL_VK_VALIDATION=0` (diagnostic only; 61 tests fail at `finish` because no
  layer loaded): 30.9 s. The largest readback wait was 4.78 s, against 4.97 s
  with both layers on, so validation is not what the slow readbacks wait on.

The time on this leg goes to lavapipe compiling shaders in each test's first
submission. The Windows build has no shader cache, and the runner compiles about
5x slower than this workstation. The fixes are `GALLIVM_PERF: nopt` on the job
(its comment in `.github/workflows/ci.yml` carries the reasoning) and the split
persisted-effects test in `crates/crcbl/tests/forward_e2e/antialiasing.rs`. On
the first CI run with both (run 35691957865), the vk suite took 70 s against
about 142 s before, its worst readback waited 7.8 s of the 30 s deadline, and
each split arm took 20–22 s of the 240 s kill. **Not measured:** the same toggle
on the runner itself. The local share is an inference for it, not a CI reading.

## A recording that names a swapchain view is still not protected

`crcbl_vk::device`'s `retire_swapchain` deliberately does not go through the
deletion queue: a present is queue work no timeline semaphore signals, so it
drains pending acquires, idles the device, and destroys the swapchain's views,
images and sync objects on the spot. The hold `poll_retire` now honours for
command buffers that are recorded and not yet submitted therefore does not reach
them, because nothing about them is ever parked.

So a caller that acquires a frame, records against `AcquiredFrame::view`, and
then calls `reconfigure_swapchain` (a resize) or `destroy_swapchain` before
submitting is left holding a command buffer that names a destroyed
`VkImageView`; submitting it is the same
`VUID-vkQueueSubmit2-commandBuffer-03874` the deletion-queue bug produced.

**Reasoned from the code, not reproduced, and not fixed.** No test records
against an acquired view without submitting, and `crcbl-render`'s frame loop
acquires, records and submits within one frame, so it is not known to be
reachable in practice. A fix would mean `retire_swapchain` consulting the same
recorded-but-unsubmitted set `poll_retire` builds — and then deciding what to do
when one is found, since it cannot park what it is destroying: either wait, or
refuse, or invalidate the recording loudly. That decision is the reason this is
an entry rather than a change.

**DECIDED 2026-09-06 — refuse.** `retire_swapchain` consults the same
recorded-but-unsubmitted set `poll_retire` builds, and returns an error naming
the command buffer rather than waiting on it or invalidating the recording
silently. Precedent: wgpu errors when a surface texture is used after the
surface is reconfigured — the loud failure is the one a caller can act on. Work:
thread the set into `retire_swapchain`, add the named error, and write the test
that acquires, records against `AcquiredFrame::view` and reconfigures without
submitting.

## What screen-space AO left owed

`docs/notes/rendering.md` holds the decisions and the reasons, under _What the
deleted 46-ambient-occlusion plan left behind_. What the first slice deferred or
turned up:

- **The overdraw win is taken, and what is still owed on it is CI.** The colour
  pass loads the prepass's depth read-only and tests `GreaterOrEqual`
  (`MeshModules::color_depth_stencil`), which measured the `forward` pass -0.399
  ms (-15.6%) on the range map and -0.240 ms (-8.7%) on practice, over eight
  order-alternating A-B rounds each. It rests on `SV_Position.z` invariance
  between `depthVertexMain` and `vertexMain`, which nothing decorates for. What
  was checked here: every scene in `render_e2e` reports identical pixel
  statistics before and after, on **both** the `MeshShader` and `IndirectCount`
  paths, on NVIDIA's Vulkan driver. What was **not** checked: the other three
  rasterisers, because this machine has none of them, and the goldens themselves
  — they are blessed on a different GPU and fail 15 of 32 here either way, so
  the before/after equality is the oracle and the suite's own verdict is not. A
  rasteriser that places the colour pass's fragment a hair farther than the
  prepass did shows up as **holes**, not as an error.
- **Per-tap ALU is not what these passes cost.** Dropping the eight structurally
  zero terms out of the `mul(camera.inv_proj, ...)` every screen-space tap ran —
  the `unproject` / `unproject_z` helpers shared across `ssao`, `ssao_blur`,
  `ssr`, `ssr_blur` and `contact_shadows` — measured `ssao` -0.047 ms (-1.2%)
  and the frame total -0.051 ms (-0.6%) over ten interleaved A-B rounds, after
  faster in all ten. Real but tiny, and output bit-identical. The reading is
  that `ssao` is bound by depth-fetch latency: any further work on it should cut
  **taps**, not instructions. Two things were left on the table deliberately —
  the one-off `mul(camera.inv_proj, float4(0, 0, 1, 1))` in `ssr.slang` and
  `contact_shadows.slang` (once per invocation, not per tap, and not in the
  drift guard's shared list), and the per-pass deltas for `ssr` (+0.024 ms),
  which are not separable from drift: `forward`, which has no code change at
  all, moved -0.022 ms in the same runs, so the per-pass noise floor here is
  about +/-0.02 ms.
- **`r_ssao_radius` defaults to 0.5 and was tuned against `Scene::Ao` alone.**
  It has not been retuned; it has been **measured** against a real room — see
  "The AO constants against lantern's room", which finds it sane at room scale.
  The kernel this bullet used to pair it with is gone: GTAO marches to the
  radius rather than sampling a table inside it, so the radius is now the only
  AO tuning constant outside the blur.
- **`AO_RATIO` sits far nearer 1 than a shadow-like 1.5**, and that is not
  slackness: bands are read after the sRGB encode and AO scales ambient alone,
  so a wall closing half a hemisphere cannot approach halving a pixel. The
  constant and the margin it was swept against live on `AO_RATIO` in
  `crates/crcbl/tests/render_e2e.rs`; both have moved as the pass changed, so
  this entry points at them rather than restating digits that go stale here.
- **`prepass_stats` is a wrapping counter nobody clears.** Documented in code
  and harmless, but a smell.
- **Metal and D3D12 compiled the depth `Load` and never ran it.** SPIR-V and
  WGSL both executed — `OpTypeImage Depth = 1` on radv and lavapipe,
  `texture_depth_2d` on wgpu — so the `DepthTexture2D` vs `Texture2D<float>`
  trap this engine hit once before did not recur, on the two targets that can
  say so.
- **Five goldens were re-blessed and one deliberately was not.** `cube`,
  `lights`, `dunes`, `spot_shadow` and `point_shadow` moved; `ui`, `sprite` and
  **`spot`** did not. `spot` staying bit-identical is the evidence the term is
  contact AO rather than a global scale — it is the one 3D scene with nothing
  near anything else. The depth-weighted blur moved the same five plus `ao`
  itself and left the same three byte-identical, `spot` included, which is that
  evidence a second time.

### What the depth-weighted blur left owed

`ssao_blur.slang` now weights its 4×4 kernel by view-space depth. What that
slice deferred or turned up:

- **The determinism margin is weaker at a silhouette, and nothing has measured
  the new one.** The box divided an isolated driver disagreement by sixteen
  everywhere; the weighted kernel divides by sixteen on a flat surface and by as
  little as one where every neighbour is rejected. The header says so, and the
  frames drawn on radv, lavapipe and wgpu still agree to one channel level — but
  that is three rasterisers agreeing, not a bound. What would settle it is the
  CI matrix's Metal and D3D12 legs.
- **A depth-only weight cannot separate two surfaces that meet.** `Scene::Ao`'s
  floor still brightens by a level or two in the row where it meets a wall — the
  wall and the floor have the _same_ view-space depth at that crease and differ
  only in gradient, so every tap keeps nearly full weight. Fixing it means a
  normal term in the weight, which means either reconstructing the normal a
  second time in the blur or the normal attachment the AO section refuses. Not
  done, and not obviously worth it: it is a two-level artifact on one row.
- **`DEPTH_TOLERANCE_RADII` is 2.0 and has been tuned against nothing.** It puts
  half weight at exactly one `SSAO_RADIUS` and zero at two, which is derived
  rather than fitted. `apps/lantern`'s room is the first scene with two surfaces
  a metre apart in view depth inside one kernel footprint, and it shows no halo
  at 2.0 — see "The AO constants against lantern's room", including why that is
  an upper bound rather than a tuning result.
- **The halo check lives in `Scene::Cube`, not `Scene::Ao`.**
  `the_clear_does_not_brighten_the_silhouette_in_front_of_it` reads the plain
  pyramid's underside, because the AO scene's camera looks into a closed trough
  and its frame contains no far plane at all — nothing there can show a halo.
  The AO scene is still the one that says occlusion happens; it cannot say
  anything about this kernel. If `Scene::Ao` ever grows a silhouette against the
  clear, the check belongs there instead.
- **The check depends on where a pyramid's base lands in the frame.**
  `PYRAMID_UNDERSIDE_RIM_AT` and its neighbour are pixel coordinates on a
  six-row-tall surface; a change to that camera or that mesh moves them, and the
  failure would read as a halo rather than as a moved band. The anti-vacuity
  floor beside it catches the worst version — both bands landing on the clear —
  and nothing catches the band sliding onto the teal side face.

## What punctual-light shadows left owed

The atlas is a quadtree over `shadow::ATLAS_COLUMNS` × `shadow::ATLAS_ROWS` root
cells of `shadow::TILE` texels — `shadow::AtlasAllocator` decides where a map
lands and `Assignment::level` how large it is — `shadow::Selection` decides who
gets tiles, `shadow::spot_matrix` and `shadow::point_matrix` build reversed-Z
perspective projections, and `mesh.slang`'s `punctual_visibility` samples them,
at the tile and map width `spot_map_world` and `point_map_world` give it,
through the same `tile_pcf` disc the cascades use. Decisions taken, so they are
not re-argued:

- **Two budgets, because they buy different things.** `LIGHT_TILES` is atlas
  space — two point cubes and two spots' worth — and `LIGHT_SLOTS` is cull
  space, four of them, because a slot costs a `DrawGen`. A `DrawGen` is ~5.0 MiB
  measured on the spot scene, 3.7 MiB of it per-instance LOD hysteresis state
  that is device-local and permanent. The atlas is **36 MiB either way**: the
  2026-08-26 re-tiling traded tile side for tile count so `atlas_extent` did not
  move, and it is `SHADOW_CULLS` that grew — six generators where there were
  four, allocated whether a scene has a shadowed light or not. That is
  deliberate: building a `DrawGen` inside `begin_frame` means a frame that
  cannot allocate is a frame that cannot draw. **Raising either budget is the
  memory conversation, not the atlas one** — and after the re-tiling it is
  `LIGHT_SLOTS`, not the atlas, that costs.
- **The reachable states are two point lights and two spots, or four spots**,
  and nothing in between. `SHADOW_POINT_FACES` tiles is the minimum a point
  light needs and `LIGHT_TILES` holds two such runs with two tiles over, so both
  kinds fit together; a _third_ point light is what does not. A frame with more
  shadow-worthy lights than fit ranks them by projected influence and hands out
  runs first-fit, and a point light that cannot fit a consecutive run is
  **skipped without taking the budget down with it** —
  `a_point_light_that_cannot_fit_leaves_the_lights_around_it_alone` is the
  assertion.
- **A cone at or past `MAX_SPOT_HALF_ANGLE` (80°) is refused a tile** rather
  than given a map narrower than the cone. `tan` runs to infinity at 90° and the
  matrix stops being one. Such a light lights without occluding, which is the
  same honest degradation as running out of tiles.
- **A punctual light biases in world units before projecting**, denominated in
  tile texels at the receiver, where the cascades bias in shadow-clip depth. A
  perspective map's depth precision piles up at the near plane under reversed-Z,
  so the cascades' constants do not transfer. The shipped pair
  (`PUNCTUAL_DEPTH_BIAS_TEXELS` 2.0, `PUNCTUAL_NORMAL_OFFSET_TEXELS` 4.0) is
  double the smallest that made the two geometry paths agree on lavapipe. **A
  point light's 90° face reuses them unchanged**, and that is not laziness: the
  constant counts texels and the world footprint of a texel is computed per
  receiver, so the same count means the same thing at any cone angle. Verified,
  not assumed — the two geometry paths draw `Scene::PointShadow`
  byte-identically.
- **No texel snap on a spot's or a face's matrix, and none is owed.** The
  cascades snap because their box follows the camera; a punctual light's matrix
  is a pure function of the light, so a still light already produces a
  byte-identical matrix. `a_still_spot_produces_the_same_matrix` asserts it.
- **Face order is the cube-map convention**, `+X -X +Y -Y +Z -Z`, in
  `shadow::face_axis` and `mesh.slang`'s `point_face`. The test that pins it
  writes the six directions out **literally** rather than deriving them from
  `face_axis` — the derived version passed cleanly with faces 4 and 5 swapped,
  which is exactly the check-that-cannot-fail this project keeps finding.

What is left:

- **The cube's face seams are unpadded, and the plan's mitigation is not
  built.** `tile_pcf` clamps taps half a texel inside the tile, so a receiver
  within one texel of a face boundary re-samples its own edge texel instead of
  the neighbour's: the shadow edge is **under-filtered** along the twelve cube
  edges rather than wrong. One texel at distance `d` covers `2d/SHADOW_TILE`
  world units, so at a metre from the light that is under three millimetres —
  and the 2026-08-26 re-tiling made it a third wider. Topic 45's first decision
  names a border of padding per tile as the fix (`docs/notes/rendering.md` under
  _What the deleted 45-shadows plan left behind_); build it if a seam ever
  shows.
- **`Scene::Lights` changed shape without changing pixels.** Its three point
  lights are shadow-eligible, so the two most influential take runs and the
  frame records two more cull triples than the unshadowed scenes. `lights.png`
  is byte-identical through both the 2026-08-23 and 2026-08-26 budget changes
  and `every_scene_records_the_passes_it_names…` expects the extra triples —
  worth knowing before reading that scene as unshadowed.

## Decision needed: `taiki-e/install-action` is a single point of failure on step after step

**DECIDED 2026-08-30 — replace the action with `cargo install --locked` behind
the cargo cache**, one tool at a time as each job is touched. Filed as work; not
done yet. All three hit on 2026-08-12 within an hour, on commits that could not
have caused any of them, and **every one left its real step skipped**. None is a
defect in the tree; each cost a red build and a re-run.

- **`decoder fuzz (libFuzzer)`** — `taiki-e/install-action` could not download a
  prebuilt `cargo-fuzz 0.13.1` from either GitHub releases or QuickInstall, fell
  back to building it from source, and **that build cannot succeed on current
  Rust**: it pulls `proc-macro-error 1.0.4`, which fails with "attributes
  starting with `rustc` are reserved for use by the `rustc` compiler". So the
  fallback is not a slow path, it is a broken one, and every download flake is a
  hard failure. Pinning a `cargo-fuzz` whose source still builds, or caching the
  binary, would make this self-healing. **Every meaningful step was skipped** —
  the fuzzer did not run at all.
- **`vk e2e (lavapipe, windows)`** — `Install the pinned lavapipe` failed and
  the suite was skipped.
- **`shaders (committed artifacts match their sources)`** —
  `Install the pinned dxc` failed with curl exit 56 (failure receiving network
  data) and the comparison was skipped. Nothing wrong with the artifacts;
  verified locally with the pinned compilers before re-running, and the re-run
  passed.

**It happened a fourth time within the hour** — `vk e2e (lavapipe, windows)`
again, `Run taiki-e/install-action@v2: failure`, every subsequent step skipped.
Three of the four were that action.

**`.github/workflows/ci.yml` uses it on step after step**, and each use is a
step that can fail the whole job while testing nothing. The action already has
an internal fallback chain (GitHub releases → QuickInstall → binstall →
`cargo install`), and today every link failed for network reasons, so the fix is
not "add another fallback" — it is to survive a transient outage or to stop
downloading per run. The options, none of which I took because each is a real
trade-off:

1. **A step-level retry.** GitHub Actions cannot retry a `uses:` step natively,
   so this means a third-party action such as `nick-fields/retry` — **a new
   dependency, and therefore the user's call**. Cheapest to write, and it does
   address the observed failure, which is transient rather than persistent.
2. **Cache the installed binaries** with `actions/cache` keyed on tool and
   version. They are already pinned, so the key is stable and a warm cache never
   touches the network. The first run per key still downloads, so it narrows the
   window rather than closing it.
3. **Replace the action with `run:` steps that retry.** No new dependency, but
   it discards the action's own fallback chain and means rewriting 17 sites —
   the most work and the most to get wrong.

**Recommendation: 2, then 1 if it still bites.** Caching removes most of the
exposure without adding a dependency, and the pinning that makes CI reproducible
is exactly what makes the cache key sound.

**Built 2026-09-25: option 2.** `.github/actions/cargo-tool` restores the pinned
binary from `actions/cache` keyed on `tool@version` and the platform, and runs
`taiki-e/install-action` only on a miss; all 17 install sites use it. Chosen
over option 1, whose third-party retry action is a new dependency and so the
owner's. Not yet seen on a cold and then a warm run, which is the check that it
restores.

**The shape worth naming**, because it recurs: a failed install leaves the real
check **skipped**, and a skipped check is not a passed one. The Pages deploy did
the same thing earlier in the session — the build failed and the deploy was
_skipped_, which reads as a green-looking push with nothing shipped. When
reading a red run, check whether the meaningful step ran at all before
diagnosing the code.

## Profiling and benchmarking: decisions taken 2026-08-13, before any code

The decisions themselves — Chrome Trace Event JSON over Tracy, always-compiled
spans gated by an atomic, p50/p95/p99/max over means, CI publishing rather than
gating, an environment block per benchmark, the frames-latent GPU report, and
the `crcbl_core::trace` calls that followed — are in docs/notes/tooling.md under
the same heading. What they leave owed:

- **The JSON trace emitter is unwritten.** `crcbl_core::trace::Snapshot` has
  `report()`, a human summary, and no Chrome Trace Event emitter. Text, no
  dependency, and `crcbl-cli` already has JSON machinery.
- **`crcbl bench` has no `--compare <baseline>` and no `--trace <path>`.**
  `crates/crcbl-cli/src/bench/` has its `jobs`, `phys` and `ecs` scenarios,
  warm-up, p50/p95/p99/max, `MIN_PERCENTILE_SAMPLES`, `--json` and a mandatory
  environment block; that module's own header records those two as the rows it
  did not start. Until they land, two runs are compared by a person reading two
  blocks of output.
- **Also absent:** no memory or pool-occupancy accounting, no `crcbl-jobs`
  instrumentation, and counters scattered across `SceneStats`, `visible_count`
  and each sample's own rows rather than one place.

What is left:

- **`apps/bare` drives `GpuContext` with its own loop and never drains**, so
  with the trace on its `present-wait` spans fill the per-thread buffer and are
  then refused and counted. Bounded and reported, never a leak — but a trace of
  a bare-loop run is one buffer's worth and then a `dropped` count. It also
  never calls `init_from_env`, so the gate has to be set by hand there.
- **`CRCBL_TRACE` is silent on a malformed value**, matching `CRCBL_LOG`'s
  precedent exactly. A typo therefore leaves the panel with no budget row and no
  explanation. Diverging from `log` to warn is a one-line change and was not
  taken.
- **`trace::ThreadTrack::new` is public with only test callers today.** It is
  `get`'s inverse and the thing an out-of-crate consumer needs to build a
  `Snapshot`, which `crcbl::perf`'s tests are the first of — but it is the shape
  that turns into dead public API if nothing else ever wants it.
- **Nothing is instrumented outside the loop.** No spans in `crcbl-ecs`,
  `crcbl-phys` or `crcbl-jobs`, and none of the panel's other rows: the pass
  list, the CPU breakdown, memory, jobs, the freeze toggle.
- **The culling-stats ring reads the camera's cull only.** Each shadow `DrawGen`
  has a stats buffer and none is read: a cascade's survivors answer a different
  question about a different frustum, and summing them would produce a number
  larger than the instance count. If a shadow cull's cost ever needs measuring
  it wants a row of its own, not a place in this sum.
- **The ring's request happens at the next `begin_frame`, not where the copy is
  scheduled** — a copy is recorded, not submitted, so the readback cannot be
  requested until the frame that contains it has gone. That puts a contract on
  callers: submit the graph you executed before starting the next frame. It is
  documented on `CullStatsRing::begin_frame` and **cannot be enforced from
  inside the ring**; a caller that breaks it gets stats attributed to the wrong
  frame.
- **`triangles drawn` is still `indirect` on the forward path.** The ring gives
  instances and clusters; triangles would need instances-drawn multiplied by
  per-mesh index counts, and the nominal-per-cluster shortcut is the
  authoritative-looking lie this slice refused.
- **The cluster survivor word is written by the amplification stage**, so it is
  `unknown` on both indirect tails and on `MESH_SHADER` without `TASK_SHADER` —
  a claim now rather than a blank, but still a counter that exists on one of the
  four ways the engine draws.
- **`Scene::Cube` culls nothing**, so the cross-backend readback test can only
  assert `drawn == submitted`; the actually-culled claim is vk-only. A scene
  with something off-screen would let the other backends assert it too.
- **Metal and D3D12 have never run the readback.** Cross-target type-checks
  only, as ever.
- **The whole counters section lags the frame by one, uniformly.** The panel is
  gathered in `draw_debug_overlay`, which runs before `GameGpu::frame` records
  anything. Stated in the module docs and asserted by
  `the_counters_row_moves_with_the_frame_and_trails_it_by_one`; `apps/horde`'s
  `scene_stats` already had the same lag.
- **`SceneStats::batches` re-runs the batching that
  `SpriteRenderer::begin_frame` runs a moment later.** Sourcing it from
  `SpriteRenderer::counters()` instead would need `Gpu` to fill it after
  `begin_frame`, which breaks horde's two device-free batching tests. A horde
  change rather than a counters one, and not taken.
- **Enabling the trace in a browser build panics on the first span.**
  `std::time::Instant::now` compiles on `wasm32-unknown-unknown` and panics at
  runtime — `std`'s unsupported-platform stub. Left loud rather than papered
  over with a zero clock, and the gate starts off so a browser build that never
  enables it never reads the clock. A real browser clock is `performance.now()`
  through a dependency `crcbl-core` does not have, which is **a decision for the
  user** when the browser wants a trace. `trace::init_from_env` returns `false`
  on `wasm32` before touching the environment, so the only thing that can turn
  the gate on cannot do so in a browser build; `set_enabled` deliberately still
  can, and reversing that is the user's call. **Left to the owner on
  2026-09-25**: both halves wait on a new dependency for a browser clock, and
  taking one is the owner's; until then the zero clock and `set_enabled` stay as
  they are.
- **`crcbl-jobs` has not gained the `crcbl-core` edge.** Correct today: CI runs
  `cargo machete`, which fails on an unused dependency, so the edge arrives with
  the first span opened in a worker.
- **The compile-time kill switch was built and then deleted.** It was a Cargo
  feature, and CI's only two workspace test runs both pass `--all-features`, so
  it would have been _on_ in CI and every test would have asserted the
  compiled-out arm — green on code CI never ran. When it earns its place it is
  `--cfg crcbl_trace_off` with a `build.rs`, not a feature;
  `docs/notes/tooling.md` records the argument. Nothing ships from this repo
  yet, so it has no caller either way.

## DEFERRED — P6A, the native wasm module host (2026-08-30)

**The user's call:** wasm game modules on the desktop/native client are deferred
— "we can work on that later". No runtime is taken (`wasmtime`, `wasmi` or
otherwise), topic 16's static binding (`crcbl_ecs::game_module::GameModule`)
remains the game API every sample uses, and the browser build is unaffected (it
never needed a runtime — the browser is one). The section below stays as the
record of what the decision will be about when it is reopened; nothing in the
render roadmap depends on it.

`docs/plan/16-wasm-modules.md` settles the design question and not the
procurement one: the host is **`wasmtime` behind a `WasmHost` seam**, openly a
pragmatic exception to the from-scratch rule (a correct JIT is a multi-year
project and not this project's learning goal), configured with NaN
canonicalisation on, fuel or epoch limits, and no WASI. The browser needs none
of it — there the browser _is_ the runtime, and modules instantiate through the
same import surface — so a wasm build never carries the crate.

**Left to the owner on 2026-09-25** — a new runtime dependency (`wasmtime` or
`wasmi`) is the owner's to take, so P6A stays blocked on that answer. **What is
not decided is whether to take the dependency.** There is no `wasmtime` in
`Cargo.lock` and adding one is the user's call, so P6A (breakout-as-`.wasm`,
exit criterion "state hash == static build, native + browser") is blocked on an
answer rather than on effort. It is the next unticked roadmap phase after P6
that is not Metal, dx12 or a second lighting implementation.

The options, and what each costs:

- **Take `wasmtime`.** The plan's own choice. Heavyweight — it pulls Cranelift
  and a large transitive graph — but it is the runtime everyone else in this
  ecosystem uses, and the seam is ours, so a replacement later is a swap rather
  than a rewrite.
- **Take a small interpreter instead** (`wasmi` is the usual one). Far lighter
  and pure Rust; slower by roughly the margin an interpreter is slower than a
  JIT, which matters because the exit criterion is a **perf** comparison against
  the static build as well as a state hash. Still a new dependency, so it needs
  the same answer.
- **Write the interpreter.** The plan says explicitly this is a post-MVP
  learning exercise, not a prerequisite, and doing it now buys a phase's delay
  for something the seam was designed to make replaceable.
- **Defer P6A** and take P8, P9 or S4's viewer next. Nothing else in the roadmap
  depends on the module host; it is a capability, not a foundation.

Not measured, and it would inform the first two: what `wasmtime` actually adds
to build time and binary size in this workspace. Nobody has tried it, because
trying it is the thing that needs approval.

## Sidecar meta RON: three items want it, and nothing writes one yet

**DONE, the dependency half — `ron` was approved 2026-08-30 and added
2026-09-06** by foundation (b), the render stack as RON, which was the fourth
wanter and the first to land. `ron` is in `[workspace.dependencies]`,
`crcbl_render::stack` reads and writes it, and `apps/lantern/assets/camera.ron`
is the tree's first `.ron` file. The stage 6 asset rules
(`docs/notes/tooling.md`) and topic 25 both assume a `crate.glb.meta.ron`
sidecar, and **nothing writes one yet** — what the sidecar needs now is its own
serde schema, not a reader. Beside the plan's RON-for-entity-data rule there is
still `crcbl-shell`'s `application/x-crcbl+ron` clipboard mime, which names the
format and moves opaque bytes without parsing them.

Three things now want that one file, and they should land together rather than
as competing conventions: the `AssetId` GUID this backlog already owes,
per-asset LOD overrides, and whatever the importer's report should persist.

**But the LOD half needs a decision first, not just a reader.** The chain era's
"per-asset ratio override" no longer describes anything: the DAG halves
structurally — each group simplified to about half its triangles and re-split —
so a ratio is not a parameter of `build_cluster_dag`. Reinstating one is a
change to the generator's signature, as `docs/notes/rendering.md` records under
_What the deleted 25-lod plan left behind_.

**Decided 2026-09-25: a per-asset override scales the runtime selection error,
not the generator.** The DAG halves by structure, so the knob an author needs —
keep this asset finer, or let it coarsen sooner — is a multiplier on the error
threshold the cut is chosen against, which leaves `build_cluster_dag`'s
signature alone. It lands in the same `.meta` file as the `AssetId` GUID.

Also recorded from the hand-authored import slice:

- **`MSFT_lod` on materials is deliberately not read** — it declares a material
  chain for a mesh that keeps its geometry, and nothing here shades at two
  levels.
- **Multi-primitive meshes resolve but are untested**: one DAG per primitive
  with the chain depth taken as the shallowest, and no fixture exercises more
  than one primitive.
- **Nothing on the GPU path consumes `resolve_lod`.** `crcbl lod stats` calls it
  through `crcbl-cli`'s `lod_cmd`, so it is exercised — but the geometry it
  resolves never reaches a GPU pool, and wiring it to `crcbl-render` is the
  slice that would make hand LODs visible.

## What the camera-stack slice left (2026-09-06)

Foundation (b) — `crcbl_render::stack`, `apps/lantern/assets/camera.ron`,
`ForwardRenderer::set_camera_stack` — landed with these gaps, deliberately.

**A pass carries no parameters.** The camera stack was specified as "which
passes, parameters"; only the first half is built, and the rule for the second
is in `docs/notes/rendering.md` (_What the deleted 48-post-processing plan left
behind_): a pass parameter is a field on that pass's type. Every pass type in
`crcbl_render::stack` but `AntialiasingPass` is field-less, and each one's doc
says what it would carry. What is missing is a serialized form for the types the
renderer's own setters already take, which is a decision per type rather than
plumbing:

- `ShadowsPass` — the atlas budget, and `shadow::Cadence`
  (`ForwardRenderer::set_shadow_cadence`).
- `BloomPass` — the composite's scalar. There is no setter for it at all today:
  `crcbl_render::bloom` writes `crcbl_shaders::bloom::DEFAULT_STRENGTH` into the
  composite step's parameter block, and nothing can name another value.
- `VolumetricFogPass` — **not** `Fog`. `Fog` is a scene property that the
  analytic path in `mesh.slang` composites whether or not this pass runs, so it
  belongs to the view and not to this pass; what this pass would carry is the
  froxel sample count, which has no setter.
- `AutoExposurePass` — `ExposureAdaptation`
  (`ForwardRenderer::set_exposure_adaptation`), whose rates are per-second.
- `AmbientOcclusionPass`, `ReflectionsPass`, `ContactShadowsPass` — no per-pass
  parameter is exposed by `ForwardRenderer` at all, so there is nothing yet for
  a file to say about them beyond present or absent.

The first field with a design is the colour-grading LUT's path on the tonemap
stage ([colour grading](backlog/rendering-colour-grading-and-lens.md)), which is
where the serialized shape gets decided; depth of field and lens artefacts wait
on it.

**The camera layer's two bits are one field on purpose.** `RenderEffects` has
both `ANTIALIASING` and `CMAA2`, and `CameraStack` has one `antialiasing` field
naming an `Antialiasing` tier rather than a field per bit. The antialiasing
ladder collapsed the two into one because the resolve slot holds one filter
(`docs/notes/rendering.md`, _What the deleted 49-antialiasing plan left
behind_), and two fields would let a file ask for both — the state
`EffectRequest::resolve` clears before it fills the slot. A reader reaching for
`smaa:` gets a `deny_unknown_fields` refusal naming the real fields, which is
where they find out.

**Most views still write `EffectRequest.camera` as a literal, not from a file.**
Only `apps/lantern` (through `apps/lantern/assets/camera.ron`) and
`crcbl::screenshot`'s `Scene::Bloom` (through `BLOOM_STACK_RON`, a string
literal in the same file) compose the layer from RON. These still pass a
`RenderEffects` value directly, and each is a fixture or a sample view rather
than a gap in the mechanism:

- `apps/lantern/src/room.rs` — `MONITOR_STACK`, the render-to-texture view. A
  constant on purpose: what it says is a property of a monitor camera rather
  than something a run tunes. It is the obvious second file if a demo ever wants
  to tune one.
- `apps/shard/src/gpu.rs` — `RenderEffects::DEFAULT_STACK`, written at open.
- `crates/crcbl/src/screenshot.rs` — every fixture scene but the bloom one:
  `Scene::Aa` (through `aa_forward`), `Scene::Atmosphere`,
  `Scene::AtmosphereMirror`, `Scene::Ssr` and the light-leak fixtures.
- `apps/alcove/src/menu.rs`, `apps/lantern/src/menu.rs`,
  `apps/sundial/src/menu.rs` and `crates/crcbl/tests/seam_from_outside.rs` —
  test fixtures rather than views the engine draws, each standing in for "a view
  whose stack drops the reflections".

**Not measured:** what parsing the file costs at open. It is one small document
read once, and nothing in the slice timed it.

**Not covered by a test that can fail here:** `to_ron`'s newline is pinned to
`\n` so a Windows host writes the same bytes as a Linux one, and the assertion
that no `\r` appears cannot go red on Linux — the ron default it guards against
is `\r\n` on Windows only. CI's Windows leg runs the assertion; a local run
proves nothing about it.

## The host-visible-write rule has now cost two devices, and the seam could enforce it

Both halves shipped — `NullDevice` refuses a `read_only: false` entry naming a
mappable buffer, and `ImageDesc::memory` is deleted. The account of what that
took is in docs/notes/backends.md under the same heading. What is left:

**What blocks writing it from outside `crcbl-hal`:** the null backend does not
record bind-group _contents_. `Detail::BindGroup` keeps the layout handle and an
update-after-bind flag, and `Recorder` exposes no accessor for a group's entries
or for a buffer's `MemoryLocation`. So a general "no shader-written binding
names a host-visible buffer" assertion cannot be written by a consumer today.

The narrow version that _can_ be, and now is:
`nothing_the_draw_generation_lets_a_shader_write_is_host_visible` in
`crcbl-render/tests/graph_compile.rs`, which builds a real `DrawGen` on the null
backend and checks each buffer it hands out. Its observable is exact rather than
a proxy — `NullDevice::create_buffer` materialises bytes only for a mappable
buffer, so non-empty `Recorder::buffer_bytes` **is** host visibility. It runs
with no ICD, so it covers the WARP leg from a Linux dev box.

**Also worth an entry:** each shadow cascade now costs its own start-up submit
and `wait_idle` — one per cascade plus the camera's — to zero its hysteresis
state. Correct and blocking, and coarser than it needs to be, on the same terms
`mesh_pool`'s timeline-less upload path already accepts.

## Topic 25's MVP is closed; what remains, and one coverage hole it found

Per-cluster selection runs on `MeshShader` and the uniform cut on both indirect
tails, so the dunes patch draws on every geometry path and the two agree. What
is left of topic 25:

- **Hand-authored levels are resolved but not drawn** — see _LOD: hand-authored
  levels resolve at import but the renderer cannot draw them_ below. Import and
  resolution are built (`crcbl_scene::lod_resolve::resolve_lod`, `LodOrigin`,
  `MeshLod`, `MSFT_lod` and `name_LOD1` in `gltf_import.rs`, reported by
  `crcbl lod stats`).
- **QEM auto-gen for arbitrary meshes has no asset pipeline behind it.** A DAG
  can be built for any mesh — `crcbl lod gen` over a glTF, and `apps/quarry`
  builds its face's DAG at run time through `Geometry::Dag` — but the only
  cooked artifact is the dunes patch, and nothing bakes an imported mesh's DAG
  into a shipped asset.
- The bake cache, HLOD, impostors and dithered crossfade (see _LOD: the far
  ranges and the bake cache_ below), the ~2 px floor, the quality-setting bias
  and the tooling rows.

The plan was deleted on 2026-09-24; its locked rules are in
`docs/notes/rendering.md` under _What the deleted 25-lod plan left behind_.

**The coverage hole worth knowing about:** `OffscreenSetup::OPTIONAL_FEATURES`
never asked for `TASK_SHADER`, so every `render_e2e` run on a mesh-capable
adapter had been drawing through the un-amplified `meshMain` while reporting
`GeometryPath::MeshShader`. The goldens were real frames of a real path — just
not the path the device advertised, and not the one carrying per-cluster
culling. Fixed here. The knock-on is worth remembering: **Vulkan enables
`meshShader` when `taskShader` is requested**, so a test that wants a lesser
path must subtract both flags, and subtracting one leaves both arms on the same
path with the self-comparison quietly passing.

Still open from earlier slices and unchanged by this one:

- **Settled: the cascades select from the camera's eye, not the light's.** What
  looked like light-as-eye was `camera.eye + light_direction * cascade_far` —
  the camera's own eye pushed along the sun's direction, stepping per cascade,
  so two cascades asked two different detail questions about one caster.
  Replaced by the camera's eye at the camera's pixels-per-unit with both budgets
  scaled, because the artifact is a shadow edge displaced by the group's error
  and that displacement is seen by the camera. The light is still the eye for
  the amplification stage's cone test, where a shadow map's viewer genuinely is
  the light.
- **Group radii compound faster than a model grows**, so levels 2–6 have little
  spatial discrimination; a tighter enclosing sphere is the lever, not a bigger
  model.
- **The DAG's top three levels report the same error**, so they are never
  separately selected by a budget.
- **`projected_error` has three implementations** — two compared for bit
  equality by the cooker, the third held to the rule by comparing the decision.
- **The cooked artifact is only ever generated on x86-64 Linux**; no CI leg
  regenerates it on macOS or Windows.

### LOD: hand-authored levels resolve at import but the renderer cannot draw them (2026-09-24)

`crcbl_scene::lod_resolve::resolve_lod` applies the locked precedence rule (a
hand level wins, a missing level is generated) and `crcbl lod stats` reports
each level's `LodOrigin`. `crcbl_render::scene::Geometry` is `Flat` or `Dag`,
though, and a hand-authored level is a whole-mesh level that must be **selected
per instance, even on the `MeshShader` path**, since an artist supplies no
crack-free cluster hierarchy. The renderer has no geometry form for that, and
nothing in the engine calls `resolve_lod` yet.

Finishing it means a per-instance level table in `Geometry` (or a third
variant): each level its own vertex and index range, with an error per level.
For a hand level that error has to be measured against LOD0 (the sampled
Hausdorff distance `simplify`'s property test already computes is one way),
since no quadric produced it. Selection then reuses the uniform cut's rule and
metric — `MeshLevels::select` in `crcbl_shaders::level_select`, with its
hysteresis — so a mixed chain's generated levels (uniform cuts through
`MeshLod::dags`) and hand levels select the same way. A mesh whose whole chain
is generated keeps the per-cluster descent. Verified by reading
`lod_resolve.rs`'s header and `Geometry`'s variants; the level-table shape is a
proposal.

### LOD: the ~2 px triangle floor (2026-09-24)

**Not built** (verified 2026-09-24: no floor constant in `draw_gen.slang`,
`mesh_cluster.slang`, `crcbl_shaders::cluster_select` or `crcbl_render::cull`).
Decided 2026-08-30: the descent never selects a level whose triangles fall below
about two pixels across on screen, whatever budget a caller asks for, because a
forward renderer shades a 2×2 quad for every triangle a pixel touches and the
forward rule refuses the visibility buffer that would fix it. The plan put the
floor as a constant beside the threshold in the host reference and the shader,
with a test that a cut at the floor draws no triangle smaller than it names.
Open design point: the DAG carries an error per group, not a triangle size, so
the floor needs a per-group (or per-cluster) minimum edge length or mean
triangle size stored beside the error, projected with the same pixels-per-unit
scale. Tessellation (`59-tessellation.md`) rests on the same floor.

### LOD: the quality-setting bias, stats rows, LOD panel and `lod preview` (2026-09-24)

Topic 25's P10 row, none of it built: a **global LOD bias as a quality setting**
(topic 14's settings UI; also the browser tier's lever, with web demos shipping
a default bias), which would scale both selection budgets as one positive
constant — the same shape as `SHADOW_LOD_BIAS`, so monotonicity holds;
**per-level instance and triangle counts** in the render stats panel; a
**per-asset LOD panel**, viewer first (it is the asset inspection tool), then
the editor, with a level preview to step through, threshold overrides and a
regenerate button; and **`crcbl lod preview`**, offscreen renders per level for
golden frames (parsed and explicitly refused in
`crates/crcbl-cli/src/lod_cmd.rs`; its prerequisite is under _What `crcbl lod`
left owed_). `ForwardRenderer` exposes the budgets and `lod_hold_ratio`, but no
settings key drives them. Verified from the CLI source and by grepping
`crcbl-store` and `crcbl-render` for a bias setting. **The bias is graphics-only
by construction**: it never reaches a collider or the tick hash.

### LOD: the far ranges and the bake cache (2026-09-24)

Designed, scheduled later, none built:

- **A bake cache keyed by content hash.** Generation is deterministic (same
  input, identical output, with a strict total order on collapse candidates), so
  one bake step, one content hash, one cache entry per mesh; it waits on the
  asset pipeline that would replace `cook-clusters`.
- **HLOD** (wave 2): per-sector merged proxy meshes, a bake step taking the
  union of a sector's static content, aggressively decimated. It is the mid-far
  tier between per-instance LOD and sector streaming, drawn when a sector is
  loaded but distant, selected by the same metric at sector granularity.
- **Impostors**: octahedral billboards for the far-far tier, only after HLOD
  proves insufficient. Both are bake outputs riding the sector machinery, and
  **both get their own passes rather than complicating the selection shader**.
  Orbit's planet needs neither: nothing walks a far planet.
- **Dithered crossfade**, if hero assets demand it (it pairs with the TAA era).
  Today a level switch is an instant swap, and correct thresholds make the pop
  sub-pixel by definition.

## What `crcbl_scene::simplify` owes, and one workspace-wide trap it found

Topic 25's QEM simplifier exists host-side with no consumer. What is left:

- **`glam`'s `DMat3: Default` is the identity, not zero**, so a derived
  `Default` on a quadric seeds every vertex with the three coordinate planes. It
  was caught only by the hand-derived quadric tests — the structural ones
  (closed mesh, border kept, deterministic) all passed with the bug in place.
  `Quadric::ZERO` is spelled out with that reason. **This applies anywhere in
  the workspace that derives `Default` through a glam matrix**, which is why it
  is here rather than only in that file.
- **Flip rejection has a global half now, and the symptom this entry named was
  not the defect.** A face may no longer turn past a right angle from the facing
  it arrived with, which took a spiked height field from 16 such faces to none
  when collapses are popped in descending cost order.

  What the entry described — a face ending up pointing at `-Z` — is a different
  thing and is **unchanged** (14 before, 15 after). That field's slopes reach
  about 9 units per unit, so its input normals are already some 84 degrees off
  vertical and a face well inside a right angle of its own arrival normal can
  still point below the horizon. On a gentler field the two coincide and both go
  to zero. Worth keeping because it is the sort of symptom that reads as one bug
  and is two: "points the wrong way in world space" and "has turned over
  relative to where it started" are not the same claim.

- **A rejected candidate is dropped, not deferred** — an edge refused now is
  only reconsidered if an endpoint is later merged into. Cheap, terminates,
  leaves some collapses unmade.
- **`max_error` now has the property test**, and it is a sampled bound rather
  than a certified one — say so before leaning on it. The test asserts the
  reported error dominates a two-sided Hausdorff distance sampled on a
  barycentric lattice, which is a _lower_ bound on the true distance, so it
  rules out understatement coarser than the sampling and certifies nothing
  finer. Swept 15 fixtures by 9 targets with no counterexample; the tightest
  genuine ratio was 1.13.

  **A trap for anyone extending it:** flat and crease-only fixtures report
  `max_error == 0` exactly while the sampled distance comes back around 1.8e-15,
  and a staircase reports 5.8e-7 against 1.1e-6. Both are `f32` position
  rounding, not error. The shipped fixtures are curved, where the sampled
  distance is five orders of magnitude above that noise; a flat one needs a
  tolerance derived from `f32::EPSILON` times the extent, not a widened
  assertion.

- **Never measured on a real asset.** Every fixture is synthetic — torus, height
  field, tetrahedron — there is no glTF corpus case and no benchmark, and the
  cost is O(E) in candidates with re-pushes per collapse.
- **Position welding is absent**: vertices compare by index, so duplicated
  coincident vertices read as disjoint surfaces whose every shared edge is a
  border and therefore locked.
- **One mutation is provably unobservable rather than untested.** Making
  `max_error` record the last collapse instead of the largest stays green,
  because the heap pops cheapest-first and a collapse only ever adds a positive
  semi-definite quadric, so popped costs are non-decreasing and max equals last.
  That ordering is asserted directly by
  `the_costs_of_the_collapses_performed_never_decrease` rather than left as
  prose, and `.max()` is kept because it is what the metric is defined as.

## The shared layout validator: two Metal decisions, and what only CI can prove

One shared layout check replaced four drifted copies. **Corrected 2026-09-06:**
the names this entry gave it — `BindGroupLayoutDesc::check_entries` and
`BindGroupLayoutEntry::resolved_count` — no longer resolve in `crcbl-hal`; the
surviving spellings live in `crcbl-webgpu/src/command.rs` and
`crcbl-webgpu/src/writer.rs`, so follow those rather than the old paths.
Decisions taken while doing it, so they are not re-argued:

no runtime-sized array — so clamping would hand back a **one**-element array on
a backend that cannot do bindless at all, which is exactly the quiet downgrade
the seam exists to forbid. `plan_set`'s table-capacity `checked_add` refuses it
by name instead. Reversible in about a line plus a `limits` parameter on
`plan_set` if this ever looks wrong.

- **`crcbl-mtl`'s own flags refusal is now unreachable through
  `create_bind_group_layout`.** The seam's check fires first, so a caller asking
  for bindless on Metal gets the generic "descriptor-indexing flags on a device
  without DESCRIPTOR_INDEXING" rather than `plan_set`'s Metal-specific "flat
  argument tables have no runtime-sized array". Kept that way because one
  message per mistake across all backends is the point of the extraction, and
  the generic one names the actionable fact. `plan_set` keeps the refusal and
  its own tests exercise it directly; flipping the order is the fix if the
  specific wording turns out to matter more.
- **`crcbl-vk`'s
  `a_bindless_capable_layout_is_accepted_or_refused_according_to_the_tier` only
  `eprintln!`s the misplaced-`VARIABLE_COUNT` error** rather than asserting on
  it. It does fail if the refusal stops happening — that is how the vk call site
  was proven — but it would not notice the message becoming useless.

**Coverage, stated as a gap rather than implied.** The validator is proven
_called_ by a real run on the seam and null backend on the host and on
`crcbl-vk` on an RX 7900 XTX — neutering `check_entries` to return `Ok(())`
reddens ten seam tests plus one test in that device suite. The same red-check
covered `crcbl-wgpu` on lavapipe, which was deleted 2026-08-21. **`crcbl-dx12`
and `crcbl-mtl` are type-checked only here.** `crcbl-dx12` is entirely
`#[cfg(target_os = "windows")]`, so a Linux `cargo test -p crcbl-dx12` never
compiles `binding::tests` at all, and `--target x86_64-pc-windows-msvc` has no
linker on this box; the `--target` clippy runs are a type-check and nothing
more. Those two backends' new tests first _execute_ on CI's Windows and macOS
runners, which is where their evidence comes from.

## `BindingKind::StorageImage` has no way to say "reads _and_ writes"

`BindingKind::StorageImage` now carries `read_only`, `view_type` and `format`,
and `web/engine/gpu-replay.js` builds a real `GPUStorageTextureBindingLayout`
out of the three. What is left is the one distinction the `bool` cannot make.

The variant calls itself "a read/write storage image", so `read_only: false`
permits a shader that reads as well as writes. `STORAGE_TEXTURE_ACCESS` in
`gpu-replay.js` maps it to WebGPU's `'write-only'` and never to `'read-write'` —
**deliberately**, because WebGPU allows `'read-write'` on a much shorter format
list than the storage list itself (`r32uint`, `r32sint`, `r32float` in core), so
mapping `false` to it would refuse the `rgba8unorm` and `rgba16float` layouts
the seam actually asks for.

The narrowing fails loudly rather than silently: a WGSL module that reads
through a `write` binding is rejected at pipeline creation naming the binding.

**DECIDED 2026-09-06 —** `StorageAccess { Read, Write, ReadWrite }` replaces the
`bool`, and `crcbl-webgpu` refuses `ReadWrite` for a format outside WebGPU's own
read-write list. Precedent: wgpu's `StorageTextureAccess` is exactly this
triple, so the seam adopts the shape the narrowest backend already models. Work:
lands with the first storage-image consumer, not before — no longer a
mip-generation pass, since page mip chains are built at import — and nothing in
`crcbl-render` or the committed shaders declares a storage image today.

## What the sun shadow pass owes

Topic 18's sun CSM landed at two cascades, GPU-driven, on every `GeometryPath`.
What is left, and what it taught:

- **Going to three cascades is the constant** — the atlas, the uniform block,
  the cull loop, the viewport loop and the tests are all parametric off
  `SHADOW_CASCADES` (ceiling 4, because `cascade_far` is one `float4`). It needs
  a re-bless of `cube.png` and a fresh look at the frame, which is why it was
  not taken in the same slice.
- **Single-sided geometry casts no shadow.** The shadow pass rasterises
  `CullMode::Back` and, with an amplification stage, cone-culls clusters facing
  away from the light — both correct for a closed caster, both discarding a
  one-sided wall. The open box's inward-facing faces therefore cast nothing. A
  two-sided caster mode needs `CullMode::None` on the shadow pipeline **and** a
  way to tell the amplification stage not to cone-cull for a light.
- **Each cascade's `DrawGen` builds full argument buffers** when only the cull
  half is used. Its pipelines are shared (`DrawGenPipelines`); a cull-only
  constructor would drop the unused buffers.
- **The `shadow_placeholder` 1x1 depth image is forced from both sides.**
  Slang's Metal backend materialises every global into every entry point —
  `msl/mesh.metal`'s `vertexMain` really does take `shadow_atlas [[texture(1)]]`
  — so the depth-only pipeline's bind group cannot drop the slot; and WebGPU
  refuses a texture that is both an attachment and a bind-group resource in one
  pass, so the slot cannot be filled with the atlas it is writing.
- **The cascade fit is deliberately coarse.** A sphere centred on the eye also
  covers the half behind the camera, so a frustum-fitted box would be about
  twice as dense. Taken on purpose: a tight fit has to branch on `Projection`,
  and an orthographic camera has no field of view to build corners from.
- **Slang trap worth keeping:** `Texture2D<float>` lowers to WGSL
  `texture_2d<f32>`, which `textureSampleCompareLevel` does not accept — the
  artifact compiles and can never be made into a pipeline. `DepthTexture2D` is
  the spelling that lowers correctly on all four targets. Written into the
  shader.
- **Not verified:** Metal and D3D12 run no draw here, so a comparison sampler on
  either is type-checked only and CI is the first thing that will exercise it.

## What a sampled binding still cannot say

`BindingKind::SampledImage` carries `view_type` and `sample_type`, so a
shadow-comparison sampler is expressible. Two shapes still are not, and
`crates/crcbl-hal/src/pipeline.rs` says so at the type — "two variants and not
four": an integer texture (`Uint`/`Sint`) and an MSAA source would each need
another field.

**The local gate that used to catch this is gone.** The mistake surfaced loudly
at pipeline creation on `crcbl-wgpu`, whose `map_binding_kind` pinned
`filterable: true` and `multisampled: false` as constants; that crate was
deleted 2026-08-21. The native backends take the dimension off the bound view
and would not notice, so what is left is `web/engine/gpu-replay.js`, which
builds a real `GPUTextureBindingLayout` from the wire and refuses a `sampleType`
it cannot map — a browser run, not a `cargo test`.

**Group AJ is now a browser witness for the one shape that is expressible**, and
only that one. It binds `SampleType::Float` on an `ImageViewType::D2` and reads
back the texels, so that combination is held end to end on every runner. The two
shapes this entry is about — an integer texture and an MSAA source — still
cannot be _said_, so AJ cannot cover them and no gate can: the seam has no way
to ask for either. AJ narrows what is unwitnessed rather than settling the
design question.

## `crcbl_scene::meshlet`: decisions taken, and what it does not do

The decisions taken when the bake step was written are in
`docs/notes/tooling.md` under this heading.

What it does not do, in the order it would be wanted:

- **No spatial pre-sort.** The walk follows index-buffer order and nothing else,
  so an incoherent mesh gets loose spheres and wide cones that cull almost
  nothing. This is the single biggest quality gap and it is a pass ahead of
  `build_meshlets`, not a change to it.
- **No per-cluster padding of `MeshletBuild::triangles`.**
  `MAX_CLUSTER_TRIANGLES` keeps a _full_ cluster's corner run a whole number of
  four-byte words, but a cluster the vertex bound closed early ends anywhere, so
  the next run is not aligned. A GPU slice that wants to read corners as `u32`
  has to add the padding; it was left out as machinery for a consumer that does
  not exist.
- **Determinism is verified same-process only.**
  `the_same_mesh_built_twice_gives_identical_clusters` cannot catch
  cross-machine float drift. A golden artifact is what would, and that belongs
  to the bake-cache slice.
- **The bounds are compile-time constants with no runtime configuration.** A
  device reporting a lower `maxMeshOutputPrimitives` than the ecosystem figure
  cannot be honoured; that is the capability slice's decision to make.
- **The bounding sphere is the AABB midpoint and the furthest vertex**, which is
  valid and not minimal. Ritter's or Welzl's would be tighter and neither was
  worth transcribing for a first cut.

**DECIDED 2026-09-06 — the spatial pre-sort is `meshopt`** (the meshoptimizer
bindings) when the meshlet path gets a producer. It is the industry clusteriser
— what Nanite-style pipelines and Bevy both use — and transcribing one is
exactly the kind of geometry code that passes review while being wrong on the
case nobody tried. The greedy index-order walk stays until then, so nothing is
taken on a dependency ahead of a consumer. Work: the dependency lands with the
producer slice.

### What the mesh-shader path owes, now that it draws

The layering question is settled the way it was recorded: the `Meshlet` record
lives in `crcbl_shaders::meshlet`, the builder stayed in `crcbl-scene` and
re-exports it, and `crcbl-render` gained no dependency on `crcbl-scene`. What is
left:

- **A sprite-only sample's `GeometryPath` selection says nothing about it.**
  `apps/sandbox`, `quarry`, `lantern` and `viewer` all construct a
  `ForwardRenderer` and have meshes to draw; the 2D samples do not. Worth
  knowing before reading too much into which of those select which path:
  `EmitTail::from_caps` is the sole reader of `geometry_path()` in
  `crcbl-render`, the sprite pass records a plain `encoder.draw` and the UI pass
  a plain `encoder.draw_indexed`, and neither branches on a selector. A 2D
  sample asks for `MESH_SHADER` to satisfy sample rule 12 and to make the
  downgrade line name it — not for speed. Measured on horde at 10 000 instances:
  no difference, with the between-arm gap smaller than the within-arm spread.
  §3.5's exit criterion is about meshlets and cluster LOD, which `quarry` is the
  sample that actually has.
- **`apps/hud` reports `IndirectPerBatch` / `ArrayPages` on an RX 7900 XTX**,
  which sample rule 12 arguably forbids. Its `desc()` omits `GPU_DRIVEN`
  deliberately — nothing in it issues an indirect draw, and it builds neither
  renderer — so the flag would have no consumer. Whether rule 12 outranks that
  reasoning is a decision, not an oversight.
- **`PRESENT_TIMING` is granted and still reports nothing.** radv grants both
  present flags — there is no downgrade line for them on vk at all — and every
  run still logs `hal: display timing Unknown; asked for Auto, pacing Vsync`. So
  the timing half of present support is negotiated and inert on this machine:
  the extension is there and the query answers `Unknown`. The feedback half is
  live and proven (`vkWaitForPresentKHR on present 1; the loop is closed`). Not
  investigated; it is `crcbl-vk`/engine territory.
- **`--headless --hardware` is the browser-gate flag pair that works here, and
  it is the silent-pass pair on a machine without a GPU.**
  `web/run-browser-e2e.sh`'s own header argues for Xvfb over `--headless` for
  exactly that reason: headless plus SwiftShader returns transparent black from
  the canvas readback rather than failing. It is safe on this box because there
  is a real GPU (`"hardware" adapter — amd rdna-3`), and it is being used
  because Chromium 151 broke the Xvfb path. Worth knowing before that flag pair
  is copied anywhere it would run without a GPU.

- **Settled: `Features::GPU_DRIVEN`'s doc was wrong, not its callers.** The doc
  said "never as a requirement" while nine call sites across five files pass it
  as `required_features` — `crcbl-render/src/{ui_pass,sprite_pass,texture}.rs`,
  `tests/graph_compile.rs` and `tests/ui_pass_stream.rs`. Every one is test code
  opening `NullInstance::gpu_driven()`, a preset that holds the bundle by
  construction, so there is no hardware to refuse and the requirement is a
  precondition assert — one with teeth, shown by degrading a preset and watching
  ten tests fail on `UnsupportedFeatures`. It is also load-bearing: the null
  backend grants `adapter.features ∩ (required ∪ optional)`, so naming a subset
  would change the device's selected path and quietly retarget those tests. The
  rule the doc defends binds a caller that must run on whatever device it finds,
  and no shipping caller violates it; the doc now says that, and the callers are
  unchanged.
- **`web/run-cross-backend-e2e.sh` does not echo its ICD pin** the way
  `run-render-e2e.sh` does, so which adapter it used is not observable from its
  output. It passed 6/6, but with `CRCBL_VK_ICD` set it still drew vk on the
  discrete card here.
- **Lavapipe reports `VK_EXT_mesh_shader`** (Mesa 23.2 and later), so CI's Linux
  and Windows vk jobs take the mesh path too — verified locally with
  `VK_DRIVER_FILES=…/lvp_icd.json vulkaninfo` and by a full local run on
  lavapipe at zero differing pixels. WARP and Metal do not: each reports no
  `MESH_SHADER`, so those jobs keep drawing through an indirect tail and are the
  coverage that the fallback still works.
- **Settled: the cone cull rule needed a radius term, and it now has one.** The
  documented form was the point-sized one — it treats every triangle as sharing
  the centre's view direction, so a cluster with a real radius close to the
  camera could hold a front-facing triangle and be rejected anyway. The
  conservative form adds `+ radius`, and the derivation on
  `ClusterBounds::cone_cutoff` now carries it. Measured over 400 000 random
  samples: the corrected form dropped a front-facing cluster **0** times, the
  old one **11 225**. The `cone_cutoff > 0` guard is **not** subsumed by it —
  `sqrt(1 - cutoff²)` is even in `cutoff` and cannot tell a narrow cone from one
  wider than a hemisphere.

  **On shipped geometry the term only ever adds slack**, which is why it needs a
  constructed test rather than a picture: no mesh in the engine has a
  `cone_cutoff` strictly between 0 and 1 — a flat face gets `1.0`, a closed
  shape gets `OMNIDIRECTIONAL_CUTOFF` — and at `cutoff == 1` the two forms
  differ only where the camera has crossed the face's plane, i.e. for a
  genuinely back-facing cluster.
  `a_cluster_the_point_form_would_reject_survives_the_conservative_one` is the
  host-side case that actually pins the correction.

The `CRCBL_BLESS` scoping rule this entry carried is in docs/notes/process.md
under the same heading.

- **The open box's golden is blessed on lavapipe**, like every other vk golden,
  so CI compares it at zero differing pixels and a local radv run drifts instead
  — 94.55 % of pixels differ at `max channel delta 1`, `0 over tolerance`. That
  is the split comparator working as designed, but it means this golden sits on
  the drift budget rather than near it: if `Tolerance::RASTERISER`'s
  `max_channel_delta` is ever tightened to 1, this is the first golden that
  fails, and it will fail only on the discrete card.
- **`group_is_live` in `mesh_cluster.slang` can no longer return 0** for any
  group the driver launches, now that the extents are the culled count. It is
  kept as a range check on buffer-sourced input, and its docs say so rather than
  claiming to be the filter. Removing it would also drop binding 12
  (`draw_args`) from that shader, renumber 13 and 14, shrink the forward pass's
  bind-group layout, and let the mesh path stop declaring `read_buffer(args_id)`
  — a binding renumber under Metal's declaration-order rule, on a path only
  Vulkan runs. Deliberately out of scope.
- **`crates/crcbl-vk/tests/vk_e2e/draw_gen.rs` poisons three of the clearing
  pass's buffers with a sentinel, and `mesh_args` is not among them.** The
  extent test's second lap covers the zeroing indirectly — an accumulating
  extent would double — but the sentinel path does not reach it.
- **`mesh_args` is imported with `final_state: IndirectArgument` on every
  geometry path**, so the two indirect tails pay one end-of-frame transition for
  a buffer they never read. That matches what `counts` already does on the mesh
  path; not changed.
- **Frustum rejection of these clusters is inherently marginal**, and the counts
  should be read with that in mind. A flat 1x1 face's AABB-midpoint bounding
  sphere has radius 0.707 — comparable to the whole mesh — so cluster spheres
  always straddle a side plane, and the _instance_ AABB cull is tighter than the
  cluster sphere cull. The only decisive rejections available are below or
  behind a camera inside the box, which is what the third test camera uses
  (margins of roughly 0.12–0.24 world units, about five orders of magnitude
  above f32 noise). A tighter bounding sphere — Ritter's or Welzl's, already
  flagged as not done on `ClusterBounds::center` — is what would change this.
- **The cluster count is per-frame-total, not per-bucket.** A per-bucket
  breakdown needs a wider stats buffer; the tests work around it by measuring
  each camera twice, with the open box in the scene and out of it, and
  attributing the difference.
- **`cargo clippy --all-targets` does not compile `crcbl-vk`'s e2e target** — it
  needs `--features vk-e2e`, so the bare command `CLAUDE.md` documents will not
  see a borrow error in `crates/crcbl-vk/tests/vk_e2e/**`. One got through both
  documented clippy gates in this session and surfaced only inside
  `run-vk-e2e.sh`. `cargo clippy --all-targets --all-features` **does** cover
  it, since `vk-e2e` is a real feature in that crate's manifest; the habit worth
  keeping is the `--all-features` form.
- **The cluster buffers are `HostUpload`, written once at build.** Device-local
  storage is what a bake cache that streams clusters would want.
- **No bake cache, no input hashing, no cluster LOD/QEM.**
- **Still undecided, and inherited from the builder:** whether meshlets are a
  bake artifact the renderer receives prebuilt (what §3.5 describes, and what
  keeps the dependency direction clean) or something built at `MeshPool::upload`
  time. Today neither — `crcbl-render`'s clusters come from constants in
  `crcbl_shaders::meshlet` (`cube_clusters`, `pyramid_clusters`), pinned against
  the real builder by `crcbl-scene`'s
  `the_hardcoded_meshes_cluster_the_way_the_shaders_crate_says`. That pinning is
  what stops the two drifting; it is not a substitute for deciding.

## The GGX slice: what it left owed (2026-08-13)

`GpuMaterial` gained `metallic` and `roughness` into the row's own padding
(`MATERIAL_STRIDE` was 32 then and is 64 now), `mesh.slang` shades with one
Cook-Torrance GGX lobe driven by them, and `SPECULAR_POWER`/`SPECULAR_STRENGTH`
are gone. The decision and its two consequences are written up in
`docs/notes/rendering.md` (_The BRDF_, under _What the deleted 44-lighting plan
left behind_). What this session did not finish, decided against, or found on
the way:

- **A metal is black until something reflects in it, and that is the model.**
  Ambient scales the diffuse albedo and a conductor's is zero, so a fully
  metallic surface out of every light's reach shades black. **Both rows that
  close it have landed** — screen-space reflections and the probe fallback
  behind them — so `apps/lantern`'s brass reads its room; with `REFLECTIONS` off
  it is black again, coherently, and an author who sees that is not wrong about
  the shader.
- **A zeroed material row is no longer exactly black.** It is `metallic 0.0`, so
  its `F0` is the dielectric 0.04 and it carries a mirror-sharp four-per-cent
  highlight where a light happens to reflect off it. Still nothing anyone would
  mistake for an authored material, and `GpuMaterial`'s docs say so — but the "a
  row nobody wrote shades black" contract is now "shades black apart from a
  glint".

- **The importer reads every glTF texture slot now.** This entry said
  `metallicRoughnessTexture` was still unimported; that was true until the
  survey's §2 rung 3 landed on 2026-09-06, and `crcbl_scene::gltf_render` now
  decodes the metallic-roughness, occlusion and emissive slots onto their own
  pages beside base colour and normal. The gloss map is no longer flat: a
  document that varies roughness over a surface arrives with the map applied.
  What those pages still do not carry is recorded under "The packed and emissive
  pages: what rung 3's device half left".

- **An imported default material is no longer `GpuMaterial::UNTINTED`**, and
  that is deliberate. glTF defaults a material to `metallic 1.0, roughness 1.0`;
  the engine's neutral row is a dielectric at half roughness. The importer
  reports the document. `gltf_import`'s module docs and its
  `GLTF_DEFAULT_MATERIAL` test constant are where that is written down, and the
  `assert_ne!` in
  `a_material_with_no_factors_takes_the_gltf_defaults_and_a_primitive_may_name_none`
  is what stops the two quietly becoming equal again.
- **Considered and declined: coupling the diffuse to `1 - F`.** Energy
  conservation would scale the Lambert term by one minus the Fresnel
  reflectance. It is a four-per-cent effect on every dielectric in the tree, it
  moves every 3D golden a second time, and it buys nothing until a material with
  a coloured `F0` exists. The lobe is plain Lambert plus GGX.
- **Considered and declined: keeping the `1 / pi` in `D`.** The engine's diffuse
  is a bare `albedo * N·L`, so the textbook normal distribution would sit a
  factor of `pi` under it. Folding the `pi` out of `ggx_lobe` is what puts the
  two lobes in one convention — argued in the shader and in
  `docs/notes/rendering.md`'s BRDF decision. It was measured, not assumed: with
  the `pi` in, `Scene::Lights`' green quadrant lost so much specular that the
  frame's brightest pixel there stopped leading its own channel.

## Re-affirmed: shader artifacts stay committed (2026-08-13)

The argument — why committing prebuilt shaders is the right minority position
here, what would change the answer, and the `#line`-churn surprise in `msl/` —
is in docs/notes/tooling.md under the same heading. The coverage gap it leaves
standing:

**Coverage gap this leaves standing:** the committed bytes are only ever
_verified_ by a machine that has the toolchain, which is the one `shaders` CI
job. If that job were skipped or broken, drift would reach `main` and every
other leg would build the stale artifact and pass. The manifest hash catches a
source edited without regenerating; it cannot catch a manifest regenerated
against a source that was then not committed, which is what the recompile step
exists for and which only that job always runs.

## `apps/lantern` is at milestone 1a: what it owes next (2026-08-14)

The entry this replaces said lantern could not be built because the engine had
no way for an app to describe a scene. That is gone: the six scene-API slices
landed and `apps/lantern` renders the charter's room from a `SceneDesc` of its
own. What follows is what the sample still owes, and the findings the first real
room produced. Lantern's rules and recorded readings are in
`docs/notes/samples.md` (_What the deleted sample plans 13, 16 and 24 left
behind_), and its unbuilt ray-traced half is in
[ray tracing](backlog/rendering-ray-tracing.md).

### Owed, in the order a slice would take them

- **The rest of milestone 4's matrix.** The three effect rows are on the pause
  menu now, doing read-modify-write on the programmatic layer, and milestone 4
  is built. The side-by-side and A/B-flip comparison modes this bullet used to
  list here are milestone 3's, and wait on ray tracing (above). The `--help`
  half is closed: the three flags now point at the SHADOWS, AO and REFLECTIONS
  rows and say what an `unavailable` row means, and
  `the_help_names_every_effect_row_the_pause_menu_has` holds the prose to
  `menu::EFFECT_ROWS`' own labels so a renamed row fails a test rather than
  leaving the help describing a row nobody can find.
- **The Pages web demo shipped, and the software-adapter blocker is gone.** This
  bullet pointed at an entry called "lantern's browser gate needs a real GPU",
  which was deleted when the cause was: `crcbl-render`'s draw-argument pass
  bound fourteen storage buffers against SwiftShader's ceiling of ten and binds
  eight now. `pages.yml`'s "Render lantern in a real browser" step runs the gate
  on every deploy, so the runner question that used to sit here is answered too.
  What the runner costs is [CI speed](backlog/ci-speed.md)'s.

The findings the first real room produced are in docs/notes/samples.md under the
same heading. The one that is a live gap:

- **Coverage gap: nothing in the tree asserts a debug row's _text_.**
  `apps/lantern/src/app.rs`'s `f3_shows_the_path_report_and_the_unbuilt_notice`
  checks that the section titles exist and that the row _labels_ — `geometry`,
  `lighting`, `metal`, `mode` — reached the draw list. The value each row
  carries is asserted nowhere: `apps/lantern/src/gpu.rs`'s `row_str("metal", …)`
  changed from calling the metals black to calling them reflection-lit and no
  test went red. Verified by grepping the whole tree for both strings; only the
  `gpu.rs` call site has either. **A test that closed it** would read the row's
  value back off the panel — the section's rows rather than `ui_text`'s labels —
  and assert the `metal` row names a reflection, so a row that goes stale
  against the shader fails instead of drifting. **Not written, because it is a
  judgement rather than a correction:** pinning the panel's prose in a test
  makes every wording pass a test edit too, which is friction on exactly the
  copy that should stay current; against that, the panel is lantern's
  user-visible claim about what the renderer did, and it has now been wrong
  once. Whether the assertion should be on the exact string or on a keyword the
  wording must contain is the same call.

## The AO constants against lantern's room (2026-08-14)

The measurements — that `r_ssao_radius = 0.5` reads as contact occlusion at room
scale, that the three-surface corner is the weakest of the three, and that the
sun's bias contaminates a profile taken on a sunlit wall — are in
docs/notes/rendering.md under the same heading. What they leave takeable:

- **That is an upper bound on the artefact, not a tuning measurement, and the
  measurement that would settle it has still not been taken.** Every number here
  is AO folded into a shaded pixel. Isolating the term needs the same frame with
  the occlusion pass off and a per-pixel difference against it. The toggle that
  blocked this exists now — `--no-ao` in `apps/lantern/src/args.rs` and the `AO`
  row in `menu.rs` — so the work is takeable: run the golden projection twice,
  difference the two frames, and re-read the corner and the silhouette-edge
  profiles on the isolated term. Until someone does, `DEPTH_TOLERANCE_RADII` can
  be said not to be _visibly_ wrong and cannot be said to be right.

## What the sun's shadow bias still leaves open (2026-08-28)

Three slices ran at the sun's peter-panning in `apps/lantern`. The bias was
re-denominated from cascade clip depth into cascade texels, its slope term was
moved from the shading normal onto the rasterised facet (`geometric_normal_of`),
and then topic 45's seventh decision replaced the slope-scaled depth move with a
normal offset (`shadow_normal_offset`). The wall-foot strip went 0.601 m → 0.382
→ 0.256 across the first two, and the seventh decision's own table records the
strip and the cornice lift gone after the third. **This entry predicted twice
and was wrong twice**: that the slope constant would fall to half a texel once
it read the facet (it fell to three), and that nothing cheap would take the
strip below 0.26 m (a sideways move for two derivatives did). The facet-seam
account of why three texels were needed was inference from pictures, never
instrumented, and the seventh decision made it moot.

What is still open — and none of it was re-measured after the normal offset:

- **The sunlit shaft over-reached its sill edge by 0.185 m** under the old bias,
  unexplained by it at any denomination — the sill silhouette is 2.99 m from the
  receiver. Suspected sub-kernel occluder, the sill's top face being narrower
  than the filter footprint. Whether the rotated disc or the normal offset moved
  it is unmeasured.
- **Cascade 0 is unmeasured** across all of this. Every artefact measured is in
  cascade 1 — the nearest floor point the fixed camera reaches is 4.74 m against
  a 4.699 m split.
- **The geometric normal's sign was measured on SPIR-V/radv only.** It is
  derived from the shading normal rather than hard-coded, which makes the other
  three targets correct by construction; none of them was run for it. The
  cross-backend gate `pages.yml` runs — `web/run-cross-backend-e2e.sh` against
  vk on Linux and mtl on macOS, with `spot_shadow` and `point_shadow` in
  `apps/render-harness`'s `SCENES` — holds the browser's shadows against a live
  native render, but it compares two of our own implementations, so a bias wrong
  the same way on both agrees perfectly. dx12 has no leg while it is deferred.
- **Only one pair of cornice figures should be quoted**: the seventh decision's
  78.3 → 11.7 luma. The first slice's 112 → 5.7 was never recorded reproducibly
  and was dropped from `CHANGELOG.md`; the second's 61 → 21 is the slope-bias
  era and superseded.
- **The dunes acne grading is visual**, backed by amplified difference maps. A
  radius-4 high-pass misses the cross-hatch entirely — its wavelength is tens of
  pixels — and a deficit-against-clean-reference measure conflates acne with
  legitimate shadow tightening at low bias. No numeric acne metric in this tree
  is trustworthy on its own.

## Irradiance probes: the slice plan (designed 2026-08-14)

All slices are built and both design questions are taken; the record, the two
decisions and the limits that closed are in `docs/notes/rendering.md` under this
heading. What is still deferred is below.

### Named limits, so they are not rediscovered

- **An L1 probe in a mirror is a gradient, not a room.** Fixing that is
  prefiltered radiance cubemaps, which need the filtered read `ssr.slang`
  refuses. Trigger: when somebody looks at lantern's panel and objects.

The bake tool this entry used to defer is no longer deferred: the no-bake rule
of 2026-08-30 forbids static bakes, so it is declined — see the
[rendering notes](notes/rendering.md), _Declined for the probe volume_.

## The browser gate's budgets are measured, not fixed (2026-08-20)

How the budgets were derived and the measured per-demo table are in
`docs/notes/browser.md` under this heading.

**What is still owed.** `TAP_INTERVAL_MS` is deliberately not scaled — an input
cadence rather than a budget for observing a result, and the loops that tap are
bounded by scaled deadlines, so a slow machine already gets more taps rather
than fewer. Untested above 1x: no demo with a `touch` row in `EXPECTATIONS` is
also slow. If a tap sequence ever fails on a slow runner where the deadline
plainly did not expire, event coalescing is the first thing to suspect.

**The calibration's own two lines outgrew the flat budget (2026-09-05).** The
beat above was 19.3 s for lantern; on the pool the Pages workflow has drawn
since late August it is 78–81 s, and the first HUD line arrives 87–91 s after
the page configures — against a flat `TIMEOUT_MS` of 90 s per line. The run of
`206102b` reached the first line at 90.9 s and the second past the cap, and
every later check in the job failed for want of a beat to scale by. A
SwiftShader A/B of that commit against its parent, three runs a side on this
machine, put the change at about 4 % on the first line and level on the beat, so
the red was the cap and not the frame. `HEARTBEAT_LINE_SCALE` in
`web/tools/browser-e2e.mjs` now gives the first line twice `TIMEOUT_MS` and the
second twice the first's own arrival, both under `POLL_WALL_CAP_MS`, and the
failure names which line and what it was given. **What is verified**: the gate
still passes on this machine and prints the pace; a 3 s `--timeout` reds it on
the first line with the budget in the message. **What is not**: no local run can
make the second line late while the first is on time, so the scaled second wait
is shown right by the fourteen-run table it was sized from and by arithmetic,
not by a red run.

## The effect toggles landed, and two things about them are owed (2026-08-14)

What `crcbl_render::effects` resolves and why the device-capability clamp's rule
set is empty are in `docs/notes/rendering.md` under this heading.

### Coverage gaps this slice leaves

- **The toggle frames do run in CI**, and this entry said they did not. The
  `Draw lantern's room on lavapipe` step in `vk e2e (lavapipe)` runs
  `apps/lantern/tests/run-lantern-golden.sh`, which drives the whole suite —
  `every_effect_toggles_and_the_frame_says_so` included, three tests, all
  passing there. What is still missing is rule 12's second half: the run
  exercises the runner's own path and not one below it, which
  `--force-geometry indirect-per-batch --force-binding array-pages` now makes
  possible and no job does.
- **`EffectOverride::force(.., None)` — releasing an override — has no caller
  outside its unit test.** It is there because a settings row returning to
  "auto" is the obvious consumer and leaving the tri-state out would have made
  that a breaking change; nothing exercises it end to end.

## The scene API: the slice plan (decided 2026-08-13)

The plan, the shape it took, and what each landed slice found are in
`docs/notes/rendering.md` under this heading. What the API still owes is below.

### Deliberately left at P9-proper

`AssetSource`/`AssetRegistry` and refcounting (nothing depends on it, and
`SceneDesc` borrows byte slices so the registry wires into the same seam later);
glTF import into the pools (the importer exists, but glTF instances carry
non-rigid transforms which `GpuInstance::transform` forbids, and that is a
decision rather than a wiring job); RON scene files and the deterministic
writer; hot reload; material templates; the glTF corpus; runtime `add_mesh`;
texture slots beyond the page.

Runtime `add_mesh` was asked about again on 2026-10-17, by EW, for generated
terrain, and was not needed: EW builds its renderer per game phase, so the
terrain goes into that phase's `SceneDesc` as `crcbl_greybox::heightfield_tiles`
tiles. It stays deferred until something has to add a mesh to a renderer already
running, such as streaming a world in.

### The materials-and-layers slice was almost entirely already done

What that slice found, and the accessor it declined, are in
`docs/notes/rendering.md`. What it left owed:

The instance-index risk is now **documented rather than removed**, on
`ForwardRenderer::add_instance`: the index is the LOD hysteresis key and the
pool reuses slots, so a slot freed by `remove_instance` hands the next object
the previous occupant's expanded-group state. `group_state` is never cleared per
instance — it is zeroed once at build by `DrawGen`'s start-up staging copy,
which is where `draw_gen.slang`'s monotonicity induction starts. What the reuse
costs is one frame selected against a history that is not this object's; every
group is judged afresh, so it is never a wrong cut. **Not fixed, deliberately.**
Fixing it is not a host write: the buffer is device-local because a shader
writes it, so clearing one instance's `group_stride` words means work recorded
inside a frame, and the existing per-frame clearing dispatch is explicitly the
thing that must not touch this buffer. Unmeasured whether the pop is visible at
all.

### `add_instance` still cannot refuse a DAG the device cannot draw

A mesh stage with no amplification stage — `Features::MESH_SHADER` without
`Features::TASK_SHADER`, which is a real and supported device state — emits
every cluster of a bucket, and for a DAG that is every level at once.
`add_instance` cannot refuse there, because its only error is
`InstancePoolError` and "this device cannot choose a level" is not a full pool.

What the cook slice changed is where a caller reads the condition. `set_dunes`'s
`bool` was the only place it was spelled out, and deleting that method would
have left the two-term device test
(`geometry_path() == MeshShader && !culls_clusters()`) to be re-derived at each
of the seven call sites that ask it. It is `ForwardRenderer::selects_levels` now
— one predicate, documented at the type, asked by `screenshot.rs`'s
`Scene::Dunes` and by `vk_e2e::mesh::place_dunes`' callers before either places
the patch.

**Still not a refusal**, and nothing checks that a caller obeys: turning it into
one wants an error type on `add_instance` that says something other than "full
pool", which is the type the entry above has now declined twice. No test covers
a `Geometry::Dag` instance placed on that device shape.

### Where the capacity slice drew the line, and what it left to the pool

Where the line was drawn, and the two per-mesh refusals deliberately left inside
`build_geometry`, are in `docs/notes/rendering.md`. What is not covered:

Not covered, and not attempted: `Capacities::lights` has no description to be
measured against — a caller sets lights per frame — and no test drives its
overflow. A non-default `Capacities` **has** now reached a real allocator —
`mesh_e2e`'s `both_dags_of_a_five_mesh_description_have_clusters_chosen` doubles
`vertices` and `indices` — but doubled rather than measured, so the exact fit is
still only `a_description_that_exactly_fits_its_capacities_is_built` on the null
backend.

### What a device drawing two DAGs still does not say

`crates/crcbl/tests/mesh_e2e/two_dags.rs` closed the gap this entry used to
name. `both_dags_of_a_five_mesh_description_have_clusters_chosen` builds
`scene::demo()` with its DAG appended a second time — five meshes, two
hierarchies, `capacities.vertices`/`indices` doubled — makes it resident on the
device the suite opens, places an instance of each patch, and reads
`ForwardRenderer::cluster_selection` once per DAG over that DAG's own
`cluster_range`: the two runs must be disjoint, every word must be a flag, and
each run must come out of the frame with clusters chosen. On an RX 7900 XTX
(RADV) the runs are independently sized, 84 and 86 of 259. Off the mesh path
there is no such buffer, so the same claim goes through the uniform cut's bucket
via `lod::selected_level` and no backend skips.

What it still does not reach:

- **Which groups the second DAG's records name.** The engine has one DAG, so the
  second is a copy of it and the two cuts are alike by construction; records
  wrongly naming the first DAG's groups would still produce a cut and the test
  would stay green. `crcbl-render`'s
  `a_second_dag_reaches_its_own_groups_and_not_the_first_s` is still the only
  thing asserting the `first_group` offset, and it reads a recorder on a backend
  that runs no shader.
- **The picture.** No golden — two dune patches side by side is a frame nobody
  has blessed — so this says both DAGs were selected _from_, not that either
  shaded correctly.
- **Two DAGs of different shapes.** Equal depth and equal group count, so an
  offset that is right only for equal-sized runs would pass.
- **Any device but this one.** The uniform branch was exercised by withholding
  the mesh features from the same RADV adapter, not by another backend.

### The dependency call was made, and the split it declined

`crcbl` takes `crcbl-scene` behind the non-default `scene` feature, and
`crcbl::scene` is the re-export. `cargo tree -p crcbl -e normal` finds no `gltf`
and no `crcbl-scene` by default and finds both with `--features scene`, and
`crcbl` builds for `wasm32-unknown-unknown` both ways.

**Declined, and still open as its own change:** splitting the meshlet and DAG
builders out of `crcbl-scene` into a crate that does not carry `gltf`. That is
the cleaner shape — a game linking the bakes would then not link a parser at
all, feature or no feature — and it is a crate move rather than a manifest line.
The feature gate is what the cook slice did because it is reversible and touches
nothing else.

Also unmeasured: the cook's load-time cost — time the `cook-clusters` example
rather than quoting a guess.

## Screen-space reflections: the slice plan (decided 2026-08-14)

Every slice has landed; what they found, `lantern`'s panel geometry, the
declined cutoff raise and the shared-helper guards are in
`docs/notes/rendering.md` under this heading. What is left is coverage.

### The roughness weight is unmeasured, and no assertion was invented for it

`ssr_blur.slang`'s second weight is the design's stated reason for this kernel
rather than a box, and **nothing in the tree separates it**. No fixture puts a
mirror-sharp surface next to a rough one at the same depth, which is the case it
exists for. Dropping the factor and re-running at a cutoff of 0.75: `lantern`'s
panel foot moves 26.6 → 24.3 and the brass block's 110.7 → 108.9, and the
falloff comparison, `MIRROR_GRADIENT`, `Scene::Ssr`'s ratio and the stepping
number all stay where they were.

It is kept on the construction argument — a tap on a surface the march had
nothing to say about weighs exactly nothing, which is what a matt floor under a
metal block is. What would give it a check is a fixture with the adjacency: a
mirror-grade strip laid into the brass block's face, or the panel standing on
the floor rather than on a plinth. Both are changes to a sample's content, which
the SSR slices have kept declining to make on the way past.

## The browser entry point is shared; what the move left behind (2026-08-15)

What the move deliberately did not fix, and what covers `prepare`'s log line
instead, are in `docs/notes/browser.md` under this heading.

### `crates/crcbl/src/web.rs` is now the size that was the reason for the move

It holds the status codes, the log queue, `App`/`Stage`/`WebLoop`/`WebPending`
and `web_exports!`. Its split is slice E11 of
[plan 65](plan/65-file-splits-engine.md), which moves the log queue and the
macro out.

## The command stream's contract, read from the other side

The two contract findings that were declined are in `docs/notes/backends.md`
under this heading.

### `MEMORY_*` is the only enum code table not named for its enum

`LOAD_OP_*` and `STORE_OP_*` carry their enum's name; `MemoryLocation`'s codes
are `MEMORY_DEVICE_LOCAL` and siblings. Trivial, and the only cost is that a
reader has to grep to be sure there is no separate `Memory` enum. Renaming
touches both halves of the format and the fixture stays valid, since names are
not on the wire.

## What the reply channel still owes

Both directions now run under the real browser gate: `web/engine/demo.js`'s loop
calls `putReplyStream` on every frame it has replies, and groups G and H of the
gate turn on answers that crossed that way. What is left is coverage, not
wiring.

- **`__crcbl_web_gpu_reply_pending` is exported and nothing calls it.**
  `check-exports.mjs` lists it as informational and does not fail on it. It is
  the diagnostic for "the engine stopped draining"; keep it when a shim reads
  it, drop it if the HAL work arrives without one.

## `webgpu` is a refusal on native, and the browser's only backend

Why it is registered rather than left out, and why the e2e scripts' hints omit
it, are in `docs/notes/backends.md` under this heading.

### The env-var path is not covered automatically

The refusal is tested through `request_open_backend`, which `open()` funnels
through, and was confirmed by hand against the `sandbox` binary under both
`CRCBL_GPU=webgpu` and `--backend webgpu` (exit 1, no fallback). Nothing sets
`BACKEND_ENV_VAR` in a test: it is `unsafe` in edition 2024 and would race the
other tests sharing the process. Stated as the gap it is.

### Not verified

The macOS and Windows **runtime** behaviour of the new registry entry. `crcbl`,
`crcbl-mtl` and `crcbl-dx12` all type-check clean against `aarch64-apple-darwin`
and `x86_64-pc-windows-msvc`, but no test ran on either platform; that verdict
only comes from CI.

## The adapter reply is not filtered, though the mapping is now gated

The gate that keeps `FEATURE_MAP` honest, the per-feature witness groups and
what was measured for each are in `docs/notes/backends.md` under this heading.

**Still open: `Instance::adapters` withholds nothing.** This entry used to say
the intersection was owed "the moment an `impl Instance` exists". It exists —
`crcbl_webgpu::hal::WebGpuInstance` at `crates/crcbl-webgpu/src/hal/instance.rs`
— and its `adapters` is `self.adapters.clone()`, the replies unchanged. So the
runtime half genuinely does not happen. Both `gpu-replay.js`'s header and
`crcbl-webgpu/src/instance.rs` said an impl was still to come; both are
corrected.

**That is sound only while the table is honest, which is exactly what the new
gate keeps true** — so this is not urgent, and it is not fixed either. The two
are not substitutes: a check on the table cannot answer for a bit that is mapped
and served today and stops being served tomorrow, and only a filter on the reply
can. What a filter would need is a list, on the Rust side, of the capabilities
this crate's command set can encode — which is what `Device::supports` already
answers for a device, and what nothing answers for an adapter.

### The probe gate's expected local failure is now documented, not prevented

`./web/run-probe-e2e.sh` passes 87/87 on SwiftShader under Xvfb. Run with
`--adapter hardware` on this machine it exits 1 on **group X alone** — the
presented-canvas-frame readback, which comes back transparent black beside a
device error reading "[Invalid Texture] is invalid due to a previous error" —
for 86/87, with every other group including AH passing identically to the
SwiftShader run. Both numbers are from runs on 2026-08-23.

The first half of this is closed: the harness carries the row in its own header
now and prints it when it sees the combination, before the run and again after a
failure, so the reader's question is answered where the question arrives.

**What is still open is the better fix**: group X refusing to _run_ on that
combination and saying why, rather than running and failing. A documented
expected failure still trains a reader to ignore a red line. It is not done
because the group runs in the page and the page cannot see that it is inside
Xvfb — only the harness knows both halves, so either the harness has to tell the
driver to hold that group back (there is no such switch; `--expect-fail` changes
the verdict, not whether it runs) or the page needs the fact passed in.
`--expect-fail X` is the honest interim, and the run now says so.

### Coverage gap in what the browser corroborates

Group G now holds the granted adapter's **and** the opened device's whole
`Limits` through wasm — every scalar, the count included — against the numbers
the page mapped for each. What that does and does not establish is worth being
precise about, because an earlier version of this entry got it wrong:

- **It corroborates each reply's decode, field by field.** `Reply::Device` is a
  separately decoded record, so a transposition in it was invisible while only
  `max_image_2d` crossed, exactly as it was for the adapter. A device-only index
  transposition now leaves the adapter check green and turns the device one red,
  which is the witness.
- **It does _not_ establish that wasm read the device's record rather than the
  adapter's, and on this backend nothing can.** `requiredLimitsFor` in
  `web/engine/gpu-replay.js` asks `requestDevice` for every member the adapter
  reports, so the device opens at the adapter's ceiling and the two tables hold
  the same numbers by construction — that file says so where it maps them, and
  warns in the same breath that it is not a licence to read one off the other,
  because the features still differ. The earlier claim here that the device's
  numbers are "the specification's defaults unless something asked for more" was
  wrong for this backend for that reason. The device-is-not-its-adapter claim is
  carried by the features, and by group G's own check that says so.
- `vendor_id`, `device_id`, `device_type` and `driver` are corroborated by
  nothing, ever, because a browser has nothing to disagree with.

### Not reviewed

Whether `Features::DEBUG_MARKERS` genuinely reaches a capture tool in every
browser. It is granted unconditionally on the grounds that `pushDebugGroup` is
core WebGPU, matching what `crcbl-wgpu` did before it was deleted, but nothing
was measured.

## Left over from packing draw args into eight storage buffers

The draw-args pass is at exactly 8 storage bindings now and all eleven golden
scenes render on a software adapter. Three things that slice surfaced and did
not fix:

The settled `ssr`/`ui` excuse list is in `docs/notes/rendering.md` under this
heading.

## The seam does not say whether an acquire is exclusive

**DECIDED 2026-09-06 —** The seam says an acquire is **not** exclusive. Vulkan
permits more than one image to be acquired at once and bounds it by the ring's
size, Metal's `nextDrawable` blocks on an empty pool rather than refusing,
WebGPU has no second acquire to make, and DXGI has no acquire at all — so
refusing would forbid on all four what three of them offer, and would red dx12's
own e2e job for a loop that is not doing anything wrong. What that schedules:
`crcbl-vk`'s single `entry.acquired` slot in `acquire_next_frame`
(`crates/crcbl-vk/src/device.rs`) has to model the ring rather than overwrite,
and `crates/crcbl/tests/hal_seam_e2e.rs` gains a case that acquires twice and
expects `Ok` twice on every backend it runs.

The per-backend survey behind that answer, and the two method lessons from the
half that closed, are in `docs/notes/backends.md` under this heading.

## Seam obligations no test enforces, from a survey (2026-08-24)

A survey read the seam's stated caller obligations in `crcbl-hal` and then
opened the implementing function in all five backends for eighteen of them. What
follows is its findings, split by whether I re-read the code myself. The survey
ran no tests; every claim in it is from reading source.

### Verified — I opened these myself

- **`crcbl-webgpu`'s encoder cannot reach a buffer length.**
  `WebGpuCommandEncoder` holds a channel and nothing else, so the bounds half of
  the indirect-argument rules has nowhere to read a size from on that backend,
  while the alignment and stride halves need no buffer at all. The null backend
  can: it holds `Detail::Buffer { bytes, .. }`. `crcbl-vk` can, through
  `buffer_raw_size_and_location`. Whatever the seam helper's final shape, it has
  to let a backend ask the length-free question on its own — or the encoder has
  to gain a handle on the device's buffer table, which is the larger change.

### Reported by the survey, NOT re-verified by me

Each names a file and a symbol, so it can be checked without re-running the
survey. Treat every one as a claim until read.

- **`update_bind_group` on a layout without `UPDATE_AFTER_BIND`.** Refused by
  null, vk and webgpu; `crcbl-mtl`'s `binding` module and `crcbl-dx12`'s
  `device` are said to resolve and write without ever reading the flag. The
  failure is a caller rewriting descriptors a pending command list still points
  at — the same class as the dx12 acquire bug fixed this session. Already noted
  as prose in `crates/crcbl/tests/hal_seam_e2e.rs`; nothing red.
- **A bind-group buffer range over `max_uniform_buffer_range` /
  `max_storage_buffer_range`.** Kept by null, vk and webgpu. `crcbl-dx12` is
  said to bound the range against the buffer and against `u32` but never against
  the limit — and it is the one backend where the limit is real, reporting 65536
  from `D3D12_REQ_CONSTANT_BUFFER_ELEMENT_COUNT`. `crcbl-mtl` keeps it only
  incidentally, because its adapter sets both limits to `maxBufferLength`.
  `WHOLE_BUFFER` appears nowhere in the e2e suite.
- **Binding offset alignment: shipped, except the bind-time half on webgpu.**
  Both rules are now `crcbl_hal::check_binding_offset_alignment` and
  `check_dynamic_offsets`, called by `crcbl-vk` and the null backend;
  `crcbl-webgpu` calls the first at `create_bind_group` and **cannot** call the
  second, because `bind_group` is an encoder method and the encoder can reach
  neither the device's `Limits` nor its `layouts` table. That is the decision
  recorded under "should `crcbl-webgpu`'s encoder see device state?" above, and
  this is now the second rule waiting on it.

### Where the backends actively disagree

The survey's most valuable output: rules one backend refuses and another
silently accepts or substitutes. All unverified by me.

- `mip_levels == 0`: refused by null, vk and webgpu through `ImageDesc::check`;
  **mtl and dx12 are each said to clamp it with `.max(1)`**, so a caller asking
  for something the seam calls a bug gets a working one-mip image and is never
  told.
- `mip_levels` past the full chain: refused by the same three; mtl passes it to
  `MTLTextureDescriptor` and dx12 surfaces it as `E_INVALIDARG` →
  `HalError::Backend` rather than the `InvalidDescriptor` it is.
- **A multisampled image must be two-dimensional, and only three backends say
  so.** `ImageDesc::check` now refuses it, so `crcbl-vk`, the null backend and
  `crcbl-webgpu` do; `crcbl-mtl` (`create_image`) and `crcbl-dx12`
  (`validate::check_image`) check the mip half of the rule and the D1 height
  rule but not this one — verified by reading both. It is
  `VUID-VkImageCreateInfo-samples-02257`'s other half, and there is nothing to
  resolve a multisampled volume _from_. Left because closing it means editing a
  deferred backend for something no caller does; the cost is that
  `an_image_of_an_impossible_shape_is_refused` deliberately omits that arm, and
  says so, or it would fail on Windows and macOS.
- **A NaN anisotropy: refused by the three backends that call the seam, passed
  through by the two that do not.** `SamplerDesc::check_anisotropy_floor`
  refuses it, because a NaN compares false against every bound and would
  otherwise reach a driver unexamined — which is what it did on every backend
  until this slice. `crcbl-mtl`'s and `crcbl-dx12`'s `create_sampler` each spell
  their floor `desc.anisotropy < 1.0`, and that is false for a NaN, so both
  still serve one. Verified by reading both. Closing it is one line in each, but
  it is a change to a deferred backend, so it is recorded rather than made; the
  cost today is that `a_sampler_below_the_anisotropy_floor_is_refused`
  deliberately omits the NaN arm and says so, or it would fail on Windows and
  macOS. The sub-1.0 half of this row has shipped: every backend now refuses it.

### What the survey did not look at, stated as a gap

`caps.rs` and `capability.rs` beyond the lines a grep surfaced — very likely
more obligations in the `Limits` per-field docs. All resource-state obligations
in `command.rs` (attachments already in the right state,
`ResourceState::IndirectArgument`), which are on `&mut self` methods returning
`()` and so can only be enforced at `finish`; no backend was audited for them.
`shader.rs` stage rules and `pipeline.rs` push-constant and render-target-format
rules. `swapchain.rs` beyond what the e2e already covers. And the WebGPU replay
side — `crcbl-webgpu`'s `writer` module says in its own comments that the split
of enforcement between the encoder and the replayer is where "an unenforced rule
both sides assume the other checks" could hide, and that was not audited.

## Image-view subresources: what the rule left owed (2026-08-24)

`ImageViewDesc::check` is on the seam and `crcbl-vk`, the null backend and
`crcbl-webgpu` call it. Three things it did not settle.

- **The seam refuses an over-long count; `crcbl-mtl` and `crcbl-dx12` clamp
  it.** Both keep a `resolve_count` — `crcbl-dx12`'s in `device.rs`,
  `crcbl-mtl`'s in `device.rs` — documented as deliberate: "a count that runs
  past the end is clamped rather than refused". So `mip_count: 5` on a four-mip
  image is refused on three backends and served, narrowed, on two.

  **Decided, on evidence, rather than left open: refusing is right.** Vulkan
  makes an explicit over-long `mipLevelCount`
  `VUID-VkImageViewCreateInfo-subresourceRange-01478` and WebGPU makes it a
  validation error, so the two APIs this project actually exercises both call it
  invalid; and the seam already has `ImageSubresourceRange::ALL` for the
  legitimate "the rest of them" case, which is what a caller who does not know
  the count should be reaching for. Clamping only conceals a caller's arithmetic
  bug. The clamp on the two deferred backends is therefore a divergence from the
  contract, left alone because they are deferred — not an alternative reading of
  it. Whoever un-defers them deletes both `resolve_count`s and lets the seam
  answer.

- **`crcbl-vk` has no unit-level test for this rule.** Its `mod tests` holds
  only pure functions and the harness lives in `crates/crcbl-vk/tests/`, so the
  evidence that the vk path enforces it at all is the agnostic suite plus
  deliberate sabotage runs. That is real evidence but it is not a standing guard
  on the vk call site itself.

## Decision: should `crcbl-webgpu`'s encoder see device state? (2026-08-24)

**DECIDED 2026-09-06 — option B, give the encoder a handle on the device's
tables**, superseding the 2026-08-30 "leave it". An `Arc<DeviceState>` holding
the existing maps, cloned into the encoder at `create_command_encoder`, its
tables behind an `RwLock` and read-locked per recorded call — which is the hub
shape `wgpu-core` already uses for exactly this. It is the only option that
makes the seam's rules mean the same thing on every backend, which is what the
exhaustive `Capability` enum and the agnostic suites exist for. What it
schedules: the shared-state change on every recording method of that backend,
and a measurement of the per-recorded-call read lock against the browser gate's
frame timing **before** the slice is accepted. Option C — checking in
`web/engine/gpu-replay.js` — stays refused.

The two seam rules that are blocked until it lands, and which it closes:

- **The indirect-draw bound.** `draw_indirect` calls
  `crcbl_hal::indirect::check_layout` (offset and stride) and cannot call
  `plan_structures`, which needs the args buffer's length. Every other backend
  checks the bound.
- **Dynamic-offset alignment and count.** `bind_group` receives the offsets and
  the `PipelineLayoutHandle`, but resolving which of the layout's bindings are
  dynamic needs the `layouts` map. `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` all
  check both; the null backend does as of this slice.

Neither is currently a `parity_blockers()` row, because neither is a capability
divergence — the call works, it is the _checking_ that happens elsewhere.

The three options as they were argued are in `docs/notes/backends.md` under this
heading.

## `apps/orbit` — what the first slice left (2026-08-24)

`docs/plan/sample/06-orbit.md`'s milestones 1 and 2 are built: the ascent, the
orbit, timewarp with its auto-drop, an autopilot that flies the whole thing so a
browser page shows a flight to a visitor who never presses a key, and a map view
with the flight instruments over it. What that leaves:

- **The bodies are a map, not a scene.** The plan's scope says "the bodies and
  the rocket are 3D and stay 3D; the 2D layer over them is sprites, not
  hand-placed quads". Today the planet, its atmosphere, the trajectory and the
  ship are all `DrawList` rectangles in `apps/orbit/src/page.rs`, drawn
  orthographically in the orbital plane. Nothing is 3D and nothing is a sprite,
  so the sample is currently **not** meeting sample rule 11 either. Both are the
  next milestone and both want the same thing first: a sphere mesh and a camera,
  which `apps/quarry` and `apps/lantern` already have working examples of.

- **The moon exists and nothing goes there.** `Flight::new` builds the moon's
  frame with its Laplace sphere of influence, and `cross_boundaries` would hand
  the ship over on a crossing, but the autopilot stops once the orbit is made
  and no test flies a transfer. Milestone 3 is the transfer, and what it needs
  on top of what is here is a way to _aim_: a target marker and a
  closest-approach readout, or the sample is a matter of luck. The frame
  machinery underneath it is tested in `crcbl-phys`.

- **Landing is a radius test, not a contact.** `touch_down` compares the
  altitude with the body's radius and calls anything under `LANDING_SPEED` a
  landing. The plan's milestone 1 wants "landing legs = swept capsule contacts
  with terrain" through L0's CCD, which `crcbl-phys` already has
  (`swept_sphere_vs_*`, `Bvh`), and there is no terrain patch to sweep against
  yet.

- **Not verified: the flight over very long timewarp.** The tests fly a few
  minutes of simulated time. `crcbl-phys` proves the propagator itself over ten
  thousand revolutions, but nothing has run _this sample_ at ×1000 for long
  enough to say the frame hierarchy, the fuel and the phase logic survive it.

## `apps/options` — what the first slice left (2026-08-28)

Options' milestone 1 is built: six faders over the `[engine.audio]` buses, three
of them on cues from `apps/options/src/audio.rs`, a `SAVE` that writes the user
layer and says where it went, a `RESET` to unity, and a start that places the
faders — and the mixer — from the player's own file. `menu::menus`,
`app::Screen` and `audio::Audio` are the whole sample. What that leaves:

- **Nobody has listened to it.** The gain stage is asserted rather than heard:
  `pulling_the_music_bus_down_makes_the_mix_quieter` in
  `apps/options/src/audio.rs` measures a block of the mix at two gains, which is
  as far as a test can take the plan's "independently audible". What no check
  covers is whether the three cues are _distinguishable_ by ear, whether the
  drone is tolerable to sit in front of, and whether the detent click lands at a
  sensible rate under a real pointer drag — all of which are one run of
  `cargo run -p options` on a machine with a device, and none of which has
  happened.

- **The browser gate asserts nothing about audio, for any demo.** Every page
  starts the worklet from `web/engine/demo.js`, and `web/tools/browser-e2e.mjs`
  has no audio check in any `EXPECTATIONS` row — so options' cues, which are now
  the sample's subject, are unverified in the browser even though the round trip
  beside them is gated on every push. `demo.js` already exposes an `audio` stat
  through the status object (`renderRate`, `engineUnderruns` among others), so
  the cheapest shape is a group check that reads it back and requires the render
  rate to be moving. Whether a page that has taken no user gesture can start its
  `AudioContext` under CDP at all is the thing to establish first: if it cannot,
  the honest check is that the demo reports a suspended context rather than an
  error.

- **The `Nowhere` case has never been reached on a real platform.** The round
  trip itself is gated in a browser as of 2026-08-28 — `EXPECTED.settings` in
  `web/tools/browser-e2e.mjs` nudges a fader with `ArrowLeft`, saves, finds
  `settings.toml` in the OPFS root, reloads onto the saved gain and then wipes
  the store and requires unity back. What that block never sees is a page with
  **no store installed at all**, which is `SaveState::Nowhere` and the failure
  the plan calls the easy one to get wrong: the settings silently do not persist
  and the screen is the only thing that can say so.

  Reaching it needs a page whose shim skips the OPFS backend, which nothing on
  the site does — every demo's `prepare()` installs both. (`restoreOpfs` in
  `web/engine/storage.js` is the call; there is no `installOpfs`.) The cheapest
  shape is a query parameter the options shim reads, in the way
  `web/demos/breach/main.js` reads `?map=`, since the gate already navigates
  with one to boot a second configuration.

- **Resolution still has no settings row.** Display mode and present mode have
  rows since 2026-10-05, applied through the engine's confirm prompt — see
  [the confirm prompt's gaps](backlog/settings-layers-and-confirm-gaps.md) — but
  no shell can resize a live window, so a resolution row would claim a result it
  cannot produce.

- **Coverage gap: nothing restarts.** The round trip is covered by the tests in
  `apps/options/src/app.rs` over `MemoryStorage`, which is what
  `SettingsSource::Source` resolves. No test quits the binary and relaunches it
  against a platform config directory — the same gap the entry above records for
  `with_platform_storage`'s two platform arms, reached from the other side. A
  human running `cargo run -p options` twice is currently the only check that
  the native path writes where it reads.

- **The five catalogue keys nothing reads have no row, and the plan's exit
  criterion wants them on the screen, labelled (2026-09-24, re-read
  2026-10-05).** `crcbl::settings::catalogue` marks `NAMED_VIDEO_KEYS` —
  monitor, resolution, brightness, HDR output and field of view — as
  `KeyStatus::Named`, and `apps/options` lays out no row for any of them
  (verified 2026-10-05 against `NAMED_VIDEO_KEYS` in
  `crates/crcbl/src/settings/key_catalogue.rs` and `menu::menus`). The criterion
  reads "every key in the settings catalogue appears on the screen, and any key
  with no reader is labelled as such". **Decided 2026-09-25: hold each key back
  until its reader lands**, and read the criterion's "labelled" as met by the
  catalogue's `KeyStatus::Named`, which `crcbl settings list` can show, rather
  than by dead rows. A row that cannot be applied and observed is what the
  screen's own rule refuses. The two options were: a read-only row per `Named`
  key captioned as read by nothing — which satisfies the criterion and is
  honest, but puts controls on the screen that do nothing — or holding each key
  back until its reader lands, which is what the screen does today and what the
  rule against rows that cannot be applied and observed argues for. The
  resolution bullet above is one of the five either way.

- **"Every key" is not enumerated end to end by a headless run.** The criterion
  asks that a headless run can set every key and dump the resulting file.
  `crcbl settings set` and `list` do it for any key a caller names, and
  `crcbl::settings::catalogue` is the enumeration, but nothing walks the one
  with the other: `list` dumps the player's file, not the catalogue. **What it
  would take:** a test (or a `list --catalogue` mode) that sets each `Read` key
  of `catalogue()` through the settings command, dumps the file and asserts
  every key is there, with the `Named` keys refused as `crcbl::settings::apply`
  already refuses them.

- **Milestone 4's browser half is the `Nowhere` case above, and its audio half
  the two listening bullets at the top of this list**; nothing else of the
  plan's milestone 4 is open.

## World-anchored debug text is not built (2026-08-31)

**Deliberately out of scope** of the debug draw layer that landed the same day.
The UI plan's debug item 5 named "lines, boxes, spheres, frusta and
world-anchored text" (item 5 in `docs/notes/tooling.md`'s _What the deleted
07-ui-debug plan left behind_); `crcbl_render::debug_draw` is the first four and
nothing of the fifth. There is no stub: the module's header says so and
`DebugDraw` has no text method to mistake for one.

**Why it was split off.** Text needs a glyph atlas and a rasteriser seam, and
the workspace has exactly one — `crcbl_ui::text::FontAtlas`, uploaded and
sampled by `crcbl_render::ui_pass`. A second consumer of that atlas means a
second bind group, a second pipeline with a sampled image in it, a quad
expansion in the vertex stage, and a `.slang` that is no longer one entry-point
pair over a line list.

**What it would take.** A second pipeline over the same immediate-mode buffer
pattern; a decision this slice did not have to make — does world-anchored text
scale with distance or stay a fixed pixel size, both legitimate and each a
different vertex stage; and a home for the atlas upload that both consumers can
reach, which is the real coupling.

**Blocks.** Any overlay that has to name something in the world rather than
outline it: per-cluster error figures, a light's name beside its reach, a
joint's index on a skeleton. Nothing shipping.

## The debug draw layer's console switch is one bit, not a category set (2026-08-31)

`r_debug_draw` is a single `bool`, while the UI plan's debug item 5 wanted
controls per category ("AABBs, system overlays") per system. No system appends
to the buffer yet, so a category enum and filter today would be an interface
with one implementation and a parameter every call site passes the same value
for. The switch is declared through the per-crate table seam, so a category
variable joins `crcbl_render::console_table` beside it and the gather does not
change.

**What splits it:** two systems appending and someone wanting one without the
other. Then a category on the append, a bitset in place of the bool, and the
filter applied where `begin_frame` decides what to upload — already one place.
The buffer would store the category per segment or segregate it into runs; a run
per category is cheaper and keeps the draw one call per category.

## The debug draw layer's `depth_write: false` is guarded only by Vulkan validation (2026-08-31)

**A coverage gap, found while sabotaging the depth test.**
`crcbl_render::debug_draw`'s pipeline sets `depth_write: false` and the comment
beside it says an overlay must not occlude anything drawn after it.

Setting it to `true` was tried on 2026-08-31 and **no assertion anywhere catches
it**: every test in the mesh e2e suite still passes and the picture does not
change, because the only passes after this one either ignore depth (the tonemap)
or read it (the ground grid, off in these frames). What does catch it is the
Vulkan validation layer, through the check `crates/crcbl/tests/run-mesh-e2e.sh`
already runs over its own log — the runner exits non-zero on
`VUID-vkCmdDraw-None-06886`, once per drawing test, because
`PassBuilder::depth_read` puts the attachment in a read-only layout.

**That guard is real and it is Vulkan only.** CI's lavapipe and hardware legs
report it; the D3D12, Metal and WebGPU legs would not, and no assertion in the
tree would either. No assertion was added, because there is no observable to
assert against until something is drawn after this pass that depth-tests, and
writing an assertion that has not been seen fail is what this repo refuses.

**When it becomes checkable.** The moment a second world-space overlay is
recorded after this one — a second debug-draw category, or the ground grid
switched on in a frame that also appends — a segment that wrote depth would
occlude it, and that is a texel comparison of exactly the shape
`a_segment_behind_a_surface_is_hidden_and_one_in_front_is_not` already has.

## The debug draw layer is unpriced in a browser (2026-08-31)

**A coverage gap, stated as one.** The pricing rule asks for the desktop
adapter, lavapipe _and_ the browser. The first two are in
`docs/notes/rendering.md` (_What the deleted 43-render-standards plan left
behind_, row (e)); the third is missing, because the price test runs under the
mesh-e2e runner, which has no browser leg, and no demo appends a segment yet —
so there is nothing for the browser gate to time.

**What it would take.** A caller. The first system that appends its own geometry
gives the browser gate something to measure, and `PassStats` already reports the
pass by name there. The cascade overlay used to be named here as the obvious
candidate; it landed 2026-09-04 as a fragment-stage tint — `DebugView::Cascades`
— and appends no segments at all, so it is not one.

## The viewer's skeleton overlay still projects by hand (2026-08-24, narrowed 2026-08-31)

The world-space half of this shipped on 2026-08-31 as
`crcbl_render::debug_draw`: a pass that transforms segments by the camera and
depth-tests them against the geometry they annotate, which is what the physics
debug suite's contacts, sweeps, fat AABBs, BVH bounds and islands were waiting
for (_Physics debug suite: draw, scrub, query visualiser_). What is left is its
**callers**.

`apps/viewer`'s skeleton overlay is the one that already exists and still does
it the old way: it projects each joint to screen by hand and strokes the bones
with the UI-space polyline, so a joint behind the mesh draws in front of it and
the projection is the viewer's own copy of what the camera already does. Moving
it to `DebugDraw::line` removes both, and is one caller's change.

**The triangle-expansion suggestion was considered and not taken.** The old
entry argued that thin hardware lines are one pixel wide and not uniformly
supported, so `push_stroke`'s expansion should be lifted out of the UI. The
layer that landed draws `PrimitiveTopology::LineList` instead — every backend on
the seam maps it, a one-pixel line is what every debug overlay in the industry
draws, and expansion would have meant a width in world or screen units, a
miter/round decision at every joint, and four vertices where there are two. If a
caller ever needs a thick world-space line, that is the argument to revisit, and
`push_stroke` is still the thing to lift.

## Session hand-off, 2026-09-25: where things stand

- **The plan clean-up is done.** Every plan at least about half built was folded
  away on 2026-09-24/25: its binding rules went to a "What the deleted NN-name
  plan left behind" section in `docs/notes/*.md`, its unbuilt work into this
  file, and its row in `docs/plan/00-overview.md` (or the samples index) is
  marked ✅ or ◐. The plans left in `docs/plan/` are the mostly-unbuilt ones,
  each with its status line corrected: the stage and topic documents 08, 09
  (deferred), 16, 18 (an index), 20, 21, 22, 24, 26–35, 37, 38, 53–59, and the
  sample documents 04, 06, 07, 08, 09, 10, 11, 15, 17, 21, 22, 23 and 25. Fold
  one when about half of it is built.
- **`GpuContext` honours `CRCBL_ADAPTER`** (landed 2026-09-25 from branch
  `wip/gpucontext-adapter-pin`, `d105de02`, which is superseded and can be
  deleted). What is left is in "`apps/quarry`'s mesh-path goldens have no local
  dx12 run", and the WARP windowed timing is under "What the Win32 backend has
  and has not been run against", "No sample-level pass in CI".
- **The owner decisions listed here were taken 2026-09-25**, each recorded as
  "Decided 2026-09-25" in its entry with the reason. Kept as they are: the split
  rotation rule, substep-scaled group stiffness, islands sleeping at any depth,
  the Tower room's two systems, the dx12 mesh flags withheld, the scrolled
  `Menu` at its minimum size, the fixed-view sheen riding on reflections, no
  windowed WARP CI step, and `apps/options` holding back the keys nothing reads.
  Accepted: the widened physics test bounds, and Steam's own encryption as
  meeting the every-packet-sealed rule. Every one marked to build has shipped,
  the farthest-point sleep check last. The rest of this file's open decisions
  were taken the same day, each marked "Decided 2026-09-25" where it stands; the
  ones left to the owner are those that add a crates.io dependency
  (`unicode-segmentation`, a browser clock, `wasmtime`/`wasmi`, `linkme`) or
  cannot be taken back (cutting `v0.1.0`), each marked "Left to the owner".
  glam's bump is in the first-priority dependency entry at the top.
- **EW (the game session) is the engine's main consumer.** Its asks through
  2026-09-25 are all landed: body sleep restore, icon views (transparent, BGRA
  atlas, no-shadow, fixed lighting with an environment sheen), the frame ring
  fix, ActionMap (cancel, suppress, release double taps, scroll chords that
  respect enabled, modal and global contexts), registered fonts, Menu
  captions/fit/scroll, ellipsis and `Ui::text`, glyph runs carrying text,
  `Grid::can_move_within`, grid_drag turn/in-place drop/rectangular cells, and
  the prone fit check and crawl. Owed to it next, in this order: the prone turn
  sweep and stance switch ([lying capsule](backlog/phys-lying-capsule-gaps.md)).
  Its three asks of 2026-09-25 shipped the same day: rebind persistence
  (`Binding`'s text form and `ActionMap::overrides`/`apply_overrides`), pad
  chords (`Binding::PadChord`) and a scrolled grid (`CellGrid::window`).
- **Process:** push only after the previous push's CI and Pages finish (the
  concurrency group cancels older runs, and EW pins only green commits); run
  CI's exact wasm32 rustdoc and `tools/check-wrapped-strings.sh` before pushing;
  format markdown with `npx --yes prettier@3.8.3`, CI's pin. The two known CI
  flakes are the WARP grass readback timeout and the Pages browser waits (entry
  "Cold-cache native readback", and [flaky tests](backlog/ci-flaky-tests.md)).
- **Steamworks is merged** (`13999937`); the `steam-sdk` branch and its worktree
  under `.claude/worktrees/` are no longer needed.

## EW's engine-port audit: three gaps crcbl does not cover (2026-09-22)

EW audited its reusable features against crcbl `c9b45000`'s public API (EW
`docs/backlog.md`, section "Port proven reusable EW features into crcbl", EW
commit `eccc3f6`). Not started; recorded for triage. EW's own list also named
the `Mixer` voice budget and the typed grid drag/drop hoist, which this backlog
already carries.

- **Compound queries shipped and EW migrated (EW `9008a65`); two findings
  remain.** `crcbl_phys::AabbCompound` (`ray_cast`, `closest_point`,
  `closest_points`) and `Aabb::closest_point` landed 2026-09-23; EW's
  interaction ray, corpse contact (on `closest_points`) and item validation (on
  `CompoundShape::from_aabbs`) use them, per EW's report of 2026-09-24. Found
  while porting, read from the code and not run, and left alone because each
  changes behaviour: `query::ray_vs_aabb` with a zero direction from inside a
  box yields a `NaN` point (`t = +inf`); `query::sphere_overlaps_aabb` panicked
  on a `NaN` box corner (`f64::clamp` asserts) — it is answered by
  `sphere_overlap_vs_aabb` since 2026-10-05, and what that does with a `NaN`
  corner has not been re-checked. `AabbCompound` has no sweeps or shape
  overlaps, which EW did not ask for; a compound in the query world
  (`PhysicsWorld::add_compound`) has both, part by part.
- **Two-bone IK shipped; EW's migration is parked on EW's side.**
  `crcbl_anim::{rotate_joint, solve_two_bone}` landed 2026-09-23 with EW's
  argument order, returning `IkError` (the validation choices are in the `ik`
  module docs). EW's port sits on EW branch `ik-migration`, waiting on EW's
  owner to accept one test tolerance
  (`ai_case_inherits_the_shared_controllers_world_velocity`, 4.6e-6 against 2e-6
  after the float-rounding change); nothing is owed from crcbl. Behaviour
  change: `solve_two_bone` extends fully to an unreachable target, where EW
  stopped `REACH_MARGIN_M` short. Not done: look-at, per-call weights (the
  caller blends poses), and a solve result reporting reached / clamped / folded,
  which EW's `reach_support_shoulder` could use but has not asked for. Not
  verified: EW's authored rigs under the port, and whether they carry
  non-uniform scale above a turned joint, which is now refused with
  `NonConformalFrame`.
- **Scene instance bounds shipped; EW's migration remains.**
  `SceneDesc::instance_bounds(&instances, root)` and
  `instance_parts(&instances)` landed 2026-09-23 in `crcbl-render`, folding the
  placed vertices (not the looser abs-matrix box, which would float EW's surface
  placement) into `f32` `crcbl_render::Aabb`, refusing a non-finite placed
  vertex with `SceneBoundsError` naming the instance. `Aabb::from_points` still
  skips `NaN`, deliberately, for culling. EW migrated (its `bounds` and
  `collision_parts` adapt them, keeping `MIN_HALF_EXTENT_M`), per EW's report of
  2026-09-24. Behaviour change: a part whose mesh has no vertices is
  `EmptyPart { instance }`. Found since:
  `cargo clippy -p crcbl-render --all-targets --target wasm32-unknown-unknown`
  fails with 50 errors because the crate's tests call `Instance::create_device`,
  which is native-only by design (the unused-`Instance` warnings follow from
  that). Being fixed by gating those test modules `not(target_arch = "wasm32")`;
  CI's wasm32 job lints without `--all-targets`, so CI never saw it.

Not verified from the crcbl side beyond EW's report: the absence claims were
EW's reading of the public API.

**EW's prioritised request list, 2026-09-22.** EW sent the full list of engine
needs, with the three above as P1 (EW code that would move here and be deleted
there: 17, 8 and 10 call sites). The rest:

- **P2, already carried here:** the `Mixer` voice budget with priority and
  stealing under one lock (EW caps at 32 in `ClientAudio::play`, like
  `apps/horde`), and the typed grid drag/drop hoist.
- **P2: the non-moving ground probe shipped; EW's migration and one suspected EW
  bug remain.** `CharacterController::probe_ground` / `probe_ground_at` (a
  `GroundProbe` of contact, distance and walkable) landed 2026-09-23 on the same
  sweep the settle step uses. EW should replace the hand-built sweep in
  `PlayerController::supports_grounded_action` with
  `probe_ground(world, skin_width * ACTION_SUPPORT_PROBE_SKINS)`, keeping its
  airborne check. EW's foot probes (`probe_foot_contacts`) are vertical rays, a
  different query that `PhysicsWorld::cast_ray_excluding` already serves, so no
  controller API was added for them. They call `world.cast_ray`, which does not
  skip the character's own collider; EW checked on 2026-09-23 that no character
  capsule is resident when they run (`begin_character_collision` /
  `end_character_collision` scope each capsule to its movement step), so this is
  safe until EW keeps capsules across the tick, at which point the rays need
  `cast_ray_excluding`.
- **P2, runtime half landed: GPU-rendered images as sprites, through an atlas.**
  `SpriteRenderer::create_atlas` / `allocate_slot` / `add_slot_copies` /
  `free_slot` (2026-09-23): a rendered image is copied into a fixed-size cell;
  `free_slot` destroys nothing and is safe while frames that sampled the cell
  are in flight (the refill is queue-ordered after them); a full atlas is
  `SheetError::AtlasFull`, a freed slot `StaleSlot`. The icon cache stays EW's,
  as agreed. Still open:
  - The render half landed 2026-09-24: a `ViewDesc::transparent()` view
    (`ViewBackground::Transparent`) renders coverage alpha, straight, with no
    sky; `AtlasDesc::format` takes `Bgra8UnormSrgb` as well as `Rgba8UnormSrgb`
    (`ATLAS_FORMATS`), so a swapchain-format view copies in; and
    `ForwardRenderer::set_instance_casts_shadow` keeps an icon instance out of
    every shadow cull. EW wires the icon cache. What it left open:
    - FXAA and CMAA2 are refused on a transparent view (`create_view` returns
      `HalError::InvalidDescriptor`), because both blend edges with the
      transparent black beside them; a transparent view has hard edges.
    - Straight alpha leaves empty texels transparent black, so an icon magnified
      with linear filtering fringes dark at its silhouette. Only 1:1 pixel
      sampling is tested. Premultiplied output, or a dilated edge, would fix it;
      nothing asks yet.
    - Bloom glow past a silhouette and volumetric fog over the background are
      dropped where coverage is zero; only bloom's alpha is tested.
    - `mesh.slang` now writes lit alpha 1 instead of the material's albedo
      alpha, and `water.slang` writes `max(behind alpha, fade)`. Neither is
      checked by colour: no test draws a sub-one-alpha material or water into a
      transparent view.
    - `capture_probe_visibility` still sees no-shadow instances, so an icon
      model placed before a probe capture lands in it.
    - A transparent view ignores `render_scale` and auto-exposure is left out of
      `ViewDesc::transparent()` (it would meter the empty background).
    - Found while testing it, not caused by it: the vk render-golden suite hit
      access violations (`0xc0000005`) in 7 and then 19 different tests at the
      default thread count on this machine's RX 7900 XTX, with validation errors
      about freeing a command pool still in use; every one passes alone, and the
      suite passes whole at `--test-threads 2`. No baseline from before the
      change was taken, so it is unattributed.
  - Only same-queue ordering is claimed; a copy on another queue would need a
    semaphore nothing records.
  - A `Sprite` carries UVs, not a slot, so drawing a freed slot's UVs is not
    detected.
  - Considered and declined: sampling the target directly, which ties its
    lifetime to the frame ring.
  - The in-flight e2e reads back correct pixels but cannot force the GPU race;
    its guard is the recorder test showing a free destroys no image.
  - Not run on Metal or WebGPU.
  - `write_slot` (host pixels straight into a cell, 2026-09-23) stages one
    buffer and one copy pass per call; a batched `write_slots` would cut both if
    EW fills many icons a frame. Nothing needs it yet.
- **P3: gamepad backends** (evdev first for the Steam Deck, then XInput and
  GameController) and a tap/double-tap/hold evaluator — both already in "Input:
  patterns, RON bindings, rebind persistence and every gamepad backend". EW has
  a backend-neutral adapter waiting (`src/gamepad_input.rs`).
- **P3: contact solver rungs 2–3** (box-box, compounds, sleeping), engine-led;
  EW's consumer is `src/item_motion.rs`.

Order agreed with EW: the Windows backlog goal in progress first, then P1 in the
order listed, then P2. The EW sources named here are EW's, not crcbl's; read
them in EW before porting.

## `curve25519-dalek` 5.1.0 fails to compile on its avx512 backend (2026-12-14)

Found while moving past RUSTSEC-2026-0620. Source-read only; no build was run.

`src/backend/vector/scalar_mul/vartime_triple_base.rs` (new in 5.1.0, upstream
PR #858) imports `ifma::constants::BASEPOINT_ODD_LOOKUP_TABLE` under
`#[for_target_feature("avx512ifma")]` with no
`#[cfg(feature = "precomputed-tables")]`; the sibling `vartime_double_base.rs`
gates it. The derive macro keeps the `use` in the `spec_avx512ifma_avx512vl`
module, so a build without the feature fails with E0432.

`build.rs` picks the avx512 backend on x86_64 with rustc 1.89 or newer when the
compile-time target features include `avx512ifma` and `avx512vl` (for example
`-C target-cpu=native` on such a CPU), or with
`--cfg curve25519_dalek_backend="avx512"`. The workspace deliberately drops
`precomputed-tables` (`x25519-dalek` has `default-features = false`).

- CI is not affected: no `target-cpu` or avx512 flags anywhere.
- Affected: a developer `target-cpu=native` build on an avx512ifma CPU, and
  downstream users of the published crates. Fresh resolves already pick 5.1.0,
  so the lockfile bump did not introduce it.

Options, the owner's call:

- (a) Enable `x25519-dalek`'s `precomputed-tables` feature. Reverses the
  documented size trade-off in the workspace `Cargo.toml`.
- (b) Document "no `target-cpu=native` until upstream gates the import", and
  optionally add a CI build of `crcbl-net` with
  `-C target-feature=+avx512ifma,+avx512vl` to catch it.
- (c) Report upstream (a one-line cfg fix) and take 5.1.1 when released.

Also: the workspace's `sha2` floor ("0.11.2") still lets a downstream resolve a
yanked version. Raising it is optional and the owner's call.

## `cargo test -p crcbl-vk --lib` deadlocks in one process (2026-12-22)

The tests of `crates/crcbl-vk/src/loader.rs` take the process-wide `LOADER`
lock, and under plain `cargo test` they share it. nextest, which CI runs, gives
each test its own process and passes 180 of 180, so CI never sees this.

- **How:** `shared_calls_do_not_wait_for_each_other` holds a shared guard until
  a second shared call on another thread returns. If another test asks for the
  exclusive lock in between, `std`'s `RwLock` makes the second shared call wait
  behind that writer, and the writer waits for the first guard. The writers are
  `an_exclusive_call_waits_for_a_shared_one` and
  `opening_the_backend_never_panics_whatever_the_machine_has`. The mechanism is
  from reading; the hang itself was seen, once for five hours and again under a
  300 s timeout.
- **The library is not known to be affected:** the module's rule is that no
  thread asks for the lock while it holds it, and only the test breaks it, by
  waiting on another thread's call.
- **Fix:** give the loader tests a lock of their own (pass the lock to
  `exclusive` and `shared`, or serialize the tests). Until then, use
  `cargo nextest run -p crcbl-vk`.

## `SharedGpu::open` leaks its surface when `Presenter::finish` fails (2026-12-23)

`SharedGpu::open` makes a surface and passes it to `Presenter::finish`. `finish`
returns on a failed `create_swapchain` or `create_semaphore` without destroying
it, and the shared instance lives on, so nothing else does. When the semaphore
fails, the swapchain is left too.

`Presenter::start_device` also returns without `destroy_surface` when
`swapchain_config` or `request_device` fails. The native backends leak nothing
there, since the instance is dropped and takes what is left (read in
`crcbl-vk`). On WebGPU nothing sends `DestroySurface`, so the replayer keeps its
canvas context.

Read from the code, not reproduced. Slice E15 of
[plan 65](plan/65-file-splits-engine.md) cuts `start_device` and keeps its
behaviour, so each of these is a change of its own.

## Duplicated helpers across the GPU backends (2026-12-23)

Found while planning the file splits
([plan 66](plan/66-file-splits-native-gpu.md)) and left out of it: a move
changes no behaviour and adds no public item.

- `resolve_count`: `crcbl-dx12` and `crcbl-mtl` each carry a clamping form of
  the private one in `crcbl-hal`'s `resource.rs`.
- `next_owner_id`: one each in the Vulkan, D3D12, Metal and null backends.
- The handle tag, stamp and lookup functions: `crcbl-dx12`'s `handle.rs`, and
  their twins in the `device.rs` of `crcbl-vk` and `crcbl-mtl`.

Sharing them is a refactor of its own, after plan 66's moves, and adds public
items to `crcbl-hal`.
