# Renames left from the shell splits: `crcbl-x11` and headless names

2027-01-02

The shell file splits moved, cut and tidied; these renames were planned with
them and are not done. No old name keeps an alias, each is its own commit, and
the public ones get `Breaking` entries.

**The question for the owner:** make the `crcbl-x11` changes now? dsplr edits
its two RandR files once. Recommended: yes, before 1.0, all of them at once. The
renames under "Elsewhere" do not wait on that answer.

## Public, in `crcbl-x11`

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

`crcbl-x11-probe` changes with them: its tests, and `src/main.rs`, which
compares `output == primary`, now an `Option`, and prints ids with `{:#x}` and
`{:x?}`: print `.0`, and spell out each `Option`.

## Elsewhere

| Old                                                       | New                                | Kind            | Seen by a user                                         |
| --------------------------------------------------------- | ---------------------------------- | --------------- | ------------------------------------------------------ |
| `HeadlessShell::clipboard_deadline(pumps)`, a setter      | `set_clipboard_deadline`           | public method   | yes, to code that calls it; none outside `crcbl-shell` |
| `headless::DEFAULT_CONFIGURE_DELAY`                       | `DEFAULT_CONFIGURE_DELAY_PUMPS`    | public constant | yes: lyr                                               |
| `headless::DEFAULT_CLIPBOARD_DEADLINE`                    | `DEFAULT_CLIPBOARD_DEADLINE_PUMPS` | public constant | yes, to code that names it; none outside `crcbl-shell` |
| `get_property`, `get_property_words`                      | `property`, `property_words`       | private methods | no                                                     |
| `Repeat::delay` and `RawEvent::KeyboardRepeatInfo::delay` | `delay_ms`                         | private fields  | no                                                     |

No new name is taken today. `get_object` of `win32/access.rs` keeps its name,
which is `WM_GETOBJECT`'s.

**What users change** (pins and call sites as read on 2026-12-23, not checked
since):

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

CI: `linux` and `display-e2e` for `crcbl-x11`, `hyprland-e2e` too for
`Repeat::delay`, and every job for the headless names.
