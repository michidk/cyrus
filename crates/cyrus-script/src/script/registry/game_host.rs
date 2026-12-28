//! The SOUP host one actor's program runs against: native calls, property and flag access.
use super::*;

pub(super) struct GameHost<'a, 'sound, 'input, 'random> {
    pub(super) native_source_program: Option<std::sync::Arc<cyrus_soup::program::Program>>,
    pub(super) registry: &'a mut ScriptWorld,
    pub(super) world: u32,
    pub(super) animation_system: bool,
    pub(super) task_system: bool,
    pub(super) inputs: ScriptInputs<'input>,
    pub(super) index: usize,
    pub(super) generation: u64,
    pub(super) sounds:
        Option<&'sound mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>>,
    pub(super) random: Option<&'random mut cyrus_game::random::EngineRandom>,
    pub(super) ordinary_actors: Option<&'a [ScriptActorId]>,
    pub(super) walk_map_count: Option<usize>,
}
impl<'input> GameHost<'_, '_, 'input, '_> {
    /// The selected player's step check, then the water and lava transitions its support query
    /// returned (the original's surface handler runs inside that query).
    pub(super) fn player_step_clear_with_transition(
        &mut self,
        id: ScriptActorId,
        ground: ground::OrdinaryGroundQuery<'_>,
        direction: StepDirection,
    ) -> Result<bool> {
        let clear = self.registry.player_step_clear(id, ground, direction);
        if !self
            .registry
            .transient
            .pending_surface_transitions
            .is_empty()
        {
            let ticks = self.inputs.clock.nominal_ticks.unwrap_or(0);
            let random = self
                .random
                .as_deref_mut()
                .context("surface transition random owner unavailable")?;
            let sounds = self
                .sounds
                .as_deref_mut()
                .context("surface transition sound handler unavailable")?;
            self.registry
                .flush_surface_transitions(id, ticks, random, sounds)?;
        }
        clear
    }

    /// The shared native-command source: the actor whose ordinary interpreter entry ran last. It is
    /// the original's shared source actor reference, read by `MoveAboveMe` and `PointAt`
    /// independently of their receiver. Unknown before any such entry, and a source retained from
    /// a replaced world names a departed actor; both are explicit errors.
    pub(super) fn native_source_actor(&self, native: &str) -> Result<ScriptActorId> {
        match self.registry.globals.native_source {
            super::super::activation::NativeSource::Actor { generation, index }
                if generation == self.generation =>
            {
                self.registry.id(index)
            }
            super::super::activation::NativeSource::Actor { .. } => {
                anyhow::bail!("{native}: the retained native source belongs to a replaced world")
            }
            super::super::activation::NativeSource::Unknown => {
                anyhow::bail!("{native}: no interpreter entry has established the native source")
            }
            super::super::activation::NativeSource::Separate => {
                anyhow::bail!(
                    "{native}: shared separate temporary source has no registry actor identity"
                )
            }
        }
    }

    pub(super) fn separate_native_source(
        &self,
        native: &str,
    ) -> Result<&super::super::activation::SeparateNativeSource> {
        self.registry
            .globals
            .separate_native_source
            .as_ref()
            .with_context(|| format!("{native}: retained separate native source contents absent"))
    }

    pub(super) fn native_source_local(&self, native: &str) -> Result<super::super::spatial::Pose> {
        if matches!(
            self.registry.globals.native_source,
            super::super::activation::NativeSource::Separate
        ) {
            if let Some(index) = self.registry.active_separate_native_source() {
                return Ok(self.registry.spatial(self.registry.id(index)?)?.local);
            }
            return self
                .separate_native_source(native)?
                .local
                .as_ref()
                .map(super::super::activation::NativeSourcePose::pose)
                .with_context(|| format!("{native}: retained separate source pose unavailable"));
        }
        Ok(self
            .registry
            .spatial(self.native_source_actor(native)?)?
            .local)
    }

    pub(super) fn native_source_position(&self, native: &str) -> Result<[i32; 3]> {
        if matches!(
            self.registry.globals.native_source,
            super::super::activation::NativeSource::Separate
        ) {
            if let Some(index) = self.registry.active_separate_native_source() {
                return self.registry.query_position(self.registry.id(index)?);
            }
            return self
                .separate_native_source(native)?
                .position
                .with_context(|| {
                    format!("{native}: retained separate source position unavailable")
                });
        }
        self.registry
            .query_position(self.native_source_actor(native)?)
    }

    pub(super) fn native_source_attribute(&self, native: &str, attribute: Attribute) -> Result<u8> {
        if matches!(
            self.registry.globals.native_source,
            super::super::activation::NativeSource::Separate
        ) {
            if let Some(index) = self.registry.active_separate_native_source() {
                return Ok(self.registry.actors[index].attributes[attribute]);
            }
            return Ok(self.separate_native_source(native)?.attributes[attribute]);
        }
        Ok(self.registry.actors[self.native_source_actor(native)?.index].attributes[attribute])
    }

    pub(super) fn native_source_model_position(&self, native: &str) -> Result<[f32; 3]> {
        let position = if matches!(
            self.registry.globals.native_source,
            super::super::activation::NativeSource::Separate
        ) {
            if let Some(index) = self.registry.active_separate_native_source() {
                self.registry.actors[index].model.position
            } else {
                self.separate_native_source(native)?
                    .model_position
                    .map(|position| position.map(f32::from_bits))
            }
        } else {
            self.registry.actors[self.native_source_actor(native)?.index]
                .model
                .position
        };
        position.with_context(|| format!("{native}: source stored model position unavailable"))
    }

    /// Mask 2 of the flag byte of `WaitLineUp`'s argument actor. An actor without a control
    /// record never had the flag set, since only a lineup sets it, so it reads clear.
    pub(super) fn argument_alignment_flag(&self, arguments: &[Argument]) -> Result<bool> {
        let [Argument::Actor(actor)] = arguments else {
            anyhow::bail!("WaitLineUp requires one actor reference")
        };
        let index = self
            .registry
            .resolve(*actor)
            .context("WaitLineUp argument actor")?;
        Ok(self.registry.actors[index]
            .control
            .as_ref()
            .is_some_and(|control| {
                control
                    .script_control
                    .contains(ScriptControl::HOOK_DISABLED)
            }))
    }

    /// Apply the logical camera actor positions the location natives' pose update published, once
    /// the native succeeded; a failed native discards them.
    pub(super) fn finish_camera_update(&mut self, succeeded: bool) -> Result<()> {
        let Some(service) = self.inputs.services.camera_update else {
            return Ok(());
        };
        let published = service.take_published();
        if !succeeded {
            return Ok(());
        }
        let camera_updated = !published.is_empty();
        self.registry.apply_camera_publication(published)?;
        if camera_updated && let Some(driver) = self.inputs.services.ambient_sound {
            self.registry.publish_sound_listener(driver);
        }
        Ok(())
    }

    pub(super) fn actor_is_dead(&self, index: usize) -> Result<bool> {
        self.registry
            .query_is_dead(self.registry.id(index)?, self.selected_player())
    }

    pub(super) fn fighting_position(&self, index: usize) -> Result<[i32; 3]> {
        self.registry.query_position(self.registry.id(index)?)
    }

    pub(super) fn is_fighting(&self) -> Result<bool> {
        let traversal = self
            .ordinary_actors
            .context("isFighting: ordinary traversal unavailable")?;
        let receiver = ScriptActorId {
            generation: self.generation,
            index: self.index,
        };
        let mut nearest = None;
        let mut bound = 65535;
        for &candidate in traversal {
            anyhow::ensure!(
                candidate.generation == self.generation
                    && candidate.index < self.registry.actors.len(),
                "isFighting: stale ordinary actor {candidate:?}"
            );
            if candidate == receiver {
                continue;
            }
            let Some(combat) = self.registry.actors[candidate.index]
                .control
                .as_ref()
                .and_then(|control| control.combat.as_ref())
            else {
                continue;
            };
            if combat.target != Some(receiver)
                || combat.attacker_selection_state != CombatControlState::COORDINATION_ACTIVE
                || self.actor_is_dead(candidate.index)?
            {
                continue;
            }
            let origin = self.fighting_position(self.index)?;
            let position = self.fighting_position(candidate.index)?;
            let differences = std::array::from_fn(|axis| position[axis].wrapping_sub(origin[axis]));
            let distance = cyrus_collision::distance::rounded_distance(differences)?;
            if distance < bound {
                bound = distance;
                nearest = Some(differences);
            }
        }
        let Some([x, _, z]) = nearest else {
            return Ok(false);
        };
        let threshold = self
            .registry
            .combat
            .in_combat_threshold
            .context("isFighting: installed combat threshold unavailable")?;
        Ok(cyrus_collision::distance::rounded_distance([x, 0, z])? < threshold)
    }

    pub(super) fn ambient_call(&self) -> super::super::tasks::AmbientCall<'input> {
        let actor = &self.registry.actors[self.index];
        let position = self.registry.spatial.as_ref().and_then(|world| {
            let spatial = world.actor(self.index).ok()?;
            if spatial.parent.is_some() {
                Some(spatial.effective?.position)
            } else {
                Some(spatial.linked_position.unwrap_or(spatial.local.position))
            }
        });
        super::super::tasks::AmbientCall {
            driver: self.inputs.services.ambient_sound,
            reset: self.inputs.switches.sound_reset,
            position,
            excluded: actor
                .control
                .as_ref()
                .map(|control| control.object_update_excluded),
            killed: actor.control.as_ref().map(|control| control.killed),
            generation: self.generation,
            actor_index: self.index,
        }
    }

    pub(super) fn selected_player(&self) -> Option<ScriptActorId> {
        self.inputs
            .activation
            .map(|inputs| inputs.player)
            .or_else(|| {
                self.registry
                    .selected_player_index()
                    .map(|index| ScriptActorId {
                        generation: self.generation,
                        index,
                    })
            })
    }

    /// Camera slot `showPlayer` requests for the selected player; fallible reads
    /// surface only when the task uses them.
    pub(super) fn camera_slot_request(&self) -> Result<Option<u8>, String> {
        let describe = |error: anyhow::Error| format!("{error:#}");
        let player = self
            .selected_player()
            .ok_or("showPlayer selected player unavailable")?;
        let index = self.registry.resolve(player).map_err(describe)?;
        let control = self.registry.actors[index]
            .control
            .as_ref()
            .ok_or("showPlayer selected-player control unavailable")?;
        let (holding_weapon, _, _) = self
            .actor_weapon_predicates(index, Native::IsHoldingWeapon)
            .map_err(describe)?;
        Ok(super::super::camera::player_slot(
            holding_weapon,
            false,
            control.living_state,
            control.rope_attached,
        ))
    }

    /// The receiver and the selected player as camera native targets.
    pub(super) fn camera_targets(
        &self,
    ) -> (
        Result<super::super::tasks::CameraTarget, String>,
        Result<super::super::tasks::CameraTarget, String>,
    ) {
        let receiver = ScriptActorId {
            generation: self.generation,
            index: self.index,
        };
        (
            self.camera_target(Some(receiver), false),
            self.camera_target(self.selected_player(), true),
        )
    }

    /// An actor as a camera native's target: its camera attributes, the pose the camera binds to
    /// (`camera_binding_pose`) and the camera-wide reads the natives share. Fallible reads
    /// surface only when used.
    pub(super) fn camera_target(
        &self,
        actor: Option<ScriptActorId>,
        guard_weapon: bool,
    ) -> Result<super::super::tasks::CameraTarget, String> {
        let describe = |error: anyhow::Error| format!("{error:#}");
        let id = actor.ok_or("camera target actor unavailable")?;
        let index = self.registry.resolve(id).map_err(describe)?;
        let attributes = &self.registry.actors[index].attributes;
        let pose = self.registry.camera_binding_pose(index).map_err(describe);
        let selected_bound_position = (|| {
            let camera = self
                .registry
                .camera
                .state
                .as_ref()
                .context("camera session unavailable")?;
            let bound = self
                .registry
                .resolve(camera.records[camera.selected.index()].actor)?;
            Ok(self.registry.camera_binding_pose(bound)?.0)
        })()
        .map_err(describe);
        let holding_weapon = if guard_weapon {
            self.actor_weapon_predicates(index, Native::IsHoldingWeapon)
                .map(|(holding, _, _)| holding)
                .map_err(describe)
        } else {
            Ok(false)
        };
        Ok(super::super::tasks::CameraTarget {
            actor: id,
            camera_move: attributes[Attribute::CameraMove],
            pan_type: attributes[Attribute::CameraPanType],
            offsets: [
                Attribute::CameraTargetOffsetX,
                Attribute::CameraTargetOffsetY,
                Attribute::CameraTargetOffsetZ,
                Attribute::CameraOffsetX,
                Attribute::CameraOffsetY,
                Attribute::CameraOffsetZ,
            ]
            .map(|attribute| attributes[attribute]),
            pose,
            selected_bound_position,
            holding_weapon,
        })
    }

    /// The selected player's pose to which the camera binds (`camera_binding_pose`); fallible
    /// reads surface only when used.
    pub(super) fn camera_bound_pose(&self) -> Result<([i32; 3], [u16; 3]), String> {
        let describe = |error: anyhow::Error| format!("{error:#}");
        let player = self
            .selected_player()
            .ok_or("camera bound selected player unavailable")?;
        let index = self.registry.resolve(player).map_err(describe)?;
        self.registry.camera_binding_pose(index).map_err(describe)
    }

    /// The selected player's state for `PlayerFaceObj`; fallible reads surface only when the task
    /// uses them.
    pub(super) fn player_face_state(&self) -> Result<super::super::tasks::PlayerFaceState, String> {
        let describe = |error: anyhow::Error| format!("{error:#}");
        let player = self
            .selected_player()
            .ok_or("PlayerFaceObj selected player unavailable")?;
        let index = self.registry.resolve(player).map_err(describe)?;
        if index == self.index {
            return Err("PlayerFaceObj receiver is the selected player".into());
        }
        let actor = &self.registry.actors[index];
        let control = actor
            .control
            .as_ref()
            .ok_or("PlayerFaceObj selected-player control unavailable")?;
        let animation = actor
            .animation
            .as_ref()
            .ok_or("PlayerFaceObj selected-player animation unavailable")?;
        let pose = self
            .registry
            .spatial
            .as_ref()
            .ok_or("PlayerFaceObj spatial state not prepared")?
            .actor(index)
            .map_err(describe)?
            .local;
        let (holding_weapon, _, _) = self
            .actor_weapon_predicates(index, Native::IsHoldingWeapon)
            .map_err(describe)?;
        let combat_mode = control
            .combat
            .as_ref()
            .is_some_and(|combat| combat.flags.contains(CombatFlags::STANCE));
        Ok(super::super::tasks::PlayerFaceState {
            position: pose.position,
            angles: pose.wrapped_angles(),
            speed: super::super::alignment::speed(
                animation.playback.current_group(),
                Some(&actor.attributes),
            ),
            rate_attribute: actor.attributes[if holding_weapon || combat_mode {
                Attribute::FightTurnSpeed
            } else {
                Attribute::TurnSpeed
            }],
            holding_weapon,
            torch: control.torch_burning != 0,
            response_present: !control.last_collide.is_empty(),
            response_age: control.last_collide_count,
        })
    }

    /// Apply a successful `PlayerFaceObj` call's changes to the selected player.
    pub(super) fn apply_player_face(
        &mut self,
        outcome: super::super::tasks::PlayerFaceOutcome,
    ) -> Result<()> {
        let player = self
            .selected_player()
            .context("PlayerFaceObj selected player unavailable")?;
        let index = self.registry.resolve(player)?;
        let spatial = self
            .registry
            .spatial
            .as_mut()
            .context("PlayerFaceObj spatial state not prepared")?
            .actor_mut(index)?;
        let mut refresh = false;
        if let Some(angles) = outcome.angles {
            refresh = spatial.local.angles != angles.map(i32::from);
            spatial.local.angles = angles.map(i32::from);
        }
        if let Some(position) = outcome.position {
            spatial.local.position = position;
            self.registry.map_updates.register(index)?;
        }
        if refresh {
            spatial.refresh_transform()?;
        }
        // The alignment flag is the hook-disabled bit `DisableHook` also sets, so the player's
        // controller hook stays suppressed while the player is still being aligned.
        let control = self.registry.actors[index]
            .control
            .as_mut()
            .context("PlayerFaceObj selected-player control unavailable")?;
        if outcome.aligning {
            control.script_control.insert(ScriptControl::HOOK_DISABLED);
        } else {
            control.script_control.remove(ScriptControl::HOOK_DISABLED);
        }
        if let Some(state) = outcome.return_state {
            self.registry.globals.native_command_return = state;
        }
        Ok(())
    }

    /// `DrawSword`'s action for the receiver `id`.
    pub(super) fn draw_sword(&mut self, id: ScriptActorId) -> Result<()> {
        let selected_player = self
            .selected_player()
            .context("DrawSword selected player unavailable")?;
        let weapon = WeaponInputs {
            selected_player,
            item_system_ready: self
                .inputs
                .hud
                .context("DrawSword inventory owner unavailable")?
                .inventory_ready()?,
            shell_execution: self
                .inputs
                .shell_execution
                .context("DrawSword shell context unavailable")?,
        };
        let ticks = self
            .inputs
            .clock
            .nominal_ticks
            .context("DrawSword nominal ticks unavailable")?;
        let sounds = self
            .sounds
            .as_deref_mut()
            .context("DrawSword sound handler unavailable")?;
        self.registry
            .admit_actor_weapon_draw(id, weapon, ticks, sounds)
    }

    /// `SheathSword`'s action: when the receiver can sheathe it enters the sheathing state. The
    /// selected player also refreshes the HUD health timer and returns to camera slot zero.
    pub(super) fn sheath_sword(&mut self, function: Native, id: ScriptActorId) -> Result<()> {
        let selected = self.selected_player() == Some(id);
        let (holding, drawing, sheathing) = self.receiver_weapon_predicates(function)?;
        let actor = &mut self.registry.actors[self.index];
        let Some(control) = actor.control.as_mut() else {
            return Ok(());
        };
        let eligible = self.task_system
            && actor.animation.is_some()
            && super::super::combat::sheath_eligible(control, holding, drawing, sheathing);
        if !eligible {
            return Ok(());
        }
        super::super::combat::begin_sheathing(control);
        if selected {
            // Preservation refreshes the selected player's health display for 25
            // ticks when sheathing. This is a HUD timer, distinct from the
            // logical candle-show request used by weapon cleanup.
            self.inputs
                .hud
                .context("SheathSword selected-player HUD unavailable")?
                .request_health_feedback();
            if let Some(camera) = self.registry.camera.state.as_mut() {
                camera.select(0)?;
            }
        }
        Ok(())
    }

    /// Receiver state for locomotion tasks; fallible reads surface only when a task uses them.
    pub(super) fn locomotion_state(
        &self,
    ) -> Result<super::super::locomotion::BackwardState, String> {
        let actor = &self.registry.actors[self.index];
        let control = actor
            .control
            .as_ref()
            .ok_or("locomotion control state unavailable")?;
        let (holding_weapon, _, _) = self
            .receiver_weapon_predicates(Native::MoveBackward)
            .map_err(|error| format!("{error:#}"))?;
        Ok(super::super::locomotion::BackwardState {
            rope_attached: control.rope_attached,
            slide_flag: control.slide_flag,
            falling_state: control.falling_state,
            queued_motion: control.queued_motion,
            living_state: control.living_state,
            holding_weapon,
            combat_mode: control
                .combat
                .as_ref()
                .is_some_and(|combat| combat.flags.contains(CombatFlags::STANCE)),
            surface: actor.surface.unwrap_or_default(),
            torch_burning: control.torch_burning != 0,
            step_adjustment: actor.attributes[Attribute::StepType],
            step_attribute: actor.attributes[Attribute::BackwardSpeed],
            combat_step_attribute: actor.attributes[Attribute::FightBackwardSpeed],
            strafe_step_attribute: actor.attributes[Attribute::FightCircleSpeed],
            strafe_turn_attribute: actor.attributes[Attribute::FightCircleDeltaAngle],
            lateral_step_attribute: actor.attributes[Attribute::SideSpeed],
            forward_step_attribute: actor.attributes[Attribute::ForwardSpeed],
            forward_combat_step_attribute: actor.attributes[Attribute::FightForwardSpeed],
            lunge_step_attribute: actor.attributes[Attribute::FightLungeSpeed],
            walk_step_attribute: actor.attributes[Attribute::ForwardWalk],
            walk_combat_step_attribute: actor.attributes[Attribute::FightForwardWalk],
            walk_backward_step_attribute: actor.attributes[Attribute::BackwardWalk],
            walk_backward_combat_step_attribute: actor.attributes[Attribute::FightBackwardWalk],
            move_selected: control
                .combat
                .as_ref()
                .is_some_and(|combat| combat.action != CombatControlState::NO_ACTION),
            selected_player_mode_one: self.registry.selected_player_index() == Some(self.index)
                && actor.attributes[Attribute::PlayerType] == 1,
        })
    }

    pub(super) fn locomotion_probes(
        &mut self,
        operation: Option<super::super::tasks::LocomotionOperation>,
    ) -> Result<super::super::tasks::LocomotionAdmission> {
        use super::super::tasks::LocomotionOperation;
        let mut admission = super::super::tasks::LocomotionAdmission {
            blocked_ahead_30: self.inputs.sampled_locomotion.blocked_ahead_30,
            forward_step_clear: self.inputs.sampled_locomotion.forward_step_clear,
            lateral_step_clear: self.inputs.sampled_locomotion.lateral_step_clear,
            ..Default::default()
        };
        let Some(operation) = operation else {
            return Ok(admission);
        };
        let state = self.locomotion_state().map_err(anyhow::Error::msg)?;
        let walking =
            matches!(operation, LocomotionOperation::WalkForward) && !state.surface.is_deep_water();
        admission.walk_forward_mode = walking;
        let walking_backward = matches!(operation, LocomotionOperation::WalkBackward)
            && !state.surface.is_deep_water();
        admission.walk_backward_mode = walking_backward;
        admission.forward_admitted = Some(super::super::locomotion::forward_admitted(&state));
        // Backward and lateral classifications precede their live refusal queries.
        // Dry backward walking instead stores only after its support check succeeds.
        let classification = match operation {
            LocomotionOperation::Backward | LocomotionOperation::WalkBackward
                if !walking_backward
                    && super::super::locomotion::backward_admission(state, || false)
                        != super::super::locomotion::BackwardAdmission::Refused =>
            {
                Some(MotionDirection::WALK_BACKWARD)
            }
            LocomotionOperation::Strafe(strafe)
                if super::super::locomotion::strafe_admission(state, strafe)
                    != super::super::locomotion::StrafeAdmission::Refused =>
            {
                Some(strafe.motion_direction())
            }
            _ => None,
        };
        if let Some(classification) = classification {
            self.registry.actors[self.index]
                .control
                .as_mut()
                .context("locomotion classification control unavailable")?
                .motion_classification = classification;
        }
        // WalkForward has no caller-sampled substitute for its side-effecting query.
        if walking {
            admission.forward_step_clear = None;
        }
        let id = ScriptActorId {
            generation: self.generation,
            index: self.index,
        };
        // The selected player's scripted walking steps run their step checks through the player
        // support query; the controller's forward walk is its own walking stage.
        let player_backward = walking_backward && self.selected_player() == Some(id);
        let player_forward = walking && self.selected_player() == Some(id);
        if (walking && !player_forward) || (walking_backward && !player_backward) {
            anyhow::ensure!(
                self.selected_player() != Some(id)
                    && !matches!(
                        self.registry.actors[self.index].source,
                        ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
                    ),
                "world {} instance {}: selected-player walking step unavailable",
                self.world,
                self.index,
            );
        }
        if walking && admission.forward_admitted == Some(true) {
            let actor = &self.registry.actors[self.index];
            if actor
                .control
                .as_ref()
                .is_some_and(|control| control.ai_type == AiType::POINT_NAVIGATION)
                && actor.attributes[Attribute::Collide] & 1 == 0
            {
                admission.forward_step_clear = Some(true);
                return Ok(admission);
            }
        }
        // A routed call made by an actor without a collision query runs on a receiver that has
        // one: prepare the receiver's own query here.
        let routed_query;
        let geometry = if let Some(geometry) = self.inputs.locomotion_geometry {
            geometry
        } else if self.registry.actors[self.index].attributes[Attribute::Collide] != 0
            && self.registry.actors[self.index].ordinary_collision_role()
            && let Some(source) = self.inputs.player_collision
        {
            routed_query = self.registry.prepare_ordinary_collision_query(
                id,
                source.scene,
                source.animations,
                source.view,
                source.actors,
            )?;
            LocomotionGeometry {
                ground: ground::OrdinaryGroundQuery {
                    scene: source.scene,
                    animations: source.animations,
                    prepared: &routed_query,
                    distance: source.scene.settings.post_collide_height,
                    sidedness: false,
                },
                environment: transition::ObstacleEnvironment {
                    selected_player: self.selected_player(),
                    auto_grab: false,
                    item_system_ready: self
                        .inputs
                        .hud
                        .map(super::super::ScriptHud::inventory_ready)
                        .transpose()?
                        .unwrap_or(false),
                    shell_execution: self.inputs.shell_execution.unwrap_or(false),
                    ticks: self
                        .inputs
                        .clock
                        .nominal_ticks
                        .context("routed locomotion needs nominal ticks")?,
                },
            }
        } else {
            // Without collision attribute bits no collision query is prepared for the actor and
            // every destination test of the walk step passes.
            if matches!(
                operation,
                LocomotionOperation::WalkForward
                    | LocomotionOperation::Forward
                    | LocomotionOperation::Lunge
            ) && admission.forward_admitted == Some(true)
                && admission.forward_step_clear.is_none()
                && self.registry.actors[self.index].attributes[Attribute::Collide] == 0
            {
                admission.forward_step_clear = Some(true);
            }
            return Ok(admission);
        };
        let obstacle = || obstacle::OrdinaryObstacleQuery {
            scene: geometry.ground.scene,
            animations: geometry.ground.animations,
            prepared: geometry.ground.prepared,
            vertical_offset: 0,
            respond: false,
        };
        match operation {
            LocomotionOperation::WalkBackward => {
                if walking_backward && super::super::locomotion::walk_backward_admitted(&state) {
                    let mut missing_sound =
                        |_, _| anyhow::bail!("WalkBackward collision sound handler unavailable");
                    let sounds = self.sounds.as_deref_mut().unwrap_or(&mut missing_sound);
                    admission.backward_step_clear = Some(if player_backward {
                        self.player_step_clear_with_transition(
                            id,
                            geometry.ground,
                            crate::script::locomotion::StepDirection::Backward,
                        )?
                    } else {
                        self.registry.ordinary_step_clear(
                            id,
                            crate::script::locomotion::StepDirection::Backward,
                            geometry.ground,
                            geometry.environment,
                            sounds,
                        )?
                    });
                }
            }
            LocomotionOperation::Backward => {
                let mut needed = false;
                super::super::locomotion::backward_admission(state, || {
                    needed = true;
                    false
                });
                if needed {
                    admission.blocked_ahead_30 =
                        Some(self.registry.blocked_ahead(id, 30, obstacle())?);
                }
            }
            LocomotionOperation::Strafe(strafe) => {
                // Only the ordinary dry stance runs the lateral check; combat strafes skip it.
                let strafe_plan = super::super::locomotion::strafe_admission(state, strafe);
                if matches!(
                    strafe_plan,
                    super::super::locomotion::StrafeAdmission::Ledge { .. }
                ) {
                    // The hanging player's lateral check is the ledge scan one step to the side.
                    let fine_ticks = self
                        .inputs
                        .clock
                        .fine_ticks
                        .context("ledge sidestep needs the step's fine-tick increment")?;
                    let environment = self
                        .inputs
                        .locomotion_geometry
                        .map(|geometry| (geometry.ground, geometry.environment));
                    if let Some((ground, environment)) = environment {
                        let timing = ledge_states::LedgeTiming {
                            fine_ticks,
                            frame_scale: self.inputs.clock.frame_scale,
                        };
                        admission.lateral_step_clear = Some(self.registry.ledge_lateral_clear(
                            id,
                            strafe == super::super::locomotion::Strafe::Right,
                            ground,
                            environment,
                            timing,
                        )?);
                    }
                } else if matches!(
                    strafe_plan,
                    super::super::locomotion::StrafeAdmission::OutsideCombat { .. }
                        | super::super::locomotion::StrafeAdmission::DeepWater { .. }
                ) {
                    let direction = match strafe {
                        super::super::locomotion::Strafe::Left => {
                            crate::script::locomotion::StepDirection::Left
                        }
                        super::super::locomotion::Strafe::Right => {
                            crate::script::locomotion::StepDirection::Right
                        }
                    };
                    let selected = self.selected_player() == Some(id);
                    let mut missing_sound =
                        |_, _| anyhow::bail!("strafe collision sound handler unavailable");
                    let sounds = self.sounds.as_deref_mut().unwrap_or(&mut missing_sound);
                    // The selected player's step check is its support query, as for its walks.
                    admission.lateral_step_clear = Some(if selected {
                        self.player_step_clear_with_transition(id, geometry.ground, direction)?
                    } else {
                        self.registry.ordinary_step_clear(
                            id,
                            direction,
                            geometry.ground,
                            geometry.environment,
                            sounds,
                        )?
                    });
                    if matches!(
                        strafe_plan,
                        super::super::locomotion::StrafeAdmission::DeepWater { .. }
                    ) && admission.lateral_step_clear == Some(true)
                    {
                        admission.edge_probe_clear = Some(self.registry.edge_probe_clear(
                            id,
                            strafe.motion_direction(),
                            geometry.ground.scene,
                        )?);
                    }
                }
            }
            LocomotionOperation::Forward
            | LocomotionOperation::WalkForward
            | LocomotionOperation::Lunge => {
                if super::super::locomotion::forward_admitted(&state) {
                    let control = self.registry.actors[self.index]
                        .control
                        .as_ref()
                        .context("locomotion control unavailable")?;
                    if walking {
                        let mut missing_sound =
                            |_, _| anyhow::bail!("WalkForward collision sound handler unavailable");
                        let sounds = self.sounds.as_deref_mut().unwrap_or(&mut missing_sound);
                        admission.forward_step_clear = Some(if player_forward {
                            self.player_step_clear_with_transition(
                                id,
                                geometry.ground,
                                crate::script::locomotion::StepDirection::Forward,
                            )?
                        } else {
                            self.registry.walk_forward_step_clear(
                                id,
                                geometry.ground,
                                geometry.environment,
                                sounds,
                            )?
                        });
                    } else {
                        if operation != LocomotionOperation::Lunge
                            && super::super::locomotion::forward_plan(&state)
                                == super::super::locomotion::ForwardPlan::NeedsEdgeProbe
                        {
                            admission.edge_probe_clear = Some(self.registry.edge_probe_clear(
                                id,
                                super::super::locomotion::MotionDirection::FORWARD,
                                geometry.ground.scene,
                            )?);
                        }
                        if StepDirection::Forward.counter(control.move_counter) < 3 {
                            admission.forward_step_clear = self.registry.forward_step_clear(
                                id,
                                geometry.environment.selected_player,
                                self.inputs
                                    .clock
                                    .frame_scale
                                    .context("MoveForward requires frame_scale")?
                                    as i32,
                                Some(obstacle()),
                            )?;
                        }
                    }
                }
            }
        }
        Ok(admission)
    }

    /// `AddItem` over the session inventory: a closed inventory ignores the call, and an empty
    /// selection repair assigns the selected player's weapon attribute.
    pub(super) fn add_session_item(&mut self, item: u16, amount: i32) -> Result<()> {
        let hud = self
            .inputs
            .hud
            .context("AddItem inventory host unavailable")?;
        if !hud.inventory_ready()? {
            return Ok(());
        }
        let player = self.selected_player();
        let generation = self.generation;
        let actors = &mut self.registry.actors;
        hud.add_item(item, amount, &mut |weapon| {
            let player = player.context("AddItem fallback selected player unavailable")?;
            anyhow::ensure!(
                player.generation == generation && player.index < actors.len(),
                "AddItem fallback selected player identity is stale"
            );
            actors[player.index].attributes[Attribute::Weapon] = weapon;
            Ok(())
        })
    }

    pub(super) fn frame_wait_call(&self) -> super::super::tasks::FrameWaitCall {
        let sample = |index: usize| -> Result<(i32, i32, u8)> {
            self.registry.actors[index]
                .animation
                .as_ref()
                .with_context(|| {
                    format!("actor {index}: animation frame wait requires prepared playback")
                })?
                .playback
                .frame_wait_state()
        };
        let player = (|| -> Result<Option<(i32, i32, u8)>> {
            let Some(player) = self.selected_player() else {
                return Ok(None);
            };
            anyhow::ensure!(
                player.generation == self.generation && player.index < self.registry.actors.len(),
                "animation frame wait selected player identity is stale"
            );
            sample(player.index).map(Some)
        })();
        super::super::tasks::FrameWaitCall {
            receiver: sample(self.index).map_err(|error| format!("{error:#}")),
            player: player.map_err(|error| format!("{error:#}")),
        }
    }

    pub(super) fn player_dialogue_call(&self) -> super::super::tasks::PlayerDialogueCall<'input> {
        let distance_of = |index: usize| -> Result<i32, String> {
            (|| -> Result<i32> {
                let mut inputs = self
                    .inputs
                    .player
                    .player_query
                    .context("player query inputs unavailable")?;
                let spatial = self
                    .registry
                    .spatial
                    .as_ref()
                    .context("spatial state not prepared")?
                    .actor(index)?;
                inputs.linked_position = Some(spatial.linked_position);
                spatial.speaker_distance(inputs)
            })()
            .map_err(|error| format!("RTX speaker distance: {error:#}"))
        };
        let player = self.selected_player();
        super::super::tasks::PlayerDialogueCall {
            source: self.inputs.services.dialogue_source,
            player,
            reset: self.inputs.switches.sound_reset,
            speaker: ScriptActorId {
                generation: self.generation,
                index: self.index,
            },
            speaker_distance: distance_of(self.index),
            player_distance: player
                .ok_or_else(|| "RTXpAnim selected player unavailable".to_string())
                .and_then(|player| distance_of(player.index)),
            player_is_receiver: player.is_some_and(|player| player.index == self.index),
        }
    }

    pub(super) fn advance_animation(&mut self) -> Result<()> {
        let id = ScriptActorId {
            generation: self.generation,
            index: self.index,
        };
        let ticks = self
            .inputs
            .clock
            .nominal_ticks
            .context("animation requires nominal_ticks")?;
        // A mod's tempo scales the selected player's animation ticks, carrying the remainder.
        let ticks = if self.registry.selected_player_index() == Some(self.index) {
            let (tempo, carry) = &mut self.registry.player_state.tempo;
            let scaled = ticks as f32 * *tempo + *carry;
            let whole = scaled.floor();
            *carry = scaled - whole;
            whole as u32
        } else {
            ticks
        };
        let position = animation_sound_position(self.registry.spatial.as_ref(), self.index);
        let surface = self.registry.actors[self.index].surface;
        let events = effects::ActorEventContext::capture(self.registry, id);
        // A mask-8 transition is decided by the selected player's forward key (preservation's
        // engine/animation.md "Transition command").
        let selected_player = self.registry.selected_player_index() == Some(self.index);
        let forward_held = self
            .inputs
            .player
            .player_controller
            .map(|controller| controller.held.forward);
        // Only a taken mask-8 transition needs the weapon predicate, so its error is deferred.
        let armed = (selected_player && forward_held == Some(true))
            .then(|| self.actor_weapon_predicates(self.index, Native::IsHoldingWeapon))
            .map(|predicates| predicates.map(|(holding, _, _)| holding));
        let mut walk_step: Option<Native> = None;
        let camera = &mut self.registry.camera.state;
        let effects = &mut self.registry.effects;
        let actor = &mut self.registry.actors[self.index];
        let control = &mut actor.control;
        let animation = actor
            .animation
            .as_mut()
            .context("actor animation not prepared")?;
        let mut emit = |sound| {
            if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                events.dispatch(flags, camera.as_mut(), effects)?;
                return Ok(cyrus_world::animation::TransitionDecision::Continue);
            }
            if let cyrus_world::animation::AnimationSound::Transition {
                mask: mask @ (1 | 2),
                ..
            } = sound
            {
                if let Some(control) = control.as_mut()
                    && control.actions.pending & ActionWords::JUMPS != 0
                {
                    let clear = if mask == 1 { 2 } else { 1 };
                    control.actions.iter_mut().for_each(|word| *word &= !clear);
                    control.actions.accepted |= control.actions.pending;
                    return Ok(cyrus_world::animation::TransitionDecision::Take);
                }
                return Ok(cyrus_world::animation::TransitionDecision::Continue);
            }
            if selected_player
                && let cyrus_world::animation::AnimationSound::Transition { mask: 8, .. } = sound
            {
                return match (forward_held, &armed) {
                    (Some(true), Some(Err(error))) => {
                        anyhow::bail!("selected-player mask-8 transition: {error:#}")
                    }
                    (Some(true), holding) => {
                        // A held weapon runs the armed walk step (`anim_fight_run`), otherwise the
                        // ordinary forward step.
                        walk_step = Some(if matches!(holding, Some(Ok(true))) {
                            Native::WalkForward
                        } else {
                            Native::MoveForward
                        });
                        Ok(cyrus_world::animation::TransitionDecision::Yield)
                    }
                    (Some(false), _) => Ok(cyrus_world::animation::TransitionDecision::Continue),
                    (None, _) => anyhow::bail!("selected-player forward key state unavailable"),
                };
            }
            match &mut self.sounds {
                Some(sounds) => sounds(
                    id,
                    super::super::ScriptSound::Animation {
                        sound,
                        surface,
                        position,
                    },
                ),
                None => anyhow::bail!("world actor {}: animation sound handler absent", id.index),
            }
            .map(|_| cyrus_world::animation::TransitionDecision::Continue)
        };
        let frame = animation
            .playback
            .advance_with_decisions(ticks, &mut emit)?;
        animation.frame = frame.or(animation.frame);
        let frame = animation.playback.request_with_decisions(
            animation.playback.default_group(),
            0,
            ticks,
            &mut emit,
        )?;
        animation.frame = frame.or(animation.frame);
        if let Some(function) = walk_step {
            // The taken transition ORs the finished ramp into the movement counters and runs
            // one step; the step forces its group itself.
            // The original sets the animation's stop flag before the group request.
            if let Some(animation) = self.registry.actors[self.index].animation.as_mut() {
                animation.playback.mark_exit();
            }
            if let Some(control) = self.registry.actors[self.index].control.as_mut() {
                control.move_counter |= StepDirection::Forward.counter_mask();
            }
            let sounds = self
                .sounds
                .as_mut()
                .context("selected-player mask-8 transition: animation sound handler absent")?;
            self.registry.step_player(
                id,
                function,
                self.inputs,
                &mut **sounds,
                self.random.as_deref_mut(),
            )?;
        }
        Ok(())
    }

    /// Receiver weapon predicates as (holding, drawing, sheathing); all false while the
    /// inventory or the receiver's animation is not ready.
    /// `IsCombatCapable`, and `PlayerArmed` when `armed`, which also needs the drawn weapon
    /// not to be sheathing. The original's transition lock and world-active globals are
    /// **Inferred** clear and set respectively; cyrus has no transition state yet.
    pub(super) fn combat_capable(&self, index: usize, armed: bool) -> Result<bool> {
        let actor = &self.registry.actors[index];
        if actor.attributes[Attribute::HoldingWeapon] != 0 {
            return Ok(true);
        }
        let (Some(control), Some(animation)) = (actor.control.as_ref(), actor.animation.as_ref())
        else {
            return Ok(false);
        };
        if control.combat.is_none() {
            return Ok(false);
        }
        if !armed {
            return Ok(true);
        }
        let sheathing = control.living_state == LivingState::SHEATHING_SWORD
            || animation.playback.current_group() == Some(AnimationGroup::SHEATH_SWORD);
        Ok(control.weapon_drawn && !sheathing)
    }

    pub(super) fn receiver_weapon_predicates(
        &self,
        function: Native,
    ) -> Result<(bool, bool, bool)> {
        self.actor_weapon_predicates(self.index, function)
    }

    pub(super) fn actor_weapon_predicates(
        &self,
        index: usize,
        function: Native,
    ) -> Result<(bool, bool, bool)> {
        if function == Native::IsHoldingWeapon
            && self.registry.actors[index].attributes[Attribute::HoldingWeapon] != 0
        {
            return Ok((true, false, false));
        }
        self.weapon_predicates(index)
            .with_context(|| function.to_string())
    }

    /// `IsCarryingWeapon`: the carrying attribute answers before the ordinary gates; otherwise the
    /// receiver's selected item must be defined as a weapon, with its quantity untested.
    pub(super) fn receiver_carrying_weapon(&self) -> Result<bool> {
        let actor = &self.registry.actors[self.index];
        if actor.attributes[Attribute::HoldingWeapon] != 0 {
            return Ok(true);
        }
        let hud = self.inputs.hud.context("inventory owner unavailable")?;
        let shell = self
            .inputs
            .shell_execution
            .context("shell context unavailable")?;
        if !hud.inventory_ready()? || actor.animation.is_none() || shell {
            return Ok(false);
        }
        let selected = actor.attributes[Attribute::Weapon];
        Ok(selected != 0 && hud.defined_weapon(selected)?)
    }

    /// Holding, drawing and sheathing for an actor, without `IsHoldingWeapon`'s attribute test.
    pub(super) fn weapon_predicates(&self, index: usize) -> Result<(bool, bool, bool)> {
        let actor = &self.registry.actors[index];
        let ready = self
            .inputs
            .hud
            .context("inventory owner unavailable")?
            .inventory_ready()?;
        if !ready || actor.animation.is_none() {
            return Ok((false, false, false));
        }
        let shell = self
            .inputs
            .shell_execution
            .context("shell context unavailable")?;
        let control = actor
            .control
            .as_ref()
            .context("receiver control unavailable")?;
        Ok(super::super::activation::weapon_predicates(
            control.living_state,
            actor
                .animation
                .as_ref()
                .map(|animation| super::super::ActivationAnimation {
                    group: animation.playback.current_group(),
                }),
            control.combat.is_some(),
            control.weapon_drawn,
            actor.attributes[Attribute::HoldingWeapon],
            ready,
            shell,
        ))
    }

    pub(super) fn property(&self, target: &Target, reference: u16) -> Result<Property> {
        self.registry
            .references
            .get(usize::from(reference))
            .copied()
            .with_context(|| format!("property {target:?}.{reference}: installed reference absent"))
    }

    pub(super) fn property_receiver(&self, target: &Target) -> Result<usize> {
        if !matches!(target, Target::Player) {
            return self.target_index(target);
        }
        let player = self
            .selected_player()
            .context("Player property selected player unavailable")?;
        anyhow::ensure!(
            player.generation == self.generation && player.index < self.registry.actors.len(),
            "Player property selected player identity is stale"
        );
        Ok(player.index)
    }

    pub(super) fn target_reference(&self, target: &Target) -> Result<ScriptActorId> {
        let index = match target {
            Target::Me => Some(self.index),
            Target::Named(name) => self.registry.names.values().copied().find(|&index| {
                self.registry.actors[index]
                    .namespace
                    .as_ref()
                    .is_some_and(|namespace| namespace.eq_ignore_ascii_case(name))
            }),
            Target::Player => self.registry.selected_player_index(),
            Target::Camera => self
                .registry
                .actors
                .iter()
                .position(|actor| matches!(actor.source, ScriptActorSource::Camera)),
            Target::Actor(reference) => {
                anyhow::ensure!(
                    reference.generation == self.generation
                        && reference.index < self.registry.actors.len(),
                    "object target {target:?}: stale or absent actor reference"
                );
                Some(reference.index)
            }
        };
        let index = index.with_context(|| format!("object target {target:?}: receiver absent"))?;
        self.registry.id(index)
    }

    pub(super) fn target_index(&self, target: &Target) -> Result<usize> {
        self.registry
            .resolve(self.target_reference(target)?)
            .with_context(|| format!("object target {target:?}"))
    }
}

