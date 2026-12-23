# Tree widgets and focus: what is not built

2026-09-16

From UI rungs 6 to 8a. Each waits for a caller.

- **Focus:** history (`Ui::focus_history`) is kept and drawn nowhere; a new
  modal or node is focusable a frame late.
- **Lists and trees:** rows are keyed by index, so focus follows the index when
  data reorders; no item-key variant and no scroll-to-index. State inside a
  closed header or tree node is dropped (retention of unbuilt descendants), as
  is a hidden tab's (a text input loses its caret on a switch).
- **Wheel:** `Ui::scroll_wheel` is a separate call that `crcbl::engine` does not
  route; the editor scrolls its panels by offset instead. A partial step does
  not spill outward.
- **Split and dock:** a divider is pixels, not a fraction, so it does not
  rescale with its parent; one `min` for every split (a per-pane one would live
  in `DockLayout`); no drag-to-dock gesture (`DockLayout::move_pane` is the
  value half: it needs a drag source, a five-zone drop test and a preview).
  `Ui::dock` clones each pane name every frame, unpriced.
- **Outliner:** a `Range` select walks the model. A shared reveal-a-row helper
  waits for a second caller (the editor's `Panels::reveal_row`).
- Untested: a vertical split's pointer drag, a list or outliner inside nested
  scroll containers or a modal (the outliner virtualises against its own
  viewport), a tab strip in a parsed font, `Ui::enabled` on slider and split
  pointer paths. Rounded outlines and nested scroll containers have unit tests
  and no GPU claim.
