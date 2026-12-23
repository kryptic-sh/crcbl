# Horde: the default enemy cap and the browser scale number

2026-08-27

Measurements are in [the samples notes](../notes/samples.md) (_horde (03): the
scale push, measured_).

- **`DEFAULT_MAX_ENEMIES` is well under the plan's ten thousand.** The tick
  parallelises now; raising the ceiling and measuring where it breaks has not
  run (`--max-enemies` raises it without a rebuild).
- **No browser scale number:** the only browser this repository drives is
  Chromium's SwiftShader, so it needs a machine with a real browser GPU. The
  wasm build already logs its pass table (`Loop::finish`).
