//! Unit tests for the Wayland backend.

use super::dispatch::decode_state_array;
use super::protocol::cursor_shape::wp_cursor_shape_manager_v1;
use super::protocol::fractional_scale::wp_fractional_scale_manager_v1;
use super::protocol::layer_shell::zwlr_layer_shell_v1;
use super::protocol::pointer_constraints::zwp_pointer_constraints_v1;
use super::protocol::relative_pointer::zwp_relative_pointer_manager_v1;
use super::protocol::text_input::zwp_text_input_manager_v3;
use super::protocol::viewporter::wp_viewporter;
use super::protocol::wayland::{
    wl_compositor,
    wl_keyboard,
    wl_pointer,
    wl_seat,
};
use super::protocol::xdg_decoration::{
    zxdg_decoration_manager_v1,
    zxdg_toplevel_decoration_v1,
};
use super::protocol::xdg_output::zxdg_output_manager_v1;
use super::protocol::xdg_shell::xdg_toplevel;
use super::*;
use crate::{
    DisplayMode,
    MonitorId,
    PhysicalSize,
    PointerMode,
    SizeConstraints,
};
use crcbl_core::input::{
    Keysym,
    ScrollDelta,
};
use crcbl_core::{
    EventTime,
    KeyCode,
};
use std::sync::Arc;

/// A handle to nothing, for the pure-logic tests: `Repeat` stores one and
/// never dereferences it.
fn window_id() -> WindowId {
    let mut pool: Pool<u8> = Pool::new();
    pool.insert(0).cast()
}

#[test]
fn wayland_timestamps_rebase_onto_the_engine_epoch() {
    // The shell was opened 5s after the engine clock started, and the
    // compositor stamps an event 1.25s later still.
    let epoch = 95_000_000_000; // engine epoch, in CLOCK_MONOTONIC nanos
    let now = 101_250_000_000;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the value fits by construction"
    )]
    let stamp = (now / 1_000_000) as u32;
    assert_eq!(
        TimeBase::rebase(epoch, now, stamp),
        EventTime::from_millis(6_250),
        "6.25s after the engine epoch, not 101s after boot"
    );
}

#[test]
fn a_wrapped_timestamp_is_widened_towards_now_not_forwarded_raw() {
    // 49.7 days of uptime: the compositor's 32-bit counter has just
    // wrapped, and the event's low bits are tiny while `now` is huge. A
    // backend that forwarded the raw value would report an event from
    // process start.
    const WRAP: u64 = 1 << 32;
    let now_millis = WRAP + 10;
    let now = now_millis * 1_000_000;
    let epoch = 0;
    assert_eq!(
        TimeBase::rebase(epoch, now, 5),
        EventTime::from_millis(WRAP + 5),
        "the event is 5ms after the wrap, not 5ms after boot"
    );

    // The other side of the wrap: an event stamped just *before* it, read
    // just after. Widening must not push it a whole period into the future.
    let now_millis = WRAP + 3;
    assert_eq!(
        TimeBase::rebase(epoch, now_millis * 1_000_000, u32::MAX),
        EventTime::from_millis(WRAP - 1),
    );
}

#[test]
fn a_timestamp_ahead_of_now_before_the_first_wrap_does_not_underflow() {
    // The whole `time` argument is an unvalidated `u32` off the wire, and on
    // a machine with an uptime under 49.7 days there is no earlier wrap to
    // move a too-large stamp into. Subtracting one anyway panicked in debug
    // and produced ~1.8e19 ms in release — for a hostile compositor, and for
    // an honest one whose event merely ran a few milliseconds ahead of the
    // `CLOCK_MONOTONIC` sample taken here.
    let now = 60_000_000_000; // one minute of uptime, in nanoseconds
    assert_eq!(
        TimeBase::rebase(0, now, u32::MAX),
        EventTime::from_millis(u64::from(u32::MAX)),
        "the only reconstruction that exists is the raw value"
    );
    // The nearby, ordinary case is unaffected.
    assert_eq!(
        TimeBase::rebase(0, now, 60_001),
        EventTime::from_millis(60_001)
    );
}

