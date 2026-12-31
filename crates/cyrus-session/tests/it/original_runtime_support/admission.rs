use super::*;
use cyrus_world::sound::{AmbientSoundDriver, AmbientSoundRequest, AmbientSoundUpdate};

#[derive(Debug, Default)]
struct RetainedPlayback(std::cell::RefCell<Vec<AmbientSoundRequest>>);

impl AmbientSoundDriver for RetainedPlayback {
    fn update(
        &self,
        request: AmbientSoundRequest,
    ) -> std::result::Result<AmbientSoundUpdate, String> {
        self.0.borrow_mut().push(request);
        Ok(AmbientSoundUpdate {
            channel: request.channel,
            active: true,
        })
    }
}

#[test]
fn first_native_update_handles_ambient_continuations_without_wait() -> Result<()> {
    ambient_continuation_fixture(false)
}

#[test]
fn first_native_update_handles_separate_ambient_continuations_without_wait() -> Result<()> {
    ambient_continuation_fixture(true)
}

fn ambient_continuation_fixture(separate: bool) -> Result<()> {
    use cyrus_soup::program::{Call, CallKind, Function, Object, Operation, Value};
    let ambient = || Operation::Call {
        call: Call {
            function_id: 3,
            kind: CallKind::Multitask,
            target: Object::Me,
            function: cyrus_soup::Native::AmbientSound,
            arguments: [3, 40, 0]
                .into_iter()
                .map(|value| Value::Integer { value })
                .collect(),
        },
    };
    let mut scripts =
        crate::runtime_session::scripts(vec![ambient(), ambient(), Operation::End { target: 2 }]);
    scripts.definition.functions.push(Function {
        name: cyrus_soup::Native::AmbientSound,
        param_count: 3,
        kind: CallKind::Multitask,
    });
    if separate {
        for instance in &mut scripts.instances {
            instance.object_type = cyrus_assets::script::PlacementType::SCRIPT_ONLY;
            instance.map_position = [600, 20, 600];
        }
    }
    scripts.content_id = scripts.content_identity()?;
    let mut world = ScriptWorld::prepare(&scripts, 1)?;
    world.prepare_spatial()?;
    let playback = RetainedPlayback::default();
    let inputs = ScriptInputs {
        services: ScriptServices {
            ambient_sound: Some(&playback),
            ..Default::default()
        },
        switches: EngineSwitches {
            sound_reset: Some(false),
            ..Default::default()
        },
        clock: ScriptClock::nominal(0),
        ..Default::default()
    };
    if separate {
        world.update_separate(
            [600, 600],
            inputs,
            &mut EngineRandom::default(),
            &mut |_, _| Ok(()),
            100,
        )?;
    } else {
        world.advance(
            world.id(0)?,
            ScriptStage::Body(cyrus_soup::Thread::Main),
            inputs,
            None,
            None,
            100,
        )?;
    }
    let mut app = App::new();
    let mut registry = ScriptActors::default();
    registry.current = Some(world);
    app.insert_resource(registry);
    assert_first_native_update(&mut app, &scripts)
}

