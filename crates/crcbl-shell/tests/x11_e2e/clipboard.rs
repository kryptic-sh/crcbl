//! The selection, in both directions, against the peer client.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::x11_test_support::MAX_PENDING_CLIPBOARD_WRITES;
use crcbl_shell::{
    ClipboardContent,
    ClipboardOffer,
    KeyCode,
    MimeType,
    ShellEvent,
};

use super::harness::{
    SLOWEST_PUMP,
    Session,
    WAIT,
    desc,
    keycode,
};

// ---------------------------------------------------------------------------
// The clipboard
// ---------------------------------------------------------------------------

/// Nobody owns the selection, so the answer is `Empty` — not `Unavailable`,
/// and not a request left outstanding.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn an_unowned_clipboard_answers_empty_immediately() {
    let mut session = Session::open();
    let window = session.window(&desc("clipboard"));
    session.peer.release_clipboard();
    session.pump();
    session.events.clear();

    // Obligation 5 has nothing to hold here: `GetSelectionOwner` is a
    // synchronous question, so the answer is produced on the spot.
    assert!(
        session.shell.clipboard_readable(window),
        "X11 has no focus gate, so the trait's provided default is right"
    );
    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted");
    let (mime, content) = session.clipboard_answer(request);
    assert_eq!(content, ClipboardContent::Empty);
    assert!(
        mime.matches(MimeType::TextUtf8),
        "no peer spelling to report, so the format that was asked for"
    );
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "pump stayed non-blocking: {:?}",
        session.slowest_pump
    );
}

/// A peer's selection is read in one step.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_peer_selection_is_read_and_keeps_the_peers_spelling() {
    let mut session = Session::open();
    let window = session.window(&desc("paste"));
    session
        .peer
        .own_clipboard(&[("UTF8_STRING", b"from the peer")]);
    session.pump();

    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted");
    let (mime, content) = session.clipboard_answer(request);
    assert_eq!(content.text(), Some("from the peer"));
    assert!(mime.matches(MimeType::TextUtf8));
    assert_eq!(
        mime.as_str(),
        "UTF8_STRING",
        "the peer chose the spelling and it survives verbatim"
    );
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "pump stayed non-blocking: {:?}",
        session.slowest_pump
    );
}

/// An `INCR` transfer is reassembled, chunk by chunk, without blocking.
///
/// The classic X11 clipboard iceberg. The peer forces three-byte chunks so the
/// whole state machine runs in milliseconds rather than needing a payload above
/// the server's 256 KiB request limit.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn an_incremental_transfer_is_reassembled() {
    /// Bytes per chunk, which is what makes this 334 chunks rather than one.
    const CHUNK: usize = 3;
    let mut session = Session::open();
    let window = session.window(&desc("incr"));
    let payload: Vec<u8> = (0..1_000u32).map(|byte| (byte % 251) as u8).collect();
    let chunks = payload.len().div_ceil(CHUNK);
    session
        .peer
        .own_clipboard_incrementally(&[("UTF8_STRING", &payload)], CHUNK);

    let before = session.pumps;
    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted");
    let (_, content) = session.clipboard_answer(request);
    assert_eq!(
        content.bytes(),
        Some(&payload[..]),
        "every chunk, in order, and nothing duplicated"
    );

    // That the frame loop never stalled, said without a clock. The peer writes
    // the next chunk only when it is serviced, and it is serviced only at the
    // top of a pump, so a transfer that really did alternate cannot have taken
    // fewer turns than it had chunks — and a backend that blocked waiting for
    // the peer would have finished inside one. This is the same claim the
    // wall-clock bound below makes, in a form that a busy machine cannot
    // falsify in either direction.
    let turns = session.pumps - before;
    assert!(
        turns as usize >= chunks,
        "{chunks} chunks were fed through {turns} pumps; a transfer this size \
         cannot have alternated with the peer in fewer"
    );
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "{chunks} chunks and the frame loop never stalled: {:?}",
        session.slowest_pump
    );
}

