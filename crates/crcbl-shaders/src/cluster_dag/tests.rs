use super::codec::{MAGIC, check_indices_are_in_range};
use super::*;
use crate::meshlet::{ClusterBounds, Meshlet};

/// How many pixels one unit of length subtends one unit from the eye, for
/// the frames this workspace's goldens are drawn at: a 192-pixel-high
/// viewport at a 60-degree vertical field of view.
///
/// Written as a literal rather than `0.5 * 192.0 / (PI / 6.0).tan()` because
/// `tanf` is not correctly rounded and differs in the last place between
/// libms — the same argument [`crate::dunes`] makes about `sinf` — and the
/// counts below are pinned by equality.
const PIXELS_PER_UNIT: f32 = 166.0;

/// Every threshold at which a cut changes, plus one past the last, so a
/// sweep visits every distinct cut a global error budget admits.
fn every_threshold(dag: &ClusterDag) -> Vec<f32> {
    let mut errors: Vec<f32> = dag
        .levels
        .iter()
        .flat_map(|level| level.errors.iter().copied())
        .collect();
    errors.sort_by(f32::total_cmp);
    errors.dedup();
    let last = *errors.last().expect("level 0 has clusters");
    errors
        .windows(2)
        .map(|pair| 0.5 * (pair[0] + pair[1]))
        .chain([last + 1.0])
        .collect()
}

/// The committed artifact is exactly what this codec writes: decoding it and
/// encoding the result reproduces the file byte for byte.
///
/// This is the half of the arrangement that runs with no `crcbl-scene` in
/// sight. `tools/cook-clusters.rs --check` is the other half and the one
/// that can tell whether the *builder* still produces it; this one catches a
/// decoder that reads the file into something else and hands it on.
#[test]
fn the_committed_artifact_round_trips_through_the_codec() {
    let dag = dunes_dag();
    assert!(
        dag.levels.len() > 3,
        "a DAG of {} levels proves little",
        dag.levels.len()
    );
    assert_eq!(
        dag.to_bytes(),
        include_bytes!("../../clusters/dunes.dag"),
        "the committed bytes are not what this codec writes for what it read"
    );
    assert_eq!(
        dag.levels[0].positions,
        dunes::positions(),
        "level 0 is the model"
    );
}

/// Every level's clusters describe triangles over that level's own
/// positions, and level 0's are the model's own triangles.
///
/// An offset short by one cluster, a corner run that restarted in the wrong
/// place, or a run length read off the wrong field each survive a
/// byte-comparison against a file written with the same mistake, and none
/// of them survive this.
#[test]
fn every_level_decodes_to_triangles_over_its_own_positions() {
    let dag = dunes_dag();
    for (depth, level) in dag.levels.iter().enumerate() {
        let mut triangles = 0usize;
        for cluster in 0..level.clusters.clusters.len() {
            for face in cluster_triangles(&level.clusters, cluster) {
                assert!(
                    face.iter()
                        .all(|&index| (index as usize) < level.positions.len()),
                    "level {depth} cluster {cluster} names a vertex the level does not have"
                );
                assert!(
                    face[0] != face[1] && face[1] != face[2] && face[0] != face[2],
                    "level {depth} cluster {cluster} has a degenerate triangle {face:?}"
                );
                triangles += 1;
            }
        }
        assert_eq!(
            triangles,
            level
                .clusters
                .clusters
                .iter()
                .map(|cluster| cluster.triangle_count as usize)
                .sum::<usize>(),
            "level {depth} decoded a different number of triangles than its clusters claim"
        );
        assert_eq!(level.errors.len(), level.clusters.clusters.len());
        assert_eq!(level.bounds.len(), level.clusters.clusters.len());
    }

    // Level 0 is the model's own triangles, permuted into cluster order.
    let mut decoded: Vec<[u32; 3]> = (0..dag.levels[0].clusters.clusters.len())
        .flat_map(|cluster| cluster_triangles(&dag.levels[0].clusters, cluster))
        .collect();
    let mut expected: Vec<[u32; 3]> = dunes::indices()
        .as_chunks::<3>()
        .0
        .iter()
        .map(|face| [face[0], face[1], face[2]])
        .collect();
    decoded.sort_unstable();
    expected.sort_unstable();
    assert_eq!(
        decoded, expected,
        "level 0 is not the dunes patch's triangles"
    );
}

/// **The DAG gets coarser at every level**, which every other invariant here
/// is satisfied by a builder that never simplified at all.
#[test]
fn the_dag_gets_coarser_at_every_level() {
    let dag = dunes_dag();
    let triangles: Vec<u32> = dag
        .levels
        .iter()
        .map(|level| {
            level
                .clusters
                .clusters
                .iter()
                .map(|cluster| cluster.triangle_count)
                .sum()
        })
        .collect();
    let clusters: Vec<usize> = dag
        .levels
        .iter()
        .map(|level| level.clusters.clusters.len())
        .collect();
    for pair in triangles.windows(2) {
        assert!(pair[1] < pair[0], "triangles {triangles:?} do not shrink");
    }
    for pair in clusters.windows(2) {
        assert!(pair[1] < pair[0], "clusters {clusters:?} do not shrink");
    }
}

