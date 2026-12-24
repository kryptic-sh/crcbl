# Clipboard limits and withdrawn globals: what is untested

2026-09-06

- **The send caps are tested one past the edge only**
  (`a_peer_asking_past_the_pending_write_cap_is_answered_with_nothing`,
  `a_requestor_asking_past…`): no test drives far past them, mixes mime types,
  or reaches them together with `MAX_OFFER_MIMES` and `MAX_PENDING_OFFERS`.
- **A real compositor withdrawing a global** is not tested (the e2e sends the
  events itself); it wants a scriptable compositor.
- Latched Wayland capabilities stay set after their global is withdrawn
  (`withdraw_singleton`'s doc).
