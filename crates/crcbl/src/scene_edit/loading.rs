//! Loading a scene into a world, its picking colliders, and the space conversions.

use super::*;

/// A world of `registry`'s systems and this tool's picking physics, with the
/// scene at `dir`, read through `source`, loaded into it and every entity given
/// its collider — what [`Document::open`] and play's restore both build.
pub(super) fn load(
    source: &dyn AssetSource,
    dir: &Path,
    registry: &Registry,
) -> Result<(World, Scene, IdMap), EditError> {
    let mut world = World::new();
    registry.register_systems(&mut world);
    // Every pick goes through it, and an entity with no collider does not
    // pick. Registered here rather than by the registry: a scene's chunks are
    // the registry's business and the way this tool selects things is not.
    world.register_system(Box::new(PhysicsSystem::new()));

    let (scene, ids) = Scene::load(source, dir, &registry.codecs(), &mut world)?;
    sync_scene_colliders(registry, &mut world, &scene, &ids);
    Ok((world, scene, ids))
}

/// [`sync_colliders`] over every entity the scene's systems hold: after a load,
/// and after a tick of play has moved whatever its modules moved.
pub(super) fn sync_scene_colliders(
    registry: &Registry,
    world: &mut World,
    scene: &Scene,
    ids: &IdMap,
) {
    for system in scene.systems() {
        let entities = registry.entities(world, ids, system);
        sync_colliders(registry, world, entities);
    }
}

/// `files`, keyed the way a source rooted at the scene directory reads them —
/// a scene in memory, for a load or a check that wants no directory.
pub(super) fn memory_source(files: BTreeMap<String, String>) -> Result<MemorySource, EditError> {
    let mut source = MemorySource::new();
    for (key, text) in files {
        source
            .insert(Path::new(&key), text.into_bytes())
            .map_err(|source| EditError::Write { key, source })?;
    }
    Ok(source)
}

/// Gives every entity in `entities` the collider a ray picks it by, replacing any
/// it already had, from the [`crate::registry::Placement`]
/// [`Registry::placement`] answers for it — and takes the collider of one it
/// answers none for.
///
/// Called once after a load and again after any edit that moved or resized the
/// thing edited — **not** only after a load. A collider left where the entity
/// used to be is the failure this exists to prevent, and it is one a picture
/// would not show: the thing draws in its new place and picks in its old one.
///
/// An entity none of whose components is a thing in space — `apps/puppet`'s
/// `Sun` is the case — has no collider and so cannot be picked, which is the
/// honest answer rather than a box at the origin. That includes one whose
/// placing component was just detached: a collider left behind would pick a
/// thing nothing draws.
///
/// Kinematic bodies: the body is what the broadphase tracks, and nothing moves
/// it but this — no velocity is ever given to one, so a tick of play leaves it
/// where the last sync put it.
///
/// **These are picking boxes, never simulated bodies.** A scene that plays
/// with [`crate::scene_physics`] simulates its bodies in that module's own
/// [`Simulation`](crate::scene_physics::Simulation) system, a type of its own,
/// so the [`PhysicsSystem`] found here is still this tool's and setting a
/// kinematic box cannot overwrite a body being simulated. The simulation
/// writes each body's pose into its placing component, and the sync after a
/// tick reads it from there like any other move.
pub(super) fn sync_colliders(
    registry: &Registry,
    world: &mut World,
    entities: impl IntoIterator<Item = Entity>,
) {
    let placements: Vec<(Entity, Option<OrientedBox>)> = entities
        .into_iter()
        .map(|entity| (entity, registry.placement(world, entity)))
        .collect();
    let Some(phys) = world.system_mut::<PhysicsSystem>() else {
        return;
    };
    for (entity, placement) in placements {
        let Some(placement) = placement.filter(|placement| {
            let buildable = can_pick_by(placement);
            if !buildable {
                crate::log::warn!(
                    "editor: {entity:?} is placed as a box no collider can be — \
                     {placement:?}; it cannot be picked until its component is fixed"
                );
            }
            buildable
        }) else {
            phys.remove_entity(entity);
            continue;
        };
        let transform = Transform::new(placement.centre, placement.rotation);
        phys.set_body(entity, RigidBody::new_kinematic());
        phys.set_transform(entity, transform);
        // A box on the turned transform turns with it in the query world, so
        // a ray picks the turned box itself.
        phys.set_collider(
            entity,
            &ColliderComponent::Box {
                offset: DVec3::ZERO,
                half_extents: placement.half_extents,
                is_trigger: false,
            },
            &transform,
        );
    }
}

/// Whether `placement` is a box the physics can build a collider for: every
/// number finite and no half extent below zero.
///
/// A registered component's rule ([`crate::registry::Validate`]) should keep
/// any other placement out of a document, but a component without one — or a
/// value written past the commands — would otherwise reach `BoxCollider::new`'s
/// assertion and take the editor down. Such an entity is left unpickable
/// instead, and the warning names it.
fn can_pick_by(placement: &OrientedBox) -> bool {
    placement.centre.is_finite()
        && placement.half_extents.is_finite()
        && placement.half_extents.min_element() >= 0.0
        && placement.rotation.is_finite()
}

/// Simulation space's `f64`, from render space's `f32`.
pub(super) fn widen(value: Vec3) -> DVec3 {
    DVec3::new(f64::from(value.x), f64::from(value.y), f64::from(value.z))
}

/// Render space's `f32`, from simulation space's `f64`.
///
/// The lossy direction, and the safe one to be lossy in: this is what a picture
/// is drawn from, and the engine's `WorldPos` rule (`docs/backends.md`) is
/// that plain `Vec3` is only ever camera-relative render space.
#[allow(clippy::cast_possible_truncation)]
pub(super) fn narrow(value: DVec3) -> Vec3 {
    Vec3::new(value.x as f32, value.y as f32, value.z as f32)
}

/// Where a scene at `scene` reads its meshes' assets from when the command
/// line names no `--assets`: the nearest directory above it holding a
/// `Cargo.toml` — the game's own root — or, outside any project, the
/// directory holding the scene.
///
/// The game's root rather than the scene's directory so an asset key keeps
/// naming the same file when a scene moves between the game's folders: a key
/// relative to the scene would break on every such move (decided 2026-10-01).
pub fn asset_root(scene: &Path) -> PathBuf {
    let scene = std::path::absolute(scene).unwrap_or_else(|_| scene.to_path_buf());
    let holding = scene.parent().map(Path::to_path_buf).unwrap_or_default();
    holding
        .ancestors()
        .find(|dir| dir.join(PROJECT_MARKER).is_file())
        .map_or(holding.clone(), Path::to_path_buf)
}
