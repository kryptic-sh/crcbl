#!/usr/bin/env bash
# Load the built demo site in a real browser and check that a demo renders.
#
# CRCBL_WEB_E2E_DEMO picks which one; `breakout` by default. One demo per run —
# the driver launches a browser and reads one canvas — so CI runs this script
# once per demo and a failure names the game.
#
#   ./web/run-browser-e2e.sh [--build] [--headless] [--hardware] [driver args…]
#
#     --build      build the site into $SITE_DIR first, rather than driving
#                  whatever is already there
#     --headless   skip Xvfb and run the browser `--headless=new`
#     --hardware   pin the adapter mode instead of letting it choose
#
#   Everything after those is passed to `web/tools/browser-e2e.mjs`, which reads
#   the options below and **refuses any other**:
#
#     --site <dir>       the built site to serve. Set for you from $SITE_DIR
#     --demo <path>      the demo directory inside it. Set for you from
#                        $CRCBL_WEB_E2E_DEMO
#     --adapter <mode>   `auto`, `hardware` or `swiftshader`
#     --timeout <ms>     how long start-up is given
#     --out <dir>        where the screenshot and the page log are written
#     --no-isolation     serve without the COOP/COEP pair, and expect the
#                        document to say so. Set by the second run below
#     --groups <letters> make only these of the driver's lettered groups, comma
#                        separated: `--groups C` or `--groups D,E,F,G,H,I`. A
#                        and B always run, and so does the opening of C every
#                        later group stands on. The named-check guards below
#                        each belong to a group and are asked only of a run
#                        that selected it. Default: every group. CI's `demos`
#                        job in `.github/workflows/pages.yml` splits its
#                        heaviest demos into two shares with it
#
#   The refusal is the point of writing them out here. This script recognises
#   three flags and forwards the rest without looking at them, so a flag from a
#   *different* gate — `web/run-render-harness-e2e.sh`'s `--expect-fail ssr,ui`
#   is the one that prompted this — used to be accepted, ignored and never
#   mentioned. The driver is the single list; it exits 2 naming the flag, and the
#   branch below says so rather than reporting a run that checked nothing.
#
# The same shape as `crates/crcbl-vk/tests/run-vk-e2e.sh` and
# `crates/crcbl-shell/tests/run-x11-e2e.sh`: it brings its own environment up,
# says what it needs and why, prints what it actually checked, and **fails when
# zero checks ran** — `docs/process.md` names a silently-skipped e2e job
# as a known trap and this is the guard against it.
#
# WHAT THIS IS THE ONLY GATE FOR
#   `web/tools/check-exports.mjs` proves the wasm artifact's symbols line up
#   with what the shim calls. `web/tools/smoke.mjs` instantiates that artifact
#   under Node with every import stubbed and drives the documented boot order.
#   Neither can see a GPU, so both stop one call short of the P5 gate: a browser
#   that loads the page, opens a WebGPU device, and puts pixels on a canvas.
#
#   This script is that last step, and it reads the canvas back rather than
#   trusting a status code — a black canvas satisfies every other check in the
#   repository.
#
#   It is also the only gate on **touch**. `Input.dispatchMouseEvent` is a mouse:
#   `pointerType` is "mouse", `isPrimary` is never false, no `pointercancel` is
#   ever raised, and the browser does not consult `touch-action` on the way. So
#   the shim's touch handling and the CSS that decides whether the browser hands
#   a gesture to the page at all are invisible to every check outside group F,
#   which turns touch emulation on and dispatches real contacts. The named guard
#   below insists that group ran.
#
#   It is also the only gate that reads **the sRGB encode off a picture**.
#   `web/run-probe-e2e.sh` covers both halves of the mechanism and covers them
#   well — its group I fails if the caps offer no sRGB format, its group X if the
#   canvas is configured or viewed without one — but every byte either of them
#   compares is copied out on the GPU and handed to wasm, and both drive
#   `crcbl-webgpu`'s probe exports on a page with no engine running. Neither ever
#   asks the browser what it composited, and neither is a demo. Group G here
#   reads a demo's own flat clear colour off the element a visitor looks at,
#   through `toDataURL`, and compares it against the byte an sRGB target holds —
#   a mid-range colour, because 0.0 and 1.0 encode to themselves and a check
#   against either cannot fail. It is the shape of the check the "frames come
#   back dark" bug got past, and the guard below insists it ran.
#
#   It is also the only gate on **cross-origin isolation**. `web/tools/serve.mjs`
#   sends COOP and COEP, `web/build.sh --serve` runs that same server, and the
#   driver asserts `crossOriginIsolated === true` inside the loaded document —
#   the precondition for `SharedArrayBuffer`, and therefore for any wasm build
#   with `+atomics`. Nothing else in the repository would notice those headers
#   going missing, so the named-check guard below insists that assertion ran.
#
#   And it is the only gate on **the origin a visitor actually gets**. Those two
#   headers are exactly what GitHub Pages cannot send, so every check above is
#   made against an origin nobody outside this repository ever loads. One demo is
#   therefore driven a second time behind `serve.mjs --no-isolation`, where the
#   driver expects `crossOriginIsolated === false` and the demo has to boot, open
#   a device and draw anyway. See the block near the bottom for why it is one
#   demo and why it is that one.
#
#   And it is the only gate on **its own reporting channels**. Three of the
#   driver's checks assert that nothing was reported — no uncaught exception, no
#   missing asset, no WebGPU device error — and each of them passes just as
#   happily against a listener that was never attached, a filter that swallows
#   everything, or a server that stopped recording its 404s. Group H breaks all
#   three on purpose and asserts the break was seen, which is the shape
#   `crcbl-vk`'s `validation_gate` had to grow after a green suite turned out to
#   be reading a log sink nobody installed. The guard below insists it ran.
#
#   And it is the only gate on **what the WebGPU backend never let go of**.
#   `crcbl-vk` warns at device teardown for every object a caller never
#   destroyed, named by kind, and its e2e runners fail on that line;
#   `crcbl-dx12` and `crcbl-mtl` carry the same warning. `crcbl-webgpu` has no
#   device teardown on the Rust side to hang one on — it is a command stream —
#   but the browser side of it is a handle table per kind, and an object the
#   stream created and never destroyed is a slot still occupied. So the warning
#   is written there instead: `Replayer#replay` in `web/engine/gpu-replay.js`
#   emits the same line, in the same words, when the stream ends.
#
#   This script therefore gates it twice, and the two are not the same check.
#   The grep near the bottom fails the run on that line, exactly as
#   `run-vk-e2e.sh` does. Group I in the driver — the demo stopped through its
#   own button, then `Replayer#liveObjects` and `Replayer#teardownReport` asked
#   what is left and whether anything asked at all — is what stops that grep
#   from being a pattern that can never match: a clean run is silent and so is a
#   reporter that never fired. `web/tools/gpu-replay.mjs` covers the reading
#   itself against a stub, the counts following the tables down as well as up.
#   The guards below insist both halves ran.
#
#   It is **not** the gate on `crcbl-webgpu`'s command stream. Those are the
#   PROBE groups in `web/tools/probe-groups.mjs`, driven by
#   `web/run-probe-e2e.sh` against a page with no engine running on it. This
#   script is the demo gate, and the demo renders through `crcbl-webgpu` because
#   that is the only GPU backend a wasm build of the umbrella links.
#
# WHAT IT NEEDS
#   * **A Chromium or Chrome with WebGPU.** `CRCBL_CHROMIUM` pins one;
#     otherwise `google-chrome`, `google-chrome-stable`, `chromium` and
#     `chromium-browser` are tried in that order and a miss is a hard failure
#     with the list printed. GitHub's `ubuntu-latest` image ships
#     `/usr/bin/google-chrome`; that is the assumption this makes in CI, and it
#     fails loudly rather than skipping if the assumption stops holding.
#   * **Node 22 or newer**, for the global `WebSocket` the DevTools client uses.
#     There is no npm step and no `node_modules` — the shim's no-npm policy
#     applies to its tests too.
#   * **Xvfb**, if there is one. See below: it is what makes this work on a
#     machine with no GPU, which is every CI runner.
#   * **No GPU.** Nice to have, not needed.
#
# WHY Xvfb AND NOT `--headless`
#   Chromium's WebGPU canvas can be read back in some configurations and not
#   others, and the difference is not documented anywhere. Measured on Chromium
#   151 with a page that does nothing but clear a canvas to a known colour:
#
#     display   adapter        canvas.toDataURL()
#     --------  -------------  ---------------------------------------
#     headless  hardware       the colour it drew
#     headless  SwiftShader    transparent black — *silently*
#     Xvfb      SwiftShader    the colour it drew
#     Xvfb      hardware       transparent black — *silently*; the WebGPU
#                              device is lost part-way through the run
#
#   A CI runner has no GPU, so headless plus SwiftShader is the box CI would
#   land in, and it is the one that reports a perfectly rendered frame as blank.
#   Running inside Xvfb moves it to the row that works, which is why this script
#   starts one; `--headless` skips it for a machine that has no Xvfb or where
#   the hardware path is what is wanted.
#
#   The shape of that table survived Chromium 151; the SwiftShader row that
#   works did not survive on its own. It read transparent black there too until
#   `browser-e2e.mjs` learned to put Chromium's *shared image* device on
#   SwiftShader alongside WebGPU's, which is where the reasoning lives.
#
#   None of that is trusted rather than checked: `browser-e2e.mjs` runs the
#   known-colour clear first, in the same browser with the same flags, and
#   refuses to interpret the render checks unless it comes back with the colour
#   it drew. It also tries both adapters and keeps whichever one passes, so the
#   table above is a description of what happens rather than a configuration
#   anyone has to get right.
#
# THE CHROMIUM FLAGS
#   Measured, not copied. Each is commented at its use in `browser-e2e.mjs`; the
#   short version:
#
#     --headless=new                    old headless has no GPU stack at all,
#                                       so `navigator.gpu` is simply absent
#     --enable-unsafe-webgpu            Chrome refuses WebGPU when the GPU
#       --use-webgpu-adapter=swiftshader  feature status is
#                                       `unavailable_software`, which is what a
#                                       machine with no GPU reports; this pair
#                                       lifts the refusal and asks for
#                                       Chromium's bundled software Vulkan
#     --enable-features=Vulkan          the hardware mode **on Linux**: without
#       --use-angle=vulkan                them the GPU process falls back to
#                                       ANGLE SwiftShader GL and `chrome://gpu`
#                                       still says
#                                       `webgpu: unavailable_software`. macOS
#                                       and Windows want their own graphics API
#                                       here — `--use-angle=metal` and
#                                       `--use-angle=d3d11`; Chrome's Dawn has
#                                       no Vulkan backend on macOS at all, so
#                                       this pair asks it there for an adapter
#                                       that cannot exist. The branch is in
#                                       `web/tools/browser-launch.mjs`
#     --enable-features=Vulkan          the software mode's other half: the
#       --use-vulkan=swiftshader          device Chromium hands canvases around
#                                       on has to be the same one WebGPU renders
#                                       with, or the compositor cannot read the
#                                       canvas back and `toDataURL` returns
#                                       uninitialised memory
#     --enable-unsafe-swiftshader       the software mode's too: on Linux, a
#                                       headless Chrome 159 given the software
#                                       mode's flags above got no adapter without
#                                       it. The measurement is at `gpuFlags` in
#                                       `web/tools/browser-launch.mjs`
#     XDG_CONFIG_HOME=<throwaway>       not a flag: some distributions' launcher
#                                       appends `~/.config/chromium-flags.conf`
#                                       to the command line. One containing
#                                       `--ozone-platform=wayland` takes the GPU
#                                       process down in a headless run and hides
#                                       WebGPU entirely, which looks exactly
#                                       like a browser without WebGPU support
#
# ENVIRONMENT
#   CRCBL_CHROMIUM             Path to the browser binary.
#   CRCBL_CHROMIUM_NO_SANDBOX  `1` adds `--no-sandbox`. Needed where user
#                              namespaces are unavailable; added automatically
#                              when running as root.
#   CRCBL_CHROMIUM_FLAGS       Extra flags, space separated. The escape hatch
#                              for a runner nobody here has.
#   CRCBL_WEB_E2E_ADAPTER      `auto` (default), `hardware` or `swiftshader`.
#   CRCBL_WEB_E2E_TIMEOUT_MS   How long start-up is given. SwiftShader is slow.
#   SITE_DIR                   Where the built site is. Default `target/site`.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SITE="${SITE_DIR:-$REPO/target/site}"
BUILD=0
HEADLESS=0
SCREEN="${CRCBL_WEB_E2E_SCREEN:-1280x800x24}"
DISPLAY_TIMEOUT_S="${CRCBL_WEB_E2E_DISPLAY_TIMEOUT_S:-20}"

