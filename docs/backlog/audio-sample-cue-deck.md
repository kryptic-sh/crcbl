# The samples copy their cue plumbing: `CueDeck`

2026-08-27

Seven samples' `audio.rs` (asteroids, breakout, flappy, horde, options, puppet,
towers) repeat opening the stream with a null fallback, guarding an unknown cue
id and turning a cue into a `VoiceMix`; most also keep a `plays` counter indexed
`id - 1` (breakout does not). A `crcbl_audio::CueDeck` would own it. The sound
design and each sample's debug section stay per-sample. Unblocked since
2026-09-06 (`Mixer::cue(emitter)`).
