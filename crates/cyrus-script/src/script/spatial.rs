//! Local and composed actor poses follow preservation's SOUP attachment rules.
use super::ScriptActor;
use anyhow::{Context, Result, ensure};
use cyrus_soup::Native;
use cyrus_soup::{Attribute, Attributes};
use cyrus_world::heading::wrap;
use cyrus_world::transform::Matrix;
use serde::Serialize;
use std::collections::BTreeMap;

/// Current selected-player query input, borrowed from the owning player system.
/// Coordinates have eight fractional bits; heading has 2048 units per revolution.
#[derive(Clone, Copy, Debug)]
pub struct PlayerQuery {
    pub position: [i32; 3],
    pub heading: u16,
}

/// Explicit global query inputs; absence is unsupported, never an assumed zero.
#[derive(Clone, Copy, Debug)]
pub struct QueryInputs {
    pub player: Option<PlayerQuery>,
    pub distance_override: Option<bool>,
    pub fallback_position: Option<[i32; 3]>,
    /// None means link ownership is unknown; Some(None) establishes no linked record.
    pub linked_position: Option<Option<[i32; 3]>>,
}

/// Original Q8 coordinates and signed pitch/yaw/roll in 1/2048 turns.
/// The stored matrix retains its single-precision update history.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Pose {
    pub position: [i32; 3],
    pub angles: [i32; 3],
    #[serde(serialize_with = "serialize_matrix")]
    pub matrix: Matrix,
}

/// One actor's pose owner within its ScriptWorld generation.
/// Attached local coordinates are relative to the parent; effective coordinates
/// remain unavailable until an explicit family refresh establishes them.
#[derive(Clone, Debug, Serialize)]
pub struct ActorSpatial {
    pub local: Pose,
    /// Original home followed by authored RALC destinations, all in Q8 units.
    pub(super) locations: Vec<[i32; 3]>,
    pub effective: Option<Pose>,
    pub previous_effective_position: Option<[i32; 3]>,
    /// Effective angles before the latest family refresh.
    pub previous_effective_angles: Option<[i32; 3]>,
    /// Local position captured at the ordinary update boundary, in Q8 units.
    pub previous_local_position: [i32; 3],
    /// End-of-update position retained by dry or falling updates for water veto.
    /// None leaves the fresh-allocation record explicitly unavailable.
    pub water_rollback_position: Option<[i32; 3]>,
    /// Previous local angles after snapshot; propagated deltas after family refresh.
    pub angle_history: [i32; 3],
    /// Local angles already applied to the stored matrix, independent of attached caches.
    /// None preserves the baseline of native snapshots written before this owner existed.
    #[serde(skip_serializing)]
    matrix_angles: Option<[i32; 3]>,
    /// Angles the actor was created with; `ResetRotation` restores axes from them.
    pub initial_angles: [i32; 3],
    pub parent: Option<usize>,
    /// Fresh allocation has no linked-position record; dynamic creation is unsupported.
    /// The record's cached position while it names an owner, for effective-position queries.
    pub(super) linked_position: Option<[i32; 3]>,
    /// The record's owner and the offset in the owner's frame, set by `Offset`.
    pub(super) link: Option<PositionLink>,
    /// Detached allocation retains its offset independently of an active owner.
    #[serde(default)]
    pub(super) detached_link_offset: Option<[i32; 3]>,
    /// Independent native command context retained by this allocation.
    #[serde(default)]
    pub(super) link_command: Option<super::NativeCommandState>,
    /// The record's cached position, retained when it no longer names an owner.
    pub(super) link_cache: [i32; 3],
    /// The cached position before the latest refresh.
    pub(super) link_previous: [i32; 3],
    no_slave_rotation: bool,
    rotation_mode: u8,
}

/// A linked-position record that names an owner: the actor's position is the owner's effective
/// position plus `offset` rotated by the owner's orientation, plus the actor's own local position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct PositionLink {
    /// Owner actor index within the world.
    pub owner: usize,
    /// Q8 offset in the owner's frame.
    pub offset: [i32; 3],
}

/// Retained group lookup state, distinct from actor position-link caches and the
/// initialized family traversal. An absent owner does not clear either vector.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct FamilyGroup {
    pub master: Option<usize>,
    pub position_q8: [i32; 3],
    pub angles: [i32; 3],
}

pub(super) struct SpatialWorld {
    families: Vec<FamilyGroup>,
    family_updates: Vec<(u8, usize)>,
    actors: Vec<Option<ActorSpatial>>,
    order: Vec<usize>,
    /// Family refreshes since the world's families were initialized; attached supports
    /// carry riders only from the third refresh on.
    refreshes: u32,
}

impl Pose {
    /// Wrapped table indices for services whose input is a heading, without changing storage.
    pub fn wrapped_angles(self) -> [u16; 3] {
        self.angles.map(|angle| (angle & 2047) as u16)
    }
}

impl SpatialWorld {
    pub fn prepare(actors: &[ScriptActor]) -> Result<Self> {
        let mut poses = Vec::with_capacity(actors.len());
        let mut masters = BTreeMap::new();
        for (index, actor) in actors.iter().enumerate() {
            let placement = actor.placement();
            let pose = placement.map(|placement| -> Result<_> {
                let mut position = [0; 3];
                for (axis, value) in placement.map_position.into_iter().enumerate() {
                    position[axis] = value.checked_mul(256).and_then(|value| i32::try_from(value).ok())
                        .with_context(|| format!("actor {index} {} map position axis {axis}: outside Q8 i32 range", actor.name()))?;
                }
                let angles = if placement.object_type.has_separate_record() {
                    [0; 3]
                } else {
                    placement.angles.map(|angle| wrap(angle) as i32)
                };
                // Separate expansion clears temporary orientation rather than running
                // the ordinary actor's orientation initializer.
                let matrix = if placement.object_type.has_separate_record() {
                    Matrix([[0.0; 3]; 3])
                } else {
                    Matrix::orientation(angles.map(|angle| (angle & 2047) as u16))
                };
                Ok(Pose { position, angles, matrix })
            }).transpose()?;
            if pose.is_some() && actor.attributes()[Attribute::Master] != 0 {
                if let Some(&previous) = masters.get(&actor.attributes()[Attribute::Master]) {
                    let previous_actor: &ScriptActor = &actors[previous];
                    let same_list = match (previous_actor.placement(), actor.placement()) {
                        (Some(a), Some(b)) => {
                            (a.active != 0 && b.active != 0)
                                || (a.active == 0
                                    && b.active == 0
                                    && [a.map_position[0] / 512, a.map_position[2] / 512]
                                        == [b.map_position[0] / 512, b.map_position[2] / 512])
                        }
                        _ => false,
                    };
                    ensure!(
                        same_list
                            && previous_actor.attributes()[Attribute::Slave] == 0
                            && actor.attributes()[Attribute::Slave] == 0,
                        "attachment group {}: duplicate masters across source lists or child families require original traversal ordering",
                        actor.attributes()[Attribute::Master]
                    );
                }
                // Fresh actors prepend to their source list. The later allocation
                // is its first matching root; an unselected duplicate stays unattached.
                masters.insert(actor.attributes()[Attribute::Master], index);
            }
            poses.push(pose);
        }
        let mut states = Vec::with_capacity(actors.len());
        for (index, actor) in actors.iter().enumerate() {
            let Some(original) = poses[index] else {
                states.push(None);
                continue;
            };
            let parent = (actor.attributes()[Attribute::Slave] != 0)
                .then(|| {
                    masters
                        .get(&actor.attributes()[Attribute::Slave])
                        .copied()
                        .with_context(|| {
                            format!(
                                "actor {index} {}: attachment group {} has no master",
                                actor.name(),
                                actor.attributes()[Attribute::Slave]
                            )
                        })
                })
                .transpose()?;
            let mut local = original;
            if let Some(parent) = parent {
                let parent_pose = poses[parent].context("attachment master pose absent")?;
                local.position =
                    parent_pose
                        .matrix
                        .inverse_transform(std::array::from_fn(|axis| {
                            original.position[axis].wrapping_sub(parent_pose.position[axis])
                        }))?;
                if actors[parent].attributes()[Attribute::NoSlaveRot] == 0 {
                    local.angles = std::array::from_fn(|axis| {
                        wrap(original.angles[axis].wrapping_sub(parent_pose.angles[axis]))
                    });
                }
            }
            states.push(Some(ActorSpatial {
                local,
                locations: std::iter::once(original.position)
                    .chain(actor.location_offsets.iter().map(|offset| {
                        std::array::from_fn(|axis| {
                            original.position[axis].wrapping_add(offset[axis])
                        })
                    }))
                    .collect(),
                effective: parent.is_none().then_some(original),
                previous_effective_position: None,
                previous_effective_angles: None,
                previous_local_position: local.position,
                water_rollback_position: None,
                angle_history: original.angles,
                matrix_angles: None,
                initial_angles: original.angles,
                parent,
                linked_position: None,
                link: None,
                detached_link_offset: None,
                link_command: None,
                link_cache: [0; 3],
                link_previous: [0; 3],
                no_slave_rotation: actor.attributes()[Attribute::NoSlaveRot] != 0,
                rotation_mode: actor.attributes()[Attribute::Rotation],
            }));
        }
        let mut order = Vec::new();
        let mut marks = vec![0; states.len()];
        fn visit(
            index: usize,
            states: &[Option<ActorSpatial>],
            marks: &mut [u8],
            order: &mut Vec<usize>,
        ) -> Result<()> {
            ensure!(
                marks[index] != 1,
                "actor {index}: cyclic attachment groups unsupported"
            );
            if marks[index] == 2 {
                return Ok(());
            }
            marks[index] = 1;
            if let Some(parent) = states[index].as_ref().and_then(|state| state.parent) {
                visit(parent, states, marks, order)?;
            }
            marks[index] = 2;
            if states[index].is_some() {
                order.push(index);
            }
            Ok(())
        }
        for index in 0..states.len() {
            visit(index, &states, &mut marks, &mut order)?;
        }
        let family_updates = masters.into_iter().collect::<Vec<_>>();
        let mut families = vec![FamilyGroup::default(); 256];
        for &(group, index) in &family_updates {
            let pose = poses[index].context("family group initial pose absent")?;
            families[usize::from(group)] = FamilyGroup {
                master: Some(index),
                position_q8: pose.position,
                angles: pose.angles,
            };
        }
        Ok(Self {
            families,
            family_updates,
            actors: states,
            order,
            refreshes: 0,
        })
    }