fn assert_first_native_update(app: &mut App, scripts: &Scripts) -> Result<()> {
    let world = app
        .world_mut()
        .resource_mut::<ScriptActors>()
        .into_inner()
        .current
        .as_mut()
        .unwrap();
    let programs = scripts
        .actors
        .values()
        .map(|actor| {
            (
                cyrus_soup::CodeOrigin(actor.code_origin),
                std::sync::Arc::new(actor.program.clone()),
            )
        })
        .collect();
    let mut ambient = Vec::new();
    let mut waiting = None;
    for (index, actor) in world.actors().iter().enumerate() {
        let Some(runtime) = actor.runtime() else {
            continue;
        };
        if runtime.active_tasks() == 0 {
            continue;
        }
        let vm = runtime.snapshot(&programs).with_context(|| {
            format!("world {} actor {} continuation", world.world, actor.name())
        })?;
        let calls = vm.task_calls()?;
        let slots = runtime.task_slots();
        if slots.iter().any(|slot| slot.3) {
            continue;
        }
        if calls
            .iter()
            .all(|call| call.call.function == cyrus_soup::Native::AmbientSound)
        {
            ambient.push(index);
        } else if calls.len() == 1
            && calls[0].call.function == cyrus_soup::Native::Wait
            && slots[0].4 < u16::MAX
        {
            waiting = Some(index);
        }
    }
    if !ambient.is_empty() {
        for index in ambient {
            assert_ambient_updates(world, index, &programs)?;
        }
        return Ok(());
    }
    let waiting = waiting.context("saved unpaused ambient or Wait continuation absent")?;
    let cursor = world.actors()[waiting]
        .runtime()
        .unwrap()
        .program_counter(cyrus_soup::Thread::Main);
    world.advance(
        world.id(waiting)?,
        ScriptStage::Tasks,
        ScriptInputs {
            clock: ScriptClock::nominal(1),
            ..Default::default()
        },
        Some(&mut |_, _| Ok(())),
        None,
        100,
    )?;
    assert_eq!(
        world.actors()[waiting]
            .runtime()
            .unwrap()
            .program_counter(cyrus_soup::Thread::Main),
        cursor
    );
    Ok(())
}

fn assert_ambient_updates(
    world: &mut ScriptWorld,
    index: usize,
    programs: &BTreeMap<cyrus_soup::CodeOrigin, std::sync::Arc<cyrus_soup::program::Program>>,
) -> Result<()> {
    let runtime = world.actors()[index]
        .runtime()
        .context("ambient runtime absent")?;
    let before = runtime.snapshot(programs)?;
    let identity = |snapshot: &cyrus_soup::persistence::Snapshot| -> Result<Vec<_>> {
        Ok(snapshot
            .task_calls()?
            .iter()
            .map(|call| (call.token, call.source))
            .collect())
    };
    let tasks = identity(&before)?;
    let cursor = runtime.program_counter(cyrus_soup::Thread::Main);
    let mut slots = runtime.task_slots();
    let playback = RetainedPlayback::default();
    let separate = world.actors()[index]
        .placement()
        .is_some_and(|placement| placement.object_type.has_separate_record());
    let view = if separate {
        let pose = world.spatial(world.id(index)?)?.query_pose()?;
        Some([pose.position[0] >> 8, pose.position[2] >> 8])
    } else {
        None
    };
    let mut random = EngineRandom::default();
    for pass in 0..2 {
        let inputs = ScriptInputs {
            services: ScriptServices {
                ambient_sound: Some(&playback),
                ..Default::default()
            },
            switches: EngineSwitches {
                sound_reset: Some(false),
                ..Default::default()
            },
            clock: ScriptClock::nominal(1),
            ..Default::default()
        };
        let mut sounds = |actor: ScriptActorId, _| {
            ensure!(
                actor.index != index,
                "ambient continuation reissued a sound cue"
            );
            Ok(())
        };
        if let Some(view) = view {
            world.update_separate(view, inputs, &mut random, &mut sounds, 100)?;
        } else {
            world.advance(
                world.id(index)?,
                ScriptStage::Tasks,
                inputs,
                Some(&mut sounds),
                None,
                100,
            )?;
        }
        ensure!(
            world.actors()[index].failure().is_none(),
            "world {} actor {} ambient continuation: {}",
            world.world,
            world.actors()[index].name(),
            world.actors()[index].failure().unwrap_or_default()
        );
        for slot in &mut slots {
            slot.4 = slot.4.wrapping_add(1);
        }
        let runtime = world.actors()[index]
            .runtime()
            .context("ambient runtime lost")?;
        assert_eq!(runtime.program_counter(cyrus_soup::Thread::Main), cursor);
        assert_eq!(runtime.task_slots(), slots);
        assert_eq!(identity(&runtime.snapshot(programs)?)?, tasks);
        let requests = playback
            .0
            .borrow()
            .iter()
            .copied()
            .filter(|request| request.actor_index == index)
            .collect::<Vec<_>>();
        assert_eq!(requests.len(), tasks.len() * (pass + 1));
        assert!(requests.iter().all(
            |request| request.actor_index == index && request.generation == world.generation()
        ));
        if pass == 1 {
            assert_eq!(requests[..tasks.len()], requests[tasks.len()..]);
        }
    }
    eprintln!(
        "world {} actor {} retained {} ambient tasks through two continuation updates",
        world.world,
        world.actors()[index].name(),
        tasks.len()
    );
    Ok(())
}

