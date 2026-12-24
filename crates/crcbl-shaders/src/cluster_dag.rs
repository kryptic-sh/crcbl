//! A mesh's cluster DAG, in the cooked form the renderer receives it in.
//!
//! Topic 25's "How a DAG reaches the renderer" decided this shape (the rule
//! is recorded in `docs/rendering.md`).
//! The builder is `crcbl_scene::cluster_dag::build_cluster_dag`, and neither
//! this crate nor `crcbl-render` can call it: `crcbl-scene` depends on this one,
//! and the renderer must not depend on `crcbl-scene` at all — that would pull
//! `gltf` into the renderer. So the DAG arrives the way the compiled SPIR-V
//! beside it does, **as a committed artifact with a generator and a check**:
//!
//! * `tools/cook-clusters.rs` builds the DAG from the builder and writes
//!   `clusters/dunes.dag`;
//! * `--check` rebuilds it and demands the bytes be identical, and CI runs that,
//!   exactly as it runs `tools/compile-shaders.sh --check`;
//! * this module is the decoder, and the only thing a consumer sees.
//!
//! When topic 6's asset pipeline arrives it replaces the generator, not the
//! consumer.
//!
//! # What a cut is, and how a camera picks one
//!
//! Selection picks a **cut**: a set of clusters covering the surface exactly
//! once, formed by expanding some groups (draw their children) and not others
//! (draw their parents). Writing `E(G)` for
//! [`ClusterGroup::projected_error`](crate::cluster_dag::ClusterGroup::projected_error)`
//! > budget` — *this group is expanded* — a
//! cluster is drawn exactly when
//!
//! ```text
//! !E(the group that produced it) && E(the group that contains it)
//! ```
//!
//! reading a level-0 cluster's absent producer as never expanded and a top-level
//! cluster's absent container as always expanded. Both halves ask about a
//! **group**, never about the cluster's own centre, which is what lets a GPU
//! evaluate the rule per cluster with no communication and still move every
//! cluster of a group together. The reasoning — and the crack a per-cluster
//! distance term opens — is in `crcbl_scene::cluster_dag`'s module docs; this
//! module carries the numbers that rule reads and
//! `the_cooked_dag_draws_a_crack_free_cut_from_every_camera` is it, run over the
//! committed artifact.
//!
//! # The rule, the state it carries, and what is still absent
//!
//! [`ClusterDag::cut`](crate::cluster_dag::ClusterDag::cut) is that rule run
//! over a whole DAG host-side, and
//! [`ClusterDag::selection_records`](crate::cluster_dag::ClusterDag::selection_records)
//! is the same two groups resolved per cluster
//! for a GPU to run it one cluster at a time — see [`crate::cluster_select`],
//! which is the record `mesh_cluster.slang`'s amplification stage reads.
//!
//! Topic 25's **hysteresis** is [`ClusterDag::expand`], which turns
//! last frame's expansion into this frame's under two budgets rather than one;
//! [`ClusterDag::cut_from`] and [`ClusterDag::uniform_level_from`] are the two
//! granularities asked of the state it produces. What is still absent is that
//! plan's shadow LOD bias and its bake cache; neither exists anywhere yet.
//!
//! [`ClusterDag::expand`]: crate::cluster_dag::ClusterDag::expand
//! [`ClusterDag::cut_from`]: crate::cluster_dag::ClusterDag::cut_from
//! [`ClusterDag::uniform_level_from`]: crate::cluster_dag::ClusterDag::uniform_level_from

use std::collections::{BTreeMap, BTreeSet};

use crate::cluster_select::{ClusterSelect, GroupCost, LodBudgets, group_is_expanded};
use crate::dunes;
use crate::level_select::LevelGroup;
use crate::meshlet::MeshClusters;

mod codec;

pub use codec::DagDecodeError;

