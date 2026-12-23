# Menus and the debug panels on the UI tree: what is left

2026-09-25

The narrowed menu keys and the two horizontal exceptions to the LOCKED focus
rule are decided ([tooling notes](../notes/tooling.md), `menu_actions`).

- **Menus are a model with a tree view, not tree widgets:** rows take no part in
  focus, so `:focus` never applies and a pad drives them through `MenuPump`.
- `MenuStyle`'s colours restate `default.css`'s and are not applied: a menu
  given a game's sheet (`Menu::set_stylesheet`) leaves them saying the old
  colours.
- The menu tree is two thread-local `Ui`s rebuilt several times a frame (20 rows
  about 206 us); a `Menu` that owned its tree would cut it.
- `MenuSet::point` lays out with the bitmap font and no fit, so engine-drawn
  menus never scroll. A keyboard-only caller of `layout_with_font_fitted` sees
  the selection held at the list's edge (`&self` cannot store the scroll).
  Untested: the fit in a real TTF, a scrolled menu's pixels, the fit's cost.
- Not in the CSS subset: percentage or `auto` border-image values, `repeat`,
  `round`, `space`, `background-repeat`, `-size` and `-position`; a rounded
  corner clips neither image. No shipped consumer of `background-image`.
- `TouchKeyboard` keeps its own layout off the tree, and
  `web/tools/browser-e2e.mjs` restates its geometry.
- A font has no counterpart of `Menu::panel_size`, and a cycler's chevrons keep
  its caption still only in a font whose `<`, `>` and space advance alike.
- The debug panel's value column is measured in `FontAtlas`, wrong under a sheet
  choosing a parsed font, and lays out twice (about 13 us; a `Ui::place(origin)`
  would remove the second).
- A tapped on-screen key and a command's answer land a frame late.
