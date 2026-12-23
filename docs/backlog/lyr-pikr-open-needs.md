# lyr and pikr: standing requests and what is left

2026-10-15

The owner marked this high priority. The seam, panels, popups, the text work and
the image formats they asked for have shipped; what follows is left. The
requirements are the rows of the joint table in `lyr/docs/crcbl.md`.

Standing requests:

- When a step lands, tell lyr, pikr and EW what their code would change to use
  it (asked by the owner).
- Every feature built for lyr and pikr works on every backend, or fails loudly:
  see [backend notes](../notes/backends.md).

Left:

- A UI-only caller still pulls all of `crcbl-shaders` for `ui.slang`; split the
  UI shader out if lyr or pikr find the size matters.
- Later, not asked yet (lyr, 2026-10-27): corner radius on image and texture
  draws (`ui.slang` already computes a rounded rectangle's coverage;
  `DrawList::image_rounded` breaks fewer callers than a `radii` field), and a
  blur behind a card.

The gaps themselves: [input methods](shell-input-method-gaps.md),
[panels and popups](shell-panels-popups-gaps.md),
[frame pacing, input region and transparency](shell-frame-pacing-region-transparency.md),
[accessibility](ui-accessibility-gaps.md),
[text layout](ui-text-breaking-and-bidi-gaps.md),
[paragraphs and emoji](ui-text-paragraph-emoji-gaps.md),
[fonts](font-lookup-and-mapping.md), [SVG](image-svg-gaps.md),
[platform coverage](shell-platform-coverage.md),
[mixer](mixer-macos-and-unverified.md),
[notifications](notify-create-and-other-platforms.md).