/// The committed DAG of [`crate::dunes`], decoded.
///
/// The artifact does not repeat level 0's positions — `build_cluster_dag`
/// documents level 0 as the caller's own array verbatim, so they are
/// [`dunes::positions`] and re-committing them would be a second copy to drift.
/// `tools/cook-clusters.rs` asserts the two agree before it writes anything.
///
/// # Panics
///
/// If the committed artifact does not decode, which is a corrupt file in the
/// tree rather than a runtime condition: it is generated, checked byte for byte
/// by CI, and read by [`include_bytes!`] from this crate's own source.
#[must_use]
pub fn dunes_dag() -> ClusterDag {
    ClusterDag::from_bytes(include_bytes!("../clusters/dunes.dag"), dunes::positions())
        .unwrap_or_else(|error| panic!("the committed dunes DAG does not decode: {error}"))
}

/// The sphere a group's error is projected from.
///
/// Separate from [`ClusterBounds`](crate::meshlet::ClusterBounds), which a
/// cluster carries for culling: that one bounds a single cluster's geometry as
/// tightly as the builder can, where this one bounds a whole group's and is
/// deliberately grown to contain every sphere below it in the DAG. **Only this
/// one may decide a level** — the containment is what carries monotone stored
/// error into monotone projected error, and a cluster's own tighter sphere would
/// break it.
///
/// `PartialEq` but not `Eq`: it holds floats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupBounds {
    /// Centre of the sphere, in the mesh's own space.
    pub center: [f32; 3],
    /// Distance from [`center`](Self::center) to the furthest point the sphere
    /// has to contain. Never negative.
    pub radius: f32,
}

impl GroupBounds {
    /// Whether this sphere contains `inner` whole.
    ///
    /// The relation the descent depends on: a sphere containing another is never
    /// further from any eye than the one it contains.
    #[must_use]
    pub fn contains(&self, inner: Self) -> bool {
        let separation = f64::from(
            [0, 1, 2]
                .map(|axis| self.center[axis] - inner.center[axis])
                .iter()
                .map(|delta| delta * delta)
                .sum::<f32>()
                .sqrt(),
        );
        separation + f64::from(inner.radius) <= f64::from(self.radius)
    }
}

/// A group of neighbouring clusters, the clusters simplifying it produced, and
/// what that simplification costs.
///
/// The DAG's edges live here rather than on a cluster, because grouping is what
/// relates two levels and a cluster's parents are *the group's* parents — all of
/// them. The cost lives here for the second reason this module's docs give: a
/// group simplifies as a unit, so one error and one sphere are what every
/// cluster it touches has to be judged by.
///
/// `PartialEq` but not `Eq`: it holds floats.
#[derive(Clone, Debug, PartialEq)]
pub struct ClusterGroup {
    /// The clusters that were grouped, as indices into the clusters of the level
    /// this group belongs to. Ascending, and never empty.
    pub children: Vec<u32>,
    /// The clusters re-splitting the simplified group produced, as indices into
    /// the clusters of the level **above** this group's. Ascending and
    /// contiguous.
    pub parents: Vec<u32>,
    /// How far this group's simplification may have moved the surface, in the
    /// mesh's own units of length.
    ///
    /// A quadric error, and **not a certified Hausdorff bound** — see
    /// `crcbl_scene::Simplified::max_error` for what it does and does not claim.
    pub error: f32,
    /// The sphere [`error`](Self::error) is projected from.
    pub bounds: GroupBounds,
}

impl ClusterGroup {
    /// What this group's simplification would cost on screen, in pixels, from an
    /// eye at `eye`.
    ///
    /// `pixels_per_unit` is how many pixels one unit of length subtends one unit
    /// from the eye — `0.5 * viewport_height / tan(0.5 * fov_y)` for a
    /// perspective camera — so the result is [`error`](Self::error) scaled by
    /// that and divided by the distance to the nearest point of
    /// [`bounds`](Self::bounds). Over a pixel budget means descend into this
    /// group's children; at or under means its parents are close enough.
    ///
    /// **Both arguments are in the mesh's own space**, which is where the bounds
    /// are. An instance's eye is the camera put through the inverse of its
    /// transform, and a uniform scale on that transform belongs in
    /// `pixels_per_unit`; a non-uniform one does not survive a bounding sphere
    /// and is not something this metric can express.
    ///
    /// [`f32::INFINITY`] when the eye is inside the sphere: there is no distance
    /// to divide by, and "as close as possible, so descend" is both the
    /// conservative answer and the monotone one, since an eye inside a sphere is
    /// inside every sphere containing it.
    ///
    /// This is `crcbl_scene::ClusterGroup::projected_error` on the cooked side of
    /// the seam, and `tools/cook-clusters.rs` compares the two over the whole
    /// DAG at a sweep of eyes rather than letting a second copy drift.
    #[must_use]
    pub fn projected_error(&self, eye: [f32; 3], pixels_per_unit: f32) -> f32 {
        let separation = [0, 1, 2]
            .map(|axis| eye[axis] - self.bounds.center[axis])
            .iter()
            .map(|delta| delta * delta)
            .sum::<f32>()
            .sqrt();
        let distance = separation - self.bounds.radius;
        if distance <= 0.0 {
            return f32::INFINITY;
        }
        self.error * pixels_per_unit / distance
    }
}

