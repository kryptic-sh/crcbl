//! Settings sources, video sections, knobs and saves.

use super::*;

/// **The section the bundle opened with reaches its renderer in
/// [`Loop::new`], before the first frame.**
///
/// The bug this guards: a bundle builds its renderer from
/// [`GpuContext::effect_request`], which carries the effects and the
/// antialiasing tier, so `--set engine.video.render_scale=0.75` and a
/// settings file's anisotropy were read and then never applied until a
/// console write happened to resend the section. No frame is stepped, so a
/// loop that applied it lazily on its first frame fails here too.
#[test]
fn the_start_up_video_section_reaches_the_bundle_before_the_first_frame() {
    let video = crate::settings::VideoSettings {
        render_scale: 0.75,
        anisotropic_filtering: 4.0,
        ..crate::settings::VideoSettings::unrestricted()
    };
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let engine: Loop<_, FakeGame> = Loop::new(
        Booted {
            shell: Box::new(shell),
            window,
            gpu: FakeGpu {
                video,
                ..FakeGpu::at((640, 480))
            },
            clock_source: Clock::new(true),
            events: 0,
        },
        FakeGame::default(),
        hosted_config(Some(1)),
    );
    assert_eq!(engine.gpu.frames, 0, "no frame has run yet");
    assert_eq!(
        engine.gpu.applied_video,
        [video],
        "the start-up `[engine.video]` section did not reach `GameGpu::apply_video`"
    );
}

/// **A process-global knob a sample set after its context opened survives
/// [`Loop::new`].**
///
/// The context applies the section's process-global half while it opens
/// (`SettingsSource::video`), and a sample may override one of those
/// convars from its own command line before handing the bundle over —
/// `sundial --filter box` writes `r_shadow_filter` in its `assemble`. The
/// loop's start-up application is the renderer half only; one that ran the
/// whole of a live write would put the file's filter back. The bundle here
/// holds a real renderer, so the body every sample forwards to is the one
/// under test, and the renderer half is asserted to have arrived beside it.
///
/// A later live write keeps it too, which
/// `a_process_knob_set_after_opening_survives_an_unrelated_live_write`
/// asserts.
#[test]
fn a_process_knob_set_before_the_loop_survives_its_start_up_application() {
    use crcbl_render::shadow::{Filter, filter, r_shadow_filter};

    let _process_video = crate::settings::process_video_test_guard();
    let video = crate::settings::VideoSettings {
        render_scale: 0.75,
        ..crate::settings::VideoSettings::unrestricted()
    };
    assert_ne!(
        video.shadow_filter,
        Filter::Box,
        "the file has to disagree with the sample"
    );
    // What the context did while it opened…
    crate::settings::apply_process_video(&video);
    assert_eq!(filter(), video.shadow_filter);
    // …and what the sample's command line did after.
    r_shadow_filter
        .set(&crcbl_console::Value::Enum(Filter::Box.label()))
        .expect("a filter's label is in its own domain");

    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let engine: Loop<_, FakeGame> = Loop::new(
        Booted {
            shell: Box::new(shell),
            window,
            gpu: FakeGpu {
                video,
                renderer: Some(NullRenderer::new()),
                ..FakeGpu::at((640, 480))
            },
            clock_source: Clock::new(true),
            events: 0,
        },
        FakeGame::default(),
        hosted_config(Some(1)),
    );
    assert_eq!(
        filter(),
        Filter::Box,
        "`Loop::new` put the settings file's shadow filter back over the sample's"
    );
    let held = engine.gpu.renderer.as_ref().expect("the test gave it one");
    assert!(
        (held.renderer.render_scale() - 0.75).abs() < f32::EPSILON,
        "the renderer half of the start-up section did not arrive"
    );
    engine.gpu.destroy().expect("the null renderer tears down");
}

/// **A live write moves the process-global half of the section**, through
/// [`crate::settings::GpuStage`], whether or not the bundle has a renderer.
///
/// The other half of the split the test above guards: the convars are no
/// longer moved by [`crate::settings::apply_video_to`], so a console or
/// options write that reached only the bundle would leave `ssao_slices`
/// written to the file and not in the frame.
#[test]
fn a_live_write_moves_the_process_video_convars() {
    use crate::settings::Stage as _;

    let _process_video = crate::settings::process_video_test_guard();
    let video = crate::settings::VideoSettings {
        ssao_slices: 2,
        ..crate::settings::VideoSettings::unrestricted()
    };
    crate::settings::apply_process_video(&crate::settings::VideoSettings {
        ssao_slices: 3,
        ..video
    });

    let mut gpu = BareGpu(FakeGpu::at((64, 64)));
    assert_eq!(
        crate::settings::GpuStage(&mut gpu).apply_video(&video),
        Err(crate::settings::Unsupported),
        "a bundle with no renderer still says so"
    );
    assert_eq!(crcbl_render::r_ssao_slices.get_i64(), 2);
}

