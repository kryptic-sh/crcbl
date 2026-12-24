# Documentation

Index of Crucible's documentation: the backlog, the plans, the topic records,
the Metal investigation reports and format specifications.

## Working lists

- [Backlog](backlog/README.md): open work, gaps, deferred findings and decisions
  waiting on the owner
- [Plans](plan/README.md): topic plans with their status
- [Sample plans](plan/sample/README.md): sample plans and their status

## Topic docs

- [Design](design.md): locked architectural decisions and principles
- [Rendering](rendering.md): rendering records — measurements, investigations,
  declined ideas and lessons
- [Backends](backends.md): backend and windowing records (`crcbl-vk`,
  `crcbl-mtl`, `crcbl-dx12`, `crcbl-shell`)
- [Browser](browser.md): WebGPU and demo-site (`crcbl.kryptic.sh`) records
- [Simulation](simulation.md): simulation records — determinism, physics, audio,
  ECS, networking and skinning
- [Editor](editor.md): editor (`apps/editor`) and `crcbl::scene_edit` records
- [Samples](samples.md): what samples are for, rules every sample inherits and
  sample records
- [Tooling](tooling.md): assets, scenes, UI, CLI, debug tools and profiling
  records
- [Process](process.md): how work proceeds, testing, harnesses and gates
- [CI](ci.md): CI workflow and gate records

## Metal investigation records

- [Metal hardware baseline and performance](metal-local-baseline.md): offscreen
  Apple M3 Pro baseline, fixes and measured performance (2026-09-10)
- [Metal validation iteration](metal-validation-iteration.md): failing mesh and
  forward suites on Metal API warnings and shader faults (2026-09-10)
- [Metal geometry preference](metal-geometry-preference.md): mesh-shader vs
  `IndirectPerBatch` measurement and preference decision (2026-09-11)
- [Material sampling on Metal](metal-material-sampling.md): early-return
  material sampling measurement on Apple M3 Pro (2026-09-11); raw data in
  [metal-material-sampling-results.json](metal-material-sampling-results.json)

## Specifications

- [`.crpix` pixel art format](specs/crcbl/pix.md): build-time text authoring
  format for pixel art baked to PNG and Aseprite JSON