/// A peer that takes the selection and then stops answering does not leave the
/// request outstanding forever.
///
/// **The one obligation X11 did not get for free.** There is no descriptor to
/// poll and no protocol event for "the owner gave up", so a deadline is the
/// only thing that can end this — and without it the backend would satisfy
/// obligation 4 for well-behaved peers and violate it for exactly the peers a
/// timeout exists for.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_stalled_transfer_answers_unavailable_rather_than_never() {
    let mut session = Session::open();
    let window = session.window(&desc("stall"));
    session
        .peer
        .own_clipboard_incrementally(&[("UTF8_STRING", b"never finished")], 2);
    session.pump();

    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted");

    // Pump the *shell* only: the peer is alive and owns the selection, and
    // simply never answers. That is a crashed clipboard owner, exactly.
    let stalled_at = Instant::now();
    let deadline = stalled_at + WAIT;
    let before = session.pumps;
    loop {
        let started = Instant::now();
        let events = &mut session.events;
        session.shell.pump(&mut |event| events.push(event));
        session.slowest_pump = session.slowest_pump.max(started.elapsed());
        session.pumps += 1;
        if session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::ClipboardData { .. }))
        {
            break;
        }
        assert!(Instant::now() < deadline, "the read was never answered");
        // A wait far longer than the transfer's deadline, as an editor idling
        // at zero frames per second makes. The backend has to cut it short.
        session.shell.wait_events(Some(Duration::from_secs(30)));
    }
    assert!(
        stalled_at.elapsed() < Duration::from_secs(8),
        "the wait slept through the transfer's deadline: {:?}",
        stalled_at.elapsed()
    );

    let (_, content) = session.clipboard_answer(request);
    assert_eq!(
        content,
        ClipboardContent::Unavailable,
        "there may well be something on the clipboard, which is why this is \
         not Empty"
    );
    // Where the two seconds were spent, said without a clock. A backend that
    // waited for the peer inside `pump` would have answered on the *first* one;
    // this one gave the frame loop back every time and checked the deadline on
    // the way past, which is the only version of obligation 4 an editor can
    // survive.
    assert!(
        session.pumps - before > 1,
        "the deadline was reached across many pumps, not inside one"
    );
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "the wait was bounded but never inside pump: {:?}",
        session.slowest_pump
    );
}

/// We can own the selection, and a peer reads it back — including `TARGETS`.
///
/// Obligation 6 is discharged by never being reached: `clipboard_offer`
/// succeeds on a window that has received no input at all, because X11 has no
/// user-interaction rule for the clipboard. Wayland refuses the same call.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn our_selection_is_readable_by_another_client() {
    let mut session = Session::open();
    let window = session.window(&desc("copy"));
    session.peer.release_clipboard();
    session.pump();

    session
        .shell
        .clipboard_offer(
            window,
            &[
                ClipboardOffer::text("copied from crcbl"),
                ClipboardOffer::ron("(entity: 1)"),
            ],
        )
        .expect("X11 needs no recent user interaction to claim the clipboard");

    session.peer.read_clipboard("TARGETS");
    session.pump_until("the TARGETS reply", |session| session.peer_answered());
    let targets = session
        .peer
        .take_read()
        .expect("answered")
        .expect("targets");
    let targets: Vec<u32> = targets
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    let expected = [
        session.peer.atom("TARGETS"),
        session.peer.atom("UTF8_STRING"),
        session.peer.atom("application/x-crcbl+ron"),
    ];
    for atom in expected {
        assert!(targets.contains(&atom), "{targets:?} is missing {atom}");
    }

    session.peer.read_clipboard("UTF8_STRING");
    session.pump_until("the text", |session| session.peer_answered());
    assert_eq!(
        session.peer.take_read().expect("answered").expect("text"),
        b"copied from crcbl".to_vec()
    );

    session.peer.read_clipboard("application/x-crcbl+ron");
    session.pump_until("the engine format", |session| session.peer_answered());
    assert_eq!(
        session.peer.take_read().expect("answered").expect("ron"),
        b"(entity: 1)".to_vec()
    );

    // A format we never offered is refused rather than answered with the wrong
    // bytes.
    session.peer.read_clipboard("image/png");
    session.pump_until("the refusal", |session| session.peer_answered());
    assert_eq!(session.peer.take_read().expect("answered"), None);
}

