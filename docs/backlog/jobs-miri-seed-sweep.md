# Jobs: where does a seeded Miri sweep run?

2026-09-10

`miri (crcbl-jobs)` runs one seed. A protected-borrow UB in `pool::run_one`
(fixed) passed six CI runs; a sweep of
`MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-many-seeds=0..128" cargo miri test -p crcbl-jobs --tests pool::`
caught it (the seed number is not a handle). Nothing goes red if the borrow is
put back; `run_one`'s docs carry the recipe. A sweep costs minutes against the
per-PR job's half-minute. `mailbox`, `ring` and `deque` were never swept.

Options:

- A sweep of its own weekly job in `cron.yml`.
- Add `0..64` of `pool::tests` to the existing weekly Miri job.
- Decline, and let the next interleaving bug find whichever push is unlucky.

Recommendation: a job of its own (not an answer). The weekly Miri job hit its
hour limit after 2026-09-15 (fixed in `0b2cde80`), so adding minutes to it risks
that again.