    #[cfg(feature = "original-save-import")]
    pub(super) fn original_slot(&self, index: usize) -> bool {
        index < self.actors.len()
    }

    #[cfg(feature = "original-save-import")]
    pub(super) fn replace_original_actor(&mut self, index: usize, state: ActorSpatial) {
        // Standalone roles have allocated slots but no fresh-entry spatial owner.
        // They join traversal when restored, just as on ordinary initialization.
        if self.actors[index].is_none() {
            self.order.push(index);
        }
        self.actors[index] = Some(state);
    }

    /// Account for an actor started after preparation that has no spatial state, such as a shell.
    pub(super) fn push_absent(&mut self) {
        self.actors.push(None);
    }

    /// Start spatial state for an object created after preparation: a local pose at `position`
    /// with the given wrapped angles, parented to its creator for the family refresh.
    pub(super) fn push_created(
        &mut self,
        actor: &ScriptActor,
        position: [i32; 3],
        angles: [u16; 3],
        creator: usize,
    ) -> Result<()> {
        ensure!(
            angles.iter().all(|angle| *angle < 2048),
            "created object angles outside wrapped range"
        );
        ensure!(
            self.actors.get(creator).is_some_and(Option::is_some),
            "created object creator has no spatial state"
        );
        let pose = Pose {
            position,
            angles: angles.map(i32::from),
            matrix: Matrix::orientation(angles.map(|angle| angle & 2047)),
        };
        let index = self.actors.len();
        self.actors.push(Some(ActorSpatial {
            local: pose,
            locations: std::iter::once(position)
                .chain(actor.location_offsets.iter().map(|offset| {
                    std::array::from_fn(|axis| position[axis].wrapping_add(offset[axis]))
                }))
                .collect(),
            effective: Some(pose),
            previous_effective_position: None,
            previous_effective_angles: None,
            previous_local_position: position,
            water_rollback_position: None,
            angle_history: angles.map(i32::from),
            matrix_angles: None,
            initial_angles: angles.map(i32::from),
            parent: None,
            linked_position: None,
            link: None,
            detached_link_offset: None,
            link_command: None,
            link_cache: [0; 3],
            link_previous: [0; 3],
            no_slave_rotation: actor.attributes()[Attribute::NoSlaveRot] != 0,
            rotation_mode: actor.attributes()[Attribute::Rotation],
        }));
        self.order.push(index);
        Ok(())
    }

    pub fn initialize_player(
        &mut self,
        index: usize,
        actor: &ScriptActor,
        position: [i32; 3],
        angles: [u16; 3],
    ) -> Result<()> {
        self.place_player(index, actor, position, angles, false)
    }

    pub fn place_player(
        &mut self,
        index: usize,
        actor: &ScriptActor,
        position: [i32; 3],
        angles: [u16; 3],
        replace: bool,
    ) -> Result<()> {
        let slot = self
            .actors
            .get_mut(index)
            .context("player spatial slot absent")?;
        ensure!(
            replace || slot.is_none(),
            "actor {index}: spatial state already initialized"
        );
        ensure!(
            angles.iter().all(|angle| *angle < 2048),
            "actor {index}: player angles outside wrapped range"
        );
        ensure!(
            actor.attributes()[Attribute::Master] == 0 && actor.attributes()[Attribute::Slave] == 0,
            "actor {index}: attached player initialization unsupported"
        );
        let pose = Pose {
            position,
            angles: angles.map(i32::from),
            matrix: Matrix::orientation(angles.map(|angle| angle & 2047)),
        };
        let initialized = slot.is_some();
        *slot = Some(ActorSpatial {
            local: pose,
            locations: std::iter::once(position)
                .chain(actor.location_offsets.iter().map(|offset| {
                    std::array::from_fn(|axis| position[axis].wrapping_add(offset[axis]))
                }))
                .collect(),
            effective: Some(pose),
            previous_effective_position: None,
            previous_effective_angles: None,
            previous_local_position: position,
            water_rollback_position: None,
            angle_history: angles.map(i32::from),
            matrix_angles: None,
            initial_angles: angles.map(i32::from),
            parent: None,
            linked_position: None,
            link: None,
            detached_link_offset: None,
            link_command: None,
            link_cache: [0; 3],
            link_previous: [0; 3],
            no_slave_rotation: actor.attributes()[Attribute::NoSlaveRot] != 0,
            rotation_mode: actor.attributes()[Attribute::Rotation],
        });
        if !initialized {
            self.order.push(index);
        }
        Ok(())
    }

    /// Family refreshes since initialization.
    pub fn refreshes(&self) -> u32 {
        self.refreshes
    }

    pub fn is_initialized(&self, index: usize) -> Result<bool> {
        Ok(self
            .actors
            .get(index)
            .with_context(|| format!("actor {index}: outside spatial registry"))?
            .is_some())
    }

    pub fn actor(&self, index: usize) -> Result<&ActorSpatial> {
        self.actors
            .get(index)
            .and_then(Option::as_ref)
            .with_context(|| format!("actor {index}: spatial state unavailable"))
    }

    pub fn actor_mut(&mut self, index: usize) -> Result<&mut ActorSpatial> {
        self.actors
            .get_mut(index)
            .and_then(Option::as_mut)
            .with_context(|| format!("actor {index}: spatial state unavailable"))
    }

    /// Attach a non-master receiver to a uniquely selected master, following
    /// preservation's AttachMe conversion. Keeps its world pose until the next
    /// family refresh and visits the new parent before the receiver.
    pub(super) fn attach_ordinary(
        &mut self,
        index: usize,
        target: usize,
        no_rotation: bool,
    ) -> Result<()> {
        let parent = self.actor(target)?.query_pose()?;
        let state = self.actor_mut(index)?;
        let original = state.local;
        let position = parent
            .matrix
            .inverse_transform(std::array::from_fn(|axis| {
                original.position[axis].wrapping_sub(parent.position[axis])
            }))?;
        state.effective = Some(original);
        state.local.position = position;
        state.no_slave_rotation = no_rotation;
        if !no_rotation {
            state.local.angles = std::array::from_fn(|axis| {
                wrap(original.angles[axis].wrapping_sub(parent.angles[axis]))
            });
            state.angle_history = state.local.angles;
            state.local.matrix = parent.matrix;
            state
                .local
                .matrix
                .rotate(state.local.angles.map(|angle| (angle & 2047) as u16));
        }
        state.parent = Some(target);
        self.order.retain(|&actor| actor != index);
        let parent_order = self
            .order
            .iter()
            .position(|&actor| actor == target)
            .context("AttachMe: master absent from family update order")?;
        self.order.insert(parent_order + 1, index);
        Ok(())
    }

