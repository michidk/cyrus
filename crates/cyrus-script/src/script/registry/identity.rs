//! Generation, bounds and retirement checks for logical actor handles.
use super::*;

impl ScriptWorld {
    /// Session generation shared by all handles issued by this world.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Logical records in registry order, including retired records for inspection.
    pub fn actors(&self) -> &[ScriptActor] {
        &self.actors
    }
    /// Handle for an indexed record, including records retained for diagnostics after cleanup.
    /// Operations on a retired created receiver return an unsupported error.
    pub fn id(&self, index: usize) -> Result<ScriptActorId> {
        anyhow::ensure!(
            index < self.actors.len(),
            "world {} instance {index} absent",
            self.world
        );
        Ok(ScriptActorId {
            generation: self.generation,
            index,
        })
    }
    pub(super) fn resolve(&self, actor: ScriptActorId) -> Result<usize> {
        anyhow::ensure!(
            actor.generation == self.generation,
            "stale script actor generation {} in world {} generation {}",
            actor.generation,
            self.world,
            self.generation
        );
        self.id(actor.index)?;
        let receiver = &self.actors[actor.index];
        anyhow::ensure!(
            !receiver.created_retired,
            "world {} retired created receiver {} {} is unsupported",
            self.world,
            actor.index,
            receiver.name()
        );
        Ok(actor.index)
    }
}
