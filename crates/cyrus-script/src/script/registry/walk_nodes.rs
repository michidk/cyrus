//! Walk-map navigation: node queries, assignment and reservations.
use super::*;

impl ScriptWorld {
    /// Load cleared reservations and associate ordinary placements from authored
    /// local coordinates. Routed movement remains unavailable; an absent table fails.
    pub fn prepare_navigation(&mut self, data: &Animations) -> Result<()> {
        data.require_version()?;
        anyhow::ensure!(
            data.world == self.world
                && data.metadata["script_content_id"].as_str() == Some(&self.content_id),
            "world {} navigation/script cache generation mismatch; re-export the world",
            self.world
        );
        anyhow::ensure!(
            self.walk_nodes.is_none(),
            "world {} navigation already prepared",
            self.world
        );
        let mut nodes = super::super::navigation::WalkNodeReservations::prepare(
            &data.metadata["walk_node_maps"],
            self.world,
        )?;
        let associations = self
            .actors
            .iter()
            .enumerate()
            .map(|(index, actor)| -> Result<_> {
                let Some(placement) = actor.placement().filter(|_| actor.control.is_some()) else {
                    return Ok(None);
                };
                let mut position = [0; 3];
                for (axis, &coordinate) in placement.map_position.iter().enumerate() {
                    position[axis] = coordinate.checked_mul(256).and_then(|value| i32::try_from(value).ok())
                        .with_context(|| format!("world {} actor {index} navigation position axis {axis}: outside Q8 i32 range", self.world))? >> 8;
                }
                Ok(Some(nodes.nearest(position)))
            })
            .collect::<Result<Vec<_>>>()?;
        for (actor, association) in self.actors.iter_mut().zip(associations) {
            if let Some(selected) = association
                && let Some(control) = actor.control.as_mut()
            {
                let state = &mut control.navigation;
                state.map = selected.map(|(map, _)| map);
                state.current = selected.map_or(-1, |(_, node)| node as i32);
            }
        }
        self.walk_nodes = Some(nodes);
        Ok(())
    }

    /// Find a free walk node using the query pose and authored positive Y extent.
    /// Returns loaded map/node indices and retains the shared winning map, clearing
    /// it on a miss. Loaded order, Manhattan distance and early return follow
    /// preservation's SOUP nearest-free-node contract; this does not reserve a node.
    pub fn nearest_free_walk_node(
        &mut self,
        actor: ScriptActorId,
    ) -> Result<Option<(usize, usize)>> {
        let result = (|| -> Result<_> {
            let position = self.query_position(actor)?;
            let height = self.ordinary_collision_shape(actor)?.positive_extent[1];
            Ok(self
                .walk_nodes
                .as_mut()
                .context("walk-node navigation not prepared")?
                .nearest_free(position, height))
        })();
        result.with_context(|| {
            format!(
                "world {} actor {} nearest free walk node",
                self.world, actor.index
            )
        })
    }

    /// Find a point destination on this actor's current enabled map.
    /// Coordinates are Q8 and arithmetic-shifted to map units. Reservations do
    /// not filter candidates. Preservation's strict 4096 Manhattan bound and
    /// first improving distance below twelve apply. Retains the shared selected
    /// map on a hit and clears it on a miss without changing actor navigation.
    pub fn nearest_current_walk_node(
        &mut self,
        actor: ScriptActorId,
        destination: [i32; 3],
    ) -> Result<Option<usize>> {
        let result: Result<Option<usize>> = (|| {
            let index = self.resolve(actor)?;
            let map = self.actors[index]
                .control
                .as_ref()
                .context("actor navigation unavailable")?
                .navigation
                .map;
            Ok(self
                .walk_nodes
                .as_mut()
                .context("walk-node navigation not prepared")?
                .nearest_on_map(map, destination.map(|value| value >> 8)))
        })();
        result.with_context(|| {
            format!(
                "world {} actor {} current-map point destination",
                self.world, actor.index
            )
        })
    }

    /// Find the next hop from the actor's held current node to a destination index.
    /// Preserves authored traversal, live source-node reservations and shared link flags.
    /// This selects a hop without reserving it, moving the actor or changing its navigation.
    /// The optional player filter must come from an established active exclusion switch.
    pub fn next_walk_node(
        &mut self,
        actor: ScriptActorId,
        destination: i32,
        exclusion: Option<WalkRouteExclusion>,
    ) -> Result<i32> {
        let result = (|| {
            let index = self.resolve(actor)?;
            let receiver = &self.actors[index];
            let navigation = receiver
                .control
                .as_ref()
                .context("actor navigation unavailable")?
                .navigation;
            anyhow::ensure!(
                navigation.current >= -1,
                "route current {} below unset sentinel",
                navigation.current
            );
            if navigation.current == -1 {
                return Ok(-1);
            }
            if navigation.current == destination {
                return Ok(destination);
            }
            if navigation.map.is_none() {
                return Ok(-1);
            }
            let identifier = receiver
                .runtime_identifier
                .context("route actor identifier unavailable")? as u8;
            // Retain a failed player sample until a qualifying link actually reads it.
            let player = exclusion.map(|input| {
                (
                    self.spatial(input.selected_player)
                        .map(|actor| actor.local.position.map(|v| v >> 8))
                        .map_err(|error| format!("route selected player: {error:#}")),
                    input.minimum_distance,
                )
            });
            self.walk_nodes
                .as_mut()
                .context("walk-node navigation not prepared")?
                .next_hop(
                    &navigation,
                    destination,
                    identifier,
                    &mut self.globals.walk_route,
                    |position| {
                        let Some((player, threshold)) = &player else {
                            return Ok(true);
                        };
                        let player = player
                            .as_ref()
                            .map_err(|error| anyhow::anyhow!("{error}"))?;
                        let delta =
                            std::array::from_fn(|axis| position[axis].wrapping_sub(player[axis]));
                        Ok(cyrus_collision::distance::rounded_distance(delta)? >= *threshold)
                    },
                )
        })();
        result.with_context(|| {
            format!(
                "world {} actor {} route destination {destination}",
                self.world, actor.index
            )
        })
    }