    /// The retained angle-table entry, including entries without a master.
    pub(super) fn family_angles(&self, group: u8) -> [i32; 3] {
        self.families[usize::from(group)].angles
    }

    #[cfg(feature = "original-save-import")]
    pub(super) fn restore_original_families(&mut self, families: Vec<FamilyGroup>) -> Result<()> {
        ensure!(
            families.len() == 256,
            "original family table needs 256 slots"
        );
        for (group, family) in families.iter().enumerate() {
            if let Some(master) = family.master {
                self.actor(master).with_context(|| {
                    format!("original family group {group}: actor {master} absent")
                })?;
            }
        }
        self.families = families;
        Ok(())
    }

    /// One family pass. Does not run scripts or refresh ordinary root matrices.
    pub fn refresh_families(&mut self) -> Result<()> {
        self.refreshes = self.refreshes.saturating_add(1);
        for &index in &self.order {
            let state = self.actors[index].as_ref().unwrap();
            let Some(parent_index) = state.parent else {
                continue;
            };
            let parent = self.actor(parent_index)?;
            let parent_pose = parent.query_pose()?;
            let parent_delta = if parent.parent.is_some() {
                parent.angle_history
            } else {
                std::array::from_fn(|axis| {
                    wrap(parent.local.angles[axis].wrapping_sub(parent.angle_history[axis]))
                })
            };
            let state = self.actors[index].as_mut().unwrap();
            let offset = parent_pose.matrix.transform(state.local.position)?;
            let position =
                std::array::from_fn(|axis| parent_pose.position[axis].wrapping_add(offset[axis]));
            let angles;
            let matrix;
            if state.no_slave_rotation {
                let delta = std::array::from_fn(|axis| {
                    wrap(state.local.angles[axis].wrapping_sub(state.angle_history[axis]))
                });
                state
                    .local
                    .matrix
                    .rotate(delta.map(|angle| (angle & 2047) as u16));
                matrix = state.local.matrix;
                angles = state.local.angles;
            } else {
                let mut composed = parent_pose.matrix;
                composed.rotate(state.local.angles.map(|angle| (angle & 2047) as u16));
                matrix = composed;
                angles = std::array::from_fn(|axis| {
                    wrap(parent_pose.angles[axis].wrapping_add(state.local.angles[axis]))
                });
                state.angle_history = std::array::from_fn(|axis| {
                    wrap(
                        state.local.angles[axis]
                            .wrapping_sub(state.angle_history[axis])
                            .wrapping_add(parent_delta[axis]),
                    )
                });
            }
            state.previous_effective_position = Some(
                state
                    .effective
                    .map_or(state.local.position, |pose| pose.position),
            );
            state.previous_effective_angles = Some(
                state
                    .effective
                    .map_or(state.local.angles, |pose| pose.angles),
            );
            state.effective = Some(Pose {
                position,
                angles,
                matrix,
            });
        }
        for &(group, index) in &self.family_updates {
            let pose = self.actor(index)?.query_pose()?;
            let family = &mut self.families[usize::from(group)];
            family.position_q8 = pose.position;
            family.angles = pose.angles;
        }
        Ok(())
    }
}

impl ActorSpatial {
    /// Current ordinary pose, or the last explicitly composed attached pose.
    pub fn query_pose(&self) -> Result<Pose> {
        if self.parent.is_none() {
            Ok(self.local)
        } else {
            self.effective
                .context("attached pose requires an explicit family refresh")
        }
    }

    /// The family-composed pose the `slave_*` properties read; unavailable, as for queries, until a
    /// refresh has composed it.
    pub(super) fn attached_pose(&self, property: impl std::fmt::Display) -> Result<&Pose> {
        self.effective
            .as_ref()
            .with_context(|| format!("property {property}: no family refresh has run"))
    }

    pub(super) fn attached_pose_mut(
        &mut self,
        property: impl std::fmt::Display,
    ) -> Result<&mut Pose> {
        self.effective
            .as_mut()
            .with_context(|| format!("property {property}: no family refresh has run"))
    }

    /// The linked record's cached position while it names an owner, as effective-position
    /// queries use it; `None` without an owner.
    pub fn linked_position(&self) -> Option<[i32; 3]> {
        self.linked_position
    }

    /// Allocate the complete zero-initialized record only when storage is absent.
    pub(super) fn ensure_link_allocation(&mut self) {
        if self.link.is_none() && self.detached_link_offset.is_none() {
            self.detached_link_offset = Some([0; 3]);
            self.link_cache = [0; 3];
            self.link_previous = [0; 3];
            self.link_command = Some(super::NativeCommandState::default());
        }
    }

    /// `Offset`: name the owner and the offset in its frame. The cached position stays as it was
    /// until the next refresh.
    pub(super) fn link_to(&mut self, owner: usize, offset: [i32; 3]) {
        self.ensure_link_allocation();
        self.link = Some(PositionLink { owner, offset });
        self.detached_link_offset = None;
        self.linked_position = Some(self.link_cache);
    }

    /// `UnOffset`: the record keeps its cache but names no owner.
    pub(super) fn unlink(&mut self) {
        if let Some(link) = self.link.take() {
            self.detached_link_offset = Some(link.offset);
        }
        self.linked_position = None;
    }

    /// Publish a refreshed cached position, keeping the one it replaces.
    pub(super) fn set_link_cache(&mut self, position: [i32; 3]) {
        self.link_previous = self.link_cache;
        self.link_cache = position;
        self.linked_position = Some(position);
    }

    /// Copy local position and angles at the ordinary actor-update boundary.
    pub fn snapshot(&mut self) {
        self.previous_local_position = self.local.position;
        self.angle_history = self.local.angles;
    }

    /// Restore selected creation angles, rebuild orientation and copy angle history.
    /// Rotation mode one uses the closed-form Euler builder; other modes rebuild
    /// from identity with negated yaw, pitch and roll.
    pub fn reset_rotation(&mut self, axes: [bool; 3]) -> Result<()> {
        let angles = std::array::from_fn(|axis| {
            if axes[axis] {
                self.initial_angles[axis]
            } else {
                self.local.angles[axis]
            }
        });
        self.refresh_rotation(angles)
    }

    /// `DetachMe` for an attached actor without `attr_master`: unlink it from its parent and make
    /// its local position and angles the effective ones, so it keeps its world pose. Returns
    /// whether a family record existed; an actor with no parent is unchanged. The effective
    /// fields stay as they were and the matrix keeps the composed world orientation (the
    /// original stores one matrix per actor, which an attached actor holds in composed form:
    /// **Inferred**). The caller clears `attr_slave` and requests the map update. An attached
    /// actor with no effective pose yet (before the first family refresh) is rejected.
    pub fn detach_from_family(&mut self) -> Result<bool> {
        if self.parent.is_none() {
            return Ok(false);
        }
        let effective = self
            .effective
            .context("DetachMe: effective pose unavailable before the first family refresh")?;
        self.parent = None;
        self.local.position = effective.position;
        self.local.angles = effective.angles;
        self.local.matrix = effective.matrix;
        self.matrix_angles = Some(effective.angles);
        Ok(true)
    }

    /// `ResetPosition(x, y, z)`: every axis whose flag is set takes the actor's home position (the
    /// first stored location, even for an attached actor), and the previous-position snapshot
    /// becomes the result. Returns the change per axis so the selected player's view origin can
    /// follow it; the matrix refresh is the caller's.
    pub fn reset_position(&mut self, axes: [bool; 3]) -> Result<[i32; 3]> {
        let home = *self
            .locations
            .first()
            .context("ResetPosition: home position unavailable")?;
        let before = self.local.position;
        for (axis, selected) in axes.into_iter().enumerate() {
            if selected {
                self.local.position[axis] = home[axis];
            }
        }
        self.previous_local_position = self.local.position;
        Ok(std::array::from_fn(|axis| {
            self.local.position[axis].wrapping_sub(before[axis])
        }))
    }

    /// `SetStartPosition(x, y, z)`: every axis whose flag is set takes the saved start position (the
    /// first stored location). Only the selected local-position components change: the
    /// previous-position history, matrices and the saved start stay as they were, and an
    /// all-clear selection does not read the coordinates.
    pub fn restore_start_position(&mut self, axes: [bool; 3]) -> Result<()> {
        if !axes.contains(&true) {
            return Ok(());
        }
        let home = *self
            .locations
            .first()
            .context("SetStartPosition: saved start position unavailable")?;
        for (axis, selected) in axes.into_iter().enumerate() {
            if selected {
                self.local.position[axis] = home[axis];
            }
        }
        Ok(())
    }

