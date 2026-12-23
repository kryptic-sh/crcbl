# Skinning: a retained skin-binding API

2026-10-31

`Skinning::begin_frame` uploads bindings only on change, but still reads every
binding each frame (EW's raid demo had over half its GPU-side frame CPU there,
about 18k bindings, before the compare).

Options: register bindings once and reference them through `SkinRange`, which
makes a steady frame O(ranges) and breaks every `SkinRange` builder
(`apps/puppet`, `apps/viewer`, `apps/editor`, crcbl-dx12's `renderer_registers`,
the `crcbl` and `crcbl-vk` e2e tests, and EW); keep the compare.

Recommendation (not an answer): keep the compare until a profile after it shows
the read matters; no such profile is recorded.