impl GameHost<'_, '_, '_, '_> {
    /// The nonplayer health services `ZapObject`, `ZapObjectNoKill`, `SetHealth` and `AdjustHealth`
    /// share, after their receiver gates: the health byte takes the wrapped sum clamped to 0..255
    /// and, for the death-owning variant, a result at or below zero ends the receiver with the
    /// recovered death dispatch.
    pub(super) fn adjust_nonplayer_health(
        &mut self,
        function: Native,
        amount: i32,
        kills: bool,
    ) -> Result<()> {
        let attributes = &mut self.registry.actors[self.index].attributes;
        let before = attributes[Attribute::Health];
        let sum = i32::from(before).wrapping_add(amount);
        attributes[Attribute::Health] = sum.clamp(0, 255) as u8;
        self.registry.observe_health_loss(self.index, before);
        if kills && sum <= 0 {
            let holding = self.receiver_weapon_predicates(Native::IsHoldingWeapon)?.0;
            let ticks = self
                .inputs
                .clock
                .nominal_ticks
                .with_context(|| format!("{function}: death nominal ticks unavailable"))?;
            let id = self.registry.id(self.index)?;
            let sounds = &mut self.sounds;
            self.registry
                .dispatch_zap_object_death(id, holding, ticks, &mut |actor, sound| {
                    sounds
                        .as_deref_mut()
                        .context("health death sound executor unavailable")?(
                        actor, sound
                    )
                })?;
        }
        Ok(())
    }

