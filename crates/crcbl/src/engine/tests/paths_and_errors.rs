//! Error types, path selection and their diagnostics.

use super::*;

/// **Forcing a path withholds exactly the flags that select a better one**,
/// and the device that set opens then selects the forced path.
///
/// Two observables rather than one, because either alone passes a plausible
/// wrong answer: the selector says a removed flag was the *right* flag — a
/// bit taken off the other axis, or one no selector reads, both leave a set
/// that still resolves somewhere — and the exact difference says nothing
/// else went with it, which is what a hand-written per-path table gets
/// wrong the moment [`GpuContextDesc::default`] asks for one more flag.
/// `from_features` is the same function a real device's caps go through.
///
/// This is the one copy. It was written out in every sample that takes
/// `--force-geometry`, which is what let the four disagree.
#[test]
fn forcing_a_path_withholds_the_flags_that_select_a_better_one() {
    let unforced = ForcedPaths::default().optional_features();
    assert_eq!(
        GeometryPath::from_features(unforced),
        GeometryPath::MeshShader,
    );
    assert_eq!(
        BindingModel::from_features(unforced),
        BindingModel::Bindless
    );
    assert!(
        unforced.contains(GpuContextDesc::default().optional_features),
        "an unforced run must ask for at least the engine's own set; missing {:?}",
        GpuContextDesc::default()
            .optional_features
            .difference(unforced),
    );
    assert!(
        unforced.contains(Features::TASK_SHADER),
        "the amplification stage is what culls clusters, and a sample that \
         forces a path is asking for the best one completely",
    );

    for (forced, gone) in [
        (
            ForcedPaths {
                geometry: Some(GeometryPath::IndirectCount),
                binding: None,
            },
            Features::MESH_SHADER | Features::TASK_SHADER,
        ),
        (
            ForcedPaths {
                geometry: Some(GeometryPath::IndirectPerBatch),
                binding: None,
            },
            Features::MESH_SHADER | Features::TASK_SHADER | Features::DRAW_INDIRECT_COUNT,
        ),
        (
            ForcedPaths {
                geometry: None,
                binding: Some(BindingModel::ArrayPages),
            },
            Features::DESCRIPTOR_INDEXING,
        ),
        (
            // Both axes at once, which is what `--force-geometry
            // indirect-per-batch --force-binding array-pages` asks for: the
            // browser's shape, on a desktop that has everything.
            ForcedPaths {
                geometry: Some(GeometryPath::IndirectPerBatch),
                binding: Some(BindingModel::ArrayPages),
            },
            Features::MESH_SHADER
                | Features::TASK_SHADER
                | Features::DRAW_INDIRECT_COUNT
                | Features::DESCRIPTOR_INDEXING,
        ),
    ] {
        let asked = forced.optional_features();
        assert_eq!(
            asked,
            unforced.difference(gone),
            "{forced:?} withheld something other than the selector's own inputs",
        );
        if let Some(want) = forced.geometry {
            assert_eq!(
                GeometryPath::from_features(asked),
                want,
                "a device given {asked:?} does not select {want:?}",
            );
        }
        assert_eq!(
            BindingModel::from_features(asked),
            forced.binding.unwrap_or(BindingModel::Bindless),
            "{forced:?} disturbed the binding axis",
        );
    }
}