/// **A live write of one `[engine.video]` key does not put the file's
/// value back over a process knob a sample overrode** — and a write of
/// that knob's own key still moves it.
///
/// `sundial --filter box` writes `r_shadow_filter` after its context
/// applied the file's filter. A console `render_scale 0.5` then hands
/// `GpuStage` the whole section, the file's filter included, and the
/// sample's box has to survive it.
#[test]
fn a_process_knob_set_after_opening_survives_an_unrelated_live_write() {
    use crate::settings::Stage as _;
    use crcbl_render::shadow::{Filter, filter, r_shadow_filter};

    let _process_video = crate::settings::process_video_test_guard();
    let file = crate::settings::VideoSettings::unrestricted();
    assert!(
        ![Filter::Box, Filter::Disc].contains(&file.shadow_filter),
        "the file has to disagree with both filters below"
    );
    crate::settings::apply_process_video(&file);
    r_shadow_filter
        .set(&crcbl_console::Value::Enum(Filter::Box.label()))
        .expect("a filter's label is in its own domain");

    let mut gpu = BareGpu(FakeGpu::at((64, 64)));
    let scaled = crate::settings::VideoSettings {
        render_scale: 0.5,
        ssao_slices: 2,
        ..file
    };
    let _ = crate::settings::GpuStage(&mut gpu).apply_video(&scaled);
    assert_eq!(
        filter(),
        Filter::Box,
        "a render-scale write put the file's shadow filter back"
    );
    assert_eq!(
        crcbl_render::r_ssao_slices.get_i64(),
        2,
        "the key that did change still moved"
    );

    let _ = crate::settings::GpuStage(&mut gpu).apply_video(&crate::settings::VideoSettings {
        shadow_filter: Filter::Disc,
        ..scaled
    });
    assert_eq!(
        filter(),
        Filter::Disc,
        "a shadow-filter write did not move it"
    );
}

/// **A settings source hands a game the player's bus gains, and
/// [`SettingsSource::None`] hands it unity.**
///
/// The seam a game reaches audio settings through, and the pair is what
/// makes it a test: a `Source` arm wired to nothing answers unity too, and
/// would pass the second half alone.
///
/// `None` answering unity is what keeps a golden run and a determinism
/// harness off whoever's home directory they execute in — the same reason
/// that arm exists for the video layer.
#[test]
fn a_settings_source_carries_the_players_bus_gains() {
    use crcbl_audio::mixer::Bus;
    use crcbl_store::StorageSource;
    use crcbl_store::settings::SETTINGS_FILE;

    let storage = crcbl_store::MemoryStorage::new();
    storage
        .write(
            std::path::Path::new(SETTINGS_FILE),
            b"[engine.audio]\nmusic_volume = 0.25\n",
        )
        .expect("memory storage accepts every write");

    let read = SettingsSource::Source(&storage).audio_gains("test");
    let music = read
        .into_iter()
        .find(|(bus, _)| *bus == Bus::Music)
        .expect("every bus is answered for")
        .1;
    assert!((music - 0.25).abs() < f32::EPSILON, "read {music}");

    for (bus, gain) in SettingsSource::None.audio_gains("test") {
        assert!(
            (gain - 1.0).abs() < f32::EPSILON,
            "no source must leave {bus:?} at unity, and it reads {gain}"
        );
    }
}

