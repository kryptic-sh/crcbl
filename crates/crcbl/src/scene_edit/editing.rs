//! The editing verbs: recording panel edits, applying commands, and walking the history.

use super::*;

impl Document {
    /// Turns the edits a panel **has already made** to `id`'s component in
    /// `system` in one frame into one [`EditCommand`], so that they land in
    /// the log like every other edit: a [`EditCommand::SetProperty`] for one
    /// leaf, and an [`EditCommand::Batch`] of them for several — what a row
    /// writing several leaves at once makes, as the rotation row writes all
    /// four of a quaternion, so one undo puts them all back together. Each of
    /// `switches` — an enum's variant picked in the same frame, which the
    /// panel made after every edit — is an [`EditCommand::SetVariant`] after
    /// them.
    ///
    /// # Why this rewinds first
    ///
    /// [`crate::ui::tree::Ui::inspector`] edits the `&mut dyn Reflect` it is
    /// handed and then *reports* what it did, as a `FieldEdit` of a path, the
    /// value the field held and the value it holds now. By the time a caller
    /// sees that report the write has happened, so handing the new value
    /// straight to [`apply`](Self::apply) would produce an inverse reading
    /// "set it to what it already is" — an undo that undoes nothing, and the
    /// one failure that would pass every test asserting the command was
    /// recorded.
    ///
    /// So each `before` is written back first — the switches newest first,
    /// then the edits newest first, the reverse of the order the panel made
    /// them in — putting the component where the panel found it, and the
    /// command is then applied over the top. **This is the
    /// only field write in the crate**, and it exists to make sure the command
    /// is the thing that does the editing: the value it restores came out of
    /// the same leaf a moment earlier, so nothing is invented and the inverse
    /// the log records is exact.
    ///
    /// # Errors
    ///
    /// [`EditError::NoEntity`] for an id this document does not hold,
    /// [`EditError::NotAttached`] for a system that does not hold it, or
    /// [`EditError::Path`] if the path names nothing in that component or the
    /// leaf refuses either value. A refusal on the way back in leaves the
    /// rewind standing, which is the panel's own `before` and so still a value
    /// the document held. [`EditError::Playing`] in play mode, after the rewind
    /// — so the panel's write does not stand either. [`EditError::Invalid`]
    /// for a value the component's rule refuses, which leaves the rewind
    /// standing too.
    ///
    /// # A drag
    ///
    /// With `gesture`, the command is recorded through
    /// [`apply_in`](Self::apply_in), so a field dragged over many frames — one
    /// report a frame — is one entry whose undo goes back to where the drag
    /// began.
    pub fn record_edits(
        &mut self,
        id: SceneEntityId,
        system: &str,
        edits: &[FieldEdit],
        switches: &[VariantEdit],
        gesture: Option<Gesture>,
    ) -> Result<(), EditError> {
        if edits.is_empty() && switches.is_empty() {
            return Ok(());
        }
        let component = self.component_of(id, system)?;
        for switch in switches.iter().rev() {
            restore_path(component, &switch.path, &switch.before)?;
        }
        for edit in edits.iter().rev() {
            set_path(component, &edit.path, &edit.before)?;
        }
        // After the rewind, so a panel's write into a playing scene is taken
        // back rather than left standing beside the refusal.
        self.refuse_in_play()?;
        let sets = edits.iter().map(|edit| EditCommand::SetProperty {
            entity: id,
            system: system.to_owned(),
            path: edit.path.clone(),
            value: edit.after.clone(),
        });
        let variants = switches.iter().map(|switch| EditCommand::SetVariant {
            entity: id,
            system: system.to_owned(),
            path: switch.path.clone(),
            value: switch.after.clone(),
        });
        let command = EditCommand::one_or_batch(sets.chain(variants).collect());
        match gesture {
            Some(gesture) => self.apply_in(command, gesture),
            None => self.apply(command),
        }
    }

    /// Applies `command` and records it with the inverse it produced — or,
    /// in a document whose edits are [routed](Self::route_edits), holds it
    /// for the server and changes nothing.
    ///
    /// An [`EditCommand::OffsetProperty`] is resolved as it applies: the sum
    /// is written, and the log records the [`EditCommand::SetProperty`] of
    /// it — see [`apply_resolved`](Self::apply_resolved).
    ///
    /// The collider of whatever it touched is rebuilt afterwards, because a
    /// brick that moved and a collider that did not is a scene that draws in
    /// one place and picks in another.
    ///
    /// # Errors
    ///
    /// [`EditError::NoEntity`] for an id this document does not hold, or
    /// [`EditError::Path`] carrying the component's own refusal — in which case
    /// nothing was written and nothing was recorded — or [`EditError::Playing`]
    /// in play mode, which writes and records nothing either.
    /// [`EditError::Invalid`] for a property write that would leave a value
    /// its component's rule refuses, which is put back and not recorded.
    pub fn apply(&mut self, command: EditCommand) -> Result<(), EditError> {
        self.apply_resolved(command, None).map(drop)
    }

