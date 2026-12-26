//! Picking and placement: what a ray hits, and where an entity stands.

use super::*;

impl Document {
    /// The nearest entity `ray` hits, or [`None`] where it hits nothing — or
    /// where the nearest thing it hits is a [`Hit::Spawned`] entity standing
    /// in front, which [`hit`](Self::hit) tells apart.
    ///
    /// **Only entities with a collider pick** (`docs/editor.md`, _The
    /// viewport, picking and gizmos_), which is why `sync_colliders`, in
    /// `scene_edit::loading`, runs after a load and after every edit that moves
    /// something.
    #[must_use]
    pub fn pick(&mut self, ray: &Ray) -> Option<SceneEntityId> {
        self.hit(ray)?.scene()
    }

    /// The nearest thing `ray` hits: one of the scene's entities, or one a
    /// playing module spawned into a runtime system a play action picks
    /// from — the only spawned entities given a collider, see
    /// [`picked_runtime`](Self::picked_runtime).
    #[must_use]
    pub fn hit(&mut self, ray: &Ray) -> Option<Hit> {
        let entity = self.world.system_mut::<PhysicsSystem>()?.cast_ray(ray)?.0;
        Some(self.ids.id(entity).map_or(Hit::Spawned(entity), Hit::Scene))
    }

    /// [`hit`](Self::hit), taking the ray a viewport pixel unprojects to.
    ///
    /// The join between [`crate::render::Camera::ray_through`], which answers
    /// in render space's `f32`, and [`PhysicsSystem::cast_ray`], which asks in
    /// simulation space's `f64`. One place, because a widening written twice is
    /// a widening that can disagree with itself.
    #[must_use]
    pub fn hit_ray(&mut self, ray: &ViewRay) -> Option<Hit> {
        self.hit(&Ray::new(widen(ray.origin), widen(ray.direction)))
    }

    /// [`pick`](Self::pick), taking the ray a viewport pixel unprojects to,
    /// through [`hit_ray`](Self::hit_ray).
    #[must_use]
    pub fn pick_ray(&mut self, ray: &ViewRay) -> Option<SceneEntityId> {
        self.hit_ray(ray)?.scene()
    }

    /// Where `id` stands and how far it reaches, in render space — what a
    /// selection's bounds are drawn from.
    ///
    /// [`None`] for an id this document does not hold.
    #[must_use]
    pub fn bounds(&mut self, id: SceneEntityId) -> Option<(Vec3, Vec3)> {
        let entity = self.ids.entity(id)?;
        self.placed(entity)
    }

    /// The entities a playing module spawned that the vocabulary can place —
    /// a [runtime](crate::registry::Registry::register_runtime) component's,
    /// towers' creeps — in the order they are drawn. Empty while editing.
    ///
    /// **Drawn, and nothing else.** They have no [`SceneEntityId`], so the
    /// [`outline`](Self::outline) does not list them, no command can name
    /// them, and a save has no row to write them as; a click does not select
    /// one — only the scene's systems, and a runtime system a running game's
    /// play action picks from, are given colliders, and a click on one of the
    /// latter is a play pick ([`set_runtime_pick`](Self::set_runtime_pick))
    /// rather than a selection; and [`stop`](Self::stop) throws away the world
    /// they are in.
    #[must_use]
    pub fn spawned(&mut self) -> Vec<Entity> {
        self.registry.runtime_entities(&mut self.world)
    }

    /// Where a [`spawned`](Self::spawned) entity stands and how far it
    /// reaches, in render space.
    ///
    /// [`None`] for an entity no longer in the world, and for one of the
    /// scene's — [`bounds`](Self::bounds) answers for those, by id.
    #[must_use]
    pub fn spawned_bounds(&mut self, entity: Entity) -> Option<(Vec3, Vec3)> {
        if self.ids.id(entity).is_some() {
            return None;
        }
        self.placed(entity)
    }

    /// `id`'s placement, turned as its placing component says: the box a
    /// greybox instance is drawn as and the selection outlined by, in
    /// simulation space. [`bounds`](Self::bounds) is the world-axis box
    /// around it.
    ///
    /// [`None`] for an id this document does not hold, and for an entity
    /// nothing places.
    #[must_use]
    pub fn placement(&mut self, id: SceneEntityId) -> Option<OrientedBox> {
        let entity = self.ids.entity(id)?;
        self.registry.placement(&mut self.world, entity)
    }

    /// [`placement`](Self::placement), for a [`spawned`](Self::spawned)
    /// entity: [`None`] for one no longer in the world, and for one of the
    /// scene's.
    #[must_use]
    pub fn spawned_placement(&mut self, entity: Entity) -> Option<OrientedBox> {
        if self.ids.id(entity).is_some() {
            return None;
        }
        self.registry.placement(&mut self.world, entity)
    }

    /// `entity`'s placement as the render-space box with the world's axes
    /// around it: what [`bounds`](Self::bounds) and
    /// [`spawned_bounds`](Self::spawned_bounds) both answer with.
    ///
    /// The centre and the reach are narrowed apart, as they were before a
    /// placement could turn, so an unturned box's corners are the same `f32`s
    /// they always were.
    pub(super) fn placed(&mut self, entity: Entity) -> Option<(Vec3, Vec3)> {
        let placement = self.registry.placement(&mut self.world, entity)?;
        let (centre, reach) = (narrow(placement.centre), narrow(placement.reach()));
        Some((centre - reach, centre + reach))
    }
}