while [ "$#" -gt 0 ]; do
    case "$1" in
        --build)
            BUILD=1
            shift
            ;;
        --headless)
            HEADLESS=1
            shift
            ;;
        --hardware)
            export CRCBL_WEB_E2E_ADAPTER=hardware
            shift
            ;;
        *)
            break
            ;;
    esac
done

# Node's global `WebSocket` landed in 22. Without it the DevTools client fails
# with `WebSocket is not defined`, which is a confusing way to learn that the
# runtime is too old.
if ! command -v node >/dev/null 2>&1; then
    echo "crcbl web e2e: node not found; this harness needs Node 22 or newer" >&2
    exit 1
fi
NODE_MAJOR="$(node --version | sed -E 's/^v([0-9]+).*/\1/')"
if [ "$NODE_MAJOR" -lt 22 ]; then
    echo "crcbl web e2e: node $(node --version) is too old; the DevTools client needs the global WebSocket from Node 22" >&2
    exit 1
fi

if [ "$BUILD" = "1" ] || [ ! -d "$SITE" ]; then
    echo "crcbl web e2e: building the site into $SITE"
    SITE_DIR="$SITE" "$REPO/web/build.sh"
else
    # **A REUSED SITE IS THE ONE WAY THIS HARNESS LIES.** Without `--build` the
    # run drives whatever `target/site` already holds, so an edit to
    # `web/engine/*.js` — or to the Rust the wasm is built from — is tested in
    # its previous form and the gate passes on code that is not the code under
    # test. That is not theoretical: it produced three green runs in a row for
    # edits deliberately made to fail, and on 2026-08-20 it did it again for a
    # Rust edit, reporting a frozen camera as "it took 2 values".
    #
    # A warning rather than a rebuild, because CI already runs `web/build.sh`
    # itself before calling this and would then pay for the build twice on every
    # demo.
    #
    # **The Rust half is checked here rather than left to cargo.** This comment
    # used to say "the wasm has `build.sh`'s own staleness handling", which is
    # true of `build.sh` and irrelevant in this branch: `build.sh` is exactly
    # what does not run here, so no `cargo` invocation ever compares a source
    # against the artifact. A `.rs` or `.slang` edit therefore produced no
    # warning at all — the silent half of the failure this block exists to make
    # loud.
    STAMP="$SITE/engine/demo.js"
    if [ -f "$STAMP" ]; then
        # `-newer` rather than a shell loop comparing timestamps: under `set -e`
        # a loop whose last comparison is false exits non-zero and takes the
        # whole run with it, silently, which is how this guard first shipped.
        # The parentheses are load-bearing — without them `-newer` binds to the
        # second `-name` alone and every `.js` file matches.
        #
        # `apps` and `crates` rather than the whole repository: `$REPO/target`
        # holds build output newer than the site by construction, and every
        # source the demos are built from is under one of those two.
        NEWER="$(find "$REPO/web/engine" "$REPO/web/tools" \
            \( -name '*.js' -o -name '*.mjs' \) -newer "$STAMP"
            find "$REPO/apps" "$REPO/crates" \
            \( -name '*.rs' -o -name '*.slang' -o -name 'Cargo.toml' \) \
            -newer "$STAMP")"
        if [ -n "$NEWER" ]; then
            echo "crcbl web e2e: WARNING — $SITE is older than these sources, so this run does not test them:" >&2
            # Indented with a read loop rather than `sed 's|^|  |'`, which is
            # what SC2001 asks for. `printf '  %s\n' "$NEWER"` is the obvious
            # rewrite and is **wrong**: it indents the first line only, because
            # the whole variable arrives as one argument. Checked against the
            # `sed` it replaces, on a multi-line list.
            while IFS= read -r stale; do
                printf '  %s\n' "$stale" >&2
            done <<<"$NEWER"
            echo "crcbl web e2e: re-run with --build (or run ./web/build.sh) before believing the result" >&2
        fi
    fi
fi

# Which demo this run drives. One at a time, because the driver launches its own
# browser and reads one canvas; the loop over demos is the caller's, and CI's
# loop names each demo that failed.
DEMO="${CRCBL_WEB_E2E_DEMO:-breakout}"
if [ ! -f "$SITE/demos/$DEMO/index.html" ]; then
    echo "crcbl web e2e: $SITE has no $DEMO demo; run ./web/build.sh" >&2
    exit 1
fi

RUNTIME_DIR="$(mktemp -d -t crcbl-web-e2e.XXXXXX)"
chmod 700 "$RUNTIME_DIR"
XVFB_LOG="${RUNTIME_DIR}/xvfb.log"
OUTPUT="${RUNTIME_DIR}/driver.log"

cleanup() {
    local status="$1"
    trap - EXIT INT TERM
    if [ -n "${XVFB_PID:-}" ]; then
        kill "$XVFB_PID" 2>/dev/null || true
        wait "$XVFB_PID" 2>/dev/null || true
    fi
    rm -rf "$RUNTIME_DIR"
    exit "$status"
}
trap 'cleanup $?' EXIT
trap 'cleanup 130' INT
trap 'cleanup 143' TERM

# Inherit nothing from an outer session. A developer running this on a live
# desktop must not have a browser window appear on their screen, and a stale
# `WAYLAND_DISPLAY` would send Chromium looking for a compositor that is not
# the one this script started.
#
# **`XDG_SESSION_TYPE` and `XDG_BACKEND` are part of that and were missed.**
# Chromium's ozone platform is chosen by auto-detection, and clearing the
# socket is not enough to change its mind: on a Wayland desktop those two are
# still exported, it selects the Wayland backend, finds no compositor and exits
# before it ever listens on the debugging port — `Failed to initialize Wayland
# platform`, then `The platform failed to initialize`, then a gate that reports
# no checks. CI runs X11-only and never saw it; the first Wayland session that
# ran the gate did, immediately.
unset WAYLAND_DISPLAY
unset XDG_SESSION_TYPE
unset XDG_BACKEND
unset DISPLAY
unset XAUTHORITY

