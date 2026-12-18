//! Scoped script feedback and queued native/browser cue consumption share Channels.
use super::*;
use bevy::ecs::system::SystemParam;
use std::{cell::RefCell, task::Poll};

/// Which script owners can emit and retain sounds in this drain.
#[derive(Clone, Copy)]
enum ScriptOwnership {
    Unscoped,
    NoWorld,
    World(u64),
}

impl From<Option<u64>> for ScriptOwnership {
    fn from(generation: Option<u64>) -> Self {
        generation.map_or(Self::NoWorld, Self::World)
    }
}

impl ScriptOwnership {
    fn generation(self) -> Option<u64> {
        match self {
            Self::Unscoped | Self::NoWorld => None,
            Self::World(generation) => Some(generation),
        }
    }

    fn accepts(self, owner: Owner) -> bool {
        match (self, owner) {
            (_, Owner::Entity(_)) | (Self::Unscoped, _) => true,
            (Self::NoWorld, Owner::Script { .. }) => false,
            (Self::World(current), Owner::Script { generation, .. }) => current == generation,
        }
    }
}

/// Plays [`SoundCue`]s from game code through the same channels as control requests.
#[derive(SystemParam)]
struct SoundFrame<'w, 's> {
    commands: Commands<'w, 's>,
    effects: Res<'w, SoundEffects>,
    settings: Option<Res<'w, SoundSettings>>,
    listener: Option<Res<'w, crate::AudioListener>>,
    script_listener: ResMut<'w, crate::ScriptListener>,
    surfaces: Option<Res<'w, SurfaceSounds>>,
    actors: Query<
        'w,
        's,
        (
            &'static GlobalTransform,
            Has<cyrus_script::player::Player>,
            Has<cyrus_world::sound::PlayerAnimationSource>,
        ),
    >,
    bindings: Query<'w, 's, (Entity, &'static cyrus_script::script::ScriptBinding)>,
    alive: Query<'w, 's, (), With<PlayingSound>>,
    sources: Option<Res<'w, Assets<AudioSource>>>,
    panned: Option<ResMut<'w, Assets<Panned>>>,
    channels: ResMut<'w, Channels>,
    #[cfg(any(target_arch = "wasm32", test))]
    bank_loading: Option<Res<'w, crate::sound_bank::SoundBankHandle>>,
}

impl SoundFrame<'_, '_> {
    fn prepare(&mut self, ownership: ScriptOwnership) {
        self.channels.reclaim(&self.alive);
        let current_owner = |owner| ownership.accepts(owner);
        let expired = self.channels.samples.stop_expired(current_owner);
        self.channels.retire(&mut self.commands, expired);
        #[cfg(any(target_arch = "wasm32", test))]
        self.channels
            .pending
            .retain(|cue| cue.owner().is_none_or(current_owner));
        // A despawned actor's remembered sound is forgotten, not stopped.
        self.channels
            .animation
            .retain(|actor, _| self.actors.contains(*actor));
        self.channels
            .animation_checkpoint
            .retain(|actor, _| self.actors.contains(*actor));
        #[cfg(any(target_arch = "wasm32", test))]
        if self.bank_loading.is_none() {
            for cue in std::mem::take(&mut self.channels.pending) {
                match cue {
                    PendingCue::Animation(owner, cue) => {
                        let current = self.bindings.get(cue.actor).ok().map_or(
                            Owner::Entity(cue.actor),
                            |(_, binding)| Owner::Script {
                                generation: binding.actor.generation,
                                index: binding.actor.index,
                            },
                        );
                        if current != owner || !self.actors.contains(cue.actor) {
                            continue;
                        }
                        self.emit(
                            &SoundCue::Animation {
                                actor: cue.actor,
                                sound: AnimationSound::Play {
                                    effect: cue.effect,
                                    rate_offset_hz: cue.rate_offset_hz,
                                },
                                surface: cue.surface,
                                position: cue.position,
                            },
                            ownership,
                        );
                        if !cue.remember {
                            self.channels.animation.remove(&cue.actor);
                        }
                    }
                    cue => {
                        let mut mixer = Mixer {
                            master: self.settings.as_ref().map_or(256, |s| s.master_volume),
                            sources: self.sources.as_deref(),
                            panned: self.panned.as_deref_mut(),
                        };
                        match cue {
                            PendingCue::Flat(owner, flat) => self.channels.start_flat(
                                &mut self.commands,
                                &mut mixer,
                                &self.effects,
                                flat,
                                owner,
                            ),
                            PendingCue::Positional(owner, cue) => {
                                if let (Some(settings), Some(listener)) =
                                    (self.settings.as_deref(), self.listener.as_deref())
                                {
                                    self.channels.start_positional(
                                        &mut self.commands,
                                        &mut mixer,
                                        &self.effects,
                                        cue,
                                        owner,
                                        (settings, listener, self.script_listener.0),
                                    );
                                } else {
                                    warn_once!(
                                        "queued script Sound effect {}: listener/settings unavailable",
                                        cue.effect
                                    );
                                }
                            }
                            PendingCue::Animation(_, _) => unreachable!(),
                        }
                    }
                }
            }
        }
    }

    fn emit(&mut self, cue: &SoundCue, ownership: ScriptOwnership) {
        let Self {
            commands,
            effects,
            settings,
            listener,
            script_listener,
            surfaces,
            actors,
            bindings,
            sources,
            panned,
            channels,
            #[cfg(any(target_arch = "wasm32", test))]
            bank_loading,
            ..
        } = self;
        let mut mixer = Mixer {
            master: settings.as_ref().map_or(256, |s| s.master_volume),
            sources: sources.as_deref(),
            panned: panned.as_deref_mut(),
        };
        let current_owner = |owner| ownership.accepts(owner);
        for cue in std::iter::once(cue) {
            match cue {
                SoundCue::Script {
                    generation,
                    index,
                    sound,
                } => {
                    let owner = Owner::Script {
                        generation: *generation,
                        index: *index,
                    };
                    if !current_owner(owner) {
                        continue;
                    }
                    match sound {
                        ScriptSound::AnimationState(state) => {
                            let mut nodes = bindings.iter().filter(|(_, binding)| {
                                binding.actor.generation == *generation
                                    && binding.actor.index == *index
                            });
                            let Some((actor, _)) = nodes.next() else {
                                warn_once!("script animation snapshot requires a scene binding");
                                continue;
                            };
                            if nodes.next().is_some() {
                                warn_once!(
                                    "script animation snapshot has ambiguous scene bindings"
                                );
                                continue;
                            }
                            match state {
                                cyrus_world::sound::AnimationSoundState::Capture => {
                                    let slot = channels.animation.get(&actor).copied();
                                    channels.animation_checkpoint.insert(actor, slot);
                                }
                                cyrus_world::sound::AnimationSoundState::Restore => {
                                    match channels.animation_checkpoint.get(&actor).copied() {
                                        Some(Some(slot)) => {
                                            channels.animation.insert(actor, slot);
                                        }
                                        Some(None) => {
                                            channels.animation.remove(&actor);
                                        }
                                        None => warn_once!(
                                            "script animation restore requires a captured slot"
                                        ),
                                    }
                                }
                            }
                        }
                        ScriptSound::Positional {
                            effect,
                            volume,
                            rate_offset_hz,
                            position,
                            start_index,
                        } => {
                            let cue = PositionalCue {
                                effect: *effect,
                                volume: *volume,
                                rate_offset_hz: *rate_offset_hz,
                                position: *position,
                                start_index: *start_index,
                            };
                            #[cfg(any(target_arch = "wasm32", test))]
                            if bank_loading.is_some() {
                                channels.pending.push(PendingCue::Positional(owner, cue));
                                continue;
                            }
                            if let (Some(settings), Some(listener)) =
                                (settings.as_deref(), listener.as_deref())
                            {
                                channels.start_positional(
                                    commands,
                                    &mut mixer,
                                    effects,
                                    cue,
                                    owner,
                                    (settings, listener, script_listener.0),
                                );
                            } else {
                                warn_once!(
                                    "script Sound effect {effect}: listener/settings unavailable"
                                );
                            }
                        }
                        ScriptSound::Flat {
                            effect,
                            volume,
                            rate_offset_hz,
                        } => {
                            if let Ok(effect) = usize::try_from(*effect) {
                                #[cfg(any(target_arch = "wasm32", test))]
                                if bank_loading.is_some() {
                                    channels.pending.push(PendingCue::Flat(
                                        Some(owner),
                                        (effect, *volume, *rate_offset_hz),
                                    ));
                                    continue;
                                }
                                channels.start_flat(
                                    commands,
                                    &mut mixer,
                                    effects,
                                    (effect, *volume, *rate_offset_hz),
                                    Some(owner),
                                );
                            }
                        }
                        ScriptSound::StopEffect { effect, owned } => {
                            channels.stop_matching(commands, owned.then_some(owner), Some(*effect));
                        }
                        ScriptSound::StopOwned => {
                            channels.stop_matching(commands, Some(owner), None);
                        }
                        ScriptSound::StopAll => {
                            channels.stop_all(commands);
                        }
                        ScriptSound::Animation { .. } => {
                            warn_once!("script animation sound requires a scene binding")
                        }
                    }
                }
                SoundCue::Flat {
                    effect,
                    volume,
                    rate_offset_hz,
                } => {
                    // Browser cues wait for the exported bank instead of being lost.
                    #[cfg(any(target_arch = "wasm32", test))]
                    if bank_loading.is_some() {
                        channels
                            .pending
                            .push(PendingCue::Flat(None, (*effect, *volume, *rate_offset_hz)));
                        continue;
                    }
                    channels.start_flat(
                        commands,
                        &mut mixer,
                        effects,
                        (*effect, *volume, *rate_offset_hz),
                        None,
                    );
                }
                SoundCue::Animation {
                    actor,
                    sound,
                    surface,
                    position,
                } => match sound {
                    AnimationSound::Play {
                        effect: requested,
                        rate_offset_hz,
                    } => {
                        channels.animation.remove(actor);
                        #[cfg(any(target_arch = "wasm32", test))]
                        {
                            channels.forget_pending_animation(*actor);
                            if bank_loading.is_some() {
                                let owner = bindings.get(*actor).ok().map_or(
                                    Owner::Entity(*actor),
                                    |(_, binding)| Owner::Script {
                                        generation: binding.actor.generation,
                                        index: binding.actor.index,
                                    },
                                );
                                channels.pending.push(PendingCue::Animation(
                                    owner,
                                    PendingAnimation {
                                        actor: *actor,
                                        effect: *requested,
                                        rate_offset_hz: *rate_offset_hz,
                                        surface: *surface,
                                        position: *position,
                                        remember: true,
                                    },
                                ));
                                continue;
                            }
                        }
                        let Ok((transform, is_player, player_source)) = actors.get(*actor) else {
                            warn_once!("sound: animation cue for {actor} without a transform");
                            continue;
                        };
                        let index = match surface {
                            Some(cyrus_assets::surface::Surface::UNKNOWN) => {
                                u8::try_from(*requested).ok().map(usize::from)
                            }
                            Some(surface) => {
                                let Some(surfaces) = surfaces.as_deref() else {
                                    warn_once!("sound: SURFACE.INI remaps are unavailable");
                                    continue;
                                };
                                surfaces.animation_sound(*surface, *requested)
                            }
                            None => {
                                warn_once!(
                                    "sound: animation sound for an actor without a known surface is unsupported"
                                );
                                continue;
                            }
                        };
                        let Some((index, effect)) =
                            index.and_then(|i| Some((i, effects.0.get(i)?.as_ref()?)))
                        else {
                            continue;
                        };
                        let (Some(settings), Some(listener)) =
                            (settings.as_deref(), listener.as_deref())
                        else {
                            continue;
                        };
                        let Some(distance) = settings.sound_distance else {
                            continue;
                        };
                        debug!(
                            "sound animation: requested {requested} plays effect {index} (surface {surface:?}, script actor {:?})",
                            bindings
                                .get(*actor)
                                .ok()
                                .map(|(_, binding)| binding.actor.index)
                        );
                        let mixed = match position {
                            Some(position) => {
                                positional_q8(*position, settings, listener, script_listener.0, 0)
                            }
                            None => positional(transform.translation(), &listener.0, distance, 0),
                        };
                        let (volume, pan) = match mixed {
                            Ok(mix) => mix,
                            Err(e) => {
                                warn_once!("sound: effect {index}: {e}");
                                continue;
                            }
                        };
                        let started = channels.start(
                            commands,
                            &mut mixer,
                            Start {
                                owner: Some(bindings.get(*actor).ok().map_or(
                                    Owner::Entity(*actor),
                                    |(_, binding)| Owner::Script {
                                        generation: binding.actor.generation,
                                        index: binding.actor.index,
                                    },
                                )),
                                effect: Some(i32::from(*requested)),
                                audio: effect.audio.clone(),
                                bits_per_sample: effect.bits_per_sample,
                                repetitions: effect.repetitions,
                                volume,
                                pan: Some(pan),
                                speed: playback_speed(effect.sample_rate, *rate_offset_hz),
                                start_index: if is_player || player_source { 0 } else { 6 },
                            },
                        );
                        channels.start = 6;
                        if let Some(sound) = started {
                            channels.animation.insert(*actor, sound);
                        }
                    }
                    AnimationSound::CheckSample => {
                        if channels
                            .animation
                            .get(actor)
                            .is_some_and(|slot| channels.samples.status(Some(*slot)) == 2)
                        {
                            channels.animation.remove(actor);
                        }
                    }
                    AnimationSound::Stop => {
                        #[cfg(any(target_arch = "wasm32", test))]
                        channels.stop_pending_animation(*actor);
                        if let Some(slot) = channels.animation.remove(actor) {
                            channels.stop_slot(commands, slot);
                        }
                    }
                    AnimationSound::Forget => {
                        #[cfg(any(target_arch = "wasm32", test))]
                        channels.forget_pending_animation(*actor);
                        channels.animation.remove(actor);
                    }
                    AnimationSound::Event { .. } | AnimationSound::Transition { .. } => {
                        warn_once!(
                            "sound: animation events and transitions belong to the world host"
                        );
                    }
                },
            }
        }
    }
}

#[derive(Default)]
pub(super) enum ScriptGeneration {
    #[default]
    Unobserved,
    Observed(Option<u64>),
}

fn play_cues(
    mut frame: SoundFrame,
    mut cues: MessageReader<SoundCue>,
    script_actors: Option<Res<cyrus_script::script::ScriptActors>>,
) {
    let ownership = script_actors
        .as_ref()
        .map_or(ScriptOwnership::Unscoped, |actors| {
            actors
                .current
                .as_ref()
                .map_or(ScriptOwnership::NoWorld, |world| {
                    ScriptOwnership::World(world.generation())
                })
        });
    // World teardown stops the entire shared pool, including unowned voices and
    // presentation starts. Keep this observation with that pool: a validated
    // session replacement installs a fresh pool and must not inherit the old
    // world's teardown on its first drain.
    if matches!(frame.channels.script_generation,
        ScriptGeneration::Observed(Some(previous)) if Some(previous) != ownership.generation())
    {
        frame.channels.stop_all(&mut frame.commands);
        frame.channels.animation.clear();
        frame.channels.animation_checkpoint.clear();
        frame.channels.speech = None;
    }
    frame.channels.script_generation = ScriptGeneration::Observed(ownership.generation());
    frame.prepare(ownership);
    for cue in cues.read() {
        frame.emit(cue, ownership);
    }
}

// Cached systems share their message cursors between the pre-ordinary drain and
// the post-animation drain. A second reader would replay earlier commands.
pub(super) fn play_audio(world: &mut World) {
    // Global stops dominate gameplay cues already waiting at this drain.
    if let Err(error) = world.run_system_cached(play_cues) {
        error_once!("sound cue consumer: {error}");
    }
    if let Err(error) = world.run_system_cached(play_requests) {
        error_once!("sound control consumer: {error}");
    }
}

pub(super) fn execute_ordinary(world: &mut World, phase: cyrus_script::script::OrdinaryPhase) {
    if phase == cyrus_script::script::OrdinaryPhase::ModelPresentation {
        let pose = world
            .get_resource::<cyrus_script::script::ScriptActors>()
            .and_then(|actors| actors.current.as_ref())
            .and_then(|logical| {
                let camera = logical.camera()?;
                // Frame preparation supplies interpolated view yaw until a later logical
                // camera update publishes its replacement during the ordinary traversal.
                let yaw = world
                    .get_resource::<cyrus_script::script::CameraFrameState>()
                    .filter(|frame| frame.generation() == Some(logical.generation()))
                    .and_then(|frame| frame.published.as_ref())
                    .map_or(camera.current.angles[1] as u16, |frame| {
                        frame.view_angles[1]
                    });
                Some(cyrus_world::sound::ListenerPose {
                    position: camera.current.position,
                    yaw: cyrus_world::heading::wrap(yaw),
                })
            });
        world.resource_mut::<crate::ScriptListener>().0 = pose;
    }
    play_audio(world);
    if let Err(error) = world.run_system_cached_with(scoped_ordinary, phase) {
        world
            .resource_mut::<cyrus_script::script::ScriptActors>()
            .report_runtime_error(format!("ordinary audio host: {error}"));
    }
    if phase == cyrus_script::script::OrdinaryPhase::Simulation
        && let Err(error) = world.run_system_cached(finish_ordinary)
    {
        world
            .resource_mut::<cyrus_script::script::ScriptActors>()
            .report_runtime_error(format!("ordinary dialogue host: {error}"));
    }
}

struct ScopedSounds<'a, 'w, 's> {
    frame: RefCell<&'a mut SoundFrame<'w, 's>>,
    generation: Option<u64>,
}

