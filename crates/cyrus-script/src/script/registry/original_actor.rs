//! Retained actor values bind before any native receiver is changed.
use super::*;
use crate::script::ScriptControl;
use rgpre::import::savegame::{
    SaveActorBinding, SaveActorController, SaveActorOwners, SaveActorSpatial, SaveObject,
    SavePositionLink, SavePositionLinkAllocation, SavePositionLinkCommand,
};

impl ScriptWorld {
    fn original_actor_controller(
        &self,
        id: ScriptActorId,
        expected: SaveActorBinding,
    ) -> Result<&ActorControlState> {
        let index = self.resolve(id)?;
        let actor = &self.actors[index];
        let runtime = actor
            .runtime_identifier
            .context("native runtime identity absent")? as u16;
        let object_id = match &actor.source {
            ScriptActorSource::Player => -2,
            ScriptActorSource::AlternatePlayer => -3,
            ScriptActorSource::Camera => 2,
            ScriptActorSource::Map(placement) if !placement.object_type.has_separate_record() => {
                i32::from(runtime)
            }
            _ => anyhow::bail!("native allocation has no ordinary SMOB controller owner"),
        };
        anyhow::ensure!(
            expected.object_id == object_id && expected.runtime_identifier == runtime,
            "controller owner/runtime identity mismatch"
        );
        actor.control.as_ref().context("native controller absent")
    }

    /// Capture the complete represented controller without advancing native state.
    /// Unestablished held-item, grip, scabbard or surface owners reject rather than
    /// substituting allocation defaults. The Anchor value also belongs to the
    /// interpreter; a packed producer must reconcile both current owners.
    /// This does not admit other object fields or a complete original slot.
    pub fn export_original_actor_controller(
        &self,
        id: ScriptActorId,
        expected: SaveActorBinding,
    ) -> Result<SaveActorController> {
        let capture = || -> Result<_> {
            let control = self.original_actor_controller(id, expected)?;
            let actor = &self.actors[id.index];
            let pair = |[first, second]: [Option<i16>; 2], field: &str| -> Result<[i16; 2]> {
                Ok([
                    first.with_context(|| format!("native {field}0 unavailable"))?,
                    second.with_context(|| format!("native {field}1 unavailable"))?,
                ])
            };
            Ok(SaveActorController {
                script_control: control.script_control.bits(),
                heading_change: control.yangle_change,
                rope_wait: control.rope_wait,
                sliding_state: control.slide_flag,
                falling_state: control.falling_state.byte(),
                queued_motion: control.queued_motion.byte(),
                living_state: control.living_state.byte(),
                extra_time: control.extra_time,
                pending_action: control.actions.pending,
                accepted_action: control.actions.accepted,
                action_time: control.jump_window,
                arms_time: control.action_transition_counter,
                jump_time: control.jump_time,
                jump_height: control.jump_height,
                fall_origin_q8: control.fall_origin_y,
                fall_timer: control.fall_timer,
                accumulated_displacement_q8: control.sliding_distance,
                last_direction: control.motion_classification.byte(),
                movement_counter: control.move_counter,
                collision_response: control.last_collide.bits(),
                collision_age: control.last_collide_count,
                overlap_identifier: control.overlap_contact_identifier,
                surface: actor.surface.context("native surface unavailable")?.byte(),
                surface_time: control.surface_time,
                ai_type: control.ai_type.byte(),
                ai_mode: control.ai_mode.byte(),
                ai_delay: control.ai_delay,
                ai_variables: [control.ai.var1, control.ai.var2],
                ai_length: control.ai.length,
                weapon_drawn: u8::from(control.weapon_drawn),
                torch_timer: control.torch_burning,
                extinguished_torch_timer: control.torch_saved,
                held_item: control.held_item.context("native held item unavailable")?,
                motion_q8: control.motion_vector,
                ledge_position_q8: control.ledge_point,
                hand_position_q8: control.hand_point,
                hand_angles: control.hand_angles,
                grip: pair(control.grip_override, "grip")?,
                scabbard: pair(control.scabbard_override, "scabbard")?,
                active: u8::from(control.object_update_excluded),
                hidden: u8::from(control.hidden),
                dead: u8::from(control.killed),
                invisible: u8::from(control.invisible),
                message_index: actor.message_read,
                broadcast_index: actor.broadcast_index,
                anchor: control.anchor,
            })
        };
        capture().with_context(|| {
            format!(
                "world {} SAVEGAME.SAV SMOB actor {} runtime {} complete controller inverse",
                self.world, expected.object_id, expected.runtime_identifier
            )
        })
    }