    /// [`apply`](Self::apply), or [`apply_in`](Self::apply_in) with
    /// `gesture`, handing back the command as it applied: each offset as the
    /// property set of the value it wrote, and everything else as it was
    /// asked — what the log records, and what a server tells every client it
    /// applied, so that each copy writes the same values whatever it held.
    /// [`None`] when the document is [routed](Self::route_edits) and held
    /// the command instead.
    ///
    /// # Errors
    ///
    /// As [`apply`](Self::apply), and [`EditError::Offset`] for an offset of
    /// a leaf holding no number of its kind.
    pub fn apply_resolved(
        &mut self,
        command: EditCommand,
        gesture: Option<Gesture>,
    ) -> Result<Option<EditCommand>, EditError> {
        self.refuse_in_play()?;
        let Some(command) = self.route(command, gesture) else {
            return Ok(None);
        };
        let Performed { done, undo } = self.perform_valid(&command)?;
        self.resolve_meshes();
        match gesture {
            Some(gesture) => self.log.record_in(done.clone(), undo, gesture),
            None => self.log.record(done.clone(), undo),
        }
        Ok(Some(done))
    }

    /// `command` with each spawn's id — a stand-in — and every mention of it
    /// replaced by an id no entity of this document holds or has held, the
    /// first spawn taking the lowest: what a server applies for an
    /// [`EditOp::ApplyFresh`], so two clients' spawns never ask for one id.
    /// See the `route` module's docs.
    ///
    /// # Errors
    ///
    /// [`EditError::NoFreshId`] when the ids run out before the spawns do.
    pub fn fresh_spawns(&self, command: EditCommand) -> Result<EditCommand, EditError> {
        // From the high-water mark, which no held id is above; one a spawn
        // filed at the very top of the range sits on it, and is skipped.
        let mut free = (self.ids.next_id().0..=u32::MAX)
            .map(SceneEntityId)
            .filter(|id| self.ids.entity(*id).is_none());
        let mut given = BTreeMap::new();
        for stand_in in command.spawned() {
            if let btree_map::Entry::Vacant(entry) = given.entry(stand_in) {
                entry.insert(free.next().ok_or(EditError::NoFreshId)?);
            }
        }
        Ok(command.map_entities(&mut |id| given.get(&id).copied().unwrap_or(id)))
    }

    /// A new [`Gesture`], distinct from every one before it: what a drag passes
    /// to [`apply_in`](Self::apply_in) for each write it makes.
    pub fn begin_gesture(&mut self) -> Gesture {
        self.gestures += 1;
        Gesture(self.gestures)
    }

    /// [`apply`](Self::apply), as one write of `gesture`: a property set, or a
    /// batch of them, folds into the gesture's entry whatever leaves it names,
    /// so the whole drag is one undo. See [`UndoLog`].
    ///
    /// # Errors
    ///
    /// As [`apply`](Self::apply).
    pub fn apply_in(&mut self, command: EditCommand, gesture: Gesture) -> Result<(), EditError> {
        self.apply_resolved(command, Some(gesture)).map(drop)
    }

    /// Removes every entity of `ids` from the scene, as one entry of an
    /// [`EditCommand::Delete`] each — so one undo brings them all back under
    /// the same ids, components and all. No ids, no entry.
    ///
    /// # Errors
    ///
    /// [`EditError::NoEntity`] for an id this document does not hold, or
    /// [`EditError::Playing`] in play mode, in which case nothing is deleted
    /// and nothing is recorded.
    pub fn delete(&mut self, ids: &[SceneEntityId]) -> Result<(), EditError> {
        if ids.is_empty() {
            return Ok(());
        }
        self.apply(EditCommand::one_or_batch(
            ids.iter()
                .map(|&entity| EditCommand::Delete { entity })
                .collect(),
        ))
    }

