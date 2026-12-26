//! Performing a command and its inverse, and the rule check that puts a refused write back.

use super::*;

impl Document {
    /// [`perform`](Self::perform), then puts it back and refuses it if a
    /// property write left a value its component's rule refuses — the body
    /// [`apply`](Self::apply) and [`apply_in`](Self::apply_in) share. See the
    /// module docs of `scene_edit::validation`.
    pub(super) fn perform_valid(&mut self, command: &EditCommand) -> Result<Performed, EditError> {
        let performed = self.perform(command)?;
        if let Err(error) = self.validated(&performed.done) {
            self.perform(&performed.undo)
                .expect("an inverse produced a moment ago applies");
            return Err(error);
        }
        self.sync_written(&performed.done);
        Ok(performed)
    }

    /// `text` about the entity `id`, as a problem names it: its name and id,
    /// or its id alone for an unnamed one.
    pub(super) fn about(&self, id: SceneEntityId, text: &str) -> String {
        match self.scene.entity_name(id) {
            Some(name) => format!("entity `{}` #{id}: {text}", name.as_str()),
            None => format!("entity #{id}: {text}"),
        }
    }

    /// Performs `command` without touching the log, and hands back what it
    /// came to and the command that undoes it — the body
    /// [`apply`](Self::apply) and [`replay`](Self::replay) share.
    pub(super) fn perform(&mut self, command: &EditCommand) -> Result<Performed, EditError> {
        let undo = match command {
            EditCommand::SetProperty {
                entity: id,
                system,
                path,
                value,
            } => {
                // The collider is rebuilt by the caller once the whole
                // command stands (`sync_written`): a write the rule refuses,
                // or one leaf of a batch's several, is no box to build.
                Ok(set_property(
                    self.component_of(*id, system)?,
                    *id,
                    system,
                    path,
                    value,
                )?)
            }
            EditCommand::SetVariant {
                entity: id,
                system,
                path,
                value,
            } => Ok(set_variant(
                self.component_of(*id, system)?,
                *id,
                system,
                path,
                value,
            )?),
            EditCommand::SetEnvironment { path, value } => self.set_environment(path, value),
            EditCommand::Spawn {
                entity: id,
                rows,
                name,
            } => self.spawn(*id, rows, name.as_ref()),
            EditCommand::Delete { entity: id } => self.remove(*id),
            EditCommand::Attach {
                entity: id,
                system,
                row,
            } => self.attach_row(*id, system, row),
            EditCommand::Detach { entity: id, system } => self.detach_row(*id, system),
            EditCommand::Rename { entity: id, name } => self.set_name(*id, name.clone()),
            EditCommand::ListSystem { system, at } => self.list_system(system, *at),
            EditCommand::UnlistSystem { system } => self.unlist_system(system),
            EditCommand::OffsetProperty {
                entity: id,
                system,
                path,
                by,
            } => return self.offset(*id, system, path, by),
            EditCommand::Batch(commands) => {
                let mut done = Vec::with_capacity(commands.len());
                let mut undo = Vec::with_capacity(commands.len());
                for command in commands {
                    match self.perform(command) {
                        Ok(performed) => {
                            done.push(performed.done);
                            undo.push(performed.undo);
                        }
                        Err(error) => {
                            for inverse in undo.iter().rev() {
                                self.perform(inverse)
                                    .expect("an inverse produced a moment ago applies");
                            }
                            return Err(error);
                        }
                    }
                }
                undo.reverse();
                return Ok(Performed {
                    done: EditCommand::Batch(done),
                    undo: EditCommand::Batch(undo),
                });
            }
        }?;
        Ok(Performed {
            done: command.clone(),
            undo,
        })
    }

    /// Adds `by` to the number in `id`'s leaf `path` in `system`, handing
    /// back the property set of the sum as what was done — so the log, its
    /// redo and a server's notice name the value written, not the offset.
    pub(super) fn offset(
        &mut self,
        id: SceneEntityId,
        system: &str,
        path: &str,
        by: &Value,
    ) -> Result<Performed, EditError> {
        let component = self.component_of(id, system)?;
        let value = get_path(component, path)?;
        let Some(sum) = offset_value(&value, by) else {
            return Err(EditError::Offset {
                entity: id,
                system: system.to_owned(),
                path: path.to_owned(),
                value,
                by: by.clone(),
            });
        };
        let undo = set_property(component, id, system, path, &sum)?;
        Ok(Performed {
            done: EditCommand::SetProperty {
                entity: id,
                system: system.to_owned(),
                path: path.to_owned(),
                value: sum,
            },
            undo,
        })
    }

