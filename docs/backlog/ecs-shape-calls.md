# ECS: two calls on its shape

2026-11-02

Asked after the audit in [ECS storage](ecs-storage-and-queries.md).

1. **Queries.** (a) Keep "systems own their arrays" (the rule the
   [simulation notes](../notes/simulation.md) record), with multi-component
   logic in one system's row. (b) An EnTT-style sparse-set query over
   `System<T>`s, medium work. (c) Archetype tables, large and at odds with each
   system owning its wire format. Recommendation: (a) (not an answer). After the
   sparse-index swap a cross-system read is about 2 ns, so a query buys
   ergonomics, not speed.
2. **Server tick on a pool by default.** (a) Yes. (b) Keep it serial until a
   game's schedule measures as the cost. Recommendation: (b) (not an answer).
   Every game ticks serially today and horde already splits its crowd with its
   own `par_for`.