if [ "$HEADLESS" = "0" ] && ! command -v Xvfb >/dev/null 2>&1; then
    echo "crcbl web e2e: Xvfb is not installed; falling back to --headless."
    echo "               On a machine with no GPU that combination cannot read the"
    echo "               canvas back, and the run will say so rather than pass."
    HEADLESS=1
fi

if [ "$HEADLESS" = "0" ]; then
    # Claim a display number nobody is using, the same way `run-x11-e2e.sh`
    # does: check for the lock *and* the socket, then let the readiness poll
    # below catch a race with whoever claimed it first.
    DISPLAY_NUM=""
    for candidate in $(seq 90 120); do
        if [ ! -e "/tmp/.X${candidate}-lock" ] && [ ! -e "/tmp/.X11-unix/X${candidate}" ]; then
            DISPLAY_NUM="$candidate"
            break
        fi
    done
    if [ -z "$DISPLAY_NUM" ]; then
        echo "crcbl web e2e: no free X display number in :90-:120" >&2
        exit 1
    fi

    echo "crcbl web e2e: starting Xvfb on :${DISPLAY_NUM} (${SCREEN})"
    # `-nolisten tcp` keeps the server on its Unix socket. RANDR is what
    # Chromium queries for the display's geometry and refresh rate; without it
    # the browser starts but `requestAnimationFrame` has no rate to lock to.
    Xvfb ":${DISPLAY_NUM}" \
        -screen 0 "$SCREEN" \
        -nolisten tcp \
        +extension RANDR \
        >"$XVFB_LOG" 2>&1 &
    XVFB_PID=$!

    # Poll for readiness against a deadline, with a liveness check on the
    # child. Never a fixed sleep: one long enough for the slowest runner wastes
    # time on every other one, and one short enough to be cheap is a flake.
    DEADLINE=$(( $(date +%s) + DISPLAY_TIMEOUT_S ))
    while [ ! -S "/tmp/.X11-unix/X${DISPLAY_NUM}" ]; do
        if ! kill -0 "$XVFB_PID" 2>/dev/null; then
            echo "crcbl web e2e: Xvfb exited before creating its socket" >&2
            tail -n 40 "$XVFB_LOG" >&2 || true
            exit 1
        fi
        if [ "$(date +%s)" -ge "$DEADLINE" ]; then
            echo "crcbl web e2e: no X socket for :${DISPLAY_NUM} after ${DISPLAY_TIMEOUT_S}s" >&2
            tail -n 40 "$XVFB_LOG" >&2 || true
            exit 1
        fi
        sleep 0.1
    done

    export DISPLAY=":${DISPLAY_NUM}"
    export CRCBL_WEB_E2E_HEADED=1
    echo "crcbl web e2e: display up at ${DISPLAY} (Xvfb pid ${XVFB_PID})"
else
    echo "crcbl web e2e: no display; the browser runs --headless=new"
fi

set +e
node "$REPO/web/tools/browser-e2e.mjs" --site "$SITE" --demo "demos/$DEMO/" "$@" 2>&1 | tee "$OUTPUT"
STATUS=${PIPESTATUS[0]}
set -e

# CI sets `CARGO_TERM_COLOR: always`, and a coloured pipeline has broken this
# repository's test-count guards before, so strip escapes before matching. This
# harness does not colour its own output, but a browser or a Node warning might.
# The NUL bytes a test can print are dropped in the same copy: GNU grep takes a
# file holding one for binary, and matches on the plain copy must not need `-a`
# because one was missed. `$'\033'` and not `\x1b`: `\x` is a GNU sed extension,
# and BSD sed reads that pattern as a literal `x1b[…` — it matches nothing and
# strips nothing, silently. `LC_ALL=C` keeps `tr` byte-wise on BSD and GNU, and
# `\000` is the octal form both accept.
# `web/run-probe-e2e.sh` carries the same line for the same reason.
LC_ALL=C tr -d '\000' <"$OUTPUT" |
    LC_ALL=C sed -E $'s/\033\\[[0-9;]*[a-zA-Z]//g' >"${OUTPUT}.plain"

# Exit 2 is the driver saying it could not run at all — no browser, no site, or
# an option it does not know. `web/run-jobs-e2e.sh` carries the same branch for
# the same reason, and here it has to come before the count guard below: a driver
# that refused its arguments printed no checks either, and "the gate is not
# gating" is the wrong thing to tell someone who mistyped a flag.
if [ "$STATUS" -eq 2 ]; then
    echo "crcbl web e2e: the driver could not run; its reason is above" >&2
    exit 2
fi

# The guard the other harnesses have, spelled the same way: a run that checked
# nothing must not be able to report success. The driver exits non-zero on its
# own in that case; this is the second lock, because the failure being guarded
# against is precisely "the thing that was supposed to notice did not".
RAN="$(grep -Eo '[0-9]+/[0-9]+ checks passed' "${OUTPUT}.plain" | tail -1 | grep -Eo '/[0-9]+' | tr -d '/' || true)"
if [ -z "$RAN" ] || [ "$RAN" -eq 0 ]; then
    echo "crcbl web e2e: the driver reported no checks — the gate is not gating" >&2
    exit 1
fi

# Which groups the driver was told to make, from the driver rather than from
# this script's own reading of `--groups`: the flag is forwarded with the rest,
# and the driver is the one list of what it means. Every named guard below
# belongs to one group and is asked only when that group was selected, so a CI
# job running half of a demo's groups is held to its half and no less. A run
# that never said is a driver that does not know the flag, and nothing below
# could tell what to insist on.
SELECTED="$(sed -n 's/^web e2e: groups selected: \([A-I ]*\)$/\1/p' "${OUTPUT}.plain" | head -1)"
if [ -z "$SELECTED" ]; then
    echo "crcbl web e2e: the driver never said which groups it was making" >&2
    exit 1
fi
selected() {
    case " $SELECTED " in
        *" $1 "*) return 0 ;;
        *) return 1 ;;
    esac
}

# The isolation assertion by name, not just by count — beside the count guard
# rather than after the verdict, because both are about the harness rather than
# about the engine, and a harness that stopped gating is worth saying whichever
# way the run went. Every other check here is about the engine and would still
# run, and still pass, on an origin with no COOP/COEP at all, so "some checks
# ran" is not evidence that this one did. Renaming the check in the driver is
# meant to fail here and be renamed here too.
ISOLATION="$(grep -F 'the document is cross-origin isolated' "${OUTPUT}.plain" || true)"
if [ -z "$ISOLATION" ]; then
    echo "crcbl web e2e: the driver never asked whether the origin is cross-origin isolated;" >&2
    echo "               the COOP/COEP headers in web/tools/serve.mjs are ungated" >&2
    exit 1
fi

# The same argument for touch, and by name for the same reason. Every check
# outside group F passes on a page whose canvas has no `touch-action` at all and
# whose shim drops every contact — a mouse is not a finger and nothing else here
# sends one. This one drag is the check every demo makes, so its absence means
# the touch group did not run rather than that this demo has no bindings.
if selected F; then
    TOUCH="$(grep -F 'the canvas keeps a drag the browser would otherwise take' "${OUTPUT}.plain" || true)"
    if [ -z "$TOUCH" ]; then
        echo "crcbl web e2e: the driver never dragged a finger across the canvas;" >&2
        echo "               'touch-action: none' in web/style.css is ungated" >&2
        exit 1
    fi
fi

# And the same argument for the sRGB encode, which is the one claim in the
# driver that a *silently absent* row would take away without failing anything.
# Every other check in the file passes on a canvas presenting a transfer function
# too dark — that is how the bug reached a visitor — so group G going missing
# leaves a green run and no encode gate anywhere on the demo path.
#
# The demo list is spelled out here as well as in the driver's `EXPECTATIONS`,
# and the duplication is the point: these three are the demos whose clear colour
# actually reaches the screen, so dropping `backdrop` from one of their rows has
# to fail somewhere rather than shrink the gate. Every other demo in
# `EXPECTATIONS` cannot make the claim at all, and the driver says why per row. Renaming the check in the driver
# is meant to fail here and be renamed here too.
if selected G; then
    case "$DEMO" in
        breakout | flappy | hud)
            ENCODE="$(grep -F 'clear reaches the canvas sRGB-encoded' "${OUTPUT}.plain" || true)"
            if [ -z "$ENCODE" ]; then
                echo "crcbl web e2e: the driver never compared $DEMO's clear colour against its sRGB encode;" >&2
                echo "               the canvas viewFormats in web/engine/gpu-replay.js are ungated on the demo path" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument for the viewer's drop target, which is the one thing on
# this page a visitor brings themselves. Every other check passes against a page
# that ignores a dropped file entirely — the demo document is compiled into the
# module and opens without anyone touching anything — so these four rows going
# missing leaves a green run and no gate at all on V-F5. `viewer` alone, because
# it is the only demo that takes a document.
#
# One name is matched rather than four, because they are one block in the driver
# and cannot go missing separately. Renaming it there is meant to fail here and
# be renamed here too.
if selected C; then
    case "$DEMO" in
        viewer)
            DROPPED="$(grep -F 'a dropped document replaces the one the page opened with' "${OUTPUT}.plain" || true)"
            if [ -z "$DROPPED" ]; then
                echo "crcbl web e2e: the driver never dropped a document onto the canvas;" >&2
                echo "               the drop target in web/demos/viewer/main.js is ungated" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument for the clip the viewer plays, which is the only gate