    /// `ZapObject`, `ZapObjectNoKill`, `ZapPlayer` and `ZapPlayerNoKill`: health adjustments over
    /// the selected-player services `AdjustHealth` also uses. The player natives take the selected
    /// player whatever their receiver; the object natives gate on the receiver first and use the
    /// player services only for a selected receiver, adjusting any other receiver's health byte
    /// directly. The original's pointer-valued results are not reproduced, so none is returned.
    pub(super) fn zap(&mut self, function: Native, arguments: &[Argument]) -> Result<CallResult> {
        let [amount] = arguments else {
            anyhow::bail!("{function} requires one argument");
        };
        let amount = amount.integer()?;
        let player = self.selected_player();
        let kills = matches!(function, Native::ZapObject | Native::ZapPlayer);
        let objects = matches!(function, Native::ZapObject | Native::ZapObjectNoKill);
        let receiver_is_player = player.is_some_and(|player| player.index == self.index);
        if objects {
            let attributes = &self.registry.actors[self.index].attributes;
            if attributes[Attribute::Invulnerable] != 0 {
                return Ok(CallResult::CompleteWithoutValue);
            }
            if attributes[Attribute::Npc] != 0
                && !self.receiver_weapon_predicates(Native::IsHoldingWeapon)?.0
                && self.registry.actors[self.index]
                    .control
                    .as_ref()
                    .and_then(|control| control.combat.as_ref())
                    .is_none_or(|combat| !combat.flags.contains(CombatFlags::STANCE))
            {
                return Ok(CallResult::CompleteWithoutValue);
            }
            if !receiver_is_player {
                self.adjust_nonplayer_health(function, amount, kills)?;
                return Ok(CallResult::CompleteWithoutValue);
            }
        }
        let player = player.with_context(|| format!("{function}: selected player unavailable"))?;
        let id = self.registry.id(player.index)?;
        // The player service takes the native's receiver as the damage source; ZapObject's
        // selected-receiver branch passes none.
        let source = if function == Native::ZapPlayer {
            let receiver = self.registry.id(self.index)?;
            Some(super::super::activation::NativeSource::Actor {
                generation: receiver.generation,
                index: receiver.index,
            })
        } else {
            None
        };
        let sounds = &mut self.sounds;
        let mut play = |actor, sound| {
            sounds
                .as_deref_mut()
                .context("selected health sound executor unavailable")?(actor, sound)
        };
        if kills {
            self.registry.apply_selected_death_health(
                id,
                amount,
                source,
                self.inputs,
                self.random.as_deref_mut(),
                &mut play,
            )?;
        } else {
            self.registry.apply_selected_additive_health(
                id,
                amount,
                self.inputs,
                self.random.as_deref_mut(),
                &mut play,
            )?;
        }
        Ok(CallResult::CompleteWithoutValue)
    }
}

