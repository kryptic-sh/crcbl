# Valgrind reports uninitialised values in `Ui`, undiagnosed

2026-09-17

Release Memcheck reports errors in `resolve_navigation`, at
`events.captured.filter(|_| engaged == Some(key))`, origin `Ui::new`. A UI-only
probe reproduces it and passes strict-provenance Miri. It may be a
compiler-and-tool interaction on a `None` payload or a real defect. Inspect the
optimised discriminant and payload dependencies before changing the expression;
do not suppress it first.
