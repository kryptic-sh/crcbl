# Accessibility and look settings have no owner

2026-09-24

- **No plan covers subtitles, text size, colourblind filters or reduced
  motion.** Two are subsystems rather than keys (a caption presenter, and a
  post-chain colourblind filter in the quality catalogue), so they want a topic
  of their own. The only handling is the demo site's `prefers-reduced-motion`
  CSS. (`ui_scale` exists: [UI scale](ui-scale-gaps.md).)
- **Mouse sensitivity and invert-Y** have a namespace (`[engine.input]`) and no
  named key.