#[test]
fn timestamps_never_go_negative_when_an_event_predates_the_epoch() {
    // A compositor can stamp an event microseconds before the shell was
    // created. Saturation is the documented answer; `EventTime` is a
    // duration and has no negative values.
    assert_eq!(
        TimeBase::rebase(10_000_000_000, 10_000_000_000, 9_000),
        EventTime::ZERO
    );
}

#[test]
fn events_the_protocol_gives_no_time_for_are_stamped_now_not_zero() {
    // `wl_pointer.enter` and `leave` carry a serial and no timestamp at
    // all. Stamping them with the last frame's time reads as "at process
    // start" before the pointer has ever moved — which is what
    // `EventTime`'s own rule about missing timestamps forbids.
    let base = TimeBase {
        epoch_nanos: ffi::monotonic_nanos().saturating_sub(3_000_000_000),
    };
    let stamped = base.event_time_now();
    assert!(
        stamped >= EventTime::from_millis(2_900),
        "an event with no compositor time is stamped now, got {stamped:?}"
    );
    assert_ne!(stamped, EventTime::ZERO);
}

#[test]
fn the_microsecond_clock_needs_no_wrap_handling_and_keeps_its_precision() {
    // `relative_motion`'s 64-bit microseconds are the more precise of the
    // two clocks a pointer event arrives on, which is why a merged motion
    // event prefers them.
    let base = TimeBase {
        epoch_nanos: 5_000_000_000,
    };
    assert_eq!(
        base.event_time_micros(5_000_500),
        EventTime::from_micros(500),
        "half a millisecond after the epoch, not rounded to zero"
    );
    // A timestamp before the epoch saturates rather than wrapping.
    assert_eq!(base.event_time_micros(1), EventTime::ZERO);
}

#[test]
fn aligning_the_time_base_moves_the_epoch_backwards() {
    // The contract `Shell::align_event_clock` exists for: after alignment,
    // "now" reads as the elapsed time the engine clock reports.
    let mut base = TimeBase::now();
    let before = base.epoch_nanos;
    base.align(Duration::from_secs(2));
    assert!(
        base.epoch_nanos <= before,
        "an epoch two seconds ago is earlier than one taken now"
    );
    assert!(
        before.saturating_sub(base.epoch_nanos) >= 1_900_000_000,
        "the shift is the elapsed time, give or take the call overhead"
    );
}

#[test]
fn repeats_start_after_the_delay_and_then_run_at_the_rate() {
    let mut repeat = Repeat {
        rate: 25,
        delay: 600,
        key: None,
        last_emitted: None,
    };
    let now = 1_000_000_000;
    repeat.start(
        now,
        RepeatKeyRequest {
            window: window_id(),
            scancode: 30,
            key_code: Some(KeyCode::KeyA),
            keysym: Keysym::from_char('a'),
            shortcut_keysym: Keysym::from_char('a'),
        },
    );
    let key = repeat.key.expect("repeat armed");
    assert_eq!(
        key.next_nanos - now,
        600_000_000,
        "the first repeat waits the whole delay"
    );
    assert_eq!(key.interval_nanos, 40_000_000, "25 Hz is 40ms apart");

    // Releasing the key that is repeating stops it; releasing another does
    // not, which is what makes Shift+held-A keep repeating A.
    repeat.stop(31);
    assert!(repeat.key.is_some());
    repeat.stop(30);
    assert!(repeat.key.is_none());
}

/// A `RepeatKeyRequest` for the tests below.
fn repeat_key() -> RepeatKeyRequest {
    RepeatKeyRequest {
        window: window_id(),
        scancode: 30,
        key_code: Some(KeyCode::KeyA),
        keysym: Keysym::from_char('a'),
        shortcut_keysym: Keysym::from_char('a'),
    }
}

/// Nanoseconds as an event time, the stamp the tests below take.
fn at(nanos: u64) -> EventTime {
    EventTime::from_duration(Duration::from_nanos(nanos))
}

