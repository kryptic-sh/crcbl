# Parked branch: `docs/plan-names-backends`

2027-01-02

Four commits that take plan numbers out of the comments in `crcbl-hal`,
`crcbl-vk` and `crcbl-dx12`, and narrow
[the item they work on](plan-names-without-numbers.md). Comments and docs only;
reviewed twice, no blockers and no nits open.

Left: the verdict of CI run 53285318497 on `c5f447d6` (the `linux` and `windows`
jobs; nothing was compiled before it, and rustdoc is what could fail). Then
rebase onto `main`, where the held Metal submissions changed some of the same
files, run those two jobs again and land it. `crcbl-mtl` is next.
