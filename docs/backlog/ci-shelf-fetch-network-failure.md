# The shelf fetch can fail the `linux` job by itself

2026-09-11

`tools/fetch-shelf.sh` downloads 138 MB from `raw.githubusercontent.com`; run
34589658129 lost two files to connection resets (curl exit 35) and failed the
job though its checks passed. The script passes `curl --retry 3`, which does not
retry a reset without `--retry-all-errors`, so adding that flag is the likely
fix. The step's log is the only place that says why it failed, and a local
`--check` cannot tell (a fresh machine reports every file missing).

Also: the 138 MB is fetched on every run, uncached (`actions/cache` keyed on
`apps/viewer/assets/shelf.sha256` would hold it), no job fetches the shelf on
macOS or Windows, so the script's `shasum` branch never runs in CI, and
`tools/run-samples-windowed.sh`'s `generate_viewer_model` could give way to the
committed Suzanne.