impl Host for GameHost<'_, '_, '_, '_> {
    fn task_slot_property(
        &mut self,
        target: &Target,
        reference: u16,
    ) -> Result<Option<cyrus_soup::TaskSlotProperty>> {
        self.actor_task_slot_property(target, reference)
    }

    fn take_actor_result(&mut self) -> Option<ScriptActorId> {
        self.registry.globals.actor_result.take()
    }

    fn establish_native_source(
        &mut self,
        _: cyrus_soup::CodeOrigin,
        program: std::sync::Arc<cyrus_soup::program::Program>,
    ) {
        self.registry.globals.native_source = if self.registry.actors[self.index]
            .placement()
            .is_some_and(|placement| placement.object_type.has_separate_record())
        {
            super::super::activation::NativeSource::Separate
        } else {
            super::super::activation::NativeSource::Actor {
                generation: self.generation,
                index: self.index,
            }
        };
        self.native_source_program = Some(program);
    }

    fn native_string_parameter(&mut self, index: u32, _: &[String]) -> Result<String> {
        if matches!(
            self.registry.globals.native_source,
            super::super::activation::NativeSource::Separate
        ) {
            return self
                .separate_native_source("native string parameter")?
                .strings
                .get(index as usize)
                .cloned()
                .with_context(|| {
                    format!(
                        "world {} actor {}: retained separate source string {index} absent",
                        self.world, self.index
                    )
                });
        }
        self.native_source_program
            .as_ref()
            .with_context(|| {
                format!(
                    "world {} actor {}: retained native source unavailable",
                    self.world, self.index
                )
            })?
            .strings
            .get(index as usize)
            .cloned()
            .with_context(|| {
                format!(
                    "world {} actor {}: retained source string {index} absent",
                    self.world, self.index
                )
            })
    }

