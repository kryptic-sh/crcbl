# Item catalogues past `u16` are accepted and corrupted

2026-09-17

Both reproduced against `crcbl-inventory`; neither has a test or a fix.

- **Too many distinct tags** saturate to `Tag(u16::MAX)` and alias; the lost
  name is gone from `Catalog::to_ron`.
- **Too many items:** `Catalog::len` counts the excess rows, `items` omits them
  and `id_of` cannot name them.

Refuse both at parse, limiting distinct tags and not occurrences (duplicates are
valid), and keep file order and first-match on duplicate names.
