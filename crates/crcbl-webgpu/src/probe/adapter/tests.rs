use super::shim::{
    __crcbl_web_gpu_probe_adapter_features_hi, __crcbl_web_gpu_probe_adapter_features_lo,
    __crcbl_web_gpu_probe_adapter_max_image_2d, __crcbl_web_gpu_probe_adapter_state,
    __crcbl_web_gpu_probe_adapters,
};
use super::*;
use crate::probe::tests::{deliver, granted, take_frame, text};
use crate::{Command, ReplyWriter};

/// The whole exchange through the exports alone, which is what the browser
/// gate does — with the replayer replaced by a `ReplyWriter`, because a
/// `cargo test` has no `navigator.gpu` and that is the entire reason the
/// browser gate exists.
#[test]
fn the_exports_carry_a_request_out_and_an_adapter_back() {
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_UNASKED);
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_WAITING);

    // The sequence is not on the wire; it is the base plus the position,
    // and this frame holds exactly one command.
    let commands = take_frame();
    assert_eq!(commands, vec![Command::EnumerateAdapters]);

    let info = granted("Cherry MX Blue GPU");
    let mut replies = ReplyWriter::new();
    replies.adapter(0, &info.0, &info.1);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_GRANTED);
    assert_eq!(text(), "Cherry MX Blue GPU");
}
/// **The capabilities reach the page too, not only the name.** This is the
/// half the browser gate corroborates against `navigator.gpu`, so the three
/// exports have to answer the adapter that was granted rather than zeros.
#[test]
fn the_numeric_exports_answer_the_granted_adapters_capabilities() {
    // Nothing granted yet: the documented `0`, which is also why these are
    // read only after `state` said `GRANTED`.
    assert_eq!(__crcbl_web_gpu_probe_adapter_features_lo(), 0);
    assert_eq!(__crcbl_web_gpu_probe_adapter_features_hi(), 0);
    assert_eq!(__crcbl_web_gpu_probe_adapter_max_image_2d(), 0);

    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);
    let info = granted("capable");
    let mut replies = ReplyWriter::new();
    replies.adapter(0, &info.0, &info.1);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_GRANTED);

    let bits = info.1.features.bits();
    assert_eq!(
        u64::from(__crcbl_web_gpu_probe_adapter_features_lo()),
        bits & 0xFFFF_FFFF
    );
    assert_eq!(
        u64::from(__crcbl_web_gpu_probe_adapter_features_hi()),
        bits >> 32
    );
    assert_eq!(
        __crcbl_web_gpu_probe_adapter_max_image_2d(),
        info.1.limits.max_image_2d
    );
}
/// A refusal has no adapter, so the numbers must stay at their "nothing
/// granted" value rather than keeping whatever a previous probe left.
#[test]
fn a_refusal_leaves_the_numeric_exports_at_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);
    let mut replies = ReplyWriter::new();
    replies.no_adapter(0, "no GPU here");
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_REFUSED);
    assert_eq!(__crcbl_web_gpu_probe_adapter_features_lo(), 0);
    assert_eq!(__crcbl_web_gpu_probe_adapter_features_hi(), 0);
    assert_eq!(__crcbl_web_gpu_probe_adapter_max_image_2d(), 0);
}
#[test]
fn a_browser_that_grants_nothing_comes_back_as_a_refusal_with_its_reason() {
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);

    let mut replies = ReplyWriter::new();
    replies.no_adapter(0, "requestAdapter() resolved null");
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_REFUSED);
    assert_eq!(text(), "requestAdapter() resolved null");
}
/// The state a drifted format lands in, and it must not read as a browser
/// without a GPU: those blame opposite halves of the build.
#[test]
fn a_reply_answering_a_command_nobody_asked_is_undecodable_rather_than_refused() {
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);

    let mut replies = ReplyWriter::new();
    let (info, caps) = granted("an answer to nothing");
    replies.adapter(9_999, &info, &caps);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_UNDECODABLE);
    assert!(text().contains("9999"), "{}", text());
}