/// **A `MULTIPLE` request is answered pair by pair**, with the refusals named.
///
/// ICCCM's batch form: a peer that wants two formats writes an `ATOM_PAIR` list
/// of `(target, property)` on its own window and asks for `MULTIPLE` once,
/// instead of one `ConvertSelection` per target. The owner converts each pair
/// into the property that pair names and replaces the property atom of any pair
/// it could not convert with `None`.
///
/// Three things are asserted, and the third is what stops the first two passing
/// against an owner that ignored the request: both offered formats arrive, in
/// the properties the peer chose rather than in one of the owner's choosing;
/// the list comes back with a `0` in the pair the owner refused and the atoms it
/// did convert intact; and a format never offered leaves its property absent
/// rather than holding something else's bytes.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_multiple_request_is_answered_pair_by_pair() {
    let mut session = Session::open();
    let window = session.window(&desc("batch copy"));
    session.peer.release_clipboard();
    session.pump();

    session
        .shell
        .clipboard_offer(
            window,
            &[
                ClipboardOffer::text("copied from crcbl"),
                ClipboardOffer::ron("(entity: 1)"),
            ],
        )
        .expect("the clipboard is claimable");

    // `MULTIPLE` is advertised, which is how a peer knows to try the batch form
    // at all.
    session.peer.read_clipboard("TARGETS");
    session.pump_until("the TARGETS reply", |session| session.peer_answered());
    let targets = session
        .peer
        .take_read()
        .expect("answered")
        .expect("targets");
    let targets: Vec<u32> = targets
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    assert!(
        targets.contains(&session.peer.atom("MULTIPLE")),
        "an owner that answers MULTIPLE has to advertise it: {targets:?}",
    );

    session.peer.read_clipboard_multiple(&[
        ("UTF8_STRING", "PEER_TEXT"),
        ("application/x-crcbl+ron", "PEER_RON"),
        ("image/png", "PEER_PNG"),
    ]);
    session.pump_until("the MULTIPLE reply", |session| session.peer_answered());
    let list = session
        .peer
        .take_read()
        .expect("answered")
        .expect("the pair list comes back");

    assert_eq!(
        session.peer.own_property("PEER_TEXT"),
        Some(b"copied from crcbl".to_vec()),
        "the text went into the property the peer named",
    );
    assert_eq!(
        session.peer.own_property("PEER_RON"),
        Some(b"(entity: 1)".to_vec()),
        "and so did the engine format, in the same exchange",
    );
    assert_eq!(
        session.peer.own_property("PEER_PNG"),
        None,
        "a format nobody offered leaves its property alone",
    );

    let words: Vec<u32> = list
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    assert_eq!(words.len(), 6, "one pair per target asked for: {words:?}");
    assert_eq!(
        words[1],
        session.peer.atom("PEER_TEXT"),
        "a converted pair keeps its property: {words:?}",
    );
    assert_eq!(
        words[3],
        session.peer.atom("PEER_RON"),
        "and so does the second: {words:?}",
    );
    assert_eq!(
        words[5], 0,
        "the refused pair's property is None, which is how a requestor learns \
         which of its targets it did not get: {words:?}",
    );
}