/// One level of the DAG: a mesh, its clusters, their errors, and the grouping
/// that produced the level above.
#[derive(Clone, Debug, PartialEq)]
pub struct DagLevel {
    /// This level's vertex positions. Level 0's are the base mesh's verbatim.
    ///
    /// Positions alone, because that is all the decimator carries: a coarser
    /// level's vertices are wherever collapses put them and belong to no vertex
    /// of the level below. [`dunes::vertex_at`] is what turns one into a
    /// [`MeshVertex`](crate::mesh::MeshVertex), by evaluating the surface rather
    /// than by interpolating an attribute nothing recorded.
    pub positions: Vec<[f32; 3]>,

    /// This level's clusters and the two arrays they index, built over this
    /// level's own geometry — everything a mesh stage needs, ready to upload.
    pub clusters: MeshClusters,

    /// Per cluster, how far its surface may depart from the base mesh's, in the
    /// mesh's own units of length. Parallel to
    /// [`clusters.clusters`](MeshClusters::clusters).
    ///
    /// **Every cluster a group produced carries the group's number**, not one of
    /// its own: a group simplifies as a unit, so its parents stand or fall
    /// together. Detail still varies across a level because different groups
    /// report different errors; what does not vary is detail *within* a group.
    /// Level 0 is the base mesh untouched and reads zero throughout.
    pub errors: Vec<f32>,

    /// Per cluster, the sphere [`errors`](Self::errors) is projected from — the
    /// bounds of the group that produced it, so parallel to that array and
    /// carrying the same value for every cluster one group produced.
    ///
    /// Level 0 was produced by no group and reads each cluster's own bounding
    /// sphere; nothing selects on it, since a level-0 cluster's producing error
    /// is zero.
    pub bounds: Vec<GroupBounds>,

    /// How this level's clusters were grouped to build the level above. Every
    /// cluster of this level is in exactly one group; empty on the top level.
    pub groups: Vec<ClusterGroup>,
}

impl DagLevel {
    /// This level's triangles as a plain index list over its own
    /// [`positions`](Self::positions), cluster by cluster.
    ///
    /// What a level costs to upload as ordinary geometry: [`positions`] and
    /// [`clusters`] describe the surface for a mesh stage, and a vertex stage
    /// pulling through an index buffer needs the same triangles spelled the
    /// other way. Every geometry path draws a DAG level out of this — the mesh
    /// path so its levels are resident in one vertex pool at all, and
    /// topic 25's uniform cut because a whole level *is* a chain
    /// level.
    ///
    /// [`positions`]: Self::positions
    /// [`clusters`]: Self::clusters
    #[must_use]
    pub fn indices(&self) -> Vec<u32> {
        let mut indices = Vec::new();
        for cluster in &self.clusters.clusters {
            let run = &self.clusters.vertices[cluster.vertex_offset as usize..]
                [..cluster.vertex_count as usize];
            // A corner indexes its own cluster's run, not the array, which is
            // the whole difference between a corner and an index.
            for &corner in &self.clusters.corners[cluster.triangle_offset as usize..]
                [..cluster.triangle_count as usize * 3]
            {
                indices.push(run[usize::from(corner)]);
            }
        }
        indices
    }
}

/// A mesh as a DAG of clusters: level 0 is the base, each level above it the
/// simplified re-split of the one below.
#[derive(Clone, Debug, PartialEq)]
pub struct ClusterDag {
    /// The levels, finest first. Never empty.
    pub levels: Vec<DagLevel>,
}

