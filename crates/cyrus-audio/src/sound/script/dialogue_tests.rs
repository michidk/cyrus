//! Tests for `script`.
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
            let Poll::Ready(Some(line)) = source.player_line(*b"TEST", player, 150).unwrap() else {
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
    let (next, second) = sounds.with_combat_taunt_playback(&mut cache, &clip.0, None, |source| {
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
    let unvoiced = sounds.with_combat_taunt_playback(&mut cache, &clip.0, Some(&hud), |source| {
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
    sounds.with_combat_taunt_source(&mut cache, &[clip.0.clone(), other], Some(&hud), |source| {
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
    });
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
