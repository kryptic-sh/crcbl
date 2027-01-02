use super::*;

fn semaphore(bits: u64) -> SemaphoreHandle {
    SemaphoreHandle::from_bits(bits).expect("a non-zero generation")
}

fn gate(semaphore: SemaphoreHandle, value: u64) -> Gate {
    Gate { semaphore, value }
}

fn held(queue: &mut HeldQueue<&'static str>, work: &'static str, gates: &[Gate]) -> u64 {
    let ticket = queue.ticket();
    queue.hold(ticket, gates.to_vec(), work);
    ticket
}

#[test]
fn a_signal_releases_only_the_gates_it_reaches_in_queue_order() {
    let (first, second) = (semaphore(1 << 32), semaphore((1 << 32) | 1));
    let mut queue = HeldQueue::default();
    held(&mut queue, "one", &[gate(first, 2)]);
    held(&mut queue, "other", &[gate(second, 1)]);
    held(&mut queue, "two", &[gate(first, 3)]);

    assert!(queue.open(first, 1).is_empty(), "1 reaches neither 2 nor 3");
    assert_eq!(queue.open(first, 3), ["one", "two"]);
    assert!(queue.waits_on(second));
    assert!(!queue.waits_on(first));
    assert_eq!(queue.open(second, 1), ["other"]);
    assert!(queue.is_empty());
}

#[test]
fn a_submission_with_two_gates_waits_for_both() {
    let (first, second) = (semaphore(1 << 32), semaphore((1 << 32) | 1));
    let mut queue = HeldQueue::default();
    held(&mut queue, "both", &[gate(first, 1), gate(second, 1)]);

    assert!(queue.open(first, 1).is_empty());
    assert_eq!(queue.open(second, 1), ["both"]);
}

#[test]
fn a_held_submission_blocks_itself_and_everything_queued_after_it() {
    let shut = semaphore(1 << 32);
    let mut queue = HeldQueue::default();
    let before = queue.ticket();
    let itself = held(&mut queue, "held", &[gate(shut, 1)]);
    let after = queue.ticket();

    assert!(!queue.blocks(before));
    assert!(queue.blocks(itself));
    assert!(queue.blocks(after));
    assert!(queue.any(|work| *work == "held"));

    assert_eq!(queue.take_all(), ["held"]);
    assert!(!queue.blocks(after));
    assert!(!queue.any(|_| true));
}

#[test]
fn a_host_value_above_the_floor_is_accepted_whatever_is_pending() {
    let mut queue = HeldQueue::<&str>::default();
    let running = queue.ticket();

    assert!(queue.host_may_signal(3, 2, 0, None));
    assert!(queue.host_may_signal(3, 2, 0, Some((2, running))));
}

#[test]
fn a_host_value_below_a_blocked_signal_is_accepted() {
    let shut = semaphore(1 << 32);
    let mut queue = HeldQueue::default();
    let own = held(&mut queue, "held", &[gate(shut, 1)]);
    let later = queue.ticket();

    assert!(queue.host_may_signal(1, 2, 0, Some((2, own))));
    assert!(queue.host_may_signal(1, 2, 0, Some((2, later))));
    // A second step towards the same pending signal.
    assert!(queue.host_may_signal(2, 3, 1, Some((3, own))));
}

#[test]
fn a_host_value_that_a_pending_signal_does_not_allow_is_refused() {
    let shut = semaphore(1 << 32);
    let mut queue = HeldQueue::default();
    let running = queue.ticket();
    let own = held(&mut queue, "held", &[gate(shut, 1)]);

    assert!(
        !queue.host_may_signal(1, 3, 0, Some((2, running))),
        "the signal ahead of the held work may fire at any moment"
    );
    assert!(
        !queue.host_may_signal(2, 2, 0, Some((2, own))),
        "not below it"
    );
    assert!(
        !queue.host_may_signal(1, 2, 1, Some((2, own))),
        "not forwards"
    );
    assert!(!queue.host_may_signal(1, 2, 0, None), "nothing pending");

    assert_eq!(queue.open(shut, 1), ["held"]);
    assert!(
        !queue.host_may_signal(1, 2, 0, Some((2, own))),
        "released, so it may fire"
    );
}