/// Where one cluster of a cut is: which level, and which cluster of that level.
///
/// The two indices together, because neither names a cluster on its own — every
/// level numbers its clusters from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClusterAt {
    /// Index into [`ClusterDag::levels`].
    pub level: usize,
    /// Index into that level's [`clusters.clusters`](MeshClusters::clusters).
    pub cluster: usize,
}

impl ClusterDag {
    /// The clusters a camera at `eye` draws under a budget of `budget` pixels.
    ///
    /// **The selection rule, host-side**, and the oracle a GPU descent is held
    /// to: `crcbl-vk`'s `the_gpu_descends_the_dag_to_the_cut_the_host_rule_says`
    /// reads back what the amplification stage actually kept and compares it
    /// against this, cluster for cluster.
    ///
    /// A cluster is drawn when the group that *produced* it is not expanded and
    /// the group that *contains* it is, where a group is expanded exactly when
    /// its [`projected_error`](ClusterGroup::projected_error) exceeds `budget` —
    /// this module's docs carry the rule and why both halves name a group.
    /// `eye` and the spheres are in one space, and `pixels_per_unit` is what
    /// carries the viewport and the field of view into it.
    ///
    /// The result is ascending by level and then by cluster, so two cuts compare
    /// without sorting.
    #[must_use]
    pub fn cut(&self, eye: [f32; 3], pixels_per_unit: f32, budget: f32) -> Vec<ClusterAt> {
        self.cut_from(&self.states(|group| group.projected_error(eye, pixels_per_unit) > budget))
    }

    /// How many groups this DAG has, which is the length every expansion state
    /// this type takes or returns has.
    #[must_use]
    pub fn group_count(&self) -> usize {
        self.levels.iter().map(|here| here.groups.len()).sum()
    }

    /// Where each level's groups start in [`level_groups`](Self::level_groups)
    /// order — the numbering every expansion state is indexed by.
    fn group_bases(&self) -> Vec<usize> {
        self.levels
            .iter()
            .scan(0usize, |at, here| {
                let base = *at;
                *at += here.groups.len();
                Some(base)
            })
            .collect()
    }

    /// Every group's expansion, from a predicate over the group itself.
    fn states(&self, expanded: impl Fn(&ClusterGroup) -> bool) -> Vec<bool> {
        self.levels
            .iter()
            .flat_map(|here| &here.groups)
            .map(expanded)
            .collect()
    }

    /// One frame of topic 25's hysteresis: which groups are
    /// expanded now, given which were expanded last frame.
    ///
    /// [`group_is_expanded`] over every group, in
    /// [`level_groups`](Self::level_groups) order — the rule `draw_gen.slang`
    /// runs once per (instance, group) and writes into the state buffer the
    /// amplification stage then reads. `was` is the previous frame's answer, and
    /// `&vec![false; dag.group_count()]` is where a mesh with no history starts.
    ///
    /// **The result is monotone up the DAG whenever `was` is**, which is what
    /// makes every frame's [`cut_from`](Self::cut_from) a cover — see
    /// [`crate::cluster_select`]'s module docs for the induction, and
    /// `a_drifting_camera_keeps_a_crack_free_cover_under_hysteresis` for it run
    /// over the committed artifact.
    ///
    /// # Panics
    ///
    /// If `was` is not [`group_count`](Self::group_count) long, which is a
    /// caller carrying another mesh's state rather than a runtime condition.
    #[must_use]
    pub fn expand(
        &self,
        eye: [f32; 3],
        pixels_per_unit: f32,
        budgets: LodBudgets,
        was: &[bool],
    ) -> Vec<bool> {
        assert_eq!(
            was.len(),
            self.group_count(),
            "a previous state of another DAG's shape"
        );
        self.levels
            .iter()
            .flat_map(|here| &here.groups)
            .zip(was)
            .map(|(group, &was)| {
                let cost = GroupCost {
                    error: group.error,
                    bounds: group.bounds,
                };
                group_is_expanded(&cost, eye, pixels_per_unit, budgets, was)
            })
            .collect()
    }