/// **Error never decreases up the DAG, and every cluster a group produced
/// carries that group's number.**
///
/// Monotonic error is what makes a cut well defined: along the groups
/// covering any one region the errors never fall, so the descent's test
/// holds at exactly one of them. Lose it and a cluster can be drawn while an
/// ancestor covering it is drawn too, which is an overlap rather than a cut.
#[test]
fn the_error_never_decreases_up_the_dag() {
    let dag = dunes_dag();
    assert!(
        dag.levels[0].errors.iter().all(|&error| error == 0.0),
        "level 0 is the base mesh untouched and must read zero"
    );
    let mut groups = 0usize;
    for (depth, level) in dag.levels.iter().enumerate() {
        for (index, group) in level.groups.iter().enumerate() {
            assert!(
                !group.children.is_empty(),
                "level {depth} group {index} is empty"
            );
            assert!(
                !group.parents.is_empty(),
                "level {depth} group {index} produced nothing"
            );
            for &child in &group.children {
                assert!(
                    group.error >= level.errors[child as usize],
                    "level {depth} group {index} costs {} and its child {child} already \
                     cost {}",
                    group.error,
                    level.errors[child as usize]
                );
            }
            for &parent in &group.parents {
                assert_eq!(
                    dag.levels[depth + 1].errors[parent as usize],
                    group.error,
                    "level {depth} group {index}'s parent {parent} carries an error \
                     that is not the group's"
                );
                assert_eq!(
                    dag.levels[depth + 1].bounds[parent as usize],
                    group.bounds,
                    "level {depth} group {index}'s parent {parent} carries a sphere \
                     that is not the group's"
                );
            }
            groups += 1;
        }
    }
    assert!(groups > 0, "no group was checked, so nothing was");
}

