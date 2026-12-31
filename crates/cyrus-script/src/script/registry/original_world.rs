//! Saved rope owners bind against an independently initialized rope allocation.
use super::*;
use rgpre::import::savegame::{SaveObject, SaveRope};

impl ScriptWorld {
    /// Restore unattached original ropes without advancing their oscillators.
    ///
    /// Identities belong to the initialized allocation, in native construction order. The
    /// saved rope list must be that construction chain; other list topology is unavailable.
    /// Load keeps the initialized link array (preservation SAVEGAME.md, rope jump latch), so
    /// published geometry stays the initialized one until the next geometry pass.
    /// All validation occurs before the candidate world's rope state changes.
    /// Existing attachments require combined actor and rope restoration.
    pub fn restore_original_ropes(
        &mut self,
        initialized_ids: &[u32],
        records: &[SaveRope],
        objects: &[SaveObject],
    ) -> Result<()> {
        anyhow::ensure!(
            self.ropes.iter().all(|rope| rope.attachments.is_empty())
                && self.actors.iter().all(|actor| !actor
                    .control
                    .as_ref()
                    .is_some_and(|control| control.rope_attached)),
            "world {}: existing rope attachments require combined actor and rope restoration",
            self.world
        );
        anyhow::ensure!(
            objects
                .iter()
                .all(|object| object.rope_id == 0 && object.attachment.is_none()),
            "original rope attachments require complete attachment binding"
        );
        self.ropes = self.original_rope_replacements(initialized_ids, records, &BTreeMap::new())?;
        Ok(())
    }

    /// Restore actor fields and complete rope attachments atomically, without callbacks.
    ///
    /// Receivers and rope identities belong to independently initialized allocations.
    /// Saved link indices must fit those ropes. Fresh attachments prepend in SMOB
    /// order, retaining the saved node and signed motion. SMRP retains that list
    /// when the selected player is attached; unsupported orphan lists reject.
    /// Bindings must also include every currently attached receiver. Installed
    /// link geometry is retained without advancing any oscillator.
    /// See preservation SAVEGAME.md, "Rope jump latch", and SOUP.md, "Rope attachment".
    pub fn restore_original_actors_and_ropes(
        &mut self,
        bindings: &[(ScriptActorId, &SaveObject)],
        initialized_ids: &[u32],
        records: &[SaveRope],
    ) -> Result<()> {
        let mut bound = BTreeSet::new();
        let mut attached = BTreeSet::new();
        let mut attachments = BTreeMap::<u32, Vec<cyrus_game::rope::Attachment>>::new();
        for &(actor, object) in bindings {
            let index = self.resolve(actor)?;
            anyhow::ensure!(
                bound.insert(index),
                "world {} actor {index}: duplicate original receiver",
                self.world
            );
            let Some(saved) = object.rope_attachment().with_context(|| {
                format!(
                    "world {} actor {index}: original rope attachment",
                    self.world
                )
            })?
            else {
                continue;
            };
            let context = format!("world {} actor {index} rope {}", self.world, saved.rope_id);
            attached.insert(index);
            let rope_index = initialized_ids
                .iter()
                .position(|&id| id == saved.rope_id)
                .with_context(|| format!("{context}: saved rope identity absent"))?;
            let rope = self
                .ropes
                .get(rope_index)
                .with_context(|| format!("{context}: initialized rope allocation absent"))?;
            anyhow::ensure!(
                usize::try_from(saved.node).is_ok_and(|node| node < rope.links),
                "{context}: saved node {} outside {} initialized links",
                saved.node,
                rope.links
            );
            attachments.entry(saved.rope_id).or_default().insert(
                0,
                cyrus_game::rope::Attachment {
                    actor: index,
                    node: saved.node,
                    motion: saved.motion,
                },
            );
        }
        anyhow::ensure!(
            attached.is_empty()
                || self
                    .selected_player_index()
                    .is_some_and(|id| attached.contains(&id)),
            "world {}: original rope lists without an attached selected player are unsupported",
            self.world
        );
        for (index, actor) in self.actors.iter().enumerate() {
            anyhow::ensure!(
                !actor
                    .control
                    .as_ref()
                    .is_some_and(|control| control.rope_attached)
                    || bound.contains(&index),
                "world {} actor {index}: existing rope controller omitted from original bindings",
                self.world
            );
        }
        for rope in &self.ropes {
            for attachment in &rope.attachments {
                anyhow::ensure!(
                    bound.contains(&attachment.actor),
                    "world {} actor {}: existing rope attachment omitted from original bindings",
                    self.world,
                    attachment.actor
                );
            }
        }
        let ropes = self.original_rope_replacements(initialized_ids, records, &attachments)?;
        self.restore_original_actor_states_with_rope_bindings(bindings, &attached)?;
        self.ropes = ropes;
        Ok(())
    }

