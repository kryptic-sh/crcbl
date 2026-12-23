# Backlog

Being moved to [backlog/](backlog/README.md), part by part; what is still here
has not been moved.

What was raised and not finished. A changelog says what shipped; this says what
did not, and why. Delete an entry when it ships — `git log` is the history.

## The services and content plans — what the seven still owe

`docs/plan/00-overview.md`, the audio and persistence plans (since folded; see
_Audio_ and _Persistence_ below), the netcode plan (since folded; see _Netcode_
below), `27-auth.md`, `32-voip.md` and `34-inventory.md` were audited against
the tree on 2026-08-27. Three entries below need a decision rather than work,
and two of them point at richer entries this file already carries rather than
restating them.

## Overview (`docs/plan/00-overview.md`)

### Render scale is writable, and no shell does the resample (2026-08-28)

**Mostly built.** The renderer half landed on 2026-08-27
(`ForwardRenderer::set_render_scale`, `MIN_RENDER_SCALE`, and
`shaders/upscale.slang` reconstructing the internal target after the tonemap and
FXAA), and the settings half on 2026-08-28: `crcbl::settings::RENDER_SCALE_KEY`
under `[engine.video]`, `VideoSettings` carrying it beside the effect bits,
`GpuContext::render_scale`, and `apps/viewer` handing it to the renderer at
build and across a reload.

**The key became writable on 2026-08-28**: `crcbl::settings::set_render_scale`
clamps to `MIN_RENDER_SCALE..=1.0` on the way in, and `SettingsSource::save`
puts it back where `open` read it. `apps/options`' `RENDER SCALE` slider is the
caller.

And **no `Shell` carries a render-scale request**, so a compositor that
advertises `ShellCaps::HW_UPSCALE` cannot do the resample for free instead of
the shader; that is a decision above `crcbl-shell` and is not needed for the
settings menu.

The two window modes do exist in `crcbl-shell` (windowed and borderless on a
named monitor). The fractional scale `crcbl-shell` handles is the compositor's
HiDPI factor — a different quantity, and mistaking it for this is how the
overview got optimistic about this row once already.

**What it blocks:** the MVP feature row "Own windowing (2 modes, render scale)".
The resolution slider in the settings-menu work is no longer blocked here — the
renderer answers it, the read reaches a sample, and a slider can now save — but
nothing draws the slider.

### Wasm game modules: no `crcbl-mod`, no host (2026-08-27)

**Not built at all.** The `crates/` tree has no `crcbl-mod`, and no manifest in
the workspace depends on `wasmtime`. Every app in `apps/` is a static Rust
binary linked against `crcbl`, so the "one API, two bindings" claim has only
ever had one binding exercised.

**What it would take:** the flat FFI ABI from topic 16, a static binding proved
by converting one existing sample to it, then the wasm host behind a seam. The
static-first order matters: a dual binding whose static half was never used is a
design nobody has tested.

**What it blocks:** hot reload, sandboxed modding, and the claim that the engine
owns all module state — none of which any sample demonstrates.

### RON is read and written by `crcbl_render::stack`; what still has no RON file (2026-08-27, updated 2026-09-06)

**The reader and the writer exist.** The `ron` crate is a workspace dependency,
`crcbl_render::stack::CameraStack` parses a file and writes it back
deterministically — `from_ron` names the line, the column and the offending
field; `to_ron` pins the newline so a Windows host emits the same bytes — and
`apps/lantern/assets/camera.ron` is the tree's first `.ron` file. That closes
the decision this entry opened: adopting the crate rather than writing a reader,
and the deterministic writer the scene format needs came with it rather than
being the part that was not free. The TOML half of the format rule was already
built (`crcbl-store`'s `settings.rs` through the `toml` crate).

**What still has no RON file**, which is what is left of this entry — two
features across two documents, each with its own entry here:

- `crcbl audio render`'s script input (`crcbl sim --input script.ron`, topic
  13),
- topic 20's RON effect assets.

The `.scn/` scene format came off this list on 2026-09-07: `crcbl_scene::scn` is
the schema, with the same "one type, one file shape" property `CameraStack` has,
and it answers the question this entry left open about document order for a
graph rather than a struct — the order is the manifest for files, struct order
for fields, and `SceneEntityId` order for rows, all three of them properties of
the file rather than of the run that wrote it.

`crcbl save dump` and `save diff` came off it on 2026-10-05 without a RON file:
they print the save container as text and `--json`, and a sector's payload is
its game's own binary encoding, which nothing decodes
(_`crcbl save list|dump|diff|restore`_).

Neither of the remaining two is blocked on a reader or on a writer. What each
still needs is its own schema.

### arena and mirrors do not exist, and towers' co-op exit criteria still cannot be met (2026-09-07)

**Five sample plans with no crate** (re-checked 2026-09-24). `apps/towers` was
built 2026-09-07 (milestone 1's solo slice), leaving `arena` and `mirrors`; the
samples planned on 2026-09-15 added `meadow`, `mane` and `relief`, which also
have a `docs/plan/sample/` document and no `apps/` directory.

**Why it belongs here too:** the exit criteria that name towers are the co-op
ones, and those are milestone 3's. Co-op over a LAN exists since 2026-10-01
(`towers --host`, `--join`, `--browse`), but the audio plan's "towers plays
creep/tower audio spatially in co-op" is still unmet — the sample ships silent —
and the persistence plan's "towers: save mid-wave, quit, resume — solo and
dedicated-server co-op" is unmet on both halves: there is no save and no
dedicated server (a towers host is always a player too). A reader checking "are
we done" against a built `apps/towers` needs that stated.

## Audio (from the deleted 13-audio plan, 2026-09-24)

The plan's rules — the cue grammar, the pure-DSP core, the six fixed buses and
their gain order, the two-layer audio keys, mono after the spatial chain, sound
as presentation, occlusion by raycast, goldens that pin a waveform — are in
`docs/notes/simulation.md` under _What the deleted 13-audio plan left behind_.
What it left unbuilt is below, with the
[bus wire slot](backlog/audio-event-has-no-bus.md) and the copied cue plumbing
under _`crcbl_audio::CueDeck`_.

### The mixer limiter (2026-08-27)

**The buses are built** — `crcbl_audio::mixer::Bus`, six of them with a gain
each — **and the limiter is not.**

**What it would take:** a soft-knee limiter on master, then mix snapshots on
top: named sets of bus gains (menu, gameplay) interpolated over time, which is
what ducking is. Ducking is a modulation of bus gains, so it needs no routing
graph. The `dynamic_range = "night"` setting (_Audio settings beyond the bus
gains_) is this limiter driven harder, and the overlay's "limiter activity"
meter reads it.

**What it blocks:** three consumers now, not one — P10's ducking and mix
snapshots, `32-voip.md`'s "mixer voice bus/ducking" slice, and any per-category
volume setting a settings screen would expose.

### Voice pool, priority and stealing (2026-08-27)

**Budget, priority and stealing are built (re-checked 2026-09-24); a pool and
distance-based stealing are not.** `Mixer::set_voice_budget` caps the voices
sounding at once (no cap is the default), `Voice::with_priority` ranks a voice,
and `Mixer::try_play` answers with a `PlayOutcome`: played, stole the
lowest-priority voice (the oldest among equals, equal priority stealing), or
refused. `refused_count` and `stolen_count` count the pressure. `apps/horde` is
the one app that sets a budget. Per-voice state is built too (cursor, varispeed
pitch, per-channel gains, L/R fractional delay lines), and a release list gives
a stopped or stolen voice a one-block fade instead of a click. The voices still
live in a plain growable `Vec<(VoiceId, Voice)>` behind a `Mutex`, and the
priority is the caller's number — nothing scores a voice by its distance or
loudness.

**What is left:** a distance- or audibility-aware steal score, if a sample shows
the caller's priority is not enough, and a fixed-capacity pool if the `Vec` ever
shows up in a profile.

**Trap for whoever does it:** `Mixer` documents that ids are monotonic and never
reused so a stale `VoiceId` can never name a later voice. A pool that recycles
slots must keep that, which means the id and the slot cannot be the same thing.

### ITD parameter smoothing and crossfaded delay lines (2026-08-27)

**Built (2026-11-04): the ITD, and level, pan and pitch with it.** The
2026-07-27 correction named three pieces: interpolated fractional delay,
per-block parameter smoothing, and crossfaded dual delay lines for large jumps
and ear swaps. `crcbl_audio::itd` now owns the delay lines and `VoiceItd`, and
`Mixer::set_mix` no longer steps a voice's delay: it moves over
`ITD_RAMP_FRAMES` output frames, a fixed length rather than a block, so where a
move is does not depend on how the device cuts blocks. A change of at most
`ITD_SWEEP_LIMIT` samples per ear sweeps the delay (a test holds that pair under
five cents of pitch bend). A larger change, or one that swaps which ear leads,
crossfades two taps of the same line, the old delay frozen and the new one
fading in, so it is never swept. A re-aim during a sweep starts from where the
sweep had got to; one during a crossfade waits for it to finish.
`Voice::with_mix` starts at its ITD with no move, and a constant ITD renders the
bits it did before (pinned by digests captured from the old mixer in
`itd::tests`).

Level, pan and pitch followed the same day (`crcbl_audio::mix_ramp`, `MixRamp`):
`set_mix` ramps volume, both channel gains and the pitch ratio linearly over
`ITD_RAMP_FRAMES` from the values the voice is at, each frame worked out from
the ramp's two ends as the occlusion ramp does. The ITD's length rather than one
of its own, so the level and time differences between the ears move together. A
pitch ramp changes the rate the playhead advances by each frame, and the
playhead now keeps its fraction of a frame between blocks; it was truncated at
every block boundary, which jumped every pitch ramp and played any voice that
does not advance a whole number of frames per block slightly flat (device rates
other than 48 kHz included). Re-sending an unchanged mix starts nothing, and
digests captured from the old mixer pin that (`mix_ramp::tests`). The release
fade of `Mixer::stop` and a steal is a separate factor on top and was left as it
is. `Mixer::set_bus_gain` ramps a bus's gain the same way
(`crcbl_audio::bus_ramp`): linearly over `ITD_RAMP_FRAMES` from the gain the bus
is at, a move mid-ramp starting from where it had got to, a gain set before the
first block taking effect at once, and an unchanged gain rendering the bits it
did before (digests in `bus_ramp::tests`). Nothing else ramped a bus gain: there
is no ducking yet (_The mixer limiter_).

**Unblocked:** the grammar-continuity property test under _Audio unit and
property tests the plan specifies_ (an orbiting emitter shows no pitch glide
beyond a stated cents bound) no longer waits on this.

### Audio's transcendentals and deny (2026-08-27, re-decided 2026-09-17)

The record behind this is in `docs/notes/simulation.md` under "The
transcendental policy is decided; the deny mechanism is not built". Shaders keep
the cooked tables of plan 43 §4. CPU determinism-bearing maths is constructed
in-engine (2026-09-17, superseding the 2026-09-06 `libm`-crate answer).
`crcbl-phys` has its deny (`crates/crcbl-phys/clippy.toml`); **`crcbl-audio` has
none**, and still calls `powf`, `sin`, `exp` and `cos`. What it would take:
route them through `crcbl_core::trig` and constructed `exp`/`powf` (owed above),
and give `crcbl-audio` its own `clippy.toml`, shown red before it is trusted.

**Evidence it matters, measured rather than argued:** the one golden buffer in
the tree started as a digest of every sample's `f32::to_bits` and CI failed it
on macOS _and_ on Windows the first time it ran. Windows is `x86_64` like the
Linux runner, which is what rules out an architecture cause and pins it on libm.

**What it blocks:** any cross-platform golden buffer that pins bytes rather than
a waveform.

### Occlusion (rule 5): built, and what it left (2026-10-06)

**Built.** `crcbl_audio::occlusion` (the sound half) and `crcbl::occlusion` (the
ray half), with `apps/puppet`'s two beacons as the consumer. Decided, and why:

- **The filter is a one-pole lowpass with the exact −3 dB coefficient**
  (`y = 2 − cos ω`, `b = y − √(y² − 1)`, `a = 1 − b`), then a gain. Not a
  biquad: a 6 dB/octave slope reads as "through a wall" with no resonance to
  tune. `cos` is `crcbl_core::trig::cos`, so the coefficient is the same bits on
  every target. Tested against the closed form at the cutoff and by a sine run
  through it, and for unity DC gain.
- **A new target ramps linearly over `OCCLUSION_RAMP_FRAMES` output frames**,
  each frame computed from the ramp's ends, so where a ramp is does not depend
  on block size (`a_ramp_is_the_same_however_the_blocks_are_cut`).
- **A clear voice is bit-identical to one from before**: at `Occlusion::CLEAR`
  the coefficient is exactly one and the filter passes the sample through
  instead of computing `y + 1·(x − y)`, which rounds. So no golden moves unless
  a game turns occlusion on
  (`a_clear_voice_is_bit_identical_to_one_never_occluded` pins it to the gain
  chain written out).
- **A collider's material is a side table in the umbrella**
  (`crcbl::occlusion::AcousticMaterials`, keyed by `ColliderId`, with a
  fallback), not a field or a generic tag on a `crcbl-phys` collider: physics
  has no business knowing about sound, and a tag would be carried by every
  physics caller for one consumer. Materials are game data; puppet fills its
  table from its surface rows by label (`crate::audio::material_of`), through
  the new `Map::world_with_ids`.
- **The combining rule: attenuations add, the lowest cutoff wins**
  (`Occlusion::through`), over every collider the ray crosses, each once, in the
  order crossed, up to `crcbl::occlusion::MAX_OCCLUDERS`. The walk re-casts past
  each hit excluding it, because `QueryFilter` excludes one collider at a time.
- **The ray budget counts casts, not voices**: `OcclusionTracker` spends at most
  its budget (`DEFAULT_OCCLUSION_RAYS_PER_FRAME`) a frame, round robin in
  tracking order, and begins a voice only while a whole walk's worth is left. A
  voice not reached keeps its last value.
- **The walk takes any filtered ray query** (`occlusion_between(cast, …)`), so
  `docs/plan/32-voip.md`'s world-voice audibility test — range plus occlusion,
  on the server — can cast the same walk through a `PhysicsWorld` (the tests
  do), rather than a second copy.

**The MVP exit criterion ("occlusion audible and material-distinct"): met in
code and tests, not by ear.** Audible: puppet's beacons are muffled behind the
mounds and come clear around them, and the mix measurably loses level
(`the_mounds_take_level_out_of_the_mix`). Material-distinct: every preset gives
a distinct cutoff and gain (`every_preset_gives_a_distinct_target`), the same
wall named as two materials occludes differently
(`two_materials_give_distinct_targets`), and puppet's two mounds muffle
differently from the spawn. **Not done: nobody has listened** — every check is
headless, and no audio was played to a device.

Left, and why:

- **`AcousticMaterial::density` is not read.** The preset schema names it, and
  it is what a mass-law transmission loss needs (surface mass is density times
  thickness), but a ray reports where it enters a collider and not where it
  leaves, so there is no thickness. It would take an exit point per hit — a
  reverse cast from the emitter end, or a ray query that reports both roots.
- **No sample tracks a moving emitter or replicated occluders.** Puppet's
  beacons stand still and its query world holds statics only; the tracker's
  `track` moves an emitter and the query world's `follow` moves replicas, both
  tested only in their crates.
- **No exclusion for the emitter's or the listener's own collider.** A sound
  raised on an entity with a collider, or an ear inside the local player's
  replica, would be occluded by itself. `occlusion_between` passes one exclusion
  per cast and uses it for the walk; a per-voice mask or an extra exclusion
  would be the fix when a sample needs it.
- **Puppet has no debug-panel row for occlusion**, so the browser gate cannot
  see it, and puppet's `HostedGame::set_bus_gain` is untested on a headless run
  (it has no audio there).
- **The gain's `powf`** is libm's, under _Audio's transcendentals and deny_.

### Golden audio buffers per sample, and `crcbl audio render` (2026-08-27)

**One golden exists; the criterion asks for one per sounding sample.**
`crates/crcbl-audio/tests/burst-reference.wav` pins asteroids' explosion,
compared frame by frame at a tolerance plus a separate total-energy assertion.
`apps/asteroids` and `apps/horde` both synthesise cues deterministically from
fixed seeds and neither has a golden; only `apps/breakout` mentions audio in a
test target at all.

**The e2e path the doc specifies does not exist:** `crcbl-cli`'s parser accepts
`new`, `run`, `build`, `screenshot`, `replay`, `crpix`, `lod`, `import`,
`bench`, `sim`, `settings` — `audio` exits 2 as unrecognized.

**What it would take:** per-sample goldens can be written today against each
sample's own synthesis without the CLI. The CLI verb needs a script input
format: RON, now that `ron` is a workspace dependency, in a schema nobody has
written yet.

**Trap:** pin the waveform at a tolerance and the energy separately, never the
bytes. A per-sample bound alone is blind to a small coherent drift spread over a
whole buffer; a bytes digest fails on macOS and Windows.

### Audio debug overlay, cue inspector, grammar trainer, music streaming (2026-08-27)

**Not built.** No audio overlay, no cue inspector, no grammar-trainer toggle, no
streaming decode. Scheduled P10 by the delivery table, so this is a record of
scope rather than a slip.

**What it blocks:** the blindfold exit criterion is stated as a measured bar
("≥90% accuracy after ~15 minutes of grammar-trainer practice") and the trainer
that would produce the measurement does not exist. The number in that criterion
has never been taken. **Music streaming** was to decode music incrementally
while SFX stay fully resident; Vorbis and Opus are post-MVP behind the decoder
seam. None of these has a sample asking for it yet.

### Audio settings beyond the bus gains (2026-09-24)

The audio plan named four more `[engine.audio]` keys, with domains, and nothing
reads any of them (verified 2026-09-24: none appears in any `.rs` file):

- **`output_device`**: a device **name**, absent meaning the system default,
  resolved by name with a fallback to the default and never by index (an index
  names a different device after a hotplug). `AudioStream::open` takes `cpal`'s
  `default_output_device`, and nothing enumerates devices.
- **`speaker_config`**: `mono` or `stereo`; stereo is the only rung the DSP has
  and surround is deliberately absent from the domain. Mono is an accessibility
  feature: sum to mono **after** the spatial chain, not by skipping it, or the
  ITD delay lines stop being exercised and the elevation cues go too. Rule 2's
  ITD and ILD collapse in mono while rules 3 and 4, pitch cues, survive; the
  grammar trainer should say which, and the sphere-sweep tests should cover it.
- **`dynamic_range`**: `full` or `night`. Night mode is the missing limiter
  (_The mixer limiter_) driven harder, so it waits on that.
- **`mute_on_focus_loss`**: `true` or `false`. The input side exists,
  `ShellEvent::Focus`.

None of these may be added to `crcbl::settings::catalogue` as `Read` before a
reader lands. The audio clamp chain has two layers only (the player's file and
the game's programmatic control), and an audio key is the value rather than a
ceiling; the reasons are in the notes section above.

### Audio unit and property tests the plan specifies (2026-09-24)

Not written (verified 2026-09-24 against the test names in `crcbl-audio`'s
`mixer`, `spatial` and `synth` modules and `tests/spatial_chain.rs`, which cover
symmetry, panning direction, determinism, the gain order and the steal fade):

- ITD sample counts, ILD gains and pitch ratios against closed-form values over
  a sphere-sweep table, including the mono case above.
- A resampler signal-to-noise bound.
- "The limiter never clips", once there is a limiter.
- Grammar continuity: a small position delta gives a bounded output delta across
  octant seams, and an orbiting emitter shows no pitch glide beyond a stated
  cents bound (which needs _ITD parameter smoothing_ first).
- A stolen voice leaves no dangling delay-line state; today only the fade is
  asserted (`a_stolen_voice_fades_out_over_one_block`).
- The blindfold exit criterion: a listener with about 15 minutes of
  grammar-trainer practice calls front, back, left, right, above and below of a
  repeated cue at 90% or better, measured and recorded. It needs the trainer.

### The audio callback locks, and there is no command ring (2026-09-24)

The audio plan put the game's commands (play, move emitter, set bus gain) on a
lock-free SPSC ring into a callback that owns all DSP state and never locks or
allocates, with emitter positions streamed in per tick and interpolated per
block. As built, `Mixer` holds its voices, releasing voices, listener, grammar
and bus gains behind `Mutex`es that `AudioSource::fill` takes, and its own doc
comment argues an uncontended mutex costs a pair of atomics. `Mixer::new` takes
each lock once so macOS does not allocate its platform mutex inside the first
callback, and `tests/fill_allocation.rs` guards the no-allocation half.

**Open question, not a task yet:** whether a contended lock on the audio thread
(a game thread holding the voice lock across `try_play` while a callback
arrives) ever shows as a dropout. Nothing has measured it. A ring is the answer
if it does; until then the `Mutex` is what makes `&self` entry points safe.

### No sound travels as a server event (2026-09-24)

The audio plan's P4A slice included event replication wiring: spatial sounds
raised by server events (`ServerToClient::Event` carrying `WorldPos`) and placed
by the client against its listener. `crcbl_audio::event::AudioEvent` is the
28-byte wire format for it, round-trip tested, and **no app or engine crate
sends or receives one** (verified 2026-09-24: `AudioEvent` appears only in
`event.rs` and `tests/spatial_chain.rs`). Every sounding sample raises its cues
client-side from state it already has. The competitive-mode variant (quantised
ear parameters instead of positions, behind topic 31's `competitive_integrity`
gate) depends on this path existing first.

## Persistence (from the deleted 14-persistence plan, 2026-09-24)

The plan's rules — saves as snapshots with one mechanism for three triggers, the
galaxy-shaped save, atomic writes as a native guarantee, four settings layers
storing only diffs, catalogue rule 2 and the key spelling, the no-store browser
case — are in `docs/notes/simulation.md` under _What the deleted 14-persistence
plan left behind_. What it left unbuilt is below.

### The save container's migration chain: decisions that bind (2026-10-05)

Built: `crcbl-store`'s `save::migrate` module, container format version 3, and
the version-skew fixtures (`crates/crcbl-store/tests/fixtures/save-v2.crb`,
`apps/towers/tests/fixtures/run-v2.crb`,
`apps/shard/tests/fixtures/character-v2.crb`, each written by the version-2
writer before version 3 existed). What a later change must keep:

- **Steps are pure functions over the body's bytes**, one version to the next,
  each writing the version it migrates to (`migrate::run` refuses one that does
  not). Chosen over parsing each old layout into a header and sectors because
  then only the current reader exists; an old layout is known only to the step
  that leaves it. Adding a version is a step in `STEPS` and a bump of
  `SAVE_FORMAT_VERSION`, and a `const` assertion fails the build until they
  agree.
- **Migration is in memory only.** `SaveReader` never writes; the file is
  rewritten at the current version when the game next saves. Opening is a read,
  a `FetchSource` is read-only, and a save whose payload the game then refuses
  must not already have been rewritten.
- **The checksum is verified against the bytes on disk, before any step**, and
  the migrated body meets the same reader as a fresh one: a step adds no trust.
- **Version 1 is refused, not migrated** (`FormatError::Unmigratable`): its
  checksum was a `DefaultHasher` digest no later toolchain reproduces, so a
  version-1 file cannot be told from a corrupt one.
- **The engine version is `crcbl-store`'s `CARGO_PKG_VERSION`**
  (`save::ENGINE_VERSION`), which is the workspace version every engine crate
  shares. It is a header field the caller hands in — `SaveHeader::new` fills it
  — rather than one the writer stamps over, so a reader can round-trip a save
  byte for byte (the fuzz corpus's `save` seed records `0.1.0` and must not
  change when the workspace version does). `None` means not recorded: every
  migrated version-2 save.
- **A game's payload migration stays the game's.** Towers' `TWRS` and shard's
  payloads each carry their own magic and version and are held to their own
  invariants by their own `decode`. **Considered and declined: a shared payload
  seam.** No game has a payload step to register (towers is at its first payload
  version; shard's older payloads were only ever on development machines), and a
  shared chain keyed by payload magic would be the container's chain written a
  second time for no caller. Revisit when a game ships a payload bump with
  players' saves behind it.
- **Bytes after the last sector are now refused** (`FormatError::TrailingBytes`)
  where version 2's reader ignored them. A version-2 file with trailing bytes —
  which the writer never produced — no longer opens.

### Save header fields: per-system versions, thumbnail, and nobody names a scene (2026-08-27, partly built 2026-10-05)

**Built 2026-10-05:** the engine version and an optional scene reference (a name
and a 32-byte content hash), container format version 3. **Still owed:**

- **The thumbnail — deferred by the owner's decision (2026-10-05)**: it needs a
  GPU capture of the frame at save time, which the save path (a server-side,
  headless-capable write) has no access to.
- **Per-system versions**: the payload inside each sector carries its own (the
  games' `PAYLOAD_VERSION`s), and the header does not list them.
- **Nothing writes a scene reference.** Towers and shard pass `None` through
  `SaveHeader::new`: neither loads a `.scn/` scene for its play field, and the
  engine has no content hash of a scene to put in it — `crcbl-scene` hashes
  component state for determinism, not a scene's files. Towers keeps its map's
  fingerprint inside its own payload. Wiring a scene's hash is owed when a game
  saves over a scene it loaded; until then, loading against the wrong scene is
  detectable only by a game's own payload.
- **Nothing reads the engine version back** to warn or refuse. A save from
  another engine version of the same container format opens as any other.
  `crcbl save list` and `dump` show it (2026-10-05), and that is all.

**Also absent from the format:** on-rails elements (orbital parameters for
anything not live-simulated) and per-system extension blocks, both named by the
2026-07-27 galaxy-shape correction. The sector-set half of that correction _did_
ship and is the shape `apps/shard` writes.

### The "no second serialization path" claim is not yet true (2026-08-27)

**The container has two consumers; the claim has none.** `apps/shard` and, since
2026-10-03, `apps/towers` use `SaveWriter` / `SaveReader` exactly as the plan
says an MVP sample should — one `SectorSave` at `SectorId::ZERO`. But the bytes
inside that sector are each game's own hand-rolled little-endian payload with
its own magic and version, **not** the replication encoder's output. Towers came
closest: its save is the stage the server's snapshots replicate, but written by
`crcbl_towers::save`'s own encoder rather than `SnapshotWriter`, because the
replica is quantized for the wire and a resume is held to bits.

**What it would take:** wiring a game's snapshot systems through
`SnapshotWriter` for real, which means converting shard rather than finding the
ground prepared.

**What it blocks:** the whole design argument of the section — that save, editor
play-mode restore and join-in-progress are one mechanism with three triggers.
Today they are one mechanism with one trigger and one bypass.

### Settings launch layers: decisions, and what they left (2026-10-05)

**Built.** All four layers of `crcbl_store::settings` now have producers:
`LaunchLayers` holds a game's compiled-in defaults and the command line's
overrides, and `SettingsStack::layered` puts them below and above the player's
`settings.toml`. `crcbl settings list` and the console's `dump` name each key's
layer. The decisions, so they are not re-argued:

- **The flag is `--set KEY=VALUE` (owner's decision)**, spelled as
  `crcbl scene spawn --set` is, repeatable, the later of two for one key
  winning. The value is read by the TOML value grammar `settings.toml` uses, so
  a bare word is refused, naming the key — where `crcbl settings set` types a
  bare word as text. Two dialects on purpose: the flag follows the file, as the
  owner asked, and `settings set` keeps the convenience its own docs promise.
- **A game declares its defaults on the shared `Common`**, with
  `Common::with_settings_defaults(include_str!(...))`, beside `with_screenshot`.
  There is no `EngineConfig` to hang them on, and every sample's `Options`
  already carries a `Common`. The defaults are TOML _text_ rather than a table
  because no app depends on `toml`, and `crcbl-store` keeps the parser to
  itself.
- **The launch layers are the process's.** `run_front_end` installs them
  (`crcbl::settings::launch`) before the run, and every `SettingsSource::open`
  layers them — the GPU context's `[engine.video]`, the loop's console and the
  samples' audio start-up read them without being handed anything. The command
  line is process state as `std::env::args` is. A caller holding its own
  `Common` passes the layers to `SettingsSource::open_with`, which is what the
  editor does, so an editor built from `Options` in a test reads the same stack
  the binary does.
- **`SettingsSource::None` takes the launch layers.** A headless run reads no
  file and saves nowhere, but a game's defaults and its `--set` are not a home
  directory, and `--headless --set` is the only way to change a key on such a
  run. With nothing launched it still answers `None`, so golden runs are
  unchanged.
- **Unknown keys warn and run.** An `engine.` key the catalogue does not name is
  unknown; a game key is judged only against a game that supplied defaults,
  since one that supplied none has not said which keys are its own.
- **The editor is the sample that moved its defaults**: snap steps and the
  autosave interval live once, in `apps/editor/src/defaults.toml`, and a value
  that is not a positive number falls through to it via `SettingsStack::find`.
  **Considered and declined for towers:** it reads no settings key of its own,
  so there was no hard-coded default to move.
- **The console command is the existing `dump`**, which already listed the
  stack; it now prints `key = value  (layer)`, the line `settings list` prints.

**Behaviour that surprises and is not a bug:** a key a `--set` names is pinned
for the run. A console or settings-screen write of it lands in the user layer
and is saved, but every read still answers the override until the process ends —
the override is the top layer, and dropping it on a write would make a `--set`
mean something different depending on what happened after start-up.

**Not built:**

- **The browser takes no `--set`.** It has no command line, and a page has no
  string channel into the wasm entry: breach's `?map=` is an index over a `u32`
  export. A `?set=key=value` would need a string import the shim fills before
  boot, then `install_settings`. Relatedly, `crcbl::impl_web_pending!` boots
  `Options::default()` without calling `Common::install_settings`, so a web
  sample that declared game defaults would not get them in the browser. No web
  sample declares any yet; the fix is that call in the macro's `request`.
- **`apps/sandbox` takes no `--set`**: its parser is deliberately its own and it
  does not use `run_front_end`.
- **Environment-variable overrides**, which `docs/notes/simulation.md` names
  beside the command line, have no producer.
- **`crcbl settings list` cannot see a game's defaults**: they are compiled into
  the game, and the CLI is not that binary. A key the file holds with a value
  its reader cannot use is listed as the file spells it, under `user`, although
  the game reads the default.
- **Profiles** hold key binds and nothing else: see the next entry.

### Profiles: key binds built (2026-10-05); unlocks and the engine's screen are not

**Built 2026-10-05**, with the rebind UI that reads it, as one slice:
`crcbl_store::profile` (`Profile`, `ProfileStore`, `PROFILE_FILE`,
`PROFILE_VERSION`), the text-form layer `ActionMap::override_text` and
`ActionMap::apply_override_text` with `OverrideRefusal` and
`ActionMap::bound_elsewhere` in `crates/crcbl-input/src/overrides.rs`, the
loop's `HostedGame::captures_input` seam, and `apps/options`' `CONTROLS` page
(`apps/options/src/controls.rs`). The profile shares `record::Backing` with
`Record`; `Backing::read` and `Backing::write` are the platform arms both use.

**Why now, against the two earlier refusals.** Persistence was declined on
2026-08-23 and 2026-09-06 because nothing would read it. The owner asked for the
best long-term option, so the slice built the reader too: a player-facing page
that rebinds by pressing the input, whose rebinds are what the profile holds.
That answers the objection rather than overriding it.

Decisions, each with its reason:

- **TOML, not RON.** Topic 14 named RON; the settings file is TOML, so a player
  sees one format, and `crcbl-store` already depends on `toml` and not on `ron`.
  `docs/notes/simulation.md` is updated.
- **The binds are a diff over the defaults, as binding text.** `crcbl-store`
  keeps strings and never parses a binding; `crcbl-input` owns the text form and
  refuses by name. No new dependency edge between the two.
- **A file that cannot be read is refused by name and the defaults are used.**
  `ProfileStore::load` returns the refusal; `load_or_default` logs it. Opening
  never rewrites the file.
- **An entry for an action this build does not declare is kept on save**
  (`Profile::set_binds`), so an older build does not erase a newer build's
  binds. An entry for a declared action whose binding text does not parse is
  refused on load and **is** dropped by the next save, because that action's
  entry is then the map's current overrides. Revisit if a build ever ships key
  names an older build cannot read.
- **The console's `bind` writes through.** `apps/options` hands its map to the
  loop (`HostedGame::actions`) and writes the profile whenever the map's
  overrides change (`Controls::persist`), whoever changed them. So one rule
  covers the page, `RESET CONTROLS` and the console. Surprising, but not a bug:
  a `bind` line in `autoexec.cfg` reaches the profile on the first frame and
  stays there after the line is removed.
- **A clash asks.** A captured input already bound to another action in the same
  context opens an `ALREADY BOUND` panel with `SWAP` (the other action gets this
  one's old binding on that device) and `CANCEL`. Declined: a silent swap, which
  moves a binding the player never looked at, and a refusal, which makes every
  reshuffle two steps through an unbound action.
- **A capture replaces the bindings on the captured input's device only**, so
  rebinding a key keeps the pad button.
- **Escape cancels listening and cannot be bound.** F3, F11 and the console key
  stay the loop's while a game captures.

**Not built:**

- **Unlocks**, or any field but binds. The file is versioned
  (`PROFILE_VERSION`), so a field is added with a version bump and a refusal of
  the older layout's absence, not a migration format.
- **The P10 settings screen hosting the rebind flow.** The flow is the engine's
  since 2026-10-06 (`crcbl::rebind`, lifted from `apps/options/src/controls.rs`,
  which keeps only its actions and ids). Decided with the lift: its input hooks
  observe and never feed the map, because where a map's edges land is the host's
  (a game replays after `begin_tick`); a row names each label once; and a clash
  with an action the page does not list asks like any clash, naming the action
  by its name — before, options' flow would have taken the input silently, which
  no options test reached since it lists every action it declares.
- **What a capture can take**: a key, a mouse button, or a pad button going
  down. Not a pad stick or trigger, not a chord, not a touch control. While
  listening, a touch still reaches the menu, because the loop routes contacts to
  the panel before the game and the seam does not change that.
- **No way to cancel listening from a pad.** Every pad button is bindable, so a
  pad player who opened listening by mistake binds the next button, then can
  rebind it back or use `RESET CONTROLS`. A hold-to-cancel or a timeout would
  fix it; neither was asked for.
- **Glyph hints are deferred.** Rows show `DefaultLabels` text (`Space`, `A`,
  `LB`); button artwork is a game's art direction
  (`crates/crcbl-input/src/hint.rs` says why), and nothing here draws an icon
  atlas.
- **Coverage gap: no browser run.** The profile's OPFS arm is the shared
  `Backing::Browser` path that `Record` already uses, but no browser gate
  rebinds a key and reloads the page. The windowed page was not run either;
  every check is headless.

### `crcbl save list|dump|diff|restore` (2026-08-27, partly built 2026-10-05)

**Built 2026-10-05: `list`, `dump` and `diff`**
(`crates/crcbl-cli/src/save_cmd.rs`, `crates/crcbl-cli/src/save_cmd/diff.rs` and
`crates/crcbl-cli/src/save_args.rs`; tests in `crates/crcbl-cli/tests/save.rs`).
Each opens a file through `SaveReader::open`, the game's own call, so a
version-2 save is migrated in memory and a damaged or newer one is refused with
the `FormatError` text a game shows. What binds:

- **Decided by the owner (2026-10-05): the payload decoder hook is deferred.**
  `dump` shows the container — the header and each sector's coordinates, length
  and SHA-256 — and `--hex` previews `HEX_PREVIEW_BYTES` of each sector; nothing
  decodes a payload. A game-registered decoder would need a seam keyed by
  payload magic that no binary but the game links, which is the shared payload
  seam _The save container's migration chain_ declined for the same reason: no
  caller yet. So the plan's "`dump` renders a save as RON" is not what was
  built, and RON is no longer part of this verb.
- **Decided 2026-10-05: no `restore`.** The owner allowed it only if it fell out
  as "copy an autosave ring slot over the main slot through `write_atomic`", and
  it does not: no game keeps an `AutosaveRing` (towers' autosave and shard's
  save each write named files through their own `Vault`), so there is no ring
  slot to restore from, and the CLI has no way to know which file is a game's
  "main slot". The parser refuses `save restore` by name (exit 2). Revisit when
  a game ships a ring; the copy is then `SaveReader::open` on the slot (so a
  damaged slot is refused) and `NativeStorage::write` of its bytes, with the
  game closed.
- **`diff` takes `cmp`'s exit codes** — 0 the same, 1 different, 2 trouble —
  because no other verb compares two things and that is the convention a script
  expects of one. So a file that does not open exits 2 here where it exits 1
  from `dump`, and `--json` says `"ok":true` over two saves that differ;
  `report::emit_as` carries the success code. Sectors are matched by coordinates
  (the n-th sector at one place to the other file's n-th), so sector order is
  not compared.
- **`list` reads every regular file** in the directory rather than a `.crb`
  pattern: the container mandates no extension, and a stranded
  `.<stem>.<hex>.<ext>.tmp` from a killed write is a whole save worth seeing.
  Without `--app` or `--dir` it names the game as `crcbl settings` does
  (`settings_cmd::app_name`), and it creates nothing
  (`NativeStorage::data_root`).
- **Coverage gap: no test reads a platform data directory.** The tests use
  `--dir`, so `--app`, the project-derived name and `NativeStorage::data_root`
  are exercised by hand only: on Windows (2026-10-05)
  `save list --app nosuchgame-xyz` named `%APPDATA%\nosuchgame-xyz`, reported no
  directory and created none. Linux and macOS have no verdict.

**The exit criterion "Same game code path for autosave, manual save, console
`save`, CLI save" is met for three of its four triggers (2026-10-05).**
Autosave, the manual save (towers' `S`) and the console's `save` — the debug
console's and towers' dedicated server's — reach one writer per game through
`crcbl::save::SaveDesk` (_One save path: `crcbl::save`_). **CLI save is not
met**: the verb reads saves and takes none, and a save of a running process from
the CLI is deferred there with what it would take. What the CLI does cover is
the read half: a save is reached from outside the game process, through the
reader the game uses, so a file the game would refuse is refused here by the
same text.

### Browser persistence: atomicity, IndexedDB fallback, quota (2026-08-27)

**Built with two documented holes.** OPFS is the browser backend
(`crates/crcbl-store/src/web/opfs.rs`), consumed by `apps/breakout`'s high score
and `apps/shard`'s save.

**Trap that contradicts the document's own wording:** "Atomic writes always" is
a _native_ always. `write_atomic` is `std::fs` all the way down — `create_new`
temp, `write_all`, `sync_all`, parent fsync, rename, parent fsync — and OPFS has
no `rename` to build that on even through JS. `OpfsStorage` keeps a different
half: torn reads prevented, **durability at return not provided**. A save that
returned `Ok` in a browser is not yet a save that survives the tab closing. Do
not carry a native atomicity test to the wasm job and call it passed.

**Not built:** the IndexedDB fallback (the wasm side is a queue of
`(name, bytes)` records a shim could satisfy without the crate knowing, but no
shim does, and the choice has no representation in `OpfsEnvironment`), and quota
negotiation (`navigator.storage.estimate()` is not surfaced, so a full disk is
learned from a failed acknowledgement after the fact).

**What it blocks:** any pre-save quota warning, and browsers without OPFS get no
persistence rather than degraded persistence.

### Persistence test matrix (2026-08-27, checked 2026-09-24)

The plan listed five tests. Checked on 2026-09-24 by reading the test names in
`crates/crcbl-store/src/{save,settings,lib}.rs`, `apps/shard/src/save.rs` and
the OPFS checks in `web/tools/browser-e2e.mjs`:

- **Settings layer resolution: built.** `crcbl_store::settings`' tests cover
  highest-layer-wins, fall-through and deep merge. Unknown-key tolerance is not
  a named test of its own.
- **OPFS roundtrip in the browser job: built**, through options' `settings.toml`
  and shard's save.
- **Save→load→state-hash property: built for one game, not for the engine.**
  `apps/towers` saves its stage, writes it, reads it back, restores it and
  compares the stage's state hash — the one its server world contributes to
  `hash_world` — at the resume and on every tick through the next wave
  (`crate::game::checkpoint`'s
  `a_stage_resumed_between_waves_is_the_same_run_tick_for_tick`). The engine
  half — any world loaded from a save and compared through `hash_world` — waits
  on saves going through `SnapshotWriter` (_The "no second serialization path"
  claim is not yet true_).
- **Version-skew fixtures: built for the container (2026-10-05).** A version-2
  save of each kind is checked in and read through the migration: the engine's
  (`crcbl_store::save::migrate`'s tests, every field and sector, and byte for
  byte against today's writer), towers'
  (`a_run_saved_by_the_version_2_container_still_resumes`) and shard's
  (`a_character_saved_by_the_version_2_container_still_resumes`), and the fuzz
  corpus keeps a `save-v2` seed. Payload skew is each game's: shard's
  `a_payload_from_an_older_version_reads_as_no_save` covers its own.
- **Kill-during-write: built (2026-10-05).** `crcbl_store::kill_during_write`
  re-runs each test in a child copy of the crate's test binary, which writes a
  multi-megabyte save over an existing one through `SaveWriter` and
  `NativeStorage` and stops at a point inside `write_atomic`; the parent waits
  for its "reached" line, kills it and reads the file. Two points: **before the
  rename** (temp file written, synced and closed — the previous save is byte for
  byte intact, opens and checks its checksum, and the stranded temp file holds
  the whole new save) and **after the rename, before the second directory sync**
  (the new save, whole, and nothing stranded). The seam is
  `kill_during_write::reached`, called under `#[cfg(test)]`, so no build a game
  links carries it; that is why these are unit tests and not `tests/`
  integration tests, whose copy of the crate has no `cfg(test)`. Mutation
  checked: `write_atomic` writing the target in place with the stop half-way
  turned the before-rename test red ("truncated in sector data"). Run on Windows
  locally; Linux and macOS through CI's nextest jobs.
  - **Gap: a kill is not a power cut.** The killed process's writes outlive it
    in the OS cache, so these tests prove the ordering, not the `sync_all`
    calls. Nothing tests durability at return.
  - **Behaviour, not a bug: a kill before the rename strands a full-size
    `.<stem>.<hex>.<ext>.tmp`** beside the save, and nothing in the store ever
    removes it. The next write and read work beside it (the test holds both). A
    game killed repeatedly mid-save accumulates them; a sweep of stale `.tmp`
    siblings at the next write is the fix if that matters, and is not built.
  - **Decided 2026-10-05: `write_atomic` syncs the directory on Windows too.**
    It used to call `std::fs::File::open(parent)` under `if let Ok`, which on
    Windows opens nothing (a directory needs `FILE_FLAG_BACKUP_SEMANTICS`), so
    both syncs were skipped silently while the doc comment claimed them.
    `sync_dir` now opens the directory with that flag and a writable handle —
    `FlushFileBuffers` on a read-only directory handle is refused with "Access
    is denied" (checked with a scratch program on this machine, toolchain
    1.98.1) — and a failed sync is returned, not swallowed. Chosen over
    narrowing the doc comment to POSIX because the fix is a handful of lines in
    `std` (`OpenOptionsExt::custom_flags`, no `unsafe`, no new crate) and the
    guarantee is the one every save caller already assumes.
    `a_directory_syncs_and_a_missing_one_is_an_error` goes red with a read-only
    handle. What no test can show is that the flush reaches the platter — that
    is the power-cut gap above.

### Settings apply-on-confirm: decisions, and what they left (2026-10-05)

**Built** for `display_mode` and `present_mode`. `crcbl::settings::confirm`
holds the flow (`change`, `PendingChange`, `REVERT_AFTER`), the catalogue marks
the two keys with `CatalogueKey::confirm`, `crates/crcbl/src/engine/confirm.rs`
holds the prompt and the window-and-swapchain `Stage`, and `Loop` applies,
ticks, keeps and reverts. Tests: `settings::confirm::tests`,
`engine::confirm::tests`, `engine::tests::confirm_flow` and options'
`a_display_row_asks_the_loop_to_confirm_rather_than_writing` and
`the_display_rows_show_the_kept_value`; each was shown red under a mutation of
the rule it guards. The decisions, so they are not re-argued:

- **The stack is not written until the player keeps a change.** A trial is held
  in the `PendingChange` and the live seam only, so a console `save` or a
  screen's SAVE during the countdown cannot put a mode that blanks the screen
  into the file, and a revert has nothing to undo but the live value.
- **KEEP writes this key alone to the file.** `PendingChange::keep` reads the
  file fresh, sets the key and saves, then sets it in the run's stack — so a
  settings screen's unsaved edits stay unsaved. A run on `SettingsSource::None`
  keeps the key in its stack and writes no file.
- **What is kept is what landed.** The seams answer `settings::Landed` (previous
  and landed); the display mode is re-read every frame
  (`PendingChange::observe`) because a window system answers a mode request on a
  later frame; a present mode lands, or rolls back, inside
  `GpuContext::switch_pacing`. The prompt shows the landed value.
- **The countdown is frame time**, `FrameClock::render_dt` handed to
  `PendingChange::tick` after the clock advances — paused frames included, since
  a paused game's display can blank too.
- **The fullscreen key and the pause menu's FULLSCREEN go through the same
  flow** rather than toggling instantly and being remembered. Considered and
  declined: an instant, remembered toggle. A toggle can blank a screen as surely
  as a row, and the mode it landed on is only known once the window system has
  answered — a refusal sends nothing that says "refused", so there is no moment
  to persist it except the player's KEEP. A second press while one waits returns
  to the start and leaves nothing waiting (`PendingChange::superseded_by`).
- **Both keys replace the game's opening choice; neither is a ceiling.** This
  settles the rule-1 question the named display keys left open: "windowed" and
  "borderless" are two places for one frame, not a less and a more, and a
  ceiling reading made the remembered toggle inexpressible. `--fullscreen` and a
  named `--pacing` still outrank the file. `Loop::new` asks for borderless when
  the file says so and the window opened windowed; `GpuContext` opens on the
  file's `present_mode` when asked for `Pacing::Auto`.
- **One change waits at a time.** A change to another key while one waits
  reverts the first; a change to the same key keeps the first one's starting
  point.
- **The console and `crcbl settings set` write these keys outright** and answer
  "next start": a console host has no window or swapchain, so there is nothing
  live to hold or revert.
- **No resolution row: there is no live seam.** `crcbl_shell::Shell` has no call
  that resizes a window after `create_window` — `WindowDesc::size` is read once
  and `set_constraints` bounds a resize the user makes — so `resolution` stays
  `KeyStatus::Named`. A `Shell::set_size` (and its answer through a configure)
  on every backend is what it would take, and the confirm flow would then take
  it as a third `Stage` seam.

**Behaviour that surprises and is not a bug:** KEEP pressed before the window
system has answered keeps the mode the window was still in, and the prompt says
so — it shows the landed value. A run that ends while a change waits writes
nothing, so the next start opens on what the file held, which is a revert.

**Not built:**

- **Escape does not revert.** Escape keeps its pause meaning while the prompt is
  up; REVERT or the timeout are the ways back. Making Escape revert needs the
  pause toggle in `Loop::frame_body` to yield to the prompt the way it yields to
  an open console.
- **A second finger cannot press the prompt.** `route_contact_to_menu` refuses
  every contact while it is up, so only the emulated pointer (the first finger)
  answers it.
- **The options rows show the file's word, not the live one.** A run started
  with `--fullscreen` or `--pacing vsync` reads "windowed" or "auto" on the rows
  until a change is kept; the game holds no window to read.
- **Coverage gap:** no windowed run and no real swapchain has shown the prompt
  or a kept change — every check is headless, on the fixture and the null
  backend. The browser gate's `toFader` moved from 14 to 16 for the two new
  options rows and was not run here.

### One save path: `crcbl::save` (2026-09-24, built 2026-10-05 but for the CLI)

**Built 2026-10-05.** Every in-process trigger reaches one writer per game:
`crcbl::save::SaveDesk::take` runs the game's writer (`apps/towers`'
`save::write_run`, `apps/shard`'s `save::write_character`) and records the
outcome, and `crcbl::engine::HostedGame::save` is the method a windowed game
routes through. The decisions, so they are not re-argued:

- **No `Command::Save` enum; a `HostedGame` method and a desk instead.** There
  is no server command queue to put it on — `crcbl-server` has no command enum,
  and the only client-to-server command kind is `CONSOLE_SET_KIND` — and the
  games' saves are not the server world's (towers' stage sits behind a lock,
  shard runs no server at all). The method has a default that refuses
  (`SaveFailure::Unsupported`), as `submit_sim_set` does, so the other samples
  are unchanged.
- **The console's `save` is queued; a game's own triggers call the method where
  they arise.** `save [SLOT]` records a `SaveRequest` on `EngineLink` and
  `Loop::drain_saves` hands it over before the frame's ticks, printing
  `crcbl::save::console_line`. The key, the autosave and the close call
  `HostedGame::save` themselves, because a queued autosave would write a later
  tick than the one it came due on: shard writes the state its `[HUD]` line
  reports on the same tick, and the browser gate compares the two.
- **The settings file's console command is `writeconfig` (Source's name), so
  `save` is the game's.** The command is declared under that name,
  `crcbl::settings::writeconfig`.
- **A slot is a bare name and a file beside the game's own** —
  `Slot::file_name`, `towers-run.crb` → `towers-run-slot2.crb` — held to the
  console `config` rule (`console_config::is_bare_name`) because it is typed and
  becomes a file name. **Not built: reading a named slot back.** _Continue_,
  `--resume`, shard's start-up and the towers server's `load` read the game's
  own file only; `load SLOT` and a slot picker are the follow-up.
- **Autosave writes the game's own slot; no game keeps an `AutosaveRing`.**
  Towers declined a ring for its own reasons (_One slot a player, one a server_
  in the towers notes); shard's every-second autosave over one file is the "at
  most one second of play" bound its docs promise, and a ring of those would
  hold seconds-apart copies. A game that keeps a ring maps the `Autosave`
  trigger to `AutosaveRing::write` in its writer; the storage section then needs
  a ring row (slot and capacity), which is not built because nothing would fill
  it.
- **Towers' dedicated server keeps its own stdin console** — `quit` there ends
  every session with `SHUTTING_DOWN` and `load` swaps a run under the players,
  neither of which the engine's `crcbl_console::Registry` (whose host is a
  windowed `Loop`'s `ConsoleHost`) has a place for — but its `save` is read by
  the engine's grammar (`SaveRequest::from_args`) and goes through
  `Server::save`, a `SaveDesk` over the player's writer. Running a dedicated
  server's console through a `Registry` is a separate change that would cover
  `crcbl edit --serve`'s console too, whose `save` is the scene's and not a game
  save.
- **The storage section is the desk's** (`impl DebugModule for SaveDesk`, titled
  "storage", in towers' and shard's F3 panels): where saves go, the last save's
  tick, playtime and trigger, each file this run wrote with its length (from
  `SaveWriter::write`, which now answers it, so no file is read a frame), where
  the autosave went, and the saves that did not land. Files from earlier runs
  are not listed; `crcbl save list` reads the directory.

**Deferred: a CLI-triggered save of a running process (`crcbl save` as a
trigger).** No channel reaches a running game from another process:
`crcbl-net`'s only command kind is the in-session console set, which needs a
joined peer's sealed session, and there is no admin socket or RCON. **What it
would take:** a `SAVE_KIND` command beside `CONSOLE_SET_KIND` with a reply that
carries the file and tick, a server that routes it to its save path, and a CLI
that joins as a peer with a connection token — or a local-only admin endpoint
with its own authentication. Either is a new remote-control surface, and no
caller needs it yet; a dedicated server's operator types `save` at its console.

**Coverage gaps:** the towers server's autosave goes through `Server::save` but
no test drives a server to a wave's end (the player's autosave test does);
shard's console save that lands is not tested (the refusal before the first tick
is); the browser build's storage section has not been seen.

### Accessibility settings have no owner (2026-09-24)

The persistence plan checked every document under `docs/plan/` on 2026-08-27 and
none mentions subtitles, text size, colourblind filters or reduced motion. The
only handling in the tree is `web/style.css`'s `prefers-reduced-motion` block,
which belongs to the demo site, not the engine. Two of the four are subsystems
rather than keys — a caption presenter, and a post-chain colourblind filter that
would join the graphics quality catalogue — so they want a topic of their own
rather than rows added to a catalogue.

Mouse sensitivity and invert-Y have a namespace (`[engine.input]`) and no named
key: the input rules name only the deadzone.

## Netcode (from the deleted 23-netcode plan, 2026-09-24)

The plan's rules — the encryption rule, LAN-only networking, the rejected
transports, ack-baseline deltas, encoded-space comparison, the one-datagram
rule, backpressure, sectors as the wire architecture — are in
`docs/notes/simulation.md` under _What the deleted 23-netcode plan left behind_.
What it left unbuilt is below.

### The UDP transport and its crypto: built (2026-08-27)

**Built through slice C and LAN discovery (D1), 2026-09-30, wired into the
sandbox 2026-10-01, and connection tokens (D2) built 2026-10-01; backend-minted
tokens are left (below).** `Transport` is implemented by `InMemoryTransport`,
`crcbl_store`'s `FileTransport`, since 2026-09-23 `crcbl-steam`'s
`SteamTransport` (P2P over Valve's relay; `crcbl_server::Host` serves several
sessions over `Box<dyn Transport>` peers), and now `crcbl_net::udp`'s
`UdpTransport`, which `apps/sandbox`'s `--host`, `--join` and `--browse` run
(`apps/sandbox/src/lan.rs`).

**Built 2026-09-30 (slice A): `crcbl_net::reliable`**, pure logic over any
datagram pipe. Packet header with protocol id, wrapping 16-bit sequence
(Gaffer's `sequence_greater_than`), and an ack plus 64-bit ack bitfield on every
packet; `Endpoint`, one per peer, driven by an injected `Clock`. The reliable
channel resends on an RFC 6298 RTO (`MIN_RTO`, `MAX_RTO`, doubling per resend),
delivers in order through a bounded reorder window (`RELIABLE_WINDOW`), and
fragments up to `MAX_RELIABLE_MESSAGE_BYTES` from the 1200-byte
`MAX_DATAGRAM_BYTES`, which reserves `SEAL_RESERVE` for the seal. The
unreliable-sequenced channel never resends, never fragments, and drops anything
older than it last delivered. Keepalives (`KEEPALIVE_INTERVAL`), `PEER_TIMEOUT`,
and a disconnect packet sent `DISCONNECT_REDUNDANCY` times and reported as
`PeerDisconnected`, distinct from `TimedOut`. `EndpointStats` holds RTT, jitter,
smoothed loss and resend counts. Every queue is capped. Its tests run two
endpoints over `ConditionSimulator` (one per direction, datagrams on the
unreliable channel) with a `ManualClock`: the soak (heavy loss, duplication,
reorder and jitter, sequences crossing the wrap, many seeds), fragment
reassembly under loss, RTT convergence, loss estimate, timeout, disconnect,
hostile datagrams, floods and end-to-end backpressure. The decoder fuzz target
feeds it too.

**Built 2026-09-30 (slice B): `crcbl_net::seal`**, pure logic like the packet
layer. A `Sealer` puts a packet from `Endpoint::poll_outgoing` under
XChaCha20-Poly1305; an `Opener` reverses it for `Endpoint::receive_datagram`.
Datagram: `SEALED_TAG`, a 64-bit per-direction counter in clear, then the whole
packet (header included) as ciphertext, then the Poly1305 tag; the clear bytes
are the associated data. `SEAL_OVERHEAD` is what that adds, and
`reliable::SEAL_RESERVE` now reads it, so `MAX_PACKET_BYTES` and the payload
limits shrank by the prefix. The nonce is the direction byte, the counter and
zeros; the sealer refuses at counter exhaustion (`SealError::CounterExhausted`)
rather than wrap; the opener checks `auth::ReplayWindow` only after the tag
verifies. `agree_channel` runs X25519 (`x25519-dalek`) between a `KeyPair` built
from caller-supplied secret bytes and the peer's public key, refuses a
non-contributory result (RFC 7748 §6.1, the crate's `was_contributory`), and
feeds the key schedule: SHA-256 over `PROTOCOL_NAME`, the endpoint protocol id
and both public keys as Noise's chaining key, then Noise §4.3 `HKDF` (RFC 5869,
`seal::kdf`) to one key per direction. Tests: RFC 7748 §6.1, RFC 5869 A.1–A.3,
the draft-irtf-cfrg-xchacha-03 A.3.1 vector, the datagram layout rebuilt by hand
from the raw cipher, every single-bit flip, wrong key and direction, replay and
reordering, a forged counter not moving the window, exhaustion, the largest
endpoint packet sealing to exactly `MAX_DATAGRAM_BYTES`, and two endpoints over
`ConditionSimulator` through the seal with and without an adversary forging four
datagrams per honest one, two parties agreeing matching channels from their own
secrets, and mismatched agreements (a substituted key, both sides the client,
another protocol id) failing to open. The decoder fuzz target runs the opener.
The dependencies are `chacha20poly1305` 0.11, `hmac` 0.13, `sha2` 0.11 and
`x25519-dalek` 3.0, with no RNG feature anywhere; `crcbl-net` no longer depends
on `crcbl-shaders`, since `auth.rs`'s hand-written HMAC moved onto the same
crates (checked equal to the old implementation over every key length to 200 and
twelve data lengths before the old one was deleted).

**Built 2026-09-30 (slice C): `crcbl_net::udp`**, native only — the module is
`#[cfg(not(target_arch = "wasm32"))]` by the LOCKED no-web-networking rule, and
`crcbl-net` still builds for `wasm32-unknown-unknown`. `UdpTransport::connect`
binds an ephemeral socket and returns at once (connecting counts as
`is_connected`; a send then is `Backpressure`, as `SteamTransport` answers);
`UdpListener::bind` plus `accept()` demultiplex one socket by source address
into per-peer `UdpTransport`s that share it, and any peer's receive or `accept`
reads the socket for all of them. The hello is `HELLO_BYTES` both ways (tag,
`TRANSPORT_VERSION`, protocol id, a `HELLO_NONCE_BYTES` client nonce the reply
must echo, the X25519 public key), so the reply never amplifies; it is resent
every `HELLO_RESEND_INTERVAL` until `CONNECT_TIMEOUT`. The server answers into a
pending handshake (`ListenerConfig::max_pending`, expiring after
`HANDSHAKE_TIMEOUT`) and admits a peer (`max_peers`) only when a sealed datagram
opens under the new key; the client sends one at once through the new
`Endpoint::request_keepalive`. Secret bytes and the nonce come from `getrandom`
(native-only dependency) per connection. Hostile datagrams are counted in
`UdpStats` / `ListenerStats` and dropped, never a disconnect. `EndReason` says
`ConnectTimedOut`, `TimedOut`, `PeerDisconnected`, `Closed` or `KeysExhausted`;
a dropped transport sends the disconnect. Tests over loopback, every socket on
port 0 and a failed bind failing the test: the conformance suite against a
client and a listener's peer (its `Link` gained `max_unreliable_message_bytes`,
since the two channels' limits differ here), ordered reliable delivery with a
multi-datagram message, latest-wins under reordering, the handshake keying both
ways with nothing in clear after it, a stranger's datagrams, replay, tampering,
a forged reply without the echo, the connect timeout, the pending and peer caps
under a flood with expiry and a freed slot, and a graceful close against a
`ManualClock` timeout — each shown red by a mutation of the code it guards.
**Run only on Windows locally**; the Linux and macOS test jobs are their first
run there (both cross-clippy clean).

**Found while building C, not fixed:**

- **A peer cap that fills between a hello and its confirmation strands the
  client.** The listener drops the confirmation (`ListenerStats::peers_full`),
  but the client has already keyed and believes it is connected until
  `PEER_TIMEOUT`. It takes several handshakes racing for the last slot. Options:
  reserve a slot per pending handshake (then a spoofed flood can hold the peer
  slots for `HANDSHAKE_TIMEOUT`), or send a sealed refusal to the confirmation.
- **A full server, or one on another protocol id or `TRANSPORT_VERSION`, answers
  nothing**, so the client reads `ConnectTimedOut` rather than why. A same-size
  plaintext refusal echoing the nonce would be safe (no amplification,
  unforgeable off-path); not built.
- **A client reconnecting from the same port** is sorted into its old peer's
  inbox until that session ends; clients bind port 0, so it needs port reuse.
- **No socket buffer sizing.** `std::net::UdpSocket` has no `SO_RCVBUF` setter
  and no dependency (`socket2`) was taken for it; a largest reliable message's
  burst can overflow a small default buffer and costs resends, not correctness.
- **One mutex serialises every peer's read of the shared socket**: fine for a
  LAN session, contended if peers are driven from many threads.
- `crcbl-rand`'s `entropy` is the project's own entropy seam; `udp` calls
  `getrandom` directly, as the slice's brief said, because the module is native
  only and `crcbl-rand` would bring its PRNG dependencies into `crcbl-net`.

**Resolved 2026-11-27:** `x25519-dalek` 3.0's `rand_core` 0.10 sat in
`deny.toml` as a skip beside the 0.9 that `proptest` held (decided 2026-09-30).
`proptest` 1.12 moved to rand 0.10, the workspace's `rand_core`/`rand_chacha`
pins moved with it, and the skip is gone.

**Not run locally:** the fuzz target with the opener in it, and since D2 with
the handshake decoders and `TokenKey::verify` — `cargo check --bins` passes, but
its `no_main` binary does not link under MSVC, so CI's `decoder-fuzz` job is its
first run.

**Built 2026-10-01 (D2): connection tokens**, netcode.io's connect-token pattern
with the listener as the minter. `TRANSPORT_VERSION` is 2. The hello carries a
`TOKEN_BYTES` token field (`NO_TOKEN` at first), so it is the longest handshake
datagram (a `const` assert in `udp::hello` holds `CHALLENGE_BYTES` and
`REPLY_BYTES` at or under `HELLO_BYTES`). A hello without a valid token gets a
`Challenge` echoing its nonce and carrying a token minted statelessly —
`udp::token::TokenKey::mint`, HMAC-SHA256 truncated to 128 bits over
`TOKEN_DOMAIN`, kind, expiry (nanoseconds on the listener's clock), serial (the
listener's counter), protocol id and the client address in a defined encoding —
and nothing is held. The key is drawn from `getrandom` at
`UdpListener::bind_with`, so a restart invalidates every token. A hello whose
token verifies (`TokenKey::verify`: MAC in constant time first, then
`TOKEN_LIFETIME`) and whose serial is not spent gets the agreement, the pending
entry and the `Reply`, and spends the serial; repeats of that hello while it
pends — same nonce and key, whatever token, since a client that resent before
its first challenge returned holds a later one — get the stored reply, not a
second use. **Single use, decided:** a token's only power is to make the
listener run X25519 and hold a slot, and an honest client never needs a second —
a lost or expired handshake gets a fresh challenge — so a captured hello cannot
buy the work twice. Spent serials are kept until they expire, so the cache is
bounded by `TOKEN_LIFETIME` and capped at `MAX_SPENT_TOKENS`; when full it turns
valid tokens away (`spent_full`) rather than accept one unremembered.
`UdpTransport` takes a challenge whose nonce matches, adopts the newest token
and sends again at once. Refusals are counted (`ListenerStats::challenges`,
`tokens_forged`, `tokens_expired`, `tokens_spent`, `spent_full`;
`UdpStats::challenges`). Tests over loopback, each shown red by a mutation: a
tokenless hello gets one challenge no longer than the hello and no state; a
valid token gets a session; an expired one (at exactly `TOKEN_LIFETIME`, not a
nanosecond before) and one from another address get a fresh challenge; a replay
after the session gets one; a listener rebound at the same address refuses the
old run's token; an old-version hello is not answered and an old-version reply
is not taken. A spoofed-hello flood now costs the listener one HMAC and one
challenge per hello; what can still fill the pending table is a flood from
addresses the flooder really holds, each completing the challenge round trip,
which `max_pending` and single use bound. `udp::token`'s unit tests rebuild the
layout and MAC by hand and flip every byte and bound input. The discovery
`Browser` / `Announcer` path is unchanged.

**Left from D2:**

- **Backend-minted tokens.** Verification needs only the key and the encoding in
  `udp::token`'s docs, so a backend holding the key mints tokens the listener
  verifies unchanged — but two fields assume the listener mints: the expiry is
  on the listener's own `Clock` (a backend needs UNIX time, so a second `kind`
  byte value with a wall-clock expiry), and the serial is the listener's counter
  (a backend needs serials unique across every minter of the key, or a random
  nonce, which the spent cache would key on instead). A backend token is also
  where netcode.io carries the session's key material, which is what would make
  the hello's X25519 authenticated rather than honest; that needs the backend to
  exist and a decision on how a listener learns the key.
- **Token key rotation.** A listener keeps one key for its whole run. A long run
  would rotate by accepting the previous key for one `TOKEN_LIFETIME` after
  minting under a new one; not built, since a LAN session's run is the key's
  natural life.
- **A dual-stack listener** would see one client as either an IPv4 or an
  IPv4-mapped IPv6 address, and the token binds the form it was minted for. The
  listener binds one family today, so it cannot arise; a dual-stack bind would
  need to normalise the address before minting and verifying.

**What is left, by slice:**

- **The sandbox and towers are wired (2026-10-01), both through `crcbl::lan`.**
  `LanHost` accepts `UdpListener` peers into a `crcbl_server::Host` every frame
  and keeps an `Announcer` (the listener's port as `game_port`, players from
  `Host::peer_count`) beside it; `LanClient` runs a `crcbl_client::Client` over
  `UdpTransport::connect`, the client retrying its hello while the transport
  answers `Backpressure`. The sandbox's world is one non-replicating "players"
  system, so its snapshot is 102 bytes sealed of `MAX_UNRELIABLE_PAYLOAD`'s 1158
  (measured 2026-10-01 by
  `lan::tests::the_sandboxes_snapshot_fits_one_datagram_with_every_player_in`,
  which holds it under a quarter of the limit). Towers replicates its field
  (`crcbl_towers::replica`); what it left is under _What towers' LAN co-op
  shipped without_.
- **The one-datagram ceiling is per entity now, not per snapshot** (2026-10-01).
  Snapshots are fitted to `UdpTransport::max_unreliable_message_bytes`
  (`crcbl_net::budget`, see _Quantization, the priority/budget encoder, and the
  one-datagram rule_), so a long snapshot rotates its updates instead of being
  refused. One entity's update too long for a datagram on its own is withheld
  while the rest ships (`Host::oversized_update_count`,
  `crcbl_server::UpdateTooLarge` by system name, logged by `crcbl::lan` at most
  once a second), so that entity is stale on every remote client for as long as
  it stays too long. Any sample over UDP must keep every single entity's
  replicated blob under `MAX_UNRELIABLE_PAYLOAD` less the framing; towers'
  largest is its numbers entity (`replica`'s `HUD_SCHEMA`), a few dozen bytes.
- LAN discovery, D1, is built; what it left is under _Netgraph HUD, LAN
  discovery_. Connection tokens, D2, are built; what they left is under _Left
  from D2_ above.
- **Not run: two processes, or two machines.** Every wiring test, the sandbox's
  and towers', runs host and clients in one process over loopback, and the
  discovery tests query the announcer's port directly; `LanBind::on_the_lan`'s
  binds (every interface, the real `DISCOVERY_PORT`, a broadcast query from
  `LanClient::browse_the_lan`) run in no test and were not run by hand either,
  since binding every interface can raise a firewall prompt on a developer's
  desktop. Whether `--browse`'s broadcast query reaches a `--host` on the same
  machine, or across a real LAN, and whether a Windows firewall prompt blocks
  the first run, is unverified. The manual check: `towers --host` (or
  `sandbox --host`) on one machine, `towers --browse` on another (and on the
  same one), each joining within a few seconds, with the F3 "lan" section
  showing the session — and for towers, a tower one player builds appearing on
  the other's field.
- **The sandbox's client cannot read the host's player count.** Its "players"
  system is a `System<bool>`, which replicates only its entity count, so the
  sandbox's client panel shows the session and the applied tick, and its tests
  observe a join as the client's baseline hash changing.
  `crcbl_client::Client::replicated` (2026-10-01) reads a system's replicated
  entities back — towers draws its whole field from it — so what the sandbox
  lacks is a "players" system with a `replicate` implementation, not an API.

**Not built in the packet layer, deliberately:** congestion control and pacing —
a reliable message's fragments all go out in one poll, capped only by
`MAX_RELIABLE_BYTES_IN_FLIGHT`; fine on a LAN, a question if the link ever
crosses anything slower. Path-MTU discovery: every datagram is held to
`MAX_DATAGRAM_BYTES`, the conservative MTU the stack is sized against, and
nothing probes for more.

**The design, for whoever builds the rest** (Gaffer / netcode.io lineage):

- **Connection tokens** (netcode.io pattern): a short-lived token minted by a
  trusted source — the server itself for direct connect (built, D2), a backend
  later — as an anti-spoof filter and the carrier of key material when a backend
  mints it (not built; see _Left from D2_).
- **Per-packet AEAD from the first packet after the hello** (built, slices B and
  C): X25519 in the handshake, then XChaCha20-Poly1305 with the nonce derived
  from direction plus the seal's 64-bit counter and the clear prefix as
  associated data; rekey on reconnect. Nonce uniqueness is tested by
  `seal::nonce`'s `every_direction_and_counter_pair_has_its_own_nonce`.
- The risks the plan named: ack wraparound, RTO tuning and fragment loss, gated
  by the condition-simulator soak below.

**Session crypto, as it stands (verified 2026-10-01 against the code; an earlier
version of this paragraph said the session key travels in clear, which stopped
being true when slice C landed).** Two layers, keyed independently. On UDP the
outer one is `crcbl_net::seal`: each `UdpTransport::connect` and each hello
`UdpListener` answers with a reply (one whose token verified) draws a fresh
X25519 secret from `getrandom`, the hello and reply carry the two public keys,
and `seal::agree_channel` runs `seal::keys::SessionKeys::derive` (SHA-256
transcript over `PROTOCOL_NAME`, the protocol id and both public keys, then
Noise §4.3 HKDF) to one XChaCha20-Poly1305 key per direction; every datagram
after the hello is sealed, nonce from direction plus the 64-bit seal counter,
the clear prefix as associated data. The session handshake
(`crcbl_net::handshake`'s `Hello` / `Accept`, resume token included) rides
inside that seal. The inner layer is `crcbl_net::auth::SessionCrypto`,
HMAC-SHA256 keyed by `SessionKey::derive` over the `ResumeToken`, which
`crcbl_server`'s `PeerSession::adopt_session_key` and `crcbl_client` re-adopt on
every `Accept`: a `Reaccepted` re-hello restarts that key (same token, fresh
counters) on the same transport, whose seal keys and replay window carry on, so
the datagrams sent before it still do not replay; a reconnect is a new
`UdpTransport` and new X25519 keys. So an on-path observer of a UDP handshake
learns neither key —
`udp::tests::an_observer_of_the_whole_handshake_cannot_open_the_session` tries
every 32-byte run of the clear handshake as a shared secret and as an X25519
secret against either public key, and opens nothing. The resume token is in
clear only on `InMemoryTransport`, which has no wire; Steam's transport encrypts
on its own (below). What the outer layer still does not stop is an active man in
the middle of the hello: no public key is authenticated.

**DECIDED 2026-09-06 —** RustCrypto is taken when netcode starts —
`x25519-dalek`, `chacha20poly1305`, `hmac` and `sha2` — and the Noise handshake
stands as decided. Cryptography is the standing exception to writing it here,
and RustCrypto is the sanctioned Rust answer. It schedules nothing before the
transport exists; the dependencies land with that slice, not ahead of it.

**Open question, not yet asked:** how `SteamTransport` stands against the
encryption rule. It seals nothing itself — `crates/crcbl-steam/src/net/` never
mentions encryption (grep, 2026-09-24) — so whatever confidentiality it has is
Valve's networking layer's, which the rule as written does not cover and nothing
here has verified. Either the rule names Steam's transport-level encryption as
satisfying it, or the payload is sealed on top. **Decided 2026-09-25: Steam's
transport encryption satisfies the rule, on one condition.** Valve documents
Steam Networking Sockets connections as authenticated and encrypted (AES-GCM,
keyed through Steam-signed certificates) unless a caller sets the `Unencrypted`
connection option, which `crcbl-steam` never sets: read 2026-09-25,
`SteamTransport`'s `ConnectP2P` and `SteamListener::open`'s
`CreateListenSocketP2P` both pass zero options and a null options pointer.
Sealing again on top would pay twice for the same property. The condition is
held by `net::listener::tests::no_p2p_call_passes_steam_a_connection_option`
(2026-09-25), which fails if either call passes an option. Not verified on the
wire; Valve's documentation is the evidence.

### The channel table: four channels, and the seam has two (2026-08-27)

**Partly built.** `crcbl_net::transport::MessageKind` is
`Reliable | Unreliable`, with `send_reliable` / `send_unreliable` and a
`recv_reliable` a backend may override so control traffic is not starved. The
plan's table:

- **reliable-ordered** (commands, events, chat, console) — built. `kind` is a
  truthful label on a received message and an ignored field on a sent one; every
  implementation overwrites it, so a mismatched field cannot silently reroute
  anything.
- **unreliable-sequenced** (snapshots; latest wins, drops fine, no resend) —
  **built in the packet layer, and behind the seam only on UDP.**
  `crcbl_net::reliable::Channel::UnreliableSequenced` (2026-09-30) drops a
  packet older than the newest it delivered and never resends, and
  `crcbl_net::udp::UdpTransport` routes `send_unreliable` to it (see the entry
  above); no other `Transport` sequences. Through the seam, `Unreliable` still
  promises only "may be dropped or reordered". What actually stops a stale
  snapshot beating a fresh one is a layer up: `crcbl_net::delta` refuses a delta
  whose tick is not newer than the baseline's. Lateness is rejected at apply
  time rather than prevented at the channel.
- **reliable-fragmented** (bulk: a join-in-progress snapshot, replays) —
  **folded into reliable-ordered in the packet layer**: `crcbl_net::reliable`'s
  reliable channel fragments and reassembles up to `MAX_RELIABLE_MESSAGE_BYTES`,
  which clears the in-memory limit, and `UdpTransport::send_reliable` reaches
  it. Over `InMemoryTransport`, `MAX_IN_MEMORY_MESSAGE_BYTES` (64 KiB) _refuses_
  an oversized message; nothing reassembles. A separate bulk channel, so a large
  transfer does not head-of-line block commands, is not built: a command queued
  behind a large message goes out alongside its fragments but is delivered after
  it. (`SteamTransport` accepts up to its own `MAX_MESSAGE_BYTES`, Steam's send
  limit, and leaves the splitting to Valve's layer.)
- **unreliable-event** (added 2026-07-27: footstep and gunfire cues, impact VFX;
  tick-stamped, fire-and-forget, late = dropped) — no representation at all.

**What it would take, and the trap:** whoever adds sequencing to the channel
must keep the delta tick check rather than replace it — the two catch different
things, and only one of them survives a transport swap.

**What it blocks:** a join-in-progress snapshot larger than 64 KiB has no path
over `InMemoryTransport`; transient cues have nowhere to ride but
reliable-ordered, where one loss head-of-line blocks them into a stale burst.

### Quantization, the priority/budget encoder, and the one-datagram rule (2026-08-27)

**The budget, the priority accumulator, quantization and the rate drop are built
(2026-10-01); relevance and the predicted-component exemption are not.**

**Built:** `crcbl_net::budget`. `crcbl_server`'s `PeerSession::send_snapshot`
diffs against the acked baseline, then `PriorityAccumulator::fit` (one per
(client, sector), in `SessionManager` beside `last_acked_ticks` and
`baseline_stores`) trims the delta to `snapshot_budget` of the transport's
`Transport::max_unreliable_message_bytes`, and the server retains
`Fitted::baseline_after` — what the client will hold — rather than the full
state. Removals pack first; a keyframe is fitted like a delta; a system with
nothing packed is left out; an entry no snapshot could carry is withheld as
`Fitted::oversized` while the rest ships; only framing past the budget is
`BudgetTooSmall`, which the host records as `SnapshotTooLarge`. The module docs
state how each ack-baseline invariant survives. Tests:
`crcbl_net::budget::tests` (rotation bound, convergence under loss, no removal
or revert, removals first and deferred, budget never exceeded, byte-identical
output, ties, relevance, fitted join keyframe, the withheld oversized update,
the framing refusal, systems left out) and
`host::udp_tests::a_session_changing_more_than_a_datagram_holds_updates_back_and_converges`,
each shown red by a mutation.

**Behaviour, not a bug: that UDP test can time out under heavy load.** It runs
real loopback sockets against wall time and gives up at `udp_tests`'
`WAIT_LIMIT`. On 2026-10-06 it failed once with "gave up waiting for the client
to converge" while three worktrees compiled on this machine, then passed ten
runs in a row alone (about 0.18 s each) and in the full suite. A failure of it
during a loaded local run wants a rerun before a diagnosis; one that repeats on
an idle machine or in CI is real.

**Built: the rate drop** (2026-10-01), `crcbl_server::cadence`. Each
`PeerSession` holds a `SnapshotCadence`: a snapshot every tick, stepping to
every second then every third tick (`SNAPSHOT_INTERVAL_STEPS`) after
`STEP_DOWN_AFTER` consecutive snapshots that held something back, and back up
after `STEP_UP_AFTER` consecutive snapshots within `HEADROOM` of their budget.
`Host::emit_snapshots` and `Server::tick` ask each session whether it is due;
`Host::peer_stats` / `Server::peer_stats` report the interval, and
`crcbl::lan`'s F3 section lists it per peer. Keyframe recovery counts snapshots
(`KEYFRAME_RECOVERY_SNAPSHOTS`). Tests, each shown red by a mutation:
`cadence::tests` (each step and not past the last, due spacing, no flapping on
an alternating pattern, step up on headroom and not on a tight fit) and
`host::rate_tests` (a congested peer slowed alone and restored, recovery after
its snapshots at the slow rate, the client interpolating at the slowest
interval, an oversized entity not stopping the others).

**Built: quantization,** `crcbl_ecs::quantize` — in the ECS beside
`SystemTrait::replicate` and `ComponentHash`, because physics declares a schema
and must not depend on `crcbl-net` and its cryptography. A component implements
`Quantized` (a constant schema of `Field`s, each an `Exact`, `Fixed`, `Half` or
`Rotation` codec); fields bit-pack with no alignment and the decoder refuses a
wrong length, a set padding bit or a code never written. Out of range is refused
(`QuantizeError::Unrepresentable`), never clamped. `PhysicsSystem::replicate`
writes `Transform::encode_wire`: 16 bytes (24-bit fixed point per axis over
`±Transform::WIRE_POSITION_EXTENT`, smallest-three at
`Transform::WIRE_ROTATION_BITS`), or the 56-byte exact form for a body outside
the range, told apart by length. Because it quantizes inside `replicate`, the
server's byte comparison sees a sub-quantum move as no change; `hash_state`
still reads unquantized transforms, so the determinism hashes did not move. The
client reads transforms only from the physics system's entries (by
`replicated_system_id(PhysicsSystem::NAME)`, now in `crcbl-net`), since any 16
bytes decode. `ProtocolCompatibility::DEFAULT` went to version 6 for the wire
change. Measured by
`crcbl_server::tests::quantized_transforms_shrink_a_snapshot_and_fit_more_entities_a_datagram`
on 200 transforms: 13661 bytes exact against 5661 quantized (2.41×), and a
1133-byte UDP budget holds 38 quantized transforms against 15 exact. Tests, each
shown red by a mutation: `crcbl_ecs::quantize::tests` (binary16 against known
patterns and all 65 536 round trips, fixed-point edges and half-quantum round
trips, smallest-three's largest-component choice, `q ≡ -q`, bound and ties, the
exact schema's identity bytes, refusals), `crcbl_phys` (`components::tests` wire
round trip and fallback, `system::tests` sub-quantum bytes and the hash over
unquantized state), the server's sub-quantum delta, the client's physics-only
read, and `client_server_session`'s convergence to the quantized value.

**Left, and what each would take:**

- **Sector-local positions are world positions today.** Every snapshot is
  `SectorId::ZERO` and physics never rebases, so the quantized range is centred
  on the world origin and bounded by the scenes that replicate, not by
  `crcbl_core::SECTOR_SIZE`. Once sectors are populated and positions rebased to
  `WorldPos`'s `[0, SECTOR_SIZE)`, 24 bits over a whole sector is a sixteenth of
  a metre per step: either the range stays a sub-region around what a client
  watches (needing an origin on the wire), or the bit count grows. The exact
  fallback keeps any position correct meanwhile, at 56 bytes. Not decided.
- **Nothing uses `Codec::Half` yet.** Velocities are not replicated (replication
  carries transforms only), so the half-float codec is tested and unused until a
  component declares one.
- **Prediction must compare in the same encoded space.** When a predicted
  component lands, reconciliation compares the server's quantized value, not its
  own unquantized one, or every correction looks like a misprediction of up to
  half a quantum. Nothing predicts yet.
- **The fuzz target decodes the new surface** (`Transform::decode_wire` and a
  schema of every codec), but the corpus has no named seed for either.
- **The rate drop's thresholds are unmeasured on a real link.**
  `crcbl_server::cadence`'s `STEP_DOWN_AFTER`, `STEP_UP_AFTER` and `HEADROOM`
  were chosen, not tuned: every test drives them over in-memory links with a
  narrow reported limit. Its signal is only what the budget held back, so a link
  that fits every snapshot and still loses packets, or a session whose datagrams
  fit but whose bandwidth does not, is never slowed; RTT, loss and send
  bandwidth are not inputs, though the netgraph now shows each per peer
  (`crcbl::lan::netgraph`, from `EndpointStats::recent`). Decided 2026-10-01 for
  the long term: steps are tick-rate fractions (`SNAPSHOT_INTERVAL_STEPS`), per
  session, with distinct down and up thresholds; a withheld oversized update
  does not count against the rate.
- **Relevance** is `DEFAULT_RELEVANCE` for every update: `fit` takes a
  `Fn(system_id, entity_bits) -> NonZeroU32`, and `send_snapshot` passes the
  constant. A game's interest model (distance, view, ownership) is what would
  supply it, through `HostConfig` or a `HostModule` method; none exists yet.
- **The predicted-component exemption** is not built because nothing predicts:
  `crcbl-client` has interpolation and no prediction (the notes: _Prediction is
  hooks, not an implementation_). When prediction lands, a predicted entity's
  updates must never be held back — a relevance of its own is not enough, since
  a big enough backlog can still outrank it; it needs packing first, like
  removals.
- **A recovery keyframe withdraws what it holds back.** A keyframe after acks
  stall or the client's baseline is evicted replaces the client's state, so an
  entity it cannot fit disappears on the client until a later delta adds it
  (within the rotation bound). A join loses nothing — the client held nothing.
  Closing it needs either a keyframe that keeps unlisted entities, which the
  server cannot then track exactly, or state on the reliable channel, which the
  notes refuse. Not tested beyond the join case.
- **An entity whose one update exceeds a datagram is stale on every client** for
  as long as it stays too long: `fit` withholds it (`Fitted::oversized`) and the
  session carries on, and the host counts and names it
  (`PeerStats::oversized_updates`, `UpdateTooLarge`). Until 2026-10-01 `fit`
  refused the whole snapshot instead, stalling every other entity of the
  session. Getting the entity itself across is deferred: splitting a component
  across snapshots (a per-field mask, or fragments the client reassembles before
  applying) or giving such an entity its own reliable path, which the notes
  refuse for state. Either needs a design for how the ack baseline tracks a
  partly delivered component.
- **A system with no entities still costs its 16-byte header in every delta.**
  `fit` drops a system with nothing packed only when the diff shows it held
  something (`SystemDelta::unchanged_count` above zero) or every entry was held
  back: a system empty on both sides cannot be told from one newly created
  empty, which must be named for the client to create it. Telling them apart
  needs the previous baseline in `fit`; not worth it while such systems are
  rare. `fit` also relies on `unchanged_count`, which only a server-side diff
  fills in — a decoded delta always reads zero there — so it must never be fed a
  delta off the wire.
- **Steam reports the default limit.** `SteamTransport` does not override
  `max_unreliable_message_bytes`, so it is budgeted at
  `MAX_IN_MEMORY_MESSAGE_BYTES`, under its own `MAX_MESSAGE_BYTES`, and Steam
  fragments an unreliable message past its MTU itself. Whether to budget Steam
  snapshots to one of its packets instead is untested and the owner's call.
- **A failed send still resets what it packed.** `fit` runs before the seal and
  the send, so a snapshot the transport then refuses costs its packed updates
  their accumulated priority. They are pending still and ship later; only the
  order suffers.
- **Delta granularity** is whole-component-on-change, now over the quantized
  form, and moves to per-field masks only when towers' numbers justify it.
  **They do not yet** (2026-10-01, measured again 2026-10-04 once a creep
  carried its health and a tag): four players winning the whole table with every
  wave brought forward peak at 30 creeps, and the largest snapshot the host
  sends is 857 of `MAX_UNRELIABLE_PAYLOAD`'s 1158 bytes, with no update held
  back
  (`crcbl_towers::lan::tests::the_towers_snapshot_fits_one_datagram_through_the_table_with_nothing_held_back`,
  which prints both). A creep is a whole-component change every tick anyway — it
  moves — so masks would save little there.

**Hard contract, now enforced:** a steady-state snapshot fits a single
~1200-byte datagram, because only the reliable channel fragments. Exceeding it
sheds by priority, never silently fragments.

### Netgraph HUD, LAN discovery (2026-08-27)

**The netgraph is built (2026-10-04): `crcbl::lan::netgraph`.** A "net" section
beside "lan", a row per peer on a host and the one link on a joiner, with a
graph of the round trip, the loss and the snapshot per link; towers and the
sandbox add it. Decided for the long term:

- **It lives in the umbrella's `crcbl::lan`, not in `crcbl-client`.** This
  supersedes the 2026-09-24 placement under _The debug overlay, and what is left
  of it_: a host's rows need `crcbl-server`'s peers as much as a joiner's need
  `crcbl-client`, the history is fed by whoever runs the frame
  (`LanHost::frame`, `LanClient::frame`), and `crcbl::lan` already names both
  halves and the panel. Neither the client nor the server crate depends on
  `crcbl-ui`, and this keeps it so. A sample adds it with one
  `panel.add(lan.netgraph())`.
- **The figures are the packet layer's.** Round trip and jitter are
  `RttEstimator`'s RFC 6298 SRTT and RTTVAR — jitter is the mean deviation of
  the round trip, not RFC 3550's interarrival jitter, which is what the client's
  `PlayoutStats::jitter` reports. Loss, resends and bytes each way are counted
  per `STATS_BUCKET` (100 ms) inside `Endpoint` and read over `STATS_WINDOW`
  (one second, complete buckets only, so a reading moves once a bucket and a
  rate is always a whole window's count over its whole length):
  `EndpointStats::recent`. The loss column is that window's, not the smoothed
  `packet_loss`, which averages from the link's start and lags a link that just
  went bad. The window sits in the endpoint because it owns the clock and the
  counters; a meter outside would need the counters' timing back.
- **A host reaches its peers through `Transport::link_stats`**, default `None`,
  answered by `UdpTransport` once keyed and passed through by
  `ConditionSimulator`. A link that measures nothing — a listen host's own
  player on an in-memory pair, a link connecting or down — reads as dashes,
  never as a perfect link.
- **The snapshot size is the last sealed snapshot**, per peer on a host
  (`PeerStats::last_snapshot_bytes`) and as opened on a client
  (`Client::last_snapshot_bytes`); `Host::largest_snapshot_bytes` stays the
  high-water mark the "lan" section shows.
- **History:** a sample per `HISTORY_INTERVAL` (100 ms) on the interval's
  boundaries, `HISTORY_SAMPLES` (64) held — about six seconds. Round-trip graphs
  share one scale across links, the largest sample but no less than
  `RTT_SCALE_FLOOR_MS` (20 ms), so peers compare and LAN noise is not drawn as a
  spike; the snapshot graph's full scale is `MAX_UNRELIABLE_PAYLOAD`.
- **Graphs are bars in `crcbl-ui`** (`DebugSection::graph`, a block per sample
  in the debug tree), not a polyline primitive: the draw list has rects and the
  tree lays them out beside the label column with nothing new in the renderer.

**Its follow-ups, decided 2026-10-04 for the long term:**

- **A joiner's playout is four rows under its link, not more columns.** The link
  table is already seven columns; `buffered` (`PlayoutStats::buffered`, the
  newest snapshot's tick less playback, as time), `playout delay`,
  `arrival jitter … (RFC 3550)` and `tick lead` (`Client::tick_lead`) are a row
  each, read through `LinkReading::of_client` into `LinkReading::playout`. The
  link table's jitter column is now headed `rttvar`, so the two jitters — the
  round trip's RFC 6298 deviation and the snapshots' RFC 3550 interarrival
  jitter — never share a name. A host's links carry no playout.
- **The tick lead is the newest tick stamped on an input less the newest
  snapshot's**, signed — since 2026-10-05 the steered quantity: the input clock
  (`crcbl_client::input_lead`) keeps it near a round trip plus the margin. The
  input lead, the server's margin and the input clock's steps are three more
  rows (`input lead`, `input margin`, `input steps`), and a host shows each
  peer's late and early counts as a `peer N inputs` row after the table. A
  host's tick lead per peer still needs the client to report it; nothing does.
- **`towers --serve` prints a line per player under its status line**:
  `  peer N: rtt R ms, loss L%, in I B/s, out O B/s` (`LinkReading::summary`),
  from the host's netgraph as of the last frame, players gone since then left
  out. The headline stays the first line and unchanged, so it still reads, and
  greps, as before; only its news prints the block early, and a link's figures
  moving waits for `STATUS_INTERVAL` or `status`. **Considered and declined: a
  `net` console command printing the whole table.** The extra columns — the
  round trip's deviation, resends, the snapshot's size — are debugging a
  joiner's F3 panel already shows of its own link, and printing a debug section
  as text would be a second renderer of it. Add one if an operator needs resends
  or snapshot sizes from the server's end.
- **`crcbl_server::Server::peer_link_stats()` is built**, with no peer id:
  `Server` holds one client and already reads it as `peer_stats()`. Nothing
  shows a netgraph over a `Server` yet; `LinkReading` takes it when one does.
- **Loss is graphed**, a bar per sample of the window's loss against
  `LOSS_SCALE_PERCENT`, under each link's round trip.

**What the netgraph left, and what each would take:**

- **The Steam path has none.** `SteamTransport` does not implement `link_stats`:
  `crcbl-steam` binds `GetConnectionInfo` but not `GetConnectionRealTimeStatus`,
  which is where Steam reports ping, connection quality each way, packets and
  bytes a second, and what is queued. Building it is FFI work — a manifest
  entry, the `SteamNetConnectionRealTimeStatus_t` layout with its drift check,
  the fake library's answer — and needs a decision on the mapping: Steam gives
  no round-trip deviation and no resend count, and `EndpointStats` reading zero
  for either would show a perfect link where nothing was measured. Left out of
  the 2026-10-04 slice, which took no `unsafe`; the sandbox's Steam link would
  then add the section as `crcbl::lan` does.
- **Bandwidth each way is a number, not a graph.** Another two graphs per peer
  would double the section's height again; add them when someone needs to see
  one over time.
- **Coverage gaps:** the graph's look has never been seen — its tests are
  draw-list rects, like the rest of the overlay (_Coverage gaps_). Towers'
  waiting-on-a-join branch (`joining.lan().netgraph()`) is not covered by a
  test; the joined and hosting ones are. Every figure was checked over loopback
  and scripted wires, none on a real LAN: the playout rows over an in-memory
  pair behind a seeded `ConditionSimulator`, the serve lines over UDP loopback.
  Nobody has read the serve block in a real terminal beside a server's log
  lines.

**Built (slice D1): `crcbl_net::udp::discovery`**, native only like `udp`. A
host's `Announcer` binds `DISCOVERY_PORT`, answers each padded query with a
fixed-size announce (protocol id, the listener's port, players and maximum, the
`ProtocolCompatibility` fields, a name capped at `MAX_NAME_BYTES`) and
broadcasts it every `ANNOUNCE_INTERVAL`. A client's `Browser` binds an ephemeral
port, queries the IPv4 broadcast address every `QUERY_INTERVAL`, and lists a
`HostEntry` per host heard within `HOST_EXPIRY`. The connect address is the
announce's source IP with the announced port. A query shorter than `QUERY_BYTES`
(at least `ANNOUNCE_BYTES`) goes unanswered, so nothing amplifies. Tests (all
loopback, all on port 0, each shown red by a mutation): the layouts, round
trips, a refusal table and seeded arbitrary bytes, the connect address, dedupe,
the host cap, sorting, expiry on a `ManualClock`, a directed query listing the
host, the padding rule on the wire, the broadcast send path aimed at a loopback
socket, a silent network, and an oversized datagram.

Announcements authenticate nothing, and direct connect by address stays in every
sample's lobby beside discovery. On the Steam path, lobbies
(`crcbl_steam::matchmaking`) cover finding a session, through Valve's backend
rather than the LAN.

**Why the browser queries instead of listening:** only a socket bound to the
discovery port hears a broadcast, and `std::net::UdpSocket` cannot set
`SO_REUSEADDR`/`SO_REUSEPORT`, so only one process per machine can bind it. The
browser asks from an ephemeral port instead; any number run on one machine. The
price is **one announcer per machine on `DISCOVERY_PORT`**: a second host on the
same machine fails its bind. It can bind another port, but then only a browser
that queries that port directly finds it. Taking `socket2` for address reuse
would lift that, and so would one announcer answering for several local hosts.
Either is the owner's call.

**Left, and what each would take:**

- **A LAN lobby's model is `crcbl::lan::lobby`, its look the game's — decided
  2026-10-03, long term.** `lobby::Lobby` owns browser polling, the
  joinable/passed-over sort (`Unjoinable`, from the announced compatibility and
  room), the typed address and its refusals (`PickRefused`), the pick's
  `LobbyChoice`, and the `LobbyNotice` a failed join or ended session leaves.
  Each game draws its own menu from it in its own words and starts what a choice
  asks for: towers keeps its solo run, its map and its rows
  (`crcbl_towers::lobby`); the sandbox's is `apps/sandbox/src/lobby.rs`
  (offline, host, a row per host, connect). A third game takes the model, not
  either game's menu. Considered and declined: a shared menu builder in the
  engine — the two lobbies already differ in rows (solo vs offline) and a shared
  one would grow a flag per game.
- **The sandbox's lobby is not run against a real LAN, nor windowed.** A native
  `sandbox` with no session flag, `--headless` or `--frames` opens on it
  (2026-10-03). Every test drives it on loopback with the browser's query sent
  straight to a host's announcer; the real one binds every interface and queries
  the broadcast address, as towers' does. Manual check: `sandbox` on two
  machines, one picking HOST and the other its row.
- **The sandbox's lobby has no join timeout of its own.** A join waits in the
  lobby until the host admits it, refuses it, or the link ends — the transport's
  `CONNECT_TIMEOUT` for an address nobody answers (`Ended::Lost` through
  `Lan::standing`). Towers adds `JOIN_TIMEOUT` because its join also waits for a
  map; the sandbox has nothing after admission to wait for. Not tested: a host
  that accepts the link and never finishes the handshake.
- **The sandbox lobby's Steam key isolation is not observed.** While the lobby
  is up `Sandbox::key_event` returns before `SteamLink::key_event`; dropping
  that `return` survives every test, because the link is inert without the
  `steam` feature and a live client. Only a `--features steam` run by hand shows
  it.
- **Link-local multicast is not sent.** The design wanted it beside broadcast,
  because networks disagree about which they forward. Receiving multicast needs
  the discovery port bound too (`join_multicast_v4` on a bound socket), so it
  has the same one-listener limit.
- **One interface only.** `Ipv4Addr::BROADCAST` goes out the interface the OS
  picks. A subnet-directed broadcast per interface needs the interface list,
  which `std` does not give.
- **No IPv6.** Broadcast is IPv4. IPv6 discovery would be multicast (`ff02::1`
  or a group of its own), with the same bind problem.
- **The announce carries no game or mode, and no password flag.** The design
  listed both. Nothing has a password to flag, and a game or mode string would
  be a second capped field like the name. Add them with the lobby that shows
  them, as a `DISCOVERY_VERSION` bump.
- **The name is shown as sent.** Control characters are refused, but bidi
  overrides and look-alike characters pass. The UI has to treat it as untrusted
  text.
- **The periodic broadcast has no test receiving it.** No test sends to a
  broadcast address, since whether a CI runner delivers broadcast is the
  runner's business. The send path is checked through `SO_BROADCAST` on both
  sockets and the periodic send aimed at a loopback socket; the receive path
  through directed queries.
- **Two processes on one host have not been shown to find each other.** The
  tests run both ends in one process over loopback. A test starting a second
  process (a small binary, or the test binary re-executed with an argument)
  would close that. It is the remaining half of the design's "tests it owes".
- **Run only on Windows locally.** Linux and macOS clippy is clean. The Linux
  and macOS test jobs are the first run there. The oversized-datagram test
  accepts either count on purpose: Windows refuses the read (`receive_errors`),
  and other platforms cut the datagram to the buffer (`malformed`).

**The trap still stands:** a lobby that hangs on a silent network. The browser
never blocks (`a_silent_network_is_an_empty_list`), so a lobby that hangs will
have added the wait itself.

### Netcode: multi-sector subscription and entity migration are design only (2026-09-24)

Sectors are the wire architecture (the rule is in the notes). Sector-scoped
envelopes and (client, sector) baselines are built (`SessionManager`'s
per-sector `last_acked_ticks` / `baseline_stores`). Subscription as the
primitive is not: subscribing a client to a sector set (its bubble plus a
margin, server-controlled), subscribe = full sector state through the
join-in-progress machinery, unsubscribe = bulk destroy, and events and scene
chunks scoped the same way (stage 6 streaming and net subscription are one
concept). The sector ownership table (sector → sim instance) and the explicit
entity migration on a boundary crossing — an index move plus a `WorldPos` rebase
in-process, the same event over a transport later — are not built either; that
table is the server-meshing seam. Spectators and recordings would subscribe the
same way. Everything degenerates to one sector today, and it activates with
physics bubbles and streaming (P11, orbit is the proof). Verified: no
subscription, ownership or migration symbol in `crcbl-net` or `crcbl-server`
(grep, 2026-09-24).

### Netcode test matrix (2026-08-27)

**Partly verified.** A fuzz target tree exists at `crates/crcbl-net/fuzz`, and
`crates/crcbl-net/tests/replication.rs` is the crate's integration suite. The
condition simulator (`condition.rs`) and inbound rate limiting (`rate_limit.rs`)
are built, so the machinery the soak needs is there. **The reliability soak
exists for the packet layer** (2026-09-30): `crcbl_net::reliable`'s tests run
two endpoints through the condition simulator and check both channel properties
below across many seeds. What it does not cover is the same soak through a real
socket: `crcbl_net::udp`'s tests run loopback, which neither loses nor reorders
on its own, and bend the traffic only through a hand-driven proxy (replay,
tamper, one reordering). A lossy socket soak would need a proxy that drops and
delays by seed, or the condition simulator under the socket.

The plan's matrix: a reliability soak under the condition simulator (loss up to
30%, reorder, duplication) where every reliable message arrives in order and the
sequenced channel never delivers stale over fresh; the fuzzed decode corpus; a
handshake matrix where every version and schema mismatch refuses cleanly;
reconnect after a scripted drop resuming within the grace window with state-hash
continuity; and a towers 4-player session under budget with the numbers
recorded.

**Not verified by me:** whether the reliability soak, the handshake matrix, the
reconnect-with-hash-continuity test and the bandwidth measurement actually exist
as tests. I read the modules, not the test list.

**Certain:** the bandwidth row does not exist yet, though it now can. Towers
plays co-op over UDP (2026-10-01), and a 4-player loopback session through the
whole table is a test that measures its largest snapshot (857 of 1158 bytes; see
_Quantization, the priority/budget encoder, and the one-datagram rule_) — a
size, not a rate. The row wants bytes a second per client, a window over
`UdpTransport::stats`' byte counters on the host's peers, recorded from that
session.

## Auth (`docs/plan/27-auth.md`)

### No trust tiers exist, and tier 1's row overstates the baseline (2026-08-27)

**Not built.** `crcbl_net::handshake::Hello` carries a protocol version, an
engine build id, a schema hash and, since 2026-10-05, the client's `PlayerId`
(below). There is no tier field and no notion of "authenticated" above the
transport: the `PlayerId` is self-asserted, and nothing tells a server whether
to believe it.

**The row was wrong in the optimistic direction, and on UDP no longer is.** Tier
1 claims "encrypted vs passive snooping". When this entry was written nothing
encrypted, and the per-session HMAC was keyed on a token that travels in the
clear in `Accept`. Since slice C (2026-09-30) every UDP datagram after the hello
is AEAD-sealed under X25519-agreed keys, so on UDP the row holds: private
against a passive observer, MITM-able, identity self-asserted — see _Session
crypto, as it stands_ under the netcode entries. `InMemoryTransport` has no wire
and Steam's transport is Valve's encryption.

**What it blocks:** every feature gated on `authenticated + PlayerId` — a ban
that holds against a player who changes their id, ranked results — and the
netcode's "no competitive claims" caveat (its trust rule, in
`docs/notes/simulation.md`), which this document says resolves here and does
not.

### `PlayerId`: built self-asserted, and what it unblocked (2026-10-05)

**Built.** `crcbl_core::PlayerId` (re-exported as `crcbl_net::PlayerId`), in
`crcbl-core` so `crcbl-net`, `crcbl-server`, `crcbl-store` and `crcbl-ecs` can
all name it. The decisions, each recorded so it is not re-argued:

- **A random 128-bit id the client draws once and keeps**, not a server-assigned
  per-session index. The plans that key on it — the denylist, the stash, voice
  mute, replay attribution — all need it to survive a reconnect and a client
  restart. 128 bits rather than `27-auth.md`'s 64 because nothing coordinates
  who draws what: the width is what keeps two players from colliding and one
  player's id from being guessed. A backend-minted id of any narrower width fits
  inside it if a tier 3 ever exists.
- **Kept apart from the per-session numbers.** `crcbl_net::SessionId` and
  `crcbl_server::PeerId` still name one session and are never reused;
  `Host::player(peer)` and `Host::peer_of(player)` map between them.
- **Self-asserted, and said so** — in `PlayerId`'s module docs, `crcbl_server`'s
  `bans` docs, towers' serve docs and `docs/notes/simulation.md`. On an open
  (LAN) server anyone who learns an id can present it; a ban holds back only a
  player who keeps their id. The id is no secret from the server (it logs it on
  each join and the towers status line prints it, so an operator can ban it) and
  is never sent to other players. Auth was not built; the type does not change
  when an authenticated tier binds it into the handshake.
- **Wire:** `Hello` gained `player`, 16 bytes after `generation`, and
  `ProtocolCompatibility::DEFAULT` is protocol version 8. Fuzz seeds
  `hello-minimal`, `hello-truncated` and `hello-invalid-session-flag` were
  regenerated and are pinned in `tests/corpus.rs`'s
  `named_hello_seeds_reach_their_intended_paths`.
- **One session a player (decided):** a fresh hello naming a player whose
  session is _connected_ is refused with `RejectReason::DUPLICATE_PLAYER`, which
  is transient, so the client retries with its backoff; a fresh hello naming a
  player whose link _dropped_ ends that lost session (`PeerEvent::Left`) and
  admits the new one — a restarted client, which lost its resume token. Chosen
  over kick-the-first because at this tier kick-the-first lets anyone who knows
  an id boot its player over and over; refuse-the-second protects the incumbent,
  and the crash case still recovers once the old link times out. A resume or a
  re-hello naming another player than its session's is refused as
  `INVALID_SESSION_TOKEN` ("the session belongs to another player"). The
  single-client `crcbl_server::Server` only records the player
  (`Server::player`); it checks nothing, having one session.
- **`RejectReason::BANNED` is permanent** (`is_permanent`): the client stops
  retrying and shows the reason (`Client::handshake_refusal`), as towers' join
  failure does. A forged ban can wedge a client until it re-joins, as a forged
  version mismatch already can; on UDP forging one takes an active man in the
  middle.
- **Client persistence:** `crcbl_store::identity` — `load_or_create` over the
  same `record::Backing` a `Record` uses (`player.id` in the config directory
  natively, the OPFS store in a browser), `for_app(app, headless)` with a fixed
  `HEADLESS_PLAYER_SEED` id for headless runs, and a fresh id each run where no
  store exists. Drawn from `crcbl_rand::entropy`, the workspace's entropy seam
  (`crcbl-store` gained the `crcbl-rand` edge; no new crate). An id that cannot
  be read is never written over: a failed read, a browser store still restoring
  (`IdentityError::NotResident`) and a newer format version each refuse; only a
  plainly damaged file is replaced. `crcbl::lan::LanGame::player_id` is what
  towers and the sandbox call; the editor's join uses `for_app` under its own
  config name. `Client::new_with_compatibility` takes the id, with no default.
- **First consumer, the server-local denylist:** `crcbl_server::Denylist` on
  `Host` (`ban` kicks whoever holds the id, `unban`, `set_denylist`), refused at
  the handshake ahead of resume and admission; `crcbl::lan::bans` keeps it in a
  text file (a line a ban, hand-editable) through `write_atomic`, and
  `LanHost::keep_bans` / `ban` / `unban` read and write it. Towers' `--serve`
  console has `ban PLAYER [REASON]`, `unban PLAYER` and `bans`, the list in
  `towers-bans.txt` beside its run in the data directory.

**What it unblocked, of the four documents that keyed on it:**

- **Bans and moderation (server-local denylist): built**, above. What is left:
  `crcbl edit --serve` and the sandbox have no ban console (only towers'
  dedicated server does, and a listen host's player has no console command for
  it); `crcbl admin` over the console command path (`27-auth.md`) is not built;
  a kicked banned player is told `SessionEndReason::KICKED` ("the host removed
  this player") and reads the ban's reason only on their next join — a `BANNED`
  end reason would need a new `SessionEndReason` code.
- **Replay attribution: built (2026-10-06); spectator POV: not built.** A
  recording names each peer's player and the module reads it the same live and
  re-simulated. The decisions:
  - **The player rides the join, not each input.** A peer's player cannot change
    within its session (a re-hello or resume naming another is refused), so the
    roster's join is the one place it is said; a field on every frame would
    repeat it every tick. `RosterChangeKind::Joined(Option<PlayerId>)` in
    `crcbl_store::replay` and
    `crcbl_server::RosterChange::Joined(PeerId, Option<PlayerId>)`; a live host
    always records `Some`.
  - **Format version 4, a roster kind of its own**: a join that names its player
    is kind 6 with the 16 bytes after the peer, and kind 1 keeps version 3's
    layout and now means "player not recorded". Chosen over widening kind 1 so a
    version 3 track is a version 4 track unchanged, and the migration step is
    the identity.
  - **Old recordings migrate, the id unknown — not refused.** A replay is
    migrated on read by a chain of pure steps over its input section
    (`crcbl_store::replay`'s `migrate` module: `STEPS`, `OLDEST_MIGRATABLE`, the
    build-time assertion), following the save container's chain; the header and
    entries are laid out alike in every version, so only the section is
    rewritten. This replaced the reader's per-version branches for versions 1
    and 2 as well, so one reader reads every file. Consequences, each pinned by
    a test: a version 2 header over a section-less body is now refused as
    `Truncated("state hashes")` rather than `"sets"` (the migration's empty
    track count is the only count there); and a version 3 header over a kind 6
    join, which no version 3 writer wrote, reads as the same version 4 file
    would rather than being refused (a step adds no trust; the current reader's
    rules still hold).
  - **The spool is version 2** (`spool::SPOOL_FORMAT_VERSION`) though its
    records are laid out as before, so an older build refuses a spool holding
    named joins by its version instead of stopping at the first join; a version
    1 spool recovers through the same reader.
  - **The module's view**: `crcbl_ecs::ClientInputs::player()`, `None` for input
    with no session, a server no hello reached, or a migrated recording's join;
    `ClientInputs::with_player` names one, `new` names none. `PeerInputs::iter`
    hands each peer's; the single-client `Server` hands its session's.
    `Host::step` takes the players beside the frames and asserts the two are as
    long.
  - **A re-simulation refuses one player on two seats**
    (`RosterFault::PlayerAdmitted`), as a live host holds one session a player;
    joins naming nobody are never compared.
  - **POV: nothing to pick by yet.** No replay tooling has a POV or follow
    concept — the container has no POV track, recordings carry no output entries
    for a viewer to play, and no spectator connection exists (_Replay: nothing
    records, and the viewing and spectating consumers are unbuilt_). When one is
    built it should follow a `PlayerId` read from the peer track's joins (a
    peer's number is per session, the player is what a caster names), and a
    migrated recording's joins name nobody, so a POV over one falls back to the
    peer.
  - **Not verified:** no shipped game module reads `ClientInputs::player` yet,
    so towers' and the sandbox's re-simulation pins did not move and do not
    exercise it; the players reach a module's hash only in `host::frames_tests`
    (its `Seen` digest) and through a file only in `crcbl::replay_record`'s
    `a_resimulation_from_the_file_names_the_players_the_live_module_read`, both
    over in-process transports. Towers' `quit` test checks that a UDP-served
    recording's two joins each name a player, not which.
- **The server-side stash keyed by `PlayerId` (`34-inventory.md`): built
  (2026-10-06)** as `crcbl_inventory::stash`, with store-crossing moves as
  ordinary transactions of one `Inventory`. No sample has a server that keeps
  one; see _The move protocol and the stash_ under the inventory heading.
- **Per-player voice mute (`32-voip.md`): unblocked, not built.** No voice
  exists.

**Behaviour that surprised, not a bug:** two headless clients of one server
present the same id (`HEADLESS_PLAYER_SEED`) and the second is refused as a
duplicate; tests that join several pick their own seeds with
`PlayerId::from_seed`. `apps/bracket`'s `queue::PlayerId` stays a sample type —
a `u32` index into its simulated population — unrelated to the engine's.

**Not verified:** the browser arm of `crcbl_store::identity` compiles for
`wasm32` (CI's wasm clippy and rustdoc) but no browser build calls it, since web
builds have no networking; and, as with every LAN wiring test, the ban flow ran
over loopback in one process only.

### The samples this document says prove tiers do not (2026-08-27)

**Shipped, and doing none of it.** The 2026-08-09 LAN correction says "breach
and shard both run here [tier 0/1]" and names bracket as the signed-results
consumer. All three now exist and none is a consumer:

- `apps/breach` is single player — one hitscan pistol, a firing range and a bot
  arena, `crcbl` with the `greybox` feature, in-process.
- `apps/shard` says in its own app module that it has no network section because
  it runs over `InMemoryTransport`.
- `apps/bracket` is matchmaking, rating and ladder over a population with each
  match resolved by a **stub**. It has no host, no client and no transport —
  nothing in it imports `crcbl-net` — so there is no result crossing a trust
  boundary to sign.

**What it means:** the tier these three actually exercise is the one the
document does not list — the in-process one, where there is no wire and the
question does not arise. Signed results still need a consumer.

## Voice (`docs/plan/32-voip.md`)

### Nothing in this document is built, and most of its prerequisites are missing too (2026-08-27)

The record behind this — the argument, the options and the measurements — is in
`docs/notes/simulation.md` under this heading.

**Not built, entirely.** Verified individually:

- **No capture.** No `AudioCapture` anywhere. `crcbl-audio` opens output only
  (`AudioStream::open` takes an `AudioSource`); nothing asks `cpal` for an input
  device or calls `getUserMedia`.
- **No codec seam, no Opus.** No manifest depends on an Opus crate. The only
  mention of Opus in the tree is a line in `crcbl-audio`'s QOA module saying
  Vorbis and Opus will sit behind a decoder seam one day.
- **The mixer voice bus exists; ducking does not.** `crcbl_audio::Bus::Voice` is
  one of the six fixed gain stages; the ducking the slice names waits on the
  limiter and mix snapshots (_The mixer limiter_, above).
- **The `competitive_integrity` gate does not exist**, so every "under the gate"
  behaviour has no flag to hang on. That is topic 31's.
- **The forcing sample has no session.** breach shipped single-player.

**What it would take, in the order the dependencies allow:** the `AudioCapture`
seam is genuinely standalone and useful on its own (device pick, level meter,
loopback self-monitor). Everything after it waits on ducking, the gate and a
network transport.

**What it blocks:** nothing else depends on voice; it is a leaf.

## Inventory and drag-drop (`docs/plan/34-inventory.md`)

### UI drag-drop capability, and the stylesheet it assumes (2026-08-27)

**The grid mechanism is built (see below); the general capability is not.**
Before 2026-09-23 `crcbl-ui`'s only drag was a slider's: `menu.rs` tracks a
`dragging: Option<usize>` for the row the pointer is pulling, and `widget.rs`
handles press-A / drag-onto-B / release.

**The styling half is settled by the decision below, not by a stylesheet.** The
design hangs feedback on `:drop-ok` / `:drop-bad` pseudo-classes "like
everything else (topic 7)". `crcbl-ui` has since gained a stylesheet system —
`crcbl_ui::style`, a CSS parser with selectors, specificity and pseudo-classes
(`:hover`, `:active`, `:focus`, `:disabled`, `:engaged`, `:checked`, `:open`,
`:refused`) — but no `:drop-ok` or `:drop-bad`, and the feedback arrives as
widget state instead.

**DECIDED 2026-09-06 —** drag-drop is built against the state that already
exists — a typed payload, a `can_accept` predicate, and feedback carried as
widget state, which is egui's and imgui's shape — rather than waiting for topic
7's CSS subset, and no CSS subset is introduced for it. It is triggered by the
inventory kit rather than scheduled on its own, which also settles the consumer
question: the first consumer the plan names, the editor's asset browser, does
not exist and neither does the editor.

**What it blocks:** outliner reparenting and VFX curve handles in the editor.
The editor's asset browser landed 2026-10-01 without it: its drag into the
viewport is a press on a row and a release over the pane, read by
`apps/editor/src/app.rs` rather than as a drop target of the tree. The grid
kit's interaction model was the other consumer, and `grid_drag` below now serves
it.

**The mechanism shipped 2026-09-23 as `crcbl_ui::grid_drag`** (`CellGrid`,
`GridDrag<P>`, a typed payload, `can_accept`, drop feedback as widget state,
cross-grid drags and the grab offset), and `apps/shard` and `apps/breach` use it
with their copies deleted. What remains:

- **EW will not migrate for now, by EW's decision.** Its inventory and hideout
  draw with `DrawList` and route pointer events themselves across three drag
  systems, and use none of `UiState`, `WidgetId` or `PointerInput`, so adopting
  `GridDrag` is a UI-input architecture change for EW's user, not a port (EW
  backlog `acf54c4`). Revisit if EW moves its UI input onto `UiState`.
- **Rotation mid-drag (`Held::refit`, `turn_quarter`, `payload_mut`) has no
  in-tree consumer**; it is unit-tested only. Cross-grid drags have one since
  2026-10-06: `apps/breach`'s rig and pack.

### A save's grid is rebuilt by placing, not by deserialising (2026-09-07)

`apps/shard/src/save.rs` writes each placement's item key, stack id, count, cell
and rotation and replays them through `Grid::place` on the way back in, so the
kit paints the occupancy map itself and refuses an overlap. That is a consumer's
answer to the entry below and not the entry's fix: a consumer that serialises a
`Grid` still needs `relink`. Worth knowing that the hand-rolled path costs about
a dozen lines and buys the validation.

### The grid-inventory kit (2026-08-27)

The record behind this — the argument, the options and the measurements — is in
`docs/notes/simulation.md` under this heading.

**Built 2026-09-07, and consumed twice.** `crates/crcbl-inventory` is the model
half; `apps/shard` is its first consumer — `src/loot.rs`, `src/panel.rs`,
`data/items.ron`, a pickup intent bit and the grid in its save payload — and
`apps/breach` its second the same day — `src/loadout.rs`, `src/panel.rs`,
`data/items.ron`, and a trigger gated on the rig holding a weapon — with no
engine change made on behalf of either.

**What is still owed**, each of it in the plan and none of it built: nesting
(grids inside grids, the depth cap and cycle rejection) and the weight/volume
rollup through it; mounts and coverage, and gear declared as the grids it
provides, so an `Equip` checks coverage conflicts; items as entities with
replicated identity; the commands' wire form, their replication and their rate
limit; weight caps as a command check; access grants, so contents replicate only
while a container is open; and client optimism with pending/rollback. The
command protocol, the stash and the no-dupe property are built — see _The move
protocol and the stash_ below.

**DECIDED 2026-09-06, executed in full 2026-09-07 —** option 1:
`crcbl-inventory` was built from shard, data-driven — grid dimensions, item
shapes as bitmasks, stacking and rotation, the Diablo and Tarkov grid — and
`apps/breach` adopted it as the second consumer. Growing a kit from the consumer
that needs it first, then proving it by a second, is how every engine's UI kit
arrives. Nothing of this decision is outstanding.

**The constraint that has now been discharged:** shard's save reserved no
inventory field while the consumer question was open. It has one, at payload
version 2, and the version bump was the whole cost — as predicted.

**Breach's adoption landed 2026-09-07, and this is what it measured.** The
second consumer used one thing the first did not: the **tag vocabulary** —
`Catalog::tag` and `ItemDef::has_tag`, which shard writes into its file and
never reads. Still unexercised after two consumers: `Grid::filter` (neither
sample equips anything), `split` and `merge` (neither has a verb that divides a
stack), `rotate` and every `Rotation` but `Deg0` (neither panel has a rotate
key), and nesting. Those remain the parts most likely to be shard-shaped, and
they are still the parts with no consumer. Breach has carried a second
container, a pack, since 2026-10-06, and a move between the two is a
`Command::Move`.

### The move protocol and the stash (2026-10-06)

**Built** in `crates/crcbl-inventory`: `command.rs` (`Command` — `Move`,
`Split`, `Merge`, `Equip`, `Drop`, `TakeAll` — `Applied`, `Refusal`,
`ContainerId`, `Access`, `Held`), `inventory.rs` (`Inventory::apply`, `spawn`,
`despawn`, `add`, `open_stash`) and `stash.rs` (`StashLayout`, the stash file,
`save`/`load`/`encode`/`decode`). The no-dupe property is
`inventory::no_dupe::no_command_stream_duplicates_or_loses_an_item`. The
decisions, each recorded so it is not re-argued:

- **A command runs against copies and commits whole.** `Inventory::apply` copies
  each container's grid the first time a step touches it, runs every step on the
  copies through a body that borrows the inventory immutably, and writes the
  copies back and advances the mint only when the last step succeeded. "Never
  remove, then add" is structural rather than a rule each command keeps. Chosen
  over validate-everything-then-apply-infallibly because a take-all's later
  placements depend on its earlier ones, so a separate validation pass would be
  a second implementation of first-fit. Cost: at most two grid clones a command,
  on the server; a panel's per-frame `can_accept` still asks
  `Grid::can_move_within`, which copies nothing.
- **Commands name a stack by `StackId`, not `SlotId`** (`Held`): a slot is
  reused once its placement leaves, so a stale command from the loser of a
  contested loot must miss (`Refusal::NoSuchStack`) rather than land on what the
  winner's move left there.
- **Reach and line of sight are the caller's**, a
  `Fn(PlayerId, ContainerId) -> bool` every `apply` takes and asks once per
  container the command names, after existence and ownership. The kit has no
  world to measure in; physics in the kit was the rejected alternative.
- **Ownership is `Access`**: `Player(id)` containers answer only that player
  (`Refusal::NotYours`); `Open` containers — corpses, crates, the ground —
  answer anyone the reach check admits. A stash grid is always its player's.
- **The inventory mints every id, one counter per server instance.** `Split` and
  `spawn` are the only minters. One inventory per server means ids are unique
  across every rig, world container and stash it holds, and a stack keeps its id
  across containers. A container `add`ed with ids minted elsewhere (shard's loot
  roster, breach's kit) is refused if any id is already held or held twice, and
  moves the mint past its highest. **Not guaranteed:** an adopted id below the
  mint can equal one an earlier `despawn` removed, so "never reused" holds only
  for minted ids; an audit trail would need a despawned-id record.
- **The stash lives inside the `Inventory`**, as
  `ContainerId::Stash { player, grid }` containers, so rig to stash ("send to
  stash") and back ("take from stash") is an ordinary two-container transaction.
  A stash in a second structure would need a two-store commit to be atomic; the
  plan's "both sides commit or neither" is satisfied by there being one store.
- **The stash file** is written through `StorageSource::write` (natively
  `write_atomic`), CRC-32 checked, with the mint in it so a restarted server
  never re-mints a held id. Grids are rebuilt through `Grid::place`; one stack
  twice, an id past the mint, an overlap, a count past the item's maximum, an
  unknown item key and trailing bytes each read as damaged — so a catalogue edit
  that drops an item a stash holds refuses the whole file rather than losing the
  item. A player's grids are as written, not as today's `StashLayout`, so
  enlarging the stash does not brick existing players. **There is no migration
  chain yet**: only version 1 exists; the first bump adds one in
  `crcbl_store::save`'s `migrate` shape.
- **`TakeAll` is all-or-nothing.** A take-all that runs out of room part-way is
  refused whole. Take-what-fits is the other policy a game could want; it is a
  knob nobody has asked for.
- **`Drop` is a quick-move into an `Open` container** (the ground pile a game
  keeps), not a hand-off out of the kit, so dropped items stay inside the
  conservation the property checks. **`Equip` is a quick-move into a filtered
  grid**, refused with `NotASlot` for an unfiltered one; coverage conflicts wait
  on mounts and coverage.
- **`crcbl-inventory` now depends on `crcbl-core` and `crcbl-store`.** Rejected:
  the stash in `crcbl-store` (every `crcbl-store` user would link the optional
  kit) and an `Inventory<K>` generic over its owner key (one instantiation, and
  persistence would still need the storage seam). Both crates build for wasm and
  `crcbl` already links both, so the `inventory` feature adds no crate.
- **No fuzz target.** `crates/crcbl-net/fuzz` fuzzes bytes a peer chooses, and
  the commands have no wire form yet; the stash file is the server's own. When
  commands get a wire decoder, that decoder is the target, and taking
  `crcbl-inventory` into the fuzz crate changes its `Cargo.lock`.
- **Consumer:** `apps/breach`'s drag is `loadout::drag`, a `Command::Move` on an
  `Inventory` holding the rig and a pack, both owned by `loadout::owner`, and
  its pad's quick action is `loadout::send`, a `Command::Move` to the cell
  `Grid::find_slot` picks in the other one. No sample runs a server that keeps a
  stash, so the stash is tested at the kit level only (`stash::tests`, through
  `MemoryStorage` and `NativeStorage`). Shard's drag still calls
  `Grid::move_within` on its bare grid, deliberately: _Shard's inventory panel
  on the four-device drag_ says why.

**Still owed from this slice:** a container cannot be removed from an
`Inventory` (a corpse that despawns, a match that ends), which a server will
need, and what happens to its contents is the decision that comes with it; a
store-crossing move under an injected save failure (`34-inventory.md`'s Testing)
is not tested, because the stash save is one write of the whole file after the
transaction rather than part of it; and a stash save is the caller's to schedule
— nothing saves on a timer or on each command. The per-instance payload finding
below did not fall out of this work and stays open.

### A loaded `Grid`'s occupancy map is not re-derived

`crcbl_inventory::Grid` serialises its `occupancy` map alongside its
`placements`, so a save that was tampered with below `crcbl-store`'s checksum
can carry a map that disagrees with the placements that should have written it —
a cell claiming a slot that does not cover it, or a covered cell reading free.
Nothing re-derives one, and `Grid`'s own doc says so.

It is written that way because re-deriving needs each item's footprint, which
lives in the `Catalog`, and a `Deserialize` has no catalogue to reach. The fix
is a `Grid::relink(&Catalog) -> Result<(), InventoryError>` that rebuilds the
map from the placements and refuses an overlap, called by whatever loads a save
— but a method a loader can forget is the failure mode it replaces, so the shape
wants a decision: `relink` at the load site, or a `LoadedGrid` newtype that only
becomes a `Grid` by going through it. Not urgent while the only producer of a
serialised grid is the same build that reads it back.

**Still open, and still not urgent:** the only producer of a serialised grid in
the workspace is `crcbl-inventory`'s own tests. `apps/shard` does not use serde
for its save — see the finding above — so the first consumer has not hit it.

### `crcbl icon bake` (2026-08-27)

**Not built.** Neither `icon` nor `bake` parses; `crcbl-cli` accepts `new`,
`run`, `build`, `screenshot`, `replay`, `crpix`, `lod`, `import`, `bench`,
`sim`, `settings`. The Risks section mitigates the icon-pipeline cost by saying
it is "part of `crcbl bake`", and there is no `crcbl bake` to be part of.

**What it would take:** the offscreen render path `screenshot` already uses,
driven over an item set, writing an atlas.

**What it blocks:** grid UI item icons, so it is on the kit's critical path, not
beside it.

### Drag-drop on pad, keyboard and touch, and the rest of the drag's shape (2026-09-25)

**Built 2026-10-06** in `crcbl_ui::grid_drag` (`nav.rs`, `touch.rs`,
`device_tests.rs` beside `mod.rs`), consumed by `apps/breach`. The decisions,
each recorded so it is not re-argued:

- **One state machine, a `Hand` per device.** `GridDrag::frame_with` takes a
  `DragInput` (pointer, the tree's `NavInput`, `dt`, a `QuickAction`); contacts
  arrive between frames through `GridDrag::touch`, as `crate::touch`'s controls
  take theirs. `Held::hand` is `Pointer(widget)`, `Cursor` or `Touch(contact)`,
  and only a pointer drag rides the `UiState` capture. Every hand ends through
  `finish`/`release`, so a game validates a pad's drop the way it validates a
  mouse's. `frame(ui, pointer)` is unchanged in behaviour, and every
  pre-existing test passes unedited.
- **The drag keeps its own focus over cells**, because the grids are
  immediate-mode and there is no tree node for the tree's focus to rest on. It
  copies the tree's rules: resolved when a frame begins against the grids the
  previous frame ran, the landing press inert, focus shown only in
  `InputMode::Navigation` or while the cursor carries, and a pointer press
  focusing what it pressed.
- **Crossing grids is an explicit `GridDrag::link`**, one way per call, landing
  on the near edge's nearest row or column; an unlinked edge stops focus. Chosen
  over the tree's beam search because a game's grids are one inventory whose
  layout it knows, and over wrapping because a wrap inside a backpack would move
  an item to the far side by accident.
- **Long press: `LONG_PRESS` (500 ms) within `LONG_PRESS_SLOP` (10 px)**,
  UIKit's defaults; a finger that wanders first is given up (`touch` answers
  `false`) so the caller can scroll with it. A cancelled contact cancels the
  drag.
- **Quick actions are numbers the game assigns** (`QuickAction(u16)`), reported
  as a `QuickMove` with the focused cell's payload. The names, the bindings and
  the command are the game's: breach's is `ACTION_SEND` (`X`, West) mapped to
  `panel::SEND` and `loadout::send`.
- **The ghost is placement, not a subtree**: `DragFrame::ghost` gives the origin
  cell's corner, the cell size and the tint, and the panel fills the footprint,
  since only the game knows it. The plan's "ordinary UI subtree" waits on a
  source or target outside a `CellGrid`.
- **Breach's panel reads its own `ActionMap`** (`app::panel_actions`): the `ui`
  context plus `send`, pushed while the panel is open and ticked once a frame in
  `draw`, because the game's map ticks per simulation tick and the panel works
  paused. A press goes to whichever map has the keyboard, a release to both. A
  pack (`loadout::PACK`, 4×2, empty at spawn) was added so a drag and a quick
  action have somewhere else to go; the trigger still reads the rig alone, so a
  stowed sidearm does not fire, and the summary row is the rig's.

**Deferred, each its own slice:** auto-scroll at a scrolling grid's edge (a
carry cursor moved onto a cell outside a `GridWindow` lands there unseen);
multi-select drags carrying a selection as one payload; cross-window drags; drag
sources and targets outside a `CellGrid` (the plan's ghost subtree with them);
`ui_next`/`ui_prev` between grids.

**Gaps, stated plainly:**

- **Keyboard `ui_back` does not reach breach's panel**: `Escape` is the loop's
  `PAUSE_KEY` and never reaches `key_event`. The pad's East cancels, and `I`
  closes the panel, which cancels too.
- **Breach offers no contacts.** Its primary contact arrives as the pointer,
  which drags on press, so a phone gets the pointer's drag and not the long
  press. Wiring `touch_event` means not also feeding that contact's pointer
  echo, which `PointerUpdate` cannot tell apart today. Touch is verified with
  synthetic contacts only, and no real finger has driven it. `apps/shard` does
  offer contacts and tells the echo apart by a rule of its own (a press while a
  finger is down; see _Shard's inventory panel on the four-device drag_), which
  breach could adopt.
- **Not tested end to end:** a command the kit refuses after the panel predicted
  it would land (`PanelState::note` on `Game::send`'s or `Game::drag`'s `Err`);
  breach's containers cannot be filled to refuse a send. The panel's drawing of
  a noted refusal is tested, and so is `loadout::send`'s refusal.
- **The pad path has no app-level test**: `HeadlessShell` has no pad source, so
  breach's `gamepad_event` is exercised only through the kit's `NavInput` tests
  and the keyboard's identical path. Shard's test hands `GamepadEvent`s to
  `Shard::gamepad_event` through `Loop::game_mut`, which is the hook's whole
  body but not the loop's polling or its withholding of a menu's buttons.

### Inventory kit: the 3D inspect view, contested-loot hooks, container types (2026-09-25)

**Not built** and not in _The grid-inventory kit_'s owed list above:
`crcbl-inventory` has no container-type or policy hook, and nothing renders an
item into a panel. `docs/plan/34-inventory.md` asks for a 3D inspect view (an
item rotated in a panel, over the render-to-texture view path, which
`ForwardRenderer::create_view` now provides), contested-loot policy hooks
(locks, timers, as game data), and container types such as mag-only rigs and
quick-slots, also game data. Breach is the sample that would drive them.

### Inventory: the rules the kit must keep

`docs/plan/34-inventory.md` still stands and holds them; the move protocol and
the stash, built 2026-10-06, keep the two about moves and the stash: everything
is a grid (an equipment slot is a `1×1` filtered grid, and there is no second
slot concept); mount and coverage are orthogonal and two worn items conflict if
and only if their coverage sets intersect; gear is the grids it provides; a move
is one atomic server-side transaction, never remove-then-add; the stash is
server-side, per server instance, never in the client profile; and the kit stops
at containers, grids, stacks, attachments and the move protocol.

### `Stack` carries no per-instance quality (2026-09-07)

**A topic 34 finding.** `apps/shard` wanted a rarity tier on a stack and got it
by re-deriving the tier from the loot seed and the foe index
(`loot::rarity_of`), which works only because shard's `StackId`s are minted by a
bounded roster and the seed is in the process. A game whose instances arrive
from a server, a trade or a stash cannot re-derive one, so the kit will need
either a per-instance payload on `crcbl_inventory::Stack` or an instance table
the kit owns. Not built here: it is an engine change, and shard's exit criterion
is that it made none.

### `ItemDef` has no room for a game's own numbers (2026-09-07)

**A topic 34 finding, from the second consumer.** `crcbl_inventory::ItemDef`
carries a name, a footprint, tags, a stack maximum, a weight and the placeholder
letter/colour — and nothing a game can define. `apps/breach`'s sidearm therefore
cannot say what it does: `game::RANGE_M` is still a constant of the sample's,
and a magazine's capacity, a round's damage or an optic's magnification would
need a second table keyed by `Catalog::key`. This is the per-definition twin of
the per-instance finding above (`Stack` carries no quality). Shapes worth
deciding between: an opaque value per item the kit only round-trips, a generic
parameter on `Catalog`, or leaving it to a game's own side table — the last is
what both consumers do, and it is workable while the tables are three and five
items long.

### A tag question costs the consumer a slot scan (2026-09-07)

`apps/breach/src/loadout.rs`'s `is_armed` answers "does this rig hold anything
tagged `weapon`" by walking `Grid::slots` and asking the catalogue for each
definition. Allocation-free and correct — but it is the first question a game
asks a grid that the grid cannot answer, and "how many of tag X" would be a
second copy of the walk. Worth a `Grid::holds_tag(&Catalog, Tag) -> bool` only
if a third consumer wants it; noted so the third does not re-derive it silently.

## The demo seam — what is left of the 2026-09-07 review

A read-only review of every demo asked what code carries the **same knowledge**
in two or more of them and belongs in the engine (`crates/*`,
`apps/crcbl-sample-test`, `web/engine/`, `tools/`). Its findings were hoisted in
five slices on 2026-09-07 and the entries for them are gone; `git log` holds
what shipped. `docs/notes/samples.md` holds the rest of the review under "The
demo seam review of 2026-09-07" — what it ruled out, what was already hoisted,
what each hoist's landing ruled out along the way, what was decided since, and
what it never read. What is below is what the programme left owed. (The
menu-on-a-frame gap closed for all four `PageBundle` demos on 2026-11-04, when
`apps/options` got `a_driven_frame_draws_the_settings_page`.)

### A demo's beat test holds its constant, not its use (2026-10-29)

Every demo block in `web/tools/browser-e2e.mjs` has a `beatMs` row, and each
demo's `the_browser_gates_beat_is_this_samples_heartbeat` holds it to that
demo's `HEARTBEAT_TICKS` through `crcbl_sample_test::assert_browser_gate_beat`.
What none of them checks is that the heartbeat line is gated on that constant: a
line switched back to a literal period passes. Not covered; closing it would
need each demo's heartbeat counted over a run of known length.

## The sample plans — what they still owe

Every file under `docs/plan/sample/` was audited against its app and against the
engine crates on 2026-08-27. Nothing here is a closed plan waiting to be
deleted; it is what those plans still describe and the tree does not have.

The plans for breakout, asteroids, horde and flappy were deleted on 2026-09-24
with every milestone built. Their headings below carry everything those plans
still asked for — flappy's asked for nothing more — and the rules and horde's
scale measurement are in `docs/notes/samples.md` under _What the deleted sample
plans 01, 02, 03 and 12 left behind_.

The plans for viewer (05), quarry (14), sundial (18), alcove (19) and options
(20) were deleted on the same day with their built parts done. Viewer's and
quarry's leftovers are under their headings below; sundial's are in
[its shadow tests](backlog/sundial-shadow-test-gaps.md), alcove's in
[the AO tests](backlog/rendering-ao-test-gaps.md), and options' under
_`apps/options` — what the first slice left_. The ray-traced rungs sundial and
alcove still owe are one engine gap, recorded under lantern's _Ray tracing and
the acceleration structures are unbuilt_. Their rules and recorded measurements
are in `docs/notes/samples.md` under _What the deleted sample plans 05, 14, 18,
19 and 20 left behind_.

The plans for lantern (13), bracket (16) and tumble (24) were deleted on
2026-09-25, each with at least half of it built. Lantern's and bracket's
leftovers are under their headings below; tumble's are in
[their item](backlog/tumble-unbuilt-scope.md). Their rules and recorded
measurements are in `docs/notes/samples.md` under _What the deleted sample plans
13, 16 and 24 left behind_. The plans for hud (04), orbit (06) and shard (15)
stay: less than half of hud and orbit is built, and shard's unbuilt milestone 2
is a networked design the plan still holds.

## breakout

### Breakout's 10-minute soak is unrun (2026-08-27)

**The determinism criterion is closed.**
`the_same_script_plays_out_the_same_way_twice` in `apps/breakout/src/app.rs`
launches, chases the ball with the paddle off the simulation's own `RenderState`
until the frame budget runs out, and compares the two runs' whole summaries; the
score is asserted to clear real bricks first, so the comparison is of a run that
happened rather than of two losses. Persistence has both an implementation and,
since 2026-09-10, a test that the headless rule holds.

What is left of the exit criteria is the **10-minute soak**: an unattended run
of that length with no leak, no drift and no crash, recorded. **What it would
take:** a harness that can run a sample for ten minutes and report memory and
tick drift at the end — nothing in `tools/` does that today, and it would serve
every demo, not only breakout. **What it blocks:** nothing; it is an unclosed
exit criterion.

**A known limit of the determinism test:** it catches a divergence big enough to
change which brick is hit. A clock-derived jitter on the launch angle reddens it
at `1e-2` of the launch vector and leaves the outcome unchanged at `1e-4`, so
float-level nondeterminism between two runs is not what it holds.

### Breakout's editor round trip is proven on the file, not on the game (2026-09-24)

The plan's milestone 3 ended "layout edited in the editor — breakout becomes the
smallest editor round-trip test". Most of it is built: `apps/editor` exists,
`scene::vocabulary` in `apps/editor/src/scene.rs` registers breakout's `Brick`
through `crcbl_breakout::register_components`, and
`apps/editor/tests/vocabularies.rs` opens the committed board
(`the_editor_opens_breakouts_board_through_the_games_own_registration`) and
saves it byte for byte (`both_games_committed_scenes_round_trip_byte_for_byte`).

**Not tested (verified 2026-09-24 by reading that file and grepping
`apps/editor` for `crcbl_breakout::Board`):** an edit to a brick through
`EditCommand` that the _game_ then loads and plays. The one edit test,
`an_edit_reaches_a_nested_field_of_puppets_surface`, is puppet's, and no editor
test hands a saved scene back to `crcbl_breakout::Board::load`. **What it would
take:** one test in `apps/editor/tests/vocabularies.rs` that moves a brick with
`EditCommand::SetProperty`, saves into a `MemorySource`, and asserts
`Board::load` over that source reads the moved brick. **What it blocks:**
nothing; it is the last clause of a finished milestone.

### The one-sitting code-size bars are unmet, for breakout and asteroids (2026-09-24)

Breakout's plan set "total game code small enough to read in one sitting (~500
lines target)" as an exit criterion and asteroids' plan "the same bar (~700
lines target)". Measured 2026-09-24 with `wc -l` over every `.rs` under each
`src/`: `apps/breakout/src` is 8 696 lines (`game.rs` alone 3 292) and
`apps/asteroids/src` is 10 670, most of it doc comments and tests. Flappy's
"smaller than breakout" does hold (7 455).

**Decided 2026-09-25: dropped** as superseded by the documentation-heavy style
every sample adopted on purpose; a line count of that style measures its
comments. The other option was to redefine the bar as non-test, non-comment
lines. Nothing depended on it, so this entry can go when next re-verified.

## asteroids

### Asteroids' 10-minute soak and stale-handle session are unrun (2026-08-27)

**Partly built.** `hundreds_of_spawns_and_deaths_leak_nothing` in
`apps/asteroids/src/game.rs` asserts entity and pool counts return to baseline
between waves, which is the leak check in miniature. The exit criteria ask for a
**10-minute** input-script soak with entity and pool counts returning to
baseline between waves, and for **no stale-handle panics across a full session
with the entity inspector open and entities selected as they die**.

**The inspector exists now; no sample hosts it.** `Ui::inspector` in
`crates/crcbl-ui/src/tree/widgets/inspector.rs` draws any `Reflect` value. Its
callers are `apps/editor/src/panel.rs`, a test in `apps/puppet/src/map.rs` over
one `Surface` value, and the UI-inspector screenshot scene (verified 2026-09-24
by grepping for `inspector_with(`); no sample's running debug panel hosts one.
Nothing selects a live entity and keeps a handle to it across ticks, which is
the part the criterion tests.

**What it would take:** an entity-inspector module on the debug panel that holds
a selected entity's handle and reads its components through `Reflect` each
frame, hosted by asteroids first; then a scripted session that selects rocks as
they split and bullets as they expire, run for ten minutes alongside the soak.
The soak itself needs a harness that runs a sample that long and reports memory
and tick drift — nothing in `tools/` does, the same gap as breakout's. **What it
blocks:** the stale-handle criterion, which is the one asteroids exists to
answer.

## horde

### Horde's default enemy cap is 1500, and whether it should still be (2026-08-27)

**A decision, not an oversight.** `DEFAULT_MAX_ENEMIES` in
`apps/horde/src/game.rs` is 1500 rather than the plan's ten thousand, and
`--max-enemies` raises it without a rebuild. Its doc comment used to justify the
number by saying P7 and P8 do not exist; both have since moved, and the comment
was corrected in the same pass that found it.

**What is still open:** whether 1500 is the right default now that the tick
parallelises. `crates/crcbl-jobs` ships, `apps/horde`'s `steer_enemies` runs on
`crcbl_jobs::pool`'s `par_for`, and the 2026-08-10 re-measurement (in
`docs/notes/samples.md`, _horde (03): the scale push, measured_) records every
converged case inside the frame budget at sixteen workers. The sub-slice that
raises the ceiling and measures where it breaks has not run, so the number is
where it was last measured rather than where the plan wants it.

**What it blocks:** the sample's own 10k-at-60 exit criterion, which no run has
attempted since the pool landed.

### Horde's "playable and mildly fun for 5 minutes" exit criterion is unmet and unmeetable as written (2026-08-27)

**Carried forward from the plan, not re-measured.** The measurement (now in
`docs/notes/samples.md`, _horde (03): the scale push, measured_) records a
default run ending in a death at about 24 seconds, and a death in under a second
at `--prefill 5000` and above, because ten thousand in a 96x72 arena is 0.82
units apart and contact damage is a rate summed over everything touching. The
two ways out are argued under _What horde still owes_ below.

**What it would take:** a design decision — a bigger arena, a different damage
model, or a rewritten criterion that separates the render claim from the
survival claim. **What it blocks:** the sample's exit.

### Horde has no browser budget of its own (2026-08-27)

**Not measured.** The scale measurement's conditions say so:
`web/run-browser-e2e.sh` runs the demo under Chromium's SwiftShader, which
measures the software rasteriser rather than the browser, and no machine with a
real browser GPU has taken the number. The exit criteria already treat it as a
separate figure.

**What it would take:** a machine with a browser-visible GPU. **What it
blocks:** the browser half of the render exit criterion — for every sample, not
just this one.

## hud (`docs/plan/sample/04-hud.md`)

### hud's P10 half is mostly unbuilt, and the styling system it waited on has landed (2026-08-27, re-checked 2026-10-03)

**Built (2026-10-03):** one stylesheet, `apps/hud/assets/hud.css`, styling the
vitals panel, the minimap frame and the wave banner as a tree
(`apps/hud/src/styled.rs`), polled through the asset source and restyled live
under `--styles` (`docs/notes/tooling.md`). **Not built:** the second theme and
the switcher, the gallery page, the UI inspector in the demo, the ability row's
and the damage ticker's port (still `DrawList::rect`, `DrawList::rect_outline`
and `DrawList::text` in `apps/hud/src/page.rs`), per-theme golden frames, and
the plan's headless proof of the live restyle — a `crcbl screenshot` before and
after a `.css` edit; the restyle is tested at the draw list, not in pixels.
**What they waited on is no longer missing:** `crcbl-ui`'s rungs 1 to 8b built
the tree, the CSS subset (`crcbl_ui::style`: `cssparser`, selectors, the
cascade, `default.css`), polled stylesheet reload (`Ui::poll_stylesheets`), the
widget set and the inspector (`Ui::inspector`), and `apps/editor` already styles
its panels with a sheet of its own. What is left is hud's port onto them. The
**wasm front end and the Pages demo are NOT among the gaps**:
`apps/hud/src/web.rs`, `web/demos/hud/` and the `hud` row in `web/build.sh`'s
`DEMOS` all exist, and `apps/hud/tests/run-hud-golden.sh` runs in CI against
lavapipe with `apps/hud/tests/golden/panels.png` as its reference. The doc used
to record the web build as deferred; that has been corrected.

**What it would take:** moving the rest of `page.rs` onto `crcbl_ui::tree`, a
second sheet beside `hud.css` (`StyledHud` holds one `LiveSheet`; a theme is a
second source key), then the gallery, switcher and goldens on top. **What it
blocks:** hud's exit criteria in full, and the wider claim that the engine's own
UI — debug overlay, editor chrome, every sample HUD — is styled by stylesheets.

**The inspector hud asks for is not the one that exists (checked 2026-09-25).**
`Ui::inspector` (`crates/crcbl-ui/src/tree/widgets/inspector.rs`) is rung 8's
reflection-driven _property_ inspector — a row per field of a `Reflect` value.
The plan's UI inspector is a tree inspector: hover an element, see its layout
boxes, the rules that matched it and its computed values. Nothing in `crcbl-ui`
draws that; `crcbl_ui::style`'s cascade computes the matched set but exposes no
view of it. That half is engine work before it is hud's. The plan's other exit
criteria with nothing behind them yet: the live restyle shown headless (a
screenshot before and after a `.css` edit), and the whole gallery traversable by
pad, arrows or WASD alone behind a focus-path e2e — `crcbl_ui`'s focus exists
(rung 6), a gallery to walk does not.

## viewer

### Viewer's hot-reload demo is built but not recorded (2026-08-27)

**Partly built.** `apps/viewer/src/watch.rs` polls the document's path on the
engine's `crcbl_assets::watch` with a settle period — deliberately a poll rather
than a filesystem-notification dependency, because every platform API reports a
re-export as a burst that must be debounced back into one anyway. So the Blender
→ re-export → live update loop works. Milestone 3 asks for the loop to be
**recorded** as a demo ("doubles as engine marketing"), and no recording exists.

**What it would take:** a capture. Not engineering. **What it blocks:**
milestone 3's stated deliverable.

### Viewer's Khronos-suite coverage is a measurement, not a gate (2026-08-27)

**Measured, not automated.** The exit criterion is "loads >=90% of the Khronos
glTF-Sample-Models suite without crash; failures log actionable messages".
`crates/crcbl-scene/src/gltf_check.rs` and `gltf_fixture.rs` exist and
`apps/viewer/src/model.rs` turns every way a document can be wrong into a
sentence. The **number** was taken on 2026-08-19 by a shell loop over a scratch
download — "After the WebGPU migration" below records what it found — and
nothing in the tree walks the suite, so the figure cannot go stale loudly.

**What it would take:** a script that checks the suite out at a pinned commit,
loads every model through `apps/viewer`'s own `model::load` and fails below the
plan's bar of 90% loaded without a crash, and on any failure that does not name
the file, the feature and the skip reason — with the percentage and the failure
reasons recorded in `docs/notes/samples.md` beside viewer's rules. **What it
blocks:** viewer's headline exit criterion, which is the asset pipeline's
acceptance test.

### Viewer's "usable with zero instructions" criterion has never been tried (2026-09-24)

**Not done.** The last of the plan's exit criteria: a non-developer can open a
file and look at a model with no instructions. Nobody has run that session, and
no test can stand in for it. **What it would take:** one observed session, on a
native build and on `/demos/viewer/`, with a person who has not seen the tool,
and what confused them written down — the obvious suspects are that nothing on
screen says a file can be dropped, and that the keys (`I`, `W`, `N`, `B`,
`-`/`=`) are discoverable only from the `ESC` panel. **What it blocks:** nothing
but the criterion.

## orbit (`docs/plan/sample/06-orbit.md`)

### Orbit's moon transfer and landing are unbuilt (2026-08-27)

**Partly built.** Milestones 1 and 2 ship: the ascent, the orbit, timewarp with
its auto-drop. `apps/orbit/src/lib.rs` states the rest plainly — the moon's
frame exists and a ship that reached it would be handed over, but nothing flies
there yet. So milestone 3 (SOI transition + sector crossing) and milestone 4
(land and return) are unstarted, and with them the exit criterion "full mission
completable by a patient human".

**What it would take:** a transfer burn the flight plan can fly, and a landing
on the moon's surface — all of it on `crcbl::phys::Frames` and
`sphere_of_influence`, which already ship. **What it blocks:** the physics
pillar's acceptance test at its full extent; the frame hierarchy is exercised in
one body's frame only today.

### Orbit draws a map view, not 3D bodies (2026-08-27)

**Partly built.** `apps/orbit/src/page.rs` draws the planet and its atmosphere
as filled discs built from horizontal rectangles, and the orbit as a stroked
polyline. The Scope's central claim — planet to orbit to moon "with no visible
seam or jitter", camera-relative rendering and `WorldPos` rebase demonstrated
end to end — cannot be judged from a map view, because there is no 3D frame in
which a seam would show.

**What it would take:** the bodies as 3D instances under the same camera the
rest of the samples use. **What it blocks:** the exit criterion "sector boundary
crossing invisible at max warp and live rates alike", which is the sample's
reason for existing on the ladder at S5.

### Orbit's flight art is placeholder, and what it left (2026-10-06)

**Rule 11 is met** — `apps/orbit/assets/{markers,navball,chrome}.crpix`, drawn
by `apps/orbit/src/page.rs` — but these are not:

- **The art is placeholder, written as text**, as towers' icons are. An art pass
  would replace the three sheets; nothing else would change, because
  `crate::art` finds every frame by name.
- **No golden pins the picture.** Orbit has no image golden and its browser-gate
  row reads the `[HUD]` line only, so a sprite drawn in the wrong place passes
  every gate that does not read the draw list. `page`'s tests hold each sprite
  to its frame and the navball's markers to their angles; the picture itself was
  looked at once, in `--screenshot` frames at 960x720 on the pad and mid-ascent,
  and at no other size.
- **The markers are placed, not turned.** The UI pass's image quad has no
  rotation, so a marker on the navball's rim stands upright wherever it rides —
  as KSP's do — and the map's ship marker shows no heading; the engine plume is
  what shows it, while the throttle is open.

### Orbit's crash scrub and its drift record are owed (2026-09-25)

**Not built.** The plan's "debug tools as instruments" asks for a physics scrub
after a crashed landing, and its exit criteria for an energy-drift bound over
ten thousand timewarped periods "recorded in doc". `apps/orbit` has no scrub or
replay of a crash (verified by grep, 2026-09-25), and the drift bound exists
only as the `DRIFT` bound inside
`ten_thousand_revolutions_leave_the_orbit_where_it_was`
(`crates/crcbl-phys/src/orbit.rs`) — a bound on the propagator, sized for
another platform's `libm`, not a figure measured on this sample's flight. **What
it would take:** record the drift that test measures in the plan's "Where this
stands", and the scrub once the engine has one (_Physics debug suite: draw,
scrub, query visualiser_). The scrub route is a guess at the cheapest one.
Orbit's plan stays in `docs/plan/sample/06-orbit.md`; this entry only points at
it.

## towers (`docs/plan/sample/07-towers.md`)

### towers milestone 1 is built; milestones 2 and 3 are each blocked on a phase (2026-09-07)

**Slice 1 shipped 2026-09-07.** `apps/towers` is the solo loop on one map — a
hardcoded table then, scene data since 2026-09-30 (_towers' map is scene data,
and what `Map::new` does not check_ below) — with a polyline path, one creep
archetype, one single-target tower, three scripted waves, shared gold and lives,
and `PlaceTower`/`StartWave`/ `Restart` validated server-side over
`InMemoryTransport`. The slice table in `docs/plan/sample/07-towers.md` is the
record of what the rest of milestone 1 costs. **Slice 2 shipped the same day:**
`/demos/towers/` is on the site, gated by `web/tools/browser-e2e.mjs`'s `towers`
row. **Slice 3a shipped 2026-09-10:** three tower kinds with one upgrade tier
each and an `UpgradeTower` command beside `PlaceTower`, three creep kinds, all
ten waves, a material per kind and a burst instance at a splash impact. **Slice
3b's part B shipped 2026-10-04**: spatial audio and world-space health bars
(_towers' spatial audio and health bars_ below). **Slice 3b's part A shipped the
same day**: the build menu in the canvas, played with the pointer or a finger,
and its `.crpix` icons (_towers' build menu, pointer and icons_ below) — which
finishes slice 3.

**The one engine gap the slice found is a spline type.** Nothing in `crcbl-phys`
or `crcbl-scene` offers a curve a body can be put on — the only splines in the
workspace are `crcbl-anim`'s clip interpolation and the glTF importer's — so
`crcbl_towers::path` measures straight legs between waypoints and a creep turns
a corner in a single tick. That is visible: a fast creep pivots instantly at a
bend. **What it would take:** a Catmull-Rom or cubic Bézier path type with
arc-length reparameterisation, so `point_at(s)` stays a constant-speed reading.
**What it blocks:** nothing today; it is a fidelity gap, and every consumer of
it would be sample code.

**One link is unchanged, and it is not this sample's to clear.** (Milestone 2,
the map authored in the editor, was met 2026-10-04 by `08-editor.md`'s dogfood
pass.)

- **Milestone 3's LAN half is built; its exit criterion is not met.** Towers
  plays co-op over UDP since 2026-10-01 — see _What towers' LAN co-op shipped
  without_ below — but the criterion is a 4-player session through all ten waves
  on a **dedicated headless server** found through a **lobby browser**,
  recorded, and neither of those two exists. The milestone's "browser client"
  half is the wasm client into a native server, which the LAN rule in
  `docs/notes/simulation.md` rules out (a browser cannot reach a LAN server from
  an HTTPS page); the plan's exit criteria already say all clients are native,
  and the milestone line has not been reconciled with them.

**The extensibility exit criterion has a checklist and a test (2026-10-05);
nobody has followed them yet.** `apps/towers/src/tower.rs`'s module docs,
_Adding a tower kind_, list every place a kind is keyed, in order, and
`crcbl_towers::app::kind_tests::every_tower_kind_has_every_row` walks
`tower::ALL` through each: label, price at every tier, action and key, icon
frame, palette row, shot sound, and a build of the kind crossing the command
frame for its price, the snapshot (tower and count) and the save. Each was shown
red by taking one kind out of one table. Decisions taken with it:

- **Where the compiler can hold a table, it does.** `Sound::ALL`'s length is
  `Sound::Lost.index() + 1`, and the tower palette is `map::tower_tint`, a
  `match` with no wildcard, so a kind missing from either does not build, as
  `Kind::label`, `audio::waveform`, `TOWERS`, `ACTION_KINDS` and `KIND_KEYS`
  already did not. `replica`'s tower kind field is `TOWER_KIND_BITS` wide, from
  `tower::KINDS`, where it was a fixed two bits that a fifth kind would have
  overflowed. The `[HUD]` line and the run's summary walk `tower::ALL` rather
  than naming each kind, spelled exactly as before
  (`the_counts_are_spelled_as_the_line_always_spelled_them`), since the browser
  gate reads `splash:` off the line.
- **Left as data, and asked by the test instead:** `replica::HUD_SCHEMA`'s
  `built <label>` fields (a schema is a fixed list of named fields, and
  generating names from labels needs a `const` string join the language does not
  have) and `assets/icons.crpix`.
- **The how-to is the module doc, not the plan.** The exit criterion says "the
  sample's own docs", and in `tower.rs` rustdoc checks the public names it
  links; the private ones are in backticks. The plan's criterion points at it.
- **Not raised ahead of need:** `map::CAPACITIES.materials` is 16 and the
  palette 15 rows, so a fifth kind must raise it;
  `the_map_fits_the_pools_it_reserves` and the kind test both fail until it is.
- **Not mutated:** the save's half of the test was not shown red by breaking
  `crate::save`, which another task owned at the time; the save is generic over
  `tower::KINDS`, and `Kind::from_index` refusing the last kind turned the test
  red.

**Rules owed rather than exempted, stated so the next slice does not read them
as decisions:** rule 11 is half met — the build menu's icons are `.crpix`, but
they are placeholder art, and the creep icons, the wave banner and `page`'s two
build lists are still untextured rectangles and the built-in font — and rule
12's third selector (the three paths are reported on the panel, the `[HUD]` line
and the summary, but there is no flag to hold one below what the device offers).

### What towers' LAN co-op shipped without (2026-10-01)

**Built:** `towers --host [PORT]` runs the stage on a `crcbl_server::Host`
behind `crcbl::lan::LanHost`, with the host's own player a client over an
in-memory pair (`crcbl_towers::lan::HostLink`); `--join <IP:PORT>` and
`--browse` run a `crcbl::lan::LanClient`, and a joiner draws only what the
host's snapshots carry. The server's world — solo's too — replicates the frame's
view of the stage (`RenderState` and `Stats`) as `crcbl_towers::replica`'s
entities, which `crcbl_client::Client::replicated` reads back. Every player's
commands go through `game::run_team_tick` in admission order against one purse
and one pool of lives; a restart from anyone restarts the run. Tests:
`crcbl_towers::lan::tests` (a build one joiner asks for validated by the host
and seen by another within `SEEN_WITHIN` ticks, a wave one joiner brings forward
running for all, a joiner leaving while the other plays on, discovery to a
joined session, the snapshot through the whole table) and `replica::tests`
(round trip, order, refusal, undecodable entries, the facing wrap, the extents,
solo's client reconstructing the stage every tick), each shown red by a
mutation. `--browse` auto-joins the first compatible host, as the sandbox's
does; there is no lobby screen. `towers --serve [PORT]` is the dedicated server
(`crcbl_towers::lan::serve`): the `LanHost` with no local client, no window and
no GPU, ticked on `Instant` by its own entry point rather than the `Loop`, with
a status line on change and every `serve::STATUS_INTERVAL`; an empty session
holds the run still (`run_team_tick` returns on a tick with no command frame).
Tested by four joiners winning the whole table on it, an empty one sending no
wave, and a player leaving mid-run. Since 2026-10-01 the host sends its map to
each joiner at join (`Map::to_wire` through `crcbl_server::Host::send_event`), a
joiner is a `crcbl_towers::lan::Joining` until `Map::from_wire` has read it, and
the map left the schema (protocol version 4); a lobby join that fails leaves the
player in the lobby with the reason, and a joined session that ends brings them
back to it saying how (`Towers::drive_session_end`, tested by
`a_joined_session_that_ends_returns_to_the_lobby_saying_how` and
`a_command_line_session_that_ends_says_so_on_its_panel` in `crate::app`). A
joiner the host accepts again on its link (its first `Accept` came after its
handshake timeout) is sent the map again on `PeerEvent::Reaccepted`
(`a_joiner_accepted_again_is_sent_the_map_again`, over in-memory pairs with the
first `Accept` lost); a `Resumed` peer is not, since `crcbl::lan::LanClient`
never reconnects on a new link — its link ends, and so does its game. A refused
command is told to whoever sent it: `run_team_tick` records each refusal against
its sender, `lan::tell` sends that peer a `lan::event::refusal` after every
frame, and the page shows it for `NOTICE_FOR` (in `crate::app`); tested by
`a_refusal_is_told_to_the_player_who_sent_it_and_no_other`,
`a_dedicated_server_tells_a_player_what_it_refused`,
`an_event_this_build_cannot_read_is_counted_and_passed_over` and
`a_refused_command_is_shown_to_the_player_for_a_while`.

**Left, and what each would take:**

- **The lobby is not run against a real LAN.** A native `towers` with no
  session, map or script flag opens on `crcbl_towers::lobby` (2026-10-01): solo,
  host, a row per compatible host a `Browser` hears, the incompatible ones as
  dimmed lines with the reason, and a connect field. Every test drives it on
  loopback with the browser's query sent straight to the host's announcer; the
  real lobby's `Browser::open` binds every interface and queries the broadcast
  address, which no test does. The manual check is the two-machine one below,
  started from the lobby rather than `--browse`.
- **A join waits over the local field.** While a join waits for the map the
  frame still draws the idle solo run on this process's own map, under the lobby
  or, for `--join`/`--browse`, under the `JOINING` panel; the joined game is
  only ever drawn on the host's map (`Gpu::set_map` runs before its first
  frame). Hiding the field instead needs a frame with no forward pass, which
  `crcbl::render::UiRenderer` cannot draw alone (it only loads its target). A
  `--join`/`--browse` that fails stays on that panel, with the reason, until the
  window closes; the exit code is still 0, as before the map was sent.
- **`Map::from_wire` and towers' save decoder (`crcbl_towers::save::decode`)
  have no fuzz target — deferred on purpose (2026-10-03), with exhaustive unit
  sweeps in its place.** Both read untrusted bytes. `crcbl-store`'s
  `SaveReader`, the container under the save, is fuzzed now: the
  `crates/crcbl-net/fuzz` target calls `crcbl_net_fuzz::open_save`, and
  `named_save_seeds_reach_their_intended_paths` pins the `save`,
  `save-truncated`, `save-bit-flipped` and `save-v2` seeds. Towers' payloads
  were left out because **towers' lib cannot be taken by a fuzz crate cheaply**:
  its one dependency is the `crcbl` facade (the samples' one-engine-dependency
  rule in `apps/towers/Cargo.toml`), and the facade brings the renderer, the
  shell, audio and every GPU backend.
  `cargo tree -p towers -e normal,build --target x86_64-unknown-linux-gnu` lists
  110 packages, `crcbl-render`, `crcbl-vk`/`ash`, `crcbl-shell` and
  `crcbl-audio`/`cpal`/`alsa` among them, where
  `crates/crcbl-net/fuzz/Cargo.lock` holds 75. The options and their costs:
  - (a) A fuzz crate of towers' own beside `apps/towers/src`, with its own
    lockfile and a CI step. Every engine crate is compiled again under sancov
    and ASan on the pinned nightly, inside `decoder-fuzz`'s 20-minute budget or
    in a new job. A second fuzz lock would also go stale on any dependency edge
    anywhere under the facade, where today's lock follows only `crcbl-net`,
    `-ecs`, `-phys` and `-store`.
  - (b) The decoders on a light part of towers. Both reach `Map`, which lives in
    `map.rs` beside its greybox meshes and `crcbl::render` instance pools, and
    `decode` reads `tower::TOWERS`, `creep::ALL` and `wave::WAVES`. Moving the
    map, path, plot, tower, creep and wave tables into a crate the shared fuzz
    crate could take is a split of towers' core, and it breaks the
    one-dependency rule.
  - (c), taken: the unit sweeps.
    `map::wire::tests::every_cut_and_every_flipped_bit_is_refused_or_read_as_written`
    cuts the committed map at every length (each refused as truncated) and flips
    each bit in turn (each refused, or read back as a map that encodes to
    exactly those bytes). The flip sweep in
    `save::tests::a_byte_this_build_never_wrote_is_refused_by_name` now flips
    every bit with the same read-back assertion; it was `let _ =`, which only a
    panic could fail. What the sweeps do not do that a fuzzer would: mutate more
    than one bit at a time or the structure (a count raised along with the bytes
    it counts), or start from anything but the committed field and one
    checkpoint. Revisit when towers' simulation is split from its drawing for
    another reason — a headless server crate, say — which makes (b) cheap, or
    when either format grows nested variable-length structure.
  - Noticed on the way: `decoder-fuzz` installs the ALSA headers on a comment
    saying `cargo test` of the fuzz crate reaches `crcbl-audio`, and
    `crates/crcbl-net/fuzz/Cargo.lock` holds no `crcbl-audio`, `cpal` or `alsa`.
    The step costs the job an apt install today and would only be needed under
    (a). Left as it is: not checked whether removing it is safe on the CI image.
- **`Gpu::set_map` is run only on the null backend.** The app tests rebuild the
  field for the host's map headless and read the pools placed; no windowed run
  on a real device, and the carried-over video settings and debug view are not
  observed by any test.
- **The lobby's host binds every interface**, as `--host` does
  (`LanBind::on_the_lan(0)`), on any free port printed to stdout; there is no
  field for the port. `--host PORT` is still the way to pick one.
- **`--serve`'s entry point, its stdin reader and `main`'s dispatch to it are
  not run by any test.** `serve::serve` binds every interface
  (`LanBind::on_the_lan`), which can raise a Windows firewall prompt, and
  `Console::on_stdin` reads the real stdin, so the tests drive `serve::Server` a
  frame at a time on loopback and run `serve::serve_until_quit` — the loop
  itself — with a `Console` over a channel they type into
  (`quit_at_the_console_tells_every_player_the_server_shut_down`,
  `a_console_whose_input_ended_is_not_a_quit`). Ctrl+C still kills the server
  without telling the players (no signal hook, decided 2026-10-01). A manual
  check: `towers --serve`, then four `towers --browse` on the LAN, play the
  table, type `status`, then `quit` and watch every player return to the lobby
  saying the server shut down.
- **The ten-wave soak is one process.**
  `four_players_win_the_whole_table_on_a_dedicated_server` wins every wave with
  four UDP clients on loopback, in about half a minute of wall time; the exit
  criterion's recorded demo — four machines, a real LAN, the server found by
  browsing — is the two-machine item below.
- **Not run on two machines, or through a firewall.** See the UDP entry's _Not
  run_ item, which has the manual check.
- **Pause is per player — decided 2026-10-01, and it stays that way.** A LAN
  host serves on wall time through `Game::frame`, so a pause menu stops only its
  own player's commands and the run goes on for everyone. That is the online
  co-op norm, and the alternatives are worse long-term: a host-only pause makes
  one player the others' referee, and a vote adds a UI and a protocol message
  for a game whose between-wave build phase already gives the team its breather.
  Solo still pauses the run.
- **Late join is allowed — decided 2026-10-01.** The plan's MVP asked for "join
  before wave 1" with late join after it; a joiner admitted mid-run already
  plays from there, and refusing it now would be work to undo when late join
  lands. Drop-in costs a co-op tower defense nothing — the purse and lives are
  the team's — so the MVP rule is dropped rather than enforced.
- **No presence.** A player's cursor and picked kind are presentation and never
  cross the wire, so nobody sees where a teammate is about to build.
- **An entity whose values its schema cannot carry is left out of the snapshot,
  logged once.** This is towers' own range check, not the datagram limit:
  `replica::encode` refuses a value outside its `quantize` schema
  (`Encoded::refused`) and the `"towers"` system's `replicate` warns once.
  `replica`'s extents hold the committed field and every tower's reach with room
  (`the_extents_hold_the_field_and_every_reach`), so nothing on it trips this,
  but a position outside them is left out with a warning rather than shipped
  exactly. `crcbl_phys::Transform::encode_wire`'s exact fallback is the model if
  it ever matters. An entity whose encoded update is too long for a datagram is
  the engine's case, withheld by `crcbl_net::budget` and named by the host — see
  _Quantization, the priority/budget encoder, and the one-datagram rule_.

### towers' map is scene data, and what `Map::new` does not check (2026-09-30)

**Shipped:** the path's corners and the build plots are
`apps/towers/assets/scenes/field.scn/` (`sys/waypoints.ron`, `sys/plots.ron`),
read by `crcbl_towers::scene` into a `map::Map`, with `--scene <DIR>` for
another directory; the editor's shipped vocabulary registers `Waypoint` and
`Plot`. `Map::new` refuses, by name (`map::MapError`): fewer than two corners or
more than `MAX_WAYPOINTS`, a corner or plot with a coordinate that is not
finite, off the ground or off the field, a leg that is diagonal or no longer
than the lane is wide, no plots or more than `MAX_PLOTS`, a plot within
`PLOT_CLEARANCE` of the lane, a plot out of `SHORTEST_RANGE_M` of it; the loader
also refuses two corners with one `order`.

**Not checked, deliberately left for when a map that needs it exists** (each
would be a new `MapError` variant and a test; none is reachable from the
committed field):

- **Plots overlapping each other**, or a pad overlapping the exit volume. Two
  pads in one place draw as one and are two build sites.
- **Duplicate plot labels.** The overlay, the `[HUD]` line and
  `web/tools/browser-e2e.mjs` name plots by label, so two with one label are
  ambiguous there; the simulation numbers plots by position and is unaffected.
- **Legs that cross or run over each other.** The lane draws both; a creep walks
  the polyline regardless. Only the plot-to-lane clearance is checked, against
  every leg.

**Decisions taken in the slice, recorded so they are not re-argued:**

- **`MAX_WAYPOINTS` and `MAX_PLOTS` are both 16**, chosen so the largest map
  they admit fits `map::CAPACITIES`' instance count unchanged
  (`the_largest_map_the_caps_admit_fits_the_pools_it_reserves` builds that map
  and measures it). `CAPACITIES.meshes` was raised from 12 to 24 for the lane
  meshes of 15 legs; nothing measured a memory or frame-time difference, and a
  larger cap needs both numbers raised together.
- **`game::RenderState`'s per-plot arrays are `MAX_PLOTS` wide** rather than the
  map's width, because it is a `Copy` snapshot taken each draw; the GPU pools
  and `Stats::plots` are the map's own width.
- **A coordinate that is not finite has one rule, `map::footing`, and the wire
  defers to it (decided 2026-10-05).** RON spells `NaN`, `inf`, `+inf` and
  `-inf` as floats and ron 0.12 reads each as that value, so a `.scn/` file can
  carry one; the row rule (`Waypoint`'s and `Plot`'s `Validate`, which call
  `footing`) refuses it as the chunk is read, by key, line and field, and
  `Map::new` and `Path::new` call the same `footing` first in each row, as
  `MapError::NotFinite` naming the point, so no comparison sees a `NaN`.
  `Map::from_wire` had its own check, `MapWireError::NotFinite`; it is gone, and
  a non-finite coordinate on the wire is
  `MapWireError::Map(MapError::NotFinite)` — the wire reads nothing off a
  coordinate before `Map::new`, so the second copy guarded nothing and could
  only drift. Tests:
  `map::tests::a_coordinate_that_is_not_finite_is_refused_by_the_point`,
  `map::wire::tests::a_coordinate_that_is_not_finite_is_refused` and
  `scene::tests::a_row_that_breaks_its_own_rule_is_refused_on_load_by_line_and_field`.
- **A creep caches its centre and heading** (`Creep::spawn` and `Creep::advance`
  take the path), so towers and the frame ask a creep where it is without the
  path. The values are identical to the old per-call reading: both are the same
  function of `along`, read at the same moments.

**Surprises, not bugs:** `env.ron`'s camera and ambient are written from
`crate::camera` and `map::sun` and read by nothing — the frame is drawn from the
code, as breakout's is; the scene tests keep the file from drifting.

**The editor reports a broken field on save (2026-09-30).**
`crcbl::registry::Registry::check` lets a game register a `SceneCheck` run on
any scene listing one of its systems; towers registers `Map::load` against
`waypoints`, and the editor's save runs `Document::problems` and logs each
refusal. **Decided: reported, not refused.** Authoring passes through layouts no
game would load — a corner added before the leg it breaks is straightened — and
a save that refused them would lose the work in between; the game still refuses
the file at `--scene` with the rule it broke. The report goes to the log and to
the editor's status line under the panes (`Panels::set_status`), as a warning.

**Coverage gap:** no windowed or screenshot run of a non-default map was made;
`app::tests::a_map_other_than_the_committed_one_is_the_one_the_run_plays` runs
one headless on the null backend, which exercises `Gpu::from_context` and the
pools but not the picture.

### towers' bolt tower is priced against a table the other two kinds were then tuned to beat (2026-09-10)

**What is asserted, and it is the weaker half.** `crate::wave`'s
`the_bounties_pay_for_the_plan_the_last_rows_need` is arithmetic over `WAVES`
and `TOWERS`: the plan the last rows want — three bolt towers, a splash tower
and a slow tower, all five stepped up — costs 530 gold against an opening purse
of 120, which the first two rows' bounties nowhere near reach and the first
eight rows' bounties do. `crate::game`'s
`neither_a_splash_nor_a_slow_tower_alone_can_hold_the_last_row` and
`a_splash_and_a_slow_tower_hold_the_whole_table` are the simulated half: five
bolt towers, a splash tower and four bolts, and a slow tower and four bolts are
each overrun on the tenth row, and a splash tower at the entry plot with a slow
tower at the gate holds the whole table.

**What is _not_ asserted is that the numbers are good ones.** The separation was
reached by measurement rather than by design: at the numbers slice 3a first had,
five bolt towers cleared the table with every life intact and a splash or a slow
tower in their place made the field strictly **worse** — a bolt tower's damage
per second is the highest in the table and a slow tower contributes none at all,
so on a coverage-limited field bolt spam was optimal. The shipped numbers are
where a sweep put them, and the sweep itself is not in the tree.

**What it would take:** play it, then decide what each kind is _for_ and price
it from that. A useful first reading is that the field is **coverage**-limited
rather than damage-limited: a tower only fires while something is inside its
reach, creeps die near the entry, and the plots on the far legs see far less
than the ones on the first leg — so damage per second, which is what a bolt
tower wins on, is not what decides a plan. **What it blocks:** nothing; the
content runs and the gates hold it. It is a game-design gap, and the exit
criterion it touches is "it's actually fun for a session with friends".

### towers' creep instance pool is the whole table and a run uses a fifth of it (2026-09-10)

`crate::wave::MAX_CREEPS` is the number of creeps the whole table releases,
because that is the only bound that cannot be too small: the gap between waves
is measured from the last release, so nothing in the rules stops a wave walking
while the next one starts. The measured peak over a won run is a fraction of it,
and the widest reading any plan gave during the balance sweep was under a
quarter. So `map::CAPACITIES.instances` reserves several times what a run
reaches, and `RenderState` copies a `CreepView` array of the table's whole
length per draw.

**What it would take:** a bound argued from the table's own tempo — the most a
row can release before the slowest creep in it reaches the exit, summed over the
rows that can overlap — with a test that measures the peak against it, which
`a_splash_and_a_slow_tower_hold_the_whole_table` already does against the loose
bound. **Why it is not done:** a tighter bound is a derivation to defend, and
the loose one costs a few kilobytes and a few hundred `set_instance` calls a
frame on a field that draws nothing else.

### towers' `game.rs` and `tower.rs` are the two files slice 3a doubled (2026-09-10)

Both roughly doubled, and neither is unreadable yet: each is one subject, the
stage and the towers. But `game.rs` now holds four of them — the wire
(`Intent`), the stage and its tick, the ECS module, and the `Game` facade with
`RenderState`/`Stats`. Those are seams rather than line counts: each could be
its own module with the public surface re-exported from `game`.

**Not done in slice 3a on purpose.** A move and a behaviour change in one commit
is the shape a reviewer cannot check, and that slice is the behaviour change.
**What it would take:** one commit that only moves — `game/intent.rs`,
`game/stage.rs`, `game/view.rs` behind the existing `pub use` — with no diff in
any body.

### towers saves and resumes between waves, and what it left out (2026-10-03)

**Shipped (slice 5):** `crcbl_towers::save` — a run saved in the build phase
(`S`, or the autosave at each wave's end), refused while a wave is coming in or
once the run is over, written as a versioned `TWRS` payload in `crcbl-store`'s
save container, and resumed by the lobby's _Continue_, `--resume` (solo,
`--host`, `--serve`) or, in a browser, at boot. A dedicated server keeps its own
file and takes `save` and `load` at its console. Tested headless, each test
shown red by a mutation of the rule it guards.

**Decisions, recorded so they are not re-argued:**

- **"Between waves" is the build phase, not an empty field.** The table measures
  the build phase from a wave's last release (`wave::GAP_S`), and on the
  committed field the next wave is nearly always on its way before the last
  creep of the one before is gone: with the opening a splash and a bolt tower
  buy, the field was never empty in the first minute of play (measured while
  writing the slice). A save that waited for an empty field would almost never
  be taken, so a save carries the creeps, the bolts in the air and the bursts
  still drawn, and a resume puts each creep's sphere back in a fresh physics
  world. **Considered and declined:** starting the build phase when the field
  clears — a change to every wave's timing, which the whole-table tests and the
  browser gate's wave timing pin, made for the sake of a save.
- **A resumed run is the same run, tick for tick, which changed two rules.** A
  splash burst wounds in the field's list order (`Stage::splash`) and a tower
  picks between creeps level on the lane by their place in the list
  (`tower::acquire`), instead of in the order the physics world answers an
  overlap in — which depends on when its tree was last built and which slots its
  history freed, and a resumed world's history is not the original's.
  `a_burst_wounds_in_the_fields_order_whatever_the_worlds_history` and
  `a_tower_picks_between_creeps_level_on_the_lane_in_the_fields_order` show both
  go red on the old rule. Every whole-table test held unchanged. **Left:** a
  bolt's sweep that meets two creeps at exactly the same time of impact still
  takes the world's answer; that is a tie of measure zero and not canonicalised.
- **A finished run is not saved.** It plays itself again after `RESTART_S`, so a
  save of it would resume into a result screen and then a fresh field, and the
  slot keeps the last between-waves save instead. So the outcome and the end
  time are not written, nor how much of the last wave went out (all of it), nor
  a creep's centre and heading (read off the path from its distance).
- **One slot a player, one a server.** `S` and the autosave both write
  `towers-run.crb` (solo and a host share it, so a co-op run can be continued
  solo and the other way round); a dedicated server writes `towers-server.crb`,
  so a server and a player on one machine never write over each other's run.
  Both names carry the sample's because every demo shares one OPFS root.
  **Considered and declined:** `AutosaveRing` or a manual slot beside the
  autosave — _Continue_ would have to choose between runs, and a save between
  waves is small enough to take at every wave. The console's `save SLOT`
  (2026-10-05) writes a named slot beside the run, and nothing offers it back.
- **The autosave's cadence is the wave**: the first tick of each build phase
  after a wave, once per wave (`game::Autosave`), where shard's is simulated
  time. A restored stage's own wave is not written again.
- **A map is named by `Map::fingerprint`**, a SHA-256 over its wire encoding,
  labels included, so a save of another map — or of the same lane with a plot
  moved or renamed — is refused by name rather than remapped.
- **Joiners need nothing.** Their run is the host's and a snapshot is the whole
  field; a joiner's `S` is refused as `ONLY THE HOST SAVES`. The lobby's HOST
  row starts a fresh run; `--host --resume` hosts the saved one.
- **A loaded run waits for its players.** `Stage::played` replaced `ticks > 0`
  as the test for "a run its last player left", so `load` or `--serve --resume`
  on an empty server is held until someone joins instead of being thrown away on
  the next empty tick. A fresh stage has it exactly when it has ticked, so
  nothing else changed and the state hash did not move.
- **`--resume` is refused with `--join` and `--browse`** (no stage), **with
  `--record`** (a recording re-simulates from a fresh run) **and with
  `--headless`** (which keeps its saves nowhere, so no test ever reads or writes
  a real data directory); a server's `load` is refused while it records, for the
  recording's reason. `--resume` refuses to start without a save, or with one it
  refuses, naming why.
- **The browser opens on its saved run**, as shard's opens on its character: it
  has no lobby to offer _Continue_ from. A save that is there and refused is
  logged and the page opens fresh. In the lobby, the same refusal is a warning
  line, not a row.
- **The data-directory arm moved into `crcbl-store`** (`save::SaveBacking`), as
  shard's entry said a second consumer should make it.
- **Decided 2026-10-03, for the long term: a close saves what a save can hold.**
  `Towers::save_on_close`, through the engine's new `HostedGame::exiting`
  (called once by `Loop::finish`, before the summary and the GPU's and window's
  release — the hook shard's entry declined to build for one consumer; towers is
  the second). On a window closed or gone, a page's `pagehide`, or the debug
  console's `quit`, a run in the build phase is written, solo or hosting;
  otherwise the last save stands and the log says why (a wave coming in, a
  finished run, a joiner). Never a save mid-wave; nothing while the lobby or a
  joining panel is up (the fresh run under it would write over the one
  _Continue_ offers); nothing on a frame budget's stop (it was told when to
  stop, as the editor's run writes no recovery copy then) or a failed frame's
  (the run may not be the one it was). A failed write is a warning in the log;
  the close is never held for it — the loop has already accepted it. Tests:
  `app::save_tests`' `a_close_*`, `a_run_its_budget_stops_saves_nothing` and
  `a_joiners_close_saves_nothing`, each shown red by a mutation.
- **Decided 2026-10-03: a dedicated server's `quit` does not save.** Its
  console's `save` is one word away and answers what became of it, so `quit` is
  the operator's word to keep the last save (a `load` of an older run to look at
  it, then `quit`, must not write over the newer one). **Considered and
  declined:** saving on `quit` as the window close does — a player closing a
  window is never asked, an operator at a console always can be. A server killed
  by a signal saves nothing either; no signal handler is installed.
- **Considered and declined: guarding a close against a run never played.** A
  _SOLO_ picked from the lobby by mistake and closed in its first build phase
  writes a fresh run over the saved one, as its first `S` or wave-end autosave
  would. One slot is the design (above); a run that has started is the run the
  slot holds.

**Left, and what each would take:**

- **A close mid-wave still loses the wave under way**, by decision (below): the
  run since the last wave's end or the last `S` is gone, because a save cannot
  hold a wave releasing.
- **No payload migration.** `crcbl-store` migrates the container on open, but a
  `PAYLOAD_VERSION` bump still orphans every save before it, refused by name:
  payload migration is towers' own, and no step is written (_The save
  container's migration chain_ records why there is no shared seam).
- **No in-game load.** A running native game resumes only through the lobby or
  `--resume`; a pause-menu LOAD row would need the lobby's refusal lines on the
  pause panel.
- **No way to hand a player's save to a server** but copying the file to the
  server's name. A `--save-file` flag, or `load <name>`, if a host ever wants to
  move a run to a dedicated server.
- **No save section on the debug panel** (shard has one: resumed or fresh,
  writes, where).

**Not verified:** the browser save in a browser — no gate row reads it, and
nothing ran the page, so neither did the save on a page's close, which leans on
`demo.js`'s `pagehide` draining the write `exiting` queued; the save on close
from a real window (every close test is the headless shell's); a save loaded
under real players on a LAN, or `load` with a joiner in the session (the
snapshot carrying the restored field is the same path every tick takes, not
exercised after a load by a test); `--serve --resume`'s entry (`serve::serve`
binds every interface, as its other entries do); the macOS and Linux data
directories (only Windows' was used, and only by nothing — every test writes a
scratch directory).

### towers' dev fly/walk camera: decisions, and what it left (2026-10-03)

Slice 4, `crcbl_towers::dev_camera`. **Decided, for the long term:**

- **The walker has a physics world of its own, never the stage's.** Every
  `PhysicsWorld` query takes `&mut self` (the broadphase rebuilds lazily on the
  first query after a change), the stage's resume-equals-original hash depends
  on its queries being read in the field's order, and a joiner has no stage.
  `Walker::new` builds its world from the same `Map` numbers the meshes use
  (`Map::lane_collider`, `map::pad_collider`, `map::tower_collider`,
  `map::ground_collider`). Evidence that the stage is untouched:
  `app::dev_camera_tests::walking_the_dev_camera_leaves_the_stage_hash_alone`
  (stage hash and collider count, every frame of 1200, through the front end).
- **Towers built at runtime are solid to the walker**, synced every tick from
  what the frame draws (`RenderState::towers`), so it works the same solo, on a
  host and on a joiner; a tower's collider is an upright capsule as wide and as
  tall as the drawn post at its tier's size. The walker reads last frame's
  towers, so a tower built under it arrives one frame late and pushes it out by
  depenetration.
- **Creeps are not solid to the walker.** They move every tick and the
  controller reads no collider velocity (its "Moving geometry" non-goal), so a
  creep walking into it would resolve as a penetration. Mirroring them is a few
  lines in `Walker::sync_towers`' shape if someone wants it.
- **The field's edge is an unseen wall** (`walker::EDGE_HEIGHT`), the walker's
  alone. Falling off and respawning was the alternative; a wall keeps a dev
  walking the rim without losing their place.
- **The camera's keys are a non-modal action-map context**
  (`dev_camera::CONTEXT`) pushed while it moves, and the toggle is in
  `GLOBAL_CONTEXT`. Non-modal so `B`, `U`, `N` and the digits still play from
  the walk camera; the cursor's arrows and `S` (save) are the camera's while it
  moves.
- **Not the engine's `Flyer`.** Its keys are hardcoded (`S`, the arrows) and
  bypass the action map, and it exposes no yaw for the walk to take. The camera
  keeps its own yaw and pitch in `OrbitCamera`'s measure so the walk uses
  `OrbitCamera::walk_direction`, as puppet and shard do. A `Flyer` driven by
  axes rather than key codes would let towers, quarry and the rest share it.
- **No console command.** A game's `concommand!` reaches only engine state or a
  static, so a command toggling towers' camera would need a process-wide static
  that every `Towers` in a test process shares. The console's
  `bind camera <key>` works today, through `HostedGame::actions`.

**Deferred:** no mouse look (towers has no pointer path; it would need pointer
lock while the camera moves); no jump, crouch or sprint; the walker is not
drawn, so the fly camera cannot see where it was left; no `[HUD]` field for the
camera, so the browser gate cannot see it; no touch button on the page for it
(`web/demos/towers/main.js`'s row); `move_lying` and slopes are not exercised
here.

**Coverage gaps:** never looked at on a device, natively or in a browser — every
check is headless, so the near plane (`dev_camera::NEAR`), the turn rate and the
fly speed are unjudged by eye; the LAN claim (a joiner's walk sends its host
nothing) rests on the camera writing no `Controls` and on the solo hash test,
not on a LAN test; the browser keyboard path is the same `keydown` listener but
no gate presses `C`.

### towers' spatial audio and health bars: decisions, and what they left (2026-10-04)

Slice 3b part B, `crcbl_towers::{audio, cue, bars}`. **Decided, for the long
term:**

- **Cues are read off the replicated field, not queued by the stage.**
  `cue::Watcher::hear` compares the client's last reconstructed snapshot with
  this one: a tower's `working` flag rising is a shot (a slow tower's is it
  taking hold), a tower appearing on a plot a build, its tier rising an upgrade,
  a creep's health falling a hit, a creep gone while `kills` or `leaks` rose a
  kill or a leak, a burst with a new tag a burst, the wave count rising a wave,
  the outcome leaving `Playing` the run's end. Solo, a host's own player and a
  joiner all read their own client's reconstruction, so a joiner hears what its
  snapshots show. **Rejected:** the stage queueing events and the host sending
  them on the reliable channel — a message per shot, arriving on its own
  schedule rather than with the snapshot that shows it, and a queue in the
  simulation for a presentation concern. **What it costs:** two changes between
  one pair of snapshots are one change, so a joiner whose snapshots skip a tick
  hears a hit-and-kill as a kill, and a shot whose flash (`FLASH_S`) falls
  entirely between two snapshots is not heard.
- **A kill and a leak in the same snapshot pair are told apart by place.** Every
  leak is heard at the exit; kills are heard at the gone creeps furthest from
  it, the nearest having leaked. A kill with no gone creep to put it at is not
  heard.
- **A field that jumped is a baseline, not a burst of events:** the tick count
  going back, the run counter changing, or a gap past
  `cue::LONGEST_HEARD_GAP_S`. The lobby's _Continue_ and every `Towers::start`
  forget the baseline too. A save loaded at a host's console while joiners play
  is heard as nothing for that reason.
- **The snapshot carries a creep's health and a creep's and a burst's tag**
  (protocol version 5). Health is a fraction in `replica::HEALTH_BITS` steps,
  fine enough that the smallest hit moves it
  (`every_hit_moves_a_creeps_health_on_the_wire`). The tag is `Creep::id` (a
  per-run release count the stage keeps in `Stage::released`) or a burst's bolt
  id, wrapped to 16 bits. **Neither is in the state hash**, so the hash,
  recorded replays and their re-simulation are unchanged; a resumed stage
  numbers the creeps it restores from zero, which the save format does not keep.
- **The ear is the camera the frame is drawn from** — `Listener::facing` at the
  eye toward the target — including the dev camera's fly and walk. Breakout's
  and horde's ear stood off a flat play plane has no meaning for a tilted
  overhead view.
- **A 16-voice budget** (`audio::MAX_VOICES`, horde's size and reason), ranked
  by `audio::priority`: the run's end, then a leak and a wave, then kills,
  bursts, builds, upgrades and refusals, then shots and hits.
- **Headless builds no `Audio` at all**, so no device opens and no cue plays;
  `--serve` is no `Towers` and has none either. That second claim is structural
  — `crate::lan::serve` never reaches `crate::audio` — and no test runs a
  dedicated server to look for a cue, because there is nothing there to look at.
- **Health bars are UI rectangles placed by `Camera::pixel_of`**, the engine's
  world-space UI path, from `RenderState` — so a joiner's bars are drawn from
  the host's replicated health. **Rejected:** instance pools of flat slabs in
  the forward renderer, which the tilted view foreshortens and a walking eye
  sees edge-on. **Not drawn in the walk**: a UI rectangle has no depth, so it
  would show through towers and kerbs, and at walking height near creeps' bars
  would fill the screen. Drawn on the overhead view and the fly camera.

**Deferred:** sound assets (every sound is a `synth` sine or noise burst, not
designed by anyone); occlusion muffling a lane behind terrain — the engine has
it now (`crcbl::occlusion`), but this field has no terrain to be behind — and
any off-screen-wave cue beyond the grammar's distance and direction, both from
the plan's "audio grammar in anger" bullet; a held sound for a slow tower's
whole hold rather than a cue as it takes hold; no audio row on the `[HUD]` line,
so the browser gate cannot see a cue; the bars do not scale with distance or the
window's DPI, and do not fade; no golden audio buffer is pinned, because a hash
of float output would pin the platform's `sin` as well — the test holds the mix
to being the same twice and to panning with the picture instead.

**Coverage gaps:** **nothing was heard or seen on a device** — every check is
headless, natively; no ear judged a sound, its level or the budget, and no eye
judged a bar's size, height or colours. The browser's audio path is the same
`AudioStream::open` every demo takes and is not exercised by any gate for
towers. The joiner claims rest on one loopback test
(`lan::tests::presentation`), one process, one joiner.

### towers' build menu, pointer and icons: decisions, and what they left (2026-10-04)

Slice 3b part A, `crcbl_towers::{build_menu, art}`. **Decided, for the long
term:**

- **A pick is the keys' command, not a command of its own.** `Pick` moves the
  cursor to its plot, sets the kind and latches the build or upgrade
  (`Towers::pending_build`, `pending_upgrade`) for the next tick, where
  `Towers::tick` ORs it with `B` or `U` into the one `Controls` frame. So the
  server validates it, a refusal shows as a key's does, and nothing on the wire
  changed. `a_pick_sends_exactly_the_command_the_keys_send` holds a clicked run
  and a keyed run to the same stage fingerprint, tick for tick. The latches are
  taken before the frame is built, so a pick and a key on one tick are one
  command.
- **On the pop-up layer, styled with the context menu's classes.** The menu is a
  `crcbl_ui::tree` pop-up opened with `Ui::open_popup_at(.., Placement::At)` at
  the plot's pad pixel, hanging from a block covering the window, its items
  `.context-item` blocks inside a `popup.context-menu`, each an icon span, a
  label and a price. `Ui::context_menu` itself was **not** used: it opens on a
  secondary press or `ui_menu` and its items carry a label and nothing else, so
  there is nowhere for an icon or a price. **Rejected:** the loop's `MenuSet` —
  centred, pause-shaped panels whose keys the loop claims.
- **A press outside the menu closes it and is spent**, the pop-up layer's own
  rule — a press on another plot closes the menu rather than moving it there.
  The menu opens on the **press**, not the click, and does not follow a moving
  dev camera once open: it stays at the pixel it opened at.
- **A plot is picked by a ray against the map's own numbers**:
  `Camera::ray_through` the pixel's centre, then
  `crcbl::phys::query::ray_vs_aabb` against each plot's box from its pad to an
  upgraded tower's top (`build_menu::pick_box`), the nearest winning. **Not the
  stage's physics world**, which has no pads and which a joiner does not have.
- **Touch is the pointer stream.** The browser shim forwards a finger's primary
  contact as the pointer (`web/engine/shell.js`), so a tap is a press and a
  release; `build_menu::Pointer` holds a release that came in the same batch as
  its press over to the next frame, because the element tree reads a press off
  the button being held. No `touch_event` override: a tap is one finger.
- **The page keeps its row of buttons, and the browser gate is unchanged.**
  Removing the row means `web/tools/browser-e2e.mjs` clicking inside the canvas
  twice — the plot, then an item of a menu Taffy laid out — in device pixels,
  and the gate runs only in CI, so every attempt at it is a full CI round with
  nothing run locally first. The row still reaches the game down the key path,
  which the gate holds. **What removing it would take:** the `[HUD]` line (or a
  page export) giving the cursor plot's pad pixel and the open menu's first
  enabled item's centre, the gate converting framebuffer pixels to CSS pixels
  (`devicePixelRatio`, which the touch group already reads) and dispatching two
  clicks, then reading the build arrive as it does now — and `buttonRow`,
  `buttonKeys`, `buttonKey` and `buttonKindLabel` going from the gate and from
  `the_browser_gates_game_constants_are_the_ones_this_crate_declares`.
- **The icons are hand-typed placeholder art.** `apps/towers/assets/icons.crpix`
  is four 16-texel frames — `bolt`, `splash`, `slow` (found by
  `tower::Kind::label`) and `upgrade` — typed as text, which is the source
  `build.rs` bakes through `crcbl_sprite::bake::bake_dir`; no artist drew them
  and no image tool was used. They echo what each kind puts on the field (the
  bolt's yellow, the burst's orange, the slow hold's blue) because the three
  towers are one grey post apiece. **What an art pass would replace:** the four
  frames with drawn icons — of the towers themselves once the towers have models
  of their own — at whatever size reads on a phone, and `art::ICON_PX` with it.
- **`crcbl_sprite::load::Loaded::frame_pixels`** is where a frame is cut out of
  a sheet; `crcbl_render::menu_skin` had the only copy, privately, and towers is
  the second caller.

**Deferred:** keyboard and pad navigation of the menu — the tree is fed the
pointer and no `NavInput`, so the arrows stay the build cursor's; the menu
following the camera while open; a sell or a tower's stats on the menu; the
creep icons, the wave banner and `page`'s build lists as `.crpix`; a hover
outline that is drawn under the field's towers rather than over them (it is a UI
polyline with no depth).

**Coverage gaps:** **nothing was seen on a device** — every check is headless,
natively; no eye has judged the icons, the menu's size or placement, or the
outline, and no finger has tapped the canvas. **The browser gate is unverified
locally** and does not exercise the canvas at all: it still clicks the button
row. The engine's touch-to-pointer path on the page is the shim's, unchanged,
and covered only by the gate's touch group for other demos. Picking is tested
through the overhead camera; through the fly and walk cameras it is the same
code and untested.

## arena (`docs/plan/sample/08-arena.md`)

### There is no arena crate, and its own condition-simulator dependency already shipped (2026-08-27)

**Not built at all.** There is no arena directory under `apps/` and no `arena`
row in `DEMOS`. "Not started before MVP ends" is still the standing decision, so
this is the plan holding rather than a slip.

**Built already, and not by arena:** the doc lists "network condition tooling —
simulated latency/jitter/loss as a first-class engine debug feature" as a
post-MVP engine feature arena pulls in. `crates/crcbl-net/src/condition.rs`
wraps any `Transport` with configurable packet loss, latency, jitter,
duplication and reordering from a deterministic seed, applying the impairments
to the unreliable send because the reliable one promises ordered lossless
delivery over a lossy wire underneath. It landed with no arena to drive it.

**Not built:** milestone 1 needs a real wire between two machines
(`InMemoryTransport` is the only transport). Milestones 2 and 3 need prediction,
reconciliation and server-side rewind — `docs/plan/26-prediction.md` designs
them and nothing implements them. Milestone 4 additionally needs a `Server` that
holds more than one transport and one session manager.

**What it blocks:** `docs/plan/24-navigation.md`, whose own text names
**arena's** bots as navigation's forcing function rather than breach's — so the
navmesh subsystem is waiting on a sample that has not started. `apps/breach`'s
practice map deliberately walks its bots on authored waypoint routes rather than
borrowing navigation early.

## puppet (`docs/plan/sample/09-puppet.md`)

### Puppet's character is authored in code, so the asset-pipeline honesty check is unmet (2026-08-27)

**Partly built, and the gap is the interesting half.** Milestone 1 and the first
half of milestone 2 ship: a character walks a blockout under
`crcbl::phys::CharacterController` and is posed by a locomotion blend the
controller's own measured speed drives, blended through `crcbl::anim::blend` and
drawn through the engine's skinning dispatch. **But the character is a greybox
humanoid authored in `apps/puppet/src/rig.rs`** — no asset on disk, no glTF
parse — rather than the "Khronos Fox/CesiumMan class, or a CC0 rig" the Scope
names. The exit criterion "character + clips imported from a stock glTF with
zero manual fixup — the asset-pipeline honesty check" is therefore **entirely
unmet**, and a rig the sample authored cannot answer it.

**What it would take:** importing a stock rig through `crcbl-scene`'s glTF path
and converting it into what `crcbl::anim` poses. `apps/viewer/src/anim.rs`
already does exactly this conversion for an arbitrary document, so the path
exists — what has not been done is pointing puppet at it. **What it blocks:**
the honesty check, which is the only criterion that tests the importer against
content this workspace did not author.

### The rest of puppet's milestones 2, 3 and 4 are unbuilt (2026-08-27, updated 2026-10-06)

**Built since:** the state machine (idle, run, jump through
`assets/anim/character.ron`), the run (Shift, `game::RUN_SPEED`, a run stride in
`rig::run`), the jump (Space, `game::JUMP_SPEED`, `rig::jump`) and animation
events — footsteps from the run state's track, raised on the server's tick and
counted on the `[HUD]` line, the debug panel and the overlay.

**Not built:** root motion **in puppet** — `rig`'s clips are authored in place,
so nothing drives the root and `Machine::root_velocity` would answer zero; root
motion is proven at the crate level only (`tests/machine.rs`). A footstep
**sound** — puppet has no audio path, so the cue is a counted event; wiring it
to a `crcbl-audio` cue is the obvious next step once puppet plays anything. No
socket prop, and the touch half of the device-swap showcase — see _Puppet's
device-swap showcase: the keyboard and the pad built, touch owed_.

**Not verified in a browser:** the browser gate's `[POSE]` checks still read
`blend` and `mid`, whose meaning moved from "across the idle↔walk blend" to "out
of the idle stance, through the crossfades"; the headless tests in
`apps/puppet/src/anim.rs` hold the same claims
(`the_blend_sweeps_through_the_crossfade_both_ways`,
`a_steady_run_leaves_the_crossing_counter_alone`), but
`web/tools/browser-e2e.mjs` was not run against this change.

**Also not built:** milestone 5's golden frames. `apps/puppet` has no `tests/`
directory at all, so nothing pins a pose; the Pages demo half of milestone 5 is
done (`apps/puppet/src/web.rs`, `web/demos/puppet/`, the `puppet` row in
`DEMOS`).

**One engine limit is visible in the picture**: the slopes are rounded, because
`crcbl-phys` has no oriented box to make a wedge out of.

### Puppet's device-swap showcase: the keyboard and the pad built, touch owed (2026-10-06)

**Built:** pad play, prompts that follow the last-active device, and a controls
overlay that rebinds run and jump (`apps/puppet/src/bindings.rs`, the
`HostedGame` hooks in `apps/puppet/src/app.rs`, `apps/puppet/src/menu.rs`).
Decided 2026-10-06, long term:

- **One `move` axis for every device.** The four walk buttons became one `Axis2`
  that `WASD`, the arrows, `PadStick` left and `PadDpad` sum into, read through
  `crcbl_input::eight_way` into the four bits the wire already carried — horde's
  shape, and the function lifted out of horde so the two share it. The server
  (`game::Controls`, `Intent`) is untouched, so the state machine cannot tell a
  pad from the keys.
- **Run on the right bumper, jump on South.** A stick click (where
  `apps/options` puts sprint) cannot be held down by the thumb steering that
  stick.
- **The prompt is `ActionMap::hint` text, one line, rebuilt on
  `last_device_changed`** (read in `Puppet::tick` right after the replay, since
  the next `begin_tick` clears it) and after a rebind (`Rebinder::persist`
  answering `true`). Labels only: glyph art is a game's art direction
  (`crates/crcbl-input/src/hint.rs`), and this sample has none. The camera keys
  have no pad binding, so on the pad the line still prints `Q/E` and `R/F` — the
  hint's fallback, and the truth.
- **Pad events are queued like keys** and replayed after the keys in
  `Puppet::tick`, so a South tap inside one poll still reaches a tick as an
  edge.
- **The overlay is `crcbl::rebind`**, opened from a `CONTROLS` row appended to
  the loop's pause items at `FIRST_GAME_ID`; puppet's profile is
  `ProfileStore::for_app("puppet", headless)`. Rows: run and jump. Not `move` (a
  single captured input cannot replace a four-key composite and a stick) and not
  the camera keys.
- **What the overlay hears while listening is the player's answer, not play**: a
  captured key press or pad snapshot is not queued for the play map, so resuming
  does not replay a captured `J` as a jump; releases are always queued.
- **Puppet captures keys and pad buttons, not mouse buttons**: it binds no
  pointer input and feeds its map none, so a mouse binding would be an action
  nothing presses.

**Not built:**

- **The touch device world.** Puppet has no on-screen stick or buttons; horde's
  `TouchStick` and `Binding::Virtual` are the pattern, and the plan's "full
  play-through on each device class alone" needs it.
- **The camera on the right stick.** The camera actions are four keyboard
  buttons; a pad player walks camera-relative but cannot turn the view. An
  `Axis2` with `PadStick` right is the obvious shape; its keyboard prompt would
  print `Binding::Wasd`'s run-together label, which is why it was left.
- **Rebinding the walk**, for the composite reason above.

Surprising, not bugs:

- **A stick pushed between the dead zones walks without taking the prompt.** The
  stick walks once past `STICK_DEAD_ZONE` and `MOVE_DEAD_ZONE`, and the device
  only counts as speaking past `PAD_ACTIVITY_THRESHOLD`, which is larger, so a
  gentle push walks while the prompt stays on the keys until the stick goes
  further or a button is pressed.
- **A key inside the walk composite does not clash.** `bound_elsewhere` matches
  exact bindings, so binding jump to `W` gives `W` both jobs without asking.

Coverage gaps: no real pad has driven puppet (every check is a scripted
`ScriptedPads` source, headless); the overlay and the prompt were not looked at
in a window; and `web/tools/browser-e2e.mjs` was not run against the pause
panel's fourth row or puppet's profile in OPFS.

### Puppet's `--scene` is proven to the simulation, not to the frame (2026-09-07)

`app::a_scene_directory_is_the_map_the_run_actually_walks` runs a one-slab scene
headless and reads where the character ends up, so the loaded map is proven to
reach `Game::new` and the physics world. **The renderer's half is not read by
anything.** A `Gpu::from_context` that called `Map::built_in().scene()` instead
of the loaded map's would pass every test in the tree: the run would still
succeed, and no summary field would differ. Puppet has no golden frame
(`apps/puppet` has no `tests/` directory), which is what would close it — and is
milestone 5's own owed work.

### Puppet's `env.ron` camera is written and never read (2026-09-07)

`crate::camera` rebuilds a follow camera every frame around wherever the
character is, so a scene's opening eye has nowhere to go. The committed row is
written from `camera::DISTANCE` and `camera::FOCUS_HEIGHT` at the spawn with the
**pitch levelled**, and the writer test pins it — deliberately not
`camera::START_PITCH`, because a sine would put a libm result in a file compared
byte for byte on Linux, macOS and Windows. `apps/breakout`'s `env.ron` is in the
same position for the same reason.

### A loaded puppet map is capped by `map.rs`'s `CAPACITIES` (2026-09-07)

The reservation is a constant sized for the committed blockout — 16 mesh slots
against the 11 it uses, so a `--scene` map with more than ten surfaces is
refused by the pools rather than accommodated. The refusal is loud
(`PlaceError`, or `ForwardRenderer::with_scene`'s), not silent. **Considered and
not done in this slice:** deriving the capacities from the loaded map, because
the committed map must reserve exactly what it reserved before the port and a
derived number would have changed that in the same commit as the port.

## sparks (`docs/plan/sample/10-sparks.md`)

### The sparks gallery is two stock effects of the nine its Scope names (2026-08-27)

**Partly built.** `apps/sparks/src/effects.rs` has `impact_sparks`, `smoke_puff`
and `spam` (the hostile one). The Scope names impact sparks, smoke puff, fire +
embers, muzzle flash, rain, snow, magic swirl, explosion with debris mesh
particles, and a rocket trail — each meant to double as a shipped preset games
start from.

**What it would take:** each further effect needs the render mode it is written
for, so this is downstream of the item below rather than independent of it.
**What it blocks:** the exit criterion "every topic 20 feature has a gallery
entry".

### Every particle render mode past mesh particles is unbuilt, and the step runs on the CPU (2026-08-27)

**Not built:** billboards, velocity-stretched, flipbook, soft, ribbon/trail,
additive vs alpha-sorted, and sorting of any kind. No RON effect assets and
therefore no hot reload; no workbench, no sliders, no curve or gradient widgets.
The simulation step runs on the **CPU**, which `docs/plan/20-particles.md` calls
the staging rather than the destination — there is no GPU-resident pipeline, so
the doc's headline "GPU-resident pipeline at a glance" claim is not what the
sample currently demonstrates.

**Built:** a simulated particle becomes an instance on the stage 3 GPU-driven
path with no shader and no pass of its own, and the hostile effect is held at
its pool share with a refusal counter on the page.

**Colour is quantised, and it is a finding rather than a shortcut.** The
instance path carries a mesh, a material row and a transform, and no
per-instance tint — so colour over lifetime is `effects::PALETTE_STEPS` baked
material rows per effect, each particle drawn through the row nearest its
colour. Deliberately not fixed in the sample, because the hard cap is that the
gallery exercises what topic 20 ships.

### There is no `crcbl vfx` subcommand and no sparks goldens (2026-08-27)

**Not built.** The exit criteria name "golden frames per stock effect in CI
(`crcbl vfx render`)". `crates/crcbl-cli/src/args.rs` dispatches `new`, `run`,
`build`, `screenshot`, `replay`, `crpix`, `lod`, `import`, `bench`, `sim` and
`settings` — there is no `vfx`. `apps/sparks` has no `tests/` directory either.

**What it would take:** the two together — the subcommand exists to produce the
frames. **What it blocks:** the VFX regression surface, which is the pattern
hud's widget gallery established and lantern and quarry both followed.

## breach (`docs/plan/sample/11-breach.md`)

### Milestone 0 shipped, but its own bullet's rendering and weapon-kit claims did not (2026-08-27)

**Built:** `apps/breach` is the firing range **and** the bot practice map,
single player, native and browser from one build; `web/demos/breach/` is the
page and `breach` is a row in `DEMOS`. `MapChoice` picks between them via
`--map` natively and `__crcbl_breach_map` from the page. The controller's
camera-agnosticism is now evidence rather than a comment — `apps/puppet` orbits
it, breach sits inside its head, `apps/shard` fixes an isometric rig on it, and
`crcbl-phys` gained nothing for any of the three. The pistol is
`crcbl::phys::PhysicsWorld::cast_ray` and nothing in the sample intersects
anything itself. The firing line is a kerb over `CharacterConfig::step_offset`
rather than a rule in the game code.

**Not built, though milestone 0's own text names them:** first-person rendering
(topic 29) and the weapon kit (topic 38). There is one hitscan pistol — no
ballistics, penetration, armour, ADS, recoil, reload or **viewmodel**, so no
viewmodel pass, no magnified optic and no 1P/3P sync. Milestone 0's exit
criteria also ask for golden frames per `GeometryPath` and a recorded browser
budget for first-person content; neither is taken, and `apps/breach` has no
`tests/` directory.

**Two absences are in the picture rather than the feature list:** the player is
invisible (no viewmodel to draw, and a borrowed rig would be a second character
system — on the practice map that means the bots walk through the player), and
the rooms are lit by lamps rather than a sun because they have ceilings.

**What it would take:** topics 29 and 38 are their own subsystems. **What it
blocks:** nothing downstream — milestone 1 onward is native and gated on arena
proving prediction first.

### breach's loadout is not saved, because breach has no save (2026-09-07)

`apps/breach` has no save at all — no `Vault`, no `crcbl-store` record, no
payload — so the rig a player rearranges is gone at the end of the run. Not a
regression: milestone 0 keeps no score across runs either, and `src/web.rs` says
so. `apps/shard/src/save.rs` is the shape if breach ever wants one (a payload
version, placements written as item key / stack id / count / cell / rotation,
replayed through `Grid::place` on the way back in). What it would take is the
whole save, not just the grid; nothing blocks it and nothing asks for it before
the buy menu at milestone 2.

### breach's loadout luma swing is measured on one adapter (2026-09-07)

`LOADOUT_LUMA_SWING` in `web/tools/browser-e2e.mjs` — the threshold behind
`and the rig is on the canvas where the panel centres it` — is a fifth of the
smaller of two radv gaps (97 and 128 bytes of mean luminance), because this
machine's Chromium reports no canvas pixel under `--adapter swiftshader`, which
is the adapter CI runs. The constant's margin is an argument rather than a
second reading; the first Pages run of the check is where the SwiftShader figure
comes from, and `web-e2e-breach`'s `breach-swiftshader.log` is where the three
readings the check prints will be.

### Breach owes rule 11 and claims no exemption (2026-08-27)

**Not built, and correctly so for now.** The Scope asks for `.crpix` art and
names what for — the grid inventory's item icons above all, since topic 34's
grid is item _shapes_, plus the buy menu, the killfeed and the scoreboard. Three
of those four still have nothing to draw. The fourth arrived on 2026-09-07:
`apps/breach/src/panel.rs` draws the rig, and draws each item as its `ItemDef`
letter on its colour because there is no icon atlas and `crcbl icon bake` is not
a verb. The sample still has no `build.rs` and no `assets/`, and the obligation
now has a consumer waiting on it rather than none.

## lantern

### Ray tracing and the acceleration structures are unbuilt (2026-08-27)

**Not built.** Lantern's milestones 1 (the room and the whole raster path) and 4
(the toggle matrix across all three layers, the forced-path runs, the Pages
demo) are built; milestones 2 and 3 are all unstarted — **2**: the acceleration
structures plus ray-traced shadows and AO (P7C); **3**: ray-traced reflections
and GI, and the side-by-side and A/B-flip modes. The debug panel's `unbuilt`
section says so on screen. This entry used to add that the environment a
reflection falls back to is a baked grid `bounce` gathers from one analytic
bounce off the room's shell; that is no longer the case — lantern's CPU bake
left with the RSM updater.

**What finishing means, from the deleted plan's exit criteria:**

- **The structures behave:** BLAS built at bake, TLAS refit per frame from the
  same instance data the cull pass reads, and the panel showing build cost and
  refit cost separately.
- **A golden frame per topic 18 effect per lighting path** in CI — today there
  is one path, so one golden per claim.
- **Side-by-side and A/B-flip modes**, and through them a **human-reviewed
  pairwise comparison** of the two paths, recorded in `docs/notes/samples.md`
  beside lantern's rules with the goldens it was made against. The paths are not
  expected to match pixel for pixel; a scene that reads right on one and wrong
  on the other is a defect in whichever is wrong.
- **A material edited once is correct under both paths**, demonstrated by the
  side-by-side rather than argued.
- **The web demo renders the complete raster picture** — no effect silently
  absent, no black surface where a ray-traced one would be.
- **A recorded budget for both paths at a stated resolution, and for the
  browser.** Nothing records a whole-frame lantern budget today, for the raster
  path either: per-pass lantern timings exist in `docs/notes/rendering.md` for
  individual effects, which is not the criterion (checked 2026-09-25 by grepping
  the notes and this file for lantern budgets).

**What it would take:** topic 18's ray-tracing half. **What it blocks:** the
sample's entire reason for existing — that a human has compared the two lighting
paths on the same scene.

**Sundial's and alcove's ray-traced rungs are the same gap (2026-09-24).**
Sundial's milestone 5 (ray-traced shadows) and alcove's milestone 4 (ray-traced
AO) were the last unbuilt milestones of their deleted plans, both gated on P7C,
and both wait on exactly what lantern waits on: no BLAS or TLAS and no ray query
in `crcbl-hal` — only the capability bit (verified 2026-09-24 by grepping
`crates/crcbl-hal/src`: `Features::RAY_QUERY` in `caps.rs` and one doc mention
in `device.rs`, nothing else). Each panel already names the missing rung through
`crcbl::render::ray_tracing_note`. Finishing, per sample: the rung selectable on
the existing seam beside the raster ones (`r_shadow_filter` and `r_shadow_split`
for sundial; `r_ssao_technique` and `r_ssao_split` for alcove), a **device
clamp** that removes it where unsupported and that the sample names on the panel
and in the headless summary, a golden per rung, per-technique cost through the
timing rows `ShadowCost` and `OcclusionCost` already read, and — for alcove —
the ray-traced term as the **reference** the screen-space gathers are judged
against, which is what that rung is for. The browser can never carry either:
WebGPU has no ray query, so both pages stay on `LightingPath::Rasterised`.

### No device in the tree clamps a lantern effect (2026-08-27)

**Coverage gap, not a defect.** The `UNAVAILABLE` arm of a pause-menu row — the
state a row takes when the device cannot draw that effect — is covered by
`a_row_the_device_cannot_draw_reads_as_unavailable`, a unit test that constructs
the device set by hand. No machine or CI adapter here reports a clamp, so the
arm has never been reached by a real device. It would take a backend that
withholds a feature the menu offers; `apps/lantern/src/gpu.rs`'s `Forced` is the
nearest thing in the tree and it withholds geometry and binding features, not
effects.

### Three of the four `crcbl-render` findings the monitor left are fixed (2026-08-27, re-verified 2026-09-24)

**Re-verified 2026-09-24; three of the four are closed.** The monitor's commit
(`5c5c7bfe`) found duplicate imports, an undeclared page read, one view per
renderer and one view per offscreen run. `RenderGraph::import_image` now hands a
second importer of one handle the first one's id and refuses a disagreeing
declaration (`GraphError::ImportDeclarationConflict`);
`ForwardRenderer::add_passes` imports the pages it samples
(`BASE_COLOR_PAGE_LABEL` and its three siblings); and one renderer serves
several views through `create_view`, though lantern has not moved onto it (see
_Findings the roadmap carried that nothing else did_). The one still open is
`OffscreenSetup` rendering one view per run, recorded in that same section.

## quarry

### Three of the four QEM properties quarry claims to prove are not implemented (2026-08-27)

**Not built**, and this is the highest-value correction in the quarry doc.
`crcbl_scene::simplify`'s own module header is the account:

- **Position borders ARE locked** — an edge used by any number of faces other
  than two is a border and every vertex on one is refused as a collapse
  endpoint, so a tiling mesh keeps its boundary loop exactly, and not
  optionally. Interior edges a caller needs preserved go through
  `simplify_with_locked_edges`, which is how `cluster_dag`'s group boundaries
  survive.
- **UV and normal seams are NOT constrained.** A seam is a discontinuity in an
  attribute the function is never handed. A seam split into coincident position
  vertices is locked only as a side effect of the index topology; a seam that
  **shares** positions is invisible and drifts. Topic 25 named seam drift the
  classic auto-LOD artifact, and it is not addressed.
- **Material boundaries are NOT constrained**, for the same reason: material
  assignment is per primitive and never reaches the function.
- **Skinning weights are NOT carried through a collapse.**

The plan's "Proves" bullet once asserted all four. The rule that only border
locking and determinism are provable today is in `docs/notes/samples.md` under
_quarry (14): the rules its plan set_.

**What it would take:** topic 25's attribute slice — an attribute-aware collapse
in which UV and normal seam edges are constrained and material boundaries
preserved. Either `simplify` is handed each vertex's attributes and material and
refuses (or restricts) a collapse across a discontinuity, or the caller derives
the seam and material-boundary edges and passes them through the locked-edge
interface `simplify_with_locked_edges` already has; the second is smaller but
freezes seams outright. Golden meshes for the result, and the quadric extended
over attributes if position-only error proves too coarse. **What it blocks:**
the exit criterion "the seam review is recorded with the content it was done
against" — which cannot pass while the seams are known to drift.

### Quarry's skinned prop is blocked on decimation, not on skinning (2026-08-27)

**Not built.** The engine **can** skin: `crcbl_render::skinning`, `crcbl-anim`
and `apps/puppet` all ship and a golden holds the pose a palette asks for. The
narrow blocker is the last bullet above — `crcbl_scene::simplify`'s quadric is
over positions and a collapse has no rule for the weights of the vertex it
removes. Nothing about quarry unblocks it.

**What it would take:** the attribute slice (the entry above) giving a collapse
a rule for the removed vertex's joint indices and weights; then one skinned prop
in quarry's scene — the plan asked for exactly one, beside the tiling wall piece
— built into the cluster DAG, posed through `crcbl_render::skinning` and drawn
on all three `GeometryPath` values, with a golden per path the way the six dolly
goldens are. **What it blocks:** the last deliverable of quarry's milestone 4,
and the "skinned weights carried through collapses" property.

### Quarry's two human judgements and its browser budget are untaken (2026-08-27)

**Not done**, and the plan recorded both as owed rather than met (its
measurements are in `docs/notes/samples.md` under _quarry (14): measured_):
whether the 233 differing pixels at the dolly's far stop read as "the same scene
at the same budget" is a judgement, and the seam review against
`quarry_face(CELLS)` and `quarry_tile` asks for a human to look. Neither has
been. The exit criteria want the three-way verdict and the seam review
**recorded with the content they were done against** — so beside those
measurements, naming the goldens and the two meshes.

The browser budget milestone 4 asks for is also unrecorded, though the page
exists (`apps/quarry/src/web.rs`, `web/demos/quarry/`). The criterion: the page
renders the face on `IndirectPerBatch` with no missing geometry, at a recorded
frame budget, and the summary line names the path it took. The budget wants a
machine with a real browser GPU, the same gap as horde's.

## shard (`docs/plan/sample/15-shard.md`)

### Shard's milestone 2 is unstarted and blocked outside the sample (2026-08-27)

**Not built at all.** Sector streaming, interest-managed replication, a
dedicated headless server, per-server identity, and the native ray-traced /
meshlet rendering path. `crcbl-net` ships `InMemoryTransport` and nothing else,
so there is no wire; `Server` holds one transport and one session manager, so
"many concurrent clients" has no implementation.

**One absence is in the picture rather than the feature list:** the character is
a capsule — the _same_ capsule `crcbl::phys::CharacterConfig` sweeps, so the
figure on screen is the shape the physics moved. An authored rig would be a
second character system with no animation to drive it, and `apps/puppet` owns
that seam.

## bracket

### bracket's ladder still stretches, six times slower (2026-09-06)

**Not a defect and not fixed.** Moving to Glicko-2 cut the drift roughly
six-fold — spread 1263–1340 at 30 000 ticks against Elo's 2683–2756, over a true
skill range of 1000 — but it did not remove the bias, only its amplitude: by 100
000 ticks the spread is 1466–1547 and still climbing. Two routes were identified
and neither is scheduled. Real 10–15-game rating periods, which is what
Glickman's paper actually recommends and which would reach the same equilibrium
deviation by a route the paper endorses, at the cost of restructuring
`Sim::step` to buffer results and a demo whose ladder only moves at period
boundaries (`Report::delta_a` has no meaning at match time under that shape).
And matchmaking that deliberately spends a fraction of matches wide, measured on
the Elo build and recorded in `docs/notes/simulation.md`.

**`rating::START_VOLATILITY` is the one constant that is not Glickman's**, and
it is where anyone revisiting this should look first: 0.06/√12 rather than the
paper's 0.06, derived from its recommended period length and this sample's
one-game period. The derivation is the module's own and the measurement backs it
(deviation settles at 32.5 rather than 60.5). Setting it back to 0.06 is a
one-line change and reds
`sim::tests::the_ladder_keeps_its_scale_over_a_long_run`, which is how it was
verified. **`rating::TAU` is not pinned by any test either**: the paper's worked
example is printed to four figures and does not separate τ = 0.5 from 0.6 —
every `rating::` test passes at 0.6, measured 2026-09-06 — so the constant is a
choice the suite cannot see, and the long-run spread table is the only reading
that would.

**Coverage gap: the uncertainty is invisible to a visitor.** `Rating` now
carries a deviation and a volatility, and `apps/bracket/src/page.rs` still draws
only the rating bar and the true-skill mark. `is_provisional` has no caller
outside `rating.rs`'s tests. A whisker for ±2 RD on the ladder would make the
new state the demo's subject rather than its implementation; not built, not
asked for.

### bracket's transport milestone is blocked on a command path, not on UDP (2026-08-27)

**Partly built.** Milestone 1's model, milestone 4's driver and milestone 5's
web demo ship: the widening-tolerance queue, Glicko-2 ratings, the match stub, a
UI-only client, and `bracket sim [--seed N] [--players N] [--ticks N]` for the
headless soak. `web/demos/bracket/` is the page.

**The blocker is narrower than "there is no UDP".** `crcbl_net::udp` exists
(2026-09-30) and there is no LAN discovery, but the demo runs its `Sim`
**directly** rather than over any transport, and routing it through a loopback
as things stand would be worse than not doing it — it would put the matchmaker
behind a tick-shaped input channel and look like the claim while not being it.
Queueing, leaving the queue and reporting a result are **commands**:
`crcbl-server`'s receive loop decodes a `ClientToServer::Command` by its kind
byte — a console set or a scene edit (re-checked 2026-10-04), the one answered
by the host, the other by the caller serving a scene — and has no kind a
`GameModule` receives. So the missing piece is a way for a module to receive a
command and reply to it, and it is engine work. `docs/backlog.md` already
carries this under "bracket does not yet drive the transport (2026-08-24)"; it
is re-verified and still accurate.

**The multi-client half is absent for a second, independent reason:** `Server`
holds one transport and one session manager, so "many connections, low
bandwidth" has no implementation to demonstrate. The exit criterion the
milestone closes: a native client completes the full flow — queue, match,
result, ladder — against a server found by direct address or LAN discovery, and
the same flow runs in-process in the web build. A browser cannot show the
multi-client half either way, since both ends live in one wasm module.

**Rule 2 is owed here rather than exempted.** `apps/bracket` opens no `World`
and implements no `GameModule`. Unlike sparks, bracket should NOT get an
exemption written — its exit criteria assume the transport arrives — so the
backlog entry flagging "apps/bracket and apps/sparks carry none and claim no
exemption" resolves to: exemption written for sparks, impl owed for bracket.

### bracket's signed-result milestone is unstarted (2026-08-27)

**Not built.** Milestone 3 — identity, result signing, and the rejection paths
demonstrated to fail. `crcbl-net`'s `auth` module carries the per-session MAC
every post-handshake message takes, which is the ingredient; nothing signs a
_result_. The exit criterion "a forged or unsigned match result is rejected,
demonstrated by a test that fails when the check is removed" has nothing to
remove.

**What it blocks:** topic 27's tier 3, which `docs/plan/sample/11-breach.md`
explicitly handed to bracket when breach went LAN-only. If bracket does not
build it, nothing does.

### bracket's ladder is not persisted, and nothing reads service traffic on the netgraph (2026-09-25)

**Not built.** Bracket's deleted plan asked, in milestone 5, for the ladder to
persist through topic 14 and to survive a server restart "with no lost or
duplicated results"; `apps/bracket/src` touches no `crcbl::store` API (verified
2026-09-25 by grep). **What it would take:** a `SaveWriter` payload holding each
player's rating, deviation and volatility plus the result log's sequence number,
so a result replayed after a restart is refused rather than counted twice, and a
test that stops and reopens the server mid-run and fails when the sequence check
is removed. It belongs with the native server milestone above: the web demo has
no restart to survive.

**Separately, the exit criterion "the netgraph shows service traffic sensibly"**
— rule 4's network module on request/response traffic rather than tick traffic,
where a panel that reads as broken is a finding about the panel — cannot be
checked until the transport milestone carries traffic. The netgraph exists now
(`crcbl::lan::netgraph`), but it is fed by `crcbl::lan`'s host and client, which
bracket's service does not run on.

### bracket's client, parties and nightly soak are smaller than the plan's (2026-09-25)

**Not built, each verified 2026-09-25 against `apps/bracket/src` and
`.github/workflows/`:**

- **The client is a no-input demo, not the UI-only client the plan scoped** —
  sign in, queue, see the estimated wait, get matched, press a button to "play",
  see the rating change and the ladder position. The page draws the draw list's
  primitives (`apps/bracket/src/page.rs`); the plan wanted it built on
  `crcbl-ui`'s widgets as their second non-trivial consumer after hud. Sign-in
  needs the identity milestone.
- **No party formation.** The queue pairs single players; nothing in `queue.rs`
  groups them.
- **The population soak is unit tests, not a nightly job.** `sim.rs`'s tests
  (`a_population_finds_its_true_skills`,
  `the_ladder_keeps_its_scale_over_a_long_run`) run on every CI pass at 64
  players; no workflow runs "thousands of synthetic clients" on a schedule. What
  it would take: a scheduled job running `bracket sim` at a few thousand players
  and failing on the convergence tolerance recorded in `docs/notes/samples.md`
  (_bracket (16): measured_). Note that `a_population_finds_its_true_skills`
  asserts a mean error under 90 points, not the under-40 tolerance the plan
  recorded from five seeds; whether to tighten it is a call about flake margin.

### The two pointer axes: what is deliberate, and the arm nothing exercises (2026-08-28)

`HostedGame::cursor` answers `Option<CursorIcon>` and `Loop::reconcile_cursor`
passes it to `Shell::set_cursor` on a change, which is the second of the two
pointer axes — `PointerMode` is where the pointer may go, this is what is drawn
on it. The split follows GLFW's (`GLFW_CURSOR_HIDDEN` is separate from
`CAPTURED` and `DISABLED`) and Unity's (`CursorLockMode` plus `Cursor.visible`).
Both shapes and hiding are exercised end to end — `apps/viewer` answers `Grab`,
`Grabbing` and `Default`, `apps/breakout` answers `None` while the paddle is the
pointer, and the browser gate reads all four. `apps/breakout` also answers
`PointerMode::Confined` while it plays, which is the workspace's only use of
that mode. What is left:

- **Nobody has watched a confined pointer on a real compositor.**
  `apps/breakout` asks for it and the headless test asserts the mode reaches the
  window, but every backend's confine — X11's `GrabPointer` with `confine_to`,
  Wayland's pointer-constraints, `ClipCursor`, AppKit's — has still only been
  exercised by a shell unit test. Nothing in CI can watch it either: every GPU
  job is headless or a browser, and web declines the mode outright. So the claim
  that the pointer really stops at the window edge, and really comes back on
  focus loss, rests on reading each backend rather than on seeing it. Running
  `cargo run -p breakout` windowed under openbox is what would settle it, and it
  is a minute's work for whoever is at a desk.

- **`PointerMode::Confined` is unsupported on web, deliberately.**
  `WebShell::caps` omits `ShellCaps::POINTER_CONFINE` and the mode errors rather
  than silently doing nothing, which is right: no browser has a confine
  primitive. Pointer Lock is all-or-nothing and the Pointer Lock spec has no
  bounded variant; nothing on the standards track offers one. So the browser has
  three of the four states — free, locked and hidden — and confined is the one
  it cannot have. Do not re-propose emulating it by warping the pointer: the web
  backend has no warp either, and warp-based confinement fights every real
  movement.
- **Wayland records a cursor _shape_ and does not apply it.** Already stated in
  `WaylandShell::set_cursor`'s own docs: hiding works (a null surface is "no
  cursor" in core Wayland), naming a shape needs `cursor-shape-v1`, which is not
  vendored. Unchanged by this work and noted here because the new hook is what
  finally lets a game ask.

### A failing `until` in the browser gate reddens a second, unrelated check (2026-08-29)

Seen twice while sabotage-testing the cursor and pointer checks, and worth
knowing before someone reads a red gate run and chases the wrong failure. A
`check` whose evidence comes from `until` burns the full poll ceiling — 90s on
this machine — before it reports. The frame-sampling checks further down group C
then run against a demo that has moved on, and
`the canvas changes between frames while the simulation runs` failed with
`1 distinct frame(s) across 16 samples` on a build whose only defect was the one
the first check names.

So a two-failure run is not necessarily two defects. Read the slowest-check line
the driver prints: a check sitting at the poll ceiling is the cause, and the
frame-sampling one below it is the symptom. Not fixed — the fix would be for a
failed `until` to mark the run rather than let later timing-sensitive checks
believe their window is still valid, and that is a change to how `check` and
`until` compose rather than to any one check.

### breach's locked-Escape check missed once in six runs (2026-09-06)

The browser gate's group E now presses Escape on a page that holds the pointer
lock and asserts two things in order: the demo pauses, and
`document.pointerLockElement` is null, because the release is what paused it. On
the slice's first local run on breach the first held and the second did not —
`the canvas still holds the pointer, so the pause above came from somewhere this check cannot see`,
67/68 — and five reruns of breach and one of lantern under the same SwiftShader
adapter, at load 8 to 18, were all green. Not reproduced, so not explained: a
pause with the lock still held means either something re-took the lock between
the release and the read, or the pause came from a key the browser delivered
while locked, and the end state cannot say which. The gate now installs a
`pointerlockchange`/`keydown` log on the document before the click and prints it
on either failure (a green run reports `["change:unlocked"]`), and the null read
waits for the edge instead of reading once. If it misses again, the printed log
is the evidence this entry lacks. Not seen on CI's Pages job yet;
`web/tools/browser-e2e.mjs`, group E, is where to look.

### The atlas re-tiling's leftovers: resolution, and one option declined (2026-08-26)

The record behind this — the argument, the options and the measurements — is in
`docs/notes/rendering.md` under this heading.

**What was not verified locally**, stated as the gap it is. Everything under
`crates/crcbl/tests/`, `crates/crcbl-vk/tests/` and every app golden was run on
both radv and lavapipe and is green; beyond that:

- **The browser gate and the wasm demos were not run.** `mesh.wgsl` regenerated
  with the new constants and `FrameUniforms` grew to 1232 bytes, which is far
  inside WebGPU's default `maxUniformBufferBindingSize`, and both `cargo clippy`
  and `cargo doc` for `wasm32-unknown-unknown` pass — but nothing loaded a page.
  The gate was left alone because `web/run-browser-e2e.sh`,
  `web/run-probe-e2e.sh` and their drivers were being edited in the working tree
  at the time, so a run would have been reading somebody else's work in
  progress.
- **Metal and D3D12 were type-checked, not run.** `msl/mesh.metal`,
  `msl/mesh_cluster.metal` and the five `dxil/mesh*.dxil` containers regenerated
  from the pinned toolchain and `compile-shaders.sh --check` agrees, and
  cross-target `cargo clippy` is clean for `aarch64-apple-darwin` and
  `x86_64-pc-windows-msvc` — but no frame was drawn on either, so their goldens
  are CI's word.

### Two pointer types cannot take the browser's lock, and one is a decision (2026-08-26)

`takeLock` in `web/engine/shell.js` requires `pointerType === 'mouse'`, so
neither a finger nor a pen takes the lock.

**Touch is not a judgement call.** A locked page is one where Chromium reports
`clientX`/`clientY` as `0`, so `position` answers `-rect.left` for everything
after the grant; a finger has no cursor to pin either. Letting a touch
`pointerdown` take it is the defect described in the entry above.

**A pen is the decision.** A stylus reports absolute positions and has no
acceleration curve for `unadjustedMovement` to bypass, so a pen-driven mouselook
would be differencing absolute positions with extra steps — which is the thing
`ShellCaps::RAW_POINTER_MOTION` exists to stop. If someone wants a stylus to
turn a camera, that is a feature with its own design, not a missing `||`.

**The residual, unverified:** a hybrid device where a mouse holds the lock
legitimately and someone then touches the screen. The contact reaches
`__crcbl_web_touch` with the zeroed coordinate, exactly as in the defect above,
because the touch entry point deliberately does not apply the lock's position
suppression — a contact's coordinate is its whole content. Not reproduced: the
gate cannot be in that state now that only a mouse takes the lock. The candidate
fix, if it ever bites, is to release the lock when a touch contact arrives — the
poll re-arms on the next frame, so a later mouse click takes it back — rather
than to drop the contact or report it somewhere the finger is not.

### Shard's inventory panel on the four-device drag (2026-10-06)

**Built**: `apps/shard/src/panel.rs` takes a `DragInput`, so the pointer, the
pad, the keyboard and a finger all drag through `crcbl_ui::grid_drag`, and
`Game::drag` answers the grid's `InventoryError`. The decisions, each recorded
so it is not re-argued:

- **One grid, so no `GridDrag::link` and no quick action.** The floor is not a
  container: a stack lying there is taken by walking to it and pressing `F`
  (`Controls::pickup`, applied inside a tick). A "take" or "send" quick action
  needs a second container to move to, and inventing one for the panel would be
  a second copy of the floor.
- **No move onto `crcbl_inventory::Inventory`.** It would remove no duplicated
  validation: the panel's preview asks `Grid::can_move_within` (as breach's
  does) and `Game::drag` asks `Grid::move_within`, which runs the same check, so
  there is one rule already. What it would add is an owner, a reach closure and
  a `ContainerId` for a single grid with no second container, plus a way out to
  the bare `Grid` that `crate::save`'s payload and `Stage::take_loot` are
  written against. The save format is untouched, so no payload bump;
  `save::tests` (round trip, the v2 container fixture) pass unedited. Revisit
  when shard gets a second container — a stash or a corpse to loot from — which
  is when a `Command::Move` between two would earn it.
- **The panel's own `ActionMap`** (`app::panel_actions`), breach's pattern: the
  `ui` context pushed while the panel is open, ticked once a frame in `draw`, a
  press to whichever map has the keyboard and a release to both — so `Space`
  picking a stack up is not a swing and `W` is not a step.
- **`Backspace` is added to `ui_back`** in that map (`app::PANEL_BACK_KEY`),
  because `Escape` is the loop's pause key and never reaches `key_event`. Breach
  takes the same rebind (its own `app::PANEL_BACK_KEY`).
- **Touch is wired, and the pointer echo is told apart by fingers down.**
  `Shard::touch_event` counts the contacts that are down and queues them for the
  panel, which offers them to `GridDrag::touch` in `draw` (where the extent
  turns them into pixels). A primary-button press that arrives while a finger is
  down is that finger's echo: it, every pointer update after it and its release
  are dropped (`Shard::pointer_is_a_finger`). That rests on the loop dispatching
  a batch's contacts before its pointer, which it does, and on a backend sending
  the echo in the same batch as the contact or later, which
  `web/engine/shell.js` does (one DOM `pointerdown` forwards the contact and
  then the button).
- **A refused drop says why under the summary** (`PanelState::note`, a third row
  the panel always reserves), from the panel's own check or from `Game::drag`'s
  `Err`.

**Gaps, stated plainly:**

- **No real finger has driven it**, and the echo rule was read, not watched, on
  every backend: native touch backends (Win32's `WM_POINTER`, Wayland, AppKit)
  were not checked for whether the echo can arrive in a batch before its
  contact. A hybrid device's mouse press made while a finger is down is read as
  that finger's echo and dropped.
- **A drop whose origin would land off the top or left edge is refused
  silently**: drawn refusing and moving nothing, but with no reason under the
  summary, because the kit reports no target there and `OutOfBounds` cannot name
  a negative cell.
- **A refused drop is not tested at the app level**: the published seed's first
  drop is a `1×1`, and a grid holding one `1×1` takes it anywhere. The panel's
  tests cover the refusal and its reason; `game::tests` covers `Game::drag`'s
  `Err`.
- **The pad's app-level test calls `Shard::gamepad_event` directly** through
  `Loop::game_mut`; the loop's polling of a pad source is not exercised.

### `apps/shard` covers all six verbs of milestone 1 (2026-09-07)

`docs/plan/sample/15-shard.md`'s milestone 1 loop is explore, fight, loot,
level, save, resume. All six are built — **loot** landed 2026-09-07 on
`crcbl-inventory`, **level** and rarity the same day. What is left, so the next
slice does not re-derive it:

- **Nothing to spend a level on.** A level deepens the health pool
  (`level::health_max`) and does nothing else: no skill, no stat point, no
  equipment. The kit has no equipment slot either — `loot::carried` is
  deliberately unfiltered, and a filter is what `docs/plan/34-inventory.md`
  makes a slot out of.
- **A tier is not an affix.** `loot::Rarity` scales the experience a find
  teaches, because no verb in shard _uses_ an item. An affix on an item's own
  effect needs a use verb before it needs an affix system.
- **Sector streaming.** The zone is one fixed `zone::LAYOUT`. The plan wants
  modular pieces "assembled per seed", and the pieces are the part slice 1 built
  — a seeded assembler over them, and the border locking topic 25's cluster DAG
  relies on, are what is missing.

### What `apps/shard`'s save slice left out, and why (2026-08-26)

`apps/shard/src/save.rs` writes the character through `crcbl-store`'s existing
`SaveWriter`/`SaveReader` container — one sector at `SectorId::ZERO`, holding a
position, a health, a down count and a health per foe. What was considered and
left out:

- **The inventory field arrived, at payload version 2 (2026-09-07).** It was
  deliberately unreserved while "who forces the grid-inventory kit" was open;
  the answer was shard, and adding it cost a version bump and a `decode` arm,
  exactly as predicted. The payload is now a fixed head plus a bounded
  variable-length block of placements — the count is refused before anything is
  computed from it — and what is on the _floor_ is not written at all: it is
  derived from which foes are down and which stacks the grid holds, because two
  copies of one fact is what a save that duplicates an item looks like.
- **No engine change on this sample's behalf.** In particular `crcbl-store`'s
  `record::Backing::platform` was **not** extended: it answers with the _config_
  directory, which is where a high score belongs, and it hands out a path rather
  than the `StorageSource` a `SaveWriter` writes through. The data-directory
  twin of that rule was `save::Vault`'s, and moved into `crcbl-store` as
  `save::SaveBacking` when `apps/towers` became its second consumer
  (2026-10-03); `Vault` is a wrapper over it.
- **No payload migration.** `crcbl-store` migrates the container on open since
  2026-10-05, and a container-version-2 save resumes
  (`a_character_saved_by_the_version_2_container_still_resumes`). The payload's
  bumps to 2 and then 3 orphaned every save written before them: they read as no
  save, with a logged reason, and the zone opens fresh. Acceptable for a sample
  with no players; payload migration is shard's own (_The save container's
  migration chain_ records why there is no shared seam).
- **Decided 2026-10-03, for the long term: a close saves the character.**
  `Shard::save_on_close`, through `crcbl::engine::HostedGame::exiting`, on the
  reasons towers acts on: a window closed or gone, a page's `pagehide`, or the
  debug console's `quit`. Saveable is the autosave's own rule,
  `Shard::saveable`: any tick's state — every tick ends with a live character a
  save can hold, a down being put back at the spawn inside the tick that caused
  it, so there is nothing mid-something to refuse — and nothing before the
  session's first tick, whose stage is still the save it opened from or a fresh
  zone opened over a save this build refused (writing it would destroy that file
  for nothing played). Nothing on a frame budget's stop or a failed frame's, as
  towers. Not skipped when nothing changed since the last write, because the
  autosave does not skip that either: it writes every period whether or not
  anything moved. A failed write is logged by `Vault::store` and the close goes
  on. **The close's write counts in `saves`**, the accepted-write counter: it is
  a write the vault accepted like any other, and the summary — taken after
  `exiting` — would otherwise report one fewer than is on the disk; the
  heartbeat and the panel never show it, since neither runs after the close.
  Tests: `app::save_tests`, each shown red by a mutation of its rule.
- **The browser gate's cleared-store control stops the demo first.** With a save
  on close, the navigation that control reloads with is itself a close, and its
  `pagehide` would write the paused character back after the wipe — so
  `web/tools/browser-e2e.mjs` now presses the page's stop button (taking the
  close's save then), waits for the queue to drain, and only then wipes. The
  edit was not run: no browser ran in that change (see _Not verified in
  `apps/shard`_).
- **The clock is not restored.** `SaveHeader::playtime_secs` accumulates across
  sessions and is read back, but `Stage::ticks` and `Stage::elapsed` start again
  at zero. That is what keeps the torches opening at the start of their flicker
  and the `[HUD]` heartbeat opening at `tick: 15` — which several browser checks
  read — and it means the demo cannot say "you have played for X" from the
  heartbeat, only from the debug panel's `playtime` row.
- **No save key or button.** `apps/shard/src/menu.rs`'s pause panel has no SAVE
  row and there is no key bound to one. The autosave, the close and the debug
  console's `save` all go through the one save path (`Shard::save`, _One save
  path: `crcbl::save`_), so a row or a key is a `SaveRequest` with
  `SaveTrigger::Input` away; none was added because the one-second autosave
  leaves a manual save little to do.

### shard's wasm heap: the ceiling's own figure is stale (2026-09-16)

`web/demos/shard/main.js` prints `[MEM] wasm heap:` lines and
`web/tools/browser-e2e.mjs`'s `wasmHeap` row holds the last against
`WASM_HEAP_CEILING` (32 MiB). Readings now agree across adapters to the byte:
18.4 MiB at `8892e1a`, 41.0 MiB after `a017a0c` (the regression the GPU-zeroed
atlas pages fixed) and 18.6 MiB after the fix, on this machine's hardware
adapter, local SwiftShader and CI's SwiftShader alike.

- **The heap grew from 10.9 MiB (2026-09-07) to 18.6 MiB and the growth is not
  attributed.** Part of it is the forward renderer's start-up frame, which
  leaves 4 173 166 bytes on the command stream in a 7 536 640-byte buffer the
  stream never releases. Attributing and cutting it is performance work. The
  ceiling stays at 32 MiB (decided 2026-09-25), and `WASM_HEAP_CEILING` and the
  shard plan now argue from 18.6 MiB.
- **`ImageAtlas` keeps a 4 MiB CPU page and `GlyphAtlas` 1 MiB per open page for
  the renderer's life**, pixels the GPU already holds. `ImageAtlas::pixels`
  exists so `region()` can stage one union dirty rectangle. It does not move
  shard's peak today (the page fits in freed space); dropping it means queuing
  uploads per registration, which changes `ui_pass`'s `stage_images` and
  `mark_dirty` and the `image.rs` tests.
- **Not verified: the threaded build** (`web/build.sh --threads`), whose
  `memory.buffer` is a `SharedArrayBuffer`; `byteLength` is defined on both.
- **`crcbl_render::upload_cleared_texture` is verified on D3D12 and Metal**
  through the sprite atlas page it creates: `render_e2e`'s
  `the_sprite_scene_draws_through_the_sprite_renderer_and_matches_its_golden`
  passed on WARP, on Metal (macos-15) and on lavapipe in run 41819907077, and on
  the RX 7900 XTX's D3D12 driver locally, on 2026-11-04.

### shard's goldens are drawn with anisotropic filtering off (2026-09-07)

**Deliberate, measured, and a real gap in what the goldens cover.**
`apps/shard/tests/golden.rs`'s `BASE` withholds `Features::SAMPLER_ANISOTROPY`
from the device it opens, because radv and llvmpipe filter this zone's
grazing-angle tiled floor differently enough to put **5.77%** of a frame outside
`Tolerance::RASTERISER`'s per-channel delta against a 1% budget; without the
flag it is 0.25%. Isolated rather than guessed: with the antialiasing pass off
the figure is 5.7739% (unchanged to four decimals), with occlusion and
reflections off 5.77%, with every effect but the shadows off 5.79%. Both drivers
do implement anisotropy — withholding it moves radv's own frame by 19.8% of its
pixels and llvmpipe's by 21.8% — they implement it differently, which Vulkan
permits.

**What it costs:** the anisotropic path the sample actually ships with is not in
any committed reference, so a regression confined to it would not be caught
here.

**What would return it:** either a golden blessed per driver, or a suite-local
tolerance an order of magnitude looser than the tree's — which would widen the
gate against every regression to absorb one — or a `min_lod`/mip-bias control on
the page sampler that made the two implementations agree. None is scheduled.

### shard's goldens cover the geometry axis only (2026-09-07)

`apps/shard/tests/golden.rs` forces all three `GeometryPath` values but leaves
`BindingModel` at whatever the adapter selects, which on radv and on llvmpipe is
`Bindless`. A browser's frame is `ArrayPages`, and no committed reference is
drawn through it. The subtraction that would do it is one more flag —
`DESCRIPTOR_INDEXING`, which is inside `Features::GPU_DRIVEN` — and the reason
it is not there is scope: the exit criterion names the geometry axis.

### `apps/shard`'s browser-gate thresholds are measured on one rasteriser (2026-08-26)

`TORCH_FLICKER_LUMA`, `TORCH_STILL_LUMA`, `TORCH_DARKER_RATIO` and `TORCH_INSET`
in `web/tools/browser-e2e.mjs` are all set from readings taken on this machine's
SwiftShader adapter, and their doc comments carry the numbers. They were **not**
measured on a hardware adapter, on lavapipe, or on CI's runner — `auto` resolves
to SwiftShader on this machine, so no hardware run of shard's gate exists. The
pair that matters is wide: the lit windows swung 0.12 to 0.80 of a byte and
every doused window swung exactly zero, so a rasteriser that shades a little
differently has room. A rasteriser with temporal noise would fail the
`frames === 1` half of the doused check, and that is the one to look at first if
this ever goes red somewhere else.

### Not verified in `apps/shard` (2026-08-26)

Stated as gaps rather than explained away:

- **The debug panel and the pause menu were not driven in a browser.** The
  headless tests in `app.rs` cover both; nothing presses F3 or Escape on the
  page beyond the generic group E pause checks every demo gets.
- **`Q`/`E` were not driven in a browser either.** `camera.rs` and `app.rs` test
  the swing natively; the browser gate presses only `W` and `L`.
- **The `geometry` and `binding` selectors were not separately red-checked.**
  Reporting `LightingPath::RayTraced` from `gpu::Paths::of` was sabotaged and
  the gate went red on it; the other two are read off the same `DeviceCaps` in
  the same function and were taken as covered by that.
- **No hardware-adapter run of the browser gate exists**, per the entry above.
- **The touch controls are the generic ones.** shard has no `touch` row in
  `EXPECTATIONS`, so group F makes only the page-level claims for it: a finger
  cannot walk this character, and cannot swing at anything either.
- **Only the husk is fought in a browser.** The gate's fight block walks the
  character at the doorway post and never reaches the adept or the warden, so
  the stand-off band and the slam's wind-up are covered by `foe.rs`'s own tests
  and by nothing that runs against a real window. Walking that far would cost
  the gate several more seconds of simulated time — see the runtime entry below.
- **The character can be put down, and nothing has watched it happen.**
  `game::run_tick` returns them to the spawn at zero health and bumps `downs`;
  `a_foe_that_reaches_the_character_costs_them_health` accepts either a health
  dip or a down, and in practice sees the dip. Nothing asserts the return
  itself, natively or in a browser.
- **A foe is stopped by another foe and by the character, and the character is
  stopped by a foe.** All three follow from the bodies being in the same
  `PhysicsWorld` and none is asserted. The asymmetry is deliberate and recorded
  under breach's "player has no body" entry.
- **The native save path is not driven end to end by a test.**
  `save::Vault::open` answers `Vault::None` for a headless run, which is what
  keeps CI out of a real data directory — and it is also why no test can drive
  the loop's autosave against a real one: a windowed run is the only
  configuration with a vault, and the tests are all headless. What _is_ covered
  natively is every piece either side of that seam:
  `a_character_written_to_a_directory_is_there_on_the_next_open` writes and
  reads a real directory through the real container (including a tampered file
  being refused by the checksum),
  `a_resumed_session_opens_where_the_last_one_stopped_and_a_fresh_one_does_not`
  covers `Stage::restore`/`Stage::snapshot`, and
  `a_headless_run_neither_resumes_nor_writes_a_save` pins the headless rule.
  Since 2026-10-03 the save on close is driven through the running loop into a
  real directory: `app::save_tests` hands a headless run a scratch `Vault::at`
  after start-up and closes it, and the autosave's cadence is driven the same
  way: `the_autosave_writes_once_a_period_and_never_before_the_first` walks a
  headless run through several periods on its manual clock and holds the
  accepted-write counter to the periods played after every frame, each write to
  its period's last tick and each file to the stage on that tick (shown red by
  halving the `save_ticks` the loop runs on and by firing a tick early). What
  stays browser-only is the cadence against a real store — OPFS's queued writes
  — and on a real frame rate. **Behaviour that is not a bug:**
  `Shard::autosave`'s `saveable` guard cannot fire, since it runs only after
  `Game::tick` has raised the counter; removing it turns nothing red, and it is
  kept because it states the rule the close shares. **A `--save-dir` flag would
  close the windowed half** and is what topic 14 already asks for under "server
  deployments: configurable data dir"; it was left out as scope.
- **The save on a page's close was not run in a browser.** It rests on
  `demo.js`'s `pagehide` running the teardown, and so `exiting`, before its
  storage drain, as towers' does; nothing drove it, and the gate's cleared-store
  control was changed to stop the demo with its button before the wipe without
  that edit being run either. The first reload's check still compares the
  resumed character with the beat that reported a write, though the file it
  resumes from is now the close's — later, by the length of the navigation —
  which only an idle character keeps inside the tolerance, as the autosaves
  after that beat already required. The save on close from a real window was not
  run either; every close test is the headless shell's.
- **Only OPFS was exercised in a browser, and only where OPFS exists.** The
  persistence plan named IndexedDB as the fallback and
  `crates/crcbl-store/src/web/mod.rs` records that no shim implements one. A
  browser without OPFS — or a page on `file://` — gets `Vault::None` and a
  warning, and nothing tests that path.
- **A quota refusal was not exercised.** `OpfsStorage::write` answers
  `LimitExceeded` when its queue is full, and `Vault::store` logs it and returns
  `false` so `saves` does not rise. Nothing has ever made that happen.

### DECIDED — who forces the grid-inventory kit (2026-08-26)

The record behind this — the argument, the options and the measurements — is in
`docs/notes/simulation.md` under this heading.

**DECIDED 2026-09-06 —** option 1: the kit is built from shard as
`crcbl-inventory`, data-driven — grid dimensions, item shapes as bitmasks,
stacking and rotation, the Diablo and Tarkov grid — with breach adopting it
later. A kit grown from its first consumer and then validated by a second is the
shape every engine's UI kit arrives in. It schedules the crate and shard's use
of it, and makes breach's adoption the check on whether it is a kit at all.

**Outcome, 2026-09-07:** built and consumed. `crates/crcbl-inventory` landed
first, then `apps/shard`'s loot loop on top of it with no engine change, which
is milestone 1's exit criterion for the kit. The check that remains is the one
this decision named: breach's adoption is what says it is a kit rather than
shard's inventory wearing a kit's name.

Related and unchanged: none of milestone 1's three recorded figures exist yet —
no golden frames per `GeometryPath`, no browser frame budget, no peak wasm
memory figure — and those are exit criteria, not extras.

### Every simulation-heavy demo's browser gate is near the CI step cap (2026-08-26)

`Pages` run 32953192638 on `4553f9e`, job "build the demo site" — the browser
gate for each demo, measured from the step timings:

```
613s  breach     ← over the 600s cap; killed mid-run
468s  puppet
456s  lantern
436s  quarry
197s  sparks
134s  viewer
 43s  breakout … 21s hud   (the 2D demos)
```

**breach's step does not fail.** Its log reports 46 checks, every one green,
including all seven practice checks, and then dies at the cap. So the step
timeout was raised to 20 minutes rather than the demo being changed — but
puppet, lantern and quarry sit at three quarters of the same ceiling, so this is
a property of the job and not of breach.

**What is measured.** The runner has no GPU and drives the browser on a software
rasteriser at roughly half a frame a second. Under it the simulation advances at
a fraction of real time, so every check that waits on _simulated_ progress — a
walk of so many metres, a plate cycle, a patrol leg — waits in a wall-clock
multiple of it. On this machine, pinned to four cores to imitate a runner, the
breach gate takes 210s against 69s unpinned, and the simulation runs about 6
ticks a second against a nominal 60.

**What is NOT the cause, checked and ruled out.** `FrameClock`'s catch-up cap
(`DEFAULT_MAX_CATCH_UP_TICKS`, 8) is not binding: at CI's frame rate the clock
queues roughly four ticks a frame, under the cap, and `crcbl::engine::run_ticks`
drains without a cap of its own. Exposing the cap through `LoopConfig` and
raising it for breach was written, measured and **reverted** — it moved the tick
rate not at all (330 ticks in 55.3s, before and after). Do not re-propose it
without new evidence.

**What is still unexplained**, and is the thread to pull next: at ~2 frames a
second a frame's real delta should queue ~30 ticks, and only ~3 run. Either the
delta reaching `FrameClock::update` is far smaller than the wall-clock gap
between frames, or the browser loop is not driving it from real time. Instrument
`FrameClock`'s delta and `dropped_ticks` in a wasm build before theorising
further — everything above this paragraph is measured, and this paragraph is
not.

**Two consequences worth holding.** The job's steps now sum to about 42 minutes
against a 60-minute job cap, so the matrix split already recorded elsewhere in
this file stops being a tidiness item. And a browser gate verified only on this
machine's `auto` adapter says little about CI: `auto` resolves to real hardware
here, and the demo gate there has none.

**`shard` has since grown its fight block, and it is the entry above that says
what that costs.** Measured on this machine, `auto` adapter, same build: 82 s
before, 91–94 s after, 47 checks to 51. The whole of the increase is the two new
waits that are bounded by _simulated_ time — "a foe engages the character" at
~4.8 s and "a foe's ability costs them health" at ~5.2 s, both from the
harness's own "slowest 5" line — so both scale with the runner's slowdown rather
than with its wall clock, which is exactly the multiplier this entry is about.
**shard's step carries no timeout of its own — corrected 2026-09-02.** This
entry said it had twenty minutes. The twenty-minute steps in `pages.yml` belong
to `probe-macos`, and that job is **disabled**: `if: false`, and it reports
`skipped` on every run. The live `demos` matrix runs
`Render ${{ matrix.demo }} in a real browser` with no step-level bound at all,
so the only cap on shard is the job's `timeout-minutes: 90`.

That matters in the direction this entry cares about, and it is worse than it
read. Observed on the Pages run for `f9982ae`: every other demo finished, and
shard's render step was still going **38 minutes** in — nearly twice the budget
this entry believed it had, with an hour still to burn before anything stops it.
A job the cap kills is `cancelled`, not failed, which is the mode `pages.yml`'s
own header says has already silently held the site back three times. No CI
figure for shard exists at either size, so how much of the ninety minutes it
actually needs is still unknown.

**And then its save block, which costs more than either.** Same machine, same
adapter: 90 s and 51 checks before, 111 s and 54 checks after. None of the three
new checks reaches the "slowest 5" line, so each is under ~5 s; the cost is two
page reloads (a navigation, a boot to `STATUS_RUNNING` and a first heartbeat
each) plus one autosave period of _simulated_ time spent waiting for a write
that postdates the fight. **The reloads are wall-clock and the wait is not**, so
on a runner at 27× the wait alone is half a minute — the reason
`save::SAVE_PERIOD_S` is one second rather than the thirty a real game would
use. Two figures from the same session are worth keeping: a missing focus click
before the pause left the status wait to spend its whole 90-second timeout and
took the run to 197 s, and this machine's own measured slowdown moved between
4.1× and 5.0× across three runs of the same build, so a 20 % difference in these
numbers is noise rather than a regression.

### `apps/breach` has milestone 0's two maps, and the rest is not built

`docs/plan/sample/11-breach.md`'s milestone 0 is "firing range **+ bot practice
map**, single player, rasterised lighting and both geometry fallbacks, shipped
on the Pages site". Both maps are built and both are browser-gated. What is
deliberately absent, in the order that doc puts it:

- **Golden frames per `GeometryPath`.** That milestone's exit criteria ask for
  one per path plus "a recorded browser budget for first-person content".
  `apps/lantern/tests/golden.rs` is the shape; breach has no golden test and no
  recorded budget, on either map. The range's frame is deterministic enough for
  one — the warm-up is a pure function of the tick and the travelling plate is a
  pure function of the simulated time — and so is the practice map's, whose bots
  are a pure function of the tick as long as nobody presses anything. So this is
  work rather than a question, and the practice map wants a **second** golden
  set: it is the only breach frame with a character-shaped mesh in it.
- **Rule 12's forcing flag.** `apps/breach/src/gpu.rs`'s `Paths` reports which
  selectors the device chose, on the panel, the `[HUD]` line and the summary.
  Rule 12 also asks that "every sample accepts a flag forcing a lesser path".
  `apps/quarry`'s `Forced` is the shape to copy — it withholds the features that
  would select anything better — and `apps/breach/src/args.rs` says where the
  flag would go. Without it, the only device that exercises the fallbacks is a
  browser, which does exercise them on every Pages run.
- **First-person rendering (topic 29) beyond a camera.** No viewmodel pass, no
  ADS, no PiP optic. The player is invisible, which is what a first-person slice
  with no viewmodel honestly is; there is no rig and no `crcbl-anim` in the
  sample. The bots are greybox capsules — `crcbl::greybox::capsule` at the
  controller's own dimensions — rather than rigged characters, for the same
  reason: `apps/puppet` owns the rig, and a borrowed one here would be a second
  character system to keep working.
- **The weapon kit (topic 38), ballistics (28) and armour.** One hitscan pistol,
  no penetration, no drop, no recoil pattern, no reload or malfunction states,
  no armour and no limb model. `game::trace` is a single `cast_ray` and stops at
  the first hit; a penetration chain would be the same call in a loop with the
  material at each hit deciding what is left of the round.
- **Rule 11's `.crpix` art.** `apps/breach/src/lib.rs` claims the exemption for
  milestone 0 and says why: the doc asks for pixel art for the grid inventory,
  the buy menu, the killfeed and the scoreboard, and milestone 0 has none of
  those. The exemption has expired: the grid inventory arrived on 2026-09-07 and
  is drawn with letters on colours; `lib.rs` now says so.
- **Sound.** Rule 8 asks for spatial audio through `crcbl-audio`, and a firing
  range is the easiest possible cue grammar — a shot, a hit on steel, a plate
  falling. Neither map plays anything at all. This is the cheapest of the
  entries here and the most visible omission — and the practice map makes it
  worse rather than better, because a bot shooting at you from behind is the one
  cue a player genuinely cannot get from the picture.

### `apps/breach`'s player has no body, so the bots walk through them

`apps/breach/src/game.rs` never adds a collider for the player. That is what
lets the pistol cast from inside where a body would be — a ray leaving the eye
would otherwise hit the player's own capsule 30 cm out — and it is why
`bots::has_line_of_sight` casts from the **player's** end of the segment rather
than the bot's, which that module's docs argue.

The visible cost is on the practice map: a bot on its route walks straight
through the player rather than being stopped by them. Nothing else in the sample
notices.

What would close it is a ray cast that can exclude one collider.
`PhysicsWorld::sweep_sphere_excluding` and `sweep_capsule_excluding` exist for
exactly this reason on the sweep side; `cast_ray` has no such form, and adding
one is an engine change rather than a sample change. With it, the player would
carry a capsule like the bots do, the pistol would exclude it, and each bot
could cast its own sighting ray from its own eye.

**There are now two callers that would use it.** `apps/shard/src/game.rs` makes
the same choice for the same reason — its foes' sighting rays and the
character's own cleave both leave the character's capsule centre, and a collider
there would be the first thing either of them hit. So the "driven by a caller
that needs it for more than one demo" condition this entry set is met; what is
left is deciding whether a `cast_ray_excluding` (or a `RayFilter`) is the shape
`crcbl-phys` wants. Note the two samples differ in one visible way: shard's foes
_are_ solid, so the character is stopped by a foe while a foe walks through the
character — an asymmetry breach does not have, because its bots and its player
never collide either way.

### A game cannot ask whether the lock it requested was granted

`HostedGame` gives a game no way to ask. `PointerUpdate` discriminates for
_motion_ — a locked frame carries a motion and no `at` — but a press-only frame
carries neither either way, so the same test does not work for the button. What
would close it is either a `HostedGame` hook reporting the mode actually in
force, or the game tracking "the last motion arrived with no `at`" itself, which
is state that goes stale the moment the pointer stops moving.

`apps/breach` works around it, and the workaround is the second option above:
`Breach::captured` is set from the only frame that can say — a motion carrying
no `at` is a shape a held lock produces and nothing else — and both halves of
the mouse are gated on it in `Breach::pointer_event`. Reading `at.is_none()` on
a press alone was the earlier version and was wrong: a click from a mouse
sitting still reports no position either, so it fired a shot on a visible
cursor. The question got more pressing rather than less when the web backend
started granting the lock, because the browser is where a request waits on a
gesture and the gap between asking and being granted is several frames long.

Worth revisiting when milestone 1 brings ADS, because that binding has the same
question.

### No native windowed run drives `apps/breach`'s mouse look

A browser does: the `range` block in `web/tools/browser-e2e.mjs` releases the
lock, sweeps the mouse with the cursor visible and requires the view to hold
still, clicks to take the lock back, and requires the same sweep to swing the
yaw and a click to raise `shots`. Nothing equivalent exists against a **native**
window. `tools/run-samples-windowed.sh` opens one but sends no input, so on X11
and Wayland the mouse path — `Breach::pointer_event`, `Eye::look` and the
`Breach::captured` condition it is bound under — is covered by
`apps/breach/src/camera.rs`'s unit tests and by nothing that drives a real
shell.

`crates/crcbl-shell` has X11 and Wayland e2e harnesses that synthesise input; a
windowed breach run driven through one of those, asserting the yaw moved, is the
gap. Not attempted.

### The particle simulation runs on the CPU, and the plan wants it in compute

`docs/plan/20-particles.md`'s design is spawn and update in a compute pass, an
alive count feeding indirect draw arguments, and no CPU involvement after the
spawn command. `crcbl-vfx` is the **staging** of that: the same pool layout, the
same parameters and the same randomness, stepped in `system::update` and
`system::emit` on the host.

What was arranged so the move is a replacement rather than a redesign:

- `ParticlePool` is a structure of arrays, one `Vec` per attribute, allocated
  once and never grown — the shape an SSBO wants, so the buffers upload as they
  stand.
- `RangeAllocator` gives each effect a **contiguous** range, so a workgroup can
  cover `[start, start + len)` and needs no per-particle owner lookup.
- Randomness is `hash::pcg3d`, integer arithmetic a shader evaluates inline. A
  stream could not have been ported at all, which is the argument in that module
  for not using `crcbl-rand`'s `Rng`.

What still has to be decided when the pass is written: whether retirement stays
a swap-with-the-last compaction (`ParticlePool::move_slot`) or becomes the
plan's freelist compaction with a prefix scan, and where the `Curve`/`Gradient`
stops become the plan's 1D LUT textures. Neither is prototyped.

### There is no per-instance colour, so particle colour is quantised

`crcbl_shaders::mesh::GpuInstance` carries a transform, a mesh id, a material
row, a sector, flags and a base vertex, and the mesh shader's albedo is the
per-**vertex** colour times the per-**material** one. There is nowhere on the
instance path to put a per-particle colour.

So `apps/sparks` bakes each effect's `Gradient` into `effects::PALETTE_STEPS`
material rows and draws each particle through `effects::nearest_row` — the row
nearest the colour the simulation produced. It reads acceptably because the size
curve does the fading, but a gradient with fine detail would band.

**Not fixed, deliberately.** `docs/plan/sample/10-sparks.md`'s hard cap is that
the gallery exercises what topic 20 ships rather than requesting engine features
behind it. Fixing it means widening the instance record: the stride is 160 bytes
and 16-byte aligned, so a colour word takes it to 164 and then to 176 for
alignment, and that is a change to the shader contract in `mesh.slang` and
`mesh_cluster.slang`, to `INSTANCE_STRIDE` and its assertions, and to every
golden frame. **The billboard pass is probably where this is really answered** —
a billboard's vertices are generated per particle, so the colour can be a vertex
attribute and the instance record never has to grow. Decide when that pass is
written, not before.

Related and smaller: the forward pass draws these instances **opaque**, so a
gradient's alpha channel changes nothing. Every effect in `apps/sparks` fades by
shrinking instead. The alpha is still authored, because a billboard pass will
read it.

### The effect asset format and the workbench are not started

`docs/plan/20-particles.md` describes RON effect assets with hot reload, and
`docs/plan/sample/10-sparks.md` a workbench page with a param inspector, curve
and gradient widgets, spawn-on-click and freeze/step controls. None of it
exists. An effect is a value in `apps/sparks/src/effects.rs`, and the sample's
page is a gallery that runs itself.

Deliberate for this slice: a schema is worth writing once the parameter set has
stopped moving, and the parameter set is what the first consumer is for. What it
would take now: `serde::Deserialize` on `EffectDesc`, `Shape`, `Spawn`,
`Modifiers` and `Ramp` (all plain data, so this is derives plus a RON reader
through `crcbl_assets::AssetSource`), then the reload path, then the widgets —
`crcbl-ui` has no curve editor or gradient bar yet, and topic 20's tooling
section says this sample is what would add them to the demand-driven list.

### The pool allocator fragments, and nothing compacts it

`RangeAllocator` is first-fit with a coalescing free list, and an effect's range
is fixed for its whole life. A workload of many differently-sized short-lived
effects will therefore reach a state where the pool has room but not in one
piece, and `alloc_clamped` will hand out a range smaller than the effect asked
for. `PoolStats::free_spans` is the reading that shows it.

`apps/sparks` does not reach that state — it holds at most three effects — so
the behaviour is **untested beyond the property tests** in
`crates/crcbl-vfx/tests/pool.rs`, which check the free list stays sound under
churn rather than that occupancy stays high. `docs/plan/20-particles.md`'s
answer is freelist compaction in compute, so this is the same entry as the first
one above and is not worth solving on the CPU first.

### `apps/sparks` covers one milestone of five

Shipped: milestone 1 — a gallery with the effects the first slice can draw, and
the budget readout. Not shipped, in the plan's own order: every other render
mode (billboards, velocity stretch, flipbooks, soft particles, ribbons, additive
versus alpha-sorted, HDR emissive into bloom), the workbench page, the editor's
inspector, and the towers/horde/orbit retrofit.

Two of the plan's stock effects are on the page (impact sparks, smoke puff) out
of nine. The rest — fire and embers, muzzle flash, rain, snow, magic swirl,
explosion with debris, rocket trail — are values in the same shape as the two
that exist, and several of them need render modes that do not.

Also absent: the `crcbl vfx render` and `crcbl vfx lint` CLI subcommands
`docs/plan/20-particles.md`'s tooling section names, and therefore the
golden-frame-per-effect regression surface its exit criteria ask for. The
determinism those would rest on is tested; the frames are not.

### Not verified in `apps/sparks`

Stated as gaps rather than reasoned away:

- **Never run in a browser on a real GPU.** `web/run-browser-e2e.sh` was run
  locally on the default `auto` adapter and Chromium chose SwiftShader; 46/46
  passed. A hardware adapter in a browser is CI's, and has not run for this
  demo. `tools/run-samples-windowed.sh` _has_ run it windowed on real hardware
  with Vulkan validation on, and that was silent.
- **Never run on Metal or D3D12 at all.** `cargo check` type-checks the two
  backends; nothing has drawn this sample's scene on either.
- **The instance upload cost is an argument, not a measurement.** The claim that
  a block's worth of `set_instance` calls coalesces into one buffer write comes
  from reading `crcbl-render`'s `instance_pool` dirty-range handling, not from a
  capture. Nothing profiles this demo.
- **Particle counts are small.** The pool is 2048 and the page holds a few
  hundred live at a time. `docs/plan/sample/10-sparks.md`'s exit criterion is 1k
  concurrent effect _instances_ at 60 fps, which is a different order and has
  not been attempted.

### The capsule character controller is camera-agnostic

`crcbl_phys::CharacterController` (`crates/crcbl-phys/src/character.rs`) exists,
with the swept-capsule query (`PhysicsWorld::sweep_capsule` /
`sweep_capsule_excluding`) and the penetration query
(`PhysicsWorld::capsule_penetrations_into`) under it. It does ground detection,
a slope limit, step offset up and down, Quake-style collect-and-slide over a
plane set, and depenetration.

**The constraint, from the user on 2026-08-25, and how it is met.** Nothing in
the controller knows which camera is watching, so first-person and third-person
are two presentations over one controller rather than two controllers.

- `move_and_slide` takes a **world-space displacement**. Turning a stick vector
  into a world direction is the caller's job, because that is the only step that
  differs between a first-person rig and a third-person one.
- **There is no orientation on the type at all.** A first-person game pins
  facing to its view; a third-person one turns the body toward
  `MoveOutcome::motion` over time. Neither fights the other because the
  controller stores no yaw for either to fight over.
- No camera collision, no follow logic, no spring arm. Those stay on the client
  per `docs/plan/30-player-kit.md`.
- The displacement is a displacement and not a velocity, so nothing in the
  controller reads a clock.

**This constraint outlives the slice.** Both `puppet` (third person,
orbit-follow) and `breach` (first person) are named by their plan docs as
consumers, so any later signature that wants a camera basis, a view matrix or a
single stored yaw is the thing to refuse.

**A demo uses it in a browser, so the rule is met.** `apps/puppet` milestone 1
walks the capsule over a map of steps and mounds, and the conversion that the
constraint is about lives in the demo:
`crcbl::render::OrbitCamera::walk_direction` turns the follow camera's yaw and
two axes into a world direction, and `puppet::camera`'s tests hold it to the
`Camera` the same yaw builds, and `puppet::game::run_tick` scales it and hands
`move_and_slide` a displacement. Nothing in `crcbl-phys` learned about a camera.
`puppet::camera::tests` checks `walk_direction` against the `Camera` the same
yaw builds, so the two cannot drift apart silently.

What else is open:

- **`PhysicsSystem` has no capsule sweep.** The controller drives a
  `PhysicsWorld` directly, which an ECS game reaches through
  `PhysicsSystem::world_mut`, so nothing is blocked. An entity-level
  `sweep_capsule` and a capsule form of `sweep_body` are the obvious additions
  the moment a caller wants entities back rather than `ColliderId`s.
- **`OverlapQueries` carries the shared-borrow twins of both new queries and
  nothing calls them.** Written for consistency with the sphere family, not for
  a consumer that exists; a parallel character solve is possible and untried.
- **Failure modes the controller does not handle**, listed in its module docs
  and repeated here so they are not rediscovered: a step-up may land touching
  the riser it stepped over (the corner between the advance and the drop is not
  swept, and the next call's depenetration is what clears it); moving geometry
  is not read at all, so a character does not ride a platform and a platform
  closing on a character resolves as a penetration; more than two simultaneous
  planes stops the character dead, where Quake III tries the remaining pairs
  first.
- **The slope limit is stored as a cosine (`min_ground_normal_y`), not an
  angle**, because `cos` is a platform transcendental and this is a
  determinism-bearing crate — see the unresolved transcendental policy entry.
  The default is `FRAC_1_SQRT_2`, so 45° costs no transcendental at all. If the
  workspace ever takes `libm`, an angle-shaped constructor becomes safe.
- **The step offset has a slop band one skin width wide.** A settled capsule
  floats `skin_width` off its floor and the step-up's rise starts from there, so
  steps up to `step_offset + skin_width` are climbed. Measured, not assumed:
  `character::tests::the_step_the_controller_stops_climbing_is_the_offset_it_was_configured_with`
  sweeps it in millimetres.
- **Coverage gaps.** The controller has only been run against boxes, spheres and
  capsules, because those are the only colliders that exist — there is no
  trimesh or heightfield to walk on, which is what a real map is. It has not
  been profiled, run at scale, or checked for cross-target determinism. Nothing
  exercises `CharacterConfig` values other than the default.

### What puppet's locomotion blend leaves for the rest of milestone 2

`apps/puppet` ships the map, the controller path, the orbit-follow camera and a
skinned character posed through the animation state machine — idle, a run that
blends a walk and a run stride by measured speed, and a jump. What milestone 2
of `docs/plan/sample/09-puppet.md` still wants:

- **The skin weights are all 1.** `rig::box_part` binds each vertex wholly to
  the nearer of its limb's two joints, because a cuboid has vertices only at its
  two ends. The limb still shears between the joints — which is why the parts
  span two — but no vertex is ever a weighted blend of several, so the shader's
  four-slot blend is exercised only at one slot. Rings up each limb would fix it
  and need a mesh builder greybox does not expose (`crcbl-greybox`'s
  `MeshBuilder` is private).
- **Nothing asserts the palette reaches the pixels.** The browser gate's four
  new puppet checks read `[POSE]`, which `apps/puppet/src/app.rs` computes on
  the CPU — so a page that composed the palette and handed the GPU nothing to
  skin with would report the identical sweep while drawing the bind pose, and
  every check would pass. `apps/viewer`'s "the document is deformed by its own
  clip, with the camera held still" is the shape that closes it, and it works
  there because the turntable can be dragged to a stop; puppet's character is
  moving through the world whenever it is posed, so a canvas hash cannot isolate
  the deformation. The two candidates are a golden frame (see below) and a check
  on the render-graph dump naming the `skinning` pass — the dump is logged once,
  at the first frame, before the harness can raise the log level, so that one
  needs the dump re-emitted or the level set at boot.
- **`MoveOutcome::hit_ceiling` is never true in this sample.** The jump pushes
  the character up, but nothing on the map is low enough to hit.
- **No root motion and no attachment socket** — the clips are in place (see _The
  rest of puppet's milestones 2, 3 and 4 are unbuilt_), and the socket is
  milestone 3's.
- **Slopes are spheres, because `crcbl-phys` has no oriented box.** Its
  colliders are `Sphere`, an axis-aligned `BoxCollider` and a Y-aligned
  `Capsule`, so a ramp at an arbitrary angle cannot be built — `map::world` uses
  two mounds instead, one whose rim is inside the slope limit and one outside,
  the same fixture shape `character.rs`'s own `dome_world` test uses.
  `map::rim_angle` is what states each mound's angle, and the mesh is a
  tessellation of the same sphere. A wedge or oriented-box collider is what
  would let the map read as a ramp; it is not needed for the controller path.
- **The boom pulls in and nothing else of topic 30's camera is built.**
  `camera::Follow::camera` sweeps a `BOOM_RADIUS` sphere through the client's
  `ClientQueryWorld` and shortens the boom at the first hit (2026-10-06); the
  damped follow, recenter, zoom tiers, aim mode and player fade that
  `docs/plan/30-player-kit.md` describes are not.
- **No touch controls, and no camera on the pad** — the keyboard and the pad
  both play, the prompt follows the last device and run and jump rebind (see
  _Puppet's device-swap showcase_); an on-screen stick and a right-stick camera
  are what is left.
- **No `.crpix` art.** Everything is greybox geometry from `crcbl::greybox` over
  a tinted grid page. Its only sound is the two occluded beacons
  `apps/puppet/src/audio.rs` synthesizes (2026-10-06), so it carries no audio
  asset either.
- **No golden-frame check.** The browser gate asserts the controller's behaviour
  — that the character advances under held input, stops when it is released,
  climbs the 0.3 m step and is refused by the 0.9 m one — and the blend's
  behaviour, off the `[POSE]` line. It asserts nothing about what the frame
  looks like, which is what the entry above about the palette reaching the
  pixels turns on.

### What the glTF rig path still drops

`gltf_import` fills `GltfScene::skins`, `GltfScene::clips`,
`GltfPrimitive::joints`, `GltfPrimitive::weights` and `GltfNode::skin`, and
`apps/viewer` draws a document deformed by its own clip in a browser. What is
still missing or silently lost:

- **No retargeting.** The state machine and its crossfade are built
  (`crcbl_anim::machine`, 2026-10-06, puppet drives it); what is still missing
  above them is the retargeting that would let one rig's clips drive another's.
- **`JOINTS_1`/`WEIGHTS_1` are not read** and are not warned about either, so a
  document binding a vertex to more than four joints loses the rest silently.
  Deliberate for now — every plausible palette here is four-wide — but it is a
  silent loss, which is the shape this importer otherwise avoids.
- **Morph targets are still dropped**, and a channel animating their weights is
  now read into `GltfSamples::MorphWeights`. So a document can arrive with
  curves driving shapes that are not there. The warning names the dropped
  targets and does not connect the two.
- **Only the fixture exercises any of it.** `gltf_fixture::rigged_json` is one
  skinned triangle, two joints, one linear rotation channel. Nothing has been
  run against a real rigged asset — `CesiumMan`, `RiggedFigure`, `Fox` — so
  whether the Khronos suite's rigs import is untested, not known.
  `check_animations`' `CUBICSPLINE` and morph-weight arms in particular have
  never seen a document that uses them.

### The skinned draw's override: what is proven red where

A skinned instance carries the base vertex of the region it was deformed into —
`GpuInstance::base_vertex`, read by `mesh.slang`'s `vertexMain` and
`mesh_cluster.slang`'s `emit_cluster` when `GpuInstance::flags` carries
`BASE_VERTEX_OVERRIDE`. Both arms are checked as pixels by
`a_skinned_cube_draws_the_pose_its_palette_asks_for` and
`..._through_the_mesh_stage` in `crates/crcbl-vk/tests/vk_e2e/skinning.rs`, on
radv and on lavapipe: sabotaging either shader's base reddens exactly the case
that draws through it. What is **not** checked:

- **DX12's vertex-stage arm is proven red; its mesh-stage arm and Metal are
  not.** `crates/crcbl/tests/mesh_e2e/skinned_motion.rs` dispatches skinning and
  reads a skinned cube's motion back as pixels on whichever backend the registry
  opens; all four of its tests pass in CI on WARP (`dx12-e2e`) and on Metal
  (`mtl e2e forward + mesh`), run 41418303383, and the whole `mesh_e2e` suite
  passed on the RX 7900 XTX over D3D12 on 2026-11-02 (122 of 122,
  `CRCBL_DX12_VALIDATION=0`, no debug layer installed). Sabotaged the same day
  on that card, with shaders rebuilt at CI's pins in WSL: dropping the override
  in `mesh_cluster.slang`'s mesh stage left all four green, and dropping it in
  `mesh.slang`'s `vertexMain` as well turned
  `a_deformed_cube_reads_the_motion_its_palette_moved_it_by` and
  `a_skinned_cube_back_in_view_after_a_skip_reads_rest` red. So even on a
  mesh-shader adapter this cube draws through the vertex stage, and the mesh
  stage's override is held only by vk's `..._through_the_mesh_stage`. Not run:
  the sabotage on WARP or Metal, and a skinned draw through DX12's mesh stage.
  WebGPU's browser gate is shown red without the override.
- **The full demo description has not been run skinned.** The pixel case builds
  `cube_only_scene`, one mesh. The reason it had to — an alias id past every
  bucket and past `draw_gen.slang`'s level tables — is gone with the alias, so
  the full scene should work now; nobody has tried it.
- **`GpuInstance` grew from 80 bytes to 96.** Three of the four added lanes are
  declared padding, in all four shaders that re-declare the struct, because
  `std430`, WGSL and MSL round a struct up to its alignment and DXIL's
  structured-buffer stride does not — an implicit tail would have been 96 bytes
  on three targets and 84 on DXIL. The instance array is `Capacities::instances`
  × 160 bytes per frame slot now — 96 when this was written, and 160 since
  `previous_transform` and `previous_base_vertex` landed in `1d6d604`; nothing
  measured what that costs.

### The skinning seam has two limits a caller meets

Both are documented at the seam rather than fixed, and `apps/viewer` runs into
neither — the first because it builds no DAGs, the second because its demo
document's crate never leaves its bind-pose box far enough to be culled.

- **A `Geometry::Dag` cannot be skinned.** Its coarser levels are separate
  vertex runs no dispatch writes, so `ForwardRenderer::reserve_skinned` refuses
  one by name. A skinned mesh therefore has no LOD.
- **A skinned instance is culled against the bind pose's bounding box**, so a
  mesh deformed outside it disappears while still on screen. It names its source
  mesh, and that entry's box is the undeformed one; the box the dispatch will
  fill is a property of a palette nothing on the reservation path has seen.
  Fixing it means either a caller-supplied bound or a pass that computes one.
  **Nothing reports it when it happens** — the instance is simply not drawn — so
  the first sighting will be a limb disappearing at a camera angle.

### What `apps/viewer`'s skinning slice left open

What the viewer half does: `crate::model::skinned_of` decides which instances a
skin deforms and `Gpu::build_skinning` reserves a region each, with the frame
taking `ForwardRenderer::begin_skinned_frame` and `add_skinned_passes`. What it
left:

- **One region and one dispatch per skinned _instance_, not per mesh row.** Two
  nodes wearing the same skin over the same mesh reserve two regions and skin
  the same vertices twice to the same answer, because this application poses one
  skeleton and every range shares the one palette. Deduplicating by row would
  halve that, and it stops being correct the moment a second palette exists. Not
  measured; the demo document has one skinned instance.
- **Only the document's first skin is posed**, which is
  `crate::anim::playable_of`'s existing rule and now decides geometry as well as
  the overlay. A node wearing any other skin draws its bind pose and gets a
  `Skip` naming it.
- **A skin whose root joints hang from _different_ nodes is placed by the
  first.** `crate::model::skeleton_to_world` reports it and carries on, because
  a skinned instance carries one transform. Not seen on any document; the rule
  is written from the specification rather than from a file that needed it.
- **The instance-to-node walk is checked rather than trusted, and its failure is
  all-or-nothing.** `skinned_of` repeats
  `crcbl_scene::gltf_render::place_instances`' expansion order and compares the
  row it predicts against the row each `InstanceDesc` names; a mismatch skins
  nothing in the whole document and says so on the skip list. That is the honest
  outcome and it is also a cliff. Putting the node on `GltfInstance` would
  delete the walk outright.
- **A per-frame `Vec<SkinRange>` in `Gpu::frame`.** `SkinRange` borrows the
  region and the bindings, so it cannot be kept in a field between frames. One
  small allocation per frame, in an application whose frame is otherwise
  allocation-free by design.
- **The browser check's passing side is unmeasured**, because nothing has drawn
  this document deformed. `DEFORM_CHANGING_SHARE` in `web/tools/browser-e2e.mjs`
  is set from the failing side alone — a two-state picture gives 2 samples in 25
  — and should be revisited against a real passing run.
- **Not verified against a real rigged asset.** The whole slice was run against
  `crate::demo_model`'s two-joint crate and nothing else. `CesiumMan`,
  `RiggedFigure` and `Fox` would exercise a deep hierarchy, an armature node
  with its own transform, and weights that are not rigid.

### The skinning rig is validated late, and only the vk leg runs the kernel

`crates/crcbl-vk/tests/vk_e2e/skinning.rs` dispatches
`crates/crcbl-shaders/shaders/skinning.slang` on a real driver and compares
every component it wrote against `crcbl_render::skinning::skin_vertex`, on radv
locally and on lavapipe in CI. The case the kernel's `vertex_count` bound exists
for — a dispatch whose last workgroup is partial — asserts the pool after the
skinned range is byte-unchanged, and deleting the bound reddens exactly that
test and no other. What is left:

- **Joint indices are not validated at import.** `crcbl-scene` checks that
  `JOINTS_0` and `WEIGHTS_0` are as long as `POSITION`, and nothing checks an
  index against the skin's joint count, because a primitive does not know its
  skin there. `crcbl_render::skinning::Skinning::begin_frame` refuses it, which
  is the first place the palette and the bindings are both Rust values; the
  shader's clamp is the backstop under that. A caller that never goes through
  `begin_frame` — a cooked-asset path, when one exists — would have neither.
- **Only Vulkan executes it, and only for one dispatch.** The kernel's WGSL is
  validated by naga and its MSL and DXIL are generated, and no test dispatches
  any of them. `apps/viewer` now submits the WGSL every frame in a browser and
  what comes out never deforms — see the blocking entry above — so a **second
  frame** with a different palette is the case the vk readback should grow, and
  it is exactly the case nothing anywhere covers today.
- **`crcbl-render` cannot execute a kernel at all**, which is why the readback
  lives two crates away: its only backend is `crcbl_hal::null`, and it cannot
  gain a real one because `crcbl-vk` dev-depends on it. Worth knowing before
  wondering why the oracle and the test that uses it are not neighbours.

### `OffscreenSetup::finish` cannot see a WebGPU device error

`crcbl::screenshot::OffscreenSetup::finish` asks `Device::take_error` after the
teardown and returns `OffscreenError::DeviceReported` when it answers. On
`crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` that works. On `crcbl-webgpu` it
cannot: `WebGpuDevice::take_error` has nothing queued, so it _encodes_ a
`TakeError` command and answers `None`, and the browser's reply lands a frame
later — by which time `finish` has already dropped the device and the instance
on the next two lines. The answer is delivered to nobody.

So the offscreen path's device-error guard is a green light wired to nothing on
the browser backend: a scene whose every draw the device refused still reaches
`State::Rendered` in `apps/render-harness`. The gate is not blind — the harness
page drains the replayer's own error queue in `web/harness/main.js`'s `pump` and
`web/tools/render-harness-e2e.mjs` fails a scene that reported any — but that is
the JS side answering the question, not `finish`.

Fixing it means `finish` cannot stay synchronous on this backend, or the last
`take_error` has to be asked one pump earlier (before the swapchain and surface
go) and read at the end. Not attempted. Verified by reading
`crates/crcbl-webgpu/src/hal/device.rs::take_error` against
`crates/crcbl/src/screenshot.rs::OffscreenSetup::finish`, and by the fact that
the teardown frame carries exactly one `TakeError` whose reply the browser could
not deliver.

### One present-path hazard is ours and one is the layer's

`CRCBL_VK_SYNC_VALIDATION` is set by the `vk e2e (lavapipe)` job and by nothing
else, so the four harnesses that put a frame on a **real** window —
`tools/run-samples-windowed.sh`, `crates/crcbl-shell/tests/run-x11-e2e.sh`,
`run-wayland-e2e.sh` and `crates/crcbl/tests/run-windowed-e2e.sh` — are the one
class of run that presents to a swapchain and the one class never checked for
present-path hazards. Turning it on under CI's own layer 1.3.275 reported 480
`PRESENT-AFTER-WRITE` and 480 `WRITE-AFTER-READ` on a 120-frame sandbox run.

**A reference program separated the two.** Under an identical layer, ICD,
settings file and display, Ubuntu's own `vkcube` from the same 1.3.275
`vulkan-tools` reports nothing while crcbl reports 960 — so this was never a
blanket false positive of that layer's present modelling, which is what the
first reading of it assumed.

- **`PRESENT-AFTER-WRITE` was ours, and is fixed.** `ResourceState::Present`
  expanded to `VK_PIPELINE_STAGE_2_NONE`, and that state is the _destination_
  scope of a frame's closing transition. Vulkan-ValidationLayers issue 7545 is
  the same report: the layer refuses `NONE` before a present although the
  specification calls it equivalent to `BOTTOM_OF_PIPE` there. It names
  `ALL_COMMANDS` now and the class is gone.
- **`WRITE-AFTER-READ` is the layer's, and is not fixed here.** It is reported
  against the frame's _opening_ transition, whose source state is
  `ResourceState::Undefined` and therefore names no stage. `graph.rs`'s
  `Acquired` variant says why that is right: the acquire semaphore is waited on
  by the submission that runs the graph, so the barrier has no ordering left to
  carry, only a layout to reach. Layer 1.4.357 agrees and reports nothing;
  1.3.275 wants a source scope. `vkcube` escapes it by accident rather than by
  being more correct — it transitions inside a render pass whose external
  subpass dependency names `COLOR_ATTACHMENT_OUTPUT`.
- **Measured: giving `Undefined` a source scope of `ALL_COMMANDS` silences all
  960**, and that is the wrong trade. `Undefined` is the first-use state of
  every graph transient, so it would put an execution dependency on all prior
  commands into the hot path once per transient per frame, to satisfy one layer
  build. The precise alternative is a `ResourceState` variant for the acquired
  swapchain image, which the seam would then make every backend answer — real
  surface added for a disagreement between two layer builds. **Not done.**
- **So sync validation stays off on those four harnesses**, and the reason is
  the second bullet rather than the first. Revisit when CI's runner image
  carries a layer that has the acquire-read modelling of 1.4.357.
  `crates/crcbl-cli/tests/run-cli-e2e.sh` is a fifth harness in the same
  position: it asks for validation and makes it fatal, and deliberately does not
  ask for sync validation, for the reason in the second bullet.

### Where the Vulkan validation gate is still a no-op

Every step of the `vk e2e (lavapipe)` job now sets `CRCBL_VK_VALIDATION`,
`CRCBL_VK_SYNC_VALIDATION` and `CRCBL_VK_VALIDATION_FATAL`; before, only the
seven that ran a sample binary did, and the rest inherited validation from the
debug build profile — reported to a log and fatal to nothing. All fifteen were
run locally against CI's own layer 1.3.275 and Mesa 25.2.8 with the full gate
on, all fifteen are green, and all fifteen were probed with
`CRCBL_VK_VALIDATION_SELF_TEST=1` — which injects one `ERROR` through the
messenger — to confirm each can still go red. One gap is left.

- **The Windows leg is not gated.** `vk e2e (lavapipe, windows)` runs
  `run-forward-e2e.sh` with no validation variables. Its layer build is not one
  any machine in this project can install, so whether it reports what Ubuntu's
  1.3.275 reports can only be learned by turning it on and reading a red run —
  and each round trip is a full CI run against a leg with no local reproduction.
  The `coverage` job is deliberately excluded too: it pins the software ICD only
  so that a test which reaches Vulkan is measured against a fixed driver, and
  the question of whether frames are legal belongs to the `vk-e2e` job rather
  than to an instrumented run of the whole workspace.

### What the validation gate still cannot see

`crcbl-vk` announces its messenger; `tools/run-samples-windowed.sh`,
`run-x11-e2e.sh` and `run-wayland-e2e.sh` fail on what the layer reports; and
`CRCBL_VK_VALIDATION_FATAL=1` routes an error through `Device::take_error` so
the engine's frame loop fails the run, which is what the seven `ci.yml` steps
now set — and a run that asks for that gate on a machine without the layer is
refused at `VkInstance::open` rather than passing having checked nothing, which
`run-vk-e2e.sh` asserts by hiding the layer with `VK_LAYER_PATH`.
`crates/crcbl/tests/windowed_e2e.rs` was already covered by
`ValidationReport::assert_clean`. What is left:

- **Warnings are outside the binary gate, deliberately.** `Severity::Warning` is
  never returned by `ValidationSink::take_error`; only `assert_clean` and the
  shell-log greps fail on one. Killing a correct-but-slow frame is a worse
  default than logging it, so widening this would be a decision rather than a
  fix. **Considered and declined** for now.
- **Sync hazards ride the error path, on CI's layer build too.** Verified on
  layer 1.4.357 against radv that `SYNC-HAZARD-READ-AFTER-WRITE` and
  `-WRITE-AFTER-WRITE` arrive at `ERROR` severity, and on Ubuntu's 1.3.275 — the
  build CI installed then — that `-WRITE-AFTER-WRITE` does: it came through
  `Device::take_error` and failed the viewer's suite, which is how the read-only
  depth attachment's missing write scope was found. `READ-AFTER-WRITE` on that
  build is still untested.
- **An error raised while the device itself is destroyed is still never taken.**
  `GpuContext::destroy` drains the channel after the swapchain and the surface
  are gone, so the final submit, the final `wait_idle` and those two destroys
  are covered. What is not is anything the backend reports while dropping the
  device and the instance, which happens after the last call any crcbl code
  makes. Closing that means a drain inside the backend's own `Drop`, with
  nowhere to return it to.
- **`ValidationSink::CAPACITY` bounds what the drain can hand back.** Past it
  only the counters grow. Not practical while the first error stops the run, but
  it is a cap rather than "every error forever".
- **The provocation is a one-shot at the first present.** It is one frame
  further into the run than the self-test was and no further, so a layer that
  stopped checking at frame 2 — or a messenger that went quiet then — still
  passes everything here. Firing it periodically was considered and left out:
  every firing dirties the report, so a repeat would have to be counted rather
  than merely absent, which is a bigger change than the hole justifies today.
- **`CRCBL_VK_VALIDATION_PROVOKE` exported across the vk e2e suite reddens it,
  by design.** Every other test in that suite ends in `Headless::finish`, which
  asserts a clean report, and the provocation dirties the report of any device
  that presents. That is why the new test re-executes the test binary in a child
  process with the variable set (the shape `crcbl_core::trace`'s
  `the_environment_variable_is_what_turns_the_gate_on` uses) rather than calling
  `set_var`. Surprising, not a bug: a developer who exports the variable and
  runs the suite gets a dozen unrelated failures.
- **Severity mis-mapping is outside the self-test.** An error reported as a
  warning still matches the harnesses' `(ERROR|WARN)` pattern, so the new pass
  says nothing about which severity the record carried.
- **`Device::take_error`'s wording attributes the injected message to the
  layer.** With `CRCBL_VK_VALIDATION_FATAL=1` alongside the self-test the run
  dies with `VK_LAYER_KHRONOS_validation reported CRCBL-VALIDATION-SELF-TEST`,
  which the message body then contradicts. One string in `crcbl-vk`'s device
  module; left alone because the two variables together are a developer
  combination, not one any gate sets.
- **Not verified on CI's runners.** Everything above was measured on radv on an
  RX 7900 XTX and on llvmpipe under Xvfb and sway. Across nine samples and nine
  sandbox passes on both drivers the layer emitted zero errors and zero
  warnings, so the worry that a performance warning would redden the shell gates
  is not borne out here — but the layer build differs on CI, so a CI leg could
  emit a warning this machine does not.

### Breakout over an impaired link: what costs travel, and what only delays it

`crcbl::session::Loopback::impaired`, `crcbl_net::ManualClock` and
`apps/breakout`'s `ImpairedRun` make a game playable over a seeded
`ConditionSimulator` on a clock the test drives, so a latency run spends no wall
time and reproduces exactly. Breakout was measured at latencies to 150 ms, loss
to 30 %, jitter to 40 ms and reorder windows to 3. **The game stays playable at
every severity run** — lives held at 3 and bricks kept breaking at 150 ms + 40
ms jitter + 10 % loss + reorder 3. Breakout is unusually forgiving because its
authoritative state reaches the renderer through the shared cell rather than
through snapshots, so server→client impairment is invisible to its gameplay and
only input is affected. A game that read its state from snapshots would not be.

- **Constant delay does not bunch input frames; jitter does, and the fold eats
  what bunches.** Measured with `input_frame_arrivals` on the manual clock: at
  50 ms and at 150 ms every one of 60 frames arrives one per tick, the same
  histogram as a perfect link. Add 10 ms of jitter to the same 50 ms and 17
  ticks of 120 are handed two frames while 77 get none. The server empties its
  queue at the top of each tick and hands the whole of it to one
  `GameModule::tick`, so `Intent::from_inputs` folds the pair into one intent
  and the second frame's tick of travel is gone. A held key that travels 30/30
  ticks over a steady 50 ms travels 21/30 with jitter on it, and is **still**
  21/30 after settling — which is what separates it from lag. **Since the jitter
  buffer (2026-10-05) the jittered key travels 30/30 too**: each frame is held
  for the tick it names, and
  `jitter_costs_no_paddle_travel_once_input_is_held_for_its_tick` pins it.

  **An earlier reading of this attributed the bunching to latency itself.** That
  was an artifact of driving the run on the wall clock: the ticks were unevenly
  spaced, not the arrivals. The mechanism is the same and the fix is the same;
  the cause is not. Worth knowing, because a real game loop's ticks are not
  evenly spaced either, so the effect reaches a player over a link with no
  jitter on it at all.

- **Pure latency is lag and nothing else.** The paddle falls behind by very
  nearly the delay in ticks — 26/30 at 50 ms, 20/30 at 150 ms — and recovers all
  of it during the settle. What latency does cost is the round trip before an
  edge takes effect: a launch press lands on tick 5 at 50 ms and tick 11 at 150
  ms, against tick 1 on a perfect link.
- **A launch edge lost to packet loss is lost forever, and a buffer would not
  touch it.** The launch bit is `just_pressed`, true for one tick, so it rides
  in exactly one datagram; `Client::set_input` replaces the pending frame on the
  next tick with one that no longer carries it, the channel is unreliable, and
  nothing tracks whether the server applied the edge. Measured 5 presses in 15
  lost at 30 % loss. The frame never arrived, so there is nothing to buffer: the
  fix is resend-until-acked, or latching the edge into `pending_input` until the
  server acknowledges the tick that applied it.
  `a_launch_edge_the_link_drops_is_never_resent` pins it. A _held_ key barely
  notices loss at all — 29/30 at 10 % — because the next tick resends the same
  held state; it is edges that a lossy link deletes.
- **Reorder is a non-event.** A window of 3 against a window of 1 at the same
  latency is identical on every column, because `Intent::from_inputs` is
  order-insensitive for edges (they are OR-ed) and only the held state and the
  aim take the last word — and the window can only permute frames that were
  already going to land in the same tick.
- **Nothing in the _protocol_ retransmits the reliable channel.**
  `ConditionSimulator` now does — its reliable channel re-sends what it decided
  to drop, so the impaired harness no longer loses sessions to an eaten hello —
  but that is the simulator standing in for a transport, not `crcbl-client`
  doing it. Over any real backend a lost hello still costs the client's whole
  `HANDSHAKE_TIMEOUT` before another is sent. `crcbl-net` / `crcbl-client`.
- **`Server` and `Client` expose no transport accessor**, so a test cannot
  degrade a link _after_ the session is up. Having one would let a measurement
  handshake cleanly and then impair, isolating gameplay from handshake noise.
- **`apps/breakout/src/game.rs` is past three thousand lines.** The
  impaired-link harness has to live in its unit-test module — it needs the
  private `Intent`, `Game::build` and `Game::session` — so it could not go to
  `tests/`. Splitting the file is its own task.
- **Not measured:** duplication (`SimConditions::duplicate_rate`), asymmetric
  impairment (one direction only), any game other than breakout, and any link
  where the _snapshot_ direction matters.

### The plan-document audit of 2026-08-23, and what it found

Two stale claims turned up by accident in one day — `21-jobs.md` listing an ECS
access seam that was never reserved, and the P8 row promising sleeping and
islands that belong to wave 2 — so the delivery tables were audited as a set.
Every finding below was checked against the tree twice, once by the audit and
once again before the correcting edit, and each document now carries its own
correction. What is left here is the work the corrections revealed.

**The server consumes client input now** — shipped 2026-08-23 — and what the gap
leaves behind is smaller than it was:

- **Every playable sample drives its simulation from the wire.**
  `apps/breakout`, `apps/asteroids`, `apps/flappy` and `apps/horde` each decode
  their own intent out of the `ClientInputs` the server hands their module, and
  the `Arc<Mutex<GameLogic>>` each shares with its module is output-only. Worth
  keeping from the conversion: all four needed the same two fixes — send before
  simulate, since `Client::update` is the only thing that puts input on the wire
  and the server drains it at the top of its tick, and one tick spent on the
  handshake at construction, since an unkeyed client silently drops what it is
  asked to send. `apps/asteroids` additionally had to deal its board _after_
  that tick rather than before: unlike breakout's pinned ball, its rocks drift
  on every tick there is one, so the handshake tick moved the opening frame.
  Nothing but the golden had pinned that board, and it has its own test now.

- **`ClientToServer::Command` is consumed for two kinds only** (re-checked
  2026-10-04): a console set, which a `Host` applies on its tick boundary, and a
  scene edit, which a host serving a scene hands to its caller (_Scene edits
  over the transport_). A game's module still receives no command.
- **The jitter buffer, the client's tick lead and rate correction are built**
  (2026-10-05): _Client tick alignment and the jitter buffer: what the input
  lead leaves_.

**What each corrected row leaves owed**, in the order a reader would meet them:

- **Glyph hints for rebinds.** Persistence landed with the options sample's
  `CONTROLS` page on 2026-10-05 (see _Profiles: key binds built_). Rows show
  `DefaultLabels` text; glyph artwork stays a game's, per
  `crates/crcbl-input/src/hint.rs`.

- **The input thread and the stacked `InputTickState`.** It is a flat
  `Vec<(String, ActionValue)>`; there is no stacking, no accumulate-then-swap
  and no last-N ring, and nothing on any platform spawns an input thread. Worth
  knowing that `crcbl_jobs::default_spawner` has exactly one caller in the tree
  and it is `apps/horde`'s steering pool.
- **Coverage gap: `apps/quarry/tests/device/harness.rs` observes none of this.**
  It opens under `SettingsSource::None` and builds its own `ForwardRenderer`
  rather than going through `Gpu::from_context`, deliberately, so no developer's
  home directory reaches a measured run. The unit guard in
  `apps/quarry/src/gpu.rs` is the only cover for that sample's wiring.
- **Considered and declined: a `Display` impl for `RenderEffects`.** `bitflags`
  leaves the slot free, but its own parser convention
  (`SHADOWS | AMBIENT_OCCLUSION`) is what a reader would expect from `Display`,
  and this spelling has no `FromStr` to round-trip with. An inherent, named
  `row()` says which spelling it is at the call site.
- **Cost note:** `quarry`'s `the_players_video_clamp_reaches_the_frame` opens
  four devices, each coarsening the `CELLS`-wide face into a cluster DAG — the
  slowest unit test in that crate at roughly eight seconds. A cheaper fixture
  face would fix it, at the price of not asking about the face the sample
  actually renders.

- **`GameModule` in `apps/lantern` and `apps/quarry`.** Neither implements it
  and neither claims an exemption for it, while `apps/viewer`'s absence is
  sanctioned in its own docs. Either they adopt it or they say why not — and
  which of those is right depends on whether an acceptance fixture with no
  gameplay counts as a sample for that rule, which the samples overview leaves
  ambiguous.
- **Skinned-aware LOD.** `crcbl_scene::lod_resolve` says the hierarchy is over
  the bind pose and nothing there skins. Sidecar overrides were withdrawn by
  topic 25's own text, so that half of the row was work the document had already
  cancelled.

**What the audit could not cover, stated as a gap:** the documents whose
progress is dated prose rather than a table (`03`, `05`, `06`), the ones with no
done-markers at all (`00`, `01`, `04`, `07`, `08`, `15`, `41`, `42`), and the
future-work lists with no phase marked past (`17`, `20`, `24`, `26`–`38`).
Nothing in those was contradicted; nothing in most of them was checkable either.

**And what it checked and found sound**, so the next audit need not repeat it:
`02`'s four shader-portability rules, `12`'s P0–P4 rows, `13`'s P4A, `18`'s P7B
goldens, `22`, `39`'s first three rows, `40`'s first row, and the ROADMAP's P5B,
P7, P7B, S4, S4B, S4C and its e2e-harness table.

### The WebGPU teardown work of 2026-08-23, and the one case left open

Two leaks were found by writing the browser gate's group I and both are fixed —
the acquire path minting a handle pair per frame that nothing retired, and the
command channel being freed by the dropping device one call before the shim's
next drain, so a run's whole teardown was encoded and then thrown away. What is
left:

- **A `WebGpuInstance` dropped with no device open strands whatever it
  encoded.** `web::retain` is called from `Drop for WebGpuDevice` and from
  nowhere else, so a page that creates a surface and then fails to open a device
  drops the last channel handle without parking it, and the `DestroySurface` on
  the stream is never drained. Harmless today — a page in that state is not
  going to replay anything either — and the fix is a second `Drop`, on the
  instance, calling the same `retain`. Left undone because a `Drop` whose whole
  body is a global side effect earns its place by the leak it prevents, and this
  one prevents a leak nothing can observe. Revisit if an instance ever outlives
  its devices in a real page.
- **A retained channel makes `web::install` refuse for one pump.** `install`
  answers `false` while a live channel is installed, and a parked handle counts
  as live until `__crcbl_web_gpu_stream_release` lets it go, so a page that tore
  a demo down and booted another inside the same frame would be told the slot is
  taken. No page does — `web/engine/demo.js` boots once — and the alternative is
  discarding a teardown to make room for a boot. Documented on `retain` itself.

### What `crcbl settings` does not do (2026-08-23)

The verb reads and writes **scalars**. A list or a table already in a settings
file is visible in `settings list` — typed `"other"`, its value the TOML text —
and `settings get` refuses it with exit 1 rather than rendering it, while
`settings set k "[1, 2]"` stores the _string_ `"[1, 2]"` because TOML's grammar
types it as an array, which `Value::read` does not answer for.

Closing it is two separate decisions, not one task:

- **Reading one out** needs `crcbl-cli`'s `Json` to hold dynamic keys —
  `Json::Object` takes `&'static str` today — or an array-of-records rendering
  for nested tables. The human rendering has the same question.
- **Writing one in** needs no new machinery at all: `Value` would gain the
  variants and `SettingsStack::set` already takes anything `Serialize`. What it
  needs is a decision about the spelling a shell hands over, since
  `set k [1, 2]` and `set k "[1, 2]"` cannot both mean the array.

Also owed, and smaller: the persistence plan's exit criterion
("`crcbl save dump/diff` works on any save; settings scriptable via CLI") is met
for the container since 2026-10-05 — `dump` and `diff` open any save the game's
reader opens and refuse the rest by name — and not for payloads, which nothing
decodes (_`crcbl save list|dump|diff|restore`_). And the default config path on
Windows and macOS has no local verdict — `--config-dir` makes the suite hermetic
everywhere, so only CI exercises `NativeStorage::config_root` on those two.

### What P8 actually still owes, measured

The roadmap's P8 row reads "Phys slice 3: batch queries at scale, sleeping and
islands pressure; the ECS parallel schedule and the physics broadphase adopted
onto `crcbl-jobs`". Checked against the tree on 2026-08-23, that is three
different things in three different states, and only one of them is P8-sized
work anybody can start.

- **The broadphase on `crcbl-jobs` is demonstrated, at the app layer.**
  `OverlapQueries` and `EntityOverlapQueries` carry `&self` forms taking a
  caller-owned `QueryScratch`, and `apps/horde`'s `steer_enemies` spends its
  exclusive borrow once, then queries the resulting view from inside
  `Pool::par_for` with a thread-local scratch. That is the whole pattern the
  plan describes, working, in a shipped sample.

  What does **not** exist is an engine-level batch query that does it for a
  caller — and it should not be built yet: horde is the only consumer, so
  extracting it now would be a helper with one caller, shaped by a guess about
  the second. Extract it when a second consumer arrives, and let that consumer's
  needs pick the signature.

- **Sleeping and islands are not P8's.** `crcbl-phys`' own module table puts
  them at **L2**, and the physics plan scheduled the L2 items for wave 2. They
  have since been built there rather than in P8, as the contact solver's rung 3
  (`crates/crcbl-phys/src/contact/island.rs`, 2026-09-23). The roadmap row
  promised in P8 what the physics topic scheduled later; the physics topic was
  the one to believe.

- **The ECS parallel schedule is built (2026-10-06)**, opt-in per world — see
  _ECS access declarations and the parallel schedule_.

So P8 as written looks like a large slice and is mostly already answered. What
it leaves is giving the `phys` bench something to compare a parallel adoption
against — today it measures one thread, which is the right baseline and not yet
a comparison.

### DECIDED — a refit-only tree degrades, and the number is now known

The record behind this — the argument, the options and the measurements — is in
`docs/notes/simulation.md` under this heading.

**DECIDED 2026-09-06 —** option 3, fattened AABBs with reinsert on exit, with a
full rebuild when the SAH cost ratio crosses a threshold as the backstop. That
is Box2D's `b2_aabbMargin`, Bullet's `btDbvt` and Jolt's tree in one shape. The
margin is swept with `crcbl bench --scenario phys` in release before it is
fixed, rather than guessed.

### What the corner post's slice did not cover

- **Only radv and lavapipe drew it.** `apps/lantern/tests/golden/room.png` and
  `apps/lantern/tests/golden/live.png` were re-blessed on radv (AMD Radeon RX
  7900 XTX, RADV NAVI31, Mesa 26.1.8) and the references then pass unchanged on
  lavapipe: 49 of 49152 pixels over tolerance (0.0997% against a 1% budget), 2
  grossly wrong (0.0041% against 0.1%), ssim 0.999447. No Metal, D3D12 or WebGPU
  device has drawn the room with the post in it — those arms are CI's word.
- **No before-figure for cross-rasteriser drift.** The same gap the seven-tile
  atlas change left: comparing radv against lavapipe before and after would have
  needed HEAD built in a second worktree, and that was not done. Only the
  after-figure above exists.
- **The frame cost is a mean, not a bound.** 24 runs of `--frames 1200` each
  way, `--headless --backend vk` on radv: 0.5148 ms with the post against 0.5068
  ms without, so +0.008 ms (+1.6%) on a 46-pass frame whose pass count does not
  change. The per-pass shadow delta (+0.0015 ms) is inside its own run-to-run
  spread, so the total is the number worth quoting. Nothing measured the browser
  frame, which is where `pages.yml` calls lantern the heaviest thing the site
  ships.
- **The 36 MiB atlas is still a computed figure.** `TILE` × `TILE` × 4 bytes × 9
  tiles from the constants; nothing measures it on a device.

### What the point-and-spot atlas tests were not held against

`a_point_light_and_a_spot_hold_the_cube_and_the_tile_past_it` and
`a_point_light_and_a_spot_each_darken_the_floor_their_own_caster_blocks` in
`crates/crcbl/tests/forward_e2e/shadow.rs` were run on radv and on lavapipe, and
the two rasterisers agree on every tile count and every band. Three gaps are
left, none of them a defect anybody saw:

- **No Metal, D3D12 or WebGPU device ran them.** `CRCBL_GPU=webgpu` cannot run
  this suite on this machine at all — `crcbl-webgpu` reaches a device only on
  `wasm32` and refuses to open natively, which the existing shadow tests hit the
  same way — so those arms are CI's word alone.
- ~~The seven-tile region was never actually shrunk back to six.~~ **Run
  2026-08-23, and both tests catch it.** The sabotage is the real one:
  `SHADOW_LIGHT_TILES` 7 → 6 with the grid back to 4 × 2 so
  `ATLAS_COLUMNS * ATLAS_ROWS == CASCADES + LIGHT_TILES` still holds, all four
  target sets regenerated with the pinned compilers. Same nextest filter both
  ways, so a failure cannot be a mis-selection: **sabotaged, 2 selected and 2
  failed; restored, 2 selected and 2 passed.** The shading half failed with
  `the spot's caster must darken the floor under its cone, but that band measures 107.9 with the caster and 109.3 without it`,
  which is the shape that matters — the tile assertion alone could be satisfied
  by an atlas nothing samples.

  Two things about running it are worth keeping. Wrap the sabotage in a shell
  `trap … EXIT` that reverses the edits and regenerates, so a timeout or a kill
  cannot leave the tree sabotaged. And drive the tests through
  `crates/crcbl/tests/run-forward-e2e.sh` rather than a hand-written
  `cargo test`: the suite is behind `--features forward-e2e`, so an invocation
  that omits it reports `running 0 tests` and exits **0**. That happened on the
  first attempt here and read exactly like a pass. The script passes
  `--no-tests fail` for that reason.

- **The depth-range check inside the atlas test was not red-checked.**
  `every depth is in 0..1` cannot be made to fail without breaking a projection;
  it is the same assertion the two tests beside it carry, and the written-texel
  counts printed alongside it are what say the loop reads real data rather than
  an empty tile.

### What bloom's slice left open (2026-08-23)

The chain is built, gated by a golden and a within-frame ratio, and green on
radv, on lavapipe and — since `Scene::Bloom` joined `apps/render-harness`'s
`SCENES` — in a real browser through `crcbl-webgpu`, against the same golden.
Three things it did not settle:

- **Nothing gates the Karis average except the golden.** The whole point of the
  partial-Karis weighting is that it kills a firefly — a single blown-out texel
  that would otherwise strobe as the chain downsamples — and `Scene::Bloom`'s
  emitter is a smooth 32×32 block, so removing the weighting _raises_ the halo
  ratio slightly instead of failing it. Measured: the `inspect` ratio goes 1.357
  → 1.377 with the weighting gone, while the golden goes red (12 levels, 5.5% of
  pixels over tolerance). So the guard is real but it is the picture, not the
  claim. A fixture with a genuine one-pixel firefly is what would gate the
  claim, and it is not written.
- **Whether bloom should ever join `RenderEffects::DEFAULT_STACK`.** It is
  deliberately outside it, so no frame the engine already drew changed and no
  golden needed re-blessing — including the WARP, Metal and browser references
  that cannot be blessed from this machine at all. The argument is on the
  constant: the other three effects model light transport present in the scene,
  bloom is a lens. If it should be on by default instead, that is a re-bless of
  every forward golden in the tree on four backends, and its own slice.
- **`apps/lantern` draws no bloom by default, and has no golden with it.**
  Neither built-in stack carries `BLOOM`, so the shipped fixture is bloomless —
  but `--stack <PATH>` (`apps/lantern/src/args.rs`) can now hand it one at run
  time. What is still owed is a golden with bloom in it, which is the re-bless
  above in miniature and would want the firefly fixture first.

### Two of the four teardown reporters only warn, and both are deferred

All four backends now say what a caller never destroyed. `crcbl-vk`,
`crcbl-dx12` and `crcbl-mtl` warn from their device's destructor —
`N object(s) still alive at device teardown (…)` — and `crcbl-webgpu`, which has
no destructor to hang it on because it is a command stream, reports from the
browser side where the objects actually live, in the same words so one grep
covers all four.

**Two of the four runners fail on the line**: `run-vk-e2e.sh` (and its `.ps1`
twin, exercised both ways under `pwsh` since no Windows runner is reachable
here) and `web/run-browser-e2e.sh`. **`run-dx12-e2e.sh` and `run-mtl-e2e.sh`
still only warn**, because their expectation has never been established on a
machine here and gating them would pin a failure nobody is positioned to clear.
Whoever un-defers either backend adds the same grep block to its runner.

A warning that does not fail a job is only as good as the reading: the one time
this found something —
`swapchain::tests::a_swapchain_from_another_device_is_foreign` opening two
devices and destroying neither ring, on run 32366511311's
`mtl e2e (macos-latest)` — it was found by reading 2.5 million log lines, not by
a red job. It is fixed; nothing else in the Metal suites leaks what that
reporter can see.

Worth keeping from how it became visible: the report is a `log::warn!`, and
until `instance::tests::open` installed a sink the facade dropped it. The
reporter and the sink landed within an hour of each other and neither would have
shown it alone.

### What `apps/viewer` still owes sample 05

`apps/viewer` is sample 05's **milestone 1**: a path argument, the load through
`crcbl::assets::DirSource`, the conversion, frame-on-load, orbit/pan/zoom/`F`,
one directional light, and the grid floor. Every module's docs name its own
omission; this is the list in one place.

- **The grid floor is drawn, and its scale is fixed.** `crcbl_render::grid` is
  wired into `ForwardRenderer` behind `set_ground_grid`, off by default, drawn
  **after the tonemap** so it is not exposed and tonemapped like scene content —
  a reference grid has to look the same at any exposure — and depth-tested
  against the scene depth the forward pass already stores for SSR. `apps/viewer`
  turns it on, which completes milestone 1.

  **The scale is derived from the document.** `GridStyle::for_extent` picks the
  power of ten nearest `extent / 10` for the cell and fades at twenty times the
  extent, and the viewer feeds it the model's largest axis. A power of ten
  because a cell of `0.1`, `1` or `10` is a number a person can count in, which
  is what a grid is for — `3.7` gives the same line density and says nothing.

  **Verified on Vulkan only.** The wiring's pixel evidence is one RADV run; no
  golden anywhere turns the grid on, so `run-render-e2e.sh`'s Metal and DX12
  arms say nothing about it. The shader itself was checked on hardware in the
  previous slice, but `SV_Depth` on Metal and WebGPU is still compiled-and- read
  rather than executed.

  `Grid` bakes `target_format` into its pipeline at first use, so a caller
  drawing into a different format needs a second one. That matches the tonemap
  pipeline's existing assumption rather than adding a new limit.

- **Milestone 2 has landed in full** — the listing panel (`I`), the wireframe
  (`W`), runtime exposure on `-`/`=`, the normals view (`N`) and now the
  exposure slider on the `ESC` panel. What follows is what each of them left
  behind.

  The slider leaves two. **It has no keyboard of its own**: the engine owns the
  menu keys and arbitrates up, down and Enter, so left/right on a highlighted
  row would be a fourth reserved binding in `crcbl::engine` and a change to
  `MenuPump`. `-` and `=` reach the exposure whether or not the panel is up and
  the handle mirrors them, so the row is reachable without a pointer — it is the
  _handle_ that is not. Worth doing when a second sample wants a slider; not
  worth a reserved key for one. And **the groove is drawn with the UI pass's own
  rectangles**, not nine-sliced art, so it does not swap under
  `ButtonState::Pressed` the way the row behind it does; a skin would need three
  more sprites on the shipped sheet.

  Three things the wireframe left behind. Its **pixel proof runs only with a
  backend pinned** and was measured here on RADV through the _mesh-shader_ path;
  CI's lavapipe takes the indirect path, which is the arm nobody has measured —
  which is why its overlap bar is a simple majority rather than "nearly all".
  The **wireframe pipeline is never released until `destroy`**, so a session
  that pressed `W` once carries a pipeline it may never use again. And **The
  browser is untested end to end**: the designed behaviour is
  `supports_wireframe` false, one line at start-up, and a warning per press,
  whose renderer half is tested but which no browser run confirms. `crate::gpu`
  has a `UiRenderer` pass now, so the blocker is no longer the pass: it is that
  none of those listings has been written.

  The normals view leaves two of its own. Its **pixel proof
  (`gpu::tests::the_normals_view_paints_each_face_the_encoding_of_its_world_normal`)
  also needs a pinned backend** and was measured here on RADV only; CI's
  lavapipe runs it, but Metal, DX12 and WebGPU have executed the branch nowhere
  — the generated MSL and WGSL were read, not run. And
  **`RenderEffects::REFLECTIONS` contaminates it at the silhouette**: the
  fragment stage writes a zero `F0` in this view so `ssr.slang` marches nothing,
  but Schlick's grazing tail is `(1 - F0) * (1 - N·V)^5`, which is not zero, so
  a scene with an irradiance grid adds a faint environment along the edges. No
  caller hits it — `apps/viewer` requests no effects — and fixing it properly
  means teaching `ssr.slang` about the debug view, which is a second uniform and
  a second shader for a defect nobody can see.

- **Hot reload has landed and leaves two.** `crate::watch` plus `Gpu::reload`,
  driven from `Viewer::draw` — see `Viewer::poll_for_re_export` for why it is
  not in the tick.

  **Both of the exporter write patterns are covered now.** The suite used to
  write a `.glb` with `std::fs::write`, which is one `open`/`write`/`close`, and
  nothing reproduced what the settle is actually _for_.
  `a_temporary_file_renamed_onto_the_path_is_offered` grows a temp file in the
  same directory — asserting the watched path is offered nothing throughout —
  then renames onto the path. Its sibling —
  `a_document_written_progressively_in_place_is_offered_only_when_it_stops_growing`
  — holds one `File` open across eight polls and grows it. Both were red-checked
  against a removed settle and against a settle that never offers.

  **The rename prediction this entry used to carry was right**, and is no longer
  a guess: `stat` follows the path, the rename swaps a new inode under it, and
  the next poll sees that inode's stamp.

  **What is still not covered: Blender itself.** Both new tests model an
  exporter rather than being one — the chunk sizes and the poll alignment are
  chosen, not observed — so a real exporter whose write pattern differs from
  both is still untested.

  **Neither half of the stamp is individually pinned by the suite.** A stamp is
  a modification time and a length, and each covers the other's blind spot — but
  breaking `watch::stamp` to report a constant length, and again to report no
  modification time, leaves every `watch::tests` case green on Linux. The length
  half is what a coarse clock needs, and CI proved that the hard way: a test
  that leaned on the modification time moving between two writes failed on
  Windows, where the clock a write is stamped from advances on the ~15.6 ms
  timer tick and all three writes shared a timestamp. The modification-time half
  is what a same-length edit needs, and **nothing tests it** — `std` has no way
  to set a file's modification time, so a test cannot hold one still. Closing it
  means a `filetime` dev-dependency, which is a decision rather than a chore.

  **`load_and_report`'s `drew_nothing` branch is unreachable.** `model::load`
  computes the bounds from the primitives the conversion would draw, so a
  document with nothing to draw is already a `LoadError::NoGeometry` from
  `load`. The branch after it can therefore never run, and its
  `LoadError::NoGeometry(options.model.clone())` is dead. Found while writing
  the reload path — `Viewer::poll_for_re_export` has the same shape and says in
  a comment why it passes the flag on rather than hard-coding it. Not removed:
  it is start-up behaviour this slice had no reason to touch, and the
  belt-and-braces reading is defensible if `world_bounds` ever counts something
  the conversion skips.

- **`--tick-hz` now paces nothing in `apps/viewer`.** The watch was the tick's
  only consumer and `HostedGame::tick` has an empty body again, which is what
  the module's charter-exception section already claimed. The flag is still
  parsed and still sets the engine's tick rate, so it is inert rather than
  broken. Drop it from this sample's args, or keep it for consistency with the
  other samples — a decision, not a chore.

- **`FrameInfo::render_dt` has exactly one consumer.** Only `apps/viewer` reads
  it. Every other sample animates on `ticks`/`tick_dt`, which is correct for
  simulation-driven motion — but anything that should keep moving while the
  pause panel is up (a menu transition, a spinner, a throbber on a loading
  screen) wants this one, and nothing does that yet.

### The hosted seam carries no modifiers

`HostedGame::key_event`, `button_event` and `wheel_event` all hand over the key
or button and an edge, and no `Modifiers`. `ShellEvent::Wheel`'s own docs call
its modifiers load-bearing — "Ctrl+wheel is zoom nearly everywhere" — and
`ShellEvent::Key` and `ShellEvent::Button` carry them too, so the fold in
`Pending::observe` is where they are dropped.

Nothing in `apps/` binds a modifier today, which is why the field was not added
to one hook on its own: a `wheel_event` that carried them beside a `key_event`
that did not would be an inconsistency with nothing exercising it. The change to
make when a caller arrives is all three at once, and the open question is
whether it belongs on the hooks or on a `Loop::modifiers()` the game reads —
held state is what a binding actually wants, and an edge-carried copy of it goes
stale between events.

### A lost device is named but never rebuilt on

**Reported from a real machine, 2026-08-18.** An NVIDIA GeForce MX550 laptop
(hybrid with Intel UHD, nvidia 610.57.04, i915, Linux 7.1.6) failed two ways on
consecutive loads:

```
gpu error: the device reported vkAllocateMemory failed with VK_ERROR_OUT_OF_DEVICE_MEMORY
  - While calling [Device "horde"].CreateBuffer([BufferDescriptor "sprite instances"])
gpu error: readback 386.1 (command 989) could not be mapped: AbortError: Failed to
  execute 'mapAsync' on 'GPUBuffer': [Device "lantern"] is lost.
```

**Neither is a memory problem and the first is not a horde bug.** Measured on
the source: `INITIAL_RING_BYTES` is 1024, `grown` doubles by
`next_power_of_two`, `INSTANCE_STRIDE` is 64, `DEFAULT_MAX_ENEMIES` is 1500, the
four baked `.crpix` sheets total about 45 KB, `Scene::build` calls
`self.stack.clear()` every frame so instances cannot accumulate, and
`view_half_width` scales with **aspect only**, so a larger monitor does not
enlarge the tile lattice. `MemoryLocation::HostUpload` becomes plain `COPY_DST`
with writes through `queue.writeBuffer` (`MEMORY_LOCATION_USAGE` in
`gpu-replay.js`), so there is no host-visible BAR allocation and no staging
double. The reporting machine had **81 MB of 2.0 GB** in use and failed
immediately on first load. A kilobyte-scale allocation cannot exhaust that.

Both messages are the same event — the device failing — surfacing through
whichever call happened to touch it. The second one says so outright.

**The reporting half is built**, and this entry is kept for the two halves that
are not. `gpu-replay.js` watches `GPUDevice.lost`, records its `reason` and
`message` in `Replayer#lost`, and `Replayer#replay` checks that terminal state
once at the top of the loop rather than in every handler: a lost device answers
every subsequent command through `#answerLost`, naming the loss, instead of each
call producing its own downstream error about whichever corpse it touched. So
the second message above would today read as the loss it is.

**Not diagnosed:** why that machine's device dies. It is a hybrid laptop and the
demos run on the discrete GPU. Whether Chrome on the Intel UHD survives is the
cheapest next measurement and needs that machine; nothing in the tree reproduces
it, and every gate here runs on an RX 7900 XTX or on CI's software adapters.
Running Chrome with `DRI_PRIME=0` and no `__NV_PRIME_RENDER_OFFLOAD` is the way
to take it.

**Recovery is the follow-up, and it is what the platform expects.** Reporting a
loss well still leaves the demo dead. The WebGPU specification treats device
loss as recoverable and expects an application to respond by requesting a new
adapter and rebuilding its resources — it is the reason `GPUDevice.lost` is a
promise carrying a reason rather than a fatal error. So the sequence is: report
the loss with its cause (in flight), then rebuild on it.

**Note what the engine does not currently choose.** `gpu-replay.js` calls
`this.#gpu.requestAdapter()` with **no options at all** — no `powerPreference` —
so the browser picks, and on a hybrid laptop that is typically the discrete GPU.
This is deliberate as a default and should stay: forcing `'low-power'` would
move every desktop with a healthy discrete GPU onto its integrated one, which
trades a real regression everywhere for a workaround on one machine. But it
means a recovery path has a genuine decision in it — whether a **second**
`requestAdapter` after a loss should ask for something different from the one
that just died, or whether retrying the same choice is honest and a repeated
loss should surface as a permanent failure. Retrying identically risks an
immediate second loss; asking differently silently changes which GPU renders.
Worth deciding when recovery is built, not before.

### The canvas encode is gated for three demos of the seventeen

Group G in `web/tools/browser-e2e.mjs` closed the gap the sRGB bug reached a
user through: it reads a demo's own on-screen canvas through `toDataURL` and
holds the demo's flat clear colour against the byte an sRGB target holds. It is
the only check anywhere that reads engine output off the element a visitor looks
at — the probe gate's groups I and X cover both halves of the mechanism, but
every byte either compares is copied out on the GPU into wasm on a page with no
engine running.

**What remains is that only `breakout`, `flappy` and `hud` can make the claim.**
Every other demo carries no `backdrop` row, and the driver's key documentation
gives a reason for four of them: `asteroids` ends under its start menu's
full-screen scrim, `horde` tiles grass sprites over every pixel of `GROUND`,
`lantern` has no `clear_color` pass at all, and `quarry`'s flat region is
whatever `crcbl-render` clears a 3D frame to rather than a byte the sample
chose. The demos added since — `viewer`, `bracket`, `puppet`, `sparks`,
`breach`, `shard`, `orbit`, `alcove`, `sundial` and `options` — carry no row and
no stated reason either, which is a wider gap than this entry was originally
written about. So a regression that spared the three covered demos' clears and
broke only `lantern`'s tone mapping would still pass. Closing it needs a
different observable than a flat fill — the flat fill is what makes the current
check exact on SwiftShader and paravirtual Metal without a tolerance, and that
property is worth keeping rather than trading for coverage.

**But it is not a gap in coverage of the sRGB bug, and that distinction decides
whether it is worth a slice.** The canvas encode is one shared mechanism — the
configuration `web/engine/gpu-replay.js` applies for every demo — so a
regression in it cannot spare the covered demos and break the uncovered ones;
whichever demos are covered would catch it. The escape this entry names is
_lantern's tone mapping_, which is a per-demo rendering regression and a
different class of thing. So three covered demos is enough for the bug this
group was built for however many demos the site grows to, and the open half is
end-to-end output coverage in general.

That would be falsified by a demo choosing its own canvas format rather than
taking the shared one. **Checked 2026-08-24, and the answer is stronger than
"nothing does today": nothing can.** `crcbl::engine` takes the format from
`SurfaceCaps::preferred_format` and stores it in a private `SwapchainConfig`;
there is no app-facing knob anywhere, and `web/engine/gpu-replay.js` has exactly
one `context.configure` call, in `#configureSwapchain`, which every demo
reaches. Falsifying this needs new public API rather than a demo doing something
different, so the reasoning above holds structurally and needs no gate to keep
it true. (The four `Format::Bgra8UnormSrgb` literals in `apps/*/src/art.rs` are
not counter-examples: every one is inside a `#[cfg(test)]` fixture building a
sprite pipeline on the null backend, where no surface is involved.)

**What closing it properly would take**, recorded so the option is not
re-derived: comparing each demo's canvas against the engine's own framebuffer
through the sRGB transfer function, which is content-independent and needs no
flat region and no golden. It is not cheap — `crcbl-web` exports no readback to
JS (`__crcbl_web_*` covers input, audio, fetch and OPFS, and nothing reads
pixels), so it means new engine surface existing only for a test. That is why it
has not been done, rather than nobody having thought of it.

Measured, not assumed: with `surfaceCapsFor` offering only linear formats, `hud`
scores **33 of 34** with group G the only failure, while group D's "the canvas
is not one flat colour" passes on `rgb(8,8,16)` at 89.2%. The same broken build
fails the probe gate too, so neither gate is load-bearing alone.

### TOP PRIORITY — backend feature parity, enforced so it cannot rot

**The goal: every render feature works on every backend — vk, dx12, Metal,
WebGPU — with divergence made impossible to introduce silently.** `crcbl-wgpu`
was the bridge backend this goal was defined against, and it was deleted on
2026-08-21. It was never a conformance oracle: on Linux it ran Vulkan
underneath, so it was a second abstraction over the same driver rather than an
independent implementation. What it caught (`fill_buffer` non-zero) came from
its own refusal policy, not from a different GPU stack — and **Metal refused the
same call for a different reason**, since `fillBuffer:range:value:` takes a
byte, not a word. Two backends could not honour a contract the seam documented,
which is the shape this entry exists to make impossible.

**The structural problem.** Nothing connects "what the seam promises" to "what a
backend does". A feature added to `crcbl-vk` alone breaks nothing: the other
backends simply never implement it, their `Unsupported` is invisible until
something runs, and the agnostic suites only cover behaviours somebody
remembered to put there. Parity is currently maintained by attention, which is
why it has drifted.

**The numbers live in the code, not here.** This entry used to restate the row
counts and the per-kind breakdown, and they went stale inside a day — twice.
`cargo test -p crcbl-hal` computes them: `parity_blockers()` answers what is
left, and `the_parity_blockers_are_exactly_the_reviewed_list` fails when that
set changes, so `REVIEWED_BLOCKERS` in `crates/crcbl-hal/src/capability.rs` is
always the current answer. Read it there.

**Every row carries a kind.** `Divergence` has a `DivergenceKind`: `ApiAbsence`
(the API cannot express it — its reason must carry the evidence), `Unwritten`,
and since 2026-08-21 `Unrun`. Two more have come and gone — `Unclassified`, for
rows that could not be settled without hardware nobody here has, and `Declined`
— each with its own entry below saying what would bring it back.

**`Unrun` was added because the list had started lying.** `Unwritten` is
documented as "the API allows it and this crate has not written it", and after
the Metal mesh and counter-query slices all four Metal rows began "the calls
exist". The work those rows owe is not programming, it is _running_ what is
already there on hardware this project does not have — a Metal 3 Mac, a device
reporting a counter set. Collapsing that into "unwritten" makes the remaining
distance to parity read as effort when it is procurement.

It blocks parity exactly as `Unwritten` does, and the rule is unchanged: a row
leaves `DIVERGENCES` when a device has **run** the path, not when the code
compiles. `Unwritten` still describes dx12's two mesh rows, whose adapter has
genuinely never asked D3D12 for its mesh tier — and
`every_kind_describes_at_least_one_real_row` is what keeps both kinds honest.
Red-checked by moving those two to `Unrun` as well: "no divergence is classified
Unwritten, so the variant is a name with nothing behind it".

`parity_blockers()` is the query — a row on any GPU backend whose kind is
anything but `ApiAbsence`. A snapshot test fails when that set changes,
including when a kind is widened to `ApiAbsence` to make a row vanish, which its
failure message names.

**The blockers are `REVIEWED_BLOCKERS`, and this entry no longer restates
them.** That list is what stands between here and parity, and reading it is the
only way to get it right. This entry said nine, then eight; the code says
neither. `DrawIndirectCount` on Metal closed when `crcbl_mtl::indirect_count`
landed and nothing here noticed, and the `Declined` rows left the same way — so
the count has now been wrong twice for the same reason the entry itself names.

**Five contradictions were settled against the installed interfaces**, not
recall — and two of them had been recorded in this file the wrong way round:
**wgpu 30 does have mesh shaders** (`EXPERIMENTAL_MESH_SHADER`,
`create_mesh_pipeline`, `draw_mesh_tasks`), so the rows saying it exposes none
were false; and **Metal can express an indirect count** through
`executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:`, which reads its
execution range from GPU memory — it has no `countBuffer:` draw, but the count
is expressible and only the encoding is missing, so that row was `Unwritten` and
the backend's "(the Metal ICB slice)" was right where this list was wrong. It
has since closed with no indirect command buffer anywhere:
`crcbl_mtl::indirect_count` packs the argument structures with a compute kernel
and zeroes the instance counts past the count.

**The two counter-sampled query rows on Metal were the last `Unclassified` ones,
and the probe settled them** — both are `Unwritten` since 2026-08-19, and the
kind itself is gone. What follows is why they were open. Whether a device
samples at all depends on which `MTLCounterSamplingPoint` values it reports, and
whether `MTLCommonCounterSetStatistic` exists depends on that device's
`counterSets`. (The seam's half of this is settled: it asks for a sample only
where an encoder opens and closes, which is what `sampleBufferAttachments`
express.) Both need a Mac. They block parity deliberately: a guess would have
read exactly like a checked classification, and "nobody has looked" is not
"done".

**Why `Features` cannot be the mechanism on its own.** It is `bitflags`, and a
bitflag has no exhaustiveness: a backend that never sets a new bit compiles
silently, which is precisely the rot. The anti-rot property needs an `enum` and
a `match` — adding a variant then fails to build everywhere it is not answered.
`Features` stays what it is (optional capabilities a _caller requests_ at device
creation); the new enum is a different thing (seam behaviours a _backend must
answer for_), and the two should not be merged.

**The mechanism that fixes it — make omission a compile error, then a test
failure.**

1. **An exhaustive capability enum in `crcbl-hal`.** Every seam behaviour that a
   backend could plausibly not have becomes a variant — not just the big
   divisions `Features` already covers (descriptor indexing, mesh shaders,
   timestamps) but the small ones that have bitten us: non-zero `fill_buffer`,
   byte-versus-word fill, a backwards timeline signal, a second acquire without
   a present, stencil reference, indirect count.
2. **Each backend answers for every variant, through an exhaustive `match`.**
   Adding a variant then **fails to compile on every backend that has not
   declared its answer** — supported, or unsupported with a reason. That is the
   anti-rot property, and Rust gives it for free; nothing has to remember.
3. **The agnostic e2e suite drives the enum, both directions.** For each
   capability: declared supported must actually work, and declared unsupported
   must refuse with the documented error. A backend that claims a capability it
   cannot serve fails; one that quietly refuses something it claims fails too.
   This is what turns "vk-only feature" into a failing test on the other three
   rather than a silence.
4. **A parity report test.** Any capability supported by some backends and not
   others must appear on an explicit, reviewed exception list with its reason.
   Divergence stays possible — Metal genuinely has no GPU-side draw count — but
   it becomes deliberate and visible instead of accidental.

**Where this stands: the mechanism is built and steps 1 to 3 are done.**
`Capability`, `Support` and `DIVERGENCES` exist, every backend's `supports()`
carries `#[deny(clippy::wildcard_enum_match_arm)]` so a new variant fails to
compile until each answers, `crates/crcbl/tests/hal_seam_e2e.rs` drives the enum
in both directions, and `REVIEWED_BLOCKERS` plus
`the_parity_blockers_are_exactly_the_reviewed_list` is the reviewed exception
list. What is left of step 4 is the rows in `REVIEWED_BLOCKERS` itself — none of
which can be finished on the hardware available here — and step 5. The section
that used to restate them here is gone, for the reason two paragraphs above
gives.

**"In both directions" was only half true until 2026-08-20**, and it is worth
knowing how it was false, because the shape recurs. A backend that supports
everything declares everything supported, so on a capable device the suite runs
"declared supported must work" for every row and "declared unsupported must
refuse" for none — `crcbl-vk` on an RX 7900 XTX declared all 24 supported. The
refusal arm existed, was correct, and could not fire. `CRCBL_SEAM_WITHHOLD=all`
opens the device with no optional feature so that the gated rows move to the
other side; it runs as its own CI step on the vk, dx12 and Metal jobs, and it
found four mis-declarations across those three backends the first time it was
pointed at them. **A guard that cannot fire is the failure mode this whole
mechanism exists to prevent, and the mechanism had one in it.**

**Order of work:**

**Every step is done except the rows that need hardware nobody here has.** The
list is kept because it says what "done" meant, and each line now says where it
stands — an order of work that still reads as future when it is past is how this
file rots.

1. ~~Finish migrating the white-box tests to the agnostic suites~~ — done, and
   this line said otherwise until 2026-08-20. `lights`, `shadow` and
   `depth_probe` are `crates/crcbl/tests/forward_e2e/`; the seam suite,
   `draw_gen_e2e`, `forward_e2e` and `sprite_e2e` all run on vk, dx12, Metal and
   WebGPU, and `crcbl-vk`'s own suite came down from 92 tests to 55. `mesh.rs`
   was split rather than moved — see "`vk_e2e/mesh.rs` is a redesign, not a
   move" below, which also records the four tests that stayed on Vulkan and why
   each is not splittable.
2. ~~Build the capability enum and the exhaustive per-backend answer.~~
3. ~~Drive the suites from it, both directions, plus the parity report.~~
4. ~~Close the divergences it surfaces~~ — every one this list named by name has
   closed: `fill_buffer` narrowed to a zero fill and then became `clear_buffer`
   with no value at all, and the timeline-signal, double-acquire and refused
   WebGPU rows are gone from `REVIEWED_BLOCKERS`. What is left there is only
   rows that need hardware nobody here has; read the list rather than this line.
5. ~~Then delete `crcbl-wgpu` entirely~~ — **done on 2026-08-21**: the crate,
   the `wgpu-e2e` suite, both CI jobs, the registry entry, `CRCBL_GPU=wgpu` and
   the whole `wgpu` family out of the lockfile. What it left behind is below.

**What the deletion left behind is swept.** The three false justifications this
entry named by name — `crcbl-mtl`'s and `crcbl`'s `Cargo.toml` comments and
`parity_blockers`' own doc — are correct as of 2026-08-23, as is every other
present-tense mention: the last two were the headers of `bindless_probe.slang`
and `mesh_cluster.slang`, which needed a shader recompile to change at all. What
is left of the name is history, and correct as history.

**Nothing enforces that, and it is the gap worth knowing:**
`tools/check-doc-citations.sh` resolves the paths a doc cites, not the names in
its prose, so a comment naming a deleted crate is a read-and-fix sweep rather
than something a gate surfaces. A gate that could is conceivable — a deny-list
of removed crate names, checked against comments — and was not built, because a
list of the names we have deleted so far is a list somebody has to remember to
extend, which is the same failure mode one step further back.

**`naga` did not leave with it**, and notes here said otherwise twice. See "The
`crcbl-wgpu` deletion bar was already answered" in `docs/notes/backends.md` for
the owner's decision of 2026-08-21 and what it costs the lockfile.

**The coverage model afterwards:** the agnostic e2e suites own every behaviour
all backends owe, and bespoke per-backend tests keep only what cannot be
expressed there — validation and debug-layer wiring, API-quirk refusals, adapter
and limit enumeration. A behaviour sitting in a bespoke test that other backends
also owe is a bug in the split.

### After the WebGPU migration: features, then the sample that proves them

The standing pattern from the roadmap — build the feature, then ship the sample
that consumes it — put sample 05's glTF model viewer next: open a file, orbit
it, inspect it, as the asset pipeline's acceptance test and the editor
viewport's warm-up act. `apps/viewer` is built, and these are the slices of it
that are not:

- **V-F3 — UI for tools, not just a debug overlay.** Node/mesh tree, material
  and texture listing with sizes and triangle counts, a stats panel. Audit what
  `crcbl-ui` already offers before adding widgets.
- **V-F4 — asset hot reload. The mechanism is built; the demo is not recorded.**
  `crate::watch` plus `Gpu::reload` pick a re-export up — verified by hand on
  2026-08-19 against a real Vulkan device, swapping Khronos `Avocado.glb` for
  `Box.glb` under a running viewer, and the reload landed one poll later. What
  the milestone actually asks for is a **recording** of the Blender loop, and
  nobody has made one. The poll is the engine's `crcbl_assets::watch` since
  2026-10-06; a re-exported document's reload is still the viewer's own,
  rebuilding the renderer, while a texture saved again beside it reloads through
  `AssetRegistry::reload` and `ForwardRenderer::replace_page`
  (`apps/viewer/src/textures.rs`, 2026-10-06).

Then **V-S**, the sample itself, against the plan's own exit criteria: ≥90% of
the Khronos glTF-Sample-Models suite loads without crashing, unsupported
features log actionable skip messages, and the Blender re-export loop updates
live.

**The first has now been measured: 94.1%, which clears the bar.** On 2026-08-19
all 118 models in `KhronosGroup/glTF-Sample-Assets` that ship a `glTF-Binary`
variant (of 148 in `model-index.json`) were run through
`viewer --headless --frames 1 --backend vk` on an RX 7900 XTX. **111 loaded and
drew, 7 did not — and after the two fixes below it is 117.** Not automated — a
shell loop over a scratch download — so the number is a measurement rather than
a gate. A script that keeps it honest is still worth having and is not written.

The seven are three different things:

- **Five of the seven were the same defect, and it is fixed** —
  `AnimatedColorsCube`, `AnimationPointerUVs`, `CubeVisibility`,
  `LightVisibility` and `PotOfCoalsAnimationPointer`. `gltf_json` makes an
  animation channel's `node` mandatory and `KHR_animation_pointer` replaces it,
  so `serde` refused the whole `Root` over one animation channel.
  `parse_without_animations` retries with the array removed. `gltf_import` now
  reads animations into `GltfScene::clips`, so the array those five documents
  lose is a real loss — still a smaller one than losing the document. **The rate
  is now 116/118, 98.3%.**

  What that leaves is a **decision, not a defect, and it is now at least loud**.
  Those documents load and draw the base document without the extensions they
  require. `warn_unsupported_extensions` names every one — and it turns out **18
  of the 116 models that load** declare a required extension this importer
  lacks, not the four the failures exposed. All 18 were previously silent.

  **The open question is whether loading them is right at all.** The
  specification says a client SHOULD NOT load an asset whose required extension
  it lacks. This importer does, on the argument that a viewer exists to open the
  file somebody is holding and that refusing tells them less than drawing it and
  naming what is missing. The counter-argument is that a silently wrong picture
  is what a modeller screenshots and sends to somebody else. **Needs a call**,
  and the options are: keep loading and reporting (today); refuse a required
  extension outright; or a `--strict` flag defaulting to today's behaviour. The
  third costs a flag in `crate::args` and a bool threaded through `import_gltf`.

- **`SheenWoodLeatherSofa` is fixed too.** It required `EXT_texture_webp`, which
  supplies the image, so its textures had no `source` and it was refused with
  `texture 0 names image 4294967295` — `u32::MAX`, an internal sentinel leaking
  into a user's error. Such a texture is now skipped and the material keeps its
  base colour; an out-of-range source is still refused. **117/118, 99.2%.**
- **`Unicode❤♻Test` is the last one, and it is not the importer.** Verified by
  copying the same bytes to an ASCII name: it loads and draws one instance. The
  refusal is `crate::model`'s asset-key rule, which allows only letters, digits,
  `.`, `_` and `-` — so both the percent-encoded name and the decoded `❤♻` are
  rejected.

  **This needs a call.** A viewer is opened on files somebody else named, and
  non-ASCII file names are ordinary everywhere outside this repository — a
  Japanese or German asset name is not an edge case. Against that, the key
  restriction is what keeps a key from being a path traversal or a URI that
  needs escaping in the browser half. Options: widen the rule to any name with
  no path separator and no `..`; keep the rule and percent-encode on the way in
  so the key stays ASCII while the file does not; or leave it and document the
  limit in `USAGE`, which today only states the rule and not that it will refuse
  the file. The middle one looks right and is the most work.

Both halves of that have shipped: `parse_without_animations` stops one
undeserializable animation channel from killing the parse, and
`warn_unsupported_extensions` names every `extensionsRequired` entry this
importer cannot honour. What the second exit criterion still lacks is a check
that those messages are _actionable_ against real documents rather than fixtures
— see the paragraph below.

**The other two exit criteria are still unmeasured.** The skip messages are
asserted by `app::tests`' `skip_report` cases, which is the message's _shape_
and not a claim about any real document — and the run above shows what real
documents actually get. The Blender loop has been exercised with
`std::fs::write` and one manual `cp`, never with Blender.

Two things the plan settles that are easy to get wrong: the viewer is the one
sanctioned exception to the server-authoritative rule (it is a tool and
simulates nothing), and it is exempt from the `.crpix` art rule, because the
whole point is that it shows _the user's_ asset unadorned.

**DECIDED 2026-09-06 —** non-ASCII asset keys must load. glTF names are UTF-8
and a Japanese or German file name is not an edge case, so the importer is fixed
rather than the file refused: the middle option in the list above —
percent-encode on the way in so the key stays ASCII while the file does not —
which keeps the traversal and URI-escaping properties the key rule exists for.
It schedules the importer change and the `USAGE` text that today states the rule
without saying it will refuse the file.

**Not built, and it is not the importer's to build.** The refusal is
`crcbl_store::web::canonical_key`, applied by `crcbl_assets::DirSource::read`;
`crcbl_scene`'s `uri_sibling` and `apps/viewer`'s `model::load` both hit it and
neither owns it. `docs/notes/tooling.md`'s "A non-ASCII asset key is refused by
the key rule, not by the importer" has the three places the fix lands, why the
existing traversal tests survive it, and why it is its own slice (a percent
codec is a dependency decision, and no shelf model reaches the case).

### What the orbit camera left out

`crcbl_render::orbit` covers orbit, pan, zoom and frame-selected, and stops
there. What it does not do, and why:

- **No orthographic mode.** `OrbitCamera::new` panics on
  `Projection::Orthographic` rather than accepting one, because zoom under an
  orthographic projection is a change of `half_height` and not of distance: a
  controller that took one would move the eye and change nothing on screen,
  which is "not supported" arriving as "worked". An editor with a front/side/top
  view needs this, and the shape is a zoom that scales `half_height` while
  `frame` fits `radius * FRAME_MARGIN` into it with no distance term at all.
  Deferred because nothing has an orthographic viewport yet.
- **An app consumes it now.** `apps/viewer`'s `controls.rs` takes
  `&mut OrbitCamera` in its drag and wheel handlers, so it is exercised against
  a real pointer. This bullet used to say the opposite, and read as a design
  decision rather than a gap that would close on its own.
- **No sensitivity, damping or inertia.** It takes raw deltas and applies them
  immediately. Smoothing is a frame-rate-dependent filter over the same deltas
  and belongs to whatever owns the frame clock, not to the arithmetic;
  `crcbl-render`'s own `Flyer` keeps its `TURN` constant for the same reason.
  Considered and declined at this slice.
- **Pan is in fractions of the viewport height, not metres or pixels.** Chosen
  so a drag tracks the pointer at any zoom and on any window size — the
  conversion needs the field of view and the distance, which is exactly the
  arithmetic that would otherwise be copied into every app. The cost is that a
  caller holding a world-space delta has to divide by the visible height itself;
  no caller does yet.
- **Framing fits the bounding _sphere_, not the box.** A box fit would frame an
  object at one orbit angle and clip it at the next, since the box's silhouette
  turns with the camera and the sphere's does not. The price is visible air
  around a flat object viewed face-on: framing a 10 × 1 × 1 m box in a 16:9
  window leaves its corners at 0.48 of the frame rather than filling it. A
  silhouette fit that re-ran on every orbit step would be tighter and is not
  written.

### `SampleRun::simulation_advanced` is now `true` at every call site

Closing the "three sample goldens" gap on 2026-09-06 turned the flag on in
`apps/{asteroids,horde,hud}`, so all five callers of `apps/crcbl-sample-test`'s
`SampleRun` pass `true`. A field every caller sets the same way is configuration
nothing exercises. The fixture's own docs argue the other way — a new field must
be a compile error at all five call sites, and a sample whose summary carries no
simulated count would need it off.

**The question is whether a future sample can lack one.** Every one of the five
drives `crcbl::engine::Loop`, and the figure comes from the game's own
`ticks_run` rather than from the loop, so it is one struct field and one format
argument away in any of them — that is exactly what this slice added to three.
If that is always going to be true, the flag should go and
`SampleRun::screenshot` should assert unconditionally; if a non-simulating
sample is expected to join, it should stay. Not urgent: the flag is on
everywhere, so nothing is unchecked while it is decided.

### horde's golden spends its whole tolerance budget

Measured 2026-08-22 on lavapipe: `max channel delta 2` against a
`max_channel_delta` of **2**, so nothing over tolerance and **no headroom at
all**. The other three sit at 1. A lavapipe rebuild that moves one channel by
one more turns `apps/horde`'s golden red for a reason that is not a regression.

The arena's noisy grass is why — it is also why the PNG is 436 KB against 6–30
KB for every other golden in the tree. Worth deciding before it fires: raise
horde's tolerance alone, re-bless on the CI adapter rather than on hardware, or
accept the re-bless when it happens.

### The sample goldens and a stopped simulation (2026-08-22)

**Measured by emptying each sample's `Game::tick` and running its golden**, not
argued from the images.

All four samples were tested. **asteroids and horde catch a stopped simulation;
flappy and breakout did not, and now do.**

- **asteroids catches it** — the entry that stood here said it did not.
  `apps/asteroids/tests/golden.rs`'s first content claim wants a rock at
  `ROCK_AT` brighter than the space beside it, and a frozen simulation never
  moves one there, so the run panics at that assertion. The catch is incidental
  rather than designed: it is a positional content claim that happens to need
  motion, not a check of motion.
- **horde catches it too**, at `apps/horde/tests/golden.rs:258`. Like
  asteroids', the catch is a content claim that happens to need motion.
- **flappy did not, and now does.** Its picture is of a title screen that does
  not animate — frames 24, 60 and 61 are byte-identical — so a frozen build
  presented its frames, wrote a byte-identical image and passed every claim.
  Fixed by giving the summary the simulation's own tick count.
- **breakout did not either, and now does.** Same shape as flappy: a menu over a
  still field, and a private `ticks_run` the summary never carried. Its
  `tests/headless.rs` pinned `23 ticks`, which the new format still satisfies as
  a substring; that assertion was tightened to `23 ticks (23 simulated)` rather
  than left to pass on the half that cannot fail.

**The trap worth keeping, because the first fix was wrong.** The summary already
carried a tick count and asserting it did **not** catch the frozen build: that
number is the _loop's_, counting the times it called `Game::tick`, and it reads
59 whether or not the call did anything. `Summary::sim_ticks` is the game's own
`ticks_run` and is the one that goes to zero. Two quantities with one name is
what hid this, and the summary now prints both — `59 ticks (59 simulated)`.

**Still open: no sample golden is sensitive to motion in its picture.** Both now
detect a wholly stopped simulation, which is the crude case. Neither would
notice a simulation running at the wrong rate, or one advancing everything but
the thing under test, because the image is insensitive to the frame index by
construction. Closing that needs a scripted-input path into gameplay, which only
`apps/horde`'s `--prefill` has.

### What the JS mirror guards still do not reach

`crates/crcbl-webgpu/src/js_mirror.rs` now holds `gpu-stream.js` and
`gpu-reply.js` to the Rust side by value: `tag.rs`'s wire codes across three JS
shapes, and the six `crcbl_hal` bitflag tables. `probe.rs`'s state codes are
held the same way. What is left, in the order it is worth taking:

- **A textual pin is only as portable as the checkout.** The bitflag guard
  passed every Linux gate and failed `build + test (windows-latest)` on
  `f610557`, because `.gitattributes` says `* text=auto` and a Windows checkout
  hands the JS CRLF while the pin was written with `\n`. Fixed by folding in
  `lf()` rather than pinning those files to LF, so a contributor with a
  different `core.autocrlf` is covered too — but **any new textual pin over a
  checked-out file has this failure mode**, and it does not show up here.
- **Prose is not guarded and should not be.** `gpu-stream.js`'s `STREAM_VERSION`
  doc explained versions 4, 3 and 2 while the constant read 5; the reason for 5
  lived only in `tag.rs`. The value agreed, so no guard could catch it. This is
  the residue after a mirror is checked, and noticing it is the only defence.
- **`js_mirror` is `#[cfg(test)]`, so `cargo doc` resolves none of its links** —
  rustdoc does not build test code, so every link inside it is unchecked by any
  gate, and the mirror is exactly the module whose prose names items on both
  sides of the boundary.

  What this entry used to say alongside that is **no longer true and was worth
  re-checking**: the four unresolved links it named in `probe.rs` (`Support`,
  `StencilOp`) and `writer.rs` (`StencilOp`, `Self::set_stencil_reference`) are
  fixed, and the `wasm32` job does pass both flags that find them — it runs
  `cargo doc --workspace --exclude crcbl-vk --exclude crcbl-cli --target wasm32-unknown-unknown --document-private-items`
  under `RUSTDOCFLAGS: -D warnings`, which covers this crate's wasm half.
  Re-verified 2026-08-23 by running that command for `-p crcbl-webgpu`: exit 0.

### DECIDED — `data:` URI glTF needs base64, and the workspace has no decoder

The record behind this — the argument, the options and the measurements — is in
`docs/notes/tooling.md` under this heading.

**The gap.** `crcbl_scene::gltf_import` refuses a `data:` URI buffer outright
(`StorageError::Unsupported`, in the buffer-loading match), and the same holds
for images. That is **Blender's "glTF Embedded" export** — the single-file form
an artist is most likely to hand over — so it is the highest-value thing the
importer still cannot open.

**Why it is a decision rather than a task.** A `data:` URI carries its payload

**DECIDED 2026-09-06 —** option (a): the `base64` crate, with a decoded-length
bound checked before allocation. It is the ecosystem's decoder, and a `data:`
URI in a glTF file is untrusted input whose declared length must not be believed
into an allocation. It schedules the dependency, the bound and the importer path
that uses them.

### glTF reaches the renderer — what it still cannot open

`crcbl_scene::gltf_render::build_render_scene` turns an imported document into a
`SceneDesc` and instances, proved by `crates/crcbl/tests/gltf_e2e.rs` drawing
one and asserting a colour per quadrant. What a real file can still hit:

- ~~**`run-gltf-e2e.sh` is not in CI.**~~ Fixed 2026-08-20: it runs beside
  `run-tiling-e2e.sh` on WARP, lavapipe and Metal. It was the **only** runner
  named by an `#[ignore]` that no workflow invoked, so the suite had executed on
  no machine but a developer's; found by listing every
  `#[ignore = "… run <script>"]` in the tree and grepping the workflows for each
  script named. Measured before adding: it passes on radv, on lavapipe and
  through wgpu on lavapipe here. The Metal arm has no local measurement behind
  it and is the one to read first if it goes red.
- **`data:` URI buffers and images** — Blender's "glTF Embedded" export is
  exactly this, so the most common way an artist hands over a single file is one
  we skip. Probably the highest-value gap for the viewer.
- **Sparse accessors** and **`KHR_texture_transform`**.
- **The single-page limit.** Every base-colour image is resampled onto one
  square page, so a model with many large textures costs `layers x extent^2 x 4`
  on the device — a 20-texture 2048² document is roughly 335 MB. A real
  Sketchfab download will find this before anything else does.
- **Every fixture is still hand-assembled.** Nothing in the suite opens a file a
  DCC tool actually wrote, which is the sample's own acceptance test (">=90% of
  the Khronos glTF-Sample-Models suite"). Until that runs, "we import glTF"
  means "we import the glTF we generate".

### Run the WebGPU browser gates on Windows and macOS, not just Linux

**The demo gates went to all three on 2026-08-20**, so what is left of this
entry is the golden parity harness. Two of the three obstacles it listed were
already gone when they were checked rather than believed:

- "`run-browser-e2e.sh` wires Xvfb unconditionally for Linux and will need a
  per-OS branch" — **it already falls back to `--headless`** when no `Xvfb` is
  on the path, the same line the probe runner has.
- "nine of eleven scenes need more storage buffers per stage than a software
  adapter offers until the draw-args reduction lands" — **that reduction
  landed**: `crcbl-render`'s draw-argument pass binds eight now, WebGPU's
  guaranteed minimum.

And the third was cheaper than stated: the two probe jobs `needs: build` and
download the `site` artifact into `target/site`, which is exactly where
`run-browser-e2e.sh` looks, so the demo gates needed **no Rust toolchain and no
rebuild** on either runner.

**Where they were put, and why after the probe.** Into the existing
`probe-macos` and `probe-windows` jobs rather than two new ones, so nothing
re-downloads the artifact — and _after_ the probe step, because a failing step
ends a job and the probe is the older gate and the one holding this backend's
`supports()` matrix against `DIVERGENCES` in group AB. A demo must not be able
to mask it.

**The adapter is `auto` on both, and on Windows that is a deliberate departure
from the probe step above it.** Forcing Dawn onto SwiftShader while Chromium's
shared-image device stays on D3D11 is the exact cause of that job's excused
`X,Y,Z,AA` — `ReadPixels: Source shared image is not accessible`. Every demo
gate reads the canvas (group A's readback control, group D, group G), so
carrying the flag over would fail all seven for a reason already understood.
`auto` tries hardware, falls back to SwiftShader and takes the first whose
readback control passes.

**The golden parity harness went to all three the same day**, as a matrix over
`ubuntu-latest`, `macos-15` and `windows-latest` with `fail-fast: false`. It
brings a Rust toolchain, a wasm build and a native comparator to each runner —
unavoidable, because `web/build.sh` does not build `apps/render-harness` at all,
so unlike the demo gates there is no `site` artifact to reuse.

**It needed one code change, and the reason is the interesting part.**
`render-harness-e2e.mjs` **pinned** SwiftShader, deliberately: it compares
against a golden at a tolerance, so which rasteriser produced the pixels is not
a detail to leave to the machine. But Chrome's Dawn has no Vulkan backend on
macOS and therefore no software adapter at all, so a pin is not "deterministic"
there, it is "cannot run". `CRCBL_WEB_E2E_ADAPTER` now selects `swiftshader`
(the default, so Linux is unchanged) or `hardware`, there is deliberately **no
`auto`** — a harness that silently changed rasteriser would change what its
comparison means — and the driver prints which one it used.

**Measured before any of it was wired, on an RX 7900 XTX:**

| run                                        | result                       |
| ------------------------------------------ | ---------------------------- |
| harness, `swiftshader` (unchanged default) | 9/11, `ssr` and `ui` excused |
| harness, `hardware`                        | **11/11**, no excuse needed  |
| those readbacks against native vk          | **11/11**                    |

So `ssr` and `ui` are a **software-rasteriser limit, not a browser-backend
defect** — which is why the macOS leg carries no `--expect-fail` at all and is
the strongest of the three. If Metal turns out to differ on a scene, the answer
is a measured excuse on that leg, not a wider tolerance.

**Measured on the runners, 2026-08-20, run 32387226623:**

| gate                 | Linux                        | macOS                | Windows                   |
| -------------------- | ---------------------------- | -------------------- | ------------------------- |
| seam probe           | pass                         | pass                 | pass, `X,Y,Z,AA` excused  |
| golden pixel harness | 9/11, `ssr` and `ui` excused | **11/11**, no excuse | 11/11 rendered, see below |
| demo gates (7)       | all pass                     | **all pass**         | **impossible — removed**  |

**The Windows demo gates were added and taken out the same day, and the harness
diagnosed itself.** A GPU-less `windows-latest` cannot serve one at all:

```
..   control page under "hardware": adapter none, readback no adapter
..   control page under "swiftshader": adapter google swiftshader, readback rgb(0,0,0)
FAIL a known-colour clear reads back as that colour —
     tried hardware, swiftshader; none returned pixels
web e2e: this browser cannot report canvas pixels with any adapter mode;
         refusing to run the render checks, because passing them would mean nothing
```

Both modes are dead ends for different reasons — hardware has no adapter, and
SwiftShader's canvas reads back as uninitialised memory, the same
`ReadPixels: Source shared image is not accessible` that costs the probe its
four excused groups. Every demo gate reads the canvas, so there was no
configuration left to try. **This is a real gap in Windows coverage**, not
something the other two platforms make good: what goes untested there is the
demo gates' own subject — real input, touch, focus, and the canvas a visitor
looks at. What would close it in CI is a Windows runner with a GPU, or a Chrome
whose SwiftShader canvas can be read; neither is available. **Run by hand on
2026-11-02** on the Windows desktop (RX 7900 XTX, Chrome's Dawn over
`--use-angle=d3d11`, adapter `amd rdna-3`, `--headless --hardware`, main at
33fc348d): all 16 demos `pages.yml`'s macOS leg runs passed every check, from
breakout's 65 of 65 to orbit's 49 of 49, groups A to I. That is one run on one
machine, not a gate; nothing repeats it.

**The Windows harness leg works and is only slow.** Its first run was cancelled
at 45m20s having reached `11/11 scene(s) rendered and saved`, with the clock
running out inside the _native_ comparator's cargo build — a Windows runner
compiles this workspace twice, once to wasm and once for the host. Its timeout
is 90 minutes now, per leg rather than for the job.

**`--reference mtl` landed on the macOS leg**, and it is the strongest form of
the comparison anywhere in the tree. On Linux the browser renders on SwiftShader
and the reference on lavapipe — two software rasterisers, which is why `ssr` and
`ui` need excusing there. On macOS both halves are **the same Metal device**:
the harness runs at `adapter hardware` and the reference renders natively
through `CRCBL_GPU=mtl` on the machine that just drew it. Same GPU, same driver,
no committed reference between them to drift. It therefore carries **no
`--expect-fail`**, which is a claim rather than an omission: a mismatch is a
disagreement between `crcbl-webgpu` and `crcbl-mtl` on one device, and the
answer would be to read the diff artifact rather than add a name.

**`--reference dx12` on Windows is deliberately not done.** There the browser is
on SwiftShader and WARP would be the reference — two different software
rasterisers again, so it would be the weak Linux-shaped comparison rather than
the strong macOS-shaped one, and it would need its own excuse list to say so.
The golden comparison already covers that platform. Worth revisiting only if a
Windows runner with a GPU appears, which would also close the demo-gate gap
above.

The parts most likely to differ per platform are exactly the parts a browser
owns: which adapter Dawn picks, what `getPreferredCanvasFormat()` returns, the
limits an adapter advertises, and how the canvas is composited. A backend that
passes on Linux/SwiftShader is not thereby proven on Windows/D3D12-backed Dawn
or macOS/Metal-backed Dawn, which is why `pages.yml` carries `probe-macos`,
`probe-windows` and a three-platform `render-harness` matrix rather than one
Linux job.

One mistake from wiring it up is worth not repeating:

- ~~`web/run-render-harness-e2e.sh` is RED on this machine.~~ **It is not red;
  it was invoked without the argument CI gives it.** `ssr` and `ui` failing on a
  software rasteriser is the _settled, reviewed_ outcome recorded further down
  this file: the `render-harness` job's Linux and Windows legs pass
  `--expect-fail ssr,ui`, widening `Tolerance::RASTERISER` for them was
  **declined** because it would have quietly weakened all eleven scenes to
  excuse two, and `web/tools/render-harness-verdict.mjs` fails the job the
  moment either starts matching or anything else stops. Run the way CI runs it,
  `bash web/run-render-harness-e2e.sh --expect-fail ssr,ui` exits **0** here:
  `9 scene(s) drew the golden picture in a browser; ssr ui are excused here, and this run would have failed had any of them passed`.

  Kept because the mistake is worth not repeating: a bare invocation of this
  script reports `FAILED 9/11` and reads exactly like a regression, and the
  numbers it prints (`ssr` 25 611 differing pixels, `ui` 3 872) are the expected
  ones rather than evidence of drift. **Do not go looking at those diffs as if
  they were unexplained, and do not widen a tolerance to make them green** —
  that is the decision that was already taken and declined. The macOS leg
  carries no excuse list and gates all eleven, which is what keeps this a
  rasteriser limit rather than a backend defect.

### The office PC's `VK_ERROR_OUT_OF_DEVICE_MEMORY` — seen on `crcbl-wgpu`, never fixed

On a dual-GPU laptop the web samples flood the console with
`vkAllocateMemory failed with VK_ERROR_OUT_OF_DEVICE_MEMORY`, and in `breakout`
**every** allocation the frame makes fails, cascading into invalid buffers,
textures, bind groups and command buffers until nothing renders.

**It was the `wgpu` backend, not `crcbl-webgpu`.** The log says
`opened the wgpu GPU backend` / `crcbl_wgpu::errors`, and at the time it was
captured the deployed site was still the default `wgpu` build. **The site now
deploys `crcbl-webgpu`**, and `crcbl-wgpu` was deleted on 2026-08-21, so the
wgpu failure itself was never fixed and now cannot be. The live question is
whether that machine fares any better on the backend that is deployed — worth
asking the reporter to retry. It is recorded only because of what it says about
the machine and about our own robustness.

**It is not an allocation-size problem, and the earlier guess that it was
`ArrayPages` allocating a large fixed texture array was wrong.** The failing
allocations are tiny — `ball staging` is 1536 bytes, `bricks staging` 4096,
`ui glyph atlas staging` 9984 — and they fail on a card reporting 14 MB used of
2.0 GB. When a 1.5 KB buffer cannot be allocated, the heap being asked for is
not the one with the free memory: the plausible causes are the dGPU (an MX550 on
a PCIe 1.0 x4 link, parked in P8) being unable to serve allocations in that
state, or Dawn selecting a device or memory type that has nothing available.
Chromium holds GPU processes on **both** the MX550 and the Intel UHD, so which
one Dawn opened is still unknown — the engine logged the adapter name as empty
(`wgpu adapter ""`, type `Other`), a real gap in its own right: a bug report
from a user cannot say which GPU produced it. That was observed on `crcbl-wgpu`;
whether `crcbl-webgpu` names the adapter it opened is unchecked.

**What this is worth acting on:**

- **Answered on the office laptop itself, 2026-10-21** (Intel RPL-U + MX550,
  Arch, Hyprland, Chromium 155, a local `web/build.sh` site, breakout): the old
  failure does not reproduce on `crcbl-webgpu`, and what does fail is
  Chromium's. Out of the box Chromium grants no WebGPU adapter here ("No
  available adapters"), so the demo shows its no-WebGPU banner. With
  `--enable-unsafe-webgpu` alone it grants SwiftShader and breakout runs, no
  errors. With the gates' `hardware` flags
  (`--enable-features=Vulkan --use-angle=vulkan`) under Wayland ozone, which
  Chromium itself logs as "not compatible with Vulkan", Dawn takes the MX550 and
  Chromium's shared-image code fails `Error creating wgpu::Texture` on every
  frame: the canvas reads back black and the demo never ticks. Adding
  `--use-webgpu-power-preference=default-low-power` keeps Dawn on the iGPU the
  compositor uses, and `web/tools/browser-e2e.mjs` then passes all 65 checks,
  the sRGB clear included (rgb(10,10,15) over 24.4% of the canvas against the
  15% owed). Recipe: headed inside headless sway, with a copy of
  `wayland-e2e-sway.conf` adding
  `for_window [app_id="chromium"] floating enable`, and
  `CRCBL_WEB_E2E_HEADED=1 CRCBL_WEB_E2E_ADAPTER=hardware CRCBL_CHROMIUM_FLAGS="--ozone-platform=wayland --use-webgpu-power-preference=default-low-power"`.
  Without the floating rule sway tiles the window and the clear check fails on
  4.4%: the viewport, not the encode. crcbl calls `requestAdapter()` with no
  `powerPreference`, so it takes the browser's default either way; passing the
  presenter's preference through was considered and not done, since a game
  asking for `HighPerformance` would then pick exactly the device that fails
  here.
- **The failure mode is recorded, and the surviving backend does not share it.**
  `crcbl-wgpu` surfaced these through `crcbl_wgpu::errors` and `crcbl::web`'s
  `gpu error`, which was better than silence — but the engine kept running for
  minutes with invalid textures and empty bind groups, rendering nothing. An
  unrecoverable device error at start-up should stop and say so. `crcbl-webgpu`
  does: `WebGpuDevice::take_error` drains a real queue fed by the browser's
  `uncapturederror`, and `Gpu::acquire` calls it each frame and stops recording
  once it answers.

**Not the bug:** the `MaxListenersExceededWarning`, `ObjectMultiplex`,
`app-init-liveness` / `background-liveness` and `Extension context invalidated`
lines come from `contentscript.js` / `inpage.js` — a MetaMask content script
injected into the page. Unrelated to crcbl.

### The sRGB encode is still unproven on Metal's presented path

The swapchain now must offer an sRGB format and `preferred_format` must pick it,
asserted on every backend, and the clear test asserts the encoded bytes exactly.
dx12's flip-model path, where a linear back buffer takes its encode from an sRGB
render target view, is now covered: `crcbl-dx12`'s
`a_windowed_swapchain_presents_paces_and_resizes_on_a_real_hwnd` copies a clear
back and asserts the encoded bytes (a view without the cast reads the linear
ones; checked on CI with that mutant). **Metal is the gap left:** `crcbl-mtl`'s
`CAMetalLayer` path versus its offscreen ring is the same shape, and every GPU
suite there presents offscreen. A windowed harness exists only on vk
(`tools/run-samples-windowed.sh` and
`crates/crcbl-shell/tests/run-{x11,wayland}-e2e.sh`); the dx12 test is the
template for a Metal one, which needs a Mac with a window server.

### The seam audit — where the seam is not backend agnostic

Found by auditing `crcbl-hal` against every backend's implementation, after the
rule was stated: anything on the seam that cannot work on all backends gets
refactored. Each entry below was checked in at least two backends' code. Ranked
by how badly it misleads.

**1. `StencilState::reference` — FIXED, and the exercise that missed it is the
lesson.** The field is off the seam and `set_stencil_reference` is the only
channel. What is worth keeping: `exercise_stencil_reference` **already read back
the reference that took effect** — it just bound the pipeline _first_, so a
bind-time clobber was invisible and every backend passed. One moved line makes
it catch the divergence. A guard can be present, correct in what it asserts, and
still ordered so it cannot fail.

Still unobserved: the _initial_ half of the rule — that a pass which never calls
`set_stencil_reference` draws against `INITIAL_REFERENCE`. It needs a second
pass in one command buffer with the plane cleared to that value and no call at
all, which `Raster::render` cannot express because it opens the pass itself.

Original finding, for the record:

**A silent 2-versus-2 divergence, and parity could not see it.** `crcbl-vk`
declares `STENCIL_REFERENCE` dynamic _unconditionally_ ("a pipeline that baked
it would make that call a no-op"), so the pipeline's value is dead and an
earlier `set_stencil_reference` survives a bind. `crcbl-webgpu` drops the field
in its writer, same result. But `crcbl-dx12` re-applies `OMSetStencilRef` at
every bind from `GraphicsPipelineEntry::stencil_reference`, and `crcbl-mtl`
calls `setStencilReferenceValue` the same way — both _overwriting_ what the
encoder set. So `set_stencil_reference(0x80)` followed by binding a pipeline
declaring `reference: 0` **draws with 0x80 on two backends and 0 on the other
two**, and `Capability::StencilReference` is `Support::Yes` on all four, so the
parity report is green. Verified by reading all four.

The fix follows the rule: `StencilState::reference` is a Vulkan/D3D12
static-state artefact — WebGPU and Metal have no such pipeline field — so it
comes off the seam, `set_stencil_reference` becomes the only channel, and the
seam states that a pipeline bind does not disturb it. `crcbl-render` never sets
it, so the blast radius is the backends and the tests.

**2. `Limits::max_bind_groups` with `max_push_constant_size` — ADDRESSED, and it
turned up a real bug.** The contract now says what is actually promised: each
field bounds the one quantity it names, and a descriptor respecting every field
may still be refused because three backends spend several of them from one
budget — D3D12's root cost, Metal's argument table, WebGPU's per-stage caps. The
numbers were deliberately **not** made conservative: a caller using no
descriptor tables really can spend D3D12's whole root signature on push
constants, and under-reporting would take that away to make a sentence true.

`a_pipeline_layout_at_every_reported_ceiling_is_served_or_refused_by_name` in
the seam suite now asks every backend for a layout at its own ceilings and
accepts only success or `InvalidDescriptor` — never a panic, another variant, or
a silent acceptance the API underneath rejected.

**The bug it found:** `crcbl-wgpu` had no `max_bind_groups` guard at all, so an
over-count reached `wgpu`, which files a validation error and still returns an
object — `Ok` plus a poisoned layout. Fixed.

**Still open, and it is a seam-shape call rather than a fix:** a caller cannot
ask "will this layout fit" without building it, so a renderer wanting a fallback
must construct both. A `Device::can_create_pipeline_layout` verb or a cost model
would answer it; neither was built. **And the refusal arm of
`a_pipeline_layout_at_every_reported_ceiling_is_served_or_refused_by_name` runs
on nothing:** on a capable device every layout at the reported ceiling is
served, so the assertion only ever exercises its accepting side. That was
noticed because `crcbl-wgpu`'s new `max_bind_groups` guard had no standing test
of its own — its reachability was shown by a temporary edit rather than by a
check that stays — and the crate went on 2026-08-21 while the gap in the seam
test did not.

Original finding: `Limits` documents each field as "a hard ceiling the backend
guarantees". That is Vulkan's model. D3D12 leaves `max_bind_groups` at the floor
of 4 because the number does not exist there — `D3D12_MAX_ROOT_COST` bounds the
whole signature, and what a set spends depends on its contents — while reporting
the _entire_ root signature as `max_push_constant_size`. A layout inside both
reported limits can still be refused by `root::place`. Metal has its own shared
budget in `argument::plan`, and WebGPU caps per-stage binding counts, which the
seam has no field for at all. Vulkan is the only backend where the independence
assumption holds.

**3. `Limits::max_draw_indirect_count` — the same field means three things.** A
device fact on Vulkan, the type's ceiling on D3D12 (`u32::MAX`, argued), and a
deliberate policy budget of 8 on Metal. Honestly documented and enforced in
each, so this ranks last — but a caller sizing work off it portably will size
very differently per backend.

**Two smaller things, recorded so they are not rediscovered.**
`crcbl-hal/src/query.rs`'s "a backend without the feature returns zeros from
`query_results`" is unreachable — `create_query_set` refuses, so no caller can
hold a handle to ask with. And `Capability::OcclusionQuery` was unfalsifiable
everywhere, which turned out to be worse than unfalsifiable — the read returned
`[0, 0]`, which for this query means "nothing was visible". Closed 2026-09-06:
`create_query_set` refuses the kind on every backend. See
`docs/notes/backends.md`, "SHIPPED — occlusion queries are refused at the seam".

**Checked and genuinely uniform**, so not concerns: `MemoryLocation`, the
stencil read/write masks, push-constant alignment, `present_id`
non-monotonicity, `PolygonMode::Line`, `DepthClamp`, `SamplerAnisotropy`, and
the no-op present verbs (decided deliberately, with the caller handed a feature
bit to check).

**DECIDED 2026-09-06 —** there is no pre-check verb:
`can_create_pipeline_layout` is not added, and construct-and-refuse remains the
contract. Neither Vulkan, D3D12 nor WebGPU offers a fit query, so a seam verb
would be answering a question no backend can be asked. Closed; nothing is
scheduled.

### Metal's query rows: one of the two reasons is now retired

`Limits::timestamp_period_ns` is gone — the seam returns nanoseconds and each
backend converts. That **retires one of the two reasons** `crcbl-mtl` gave for
refusing `TimestampQuery`: reporting the flag no longer obliges a tick period
Metal cannot produce, since an implementation would correlate at read time and
owe the seam nothing it cannot measure.

What remains is real and unchanged: this backend builds **no
`MTLCounterSampleBuffer` at all**, and the CI Mac advertises **no
`MTLDevice::counterSets`** to build one from. So the rows stay, and no
capability was flipped inside the refactor — deliberately, because quietly
closing a parity row inside unrelated work is how four rows came to read closed
while running nowhere earlier today.

**What would close them**: write the counter sample buffer, then the rows become
`NotOnThisDevice` here rather than divergences — eight rows to six. It cannot be
verified on the hardware this project has, which is the whole of the remaining
argument.

One asymmetry the removal forced into the open and left there:
`resolve_query_set` copies ticks GPU-side with nothing to multiply by, so its
destination holds device units while `query_results` returns nanoseconds. Both
calls now say so. A seam that wanted symmetry would have to convert in a shader.

**The blocker count in this entry is stale** (re-checked 2026-09-06):
`REVIEWED_BLOCKERS` in `crates/crcbl-hal/src/capability.rs` holds six rows — two
`Dx12` and four `Metal` — not eight, and
`the_parity_blockers_are_exactly_the_reviewed_list` is what keeps that honest.
The reasoning above is unaffected.

### The Metal mesh slice is written and has never executed (2026-08-20)

`crcbl-mtl` builds `MTLMeshRenderPipelineDescriptor` and records
`drawMeshThreadgroups:` and its indirect form. **No Metal 3 device has run a
line of it**, so it reports no `Features::MESH_SHADER`, `supports` still answers
`Support::No`, and both Metal mesh rows stay in `DIVERGENCES` and
`REVIEWED_BLOCKERS` — `parity_blockers()` is still six. Only the rows' `why`
text changed: the obstacle moved from _unwritten_ to _unrun_.

**CI cannot close this.** The macOS runner's device answers `false` to
`supportsFamily:MTLGPUFamilyMetal3`, so the gate refuses before anything runs.
It needs a real Metal 3 Mac.

**The checklist for whoever has one**, in order:

1. `cargo test -p crcbl-mtl` on the Mac — the macOS-only device tests compile
   and have never run against this code.
2. Add a device test shaped on `crcbl_dx12`'s
   `a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible`:
   draw `mesh_shader.slang` with and without `taskMain` and assert the tint
   kills red. Use `ShaderStages::ALL`, not `MESH` — `check_entries` still
   refuses a mesh-visible layout while the flag is unreported.
3. **Settle the depth-only question.** Apple's header says the mesh descriptor
   needs either a non-nil `fragmentFunction` or `rasterizationEnabled = NO`; the
   classic descriptor carries no such sentence. A nil fragment function is
   passed through deliberately, because obeying it literally would make
   `crcbl-render`'s shadow and prepass mesh pipelines write no depth. If
   `newRenderPipelineStateWithMeshDescriptor:` rejects it, that is a design
   decision to bring back here.
4. Confirm the draws actually draw, and that the indirect form reads three words
   at the offsets `plan_mesh_indirect` computes.
5. Re-verify the argument-table indices on hardware. The layout fix makes them
   match the committed MSL by inspection; nothing has executed it.
6. **Then** report the flag, switch `supports` to `gated(…)`, delete both
   `DIVERGENCES` rows and both `REVIEWED_BLOCKERS` rows, and
   `the_parity_blockers_are_exactly_the_reviewed_list` goes from six to four.
7. Expect a golden re-bless: reporting the flag moves every Metal device onto
   `GeometryPath::MeshShader`.

**`crcbl-mtl`'s Metal index rule is sound only over a complete layout.** It
computes an index by counting the layout's same-table entries below a binding;
Slang counts the _module's_ declarations. Those agree only when the layout is
the shader's whole declaration set. **No arithmetic recovers from an incomplete
one** — the obvious candidate (binding minus other-table bindings below) was
checked against the real numbers and survives omitted buffers while breaking
texture indices (`shadow_atlas` moves from `texture(1)` to `texture(3)`). So the
invariant lives in the caller, guarded by
`the_mesh_layout_declares_the_same_bindings_with_and_without_a_task_stage`.

**Considered and declined: a "paravirtual" device-name gate on mesh support.**
There is no measurement behind it here — CI's device already answers `false` to
Metal3 — and a gate that fires on nothing is a check that proves nothing.

**One refactor worth a reviewer's eye.** Sharing the raster path's target checks
with the mesh path moved the per-target depth/stencil-format refusal _earlier_
in `create_graphics_pipeline`, ahead of entry-point resolution. A macOS test
asserting precedence between those two errors would flip. Judged unlikely and
the cleaner factoring kept; it compiles under the darwin gate and no macOS test
has run.

## D3D12 registers follow the binding number: what the change left (2026-09-22)

**DXIL cannot be regenerated byte-for-byte on Windows.** The Windows `dxc` build
embeds `1.9.0.5402` where the pinned Linux one embeds `1.9.0.1`, so its
containers are correct (identical `PSV0` register tables) and still fail
`compile-shaders.sh --check`. The `shaders` CI job now regenerates the tree with
the pinned tools after a failed check and uploads it as the
`regenerated-shaders` artifact; the register change took its DXIL from there
(run 35711348432). A Windows developer editing a shader pushes to a branch,
dispatches CI, and commits the artifact's `dxil/` and `spirv/manifest.txt`.

**Coverage the register change left, stated plainly.** `crcbl_dx12`'s
`renderer_registers` gate builds `ForwardRenderer` on three device shapes,
`SpriteRenderer`, `UiRenderer` and `Grid`, and on each shape also the pipelines
the renderer makes only on demand, each through its public call: the probe
gather (`with_scene` with `ProbeUpdate::EveryFrame`), `probe_capture` and
`probe_octahedral` (`capture_probe_visibility` over a placed cube), `debug_draw`
(a segment and `begin_frame` with `r_debug_draw` on, which is why `crcbl-dx12`
takes `crcbl-console` as a dev-dependency) and `skinning` (`Skinning::new` on
the renderer's vertex pool). Its vacuity check names each by pipeline label. The
grass pipelines, `grass_gen`'s wind bindings included, were already covered:
`ForwardRenderer::new` builds them. **Still not covered: `wind.slang`'s compute
pipeline.** `crcbl-render` never builds it; its only caller is
`crates/crcbl/tests/render_e2e/wind.rs`, which defines its own layout, so that
layout is compared with the container only by `crcbl_dx12::pipeline` on a D3D12
device. Its container is still held to its SPIR-V's bindings by `dxil`'s
`every_container_declares_each_resource_at_its_binding_and_set`. Covering it off
a device means moving that layout somewhere both crates can reach, which waits
for a renderer-side wind pass to exist.

## D3D12 mesh shading (shipped 2026-10-28), and older backend records

D3D12 reports `MESH_SHADER` and `TASK_SHADER` where `MeshShaderTier` is at least
1 and the shader model 6.6 (`RawCaps::mesh_shading`), on hardware and WARP, and
the `MeshShading`/`TaskShaderStage` divergence rows are gone. What it took:
devices granting only what they asked for (`DeviceDesc::granted`),
`null_pixel.slang` standing in for a mesh pipeline's null pixel shader on WARP,
and `precise` on the vertex outputs both geometry stages compute. The September
investigation is in `docs/notes/backends.md` under _DEFERRED — dx12 mesh
shading_; the frustum fault it recorded on the RX 7900 XTX did not survive the
tree changes since. What is left:

- **The mesh path is slower than IndirectCount on the RX 7900 XTX, on both APIs
  (measured 2026-10-28).** Lantern at 1920x1080, three mirrored runs per side,
  `--force-geometry`: Vulkan's GPU frame 1.300 ms on IndirectCount against 1.363
  on the mesh path (+4.8%; depth prepass +45%, shadow +85%, forward +2.4%);
  D3D12 level (1.423 against 1.415; depth prepass +60%, shadow 36% faster). The
  sandbox's stress grids on D3D12, four mirrored runs: GPU frame +7.3% on
  `lights-fit` (shadow +57%, depth prepass +55%, forward +10.6%), +7.5% on
  `area-lights-fit`, +5.7% on `instances`. The depth-only passes are the common
  cost. Being worked on. **Tried and declined (2026-10-28): position-only depth
  twins** (`depthMeshMain`/`amplifiedDepthMeshMain`, loading positions alone and
  writing only `SV_Position`, as the vertex path's `depthVertexMain` does).
  Sandbox, four mirrored pairs, against the same tree without them: Vulkan depth
  prepass +13–16% and shadow +7–9% slower, D3D12 1–6% faster, the frame within
  1% either way. So the drivers already drop the unused outputs, and the cost is
  not what the mesh stage loads or writes. The diff is not kept; the shape was a
  `ClusterDraw` helper shared with `emit_cluster` and a `DepthVertex` output.
  **What the driver compiled them into** (`CRCBL_VK_SHADER_STATS=1`, lantern,
  Vulkan, AMD 25.10.36): the mesh path's depth stage 23 VGPRs, 65 SGPRs and 1.5
  KB of LDS, the vertex path's depth stage 23 VGPRs and 38 SGPRs; the colour
  pass's geometry stage 60 VGPRs and 8 KB of LDS on the mesh path against 50
  VGPRs, and the same 184-VGPR pixel stage on both. Nothing there limits
  occupancy, so the cost is in how the work is spread (per-cluster workgroups,
  vertices shared between clusters transformed once each, the task stage), not
  in the shaders' size. The task stage reports as a `cs` executable with zero
  registers, which is the driver's answer and not one to read as free. **On
  Vulkan the task stage is the cost; on D3D12 it pays.** Lantern, three rotating
  rounds, the device asked for the mesh path without `TASK_SHADER` (a local
  switch, not kept), so the un-amplified `meshMain` drew: Vulkan shadow 0.026
  (IndirectCount) / 0.048 (with the task stage) / 0.030 ms (without), GPU frame
  1.299 / 1.360 / 1.310 ms, so nearly all the gap is the task stage; D3D12
  shadow 0.061 / 0.039 / 0.151 ms, frame 1.423 / 1.423 / 1.580, so there it
  earns its place. **Tried and declined: 64 task lanes** (`TASK_LANES`, half the
  task workgroups): Vulkan unchanged (frame 1.363 → 1.363 ms), D3D12 0.9%
  slower. So the Vulkan cost does not scale with task workgroups; a fixed cost
  of AMD's task stage per draw is the reading, not measured. Lantern draws no
  cluster DAG, so dropping the task stage there loses nothing; on a scene that
  has one, `meshMain` draws every level, so going without it is not a general
  answer. Options not tried: a profiler (Radeon GPU Profiler, not installed
  here) to see where the task stage's time goes, and fewer task calls per frame
  than one per partition per pass.
- **Metal still reports its adapter's features verbatim.** D3D12 and Vulkan
  grant only what a device asked for; `MetalDevice::open` keeps `record.caps`
  whole, so a Metal device opened without a feature still reports it. Changing
  it is `DeviceDesc::granted` there too, plus its tests asking for what they use
  (as `crcbl-dx12`'s `desc` asks for `Features::all()`); not done because only
  CI runs Metal.
- **`precise` reaches SPIR-V and DXIL only.** Slang drops it for WGSL and MSL,
  so the two geometry stages could still contract their outputs differently
  there. Not seen: the cross-path comparisons pass on Metal and WebGPU. Its
  cost, measured as forward p50 against the commit before it (sandbox, release,
  1920x1080, mirrored pairs): none on the RX 7900 XTX on either API (within
  0.7%); none on Intel RPL-U's ANV (IndirectCount; `lights-fit` 8.030 → 7.965
  ms, `area-lights-fit` 18.553 → 18.541, `instances` 4.006 → 4.031) or the
  NVIDIA MX550 (mesh path; 2.547 → 2.549, 7.227 → 7.235, 1.734 → 1.732), every
  pair of ranges overlapping (the office session's runs, 2026-10-28).
- **The seam suite still does not drive a mesh draw.**
  `crates/crcbl/tests/hal_seam_e2e.rs` maps both capabilities to
  `Exercise::Unexercised(NEEDS_MESH_ARTIFACTS)`, so their `Yes` is declared
  there and proved by the render, mesh and `crcbl-dx12` device suites instead.

### quarry (S4C): what is left is the skinned case and two reviews

The phase table's S4C row asks for "meshlet clusters, QEM cluster LOD, and all
three `GeometryPath` values on one dense scene", gated by "golden frames per
`GeometryPath`; three-way comparison recorded; no LOD popping on any path".

**Milestones 1, 2 and 3 shipped**, all measured in `apps/quarry/tests/device/`
on an offscreen context — the face bakes into meshlet clusters and draws; it
coarsens into a QEM DAG whose cut mixes levels; the fixed dolly shows detail
arriving as the camera closes without popping; and all three geometry paths draw
it, forced by subtracting features from one adapter.

**What is left, and it is what makes the gate rather than the milestones:**

- **The goldens are committed and the window is built.** Six images —
  `apps/quarry/tests/golden/`, one per `GeometryPath` at each end of the fixed
  dolly, at `MIXING_BUDGET` where the paths genuinely disagree. Blessed on an RX
  7900 XTX and verified on lavapipe locally at a max channel delta of 1, nothing
  over `Tolerance::RASTERISER`, so the runner that gates them agrees with the
  machine that made them.

  The window is `apps/quarry/src/{app,args,gpu,menu}.rs` and it flies **the
  goldens' own dolly**: `crcbl_quarry::camera` owns `dolly`, and
  `tests/device/harness.rs` re-exports it rather than keeping a copy, so the two
  cannot drift. The six goldens are bit-identical across that move — 0 pixels
  differ on all six, verified against a pristine clone of the commit before it.

  **No real window has ever been opened.** This machine has no display session
  the work could rely on, so every path was exercised headless and through
  `HeadlessShell`. That is a coverage gap, stated as one: the swapchain, resize
  and present path of a windowed quarry run is unverified.

  **The window and a golden share the camera but not the light.**
  `tests/device/goldens.rs` pins its own sun so a change to the engine default
  fails there instead of silently re-blessing six images; the window takes
  `DirectionalLight::default()`. A reviewer holding a screenshot against a
  committed golden is comparing two different lights, and `gpu::sun` says so.

  What is still owed is the human-reviewed three-way comparison written down
  here.

- **The generator's golden is a digest; the seam review is not done.** The exit
  criteria pair "golden meshes prove the generator is deterministic" with "the
  seam review is recorded with the content it was done against", and only the
  first half is met. `the_face_digests_to_the_number_it_was_blessed_against`
  folds the face's positions, normals and indices through
  `crcbl::core::rand::hash_u64` over a defined encoding and compares against a
  committed number, which is what a golden mesh is _for_ — catching a change —
  at a size a reviewer can diff.

  It replaces nothing: `the_same_size_gives_identical_geometry` still asserts
  purity within one process, and that was all there was. Two calls agreeing
  proves the function is pure, and stays true after someone changes `height_at`,
  the hash it folds, or either constant.

  **The seam review is the half a test cannot do.** UV and normal seams held,
  material boundaries preserved through collapses — the criteria ask for a human
  to look and for what they looked at to be written down. The content is
  `quarry_face(CELLS)` and `quarry_tile`, and nothing here has been reviewed by
  eye.

- **The three-way comparison is measured, and a human still owes the looking.**
  `the_three_paths_committed_goldens_agree_at_both_dolly_stops` compares the
  committed goldens against each other at `Tolerance::RASTERISER` — no device
  needed, because the images are in the repository, so any reader can reproduce
  the number rather than only a machine with a mesh stage. Measured 2026-08-20
  on the blessed set:

  | stop  | mesh-shader against either indirect path     |
  | ----- | -------------------------------------------- |
  | start | 233 px differ (0.47%), max channel delta 118 |
  | end   | 0 px differ                                  |

  The two indirect paths are identical to each other at both stops, which is
  expected: they run the same per-instance selection through different draw
  machinery.

  **The difference is at the far stop, not the near one, and that is the
  interesting half.** Standing back, screen-space error varies most across a
  face that recedes 180 m, so per-cluster selection has the most to disagree
  with per-instance selection about; inside the quarry everything is at the
  finest level and all three draw the same triangles. A reader expecting the gap
  to grow with proximity has it backwards, and so did I.

  What is still owed is the _review_: 233 pixels at a max delta of 118 is a real
  silhouette difference, and whether it reads as "the same scene at the same
  budget" is a judgement no tolerance makes. The images are
  `apps/quarry/tests/golden/`. The table itself lives in `docs/notes/samples.md`
  under _quarry (14): measured_, moved there from the deleted plan.

- **The LOD tint and the screen-error heatmap are both built.**
  `ForwardRenderer::set_lod_view` tints each cluster by the DAG level it was
  decimated to; `set_heatmap` shades it by the projected error the selection
  judged it on. Both are mesh-path only and both assert the indirect paths draw
  flat, which is not a seam gap — per-cluster error exists only where selection
  is per cluster.

  **The heatmap cost more than this entry predicted.** It said "one binding and
  one scalar". It was one binding and _four_ scalars, plus an unread mirror:
  - Binding 22 is `AMBIENT_OCCLUSION_BINDING` and 23 is `PROBE_TABLE_BINDING`,
    both declared by `mesh.slang`'s `fragmentMain` — which **is** the mesh
    pipeline's fragment stage, so both are in that layout. `tables` went to 24.
  - `crcbl-mtl` numbers a Metal buffer by counting the layout's entries below
    it, so `mesh_cluster.slang` also needed an unread mirror of `probes` at 23
    or `tables` would land one index low. The evidence is the artifact rather
    than the argument: `msl/mesh_cluster.metal` takes `tables [[buffer(19)]]`.
  - `pixels_per_unit` and both budgets went into `FrameUniforms` as a trailing
    `lod_params`; `level_groups_at` went into `ClusterDrawConstants`.

  **The WebGPU ceiling question that entry left open is closed.**
  `crcbl_hal::check_portable_storage_buffers` sums only `VERTEX`/`FRAGMENT`/
  `COMPUTE`, and the new row is gated on `emit.is_mesh()`, so the raster layout
  — which the code says sits _at_ the ceiling with no headroom — is untouched.

  **Coverage gap: the heatmap has been looked at on one device only.** The three
  budget frames were rendered and reviewed by eye on an RX 7900 XTX — flat
  indigo at 1px, a teal/yellow contour at `MIXING_BUDGET`, flat blue at
  `COARSE_BUDGET`, cold at both ends by different routes. The device test's bars
  (`HEATMAP_MESH_COLOURS`, `HEATMAP_FLOOR_COLOURS`, `HEATMAP_LUMA_GAP`) are set
  well inside those measurements so a driver quantising the ramp differently
  still passes, but **the lavapipe numbers are a prediction, not a
  measurement**, and the browser has never been looked at — WebGPU never takes
  the mesh path, so the page draws the same flat grey the tint does there.
  Argued, not seen.

- **`ForwardRenderer::set_lod_error_budget` validates nothing.** `--lod-budget`
  refuses a non-positive or non-finite value; the setter takes any `f32`, and
  `heat_tint`'s `RAMP_FLOOR` is the only thing stopping a zero or negative
  budget reaching a colour as an infinity or a NaN. Not fixed: tightening the
  setter is an API decision, and an orthographic camera legitimately writes
  negative infinity through the same field.

- **Milestone 4: the tiling case and the Pages demo are done, the skinned one is
  not built.** `crcbl_quarry::tile` is the modular wall piece, and two tiles
  decimated independently still meet — asserted bit-for-bit. **The skinned prop
  is still unbuilt, but no longer blocked**: the sample wants "skinned weights
  carried through collapses", and the engine's skinning arrived after this was
  written — `crcbl-render`'s `skinning` module, `crcbl-scene`'s
  `gltf_import::skins`, `crcbl-anim` and `apps/puppet`, gated by
  `a_skinned_cube_draws_the_pose_its_palette_asks_for` and its mesh-stage twin
  in `crates/crcbl-vk/tests/vk_e2e/skinning.rs`. What remains is quarry's own
  half: carrying weights through a collapse in `crcbl-scene`'s simplifier, which
  nothing does.

  The browser demo is `/demos/quarry/`, and it satisfies the last exit
  criterion: it draws through `GeometryPath::IndirectPerBatch` — measured on the
  page, not predicted — with `BindingModel::ArrayPages`, at a recorded 1px
  budget, and the heartbeat names the path it took. 34/34 in the browser gate on
  SwiftShader and on an RX 7900 XTX. `CameraMode::Dolly` is what the page opens
  on, because a page holding one still frame is not a demo and gives the gate no
  quantity that moves under the simulation's own steam.

  **Three coverage gaps in that gate, stated rather than implied:**
  - The `waiting` row's `geometry: IndirectPerBatch` half **cannot be
    red-checked**. A page has no `--force-geometry`, so there is no way to make
    the browser resolve a different arm and watch the assertion fail. Its
    `tick: 60` half is red-checkable and was checked.
  - **The LOD-view tint has never been looked at in the browser.** The page says
    it reads as one flat colour there, which follows from per-instance selection
    having no per-cluster level to tint by — but that is an argument, not a
    frame anybody saw.
  - quarry has **no `backdrop` row** in `EXPECTATIONS`. Its flat region measured
    `rgb(24, 32, 48)` over 22% of the canvas, but that is `crcbl-render`'s clear
    rather than a constant this sample owns, so the sRGB-encode check group has
    nothing of quarry's to assert against.

- **The draw-count split is recorded and the answer is degenerate.**
  `ForwardRenderer::cull_stats` carries both numbers out of the frame, and
  `all_of_the_reduction_is_cluster_culling` asserts them: the camera's instance
  cull keeps 1 of 1 from every position on the dolly, and the amplification
  stage keeps 27 to 47 clusters. All of the reduction is cluster culling —
  because quarry places **one** instance of one mesh, so the instance cull has
  one thing to decide about. See the design question below.

- **The rejection split shipped, and the cone's value is pinned by no device
  number.** `CullStats::clusters` is a `ClusterCull` carrying `survivors`,
  `frustum_rejects` and `cone_rejects`, the panel has the row quarry's plan
  asked for, and
  `the_three_cluster_counts_add_up_to_the_cut_they_were_taken_over` asserts the
  three partition the cut on hardware.

  **What that leaves: the cone bucket has never held a non-zero number here.**
  Measured 2026-08-20 at `DOLLY_END` on an RX 7900 XTX — 30 kept, 28 frustum, 0
  cone — which agrees with `freeze.rs`'s 44-against-42 measurement and is the
  correct answer for this face. So the cone word's _value_ is pinned by the unit
  tests and by the shader's `return` site, and by nothing that has executed a
  cone rejection end to end. Closing it needs geometry whose clusters have cones
  narrower than a hemisphere;
  `crcbl_shaders::meshlet::ClusterBounds::cone_cutoff` records a cutoff at or
  below zero for the rest, and `cluster_survives` skips those outright.

  **`crcbl_render::counters` was left alone deliberately.** Its `clusters drawn`
  row is still exactly the survivor count, and widening it reaches `ui_pass.rs`
  and every sample's panel rather than quarry's. If the engine-wide panel should
  carry the split too, that is its own slice.

- **All three of topic 25's overlays are built.** The LOD tint, the screen-error
  heatmap and `ForwardRenderer::set_frozen_selection_eye`, which pins the eye
  the cut is selected from while the frustum, the normal cone and the frame stay
  on the live camera — so a reviewer flies away from the pinned point and looks
  at the cut that point chose. `apps/quarry/tests/device/freeze.rs` asserts the
  cut stops moving, that an unpinned one does not (or the first claim is about a
  renderer ignoring the camera), and that the culls keep following the camera.
  Nothing in `apps/quarry` or `crcbl-render` holds a cut across a camera move
  today, and it is what makes "the selection is per cluster" checkable by
  walking away from a frozen cut rather than by reading a count.

**DECIDED 2026-08-20 — the other three, so the gate has one shape.**

- **The skinned prop is deferred, not built.** Skeletal animation is topic 17
  and a post-wave-1 phase with the player kit; growing it out of a geometry
  acceptance fixture inverts the plan and lands the engine's first skinning
  under a sample's exit criteria. quarry's milestone 4 is met by the tiling
  case, which is done and asserted bit-for-bit; the skinned half was recorded
  here as waiting on that phase. **That phase has since landed** — `crcbl-anim`,
  `crcbl-render`'s `skinning` module and `apps/puppet` all ship — so the reason
  for the deferral is spent and what is left is quarry's own work: weights
  carried through a decimation collapse.
- **The Pages demo is a slice after the gate, not part of it.** The rule that
  every wasm sample is a Pages demo still holds and quarry will get one — but
  the exit criteria are about goldens and geometry paths, and a browser proves
  neither. Wiring it costs the four places nothing keeps in step, and that is
  work the gate does not need to wait behind.
- **The LOD tint overlay is built now**, because it is milestone 2's last item
  and needs no decision at all: the six steps are costed, the level fits in
  `ClusterSelect::flags`' spare bits with no stride change, and the shader
  toolchain reproduces every committed artifact byte-for-byte on this machine.

**The engine work for what remains is largely already there.** `crcbl-scene`
carries `meshlet.rs`, `simplify.rs` (QEM), `cluster_dag.rs`, `lod.rs` and
`lod_resolve.rs`. Milestone 4 is mostly assembling and gating what exists rather
than building a subsystem; the overlay is the exception.

### MEASURED — what deleting `crcbl-wgpu` does to the parity mechanism

The record behind this — the argument, the options and the measurements — is in
`docs/notes/backends.md` under this heading.

**What is still live is coverage rather than bookkeeping: `crcbl-wgpu` was the
only backend the native seam suite could open on Linux that refused anything,
and it is gone.** Measured on 2026-08-20, before the deletion, by reading the
suite's own parity listing per backend:

- **`vk` declares all 24 capabilities supported.** Every one. So on Vulkan the
  suite exercises "declared supported must work" and **never** the other
  direction.
- **`wgpu` declares 12 of the 24 unsupported** — the padded indirect stride,
  both mesh rows, `UpdateBindGroup`, `PushConstants`, `BindlessDescriptorArray`,
  `StorageImageBinding`, all three query rows, and two timeline rows.

That second half of goal 1's contract is genuinely asserted, not printed: the
driver's table fails `(Support::No, Exercise::Worked)` — "declares unsupported
something it performs" — and the exercises panic on a refusal that is not
`HalError::Unsupported` specifically. **Those arms ran on `wgpu` and on nothing
else the Linux job can open.** `crcbl-webgpu` has 13 rows but the seam suite is
a native binary and cannot open it (browser probe groups AE/AF cover it
instead); `crcbl-dx12` has 2 and `crcbl-mtl` 4, on the two slowest and least
available CI jobs.

**How much this matters is arguable and the numbers are here so it can be
argued.** The refusal direction does not disappear — six rows still exercise it
on the dx12 and Metal jobs. And most of wgpu's twelve are "this backend never
grew the arm" rather than an API that cannot do it, so they exercise the
_suite's_ machinery rather than any real divergence. But after the deletion the
Linux seam job tests one direction of the parity contract and the other lives
only on Windows and macOS runners.

### The render-harness job fails at browser launch about a third of the time

The record behind this — the argument, the options and the measurements — is in
`docs/notes/ci.md` under this heading.

`LAUNCH_TIMEOUT_MS` is now 120 seconds in `web/tools/browser-launch.mjs`, the
shared launcher both `render-harness-e2e.mjs` and `probe-e2e.mjs` go through,
and it is spent only on the path that would otherwise have failed. **Whether
that is enough is not yet known** — the next occurrence is the measurement, and
it will say a longer time rather than the same one.

### Eight CI steps declare a lavapipe pin that pins nothing (2026-08-28)

`ci.yml` sets `CRCBL_VK_ICD: /usr/share/vulkan/icd.d/lvp_icd.x86_64.json` on
twenty-odd steps of the `vk e2e (lavapipe)` job. **Nothing reads that variable
except the shell harnesses.** `crcbl_pin_vk_icd` in
`crates/crcbl-vk/tests/vulkan-icd.sh` is what turns it into the
`VK_DRIVER_FILES` and `VK_ICD_FILENAMES` the loader actually reads — resolving a
sibling when the manifest's name differs between distributions, which is the
whole reason the variable is spelled this way and not written out directly. No
Rust anywhere reads it: `grep` for `CRCBL_VK_ICD` across the crates finds four
doc comments and no code.

Most of those steps run a `.sh` that sources the helper, so the pin is real for
them. **Eight run a bare `cargo` command instead**, and for those the variable
reaches no reader at all:

- the five headless sample runs — breakout, bare, asteroids, flappy, horde — and
  hud's, each `cargo run --package <sample> -- --headless … --backend vk`
- "Run the viewer's suite against lavapipe", `cargo test --package viewer`
- the `coverage (linux)` job's `cargo llvm-cov nextest --workspace`

They are on lavapipe today because it is the **only** ICD on `ubuntu-latest`,
not because anything selected it. The day that image ships a second driver, all
eight silently change what they test — the coverage job most of all, since it
runs the whole workspace.

Found while diagnosing the viewer segfault above, and it is what made the local
reproduction attempt honest: exporting `CRCBL_VK_ICD` on a workstation with both
`lvp_icd.json` and `radeon_icd.json` installed runs on radv, and the only thing
that gave it away was the suite finishing in 2.4 s instead of 7.2 s.

**The fix is not to write the two spellings into the workflow** — that is the
runner-specific guess the "Draw a frame through ForwardRenderer on lavapipe"
step's own comment records failing with `ERROR_INCOMPATIBLE_DRIVER`. It is a
small `tools/` wrapper that sources `vulkan-icd.sh`, calls `crcbl_pin_vk_icd`
and `exec`s its arguments, with those eight steps invoking their `cargo` command
through it. Not done here: it changes eight steps for a problem that is latent
rather than active, and nothing on the current runner image can observe the
difference, so it wants to be its own change rather than a rider on one.

### What the withheld-features pass still reports, and on which backends

The record behind this — the argument, the options and the measurements — is in
`docs/notes/backends.md` under this heading.

`CRCBL_SEAM_WITHHOLD=all` opens the seam suite's device with no optional
feature, so every capability a backend gates moves to the refusal side and the
half of the parity contract a capable device cannot reach gets exercised. It
found and closed three `crcbl-vk` mis-declarations on 2026-08-20. What it still
reports:

**Two tests legitimately fail on a narrow device and are scoped out of the CI
step**, because they describe the _capable_ configuration rather than the
contract's two directions:

- `the_parity_report_matches_the_reviewed_divergence_list` — thirteen rows
  become `NotOnThisDevice` with no `DIVERGENCES` entry, which is correct for
  that device and not what `REVIEWED_BLOCKERS` is a snapshot of.
- `a_pipeline_layout_at_every_reported_ceiling_is_served_or_refused_by_name` —
  the ceilings move with the features.

Whether either could be made to hold under both asks is unexamined. The CI step
runs `-E 'test(every_declared_capability_behaves_the_way_it_was_declared)'`.

### `DivergenceKind::Unclassified` is gone, and can come back

The record behind this — the argument, the options and the measurements — is in
`docs/notes/backends.md` under this heading.

`counterSets = 0` on the CI Mac is a separate fact from the classification: no
`MTLCounterSampleBuffer` can be built there at all, so that device could not run
the feature however it were written. `AtStageBoundary = false` says the same
thing about the pass-boundary shape `PassTimestampWrites` asks for — though
`AtDrawBoundary` being true means an encoder-level sample would serve, on a Mac
that advertised a set. **Whether any Mac available to this project advertises
one is still unknown**, and that is the residual.

`PipelineStatisticsQuery` also owes a seam change the timestamp row does not: an
`MTLCounterResultStatistic` is eight `u64`s and `query_results` reads one per
query, so whoever writes it decides whether the seam grows a shape for the other
seven or this backend reports one of the eight.

### Doc links across a feature seam are checked for a few crates only

CI's doc runs use `--all-features`, plus `crcbl-scene` without `gltf` and
`crcbl`, `crcbl-ui` and `crcbl-render` with default features. Only
`crcbl-sprite` was audited for doc links that cross a feature seam (fixed
2026-09-06, `d6c4446`); whether another crate has the same shape under a
different feature was never checked.

### What is still declared but not driven

The seam suite drives most of `Capability::ALL` with real GPU work; the tally it
prints on every run is the current answer and this entry does not restate it —
earlier versions did, and were wrong within a day.

**Three are left, and two wait on work that is itself blocked** — the dx12 mesh
reporting slice, blocked on a device removal only a Windows session can
diagnose. The third has no robust observable at all and is not waiting on
effort:

- `BinarySemaphore` — the claim is ordering between two submissions, and
  demonstrating it requires the unordered case to actually lose a race. A test
  that depends on losing a race passes when it should fail, which is worse than
  the gap. Considered and declined on those grounds rather than left undone, and
  the shader toolchain being available locally (`slangc` 2026.14, `dxc` 1.9)
  does not change it — the obstacle is the observable, not the artifact.

**`SamplerAnisotropy` left this list on 2026-08-19**, and how it left is worth
keeping. What was declined here was a _filtering_ test — "the anisotropic image
differs from the isotropic one" — and that decline was right and still stands: a
conformant implementation may legally take fewer samples than `maxAnisotropy`
asks for, so the difference is not guaranteed even on an honest device, and a
test asserting it would report a false `SilentlyIgnored`.

But the capability is not defined as filtering quality. It is "a `SamplerDesc`
with anisotropy above `1.0`", and `exercise_sampler_anisotropy` drives exactly
that: the descriptor is created at the device's own
`Limits::max_sampler_anisotropy`, and a backend declaring support while capping
that limit at `1.0` — the value that _disables_ anisotropy — is reported as
`SilentlyIgnored` and fails. Two seam surfaces held against each other, with the
Vulkan validation layers as the observer for the accepting case. **Same
correction as `StorageImageBinding`: the reason argued against a wider
capability than the enum defines.**

**Three remain unexercised, for two different reasons:**

- **An observable the seam cannot reach.** `BinarySemaphore`'s claim is ordering
  between two submissions, and on a one-queue backend a dropped binary semaphore
  is indistinguishable from an honoured one.
- **Artifacts per backend.** `MeshShading` and `TaskShaderStage` need committed
  mesh and task shaders for each backend that can run one.

**`TimelineWaitBeforeSignal` left that list** when `Device::signal_semaphore`
arrived: `exercise_timeline_wait_before_signal` submits a wait for a value
nothing on the queue will ever produce and opens it from the test thread.

**`BindlessDescriptorArray` left it** when `bindless_probe.slang` and
`exercise_bindless_descriptor_array` landed — the first committed artifact in
the tree to declare a resource array. What that leaves open is one arm nobody
here can run — the exercise has reached no D3D12 device. The entry that carried
it has been deleted; what is still true is that `crcbl-dx12` reports
`Features::DESCRIPTOR_INDEXING` and no run here has driven the exercise through
it, so the D3D12 half is compile-verified only.

**The residual risk, written down rather than assumed away.** A backend that
accepts such a wait and then never releases it stops its queue with nothing in
any log, and `Headless::drop` calls `wait_idle` on the panic path, so the run
would wedge until nextest's `terminate-after` kills it rather than reporting.
Two things bound that: the exercise reads the counter back after its **first**
host signal and gives up before submitting anything if it did not move (proved
by red-checking a no-op `signal_semaphore` in `crcbl-vk` — the run failed and
`wait_idle` still answered `Ok`), and the only unbounded call left in the
sequence is `submit`, which no backend blocks in. What is _not_ covered is a
backend whose host signal moves the counter and whose queue-side wait never
observes it; on Metal and D3D12 that has not been run on real hardware from
here, only reasoned from the APIs.

**And two capabilities are unexercised on Metal alone**, which the tally shows
as a lower number there than elsewhere: both indirect exercises turn on which of
two argument structures a draw read, and CI's Metal device reports no
`max_draw_indirect_count` above one, so a single call can only reach the first.

**A ceiling, and one half of it is now a refusal:** neither `OcclusionQuery` nor
`PipelineStatisticsQuery` can be driven further than set creation by anything a
caller records, because `CommandEncoder` has no begin/end query verb.
`OcclusionQuery` stopped claiming otherwise on 2026-09-06 and answers
`Support::No` on every backend; `PipelineStatisticsQuery`'s `Yes` still means a
set can be made, which is what Vulkan's means too.

### The seam cannot use occlusion or pipeline-statistics queries at all

Exercising the query capabilities turned up three defects in the query seam
itself. The declarations are honest — they claim only that `create_query_set`
works — but nothing a caller records can ever write to those pools.

- **There is no begin/end query verb.** `crcbl::hal::CommandEncoder`'s entire
  query vocabulary is `reset_query_set`, `resolve_query_set` and the pass
  descriptor's `timestamp_writes`. Every API scopes occlusion and statistics
  with a begin/end pair around a draw — `vkCmdBeginQuery`, D3D12 `BeginQuery`,
  Metal `setVisibilityResultMode:`, WebGPU `beginOcclusionQuery` — and the seam
  exposes none of them. That was what an `OcclusionQuery: Yes` meant, and since
  2026-09-06 the answer is `Support::No` on every backend instead — the
  statistics kind still answers `Yes` on the two backends that build a pool.
- **`query_results` and `resolve_query_set` assume one `u64` per query, which is
  wrong for pipeline statistics.** `crcbl-vk` enables three counters
  (`VERTEX_SHADER_INVOCATIONS | FRAGMENT_SHADER_INVOCATIONS | CLIPPING_PRIMITIVES`),
  so a Vulkan statistics pool is **24 bytes per query**, while `query_results`
  passes `out.len() * 8` and `resolve_query_set` strides by `size_of::<u64>()`.
  The validation layer says so directly:
  `VUID-vkGetQueryPoolResults-dataSize-00817: specified dataSize 16 which is less than 32`.
  **No `out` length satisfies both Vulkan and the seam's own
  `first_query + out.len() <= count` bound**, so a statistics pool cannot be
  read through this seam at all.

  **Confirmed independently on D3D12**, which makes it a seam defect rather than
  a Vulkan quirk: `D3D12_QUERY_DATA_PIPELINE_STATISTICS` is a fixed **88-byte**
  struct with no selection, so `crcbl-dx12` refuses `query_results` for a
  statistics set by name and says why. Two APIs, two different widths, neither
  of them one `u64`. The fix is a result width the seam carries — which is what
  the settled design above calls `QuerySetLayout::values_per_query`.

- **`resolve_query_set` sets `WAIT` unconditionally**, so resolving a query that
  was reset and never written blocks for ever rather than returning. That is a
  hang a caller can reach without doing anything unusual, and the seam method
  says nothing about it.

**The design is settled** (2026-08-18, read out of the resolved `ash`,
`windows`, `objc2-metal` and `wgpu-core` sources rather than recalled). What it
decided, and why each is not the obvious answer:

- **`WAIT` is not the defect — `WAIT` over a range this command stream did not
  write is.** Over a written range the wait is what makes results final and is
  bounded by work already recorded. `wgpu-core` solves it by tracking written
  slots per encoder and splitting a resolve into runs: written runs copy with
  `WAIT`, unwritten runs get a **zero fill**, so an unwritten query resolves to
  a defined value rather than stale bytes or a stall. D3D12 gets this free —
  `ResolveQueryData` has no wait parameter at all.
- **The stride comes off the set, not off a second declaration.** A new
  `Device::query_set_layout` answers `values_per_query` for the set the device
  actually built, and it is the only number the read and resolve paths may size
  from. `crcbl-vk` cannot keep using ash's `get_query_pool_results` helper: it
  derives `queryCount` from `data.len()` and the stride from `size_of::<T>()`,
  which _is_ the defect. The `statistics` a layout reports may be a **superset**
  of what was asked — D3D12's struct is a fixed 11 fields and Metal's a fixed 8,
  neither selectable.
- **`query_results` returns `Pending`/`Ready` and leaves `out` untouched**,
  mirroring `ReadbackState`. It replaces a zero-fill-on-`NOT_READY` that made
  "two zeros" mean both "unsupported" and "a wrong `Support::Yes`".
- **The narrowest backend picks the shape.** WebGPU cannot name the set at the
  begin call, so the set is named on `RenderPassDesc` — which is Metal's shape
  too (`visibilityResultBuffer` on the pass descriptor). Vulkan and D3D12 serve
  that trivially; the reverse is not true. Two verb pairs, not one generic
  `begin_query`, because occlusion is render-pass-only with the set on the pass
  and statistics is legal in either pass kind with the set at the call.
- **Two new capabilities, both from real refusals:** `PreciseOcclusionCount`
  (WebGPU's occlusion result is documented as 0/1, not a sample count) and
  `PipelineStatisticsSelection` (D3D12 and Metal hand back fixed structs).
  **Deliberately no capability for the wait** — a backend that reintroduces it
  would answer `Yes` and then hang, so the refusal channel cannot express it.
  That is what the test below is for.

**How a hang is caught by a test rather than by a user**, which is the part
worth reading twice: a hang does not fail, it never returns. The test converts
it into a value by never using an unbounded wait — resolve an unwritten range,
submit signalling a timeline semaphore, then `wait_semaphores` with a deadline,
which the seam already promises answers `Ok(false)` on timeout rather than
erroring. A wedged queue becomes `Ok(false)` in bounded time. **And the fixture
must be `mem::forget`ed before the failing assertion**: `Headless::drop` calls
`wait_idle` while panicking, which against a wedged queue hangs a second time
and destroys the output the `Drop` exists to produce. Without that line the test
detects the hang and then hangs. Backends with no timeline (dx12, WebGPU) get
the weaker form — a watchdog thread that aborts the process with a named message
— and they refuse query sets today anyway.

**Slice order** (1 and 2 are independent of the capability and test agents; 5
and 6 must sequence after them):

1. The types — `PipelineStatistics`, `QuerySetLayout`, `QueryState`,
   `query_set_layout`, `query_results` taking a `Range<u32>`. No behaviour
   change; `crcbl-render`'s `timing.rs` follows the signature.
2. **The hang fix** — written-slot tracking, run splitting, the correct stride
   in both read paths. Its layer-1 test is a pure function
   (`resolve_flags(Unwritten)` must not contain `WAIT`), which turns a
   wall-clock event into a value comparison that runs with no driver.
3. `RenderPassDesc::occlusion_queries` plus the occlusion verbs — mechanical
   across the `RenderPassDesc` construction sites, and the compiler finds them.
4. The statistics verbs.
5. The two capabilities and their `DIVERGENCES` rows.
6. The exercises and the hang test.

**One exercise is honestly out of reach here:** a non-zero occlusion count needs
a raster pipeline the seam suite does not have. What the suite _can_ prove is
that the pool was written — a zero-sample query is still a written query, so
zero-and-not-poison separates it from silently ignored — and the count assertion
belongs in `render_e2e`, which has the fixture. Statistics, by contrast, is
fully drivable there today: begin/end around the existing compute probe and
assert the invocation count equals `workgroups * workgroup_size`. That is why
the five-bit statistics set must include `COMPUTE_SHADER_INVOCATIONS`, which the
current hard-coded three do not.

### `vk_e2e/mesh.rs` is a redesign, not a move — and the decision is taken

The white-box migration is otherwise finished: the seam suite (16),
`draw_gen_e2e` (12), `forward_e2e` (13) and `sprite_e2e` (12) all run on vk,
dx12, Metal and WebGPU in CI, and `crcbl-vk`'s own suite is down from 92 tests
to 55. The nine sprite goldens moved without a single re-bless — every one
matches on wgpu with zero differing pixels.

**`mesh.rs` cannot be moved as it stands.** Its line and test counts used to be
written here and both had rotted by a third; ask the file. At least seven of its
tests open the device demanding `Features::MESH_SHADER | Features::TASK_SHADER`
and then assert that `GeometryPath::MeshShader` was the path selected — one
failure message even says "radv and lavapipe both report VK_EXT_mesh_shader".
That path does not exist on WARP or Metal, so those tests assert a Vulkan fact,
not a seam fact.

**Decision, taken rather than deferred: split each affected test in two.** The
claim about what the cluster DAG selected — which levels, which clusters, how
many survived — is backend-agnostic and belongs in the shared suite. The claim
that the _mesh-shader path_ produced it is Vulkan-specific and stays in
`vk_e2e`, alongside the existing mesh-shader capability test. Two tests where
there was one, each asserting something true everywhere it runs. The alternative
— moving them wholesale and gating the assertions on `Capability::MeshShading` —
would leave three backends running a test whose substance is skipped, which is
the shape this project keeps removing.

**A blocker to clear first:** `vk_e2e/queries.rs` imports
`crate::mesh::{MESH_EXTENT, mesh_camera, place_cube}` and `vk_e2e/draw_gen.rs`
imports `crate::mesh::mesh_camera`, so those helpers must be extracted within
`vk_e2e` before `mesh.rs` can leave.

**And a measurement worth having before the goldens move:** the mesh goldens are
the loosest in the tree already — `mesh_clusters` reports 99.84% of pixels
differing on radv today, with a max channel delta of 6 and 0.66% over tolerance.
It passes, but with far less headroom than any sprite golden, so a cross-backend
move needs the numbers measured on each backend rather than assumed.

### One capability is still declared `Yes` and exercised by nothing

The mechanism proves every backend _answers_ for every capability. It does not
prove the answers are true, and an audit found seven carrying a `Yes` on a
keeper backend with no test anywhere driving them. **Four have since been
closed** — `MsaaResolveAttachment`, `IndirectArgumentPaddedStride`,
`UpdateBindGroup` and `StencilReference` are all driven now, three of them by
exercises written specifically because the claim rested on nothing.

**One survives**, and it is the one a wrong `Yes` would reach a user through.
`StorageImageBinding` and `SamplerAnisotropy` were the other two and are now
driven — by `exercise_storage_image_binding` and `exercise_sampler_anisotropy`
in `tests/hal_seam_e2e.rs`, on every backend and in both directions:

- **`BinarySemaphore` on WebGPU** — self-declared unverifiable in the backend
  itself: `acquire_next_frame` answers `None` for both kinds, so nothing
  observes it.

**The two ways out were checked on 2026-08-23 and both are closed**, so this is
not a slice waiting to be written:

- **A cross-queue data observable.** Signal a binary semaphore from a transfer
  or compute submission, wait on it from a graphics submission, and read back
  what the first one wrote. The seam expresses it — `submit` takes a
  `QueueHandle` and `SubmitInfo` carries waits and signals, and `crcbl-vk`
  reports whatever queue families the device has. What it cannot do is **go
  red**: without the wait the second submission races the first rather than
  reliably reading stale data, so the guard would pass or fail by timing. That
  is the same objection `hal_seam_e2e`'s `Unexercised` reason already makes, and
  making it probabilistic by padding the first submission with slow work would
  be a flaky test dressed as a guard. The instrument for this class is Vulkan's
  **synchronisation validation**, which is a separate open item here — see the
  entry on the two-submission hazard this machine's layer cannot see.
- **A CPU signal, the way `TimelineWaitBeforeSignal` is exercised.** Closed by
  the seam's own contract: `Device::signal_semaphore` documents
  `HalError::Unsupported` for a binary semaphore, "which has no value to
  signal". There is no host-side gate to open.

So a binary semaphore's only real observable in this design is WSI acquire, and
the agnostic suite is headless. **Closing this row means a windowed exercise or
sync validation, not a cleverer headless test.**

### The Windows probe gate has no adapter; macOS is proven

The measurements — what macOS and Windows each answered, and what the two jobs
gate on now — are in docs/notes/browser.md under the same heading. What is still
open:

**Run by hand on Windows hardware, 2026-11-02:**
`web/run-probe-e2e.sh --headless` with `CRCBL_WEB_E2E_ADAPTER=hardware` on the
Windows desktop (RX 7900 XTX, Chrome's Dawn, adapter `amd rdna-3`, main at
d9330a5c) passed 89 of 89, groups `X`, `Y`, `Z` and `AA` included. So the four
groups CI's `probe-windows` job excuses fail there for its software adapter's
canvas readback, not for WebGPU on Windows. One machine, by hand; CI still has
no Windows adapter.

**The `digest-mismatch: error` on the Windows job is not a mismatch.** It is
`actions/download-artifact`'s input of that name (fail when the digests differ)
echoed in the step's log. In Pages run 41584125784's `probe the seam on Windows`
the downloaded site's SHA-256 equals the expected digest (`8f5e793d…`, checked
2026-11-04).

**One behaviour change on Linux:** `--enable-unsafe-webgpu` is now passed in
hardware mode as well as swiftshader. Verified on real hardware here (57/57 and
43/43); unverified anywhere else.

### Five Metal divergence reasons that are wrong

Same exercise as the dx12 pass (whose blockers have all shipped), and it found
more. Two of these mislead about _who owns the work_, which is what makes them
expensive rather than merely untidy.

1. ~~`PushConstants`~~ — **closed.** The obstacle never existed, and it was
   written down three times. The record of what the wrong reason cost, and the
   original wording, are in docs/notes/backends.md under this heading.

2. **`TimestampQuery`: the dependency it named is gone, and the row is not.**
   The row used to turn on whether a timestamp could be taken at an arbitrary
   point. The seam no longer asks for one: `PassTimestampWrites` names two
   queries in the pass descriptor and the backend samples where the pass opens
   and closes, which is exactly what `MTLRenderPassDescriptor`'s
   `sampleBufferAttachments` express. `Unclassified` is still the right kind —
   whether _this device_ advertises a counter set, and what its clock's period
   is, both need a Mac — but the placement question is settled.
3. **Mesh and task: the rows say the work is in the backend; part of it is in
   the seam.** `MeshPipelineDesc` carries no object- or mesh-stage threadgroup
   sizes, and `drawMeshThreadgroups:` requires both. That is the identical gap
   `ComputePipelineDesc::workgroup_size` was added to fill, argued in those
   exact terms — `wgpu-hal` escapes it by reflecting naga; this project commits
   pre-generated MSL and cannot. **`crcbl-mtl` cannot close those rows alone.**

4. ~~`DrawIndirectCount`~~ — **closed.** `crcbl_mtl::adapter` reports
   `Features::DRAW_INDIRECT_COUNT` and the `(DrawIndirectCount, Metal)` row is
   gone from `DIVERGENCES`. Why the shared reason was wrong — the encoding
   kernel has to be dispatched before the render encoder opens, which the shared
   sentence never said — is in docs/notes/backends.md under this heading.

5. **`BindlessDescriptorArray`: true reason, wrong owner.** It reads as backend
   work. The gating fact is that an argument buffer bound where a shader
   declared vertex data _silently reads descriptor words as vertices_, so it
   needs `crcbl-shaders` to emit different MSL. A second unstated cost: the
   backend's barrier model rests on every resource being automatically tracked,
   which argument buffers break.

**Two smaller drifts, noted:** `crcbl-mtl`'s manifest still says the
`macos-latest` runner hangs the command buffer, which CI's own comment
supersedes — macos-26 executes correctly and the hang was
`setDepthStencilState:nil`.

### What the pass-boundary timestamp slice left open

Written 2026-08-18, when `PassTimestampWrites` replaced
`CommandEncoder::write_timestamp`.

- **A copy pass is no longer timed, and nothing replaces it.** `PassKind::Copy`
  opens no scope, so it has no boundary for a backend to sample at and
  `PassTimers` gives it no query pair and no row. In a forward frame that is
  `cull-stats-readback`, whose cost now appears nowhere. Timing it would need a
  verb the seam does not have — Vulkan and D3D12 could take a timestamp either
  side of the copy, Metal and WebGPU could not — so the options are to leave it
  untimed (what happened), to give the graph a `PassKind::Copy`-only timing path
  that only two backends implement, or to make the copy a compute pass. Nobody
  has asked for it; recorded so the missing row is a decision rather than a
  surprise.
- **The report is the pass alone, where it used to include the pass's
  barriers.** `PassTimers` used to bracket each pass from before its barrier
  batch to after its close, and the module doc argued that was the more useful
  number. It is no longer available: a pass boundary is a pass boundary. What a
  profiler now cannot see is a pass whose transitions cost more than its draws.
- **`crcbl-mtl` refuses a pass carrying timestamps rather than accepting and
  dropping it.** It cannot create a timestamp set, so any set such a pass could
  name is dead or of another kind, and the seam's degrade-rather-than-break rule
  is discharged one level up: `PassTimers::new` gates on
  `Features::TIMESTAMP_QUERY` and builds nothing there, so the refusal is
  unreachable from the engine. If a caller ever hand-rolls a timed pass without
  checking the flag, it will get a loud `HalError` rather than silent zeros —
  which is the intended direction, but it is a behaviour change from "accepted
  and dropped" and is written down here rather than only in the code.
  `crcbl-wgpu` refused the same way, and was deleted 2026-08-21.
- **The browser gate asserts `end >= start` and not `end > start`.** Chromium
  quantises timestamp-query results (100 µs at the time of writing) unless
  started with `--disable-dawn-features=timestamp_quantization`, so probe group
  AF's empty pass can legitimately open and close inside one quantum. The native
  suite times a pass that clears a megabyte and asserts the strict form there.
  Adding the flag to `web/tools/browser-launch.mjs` would let group AF assert
  the strict form too; it was not added because it changes every browser gate's
  launch for one check's benefit, and was not measured.
- **`crcbl-dx12`'s and `crcbl-mtl`'s halves are type-checked and not run.** Both
  were cross-compiled with `-D warnings` for `x86_64-pc-windows-msvc` and
  `aarch64-apple-darwin`; neither backend's e2e suite runs on this machine. The
  D3D12 timestamp test was rewritten to time a compute pass that dispatches
  rather than a buffer copy, because a copy cannot be inside a pass — that
  rewrite has never executed.

### Three WebGPU divergence reasons that are wrong

`StorageImageBinding` was the fourth and its row is gone:
`BindingKind::StorageImage` grew a `view_type` and a `format`, `crcbl-webgpu`
answers `Support::Yes`, and the design question the row hid is now its own
entry, `BindingKind::StorageImage` has no way to say "reads _and_ writes".

**What has no browser-side evidence at all**, and matters because with
`crcbl-wgpu` deleted these are claims resting on nothing: `BinarySemaphore` —
unprovable by construction and honestly declared so; and `SamplerAnisotropy`,
whose `Yes` arm is **unreachable** because the limit is pinned to 1.
`DepthClamp` left this list: probe group AH drives it.

The `TimestampQuery` history this entry carried is in docs/notes/backends.md
under the same heading.

### The seam's two attachment usages, which half the backends fold

**DECIDED 2026-09-06 —** a seam-level check in `ImageDesc::check`: a depth
format carrying `ImageUsage::COLOR_ATTACHMENT`, or a colour format carrying
`ImageUsage::DEPTH_STENCIL_ATTACHMENT`, is `InvalidDescriptor` before any
backend sees it, and both usage flags stay because Vulkan and D3D12 need them.
Precedent: wgpu-core validates a texture's usage against the format's aspect the
same way. Work: put the check in `ImageDesc::check`
(`crcbl-hal/src/resource.rs`), name the error in the seam's doc, and extend
`a_created_image_is_one_the_device_can_serve` so the impossible case is refused
identically on every backend rather than served by two of them.

The measurement table, the four options and the argument that the fold drops the
_contradiction_ rather than information are in docs/notes/backends.md under the
same heading.

### How a caller asks whether a format is usable

**DECIDED 2026-09-06 —** `DeviceCaps` grows the query:
`DeviceCaps::format_features(Format) -> FormatFeatures`, a bitflags set covering
sampled, filterable, storage, colour attachment, depth attachment and blend.
Precedent: wgpu's `get_texture_format_features`, Vulkan's format properties,
D3D12's `CheckFeatureSupport` and Metal's per-format table all answer exactly
this question, so a portable query is the shape four APIs already have. Work:
add the query and its backend arms, and make the seam suite's raster fixture
negotiate through it instead of trying `D32FloatS8Uint`, then `D24UnormS8Uint`,
and reading both error channels.

**One gap the decision does not close.** `crcbl-dx12` on WARP serves both
depth-stencil formats — 2 of 2 — so its refusal path did not run at all, and a
branch the environment cannot reach is not covered however green the run.
Closing it needs a format WARP genuinely refuses, which means finding one rather
than guessing: `D3D12_FEATURE_FORMAT_SUPPORT` on the WARP job would name one,
and `crcbl-dx12/src/adapter.rs` already makes that query for its own capability
reporting.

The investigation — the undefined-behaviour first draft, the `crcbl-vk` fix and
the two backends' differing answers — is in docs/notes/backends.md under the
same heading.

### A capability refusal must be `Unsupported`, and an error channel is not one

The seam suite asserts that a capability declared unsupported is refused with
`HalError::Unsupported` **and nothing else**, because a caller branching on that
variant to pick a fallback would miss any other shape. There are two ways a
backend defeats it, both found on `crcbl-wgpu` (deleted 2026-08-21) and neither
specific to that crate:

- **Refusing through a driver-level error channel.** Its
  `create_graphics_pipeline` refused through `checked()`, which produces
  `HalError::Backend`, so on a device lacking `POLYGON_MODE_LINE` or
  `DEPTH_CLIP_CONTROL` a `Support::NotOnThisDevice` row met a `Backend` error
  and the assertion would have fired.
- **Declaring a capability unconditionally.** `Capability::PolygonModeLine` was
  `Support::Yes` whatever the device reported, so on a poorer device the refusal
  arrived as a raw validation error rather than through the seam at all.

**Neither was reproducible here** — the adapters on this machine have the
features — which is why the shape is worth recording rather than the instance.
`crcbl-webgpu` used to answer `Capability::OcclusionQuery` `Support::Yes`
unconditionally, which was the same second half; it now answers `Support::No` on
every device, so the shape survives only as a record; whether any surviving
backend's refusals arrive as something other than `Unsupported` on a device that
lacks a feature has not been checked.

### MEASURED — CI's Metal device can serve neither query, and no mesh

The probe's output and what it settles are in docs/notes/backends.md under the
same heading. What it leaves is a decision:

**What this means for the goal**, and it needs a decision rather than more work:
four of Metal's five blockers — two query rows and two mesh rows — are now known
to be unprovable on the only Metal machine this project has. The options are a
hardware macOS runner, an explicit "implemented but unproven here" state that a
reviewer accepts once, or leaving them open indefinitely. Closing them on a
device that cannot execute them is not among the options.

**Decided 2026-09-25: the explicit "implemented but unproven here" state**,
accepted once, per row, with the probe's output as its evidence. A hardware
macOS runner costs money, which is the owner's to spend, and leaving them open
indefinitely keeps four rows red that no one can turn green.

### No GPU job in CI runs on real hardware, and one defect has already proved it matters

**There is no real GPU anywhere in it.** Every golden, every seam exercise and
every capability claim is verified against a software rasteriser or a
paravirtual device. That is a deliberate and reasonable choice — hosted runners
have no GPUs — but it decides what "verified" means here, and it is not what a
reader assumes when a suite is green.

The alternative — a self-hosted runner with a real GPU — would close it properly
and is the same class of decision as the hardware macOS runner the Metal rows
want. Worth pricing the two together if either is ever taken.

The adapter table, the push-constant defect that proved it, the working practice
it implies and the measurement that bounds the risk are in docs/notes/ci.md
under the same heading.

### The seam does not say when a bind-group update is legal, and backends differ

Found while driving `UpdateBindGroup`. Two gaps, and the second is the sharper
one.

**1. Mid-recording timing is unstated, and the backends would not agree.**
`Device::update_bind_group` covers the _pending_ case — a rewrite while command
buffers referencing the group are still in flight — and says nothing about a
rewrite while a command buffer that binds the group is still **recording**.
`crcbl-dx12` writes descriptors straight into the shader-visible heap a recorded
bind already points at, so the change lands. `crcbl-mtl` copies the values onto
the encoder at `bind_group`, and its own docs say an update "does not reach a
command buffer that already bound the group". Those are opposite answers to a
question the seam never asks, so that timing **cannot be exercised portably
until the seam picks one**. The exercise drives the timing every backend agrees
on — between two submitted-and-waited command buffers.

**2. Two backends accept a rewrite the seam documents as refused.**
`Device::update_bind_group` documents `HalError::Unsupported` for a layout
without `UPDATE_AFTER_BIND`. `crcbl-mtl` and `crcbl-dx12` accept it. On Metal
that is the **only kind of layout there is** — it withdraws
`DESCRIPTOR_INDEXING` because its bind groups are flat argument tables — so
enforcing the documented rule there would make Metal's `Support::Yes` describe a
call that can never succeed. Either the doc is wrong about which backends the
rule binds, or Metal's declaration is. Worth settling before anyone writes a
caller that branches on it.

**Also noted:** `crcbl-vk`'s own update test claims to cover "the one call the
seam permits while command buffers referencing the group are still pending". It
does not — it waits idle first, exactly as the new agnostic exercise does. So
the pending case this capability is defined around is driven by nothing at all.

### Slang cannot write a Metal ICB, and what the render-pass deferral left

The closed `DrawIndirectCount` row, the Slang fact and the two alternatives
considered and declined are in docs/notes/backends.md under the same heading.
What the deferral left behind, stated as gaps rather than footnotes:

- **Nothing about it executed a Metal call before it was pushed.** The refactor
  was written and gated on Linux, where `crcbl-mtl` compiles for
  `aarch64-apple-darwin` and runs nothing. The only proof it works is
  `mtl e2e (macos-latest)` and the Metal render job — every draw, every bind,
  every golden comparison — so a red run there is the first real signal, not a
  regression against a local pass.
- **One failure moved, and only one.** `renderCommandEncoderWithDescriptor:`
  returning nil is now a `HalError::DeviceLost` recorded at `end_render_pass`
  instead of at `begin_render_pass`; both are before `finish`, which is where
  the seam observes it. The visible difference is confined to the case where a
  copy is recorded inside a pass whose encoder would have been nil — then the
  first error is the copy's `InvalidDescriptor` rather than the `DeviceLost`.
  Nothing can produce a nil encoder here without a lost device, so it is
  documented in `crcbl_mtl::command` rather than worked around.
- **The command list's replay order is not unit-testable off macOS.** Every
  `RenderCommand` payload is an Objective-C object, so only `crcbl_mtl::pass`'s
  scissor plan and debug-group stack are covered by `cargo test` on any host.
  Ordering is a `Vec` push and drain with no branch in it, which is why that was
  accepted rather than mocked.
- **The one semantic change the deferral makes is the one nothing exercises —
  and the gap is not Metal's.** `RenderCommand::PushConstants` carries
  `bytes: Vec<u8>`, a copy taken with `shadow.bytes().to_vec()` rather than a
  pointer into the live shadow, because `setBytes:length:atIndex:` copies
  immediately when encoding straight through while a recorded command would
  otherwise see whatever a _later_ `push_constants` spliced in. The copy is
  correct and was checked by reading. Nothing tests it, which is the same shape
  as the bullet two above: a Metal-only behaviour that no host but a macOS
  runner can execute.

### Smaller things the WebGPU work surfaced and did not fix

- **A device error names a flush, not a command.** `Reply::DeviceErrors` carries
  the browser's prose, and WebGPU raises it with no sequence — which is why the
  errors ride a command that asks rather than being pushed. Per-flush error
  scopes (`Replayer#openErrorScopes`) now stamp every error a flush issued with
  that flush's sequence range, `during commands A–B`; errors raised with no
  flush open still reach the `uncapturederror` listener and name nothing. The
  remaining gap is the difference between "commands 4,100–4,300 reported an
  invalid bind group" and "command 4,182 did": per-command scopes would close it
  and were declined on cost, as `docs/notes/browser.md` (_What the deleted
  41-webgpu-stream plan left behind_) records.
- **`take_error` answers a frame late, by construction.** Nothing here may block
  on a browser, so the reply to this frame's ask lands in the next one:
  `Gpu::acquire` refuses to record a frame when it answers `Some`, so the frame
  _after_ a failure still records and the one after that stops. Documented at
  the call site. Not fixable without blocking; worth knowing when reading a
  trace.
- **`GPUDevice.lost` is deliberately unwatched.** It means the device is gone
  and this seam has no device-lost path, so feeding it to the error queue would
  report a dead device as one more line to log and carry on from. Revisit when
  the HAL grows a device-lost story.
- **The error queue's carry-over path is untested through a browser.** The JS
  log caps at 64 pending and one reply carries at most 64, so the log's cap
  always bites first and the reply's "wrote fewer than asked, carry the rest"
  branch is exercised only by the Rust and JS writer unit tests. Raising the log
  cap would exercise it for real.
- **`web/tools/wasm-loader.js` is now ours to maintain.** Dropping
  `wasm-bindgen` replaced a generated 72 KB glue with a hand-written 3 KB
  loader. It is small and does one thing, but it is a hand-rolled module loader
  on the path every demo boots through — worth remembering it exists when a
  browser changes how `WebAssembly.instantiateStreaming` behaves.

### What the exports-table gate does not hold

`probe.rs`'s `# Exports` table and its `shim` module are compared by
`the_exports_table_names_every_shim_the_module_writes_out_and_no_others`, which
fails by name in both directions. Two things it deliberately or unavoidably does
not cover:

- **A shim a macro expands into would be invisible to it.** The parser reads
  `pub extern "C" fn` out of the file's own text, so an export produced by macro
  expansion has no line for it to find, and would be undocumented with nothing
  to say so. There is none today — the file's only `macro_rules!` are the JS
  mirror's `codes!` and `wire_codes!`, and neither emits an item — so this is a
  trap for a future slice rather than a live gap.
- **Row order is not held, on purpose.** The table groups the adapter's
  `features_lo` / `features_hi` / `max_image_2d` beside the adapter and the
  device's beside the device, while `shim` declares them in the order the slices
  arrived. A row inserted in the wrong place therefore passes. Gating order
  would mean reordering the table into declaration order and losing the
  grouping, which is what makes it readable.

The entry this replaces claimed the table was missing the readback rows. It was
wrong when it was written down or went stale immediately after: commit `e76c275`
added them, and a set comparison of all 140 rows against all 140 exports at
`HEAD` — before the gate was written — found no drift in either direction. It
also said five readback exports where there are seven.

### Nothing on the WebGPU backend can ever say "try the next adapter"

`surface_caps`'s contract obliges a caller doing selection to read an `Err` as
"try the next adapter" rather than as fatal. `crcbl_app::present`'s
`Presenter::start_device` is the loop that does it.

**The WebGPU backend can never produce that answer.** Its capability query names
no adapter — it is an argument-less instance-level question, because the record
depends on neither the surface nor the adapter — so there is no adapter for a
refusal to be _about_, and the wire carries one failure cause, `Backend`,
meaning the query itself broke.

So a selection loop running on this backend always takes adapter 0 and never
reaches its second iteration. Vulkan is what gates that loop: it is the only
backend that asks a driver per call and the only one that can refuse a real
pairing. Worth knowing before anyone reads a green browser gate as covering it.

### Two bind-group-layout rules are stated but not observed on a browser

Both are believed on the specification's word, and the browser gate cannot see
either. Written down so a green group M is not read as covering them.

- **A duplicated `binding` number.** `web/engine/gpu-replay.js` says the browser
  refuses one, and the corpus carries such a layout — but only
  `web/tools/gpu-replay.mjs` replays it, against a stub that does not validate.
  The browser probe's descriptor has unique bindings. A probe entry would close
  it. `BindGroupLayoutDesc::check_entries` rejects duplicates on the near side
  anyway, so this is about whether the far side is a second net or no net.
- **An empty `visibility`.** Measured, not assumed: setting `visibility: 0` on
  every entry and running the gate left it at 72/72 — Chromium accepts a binding
  visible to no stage. So group M catches a **missing binding-type member** and
  does not catch a lost visibility word. That mapping is held by
  `gpu-replay.mjs`'s bit-by-bit table and by the fixture instead.

### A `GPUSampler` reports nothing but its label, so no browser check can confirm one

Group L asserts `instanceof GPUSampler` and an empty device error queue, and
that is the ceiling of what is observable: `GPUSampler` exposes no filters, no
address modes, no clamps and no comparison. Everything the seam sends is
verified against the node stub in `web/tools/gpu-replay.mjs` and nowhere else.

So a translation bug that produces a _valid_ sampler with the wrong filtering
would pass the browser gate. The only thing that would catch it is a rendered
frame that depends on the sampling — which is what the parity gate in roadmap
slice 10 is, so this closes there rather than needing its own machinery. Stated
because "group L is green" must not be read as "the sampler is right".

Related and smaller: the probe uses `anisotropy: 1.0`, so the pass-through above
is exercised only against the stub. Nothing verifies what a real Dawn does with
`maxAnisotropy: 16`. Deliberate — the probe exists for the `lod_max` sentinel,
and an anisotropy probe would be measuring the machine rather than the seam.

### The counted-claims sweep is done for `apps/*`; the wider one is not

`CLAUDE.md`'s rule is that a count of code elements — "four impls", "the three
call sites" — loses the number entirely, because nothing recomputes prose. The
tractable half of the sweep this entry used to ask for ran on 2026-08-23, scoped
as it proposed: present-tense counts of populations that grow. Thirty comment
sites changed, eight of them wrong at the time — the CLI's "four subcommands"
against seven `Command` variants, `crcbl::args`'s "four help texts" and
`crcbl-ui`'s "four samples" against nine and seven, `apps/sandbox`'s "the four
games" against eight callers, and `apps/asteroids`' "48 kHz is what the other
two samples use" against three that do. The rest were true and decorative.

**What was deliberately left, so it is not re-swept:** past-tense accounts of
what a duplication used to look like (the rule exempts them and they are worth
keeping); counts that name a real set rather than a population — "the four
games" IS breakout, flappy, asteroids and horde, and `apps/*/src/art.rs`'s "the
other two samples" was checked and names the real pair; sample counts that are
MSAA or statistical; and closed enums whose count is the argument and is already
pinned by a test (`DisplayMode has exactly two variants` and its like).

**Three things the sweep surfaced and did not fix.**

- **The shell-backend denominators are ambiguous.** `crcbl-shell/src/lib.rs`,
  `clipboard.rs` and `appkit/monitors.rs` say "three of five backends" and "the
  first of the five backends" while `ShellBackend` has six variants. Five is
  probably the real platform backends with `Headless` excluded, which would make
  it the "names a real set" exemption — but nobody has confirmed that against
  the enum's own docs, and guessing either way writes a wrong comment.
- **`crates/crcbl-render/build.rs` contradicts itself**, and this is a code
  question rather than a comment one. Its header says the script's body _is_
  `crcbl_sprite::bake::bake_dir` and "those three are parameters now"; the
  section below it says the extraction has not happened and "the fix is a real
  `crcbl_sprite::bake::bake_dir` entry point". One of the two is stale and
  deciding which means reading `crcbl-sprite`.
- **The wider sweep is still not done.** A regex over every doc comment in
  `crates/` returns roughly a hundred counted phrases and most are legitimate;
  what has now been covered is counts of `apps/*` and of this workspace's own
  subcommands, forwards and callers. Counts of _crates_, of trait impls and of
  enum variants outside the pinned ones were not systematically checked.

### rustc's lint suppression inside external macros is a hazard for every forwarding macro we write

`unconditional_recursion` is a rustc lint and this workspace runs `-D warnings`,
so a hand-written `fn counters(&self) -> FrameCounters { Self::counters(self) }`
with no inherent `counters` to reach fails the build. **The same code produced
by a `#[macro_export]` macro from another crate does not** — rustc suppresses
its lints in external macro expansions — so it compiles clean and recurses
forever at run time.

Measured, not assumed: deleting the inherent `counters` from
`apps/hud/src/gpu.rs` warns with the block written out and compiles silently
once `crcbl::impl_game_gpu!` produces it.

`impl_game_gpu!` handles its own case with a `const _` block that coerces each
inherent method to a function pointer in a scope where neither trait is
imported, so path syntax cannot reach the trait method and a missing one is
`E0599`. **The general lesson is not handled anywhere**: any future macro that
expands to `Self::method(self)` forwards has the same hole and will not be
warned about it. `web_exports!` is not affected — it forwards to free functions
in `crcbl::web`, not to same-named methods — but it is the kind of macro that
would be.

### The Win32 pointer-clip tests and the ordinary sweep

**Considered and declined, 2026-10-23: putting them back in the sweep.** The
three are `#[ignore]`d (the four flakes and the defect the fourth hid are in
docs/notes/ci.md under the same heading). The CI evidence for un-ignoring held:
the `win32 e2e (real desktop)` job ran all three green in every one of its 490
successful runs among the 600 most recent CI runs, and with the attribute
removed a `windows-latest` sweep and 20 consecutive crcbl-shell rounds on that
runner passed (run 39884452640). They went back in on that and came straight
back out, because what it did not weigh is the developer's desktop: un-ignored,
they run in every plain `cargo nextest run`, which clips and warps the cursor of
the desktop being worked at, and
`confining_the_pointer_clips_it_and_losing_focus_gives_the_desktop_back` failed
there the same day with the desktop in use. The sweep added no gate the
real-desktop job does not already run on every push, through
`run-win32-e2e.ps1`'s `--run-ignored all`. Reopen only if that job stops running
them.

**The group is nextest's, and `cargo test` does not read it.** A plain
`cargo test --workspace` on a Windows desktop runs the `win32::shell` suite in
parallel, so its tests race each other for the foreground again: EW saw
`hiding_the_cursor_is_balanced_however_many_times_it_is_asked_for` fail once
that way on 2026-09-30 (293 passed, 1 failed) and pass on its own. Run the suite
through nextest, or `cargo test` with `--test-threads 1`.

### `GpuInstance::flags` is a bare `u32`, not `bitflags`

**DECIDED 2026-09-06 —** the bare `u32` stays, with associated consts on the
layout type — `GpuInstance::LIVE`, `BASE_VERTEX_OVERRIDE` and the two-bit mode
field behind `MATERIAL_MODE_SHIFT`. `crcbl-shaders` has no dependencies at all
by design, because the library is what a not-yet-written backend consumes, and
`bitflags` would be its first; a wrapper type in `crcbl-render` would be a
second representation of the same word, which is the drift `crcbl-shaders`
exists to prevent. Precedent: layout crates stay dependency-free and expose raw
words plus consts. Nothing is owed. The argument, and the 2026-08-09
judgement-call list this entry carried — every one of which the 2026-09-06
decision pass confirms — are in docs/notes/process.md under the same heading.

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
shading left this section on 2026-10-28, proved on WARP and an RX 7900 XTX (see
_D3D12 mesh shading (shipped 2026-10-28)_). D3D12's and Vulkan's ray-query rows
wait on `crcbl-hal`'s missing acceleration-structure API, not on a machine.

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
module is the netgraph, built 2026-10-04 in `crcbl::lan` (its decisions and what
it left are under _Netgraph HUD, LAN discovery_). What is left:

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
  - **No distance term in stealing.** The audio plan asked for priority plus
    distance; only priority and age decide now.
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

- **There is no Tier B / browser scale number.** The exit criteria ask for one
  ("Tier B/wasm gets its own smaller recorded budget") and the only browser this
  repository can drive is Chromium's SwiftShader under Xvfb, which measures a
  software rasteriser. It needs a machine with a real browser GPU and a way to
  read `PassTimers` out of a wasm build — the second of which does not exist:
  the demo has no way to report its frame timings to the page.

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
  entities. What closing it takes is under _Asteroids' 10-minute soak and
  stale-handle session are unrun_ above.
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
- **`crcbl-audio` has no limiter**, though the audio plan specified a soft-knee
  limiter on master; the six buses are built. Mix snapshots and ducking at P10
  depend on it.
- **One golden audio buffer exists**
  (`crates/crcbl-audio/tests/burst-reference.wav`), not one per sample that
  emits sound, which is what the exit criterion asks for; asteroids and horde
  both synthesise deterministically from fixed seeds.
- **Audio's transcendentals are unconstructed.** See "Audio's transcendentals
  and deny".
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
yet beyond the vitals panel, the minimap frame and the wave banner — _hud's P10
half is mostly unbuilt_ above is the entry that owns the rest of the port.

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
behind_), and its unbuilt ray-traced half is _Ray tracing and the acceleration
structures are unbuilt_.

### Owed, in the order a slice would take them

- **Ray tracing** — acceleration structures, `LightingPath::RayTraced`, and the
  side-by-side and A/B-flip modes the charter's milestones 2 and 3 want. The
  selector already exists and every device in the tree resolves to `Rasterised`
  because nothing builds a structure; lantern's panel says so on a row rather
  than implying a choice was made.
- **The rest of milestone 4's matrix.** The three effect rows are on the pause
  menu now, doing read-modify-write on the programmatic layer, and milestone 4
  is built. The side-by-side and A/B-flip comparison modes this bullet used to
  list here are milestone 3's, and wait on ray tracing (above). The `--help`
  half is closed: the three flags now point at the SHADOWS, AO and REFLECTIONS
  rows and say what an `unavailable` row means, and
  `the_help_names_every_effect_row_the_pause_menu_has` holds the prose to
  `menu::EFFECT_ROWS`' own labels so a renamed row fails a test rather than
  leaving the help describing a row nobody can find.
- **`UNAVAILABLE` has never run on hardware.** The effect rows report a
  device-clamped effect as unavailable rather than off, and a press on such a
  row is a deliberate no-op. Both are covered by a constructed device set only,
  because no device in this tree clamps any of the three effects. It is the same
  shape as the shadow-atlas rule considered and declined below: the arm exists
  and nothing can reach it here.
- **The Pages web demo shipped, and the software-adapter blocker is gone.** This
  bullet pointed at an entry called "lantern's browser gate needs a real GPU",
  which was deleted when the cause was: `crcbl-render`'s draw-argument pass
  bound fourteen storage buffers against SwiftShader's ceiling of ten and binds
  eight now. `pages.yml`'s "Render lantern in a real browser" step runs the gate
  on every deploy, so the runner question that used to sit here is answered too.
  What the runner costs is the live half, and it is the "every simulation-heavy
  demo's browser gate is near the CI step cap" entry that carries it.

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

## Does `crcbl-mtl` report an adapter's limits on a narrower device? (2026-08-24)

`crcbl-vk` did, and it was a real bug: device caps were built as
`features: granted, limits: <the adapter's>`, so every feature-gated limit
overstated what the device would accept. Fixed by
`adapter::gate_limits_on_features`, which both the adapter and the device now
apply, and guarded by
`a_devices_limits_are_narrowed_to_the_features_it_was_granted` in `crcbl-vk`'s
`device_request.rs`. `crcbl-dx12` narrows too: its device open reports
`desc.granted(caps.features)` with `adapter::limits_of` of that set, guarded by
`a_d3d12_device_reports_only_what_it_asked_for` in its `device` tests (passed on
the RX 7900 XTX, 2026-11-04).

**`crcbl-mtl` is NOT verified, and reads as not narrowing.** Its `adapter.rs`
builds `DeviceCaps { features, limits: limits_of(device, features) }` from what
the adapter supports, its `Device::caps` returns `self.inner.caps`, and nothing
under `crates/crcbl-mtl/src` calls `DeviceDesc::granted` (grep, 2026-11-04).
What it would take: mirror `crcbl-dx12`'s open path (granted features, limits
derived from them) and its test, on a Mac.

**The agnostic suite deliberately does not assert this**, which is why the gap
can persist quietly. `a_sampler_above_the_anisotropy_ceiling_is_refused` takes
its accepting value from `caps().features` rather than trusting `caps().limits`,
precisely so a backend overstating a limit does not red the macOS runners for a
bug that is its own. Closing Metal's half is what would let that test assert the
limit directly, which is the stronger rule.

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
  _Settings apply-on-confirm: decisions, and what they left_ — but no shell can
  resize a live window, so a resolution row would claim a result it cannot
  produce.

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

## bracket does not yet drive the transport (2026-08-24)

The demo runs `bracket::sim::Sim` directly. That matches the decision already
recorded above — "client and matchmaking server in-process, only the transport
is absent" — and it satisfies sample rule 7, which asks for a wasm build on the
demo site and nothing about netcode. So this is a slice boundary, not a gap in
what shipped.

What it leaves undone is the thing bracket's deleted plan said it is _for_ (its
rules are in `docs/notes/samples.md`): "the first consumer of the transport that
is pure request/response — no snapshots, no interpolation, no tick", against a
protocol that "has only ever been driven by tick-shaped traffic".

**What that needs, and it is engine work rather than sample work.**
`ClientToServer::Command` reaches no module — `crcbl-server/src/peer.rs`'s
receive loop decodes two kinds, a console set and a scene edit (re-checked
2026-10-04), and neither is a game's. Queueing, leaving the queue and reporting
a result are commands: each is a request that must be answered once and stay
answered, which is exactly what the `Input` path is not. So the slice is a way
for a `GameModule` to receive a command and reply to it.

Routing the demo through `Loopback` **without** that would be worse than what is
there now — it would put the matchmaker behind a tick-shaped input channel and
look like the claim while not being it.

Also still absent, and deliberately: the multi-client half. `Server` holds one
`transport: T` and one `SessionManager`, so "many connections, low bandwidth"
has no implementation. A browser demo cannot show it either way — both ends live
in one wasm module — so it belongs with the native milestone, not this one.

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
