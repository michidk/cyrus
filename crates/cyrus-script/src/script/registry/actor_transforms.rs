//! Actor surface, sliding, spatial snapshots and transform refresh.
use super::*;

impl ScriptWorld {
    /// Commit the actor driver's stored surface, including assignments before a failed transition.
    /// SOUP water predicates consume this value without querying terrain again.
    pub fn set_actor_surface(
        &mut self,
        id: ScriptActorId,
        surface: cyrus_assets::surface::Surface,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        self.actors[index].surface = Some(surface);
        Ok(())
    }

    /// Acceptance-run and test tool: put the actor in or out of the slope response's slide, whose
    /// only writer is the ordinary slope response.
    #[cfg(feature = "test-support")]
    pub fn set_actor_sliding(&mut self, id: ScriptActorId, sliding: bool) -> Result<()> {
        let index = self.resolve(id)?;
        self.actors[index]
            .control
            .as_mut()
            .with_context(|| format!("set sliding: actor {index} has no control state"))?
            .slide_flag = u8::from(sliding);
        Ok(())
    }

    /// Authoritative local and composed pose for this generation's actor.
    pub fn spatial(&self, id: ScriptActorId) -> Result<&super::super::ActorSpatial> {
        let index = self.resolve(id)?;
        self.spatial
            .as_ref()
            .context("spatial state not prepared")?
            .actor(index)
    }

    /// Snapshot local position and angles at the explicit ordinary actor update boundary.
    pub fn snapshot_spatial(&mut self, id: ScriptActorId) -> Result<()> {
        let index = self.resolve(id)?;
        self.spatial
            .as_mut()
            .context("spatial state not prepared")?
            .actor_mut(index)?
            .snapshot();
        self.refresh_linked_position(index)
    }

    /// Restore the current attribute-controlled axes after this actor's movement/script work.
    /// Matrix and family refresh remain separate later stages.
    pub fn restore_axis_locks(&mut self, id: ScriptActorId) -> Result<()> {
        let index = self.resolve(id)?;
        self.spatial
            .as_mut()
            .context("spatial state not prepared")?
            .actor_mut(index)?
            .restore_axis_locks(&self.actors[index].attributes)
            .with_context(|| format!("world {} instance {index} axis locks", self.world))
    }

    /// Refresh an unattached actor matrix without consuming its angle snapshot.
    pub fn refresh_transform(&mut self, id: ScriptActorId) -> Result<()> {
        let index = self.resolve(id)?;
        let selected = self.selected_player_index() == Some(index);
        let spatial = self
            .spatial
            .as_mut()
            .context("spatial state not prepared")?
            .actor_mut(index)?;
        if selected {
            spatial.refresh_player_transform()
        } else {
            spatial.refresh_transform()
        }
    }

    /// Explicit family pass, publishing attached model transforms even without geometry.
    /// Retains root model snapshots and selected geometry, radius and animation.
    /// Does not infer timing or actor update eligibility.
    pub fn refresh_families(&mut self) -> Result<()> {
        let spatial = self
            .spatial
            .as_mut()
            .context("spatial state not prepared")?;
        spatial
            .refresh_families()
            .with_context(|| format!("world {} attachment refresh", self.world))?;
        for (index, actor) in self.actors.iter_mut().enumerate() {
            if !spatial.is_initialized(index)? {
                continue;
            }
            let state = spatial.actor(index)?;
            if state.parent.is_none() {
                continue;
            }
            let pose = state
                .effective
                .context("refreshed family pose unavailable")?;
            let position = pose.position.map(|value| (value >> 8) as f32);
            actor.model.position = Some(position);
            if let Some(current) = actor.model.current.as_mut() {
                current.pose = pose;
                current.position = position;
            }
        }
        Ok(())
    }
}
