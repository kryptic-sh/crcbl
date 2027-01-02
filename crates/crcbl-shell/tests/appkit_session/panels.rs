//! Panel windows: their level, spaces, frame and transparency.

use crcbl_shell::{
    LogicalSize,
    PanelAnchor,
    PanelDesc,
    PanelKeyboard,
    PanelLayer,
    Shell,
    ShellCaps,
    ShellError,
    WindowDesc,
    WindowRole,
    session_support,
};

use super::harness::wait_for;

/// A bar across the top of the primary screen and an overlay launcher,
/// both hidden: what is asserted is the class, the level, the spaces they
/// join, the frame and the transparency, which AppKit reports for a hidden
/// window as readily as for a shown one.
pub(super) fn panels(shell: &mut Box<dyn Shell>) {
    const BAR: &str = "crcbl appkit session — bar";
    const LAUNCHER: &str = "crcbl appkit session — launcher";
    /// `NSWindowStyleMaskNonactivatingPanel`.
    const NONACTIVATING: usize = 1 << 7;
    /// `NSStatusWindowLevel` and `NSPopUpMenuWindowLevel`, as `NSWindow.h`
    /// documents them.
    const STATUS_LEVEL: isize = 25;
    const POP_UP_MENU_LEVEL: isize = 101;
    /// Every space, stationary in Mission Control, out of window cycling.
    const EVERY_SPACE: usize = (1 << 0) | (1 << 4) | (1 << 6);
    /// `NSWindowCollectionBehaviorFullScreenAuxiliary`.
    const FULL_SCREEN_AUXILIARY: usize = 1 << 8;
    const HEIGHT: f64 = 24.0;

    let caps = shell.caps();
    assert!(caps.contains(ShellCaps::PANEL | ShellCaps::TRANSPARENT));
    assert!(
        !caps.contains(ShellCaps::PANEL_RESERVE),
        "macOS reserves space for nothing but the menu bar and the Dock"
    );
    let primary = shell
        .monitors()
        .iter()
        .find(|monitor| monitor.is_primary)
        .map(|monitor| monitor.id)
        .expect("a primary monitor");
    let bar = shell
        .create_window(&WindowDesc {
            title: BAR,
            size: LogicalSize::new(0.0, HEIGHT),
            visible: false,
            transparent: true,
            role: WindowRole::Panel(PanelDesc {
                monitor: Some(primary),
                anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
                ..PanelDesc::default()
            }),
            ..WindowDesc::default()
        })
        .expect("a panel");
    wait_for(shell, "the bar's first configure", |shell| {
        shell.window_state(bar).ok()?.size()
    });
    let facts = session_support::window_facts(BAR).expect("the bar is readable");
    let visible = session_support::menu_bar_screen_visible_frame().expect("a screen");
    assert_eq!(facts.style_mask & NONACTIVATING, NONACTIVATING, "{facts:?}");
    assert!(!facts.titled, "a panel has no title bar: {facts:?}");
    assert_eq!(facts.level, STATUS_LEVEL, "above the menu bar: {facts:?}");
    assert_eq!(
        facts.collection_behavior & EVERY_SPACE,
        EVERY_SPACE,
        "{facts:?}"
    );
    assert_eq!(
        facts.collection_behavior & FULL_SCREEN_AUXILIARY,
        0,
        "{facts:?}"
    );
    assert!(
        !facts.hides_on_deactivate,
        "a bar that hid whenever its application was not active: {facts:?}"
    );
    assert!(!facts.opaque, "a transparent window: {facts:?}");
    assert!(
        shell.surface_target(bar).expect("a live bar").transparent(),
        "the surface target says the bar is transparent"
    );
    assert!(!facts.can_become_key, "a bar takes no keyboard: {facts:?}");
    assert_eq!(
        [
            facts.frame[0],
            facts.frame[1] + facts.frame[3],
            facts.frame[2],
            facts.frame[3]
        ],
        [visible[0], visible[1] + visible[3], visible[2], HEIGHT],
        "across the top of the visible frame, at its own height: {facts:?}"
    );

    // lyr's bar on reload: taller, an overlay, and clickable into, in place.
    const TALLER: f64 = 40.0;
    let reloaded = PanelDesc {
        monitor: Some(primary),
        layer: PanelLayer::Overlay,
        anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
        keyboard: PanelKeyboard::OnDemand,
        ..PanelDesc::default()
    };
    shell
        .set_panel(bar, LogicalSize::new(0.0, TALLER), &reloaded)
        .expect("set_panel");
    wait_for(shell, "the bar's resize to its new height", |shell| {
        let state = shell.window_state(bar).ok()?;
        (state.size()?.height
            == LogicalSize::new(0.0, TALLER)
                .to_physical(state.scale_factor()?)
                .height)
            .then_some(())
    });
    let facts = session_support::window_facts(BAR).expect("the bar is readable");
    assert_eq!(
        [facts.frame[1] + facts.frame[3], facts.frame[3]],
        [visible[1] + visible[3], TALLER],
        "still against the top, at its new height: {facts:?}"
    );
    assert_eq!(facts.level, POP_UP_MENU_LEVEL, "an overlay now: {facts:?}");
    assert!(
        facts.can_become_key,
        "an on-demand bar can take the keyboard: {facts:?}"
    );
    let renamed = PanelDesc {
        namespace: "renamed",
        ..reloaded
    };
    assert!(
        matches!(
            shell.set_panel(bar, LogicalSize::new(0.0, TALLER), &renamed),
            Err(ShellError::InvalidDescriptor(_))
        ),
        "a panel's namespace is fixed"
    );
    shell.destroy_window(bar).expect("destroy the bar");

    let launcher = shell
        .create_window(&WindowDesc {
            title: LAUNCHER,
            size: LogicalSize::new(400.0, 300.0),
            visible: false,
            role: WindowRole::Panel(PanelDesc {
                layer: PanelLayer::Overlay,
                keyboard: PanelKeyboard::Exclusive,
                ..PanelDesc::default()
            }),
            ..WindowDesc::default()
        })
        .expect("a panel");
    wait_for(shell, "the launcher's first configure", |shell| {
        shell.window_state(launcher).ok()?.size()
    });
    let facts = session_support::window_facts(LAUNCHER).expect("the launcher is readable");
    assert_eq!(facts.level, POP_UP_MENU_LEVEL, "{facts:?}");
    assert_eq!(
        facts.collection_behavior & FULL_SCREEN_AUXILIARY,
        FULL_SCREEN_AUXILIARY,
        "an overlay may join a full-screen window's space: {facts:?}"
    );
    assert!(
        facts.can_become_key,
        "a launcher takes the keyboard: {facts:?}"
    );
    assert!(facts.opaque, "not asked to be transparent: {facts:?}");
    assert!(
        !shell
            .surface_target(launcher)
            .expect("a live launcher")
            .transparent(),
        "nor does its surface target say so"
    );
    assert_eq!(facts.content_points, [400.0, 300.0], "{facts:?}");
    shell
        .destroy_window(launcher)
        .expect("destroy the launcher");
    println!("crcbl appkit session: a bar and a launcher are panels at their levels");
}
