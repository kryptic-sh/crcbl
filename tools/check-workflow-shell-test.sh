#!/usr/bin/env bash
# `check-workflow-shell.sh` must report a planted offender, pass what is safe,
# and fail on a workflow it cannot read.
set -euo pipefail

cd "$(dirname "$0")/.."

# expect <name> <status> <workflow>
expect() {
  local result=0 output
  output=$(tools/check-workflow-shell.sh - <<<"$3" 2>&1) || result=$?
  if [ "$result" -ne "$2" ]; then
    printf '%s: expected exit %s, got %s\n%s\n' \
      "$1" "$2" "$result" "$output" >&2
    exit 1
  fi
  printf '%s: exit %s\n' "$1" "$result"
}

# job <runs-on> <step lines…>: a workflow of one job with those steps.
job() {
  printf 'jobs:\n  e2e:\n    runs-on: %s\n    steps:\n' "$1"
  shift
  printf '%s\n' "$@"
}

bare='      - run: tests/run-e2e.sh'
named='      - name: Run the suite'
bash_shell='        shell: bash'

expect 'a bare script on Windows' 1 "$(job windows-latest "$bare")"
expect 'the same step under bash' 0 \
  "$(job windows-latest "$bare" "$bash_shell")"
expect 'shell named before run' 0 \
  "$(job windows-latest "$named" "$bash_shell" '        run: run-e2e.sh')"
expect 'a step that asks for PowerShell' 1 \
  "$(job windows-latest "$bare" '        shell: pwsh')"
expect 'a bare script on Linux' 0 "$(job ubuntu-latest "$bare")"
expect 'a matrix runner' 1 "$(job "\${{ matrix.os }}" "$bare")"
expect 'a list of labels' 1 \
  "$(job $'\n      - self-hosted\n      - Windows' "$bare")"
expect 'a folded run with a filter' 1 \
  "$(job windows-latest "$named" '        run: >' \
    '          tests/run-e2e.sh -E' "          'test(x)'")"
expect 'a plain multi-line run' 1 \
  "$(job windows-latest "$named" '        run:' '          tests/run-e2e.sh')"
expect 'a script named only in a comment' 0 \
  "$(job windows-latest "$named" '        run: |' \
    '          # see run-e2e.sh' '          cargo test')"
expect 'an offender after a safe step' 1 \
  "$(job windows-latest "$bare" "$bash_shell" "$bare")"

defaults=$'    defaults:\n      run:\n        shell: bash'
expect "the job's default shell" 0 \
  "$(printf 'jobs:\n  e2e:\n    runs-on: windows-latest\n%s\n    steps:\n%s' \
    "$defaults" "$bare")"
workflow=$'defaults:\n  run:\n    shell: bash'
expect "the workflow's default shell" 0 \
  "$(printf '%s\n%s' "$workflow" "$(job windows-latest "$bare")")"
expect 'a job default over the workflow one' 1 \
  "$(printf '%s\njobs:\n  e2e:\n%s\n%s\n    steps:\n%s' \
    "$workflow" '    runs-on: windows-latest' "${defaults/bash/pwsh}" "$bare")"
expect 'a called workflow has no steps' 0 \
  $'jobs:\n  cancel:\n    uses: owner/repo/.github/workflows/x.yml@v1'

expect 'an empty file' 2 ''
expect 'no jobs' 2 'name: CI'
expect 'a job with no steps' 2 $'jobs:\n  e2e:\n    runs-on: windows-latest'
expect 'flow-style steps' 2 \
  $'jobs:\n  e2e:\n    runs-on: windows-latest\n    steps: [{ run: x.sh }]'
expect 'steps indented another way' 2 \
  $'jobs:\n  e2e:\n    runs-on: windows-latest\n    steps:\n    - run: x.sh'

# What YAML allows and the check cannot read, in a job that would else pass.
unread() {
  expect "$1" 2 "$(job windows-latest "$bare" "$bash_shell" "${@:2}")"
}
unread 'a quoted key' '      - "run": x.sh'
unread 'a quoted key after the dash line' "$named" '        "run": x.sh'
unread 'an aliased run' '      - run: *script'
unread 'an inline anchor' '      - &again run: x.sh'
unread 'an aliased step' '      - *again'
unread 'a lone dash' '      -' '        run: x.sh'
# A step repeated by alias is judged in the job that repeats it.
repeated() {
  job ubuntu-latest '      - &suite' '        run: run-e2e.sh' "${@:2}"
  printf '  again:\n    runs-on: %s\n    steps:\n      - *suite\n' "$1"
}
expect 'a bare step repeated on Windows' 1 "$(repeated windows-latest)"
expect 'a bash step repeated on Windows' 0 \
  "$(repeated windows-latest "$bash_shell")"
expect 'a bare step repeated on Linux' 0 "$(repeated ubuntu-latest)"

expect 'an aliased runner' 2 "$(job '*runner' "$bare")"
expect 'an alias in a flow list of runners' 2 "$(job '[*runner]' "$bare")"
expect 'an alias in a block list of runners' 2 \
  "$(job $'\n      - *runner' "$bare")"
