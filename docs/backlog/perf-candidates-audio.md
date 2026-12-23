# Audio: unpriced candidates

2026-09-17

[Parked](perf-review-parked.md).

- **Horde builds a voice before the cap check** (`Audio::play_at`), so a capped
  cue allocates delay lines and drops them; `SoundBank::sound` allows checking
  first. A source copy priced a refused request at about 16 ns against 42, but a
  30 s real-rate run never reached the cap. Measure late-game drops first.
- **`Mixer::fill` drops finished voices** on the audio thread, which can release
  the last sample `Arc` there. Fill priced at 0.072 ms p50 for 128 voices
  without contention.
- **The callback takes `Mutex`es** the game thread also takes, where the plan
  wanted a lock-free command ring. Whether a contended one ever causes a dropout
  is unmeasured; the ring is the answer if it does.
- **Delay lines** (`crcbl_audio::itd`) are heap vectors, allocated even at zero
  ITD; fixed arrays grow `Voice` by their payload.
- QOA decoding builds a temporary per encoded frame (asset loading only; no
  production caller found).

Declined ideas are in [the rendering notes](../notes/rendering.md).