/// **A requestor cannot make this client hold unboundedly many `INCR`
/// transfers.**
///
/// Every conversion too large for one `ChangeProperty` costs the owner a full
/// copy of the payload, held until the requestor has pulled the last chunk or
/// the transfer idles out — and the *requestor* decides how many to start.
/// `MULTIPLE` is the sharp form: one request, an `ATOM_PAIR` list the peer
/// chose the length of, and one transfer per pair. Without a cap a single
/// foreign client grows this process by (its list length) × (the payload) in
/// one `pump`.
///
/// One pair past `MAX_PENDING_CLIPBOARD_WRITES`, all naming the same oversized
/// target, and three things are asserted about what the *peer* reads back: the
/// pairs within the cap keep their property atoms and deliver the whole
/// selection, concurrently; the pair past it comes back with `None` for its
/// property, which is where ICCCM puts a refusal; and its property is left
/// absent rather than holding an `INCR` header with no transfer behind it,
/// which would be a requestor waiting on chunks that never come.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_requestor_asking_past_the_pending_write_cap_is_refused_rather_than_held() {
    let mut session = Session::open();
    let window = session.window(&desc("write cap"));
    session.peer.release_clipboard();
    session.pump();

    // Comfortably above the 256 KiB a single `ChangeProperty` carries on a
    // server with the usual 64 KiB-word request limit, so every conversion
    // below goes out as `INCR` and each one costs the owner a held copy. A
    // payload that fitted would be written whole and leave nothing pending,
    // which is the case the cap is not about.
    let payload: String = core::iter::repeat_n("crcbl", 60_000).collect();
    session
        .shell
        .clipboard_offer(window, &[ClipboardOffer::text(&payload)])
        .expect("the clipboard is claimable");
    session.pump();

    let properties: Vec<String> = (0..=MAX_PENDING_CLIPBOARD_WRITES)
        .map(|index| format!("PEER_INCR_{index}"))
        .collect();
    let pairs: Vec<(&str, &str)> = properties
        .iter()
        .map(|property| ("UTF8_STRING", property.as_str()))
        .collect();
    assert_eq!(pairs.len(), MAX_PENDING_CLIPBOARD_WRITES + 1);
    session.peer.read_clipboard_multiple(&pairs);
    session.pump_until("the MULTIPLE reply", |session| session.peer_answered());
    let list = session
        .peer
        .take_read()
        .expect("answered")
        .expect("the pair list comes back");
    let words: Vec<u32> = list
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    assert_eq!(
        words.len(),
        2 * pairs.len(),
        "one pair per target asked for: {words:?}",
    );

    for (index, property) in properties
        .iter()
        .enumerate()
        .take(MAX_PENDING_CLIPBOARD_WRITES)
    {
        let atom = session.peer.atom(property);
        assert_eq!(
            words[index * 2 + 1],
            atom,
            "pair {index} is within the cap and must keep its property: {words:?}",
        );
    }

    let refused = MAX_PENDING_CLIPBOARD_WRITES;
    assert_eq!(
        words[refused * 2 + 1],
        0,
        "the pair past the cap is refused in the place ICCCM puts a refusal — \
         a None property atom the requestor reads back — rather than by \
         silence: {words:?}",
    );
    assert_eq!(
        session.peer.own_property(&properties[refused]),
        None,
        "and the refusal wrote nothing at all: an INCR header with no transfer \
         behind it is a requestor waiting for chunks that never come",
    );

    // Within the cap: the whole selection, every time, and all of them in
    // flight at once — which is also the only thing that proves the accepted
    // transfers really did coexist rather than being answered one at a time.
    for property in &properties[..MAX_PENDING_CLIPBOARD_WRITES] {
        session.peer.pull_incremental(property);
    }
    let mut received: Vec<Option<Vec<u8>>> = vec![None; MAX_PENDING_CLIPBOARD_WRITES];
    session.pump_until("every accepted INCR transfer to finish", |session| {
        for (slot, property) in received.iter_mut().zip(&properties) {
            if slot.is_none() {
                *slot = session.peer.take_pull(property);
            }
        }
        received.iter().all(Option::is_some)
    });
    for (index, bytes) in received.iter().enumerate() {
        let bytes = bytes.as_ref().expect("just waited for every one of them");
        assert_eq!(
            bytes.len(),
            payload.len(),
            "transfer {index} is within the cap and must carry the whole \
             selection, got {} of {} bytes",
            bytes.len(),
            payload.len(),
        );
        assert_eq!(
            bytes.as_slice(),
            payload.as_bytes(),
            "transfer {index} came back the right length and the wrong bytes",
        );
    }

    // The cap refuses while the list is full; it does not damage the selection.
    // With the storm drained, an ordinary paste is whole again.
    session.peer.read_clipboard("UTF8_STRING");
    session.pump_until("a paste after the storm cleared", |session| {
        session.peer_answered()
    });
    let after = session
        .peer
        .take_read()
        .expect("answered")
        .expect("the selection is still there");
    assert_eq!(
        after,
        payload.as_bytes(),
        "a refusal at the cap must not cost the selection its contents",
    );
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "the frame loop never stalled feeding nine transfers: {:?}",
        session.slowest_pump
    );
}

/// A payload larger than one request goes out as `INCR`, driven by the peer.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_large_offer_is_sent_incrementally() {
    let mut session = Session::open();
    let window = session.window(&desc("big copy"));
    // Comfortably above the 256 KiB a single `ChangeProperty` can carry on a
    // server with the usual 64 KiB-word request limit.
    let payload: Vec<u8> = (0..600_000u32).map(|byte| (byte % 251) as u8).collect();
    let text =
        String::from_utf8(payload.iter().map(|byte| byte % 26 + b'a').collect()).expect("ascii");
    session
        .shell
        .clipboard_offer(window, &[ClipboardOffer::text(&text)])
        .expect("claim");

    session.peer.read_clipboard("UTF8_STRING");
    let before = session.pumps;
    session.pump_until("the whole INCR transfer", |session| session.peer_answered());
    let received = session.peer.take_read().expect("answered").expect("bytes");
    assert_eq!(received.len(), text.len());
    assert_eq!(received, text.as_bytes());
    // The sending half of the same claim the receiving test makes: the peer
    // pulls each chunk by deleting the property, and it can only do that when
    // it is serviced, so a transfer fed through the frame loop takes a turn per
    // chunk and one fed inside a single `pump` takes exactly one.
    assert!(
        session.pumps - before > 1,
        "the payload went out across many pumps, not inside one"
    );
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "the frame loop never stalled feeding it: {:?}",
        session.slowest_pump
    );
}