/// **A group's sphere contains every sphere below it**, which is what
/// carries monotone stored error into monotone *projected* error.
///
/// A containing sphere is never further from any eye than one inside it, so
/// `error / distance` rises up the DAG for every eye there is and the
/// descent has one stopping point per branch whatever the camera does.
/// Without it a closer group can project larger from a smaller error, and
/// the cut stops being a cut.
#[test]
fn a_group_sphere_contains_every_sphere_below_it() {
    let dag = dunes_dag();
    let mut checked = 0usize;
    for (depth, level) in dag.levels.iter().enumerate() {
        for (index, group) in level.groups.iter().enumerate() {
            for &child in &group.children {
                assert!(
                    group.bounds.contains(level.bounds[child as usize]),
                    "level {depth} group {index}'s sphere {:?} does not contain its \
                     child {child}'s {:?}",
                    group.bounds,
                    level.bounds[child as usize]
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no containment was checked");
}

/// **Every cut a global error budget admits is a crack-free cover of the
/// surface**, over a sweep that visits each distinct one.
#[test]
fn every_error_budget_draws_a_crack_free_cut() {
    let dag = dunes_dag();
    let thresholds = every_threshold(&dag);
    assert!(
        thresholds.len() > 3,
        "a sweep of {thresholds:?} visits too few cuts"
    );

    let mut mixed = 0usize;
    for threshold in &thresholds {
        let drawn = dag.cut_from(&dag.states(|group| *threshold < group.error));
        let interfaces = dag
            .check_cover(&drawn)
            .unwrap_or_else(|fault| panic!("a budget of {threshold} draws a cut with {fault}"));
        let levels: BTreeSet<usize> = drawn.iter().map(|at| at.level).collect();
        if levels.len() > 1 {
            mixed += 1;
            assert!(
                interfaces > 0,
                "a cut spanning {levels:?} whose levels never meet is not a mixed cut, \
                 it is two meshes"
            );
        }
    }
    assert!(
        mixed > 0,
        "no error budget drew more than one level, so the sweep never exercised an \
         interface between two"
    );
}

/// **Every camera position draws a crack-free cut**, and most of them draw
/// more than one level.
///
/// This is the projected-error rule an amplification stage will run, which
/// is where a per-cluster distance term would tear a group in half. Running
/// it over the cooked artifact rather than over an in-memory DAG is the
/// point: it is the committed bytes that reach the renderer.
#[test]
fn the_cooked_dag_draws_a_crack_free_cut_from_every_camera() {
    let dag = dunes_dag();

    let (mut mixed, mut cuts) = (0usize, 0usize);
    for eye in EYES {
        for budget in BUDGETS {
            let drawn = dag.cut(eye, PIXELS_PER_UNIT, budget);
            let interfaces = dag.check_cover(&drawn).unwrap_or_else(|fault| {
                panic!("an eye at {eye:?} under {budget} draws a cut with {fault}")
            });
            let levels: BTreeSet<usize> = drawn.iter().map(|at| at.level).collect();
            if levels.len() > 1 {
                mixed += 1;
                assert!(
                    interfaces > 0,
                    "a cut spanning {levels:?} from {eye:?} whose levels never meet is \
                     not a mixed cut, it is two meshes"
                );
            }
            cuts += 1;
        }
    }
    assert_eq!(
        cuts,
        EYES.len() * BUDGETS.len(),
        "the sweep has to have run"
    );
    assert!(
        mixed > cuts / 2,
        "only {mixed} of {cuts} camera cuts held more than one level, so this is \
         mostly re-testing uniform cuts under a new name"
    );
}

/// **The uniform cut's level is the finest level the per-cluster cut
/// draws**, at every eye and every budget of the sweep.
///
/// This is what makes the LOD plan's (`docs/rendering.md`) two granularities
/// one hierarchy and one metric rather than two answers that happen to look
/// alike: the coarse decision is not an approximation of the fine one, it is
/// the fine one's own floor. [`crate::level_select`]'s module docs carry the
/// argument; this runs it over the committed artifact, and `crcbl-vk`'s
/// `the_two_geometry_paths_agree_about_how_fine_the_dunes_patch_is` runs it
/// across two real devices.
///
/// The sweep is asserted to have produced several distinct levels, because
/// a comparison in which both sides always answered zero would pass with
/// neither of them working.
#[test]
fn the_uniform_level_is_the_finest_level_the_per_cluster_cut_draws() {
    let dag = dunes_dag();
    let mut seen = BTreeSet::new();
    for eye in EYES {
        for budget in BUDGETS {
            let drawn = dag.cut(eye, PIXELS_PER_UNIT, budget);
            let finest = drawn
                .iter()
                .map(|at| at.level)
                .min()
                .expect("a cut always draws something");
            let uniform = dag.uniform_level(eye, PIXELS_PER_UNIT, budget);
            assert_eq!(
                uniform, finest,
                "from {eye:?} under {budget} the uniform cut takes level {uniform} and \
                 the per-cluster cut's finest is {finest}"
            );
            seen.insert(uniform);
        }
    }
    assert!(
        seen.len() > 2,
        "the sweep chose {seen:?}, which is too few distinct levels for the equality \
         to have been tested at more than one of them"
    );
}

/// **Every uniform cut is a crack-free cover of the surface**, asserted
/// rather than argued from "it is one whole level".
///
/// The argument is sound — a level's clusters partition the surface, so no
/// two detail levels meet anywhere — but it is an argument about a builder
/// this crate does not run, where [`ClusterDag::check_cover`] is a
/// measurement over the committed bytes. A level whose re-split dropped a
/// triangle passes the argument and fails this.
///
/// The interface count is asserted to be zero for the same reason it is
/// asserted to be positive for a mixed cut: a uniform cut with an interface
/// edge would be one holding two levels, which is not what was drawn.
#[test]
fn every_uniform_cut_is_a_crack_free_cover() {
    let dag = dunes_dag();
    for (level, here) in dag.levels.iter().enumerate() {
        let whole: Vec<ClusterAt> = (0..here.clusters.clusters.len())
            .map(|cluster| ClusterAt { level, cluster })
            .collect();
        let interfaces = dag
            .check_cover(&whole)
            .unwrap_or_else(|fault| panic!("level {level} drawn whole has {fault}"));
        assert_eq!(
            interfaces, 0,
            "level {level} drawn whole reports {interfaces} interface edge(s), so it \
             holds more than one level"
        );
    }
}

/// **The thing per-cluster selection is for**, in numbers: one draw of one
/// mesh whose near end is at a finer level than its far end.
///
/// The distance term is what produces it. A level's stored errors barely
/// vary within the level — the decimator targets a triangle count, so a
/// level's error frontier is flat — and a cut reading them alone would be
/// uniform at every camera. Split the drawn clusters by how far up the patch
/// they sit and the two ends report different levels.
///
/// The histograms are pinned rather than compared loosely, because "the near
/// end is finer" is satisfied by a cut one cluster away from uniform, and
/// that is not the claim.
#[test]
fn a_receding_patch_draws_its_near_end_finer_than_its_far_end() {
    let dag = dunes_dag();
    let eye = EYES[0];
    let drawn = dag.cut(eye, PIXELS_PER_UNIT, MIXING_BUDGET);

    let mut near: BTreeMap<usize, usize> = BTreeMap::new();
    let mut far: BTreeMap<usize, usize> = BTreeMap::new();
    for &ClusterAt { level, cluster } in &drawn {
        let depth = dag.levels[level].clusters.clusters[cluster].bounds.center[2];
        if depth < NEAR_THIRD {
            *near.entry(level).or_default() += 1;
        } else if depth > FAR_THIRD {
            *far.entry(level).or_default() += 1;
        }
    }
    assert_eq!(
        near,
        NEAR_HISTOGRAM.iter().copied().collect::<BTreeMap<_, _>>(),
        "the near third of the patch is not the levels it was cooked to be"
    );
    assert_eq!(
        far,
        FAR_HISTOGRAM.iter().copied().collect::<BTreeMap<_, _>>(),
        "the far third of the patch is not the levels it was cooked to be"
    );
    assert!(
        near.keys().min() < far.keys().min(),
        "the near end {near:?} is not drawn finer than the far end {far:?}"
    );

    // And the two ends are one cut of one mesh, not two pictures.
    let interfaces = dag
        .check_cover(&drawn)
        .unwrap_or_else(|fault| panic!("the mixing budget draws a cut with {fault}"));
    assert!(
        interfaces > 20,
        "only {interfaces} edges have one level on one side and another on the other, \
         which is too few to be the seam between the two ends"
    );
}

/// **The per-cluster encoding is the same rule as the descent**, over every
/// camera and budget the sweep visits.
///
/// [`ClusterDag::cut_from`] walks the DAG level by level with both groups
/// in hand; [`ClusterSelect::is_drawn`] answers for one cluster out of two
/// group indices, which is what a task group has. They are the same
/// statement only while the resolution in
/// [`ClusterDag::selection_records`] put the right group in each half, and
/// the failure that would produce — a container named where a producer
/// belongs — inverts the descent rather than crashing.
#[test]
fn the_per_cluster_records_draw_the_cut_the_descent_does() {
    let dag = dunes_dag();
    let bases: Vec<u32> = (0..dag.levels.len() as u32).collect();
    let records = dag.selection_records(&bases, 0);
    assert_eq!(records.len(), dag.levels.len());
    for (depth, level) in dag.levels.iter().enumerate() {
        assert_eq!(records[depth].len(), level.clusters.clusters.len());
        assert!(
            records[depth]
                .iter()
                .all(|record| record.vertex_base == bases[depth]),
            "level {depth}'s records did not take the base they were given"
        );
        // The level rides in the spare `flags` bits, so this also asserts
        // the two group flags did not land on top of it: `HAS_CONTAINER` is
        // OR-ed into most of these records after the level is packed.
        assert!(
            records[depth]
                .iter()
                .all(|record| record.level() as usize == depth),
            "level {depth}'s records did not carry their own level"
        );
    }

    let mut compared = 0usize;
    for eye in EYES {
        for budget in BUDGETS {
            let expected = dag.cut(eye, PIXELS_PER_UNIT, budget);
            let state = dag.expand(
                eye,
                PIXELS_PER_UNIT,
                LodBudgets::sharp(budget),
                &vec![false; dag.group_count()],
            );
            let mut drawn = Vec::new();
            for (level, here) in records.iter().enumerate() {
                for (cluster, record) in here.iter().enumerate() {
                    if record.is_drawn(&state) {
                        drawn.push(ClusterAt { level, cluster });
                    }
                }
            }
            assert_eq!(
                drawn, expected,
                "the per-cluster records draw a different cut from {eye:?} \
                 under {budget}"
            );
            assert!(!drawn.is_empty(), "an empty cut compares equal to nothing");
            compared += 1;
        }
    }
    assert_eq!(compared, EYES.len() * BUDGETS.len());
}

/// **The cover check refuses a torn cut**, on each of the two ways a cut
/// tears — because a checker that passes whatever it is handed is worse
/// than no checker at all, and every cut this module produces is sound by
/// construction, so nothing else here would ever make it fire.
///
/// Both tears start from a real cut rather than from a fixture: drop one of
/// its clusters and the surface has a hole where that cluster was; draw
/// every cluster twice and every interior edge has four faces on it.
#[test]
fn the_cover_check_refuses_a_torn_cut() {
    let dag = dunes_dag();
    let sound = dag.cut(EYES[0], PIXELS_PER_UNIT, MIXING_BUDGET);
    let interfaces = dag.check_cover(&sound).expect("the real cut is sound");
    assert!(
        interfaces > 0,
        "a mixed cut whose levels never meet would make the tears below \
         untestable"
    );

    let mut holed = sound.clone();
    let dropped = holed.remove(sound.len() / 2);
    let fault = dag
        .check_cover(&holed)
        .expect_err("a cut missing {dropped:?} covers the surface with a hole in it");
    assert!(
        fault.what.contains("hole"),
        "dropping {dropped:?} was reported as {fault}"
    );
    assert!(
        !fault.sample.is_empty(),
        "a fault has to say where: {fault}"
    );
    assert_eq!(
        fault.edges,
        fault.edges.max(fault.sample.len()),
        "the sample cannot be longer than the count it samples"
    );

    let doubled: Vec<ClusterAt> = sound.iter().chain(&sound).copied().collect();
    let fault = dag
        .check_cover(&doubled)
        .expect_err("a cut drawn twice covers the surface twice");
    assert!(
        fault.what.contains("overlapping"),
        "drawing the cut twice was reported as {fault}"
    );

    // And the sound cut still passes, so the two above are about the tears
    // rather than about a checker that refuses everything.
    assert_eq!(dag.check_cover(&sound), Ok(interfaces));
}

/// A DAG whose grouping leaves a cluster uncovered is **refused** rather
/// than encoded, because the encoding has no way to say "not drawn" and
/// would draw that cluster beside the parents covering it.
///
/// The one place [`ClusterDag::cut_from`]'s default and
/// [`ClusterSelect`]'s flags could disagree, closed by the assertion rather
/// than by a comment saying it cannot happen.
#[test]
fn a_grouping_that_misses_a_cluster_is_refused() {
    let mut dag = dunes_dag();
    // Drop one child from one group of level 0, which leaves that cluster
    // in no group at all while every other level stays well formed.
    let orphan = dag.levels[0].groups[0].children.pop().expect("a child");
    let bases = vec![0u32; dag.levels.len()];
    let refusal = std::panic::catch_unwind(|| dag.selection_records(&bases, 0))
        .expect_err("an uncovered cluster has to be refused");
    let message = refusal
        .downcast_ref::<String>()
        .map_or_else(String::new, Clone::clone);
    assert!(
        message.contains(&format!("level 0 cluster {orphan} is in no group")),
        "the refusal must name the cluster, and said {message:?}"
    );
}

/// The eye [`DRIFT_BUDGET`]'s oscillation runs at, `back` units past the
/// patch's near edge.
///
/// [`EYES`]`[0]` with only the distance free, so the one term that moves
/// between two frames of the drift is the one the metric divides by.
fn eye_back(back: f32) -> [f32; 3] {
    [0.0, 4.0, -dunes::DUNES_EXTENT - back]
}

/// The budget the drift is measured under, and how far the hold budget sits
/// below it.
///
/// The ratio is what the renderer ships (`crcbl_render::LOD_HOLD_RATIO`),
/// spelled again here because this crate cannot see that one and the two are
/// tuning rather than a shared contract.
const DRIFT_BUDGET: f32 = 32.0;
const DRIFT_HOLD_RATIO: f32 = 0.8;

/// How many frames the oscillation runs for, and how many of them are on the
/// far side of the boundary.
///
/// Even, so the walk ends where it started and a flip count of one cannot be
/// "it moved once and the sweep stopped".
const DRIFT_FRAMES: usize = 40;

/// The distance at which a uniform cut changes level, bisected rather than
/// written down.
///
/// A boundary is a property of the committed artifact and of
/// [`PIXELS_PER_UNIT`], so a constant here would be a number to re-derive
/// every time either moved. The bracket is [`DRIFT_NEAR`] to [`DRIFT_FAR`],
/// which the assertion below confirms straddles one.
const DRIFT_NEAR: f32 = 2.0;
const DRIFT_FAR: f32 = 1000.0;

/// Half the width of the oscillation, as a fraction of the boundary
/// distance.
///
/// Small enough that the projected error moves by far less than the
/// hysteresis band — that is what makes "the camera drifts across the
/// threshold" the thing under test rather than "the camera leaves the band"
/// — and large enough to survive the bisection's own tolerance, which stops
/// an order of magnitude below it.
const DRIFT_SWING: f32 = 1.0e-3;

/// Where the level a uniform cut selects changes, to within
/// [`DRIFT_SWING`] / 10 of the distance.
fn drift_boundary(dag: &ClusterDag) -> f32 {
    let level = |back: f32| dag.uniform_level(eye_back(back), PIXELS_PER_UNIT, DRIFT_BUDGET);
    let (near, far) = (level(DRIFT_NEAR), level(DRIFT_FAR));
    assert_ne!(
        near, far,
        "the bracket {DRIFT_NEAR}..{DRIFT_FAR} draws one level, so there is no \
         boundary in it to drift across"
    );
    let (mut lo, mut hi) = (DRIFT_NEAR, DRIFT_FAR);
    while hi - lo > lo * DRIFT_SWING / 10.0 {
        let mid = 0.5 * (lo + hi);
        if level(mid) == near {
            lo = mid
        } else {
            hi = mid
        }
    }
    0.5 * (lo + hi)
}

/// The distances one oscillation visits: a square wave straddling `at`,
/// alternating sides every frame so every step is a crossing.
fn drift_path(at: f32) -> Vec<f32> {
    let swing = at * DRIFT_SWING;
    (0..DRIFT_FRAMES)
        .map(|frame| {
            if frame % 2 == 0 {
                at - swing
            } else {
                at + swing
            }
        })
        .collect()
}

/// **A camera oscillating across a threshold settles on one level**, where
/// the same camera under one threshold changes level every frame.
///
/// Hysteresis on the threshold, a switch-up budget that differs from the
/// switch-down one, is what kills boundary flicker. The flicker is the
/// observable and this is it, counted: the camera steps back and forth
/// across the distance at which a uniform cut changes level, by a thousandth
/// of that distance, and the level it selects is recorded each frame.
///
/// Three things are asserted, and the first is what makes the second mean
/// anything:
///
/// * **One threshold flicks the level on nearly every frame.** That number
///   is printed and asserted to be most of the walk, so a swing that had
///   quietly stopped crossing the boundary — which would make the hysteretic
///   count zero for the wrong reason — fails here.
/// * **Two thresholds change it at most once.** Once and not never, because
///   the state starts collapsed and the first frame over the expand budget
///   is a real switch.
/// * **And a decisive move still switches**, out to [`DRIFT_FAR`] and back,
///   or the feature is "never change level" wearing a band.
#[test]
fn a_camera_drifting_across_a_threshold_settles_on_one_level() {
    let dag = dunes_dag();
    let at = drift_boundary(&dag);
    let path = drift_path(at);

    let walk = |budgets: LodBudgets, path: &[f32]| {
        let mut state = vec![false; dag.group_count()];
        let levels: Vec<usize> = path
            .iter()
            .map(|&back| {
                state = dag.expand(eye_back(back), PIXELS_PER_UNIT, budgets, &state);
                dag.uniform_level_from(&state)
            })
            .collect();
        let flips = levels.windows(2).filter(|pair| pair[0] != pair[1]).count();
        (levels, flips)
    };

    let (sharp_levels, sharp_flips) = walk(LodBudgets::sharp(DRIFT_BUDGET), &path);
    let (held_levels, held_flips) = walk(LodBudgets::scaled(DRIFT_BUDGET, DRIFT_HOLD_RATIO), &path);
    println!(
        "drift at {at} units back: {sharp_flips} flip(s) with one threshold, \
         {held_flips} with two"
    );
    assert!(
        sharp_flips >= DRIFT_FRAMES - 2,
        "one threshold flipped {sharp_flips} time(s) over {DRIFT_FRAMES} frames \
         ({sharp_levels:?}), so the swing is not crossing the boundary and the \
         count below would be low for the wrong reason"
    );
    assert!(
        held_flips <= 1,
        "two thresholds flipped {held_flips} time(s) ({held_levels:?}), which is \
         not settling"
    );

    // And a decisive move still switches: out to the far end of the bracket
    // and back in, under the same band.
    let (decisive, decisive_flips) = walk(
        LodBudgets::scaled(DRIFT_BUDGET, DRIFT_HOLD_RATIO),
        &[at, DRIFT_FAR, DRIFT_FAR, at, at],
    );
    println!("decisive move under two thresholds: {decisive:?}");
    assert!(
        decisive_flips >= 2,
        "a camera pulled out to {DRIFT_FAR} units and brought back selected \
         {decisive:?}, so hysteresis is not a band, it is a latch"
    );
}

/// **Every frame of that drift draws a crack-free cover**, at the
/// per-cluster granularity the mesh path selects at.
///
/// The band is the one thing that could break the DAG's whole reason for
/// existing: a cut is a cover only while expansion is monotone up the
/// hierarchy, and a per-group memory is exactly what could hold a child
/// collapsed under an expanded parent. [`crate::cluster_select`]'s module
/// docs carry the induction that says it cannot; this runs it.
///
/// The cut's own flicker is counted beside it, for
/// `a_camera_drifting_across_a_threshold_settles_on_one_level`'s reason: a
/// sweep in which the cut never moved under one threshold either would prove
/// nothing about the one where it does not move under two.
#[test]
fn a_drifting_camera_keeps_a_crack_free_cover_under_hysteresis() {
    let dag = dunes_dag();
    let at = drift_boundary(&dag);
    let path = drift_path(at);

    let walk = |budgets: LodBudgets| {
        let mut state = vec![false; dag.group_count()];
        let mut cuts: Vec<Vec<ClusterAt>> = Vec::new();
        for &back in &path {
            state = dag.expand(eye_back(back), PIXELS_PER_UNIT, budgets, &state);
            let drawn = dag.cut_from(&state);
            dag.check_cover(&drawn).unwrap_or_else(|fault| {
                panic!("a cut {back} units back under {budgets:?} has {fault}")
            });
            // The two granularities have to keep agreeing under the band,
            // because `crcbl-vk` compares one device's per-cluster cut
            // against another's uniform one and would otherwise report a
            // disagreement that is really this.
            assert_eq!(
                dag.uniform_level_from(&state),
                drawn
                    .iter()
                    .map(|at| at.level)
                    .min()
                    .expect("a cut always draws something"),
                "the uniform level is not the finest level the cut draws, \
                 {back} units back under {budgets:?}"
            );
            cuts.push(drawn);
        }
        cuts.windows(2).filter(|pair| pair[0] != pair[1]).count()
    };

    let sharp = walk(LodBudgets::sharp(DRIFT_BUDGET));
    let held = walk(LodBudgets::scaled(DRIFT_BUDGET, DRIFT_HOLD_RATIO));
    println!("drift cuts: {sharp} change(s) with one threshold, {held} with two");
    assert!(
        sharp >= DRIFT_FRAMES - 2,
        "the cut moved {sharp} time(s) under one threshold, so this sweep is not \
         at a boundary at all"
    );
    assert!(
        held <= 1,
        "the cut moved {held} time(s) under two thresholds, which is not settling"
    );
}

/// Pixel budgets the patch actually changes its cut across.
///
/// Below the smallest of these every camera here draws level 0 whole and
/// above the largest the DAG has run out of levels, so a sweep outside the
/// band would be a sweep over one answer. The band is a property of this
/// model's errors and its size, not a tuning the engine ships.
const BUDGETS: [f32; 5] = [8.0, 16.0, 32.0, 64.0, 128.0];

/// The budget the near/far histograms are read at: inside the band where
/// the near end's groups and the far end's fall on opposite sides of the
/// test at [`EYES`]`[0]`.
const MIXING_BUDGET: f32 = 32.0;

/// How many clusters of each level the near and far thirds of the patch draw
/// at [`MIXING_BUDGET`] from [`EYES`]`[0]`.
///
/// Read off a run of the committed artifact, and pinned: this is the
/// observable per-cluster selection exists to produce, so it is the one number
/// here that has no derivation to check it against — a change in it is a
/// change in what the model shows, and has to be looked at rather than
/// absorbed.
const NEAR_HISTOGRAM: &[(usize, usize)] = &[(0, 13), (1, 11)];
const FAR_HISTOGRAM: &[(usize, usize)] = &[(2, 13)];

/// Where the near third of the patch ends and the far third begins, along
/// the axis running away from [`EYES`]`[0]`. The middle third is left out of
/// both histograms: it is where the two ends change over, and which level a
/// cluster there takes is the thing the budget decides rather than the thing
/// being asserted.
const NEAR_THIRD: f32 = -dunes::DUNES_EXTENT / 3.0;
const FAR_THIRD: f32 = dunes::DUNES_EXTENT / 3.0;

/// Where the sweep puts the camera, in the model's own space.
///
/// `dunes` lays the patch out centred on the origin in `x` and `z` with the
/// height on `y`, so an eye at negative `z` and a small `y` is a viewer
/// standing at one edge of a ground plane that recedes away from them — the
/// shape per-cluster selection exists for. The rest are off a corner, high
/// above, and level with the middle, so the sweep is not one camera's
/// arrangement holding.
const EYES: [[f32; 3]; 5] = [
    [0.0, 4.0, -dunes::DUNES_EXTENT - 2.0],
    [0.0, 8.0, -dunes::DUNES_EXTENT - 24.0],
    [
        -dunes::DUNES_EXTENT - 16.0,
        6.0,
        -dunes::DUNES_EXTENT - 16.0,
    ],
    [0.0, 4.0 * dunes::DUNES_EXTENT, 0.0],
    [0.0, 3.0, 0.0],
];

/// A decoder that reads past the end of its input, or reads a file that is
/// not one of these, refuses by name rather than producing a plausible DAG.
#[test]
fn a_corrupt_artifact_is_refused_rather_than_decoded() {
    let good = dunes_dag().to_bytes();
    let base = dunes::positions();

    assert!(
        ClusterDag::from_bytes(&good, base.clone()).is_ok(),
        "the artifact this test perturbs has to decode first"
    );

    let mut wrong_magic = good.clone();
    wrong_magic[0] ^= 0xff;
    assert_eq!(
        ClusterDag::from_bytes(&wrong_magic, base.clone()),
        Err(DagDecodeError {
            what: "the magic is not a cooked cluster DAG",
            at: 0
        })
    );

    let mut wrong_version = good.clone();
    wrong_version[MAGIC.len()] = wrong_version[MAGIC.len()].wrapping_add(1);
    assert_eq!(
        ClusterDag::from_bytes(&wrong_version, base.clone()),
        Err(DagDecodeError {
            what: "the version is not the one this decoder writes",
            at: MAGIC.len()
        })
    );

    let mut trailing = good.clone();
    trailing.push(0);
    assert_eq!(
        ClusterDag::from_bytes(&trailing, base.clone()),
        Err(DagDecodeError {
            what: "there are bytes after the last level",
            at: good.len()
        })
    );

    // A truncation at every length, so the walk is shown to run out of bytes
    // rather than to read whatever is next in memory.
    for length in [
        0,
        4,
        MAGIC.len(),
        MAGIC.len() + 4,
        good.len() / 2,
        good.len() - 1,
    ] {
        assert!(
            ClusterDag::from_bytes(&good[..length], base.clone()).is_err(),
            "{length} bytes of the artifact decoded as a whole DAG"
        );
    }

    // A count that would address more than the file holds is refused before
    // anything is allocated on it.
    let mut huge_level_count = good.clone();
    huge_level_count[MAGIC.len() + 4..MAGIC.len() + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        ClusterDag::from_bytes(&huge_level_count, base).map(|dag| dag.levels.len()),
        Err(DagDecodeError {
            what: "the level count",
            at: MAGIC.len() + 8
        })
    );
}

/// **A `base_positions` that is not the array the artifact was cooked over is
/// refused**, rather than decoding into a DAG that panics in whoever walks
/// it.
///
/// Level 0's positions come from the caller and not from the file, which is
/// what buys the artifact its largest array back — and is the one way a
/// well-formed file still decodes into something wrong. Nothing in the file
/// can catch it; only the index ranges can.
#[test]
fn positions_the_artifact_was_not_cooked_over_are_refused() {
    let good = dunes_dag().to_bytes();
    let mut short = dunes::positions();
    short.truncate(short.len() - 1);
    assert_eq!(
        ClusterDag::from_bytes(&good, short)
            .err()
            .map(|error| error.what),
        Some("a cluster names a vertex the level does not have"),
    );

    // A longer array is not refused — every index still names a vertex — so
    // the check above is about reachability rather than about equality, and
    // says so rather than pretending to a check it does not make.
    let mut long = dunes::positions();
    long.push([0.0; 3]);
    assert!(ClusterDag::from_bytes(&good, long).is_ok());
}

/// A cluster whose runs reach past the arrays they index is refused by name,
/// on each of the three ranges that can go wrong.
///
/// Reached by building the levels directly rather than by perturbing the
/// artifact: a byte flip lands wherever it lands, and every one of these has
/// to be shown to fire.
#[test]
fn a_cluster_reaching_past_its_arrays_is_refused_by_name() {
    let sound = |clusters: Vec<Meshlet>, vertices: Vec<u32>, corners: Vec<u8>| DagLevel {
        positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        errors: vec![0.0; clusters.len()],
        bounds: vec![
            GroupBounds {
                center: [0.0; 3],
                radius: 1.0
            };
            clusters.len()
        ],
        clusters: MeshClusters {
            clusters,
            vertices,
            corners,
        },
        groups: Vec::new(),
    };
    let cluster = |vertex_count, triangle_count| {
        Meshlet::new(0, vertex_count, 0, triangle_count, ClusterBounds::default())
            .expect("small numbers")
    };

    // The shape everything below is a single change away from, so the
    // refusals are about the change rather than about the fixture.
    let whole = sound(vec![cluster(3, 1)], vec![0, 1, 2], vec![0, 1, 2]);
    assert_eq!(check_indices_are_in_range(&whole, 0), Ok(()));

    for (level, expected) in [
        (
            sound(vec![cluster(4, 1)], vec![0, 1, 2], vec![0, 1, 2]),
            "a cluster's vertex run is not inside the vertex array",
        ),
        (
            sound(vec![cluster(3, 2)], vec![0, 1, 2], vec![0, 1, 2]),
            "a cluster's corners are not inside the corner array",
        ),
        (
            sound(vec![cluster(3, 1)], vec![0, 1, 9], vec![0, 1, 2]),
            "a cluster names a vertex the level does not have",
        ),
        (
            sound(vec![cluster(3, 1)], vec![0, 1, 2], vec![0, 1, 3]),
            "a corner reaches past its own cluster's vertex run",
        ),
    ] {
        assert_eq!(
            check_indices_are_in_range(&level, 7),
            Err(DagDecodeError {
                what: expected,
                at: 7
            })
        );
    }
}

/// The error message names what ran out and where, because a corrupt bake
/// artifact is something someone has to act on.
#[test]
fn the_decode_error_names_what_and_where() {
    let message = DagDecodeError {
        what: "a cluster sphere",
        at: 4096,
    }
    .to_string();
    assert!(message.contains("a cluster sphere"), "{message}");
    assert!(message.contains("4096"), "{message}");
}