    /// The one level a **uniform cut** draws from an eye at `eye` under a
    /// budget of `budget` pixels.
    ///
    /// Topic 25's granularity for the two indirect tails: "every
    /// cluster at one depth, which is exactly a whole-mesh level". The rule is
    /// the finest level any group is expanded at, and the top level when none
    /// is — [`crate::level_select`]'s module docs carry why that number is the
    /// finest level [`cut`](Self::cut) draws anywhere, which is what makes the
    /// coarser decision comparable to the finer one rather than merely similar.
    ///
    /// `eye`, `pixels_per_unit` and `budget` mean what they mean for
    /// [`cut`](Self::cut) — this is the same metric over the same groups, asked
    /// once for the mesh instead of once for each of its clusters.
    #[must_use]
    pub fn uniform_level(&self, eye: [f32; 3], pixels_per_unit: f32, budget: f32) -> usize {
        self.uniform_level_from(
            &self.states(|group| group.projected_error(eye, pixels_per_unit) > budget),
        )
    }

    /// The one level a uniform cut draws, given which groups are expanded.
    ///
    /// [`uniform_level`](Self::uniform_level) with the expansion supplied rather
    /// than computed, so a hysteretic frame asks the same question of the state
    /// it carries. `MeshLevels::uniform_level` is this over the cooked records.
    ///
    /// # Panics
    ///
    /// If `expanded` is not [`group_count`](Self::group_count) long.
    #[must_use]
    pub fn uniform_level_from(&self, expanded: &[bool]) -> usize {
        assert_eq!(
            expanded.len(),
            self.group_count(),
            "an expansion state of another DAG's shape"
        );
        let top = self.levels.len() - 1;
        let bases = self.group_bases();
        self.levels
            .iter()
            .enumerate()
            .position(|(level, here)| expanded[bases[level]..][..here.groups.len()].contains(&true))
            .unwrap_or(top)
    }

    /// Every group of the DAG, each carrying the level it grouped — the array
    /// [`MeshLevels::uniform_level`] reads and a renderer uploads.
    ///
    /// Level order, and within a level the order [`DagLevel::groups`] holds
    /// them, so the run is reproducible and a `--check` over a cooked copy of it
    /// compares bytes rather than sets.
    ///
    /// [`MeshLevels::uniform_level`]: crate::level_select::MeshLevels#method.uniform_level
    #[must_use]
    pub fn level_groups(&self) -> Vec<LevelGroup> {
        self.levels
            .iter()
            .enumerate()
            .flat_map(|(level, here)| {
                here.groups.iter().map(move |group| LevelGroup {
                    level: u32::try_from(level)
                        .unwrap_or_else(|_| unreachable!("a DAG of a few levels")),
                    cost: GroupCost {
                        error: group.error,
                        bounds: group.bounds,
                    },
                })
            })
            .collect()
    }

    /// The clusters an "is this group expanded?" answer draws.
    ///
    /// [`cut`](Self::cut) with the projection factored out — the descent over an
    /// expansion state, which is what [`expand`](Self::expand) produces and what
    /// the GPU's state buffer holds. `expanded` is indexed in
    /// [`level_groups`](Self::level_groups) order.
    ///
    /// A cluster no group contains defaults to **not** drawn, which is only
    /// correct on the top level. That is deliberate: a level whose grouping
    /// missed a cluster leaves a hole the cover check reports by name, where a
    /// default of "drawn" would quietly produce an overlap instead.
    /// [`selection_records`](Self::selection_records) refuses such a DAG rather
    /// than encoding it, which is what keeps the two agreeing.
    ///
    /// The result is ascending by level and then by cluster, so two cuts compare
    /// without sorting.
    ///
    /// # Panics
    ///
    /// If `expanded` is not [`group_count`](Self::group_count) long.
    #[must_use]
    pub fn cut_from(&self, expanded: &[bool]) -> Vec<ClusterAt> {
        assert_eq!(
            expanded.len(),
            self.group_count(),
            "an expansion state of another DAG's shape"
        );
        let top = self.levels.len() - 1;
        let bases = self.group_bases();
        let mut drawn = Vec::new();
        for (level, here) in self.levels.iter().enumerate() {
            let count = here.clusters.clusters.len();
            let mut container = vec![level == top; count];
            for (index, group) in here.groups.iter().enumerate() {
                let open = expanded[bases[level] + index];
                for &child in &group.children {
                    container[child as usize] = open;
                }
            }

            let mut producer = vec![false; count];
            if level > 0 {
                for (index, group) in self.levels[level - 1].groups.iter().enumerate() {
                    let open = expanded[bases[level - 1] + index];
                    for &parent in &group.parents {
                        producer[parent as usize] = open;
                    }
                }
            }

            for cluster in 0..count {
                if !producer[cluster] && container[cluster] {
                    drawn.push(ClusterAt { level, cluster });
                }
            }
        }
        drawn
    }

