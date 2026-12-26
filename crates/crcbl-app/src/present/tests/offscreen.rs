//! An offscreen presenter: acquire, present and tear down with no window.

use super::*;

/// **An offscreen presenter acquires, presents and tears down like a
/// windowed one**, with no shell at all.
#[test]
fn an_offscreen_presenter_presents_with_no_window() {
    use crcbl_hal::CommandEncoderDesc;

    let mut gpu = Presenter::open_offscreen(
        (64, 32),
        &PresenterDesc {
            label: "offscreen presenter test",
            backend: Some(GpuBackend::Null),
            ..PresenterDesc::default()
        },
    )
    .expect("the null backend opens everywhere");
    let acquired = gpu
        .acquire()
        .expect("acquire")
        .expect("an offscreen ring never goes out of date");
    assert_eq!(acquired.extent, (64, 32));
    let encoder = gpu.device().create_command_encoder(&CommandEncoderDesc {
        label: Some("offscreen presenter test"),
        queue: gpu.queue(),
    });
    let command_buffer = encoder.finish().expect("an empty command buffer");
    assert_eq!(
        gpu.submit_and_present(&acquired, command_buffer)
            .expect("present"),
        FrameOutcome::Presented
    );
    gpu.destroy().expect("teardown");
}
