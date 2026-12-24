//! Binary codec for [`ClusterDag`]: encoding, decoding, and bounds checks.

use super::{ClusterDag, ClusterGroup, DagLevel, GroupBounds};
use crate::meshlet::{MESHLET_STRIDE, MeshClusters, Meshlet};

/// Why a committed DAG could not be decoded.
///
/// A hand-written `Display` rather than a `crcbl-error` derive, because this
/// crate has no dependencies at all — the same decision `crate::sha256` and
/// [`MeshletTooLarge`](crate::meshlet::MeshletTooLarge) record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DagDecodeError {
    /// What the decoder was reading when it gave up.
    pub what: &'static str,
    /// Byte offset it had reached.
    pub at: usize,
}

impl std::fmt::Display for DagDecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at byte {}", self.what, self.at)
    }
}

impl std::error::Error for DagDecodeError {}

/// What every artifact this codec writes begins with, so a file that is not one
/// is refused rather than read as numbers.
pub(super) const MAGIC: [u8; 8] = *b"CRCBLDAG";

/// The format's version, bumped whenever the byte layout below changes.
///
/// A committed artifact and its decoder move in one commit, so this cannot
/// legitimately mismatch — it is here for the case that does happen: a stale
/// artifact arriving through a merge, which would otherwise decode as garbage
/// counts and allocate on them.
const VERSION: u32 = 1;

