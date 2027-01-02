# D3D12 refuses a host signal below a pending one

2027-01-02

`crcbl-dx12`'s `signal_semaphore_impl` compares the host's value with
`SemaphoreEntry::submitted`, the highest value any submission has been given to
signal, not with what the fence holds. So a submission that waits for 1 and
signals 2 on one timeline cannot be opened with the value it waits for: the
host's signal of 1 is refused, and a caller that signals only that leaves the
queue stopped. The same happens when a later submission's signal passes the
awaited value. `crcbl-vk` and `crcbl-mtl` accept both (read from the source, not
run on D3D12).

A fix accepts a value above `GetCompletedValue` and below the lowest signal
still pending, provided that signal cannot fire while the call is made: the
backend has to record each pending signal and whether it is queued behind a wait
only the host can end, on the queue that holds it
(`crates/crcbl-mtl/src/held.rs` has that rule for Metal). `submitted` must not
go down. Its test is the Metal one,
`a_host_value_below_a_held_signal_of_its_own_timeline_releases_the_work`.
