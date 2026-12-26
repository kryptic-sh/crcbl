# The plan list is not in build order

2026-12-26

The organisation rules in `AGENTS.md` ask `docs/plan/README.md` to list each
plan in build order. It groups them by area instead, so it cannot be read as a
queue. Which way to go is the owner's call:

- **Keep the areas.** A plan is easy to find by topic, and only the order inside
  a group has to be kept, but the list departs from the rule and does not say
  what comes next across the groups.
- **One list in build order.** It follows the rule and doubles as a queue, but
  plans of one area end up apart, and the owner has to set the order and keep it
  current.
- **Keep the areas and add an ordered queue of the open plans above them.** The
  queue says what comes next, but an open plan is listed twice.

The docs leave undecided the order between the groups, the order between plans
that do not need each other, and the order of the samples after breach (see
`docs/plan/sample/README.md`). The order the file splits follow is in
[file-splits](../plan/file-splits.md).
