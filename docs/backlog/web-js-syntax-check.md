# The JavaScript syntax check checks almost nothing

2026-12-23

The "Syntax-check the shim" step of `.github/workflows/pages.yml` cannot see
most syntax errors (seen on Node 24.8.0 with planted ones). The fix is slice W13
of [plan 63](../plan/63-file-splits-webgpu.md), which can land alone; every
tracked `.js` and `.mjs` under `web/` passes `node --input-type=module --check`
today.