    /// Creates `id` with a component per row of `rows`, called `name`, and
    /// hands back the delete that undoes it.
    ///
    /// Every row's system is checked before anything is spawned, and a row
    /// that will not read takes the whole entity back out — every system it
    /// had joined with it — so a refused spawn leaves nothing.
    pub(super) fn spawn(
        &mut self,
        id: SceneEntityId,
        rows: &[SystemRow],
        name: Option<&EntityName>,
    ) -> Result<EditCommand, EditError> {
        if self.ids.entity(id).is_some() {
            return Err(EditError::IdInUse(id));
        }
        if rows.is_empty() {
            return Err(EditError::NoComponent(id));
        }
        let mut codecs = Vec::with_capacity(rows.len());
        for (index, row) in rows.iter().enumerate() {
            if rows[..index]
                .iter()
                .any(|earlier| earlier.system == row.system)
            {
                return Err(EditError::Attached {
                    entity: id,
                    system: row.system.clone(),
                });
            }
            codecs.push(self.listed_codec(&row.system)?);
        }
        let entity = self.world.spawn();
        for (codec, row) in codecs.iter().zip(rows) {
            if let Err(error) = codec.attach_row(&mut self.world, entity, &row.row) {
                self.world.despawn(entity);
                self.world.sweep();
                return Err(error.into());
            }
        }
        // The id was free a moment ago and the entity is this call's own, so
        // both halves of the map are empty for them.
        assert!(
            self.ids.restore(id, entity),
            "a fresh entity under a free id is always filed",
        );
        // A free id holds no name — a delete took it with the entity — so
        // this names the entity or leaves it unnamed, and replaces nothing.
        self.scene.set_entity_name(id, name.cloned());
        sync_colliders(&self.registry, &mut self.world, [entity]);
        self.membership += 1;
        Ok(EditCommand::Delete { entity: id })
    }

    /// Removes `id` from the scene, and hands back the spawn that undoes it: the
    /// same id, every system's row read immediately before it went, and its
    /// name.
    ///
    /// The name goes with the entity: a scene holding a name for an id it does
    /// not hold is one [`Scene::save`] refuses to write.
    pub(super) fn remove(&mut self, id: SceneEntityId) -> Result<EditCommand, EditError> {
        let rows = self.rows(id)?;
        let entity = self.ids.entity(id).ok_or(EditError::NoEntity(id))?;
        self.world.despawn(entity);
        // Swept now rather than at the end of a tick, because nothing ticks
        // while the scene is edited: a despawned entity stays in every system
        // until a sweep, drawn, picked and saved.
        self.world.sweep();
        self.ids.remove(id);
        let name = self.scene.set_entity_name(id, None);
        self.membership += 1;
        self.prune_selection();
        Ok(EditCommand::Spawn {
            entity: id,
            rows,
            name,
        })
    }

    /// Every system holding `id`, in manifest order, with its component as one
    /// row's text — what a delete's undo, a duplicate and a copy are built
    /// from. Never empty: an id no system holds is [`EditError::NoEntity`].
    ///
    /// # Errors
    ///
    /// [`EditError::NoEntity`] for an id this document does not hold, and
    /// [`EditError::Scene`] for a component that would not serialise.
    pub fn rows(&mut self, id: SceneEntityId) -> Result<Vec<SystemRow>, EditError> {
        let entity = self.ids.entity(id).ok_or(EditError::NoEntity(id))?;
        let mut rows = Vec::new();
        for system in self.systems_of(id) {
            let codec = self.listed_codec(&system)?;
            let row =
                codec
                    .row(&mut self.world, entity)?
                    .ok_or_else(|| EditError::NotAttached {
                        entity: id,
                        system: system.clone(),
                    })?;
            rows.push(SystemRow { system, row });
        }
        // An id still in the map whose entity no system holds — one a playing
        // module despawned — has nothing to copy or bring back.
        if rows.is_empty() {
            return Err(EditError::NoEntity(id));
        }
        Ok(rows)
    }

    /// Applies a command the log handed back, discarding the inverse: the entry
    /// it came from is already holding the other half.
    pub(super) fn replay(&mut self, command: &EditCommand) -> Result<(), EditError> {
        let performed = self.perform(command)?;
        self.sync_written(&performed.done);
        self.resolve_meshes();
        Ok(())
    }
}

/// What [`Document::perform`] did: the command as it applied — an offset
/// resolved into the set of its sum — and the command that undoes it.
pub(super) struct Performed {
    pub(super) done: EditCommand,
    pub(super) undo: EditCommand,
}
