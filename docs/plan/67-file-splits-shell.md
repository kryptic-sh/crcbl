# 67 — Files into modules: Shell

**Status:** planned 2026-12-23 at `549ba329`, on the owner's request. Nothing is
done. The frame, the sizes and the checks every area shares are in
[62-file-splits.md](62-file-splits.md).

The area is `crcbl-shell`, `crcbl-x11`, `crcbl-wayland`, `crcbl-wl-scanner`,
`crcbl-wayland-probe` and `crcbl-x11-probe`. It is mostly moves. No public path
changes for a move. One later slice changes names and types in the public API of
`crcbl-x11`, which dsplr builds, and renames three things of the headless shell,
one of which lyr uses. Much of the code compiles only for Windows or macOS, so
CI is the only judge of those slices.

## What was read

- Read in full, doc comments skimmed: the production code of `wayland/mod.rs`,
  `win32/shell.rs`, `appkit/shell.rs`, `x11/mod.rs` and `x11/shell.rs`, and
  `window_proc` of `win32/proc.rs`.
- Read by item list, with bodies or arm lists only where a long function or a
  seam runs: `headless.rs`, the web `mod.rs`, `lib.rs`, both `e2e.rs` files,
  `view.rs`, `window.rs`, `input.rs` and `app.rs` of AppKit, `wayland/input.rs`,
  `wayland/popup.rs`, `wayland/data_device.rs`, `win32/input.rs`,
  `win32/window.rs`, `x11/input.rs`, `x11/xselection.rs`, `linux/xkb.rs`,
  `session_support.rs`, both `ffi.rs` of `win32` and `appkit`, and `ffi.rs`,
  `connection.rs` and `randr.rs` of `crcbl-x11`.
- Test files past the limit: their section heads and test names. Of their
  bodies, only `run` and `injected_input` of `appkit_session.rs`.
- Not read: the other files under about 800 production lines, test bodies, and
  the shell scripts beyond how they pick tests. A slice reads its file whole
  first, and reports a seam that does not hold.

## The files

Production and test lines. The frame's figures for this area were measured again
and match.

| File                                               | Sizes         | Verdict                                            |
| -------------------------------------------------- | ------------- | -------------------------------------------------- |
| `crates/crcbl-shell/src/wayland/mod.rs`            | 5,156 / 632   | modules (below)                                    |
| `crates/crcbl-x11/src/ffi.rs`                      | 2,805 / 97    | `xproto`, `xevent`, `randr`                        |
| `crates/crcbl-shell/src/win32/shell.rs`            | 2,372 / 0     | `record`, `pump`, `seam`                           |
| `crates/crcbl-shell/src/headless.rs`               | 2,345 / 2,021 | tests out, then `inject`, `inspect`, `seam`        |
| `crates/crcbl-shell/src/win32/ffi.rs`              | 2,147 / 506   | `value`, `functions`                               |
| `crates/crcbl-shell/src/appkit/shell.rs`           | 2,108 / 281   | tests out, `record`, `pump`, `desktop`, `seam`     |
| `crates/crcbl-shell/src/x11/e2e.rs`                | 1,931 / 0     | `clipboard`, `drag`, `cursor`                      |
| `crates/crcbl-shell/src/wayland/e2e.rs`            | 1,564 / 0     | `virtual_input`, `drag`, `hotplug`                 |
| `crates/crcbl-shell/src/web/mod.rs`                | 1,554 / 1,161 | tests out, then `shim`                             |
| `crates/crcbl-shell/src/appkit/view.rs`            | 1,551 / 119   | `drag`, `text`                                     |
| `crates/crcbl-x11/src/randr.rs`                    | 1,383 / 57    | leave: one extension's requests and reply types    |
| `crates/crcbl-x11/src/connection.rs`               | 1,378 / 254   | `error`: the four error types                      |
| `crates/crcbl-shell/src/win32/proc.rs`             | 1,338 / 463   | `shared`: what the window procedure records        |
| `crates/crcbl-shell/src/appkit/window.rs`          | 1,290 / 74    | `class`, `mode`                                    |
| `crates/crcbl-shell/src/lib.rs`                    | 1,276 / 0     | leave: the `Shell` trait and its docs are the file |
| `crates/crcbl-shell/src/x11/mod.rs`                | 1,177 / 115   | `time`, `connection`                               |
| `crates/crcbl-shell/src/x11/shell.rs`              | 1,170 / 0     | leave: the seam impl and helpers only it calls     |
| `crates/crcbl-shell/src/win32/input.rs`            | 1,107 / 0     | `ime`, `cursor`                                    |
| `crates/crcbl-shell/src/appkit/ffi.rs`             | 1,054 / 0     | leave: one runtime's declarations and wrappers     |
| `crates/crcbl-shell/src/linux/xkb.rs`              | 1,047 / 217   | `ffi`: the two libraries' loading                  |
| `crates/crcbl-shell/src/appkit/session_support.rs` | 1,035 / 0     | leave: the main-thread half of one test binary     |
| `crates/crcbl-shell/src/appkit/app.rs`             | 934 / 0       | `delegate`: a second job beside start-up           |
| `crates/crcbl-shell/tests/wayland_e2e.rs`          | 0 / 5,349     | by subject (below)                                 |
| `crates/crcbl-shell/tests/x11_e2e.rs`              | 0 / 4,567     | by subject                                         |
| `crates/crcbl-shell/tests/win32_e2e.rs`            | 0 / 4,027     | by subject                                         |
| `crates/crcbl-shell/src/win32/shell/tests.rs`      | 0 / 3,495     | by subject                                         |
| `crates/crcbl-shell/tests/appkit_session.rs`       | 0 / 3,149     | by subject                                         |
| `crates/crcbl-shell/tests/run-wayland-e2e.sh`      | 0 / 1,130     | leave: a test script under the test limit          |