    fn read_value(&mut self, target: &Target, reference: u16) -> Result<cyrus_soup::ScriptValue> {
        self.read_script_value(target, reference)
    }

    fn read_property(&mut self, target: &Target, reference: u16) -> Result<i32> {
        self.read_actor_property(target, reference)
    }

    fn write_property(&mut self, target: &Target, reference: u16, value: i32) -> Result<()> {
        self.write_actor_property(target, reference, value)
    }

    fn prepare_native_command(&mut self, site: cyrus_soup::NativeCallSite) {
        self.registry.globals.native_command.prepare(site);
    }
    fn load_native_command(&mut self, slot: usize, elapsed: Option<i32>) {
        self.registry.actors[self.index].native_commands[slot]
            .load(&mut self.registry.globals.native_command);
        if let Some(elapsed) = elapsed {
            self.registry.globals.native_command.point_value = elapsed as u32;
        }
        self.registry.globals.native_command_return = 0;
    }
    fn save_native_command(&mut self, slot: usize, script_return: &mut u8) {
        self.registry.actors[self.index].native_commands[slot] =
            self.registry.globals.native_command.task_state();
        *script_return = self.registry.globals.native_command_return;
    }
    fn call(
        &mut self,
        target: &Target,
        kind: CallKind,
        function: Native,
        arguments: &[Argument],
        invocation: cyrus_soup::Invocation,
        flags: &mut [i32],
    ) -> Result<CallResult> {
        anyhow::ensure!(
            target == &Target::Me,
            "inspection target {target:?} unsupported"
        );
        if self.registry.observed.native_watch.contains(&function)
            && self.registry.observed.native_calls.len() < NATIVE_LOG_LIMIT
        {
            let call = NativeCall {
                function,
                actor: self.registry.actors[self.index].name().to_owned(),
                integers: arguments
                    .iter()
                    .filter_map(|argument| match argument {
                        Argument::Integer(value) => Some(*value),
                        _ => None,
                    })
                    .collect(),
            };
            self.registry.observed.native_calls.push(call);
        }
        // The installed changed-actor list capacity travels with the scene the host supplies.
        if let Some(source) = self.inputs.player_collision {
            self.registry.map_updates.learn_capacity(
                source
                    .scene
                    .settings
                    .max_remap_objects
                    .and_then(|capacity| usize::try_from(capacity).ok()),
            );
        }
        let id = ScriptActorId {
            generation: self.generation,
            index: self.index,
        };
        // The original's function table keeps only each handler, not the declared kind, so a task
        // or multitask call of a function native runs the handler once and a zero return completes
        // the task at once. Only natives whose handler is shown to return zero take this form.
        if let Some(result) =
            self.call_action(target, kind, function, arguments, invocation, flags)?
        {
            return Ok(result);
        }
        if kind != CallKind::Function
            && [
                Native::DeleteBroadcast,
                Native::FlatAnimate,
                Native::FlatSound,
                Native::ResetRotation,
                Native::Jump,
                Native::FxLightSize,
            ]
            .contains(&function)
        {
            return Ok(
                match self.call(
                    target,
                    CallKind::Function,
                    function,
                    arguments,
                    invocation,
                    flags,
                )? {
                    CallResult::Complete(0) => CallResult::CompleteTask,
                    other => other,
                },
            );
        }
        if let Some(result) = self.call_delete_broadcast(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_jump(kind, function, arguments, id)? {
            return Ok(result);
        }
        self.prepare_lineup_call(function);
        if let Some(result) = self.call_effects(kind, function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.call_menu(kind, function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_reset_sync(kind, function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_begin_combat(kind, function, arguments, id)? {
            return Ok(result);
        }
        if let Some(result) = self.call_inventory(kind, function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_shoot(kind, function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_input(kind, function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_shell(kind, function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_activation(kind, function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.native_task_call(
            (function, super::super::tasks::NativeTaskMode::Script(kind)),
            arguments,
            invocation,
        )? {
            return Ok(result);
        }
        anyhow::ensure!(
            kind == CallKind::Function,
            "native {:?} {function} unsupported by inspection host",
            kind
        );
        if let Some(result) = self.call_clear_tasks(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_spatial_transform(function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.call_camera(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_reload_rotation(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_lifecycle(function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.call_model_visibility(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_weapon_state(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_change_health(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_player_motion(function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.call_dialogue(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_map_status(function)? {
            return Ok(result);
        }
        if let Some(result) = self.call_messages(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_animal(function)? {
            return Ok(result);
        }
        if let Some(result) = self.call_world_control(kind, function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_node_map_control(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_animation_control(kind, function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_world_request(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_family_membership(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_coordination(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_ai_control(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_health_query(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_combat_query(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_script_control(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_health_parameters(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_animation_playback(kind, function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.call_distance_from_start(function, arguments, id)? {
            return Ok(result);
        }
        if let Some(result) = self.call_shell_context(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_spatial_region(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_combat_control(function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.call_dead_query(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_random(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_sound(function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.call_wander(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_node_marker(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_attachment_and_turn(kind, function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_player_placement(kind, function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_node_position(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_reload_position(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_node_location(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_player_contact(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_surface(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_lifecycle_query(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_diagnostics(function, arguments)? {
            return Ok(result);
        }

        if let Some(result) = self.call_player_sight(function, arguments)? {
            return Ok(result);
        }
        if let Some(result) = self.call_spatial_distance(function, arguments, id)? {
            return Ok(result);
        }

        if let Some(result) = self.call_flags(function, arguments, flags)? {
            return Ok(result);
        }
        if let Some(result) = self.call_attributes(function, arguments)? {
            return Ok(result);
        }

        anyhow::bail!(
            "native {:?} {function} unsupported by inspection host",
            kind
        )
    }
    fn poll(
        &mut self,
        token: u64,
        arguments: &[Argument],
        invocation: cyrus_soup::Invocation,
        _: &mut [i32],
    ) -> Result<bool> {
        let alignment_flag = if self.registry.actors[self.index]
            .tasks
            .is_wait_lineup_task(token)
        {
            Some(self.argument_alignment_flag(arguments)?)
        } else {
            None
        };
        if self.registry.actors[self.index].tasks.is_lineup_task(token) {
            return self.lineup_poll(token, arguments, invocation);
        }
        if self.registry.actors[self.index].tasks.is_bounce_task(token) {
            return self.bounce_poll(token, arguments, invocation);
        }
        if self.registry.actors[self.index].tasks.is_point_task(token) {
            return self.point_poll(token, arguments, invocation);
        }
        let tasks = &self.registry.actors[self.index].tasks;
        self.with_task_services(
            alignment_flag,
            tasks.locomotion_operation(token),
            tasks.is_player_face_task(token),
            tasks.is_camera_task(token),
            |tasks, animation, spatial, services| {
                tasks.poll(token, arguments, invocation, animation, spatial, services)
            },
        )
    }
    fn cancel(&mut self, token: u64) -> Result<()> {
        self.registry.actors[self.index].tasks.cancel(token)
    }
    fn route(
        &mut self,
        target: &Target,
        call: &Call,
        strings: &[String],
        site: cyrus_soup::NativeCallSite,
        flags: &mut [i32],
    ) -> Result<Route> {
        let index = self.target_index(target)?;
        if let Some(error) = self.registry.actors[index].failure() {
            anyhow::bail!("{error}");
        }
        anyhow::ensure!(
            self.registry.actors[index].animation.is_none()
                || self.inputs.clock.nominal_ticks.is_some(),
            "receiver instance {index}: animation requires nominal_ticks"
        );
        if index == self.index {
            return Ok(Route::Here);
        }
        let actor = &mut self.registry.actors[index];
        let mut runtime = actor.runtime.take().with_context(|| {
            format!(
                "receiver instance {index} {}: {}",
                actor.name(),
                actor
                    .unavailable
                    .as_deref()
                    .unwrap_or("script runtime already active")
            )
        })?;
        let caller = std::mem::replace(&mut self.index, index);
        let outer_caller = self.registry.transient.routed_caller.replace(caller);
        let result = runtime.receive(call, strings, site, self, flags);
        self.registry.transient.routed_caller = outer_caller;
        self.index = caller;
        self.registry.actors[index].runtime = Some(runtime);
        self.registry.refresh_retained_source_locals(index);
        result.map(Route::Complete)
    }
    fn task_call(&mut self, origin: CodeOrigin, instruction: u32) -> Result<Call> {
        self.registry
            .task_calls
            .get(&(origin, instruction))
            .cloned()
            .with_context(|| format!("task source {} instruction {instruction} absent", origin.0))
    }
    fn end(&mut self, _: Thread) -> Result<()> {
        self.registry.activation.release_owner(ScriptActorId {
            generation: self.registry.generation,
            index: self.index,
        });
        let attributes = &self.registry.actors[self.index].attributes;
        self.registry
            .globals
            .group_sync
            .reset_user(self.index, attributes[Attribute::User]);
        // End clears the actor's pending group synchronization state.
        if attributes[Attribute::Group] != 0 {
            self.registry.globals.group_sync.reset_current(
                self.index,
                self.registry.actors[self.index].attributes[Attribute::Group],
            );
        }
        Ok(())
    }
}
