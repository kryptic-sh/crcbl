# crcbl-image without external crates: plan 61's decisions

2026-11-26

Asked by the owner. [Plan 61](../plan/61-image-without-crates.md) says `png` is
feasible and next, and nothing is built. It waits on where CRC-32 lives, whether
the other `png` users move, the encoder's quality bar, and what to do about the
text crates, which are a workspace-wide question.
[infr's requests](image-infr-generation.md) build on its encoder.

Options: those [plan 61](../plan/61-image-without-crates.md) lists under
"Decisions this needs" and, for the text crates, in its last section.

Recommendation (not an answer): move CRC-32 to `crcbl-core`, move every `png`
user, encode with dynamic Huffman (`crcbl-sprite` bakes at
`Compression::Balanced` today, and infr sends images over HTTP), and keep the
text crates behind `svg-text`.