# anywhere on the browser path that `crcbl-anim` has a consumer at all. Every
# other check here passes against a page that converts no skin, samples no clip
# and composes no palette: the document still draws, the turntable still turns,
# and `crate::anim`'s own row going missing from the driver would leave a green
# run with nothing asking whether the animation in the file ever moved. `viewer`
# alone, because it is the only demo that opens a rigged document.
#
# The `moving` check next to it is *not* this claim and cannot stand in for it:
# it reads the turntable, which is the page's own camera and turns over a
# skeleton that was never posed. Renaming the check in the driver is meant to
# fail here and be renamed here too.
if selected C; then
    case "$DEMO" in
        viewer)
            PLAYED="$(grep -F 'the clip in the document plays under its own steam' "${OUTPUT}.plain" || true)"
            if [ -z "$PLAYED" ]; then
                echo "crcbl web e2e: the driver never asked whether the document's own clip is playing;" >&2
                echo "               the rig conversion and the clip player in apps/viewer/src/anim.rs are ungated" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument again for the *geometry* that clip deforms, which the
# check above cannot make. `pose` is a number `apps/viewer` computes on the CPU
# and prints, so a page that samples the clip and composes the palette and then
# hands the GPU nothing to skin with reports the identical sweep while drawing
# the document's bind pose for ever — and every other check in the driver passes
# against it, `played` above included. The deform check reads the canvas with the
# turntable dragged to a stop, so it is the only thing anywhere that asks whether
# the skinning dispatch reached a picture.
#
# It is also the check most worth deleting when it goes red on a slow machine,
# which is exactly why its name is matched here. `viewer` alone, because it is
# the only demo that opens a rigged document.
if selected C; then
    case "$DEMO" in
        viewer)
            DEFORMED="$(grep -F 'the document is deformed by its own clip, with the camera held still' "${OUTPUT}.plain" || true)"
            if [ -z "$DEFORMED" ]; then
                echo "crcbl web e2e: the driver never asked whether the skinned geometry moved;" >&2
                echo "               the skinning seam in apps/viewer/src/gpu.rs is ungated, and" >&2
                echo "               the clip check above passes over a bind pose" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument for the engine's debug console, which is the only thing
# on the browser path where a character a visitor pressed reaches a text field
# rather than a binding. Every other check in the driver passes against a web
# backend that emits no `ShellEvent::TextCommit` at all — that is what shipped
# until debug-console slice 7 (`docs/tooling.md`) — because every one of
# them reads a key *edge*, and the panel opened on the backtick even then.
# `quarry` alone, because it is the only demo whose heartbeat prints the debug
# view the console line sets.
#
# Two names are matched, and both are the halves worth deleting when a slow
# machine makes them flake:
#
#  - 'a command typed at the console changes the frame' is the claim itself.
#    Without it nothing anywhere asks whether a browser can drive the console,
#    and the echo check beside it passes for a console that takes text and runs
#    nothing.
#  - 'the page keeps the console key when a devtools modifier is held' is the
#    control for the swallow. Without it, 'the shim swallows the bare console
#    key' passes for a shim that swallows every backquote there is — which
#    takes the devtools shortcut away from every visitor and reads as green.
#
# Renaming either check in the driver is meant to fail here and be renamed here
# too.
if selected C; then
    case "$DEMO" in
        quarry)
            TYPED="$(grep -F 'a command typed at the console changes the frame the demo draws' "${OUTPUT}.plain" || true)"
            if [ -z "$TYPED" ]; then
                echo "crcbl web e2e: the driver never typed a command at $DEMO's console;" >&2
                echo "               ShellEvent::TextCommit in crates/crcbl-shell/src/web/shim.rs is" >&2
                echo "               ungated, and the console cannot be typed at in a browser" >&2
                exit 1
            fi
            SHORTCUT="$(grep -F 'the page keeps the console key when a devtools modifier is held' "${OUTPUT}.plain" || true)"
            if [ -z "$SHORTCUT" ]; then
                echo "crcbl web e2e: the driver never checked that Ctrl and the console key stay" >&2
                echo "               the browser's; 'the shim swallows the bare console key' has no" >&2
                echo "               control, and it passes for a shim that swallows every backquote" >&2
                exit 1
            fi
            PASTE="$(grep -F 'the console says so when a browser has no clipboard to paste from' "${OUTPUT}.plain" || true)"
            if [ -z "$PASTE" ]; then
                echo "crcbl web e2e: the driver never pressed the console's paste key; the one" >&2
                echo "               tier whose clipboard read is refused is the one tier nothing" >&2
                echo "               asks, and a silent paste there reads as an empty clipboard" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument once more for the console a **finger** reaches, which is
# a different path from every line above: those all press keys, and a phone has
# none. `crcbl::engine::ConsoleButton` and `crcbl_ui::console::TouchKeyboard`
# are what a visitor on glass has instead, and quarry's block would go on
# passing with both of them deleted. `breakout` alone, because every demo's
# console is the same engine code and group F drives that one first.
#
# Two names, and they are a claim and its control:
#
#  - 'a finger opens the console and types a whole line at it' is the claim.
#    Without it nothing asks whether a phone can reach the console at all.
#  - 'the line a finger typed is run by the keyboard's own return key' is what
#    stops the first passing for a console that echoes the field and runs
#    nothing: the echo is printed before anything is executed.
#
# Renaming either check in the driver is meant to fail here and be renamed here
# too.
if selected F; then
    case "$DEMO" in
        breakout)
            TOUCH_TYPED="$(grep -F 'a finger opens the console and types a whole line at it' "${OUTPUT}.plain" || true)"
            if [ -z "$TOUCH_TYPED" ]; then
                echo "crcbl web e2e: the driver never opened $DEMO's console with a finger;" >&2
                echo "               ConsoleButton and TouchKeyboard are ungated, and a phone" >&2
                echo "               cannot reach the console at all" >&2
                exit 1
            fi
            TOUCH_RAN="$(grep -F "the line a finger typed is run by the keyboard's own return key" "${OUTPUT}.plain" || true)"
            if [ -z "$TOUCH_RAN" ]; then
                echo "crcbl web e2e: the driver never checked that a tapped line runs; the echo" >&2
                echo "               check beside it passes for a keyboard that fills the field" >&2
                echo "               and a return key that submits nothing" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument for the character controller, which is the one thing on
# puppet's page that a visitor's own keys reach. Every other check in the driver
# passes against a page whose input path is severed: that demo walks a circuit
# of its own until somebody takes the controls, so `moving` goes on reporting a
# character that advances and a canvas that changes while nothing a player did
# ever reached `move_and_slide`. `puppet` alone, because it is the only demo
# whose subject is a controller.
#
# Two names are matched rather than four, because the four are one block in the
# driver and the block's two *controls* — "it stops when the key is released"
# and "it is refused by the step above the offset" — are the halves worth
# deleting when a slow machine makes them flake. Each of the two positives is
# useless without its control, so a run that reported only the positives is a
# run this has to fail. Renaming either check in the driver is meant to fail
# here and be renamed here too.
if selected C; then
    case "$DEMO" in
        puppet)
            WALKED="$(grep -F 'and stops where it is when the key is released' "${OUTPUT}.plain" || true)"
            if [ -z "$WALKED" ]; then
                echo "crcbl web e2e: the driver never let go of $DEMO's walk key;" >&2
                echo "               'the character advances' has no control, and it passes" >&2
                echo "               for a demo that drifts on its own" >&2
                exit 1
            fi
            REFUSED="$(grep -F 'and is refused by the step above that offset' "${OUTPUT}.plain" || true)"
            if [ -z "$REFUSED" ]; then
                echo "crcbl web e2e: the driver never asked whether $DEMO refused the step it" >&2
                echo "               cannot climb; 'the controller climbs the step' has no" >&2
                echo "               control, and it passes for a controller that climbs" >&2
                echo "               anything at all" >&2
                exit 1
            fi
            # And the same argument a third time for the locomotion blend, which is
            # milestone 2's half of this demo. Every check above passes against a
            # page drawing a rigid capsule: they are about where the character is,
            # and none of them can see what it is posed as. The two matched here are
            # again the *controls*, and both would be the ones to delete when a slow
            # machine made them flake:
            #
            #  - 'sweeps back to the idle end' is what says the weight came down
            #    with the measured speed, and it carries the anti-snap claim through
            #    the demo's between-the-stops frame counter. Without it, 'follows the
            #    measured speed to the walk end' passes for a demo pinned at the walk
            #    for ever — which is what this one looks like while it paces its
            #    circuit.
            #  - 'settles into its idle stance' is what says the pose is being
            #    composed rather than merely varying. Without it, 'the character is
            #    posed by its own clip' passes for a rig that jitters.
            SWEPT="$(grep -F 'and sweeps back to the idle end rather than snapping to it' "${OUTPUT}.plain" || true)"
            if [ -z "$SWEPT" ]; then
                echo "crcbl web e2e: the driver never watched $DEMO's blend weight come back to" >&2
                echo "               idle; 'the blend weight follows the measured speed' has no" >&2
                echo "               control, and it passes for a demo pinned at the walk" >&2
                exit 1
            fi
            SETTLED="$(grep -F 'and settles into its idle stance when it stands' "${OUTPUT}.plain" || true)"
            if [ -z "$SETTLED" ]; then
                echo "crcbl web e2e: the driver never asked whether $DEMO's pose settles;" >&2
                echo "               'the character is posed by its own clip' has no control," >&2
                echo "               and it passes for a rig that jitters" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument for the other end of that controller, which is breach's