    /// Capture the receiver script-control byte without normalizing its complete mask.
    /// Reject stale generations, nonordinary allocations, mismatched saved/runtime
    /// identities and missing native controllers. No script or update executes.
    /// This admits no other controller field or complete original slot.
    pub fn export_original_actor_script_control(
        &self,
        id: ScriptActorId,
        expected: SaveActorBinding,
    ) -> Result<ScriptControl> {
        self.original_actor_controller(id, expected)
            .map(|control| control.script_control)
            .with_context(|| {
                format!(
                    "world {} SAVEGAME.SAV SMOB actor {} runtime {} script-control inverse",
                    self.world, expected.object_id, expected.runtime_identifier
                )
            })
    }

    /// Capture the unsigned receiver rope-grab cooldown without advancing it.
    /// Reject stale generations, nonordinary allocations, mismatched saved/runtime
    /// identities and missing native controllers. No script or update executes.
    /// This admits no other controller field or complete original slot.
    pub fn export_original_actor_rope_wait(
        &self,
        id: ScriptActorId,
        expected: SaveActorBinding,
    ) -> Result<u8> {
        self.original_actor_controller(id, expected)
            .map(|control| control.rope_wait)
            .with_context(|| {
                format!(
                    "world {} SAVEGAME.SAV SMOB actor {} runtime {} rope-wait inverse",
                    self.world, expected.object_id, expected.runtime_identifier
                )
            })
    }

    /// Capture the signed receiver heading-change word without refreshing the model.
    /// Reject stale generations, nonordinary allocations, mismatched saved/runtime
    /// identities and missing native controllers. No script or update executes.
    /// This admits no other controller field or complete original slot.
    pub fn export_original_actor_heading_change(
        &self,
        id: ScriptActorId,
        expected: SaveActorBinding,
    ) -> Result<i16> {
        self.original_actor_controller(id, expected)
            .map(|control| control.yangle_change)
            .with_context(|| {
                format!(
                    "world {} SAVEGAME.SAV SMOB actor {} runtime {} heading-change inverse",
                    self.world, expected.object_id, expected.runtime_identifier
                )
            })
    }

    /// Capture the three retained signed motion words without moving the actor.
    /// Their roles depend on motion state; no unit conversion or pose derivation occurs.
    /// Reject stale generations, nonordinary allocations, mismatched saved/runtime
    /// identities and missing native controllers. No script or update executes.
    /// This admits no other controller field or complete original slot.
    pub fn export_original_actor_motion(
        &self,
        id: ScriptActorId,
        expected: SaveActorBinding,
    ) -> Result<[i32; 3]> {
        self.original_actor_controller(id, expected)
            .map(|control| control.motion_vector)
            .with_context(|| {
                format!(
                    "world {} SAVEGAME.SAV SMOB actor {} runtime {} motion inverse",
                    self.world, expected.object_id, expected.runtime_identifier
                )
            })
    }

    /// Capture current supporting actors as saved SMOB identities.
    /// The complete retained population binds ordinary saved/runtime owners to
    /// this generation. Foreign, duplicate or stale references reject before output.
    /// Static placement support has no actor identity; other references remain separate.
    pub fn export_original_actor_supports(
        &self,
        bindings: &[(ScriptActorId, &SaveObject)],
    ) -> Result<Vec<Option<i32>>> {
        let capture = || -> Result<_> {
            let mut native = std::collections::BTreeMap::new();
            let mut initialized = Vec::with_capacity(bindings.len());
            let mut objects = Vec::with_capacity(bindings.len());
            for &(id, object) in bindings {
                let owner = SaveActorBinding {
                    object_id: object.object_id,
                    runtime_identifier: object.runtime_identifier(),
                };
                self.original_actor_controller(id, owner)?;
                anyhow::ensure!(
                    native.insert(self.resolve(id)?, owner.object_id).is_none(),
                    "duplicate native support owner"
                );
                initialized.push(owner);
                objects.push(object.clone());
            }
            SaveActorOwners::bind(&objects, &initialized)?;
            bindings
                .iter()
                .map(|(id, object)| {
                    let support = self.model_support(*id)?;
                    anyhow::ensure!(
                        support.actor.is_none() || support.static_placement.is_none(),
                        "SMOB actor {}: ambiguous actor/static support",
                        object.object_id
                    );
                    support
                        .actor
                        .map(|target| {
                            let index = self.resolve(target)?;
                            native.get(&index).copied().with_context(|| {
                                format!(
                                    "SMOB actor {}: supporting actor has no retained saved owner",
                                    object.object_id
                                )
                            })
                        })
                        .transpose()
                })
                .collect()
        };
        capture().with_context(|| {
            format!(
                "world {} SAVEGAME.SAV SMOB support-reference inverse",
                self.world
            )
        })
    }