    /// Teleport to `position` facing `yaw`: the previous-position snapshot follows at once and the
    /// yaw change turns the matrix on the next transform refresh, the caller's.
    pub fn relocate(&mut self, position: [i32; 3], yaw: u16) {
        self.local.position = position;
        self.previous_local_position = position;
        self.local.angles[1] = i32::from(wrap(yaw));
    }

    /// Restore locked axes after ordinary script/movement work, before matrix refresh.
    /// Uses current attribute bytes and the pre-update snapshot; slaves bypass restoration.
    /// The matrix is unchanged, following preservation's SOUP ordinary axis-lock rules.
    pub fn restore_axis_locks(&mut self, attributes: &Attributes) -> Result<()> {
        if attributes[Attribute::Slave] == 0 {
            for (axis, attribute) in [
                Attribute::StopXMove,
                Attribute::StopYMove,
                Attribute::StopZMove,
            ]
            .into_iter()
            .enumerate()
            {
                if attributes[attribute] != 0 {
                    self.local.position[axis] = self.previous_local_position[axis];
                }
            }
            for (axis, attribute) in [
                Attribute::StopXRotate,
                Attribute::StopYRotate,
                Attribute::StopZRotate,
            ]
            .into_iter()
            .enumerate()
            {
                if attributes[attribute] != 0 {
                    self.local.angles[axis] = self.angle_history[axis];
                }
            }
        }
        Ok(())
    }

    /// Refresh the selected player, rebuilding a banked pose instead of composing Euler
    /// deltas. Include the transition out of bank so its last matrix cannot retain tilt.
    /// Preservation's player orientation rules give banked players a separate rebuild path.
    pub(crate) fn refresh_player_transform(&mut self) -> Result<()> {
        let previous_roll = self.matrix_angles.map_or_else(
            || {
                self.effective
                    .map_or(self.angle_history[2], |pose| pose.angles[2])
            },
            |angles| angles[2],
        );
        if self.local.angles[2] & 2047 != 0 || previous_roll & 2047 != 0 {
            ensure!(
                self.parent.is_none(),
                "player matrix refresh requires an unattached actor"
            );
            self.local.matrix = Matrix::orientation(self.local.wrapped_angles());
            self.matrix_angles = Some(self.local.angles);
            self.effective = Some(self.local);
            Ok(())
        } else {
            self.refresh_transform()
        }
    }

    /// Refresh an ordinary unattached matrix from its last published orientation.
    /// Repeated refreshes in one update consume only new angle changes; the ordinary
    /// update's angle snapshot remains available for axis locks and family deltas.
    /// Original imports seed the matrix baseline from local previous angles, per
    /// preservation player.md, "Incremental orientation refresh". Attached angles
    /// are a separate retained cache and cannot establish this baseline.
    pub fn refresh_transform(&mut self) -> Result<()> {
        ensure!(
            self.parent.is_none(),
            "attached matrices require a family refresh"
        );
        let matrix_angles = self.matrix_angles.unwrap_or_else(|| {
            self.effective
                .map_or(self.angle_history, |pose| pose.angles)
        });
        match self.rotation_mode {
            0 if self.local.angles == matrix_angles => {}
            0 => self
                .local
                .matrix
                .rotate_unattached(std::array::from_fn(|axis| {
                    wrap(self.local.angles[axis].wrapping_sub(matrix_angles[axis])) as u16
                })),
            2 => {
                self.local.matrix =
                    Matrix::orientation(self.local.angles.map(|angle| (angle & 2047) as u16))
            }
            mode => anyhow::bail!("actor rotation mode {mode} unsupported"),
        }
        self.matrix_angles = Some(self.local.angles);
        self.effective = Some(self.local);
        Ok(())
    }

    /// Receiver and selected-player positions shared by `PlayerDistance` and the `RTX` distance gate.
    fn distance_positions(&self, inputs: QueryInputs) -> Result<([i32; 3], [i32; 3])> {
        let player_position = inputs
            .player
            .map(|player| player.position)
            .or(inputs.fallback_position)
            .context("player distance: player and fallback position unavailable")?;
        let receiver_position = if self.parent.is_some() {
            self.query_pose()?.position
        } else {
            inputs
                .linked_position
                .context("player distance: linked-position state unavailable")?
                .unwrap_or(self.local.position)
        };
        Ok((receiver_position, player_position))
    }

    /// `DistanceFromStart`: the saved start position (the original home, location zero) minus the
    /// local position on one axis, in whole map units. The Q8 difference wraps in 32 bits and
    /// shifts arithmetically, so negative fractions round toward negative infinity. `axis` is
    /// 0 (X), 1 (Y) or 2 (Z).
    pub fn start_displacement(&self, axis: usize) -> Result<i32> {
        anyhow::ensure!(axis < 3, "DistanceFromStart: axis {axis} outside 0..3");
        let home = self
            .locations
            .first()
            .context("DistanceFromStart: saved start position unavailable")?;
        Ok(home[axis].wrapping_sub(self.local.position[axis]) >> 8)
    }

    /// The location a location selector names: a selector below zero or above the location count
    /// selects the home location, and one equal to the count reads past the table in the original
    /// (unsupported). Shared by `DistanceToLocation` and `SetLocation`.
    fn selected_location(&self, location: i32) -> Result<[i32; 3]> {
        let count =
            i32::try_from(self.locations.len()).context("location count exceeds signed range")?;
        if location < 0 || location > count {
            self.locations.first()
        } else {
            self.locations.get(location as usize)
        }
        .copied()
        .context(
            "location selector equals the location count: original out-of-range access unsupported",
        )
    }

    /// `SetLocation` target: the coordinates the selector names, as `DistanceToLocation` selects.
    pub fn location_position(&self, location: i32) -> Result<[i32; 3]> {
        self.selected_location(location)
            .map_err(|error| anyhow::anyhow!("SetLocation: {error}"))
    }

    /// `SetObjectLocation` write: each axis whose flag is nonzero takes the selected location's
    /// coordinate unchanged into the local position; a zero flag leaves that component. The
    /// selection fails (nothing written) when the selector equals the location count.
    pub fn set_location_axes(&mut self, location: i32, flags: [i32; 3]) -> Result<()> {
        let selected = self
            .selected_location(location)
            .map_err(|error| anyhow::anyhow!("SetObjectLocation: {error}"))?;
        for axis in 0..3 {
            if flags[axis] != 0 {
                self.local.position[axis] = selected[axis];
            }
        }
        Ok(())
    }

    /// `SetPosition`/`SetLocation` write: the coordinates become the local position and the
    /// previous-position history unchanged. Returns the change per axis (new minus old local) so
    /// the selected player's shared reference triple can follow it.
    pub fn set_position(&mut self, position: [i32; 3]) -> [i32; 3] {
        let change =
            std::array::from_fn(|axis| position[axis].wrapping_sub(self.local.position[axis]));
        self.local.position = position;
        self.previous_local_position = position;
        change
    }

    /// `SetRotation(x, y, z)`: the arguments masked to 11 bits become the local angles and the
    /// angle history. The matrix rebuild uses the same rotation-mode owner as PlayerTilt.
    /// Existing angles supply no component.
    pub fn set_rotation(&mut self, angles: [i32; 3]) -> Result<()> {
        self.refresh_rotation(angles.map(|angle| angle & 2047))
    }

    /// Rebuild orientation and copy signed angle history without changing the supplied angles.
    pub fn refresh_rotation(&mut self, angles: [i32; 3]) -> Result<()> {
        self.local.angles = angles;
        self.angle_history = self.local.angles;
        self.local.matrix = if self.rotation_mode == 1 {
            Matrix::euler(self.local.wrapped_angles())
        } else {
            Matrix::orientation(self.local.wrapped_angles())
        };
        self.matrix_angles = Some(self.local.angles);
        if let Some(effective) = &mut self.effective {
            if self.parent.is_none() {
                *effective = self.local;
            } else {
                effective.matrix = self.local.matrix;
            }
        }
        Ok(())
    }

