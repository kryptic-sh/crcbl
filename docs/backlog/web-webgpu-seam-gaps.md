# WebGPU backend: device errors, teardown and unobserved rules

2026-08-23

- **`OffscreenSetup::finish` cannot see a device error:**
  `WebGpuDevice::take_error` only encodes the ask, and the device is dropped
  before the reply. A refused scene still renders; only the harness page's own
  error queue catches it. Ask a pump earlier, or make `finish` asynchronous
  here.
- A `WebGpuInstance` dropped with no device open never drains what it encoded
  (`web::retain` runs from the device's `Drop` only), and a retained channel
  makes `web::install` refuse for one pump. No page does either.
- The error queue's carry-over branch never runs in a browser: the JS log's cap
  bites first.
- A duplicated `binding` number has no browser probe entry, and Chromium accepts
  an empty `visibility`, so the gate cannot catch a lost visibility word.
- `Capability::SamplerAnisotropy`'s `Yes` arm is unreachable: the limit is
  pinned to 1.
- `web/engine/demo.js`'s frame loop is the only drain of the command stream; the
  deleted WebGPU plan wanted a loop the backend owns. Whether `hal/channel`
  superseded that is not recorded.