    /// Capture current position-link state against the retained saved population.
    /// Receiver and target handles bind to this generation. Every allocation field,
    /// including its independent command context, must be represented natively.
    /// Offsets and both cache histories come from native state without refresh.
    pub fn export_original_position_link_allocations(
        &self,
        bindings: &[(ScriptActorId, &SaveObject)],
    ) -> Result<Vec<Option<SavePositionLinkAllocation>>> {
        let capture = || -> Result<_> {
            let mut native = std::collections::BTreeMap::new();
            let mut initialized = Vec::with_capacity(bindings.len());
            let mut objects = Vec::with_capacity(bindings.len());
            for &(id, object) in bindings {
                let owner = SaveActorBinding {
                    object_id: object.object_id,
                    runtime_identifier: object.runtime_identifier(),
                };
                self.original_actor_controller(id, owner)?;
                anyhow::ensure!(
                    native.insert(self.resolve(id)?, owner.object_id).is_none(),
                    "duplicate native position-link owner"
                );
                initialized.push(owner);
                objects.push(object.clone());
            }
            SaveActorOwners::bind(&objects, &initialized)?;
            bindings.iter().map(|(id, object)| {
                let spatial = self.spatial(*id)?;
                anyhow::ensure!(spatial.link.is_none() || spatial.detached_link_offset.is_none(),
                    "SMOB actor {}: ambiguous active/detached link allocation", object.object_id);
                let offset = spatial.link.map(|link| link.offset).or(spatial.detached_link_offset);
                object.position_link_allocation()?;
                match offset {
                    None => {
                        anyhow::ensure!(spatial.link_command.is_none(), "SMOB actor {}: command context without position-link allocation", object.object_id);
                        anyhow::ensure!(spatial.linked_position().is_none(), "SMOB actor {}: link cache without allocation", object.object_id);
                        Ok(None)
                    }
                    Some(offset) => {
                        anyhow::ensure!(spatial.linked_position() == spatial.link.map(|_| spatial.link_cache),
                            "SMOB actor {}: contradictory position-link effective cache", object.object_id);
                        let owner = spatial.link.map(|link| {
                            let target = self.id(link.owner)?;
                            let index = self.resolve(target)?;
                            native.get(&index).copied().with_context(|| format!(
                                "SMOB actor {}: position-link target has no retained saved owner", object.object_id))
                        }).transpose()?;
                        let command = spatial.link_command.context("position-link native command context unavailable")?;
                        Ok(Some(SavePositionLinkAllocation {
                            link: SavePositionLink {
                                owner,
                                offset_q8: offset,
                                position_q8: spatial.link_cache,
                                previous_position_q8: spatial.link_previous,
                            },
                            command: SavePositionLinkCommand {
                                invocation_words: [command.continuation, command.pause_ticks, command.continuation_direction,
                                    u32::from(command.point_word) | u32::from(command.point_phase.byte()) << 16 | u32::from(command.point_counter) << 24],
                                point_value: command.point_value,
                            },
                        }))
                    }
                }
            }).collect()
        };
        capture().with_context(|| {
            format!(
                "world {} SAVEGAME.SAV SMOB position-link state inverse",
                self.world
            )
        })
    }

    /// Project link values after validating the complete current allocation context.
    pub fn export_original_position_links(
        &self,
        bindings: &[(ScriptActorId, &SaveObject)],
    ) -> Result<Vec<Option<SavePositionLink>>> {
        Ok(self
            .export_original_position_link_allocations(bindings)?
            .into_iter()
            .map(|state| state.map(|allocation| allocation.link))
            .collect())
    }