impl ClusterDag {
    /// The bytes this DAG is committed as.
    ///
    /// Little-endian scalars throughout, no alignment padding except the corner
    /// array's tail, and every array preceded by its own count — so the decoder
    /// is a forward walk that never seeks and never trusts a length it has not
    /// read. The clusters are written with [`Meshlet::to_bytes`], which is the
    /// layout the GPU reads them in, so the artifact holds the record rather
    /// than a second spelling of it.
    ///
    /// **Level 0's positions are not written.** They are the array the builder
    /// was handed, which the consumer already has; `dunes_dag` supplies
    /// [`dunes::positions`](crate::dunes::positions) and the generator asserts the two agree.
    ///
    /// # Panics
    ///
    /// If a level's [`errors`](DagLevel::errors) or [`bounds`](DagLevel::bounds)
    /// is not parallel to its clusters. Those two are the one pair of arrays
    /// written without a count of their own — they are per cluster by
    /// definition — so a mismatch here is an artifact whose errors are read off
    /// by one and a DAG that selects the wrong level everywhere. It is a bake
    /// failure rather than a runtime condition, and it refuses rather than
    /// writing the file.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&MAGIC);
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        push_count(&mut bytes, self.levels.len());
        for (depth, level) in self.levels.iter().enumerate() {
            // Level 0's positions are the caller's own array; every other
            // level's are the decimator's output and have nowhere else to live.
            let positions: &[[f32; 3]] = if depth == 0 { &[] } else { &level.positions };
            push_count(&mut bytes, positions.len());
            for position in positions {
                push_floats(&mut bytes, position);
            }

            assert!(
                level.errors.len() == level.clusters.clusters.len()
                    && level.bounds.len() == level.clusters.clusters.len(),
                "level {depth} has {} clusters but {} errors and {} spheres",
                level.clusters.clusters.len(),
                level.errors.len(),
                level.bounds.len()
            );
            push_count(&mut bytes, level.clusters.clusters.len());
            for cluster in &level.clusters.clusters {
                bytes.extend_from_slice(&cluster.to_bytes());
            }
            push_count(&mut bytes, level.clusters.vertices.len());
            for &vertex in &level.clusters.vertices {
                bytes.extend_from_slice(&vertex.to_le_bytes());
            }
            push_count(&mut bytes, level.clusters.corners.len());
            bytes.extend_from_slice(&crate::meshlet::corner_bytes(&level.clusters.corners));

            push_floats(&mut bytes, &level.errors);
            for sphere in &level.bounds {
                push_sphere(&mut bytes, *sphere);
            }

            push_count(&mut bytes, level.groups.len());
            for group in &level.groups {
                push_count(&mut bytes, group.children.len());
                for &child in &group.children {
                    bytes.extend_from_slice(&child.to_le_bytes());
                }
                push_count(&mut bytes, group.parents.len());
                for &parent in &group.parents {
                    bytes.extend_from_slice(&parent.to_le_bytes());
                }
                bytes.extend_from_slice(&group.error.to_le_bytes());
                push_sphere(&mut bytes, group.bounds);
            }
        }
        bytes
    }

    /// The inverse of [`to_bytes`](Self::to_bytes), with level 0's positions
    /// supplied by the caller.
    ///
    /// # Errors
    ///
    /// [`DagDecodeError`] naming what ran out of bytes, for a truncated or
    /// corrupt artifact. A count that would address past the end of the input is
    /// refused before anything is allocated on it, so a hostile length cannot
    /// reserve memory the file never had.
    ///
    /// Also for a `base_positions` that is not the array this artifact was cooked
    /// over — `check_indices_are_in_range` is what turns that from an
    /// out-of-bounds panic in whoever walks the clusters into a refusal here.
    pub fn from_bytes(bytes: &[u8], base_positions: Vec<[f32; 3]>) -> Result<Self, DagDecodeError> {
        let mut reader = Reader { bytes, at: 0 };
        if reader.take("the magic", MAGIC.len())? != MAGIC {
            return Err(DagDecodeError {
                what: "the magic is not a cooked cluster DAG",
                at: 0,
            });
        }
        let version = reader.u32("the version")?;
        if version != VERSION {
            return Err(DagDecodeError {
                what: "the version is not the one this decoder writes",
                at: MAGIC.len(),
            });
        }

        // Every level writes five counts before anything else, and every group
        // two counts, an error and a sphere. Those are the smallest a level and
        // a group can be, which is what makes the capacity bounds below real
        // ones rather than decoration.
        const LEVEL_MINIMUM: usize = 5 * 4;
        const GROUP_MINIMUM: usize = 2 * 4 + 4 + 16;

        let level_count = reader.count("the level count", LEVEL_MINIMUM)?;
        let mut base_positions = Some(base_positions);
        let mut levels = Vec::with_capacity(level_count);
        for _ in 0..level_count {
            let decoded = reader.array("a position", 3 * 4, |reader| {
                Ok([
                    reader.f32("a position")?,
                    reader.f32("a position")?,
                    reader.f32("a position")?,
                ])
            })?;
            // Level 0 alone was written with no positions, because they are the
            // caller's own array; `base_positions` is therefore taken exactly
            // once and every later level uses what it decoded.
            let positions = match base_positions.take() {
                Some(base) => base,
                None => decoded,
            };

            let clusters = reader.array("a cluster", MESHLET_STRIDE, |reader| {
                let element = reader.take("a cluster", MESHLET_STRIDE)?;
                let element: &[u8; MESHLET_STRIDE] = element
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("take returned the length asked for"));
                Ok(Meshlet::from_bytes(element))
            })?;
            let vertices = reader.array("a cluster vertex", 4, |reader| {
                reader.u32("a cluster vertex")
            })?;
            let corner_count = reader.count("the corner count", 1)?;
            let corners =
                reader.take("the corners", corner_count.div_ceil(4) * 4)?[..corner_count].to_vec();

            let errors = (0..clusters.len())
                .map(|_| reader.f32("a cluster error"))
                .collect::<Result<Vec<f32>, _>>()?;
            let bounds = (0..clusters.len())
                .map(|_| reader.sphere("a cluster sphere"))
                .collect::<Result<Vec<GroupBounds>, _>>()?;

            let group_count = reader.count("the group count", GROUP_MINIMUM)?;
            let mut groups = Vec::with_capacity(group_count);
            for _ in 0..group_count {
                let children =
                    reader.array("a group child", 4, |reader| reader.u32("a group child"))?;
                let parents =
                    reader.array("a group parent", 4, |reader| reader.u32("a group parent"))?;
                groups.push(ClusterGroup {
                    children,
                    parents,
                    error: reader.f32("a group error")?,
                    bounds: reader.sphere("a group sphere")?,
                });
            }

            let level = DagLevel {
                positions,
                clusters: MeshClusters {
                    clusters,
                    vertices,
                    corners,
                },
                errors,
                bounds,
                groups,
            };
            check_indices_are_in_range(&level, reader.at)?;
            levels.push(level);
        }

        if reader.at != bytes.len() {
            return Err(DagDecodeError {
                what: "there are bytes after the last level",
                at: reader.at,
            });
        }
        Ok(Self { levels })
    }
}