/// **A key event after a delivered repeat is never stamped before it.**
/// The race CI's Linux run caught: a repeat due in the millisecond a key
/// was released, emitted before the release was dispatched, stamped at its
/// nanosecond, and then the release at the compositor's truncated
/// millisecond, 26.5 µs earlier.
///
/// Through [`Repeat::take_due`], which is what delivers a repeat, so it
/// goes red if delivering stops remembering the time as surely as if the
/// clamp stops applying it.
#[test]
fn a_key_event_after_a_delivered_repeat_is_never_stamped_before_it() {
    let mut repeat = Repeat {
        rate: 25,
        delay: 600,
        ..Repeat::default()
    };
    repeat.start(911_026_517, repeat_key());
    assert!(repeat.take_due(1_511_000_000, at).is_empty(), "not yet due");
    let due = repeat.take_due(1_511_100_000, at);
    assert_eq!(due, [at(1_511_026_517)], "the first repeat, at the delay");

    let release = at(1_511_000_000);
    assert!(release < due[0], "the truncated millisecond is the earlier");
    assert_eq!(repeat.not_before(release), due[0]);
    let later = at(1_600_000_000);
    assert_eq!(
        repeat.not_before(later),
        later,
        "a later time keeps its own"
    );
}

/// A stall of more than `REPEAT_STALL_INTERVALS` restarts the schedule at
/// now rather than catching up, and within it every interval is emitted.
///
/// `MAX_REPEATS_PER_PUMP` is not asserted: within the stall limit at most
/// one more repeat than the limit's intervals can be due, so the cap never
/// binds, and a test of it would pass whatever the cap was.
#[test]
fn a_stall_restarts_the_schedule_and_a_short_lag_catches_up() {
    let mut repeat = Repeat {
        rate: 25,
        delay: 0,
        ..Repeat::default()
    };
    let interval = 40_000_000;
    repeat.start(0, repeat_key());
    // Within the stall limit: caught up, one repeat per interval.
    let caught_up = repeat.take_due(3 * interval, at);
    assert_eq!(
        caught_up,
        [at(0), at(interval), at(2 * interval), at(3 * interval)]
    );
    // Far past it: one repeat now, not a burst of the backlog.
    let resumed = repeat.take_due(100 * interval, at);
    assert_eq!(resumed, [at(100 * interval)]);
}

#[test]
fn a_zero_rate_disables_repeat_entirely() {
    // `wl_keyboard.repeat_info` defines rate 0 as "no repeat", and a user
    // who turned repeat off in their compositor must not get repeats from
    // us.
    let mut repeat = Repeat {
        rate: 0,
        delay: 300,
        key: None,
        last_emitted: None,
    };
    repeat.start(
        0,
        RepeatKeyRequest {
            window: window_id(),
            scancode: 30,
            key_code: Some(KeyCode::KeyA),
            keysym: Keysym::NONE,
            shortcut_keysym: Keysym::NONE,
        },
    );
    assert!(repeat.key.is_none());
    assert_eq!(repeat.due_at(), None);
}

#[test]
fn value120_accumulates_into_detents_with_the_engine_sign_convention() {
    // One notch of a real wheel, scrolled away from the user: Wayland
    // reports -120 on the vertical axis, and the engine's convention is
    // that away-from-the-user is positive.
    let mut frame = PointerFrame {
        has_axis: true,
        ..PointerFrame::default()
    };
    frame.value120[0] = -120.0;
    assert_eq!(
        frame.scroll(1.0),
        Some(ScrollDelta::Lines { x: 0.0, y: 1.0 })
    );

    // A high-resolution wheel sends fractions of a detent, and they add up
    // across the frame rather than each becoming an event.
    let mut frame = PointerFrame {
        has_axis: true,
        ..PointerFrame::default()
    };
    frame.value120[0] = -30.0;
    frame.value120[0] += -30.0;
    assert_eq!(
        frame.scroll(1.0),
        Some(ScrollDelta::Lines { x: 0.0, y: 0.5 }),
        "two eighth-turns are a quarter of a detent, not two detents"
    );

    // Horizontal lands in `x`, and the sign flips there too.
    let mut frame = PointerFrame {
        has_axis: true,
        ..PointerFrame::default()
    };
    frame.value120[1] = 120.0;
    assert_eq!(
        frame.scroll(1.0),
        Some(ScrollDelta::Lines { x: -1.0, y: 0.0 })
    );
}