    /// Capture current saved position-link owner identities for this generation.
    /// The complete represented link state validates before projecting owners.
    pub fn export_original_position_link_owners(
        &self,
        bindings: &[(ScriptActorId, &SaveObject)],
    ) -> Result<Vec<Option<i32>>> {
        Ok(self
            .export_original_position_links(bindings)?
            .into_iter()
            .map(|link| link.and_then(|state| state.owner))
            .collect())
    }

    /// Export the actual cached embedded SMOB model transform without refreshing it.
    /// The retained ordinary owner must identify this generation's native receiver.
    /// Missing/nonfinite caches reject; logical angles never synthesize a matrix.
    /// Spatial history, controllers, references and packed object bytes remain separate.
    pub fn export_original_actor_model_transform(
        &self,
        id: ScriptActorId,
        expected: SaveActorBinding,
    ) -> Result<rgpre::import::savegame::SaveActorTransform> {
        let export = || -> Result<_> {
            let index = self.resolve(id)?;
            let actor = &self.actors[index];
            let runtime = actor
                .runtime_identifier
                .context("native runtime identity absent")? as u16;
            let object_id = match &actor.source {
                ScriptActorSource::Player => -2,
                ScriptActorSource::AlternatePlayer => -3,
                ScriptActorSource::Camera => 2,
                ScriptActorSource::Map(placement)
                    if !placement.object_type.has_separate_record() =>
                {
                    i32::from(runtime)
                }
                _ => anyhow::bail!("native allocation has no ordinary SMOB model owner"),
            };
            anyhow::ensure!(
                expected.object_id == object_id && expected.runtime_identifier == runtime,
                "model owner/runtime identity mismatch"
            );
            let position = actor
                .model
                .position
                .context("cached model translation absent")?;
            let matrix = actor.model.matrix.context("cached model matrix absent")?;
            anyhow::ensure!(
                position
                    .iter()
                    .chain(matrix.iter().flatten())
                    .all(|value| value.is_finite()),
                "cached model transform is nonfinite"
            );
            Ok(rgpre::import::savegame::SaveActorTransform {
                translation_bits: position.map(f32::to_bits),
                matrix_bits: matrix.map(|row| row.map(f32::to_bits)),
            })
        };
        export().with_context(|| {
            format!(
                "world {} SAVEGAME.SAV SMOB actor {} runtime {} model inverse",
                self.world, expected.object_id, expected.runtime_identifier
            )
        })
    }

    /// Export current local, effective and historical SMOB spatial fields.
    /// Bindings identify independently retained ordinary actors in this generation.
    /// Every owner/history is validated before any output is returned; no family
    /// refresh, controller update or callback runs. This excludes model matrices,
    /// references, controller fields and packed object bytes, so it cannot admit a slot.
    pub fn export_original_actor_spatial(
        &self,
        bindings: &[(ScriptActorId, &SaveObject)],
    ) -> Result<Vec<(SaveActorBinding, SaveActorSpatial)>> {
        self.export_original_position_links(bindings)?;
        let mut seen = BTreeSet::new();
        let mut saved_owners = BTreeSet::new();
        let mut output = Vec::with_capacity(bindings.len());
        for &(id, object) in bindings {
            let mut prepare = || -> Result<_> {
                let index = self.resolve(id)?;
                anyhow::ensure!(seen.insert(index), "duplicate native spatial owner");
                let actor = &self.actors[index];
                let runtime_identifier = actor
                    .runtime_identifier
                    .context("native runtime identity absent")?
                    as u16;
                let object_id = match &actor.source {
                    ScriptActorSource::Player => -2,
                    ScriptActorSource::AlternatePlayer => -3,
                    ScriptActorSource::Camera => 2,
                    ScriptActorSource::Map(placement)
                        if !placement.object_type.has_separate_record() =>
                    {
                        i32::from(runtime_identifier)
                    }
                    _ => anyhow::bail!("native allocation has no ordinary SMOB owner"),
                };
                anyhow::ensure!(
                    object.object_id == object_id
                        && object.runtime_identifier() == runtime_identifier,
                    "retained object/runtime identity mismatch"
                );
                anyhow::ensure!(
                    saved_owners.insert(object_id),
                    "duplicate saved spatial owner"
                );
                let retained = object.actor_state()?;
                anyhow::ensure!(
                    retained.spatial.stable_validity <= 1,
                    "noncanonical retained stable-validity byte is not preserved by native boolean state"
                );
                let spatial = self.spatial(id)?;
                anyhow::ensure!(
                    spatial.parent.is_none(),
                    "attached spatial ownership unsupported"
                );
                let control = actor.control.as_ref().context("native controller absent")?;
                let effective = spatial
                    .effective
                    .context("effective spatial history absent")?;
                let stable = control.stable_local_position;
                Ok((
                    SaveActorBinding {
                        object_id,
                        runtime_identifier,
                    },
                    SaveActorSpatial {
                        position_q8: spatial.local.position,
                        attached_position_q8: effective.position,
                        previous_attached_position_q8: spatial
                            .previous_effective_position
                            .context("previous effective position absent")?,
                        initial_position_q8: *spatial
                            .locations
                            .first()
                            .context("home position absent")?,
                        previous_position_q8: spatial.previous_local_position,
                        water_rollback_position_q8: spatial
                            .water_rollback_position
                            .context("water rollback history absent")?,
                        stable_validity: u8::from(control.stable_position_valid),
                        stored_stable_position_q8: stable,
                        stable_position_q8: control.stable_position_valid.then_some(stable),
                        angles: spatial.local.angles,
                        attached_angles: effective.angles,
                        previous_attached_angles: spatial
                            .previous_effective_angles
                            .context("previous effective angles absent")?,
                        initial_angles: spatial.initial_angles,
                        previous_angles: spatial.angle_history,
                    },
                ))
            };
            output.push(prepare().with_context(|| {
                format!(
                    "world {} SAVEGAME.SAV SMOB actor {} runtime {} spatial inverse",
                    self.world,
                    object.object_id,
                    object.runtime_identifier()
                )
            })?);
        }
        Ok(output)
    }