impl std::fmt::Debug for ScopedSounds<'_, '_, '_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ScopedSounds")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl cyrus_world::sound::AmbientSoundDriver for ScopedSounds<'_, '_, '_> {
    fn publish_listener(&self, pose: Option<cyrus_world::sound::ListenerPose>) {
        self.frame.borrow_mut().script_listener.0 = pose;
    }
    fn update(
        &self,
        request: cyrus_world::sound::AmbientSoundRequest,
    ) -> Result<cyrus_world::sound::AmbientSoundUpdate, String> {
        if self.generation != Some(request.generation) {
            return Err(format!(
                "ambient actor {}: expired world {}",
                request.actor_index, request.generation
            ));
        }
        if request.channel.is_some_and(|channel| channel >= 16) {
            return Err(format!(
                "ambient actor {}: invalid sample slot {:?}",
                request.actor_index, request.channel
            ));
        }
        let mut frame = self.frame.borrow_mut();
        let SoundFrame {
            commands,
            effects,
            settings,
            listener,
            script_listener,
            sources,
            panned,
            channels,
            #[cfg(any(target_arch = "wasm32", test))]
            bank_loading,
            ..
        } = &mut **frame;
        let settings = settings
            .as_deref()
            .ok_or("AmbientSound: SYSTEM.INI settings unavailable")?;
        let listener = listener
            .as_deref()
            .ok_or("AmbientSound: listener unavailable")?;
        let (volume, pan) = positional_q8(
            request.position,
            settings,
            listener,
            script_listener.0,
            request.volume,
        )?;
        // Ambient tasks poll again; unlike one-shot cues, they need no queued
        // replay. Keep live gain/stop updates, but never start from an old bank.
        #[cfg(any(target_arch = "wasm32", test))]
        if bank_loading.is_some()
            && channels.samples.status(request.channel) == 2
            && volume != 0
            && !request.object_update_excluded
        {
            return Ok(cyrus_world::sound::AmbientSoundUpdate {
                channel: request.channel,
                active: true,
            });
        }
        let mut mixer = Mixer {
            master: settings.master_volume,
            sources: sources.as_deref(),
            panned: panned.as_deref_mut(),
        };
        channels.ambient(commands, &mut mixer, effects, request, volume, pan)
    }
}

/// Borrowed native/browser sample service. All starts and stops use the same
/// sixteen live Channels as ordinary cues and control audio. This adapter is
/// synchronous; deferred backend entity creation does not determine slot status.
#[derive(SystemParam)]
pub struct ScriptSounds<'w, 's> {
    frame: SoundFrame<'w, 's>,
}

impl ScriptSounds<'_, '_> {
    /// Exact logical camera most recently published to the sample owner, before render propagation.
    pub fn listener_pose(&self) -> Option<cyrus_world::sound::ListenerPose> {
        self.frame.script_listener.0
    }