pub struct AdmissionCompletion<'a> {
    pub sources: &'a BTreeMap<u32, WorldSnapshotSources<'a>>,
    pub hud: &'a HudAsset,
    pub preferences: &'a Preferences,
    pub scene: &'a bevy::prelude::Handle<PlayerScene>,
    pub animation: &'a bevy::prelude::Handle<Animations>,
    pub retained: &'a SessionWorldAssets,
}
impl AdmissionCompletion<'_> {
    pub fn verify(
        &self,
        app: &mut App,
        snapshot: RuntimeSessionSnapshot,
        prepare: impl Fn(RuntimeSessionSnapshot) -> Result<OriginalRuntimeAdmission>,
    ) -> Result<()> {
        let before = serde_json::to_value(&snapshot)?;
        self.assert_late_rejection(
            prepare(snapshot.clone()).context("initial original preparation")?,
            app,
            &before,
        )?;
        self.publish(
            prepare(snapshot).context("public original preparation")?,
            app,
        )
        .context("public original publication")?;
        assert_projection(app)?;
        let checkpoint = RuntimeSessionSnapshot::capture(app.world(), self.sources, self.hud)?;
        checkpoint
            .clone()
            .plan(LogicalSessionRestoreInputs {
                sources: self.sources,
                last_generation: 100,
                hud: self.hud,
                preferences: self.preferences,
                bios_tick: 100,
            })
            .context("published checkpoint reconstruction")?;
        let active_before = serde_json::to_value(&checkpoint)?;
        self.assert_late_rejection(
            prepare(checkpoint).context("active original preparation")?,
            app,
            &active_before,
        )?;
        let id = app
            .world()
            .resource::<ScriptActors>()
            .current
            .as_ref()
            .unwrap()
            .world;
        assert_first_native_update(app, self.sources[&id].scripts)?;
        eprintln!(
            "runtime admitted world {id} through first native update without callback reissue"
        );
        Ok(())
    }
    fn publish(&self, admission: OriginalRuntimeAdmission, app: &mut App) -> Result<()> {
        let hud_handle =
            app.world_mut()
                .resource_mut::<Assets<HudAsset>>()
                .add(serde_json::from_slice::<HudAsset>(&serde_json::to_vec(
                    self.hud,
                )?)?);
        app.add_plugins(SessionBoundaryPlugin);
        // The first presentation pass must see the complete replacement, never the old host.
        app.add_systems(
            bevy::prelude::PostUpdate,
            assert_published_at_pose_render.in_set(cyrus_render::animation::PoseRender),
        );
        app.world_mut()
            .resource_mut::<SessionBoundary>()
            .import_original_session(
                admission,
                SessionLoadAssets {
                    sources: self.retained.clone(),
                    hud: hud_handle,
                    hud_images: None,
                    samples: BTreeMap::new(),
                    dialogue: BTreeMap::new(),
                    music: None,
                },
            )?;
        app.world_mut().run_schedule(bevy::app::PostUpdate);
        let result = app
            .world_mut()
            .resource_mut::<SessionBoundary>()
            .take_result()
            .context("original runtime publication did not finish")??;
        ensure!(
            matches!(result, SessionBoundaryResult::Committed),
            "original runtime returned capture"
        );
        Ok(())
    }
    fn assert_late_rejection(
        &self,
        admission: OriginalRuntimeAdmission,
        app: &mut App,
        before: &serde_json::Value,
    ) -> Result<()> {
        let stage = SessionEntityStage::prepare(admission.snapshot(), None, app.world_mut())?;
        let child = app
            .world_mut()
            .spawn((
                Transform::default(),
                bevy::prelude::GlobalTransform::default(),
                bevy::prelude::ChildOf(stage.player()),
            ))
            .id();
        let candidate = self.finish(admission, &stage, app)?;
        app.world_mut().despawn(child);
        let error = candidate
            .commit(app.world_mut())
            .err()
            .context("late projection target disappearance admitted")?;
        ensure!(
            error.to_string().contains("projection target"),
            "rejected before late projection validation: {error:#}"
        );
        assert_eq!(
            &serde_json::to_value(RuntimeSessionSnapshot::capture(
                app.world(),
                self.sources,
                self.hud
            )?)?,
            before
        );
        stage.discard(app.world_mut());
        Ok(())
    }
    fn finish(
        &self,
        admission: OriginalRuntimeAdmission,
        stage: &SessionEntityStage,
        app: &App,
    ) -> Result<RuntimeSessionCandidate> {
        let replacement = stage.player();
        admission
            .plan(LogicalSessionRestoreInputs {
                sources: self.sources,
                last_generation: 20,
                hud: self.hud,
                preferences: self.preferences,
                bios_tick: 100,
            })?
            .finish(
                PlayerReplacement {
                    entity: replacement,
                    scene: self.scene.clone(),
                    animation: self.animation.clone(),
                },
                SessionServices {
                    sources: self.retained.clone(),
                    scene: None,
                    camera_entity: None,
                    entities: stage.bindings(),
                    source_audio: &BTreeMap::new(),
                    dialogue: RestoredDialogueAssets {
                        server: app.world().resource::<AssetServer>(),
                        audio_sources: app.world().resource::<Assets<AudioSource>>(),
                        loaded: app.world().resource::<Assets<DialogueClip>>(),
                        clips: &BTreeMap::new(),
                        requests: &BTreeMap::new(),
                        hud: None,
                    },
                    music_source: None,
                    hud_asset: self.hud,
                    hud_images: None,
                    sky_images: None,
                    render_playback: None,
                    player_model_root: None,
                    actor_model_roots: &BTreeMap::new(),
                    environments: &BTreeMap::new(),
                },
                app.world(),
            )
    }
}

