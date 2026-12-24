# Test hygiene: names, sleeps, device marks and a `cargo test` deadlock

2026-08-10

- **Terse test names** remain in `crcbl-ecs`, `crcbl-net`, `crcbl-input`,
  `crcbl-phys`, `crcbl-audio` and `crcbl-store`
  ([process notes](../notes/process.md)), for example
  `centre_position_is_symmetric` and `orbit_cue_changes_over_time`, whose file
  is no longer named after the fixture (`spatial_chain.rs`).
- **One name, two tests:** `automatic_selection_reports_what_it_tried`,
  `messages_name_the_specific_problem`, `the_seam_is_also_usable_generically`,
  `placeholder_compatibility_is_refused`, `sweep_removes_dead_entities`,
  `the_entry_points_answer_zero_until_a_source_is_installed` and
  `a_device_outlives_the_instance_that_made_it` (the null backend's and the seam
  suite's: one obligation, so the shared name may be right).
- **Fixed sleeps:** latency tests in `crcbl-net`'s `condition.rs` sleep past a
  wall-clock delay, although `ConditionSimulator::with_clock` takes a
  `ManualClock`: move them to it. The frame-poll rule in the process notes is
  prose that nothing checks.
- **Nothing checks the pure/device split:** a new `crcbl-mtl` or `crcbl-dx12`
  test that opens a device and forgets `#[ignore]` fails only on a runner
  without the hardware, and one that keeps `#[ignore]` without needing a device
  is never noticed.
- **`cargo test -p crcbl-vk --lib` deadlocks** (nextest, which CI runs, does
  not): `loader.rs`'s tests share the process-wide `LOADER` lock, and
  `shared_calls_do_not_wait_for_each_other` holds a shared guard while another
  thread asks again, so a queued writer blocks both. Give the tests a lock of
  their own.
- `mesh.png` is compared by `crcbl`'s `mesh_e2e` and by `crcbl-vk`'s `vk_e2e`,
  so a bless is last-writer-wins.
