# Vulkan validation: windowed sync hazards and what the gate cannot see

2026-09-06

- **Sync validation is off on the windowed harnesses**
  (`run-samples-windowed.sh`, the shell's `run-x11-e2e.sh` and
  `run-wayland-e2e.sh`, `run-windowed-e2e.sh`) and on `run-cli-e2e.sh`. Layer
  1.3.275 reports a `WRITE-AFTER-READ` on every acquired image's first
  transition that 1.4.357 does not. Trigger: CI's layer modelling the acquire
  read as 1.4.357 does; whether its current build does was not re-measured
  ([what CI's layer sees](ci-vulkan-cross-submission-reach.md)). Giving
  `ResourceState::Undefined` a source scope was measured and rejected
  ([notes](../notes/backends.md)).
- **An error raised while the device and instance drop is never taken**; it
  would take a drain inside the backend's `Drop` with nowhere to return it.
- `ValidationSink::CAPACITY` bounds what the drain hands back.
- The provocation fires once, at the first present, so a messenger that goes
  quiet later still passes. An error delivered at warning severity still passes
  the harnesses' pattern.
- With the self-test and `CRCBL_VK_VALIDATION_FATAL=1` together, `take_error`
  attributes the injected message to the layer.
- Warnings are outside the binary gate on purpose.