    fn original_rope_replacements(
        &self,
        initialized_ids: &[u32],
        records: &[SaveRope],
        attachments: &BTreeMap<u32, Vec<cyrus_game::rope::Attachment>>,
    ) -> Result<Vec<cyrus_game::rope::Rope>> {
        anyhow::ensure!(
            initialized_ids.len() == self.ropes.len() && records.len() == self.ropes.len(),
            "world {} original ropes: initialized and saved owner counts disagree",
            self.world
        );
        anyhow::ensure!(
            initialized_ids
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
                .len()
                == initialized_ids.len()
                && records
                    .iter()
                    .map(|record| record.rope_id)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == records.len(),
            "world {} original ropes: duplicate initialized or saved identity",
            self.world
        );
        let mut replacements = Vec::with_capacity(records.len());
        for (index, (&id, rope)) in initialized_ids.iter().zip(&self.ropes).enumerate() {
            let record = records
                .iter()
                .find(|record| record.rope_id == id)
                .with_context(|| {
                    format!(
                        "world {} initialized rope {id}: saved owner absent",
                        self.world
                    )
                })?;
            anyhow::ensure!(
                id != 0 && u32::from(record.runtime_identifier()) == id,
                "world {} rope {id}: runtime identity disagrees with saved owner",
                self.world
            );
            // The rope list follows the first word; every retained save links the construction
            // chain as [next, previous, next].
            let next = initialized_ids.get(index + 1).copied().unwrap_or(0);
            let previous = index.checked_sub(1).map_or(0, |i| initialized_ids[i]);
            anyhow::ensure!(
                record.list_references() == [next, previous, next],
                "rope {id}: list topology other than the construction chain unsupported"
            );
            anyhow::ensure!(
                record.active() == 1,
                "rope {id}: inactive rope state unsupported"
            );
            anyhow::ensure!(
                usize::try_from(record.link_count()).ok() == Some(rope.links),
                "rope {id}: saved link count disagrees with initialized allocation"
            );
            let swing = record.swing();
            anyhow::ensure!(
                swing.direction <= 1,
                "rope {id}: swing direction {} unsupported",
                swing.direction
            );
            let mut initialized = rope.clone();
            initialized.publish_geometry();
            let position = cyrus_game::rope::world_position(
                record.position_q8().map(|value| f64::from(value) / 256.0),
            );
            let mut replacement = rope.clone();
            replacement.position = position;
            replacement.heading = record.heading();
            replacement.kind = record.kind();
            replacement.maximum = record.maximum();
            replacement.speed = record.speed();
            replacement.restore_state(&cyrus_game::rope::RopeState {
                amplitude: swing.amplitude,
                phase: swing.phase,
                step: swing.step,
                push: swing.push,
                direction: swing.direction,
                previous_sum: swing.previous_sum,
                geometry: initialized.state().geometry,
                attachments: attachments.get(&id).map_or_else(Vec::new, |bindings| {
                    bindings
                        .iter()
                        .map(|binding| (binding.actor, binding.node, binding.motion))
                        .collect()
                }),
            });
            replacements.push(replacement);
        }
        Ok(replacements)
    }
}