#[test]
fn a_wheel_prefers_detents_and_a_touchpad_gets_pixels() {
    // The distinction `ScrollDelta` refuses to collapse. A notched wheel
    // sends both a discrete count and a continuous value; reporting the
    // continuous one would turn a click into whatever number the
    // compositor's scroll-speed setting produced.
    let mut frame = PointerFrame {
        has_axis: true,
        axis_source: Some(wl_pointer::axis_source::WHEEL),
        ..PointerFrame::default()
    };
    frame.value120[0] = -120.0;
    frame.continuous[0] = -15.0;
    assert_eq!(
        frame.scroll(1.0),
        Some(ScrollDelta::Lines { x: 0.0, y: 1.0 })
    );

    // A touchpad sends only the continuous value, and gets pixels — scaled
    // into device pixels, because the wire value is surface-local.
    let frame = PointerFrame {
        has_axis: true,
        axis_source: Some(wl_pointer::axis_source::FINGER),
        continuous: [-13.0, 0.0],
        ..PointerFrame::default()
    };
    assert_eq!(
        frame.scroll(2.0),
        Some(ScrollDelta::Pixels { x: 0.0, y: 26.0 })
    );

    // `axis_discrete` is the pre-version-8 spelling and behaves the same.
    let frame = PointerFrame {
        has_axis: true,
        discrete: [1.0, 0.0],
        ..PointerFrame::default()
    };
    assert_eq!(
        frame.scroll(1.0),
        Some(ScrollDelta::Lines { x: 0.0, y: -1.0 })
    );
}

#[test]
fn an_axis_frame_with_no_movement_produces_no_wheel_event() {
    // `axis_stop` ends a kinetic scroll and carries no delta; emitting a
    // zero-length `Wheel` for it would be one event per touchpad lift.
    let frame = PointerFrame {
        has_axis: true,
        ..PointerFrame::default()
    };
    assert_eq!(frame.scroll(1.0), None);
    assert!(PointerFrame::default().is_empty());
    assert_eq!(PointerFrame::default().scroll(1.0), None);
}

#[test]
fn a_frame_carrying_only_relative_motion_is_not_empty() {
    // The locked-pointer case: no `wl_pointer.motion` arrives at all, and a
    // flush that keyed on absolute motion would drop every aim sample.
    let frame = PointerFrame {
        raw: Some((3.0, -2.0)),
        ..PointerFrame::default()
    };
    assert!(!frame.is_empty());
}

#[test]
fn axis_slots_are_vertical_then_horizontal() {
    assert_eq!(axis_slot(wl_pointer::axis::VERTICAL_SCROLL), Some(0));
    assert_eq!(axis_slot(wl_pointer::axis::HORIZONTAL_SCROLL), Some(1));
    assert_eq!(axis_slot(7), None, "an axis a later version might add");
}

#[test]
fn an_outputs_scale_comes_from_the_logical_size_not_from_wl_output_scale() {
    // The finding `xdg_output` exists to fix. A 1920x1080 output run at
    // 150% reports `wl_output.scale = 2`, because that field is an integer
    // buffer scale and not the desktop's scale. The logical size says 1.5.
    let mut output = Output {
        proxy: 1,
        xdg: ptr::null_mut(),
        global: 1,
        id: MonitorId(1),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        refresh_millihertz: 60_000,
        scale: 2,
        logical_x: 0,
        logical_y: 0,
        logical_width: 1280,
        logical_height: 720,
        name: "HEADLESS-1".to_string(),
        connector: Some("HEADLESS-1".to_string()),
        settled: true,
    };
    assert!((output.scale_factor() - 1.5).abs() < 1e-9);
    let info = output.info(true);
    assert_eq!(
        info.size(),
        PhysicalSize::new(1920, 1080),
        "the size stays the mode, which is what a swapchain is built from"
    );

    // Without xdg_output there is nothing better than the integer.
    output.logical_width = 0;
    assert!((output.scale_factor() - 2.0).abs() < f64::EPSILON);
}

