//! Shared native task services and completion effects for calls and polls.
use super::*;
use crate::script::tasks;

impl GameHost<'_, '_, '_, '_> {
    pub(super) fn native_task_call(
        &mut self,
        (function, mode): (Native, tasks::NativeTaskMode),
        arguments: &[Argument],
        invocation: cyrus_soup::Invocation,
    ) -> Result<Option<CallResult>> {
        let kind = mode.kind();
        let alignment_flag = (function == Native::WaitLineUp)
            .then(|| self.argument_alignment_flag(arguments))
            .transpose()?;
        if matches!(mode, tasks::NativeTaskMode::Script(_))
            && tasks::NativeTasks::is_lineup_function(function)
        {
            return self.lineup_call(function, kind, arguments, invocation);
        }
        if matches!(mode, tasks::NativeTaskMode::Script(_))
            && tasks::NativeTasks::is_bounce_function(function)
        {
            return self.bounce_call(function, kind, arguments, invocation);
        }
        if matches!(mode, tasks::NativeTaskMode::Script(_))
            && tasks::NativeTasks::is_point_function(function)
        {
            return self.point_call(function, kind, arguments, invocation);
        }
        let operation = match mode {
            tasks::NativeTaskMode::SynchronousMovement(operation) => Some(operation),
            tasks::NativeTaskMode::Script(_)
                if kind != CallKind::Function
                    && arguments.len() == 1
                    && arguments[0].integer().is_ok() =>
            {
                tasks::LocomotionOperation::named(function)
            }
            tasks::NativeTaskMode::Script(_) => None,
        };
        self.with_task_services(
            alignment_flag,
            operation,
            function == Native::PlayerFaceObj,
            tasks::NativeTasks::camera_function(function),
            |tasks, animation, spatial, services| match mode {
                tasks::NativeTaskMode::Script(kind) => tasks.call(
                    (function, kind),
                    arguments,
                    invocation,
                    animation,
                    spatial,
                    services,
                ),
                tasks::NativeTaskMode::SynchronousMovement(operation) => tasks
                    .call_synchronous_movement(
                        operation, arguments, invocation, animation, spatial, services,
                    ),
            },
        )
    }
    pub(super) fn with_task_services<T>(
        &mut self,
        alignment_flag: Option<bool>,
        operation: Option<tasks::LocomotionOperation>,
        player_face_requested: bool,
        camera_requested: bool,
        dispatch: impl FnOnce(
            &mut tasks::NativeTasks,
            &mut Option<tasks::AnimationCall<'_, '_>>,
            &mut Option<tasks::SpatialCall<'_>>,
            tasks::NativeServices<'_>,
        ) -> Result<T>,
    ) -> Result<T> {
        let id = ScriptActorId {
            generation: self.generation,
            index: self.index,
        };
        let ambient = self.ambient_call();
        let player_dialogue = self.player_dialogue_call();
        let frame_wait = self.frame_wait_call();
        let locomotion_admission = self.locomotion_probes(operation)?;
        let locomotion_state = self.locomotion_state();
        let player_face = player_face_requested.then(|| self.player_face_state());
        let mut player_face_outcome = tasks::PlayerFaceOutcome::default();
        let camera_update_handle = self.inputs.services.camera_update;
        let camera_inputs = camera_requested.then(|| {
            (
                self.camera_slot_request(),
                self.camera_bound_pose(),
                self.camera_targets(),
            )
        });
        let position = animation_sound_position(self.registry.spatial.as_ref(), self.index);
        let surface = self.registry.actors[self.index].surface;
        // RTXpAnim animates the selected player, who emits animation sounds under their own identity.
        let player_slot = self.selected_player().filter(|player| {
            player.generation == self.generation
                && player.index != self.index
                && player.index < self.registry.actors.len()
        });
        let player_sound = player_slot.map(|player| {
            (
                player,
                animation_sound_position(self.registry.spatial.as_ref(), player.index),
                self.registry.actors[player.index].surface,
            )
        });
        let animation_waits = self.registry.animation_waits();
        let actor_events = effects::ActorEventContext::capture(self.registry, id);
        let player_events =
            player_slot.map(|player| effects::ActorEventContext::capture(self.registry, player));
        // Camera tasks own the camera instead of animation playback; animation tasks
        // share these local dispatch borrows between receiver and selected-player cursors.
        let (event_camera, task_camera) = if camera_inputs.is_some() {
            (None, self.registry.camera.state.as_mut())
        } else {
            (self.registry.camera.state.as_mut(), None)
        };
        let event_services = std::cell::RefCell::new((event_camera, &mut self.registry.effects));
        let sound_handler = std::cell::RefCell::new(&mut self.sounds);
        let mut emit = |sound| {
            if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                let (camera, effects) = &mut *event_services.borrow_mut();
                return actor_events.dispatch(flags, camera.as_deref_mut(), effects);
            }
            match &mut **sound_handler.borrow_mut() {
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
        };
        let mut emit_player = |sound| {
            if let cyrus_world::animation::AnimationSound::Event { flags } = sound {
                let context = player_events
                    .as_ref()
                    .context("selected player actor event unavailable")?;
                let (camera, effects) = &mut *event_services.borrow_mut();
                return context.dispatch(flags, camera.as_deref_mut(), effects);
            }
            match (&mut **sound_handler.borrow_mut(), player_sound) {
                (Some(sounds), Some((player, position, surface))) => sounds(
                    player,
                    super::super::ScriptSound::Animation {
                        sound,
                        surface,
                        position,
                    },
                ),
                _ => anyhow::bail!("selected player animation sound handler absent"),
            }
        };
        let user_channel = self.registry.actors[self.index].attributes[Attribute::User];
        let user_has_active = self
            .registry
            .globals
            .group_sync
            .user_has_active(&self.registry.actors, user_channel);
        let (actor, player_actor) = match player_slot.and_then(|player| {
            self.registry
                .actors
                .get_disjoint_mut([self.index, player.index])
                .ok()
        }) {
            Some([actor, player]) => (actor, Some(player)),
            None => (&mut self.registry.actors[self.index], None),
        };
        let light_position = actor
            .placement()
            .map(|placement| placement.map_position.map(|value| value as i32))
            .unwrap_or_default();
        let mut animation = actor
            .animation
            .as_mut()
            .zip(self.inputs.clock.nominal_ticks)
            .map(|(animation, ticks)| tasks::AnimationCall {
                animation: &mut animation.playback,
                ticks,
                frame: &mut animation.frame,
                sounds: Some(&mut emit),
            });
        let player_animation = player_actor
            .and_then(|player| player.animation.as_mut())
            .zip(self.inputs.clock.nominal_ticks)
            .map(|(animation, ticks)| tasks::AnimationCall {
                animation: &mut animation.playback,
                ticks,
                frame: &mut animation.frame,
                sounds: Some(&mut emit_player),
            });
        let player_position = self
            .inputs
            .player
            .player_query
            .as_ref()
            .and_then(|query| query.player.as_ref())
            .map(|player| player.position);
        let mut spatial_call = self
            .registry
            .spatial
            .as_mut()
            .and_then(|spatial| spatial.actor_mut(self.index).ok())
            .zip(
                self.inputs
                    .clock
                    .frame_scale
                    .zip(self.inputs.clock.nominal_ticks),
            )
            .map(
                |(spatial, (frame_scale, nominal_ticks))| tasks::SpatialCall {
                    matrix: spatial.local.matrix,
                    locations: &spatial.locations,
                    markers: self.registry.markers.as_ref(),
                    effective_position: spatial.effective.map(|pose| pose.position),
                    player_position,
                    slave: actor.attributes[Attribute::Slave] != 0,
                    actor_index: self.index,
                    map_updates: &mut self.registry.map_updates,
                    position: &mut spatial.local.position,
                    angles: &mut spatial.local.angles,
                    frame_scale,
                    turn: self.registry.globals.turn.delta(frame_scale),
                    nominal_ticks,
                    tick: self.inputs.clock.combat_clock_sample,
                },
            );
        let menu_input = menu_input(&self.inputs, self.registry.globals.dialogue.as_ref());
        let mut gxa_words = {
            let command = &self.registry.globals.native_command;
            (command.continuation, command.continuation_direction as i32)
        };
        let gxa_before = gxa_words;
        let mut light_effect = |function, arguments: &[Argument]| {
            light::LightState::effect(
                &mut actor.light,
                light_position,
                function,
                arguments,
                &mut self.registry.globals.native_command,
                self.inputs.clock.nominal_ticks,
                self.random.as_deref_mut(),
            )
        };
        let services = tasks::NativeServices {
            light_effect: Some(&mut light_effect),
            animation_requests_enabled: self.animation_system
                && !actor
                    .control
                    .as_ref()
                    .is_some_and(|control| control.object_update_excluded),
            ambient: Some(&ambient),
            dialogue: self.registry.globals.dialogue.as_mut(),
            activation: Some(&mut self.registry.activation),
            menu: Some(tasks::MenuCall {
                state: &mut self.registry.globals.menu,
                active: &mut self.registry.globals.menu_state,
                input: menu_input,
            }),
            player_dialogue: Some(player_dialogue),
            player_animation,
            group_sync: Some(tasks::GroupSyncCall {
                state: &mut self.registry.globals.group_sync,
                actor_index: self.index,
                channel: actor.attributes[Attribute::Group],
                user_channel,
                user_has_active,
            }),
            frame_wait: Some(frame_wait),
            locomotion: Some(tasks::LocomotionCall {
                state: locomotion_state,
                admission: locomotion_admission,
                animation_system: animation_waits,
                motion: actor.control.as_mut().map(|control| tasks::MotionCall {
                    classification: &mut control.motion_classification,
                    direction: &mut control.motion_direction,
                    counters: &mut control.move_counter,
                }),
                called: &mut self.registry.globals.locomotion_called,
            }),
            camera: camera_inputs.and_then(
                |(requested_slot, bound_pose, (receiver, selected_player))| {
                    task_camera.map(|state| tasks::CameraCall {
                        state,
                        requested_slot,
                        bound_pose,
                        receiver,
                        selected_player,
                        update: camera_update_handle,
                    })
                },
            ),
            player_face: player_face.map(|state| tasks::PlayerFaceCall {
                state,
                outcome: &mut player_face_outcome,
            }),
            lineup: None,
            bounce: None,
            point: None,
            gxa_overlay: Some(&mut self.registry.gxa_overlay),
            alignment_flag,
            gxa_animation: self
                .inputs
                .clock
                .nominal_ticks
                .map(|ticks| tasks::GxaAnimation {
                    resource: &mut gxa_words.0,
                    progress: &mut gxa_words.1,
                    ticks,
                }),
        };
        let result = dispatch(
            &mut actor.tasks,
            &mut animation,
            &mut spatial_call,
            services,
        );
        if gxa_words != gxa_before {
            let command = &mut self.registry.globals.native_command;
            command.continuation = gxa_words.0;
            command.continuation_direction = gxa_words.1 as u32;
        }
        self.finish_camera_update(result.is_ok())?;
        if result.is_ok() && player_face_requested {
            self.apply_player_face(player_face_outcome)?;
        }
        result
    }
}