    /// `DistanceToLocation`: the rounded Euclidean length, in Q8 units, from the receiver to the
    /// selected location. A selector below zero or above the location count selects the home
    /// location; one equal to the count reads past the table in the original and is unsupported.
    pub fn location_distance(&self, location: i32, inputs: QueryInputs) -> Result<i32> {
        let receiver = if self.parent.is_some() {
            self.query_pose()?.position
        } else {
            inputs
                .linked_position
                .context("DistanceToLocation: linked-position state unavailable")?
                .unwrap_or(self.local.position)
        };
        let target = self
            .selected_location(location)
            .map_err(|error| anyhow::anyhow!("DistanceToLocation: {error}"))?;
        rounded_distance(std::array::from_fn(|axis| {
            receiver[axis].wrapping_sub(target[axis])
        }))
    }

    /// `DistanceFromLocation`: the length from the receiver's current local coordinates to the
    /// selected location, with the selection `DistanceToLocation` uses. The differences wrap at
    /// 32 bits and an out-of-range length converts to the x87 integer-indefinite value, as the
    /// original's masked conversion does, instead of failing.
    pub fn location_distance_from_local(&self, location: i32) -> Result<i32> {
        let target = self
            .selected_location(location)
            .map_err(|error| anyhow::anyhow!("DistanceFromLocation: {error}"))?;
        Ok(rounded_distance_or_indefinite(std::array::from_fn(
            |axis| target[axis].wrapping_sub(self.local.position[axis]),
        )))
    }

    /// Distance the `RTX` task compares with `dialog_max_distance`: the rounded Euclidean length of
    /// the receiver-to-player difference, shifted right eight bits (arithmetic) to whole units.
    /// Unlike `PlayerDistance` it is not replaced by the `neversaydie` override.
    pub fn speaker_distance(&self, inputs: QueryInputs) -> Result<i32> {
        let (receiver, player) = self.distance_positions(inputs)?;
        let difference = [0, 1, 2].map(|axis| receiver[axis].wrapping_sub(player[axis]));
        Ok(rounded_distance(difference)? >> 8)
    }

    /// Evaluate published player distance/facing/looking/arc rules against explicit current inputs.
    /// Unsupported query names return None; absent required state is an error.
    pub fn query(
        &self,
        name: Native,
        arguments: &[cyrus_soup::Argument],
        inputs: QueryInputs,
    ) -> Result<Option<i32>> {
        let accurate = name == Native::AcuratePlayerDistance;
        let distance = name == Native::PlayerDistance || accurate;
        let facing = name == Native::PlayerFacing;
        let looking = name == Native::PlayerLooking;
        let arc = name == Native::PlayerArc;
        let arctan = name == Native::PlayerArcTan;
        if !distance && !facing && !looking && !arc && !arctan {
            return Ok(None);
        }
        if arctan {
            ensure!(arguments.is_empty(), "PlayerArctan requires no arguments");
            let (receiver, player) = self.distance_positions(inputs)?;
            return Ok(Some(super::player_status::player_arctan([
                receiver[0].wrapping_sub(player[0]),
                receiver[2].wrapping_sub(player[2]),
            ])));
        }
        if arc {
            let [offset, tolerance] = arguments else {
                anyhow::bail!("PlayerArc requires two arguments");
            };
            let player = inputs
                .player
                .context("PlayerArc selected-player input unavailable")?;
            let pose = self.query_pose()?;
            let receiver = if self.parent.is_some() {
                pose.position
            } else {
                inputs
                    .linked_position
                    .context("PlayerArc linked-position state unavailable")?
                    .unwrap_or(self.local.position)
            };
            let x = receiver[0].wrapping_sub(player.position[0]);
            let z = receiver[2].wrapping_sub(player.position[2]);
            let target = i32::from(query_bearing(x, z));
            let heading = wrap(pose.angles[1].wrapping_sub(offset.integer()?));
            let difference = wrap(heading - target + 1024) - 1024;
            return Ok(Some(i32::from(difference.abs() <= tolerance.integer()?)));
        }
        if looking {
            let [tolerance] = arguments else {
                anyhow::bail!("PlayerLooking requires one argument");
            };
            let player = inputs
                .player
                .context("PlayerLooking selected-player input unavailable")?;
            let receiver = if self.parent.is_some() {
                self.query_pose()?.position
            } else {
                inputs
                    .linked_position
                    .context("PlayerLooking linked-position state unavailable")?
                    .unwrap_or(self.local.position)
            };
            let x = player.position[0].wrapping_sub(receiver[0]);
            let z = player.position[2].wrapping_sub(receiver[2]);
            let bearing = query_bearing(x, z);
            let target = wrap(i32::from(player.heading) + 1024);
            let difference = wrap(target - i32::from(bearing) + 1024) - 1024;
            return Ok(Some(i32::from(difference.abs() <= tolerance.integer()?)));
        }
        if distance {
            ensure!(arguments.is_empty(), "{name} requires no arguments");
            if inputs
                .distance_override
                .context("PlayerDistance override state unavailable")?
            {
                return Ok(Some(9_999_999));
            }
            let (receiver_position, player_position) = self.distance_positions(inputs)?;
            if accurate {
                // The rounded Euclidean length of the three-axis difference, not the Manhattan sum.
                return Ok(Some(rounded_distance(std::array::from_fn(|axis| {
                    receiver_position[axis].wrapping_sub(player_position[axis])
                }))?));
            }
            let distance = receiver_position
                .into_iter()
                .zip(player_position)
                .fold(0i32, |sum, (a, b)| {
                    sum.wrapping_add(a.wrapping_sub(b).wrapping_abs())
                });
            Ok(Some(distance))
        } else {
            let player = inputs
                .player
                .context("PlayerFacing selected-player input unavailable")?;
            let pose = self.query_pose()?;
            let [offset, tolerance] = arguments else {
                anyhow::bail!("PlayerFacing requires two arguments");
            };
            let target = wrap(pose.angles[1].wrapping_add(offset.integer()?));
            let difference = wrap(i32::from(player.heading) - target + 1024) - 1024;
            Ok(Some(i32::from(difference.abs() <= tolerance.integer()?)))
        }
    }
}

fn serialize_matrix<S: serde::Serializer>(
    matrix: &Matrix,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    matrix.0.serialize(serializer)
}

pub use cyrus_collision::distance::rounded_distance;
use cyrus_collision::distance::{rounded_distance_or_indefinite, single_precision_length};

/// Original single-precision normalization to Q16, using nearest-even integers.
pub(super) fn normalized_direction(differences: [i32; 3]) -> [i32; 3] {
    let divisor = single_precision_length(differences) / 65536.0;
    if divisor == 0.0 {
        return [0; 3];
    }
    differences.map(|component| ((component as f32) / divisor).round_ties_even() as i32)
}

/// Stored poses use float bits so serialization cannot round retained matrices.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct SpatialSnapshot {
    #[serde(default)]
    families: Vec<FamilyGroup>,
    #[serde(default)]
    family_updates: Vec<(u8, usize)>,
    actors: Vec<Option<SavedSpatialActor>>,
    order: Vec<usize>,
    #[serde(default)]
    refreshes: u32,
}

