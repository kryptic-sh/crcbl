# Plan files lose their numbers

2026-12-26

The organisation rules changed on 2026-12-26 (kryptic-sh/template `3a2f9f5`): a
plan is `docs/plan/<kebab-name>.md`, with no number in its file name or title,
and `docs/plan/README.md` gives the order and status. This repository still
numbers its plans.

To do, as one change, once the slices in flight have landed:

- Sync the organisation rules in `AGENTS.md` with the template, and correct the
  line under "This project" about plan numbers.
- `git mv` the live plans, the sample plans included, and drop the number from
  each title and each line of the lists, done plans too.
- Put `docs/plan/README.md` in build order (it is grouped by area now), and
  replace both lists' notes on what a number means: that file's and
  `docs/plan/sample/README.md`'s ("Numbers are allocation order…").
- Fix every reference to a numbered plan, deleted ones included: the rule spares
  only commit messages and released changelog entries. The citation tables in
  the topic docs (`backends`, `rendering`, `simulation`, `tooling`, `browser`)
  are keyed by number and change with the citations they resolve.

To find them, start with `git grep -nE 'plan/(sample/)?[0-9]{2}-[a-z0-9-]+\.md'`
for paths and `git grep -niE '\b(plan|topic)s? [0-9]{1,2}\b'` for prose. Neither
finds every form: relative links, "stage N", "sample N" (titles and prose read
"Sample 04") and a mention wrapped over two lines slip past.

It edits source comments in most crates, so it needs the full gate.
