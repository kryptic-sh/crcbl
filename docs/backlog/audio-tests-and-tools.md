# Audio: per-sample goldens, the planned tests and the trainer

2026-09-24

- **One golden buffer exists** (asteroids' burst, `burst-reference.wav`); the
  criterion is one per sounding sample, written against each sample's own
  synthesis. Pin the waveform at a tolerance and the total energy separately,
  never bytes.
- **No `crcbl audio render`**: the verb needs a RON script schema nobody has
  written.
- **Unwritten tests:** ITD samples, ILD gains and pitch ratios against closed
  forms over a sphere sweep (mono included); a resampler signal-to-noise bound;
  "the limiter never clips" ([once there is one](audio-mixer-gaps.md)); a
  bounded output delta across octant seams (the pitch-glide half is held by
  `a_sweep_bends_pitch_by_less_than_a_listener_hears`); a stolen voice leaving
  no delay-line state (only its fade is asserted).
- **Not built:** an audio debug overlay and cue inspector (samples' F3 sections
  only count), the grammar trainer and streamed music decode.
- **The blindfold criterion has never been measured**: after about 15 minutes
  with the trainer, a listener calls front, back, left, right, above and below
  at 90% or better. It needs the trainer.