    /// Rebuild ordinary cells after actor restoration, in serialized SMOB order.
    ///
    /// Bindings must retain file order and include every ordinary cell owner.
    /// Cells use restored effective Q8 positions; insertion prepends each owner.
    /// Persistent and separate installed lists remain independent. Validation is
    /// atomic and runs no callbacks. See preservation SAVEGAME.md, world spatial
    /// and family tables, and commit e799ac8d1107f34217c984d3f7fc6b595a4cbbf4.
    pub fn restore_original_actor_lists(
        &mut self,
        bindings: &[(ScriptActorId, &SaveObject)],
    ) -> Result<()> {
        let mut seen = BTreeSet::new();
        let mut cells = Vec::new();
        for &(id, object) in bindings {
            let index = self.resolve(id)?;
            let context = format!(
                "world {} original actor {} saved owner {} spatial list",
                self.world, index, object.object_id
            );
            anyhow::ensure!(seen.insert(index), "{context}: duplicate receiver");
            let actor = &self.actors[index];
            let expected = match &actor.source {
                ScriptActorSource::Player => -2,
                ScriptActorSource::AlternatePlayer => -3,
                ScriptActorSource::Camera => 2,
                ScriptActorSource::Map(placement)
                    if !placement.object_type.has_separate_record() =>
                {
                    i32::from(
                        actor
                            .runtime_identifier
                            .context("original spatial runtime identity absent")?
                            as u16,
                    )
                }
                _ => anyhow::bail!("{context}: unsupported allocation"),
            };
            anyhow::ensure!(
                object.object_id == expected
                    && actor.runtime_identifier.map(|value| value as u16)
                        == Some(object.runtime_identifier()),
                "{context}: saved identity differs from installed receiver"
            );
            if let ScriptActorSource::Map(placement) = &actor.source {
                let saved = object.actor_state().with_context(|| context.clone())?;
                anyhow::ensure!(
                    (saved.controller.active == 0) == (placement.active == 0),
                    "{context}: changed persistent membership unsupported"
                );
                if placement.active == 0 {
                    let position = if actor.attributes()[Attribute::Slave] == 0 {
                        saved.spatial.position_q8
                    } else {
                        saved.spatial.attached_position_q8
                    };
                    let position = self.spatial(id)?.linked_position().unwrap_or(position);
                    cells.push((index, position));
                }
            }
        }
        let lists = super::super::order::ActorLists::from_original_cells(&self.actors, &cells)
            .with_context(|| format!("world {} original spatial lists", self.world))?;
        self.actor_lists = Some(lists);
        Ok(())
    }

