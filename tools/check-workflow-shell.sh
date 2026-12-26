#!/usr/bin/env bash
# No workflow step hands a `.sh` script to PowerShell.
#
#   tools/check-workflow-shell.sh [file…]   # default: every tracked workflow
#                                           # `-` reads one from stdin
#
# WHY THIS EXISTS
#   A `run:` step on a Windows runner is PowerShell unless it says otherwise,
#   and PowerShell given `path/to/script.sh` runs none of it and succeeds. The
#   `dx12-e2e` job's refusal step stood green that way, without running a test.
#
# WHAT IT CHECKS
#   In a job that can run on Windows — `runs-on` names Windows, or is an
#   expression such as `${{ matrix.os }}` — every step whose `run:` names a
#   `.sh` file runs under `bash`: by its own `shell:`, else the job's
#   `defaults.run.shell`, else the workflow's.
#
#   It reads the block layout prettier leaves (jobs at two spaces, their keys
#   at four, steps at six, step keys at eight) and no other YAML. A whole step
#   may be anchored (`- &name`, its keys below) and repeated (`- *name`).
#
#   So that a layout it cannot read is not a pass, it fails on:
#     - a `run:` it cannot place;
#     - a quoted key;
#     - a lone `-` among steps;
#     - any other anchor or alias where it reads a key or its value, and a
#       `*` anywhere in a `runs-on:`;
#     - a file in which it found no job;
#     - a job with neither a step nor the `uses:` of a called workflow.
#
#   It does not evaluate expressions or `if:`, so a step that only ever runs on
#   Linux inside a matrix job still has to name its shell.
#
# WHAT IT DOES NOT COVER
#   Composite actions under `.github/actions`, and a Windows runner none of
#   whose labels contains "windows", such as a self-hosted one.
#
# Exit status: 0 clean, 1 an offending step, 2 a file it could not check.

set -euo pipefail

cd "$(dirname "$0")/.."

files=("$@")
if [ ${#files[@]} -eq 0 ]; then
  listed=$(git ls-files '.github/workflows/*.yml' '.github/workflows/*.yaml')
  if [ -z "$listed" ]; then
    echo "check-workflow-shell: no tracked workflow to check" >&2
    exit 2
  fi
  mapfile -t files <<<"$listed"
fi

status=0
for file in "${files[@]}"; do
  result=0
  awk -v name="$file" '
    function value(text) {
      sub(/^[^:]*:[ \t]*/, "", text)
      sub(/[ \t]+#.*$/, "", text)
      gsub(/["\047]/, "", text)
      return text
    }
    function cannot(why) {
      printf "%s:%d: %s\n", name, NR, why > "/dev/stderr"
      broken = 1
    }
    function readable(text) {
      if (text ~ /^([&*"\047{?]|<<:|[A-Za-z0-9_-]+:[ \t]+[&*])/)
        cannot("a quoted key, anchor, alias or flow mapping cannot be read")
    }
    # One key of a step (indent 8, or on its dash line).
    function step_key(text) {
      readable(text)
      if (text ~ /^run:( |$)/) {
        run_line[steps] = NR
        start_block("run", 8, text)
      } else if (text ~ /^shell:/) {
        step_shell[steps] = value(text)
      }
    }
    function repeat_step(anchor) {
      if (!(anchor in anchored)) {
        cannot("an alias of no step this check has read")
        return
      }
      step_run[steps] = step_run[anchored[anchor]]
      step_shell[steps] = step_shell[anchored[anchor]]
      run_line[steps] = NR
    }
    function start_block(kind, indent, text) {
      block = kind
      block_indent = indent
      body = value(text)
      if (body ~ /^[|>][-+0-9]*$/) body = ""
      add_block(body)
    }
    function add_block(text) {
      sub(/^[ \t]+/, "", text)
      if (text ~ /^#/) return
      if (block == "run") {
        step_run[steps] = step_run[steps] " " text
        return
      }
      if (text ~ /[*]/) cannot("an aliased runner cannot be read")
      job_runner[jobs] = job_runner[jobs] " " text
    }

    { line = $0; sub(/\r$/, "", line) }
    line ~ /^[ \t]*$/ { next }
    {
      match(line, /^ */)
      indent = RLENGTH
      text = substr(line, indent + 1)
    }
    block != "" && indent > block_indent { add_block(text); next }
    { block = "" }
    text ~ /^#/ { next }

    indent == 0 {
      top = text
      sub(/:.*/, "", top)
      in_defaults = 0
      in_steps = 0
      next
    }
    top == "defaults" {
      if (text ~ /^shell:/) workflow_shell = value(text)
      next
    }
    top != "jobs" { next }

    indent == 2 {
      jobs++
      in_defaults = 0
      in_steps = 0
      next
    }
    indent == 4 && text !~ /^-/ {
      readable(text)
      in_defaults = text ~ /^defaults:/
      in_steps = text ~ /^steps:/
      if (text ~ /^steps:[ \t]*\[/) cannot("flow-style steps cannot be read")
      if (text ~ /^runs-on:/) start_block("runner", 4, text)
      if (text ~ /^uses:/) job_work[jobs] = 1
      next
    }
    in_defaults {
      if (text ~ /^shell:/) job_shell[jobs] = value(text)
      else if (text !~ /^(run|working-directory):/)
        cannot("a defaults block this check cannot read")
      next
    }
    in_steps && indent == 6 && text ~ /^- / {
      steps++
      step_job[steps] = jobs
      job_work[jobs] = 1
      sub(/^- +/, "", text)
      if (text ~ /^&[^ \t]+$/) anchored[substr(text, 2)] = steps
      else if (text ~ /^[*][^ \t]+$/) repeat_step(substr(text, 2))
      else step_key(text)
      next
    }
    in_steps && text == "-" { cannot("a lone `-` cannot be read"); next }
    in_steps && indent == 8 { step_key(text); next }
    text ~ /^(- +)?run:( |$)/ { cannot("a `run:` this check cannot place") }

    END {
      if (jobs == 0) {
        printf "%s: found no job, so nothing was checked\n",
          name > "/dev/stderr"
        exit 2
      }
      for (job = 1; job <= jobs; job++) {
        if (job in job_work) continue
        printf "%s: job %d of %d has no step this check can read\n",
          name, job, jobs > "/dev/stderr"
        broken = 1
      }
      for (step = 1; step <= steps; step++) {
        if (step_run[step] !~ /\.sh([^A-Za-z0-9_.-]|$)/) continue
        scripts++
        job = step_job[step]
        if (tolower(job_runner[job]) !~ /windows|[$][{][{]/) continue
        shell = step_shell[step]
        if (shell == "") shell = job_shell[job]
        if (shell == "") shell = workflow_shell
        if (shell ~ /^bash( |$)/) continue
        printf "%s:%d: a step that can run on Windows hands a .sh file to %s\n",
          name, run_line[step], shell == "" ? "PowerShell" : shell
        offending = 1
      }
      if (broken) exit 2
      if (offending) exit 1
      printf "%s: %d job(s), %d step(s), %d running a script, clean\n",
        name, jobs, steps, scripts
    }
  ' "$file" || result=$?
  if [ "$result" -gt "$status" ]; then status=$result; fi
done

if [ "$status" -eq 1 ]; then
  echo >&2
  echo "Add \`shell: bash\` to each step above." >&2
fi
exit "$status"
