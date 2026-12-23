# Coverage gates one workspace floor, not per-crate floors

2026-08-27

`ci.yml`'s coverage job gates one `COVERAGE_FLOOR`; the testing plan promised
per-crate floors (core, phys and net high; backends looser). It takes
`cargo llvm-cov report --package` runs or a script over the JSON export, each
floor set just below measured coverage and shown to fail before it is trusted.