# whole subject. Every other check in the driver passes against a page whose
# input path is severed: that demo runs a target across its far lane on a timer,
# so `moving` goes on reporting a range that advances and a canvas that changes
# while nothing a player did ever reached `move_and_slide` or `cast_ray`.
# `breach` alone, because it is the only demo shot from inside the shooter's
# head.
#
# Seven names are matched for the range block. Each is either a *control* — the
# half worth deleting when a slow machine makes it flake — or the one check
# without which the rest of a pair is asked of the wrong page:
#
#  - 'and stops where they are when the key is released' is what says the walk
#    key is what moved the player. Without it, "the player advances" passes for
#    a demo that drifts.
#  - 'and a shot aimed away from every plate does not score' is what says the
#    pistol resolves a ray rather than counting trigger pulls. Without it, "a
#    shot scores a hit" passes for a build that scored on everything.
#  - 'a look key turns the view' carries its own control inside it — the view
#    has to have been standing still before the key went down — and without the
#    whole check nothing on this page asks whether the view can be aimed from a
#    keyboard at all.
#
# And three for the mouse, which is the other half of the same demo's input and
# the half nothing gated at all until `web/engine/shell.js` learned to take the
# pointer lock:
#
#  - 'a mouse click takes the browser pointer lock' is the one the other two
#    stand on. `Breach::pointer_event` acts only on a frame with no absolute
#    position, which is what a captured pointer produces — so on a page whose
#    lock was never granted the demo is *supposed* to ignore the mouse, and both
#    mouse checks below would pass by agreeing with the wrong reason. Without
#    this line nothing says the lock was ever held.
#  - 'mouse movement with a visible cursor turns nothing' is the look's control.
#    Without it, "the mouse turns the view" passes for a build that turns on
#    every mouse movement, cursor or no cursor — which is the defect the
#    `at.is_none()` gate exists to prevent, and it is invisible from a locked
#    page.
#  - 'and the click that took it was not a shot' is the trigger's control, and
#    it is the click a player really makes: the one that grabs the pointer.
#    Without it, "a click pulls the trigger" passes for a build that fires on
#    the button press that was reaching for the lock.
#
# And one for the rig, which is the only state this demo has — beside the pause
# it is drawn over — where the game hands the pointer *back* while it is still
# playing:
#
#  - 'opening the loadout gives the pointer lock back and the demo plays on' is
#    the only place anything asks a browser to act on a `PointerMode::Free` this
#    game asked for. `apps/breach/src/panel.rs` and its drag are otherwise
#    covered by `cargo test` alone, where a pointer mode is a value the game
#    returns and no lock is ever taken; and the "plays on" half is what tells
#    the panel's own release from the browser taking the lock away, which
#    arrives as a focus loss and pauses.
#
# Renaming any of them in the driver is meant to fail here and be renamed here
# too.
if selected C; then
    case "$DEMO" in
        breach)
            STOPPED="$(grep -F 'and stops where they are when the key is released' "${OUTPUT}.plain" || true)"
            if [ -z "$STOPPED" ]; then
                echo "crcbl web e2e: the driver never let go of $DEMO's walk key;" >&2
                echo "               'the player advances' has no control, and it passes" >&2
                echo "               for a demo that drifts on its own" >&2
                exit 1
            fi
            MISSED="$(grep -F 'and a shot aimed away from every plate does not score' "${OUTPUT}.plain" || true)"
            if [ -z "$MISSED" ]; then
                echo "crcbl web e2e: the driver never fired $DEMO's pistol at anything but a" >&2
                echo "               target; 'a shot at a plate scores a hit' has no control," >&2
                echo "               and it passes for a build that scores on every trigger" >&2
                echo "               pull" >&2
                exit 1
            fi
            LOOKED="$(grep -F 'a look key turns the view' "${OUTPUT}.plain" || true)"
            if [ -z "$LOOKED" ]; then
                echo "crcbl web e2e: the driver never asked whether $DEMO's view can be" >&2
                echo "               turned from the keyboard; nothing else on that page" >&2
                echo "               reads the angle the shot is aimed along" >&2
                exit 1
            fi
            CAPTURED="$(grep -F 'a mouse click takes the browser pointer lock' "${OUTPUT}.plain" || true)"
            if [ -z "$CAPTURED" ]; then
                echo "crcbl web e2e: the driver never checked that $DEMO's page holds the" >&2
                echo "               pointer lock; with a visible cursor the demo is meant" >&2
                echo "               to ignore the mouse, so both mouse checks below pass" >&2
                echo "               for the wrong reason on a page that never took it" >&2
                exit 1
            fi
            FREE_LOOK="$(grep -F 'mouse movement with a visible cursor turns nothing' "${OUTPUT}.plain" || true)"
            if [ -z "$FREE_LOOK" ]; then
                echo "crcbl web e2e: the driver never moved $DEMO's mouse with the cursor" >&2
                echo "               visible; 'the mouse turns the view' has no control, and" >&2
                echo "               it passes for a build that turns on every movement" >&2
                echo "               whether the pointer is captured or not" >&2
                exit 1
            fi
            FREE_CLICK="$(grep -F 'and the click that took it was not a shot' "${OUTPUT}.plain" || true)"
            if [ -z "$FREE_CLICK" ]; then
                echo "crcbl web e2e: the driver never asked what $DEMO did with the click" >&2
                echo "               that grabbed the pointer; 'a click pulls the trigger'" >&2
                echo "               has no control, and it passes for a build that fires on" >&2
                echo "               the press that was reaching for the lock" >&2
                exit 1
            fi
            RIG="$(grep -F 'opening the loadout gives the pointer lock back and the demo plays on' "${OUTPUT}.plain" || true)"
            if [ -z "$RIG" ]; then
                echo "crcbl web e2e: the driver never opened $DEMO's loadout; nothing asks a" >&2
                echo "               browser to act on the PointerMode::Free that panel wants," >&2
                echo "               so apps/breach/src/panel.rs is gated by cargo test alone" >&2
                echo "               — where no lock is ever taken and none can be given back" >&2
                exit 1
            fi
            # And the same argument once more for the *other map*, which is
            # milestone 0's other half. Everything above is the firing range; the
            # practice map is reached only by this driver navigating to
            # `?map=practice`, and if that block goes missing the whole of
            # `apps/breach/src/bots.rs` and `apps/breach/src/map/practice.rs` is
            # ungated in a browser while every check above stays green — because
            # every check above is about a different room.
            #
            # Four names are matched rather than seven. The first says the query
            # string reached the game at all, without which the other six are being
            # asked of the firing range and pass or fail for reasons that have
            # nothing to do with bots. The other three are the block's *controls* —
            # the halves worth deleting when a slow machine makes them flake, and
            # each is what stops a positive passing for the wrong reason:
            #
            #  - 'and it is a bot that moved, not the player and not the other map'
            #    is what says the moving reading belongs to a patrol. Without it,
            #    'a bot walks its patrol' passes for the range's travelling plate.
            #  - 'and a bot behind cover does not, though it is near enough to' is
            #    what says the sighting is a ray. Without it, 'a bot notices the
            #    player' passes for a build that noticed everything in range.
            #  - 'and a round with cover in the way never arrives' is what says the
            #    cover stops a shot. Without it, 'a bot's round reaches the player'
            #    passes for bots that hit whatever they fire at.
            #
            # Renaming any of them in the driver is meant to fail here and be
            # renamed here too.
            OPENED="$(grep -F "the practice map opens from the page's own query string" "${OUTPUT}.plain" || true)"
            if [ -z "$OPENED" ]; then
                echo "crcbl web e2e: the driver never opened $DEMO's second map;" >&2
                echo "               milestone 0's bot practice map is not reached by any" >&2
                echo "               browser gate, and every check above is about the" >&2
                echo "               firing range instead" >&2
                exit 1
            fi
            PATROLLED="$(grep -F 'and it is a bot that moved, not the player and not the other map' "${OUTPUT}.plain" || true)"
            if [ -z "$PATROLLED" ]; then
                echo "crcbl web e2e: the driver never asked whose position moved on" >&2
                echo "               $DEMO's practice map; 'a bot walks its patrol' has no" >&2
                echo "               control, and it passes for the other map's travelling" >&2
                echo "               plate" >&2
                exit 1
            fi
            COVERED="$(grep -F 'and a bot behind cover does not, though it is near enough to' "${OUTPUT}.plain" || true)"
            if [ -z "$COVERED" ]; then
                echo "crcbl web e2e: the driver never asked whether cover stops $DEMO's" >&2
                echo "               bots seeing; 'a bot notices the player' has no control," >&2
                echo "               and it passes for a build that noticed everything" >&2
                echo "               inside its range without casting a ray at all" >&2
                exit 1
            fi
            STOPPED_ROUND="$(grep -F 'and a round with cover in the way never arrives' "${OUTPUT}.plain" || true)"
            if [ -z "$STOPPED_ROUND" ]; then
                echo "crcbl web e2e: the driver never asked whether cover stops a round on" >&2
                echo "               $DEMO's practice map; 'a bot's round reaches the" >&2
                echo "               player' has no control, and it passes for bots that hit" >&2
                echo "               whatever they fire at" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument once more for the zone, which is shard's whole subject.