    /// Maintain the engine-owned player torch effect (effect 25). The original
    /// uses one shared channel, refreshes its positional mix every frame, and
    /// stops it as soon as the logical torch counter reaches zero.
    pub fn update_torch(
        &mut self,
        world: &cyrus_script::script::ScriptWorld,
        channel: &mut Option<u8>,
    ) -> anyhow::Result<()> {
        let Some((actor, burning, position)) = world.selected_player_torch_sound()? else {
            if let Some(slot) = channel.take() {
                self.frame
                    .channels
                    .stop_slot(&mut self.frame.commands, slot);
            }
            return Ok(());
        };
        let request = cyrus_world::sound::AmbientSoundRequest {
            generation: actor.generation,
            actor_index: actor.index,
            channel: *channel,
            effect: 25,
            // The engine's player torch start uses the positional volume offset -40.
            volume: -40,
            rate_offset_hz: 0,
            position,
            object_update_excluded: !burning,
        };
        let settings = self
            .frame
            .settings
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("torch sound: SYSTEM.INI settings unavailable"))?;
        let listener = self
            .frame
            .listener
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("torch sound: listener unavailable"))?;
        let (volume, pan) = positional_q8(
            request.position,
            settings,
            listener,
            self.frame.script_listener.0,
            request.volume,
        )
        .map_err(|error| anyhow::anyhow!("torch sound: {error}"))?;
        let mut mixer = Mixer {
            master: settings.master_volume,
            sources: self.frame.sources.as_deref(),
            panned: self.frame.panned.as_deref_mut(),
        };
        let update = self
            .frame
            .channels
            .ambient(
                &mut self.frame.commands,
                &mut mixer,
                &self.frame.effects,
                request,
                volume,
                pan,
            )
            .map_err(anyhow::Error::msg)?;
        *channel = update.channel;
        if !update.active {
            *channel = None;
        }
        Ok(())
    }

    /// Advance the explicit game-owned maintenance timer before object updates.
    /// The caller owns player-controller inhibition and world-entry resets.
    /// A successful reset releases RTX payloads, clears dialogue, stops the shared
    /// sample pool, then releases walk-node reservations. Partial failure is sticky
    /// in `maintenance`; no reset flag may be supplied to scripts after an error.
    pub fn maintain_sound(
        &mut self,
        maintenance: &mut cyrus_script::script::SoundMaintenance,
        nominal_ticks: u32,
        world: &mut cyrus_script::script::ScriptWorld,
        cache: &mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
    ) -> anyhow::Result<bool> {
        use cyrus_script::script::SoundResetStage;
        maintenance.advance(nominal_ticks, &mut |stage| {
            match stage {
                SoundResetStage::ReleaseRtx => cache.reset(self)?,
                SoundResetStage::ClearDialogue => {
                    anyhow::Context::context(
                        world.globals_mut().dialogue_mut(),
                        "sound reset: dialogue records unavailable",
                    )?
                    .reset_active_lines();
                }
                SoundResetStage::StopSamples => {
                    self.frame.channels.stop_all(&mut self.frame.commands);
                }
                SoundResetStage::ClearNodeReservations => {
                    world.clear_walk_node_reservations()?;
                }
            }
            Ok(())
        })
    }

    fn restore_service(
        &mut self,
        stage: cyrus_script::script::SoundResetStage,
        globals: &mut cyrus_script::script::GameplayGlobals,
        cache: &mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
    ) -> anyhow::Result<()> {
        use cyrus_script::script::SoundResetStage;
        match stage {
            SoundResetStage::ReleaseRtx => cache.reset(self)?,
            SoundResetStage::ClearDialogue => {
                anyhow::Context::context(globals.dialogue_mut(), "revisit dialogue owner absent")?
                    .reset_active_lines();
            }
            SoundResetStage::StopSamples => self.frame.channels.stop_all(&mut self.frame.commands),
            SoundResetStage::ClearNodeReservations => {
                anyhow::bail!("revisit requested periodic node cleanup")
            }
        }
        Ok(())
    }

    fn check_dialogue_dependencies(
        &self,
        clip: &super::dialogue::DialogueClip,
    ) -> anyhow::Result<()> {
        anyhow::Context::context(
            self.frame.settings.as_deref(),
            "RTX start: sound settings unavailable",
        )?;
        let Some(voice) = clip.entry.voice.as_ref() else {
            return Ok(());
        };
        anyhow::ensure!(
            voice.loop_flag == 0,
            "RTX {:?}: looping voice playback unsupported",
            clip.entry.label
        );
        let audio = anyhow::Context::context(
            clip.audio.as_ref(),
            "RTX start: voice audio dependency absent",
        )?;
        anyhow::ensure!(
            self.frame
                .sources
                .as_deref()
                .is_some_and(|sources| sources.contains(audio)),
            "RTX {:?}: voice audio dependency not ready",
            clip.entry.label
        );
        anyhow::ensure!(
            self.frame.panned.is_some(),
            "RTX start: panned audio assets unavailable"
        );
        Ok(())
    }

    /// Start one loaded RTX voice on the shared sample allocator. The caller owns
    /// the cache entry and must remember the returned slot; text is not formatted
    /// or presented here. Missing dependencies fail before sample allocation.
    /// Text-only entries and channel exhaustion use text lifetime. Speech mode
    /// selects record advancement, not whether lookup starts the voice.
    /// See preservation engine/sound.md for start index and duration rules.
    pub fn start_dialogue(
        &mut self,
        clip: &super::dialogue::DialogueClip,
    ) -> anyhow::Result<super::dialogue::DialogueStart> {
        self.check_dialogue_dependencies(clip)?;
        let settings = self
            .frame
            .settings
            .as_deref()
            .expect("checked dialogue settings");
        let Some(voice) = clip.entry.voice.as_ref() else {
            return Ok(super::dialogue::DialogueStart {
                sample: None,
                lifetime: clip.entry.text_lifetime,
            });
        };
        let audio = clip.audio.as_ref().expect("checked dialogue audio");
        let mut mixer = Mixer {
            master: settings.master_volume,
            sources: self.frame.sources.as_deref(),
            panned: self.frame.panned.as_deref_mut(),
        };
        let sample = self.frame.channels.start(
            &mut self.frame.commands,
            &mut mixer,
            Start {
                owner: None,
                effect: None,
                audio: audio.clone(),
                bits_per_sample: voice.bits_per_sample,
                repetitions: SampleRepetitions::ONCE,
                volume: voice.base_volume.min(127),
                pan: Some(64),
                speed: playback_speed(voice.sample_rate, 0),
                start_index: 0,
            },
        );
        self.frame.channels.start = 6;
        Ok(super::dialogue::DialogueStart {
            sample,
            lifetime: if sample.is_some() {
                voice.lifetime
            } else {
                clip.entry.text_lifetime
            },
        })
    }

    /// Resolve one already prepared entry through the original twenty-slot cache,
    /// start its voice only when no sample is remembered, and format with the
    /// supplied installed REDSEL font. The host owns asset readiness and cache aging.
    pub fn cached_dialogue_line(
        &mut self,
        cache: &mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
        label: [u8; 4],
        read: impl FnOnce([u8; 4]) -> anyhow::Result<Poll<super::dialogue::DialogueClip>>,
        hud: &cyrus_assets::hud::HudAsset,
        text_width: u32,
    ) -> anyhow::Result<Poll<cyrus_script::script::DialogueLine>> {
        let width = i32::try_from(text_width)
            .map_err(|_| anyhow::anyhow!("RTX text width exceeds signed range"))?;
        anyhow::ensure!(
            width >= 150,
            "RTX text width is below installed allocation minimum"
        );
        let index = if let Some(index) = cache.reuse(label) {
            index
        } else {
            let Poll::Ready(clip) = read(label)? else {
                return Ok(Poll::Pending);
            };
            anyhow::ensure!(
                clip.entry.label == label,
                "RTX prepared entry label mismatch"
            );
            cache.load(label, |_| Ok(clip))?
        };
        let clip = cache.payload(index).expect("loaded dialogue cache payload");
        let mut sample = cache.sample(index);
        let lifetime = if let Some(sample) = sample {
            anyhow::ensure!(sample < 16, "RTX cached sample slot out of range");
            clip.entry
                .voice
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("RTX remembered voice metadata absent"))?
                .lifetime
        } else {
            let started = self.start_dialogue(clip)?;
            sample = started.sample;
            started.lifetime
        };
        let text = hud.font.wrap(&clip.entry.text, width);
        if clip.entry.voice.is_some() {
            cache.remember_sample(index, sample)?;
        }
        Ok(Poll::Ready(cyrus_script::script::DialogueLine {
            text,
            sample,
            lifetime,
        }))
    }

    /// Lend synchronous, already prepared taunt services to the logical actor.
    /// The supplied clip must include ready audio dependencies before invocation;
    /// this path never yields a script function or repeats its random selection.
    pub fn with_combat_taunt_playback<R>(
        &mut self,
        cache: &mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
        clip: &super::dialogue::DialogueClip,
        hud: Option<&cyrus_assets::hud::HudAsset>,
        update: impl FnOnce(&mut dyn cyrus_script::script::CombatTauntPlayback) -> R,
    ) -> R {
        update(&mut PreparedCombatTaunt {
            sounds: self,
            cache,
            clip,
            hud,
        })
    }

    /// Lend a prepared catalogue to synchronous SOUP combat dispatch. Selection
    /// consumes game RNG inside the call; missing labels fail before cache release.
    pub fn with_combat_taunt_source<R>(
        &mut self,
        cache: &mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
        clips: &[super::dialogue::DialogueClip],
        hud: Option<&cyrus_assets::hud::HudAsset>,
        update: impl FnOnce(&dyn cyrus_script::script::CombatTauntSource) -> R,
    ) -> R {
        let source = PreparedCombatTauntSource {
            state: RefCell::new((self, cache)),
            clips,
            hud,
        };
        update(&source)
    }

    /// Lend a cache-backed source to one game-owned script invocation. The
    /// prepared-entry reader may resolve loaded native or browser assets; it must
    /// return Pending while dependencies load. No borrowed owner escapes.
    pub fn with_dialogue_source<R>(
        &mut self,
        cache: &mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
        hud: &cyrus_assets::hud::HudAsset,
        read: &mut dyn FnMut([u8; 4]) -> anyhow::Result<Poll<super::dialogue::DialogueClip>>,
        update: impl FnOnce(&dyn cyrus_script::script::DialogueSource) -> R,
    ) -> R {
        let source = CachedDialogueSource {
            state: RefCell::new((self, cache, read)),
            hud,
            prepared_clips: &[],
        };
        update(&source)
    }

    /// Run ordinary game stages with a prepared RTX cache and the same shared
    /// channels used by ambient effects. Pending preparation retains the requesting task;
    /// missing reset ownership remains explicit rather than defaulting to false.
    // Each borrowed service remains owned by its host during either game phase.
    #[allow(clippy::too_many_arguments)]
    pub fn run_ordinary_with_dialogue(
        &mut self,
        context: cyrus_script::script::OrdinaryContext,
        phase: cyrus_script::script::OrdinaryPhase,
        cache: &mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
        hud: &cyrus_assets::hud::HudAsset,
        read: &mut dyn FnMut([u8; 4]) -> anyhow::Result<Poll<super::dialogue::DialogueClip>>,
        sound_reset: Option<bool>,
        prepared_clips: &[super::dialogue::DialogueClip],
    ) {
        let generation = context.generation();
        let source = CachedDialogueSource {
            state: RefCell::new((self, cache, read)),
            hud,
            prepared_clips,
        };
        let ambient = DialogueAmbient {
            source: &source,
            generation,
        };
        cyrus_script::script::run_ordinary(
            context,
            phase,
            Some(&ambient),
            sound_reset,
            Some(&source),
            Some(&source),
            &mut |cue| {
                source
                    .state
                    .borrow_mut()
                    .0
                    .frame
                    .emit(&cue, generation.into());
                Ok(())
            },
        );
    }

    /// Lend shared sample feedback to the game-owned dialogue record update.
    /// The pose reader must resolve the current logical speaker, including its
    /// world generation. The game retains text selection and lifetime ownership;
    /// presentation observes its selected record after this callback returns.
    pub fn with_dialogue_playback<R>(
        &mut self,
        position: &mut dyn FnMut(cyrus_script::script::ScriptActorId) -> anyhow::Result<[i32; 3]>,
        update: impl FnOnce(&mut dyn cyrus_script::script::DialoguePlayback) -> R,
    ) -> R {
        update(&mut SharedDialoguePlayback {
            sounds: self,
            position,
        })
    }

    /// Refresh a remembered dialogue voice from its speaker's signed Q8 pose.
    /// Speech retains centre pan while its volume follows the distance curve.
    /// The caller checks sample status first, as required by the dialogue stage.
    pub fn refresh_dialogue(&mut self, sample: u8, position: [i32; 3]) -> anyhow::Result<()> {
        anyhow::ensure!(sample < 16, "RTX volume: sample slot {sample} out of range");
        let settings = anyhow::Context::context(
            self.frame.settings.as_deref(),
            "RTX volume: sound settings unavailable",
        )?;
        let listener = anyhow::Context::context(
            self.frame.listener.as_deref(),
            "RTX volume: listener unavailable",
        )?;
        let (volume, _) = positional_q8(
            position,
            settings,
            listener,
            self.frame.script_listener.0,
            0,
        )
        .map_err(anyhow::Error::msg)?;
        self.frame
            .channels
            .update_slot(sample, volume, settings.master_volume, 64)
            .map_err(|error| anyhow::anyhow!("RTX volume: {error}"))
    }

    /// One `AmbientRtx` run for a started clip. Volume and pan follow the receiver's signed Q8 position
    /// with the task's volume offset; zero volume or a killed receiver stops the clip. Returns whether
    /// the clip is still playing, as the task ends once it has finished.
    pub fn update_ambient_rtx(
        &mut self,
        sample: u8,
        position: [i32; 3],
        volume_offset: i32,
        killed: bool,
    ) -> anyhow::Result<bool> {
        anyhow::ensure!(sample < 16, "AmbientRtx: sample slot {sample} out of range");
        let settings = anyhow::Context::context(
            self.frame.settings.as_deref(),
            "AmbientRtx: sound settings unavailable",
        )?;
        let listener = anyhow::Context::context(
            self.frame.listener.as_deref(),
            "AmbientRtx: listener unavailable",
        )?;
        let master = settings.master_volume;
        let (volume, pan) = positional_q8(
            position,
            settings,
            listener,
            self.frame.script_listener.0,
            volume_offset,
        )
        .map_err(anyhow::Error::msg)?;
        if killed || volume == 0 {
            cyrus_assets::sound::DialogueSamples::stop(self, sample)?;
            return Ok(false);
        }
        if !cyrus_assets::sound::DialogueSamples::playing(self, sample)? {
            return Ok(false);
        }
        self.frame
            .channels
            .update_slot(sample, volume, master, pan)
            .map_err(|error| anyhow::anyhow!("AmbientRtx volume: {error}"))?;
        Ok(true)
    }

    /// Lend feedback and immediate sound dispatch for one logical-world update.
    /// The caller owns timing/reset inputs and must drain earlier queued cues
    /// before invoking this service. Neither reference may escape the callback.
    pub fn with_driver<R>(
        &mut self,
        generation: Option<u64>,
        update: impl FnOnce(
            &dyn cyrus_world::sound::AmbientSoundDriver,
            &mut dyn FnMut(SoundCue) -> anyhow::Result<()>,
        ) -> R,
    ) -> R {
        let sounds = ScopedSounds {
            generation,
            frame: RefCell::new(&mut self.frame),
        };
        update(&sounds, &mut |cue| {
            sounds.frame.borrow_mut().emit(&cue, generation.into());
            Ok(())
        })
    }
}

struct SharedDialoguePlayback<'a, 'w, 's> {
    sounds: &'a mut ScriptSounds<'w, 's>,
    position: &'a mut dyn FnMut(cyrus_script::script::ScriptActorId) -> anyhow::Result<[i32; 3]>,
}

impl cyrus_script::script::DialoguePlayback for SharedDialoguePlayback<'_, '_, '_> {
    fn sample_playing(&mut self, sample: u8) -> anyhow::Result<bool> {
        cyrus_assets::sound::DialogueSamples::playing(self.sounds, sample)
    }
    fn stop_sample(&mut self, sample: u8) -> anyhow::Result<()> {
        cyrus_assets::sound::DialogueSamples::stop(self.sounds, sample)
    }
    fn refresh_volume(
        &mut self,
        speaker: cyrus_script::script::ScriptActorId,
        sample: u8,
    ) -> anyhow::Result<()> {
        let position = (self.position)(speaker)?;
        self.sounds.refresh_dialogue(sample, position)
    }
    fn present_line(&mut self, _: usize, _: &str) -> anyhow::Result<()> {
        // DialogueState stores the selected record after this succeeds. The HUD
        // reads that selection; audio does not keep another presentation cursor.
        Ok(())
    }
}

struct PreparedCombatTaunt<'a, 'w, 's> {
    sounds: &'a mut ScriptSounds<'w, 's>,
    cache: &'a mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
    clip: &'a super::dialogue::DialogueClip,
    hud: Option<&'a cyrus_assets::hud::HudAsset>,
}

impl cyrus_script::script::CombatTauntPlayback for PreparedCombatTaunt<'_, '_, '_> {
    fn remembered_sample(&self, cache_index: usize) -> anyhow::Result<Option<u8>> {
        Ok(self.cache.sample(cache_index))
    }
    fn prepare(
        &mut self,
        label: [u8; 4],
        speech: bool,
        text_width: Option<u32>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            label == self.clip.entry.label,
            "combat taunt prepared label mismatch"
        );
        if let Some(width) = text_width {
            anyhow::ensure!(
                (150..=i32::MAX as u32).contains(&width),
                "combat taunt text width unsupported"
            );
            anyhow::Context::context(self.hud, "combat taunt font unavailable")?;
        }
        if speech {
            self.sounds.check_dialogue_dependencies(self.clip)?;
        }
        Ok(())
    }

    fn release(&mut self, retained: &mut Option<usize>) -> anyhow::Result<()> {
        self.cache.release_taunt(retained, self.sounds)
    }

    fn load(&mut self, label: [u8; 4]) -> anyhow::Result<usize> {
        self.cache
            .replace_taunt(&mut None, label, |_| Ok(self.clip.clone()), self.sounds)
    }

    fn present(
        &mut self,
        cache_index: usize,
        speech: bool,
        text_width: Option<u32>,
    ) -> anyhow::Result<cyrus_script::script::DialogueLine> {
        let clip = anyhow::Context::context(
            self.cache.payload(cache_index),
            "combat taunt cache payload absent",
        )?;
        let start = if speech {
            self.sounds.start_dialogue(clip)?
        } else {
            super::dialogue::DialogueStart {
                sample: None,
                lifetime: clip.entry.text_lifetime,
            }
        };
        if clip.entry.voice.is_some() {
            self.cache.remember_sample(cache_index, start.sample)?;
        }
        Ok(cyrus_script::script::DialogueLine {
            text: text_width
                .map(|width| {
                    self.hud
                        .expect("checked taunt font")
                        .font
                        .wrap(&self.clip.entry.text, width as i32)
                })
                .unwrap_or_default(),
            sample: start.sample,
            lifetime: start.lifetime,
        })
    }
}