#[test]
fn a_monitors_position_is_scaled_out_of_the_logical_desktop_space() {
    // A second output placed to the right of a 1280-logical-wide first one,
    // itself at 2x. Its logical position is 1280; in its own device pixels
    // that is 2560. Reporting the raw 1280 next to a physical size would
    // put the two monitors on top of each other.
    let output = Output {
        proxy: 2,
        xdg: ptr::null_mut(),
        global: 2,
        id: MonitorId(2),
        x: 1280,
        y: 0,
        width: 3840,
        height: 2160,
        refresh_millihertz: 60_000,
        scale: 2,
        logical_x: 1280,
        logical_y: 0,
        logical_width: 1920,
        logical_height: 1080,
        name: "DP-2".to_string(),
        connector: Some("DP-2".to_string()),
        settled: true,
    };
    assert_eq!(output.info(false).bounds.x, 2560);
    assert_eq!(output.info(false).bounds.y, 0);
    assert_eq!(output.info(false).work_area, output.info(false).bounds);
}

/// A compositor that never sent `wl_output.name` leaves the placeholder
/// as the name and no connector, so nothing matches `wl-output-N` against
/// another protocol's view of the output.
#[test]
fn an_output_without_wl_output_name_has_no_connector() {
    let output = Output {
        proxy: 3,
        xdg: ptr::null_mut(),
        global: 3,
        id: MonitorId(3),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        refresh_millihertz: 60_000,
        scale: 1,
        logical_x: 0,
        logical_y: 0,
        logical_width: 0,
        logical_height: 0,
        name: "wl-output-3".to_string(),
        connector: None,
        settled: true,
    };
    let info = output.info(true);
    assert_eq!(info.name, "wl-output-3");
    assert_eq!(info.connector, None);
}

#[test]
fn a_windows_scale_prefers_the_fractional_one() {
    let mut window = test_window();
    window.scale = 2;
    assert!((window.scale_factor() - 2.0).abs() < f64::EPSILON);
    // With `fractional-scale-v1` in use the integer scale is not a step
    // on the way: the window stays at 1 until `preferred_scale` says.
    window.fractional_scale = ptr::NonNull::<WlProxy>::dangling().as_ptr();
    window.viewport = ptr::NonNull::<WlProxy>::dangling().as_ptr();
    assert!(window.is_fractional());
    assert!((window.scale_factor() - 1.0).abs() < f64::EPSILON);
    // 150%, in the 1/120ths the protocol reports.
    window.preferred_scale = Some(180);
    assert!((window.scale_factor() - 1.5).abs() < 1e-9);
    // A compositor that sends a nonsense zero falls back rather than
    // dividing the window down to nothing.
    window.preferred_scale = Some(0);
    assert!((window.scale_factor() - 2.0).abs() < f64::EPSILON);
}

#[test]
fn the_toplevel_state_array_decodes_as_native_endian_u32s() {
    // `xdg_toplevel.configure` carries its states as a `wl_array` of
    // `uint32_t`. Reading it a byte at a time — or as big endian — would
    // make "fullscreen" indistinguishable from "maximized", which is
    // exactly the bit `WindowConfiguration::mode` is computed from.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&xdg_toplevel::state::ACTIVATED.to_ne_bytes());
    bytes.extend_from_slice(&xdg_toplevel::state::FULLSCREEN.to_ne_bytes());
    assert_eq!(
        decode_state_array(&bytes),
        vec![
            xdg_toplevel::state::ACTIVATED,
            xdg_toplevel::state::FULLSCREEN
        ]
    );
    assert!(decode_state_array(&[]).is_empty());
    // A trailing partial element is dropped rather than read past.
    assert_eq!(decode_state_array(&[1, 0, 0, 0, 9]).len(), 1);
}