# Every other check in that driver reads a number the demo printed about itself,
# and a build that logged `lighting: Rasterised` while drawing a flat-lit room
# would pass all of them — the flame reading is computed on the simulation clock
# and has never been near a pixel. `shard` alone, because it is the only demo
# whose claim is that the lighting is being *computed*.
#
# Three names are matched, and they are the block's *controls* — the halves
# worth deleting when a slow machine makes them flake. Each is what stops a
# positive passing for the wrong reason:
#
#  - 'and stops where they are when it is released' is what says the walk key is
#    what moved the character. Without it, "the character walks" passes for a
#    demo that drifts.
#  - 'and dousing them leaves a still frame that is darker but not blank' is the
#    whole lighting claim's control: it asserts the canvas stops changing when
#    the torches go out, while the heartbeat keeps arriving and the frame stays
#    a picture. Without it, "the picture keeps changing" passes for a page
#    drawing noise, and nothing on this site asks whether a light does anything.
#  - 'and lighting them again brings the flicker back' is what says the
#    stillness was a light going out. Without it, the check above passes for a
#    page that died with its heartbeat still ticking.
#
# Renaming any of them in the driver is meant to fail here and be renamed here
# too.
case "$DEMO" in
    shard)
        if selected C; then
            STOPPED_WALK="$(grep -F 'and stops where they are when it is released' "${OUTPUT}.plain" || true)"
            if [ -z "$STOPPED_WALK" ]; then
                echo "crcbl web e2e: the driver never let go of $DEMO's walk key;" >&2
                echo "               'the character walks the zone' has no control, and it" >&2
                echo "               passes for a demo that drifts on its own" >&2
                exit 1
            fi
            DOUSED="$(grep -F 'and dousing them leaves a still frame that is darker but not blank' "${OUTPUT}.plain" || true)"
            if [ -z "$DOUSED" ]; then
                echo "crcbl web e2e: the driver never put $DEMO's torches out; 'the picture" >&2
                echo "               keeps changing' has no control, and it passes for a page" >&2
                echo "               drawing noise — nothing else on this site asks whether" >&2
                echo "               the lighting is computed rather than declared" >&2
                exit 1
            fi
            RELIT="$(grep -F 'and lighting them again brings the flicker back' "${OUTPUT}.plain" || true)"
            if [ -z "$RELIT" ]; then
                echo "crcbl web e2e: the driver never lit $DEMO's torches again; 'the frame" >&2
                echo "               holds still when they are out' passes for a page that" >&2
                echo "               died with its heartbeat still ticking" >&2
                exit 1
            fi
            # And once more for the fight, which is slice 2 and the second of that
            # plan's six verbs. Everything above is a character walking a room and a
            # light going out, and all of it passes on a zone with nothing alive in
            # it.
            #
            # Three names, one per pair, and each carries its own control in the
            # verdict it prints:
            #
            #  - 'a blow swung with nothing in reach fells nothing' is the control
            #    for the kill below. Without it, 'a blow fells a foe' passes for a
            #    build that counted key presses instead of resolving a cleave
            #    against `PhysicsWorld::cast_ray`.
            #  - 'a foe engages the character once they come at it' requires every
            #    heartbeat before the walk key to have reported nothing engaged.
            #    Without that half, the check passes for a zone that opens with its
            #    foes already coming.
            #  - "and a foe's ability costs them health" requires the character to
            #    have taken nothing on all of those beats. Without that half, "the
            #    damage counter went up" passes for a number that only ever counts
            #    up.
            #
            # Renaming any of them in the driver is meant to fail here and be
            # renamed here too.
            MISSED_BLOW="$(grep -F 'a blow swung with nothing in reach fells nothing' "${OUTPUT}.plain" || true)"
            if [ -z "$MISSED_BLOW" ]; then
                echo "crcbl web e2e: the driver never swung $DEMO's blow at nothing;" >&2
                echo "               'a blow fells a foe' has no control, and it passes for" >&2
                echo "               a build that counts key presses rather than resolving" >&2
                echo "               the cleave against the world" >&2
                exit 1
            fi
            ENGAGED="$(grep -F 'a foe engages the character once they come at it' "${OUTPUT}.plain" || true)"
            if [ -z "$ENGAGED" ]; then
                echo "crcbl web e2e: the driver never walked $DEMO's character at a foe;" >&2
                echo "               nothing on that page asks whether a sighting happens at" >&2
                echo "               all, and the whole of apps/shard/src/foe.rs is ungated" >&2
                echo "               in a browser" >&2
                exit 1
            fi
            HURT="$(grep -F "and a foe's ability costs them health" "${OUTPUT}.plain" || true)"
            if [ -z "$HURT" ]; then
                echo "crcbl web e2e: the driver never asked whether $DEMO's character can" >&2
                echo "               be hurt; a zone whose foes cannot touch you is scenery," >&2
                echo "               and every other fight check would still be green" >&2
                exit 1
            fi
            # And once more for loot and level, which are the two of that plan's six
            # verbs the block above leaves lying on the floor. Everything up to here
            # is a foe going down, and all of it passes on a build where a corpse
            # leaves nothing and a character learns nothing —
            # `docs/plan/sample/shard.md`'s milestone 1 asks for a session that
            # plays all six through, and these two are what that criterion was
            # waiting on.
            #
            # Two names, one per verb, and each is the whole of its claim:
            #
            #  - 'the pickup key takes the stack it left' is the only thing anywhere
            #    that presses `F` in a browser. Without it the loot loop — the drop,
            #    the reach, the grid — is ungated on the page, and the driver's own
            #    fight checks are green either way.
            #  - 'the kill and the find together turn the level over' is the only
            #    thing that reads the level pair off the heartbeat. Without it, a
            #    build whose level ran ahead of its own experience, or never moved
            #    at all, passes every other check here.
            #
            # Renaming either of them in the driver is meant to fail here and be
            # renamed here too.
            TOOK="$(grep -F 'the pickup key takes the stack it left' "${OUTPUT}.plain" || true)"
            if [ -z "$TOOK" ]; then
                echo "crcbl web e2e: the driver never pressed $DEMO's pickup key; the loot" >&2
                echo "               verb is ungated in a browser, and a build whose felled" >&2
                echo "               foes left nothing would be green" >&2
                exit 1
            fi
            LEVELLED="$(grep -F 'the kill and the find together turn the level over' "${OUTPUT}.plain" || true)"
            if [ -z "$LEVELLED" ]; then
                echo "crcbl web e2e: the driver never read $DEMO's level off the heartbeat;" >&2
                echo "               the level verb is ungated in a browser, and a character" >&2
                echo "               who learns nothing from a kill would be green" >&2
                exit 1
            fi
            # And once more for the save, which is slice 3 and the last two of that
            # plan's six verbs. Everything above happens inside one session, and all
            # of it passes on a page that keeps nothing: a document that is never
            # reloaded never has to answer for what it wrote.
            #
            # Three names, and the two below the first are each other's control:
            #
            #  - "a reloaded page resumes the character the last one saved" is the
            #    claim. On its own it passes for a build that saves nothing and
            #    always starts in the same place.
            #  - "and the same page with the store cleared comes up fresh" is what
            #    rules that out: the same page, the same reload, an emptied store,
            #    and a character back on the spawn with the zone intact.
            #  - "the character is on the browser's own file system, not in the
            #    page" is what says the bytes left wasm at all. Without it both
            #    checks above would pass for a page that held the save in memory
            #    for the life of the document — which is exactly what a reload is
            #    supposed to destroy, and which nothing else here would notice.
            #
            # Renaming any of them in the driver is meant to fail here and be
            # renamed here too.
            ON_DISK="$(grep -F "the character is on the browser's own file system" "${OUTPUT}.plain" || true)"
            if [ -z "$ON_DISK" ]; then
                echo "crcbl web e2e: the driver never looked in $DEMO's OPFS directory;" >&2
                echo "               'a reloaded page resumes' passes for a save held in" >&2
                echo "               memory for the life of the document, and nothing else" >&2
                echo "               on this site reads a byte back off browser storage" >&2
                exit 1
            fi
            RESUMED="$(grep -F 'a reloaded page resumes the character the last one saved' "${OUTPUT}.plain" || true)"
            if [ -z "$RESUMED" ]; then
                echo "crcbl web e2e: the driver never reloaded $DEMO's page; the save half" >&2
                echo "               of milestone 1 is ungated in a browser, and a build" >&2
                echo "               that wrote a file nobody reads would be green" >&2
                exit 1
            fi
            FRESH="$(grep -F 'and the same page with the store cleared comes up fresh' "${OUTPUT}.plain" || true)"
            if [ -z "$FRESH" ]; then
                echo "crcbl web e2e: the driver never cleared $DEMO's store; 'a reloaded" >&2
                echo "               page resumes the character' has no control, and it" >&2
                echo "               passes for a demo that always opens in the same place" >&2
                exit 1
            fi
        fi
        if selected I; then
            # And once more for the measurement, which is not a verb at all.
            # `docs/plan/sample/shard.md`'s milestone 1 asks for the peak wasm
            # memory figure as an exit criterion, and a figure is only taken for as
            # long as something keeps taking it: the number in that doc came off a
            # run, and the day the page stops printing `[MEM]` lines the doc goes on
            # stating it while nothing measures it any more.
            #
            # One name, and it is the whole of that half of the criterion — every
            # other check on this page is green whether or not the heap was read.
            # The check is the only thing that reads `web/demos/shard/main.js`'s
            # readings back, so a build whose page printed none would leave a
            # recorded figure with nothing behind it.
            #
            # Renaming it in the driver is meant to fail here and be renamed here
            # too.
            HEAP="$(grep -F 'the page reports the peak wasm heap it grew to' "${OUTPUT}.plain" || true)"
            if [ -z "$HEAP" ]; then
                echo "crcbl web e2e: the driver never read $DEMO's peak wasm heap; the" >&2
                echo "               address-space figure milestone 1 records is not being" >&2
                echo "               taken by anything, and the number in the plan is a" >&2
                echo "               claim about a run nobody repeats" >&2
                exit 1
            fi
        fi
        ;;