/// **A settings source carries the whole `[engine.video]` section** — the
/// effect bits, antialiasing tier, shadow filter, render scale and
/// anisotropy — and [`SettingsSource::None`] is unrestricted.
///
/// One file setting all of them, because they are read through one stack and
/// a reader that opened it twice — or that let the scale's warning path
/// swallow the bits — would still pass a test for any one alone.
#[test]
fn a_settings_source_carries_the_whole_video_section() {
    use crcbl_store::StorageSource;
    use crcbl_store::settings::SETTINGS_FILE;

    let storage = crcbl_store::MemoryStorage::new();
    let _process_video = crate::settings::process_video_test_guard();
    storage
        .write(
            std::path::Path::new(SETTINGS_FILE),
            b"[engine.video]\nshadows = false\nantialiasing = \"cmaa2\"\n\
              shadow_filter = \"box\"\nrender_scale = 0.5\nanisotropic_filtering = 4\nssao_slices = 2\nssao_blur_passes = 1\nssao_bent_normals = false\n",
        )
        .expect("memory storage accepts every write");

    let read = SettingsSource::Source(&storage).video("test");
    assert_eq!(
        read.effects,
        RenderEffects::all().difference(RenderEffects::SHADOWS)
    );
    assert_eq!(read.antialiasing, Some(crcbl_render::Antialiasing::Cmaa2));
    assert_eq!(read.shadow_filter, crcbl_render::shadow::Filter::Box);
    assert_eq!(
        crcbl_render::shadow::filter(),
        crcbl_render::shadow::Filter::Box,
        "the persisted filter did not reach the process before a renderer could draw"
    );
    assert!((read.render_scale - 0.5).abs() < f32::EPSILON);
    assert!((read.anisotropic_filtering - 4.0).abs() < f32::EPSILON);
    assert_eq!(
        (
            read.ssao_slices,
            read.ssao_blur_passes,
            read.ssao_bent_normals,
        ),
        (2, 1, false),
    );
    assert_eq!(
        (
            crcbl_render::r_ssao_slices.get_i64(),
            crcbl_render::r_ssao_blur_passes.get_i64(),
            crcbl_render::r_ssao_bent_normals.get_bool(),
        ),
        (2, 1, false),
        "the settings must reach the convars before renderer use",
    );

    assert_eq!(
        SettingsSource::None.video("test"),
        VideoSettings::unrestricted(),
        "a run with no source must draw everything at full size",
    );
    assert_eq!(
        VideoSettings::unrestricted().antialiasing,
        None,
        "a run with no source must leave the resolve slot to the view",
    );
}

/// **A source saves where it read, and a headless run saves nowhere.**
///
/// The write half of `a_settings_source_carries_the_whole_video_section`,
/// and the pair is what a settings screen is: it opens the stack this
/// source resolves to, edits it, and hands the same stack back. A `save`
/// that resolved a *second* source — or that quietly persisted for
/// [`SettingsSource::None`] — would put a golden run's settings in whatever
/// home directory it executed in, which is the one thing that arm exists to
/// prevent.
#[test]
fn a_source_saves_where_it_read_and_a_headless_run_saves_nowhere() {
    use crcbl_store::StorageSource;

    let storage = crcbl_store::MemoryStorage::new();
    let source = SettingsSource::Source(&storage);
    let _process_video = crate::settings::process_video_test_guard();

    let mut stack = source.open("test").expect("a source resolves to a stack");
    crate::settings::set_render_scale(&mut stack, 0.5).expect("a fresh layer takes the key");
    assert!(
        source.save("test", &stack).expect("memory storage saves"),
        "a source that resolved a stack must report that it saved it",
    );
    assert!(
        (source.video("test").render_scale - 0.5).abs() < f32::EPSILON,
        "the saved scale did not survive a fresh read of the same storage",
    );

    // The headless arm, against the file the arm above just wrote: a
    // further edit handed to `None` must reach nothing. Checked as bytes
    // rather than as an absent file, because the file is here by now — what
    // is under test is that this save is a no-op, not that no save ever
    // happened.
    let path = std::path::Path::new(SETTINGS_FILE);
    let before = storage.read(path).expect("the save above wrote a file");
    crate::settings::set_render_scale(&mut stack, 0.25).expect("a fresh layer takes the key");
    assert!(
        SettingsSource::None.open("test").is_none(),
        "a headless run must resolve no stack at all",
    );
    assert!(
        !SettingsSource::None
            .save("test", &stack)
            .expect("saving nowhere is not a failure"),
        "a headless run must report that it saved nothing",
    );
    assert_eq!(
        storage.read(path).expect("the file is still there"),
        before,
        "the headless save reached storage it was never given",
    );
}

/// **One engine key through all four layers, as the engine reads it:
/// built-in < game default < player's file < `--set`.**
///
/// Through [`SettingsSource::open_with`] and the engine's own reader, so
/// what is asserted is the scale a renderer would be handed rather than a
/// table lookup. Each layer is taken away in turn, so each of the three
/// orderings is a separate assertion.
#[test]
fn one_engine_key_resolves_built_in_then_game_then_user_then_command_line() {
    use crcbl_store::StorageSource;
    use crcbl_store::settings::LaunchLayers;

    let key = "engine.video.render_scale";
    let game = LaunchLayers::new()
        .with_game_defaults("[engine.video]\nrender_scale = 0.9")
        .expect("a test's own TOML");
    let mut game_and_cli = game.clone();
    game_and_cli
        .set(&format!("{key}=0.7"))
        .expect("a well-formed override");

    let player = crcbl_store::MemoryStorage::new();
    player
        .write(
            std::path::Path::new(SETTINGS_FILE),
            b"[engine.video]\nrender_scale = 0.8\n",
        )
        .expect("memory storage accepts every write");
    let nobody = crcbl_store::MemoryStorage::new();

    let scale = |storage: &crcbl_store::MemoryStorage, launch: &LaunchLayers| {
        let stack = SettingsSource::Source(storage)
            .open_with("test", launch)
            .expect("a source resolves to a stack");
        (crate::settings::render_scale(&stack), stack.layer_of(key))
    };
    use crcbl_store::settings::LayerKind;
    assert_eq!(
        scale(&player, &game_and_cli),
        (0.7, Some(LayerKind::CommandLine))
    );
    assert_eq!(scale(&player, &game), (0.8, Some(LayerKind::User)));
    assert_eq!(scale(&nobody, &game), (0.9, Some(LayerKind::Game)));
    assert_eq!(
        scale(&nobody, &LaunchLayers::new()),
        (1.0, None),
        "nothing set is the engine's own full-size frame"
    );
}

