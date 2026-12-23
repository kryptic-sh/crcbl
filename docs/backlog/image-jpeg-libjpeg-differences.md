# crcbl-image JPEG differs from libjpeg-turbo on some files

2026-11-26

Found by the stb review and later slices:

- **24 generated YCbCr files differ from `djpeg`**, one with luma sampled 1×2,
  so "same pixels as libjpeg-turbo" is too wide for those samplings. Look at
  which upsampler libjpeg-turbo picks; regenerate with `cjpeg -sample`.
- **Restart recovery is partial:** `Bits::restart` takes any `RSTn` without
  checking its number and refuses leftover bytes, where libjpeg-turbo skips and
  resyncs. 69 of 320 damaged multi-scan files are refused that libjpeg-turbo
  decodes.
- **A Huffman code over 16 bits is refused** (libjpeg-turbo warns and reads
  symbol 0): 71 of those 320.
- **A run past its band refuses a first pass or sequential block**;
  libjpeg-turbo writes it and reads on. Unverified against `djpeg`.
- Junk between segments reports "the file ends before its end-of-image marker",
  which misleads.
- The work bound refuses some files damaged in several scans (the owner chose
  the strict allowance on 2026-11-26; `PADDED_READS_PER_ENTROPY_BYTE`). The 8.5%
  of the review's set it was measured on has not been re-measured.

Block smoothing is in [the owner's calls](image-limits-and-smoothing-calls.md).