    /// Whether `drawn` is a **crack-free cover of the surface**, and how many of
    /// its edges have a different level on either side.
    ///
    /// The property the whole DAG exists for, and the one
    /// topic 25 calls "what its tests assert": a cut has to cover
    /// the surface exactly once, with no hole where two levels meet. Public
    /// because the host rule is no longer the only thing that produces a cut —
    /// `crcbl-vk`'s `the_gpu_descends_the_dag_to_the_cut_the_host_rule_says`
    /// runs this over what a GPU's amplification stage actually chose, at the
    /// camera and budget the engine ships, rather than inferring the property
    /// across two facts.
    ///
    /// # How one check does both halves
    ///
    /// Every edge of the drawn triangles, keyed by the **positions** of its
    /// endpoints, must be used exactly twice — except the base mesh's own
    /// border, used once. An edge used once anywhere else is a hole: two
    /// clusters that should have met did not. An edge used three times or more
    /// is an overlap. And the two sides of an interface edge only land on the
    /// same key at all if the coarser level kept the finer level's vertices
    /// exactly, so this tests the artifact and not only its index arithmetic.
    ///
    /// The returned count is the cut's **interface** edges: those with two
    /// faces from two different levels. Zero from a cut that spans several
    /// levels means the levels never meet, which is two meshes rather than one
    /// cut, so a caller checking for a mixed cut checks this too.
    ///
    /// # Errors
    ///
    /// [`CutFault`] naming what is wrong and sampling a few of the edges that
    /// are wrong that way.
    ///
    /// # Panics
    ///
    /// If a [`ClusterAt`] names a level or a cluster this DAG does not have.
    /// That is a caller handing over indices from another mesh, not a property
    /// of any cut.
    pub fn check_cover(&self, drawn: &[ClusterAt]) -> Result<usize, CutFault> {
        let border = base_border(&self.levels[0]);
        let edges = cut_edges(self, drawn);
        let single: BTreeSet<SharedEdge> = edges
            .iter()
            .filter(|&(_, levels)| levels.len() == 1)
            .map(|(&edge, _)| edge)
            .collect();

        // **Overlap first, then holes.** A cut that draws a region twice makes
        // its border edges two-faced as well, so testing coverage first would
        // report an overlap as a missing border and name the wrong defect. The
        // three are mutually exclusive on a sound cut, so the order only decides
        // which one a broken cut is *called*.
        let crowded = || {
            edges
                .iter()
                .filter(|&(_, levels)| levels.len() > 2)
                .map(|(&edge, _)| edge)
        };
        if crowded().next().is_some() {
            return Err(CutFault {
                what: "an edge has three faces on it, which is two clusters overlapping",
                edges: crowded().count(),
                sample: crowded().take(FAULT_SAMPLE).map(edge_positions).collect(),
            });
        }
        let holes = || single.difference(&border).copied();
        if holes().next().is_some() {
            return Err(CutFault {
                what: "an edge has one face where the mesh is closed, which is a hole",
                edges: holes().count(),
                sample: holes().take(FAULT_SAMPLE).map(edge_positions).collect(),
            });
        }
        let missing = || border.difference(&single).copied();
        if missing().next().is_some() {
            return Err(CutFault {
                what: "an edge of the mesh's own border has two faces or none, so the \
                       cut does not cover the whole surface",
                edges: missing().count(),
                sample: missing().take(FAULT_SAMPLE).map(edge_positions).collect(),
            });
        }

        Ok(edges
            .values()
            .filter(|levels| levels.len() == 2 && levels[0] != levels[1])
            .count())
    }