impl SpatialSnapshot {
    /// Pose used by off-live light preparation, without refreshing families.
    pub(super) fn actor_pose(&self, index: usize) -> Result<Option<Pose>> {
        self.actors
            .get(index)
            .context("saved light spatial actor absent")?
            .as_ref()
            .map(|actor| {
                actor
                    .effective
                    .as_ref()
                    .unwrap_or(&actor.local)
                    .clone()
                    .restore()
            })
            .transpose()
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct SavedPose {
    position: [i32; 3],
    angles: [i32; 3],
    matrix_bits: [[u32; 3]; 3],
}
impl From<Pose> for SavedPose {
    fn from(pose: Pose) -> Self {
        Self {
            position: pose.position,
            angles: pose.angles,
            matrix_bits: pose.matrix.0.map(|row| row.map(f32::to_bits)),
        }
    }
}
impl SavedPose {
    pub(super) fn restore(self) -> Result<Pose> {
        let matrix = self.matrix_bits.map(|row| row.map(f32::from_bits));
        ensure!(
            matrix.iter().flatten().all(|value| value.is_finite()),
            "saved pose matrix is nonfinite"
        );
        Ok(Pose {
            position: self.position,
            angles: self.angles,
            matrix: Matrix(matrix),
        })
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SavedSpatialActor {
    local: SavedPose,
    locations: Vec<[i32; 3]>,
    effective: Option<SavedPose>,
    previous_effective_position: Option<[i32; 3]>,
    #[serde(default)]
    previous_effective_angles: Option<[i32; 3]>,
    previous_local_position: [i32; 3],
    water_rollback_position: Option<[i32; 3]>,
    angle_history: [i32; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    matrix_angles: Option<[i32; 3]>,
    initial_angles: [i32; 3],
    parent: Option<usize>,
    linked_position: Option<[i32; 3]>,
    #[serde(default)]
    link: Option<PositionLink>,
    #[serde(default)]
    detached_link_offset: Option<[i32; 3]>,
    #[serde(default)]
    link_command: Option<super::NativeCommandState>,
    #[serde(default)]
    link_cache: [i32; 3],
    #[serde(default)]
    link_previous: [i32; 3],
    no_slave_rotation: bool,
    rotation_mode: u8,
}
impl From<&ActorSpatial> for SavedSpatialActor {
    fn from(actor: &ActorSpatial) -> Self {
        Self {
            local: actor.local.into(),
            locations: actor.locations.clone(),
            effective: actor.effective.map(Into::into),
            previous_effective_position: actor.previous_effective_position,
            previous_effective_angles: actor.previous_effective_angles,
            previous_local_position: actor.previous_local_position,
            water_rollback_position: actor.water_rollback_position,
            angle_history: actor.angle_history,
            matrix_angles: actor.matrix_angles,
            initial_angles: actor.initial_angles,
            parent: actor.parent,
            linked_position: actor.linked_position,
            link: actor.link,
            detached_link_offset: actor.detached_link_offset,
            link_command: actor.link_command,
            link_cache: actor.link_cache,
            link_previous: actor.link_previous,
            no_slave_rotation: actor.no_slave_rotation,
            rotation_mode: actor.rotation_mode,
        }
    }
}
impl SpatialWorld {
    pub(super) fn snapshot(&self) -> SpatialSnapshot {
        SpatialSnapshot {
            families: self.families.clone(),
            family_updates: self.family_updates.clone(),
            actors: self
                .actors
                .iter()
                .map(|actor| actor.as_ref().map(Into::into))
                .collect(),
            order: self.order.clone(),
            refreshes: self.refreshes,
        }
    }

    /// Retain family ownership as initialized, independently of later attribute writes.
    /// The aggregate validates installed identity; no family refresh or startup runs.
    pub(super) fn from_snapshot(snapshot: SpatialSnapshot, actors: &[ScriptActor]) -> Result<Self> {
        ensure!(
            snapshot.actors.len() == actors.len(),
            "spatial snapshot actor census differs"
        );
        let mut restored = Vec::with_capacity(actors.len());
        for (index, saved) in snapshot.actors.into_iter().enumerate() {
            let Some(saved) = saved else {
                ensure!(
                    actors[index].placement().is_none(),
                    "actor {index}: saved map spatial owner absent"
                );
                restored.push(None);
                continue;
            };
            let home = if let Some(placement) = actors[index].placement() {
                let mut home = [0; 3];
                for (axis, value) in placement.map_position.into_iter().enumerate() {
                    home[axis] = value
                        .checked_mul(256)
                        .and_then(|value| i32::try_from(value).ok())
                        .with_context(|| {
                            format!("actor {index}: installed home axis {axis} outside Q8 range")
                        })?;
                }
                home
            } else {
                ensure!(
                    matches!(
                        actors[index].source,
                        super::ScriptActorSource::Player
                            | super::ScriptActorSource::AlternatePlayer
                            | super::ScriptActorSource::Camera
                            | super::ScriptActorSource::Created(_)
                    ),
                    "actor {index}: unexpected standalone spatial owner"
                );
                ensure!(
                    saved.parent.is_none(),
                    "actor {index}: standalone parent unsupported"
                );
                *saved
                    .locations
                    .first()
                    .with_context(|| format!("actor {index}: saved home absent"))?
            };
            let locations: Vec<_> = std::iter::once(home)
                .chain(actors[index].location_offsets.iter().map(|offset| {
                    std::array::from_fn(|axis| home[axis].wrapping_add(offset[axis]))
                }))
                .collect();
            ensure!(
                saved.locations.len() == locations.len() && saved.locations[1..] == locations[1..],
                "actor {index}: saved authored locations differ"
            );
            ensure!(
                saved.link.is_none() || saved.detached_link_offset.is_none(),
                "actor {index}: ambiguous active/detached position-link allocation"
            );
            restored.push(Some(ActorSpatial {
                local: saved
                    .local
                    .restore()
                    .with_context(|| format!("actor {index} saved local pose"))?,
                locations: saved.locations,
                effective: saved
                    .effective
                    .map(SavedPose::restore)
                    .transpose()
                    .with_context(|| format!("actor {index} saved effective pose"))?,
                previous_effective_position: saved.previous_effective_position,
                previous_effective_angles: saved.previous_effective_angles,
                previous_local_position: saved.previous_local_position,
                water_rollback_position: saved.water_rollback_position,
                angle_history: saved.angle_history,
                matrix_angles: saved.matrix_angles,
                initial_angles: saved.initial_angles,
                parent: saved.parent,
                linked_position: saved.linked_position,
                link: saved.link,
                detached_link_offset: saved.detached_link_offset,
                link_command: saved.link_command,
                link_cache: saved.link_cache,
                link_previous: saved.link_previous,
                no_slave_rotation: saved.no_slave_rotation,
                rotation_mode: saved.rotation_mode,
            }));
        }
        let mut visited = std::collections::BTreeSet::new();
        for &index in &snapshot.order {
            let state = restored
                .get(index)
                .and_then(Option::as_ref)
                .with_context(|| {
                    format!("saved family order actor {index}: spatial owner absent")
                })?;
            ensure!(
                visited.insert(index),
                "saved family order duplicates actor {index}"
            );
            if let Some(parent) = state.parent {
                ensure!(
                    parent != index && visited.contains(&parent),
                    "actor {index}: saved family parent {parent} absent, cyclic or ordered after child"
                );
            }
        }
        ensure!(
            visited.len() == restored.iter().flatten().count(),
            "saved family traversal census differs"
        );
        let (families, family_updates) = if snapshot.families.is_empty() {
            ensure!(
                actors
                    .iter()
                    .all(|actor| actor.attributes()[Attribute::Master] == 0
                        && actor.attributes()[Attribute::Slave] == 0),
                "saved family lookup table absent for grouped actors"
            );
            (vec![FamilyGroup::default(); 256], Vec::new())
        } else {
            ensure!(
                snapshot.families.len() == 256,
                "saved family table count differs"
            );
            for family in &snapshot.families {
                ensure!(
                    family
                        .master
                        .is_none_or(|index| restored.get(index).is_some_and(Option::is_some)),
                    "saved family table names an absent spatial actor"
                );
            }
            for &(_, index) in &snapshot.family_updates {
                ensure!(
                    restored.get(index).is_some_and(Option::is_some),
                    "saved family update owner absent"
                );
            }
            (snapshot.families, snapshot.family_updates)
        };
        Ok(Self {
            families,
            family_updates,
            actors: restored,
            order: snapshot.order,
            refreshes: snapshot.refreshes,
        })
    }
}

/// Signed runtime-coordinate bearing per preservation's PlayerLooking contract.
pub(super) fn query_bearing(x: i32, z: i32) -> u16 {
    let (mut ax, mut az) = (x.wrapping_abs(), z.wrapping_abs());
    while ax > 511 || az > 511 {
        ax >>= 1;
        az >>= 1;
    }
    if ax == 0 {
        return if z < 0 { 1024 } else { 0 };
    }
    if az == 0 {
        return if x < 0 { 512 } else { 1536 };
    }
    let mut angle = if ax == az {
        if ax.wrapping_add(az) == 0 { 0 } else { 256 }
    } else {
        let (small, large) = if az > ax { (ax, az) } else { (az, ax) };
        let index = ((small.wrapping_shl(10) >> 1) / large) & 511;
        #[allow(clippy::approx_constant)] // Published original angle-table constant.
        let octant = ((f64::from(index) / 512.0).atan() * 65536.0 / 3.141592654) as i32 >> 6;
        if az < ax { 512 - octant } else { octant }
    };
    angle = match (x < 0, z < 0) {
        (true, true) => angle + 1024,
        (true, false) => -angle,
        (false, true) => 1024 - angle,
        (false, false) => angle,
    };
    wrap(-angle) as u16
}

#[cfg(feature = "original-save-import")]
impl ActorSpatial {
    /// Prepare independently retained original histories without refreshing a family.
    /// The caller binds family/link ownership before this component is published.
    pub(super) fn restore_original_position_link(
        &mut self,
        saved: rgpre::import::savegame::SavePositionLink,
        owner: Option<usize>,
    ) {
        self.link = owner.map(|owner| PositionLink {
            owner,
            offset: saved.offset_q8,
        });
        self.detached_link_offset = owner.is_none().then_some(saved.offset_q8);
        self.link_cache = saved.position_q8;
        self.link_previous = saved.previous_position_q8;
        self.linked_position = owner.map(|_| saved.position_q8);
    }

    pub(super) fn from_original(
        saved: &rgpre::import::savegame::SaveActorState,
        location_offsets: &[[i32; 3]],
        attributes: &Attributes,
    ) -> Result<Self> {
        let state = saved.spatial;
        let matrix = Matrix(saved.model_transform.matrix());
        let locations = std::iter::once(state.initial_position_q8)
            .chain(location_offsets.iter().map(|offset| {
                std::array::from_fn(|axis| {
                    state.initial_position_q8[axis].wrapping_add(offset[axis])
                })
            }))
            .collect();
        Ok(Self {
            local: Pose {
                position: state.position_q8,
                angles: state.angles,
                matrix,
            },
            locations,
            effective: Some(Pose {
                position: state.attached_position_q8,
                angles: state.attached_angles,
                matrix,
            }),
            previous_effective_position: Some(state.previous_attached_position_q8),
            previous_effective_angles: Some(state.previous_attached_angles),
            previous_local_position: state.previous_position_q8,
            water_rollback_position: Some(state.water_rollback_position_q8),
            angle_history: state.previous_angles,
            matrix_angles: Some(state.previous_angles),
            initial_angles: state.initial_angles,
            parent: None,
            linked_position: None,
            link: None,
            detached_link_offset: None,
            link_command: None,
            link_cache: [0; 3],
            link_previous: [0; 3],
            no_slave_rotation: attributes[Attribute::NoSlaveRot] != 0,
            rotation_mode: attributes[Attribute::Rotation],
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn player_banked_turns_and_return_to_upright_do_not_accumulate_tilt() {
        let mut actor = receiver([0; 3], vec![]);
        for heading in [40, 100, 160, 100, 40, 0].into_iter().cycle().take(60) {
            actor.snapshot();
            actor.local.angles = [0, heading, 16];
            actor.refresh_player_transform().unwrap();
            actor.snapshot();
            actor.local.angles[2] = 0;
            actor.refresh_player_transform().unwrap();
            assert_eq!(actor.local.matrix.0[1], [0.0, 1.0, 0.0]);
            assert_eq!(actor.angle_history, [0, heading, 16]);
            actor.refresh_player_transform().unwrap();
            assert_eq!(actor.local.matrix.0[1], [0.0, 1.0, 0.0]);
        }
    }

    use super::*;

    fn receiver(position: [i32; 3], locations: Vec<[i32; 3]>) -> ActorSpatial {
        let pose = Pose {
            position,
            angles: [0; 3],
            matrix: Matrix::IDENTITY,
        };
        ActorSpatial {
            local: pose,
            locations,
            effective: None,
            previous_effective_position: None,
            previous_effective_angles: None,
            previous_local_position: position,
            water_rollback_position: None,
            angle_history: [0; 3],
            matrix_angles: None,
            initial_angles: [0; 3],
            parent: None,
            linked_position: None,
            link: None,
            detached_link_offset: None,
            link_command: None,
            link_cache: [0; 3],
            link_previous: [0; 3],
            no_slave_rotation: false,
            rotation_mode: 0,
        }
    }

    #[cfg(feature = "original-save-import")]
    #[test]
    fn original_standalone_spatial_owners_join_traversal_once() {
        let mut world = SpatialWorld {
            actors: vec![Some(receiver([10; 3], vec![])), None],
            order: vec![0],
            refreshes: 0,
            families: vec![FamilyGroup::default(); 256],
            family_updates: Vec::new(),
        };
        world.replace_original_actor(1, receiver([20; 3], vec![]));
        world.replace_original_actor(1, receiver([30; 3], vec![]));
        assert_eq!(world.snapshot().order, [0, 1]);
        world.refresh_families().unwrap();
        assert_eq!(
            world.actor(1).unwrap().query_pose().unwrap().position,
            [30; 3]
        );
        assert_eq!(
            world.snapshot().order.len(),
            world.actors.iter().flatten().count()
        );
    }

    #[cfg(feature = "original-save-import")]
    #[test]
    fn original_family_tables_retain_orphan_angles_across_refresh_and_snapshot() {
        let actor = receiver([100, 200, 300], vec![]);
        let mut world = SpatialWorld {
            actors: vec![Some(actor)],
            order: vec![0],
            refreshes: 0,
            families: vec![FamilyGroup::default(); 256],
            family_updates: vec![(3, 0)],
        };
        let mut saved = vec![FamilyGroup::default(); 256];
        saved[77] = FamilyGroup {
            master: None,
            position_q8: [-10, -20, -30],
            angles: [2050, -40, 50],
        };
        saved[3] = FamilyGroup {
            master: Some(0),
            position_q8: [8; 3],
            angles: [9; 3],
        };
        world.restore_original_families(saved).unwrap();
        assert_eq!(world.family_angles(77), [2050, -40, 50]);
        assert_eq!(world.family_angles(3), [9; 3]);
        let snapshot = world.snapshot();
        assert_eq!(snapshot.families[77].position_q8, [-10, -20, -30]);
        world.refresh_families().unwrap();
        assert_eq!(world.family_angles(77), [2050, -40, 50]);
        assert_eq!(world.family_angles(3), [0; 3]);
        assert_eq!(world.families[3].position_q8, [100, 200, 300]);
        assert_eq!(world.families[77].position_q8, [-10, -20, -30]);
    }

    fn inputs() -> QueryInputs {
        QueryInputs {
            player: None,
            distance_override: None,
            fallback_position: None,
            linked_position: Some(None),
        }
    }

    #[test]
    fn ordinary_refresh_rounds_products_and_consumes_the_delta_once() {
        let mut actor = receiver([0; 3], vec![]);
        actor.local.matrix = Matrix(
            [
                [1064785160, 3147691644, 3196327068],
                [995104864, 1065352745, 3151928672],
                [1048844282, 1002191984, 1064784958],
            ]
            .map(|row| row.map(f32::from_bits)),
        );
        actor.local.angles = [0, 1991, 0];
        actor.refresh_transform().unwrap();
        let expected = [
            [1065290951, 3147691644, 3182428804],
            [999108910, 1065352745, 3150519791],
            [1034948834, 1002191984, 1065290827],
        ];
        assert_eq!(
            actor
                .query_pose()
                .unwrap()
                .matrix
                .0
                .map(|row| row.map(f32::to_bits)),
            expected
        );
        actor.refresh_transform().unwrap();
        assert_eq!(
            actor
                .query_pose()
                .unwrap()
                .matrix
                .0
                .map(|row| row.map(f32::to_bits)),
            expected
        );
        assert_eq!(actor.angle_history, [0; 3]);
    }

    #[test]
    fn repeated_refreshes_consume_rotation_once_and_preserve_axis_lock_snapshot() {
        let mut actor = receiver([0; 3], vec![]);
        actor.snapshot();
        actor.local.angles[1] = 512;
        actor.refresh_transform().unwrap();
        assert_eq!(
            actor
                .query_pose()
                .unwrap()
                .matrix
                .transform([0, 0, 256])
                .unwrap(),
            [-256, 0, 0]
        );
        actor.refresh_transform().unwrap();
        assert_eq!(
            actor
                .query_pose()
                .unwrap()
                .matrix
                .transform([0, 0, 256])
                .unwrap(),
            [-256, 0, 0]
        );
        assert_eq!(actor.angle_history, [0; 3]);

        actor.local.angles[1] = 1024;
        actor.refresh_transform().unwrap();
        assert_eq!(
            actor
                .query_pose()
                .unwrap()
                .matrix
                .transform([0, 0, 256])
                .unwrap(),
            [0, 0, -256]
        );
        let mut attributes = Attributes::default();
        attributes[Attribute::StopYRotate] = 1;
        actor.restore_axis_locks(&attributes).unwrap();
        actor.refresh_transform().unwrap();
        assert_eq!(actor.local.angles, [0; 3]);
        assert_eq!(
            actor
                .query_pose()
                .unwrap()
                .matrix
                .transform([0, 0, 256])
                .unwrap(),
            [0, 0, 256]
        );
    }

    #[test]
    fn detaching_keeps_the_effective_pose_as_the_local_pose_and_leaves_the_effective_fields() {
        let effective = Pose {
            position: [11, 22, 33],
            angles: [5, 6, 7],
            matrix: Matrix::orientation([5, 6, 7]),
        };
        let mut actor = receiver([1, 2, 3], vec![[1, 2, 3]]);
        // Without a family record the actor is unchanged.
        assert!(!actor.detach_from_family().unwrap());
        assert_eq!(actor.local.position, [1, 2, 3]);
        // An attached actor before its first family refresh has no effective pose to keep.
        actor.parent = Some(0);
        let error = actor.detach_from_family().unwrap_err().to_string();
        assert!(error.contains("before the first family refresh"), "{error}");
        assert_eq!(actor.parent, Some(0), "a rejected detach stays attached");
        actor.effective = Some(effective);
        assert!(actor.detach_from_family().unwrap());
        assert_eq!(actor.parent, None);
        assert_eq!(actor.local.position, [11, 22, 33]);
        assert_eq!(actor.local.angles, [5, 6, 7]);
        assert_eq!(
            format!("{:?}", actor.local.matrix),
            format!("{:?}", effective.matrix)
        );
        assert_eq!(
            format!("{:?}", actor.effective),
            format!("{:?}", Some(effective)),
            "the effective fields stay as they were"
        );
        assert!(!actor.detach_from_family().unwrap(), "already detached");
    }

    #[test]
    fn set_position_writes_local_and_history_unchanged_and_returns_the_change() {
        let mut actor = receiver([10, 20, 30], vec![[1, 2, 3]]);
        let change = actor.set_position([i32::MAX, -5, 30]);
        assert_eq!(actor.local.position, [i32::MAX, -5, 30]);
        assert_eq!(actor.previous_local_position, [i32::MAX, -5, 30]);
        assert_eq!(
            change,
            [i32::MAX.wrapping_sub(10), -25, 0],
            "the change wraps like the reference translation"
        );
    }

    #[test]
    fn locations_are_selected_like_distance_to_location_and_the_count_is_unsupported() {
        let actor = receiver([0; 3], vec![[1, 2, 3], [4, 5, 6]]);
        assert_eq!(actor.location_position(0).unwrap(), [1, 2, 3]);
        assert_eq!(actor.location_position(1).unwrap(), [4, 5, 6]);
        assert_eq!(
            actor.location_position(-1).unwrap(),
            [1, 2, 3],
            "below zero is home"
        );
        assert_eq!(
            actor.location_position(3).unwrap(),
            [1, 2, 3],
            "above the count is home"
        );
        let error = actor.location_position(2).unwrap_err().to_string();
        assert!(
            error.starts_with("SetLocation: location selector equals the location count"),
            "{error}"
        );
        assert!(receiver([0; 3], vec![]).location_position(0).is_err());
    }

    #[test]
    fn reset_position_restores_only_the_flagged_axes_from_home() {
        let mut actor = receiver([10, 20, 30], vec![[1, 2, 3], [100, 200, 300]]);
        let change = actor.reset_position([true, false, true]).unwrap();
        assert_eq!(actor.local.position, [1, 20, 3]);
        assert_eq!(actor.previous_local_position, [1, 20, 3]);
        assert_eq!(change, [-9, 0, -27]);
        assert_eq!(actor.reset_position([false; 3]).unwrap(), [0; 3]);
        assert!(receiver([0; 3], vec![]).reset_position([true; 3]).is_err());
    }

    #[test]
    fn relocate_moves_the_actor_and_its_previous_position_and_wraps_the_yaw() {
        let mut actor = receiver([10, 20, 30], vec![[1, 2, 3]]);
        actor.relocate([7, 8, 9], 2048 + 5);
        assert_eq!(actor.local.position, [7, 8, 9]);
        assert_eq!(actor.previous_local_position, [7, 8, 9]);
        assert_eq!(actor.local.angles[1], 5);
    }

    #[test]
    fn distance_to_location_matches_the_original_routine() {
        // Rows from the original routine in an emulator: receiver position, location, result.
        type Row = ([i32; 3], [i32; 3], i32);
        let rows: Vec<Row> = serde_json::from_str(
            r#"[
[[1000,2000,3000],[5000,6000,7000],6928],
[[1000,2000,3000],[-2560,0,256],4920],
[[1000,2000,3000],[100000,-20000,65536],119146],
[[1000,2000,3000],[1000,2000,3000],0],
[[1000,2000,3000],[-2000000000,5,5],2000001024],
[[0,0,0],[5000,6000,7000],10488],
[[0,0,0],[-2560,0,256],2573],
[[0,0,0],[100000,-20000,65536],121223],
[[0,0,0],[1000,2000,3000],3742],
[[0,0,0],[-2000000000,5,5],2000000000],
[[-5000,700,12345],[5000,6000,7000],12516],
[[-5000,700,12345],[-2560,0,256],12353],
[[-5000,700,12345],[100000,-20000,65536],119511],
[[-5000,700,12345],[1000,2000,3000],11181],
[[-5000,700,12345],[-2000000000,5,5],1999995008],
[[2000000000,0,0],[5000,6000,7000],1999995008],
[[2000000000,0,0],[-2560,0,256],2000002560],
[[2000000000,0,0],[100000,-20000,65536],1999900032],
[[2000000000,0,0],[1000,2000,3000],1999998976],
[[2000000000,0,0],[-2000000000,5,5],294967296]
]"#,
        )
        .unwrap();
        for (position, location, expected) in rows {
            let actor = receiver(position, vec![[0; 3], location]);
            assert_eq!(
                actor.location_distance(1, inputs()).unwrap(),
                expected,
                "{position:?} to {location:?}"
            );
        }
    }

    #[test]
    fn distance_from_location_measures_from_the_local_position_through_the_masked_helper() {
        let table = vec![[0; 3], [3, 4, 0], [2_147_483_647, 0, 0]];
        let actor = receiver([0; 3], table.clone());
        assert_eq!(actor.location_distance_from_local(0).unwrap(), 0);
        assert_eq!(actor.location_distance_from_local(1).unwrap(), 5);
        assert_eq!(actor.location_distance_from_local(2).unwrap(), i32::MIN);
        // Selection matches DistanceToLocation: out of range selects home, the count is unsupported.
        assert_eq!(actor.location_distance_from_local(-1).unwrap(), 0);
        assert_eq!(actor.location_distance_from_local(4).unwrap(), 0);
        assert!(actor.location_distance_from_local(3).is_err());
        // The receiver's linked position is not used; differences wrap at 32 bits.
        let moved = receiver([3, 4, 0], table);
        assert_eq!(moved.location_distance_from_local(1).unwrap(), 0);
        assert_eq!(moved.location_distance_from_local(0).unwrap(), 5);
    }

    #[test]
    fn detached_position_link_retains_allocation_offset_and_cache_history() {
        let mut actor = receiver([0; 3], vec![[0; 3]]);
        actor.link_to(1, [17, -29, 41]);
        actor.set_link_cache([2, 3, 5]);
        actor.set_link_cache([7, 11, 13]);
        actor.unlink();
        assert!(actor.link.is_none());
        assert!(actor.linked_position().is_none());
        assert_eq!(actor.detached_link_offset, Some([17, -29, 41]));
        assert_eq!(actor.link_cache, [7, 11, 13]);
        assert_eq!(actor.link_previous, [2, 3, 5]);
        let saved: SavedSpatialActor = (&actor).into();
        let decoded: SavedSpatialActor =
            serde_json::from_value(serde_json::to_value(saved).unwrap()).unwrap();
        assert_eq!(decoded.detached_link_offset, Some([17, -29, 41]));
        actor.unlink();
        assert_eq!(actor.detached_link_offset, Some([17, -29, 41]));
        actor.link_to(2, [-1, -2, -3]);
        assert_eq!(actor.detached_link_offset, None);
        actor.unlink();
        assert_eq!(actor.detached_link_offset, Some([-1, -2, -3]));
    }

    #[test]
    fn distance_to_location_selects_home_out_of_range_and_rejects_the_count() {
        let actor = receiver([0; 3], vec![[256, 0, 0], [0, 512, 0]]);
        assert_eq!(actor.location_distance(0, inputs()).unwrap(), 256);
        assert_eq!(actor.location_distance(1, inputs()).unwrap(), 512);
        assert_eq!(actor.location_distance(-1, inputs()).unwrap(), 256);
        assert_eq!(actor.location_distance(3, inputs()).unwrap(), 256);
        assert!(actor.location_distance(2, inputs()).is_err());
    }
}
