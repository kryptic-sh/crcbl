# The Vulkan suballocator is still owed

2026-08-27

`crcbl-vk` makes one `vkAllocateMemory` per resource, against
`maxMemoryAllocationCount` (4096 at minimum). Decided 2026-08-30 and ratified
2026-09-06: take `gpu-allocator` once the page allocator holds more than one
texture set (the viewer's shelf is the trigger), wrapped behind the three
`MemoryLocation`s.

**The trigger has fired, so this is due:** the page allocator landed 2026-09-06
with a page per kind (colour, normal, packed, emissive), the viewer's shelf is
built, and the VRAM goal of 2026-09-15 said it fires the trigger. Not built.

Fix shape for the BAR heap too: large host-visible buffers fill the 256 MiB BAR
heap, so give large ones dedicated allocations, map each host-visible block
once, and free through the deletion queue. D3D12 and Metal have the same shape.
See [VRAM candidates](rendering-vram-candidates.md).