/// Pasting our own copy does not deadlock.
///
/// The failure P0.5c predicted would be worse on X11 than on Wayland, and is:
/// the owner half of the conversation arrives as a `SelectionRequest` on the
/// **same connection** the read is waiting on, so any synchronous read is an
/// immediate self-deadlock. Nothing waits, so both halves make progress in one
/// `pump`.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn pasting_our_own_copy_does_not_deadlock() {
    let mut session = Session::open();
    let window = session.window(&desc("self"));
    session
        .shell
        .clipboard_offer(window, &[ClipboardOffer::text("round trip")])
        .expect("claim");

    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted");
    let (_, content) = session.clipboard_answer(request);
    assert_eq!(content.text(), Some("round trip"));
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "owner and requestor alternated inside one loop: {:?}",
        session.slowest_pump
    );

    // A second window in the same process reads it too, which is the editor's
    // real case and the one a blocking implementation cannot survive at all.
    let second = session.window(&desc("self 2"));
    let request = session
        .shell
        .clipboard_request(second, MimeType::TextUtf8)
        .expect("accepted");
    let (_, content) = session.clipboard_answer(request);
    assert_eq!(content.text(), Some("round trip"));
}

/// A self-paste of an oversized offer leaves the pasting window's input alone.
///
/// The `INCR` branch of answering a `SelectionRequest` has to see the
/// requestor delete each chunk, so it selects `PropertyChange` on the
/// requestor's window — and `ChangeWindowAttributes(EVENT_MASK, …)` is a
/// *replace*, not an OR. When both halves of the conversation are this
/// process, the requestor is one of our own windows, which already selects
/// `PropertyChange` (and every other input event) through `WINDOW_EVENT_MASK`:
/// the replace used to strip that window's input forever, permanently. The
/// transfer itself still completed — the same replace was what let the reader
/// see the chunks — so the window went deaf silently instead of the paste
/// failing. The regression this pins down: after the paste, the reader must
/// still receive a key.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_self_paste_of_an_oversized_offer_keeps_the_window_receiving_input() {
    let mut session = Session::open();
    let owner = session.window(&desc("incr owner"));
    let reader = session.window(&desc("incr reader"));
    // Comfortably above the server's 256 KiB request limit, so the offer goes
    // out as `INCR` and `select_property_changes` actually runs. The content
    // is arbitrary; text offers are UTF-8 and the round trip is byte-exact.
    let payload: String = (0..300_000u32)
        .map(|byte| (byte % 251) as u8 as char)
        .collect();

    session
        .shell
        .clipboard_offer(owner, &[ClipboardOffer::text(&payload)])
        .expect("claim");

    let request = session
        .shell
        .clipboard_request(reader, MimeType::TextUtf8)
        .expect("accepted");
    let (_, content) = session.clipboard_answer(request);
    assert_eq!(
        content.bytes(),
        Some(payload.as_bytes()),
        "the INCR transfer completed"
    );

    // The regression: the reader must still hear keys after the paste.
    session.focus(reader);
    session.take_names();
    session.peer.key(keycode::A, true);
    session.pump_until("a key after the oversized self-paste", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    key_code: Some(KeyCode::KeyA),
                    ..
                }
            )
        })
    });
    session.peer.key(keycode::A, false);

    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "the frame loop never stalled during the transfer: {:?}",
        session.slowest_pump
    );
}

/// Releasing the clipboard leaves nobody owning it.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn an_empty_offer_releases_the_selection() {
    let mut session = Session::open();
    let window = session.window(&desc("release"));
    session
        .shell
        .clipboard_offer(window, &[ClipboardOffer::text("temporary")])
        .expect("claim");
    session.pump();

    session.shell.clipboard_offer(window, &[]).expect("release");
    session.pump();

    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted");
    let (_, content) = session.clipboard_answer(request);
    assert_eq!(
        content,
        ClipboardContent::Empty,
        "nobody owns the selection any more"
    );
}

impl Session {
    /// Whether the peer's outstanding read has been answered.
    fn peer_answered(&self) -> bool {
        self.peer.has_answer()
    }
}