/// **A headless run reads no file and still takes its `--set`**, and with
/// nothing launched it resolves no stack at all, as it always has.
#[test]
fn a_headless_run_layers_its_launch_and_nothing_else() {
    use crcbl_store::settings::LaunchLayers;

    assert!(
        SettingsSource::None
            .open_with("test", &LaunchLayers::new())
            .is_none(),
        "a golden run that passes nothing reads what it always read"
    );
    let mut launch = LaunchLayers::new();
    launch
        .set("engine.video.shadows=false")
        .expect("a well-formed override");
    let stack = SettingsSource::None
        .open_with("test", &launch)
        .expect("an override is a layer to read");
    assert!(
        !crate::settings::video_effects(&stack).contains(RenderEffects::SHADOWS),
        "the override reached the engine's reader"
    );
    assert!(
        !SettingsSource::None
            .save("test", &stack)
            .expect("saving nowhere is not a failure"),
        "and a headless run still saves nowhere"
    );
}

/// **The gains reach the mixer**, and a headless run reads no file.
///
/// The loop this replaced lived in four samples, so what it did was checked
/// nowhere: `audio_gains` had a test for what it *answers*, and nothing
/// held that answer against a mixer. A helper that read the file and then
/// applied nothing would have passed every test in this crate.
///
/// [`SettingsSource::for_run`] is asserted here rather than on its own
/// because what it is for is this call: `true` must not reach the file a
/// developer has in their own config directory, which is a claim about the
/// pair and not about either half.
#[test]
fn the_gains_reach_the_mixer_and_a_headless_run_reads_no_file() {
    use crcbl_audio::mixer::{Bus, Mixer};
    use crcbl_store::StorageSource;
    use crcbl_store::settings::SETTINGS_FILE;

    let storage = crcbl_store::MemoryStorage::new();
    storage
        .write(
            std::path::Path::new(SETTINGS_FILE),
            b"[engine.audio]\nmusic_volume = 0.25\n",
        )
        .expect("memory storage accepts every write");

    let mixer = Mixer::new();
    SettingsSource::Source(&storage).apply_audio_gains("test", &mixer);
    assert!(
        (mixer.bus_gain(Bus::Music) - 0.25).abs() < f32::EPSILON,
        "the music bus reads {}",
        mixer.bus_gain(Bus::Music)
    );
    for bus in Bus::ALL {
        if bus == Bus::Music {
            continue;
        }
        assert!(
            (mixer.bus_gain(bus) - 1.0).abs() < f32::EPSILON,
            "setting the music volume moved {bus:?} to {}",
            mixer.bus_gain(bus)
        );
    }

    let headless = Mixer::new();
    SettingsSource::for_run(true).apply_audio_gains("test", &headless);
    for bus in Bus::ALL {
        assert!(
            (headless.bus_gain(bus) - 1.0).abs() < f32::EPSILON,
            "a headless run must leave {bus:?} at unity, and it reads {}",
            headless.bus_gain(bus)
        );
    }
    assert!(
        matches!(SettingsSource::for_run(false), SettingsSource::Platform),
        "a run with a window reads the player's own settings directory",
    );
}

/// **A run with no settings file to read has nowhere to save to, and says
/// so** rather than reporting a write that went nowhere.
#[test]
fn a_headless_run_refuses_to_save_and_still_writes_its_stack() {
    // The drain moves the process-global video convars, which other tests
    // assert on.
    let _process_video = crate::settings::process_video_test_guard();
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    run_line(&mut engine, "render_scale 0.5");
    run_line(&mut engine, "writeconfig");

    let printed = console_lines(&logs);
    assert!(
        printed
            .iter()
            .any(|line| line.starts_with("render_scale = 0.5")),
        "the write itself was refused: {printed:?}"
    );
    assert!(
        printed.iter().any(|line| line.contains("nowhere to save")),
        "`writeconfig` reported something other than having nowhere to write: {printed:?}"
    );
}
