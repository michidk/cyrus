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
    pub fn restore_original_ropes(
        &mut self,
        initialized_ids: &[u32],
        records: &[SaveRope],
        objects: &[SaveObject],
    ) -> Result<()> {
        anyhow::ensure!(
            initialized_ids.len() == self.ropes.len() && records.len() == self.ropes.len(),
            "world {} original ropes: initialized and saved owner counts disagree",
            self.world
        );
        anyhow::ensure!(
            objects
                .iter()
                .all(|object| object.rope_id == 0 && object.attachment.is_none()),
            "original rope attachments require complete attachment binding"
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
                attachments: vec![],
            });
            replacements.push((index, replacement));
        }
        for (index, replacement) in replacements {
            self.ropes[index] = replacement;
        }
        Ok(())
    }
}
