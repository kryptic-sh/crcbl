# crcbl-mixer: macOS backend and unverified paths

2026-10-22

Approved by the owner, asked for by lyr. The PipeWire, PulseAudio and Windows
backends are in.

- **macOS (CoreAudio)** is not built: declare `AudioObject` by hand, property
  listeners for changes, streams and moving them `Unsupported`. lyr's
  `coreaudio.rs` is the reference.
- **Linux:** set-port to another port has never run (the test laptop has one
  port per device); ports and profiles are not covered by the PulseAudio
  container test.
- **Windows:** not verified: a Bluetooth endpoint, the audio service stopping or
  restarting, `MakeDefault`, whether Settings also moves the communications
  role, and live wake counts.

The requirements are lyr's: defaults with volume (Linux up to 150%), devices and
per-application streams, profiles and ports, actions, change events without
polling with a devices-only level, and a clear "not supported".
