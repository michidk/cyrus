//! Map marker preparation and the deferred map-update queue.
use super::*;

impl ScriptWorld {
    /// Prepare ordinary-world markers from the matching sidecar before script execution.
    /// Preparation is atomic and cannot replace marker state within a world generation.
    pub fn prepare_markers(&mut self, data: &Animations) -> Result<()> {
        data.require_version()?;
        anyhow::ensure!(
            data.world == self.world
                && data.metadata["script_content_id"].as_str() == Some(&self.content_id),
            "world {} marker/script cache generation mismatch; re-export the world",
            self.world
        );
        anyhow::ensure!(
            self.markers.is_none(),
            "world {} markers already prepared",
            self.world
        );
        self.markers = Some(
            super::super::markers::Markers::prepare(&data.metadata)
                .with_context(|| format!("world {} marker preparation", self.world))?,
        );
        Ok(())
    }

    /// Actors registered as moved and awaiting regional selection, in registration order.
    pub fn pending_map_updates(&self) -> &[usize] {
        self.map_updates.as_slice()
    }

    /// Consume movement registrations before regional selection, in first-registration order.
    /// View coordinates use Q8 units. The caller supplies the original VM map-exclusion state.
    /// Excluded passes consume registrations without changing cell membership.
    pub fn flush_map_updates(&mut self, view: [i32; 3], excluded: bool) -> Result<()> {
        self.consume_map_updates(view, excluded)
    }

    pub(super) fn consume_map_updates(&mut self, view: [i32; 3], excluded: bool) -> Result<()> {
        if self.map_updates.is_empty() {
            return Ok(());
        }
        if self.actor_lists.is_none() {
            self.actor_lists = Some(super::super::order::ActorLists::new(&self.actors)?);
        }
        let pending = self.map_updates.take();
        if excluded {
            return Ok(());
        }
        let spatial = self
            .spatial
            .as_ref()
            .context("deferred movement spatial state unavailable")?;
        let lists = self.actor_lists.as_mut().expect("actor lists prepared");
        for index in pending {
            let actor = &self.actors[index];
            if !matches!(actor.source, ScriptActorSource::RestoredCreated(_))
                && actor
                    .placement()
                    .is_none_or(|placement| placement.active != 0)
            {
                continue;
            }
            let pose = spatial.actor(index)?;
            lists
                .relocate(index, pose.local.position, pose.linked_position, view)
                .with_context(|| {
                    format!(
                        "world {} instance {index} actor {} deferred relocation",
                        self.world,
                        actor.name()
                    )
                })?;
        }
        Ok(())
    }
}