The other files of the six crates are under the limits, and no second job was
seen in one by name. `crcbl-wayland`, `crcbl-wl-scanner` and both probes have
nothing to split.

## `wayland/mod.rs`

`wayland.rs` keeps the module docs, `WaylandShell`, `open`, the lookups,
`process_raw`, `close_requested`, `keyboard_target`, `lose` and `Drop`.

| New module    | Holds                                                                                                                                                             | About lines |
| ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------- |
| `dispatch`    | `ObjectKind`, `RawEvent`, `Sink`, the `dispatch` callback, the `decode_*` functions                                                                               | 960         |
| `shell`       | `impl Shell for WaylandShell`, `TRANSFER_POLL`                                                                                                                    | 950         |
| `registry`    | the version constants, `latch_caps`, `bind_global`, `withdraw_singleton`, data devices                                                                            | 480         |
| `configure`   | scale and output changes, `apply_configure`, `decoration_configured`, `settle_given_up_windows`, `set_viewport`, `round_logical`                                  | 410         |
| `window`      | `PendingConfigure`, `WlWindow`, `FRACTIONAL_SCALE_DENOMINATOR`, `create_toplevel`, `opened`, `destroy_objects`, `retire_present`, `optional`, `apply_constraints` | 350         |
| `connection`  | `Conn`, `Singleton`, `disconnected`                                                                                                                               | 260         |
| `outputs`     | `Output`, `republish_monitors`, `ensure_xdg_outputs`, `output_proxy_for` and the other output lookups                                                             | 190         |
| `seat`        | `Seat`, `PointerFrame`, `axis_slot`                                                                                                                               | 160         |
| `constraints` | `reapply_constraints`, `rebuild_constraint`, the seat's removal, `constraint_destructor`                                                                          | 150         |
| `time`        | `TimeBase`                                                                                                                                                        | 110         |
| `repeat`      | `Repeat`, `RepeatKey`, `RepeatKeyRequest`, the two repeat limits                                                                                                  | 120         |

`apply_cursor` goes to the existing `cursor_shape.rs`. `wayland.rs` is then
about 975 lines.

What the move has to get right:

- **Visibility.** A child sees the parent's private fields and `use` lines. An
  item that moves into a child does not work the other way: its fields and
  methods need `pub(super)`, above all on `Conn`, `WlWindow`, `Seat`, `Output`,
  `Repeat`, `Sink` and `TimeBase`.
- **Sibling imports.** `activation`, `input`, `popup`, `present`, `data_device`,
  `e2e` and others import from `super`. Keep a `use` in `wayland.rs` for each
  moved name, and their lines stay.
- **The `SAFETY` note of `dispatch`** covers every arm ("see the note above the
  match"). The callback and its note move together and stay whole.
- **Order stays.** `Drop` and `destroy_objects` destroy in a fixed order. So do
  the calls after the loop of `process_raw` (xdg outputs, data devices, text
  inputs, cursor shapes, monitors, pointer frames) and the steps of
  `keep_alive`. The box behind `Conn::sink` is freed last.
- **Tests.** The suite moves first to `wayland/tests.rs`, unchanged. The private
  items it calls become `pub(super)` as their modules leave.
- Doc links to `super::COMPOSITOR_VERSION`, `super::TRANSFER_POLL` and
  `super::Conn::drain` in sibling files are checked by `cargo doc`.

## The other big splits

- **`crcbl-x11/src/ffi.rs`.** `ffi.rs` keeps the loader, `poll`, `free_reply`
  and its tests. `xproto` takes the core structs, `Lib`, `load` and the core
  prototypes (about 1,100). `xevent` takes the event structs and the `event`,
  mask and value constants (about 450). `randr` takes the `Randr*` types,
  `randr_notify`, `RandrLib`, `load_randr` and the RandR prototypes (about
  1,150). `pub use` of all three keeps every `crcbl_x11::ffi` path, which
  `crcbl-shell`'s `x11::ffi` re-exports with a glob. Do not name a child `core`,
  which hides the crate.
- **`win32/shell.rs`.** `record` takes `Saved` and `WinWindow`. `pump` takes
  `Wake`, `wait`, `drain_messages`, `translate`, `translate_actions` and
  `publish_configurations`, `queue_status` and `peek_pending` (about 620).
  `seam` takes `impl Shell` whole (about 1,040). About 600 stay. In `translate`,
  `sync_focus` runs before `take_events`, and a drop, pre-edit or commit payload
  is taken before any `continue`. `destroy_window` leaves the pool before
  `DestroyWindow`, which re-enters `window_proc`.
- **`appkit/shell.rs`.** `record` takes `Saved` and `AppWindow`. `pump` takes
  `Wake`, `translate`, the configuration functions, `drain_events`, `wait`,
  `take_wake`, `dispatch` and `next_event`. `desktop` takes
  `refresh_presentation` and the two secure-input functions. `seam` takes
  `impl Shell` (about 1,050). About 450 stay. `drain_events` holds no borrow of
  the shared record, since a callback can run inside it.
- **`x11/mod.rs`.** `time` takes `TimeBase` and its tests; `connection` takes
  `Argb`, `Conn` and `read_wire`. `XWindow`, `X11Shell`, `open` and the other
  constants stay.
- **`headless.rs`.** `inject` takes the methods that push input and monitor
  changes, `inspect` the ones that read or set what a test asks about, `seam`
  the `Shell` impl. About 900 stay.
- **The web `mod.rs`.** The inline `shim` module goes to its own file, which
  leaves about 965. The `include_str!` of `shell.js` in the tests loses one
  `../` with the rename.
- **`x11/e2e.rs`.** `Peer`'s own methods are inherent, so each child holds its
  own `impl Peer`; its `Debug` and `Drop` stay. The `pub use` paths behind
  `crcbl_shell::x11_test_support` stay, as do those behind
  `wayland_test_support`. `TEST_KEYMAP` stays in `wayland/e2e.rs`, so its
  `include_str!` does not move.
- **`win32/proc.rs`.** `Shared`, its record types and `focus_change` go to
  `shared`, with their tests, which run on Linux.

## Test files

The crate root of an integration test cannot hold `mod x;` for a directory of
its own: keep each root file where it is, so that its citations and `--test`
names still resolve, and declare the children with `#[path]`. As in plan 66, the
shared harness goes to a module of its own, `harness`, and its items become
`pub(super)`.

| Test file              | Root keeps                 | Children                                                                                                                                          |
| ---------------------- | -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| `wayland_e2e.rs`       | the accessibility test     | `harness`, `window`, `input`, `clipboard`, `panels` (with the activation test), `popups`, `waker`                                                 |
| `x11_e2e.rs`           | the accessibility test     | `harness`, `window` (with stale handles), `monitors` (with the `xorg_two_heads` tests), `input`, `clipboard`, `drag`, `popups`, `panels`, `waker` |
| `win32_e2e.rs`         | the two `sdk_*` modules    | `harness`, `desktop`, `window`, `input`, `clipboard`, `load`                                                                                      |
| `win32/shell/tests.rs` | `desktop`, `accessibility` | `harness`, `lifecycle`, `input`, `clipboard`, `waits`, `panels`, `popups`                                                                         |
| `appkit_session.rs`    | `main`                     | `mod macos` to its own file, which keeps `run`; then `harness`, `input`, `clipboard`, `modes`, `panels`, `popups`, `waker`, `frontmost`, `quartz` |

Moving a test into a module changes its nextest name. See "What breaks
silently".

## Long functions

Lines are code lines; comments and blank lines are not counted. A cut passes
down only what the old code had already read into a local. A value the old code
read again after a system call is still read there.

| Function                                       | Lines   | Verdict                                                                                        |
| ---------------------------------------------- | ------- | ---------------------------------------------------------------------------------------------- |
| `window_proc` (`win32/proc.rs`)                | 413     | cut by message family: lifecycle, size and move, focus, keys and IME, mouse, touch, raw, other |
| `dispatch` (Wayland)                           | 304     | cut the large arms into mapping functions; each `decode` call stays under the note             |
| `process_input` (Wayland)                      | 257     | cut into `pointer_input` and `keyboard_input`                                                  |
| `load_randr_uncached`, `load_uncached`         | 219 125 | leave: one symbol a line                                                                       |
| `process_raw`                                  | 205     | cut the global-removal and ping arms; the calls after the loop stay together                   |
| `translate_input` (AppKit)                     | 202     | cut into key, pointer and drop functions                                                       |
| `translate_input` (Win32)                      | 196     | cut into key, pointer and raw functions, as `translate_touch` already is                       |
| `bind_global`                                  | 192     | cut `bind_output` and `bind_seat`                                                              |
| `translate` (Win32)                            | 189     | cut the window-state events and the payload events                                             |
| `injected_input` (`appkit_session.rs`)         | 183     | cut into keys, pointer motion, and click and scroll                                            |
| `run` (`appkit_session.rs`)                    | 172     | cut the checks before the first window, and the borderless round trip                          |
| `view::install`, `delegate_class`              | 165 121 | leave: tables of selectors                                                                     |
| `create_window` (X11)                          | 158     | cut the X window's creation and the property writes                                            |
| `create_native_window`                         | 147     | cut at class and frame, view and layer, the descriptor, show                                   |
| `create_window` (Wayland)                      | 146     | cut the role objects and the surface extras                                                    |
| `create_popup` (Wayland)                       | 130     | cut the surface, xdg and popup objects                                                         |
| `open` (X11)                                   | 125     | cut connect-and-read-setup into `x11/connect.rs`                                               |
| `apply_mode` (Win32)                           | 124     | cut into entering and leaving borderless                                                       |
| `process_data`                                 | 118     | cut the `SourceSend` arm                                                                       |
| `create_window` (Win32, AppKit)                | 117 110 | leave: validate, create by role, record; the steps are already functions                       |
| the three `key_code` tables                    | 108–113 | leave: lookup tables                                                                           |
| 18 other test functions, `hands_on` among them | 102–277 | leave, judged by name: one scenario or one layout table each, which goes where its file does   |

A cut deletes the `#[expect(clippy::too_many_lines)]` on the function it cuts.

## Names

Public, in `crcbl-x11`. All of it changes in one slice, S24, so that dsplr edits
its calls once. No old name keeps an alias.

| Old                                                                          | New                                                                  | Why                              |
| ---------------------------------------------------------------------------- | -------------------------------------------------------------------- | -------------------------------- |
| `Connection::get_panning`                                                    | `panning`                                                            | a getter                         |
| `Connection::get_output_property`                                            | `output_property`                                                    | a getter                         |
| its `delete: bool, pending: bool`                                            | enums `PropertyRetention` and `PropertyVersion { Current, Pending }` | two bools in a row               |
| its `type_` argument, `0` for any                                            | `Option<Atom>`                                                       | `0` as a sentinel                |
| `Connection::monitors(window, get_active: bool)`                             | `monitors(window, MonitorSet)`                                       | a bare `true` at the call        |
| `output_primary`, `set_output_primary`                                       | `Option<Output>`                                                     | `0` as a sentinel                |
| `mode` of `CrtcInfo`, `CrtcConfig`, `CrtcChangeNotify`, `OutputChangeNotify` | `Option<Mode>`                                                       | `0` as a sentinel                |
| `crtc` of `OutputInfo` and `OutputChangeNotify`                              | `Option<Crtc>`                                                       | `0` as a sentinel                |
| `OutputPropertyData::type_`                                                  | `Option<Atom>`                                                       | `0` as a sentinel                |
| `ExtensionInfo::first_event` and `first_error`                               | `Option<u8>`                                                         | `0` as a sentinel                |
| `Connection::intern_atom(name, only_if_exists)`                              | `intern_atom(name) -> Atom`, `find_atom(name) -> Option<Atom>`       | `0` as a sentinel; the bool goes |
| `Atom`, `Window`, `Crtc`, `Output`, `Mode`, `Timestamp`, aliases of `u32`    | newtypes; `Timestamp::CURRENT` for `0`                               | an ID or a unit is a newtype     |

The `ffi` structs and prototypes keep `u32`: that is the C ABI.

**The newtypes' form.** Unsafe code depends on it.

- Each is `#[repr(transparent)] pub struct Crtc(pub u32)`, as
  `Rotation(pub u16)` is a tuple struct over its wire integer. Each derives
  `Clone`, `Copy`, `Debug`, `Default`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`
  and `Hash`, which the aliases have now. `ModeInfo`, `ScreenResources` and
  `CrtcInfo`, among others, derive `Default` over them.
- `Reply::list` copies ids out of a reply through `unsafe impl Plain`. Each id
  type it lists (`Atom`, `Crtc`, `Output`, `Mode`) gets an impl, and `Plain`'s
  contract then allows a `#[repr(transparent)]` struct over an integer, beside
  integers and `#[repr(C)]` structs.
- `set_crtc_config` passes `config.outputs.as_ptr()` to C as `*const u32`: it
  casts the pointer, and its `SAFETY` comment names the transparent layout.

`crcbl-x11-probe` changes in the same slice: its tests, and `src/main.rs`, which
compares `output == primary`, now an `Option`, and prints ids with `{:#x}` and
`{:x?}`: print `.0`, and spell out each `Option`.

Elsewhere:

| Old                                                       | New                                | Kind            | Seen by a user                                         |
| --------------------------------------------------------- | ---------------------------------- | --------------- | ------------------------------------------------------ |
| `HeadlessShell::clipboard_deadline(pumps)`, a setter      | `set_clipboard_deadline`           | public method   | yes, to code that calls it; none outside `crcbl-shell` |
| `headless::DEFAULT_CONFIGURE_DELAY`                       | `DEFAULT_CONFIGURE_DELAY_PUMPS`    | public constant | yes: lyr                                               |
| `headless::DEFAULT_CLIPBOARD_DEADLINE`                    | `DEFAULT_CLIPBOARD_DEADLINE_PUMPS` | public constant | yes, to code that names it; none outside `crcbl-shell` |
| `get_property`, `get_property_words`                      | `property`, `property_words`       | private methods | no                                                     |
| `Repeat::delay` and `RawEvent::KeyboardRepeatInfo::delay` | `delay_ms`                         | private fields  | no                                                     |

No new name is taken today. `get_object` of `win32/access.rs` keeps its name,
which is `WM_GETOBJECT`'s.

**What users change.** No module move changes a path: the root `pub use` list of
`crcbl-x11` and the `ffi` globs keep them.

- **dsplr** pins the `0.20` line of `crcbl-x11`, and edits `randr/x11.rs` and
  `randr/watch.rs` of `dsplr-backend` at its next bump. It calls `panning` and
  `output_property`; passes `Some` to `set_output_primary` and to
  `CrtcConfig::mode` in its `SetCrtcConfig` step, and handles the `Option` from
  `output_primary`; drops its `!= 0` filters on `crtc` and `mode`; calls
  `find_atom` where it passed `true` to `intern_atom`, and drops the `false` of
  `intern_atom("EDID", false)` in `watch.rs`; wraps and unwraps every ID and
  timestamp, and passes `Timestamp::CURRENT` where it passes `0`.
  `crcbl-wayland` does not change.
- **lyr** pins `=0.22.0`, and renames `DEFAULT_CONFIGURE_DELAY` in its
  `bluetooth_menu` and `toasts` tests at its next bump.

**Environment variables.** The ones these crates and their scripts define carry
`CRCBL_`. `DISPLAY` and `WAYLAND_DISPLAY` are others'. The `HYPR_*` and `SWAY_*`
names are shell variables: none is exported, so none is renamed. What the
scripts export is a `CRCBL_` name or one another program reads.

## Rust idiom

- **`#[allow]` with no `reason`,** seven: the file-level ones of `appkit/ffi.rs`
  (two), `win32/ffi.rs` and `wayland/protocol.rs`, the `cfg_attr` ones of
  `appkit/mod.rs`, `win32/mod.rs` and `tests/win32_e2e.rs`. Give each a reason,
  and make it `#[expect]` where the lint fires in every build of the file.
- **`#[expect]` of pedantic lints,** which the workspace does not enable: 19
  attributes naming `cast_possible_truncation`, `cast_possible_wrap` or
  `too_many_lines`, most in the Wayland backend. Delete them, as plan 65 does.
- **`mod.rs`:** six, under `appkit`, `linux`, `wayland`, `web`, `win32` and
  `x11`.
- **One home:**
  - the check that a borderless monitor exists is written in each backend's
    `create_window`, and in several `set_mode`: move it beside `role::check`,
    called from the same place, so that error order stays;
  - the clipboard transfer limits `MAX_BYTES`, `MAX_PENDING_WRITES` and
    `TIMEOUT`, and `TRANSFER_POLL`, are defined once for Wayland and once for
    X11: one module under `linux`;
  - `LOCK_RECENTRE_FRACTION` is defined in `x11/mod.rs` and `win32/input.rs`:
    one crate module that both compile;
  - `create_window` and `create_popup` of Wayland each build the fractional
    scale and viewport objects: one function.
- **Errors written by hand,** nine types in `crcbl-x11`, `crcbl-wayland` and
  `crcbl-wl-scanner`. The rule covers the whole workspace, so it is one entry in
  the frame, with its decision, and not a slice here.
- **None found:** `.unwrap()` in production lines, `static mut`, a third-party
  error crate.

## Slices, in build order

One slice per source file. A slice with tests to move does that first, in a
commit of its own. Then one module a commit, by a script driven by item names
that stops at an item it does not know. Cuts follow their file's moves, one a
commit, before the next slice. A cut in a file that no slice splits goes with a
slice of its platform, after the moves there.

**CI jobs.** Each letter names who compiles and who runs the slice's code.

- **L:** `linux` compiles (clippy with all features, `cargo doc`, including the
  Darwin and MSVC docs of `crcbl-shell`) and runs the unit tests; `freebsd`
  cross-lints the shell and both bindings.
- **WL:** L, then `wayland-e2e` and `hyprland-e2e` run it.
- **X:** L, then `x11-e2e` and `windowed-e2e` run it.
- **W:** `windows` compiles and runs the unit tests; `win32-e2e`, a job of its
  own, is the only one that runs the session and the ignored
  `win32::shell::tests`. A Linux run sees only the modules built under
  `cfg(test)`.
- **M:** `macos` compiles, runs the unit tests and `appkit_session`. A Linux run
  sees only the modules built under `cfg(test)`.
- **B:** `wasm32` compiles, `linux` runs the unit tests, and `pages.yml`'s
  browser gates run the shim.

**The input method.** The composition test of `win32_e2e.rs` needs
`win32-ime-e2e`, which only the weekly `win32-ime` job of `cron.yml` enables. No
push or pull request runs it. S12, S14, S15 and S22 change what it covers or the
test itself: dispatch `cron.yml` on the branch for each, and land it on a green
`win32-ime` job.

| Slice | File                        | Moves and cuts                                                                             | CI    |
| ----- | --------------------------- | ------------------------------------------------------------------------------------------ | ----- |
| S1    | the six `mod.rs`            | rename; fix the paths that name them                                                       | all   |
| S2    | `web.rs`                    | tests, `shim`                                                                              | B     |
| S3    | `crcbl-x11` `ffi.rs`        | three children                                                                             | X     |
| S4    | `crcbl-x11` `connection.rs` | `error.rs` beside it                                                                       | X     |
| S5    | `x11.rs`                    | `time`, `connection`; cut `open`, then `create_window` of `x11/shell.rs`                   | X     |
| S6    | `x11/e2e.rs`                | three children                                                                             | X     |
| S7    | `wayland.rs`                | tests, the modules, its cuts; then the cuts in `input.rs`, `popup.rs` and `data_device.rs` | WL    |
| S8    | `wayland/e2e.rs`            | three children                                                                             | WL    |
| S9    | `linux/xkb.rs`              | `ffi`                                                                                      | WL, X |
| S10   | `headless.rs`               | tests, three children                                                                      | L     |
| S11   | `win32/ffi.rs`              | two children                                                                               | W     |
| S12   | `win32/shell.rs`            | three children, cut `translate`                                                            | W     |
| S13   | `win32/shell/tests.rs`      | by subject                                                                                 | W     |
| S14   | `win32/proc.rs`             | `shared`, cut `window_proc`                                                                | W     |
| S15   | `win32/input.rs`            | `ime`, `cursor`, cut `translate_input`; then `apply_mode` of `win32/window.rs`             | W     |
| S16   | `appkit/shell.rs`           | tests, four children                                                                       | M     |
| S17   | `appkit/view.rs`            | `drag`, `text`                                                                             | M     |
| S18   | `appkit/window.rs`          | `class`, `mode`, cuts                                                                      | M     |
| S19   | `appkit/app.rs`             | `delegate`; then cut `translate_input` of `appkit/input.rs`                                | M     |
| S20   | `wayland_e2e.rs`            | by subject, with its filters                                                               | WL    |
| S21   | `x11_e2e.rs`                | by subject, with its filters                                                               | X     |
| S22   | `win32_e2e.rs`              | by subject                                                                                 | W     |
| S23   | `appkit_session.rs`         | by subject; cut `run` and `injected_input`                                                 | M     |

After the moves:

- **S24, names and types:** every row of "Names", one commit each, the public
  `crcbl-x11` ones first. `Breaking` entries for the public ones. CI: X; WL for
  `Repeat::delay`; all for the headless names.
- **S25, idiom:** the `allow` reasons and the pedantic `expect`s. CI: all.
- **S26, one home:** the items above, a commit each. This changes code, so it
  has no line proof. Both Linux e2e suites assert the pending-write cap and the
  missing monitor. The coder adds a test, shown to fail, for any other behaviour
  of these that no test asserts. CI: all.

**Proofs.** A move: the line comparison of `AGENTS.md`, shown to catch a planted
change, and the list of test function names before and after. A cut: the pieces
put back. The suites run only the common arms of `window_proc` and `dispatch`,
so the putting back is the proof for the rest. A hosted macOS runner can refuse
injected input: then the session prints `INJECTED INPUT WAS NOT EXERCISED` and
passes, so read the log before calling an AppKit input cut tested.

**Must not break,** in every slice: the order of events, the `cfg` on each moved
item, each `SAFETY` comment with its block, and no `RefCell` borrow held across
a call that can re-enter (`SetCapture`, `SetWindowPos`, `DestroyWindow`,
AppKit's event dispatch).

## What breaks silently

- **A test filter that no longer matches.** Module paths are part of nextest
  names.
  - `run-x11-e2e.sh` runs `not test(/^xorg_/)` and `run-x11-xorg-e2e.sh` runs
    `test(/^xorg_/)`. Once an `xorg_` test is in a module, the first runs it and
    the second does not. They become `not test(/(^|::)xorg_/)` and
    `test(/(^|::)xorg_/)`.
  - `run-wayland-e2e-hyprland.sh` excludes `SWAY_ONLY` names with `test(=…)`,
    which no longer matches a moved test. The loop's filter becomes
    `test(/(^|::)NAME$/)`, and the list stays as it is.
  - The accessibility steps run
    `test(=a_reader_presses_the_button_and_reads_the_field)`, so that test stays
    in its root file.
  - The `win32-ime` job of `cron.yml` runs `test(/input_method/)`, which matches
    in any module while the test keeps that word in its name.
  - `test(/^win32::shell::tests::/)` in `.config/nextest.toml` and
    `run-win32-e2e.ps1`, `ffi::` and `connection::tests::libxcb::` in
    `cron.yml`: these still match if the tests stay under those modules.
- **A dropped test.** A child left undeclared compiles nothing and fails
  nothing. Only the name comparison sees it. A `#[path]` child is no exception.
- **A renamed `mod.rs` in prose.** `tools/check-doc-citations.sh` fails on a
  backticked full path. A bare "in `shell.rs`" that becomes wrong passes. Paths
  to the six files are named in `crates/crcbl/src/engine.rs`, `docs/notes/`
  (`backends.md`, `browser.md`, `simulation.md`), `docs/plan/54-android.md`,
  `docs/backlog.md`, `web/README.md`, `web/engine/shell.js`,
  `web/run-browser-e2e.sh`, `web/tools/browser-e2e.mjs`, and in this plan and
  the frame.
- **Other targets.** A missing import under a Windows, macOS or `wasm32` `cfg`
  does not fail a Linux run.
- **Log targets** gain a segment. A filter on the parent module still matches,
  such as the one `appkit_session` installs for `appkit::window`.

## Checks

The frame's checks. In this area as well:

- After each move, `cargo doc` with `--document-private-items`, for Linux and,
  where the machine has the targets, for Darwin and MSVC.
- S1, S11 to S19, S22, S23, S25 and S26 change Windows or macOS code. Each lands
  only on green `windows`, `win32-e2e` and `macos` jobs for its exact commit,
  and S12, S14, S15 and S22 on a green `win32-ime` job too.

## Order against other work

- The frame puts this area after Engine and Native GPU, and asks to start once
  the recent work on its large files settles. Plans 63 to 66 edit none of these
  six crates.
- Split first: plan 54 adds an Android backend and touches the web backend it
  cites. The `crcbl-x11` backlog item that moves `x11::monitors` onto
  `Connection` goes after S5.
- Open pull requests on 2026-12-23: 46 bumps `windows`, which
  `win32/ffi/sdk_layout.rs` checks `ffi.rs` against: land or close it before
  S11. 45 and 49 touch no file of this area. The remote's other branches are
  dependabot's.

## Left alone, and decisions for the owner

Left alone: the files marked "leave" above, the public paths of the crates, and
the field lists of the shell structs.

1. **Make the `crcbl-x11` changes of "Names" now?** dsplr edits its two RandR
   files once. Recommended: yes, before 1.0, all of them in S24.

The hand-written errors are a decision of the frame.