struct PreparedCombatTauntSource<'a, 'w, 's> {
    state: RefCell<(
        &'a mut ScriptSounds<'w, 's>,
        &'a mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
    )>,
    clips: &'a [super::dialogue::DialogueClip],
    hud: Option<&'a cyrus_assets::hud::HudAsset>,
}
impl std::fmt::Debug for PreparedCombatTauntSource<'_, '_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PreparedCombatTauntSource")
    }
}
impl cyrus_script::script::CombatTauntSource for PreparedCombatTauntSource<'_, '_, '_> {
    fn with_playback(
        &self,
        update: &mut dyn FnMut(
            &mut dyn cyrus_script::script::CombatTauntPlayback,
        ) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        update(&mut CatalogueCombatTaunt {
            source: self,
            clip: None,
        })
    }
}
struct CatalogueCombatTaunt<'a, 'b, 'w, 's> {
    source: &'a PreparedCombatTauntSource<'b, 'w, 's>,
    clip: Option<&'b super::dialogue::DialogueClip>,
}
impl CatalogueCombatTaunt<'_, '_, '_, '_> {
    fn with_prepared<R>(
        &mut self,
        update: impl FnOnce(&mut PreparedCombatTaunt<'_, '_, '_>) -> anyhow::Result<R>,
    ) -> anyhow::Result<R> {
        let clip = anyhow::Context::context(self.clip, "combat taunt catalogue not prepared")?;
        let mut state = self
            .source
            .state
            .try_borrow_mut()
            .map_err(|_| anyhow::anyhow!("combat taunt audio source already borrowed"))?;
        let (sounds, cache) = &mut *state;
        update(&mut PreparedCombatTaunt {
            sounds,
            cache,
            clip,
            hud: self.source.hud,
        })
    }
}
impl cyrus_script::script::CombatTauntPlayback for CatalogueCombatTaunt<'_, '_, '_, '_> {
    fn remembered_sample(&self, cache_index: usize) -> anyhow::Result<Option<u8>> {
        let state = self
            .source
            .state
            .try_borrow()
            .map_err(|_| anyhow::anyhow!("combat taunt audio source already borrowed"))?;
        Ok(state.1.sample(cache_index))
    }
    fn prepare(&mut self, label: [u8; 4], speech: bool, width: Option<u32>) -> anyhow::Result<()> {
        self.clip = Some(
            self.source
                .clips
                .iter()
                .find(|clip| clip.entry.label == label)
                .ok_or_else(|| {
                    anyhow::anyhow!("combat taunt {:?} missing from prepared catalogue", label)
                })?,
        );
        self.with_prepared(|playback| playback.prepare(label, speech, width))
    }
    fn release(&mut self, retained: &mut Option<usize>) -> anyhow::Result<()> {
        self.with_prepared(|playback| playback.release(retained))
    }
    fn load(&mut self, label: [u8; 4]) -> anyhow::Result<usize> {
        self.with_prepared(|playback| playback.load(label))
    }
    fn present(
        &mut self,
        index: usize,
        speech: bool,
        width: Option<u32>,
    ) -> anyhow::Result<cyrus_script::script::DialogueLine> {
        self.with_prepared(|playback| playback.present(index, speech, width))
    }
}

type DialogueReader<'a> =
    &'a mut dyn FnMut([u8; 4]) -> anyhow::Result<Poll<super::dialogue::DialogueClip>>;

struct CachedDialogueSource<'a, 'w, 's> {
    state: RefCell<(
        &'a mut ScriptSounds<'w, 's>,
        &'a mut cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
        DialogueReader<'a>,
    )>,
    hud: &'a cyrus_assets::hud::HudAsset,
    prepared_clips: &'a [super::dialogue::DialogueClip],
}

impl std::fmt::Debug for CachedDialogueSource<'_, '_, '_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CachedDialogueSource")
            .finish_non_exhaustive()
    }
}

impl cyrus_script::script::DialogueSource for CachedDialogueSource<'_, '_, '_> {
    fn player_line(
        &self,
        label: [u8; 4],
        _: cyrus_script::script::ScriptActorId,
        text_width: u32,
    ) -> anyhow::Result<Poll<Option<cyrus_script::script::DialogueLine>>> {
        let mut state = self.state.borrow_mut();
        let (sounds, cache, read) = &mut *state;
        sounds
            .cached_dialogue_line(
                cache,
                label,
                |label| match self
                    .prepared_clips
                    .iter()
                    .find(|clip| clip.entry.label == label)
                {
                    Some(clip) => Ok(Poll::Ready(clip.clone())),
                    None => read(label),
                },
                self.hud,
                text_width,
            )
            .map(|line| line.map(Some))
    }

    fn stop_sample(&self, sample: u8) -> anyhow::Result<()> {
        let mut state = self.state.borrow_mut();
        cyrus_assets::sound::DialogueSamples::stop(&mut *state.0, sample)
    }

    fn update_ambient_rtx(
        &self,
        sample: u8,
        position: [i32; 3],
        volume_offset: i32,
        killed: bool,
    ) -> anyhow::Result<bool> {
        self.state
            .borrow_mut()
            .0
            .update_ambient_rtx(sample, position, volume_offset, killed)
    }
}

impl cyrus_script::script::CombatTauntSource for CachedDialogueSource<'_, '_, '_> {
    fn with_playback(
        &self,
        update: &mut dyn FnMut(
            &mut dyn cyrus_script::script::CombatTauntPlayback,
        ) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        update(&mut CachedCombatTaunt {
            source: self,
            clip: None,
        })
    }
}
struct CachedCombatTaunt<'a, 'b, 'w, 's> {
    source: &'a CachedDialogueSource<'b, 'w, 's>,
    clip: Option<&'b super::dialogue::DialogueClip>,
}
impl CachedCombatTaunt<'_, '_, '_, '_> {
    fn with_prepared<R>(
        &mut self,
        update: impl FnOnce(&mut PreparedCombatTaunt<'_, '_, '_>) -> anyhow::Result<R>,
    ) -> anyhow::Result<R> {
        let clip = anyhow::Context::context(self.clip, "combat taunt catalogue not prepared")?;
        let mut state = self
            .source
            .state
            .try_borrow_mut()
            .map_err(|_| anyhow::anyhow!("combat taunt audio source already borrowed"))?;
        let (sounds, cache, _) = &mut *state;
        update(&mut PreparedCombatTaunt {
            sounds,
            cache,
            clip,
            hud: Some(self.source.hud),
        })
    }
}
impl cyrus_script::script::CombatTauntPlayback for CachedCombatTaunt<'_, '_, '_, '_> {
    fn remembered_sample(&self, cache_index: usize) -> anyhow::Result<Option<u8>> {
        let state = self
            .source
            .state
            .try_borrow()
            .map_err(|_| anyhow::anyhow!("combat taunt audio source already borrowed"))?;
        Ok(state.1.sample(cache_index))
    }
    fn prepare(&mut self, label: [u8; 4], speech: bool, width: Option<u32>) -> anyhow::Result<()> {
        self.clip = Some(
            self.source
                .prepared_clips
                .iter()
                .find(|clip| clip.entry.label == label)
                .ok_or_else(|| {
                    anyhow::anyhow!("combat taunt {:?} missing from prepared catalogue", label)
                })?,
        );
        self.with_prepared(|playback| playback.prepare(label, speech, width))
    }
    fn release(&mut self, retained: &mut Option<usize>) -> anyhow::Result<()> {
        self.with_prepared(|playback| playback.release(retained))
    }
    fn load(&mut self, label: [u8; 4]) -> anyhow::Result<usize> {
        self.with_prepared(|playback| playback.load(label))
    }
    fn present(
        &mut self,
        index: usize,
        speech: bool,
        width: Option<u32>,
    ) -> anyhow::Result<cyrus_script::script::DialogueLine> {
        self.with_prepared(|playback| playback.present(index, speech, width))
    }
}

struct DialogueAmbient<'a, 'b, 'w, 's> {
    source: &'a CachedDialogueSource<'b, 'w, 's>,
    generation: Option<u64>,
}

impl std::fmt::Debug for DialogueAmbient<'_, '_, '_, '_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DialogueAmbient")
            .field("generation", &self.generation)
            .finish()
    }
}

impl cyrus_world::sound::AmbientSoundDriver for DialogueAmbient<'_, '_, '_, '_> {
    fn publish_listener(&self, pose: Option<cyrus_world::sound::ListenerPose>) {
        self.source
            .state
            .borrow_mut()
            .0
            .with_driver(self.generation, |driver, _| driver.publish_listener(pose));
    }
    fn update(
        &self,
        request: cyrus_world::sound::AmbientSoundRequest,
    ) -> Result<cyrus_world::sound::AmbientSoundUpdate, String> {
        self.source
            .state
            .borrow_mut()
            .0
            .with_driver(self.generation, |driver, _| driver.update(request))
    }
}

#[derive(Resource, Default)]
pub struct RuntimeDialogue {
    ordinary_completed: bool,
    sound_reset: Option<bool>,
    generation: Option<u64>,
    hud: Option<Handle<cyrus_assets::hud::HudAsset>>,
    cache: cyrus_assets::sound::DialogueCache<super::dialogue::DialogueClip>,
    preparation: super::dialogue::DialoguePreparation,
    prepared_clips: Vec<super::dialogue::DialogueClip>,
    torch_channel: Option<u8>,
}

/// True while any speech line is still exporting or loading. A replay driver holds ordinary
/// updates while it is set, so a line becomes ready at the same update in every run.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct ReplayDialoguePending(pub bool);

/// Publish the pending state at the end of each frame, before the next frame's replay gate.
pub(super) fn track_pending_dialogue(
    mut runtime: ResMut<RuntimeDialogue>,
    server: Option<Res<AssetServer>>,
    mut pending: ResMut<ReplayDialoguePending>,
) {
    let busy = server.is_some_and(|server| {
        runtime
            .bypass_change_detection()
            .preparation
            .advance_pending(&server)
    });
    if pending.0 != busy {
        pending.0 = busy;
    }
}

#[derive(SystemParam)]
struct DialogueAssets<'w> {
    server: Option<Res<'w, AssetServer>>,
    clips: Option<Res<'w, Assets<super::dialogue::DialogueClip>>>,
    hud_assets: Option<Res<'w, Assets<cyrus_assets::hud::HudAsset>>>,
    runtime: ResMut<'w, RuntimeDialogue>,
    #[cfg(not(target_arch = "wasm32"))]
    install: Option<Res<'w, cyrus_assets::install::GameInstall>>,
}

fn scoped_ordinary(
    In(phase): In<cyrus_script::script::OrdinaryPhase>,
    mut context: cyrus_script::script::OrdinaryContext,
    mut sounds: ScriptSounds,
    mut dialogue: DialogueAssets,
) {
    dialogue.runtime.ordinary_completed = false;
    if !context.is_running()
        || (phase == cyrus_script::script::OrdinaryPhase::Simulation && !context.models_prepared())
    {
        return;
    }
    let generation = context.generation();
    if let (Some(server), Some(clips), Some(hud_assets)) = (
        dialogue.server.as_deref(),
        dialogue.clips.as_deref(),
        dialogue.hud_assets.as_deref(),
    ) {
        let RuntimeDialogue {
            ordinary_completed,
            sound_reset,
            generation: prepared_generation,
            hud,
            cache,
            preparation,
            prepared_clips,
            torch_channel,
        } = &mut *dialogue.runtime;
        if context.has_pending_revisit() {
            let restored = (|| -> anyhow::Result<bool> {
                if !context.prepare_revisit_entry(&mut |cue| {
                    sounds.frame.emit(&cue, generation.into());
                    Ok(())
                })? {
                    return Ok(false);
                }
                context.restore_visited(&mut |stage, globals| {
                    sounds.restore_service(stage, globals, cache)
                })?;
                Ok(true)
            })();
            match restored {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    context.report_error(format!("world revisit restoration: {error:#}"));
                    return;
                }
            }
        }
        if *prepared_generation != generation {
            preparation.clear();
            prepared_clips.clear();
            *torch_channel = None;
            *prepared_generation = generation;
        }
        let hud_handle = hud.get_or_insert_with(|| server.load("cache://hud/overlay.hud"));
        if let Some(bevy::asset::LoadState::Failed(error)) = server.get_load_state(hud_handle.id())
        {
            context.report_error(format!("ordinary dialogue font: {error}"));
            return;
        }
        let Some(hud) = hud_assets.get(&*hud_handle) else {
            return;
        };
        let mut read = |label| {
            preparation.read(
                label,
                server,
                clips,
                #[cfg(not(target_arch = "wasm32"))]
                dialogue.install.as_deref(),
            )
        };
        // Request every clip at once: the loads run on background tasks, so the
        // time before the first update does not scale with the frame rate.
        let mut ready = true;
        for label in context.combat_taunt_labels() {
            if prepared_clips.iter().any(|clip| clip.entry.label == label) {
                continue;
            }
            match read(label) {
                Ok(Poll::Ready(clip)) => prepared_clips.push(clip),
                Ok(Poll::Pending) => ready = false,
                Err(error) => {
                    context.report_error(format!("ordinary combat taunt {label:?}: {error:#}"));
                    return;
                }
            }
        }
        for label in context.dialogue_labels() {
            if prepared_clips.iter().any(|clip| clip.entry.label == label) {
                continue;
            }
            match read(label) {
                Ok(Poll::Ready(clip)) => prepared_clips.push(clip),
                Ok(Poll::Pending) => ready = false,
                // Unreached scripts can name absent entries. Preparation retains
                // their error; the actual invocation reports it if reached.
                Err(_) => {}
            }
        }
        if !ready {
            return;
        }
        if phase == cyrus_script::script::OrdinaryPhase::ModelPresentation {
            let reset = context.with_world_services(|world, ticks| {
                world.with_sound_maintenance(|world, maintenance| {
                    sounds.maintain_sound(maintenance, ticks, world, cache)
                })
            });
            let Some(reset) = reset else {
                return;
            };
            let reset = match reset {
                Ok(reset) => reset,
                Err(error) => {
                    context.report_error(format!("ordinary sound maintenance: {error:#}"));
                    return;
                }
            };
            *sound_reset = Some(reset);
        }
        if phase == cyrus_script::script::OrdinaryPhase::Simulation {
            let result =
                context.with_world_services(|world, _| sounds.update_torch(world, torch_channel));
            if let Some(Err(error)) = result {
                context.report_error(format!("ordinary torch sound: {error:#}"));
                return;
            }
        }
        *ordinary_completed = phase == cyrus_script::script::OrdinaryPhase::Simulation;
        sounds.run_ordinary_with_dialogue(
            context,
            phase,
            cache,
            hud,
            &mut read,
            *sound_reset,
            prepared_clips,
        );
    } else {
        // Reset ownership remains with game maintenance; absent ownership is not
        // replaced by an assumed false flag.
        sounds.with_driver(generation, |driver, emit| {
            cyrus_script::script::run_ordinary(
                context,
                phase,
                Some(driver),
                None,
                None,
                None,
                emit,
            );
        });
    }
}

