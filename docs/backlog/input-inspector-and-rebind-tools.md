# Input: the rebind screen, `crcbl input` and inspector gaps

2026-10-06

- **A settings screen hosting `crcbl::rebind`** for every game (P10) is unbuilt:
  only `apps/options`' controls page and puppet's overlay host it
  ([quality presets](rendering-quality-preset-rows.md) meet it).
- **`crcbl input`** does not exist: inspecting a game's actions needs a way to
  reach them without running it.
- The loop's menu map has no inspector section and the menu's claimed pad
  presses are not traced; only horde adds the section; a modifier alone traces
  as unbound; the panel neither scrolls nor clips.
- The inspector was never looked at in a window.
- **The profile holds key binds only**: no unlocks. A new field is a
  `PROFILE_VERSION` bump.
- **A capture takes a key, a mouse button or a pad button**: no stick, trigger,
  chord or touch control, and no way to cancel listening from a pad (a hold or a
  timeout would do it).
- A key already inside a composite (`W` in the walk's) does not clash
  (`ActionMap::bound_elsewhere` matches exact bindings), so it gets both jobs.
- No browser gate rebinds a key and reloads, and the options `CONTROLS` page was
  never run in a window.
