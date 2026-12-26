# A `GameModule` cannot receive a client command

2026-08-27

The server's receive loop takes console sets and scene edits; neither reaches a
module, so a game cannot take its own command and reply. `apps/bracket` owes
sample rule 2 (a `World` and a `GameModule`) on it: queueing, leaving and
reporting are commands ([samples notes](../samples.md)). Wasm hosting is
deferred by the owner (the [wasm game modules](../plan/wasm-modules.md) plan).