fn finish_ordinary(
    mut context: cyrus_script::script::OrdinaryContext,
    mut sounds: ScriptSounds,
    mut dialogue: ResMut<RuntimeDialogue>,
    skip: Option<Res<cyrus_script::player::input::DialogueSkip>>,
) {
    if !std::mem::take(&mut dialogue.ordinary_completed) {
        return;
    }
    let speech = sounds
        .frame
        .settings
        .as_ref()
        .map(|settings| settings.speech);
    let result = context.with_world_services(|world, ticks| -> anyhow::Result<()> {
        let speech =
            speech.ok_or_else(|| anyhow::anyhow!("dialogue sound settings unavailable"))?;
        let skip = skip
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("dialogue key_a input unavailable"))?
            .0;
        let positions = world.dialogue_speaker_positions()?;
        sounds.with_dialogue_playback(
            &mut |speaker| {
                positions
                    .iter()
                    .find(|(id, _)| *id == speaker)
                    .map(|(_, position)| *position)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "dialogue speaker {} pose unavailable in generation {}",
                            speaker.index,
                            speaker.generation
                        )
                    })
            },
            |playback| world.advance_dialogue(ticks, speech, skip, playback),
        )?;
        dialogue.cache.advance(ticks, &mut sounds)?;
        Ok(())
    });
    if let Some(Err(error)) = result {
        context.report_error(format!("ordinary dialogue/cache update: {error:#}"));
    }
}

impl cyrus_assets::sound::DialogueSamples for ScriptSounds<'_, '_> {
    fn playing(&mut self, sample: u8) -> anyhow::Result<bool> {
        anyhow::ensure!(sample < 16, "dialogue sample {sample}: slot out of range");
        Ok(self.frame.channels.samples.status(Some(sample)) == 4)
    }

