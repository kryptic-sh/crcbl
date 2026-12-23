# HDR display output is unbuilt and undesigned

2026-09-24

The frame is HDR up to the tonemap and the swapchain is sRGB only:
`SurfaceCaps::preferred_format` takes the first sRGB format and `SwapchainDesc`
has no colour space. The `HDR output` settings key has no reader (see
[quality presets](rendering-quality-preset-rows.md)).

No design was written. A suggestion: a colour space on the swapchain seam and in
`SurfaceCaps`, each backend's mapping (`VkColorSpaceKHR`, DXGI's colour space,
`CAMetalLayer` EDR, the canvas's HDR tone mapping), a display-referred encode in
the tonemap, and a reader for the key. A display that cannot show HDR must
refuse the key under the clamp-downward settings rule; how is part of the
design.