/// **The `paths` section names the selector and says whether the run forced
/// it.**
///
/// A report that printed the path alone reads identically for a machine with
/// no mesh shaders and a run that turned them off, which is the one
/// distinction rule 12's flag exists to make. Forcing one axis must also
/// leave the other's row alone.
#[test]
fn a_forced_selector_row_is_marked_and_the_other_axis_is_not() {
    let device_chose = DevicePathRows {
        geometry: GeometryPath::IndirectCount,
        binding: BindingModel::ArrayPages,
        lighting: LightingPath::Rasterised,
        forced: ForcedPaths::default(),
    };
    let run_chose = DevicePathRows {
        forced: ForcedPaths {
            geometry: Some(GeometryPath::IndirectCount),
            binding: None,
        },
        ..device_chose
    };
    let rows = |paths: &DevicePathRows| {
        let mut section = crcbl_ui::DebugSection::new("");
        paths.write(&mut section);
        section
            .rows()
            .iter()
            .map(|row| (row.label.to_string(), row.value.to_string()))
            .collect::<Vec<_>>()
    };

    let plain = rows(&device_chose);
    let forced = rows(&run_chose);
    assert_eq!(
        plain,
        vec![
            ("geometry".to_string(), "IndirectCount".to_string()),
            ("binding".to_string(), "ArrayPages".to_string()),
            ("lighting".to_string(), "Rasterised".to_string()),
        ],
    );
    assert_eq!(
        forced[0],
        ("geometry".to_string(), "IndirectCount (forced)".to_string()),
    );
    assert_eq!(
        plain[1..],
        forced[1..],
        "forcing the geometry axis relabelled another row",
    );
    let binding_request = DevicePathRows {
        forced: ForcedPaths {
            geometry: None,
            binding: Some(BindingModel::Bindless),
        },
        ..device_chose
    };
    assert_eq!(
        rows(&binding_request)[1].1,
        "ArrayPages (requested ceiling: Bindless)"
    );
}

/// Stands in for a game's own error type.
#[derive(Debug)]
struct GameError;

impl std::fmt::Display for GameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the server would not bind")
    }
}

impl std::error::Error for GameError {}

/// **The pool overflow says both halves: whose content it was, and what
/// the pool refused.**
///
/// Every 3D sample had written this sentence out for itself, and the
/// failure it reports only ever arrives out of a run that never drew a
/// frame: a message that named the sample and not the capacity — or the
/// capacity and not the sample — sends whoever reads it to the wrong file.
#[test]
fn a_pool_overflow_names_the_sample_and_what_the_pool_said() {
    let error = GpuError::pools(
        "shard's zone",
        &"the instance pool holds 512 and the zone asked for 513",
    );
    let text = error.to_string();
    assert!(
        text.contains("shard's zone does not fit its own pools"),
        "the subject is missing: {text}"
    );
    assert!(
        text.contains("the zone asked for 513"),
        "the pool's own message is missing: {text}"
    );
}

/// **A game's error reaches the report, it is not swallowed by the wrapper.**
///
/// The whole point of the type parameter: five samples each had a `Game`
/// variant, and a `Display` that printed only "game error" — with no
/// `{error}` — would look right in every one of them and tell an operator
/// nothing about why the run died.
#[test]
fn a_wrapped_game_error_still_says_what_the_game_refused() {
    let error: LoopError<GameError> = LoopError::Game(GameError);
    let text = error.to_string();
    assert!(text.contains("game error"), "{text}");
    assert!(
        text.contains("the server would not bind"),
        "the game's own message must survive the wrapper: {text}"
    );
}

/// **The reconfigure cap is quoted from the constant, not written out.**
///
/// A message naming a different number than the loop actually enforces
/// sends whoever reads it looking for a bug at the wrong count.
#[test]
fn the_never_presented_message_names_the_cap_the_loop_enforces() {
    let error: LoopError = LoopError::NeverPresented;
    assert!(
        error
            .to_string()
            .contains(&MAX_CONSECUTIVE_RECONFIGURES.to_string()),
        "{error}"
    );
}

/// **The three engine error types convert with `?`; the game's does not.**
///
/// Asserted here rather than left to the samples' call sites, because a
/// missing `From` is a compile error *there* and this is the crate that
/// owes it. The absent `From<G>` is the deliberate half — see
/// [`LoopError`]'s docs — and is not testable, only compilable.
#[test]
fn the_engines_own_errors_convert_into_the_wrapper() {
    let (mut shell, window) = shell();
    shell.destroy_window(window).expect("the window goes away");
    // A window that is gone: a real ShellError, not a hand-built one.
    let shell_error = shell
        .destroy_window(window)
        .expect_err("destroying it twice is refused");

    let wrapped: LoopError<GameError> = shell_error.into();
    assert!(matches!(wrapped, LoopError::Shell(_)));

    let wrapped: LoopError<GameError> = ConfigureError::TimedOut.into();
    assert!(matches!(wrapped, LoopError::Configure(_)));

    let wrapped: LoopError<GameError> = GpuError::Unusable("no queue").into();
    assert!(matches!(wrapped, LoopError::Gpu(_)));
}