esac

# And the same argument once more for the budget, which is sparks' whole
# subject. Every other check in the driver passes against a page whose particles
# never retire and whose pool budget is not enforced: `moving` reads a count,
# and a count that only ever climbs still changes. `sparks` alone, because it is
# the only demo whose claim is a cap.
#
# Two names are matched rather than four, and they are the block's two
# *controls* — the halves worth deleting when a slow machine makes them flake.
# Each of the two positives is useless without its control:
#
#  - 'falls back to nothing' is what says particles retire and an emitter can be
#    stopped. Without it, "the count climbed while the emitter ran" passes for a
#    simulation that has never retired anything.
#  - 'being refused rather than merely idle' is what says a clamp is holding the
#    greedy effect. Without it, "it holds at its pool share" passes for an
#    emitter that happens to ask for exactly its share.
#
# Renaming either check in the driver is meant to fail here and be renamed here
# too.
if selected C; then
    case "$DEMO" in
        sparks)
            DRAINED="$(grep -F 'and falls back to nothing once its emitter stops' "${OUTPUT}.plain" || true)"
            if [ -z "$DRAINED" ]; then
                echo "crcbl web e2e: the driver never watched $DEMO's emitter drain;" >&2
                echo "               'the count climbs while it runs' has no control, and it" >&2
                echo "               passes for a demo that never retires a particle" >&2
                exit 1
            fi
            CLAMPED="$(grep -F 'and its emitter is being refused rather than merely idle' "${OUTPUT}.plain" || true)"
            if [ -z "$CLAMPED" ]; then
                echo "crcbl web e2e: the driver never asked whether $DEMO's greedy effect is" >&2
                echo "               being refused; 'it holds at its pool share' has no control," >&2
                echo "               and it passes for an emitter asking for exactly its share" >&2
                exit 1
            fi
            ;;
    esac
fi

# And once more for the hash, which is tumble's cross-target claim. Every other
# check in the driver passes against a page whose wasm build reaches different
# bits than the native one, so the determinism block must have run: a renamed
# check or a heartbeat that lost its fields would otherwise skip it silently.
if selected C; then
    case "$DEMO" in
        tumble)
            PINNED="$(grep -F "the wasm build's state hash at the check tick is the one the native test pins" "${OUTPUT}.plain" || true)"
            if [ -z "$PINNED" ]; then
                echo "crcbl web e2e: the driver never compared $DEMO's hash with the pinned" >&2
                echo "               one; the native-against-wasm determinism claim went unchecked" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument for the one demo on this site that is a client and a
# server at once. towers seals `PlaceTower` and `StartWave` into bytes and hands
# them to a server over `crcbl-net`'s loopback; every other check in the driver
# passes against a page whose commands never left the client, because a tower
# that a client placed itself draws exactly like one a server built. `towers`
# alone, because it is the only sample with a server to disagree with.
#
# Two names are matched rather than five, because the five are one block in the
# driver and the two named here are its *controls* — the halves worth deleting
# when a slow machine makes them flake:
#
#  - 'a second build on the same plot is refused' is what says the server is
#    deciding. Without it, "a tower goes up" passes for a client that places
#    towers itself and never asks anybody.
#  - 'sooner than the table had it due' is what says the wave key did anything.
#    Waves arrive on their own, so without the due tick the check beside it
#    passes with the keyboard unplugged.
#
# Renaming either check in the driver is meant to fail here and be renamed here
# too.
if selected C; then
    case "$DEMO" in
        towers)
            REFUSED="$(grep -F 'and a second build on the same plot is refused rather than served' "${OUTPUT}.plain" || true)"
            if [ -z "$REFUSED" ]; then
                echo "crcbl web e2e: the driver never asked whether $DEMO's server refuses a" >&2
                echo "               plot it has already built on; 'a tower goes up' has no" >&2
                echo "               control, and it passes for a client that never asked" >&2
                exit 1
            fi
            SOONER="$(grep -F 'the wave key sends the next wave sooner than the table had it due' "${OUTPUT}.plain" || true)"
            if [ -z "$SOONER" ]; then
                echo "crcbl web e2e: the driver never measured $DEMO's wave against the tick it" >&2
                echo "               was due on; waves arrive on their own, so a wave starting" >&2
                echo "               says nothing about the key that was pressed" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the same argument for the `autoexec.cfg` the driver seeds into quarry's
# OPFS, which is the only thing anywhere that asks whether a console variable can
# be set *before the first frame* in a browser. `Loop::new` runs that file after
# the console is gathered and before any frame is drawn, and the whole reason it
# exists is a run that is over before anybody could type — so a demo that never
# ran it draws exactly the same picture, ticks at exactly the same rate, and
# passes every other check on this page.
#
# The check is unusually easy to lose, because the store discards a record that
# does not verify **without a word**: a wrong frame, a name missing its `~0`
# generation suffix, or a write that lands after the shim has restored all leave
# a page that boots perfectly and simply has no autoexec. That is why the block
# in the driver asserts the seeded value against a control boot rather than
# asserting that nothing went wrong, and why its name is matched here.
#
# One name is matched rather than four, because they are one block in the driver
# and cannot go missing separately. Renaming it there is meant to fail here and
# be renamed here too. `quarry` alone, because it is the demo the driver seeds.
if selected C; then
    case "$DEMO" in
        quarry)
            SEEDED="$(grep -F 'a variable the seeded autoexec set is in force before the first frame' "${OUTPUT}.plain" || true)"
            if [ -z "$SEEDED" ]; then
                echo "crcbl web e2e: the driver never seeded an autoexec into the page's store;" >&2
                echo "               the start-up config file in crates/crcbl/src/console_config.rs is ungated in a browser" >&2
                exit 1
            fi
            ;;
    esac
fi

# And the strongest form of the same argument, for group H. Three of the driver's
# checks assert that *nothing* was reported — no uncaught exception, no missing
# asset, no WebGPU device error — and every one of them passes just as happily
# against a listener that was never attached. Group H breaks each channel on
# purpose and asserts the break was seen, so its absence is not a smaller gate:
# it is three checks going back to proving nothing while still printing `ok`.
# Every demo runs it, so unlike group G above there is no per-demo case here.
#
# One name is matched rather than three, because they are one block in the driver
# and cannot go missing separately. Renaming it there is meant to fail here and
# be renamed here too.
if selected H; then
    CHANNELS="$(grep -F 'a deliberate uncaught exception reaches the page-error channel' "${OUTPUT}.plain" || true)"
    if [ -z "$CHANNELS" ]; then
        echo "crcbl web e2e: the driver never provoked its own reporting channels;" >&2
        echo "               the three silences it asserts are unproven, and a closed channel reports silence too" >&2
        exit 1
    fi
fi

# And for group I, which is the only gate anywhere on what `crcbl-webgpu` never
# let go of. `crcbl-vk` warns at device teardown for every object a caller never
# destroyed and its e2e runners fail on that line; `crcbl-dx12` and `crcbl-mtl`
# carry the same warning. The browser side has no device teardown to hang one
# on, so this driver reads the replayer's handle tables after stopping the demo
# instead — and a group that went missing would take the whole claim with it
# while every other check here went on passing, because nothing else in the
# repository looks at those tables at all. Every demo runs it. Renaming the
# check in the driver is meant to fail here and be renamed here too.
if selected I; then
    RELEASED="$(grep -F 'the demo destroyed every GPU object it created' "${OUTPUT}.plain" || true)"
    if [ -z "$RELEASED" ]; then
        echo "crcbl web e2e: the driver never asked what the replayer was still holding after shutdown;" >&2
        echo "               the handle tables in web/engine/gpu-replay.js are ungated" >&2
        exit 1
    fi
fi

