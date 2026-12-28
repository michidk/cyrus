//! Actor position queries and the selected player's initial spatial state.
use super::*;

impl ScriptWorld {
    /// Prepare ordinary map poses and unique attachment families transactionally.
    /// Separate map records retain position with cleared temporary orientation;
    /// standalone roles still require their own spatial owners.
    pub fn prepare_spatial(&mut self) -> Result<()> {
        anyhow::ensure!(
            self.spatial.is_none(),
            "world {} spatial state already prepared",
            self.world
        );
        self.spatial = Some(
            super::super::spatial::SpatialWorld::prepare(&self.actors)
                .with_context(|| format!("world {} spatial preparation", self.world))?,
        );
        Ok(())
    }

    pub(super) fn query_is_dead(
        &self,
        id: ScriptActorId,
        selected_player: Option<ScriptActorId>,
    ) -> Result<bool> {
        let index = self.resolve(id)?;
        if selected_player == Some(id)
            && self
                .globals
                .player_hit_inhibited()
                .context("IsDead: selected-player hit inhibition unavailable")?
        {
            return Ok(true);
        }
        Ok(self.actors[index]
            .control
            .as_ref()
            .context("IsDead: actor death lifecycle unavailable")?
            .ai_type
            == AiType::DEAD)
    }

    /// `FixSlaveAngle(axis, angle)`: a slave sets one local angle component so that, added to its
    /// master group's angle, the component equals `angle` modulo 2048. The group angle table the
    /// original reads holds, per master group, the master's accumulated angles from the latest
    /// family update, which is the master's effective pose here. Axis 0 is pitch, 1 yaw and any
    /// other value roll; nothing else changes (the other components, the effective pose and the
    /// matrix wait for the next family refresh). A receiver without a slave group is unchanged. A
    /// slave group reads its retained group-angle table even when no current master visits it.
    pub(super) fn fix_slave_angle(
        &mut self,
        id: ScriptActorId,
        axis: i32,
        angle: i32,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let group = self.actors[index].attributes[Attribute::Slave];
        if group == 0 {
            return Ok(());
        }
        let spatial = self
            .spatial
            .as_ref()
            .context("FixSlaveAngle: spatial state not prepared")?;
        let master_angles = spatial.family_angles(group);
        let component = match axis {
            0 => 0,
            1 => 1,
            _ => 2,
        };
        let local = angle.wrapping_sub(master_angles[component]) & 2047;
        self.spatial
            .as_mut()
            .context("FixSlaveAngle: spatial state not prepared")?
            .actor_mut(index)?
            .local
            .angles[component] = local;
        Ok(())
    }

    /// The previous-position counterpart of [`Self::query_position`]: the previous attached
    /// position with `attr_slave`, else the link record's previous cached position, else the
    /// previous local position.
    pub(in crate::script) fn query_previous_position(&self, id: ScriptActorId) -> Result<[i32; 3]> {
        let index = self.resolve(id)?;
        let actor = self.spatial(id)?;
        if self.actors[index].attributes[Attribute::Slave] != 0 {
            actor
                .previous_effective_position
                .context("attached query previous effective position unavailable")
        } else if actor.linked_position.is_some() {
            Ok(actor.link_previous)
        } else {
            Ok(actor.previous_local_position)
        }
    }

    /// The position the ground and support probes read, as the original's query-position selector
    /// picks it: the composed attached position with `attr_slave`, else the linked record's cached
    /// position, else the local position.
    pub(in crate::script) fn query_position(&self, id: ScriptActorId) -> Result<[i32; 3]> {
        let index = self.resolve(id)?;
        let actor = self.spatial(id)?;
        if self.actors[index].attributes[Attribute::Slave] != 0 {
            Ok(actor
                .effective
                .context("query attached position unavailable")?
                .position)
        } else {
            Ok(actor.linked_position.unwrap_or(actor.local.position))
        }
    }

    /// Initialize a standalone player role's authoritative pose once per world generation.
    /// The caller supplies established entry coordinates in Q8 and wrapped angles.
    /// This does not settle ground, initialize animation, or run the controller.
    pub fn initialize_player_spatial(
        &mut self,
        id: ScriptActorId,
        position: [i32; 3],
        angles: [u16; 3],
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let actor = &self.actors[index];
        anyhow::ensure!(
            matches!(
                actor.source,
                ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
            ),
            "world {} instance {index}: spatial player initialization requires a player role",
            self.world
        );
        self.spatial
            .as_mut()
            .context("spatial state not prepared")?
            .initialize_player(index, actor, position, angles)
            .with_context(|| {
                format!(
                    "world {} instance {index}: player spatial initialization",
                    self.world
                )
            })
    }
}