fn assert_projection(app: &mut App) -> Result<()> {
    let replacement = app
        .world_mut()
        .query_filtered::<bevy::prelude::Entity, bevy::prelude::With<Player>>()
        .single(app.world())?;
    assert!(matches!(
        app.world().get::<PlayerEntrySupport>(replacement),
        Some(PlayerEntrySupport::RestoredContinuation)
    ));
    let published = app.world().resource::<ScriptActors>();
    let current = published.current.as_ref().unwrap();
    let player_id = current
        .selected_player()
        .context("published player absent")?;
    assert_eq!(
        app.world()
            .get::<ScriptBinding>(replacement)
            .context("published player actor binding absent")?
            .actor,
        player_id
    );
    let model = current
        .model_presentation(player_id)?
        .context("published player model absent")?;
    assert_eq!(
        app.world()
            .get::<bevy::prelude::GlobalTransform>(replacement)
            .context("first rendered affine absent")?
            .to_matrix(),
        bevy::prelude::Mat4::from(cyrus_render::script_transform::scene_transform_at(
            model.pose,
            model.position
        ))
    );
    Ok(())
}
fn assert_published_at_pose_render(world: &mut bevy::prelude::World) {
    assert!(world.contains_resource::<SessionPublicationBoundary>());
    let player = world
        .query_filtered::<bevy::prelude::Entity, bevy::prelude::With<Player>>()
        .single(world)
        .unwrap();
    assert!(matches!(
        world.get::<PlayerEntrySupport>(player),
        Some(PlayerEntrySupport::RestoredContinuation)
    ));
}
