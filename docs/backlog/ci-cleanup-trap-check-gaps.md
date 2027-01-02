# The cleanup-trap check misses shapes and refuses good ones

2027-01-02

`tools/check-cleanup-traps.sh`, from the review of #129. Each case below was run
through its `scan_script` on 2027-01-02. The fixes belong with a self-test case
each (`assert_scan_fails`, `assert_scan_passes`).

- **Traps it never sees,** though its header says every tracked script is
  checked: `sep_trap_re` wants the start of a line, `;`, `&&`, `||`, `then`,
  `do` or `else`, so a bad trap after a `case` arm's `)`, after `(` or `{`, or
  with its signals on a backslash-continued line passes.
- **`=~ cleanup` matches anywhere in the action,** so `trap 'echo cleanup' EXIT`
  is refused.
- **`trap_re` cannot parse an escaped quote,** so `trap "rm -f \"$LOG\"" EXIT`
  is reported as unrecognised.
- **The deferred-`$?` rule needs `cleanup` in the action,** so
  `trap finish EXIT` passes even if `finish` opens with `local status=$?`.
- `scan_script` holds its path twice, as `file` and as `label`.