    fn stop(&mut self, sample: u8) -> anyhow::Result<()> {
        anyhow::ensure!(sample < 16, "dialogue sample {sample}: slot out of range");
        self.frame
            .channels
            .stop_slot(&mut self.frame.commands, sample);
        Ok(())
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod dialogue_tests {
    use super::*;
    use cyrus_assets::sound::DialogueSamples;

    fn maintenance_world(navigation: bool) -> cyrus_script::script::ScriptWorld {
        use cyrus_assets::{animation::Animations, script::Scripts};
        let mut scripts: Scripts = serde_json::from_value(serde_json::json!({
            "version":30,"weapons":{},"combat_clank_effects":[null,null],"combat_defenses":[],"combat_attacks":[],"world":7,"content_id":"","actor_pool_capacity":32,
            "player_distance_override":false,
            "clock":{"normal_frame_rate":12,"min_frame_rate":6,"max_frame_rate":300,
                "use_smooth_fps":true,"use_smooth_divisor":true},
            "updates":{"fall_death_ticks":144,"task_system":true,"animation_system":true,
                "disable_slaves":false,"disable_master_slaves":false,"dummy_model_manager":false},
            "dialogue":{"menu_start":[35,25],"max_menu_items":300,"max_dialog_lines":20,
                "max_text_width":500,"menu_traverse_delay":4,"print_text":true,
                "use_speech":true,"max_distance":1600,"rtx_filename":"ENGLISH.RTX"},
            "definition":{"functions":[{"name":"NullFunction","param_count":0,
                "kind":"function"}],"flags":[],"references":[],"attributes":[]},
            "actors":{},"unsupported":{},
            "instances":[]
        }))
        .unwrap();
        scripts.instances = (0..2)
            .map(|index| cyrus_assets::script::Instance {
                object_id: index,
                actor: "SCRIPTLESS".into(),
                object_type: cyrus_assets::script::PlacementType::MODEL,
                active: 1,
                model_name: String::new(),
                model_mode: 0,
                light_intensity: 0,
                light_radius: 0,
                light_rgb: [0; 3],
                texture: 0,
                map_position: [0; 3],
                angles: [0; 3],
            })
            .collect();
        scripts.content_id = scripts.content_identity().unwrap();
        let mut world = cyrus_script::script::ScriptWorld::prepare(&scripts, 1).unwrap();
        if navigation {
            world
                .prepare_navigation(&Animations {
                    version: 2,
                    world: 7,
                    metadata: serde_json::json!({"script_content_id":scripts.content_id,
                    "walk_node_maps":[{"node_count":1,"walk_nodes":[{"node_pos_x":0,"node_pos_y":0,"node_pos_z":0,"route_count":0,"routes":[]}]}]}),
                    sections: Default::default(),
                    models: Default::default(),
                    unsupported: Default::default(),
                })
                .unwrap();
        }
        let actor = world.id(0).unwrap();
        world
            .globals_mut()
            .dialogue_mut()
            .unwrap()
            .begin_line(actor, "Retained text".into(), Some(0), 100)
            .unwrap();
        world
    }

    #[test]
    fn maintenance_cleans_live_owners_only_after_the_threshold() {
        let mut game = maintenance_world(true);
        let first = game.id(0).unwrap();
        let second = game.id(1).unwrap();
        assert!(game.reserve_walk_node(first, 0, 0).unwrap());
        assert!(!game.reserve_walk_node(second, 0, 0).unwrap());
        let mut audio = World::new();
        audio.init_resource::<SoundEffects>();
        audio.init_resource::<crate::ScriptListener>();
        let mut channels = Channels::default();
        channels.samples.start(0, None, None).unwrap().unwrap();
        channels.samples.start(1, None, None).unwrap().unwrap();
        audio.insert_resource(channels);
        let mut cache = cyrus_assets::sound::DialogueCache::default();
        let slot = cache
            .load(*b"TEST", |_| {
                Ok(super::super::dialogue::DialogueClip {
                    entry: cyrus_assets::sound::DialogueEntry {
                        version: 1,
                        label: *b"TEST",
                        text: "Cached text".into(),
                        text_lifetime: 100,
                        voice: None,
                    },
                    audio: None,
                })
            })
            .unwrap();
        let mut timer = cyrus_script::script::SoundMaintenance::default();
        let mut state = bevy::ecs::system::SystemState::<ScriptSounds>::new(&mut audio);
        {
            let mut sounds = state.get_mut(&mut audio).unwrap();
            assert!(
                !sounds
                    .maintain_sound(&mut timer, 1400, &mut game, &mut cache)
                    .unwrap()
            );
            assert!(game.globals().dialogue().unwrap().waiting());
            assert!(cache.payload(slot).is_some());
            assert!(sounds.playing(0).unwrap() && sounds.playing(1).unwrap());
            assert!(
                sounds
                    .maintain_sound(&mut timer, 1, &mut game, &mut cache)
                    .unwrap()
            );
            assert!(!sounds.playing(0).unwrap() && !sounds.playing(1).unwrap());
        }
        assert!(!game.globals().dialogue().unwrap().waiting());
        assert!(cache.payload(slot).is_none());
        assert!(game.reserve_walk_node(second, 0, 0).unwrap());
        assert!(timer.reset().unwrap());
    }

    #[test]
    fn revisit_cleanup_stops_shared_samples_and_dialogue_without_clearing_walk_reservations() {
        let mut game = maintenance_world(true);
        let first = game.id(0).unwrap();
        let second = game.id(1).unwrap();
        assert!(game.reserve_walk_node(first, 0, 0).unwrap());
        let mut audio = World::new();
        audio.init_resource::<SoundEffects>();
        audio.init_resource::<crate::ScriptListener>();
        let mut channels = Channels::default();
        channels.samples.start(0, None, None).unwrap().unwrap();
        channels.samples.start(1, None, None).unwrap().unwrap();
        audio.insert_resource(channels);
        let mut cache = cyrus_assets::sound::DialogueCache::default();
        let slot = cache
            .load(*b"TEST", |_| {
                Ok(super::super::dialogue::DialogueClip {
                    entry: cyrus_assets::sound::DialogueEntry {
                        version: 1,
                        label: *b"TEST",
                        text: "Cached text".into(),
                        text_lifetime: 100,
                        voice: None,
                    },
                    audio: None,
                })
            })
            .unwrap();
        let mut timer = cyrus_script::script::SoundMaintenance::default();
        let mut state = bevy::ecs::system::SystemState::<ScriptSounds>::new(&mut audio);
        let mut sounds = state.get_mut(&mut audio).unwrap();
        timer
            .restore_world(
                &mut |stage| sounds.restore_service(stage, game.globals_mut(), &mut cache),
                || Ok(()),
            )
            .unwrap();
        assert!(cache.payload(slot).is_none());
        assert!(!game.globals().dialogue().unwrap().waiting());
        assert!(!sounds.playing(0).unwrap() && !sounds.playing(1).unwrap());
        assert!(!game.reserve_walk_node(second, 0, 0).unwrap());
        assert!(timer.reset().unwrap());
        assert!(
            !sounds
                .maintain_sound(&mut timer, 0, &mut game, &mut cache)
                .unwrap()
        );
        assert!(!timer.reset().unwrap());
    }

    #[test]
    fn maintenance_missing_navigation_retains_partial_failure() {
        let mut game = maintenance_world(false);
        let mut audio = World::new();
        audio.init_resource::<SoundEffects>();
        audio.init_resource::<crate::ScriptListener>();
        let mut channels = Channels::default();
        channels.samples.start(0, None, None).unwrap().unwrap();
        audio.insert_resource(channels);
        let mut cache = cyrus_assets::sound::DialogueCache::default();
        let mut timer = cyrus_script::script::SoundMaintenance::default();
        let mut state = bevy::ecs::system::SystemState::<ScriptSounds>::new(&mut audio);
        let mut sounds = state.get_mut(&mut audio).unwrap();
        let error = sounds
            .maintain_sound(&mut timer, 1401, &mut game, &mut cache)
            .unwrap_err()
            .to_string();
        assert!(error.contains("ClearNodeReservations: walk-node navigation not prepared"));
        assert!(!game.globals().dialogue().unwrap().waiting());
        assert!(!sounds.playing(0).unwrap());
        assert!(timer.reset().is_err());
        assert_eq!(
            sounds
                .maintain_sound(&mut timer, 0, &mut game, &mut cache)
                .unwrap_err()
                .to_string(),
            error
        );
    }

    fn check_reset_cancels_deferred_starts(restoring: bool) {
        let mut game = maintenance_world(true);
        let owner = Owner::Script {
            generation: 1,
            index: 0,
        };
        let mut audio = World::new();
        audio.init_resource::<SoundEffects>();
        audio.init_resource::<crate::ScriptListener>();
        let pending = vec![
            PendingCue::Flat(None, (0, 0, 0)),
            PendingCue::Positional(
                owner,
                PositionalCue {
                    effect: 1,
                    volume: 0,
                    rate_offset_hz: 0,
                    position: [0; 3],
                    start_index: None,
                },
            ),
        ];
        let mut channels = Channels {
            pending,
            ..Default::default()
        };
        channels
            .samples
            .start(0, Some(owner), Some(0))
            .unwrap()
            .unwrap();
        audio.insert_resource(channels);
        let mut cache = cyrus_assets::sound::DialogueCache::default();
        let mut timer = cyrus_script::script::SoundMaintenance::default();
        let mut state = bevy::ecs::system::SystemState::<ScriptSounds>::new(&mut audio);
        {
            let mut sounds = state.get_mut(&mut audio).unwrap();
            if restoring {
                timer
                    .restore_world(
                        &mut |stage| sounds.restore_service(stage, game.globals_mut(), &mut cache),
                        || Ok(()),
                    )
                    .unwrap();
            } else {
                assert!(
                    !sounds
                        .maintain_sound(&mut timer, 1400, &mut game, &mut cache)
                        .unwrap()
                );
                assert!(sounds.playing(0).unwrap());
                assert_eq!(sounds.frame.channels.pending.len(), 2);
                assert!(
                    sounds
                        .maintain_sound(&mut timer, 1, &mut game, &mut cache)
                        .unwrap()
                );
            }
            assert!(!sounds.playing(0).unwrap());
        }
        state.apply(&mut audio);
        assert!(
            audio.resource::<Channels>().pending.is_empty(),
            "reset must cancel starts waiting for the browser bank, restoring={restoring}"
        );
        audio
            .resource_mut::<Channels>()
            .pending
            .push(PendingCue::Flat(None, (1, 0, 0)));
        {
            let mut sounds = state.get_mut(&mut audio).unwrap();
            assert!(
                !sounds
                    .maintain_sound(&mut timer, 0, &mut game, &mut cache)
                    .unwrap()
            );
        }
        state.apply(&mut audio);
        assert_eq!(
            audio.resource::<Channels>().pending.len(),
            1,
            "a later start must survive a non-reset update"
        );
    }

    #[test]
    fn periodic_reset_cancels_deferred_starts() {
        check_reset_cancels_deferred_starts(false);
    }

    #[test]
    fn world_restore_cancels_deferred_starts() {
        check_reset_cancels_deferred_starts(true);
    }

    #[derive(Resource, Default)]
    struct Observation {
        before: bool,
        after: bool,
        invalid_status: bool,
        invalid_stop: bool,
    }

    fn stop_dialogue(mut sounds: ScriptSounds, mut observation: ResMut<Observation>) {
        observation.before = sounds.playing(0).unwrap();
        sounds.stop(0).unwrap();
        observation.after = sounds.playing(0).unwrap();
        observation.invalid_status = sounds.playing(16).is_err();
        observation.invalid_stop = sounds.stop(16).is_err();
    }

    #[test]
    fn dialogue_feedback_stops_the_shared_slot_before_deferred_commands() {
        let mut world = World::new();
        world.init_resource::<SoundEffects>();
        world.init_resource::<crate::ScriptListener>();
        world.init_resource::<Observation>();
        let mut channels = Channels::default();
        assert_eq!(
            channels.samples.start(0, None, None).unwrap().unwrap().slot,
            0
        );
        world.insert_resource(channels);
        world.run_system_cached(stop_dialogue).unwrap();
        let observation = world.resource::<Observation>();
        assert!(observation.before);
        assert!(!observation.after);
        assert!(observation.invalid_status && observation.invalid_stop);
        assert_eq!(world.resource::<Channels>().samples.status(Some(0)), 2);
    }
    fn dialogue_playback(mut sounds: ScriptSounds) {
        let speaker = cyrus_script::script::ScriptActorId {
            generation: 7,
            index: 2,
        };
        let mut reads = Vec::new();
        sounds.with_dialogue_playback(
            &mut |actor| {
                reads.push(actor);
                anyhow::ensure!(actor == speaker, "expired dialogue speaker");
                Ok([256, 0, 16_777_215])
            },
            |playback| {
                assert!(playback.sample_playing(0).unwrap());
                assert!(
                    playback
                        .refresh_volume(speaker, 0)
                        .unwrap_err()
                        .to_string()
                        .contains("playback transport unavailable")
                );
                assert!(
                    playback
                        .refresh_volume(
                            cyrus_script::script::ScriptActorId {
                                generation: 6,
                                index: 2,
                            },
                            0
                        )
                        .is_err()
                );
                playback.present_line(0, "selected by game").unwrap();
                playback.stop_sample(0).unwrap();
                assert!(!playback.sample_playing(0).unwrap());
                assert!(playback.stop_sample(16).is_err());
            },
        );
        assert_eq!(reads.len(), 2);
    }

    #[test]
    fn dialogue_playback_resolves_logical_speaker_and_stops_shared_sample() {
        let mut world = World::new();
        world.init_resource::<SoundEffects>();
        world.init_resource::<crate::ScriptListener>();
        world.insert_resource(SoundSettings::parse("[system]\nsound_distance=64\n"));
        world.insert_resource(crate::AudioListener(GlobalTransform::default()));
        let mut channels = Channels::default();
        channels.samples.start(0, None, None).unwrap().unwrap();
        world.insert_resource(channels);
        world.run_system_cached(dialogue_playback).unwrap();
        assert_eq!(world.resource::<Channels>().samples.status(Some(0)), 2);
    }

    #[derive(Resource, Default)]
    struct AmbientRtxRuns(Vec<anyhow::Result<bool>>);

    fn ambient_rtx_runs(mut sounds: ScriptSounds, mut runs: ResMut<AmbientRtxRuns>) {
        runs.0.push(sounds.update_ambient_rtx(16, [0; 3], 0, false));
        runs.0.push(sounds.update_ambient_rtx(0, [0; 3], 0, true));
        runs.0.push(sounds.update_ambient_rtx(0, [0; 3], 0, false));
    }

    #[test]
    fn ambient_rtx_stops_a_killed_receivers_clip_and_ends_once_it_has_finished() {
        let mut world = World::new();
        world.init_resource::<SoundEffects>();
        world.init_resource::<crate::ScriptListener>();
        world.init_resource::<AmbientRtxRuns>();
        world.insert_resource(SoundSettings::parse("[system]\nsound_distance=64\n"));
        world.insert_resource(crate::AudioListener(GlobalTransform::default()));
        let mut channels = Channels::default();
        channels.samples.start(0, None, None).unwrap().unwrap();
        world.insert_resource(channels);
        world.run_system_cached(ambient_rtx_runs).unwrap();
        let runs = &world.resource::<AmbientRtxRuns>().0;
        assert!(runs[0].is_err(), "slot 16 is outside the sixteen channels");
        assert!(
            !runs[1].as_ref().unwrap(),
            "a killed receiver ends the task"
        );
        assert!(!runs[2].as_ref().unwrap(), "a finished clip ends the task");
        assert_eq!(world.resource::<Channels>().samples.status(Some(0)), 2);
    }

    #[derive(Resource)]
    struct LoadedDialogue(super::super::dialogue::DialogueClip);
    #[derive(Resource, Default)]
    struct Starts(Vec<anyhow::Result<super::super::dialogue::DialogueStart>>);

    fn start_line(mut sounds: ScriptSounds, clip: Res<LoadedDialogue>, mut starts: ResMut<Starts>) {
        starts.0.push(sounds.start_dialogue(&clip.0));
    }

    fn refresh_line(mut sounds: ScriptSounds) {
        sounds.refresh_dialogue(0, [256, 0, 16_777_215]).unwrap();
        assert!(sounds.refresh_dialogue(16, [0; 3]).is_err());
    }

    #[test]
    fn public_animation_play_waits_for_bank_admission() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), SoundPlugin));
        app.insert_resource(crate::SoundBankHandle(Handle::default()));
        app.insert_resource(SoundSettings::parse("[system]\nsound_distance=64\n"));
        app.insert_resource(crate::AudioListener(GlobalTransform::default()));
        let actor = app.world_mut().spawn(GlobalTransform::default()).id();
        app.world_mut().write_message(SoundCue::Animation {
            actor,
            sound: AnimationSound::Play {
                effect: 0,
                rate_offset_hz: 0,
            },
            surface: Some(cyrus_assets::surface::Surface::UNKNOWN),
            position: Some([0; 3]),
        });
        app.update();
        assert_eq!(
            app.world().resource::<Channels>().pending.len(),
            1,
            "an authored animation command must survive unavailable bank metadata"
        );
        assert!(app.world().resource::<Channels>().playing.is_empty());
    }

    fn ambient_admission_poll(
        In(request): In<cyrus_world::sound::AmbientSoundRequest>,
        mut sounds: ScriptSounds,
    ) -> cyrus_world::sound::AmbientSoundUpdate {
        sounds.with_driver(Some(request.generation), |driver, _| {
            driver.publish_listener(Some(cyrus_world::sound::ListenerPose {
                position: [0; 3],
                yaw: 0,
            }));
            driver.update(request).unwrap()
        })
    }

    #[test]
    fn ambient_start_waits_for_bank_admission_without_replaying_polls() {
        let (mut app, _) = pending_animation_app();
        let request = cyrus_world::sound::AmbientSoundRequest {
            generation: 1,
            actor_index: 2,
            channel: None,
            effect: 0,
            volume: 0,
            rate_offset_hz: 0,
            position: [0; 3],
            object_update_excluded: false,
        };
        for _ in 0..3 {
            let update = app
                .world_mut()
                .run_system_cached_with(ambient_admission_poll, request)
                .unwrap();
            assert!(update.active);
            assert_eq!(
                update.channel, None,
                "pending ambient poll used the previous bank"
            );
        }
        app.world_mut().remove_resource::<crate::SoundBankHandle>();
        let update = app
            .world_mut()
            .run_system_cached_with(ambient_admission_poll, request)
            .unwrap();
        assert!(update.active);
        assert!(update.channel.is_some());
        let continued = app
            .world_mut()
            .run_system_cached_with(
                ambient_admission_poll,
                cyrus_world::sound::AmbientSoundRequest {
                    channel: update.channel,
                    ..request
                },
            )
            .unwrap();
        assert_eq!(continued.channel, update.channel);
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<PlayingSound>>()
                .iter(app.world())
                .count(),
            1
        );
        assert!(app.world().resource::<Channels>().pending.is_empty());

        // A replacement bank must not freeze an admitted decoder's live controls.
        app.insert_resource(crate::SoundBankHandle(Handle::default()));
        let slot = update.channel.unwrap();
        let token = app
            .world()
            .resource::<Channels>()
            .samples
            .current(slot)
            .unwrap()
            .token;
        let gains = app.world().resource::<Channels>().playing[&token]
            .gains
            .clone()
            .unwrap();
        let before = gains.snapshot();
        let moved = app
            .world_mut()
            .run_system_cached_with(
                ambient_admission_poll,
                cyrus_world::sound::AmbientSoundRequest {
                    channel: Some(slot),
                    position: [512 * 256, 0, 512 * 256],
                    ..request
                },
            )
            .unwrap();
        assert_eq!(moved.channel, Some(slot));
        assert_ne!(gains.snapshot(), before);
        let stopped = app
            .world_mut()
            .run_system_cached_with(
                ambient_admission_poll,
                cyrus_world::sound::AmbientSoundRequest {
                    channel: Some(slot),
                    object_update_excluded: true,
                    ..request
                },
            )
            .unwrap();
        assert!(!stopped.active);
        assert!(app.world().resource::<Channels>().playing.is_empty());
        let out_of_range = app
            .world_mut()
            .run_system_cached_with(
                ambient_admission_poll,
                cyrus_world::sound::AmbientSoundRequest {
                    position: [100_000 * 256, 0, 0],
                    ..request
                },
            )
            .unwrap();
        assert!(!out_of_range.active);
        assert!(out_of_range.channel.is_none());
    }

    fn pending_animation_app() -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<Assets<AudioSource>>()
            .init_resource::<Assets<Panned>>();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), SoundPlugin));
        app.insert_resource(crate::SoundBankHandle(Handle::default()));
        app.insert_resource(SoundSettings::parse("[system]\nsound_distance=64\n"));
        app.insert_resource(crate::AudioListener(GlobalTransform::default()));
        let source = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: cyrus_assets::audio::pcm_wav(
                    rgpre::import::sfx::AudioType::Mono16,
                    11025,
                    &[0, 64, 0, 64],
                )
                .unwrap()
                .into(),
            });
        app.world_mut().resource_mut::<SoundEffects>().0 = vec![Some(Effect {
            bits_per_sample: 16,
            audio: source,
            repetitions: SampleRepetitions::FOREVER,
            base_volume: 127,
            sample_rate: 11025,
        })];
        let actor = app.world_mut().spawn(GlobalTransform::default()).id();
        (app, actor)
    }
    fn animation_command(app: &mut App, actor: Entity, sound: AnimationSound) {
        app.world_mut().write_message(SoundCue::Animation {
            actor,
            sound,
            surface: Some(cyrus_assets::surface::Surface::UNKNOWN),
            position: Some([0; 3]),
        });
        app.update();
    }
    #[test]
    fn completed_animation_sample_cannot_stop_a_later_slot_occupant() {
        let (mut app, actor) = pending_animation_app();
        app.world_mut().remove_resource::<crate::SoundBankHandle>();
        app.world_mut()
            .entity_mut(actor)
            .insert(cyrus_world::sound::PlayerAnimationSource);
        animation_command(
            &mut app,
            actor,
            AnimationSound::Play {
                effect: 0,
                rate_offset_hz: 0,
            },
        );
        let sound = app
            .world()
            .resource::<Channels>()
            .playing
            .values()
            .next()
            .unwrap()
            .sound;
        // The backend despawns a completed one-shot before the next ordinary drain.
        app.world_mut().despawn(sound);
        animation_command(&mut app, actor, AnimationSound::CheckSample);
        let replacement = app
            .world_mut()
            .spawn((
                GlobalTransform::default(),
                cyrus_world::sound::PlayerAnimationSource,
            ))
            .id();
        animation_command(
            &mut app,
            replacement,
            AnimationSound::Play {
                effect: 0,
                rate_offset_hz: 0,
            },
        );
        animation_command(&mut app, actor, AnimationSound::Stop);
        assert_eq!(
            app.world().resource::<Channels>().playing.len(),
            1,
            "EndAnimation stopped the new owner of a completed sample slot"
        );
        assert!(
            !app.world()
                .resource::<Channels>()
                .animation
                .contains_key(&actor)
        );
    }

    #[test]
    fn pending_animation_stop_cancels_only_the_remembered_start() {
        let (mut app, actor) = pending_animation_app();
        for _ in 0..2 {
            animation_command(
                &mut app,
                actor,
                AnimationSound::Play {
                    effect: 0,
                    rate_offset_hz: 0,
                },
            );
        }
        animation_command(&mut app, actor, AnimationSound::Stop);
        assert_eq!(app.world().resource::<Channels>().pending.len(), 1);
        app.world_mut().remove_resource::<crate::SoundBankHandle>();
        app.update();
        assert_eq!(app.world().resource::<Channels>().playing.len(), 1);
        assert!(
            !app.world()
                .resource::<Channels>()
                .animation
                .contains_key(&actor)
        );
        app.update();
        assert_eq!(app.world().resource::<Channels>().playing.len(), 1);
    }
    #[test]
    fn pending_animation_forget_preserves_playback_without_a_stop_handle() {
        let (mut app, actor) = pending_animation_app();
        animation_command(
            &mut app,
            actor,
            AnimationSound::Play {
                effect: 0,
                rate_offset_hz: 0,
            },
        );
        animation_command(&mut app, actor, AnimationSound::Forget);
        animation_command(&mut app, actor, AnimationSound::Stop);
        app.world_mut().remove_resource::<crate::SoundBankHandle>();
        app.update();
        assert_eq!(app.world().resource::<Channels>().playing.len(), 1);
        assert!(
            !app.world()
                .resource::<Channels>()
                .animation
                .contains_key(&actor)
        );
    }
    #[test]
    fn pending_animation_does_not_transfer_to_a_recreated_entity() {
        let (mut app, actor) = pending_animation_app();
        animation_command(
            &mut app,
            actor,
            AnimationSound::Play {
                effect: 0,
                rate_offset_hz: 0,
            },
        );
        app.world_mut().despawn(actor);
        let replacement = app.world_mut().spawn(GlobalTransform::default()).id();
        animation_command(
            &mut app,
            replacement,
            AnimationSound::Play {
                effect: 0,
                rate_offset_hz: 0,
            },
        );
        app.world_mut().remove_resource::<crate::SoundBankHandle>();
        app.update();
        let channels = app.world().resource::<Channels>();
        assert_eq!(channels.playing.len(), 1);
        assert!(channels.animation.contains_key(&replacement));
        assert!(!channels.animation.contains_key(&actor));
    }

    #[test]
    fn script_ownership_scopes_cue_admission_and_retirement() {
        for (registry, expected) in [(false, vec![1, 2]), (true, vec![])] {
            let mut app = App::new();
            app.insert_resource(crate::SoundBankHandle(Handle::default()));
            app.add_plugins((MinimalPlugins, AssetPlugin::default(), SoundPlugin));
            if registry {
                app.init_resource::<cyrus_script::script::ScriptActors>();
            }
            app.update();
            for generation in [1, 2] {
                app.world_mut().write_message(SoundCue::Script {
                    generation,
                    index: 0,
                    sound: ScriptSound::Flat {
                        effect: 0,
                        volume: 0,
                        rate_offset_hz: 0,
                    },
                });
            }
            app.update();
            let generations = |app: &App| {
                app.world()
                    .resource::<Channels>()
                    .pending
                    .iter()
                    .filter_map(|cue| match cue.owner() {
                        Some(Owner::Script { generation, .. }) => Some(generation),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(generations(&app), expected);
            let mut actors = cyrus_script::script::ScriptActors::default();
            actors.current = Some(maintenance_world(false));
            app.insert_resource(actors);
            for generation in [1, 2] {
                app.world_mut().write_message(SoundCue::Script {
                    generation,
                    index: 0,
                    sound: ScriptSound::Flat {
                        effect: 1,
                        volume: 0,
                        rate_offset_hz: 0,
                    },
                });
            }
            app.update();
            assert!(generations(&app).iter().all(|generation| *generation == 1));
            assert_eq!(generations(&app).len(), if registry { 1 } else { 2 });
        }
    }

    #[test]
    fn queued_script_stops_preserve_other_owners_and_effects() {
        let mut app = App::new();
        app.insert_resource(crate::SoundBankHandle(Handle::default()));
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), SoundPlugin));
        let mut actors = cyrus_script::script::ScriptActors::default();
        actors.current = Some(maintenance_world(false));
        app.insert_resource(actors);
        app.update();
        let first = Owner::Script {
            generation: 1,
            index: 0,
        };
        let second = Owner::Script {
            generation: 1,
            index: 1,
        };
        app.world_mut().resource_mut::<Channels>().pending = vec![
            PendingCue::Flat(Some(first), (0, 0, 0)),
            PendingCue::Flat(Some(first), (1, 0, 0)),
            PendingCue::Flat(Some(second), (0, 0, 0)),
            PendingCue::Flat(None, (0, 0, 0)),
        ];
        for (sound, remaining) in [
            (
                ScriptSound::StopEffect {
                    effect: 0,
                    owned: true,
                },
                3,
            ),
            (ScriptSound::StopOwned, 2),
            (
                ScriptSound::StopEffect {
                    effect: 0,
                    owned: false,
                },
                0,
            ),
        ] {
            app.world_mut().write_message(SoundCue::Script {
                generation: 1,
                index: 0,
                sound,
            });
            app.update();
            let pending = &app.world().resource::<Channels>().pending;
            assert_eq!(pending.len(), remaining);
            if remaining == 3 {
                assert!(pending[0].owner() == Some(first));
                assert_eq!(pending[0].effect(), Some(1));
            }
            if remaining >= 2 {
                assert!(pending[pending.len() - 2].owner() == Some(second));
                assert!(pending[pending.len() - 1].owner().is_none());
            }
        }
    }

    #[test]
    fn dialogue_voice_uses_shared_slots_and_text_fallback_without_stealing() {
        use cyrus_assets::sound::{DialogueEntry, DialogueVoice};
        let mut world = World::new();
        world.init_resource::<SoundEffects>();
        world.init_resource::<crate::ScriptListener>();
        world.init_resource::<Channels>();
        world.init_resource::<Starts>();
        world.insert_resource(SoundSettings::parse(""));
        let mut sources = Assets::<AudioSource>::default();
        let audio = sources.add(AudioSource {
            bytes: cyrus_assets::audio::pcm_wav(
                rgpre::import::sfx::AudioType::Mono16,
                11025,
                &[0, 64, 0, 64],
            )
            .unwrap()
            .into(),
        });
        world.insert_resource(sources);
        world.init_resource::<Assets<Panned>>();
        world.insert_resource(LoadedDialogue(super::super::dialogue::DialogueClip {
            entry: DialogueEntry {
                version: 1,
                label: *b"TEST",
                text: "Hi".into(),
                text_lifetime: 30,
                voice: Some(DialogueVoice {
                    audio: "dialogue/54455354.wav".into(),
                    base_volume: 113,
                    sample_rate: 11025,
                    channels: 1,
                    bits_per_sample: 16,
                    loop_flag: 0,
                    loop_offset: 0,
                    loop_end: 0,
                    lifetime: 128,
                }),
            },
            audio: Some(audio),
        }));
        world.resource_mut::<Channels>().start = 15;
        world.run_system_cached(start_line).unwrap();
        assert_eq!(
            world.resource::<Starts>().0[0].as_ref().unwrap(),
            &super::super::dialogue::DialogueStart {
                sample: Some(0),
                lifetime: 128
            }
        );
        let channels = world.resource::<Channels>();
        assert_eq!(channels.start, 6);
        assert_eq!(channels.samples.status(Some(0)), 4);
        let channel = channels.playing.values().next().unwrap();
        let scale = channel.gains.as_ref().unwrap().snapshot();
        assert_eq!(
            [scale.apply(0.5, 0), scale.apply(0.5, 1)],
            [113.0 / 256.0; 2]
        );
        assert!(
            world
                .resource_mut::<Channels>()
                .samples
                .stop_matching(
                    Some(Owner::Script {
                        generation: 7,
                        index: 2
                    }),
                    None
                )
                .is_empty()
        );
        assert_eq!(world.resource::<Channels>().samples.status(Some(0)), 4);
        world.resource_mut::<SoundSettings>().sound_distance = Some(20);
        world.insert_resource(crate::AudioListener(GlobalTransform::IDENTITY));
        world.run_system_cached(refresh_line).unwrap();
        let scale = world
            .resource::<Channels>()
            .playing
            .values()
            .next()
            .unwrap()
            .gains
            .as_ref()
            .unwrap()
            .snapshot();
        assert_eq!([scale.apply(0.5, 0), scale.apply(0.5, 1)], [0.5; 2]);
        world.resource_mut::<SoundSettings>().speech = false;
        world.run_system_cached(start_line).unwrap();
        assert_eq!(
            world.resource::<Starts>().0[1].as_ref().unwrap(),
            &super::super::dialogue::DialogueStart {
                sample: Some(1),
                lifetime: 128
            }
        );
        assert_eq!(world.resource::<Channels>().samples.status(Some(1)), 4);
        for _ in 2..16 {
            world
                .resource_mut::<Channels>()
                .samples
                .start(0, None, None)
                .unwrap()
                .unwrap();
        }
        world.run_system_cached(start_line).unwrap();
        assert_eq!(
            world.resource::<Starts>().0[2].as_ref().unwrap(),
            &super::super::dialogue::DialogueStart {
                sample: None,
                lifetime: 30
            }
        );
        assert_eq!(world.resource::<Channels>().playing.len(), 2);
        world.resource_mut::<LoadedDialogue>().0.audio = None;
        world.run_system_cached(start_line).unwrap();
        assert!(
            world.resource::<Starts>().0[3]
                .as_ref()
                .unwrap_err()
                .to_string()
                .contains("dependency absent")
        );
        world.resource_mut::<SoundSettings>().speech = true;
        world.run_system_cached(start_line).unwrap();
        assert!(
            world.resource::<Starts>().0[4]
                .as_ref()
                .unwrap_err()
                .to_string()
                .contains("dependency absent")
        );
        assert_eq!(world.resource::<Channels>().playing.len(), 2);
    }
    fn dialogue_test_hud() -> cyrus_assets::hud::HudAsset {
        serde_json::from_value(serde_json::json!({
            "labels": {}, "candle_mode": 0, "candle": [0,0], "candle_size": [0,0],
            "pickup": [0,0], "prompt": [0,0], "override_ticks": 0,
            "compass": [0,0], "compass_size": [0,0], "world_compass": {},
            "powerup_slots": [[0,0],[0,0]], "powerup_sizes": [],
            "logbook": [0,0], "logbook_size": [0,0], "walk_mode": false,
            "auto_defend": false, "notices": [["",""],["",""]], "inventory": {}, "inventory_screen": [[0,0],[0,0],[0,0]], "start_items": [], "items": [],
            "selected": null, "bindings": [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],
            "font": {"start": 0, "line_height": 0, "glyphs": [], "palette": []},
            "text_style": [255,255], "player_text_style": [255,97], "used_text_style": [128,100]
        }))
        .unwrap()
    }

    fn cached_line(mut sounds: ScriptSounds, clip: Res<LoadedDialogue>) {
        let hud = dialogue_test_hud();
        let mut cache = cyrus_assets::sound::DialogueCache::default();
        sounds.with_dialogue_source(&mut cache, &hud, &mut |_| Ok(Poll::Pending), |source| {
            let player = cyrus_script::script::ScriptActorId {
                generation: 2,
                index: 8,
            };
            assert!(matches!(
                source.player_line(*b"TEST", player, 150).unwrap(),
                Poll::Pending
            ));
        });
        assert!(
            cache.payload(0).is_none(),
            "pending preparation must not occupy a cache slot"
        );
        assert_eq!(
            sounds.frame.channels.samples.status(Some(0)),
            2,
            "pending preparation must not start a voice"
        );
        let mut reads = 0;
        let mut read = |label| {
            reads += 1;
            assert_eq!(label, *b"TEST");
            Ok(Poll::Ready(clip.0.clone()))
        };
        sounds.with_dialogue_source(&mut cache, &hud, &mut read, |source| {
            let player = cyrus_script::script::ScriptActorId {
                generation: 2,
                index: 8,
            };
            for _ in 0..2 {
                let Poll::Ready(Some(line)) = source.player_line(*b"TEST", player, 150).unwrap()
                else {
                    panic!("prepared line must be ready")
                };
                assert_eq!(line.text, "Hi");
                assert_eq!(line.sample, Some(0));
                assert_eq!(line.lifetime, 128);
            }
        });
        assert_eq!(reads, 1);
        assert_eq!(cache.sample(0), Some(0));
        cache.reset(&mut sounds).unwrap();
        assert!(cache.payload(0).is_none());
    }

    fn taunt_cache_restart(mut sounds: ScriptSounds, clip: Res<LoadedDialogue>) {
        let mut cache = cyrus_assets::sound::DialogueCache::default();
        let hud = dialogue_test_hud();
        let (index, first) =
            sounds.with_combat_taunt_playback(&mut cache, &clip.0, Some(&hud), |source| {
                source.prepare(*b"TEST", true, Some(150)).unwrap();
                let index = source.load(*b"TEST").unwrap();
                let line = source.present(index, true, Some(150)).unwrap();
                (index, line)
            });
        assert_eq!(
            (first.text.as_str(), first.sample, first.lifetime),
            ("Hi", Some(0), 128)
        );
        assert_eq!(sounds.frame.channels.samples.status(Some(0)), 4);
        let first_entity = sounds.frame.channels.playing.values().next().unwrap().sound;
        let mut retained = Some(index);
        let mut invalid = clip.0.clone();
        invalid.audio = None;
        sounds.with_combat_taunt_playback(&mut cache, &invalid, Some(&hud), |source| {
            assert!(source.prepare(*b"TEST", true, Some(150)).is_err());
        });
        assert_eq!(cache.sample(index), Some(0));
        assert_eq!(sounds.frame.channels.samples.status(Some(0)), 4);
        let (next, second) =
            sounds.with_combat_taunt_playback(&mut cache, &clip.0, None, |source| {
                source.prepare(*b"TEST", true, None).unwrap();
                source.release(&mut retained).unwrap();
                assert_eq!(retained, None);
                let next = source.load(*b"TEST").unwrap();
                (next, source.present(next, true, None).unwrap())
            });
        assert_eq!(
            (second.text.as_str(), second.sample, second.lifetime),
            ("", Some(0), 128)
        );
        assert_eq!(sounds.frame.channels.samples.status(Some(0)), 4);
        assert_ne!(
            sounds.frame.channels.playing.values().next().unwrap().sound,
            first_entity
        );
        assert_eq!(cache.sample(next), Some(0));
        // A cache hit restarts even without a retained previous actor reference.
        let unvoiced =
            sounds.with_combat_taunt_playback(&mut cache, &clip.0, Some(&hud), |source| {
                source.prepare(*b"TEST", false, Some(150)).unwrap();
                let reused = source.load(*b"TEST").unwrap();
                assert_eq!(reused, next);
                source.present(reused, false, Some(150)).unwrap()
            });
        assert_eq!(
            (unvoiced.text.as_str(), unvoiced.sample, unvoiced.lifetime),
            ("Hi", None, 30)
        );
        assert_eq!(sounds.frame.channels.samples.status(Some(0)), 2);
        assert_eq!(cache.sample(next), None);
    }

    fn catalogue_taunt(mut sounds: ScriptSounds, clip: Res<LoadedDialogue>) {
        let hud = dialogue_test_hud();
        let mut cache = cyrus_assets::sound::DialogueCache::default();
        let mut retained = None;
        sounds.with_combat_taunt_source(
            &mut cache,
            std::slice::from_ref(&clip.0),
            Some(&hud),
            |source| {
                source
                    .with_playback(&mut |playback| {
                        playback.prepare(*b"TEST", true, Some(150))?;
                        let index = playback.load(*b"TEST")?;
                        let line = playback.present(index, true, Some(150))?;
                        assert_eq!((line.text.as_str(), line.sample), ("Hi", Some(0)));
                        retained = Some(index);
                        Ok(())
                    })
                    .unwrap();
            },
        );
        let entity = sounds.frame.channels.playing.values().next().unwrap().sound;
        sounds.with_combat_taunt_source(&mut cache, &[], Some(&hud), |source| {
            assert!(
                source
                    .with_playback(&mut |playback| {
                        playback.prepare(*b"MISS", true, Some(150))?;
                        playback.release(&mut retained)
                    })
                    .is_err()
            );
        });
        assert!(retained.is_some());
        assert_eq!(sounds.frame.channels.samples.status(Some(0)), 4);
        assert_eq!(
            sounds.frame.channels.playing.values().next().unwrap().sound,
            entity
        );
        let mut other = clip.0.clone();
        other.entry.label = *b"NEXT";
        other.entry.text = "Next".into();
        sounds.with_combat_taunt_source(
            &mut cache,
            &[clip.0.clone(), other],
            Some(&hud),
            |source| {
                source
                    .with_playback(&mut |playback| {
                        playback.prepare(*b"NEXT", false, Some(150))?;
                        playback.release(&mut retained)?;
                        let index = playback.load(*b"NEXT")?;
                        let line = playback.present(index, false, Some(150))?;
                        assert_eq!((line.text.as_str(), line.sample), ("Next", None));
                        Ok(())
                    })
                    .unwrap();
            },
        );
    }

    #[test]
    fn combat_catalogue_selects_prepared_label_and_rejects_missing_before_release() {
        let mut world = dialogue_test_world();
        world.run_system_cached(catalogue_taunt).unwrap();
        assert!(world.resource::<Channels>().playing.is_empty());
    }

    fn shared_taunt_dialogue(mut sounds: ScriptSounds, clip: Res<LoadedDialogue>) {
        use cyrus_script::script::{CombatTauntSource, DialogueSource, ScriptActorId};
        let hud = dialogue_test_hud();
        let mut cache = cyrus_assets::sound::DialogueCache::default();
        let mut read = |_| anyhow::bail!("prepared dialogue must not request another load");
        let source = CachedDialogueSource {
            state: RefCell::new((&mut sounds, &mut cache, &mut read)),
            hud: &hud,
            prepared_clips: std::slice::from_ref(&clip.0),
        };
        let Poll::Ready(Some(line)) = source
            .player_line(
                *b"TEST",
                ScriptActorId {
                    generation: 1,
                    index: 0,
                },
                150,
            )
            .unwrap()
        else {
            panic!("prefetched dialogue must be admitted synchronously");
        };
        assert_eq!(
            (line.text.as_str(), line.sample, line.lifetime),
            ("Hi", Some(0), 128)
        );
        source
            .with_playback(&mut |playback| {
                playback.prepare(*b"TEST", true, Some(150))?;
                let index = playback.load(*b"TEST")?;
                let first = playback.present(index, true, Some(150))?;
                assert_eq!(first.sample, Some(0));
                // Nested host work shares the cache while the taunt invocation remains alive.
                let Poll::Ready(Some(line)) = source.player_line(
                    *b"TEST",
                    ScriptActorId {
                        generation: 1,
                        index: 0,
                    },
                    150,
                )?
                else {
                    panic!("prepared dialogue must be ready")
                };
                assert_eq!((line.text.as_str(), line.sample), ("Hi", Some(0)));
                let mut retained = Some(index);
                playback.release(&mut retained)?;
                assert_eq!(retained, None);
                assert_eq!(
                    source
                        .state
                        .borrow()
                        .0
                        .frame
                        .channels
                        .samples
                        .status(Some(0)),
                    2
                );
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn ordinary_taunt_and_nested_dialogue_share_cache_without_holding_a_borrow() {
        let mut world = dialogue_test_world();
        world.run_system_cached(shared_taunt_dialogue).unwrap();
        assert!(world.resource::<Channels>().playing.is_empty());
    }

    fn dialogue_test_world() -> World {
        use cyrus_assets::sound::{DialogueEntry, DialogueVoice};
        let mut world = World::new();
        world.init_resource::<SoundEffects>();
        world.init_resource::<crate::ScriptListener>();
        world.init_resource::<Channels>();
        world.insert_resource(SoundSettings::parse(""));
        let mut sources = Assets::<AudioSource>::default();
        let audio = sources.add(AudioSource {
            bytes: cyrus_assets::audio::pcm_wav(
                rgpre::import::sfx::AudioType::Mono16,
                11025,
                &[0, 64, 0, 64],
            )
            .unwrap()
            .into(),
        });
        world.insert_resource(sources);
        world.init_resource::<Assets<Panned>>();
        world.insert_resource(LoadedDialogue(super::super::dialogue::DialogueClip {
            entry: DialogueEntry {
                version: 1,
                label: *b"TEST",
                text: "Hi".into(),
                text_lifetime: 30,
                voice: Some(DialogueVoice {
                    audio: "dialogue/54455354.wav".into(),
                    base_volume: 100,
                    sample_rate: 11025,
                    channels: 1,
                    bits_per_sample: 16,
                    loop_flag: 0,
                    loop_offset: 0,
                    loop_end: 0,
                    lifetime: 128,
                }),
            },
            audio: Some(audio),
        }));
        world
    }

    #[test]
    fn combat_taunt_restarts_cached_voice_and_preflights_before_releasing() {
        let mut world = dialogue_test_world();
        world.run_system_cached(taunt_cache_restart).unwrap();
        assert!(world.resource::<Channels>().playing.is_empty());
    }

    #[test]
    fn dialogue_source_reuses_prepared_entry_and_sample_then_resets_shared_slot() {
        let mut world = dialogue_test_world();
        world.resource_mut::<SoundSettings>().speech = false;
        world.run_system_cached(cached_line).unwrap();
        let channels = world.resource::<Channels>();
        assert_eq!(channels.samples.status(Some(0)), 2);
        assert!(channels.playing.is_empty());
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
/// Opaque retained dialogue service checkpoint, separate from logical text records.
pub struct RuntimeDialogueSnapshot {
    /// Shared torch sample slot. Documents written before this field existed
    /// restore with no torch owner.
    #[serde(default)]
    torch_channel: Option<u8>,
    ordinary_completed: bool,
    generation: Option<u64>,
    hud_bound: bool,
    cache: cyrus_assets::sound::DialogueCacheSnapshot<super::dialogue::DialogueClipSnapshot>,
    preparation: super::dialogue::DialoguePreparationSnapshot,
    #[serde(rename = "taunts")]
    prepared_clips: Vec<super::dialogue::DialogueClipSnapshot>,
}

/// Prepared installed dialogue assets. Construction never requests or loads assets.
pub struct RestoredDialogueAssets<'a> {
    pub server: &'a AssetServer,
    pub audio_sources: &'a Assets<AudioSource>,
    pub loaded: &'a Assets<super::dialogue::DialogueClip>,
    pub clips: &'a std::collections::BTreeMap<[u8; 4], super::dialogue::DialogueClip>,
    pub requests: &'a std::collections::BTreeMap<[u8; 4], Handle<super::dialogue::DialogueClip>>,
    pub hud: Option<Handle<cyrus_assets::hud::HudAsset>>,
}
impl RuntimeDialogue {
    /// Clear off-live saved-world sound owners in the original restoration order.
    /// Native task counters and remembered handles are untouched. The next sound
    /// maintenance sample clears the reset flag before ordinary object updates.
    /// Follows preservation's engine/sound.md saved-world restoration contract.
    pub fn reset_saved_world(
        &mut self,
        world: &mut cyrus_script::script::ScriptWorld,
        samples: &mut super::persistence::SamplePlaybackCandidate,
    ) -> anyhow::Result<()> {
        use cyrus_script::script::SoundResetStage;
        world.with_sound_maintenance(|world, maintenance| {
            maintenance.restore_world(
                &mut |stage| {
                    match stage {
                        SoundResetStage::ReleaseRtx => self.cache = Default::default(),
                        SoundResetStage::ClearDialogue => anyhow::Context::context(
                            world.globals_mut().dialogue_mut(),
                            "saved world dialogue owner absent",
                        )?
                        .reset_active_lines(),
                        SoundResetStage::StopSamples => samples.stop_all(),
                        SoundResetStage::ClearNodeReservations => {
                            anyhow::bail!("saved world requested periodic node cleanup")
                        }
                    }
                    Ok(())
                },
                || Ok(()),
            )
        })
    }

    /// Capture retained dialogue preparation/cache state at an ordinary boundary.
    /// No loader is polled and no sample feedback or dialogue update is performed.
    pub fn snapshot(
        &self,
        server: &AssetServer,
        audio_sources: &Assets<AudioSource>,
    ) -> anyhow::Result<RuntimeDialogueSnapshot> {
        anyhow::ensure!(
            self.torch_channel.is_none_or(|slot| slot < 16)
                && (self.torch_channel.is_none() || self.generation.is_some()),
            "torch sound checkpoint has invalid channel or missing world owner"
        );
        Ok(RuntimeDialogueSnapshot {
            torch_channel: self.torch_channel,
            ordinary_completed: self.ordinary_completed,
            generation: self.generation,
            hud_bound: self.hud.is_some(),
            cache: self.cache.snapshot(|clip| clip.snapshot(audio_sources))?,
            preparation: self.preparation.snapshot(server)?,
            prepared_clips: self
                .prepared_clips
                .iter()
                .map(|clip| clip.snapshot(audio_sources))
                .collect::<anyhow::Result<_>>()?,
        })
    }

    /// Validate an off-live service replacement with prepared installed clips.
    /// The host commits it alongside logical dialogue records and the sample pool.
    pub fn from_snapshot(
        saved: RuntimeDialogueSnapshot,
        assets: RestoredDialogueAssets<'_>,
        samples: &std::collections::BTreeMap<u8, u8>,
        bindings: &crate::persistence::AudioRestoreBindings,
    ) -> anyhow::Result<Self> {
        use anyhow::{Context, ensure};
        let torch_channel = saved
            .torch_channel
            .map(|slot| -> anyhow::Result<u8> {
                ensure!(
                    slot < 16 && saved.generation.is_some(),
                    "saved torch sound channel or world owner is invalid"
                );
                let replacement = *Context::with_context(samples.get(&slot), || {
                    format!("saved torch sound channel {slot}: binding absent")
                })?;
                ensure!(
                    replacement < 16,
                    "restored torch sound channel {replacement} is invalid"
                );
                Ok(replacement)
            })
            .transpose()?;
        let restore_clip = |saved: super::dialogue::DialogueClipSnapshot| {
            let entry = &saved.entry;
            let installed = Context::with_context(assets.clips.get(&entry.label), || {
                format!("dialogue {:?}: restored asset absent", entry.label)
            })?;
            super::dialogue::DialogueClip::from_snapshot(saved, installed, assets.audio_sources)
        };
        let cache = cyrus_assets::sound::DialogueCache::from_snapshot(
            saved.cache,
            samples,
            |label, entry| {
                ensure!(
                    label == entry.entry.label,
                    "saved dialogue cache label differs from payload"
                );
                restore_clip(entry)
            },
        )?;
        let mut labels = std::collections::BTreeSet::new();
        let prepared_clips = saved
            .prepared_clips
            .into_iter()
            .map(|entry| {
                ensure!(
                    labels.insert(entry.entry.label),
                    "saved prepared dialogue label duplicated"
                );
                let installed = Context::context(
                    assets.clips.get(&entry.entry.label),
                    "saved prepared dialogue asset absent",
                )?;
                ensure!(
                    serde_json::to_value(&entry.entry)? == serde_json::to_value(&installed.entry)?,
                    "saved prepared dialogue payload differs from installed entry"
                );
                restore_clip(entry)
            })
            .collect::<anyhow::Result<_>>()?;
        let hud = if saved.hud_bound {
            Some(Context::context(
                assets.hud,
                "saved dialogue HUD owner unavailable",
            )?)
        } else {
            None
        };
        Ok(Self {
            ordinary_completed: saved.ordinary_completed,
            sound_reset: None,
            generation: saved
                .generation
                .map(|old| bindings.generation(old))
                .transpose()?,
            hud,
            cache,
            preparation: super::dialogue::DialoguePreparation::from_snapshot(
                saved.preparation,
                assets.requests,
                assets.server,
                assets.loaded,
            )?,
            prepared_clips,
            torch_channel,
        })
    }
}

impl RuntimeDialogueSnapshot {
    /// Release the RTX cache before original saved-world restoration. Retained
    /// preparation, torch ownership and ordinary-service continuation stay intact.
    /// Call before collecting required labels so released payloads need no assets.
    /// Logical dialogue records and the reset flag are handled by reset_saved_world.
    pub fn for_saved_world(mut self) -> anyhow::Result<Self> {
        self.cache = cyrus_assets::sound::DialogueCache::<super::dialogue::DialogueClip>::default()
            .snapshot(
                |clip| -> anyhow::Result<super::dialogue::DialogueClipSnapshot> {
                    anyhow::bail!(
                        "empty saved-world cache unexpectedly contains {:?}",
                        clip.entry.label
                    )
                },
            )?;
        Ok(self)
    }

    /// Installed labels needed before replacement construction. Includes retained
    /// cache payloads, prepared_clips and nonfailed preparation requests, without duplicates.
    /// These are preparation hints, not validated installed source identities.
    pub fn required_labels(&self) -> std::collections::BTreeSet<[u8; 4]> {
        self.cache
            .payloads()
            .map(|clip| clip.entry.label)
            .chain(self.prepared_clips.iter().map(|clip| clip.entry.label))
            .chain(self.preparation.required_labels())
            .collect()
    }
}