    /// Copies every entity of `ids` into a new entity in the same systems,
    /// and returns the new entities' ids in the same order. No ids, no entry.
    ///
    /// An [`EditCommand::Spawn`] per original, of every one of its rows,
    /// under the next ids the document would hand out — one entry, so one
    /// undo takes every copy back. Each copy is its original's component to
    /// the bit and its undo is the spawn's own inverse: there is no duplicate
    /// variant whose inverse could be wrong on its own. A copy stands where
    /// its original does, which is what a caller moving it next expects.
    ///
    /// **A copy is unnamed.** A name says which entity this is, and two
    /// entities answering to "Gate" is the confusion a name exists to end;
    /// numbering it `Gate (2)` would invent a name nobody chose, which a
    /// person then renames anyway. [`paste`](Self::paste) follows the same
    /// rule: a clipping's name comes along only while nothing else bears it.
    ///
    /// # Errors
    ///
    /// [`EditError::NoEntity`] for an id this document does not hold, or
    /// [`EditError::Scene`] if the component would not serialise, or
    /// [`EditError::Playing`] in play mode.
    pub fn duplicate(&mut self, ids: &[SceneEntityId]) -> Result<Vec<SceneEntityId>, EditError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let first = self.ids.next_id().0;
        let mut copies = Vec::with_capacity(ids.len());
        let mut spawns = Vec::with_capacity(ids.len());
        for (copy, &id) in (first..).map(SceneEntityId).zip(ids) {
            copies.push(copy);
            spawns.push(EditCommand::Spawn {
                entity: copy,
                rows: self.rows(id)?,
                name: None,
            });
        }
        self.apply(EditCommand::one_or_batch(spawns))?;
        Ok(copies)
    }

    /// The clipboard text for every entity of `ids`, in that order: each
    /// one's every system's row and its name, in [`clipboard`]'s
    /// format.
    ///
    /// # Errors
    ///
    /// As [`duplicate`](Self::duplicate).
    pub fn copy(&mut self, ids: &[SceneEntityId]) -> Result<String, EditError> {
        let mut clipped = Vec::with_capacity(ids.len());
        for &id in ids {
            let rows = self.rows(id)?;
            let name = self
                .scene
                .entity_name(id)
                .map(|name| name.as_str().to_owned());
            clipped.push(
                crate::scene_edit::clipboard::Clipped::of(rows, name)
                    .ok_or(EditError::NoEntity(id))?,
            );
        }
        Ok(crate::scene_edit::clipboard::encode(clipped))
    }

    /// Spawns every entity the clipboard text `text` names, under ids this
    /// document hands out fresh, and returns them in the text's order.
    ///
    /// One [`EditCommand::Batch`], so one undo takes the whole paste back — and
    /// a paste with one entity the scene cannot hold spawns none of them. A
    /// clipping's name comes along **only while no entity in the scene bears
    /// it**, nor an earlier one in the same paste — the rule a
    /// [`duplicate`](Self::duplicate) follows, so a copy pasted back into the
    /// scene it came from is unnamed and one pasted into another keeps its name.
    ///
    /// # Errors
    ///
    /// [`EditError::Paste`] if the text is not a clipping, [`EditError::Name`]
    /// if a clipping's name is not a name, and otherwise as a spawn:
    /// [`EditError::NoSystem`] for a system this scene does not list,
    /// [`EditError::Attached`] for a clipping naming one system twice, or
    /// [`EditError::Scene`] for a row that is not that system's component.
    /// [`EditError::Playing`] in play mode, before the text is read.
    pub fn paste(&mut self, text: &str) -> Result<Vec<SceneEntityId>, EditError> {
        // Before the text is read, so a paste into a playing scene says why it
        // was refused rather than what was wrong with the clipboard.
        self.refuse_in_play()?;
        let entities = crate::scene_edit::clipboard::decode(text).map_err(EditError::Paste)?;
        let mut taken: Vec<EntityName> = self.scene.entity_names().values().cloned().collect();
        let first = self.ids.next_id().0;
        let mut ids = Vec::with_capacity(entities.len());
        let mut spawns = Vec::with_capacity(entities.len());
        for (id, clipped) in (first..).map(SceneEntityId).zip(entities) {
            let name = clipped
                .name
                .as_deref()
                .map(EntityName::new)
                .transpose()
                .map_err(EditError::Name)?
                .filter(|name| !taken.contains(name));
            taken.extend(name.clone());
            ids.push(id);
            spawns.push(EditCommand::Spawn {
                entity: id,
                rows: clipped.rows(),
                name,
            });
        }
        if !spawns.is_empty() {
            self.apply(EditCommand::Batch(spawns))?;
        }
        Ok(ids)
    }

    /// Steps back over the most recent applied command.
    ///
    /// Returns whether there was one — or, in a document whose edits are
    /// [routed](Self::route_edits), holds the undo for the server, whose
    /// history it steps, and returns `true`. The inverse is applied and **not**
    /// recorded: the entry it came from already holds both halves, so the log
    /// is walked rather than grown.
    ///
    /// # Errors
    ///
    /// [`EditError`] if the entity the entry names is not where the log left
    /// it. Every edit goes through the log, so that is a document whose history
    /// was walked out of order — a condition a caller can report rather than a
    /// panic. [`EditError::Playing`] in play mode, leaving the log where it was.
    pub fn undo(&mut self) -> Result<bool, EditError> {
        self.refuse_in_play()?;
        if self.route_step(EditOp::Undo) {
            return Ok(true);
        }
        let Some(command) = self.log.undo() else {
            return Ok(false);
        };
        self.replay(&command)?;
        Ok(true)
    }

    /// Steps forward over the entry just above the log's position, if there is
    /// one. Returns whether there was — or, routed, holds the redo for the
    /// server as [`undo`](Self::undo) holds an undo.
    ///
    /// # Errors
    ///
    /// As [`Document::undo`].
    pub fn redo(&mut self) -> Result<bool, EditError> {
        self.refuse_in_play()?;
        if self.route_step(EditOp::Redo) {
            return Ok(true);
        }
        let Some(command) = self.log.redo() else {
            return Ok(false);
        };
        self.replay(&command)?;
        Ok(true)
    }
}
