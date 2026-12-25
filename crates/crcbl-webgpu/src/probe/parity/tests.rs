use super::shim::{
    __crcbl_web_gpu_probe_parity, __crcbl_web_gpu_probe_parity_checked,
    __crcbl_web_gpu_probe_parity_failures_len, __crcbl_web_gpu_probe_parity_failures_ptr,
    __crcbl_web_gpu_probe_parity_held, __crcbl_web_gpu_probe_parity_report_len,
    __crcbl_web_gpu_probe_parity_report_ptr,
};
use super::*;
use crate::probe::tests::open_device;

/// The matrix the last `parity` call left, read the way JS reads it.
fn parity_report() -> String {
    let len = __crcbl_web_gpu_probe_parity_report_len() as usize;
    let ptr = __crcbl_web_gpu_probe_parity_report_ptr();
    assert!(
        !ptr.is_null(),
        "the probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `ParityReport::report`, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's report is a Rust String")
}

/// The disagreements the last `parity` call left, read the same way.
fn parity_failures() -> String {
    let len = __crcbl_web_gpu_probe_parity_failures_len() as usize;
    let ptr = __crcbl_web_gpu_probe_parity_failures_ptr();
    assert!(
        !ptr.is_null(),
        "the probe answered a length with no pointer"
    );
    // SAFETY: as `parity_report`, on `ParityReport::failures`.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's failures are a Rust String")
}

/// **The report cannot pass by walking nothing**, which is the one way a
/// parity check agrees with every list there is.
///
/// The browser group asserts the same three numbers against a real device;
/// this asserts them through the exports with no browser, so the ABI — six
/// symbols and a `PARITY_*` code — is held here rather than only in a gate
/// that needs a GPU. What it deliberately does **not** assert is the verdict:
/// the answers depend on `DIVERGENCES` and on a real device's features, and
/// a native copy of that comparison would be a second place to update.
#[test]
fn the_parity_report_refuses_before_a_device_and_then_walks_every_capability() {
    // Before a device there is nothing to build a `WebGpuDevice` around, and
    // the counts stay zero rather than reporting an empty agreement.
    assert_eq!(__crcbl_web_gpu_probe_parity(), PARITY_NO_DEVICE);
    assert_eq!(__crcbl_web_gpu_probe_parity_checked(), 0);
    assert_eq!(__crcbl_web_gpu_probe_parity_held(), 0);

    open_device();
    let state = __crcbl_web_gpu_probe_parity();
    assert!(
        state == PARITY_MATCHED || state == PARITY_MISMATCHED,
        "a device has opened, so the report must have run; got {state}"
    );
    let checked = __crcbl_web_gpu_probe_parity_checked() as usize;
    assert_eq!(
        checked,
        Capability::ALL.len(),
        "the report walked {checked} of {} capabilities",
        Capability::ALL.len()
    );

    // Every capability is named once, and every verdict is one of the five
    // tokens — a token this test does not know about is a verdict the report
    // learnt to print and nothing learnt to read.
    let report = parity_report();
    let tokens: Vec<&str> = report.split(' ').collect();
    assert_eq!(tokens.len(), checked, "{report}");
    for capability in Capability::ALL {
        assert!(
            tokens
                .iter()
                .any(|token| token.starts_with(&format!("{}=", capability.name()))),
            "{capability} is missing from the matrix: {report}"
        );
    }
    for token in &tokens {
        let (_, verdict) = token.split_once('=').expect("every token is name=verdict");
        assert!(
            matches!(
                verdict,
                "yes"
                    | "yes:STALE-ROW"
                    | "no:reviewed"
                    | "no:UNREVIEWED"
                    | "no:FALSE-DEVICE-GATE"
                    | "unprovable-here"
            ),
            "unknown verdict token {token:?} in {report}"
        );
    }

    // `held` is the settled count, and it is what stops an all-`unprovable`
    // run reading as a pass. This device reports only `Features::COMPUTE`, so
    // the two feature-gated capabilities are unprovable and the rest are not.
    let held = __crcbl_web_gpu_probe_parity_held() as usize;
    let unprovable = tokens
        .iter()
        .filter(|token| token.ends_with("=unprovable-here"))
        .count();
    assert_eq!(held, checked - unprovable, "{report}");
    assert!(
        held > 0,
        "nothing was settled, so the report asserted nothing"
    );

    // The failures text and the verdict agree — one of them alone would let a
    // mismatch print as a pass, or a pass print a message.
    let failures = parity_failures();
    assert_eq!(
        failures.is_empty(),
        state == PARITY_MATCHED,
        "state {state} against failures {failures:?}"
    );
}
