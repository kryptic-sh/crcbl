# Metal timeline waits time out after about five seconds

2026-12-27

On Metal a query read behind a timeline gate nobody opens returns after about
5.01 s with `Ok` and real ordered timestamps, not forever. Measured at pull
request #106 at `7582beec8` on an M3 Pro (macOS 26.7.1), three runs with API
validation on and three with it off: 5.01 s each; `crcbl-mtl`'s `fault.rs`
logged
`Caused GPU Timeout Error (00000002:kIOGPUCommandBufferCallbackErrorTimeout)`.
Other macOS versions and GPUs were not measured. The gated pass ran although its
gate was never signalled.

**Mechanism, confirmed** at the same pull request #106 commit and machine, three
identical runs each:

- Nobody signals the gate: at 2 s the gated copy has not landed; at 8 s it has,
  with the gate still shut.
- The submission's leading `crcbl submit waits` command buffer (from
  `submit.rs`) reports `Error` with the GPU timeout, while the gated copy
  reports `Completed` with no error.
- A raw `objc2-metal` probe with the wait and the copy in one command buffer
  reports `Error` at 8 s and the copy did not land.
- A CPU signal at 4 s works with no error; one at 7 s is too late, because the
  copy has already run.

So the driver kills the leading wait command buffer after about 5 s and the work
behind it runs and completes with its gate shut, with only a log line. A
`SubmitInfo`'s waits have to happen before any command buffer runs, so a
submission whose gate stays shut runs its work early and breaks that contract;
`Capability::TimelineWaitBeforeSignal` is claimed on Metal.

What a fix needs (decided 2027-01-02: **option (b)**, as a separate change after
pull request #106): (a) put the wait in the same command buffer as the first
work, so a timeout fails that work instead of running it early (but `finish` has
already encoded that buffer; later buffers of the submission probably still run,
untested, and the wait still ends after about 5 s); (b) hold the commit on the
CPU until the timeline value is reached, with no driver limit but later
submissions on the queue held too and submit no longer immediate; or (c) notice
the failed wait buffer and report the device as lost, the smallest change,
though the work has run.
