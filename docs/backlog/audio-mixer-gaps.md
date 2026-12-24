# Mixer: no limiter or ducking, unread settings, stealing by priority only

2026-09-24

The rules are in [the simulation notes](../notes/simulation.md) (_What the
deleted 13-audio plan left behind_).

- **No limiter on master**, and so no mix snapshots (named sets of bus gains
  interpolated over time, which is what ducking is). A soft knee on master
  first; ducking is a modulation of bus gains and needs no routing graph.
  Waiting on it: [plan 32](../plan/32-voip.md)'s ducking slice,
  `dynamic_range = "night"` (the limiter driven harder) and the overlay's
  limiter meter.
- **Four `[engine.audio]` keys have no reader**, and none may join the catalogue
  as `Read` before one lands: `output_device` (a device name, never an index;
  `AudioStream::open` takes the default and nothing enumerates),
  `speaker_config` (`mono` sums after the spatial chain), `dynamic_range`
  (`full` or `night`) and `mute_on_focus_loss` (`ShellEvent::Focus` exists).
- **Voice stealing has no distance or loudness term**: the priority is the
  caller's number, then age. Add a score, or a fixed pool in place of the `Vec`,
  only if a sample or a profile asks. `VoiceId`s are never reused, so a recycled
  slot and the id must stay two things.
- **A device wider than stereo gets the front pair only**: cpal reports a
  channel count, not a layout.
- The voice budget's edges: a voice fading out sits outside the budget for that
  block, and a finished voice holds its slot until the next `fill`.