#[test]
fn the_protocol_descriptors_carry_the_names_the_registry_advertises() {
    // A sanity check that the generated code is wired to the right
    // interfaces at all: `bind_global` matches on these strings, and a
    // wrong one means a global is silently never bound.
    assert_eq!(wl_compositor::NAME, c"wl_compositor");
    assert_eq!(xdg_wm_base::NAME, c"xdg_wm_base");
    assert_eq!(wl_output::NAME, c"wl_output");
    assert_eq!(wl_seat::NAME, c"wl_seat");
    assert_eq!(zxdg_output_manager_v1::NAME, c"zxdg_output_manager_v1");
    assert_eq!(
        zxdg_decoration_manager_v1::NAME,
        c"zxdg_decoration_manager_v1"
    );
    assert_eq!(
        wp_fractional_scale_manager_v1::NAME,
        c"wp_fractional_scale_manager_v1"
    );
    assert_eq!(wp_viewporter::NAME, c"wp_viewporter");
    assert_eq!(
        zwp_relative_pointer_manager_v1::NAME,
        c"zwp_relative_pointer_manager_v1"
    );
    assert_eq!(
        zwp_pointer_constraints_v1::NAME,
        c"zwp_pointer_constraints_v1"
    );
    assert_eq!(zwlr_layer_shell_v1::NAME, c"zwlr_layer_shell_v1");
    assert_eq!(
        zwp_text_input_manager_v3::NAME,
        c"zwp_text_input_manager_v3"
    );
    assert_eq!(
        wp_cursor_shape_manager_v1::NAME,
        c"wp_cursor_shape_manager_v1"
    );
    assert_eq!(xdg_toplevel::state::FULLSCREEN, 2);
    assert_eq!(wl_output::mode::CURRENT, 1);
    assert_eq!(wl_seat::capability::POINTER, 1);
    assert_eq!(wl_seat::capability::KEYBOARD, 2);
    assert_eq!(wl_keyboard::keymap_format::XKB_V1, 1);
    assert_eq!(zxdg_toplevel_decoration_v1::mode::SERVER_SIDE, 2);
}

#[test]
fn opening_without_a_compositor_fails_cleanly_rather_than_aborting() {
    // The property the whole `dlopen` decision exists for: on a machine
    // with no Wayland session this is an ordinary error the registry can
    // fall through, not a loader failure before `main`.
    //
    // Skipped when the machine *does* have a session, since then the
    // correct behaviour is to succeed — and opening a real connection in a
    // unit test is not this test's job.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return;
    }
    let error = WaylandShell::open().expect_err("no compositor");
    assert!(
        matches!(
            error,
            ShellError::Connect {
                backend: ShellBackend::Wayland,
                ..
            }
        ),
        "{error}"
    );
}

/// A window with no proxies, for the pure-logic tests above.
fn test_window() -> WlWindow {
    WlWindow {
        surface: ptr::null_mut(),
        xdg_surface: ptr::null_mut(),
        toplevel: ptr::null_mut(),
        layer_surface: ptr::null_mut(),
        popup: ptr::null_mut(),
        parent: None,
        placement: None,
        popup_input: None,
        panel: None,
        decoration: ptr::null_mut(),
        fractional_scale: ptr::null_mut(),
        viewport: ptr::null_mut(),
        frame_callback: ptr::null_mut(),
        present: Arc::new(present::WlPresent::new()),
        title: String::new(),
        requested_size: LogicalSize::new(640.0, 480.0),
        requested_mode: DisplayMode::Windowed,
        requested_constraints: SizeConstraints::default(),
        resizable: true,
        configuration: None,
        pending: PendingConfigure::default(),
        outputs: Vec::new(),
        scale: 1,
        preferred_scale: None,
        pointer_mode: PointerMode::Free,
        constraints: Vec::new(),
        cursor: None,
        accept_drops: false,
        transparent: false,
        text_input: text_input::Field::default(),
        focused: false,
        visible: true,
        close_pending: false,
    }
}