    /// Set the retained runtime map flag. Searches remain independent of this flag;
    /// actor map validation releases held nodes when the map is disabled.
    #[cfg(feature = "test-support")]
    pub fn set_walk_map_enabled(&mut self, map: usize, enabled: bool) -> Result<()> {
        self.walk_nodes
            .as_mut()
            .context("walk-node navigation not prepared")?
            .set_enabled(map, enabled)
            .with_context(|| format!("world {} map {map} navigation enablement", self.world))
    }

    /// DisableNodeMaps and EnableNodeMaps: set the runtime flag of every loaded map.
    pub fn set_all_walk_maps_enabled(&mut self, enabled: bool) -> Result<()> {
        self.walk_nodes
            .as_mut()
            .context("walk-node navigation not prepared")?
            .set_all_enabled(enabled);
        Ok(())
    }

    /// Validate the receiver's held map/indices against live map state.
    /// Invalid or absent maps clear indices; disabled maps retain the destination
    /// until the next absent-map validation, following preservation's SOUP rules.
    pub fn validate_walk_navigation(&mut self, actor: ScriptActorId) -> Result<bool> {
        let result = (|| {
            let index = self.resolve(actor)?;
            let receiver = &mut self.actors[index];
            let identifier = receiver
                .runtime_identifier
                .context("actor identifier unavailable")?;
            let state = &mut receiver
                .control
                .as_mut()
                .context("actor navigation unavailable")?
                .navigation;
            self.walk_nodes
                .as_mut()
                .context("walk-node navigation not prepared")?
                .validate(state, identifier)
        })();
        result.with_context(|| {
            format!(
                "world {} actor {} validate navigation",
                self.world, actor.index
            )
        })
    }

    /// Release both held indices in the selected slot's order, then attempt a claim.
    /// Current assignment retains the old next index as history. Rejected claims
    /// leave both held indices unset while preserving the map and destination.
    pub fn assign_walk_node(
        &mut self,
        actor: ScriptActorId,
        node: i32,
        slot: super::super::WalkNodeSlot,
    ) -> Result<bool> {
        let result = (|| {
            let index = self.resolve(actor)?;
            let receiver = &mut self.actors[index];
            let identifier = receiver
                .runtime_identifier
                .context("actor identifier unavailable")?;
            let state = &mut receiver
                .control
                .as_mut()
                .context("actor navigation unavailable")?
                .navigation;
            self.walk_nodes
                .as_mut()
                .context("walk-node navigation not prepared")?
                .assign(state, identifier, node, slot)
        })();
        result.with_context(|| {
            format!(
                "world {} actor {} assign {slot:?} node {node}",
                self.world, actor.index
            )
        })
    }

    /// Release held next/current nodes only when their reservation bytes match.
    /// Clears both indices, including foreign-owned/out-of-range nodes, while
    /// retaining the map and final destination. An absent map requires no table.
    pub fn release_held_walk_nodes(&mut self, actor: ScriptActorId) -> Result<()> {
        let result = (|| {
            let index = self.resolve(actor)?;
            let receiver = &mut self.actors[index];
            let state = &mut receiver
                .control
                .as_mut()
                .context("actor navigation unavailable")?
                .navigation;
            if state.map.is_none() {
                state.current = -1;
                state.next = -1;
                return Ok(());
            }
            let identifier = receiver
                .runtime_identifier
                .context("actor identifier unavailable")?;
            self.walk_nodes
                .as_mut()
                .context("walk-node navigation not prepared")?
                .release_held(state, identifier)
        })();
        result.with_context(|| {
            format!(
                "world {} actor {} release held navigation",
                self.world, actor.index
            )
        })
    }

    /// Acquire a loaded WDNM reservation using the actor identifier's low byte.
    /// A foreign owner returns false; stale actors and invalid map/node indices fail.
    pub fn reserve_walk_node(
        &mut self,
        actor: ScriptActorId,
        map: usize,
        node: usize,
    ) -> Result<bool> {
        let index = self.resolve(actor)?;
        let identifier = self.actors[index]
            .runtime_identifier
            .context("walk-node actor identifier unavailable")?;
        self.walk_nodes
            .as_mut()
            .context("walk-node navigation not prepared")?
            .acquire(map, node, identifier)
            .with_context(|| {
                format!(
                    "world {} actor {} reserve navigation",
                    self.world, actor.index
                )
            })
    }

    /// Release only a reservation whose byte still matches this actor's identifier.
    #[cfg(feature = "test-support")]
    pub fn release_walk_node(
        &mut self,
        actor: ScriptActorId,
        map: usize,
        node: usize,
    ) -> Result<()> {
        let index = self.resolve(actor)?;
        let identifier = self.actors[index]
            .runtime_identifier
            .context("walk-node actor identifier unavailable")?;
        self.walk_nodes
            .as_mut()
            .context("walk-node navigation not prepared")?
            .release(map, node, identifier)
            .with_context(|| {
                format!(
                    "world {} actor {} release navigation",
                    self.world, actor.index
                )
            })
    }

    /// Complete the navigation stage of sound maintenance across every loaded map.
    pub fn clear_walk_node_reservations(&mut self) -> Result<()> {
        self.walk_nodes
            .as_mut()
            .context("walk-node navigation not prepared")?
            .reset();
        Ok(())
    }
}