    /// Restore retained actor spatial/controller fields as one component transaction.
    ///
    /// Saved identities must match independently initialized native allocations.
    /// Every reference, represented value and transform is checked before mutation.
    /// This neither runs callbacks nor admits a session: interpreter, animation,
    /// task, global and shared service replacements must join the same off-live
    /// candidate before session publication. Attached families require their own
    /// complete load binding and reject here; detached link caches are retained.
    pub fn restore_original_actor_states(
        &mut self,
        bindings: &[(ScriptActorId, &SaveObject)],
    ) -> Result<()> {
        let mut indices = BTreeSet::new();
        let mut initialized = Vec::with_capacity(bindings.len());
        let mut objects = Vec::with_capacity(bindings.len());
        for &(id, object) in bindings {
            let index = self.resolve(id)?;
            anyhow::ensure!(
                indices.insert(index),
                "original actor: duplicate native receiver {index}"
            );
            let actor = &self.actors[index];
            let object_id = match &actor.source {
                ScriptActorSource::Player => -2,
                ScriptActorSource::AlternatePlayer => -3,
                ScriptActorSource::Camera => 2,
                ScriptActorSource::Map(placement)
                    if !placement.object_type.has_separate_record() =>
                {
                    i32::from(
                        actor
                            .runtime_identifier
                            .context("original actor runtime identity absent")?
                            as u16,
                    )
                }
                _ => anyhow::bail!(
                    "world {} actor {index}: no original actor allocation",
                    self.world
                ),
            };
            initialized.push(SaveActorBinding {
                object_id,
                runtime_identifier: actor
                    .runtime_identifier
                    .context("original actor runtime identity absent")?
                    as u16,
            });
            objects.push(object.clone());
        }
        let owners = SaveActorOwners::bind(&objects, &initialized)
            .with_context(|| format!("world {} original actor ownership", self.world))?;
        let mut replacements = Vec::with_capacity(bindings.len());
        for &(id, object) in bindings {
            let context = format!(
                "world {} actor {} saved owner {}",
                self.world, id.index, object.object_id
            );
            let prepare = || -> Result<_> {
                let receiver = bindings[owners.receiver(object.object_id)?].0;
                anyhow::ensure!(
                    receiver == id,
                    "saved owner names another initialized receiver"
                );
                let state = object.actor_state()?;
                anyhow::ensure!(
                    state.references.parent.is_none() && state.references.linked.is_none(),
                    "original attached-family binding unsupported"
                );
                anyhow::ensure!(
                    object.attachment.is_none(),
                    "original rope attachment binding unsupported"
                );
                let translation = state.model_transform.translation();
                let matrix = state.model_transform.matrix();
                anyhow::ensure!(
                    translation
                        .iter()
                        .chain(matrix.iter().flatten())
                        .all(|v| v.is_finite()),
                    "saved model transform is nonfinite"
                );
                anyhow::ensure!(
                    self.spatial
                        .as_ref()
                        .is_some_and(|spatial| spatial.original_slot(id.index)),
                    "native spatial allocation absent"
                );
                let actor = &self.actors[id.index];
                actor
                    .control
                    .as_ref()
                    .context("native controller allocation absent")?;
                validate_controller(&state.controller)?;
                let attributes = object.attributes.map(Attributes::from).unwrap_or_else(|| {
                    self.shell_templates
                        .get(actor.name())
                        .map(|template| template.attributes.clone())
                        .unwrap_or_default()
                });
                let mut spatial = super::super::ActorSpatial::from_original(
                    &state,
                    &actor.location_offsets,
                    &attributes,
                )?;
                if let Some(allocation) = object.position_link_allocation()? {
                    let link = allocation.link;
                    let owner = link
                        .owner
                        .map(|owner| {
                            owners
                                .receiver(owner)
                                .map(|binding| bindings[binding].0.index)
                        })
                        .transpose()?;
                    spatial.restore_original_position_link(link, owner);
                    let [continuation, pause_ticks, continuation_direction, packed] =
                        allocation.command.invocation_words;
                    spatial.link_command = Some(super::super::NativeCommandState {
                        continuation,
                        pause_ticks,
                        continuation_direction,
                        point_value: allocation.command.point_value,
                        point_word: packed as u16,
                        point_phase: super::super::PointPhase::from_byte((packed >> 16) as u8),
                        point_counter: (packed >> 24) as u8,
                    });
                }
                let support = state
                    .references
                    .support
                    .map(|owner| owners.receiver(owner).map(|binding| bindings[binding].0))
                    .transpose()?;
                Ok((spatial, state, attributes, support, translation, matrix))
            };
            replacements.push((id.index, prepare().with_context(|| context)?));
        }
        // All fallible work ends above this boundary.
        for (index, (spatial, retained, attributes, support, translation, matrix)) in replacements {
            self.spatial
                .as_mut()
                .unwrap()
                .replace_original_actor(index, spatial);
            let actor = &mut self.actors[index];
            actor.attributes = attributes;
            actor.surface = Some(Surface::from_byte(retained.controller.surface));
            actor.message_read = retained.controller.message_index;
            actor.broadcast_index = retained.controller.broadcast_index;
            apply_controller(
                actor.control.as_mut().unwrap(),
                retained.controller,
                retained.spatial,
            );
            actor.model.position = Some(translation);
            actor.model.matrix = Some(matrix);
            actor.model.support = model::ModelSupportOwners {
                actor: support,
                static_placement: None,
            };
            if let Some(current) = actor.model.current.as_mut() {
                current.pose.position = self
                    .spatial
                    .as_ref()
                    .unwrap()
                    .actor(index)
                    .unwrap()
                    .local
                    .position;
                current.pose.angles = self
                    .spatial
                    .as_ref()
                    .unwrap()
                    .actor(index)
                    .unwrap()
                    .local
                    .angles;
                current.pose.matrix = cyrus_world::transform::Matrix(matrix);
                current.position = translation;
            }
        }
        Ok(())
    }
}