    /// The DAG resolved into one [`ClusterSelect`] per cluster, level by level —
    /// what a GPU reads to run [`cut`](Self::cut) with no communication.
    ///
    /// `level_vertex_bases[depth]` is where that level's vertices start relative
    /// to the mesh the instance names, which is level 0's: a level is decimated
    /// separately and its vertices belong to no vertex of the level below, so a
    /// DAG is several vertex ranges and a cluster has to say which of them is
    /// its own. See [`ClusterSelect::vertex_base`].
    ///
    /// `first_group` is where this DAG's groups start in the renderer's shared
    /// [`LevelGroup`] array, and it is added to every index written — so the
    /// records name the same groups the per-(instance, group) state is keyed by.
    /// A caller holding one DAG on its own passes zero, which is
    /// [`level_groups`](Self::level_groups) order verbatim.
    ///
    /// # Panics
    ///
    /// If `level_vertex_bases` is not one entry per level, or if the DAG's
    /// grouping does not cover it: every cluster below the top level must be in
    /// exactly one group, and every cluster above level 0 must have been
    /// produced by one. Those are what make the encoded rule the same rule
    /// [`cut`](Self::cut) runs — an uncovered cluster is a hole this
    /// encoding would silently *draw* — and a DAG that fails them is a bake
    /// defect rather than a runtime condition.
    #[must_use]
    pub fn selection_records(
        &self,
        level_vertex_bases: &[u32],
        first_group: u32,
    ) -> Vec<Vec<ClusterSelect>> {
        assert_eq!(
            level_vertex_bases.len(),
            self.levels.len(),
            "a vertex base is needed for every level"
        );
        let top = self.levels.len() - 1;
        let bases = self.group_bases();
        let named = |level: usize, index: usize| {
            first_group
                + u32::try_from(bases[level] + index)
                    .unwrap_or_else(|_| unreachable!("a DAG of a few dozen groups"))
        };

        let mut out = Vec::with_capacity(self.levels.len());
        for (depth, level) in self.levels.iter().enumerate() {
            let mut records = vec![
                ClusterSelect {
                    // The level is packed into the spare `flags` bits here, at
                    // the one place that knows it: the two group flags are
                    // OR-ed in below and occupy bits 0 and 1.
                    flags: ClusterSelect::level_bits(
                        u32::try_from(depth)
                            .unwrap_or_else(|_| unreachable!("a DAG of a few dozen levels")),
                    ),
                    vertex_base: level_vertex_bases[depth],
                    ..ClusterSelect::ALWAYS
                };
                level.clusters.clusters.len()
            ];
            for (index, group) in level.groups.iter().enumerate() {
                for &child in &group.children {
                    let record = &mut records[child as usize];
                    record.flags |= ClusterSelect::HAS_CONTAINER;
                    record.container_group = named(depth, index);
                }
            }
            if depth > 0 {
                for (index, group) in self.levels[depth - 1].groups.iter().enumerate() {
                    for &parent in &group.parents {
                        let record = &mut records[parent as usize];
                        record.flags |= ClusterSelect::HAS_PRODUCER;
                        record.producer_group = named(depth - 1, index);
                    }
                }
            }

            for (index, record) in records.iter().enumerate() {
                assert!(
                    depth == top || record.flags & ClusterSelect::HAS_CONTAINER != 0,
                    "level {depth} cluster {index} is in no group, so the descent \
                     would draw it beside the parents that cover it"
                );
                assert!(
                    depth == 0 || record.flags & ClusterSelect::HAS_PRODUCER != 0,
                    "level {depth} cluster {index} was produced by no group, so it \
                     carries no error to be judged by"
                );
            }
            out.push(records);
        }
        out
    }
}

/// An edge named by where its endpoints *are* rather than by which vertex they
/// were, so it is the same edge on either side of a level change.
///
/// Two levels have unrelated vertex numbering and unrelated index buffers, so an
/// index pair cannot say whether they meet. A bit pattern can, and exactly: a
/// vertex the decimator never moved comes through the level change unchanged, so
/// the coarser level's copy of a locked boundary vertex is bit-identical to the
/// finer level's. Comparing bits rather than distances is what makes "they meet"
/// mean *meet*, with no tolerance to tune.
type SharedEdge = [[u32; 3]; 2];

