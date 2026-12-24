# CI's Vulkan layer no longer sees hazards between submissions

2026-12-24

The `vk e2e (lavapipe)` job's reach line says whether synchronisation validation
sees a missing barrier between two submissions, which every missing cross-frame
barrier is. Main runs 36075292522 (2026-09-24) and 39344409841 (2026-10-19), on
`ubuntu-24.04` with layer 1.3.275, printed `cross-submission=yes`. Run
41741089860 (2026-11-03), on Ubuntu 26.04 with layer 1.4.341, printed
`cross-submission=no`, as did every green main run from 2026-12-13 to 2026-12-23
and the Windows leg in run 51259064782. The Linux jobs run `ubuntu-latest`,
which moved. A local run with SDK 1.4.357's layer printed the same. The older
layer caught bugs of that class (the culling-stats ring, the read-only depth
attachment); nothing fails on `no`, so the change went unnoticed.

Options:

- **Run the Linux jobs that set `CRCBL_VK_SYNC_VALIDATION` on `ubuntu-24.04`**,
  which brings 1.3.275 and the Mesa that goes with it. The old layer alone on
  26.04 is not enough: [it refuses a newer lavapipe's device](../notes/ci.md).
  That runner image retires some day.
- **Rely on the null-backend tests**
  (`a_reused_slot_barriers_against_the_frame_that_wrote_it_last`,
  `a_second_frame_barriers_against_what_the_first_one_left`): no CI change, but
  they cover only the hazards somebody thought to assert.

Recommendation: `ubuntu-24.04`, because a null-backend test cannot find a
missing barrier nobody wrote it for. The fix also makes the Linux jobs fail on
`cross-submission=no`, and rewords `run-vk-e2e.sh`'s banner, which still calls
the Linux CI leg the stronger one.
