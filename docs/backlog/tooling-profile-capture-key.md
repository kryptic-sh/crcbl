# Should the profiler have a capture key?

2026-10-28

The loop already takes F3, F11, Escape and the backquote from every game; a
capture key takes one more. `profile_capture` works from the console and
`--exec`, and a `bind` cannot run console lines today.

Options:

- F12 reserved by the loop (also Steam's screenshot key).
- A bind that runs console lines, so a player or developer picks the key.
- No key.

Recommendation: no key (not an answer): the console command already captures,
and every reserved key is one a game loses.