fn shared_edge(positions: &[[f32; 3]], a: u32, b: u32) -> SharedEdge {
    let mut edge = [positions[a as usize], positions[b as usize]].map(|p| p.map(f32::to_bits));
    edge.sort_unstable();
    edge
}

/// A [`SharedEdge`] back as the two positions it was keyed on, for a message a
/// reader can locate on the mesh.
fn edge_positions(edge: SharedEdge) -> [[f32; 3]; 2] {
    edge.map(|point| point.map(f32::from_bits))
}

/// One cluster's triangles, as indices into its level's positions.
fn cluster_triangles(clusters: &MeshClusters, cluster: usize) -> Vec<[u32; 3]> {
    let cluster = &clusters.clusters[cluster];
    let run = &clusters.vertices[cluster.vertex_offset as usize..][..cluster.vertex_count as usize];
    clusters.corners[cluster.triangle_offset as usize..][..cluster.triangle_count as usize * 3]
        .as_chunks::<3>()
        .0
        .iter()
        .map(|face| [0, 1, 2].map(|corner| run[usize::from(face[corner])]))
        .collect()
}

/// Every edge of a cut's triangles, by position, and the levels of the clusters
/// that carry it.
fn cut_edges(dag: &ClusterDag, drawn: &[ClusterAt]) -> BTreeMap<SharedEdge, Vec<usize>> {
    let mut edges: BTreeMap<SharedEdge, Vec<usize>> = BTreeMap::new();
    for &ClusterAt { level, cluster } in drawn {
        let positions = &dag.levels[level].positions;
        for face in cluster_triangles(&dag.levels[level].clusters, cluster) {
            for corner in 0..3 {
                let edge = shared_edge(positions, face[corner], face[(corner + 1) % 3]);
                edges.entry(edge).or_default().push(level);
            }
        }
    }
    edges
}

/// The base mesh's own boundary loop, by position: the edges a cut is *supposed*
/// to leave with one face. An open sheet has its outer ring here and a closed
/// shape has nothing.
///
/// Taken off level 0 rather than from the caller's own arrays, because level 0
/// *is* the base mesh — `every_level_decodes_to_triangles_over_its_own_positions`
/// is what says so — and an edge count does not care that the clusters permuted
/// the triangles.
fn base_border(level: &DagLevel) -> BTreeSet<SharedEdge> {
    let mut uses: BTreeMap<SharedEdge, usize> = BTreeMap::new();
    for face in level.indices().as_chunks::<3>().0 {
        for corner in 0..3 {
            *uses
                .entry(shared_edge(
                    &level.positions,
                    face[corner],
                    face[(corner + 1) % 3],
                ))
                .or_default() += 1;
        }
    }
    uses.into_iter()
        .filter(|&(_, uses)| uses != 2)
        .map(|(edge, _)| edge)
        .collect()
}

/// Why a set of clusters is not a crack-free cover of the surface.
///
/// A hand-written `Display` rather than a `crcbl-error` derive, because this
/// crate has no dependencies at all — the same decision [`DagDecodeError`]
/// records.
///
/// `PartialEq` but not `Eq`: [`sample`](Self::sample) holds floats.
#[derive(Clone, Debug, PartialEq)]
pub struct CutFault {
    /// What is wrong with it, in one phrase.
    pub what: &'static str,
    /// How many of the cut's edges are wrong that way.
    pub edges: usize,
    /// A few of them, as the positions of their two endpoints.
    ///
    /// A sample rather than all of them: a patch's border is hundreds of edges
    /// and printing every one buries the handful that actually differ.
    pub sample: Vec<[[f32; 3]; 2]>,
}

impl std::fmt::Display for CutFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {} edge(s), first {:?}",
            self.what, self.edges, self.sample
        )
    }
}

impl std::error::Error for CutFault {}

/// How many edges of a sound cut go unreported when [`ClusterDag::check_cover`]
/// samples a fault.
const FAULT_SAMPLE: usize = 3;

#[cfg(test)]
mod tests;
