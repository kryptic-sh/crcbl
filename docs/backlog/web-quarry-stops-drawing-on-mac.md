# quarry stops drawing after a blur on a Mac, and `probe-macos` is off

2026-08-30

`pages.yml`'s `probe-macos` carries `if: false`, switched off while Metal work
is deferred. On `macos-15` with the hardware Apple adapter, quarry's frame loop
stopped once the canvas was blurred and the demo paused, and never restarted:
`crcbl.frames()` stopped while `Runtime.evaluate` still answered, with no device
error first. Five 2D demos passed the same group on that runner; lantern was
never reached. Seen on `b6b0c32`, not reproduced locally (no Mac) and not re-run
since, so a Mac visitor who clicks away and back may get a dead canvas.

Unproven suspect: a `Fifo` present that never completes on an occluded window.
Next, cheapest first: log the present path's return in the paused loop and read
it off a macOS run; another `Pacing` for the browser; the backgrounding flags
`browserFlags` does not pass.

Taking it up is deleting the `if`. Until then no job drives a browser through
that group on macOS.

Also in `browser-e2e.mjs`: a run cut off by an error still prints "N/N checks
passed", counting only the checks it reached. It should say it did not finish.