# And the named guard for the half of group I that is about the *engine*
# reporting for itself rather than about this harness reading its tables. The
# grep below is the gate proper; this is what makes the grep worth having.
#
# A clean run writes no teardown line, and so does a run whose reporter never
# fired at all — a `WebGpuDevice::drop` that did not park the channel, a shim
# that stopped pumping, a last frame that threw. The driver's check reads
# `Replayer#teardownReport`, which is `null` in the second case and an empty
# list in the first, so it is the one thing that can tell them apart. Without it
# the grep below is a green light wired to nothing. Renaming the check in the
# driver is meant to fail here and be renamed here too.
if selected I; then
    REPORTED="$(grep -F 'the engine reported for itself that its command stream ended' "${OUTPUT}.plain" || true)"
    if [ -z "$REPORTED" ]; then
        echo "crcbl web e2e: the driver never asked whether the command stream reported its own end;" >&2
        echo "               the teardown warning in web/engine/gpu-replay.js is ungated, and the" >&2
        echo "               leak grep below cannot tell a clean run from a reporter that never ran" >&2
        exit 1
    fi
fi

# **The teardown leak report, read rather than left in the log**, matching the
# same literal as `crcbl_nextest_teardown_leaks` in `tools/nextest-summary.sh`,
# which most native suites call. `crcbl-vk`, `crcbl-dx12` and `crcbl-mtl` each
# warn from their device's destructor for every object a caller never
# destroyed; `crcbl-webgpu` has no device teardown on the Rust side, so
# `Replayer#replay` warns from the browser when the command stream ends — and a
# warning fails nothing, which is how the four leaks the vk line found the
# afternoon it landed were found by a person reading a job log.
#
# The lines come from the page's own console, which `web/tools/browser-e2e.mjs`
# records and echoes onto its output above the page log it writes; they are not
# this script's reading of anything.
#
# The expectation is zero lines, not a judgement call: a demo that stops through
# its own button has torn down everything it built, so a line here names an
# object the engine or the game stopped destroying.
LEAK_STATUS=0
LEAKS="$(grep -F 'object(s) still alive at device teardown' "${OUTPUT}.plain")" || LEAK_STATUS=$?
if [ "$LEAK_STATUS" -gt 1 ]; then
    echo "crcbl web e2e: could not read ${OUTPUT}.plain for teardown leaks (grep exit ${LEAK_STATUS})" >&2
    exit 1
fi
if [ "$LEAK_STATUS" -eq 0 ]; then
    echo "crcbl web e2e: the command stream ended with objects still alive:" >&2
    while IFS= read -r line; do
        echo "                $line" >&2
    done <<<"$LEAKS"
    echo "              The engine's own teardown reporter wrote that, from" >&2
    echo "              web/engine/gpu-replay.js. The kinds above are property" >&2
    echo "              names on the replayer, so crcbl.gpu.replayer.<kind> in a" >&2
    echo "              console is the next step. Destroy them where they were" >&2
    echo "              created rather than leaving the line in the log for" >&2
    echo "              somebody to notice." >&2
    exit 1
fi

if [ "$STATUS" -ne 0 ]; then
    echo "crcbl web e2e: $RAN checks ran and at least one failed" >&2
    echo "crcbl web e2e: the canvas and the page log are in target/web-e2e/" >&2
    exit "$STATUS"
fi

# ---------------------------------------------------------------------------
# The second configuration: the origin GitHub Pages actually serves
# ---------------------------------------------------------------------------
#
# Everything above this line ran against the COOP/COEP pair `web/tools/serve.mjs`
# sends by default, which is the origin `web/build.sh --serve` gives a developer
# and the origin no visitor ever gets: GitHub Pages sends neither header, so
# crcbl.kryptic.sh is a document where `SharedArrayBuffer` does not exist.
# `web/run-jobs-e2e.sh` drives its own page both ways for that reason. Nothing
# drove a *demo* the second way, so "the site boots, opens a device and draws"
# was a claim about an origin nobody loads.
#
# **The claim here is narrower than the jobs gate's, and worth being clear
# which.** Every artifact the demo site publishes is a plain build with no
# atomics and no imports, so no demo reaches `crcbl_jobs`'s worker backend on
# either origin and asserting the backend here would pass identically with the
# headers on. What only this run can see is everything above the wasm — the
# page, the shim, the device it opens and the pixels it draws — under the
# headers the published site has. A boot that reached for `SharedArrayBuffer`
# is the shape of failure it catches: that global is present on every other
# origin this repository serves and absent on this one.
#
# ONE DEMO, NOT THE WHOLE LIST. CI runs this script once per demo, so a second
# run for every one of them would double the matrix to make a single claim about
# the origin. `hud` makes that claim for the least work: `apps/hud` is a scripted
# page rather than a game, so its `EXPECTATIONS` row has no start key and it has
# no block of its own among the per-demo guards above — the shortest list of
# checks the driver runs — while still being a demo whose clear colour reaches
# the canvas, so the run reads pixels back rather than a status line. Moving the
# second run to another demo is moving this `case`, and nothing else.
#
# `--out` is its own directory: the driver names the screenshot and the page log
# after the demo and the adapter, and this run would otherwise write over the
# evidence the run above just left. The upload step in
# `.github/workflows/pages.yml` takes the whole of `target/web-e2e`, so both
# arrive.
case "$DEMO" in
    hud)
        PLAIN_OUTPUT="$RUNTIME_DIR/no-isolation.log"
        echo "crcbl web e2e: driving $DEMO again on an origin with no COOP/COEP"
        set +e
        node "$REPO/web/tools/browser-e2e.mjs" --site "$SITE" --demo "demos/$DEMO/" \
            --no-isolation --out target/web-e2e/no-isolation "$@" 2>&1 |
            tee "$PLAIN_OUTPUT"
        PLAIN_STATUS=${PIPESTATUS[0]}
        set -e

        # The same escape and NUL strip, for the same reason, as the run above.
        LC_ALL=C tr -d '\000' <"$PLAIN_OUTPUT" |
            LC_ALL=C sed -E $'s/\033\\[[0-9;]*[a-zA-Z]//g' >"${PLAIN_OUTPUT}.plain"

        if [ "$PLAIN_STATUS" -eq 2 ]; then
            echo "crcbl web e2e: the non-isolated run could not run; its reason is above" >&2
            exit 2
        fi

        PLAIN_RAN="$(grep -Eo '[0-9]+/[0-9]+ checks passed' "${PLAIN_OUTPUT}.plain" | tail -1 | grep -Eo '/[0-9]+' | tr -d '/' || true)"
        if [ -z "$PLAIN_RAN" ] || [ "$PLAIN_RAN" -eq 0 ]; then
            echo "crcbl web e2e: the non-isolated run reported no checks — that half is not gating" >&2
            exit 1
        fi

        # One name, and it is the only one this run has to insist on. Every other
        # check it makes is a check the run above already made and the guards
        # above already name; what is new here is the origin, and this is the
        # only line that says which origin it was. Without it the run is the
        # isolated one over again and every green check in it means what it
        # meant before. Renaming the check in the driver is meant to fail here
        # and be renamed here too.
        PLAIN_ISOLATION="$(grep -F 'the document is not cross-origin isolated' "${PLAIN_OUTPUT}.plain" || true)"
        if [ -z "$PLAIN_ISOLATION" ]; then
            echo "crcbl web e2e: the second run never said which origin it was on;" >&2
            echo "               --no-isolation reached a driver that does not read it," >&2
            echo "               so this was the isolated run a second time" >&2
            exit 1
        fi

        if [ "$PLAIN_STATUS" -ne 0 ]; then
            echo "crcbl web e2e: on the origin with no COOP/COEP, $PLAIN_RAN checks ran and at least one failed" >&2
            echo "crcbl web e2e: the canvas and the page log are in target/web-e2e/no-isolation/" >&2
            exit "$PLAIN_STATUS"
        fi
        ;;
esac

# Which configuration actually served, from the driver rather than from what was
# asked for. A run that fell back to the other adapter, or that never left the
# boot checks, shows up here and nowhere else.
CONFIG="$(grep -Eo 'running against the ".*" adapter — .*' "${OUTPUT}.plain" | head -1 || true)"
if [ -z "$CONFIG" ]; then
    echo "crcbl web e2e: the driver never named the adapter it used" >&2
    exit 1
fi
echo "crcbl web e2e: $RAN checks ran in a real browser, ${CONFIG#running against the }"
# Which share of the groups those were, so a CI job that ran half of a demo's
# says so in its last lines rather than reading like the whole of it.
echo "crcbl web e2e: in groups ${SELECTED// /,}$(selected C || echo " and C's opening")"
# The key event is not part of this sentence any more, because it is not part of
# every run: `apps/hud` takes no input at all and `apps/lantern` has no run to
# begin, and both say so in their `EXPECTATIONS` row, so the driver dispatches no
# key for either. What every demo does do is the three
# claims left here, and the per-check lines above name the key where there was
# one. The second and third belong to groups D and I, so a run that did not
# select them does not claim them.
if selected D; then
    echo "crcbl web e2e: $DEMO booted, opened a WebGPU device, and drew moving frames"
else
    echo "crcbl web e2e: $DEMO booted and opened a WebGPU device"
fi
if selected I; then
    echo "crcbl web e2e: its command stream ended with nothing left alive"
fi
echo "crcbl web e2e:${ISOLATION#*ok  }"
# Set only by the second run above, so this line is absent for every demo that
# does not make the claim rather than being printed for all of them.
if [ -n "${PLAIN_RAN:-}" ]; then
    echo "crcbl web e2e: and $PLAIN_RAN checks again with neither header sent, where"
    echo "crcbl web e2e: $DEMO booted and drew on the origin GitHub Pages serves"
fi