/// Every index a decoded level holds names something that level has.
///
/// **This is what makes [`ClusterDag::from_bytes`] safe to hand a wrong
/// `base_positions`.** Level 0's positions come from the caller rather than from
/// the file, so an array of the wrong length decodes without complaint and then
/// panics — or draws another mesh's geometry — in whoever walks the clusters.
/// The three ranges are the three ways that shows up, and each is checked here
/// rather than left as a precondition a caller has no way to satisfy: a
/// cluster's run inside the vertex array, a cluster's corners inside the corner
/// array, and every entry of the run inside the positions.
///
/// `at` is the reader's position, so the error points at the level that failed.
pub(super) fn check_indices_are_in_range(
    level: &DagLevel,
    at: usize,
) -> Result<(), DagDecodeError> {
    let refuse = |what| Err(DagDecodeError { what, at });
    for cluster in &level.clusters.clusters {
        let run = (cluster.vertex_offset as usize)..;
        let Some(run) = level
            .clusters
            .vertices
            .get(run)
            .and_then(|run| run.get(..cluster.vertex_count as usize))
        else {
            return refuse("a cluster's vertex run is not inside the vertex array");
        };
        if level
            .clusters
            .corners
            .get(cluster.triangle_offset as usize..)
            .and_then(|corners| corners.get(..cluster.triangle_count as usize * 3))
            .is_none()
        {
            return refuse("a cluster's corners are not inside the corner array");
        }
        if run
            .iter()
            .any(|&vertex| vertex as usize >= level.positions.len())
        {
            return refuse("a cluster names a vertex the level does not have");
        }
    }
    // A corner indexes its own cluster's run, so the bound is the run's length
    // and not the array's — which is the whole difference between a corner and
    // an index, and a corner past its run reads a neighbouring cluster's vertex.
    for cluster in &level.clusters.clusters {
        let corners = &level.clusters.corners[cluster.triangle_offset as usize..]
            [..cluster.triangle_count as usize * 3];
        if corners
            .iter()
            .any(|&corner| u32::from(corner) >= cluster.vertex_count)
        {
            return refuse("a corner reaches past its own cluster's vertex run");
        }
    }
    Ok(())
}

fn push_count(bytes: &mut Vec<u8>, count: usize) {
    let count = u32::try_from(count)
        .unwrap_or_else(|_| unreachable!("a bake that produced 4 billion of anything"));
    bytes.extend_from_slice(&count.to_le_bytes());
}

fn push_floats(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

fn push_sphere(bytes: &mut Vec<u8>, sphere: GroupBounds) {
    push_floats(bytes, &sphere.center);
    bytes.extend_from_slice(&sphere.radius.to_le_bytes());
}

/// A forward walk over the artifact that refuses to read past its end.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, what: &'static str, length: usize) -> Result<&'a [u8], DagDecodeError> {
        let end = self
            .at
            .checked_add(length)
            .ok_or(DagDecodeError { what, at: self.at })?;
        let slice = self
            .bytes
            .get(self.at..end)
            .ok_or(DagDecodeError { what, at: self.at })?;
        self.at = end;
        Ok(slice)
    }

    fn u32(&mut self, what: &'static str) -> Result<u32, DagDecodeError> {
        let word = self.take(what, 4)?;
        Ok(u32::from_le_bytes(word.try_into().unwrap_or_else(|_| {
            unreachable!("take returned the length asked for")
        })))
    }

    fn f32(&mut self, what: &'static str) -> Result<f32, DagDecodeError> {
        Ok(f32::from_bits(self.u32(what)?))
    }

    fn sphere(&mut self, what: &'static str) -> Result<GroupBounds, DagDecodeError> {
        Ok(GroupBounds {
            center: [self.f32(what)?, self.f32(what)?, self.f32(what)?],
            radius: self.f32(what)?,
        })
    }

    /// A count, refused unless `stride` bytes of it each could still be read.
    ///
    /// **The bound is the point**: without it a corrupt count reserves capacity
    /// the file never had, which is an allocation decided by the file rather
    /// than by the reader. It is not a validity check — the elements are read
    /// and can still run out — it is what keeps the failure a decode error
    /// instead of an out-of-memory abort.
    fn count(&mut self, what: &'static str, stride: usize) -> Result<usize, DagDecodeError> {
        let count = self.u32(what)? as usize;
        let available = self.bytes.len() - self.at;
        if count.saturating_mul(stride) > available {
            return Err(DagDecodeError { what, at: self.at });
        }
        Ok(count)
    }

    /// A counted array of `stride`-byte elements.
    fn array<T>(
        &mut self,
        what: &'static str,
        stride: usize,
        mut element: impl FnMut(&mut Self) -> Result<T, DagDecodeError>,
    ) -> Result<Vec<T>, DagDecodeError> {
        let count = self.count(what, stride)?;
        let mut values = Vec::with_capacity(count);
        for _ in 0..count {
            values.push(element(self)?);
        }
        Ok(values)
    }
}