fn validate_controller(state: &SaveActorController) -> Result<()> {
    for (field, value) in [
        ("active", state.active),
        ("hidden", state.hidden),
        ("dead", state.dead),
        ("invisible", state.invisible),
        ("weapon_drawn", state.weapon_drawn),
    ] {
        anyhow::ensure!(
            value <= 1,
            "saved controller {field}: nonboolean value {value} is not representable"
        );
    }
    Ok(())
}

fn apply_controller(
    control: &mut ActorControlState,
    state: SaveActorController,
    spatial: SaveActorSpatial,
) {
    control.script_control = ScriptControl::from_bits(state.script_control);
    control.yangle_change = state.heading_change;
    control.rope_wait = state.rope_wait;
    control.slide_flag = state.sliding_state;
    control.falling_state = JumpMotion::from_byte(state.falling_state);
    control.queued_motion = JumpMotion::from_byte(state.queued_motion);
    control.living_state = LivingState::from_byte(state.living_state);
    control.extra_time = state.extra_time;
    control.actions = [state.pending_action, state.accepted_action].into();
    control.jump_window = state.action_time;
    control.action_transition_counter = state.arms_time;
    control.jump_time = state.jump_time;
    control.jump_height = state.jump_height;
    control.fall_origin_y = state.fall_origin_q8;
    control.fall_timer = state.fall_timer;
    control.sliding_distance = state.accumulated_displacement_q8;
    control.motion_classification = MotionDirection::from_byte(state.last_direction);
    control.move_counter = state.movement_counter;
    control.last_collide = super::super::CollisionFlags::from_bits(state.collision_response);
    control.last_collide_count = state.collision_age;
    control.overlap_contact_identifier = state.overlap_identifier;
    control.surface_time = state.surface_time;
    control.ai_type = AiType::from_byte(state.ai_type);
    control.ai_mode = crate::script::AiMode::from_byte(state.ai_mode);
    control.ai_delay = state.ai_delay;
    control.ai = AiRecord {
        var1: state.ai_variables[0],
        var2: state.ai_variables[1],
        length: state.ai_length,
    };
    control.weapon_drawn = state.weapon_drawn != 0;
    control.torch_burning = state.torch_timer;
    control.torch_saved = state.extinguished_torch_timer;
    control.held_item = Some(state.held_item);
    control.motion_vector = state.motion_q8;
    control.ledge_point = state.ledge_position_q8;
    control.hand_point = state.hand_position_q8;
    control.hand_angles = state.hand_angles;
    control.grip_override = state.grip.map(Some);
    control.scabbard_override = state.scabbard.map(Some);
    control.object_update_excluded = state.active != 0;
    control.hidden = state.hidden != 0;
    control.killed = state.dead != 0;
    control.invisible = state.invisible != 0;
    control.anchor = state.anchor;
    control.stable_position_valid = spatial.stable_validity != 0;
    control.stable_local_position = spatial.stored_stable_position_q8;
}
