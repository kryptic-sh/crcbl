# A lost or switched output device is never recovered

2026-10-30

`AudioStream::open` binds the default output once and the cpal error callback
only prints, so an unplugged headset leaves the game silent and a changed OS
default is not followed. Builds on `AudioStream`, the `Arc<dyn AudioSource>`
impl (the mixer survives a reopen) and the planned `output_device` setting's
resolve-with-fallback rule. P1, small to medium.
