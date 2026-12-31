//! Installed receiver preparation retains special roles and ordinary authored allocations.
use cyrus_assets::script::PlacementType;
use cyrus_assets::script::TauntType;
use cyrus_script::script::LivingState;
use cyrus_script::script::{ScriptActorSource, ScriptWorld};
use cyrus_soup::{AnimationGroup, Attribute, Native};
use cyrus_world::heading::wrap;

#[test]
fn installed_island_flags_advance_through_ordinary_updates() {
    island_host(false);
}

#[test]
fn installed_held_entry_prepares_capture_checkpoint_without_an_ordinary_body() {
    island_host(true);
}

fn island_host(held_entry: bool) {
    let Some((mut app, index)) = island_fixture(held_entry) else {
        return;
    };
    if held_entry {
        assert_held_entry(&mut app, index);
    } else {
        assert_ordinary_flags(&mut app, index);
    }
}

fn island_fixture(held_entry: bool) -> Option<(bevy::prelude::App, usize)> {
    use bevy::{asset::AssetApp, prelude::*, state::app::StatesPlugin};
    use cyrus_assets::animation::Animations;
    use cyrus_assets::script::Scripts;
    use cyrus_game::AppState;
    use cyrus_script::script::ScriptPlugin;
    use cyrus_world::animation::AnimationTick;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP automatic island flags)");
        return None;
    }
    let install = cyrus_assets::install::GameInstall::open(&root).unwrap();
    let files = cyrus_assets::native::Files::open(&install).unwrap();
    let prepared = cyrus_assets::game::prepare(&files, "ISLAND.scripts").unwrap();
    let scripts: Scripts = serde_json::from_slice(&prepared["ISLAND.scripts"]).unwrap();
    let data: Animations = serde_json::from_slice(&prepared["ISLAND.animations"]).unwrap();
    let scene =
        cyrus_script::player::data::PlayerScene::decode(&prepared["ISLAND.player"]).unwrap();
    let world_id = scripts.world;
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_markers(&data).unwrap();
    world.prepare_navigation(&data).unwrap();
    let index = world
        .actors()
        .iter()
        .position(|actor| actor.name() == "FLAG2")
        .unwrap();
    assert_eq!(scene.collision.sphere_object_scale, Some(256));
    let id = world.id(index).unwrap();
    world
        .prepare_ordinary_collision_shape(id, &data, &scene)
        .unwrap();
    assert!(!world.ordinary_collision_shape(id).unwrap().body.is_empty());
    let placement = world.actors()[index].placement().unwrap();
    let view = [
        placement.map_position[0] as i32,
        placement.map_position[2] as i32,
    ];
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, AssetPlugin::default()))
        .init_state::<AppState>()
        .init_asset::<Scripts>()
        .init_asset::<Animations>()
        .init_asset::<cyrus_script::player::data::PlayerScene>()
        .add_message::<AnimationTick>()
        .add_message::<cyrus_world::sound::SoundCue>()
        .add_plugins(ScriptPlugin);
    let scripts = app
        .world_mut()
        .resource_mut::<Assets<Scripts>>()
        .add(scripts);
    if held_entry {
        add_entry_player(&mut app, &data);
    }
    install_island_assets(&mut app, data, scene, world_id, scripts, &prepared, view);
    Some((app, index))
}

fn add_entry_player(app: &mut bevy::prelude::App, data: &cyrus_assets::animation::Animations) {
    let marker: [i32; 3] =
        serde_json::from_value(data.metadata["markers"][0]["map_position"].clone()).unwrap();
    let _player = app
        .world_mut()
        .spawn((
            cyrus_script::player::Player,
            cyrus_script::player::placement::PlayerPose {
                position: marker.map(|value| i64::from(value) * 256),
                heading: 0,
            },
        ))
        .id();
    app.init_resource::<cyrus_script::player::placement::MarkerEntry>();
}

fn install_island_assets(
    app: &mut bevy::prelude::App,
    data: cyrus_assets::animation::Animations,
    scene: cyrus_script::player::data::PlayerScene,
    world_id: u32,
    scripts: bevy::prelude::Handle<cyrus_assets::script::Scripts>,
    prepared: &std::collections::BTreeMap<String, Vec<u8>>,
    view: [i32; 2],
) {
    use bevy::prelude::*;
    use cyrus_assets::animation::Animations;
    use cyrus_game::AppState;
    use cyrus_script::script::ScriptView;
    use cyrus_world::{animation::AnimationRequest, lifecycle::PreparedWorld};
    let animations = app
        .world_mut()
        .resource_mut::<Assets<Animations>>()
        .add(data);
    app.insert_resource(PreparedWorld {
        requested_name: "ISLAND".into(),
        world: Some(world_id),
        scripts,
        animations: animations.clone(),
        player_path: "test.player".into(),
        scene_path: "test.glb".into(),
        environment_path: "test.environment".into(),
    });
    let scene_handle = app
        .world()
        .resource::<AssetServer>()
        .load::<cyrus_script::player::data::PlayerScene>("test.player");
    app.world_mut()
        .resource_mut::<Assets<cyrus_script::player::data::PlayerScene>>()
        .insert(scene_handle.id(), scene)
        .unwrap();
    app.insert_resource(cyrus_script::player::data::PlayerSceneRequest(scene_handle));
    install_island_environment(app, &prepared["ISLAND.environment"]);
    app.insert_resource(AnimationRequest(animations.clone()));
    app.insert_resource(ScriptView {
        source: animations,
        position: [view[0] * 256, 0, view[1] * 256],
    });
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(AppState::InGame);
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_millis(55),
    ));
}

#[derive(bevy::prelude::Resource)]
struct IslandEnvironment {
    // The asset server releases unreferenced handles between fixture updates.
    _handle: bevy::prelude::Handle<cyrus_assets::environment::Environment>,
}

fn install_island_environment(app: &mut bevy::prelude::App, bytes: &[u8]) {
    use bevy::{asset::AssetApp, prelude::*};
    use cyrus_world::lifecycle::PreparedWorld;
    app.init_asset::<cyrus_assets::environment::Environment>();
    let environment = app
        .world()
        .resource::<bevy::prelude::AssetServer>()
        .load::<cyrus_assets::environment::Environment>(
        app.world()
            .resource::<PreparedWorld>()
            .environment_path
            .clone(),
    );
    let environment_data = serde_json::from_slice(bytes).unwrap();
    app.world_mut()
        .resource_mut::<Assets<cyrus_assets::environment::Environment>>()
        .insert(environment.id(), environment_data)
        .unwrap();
    app.insert_resource(IslandEnvironment {
        _handle: environment,
    });
}

fn assert_held_entry(app: &mut bevy::prelude::App, index: usize) {
    use cyrus_script::script::ScriptActors;
    // Entry preparation must complete while update-zero replay acquisition is held.
    // ImportOriginal needs this checkpoint before capturing its candidate baseline.
    // Audio hosts can decline ordinary work before run_ordinary when no clock is sampled.
    // Entry readiness must not depend on that executor admitting a body.
    app.insert_resource(cyrus_script::script::OrdinarySoundExecutor(|_, _| {}));
    app.insert_resource(cyrus_script::script::ReplayHold(true));
    app.insert_resource(cyrus_script::script::ScriptHud::default());
    for _ in 0..8 {
        app.update();
    }
    let actors = app.world().resource::<ScriptActors>();
    let held = actors.current.as_ref().unwrap();
    assert_eq!(held.ordinary_updates(), 0);
    assert!(held.actor_prelight(held.id(index).unwrap()).is_err());
    // This isolated host has no HUD assets; a real host configures its HUD first.
    app.world_mut()
        .remove_resource::<cyrus_script::script::ScriptHud>();
    for _ in 0..8 {
        app.update();
    }
    let actors = app.world().resource::<ScriptActors>();
    let held = actors.current.as_ref().unwrap();
    assert_eq!(held.ordinary_updates(), 0);
    assert!(held.actor_prelight(held.id(index).unwrap()).is_ok());
    assert_held_observations_stable(app);
}

fn assert_held_observations_stable(app: &mut bevy::prelude::App) {
    use cyrus_script::script::ScriptActors;
    let held_clock = app
        .world()
        .resource::<cyrus_script::clock::SimulationClock>()
        .snapshot();
    let held_random = app
        .world()
        .resource::<cyrus_game::random::EngineRandom>()
        .state();
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(
        app.world()
            .resource::<ScriptActors>()
            .current
            .as_ref()
            .unwrap()
            .ordinary_updates(),
        0
    );
    assert_eq!(
        serde_json::to_value(
            app.world()
                .resource::<cyrus_script::clock::SimulationClock>()
                .snapshot()
        )
        .unwrap(),
        serde_json::to_value(held_clock).unwrap()
    );
    assert_eq!(
        app.world()
            .resource::<cyrus_game::random::EngineRandom>()
            .state(),
        held_random
    );
}

fn assert_ordinary_flags(app: &mut bevy::prelude::App, index: usize) {
    use cyrus_script::script::ScriptActors;
    let mut frames = Vec::new();
    for _ in 0..24 {
        app.update();
        let actors = app.world().resource::<ScriptActors>();
        let world = actors.current.as_ref().unwrap();
        assert!(
            !matches!(
                app.world().resource::<cyrus_script::script::ScriptStatus>(),
                cyrus_script::script::ScriptStatus::Failed { .. }
            ),
            "{:?}",
            app.world().resource::<cyrus_script::script::ScriptStatus>()
        );
        assert!(
            world.actors()[index].failure().is_none(),
            "{:?}",
            world.actors()[index].failure()
        );
        assert!(
            !world
                .ordinary_collision_shape(world.id(index).unwrap())
                .unwrap()
                .body
                .is_empty()
        );
        frames.push(world.animation_frame(world.id(index).unwrap()).unwrap());
    }
    assert!(
        frames.windows(2).any(|frames| frames[0] != frames[1]),
        "installed FLAG2 remained frozen: {frames:?}"
    );
}

#[test]
fn installed_maps_prepare_receivers_without_using_map_object_ids_as_runtime_ids() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP receiver instances)");
        return;
    }
    let mut maps = 0;
    for file in std::fs::read_dir(root.join("maps")).unwrap() {
        let path = file.unwrap().path();
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rgm"))
        {
            continue;
        }
        let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(&path).unwrap()).unwrap();
        let scripts = cyrus_assets::script_export::prepare(&map, &root, 0).unwrap();
        let mut world = ScriptWorld::prepare(&scripts, 1)
            .unwrap_or_else(|error| panic!("{}: {error:#}", path.display()));
        let mut metadata = rgpre::import::rgm::export_rgm_metadata_json(&map, None);
        metadata["script_content_id"] = scripts.content_id.clone().into();
        let data = cyrus_assets::animation::Animations {
            version: 2,
            world: scripts.world,
            metadata,
            sections: Default::default(),
            models: Default::default(),
            unsupported: Default::default(),
        };
        world
            .prepare_markers(&data)
            .unwrap_or_else(|error| panic!("{}: {error:#}", path.display()));
        world
            .prepare_navigation(&data)
            .unwrap_or_else(|error| panic!("{}: {error:#}", path.display()));
        world
            .clear_walk_node_reservations()
            .unwrap_or_else(|error| panic!("{}: {error:#}", path.display()));
        for actor in world.actors() {
            if let Some(error) = actor.unavailable() {
                assert!(
                    !error.contains("authored instance allocation exceeded"),
                    "{}: {error}",
                    path.display()
                );
            }
            if let Some(placement) = actor.placement()
                && placement.object_type.has_separate_record()
            {
                assert!(actor.runtime_identifier.is_none());
                assert!(
                    actor.runtime().is_some(),
                    "{}: {:?}",
                    path.display(),
                    actor.unavailable()
                );
            }
        }
        for (name, role, identifier) in [
            ("CYRUS", "player", 1),
            ("GREMLIN", "alternate_player", 1),
            ("CAMERA", "camera", 2),
        ] {
            if let Some(definition) = scripts.actors.get(name) {
                let actor = world
                    .actors()
                    .iter()
                    .find(|actor| match actor.source {
                        ScriptActorSource::Player => role == "player",
                        ScriptActorSource::AlternatePlayer => role == "alternate_player",
                        ScriptActorSource::Camera => role == "camera",
                        _ => false,
                    })
                    .unwrap();
                assert_eq!(actor.runtime_identifier, Some(identifier));
                assert_eq!(actor.name(), name);
                assert!(actor.placement().is_none());
                assert_eq!(
                    actor.runtime().unwrap().variables(),
                    definition.instance_variables[0]
                );
            }
        }
        maps += 1;
    }
    assert!(maps > 0);
    eprintln!("SOUP receiver preparation: {maps} installed maps");
}

#[test]
fn installed_caverns_fish_starts_rotation_multitask_and_retains_concurrent_movement() {
    use cyrus_script::script::ScriptStage;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP absolute rotation multitask)");
        return;
    }
    let path = std::fs::read_dir(root.join("maps"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("CAVERNS.RGM")
        })
        .unwrap();
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(path).unwrap()).unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 4).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_spatial().unwrap();
    let index = world
        .actors()
        .iter()
        .position(|actor| {
            actor.name() == "CV_FISH"
                && actor
                    .placement()
                    .is_some_and(|placement| wrap(placement.angles[1]) == 1026)
        })
        .unwrap();
    let id = world.id(index).unwrap();
    let inputs = cyrus_script::script::ScriptInputs {
        clock: cyrus_script::script::ScriptClock::nominal(1),
        ..Default::default()
    };
    for (stage, expected) in [
        (ScriptStage::Body(cyrus_soup::Thread::Main), 1036),
        (ScriptStage::Tasks, 1046),
        (ScriptStage::Tasks, 1056),
    ] {
        world.advance(id, stage, inputs, None, None, 30).unwrap();
        assert_eq!(world.spatial(id).unwrap().local.angles[1], expected);
        assert_eq!(world.actors()[index].runtime().unwrap().active_tasks(), 2);
        assert!(world.actors()[index].failure().is_none());
    }
    let placement = world.actors()[index].placement().unwrap();
    let view = [
        placement.map_position[0] as i32,
        placement.map_position[2] as i32,
    ];
    let mut metadata = rgpre::import::rgm::export_rgm_metadata_json(&map, None);
    metadata["script_content_id"] = scripts.content_id.clone().into();
    let data = cyrus_assets::animation::Animations {
        version: 2,
        world: scripts.world,
        metadata,
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_markers(&data).unwrap();
    world.prepare_navigation(&data).unwrap();
    let mut random = cyrus_game::random::EngineRandom::from_state(0);
    for expected in [1036, 1046, 1056] {
        world
            .update_ordinary(
                &data,
                view,
                cyrus_script::script::OrdinaryInputs {
                    scripts: inputs,
                    scene: None,
                },
                &mut random,
                &mut |_, _| Ok(()),
                30,
            )
            .unwrap();
        let id = world.id(index).unwrap();
        assert!(
            world.actors()[index].failure().is_none(),
            "{:?}",
            world.actors()[index].failure()
        );
        assert_eq!(world.spatial(id).unwrap().local.angles[1], expected);
        assert_eq!(world.actors()[index].runtime().unwrap().active_tasks(), 2);
    }
}

#[test]
fn installed_catacomb_duplicate_roots_select_first_source_list_match() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP duplicate family roots)");
        return;
    }
    let path = std::fs::read_dir(root.join("maps"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("CATACOMB.RGM")
        })
        .unwrap();
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(path).unwrap()).unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 2).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_spatial().unwrap();
    let selected = world
        .actors()
        .iter()
        .position(|actor| {
            actor.name() == "CTRING2"
                && actor
                    .placement()
                    .is_some_and(|placement| placement.model_name.eq_ignore_ascii_case("CC#83.3D"))
        })
        .unwrap();
    let unselected = world
        .actors()
        .iter()
        .position(|actor| {
            actor.name() == "CTRING2"
                && actor
                    .placement()
                    .is_some_and(|placement| placement.model_name.eq_ignore_ascii_case("CC#75.3D"))
        })
        .unwrap();
    assert_eq!(
        world.spatial(world.id(selected).unwrap()).unwrap().parent,
        None
    );
    assert_eq!(
        world.spatial(world.id(unselected).unwrap()).unwrap().parent,
        None
    );
    let mut slaves = 0;
    for (index, actor) in world.actors().iter().enumerate() {
        if actor.attributes()[Attribute::Slave] == 3 {
            assert_eq!(
                world.spatial(world.id(index).unwrap()).unwrap().parent,
                Some(selected)
            );
            slaves += 1;
        }
    }
    assert_eq!(slaves, 6);
    world.refresh_families().unwrap();
}

#[test]
fn installed_palace_nested_family_reconstructs_authored_poses() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP nested family)");
        return;
    }
    let path = std::fs::read_dir(root.join("maps"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("PALACE.RGM")
        })
        .unwrap();
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(path).unwrap()).unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 3).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_spatial().unwrap();
    let ids: Vec<_> = ["PI_PILA", "PI_PLTA", "PI_LVRA"]
        .into_iter()
        .map(|name| {
            world
                .id(world
                    .actors()
                    .iter()
                    .position(|actor| actor.name() == name)
                    .unwrap())
                .unwrap()
        })
        .collect();
    assert_eq!(world.spatial(ids[1]).unwrap().parent, Some(ids[0].index));
    assert_eq!(world.spatial(ids[2]).unwrap().parent, Some(ids[1].index));
    world.refresh_families().unwrap();
    for id in ids {
        let placement = world.actors()[id.index].placement().unwrap();
        let pose = world.spatial(id).unwrap().query_pose().unwrap();
        assert_eq!(
            pose.position,
            placement
                .map_position
                .map(|value| i32::try_from(value * 256).unwrap())
        );
        assert_eq!(
            pose.angles,
            placement.angles.map(|value| wrap(value) as i32)
        );
    }
}

#[test]
fn installed_palace_lever_shares_player_tasks_waits_sound_and_rotation() {
    use cyrus_assets::{animation::Animations, hud::HudAsset, script::Scripts};
    use cyrus_script::script::{
        ActivationActor, ActivationInputs, PlayerInputs, PlayerQuery, QueryInputs, ScriptClock,
        ScriptInputs, ScriptSound, ScriptStage,
    };
    use cyrus_soup::Thread;
    use std::collections::BTreeMap;

    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP palace lever sequence)");
        return;
    }
    let install = cyrus_assets::install::GameInstall::locate(Some(&root)).unwrap();
    let files = cyrus_assets::native::Files::open(&install).unwrap();
    let prepared = cyrus_assets::game::prepare(&files, "PALACE.scripts").unwrap();
    let hud_assets = cyrus_assets::game::prepare(&files, "hud/overlay.hud").unwrap();
    let scripts: Scripts = serde_json::from_slice(&prepared["PALACE.scripts"]).unwrap();
    let animations: Animations = serde_json::from_slice(&prepared["PALACE.animations"]).unwrap();
    let hud: HudAsset = serde_json::from_slice(&hud_assets["hud/overlay.hud"]).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let actor_id = |name| {
        world
            .id(world
                .actors()
                .iter()
                .position(|actor| actor.name() == name)
                .unwrap())
            .unwrap()
    };
    let lever = actor_id("PI_LVRA");
    let player = actor_id("CYRUS");
    let flag = scripts
        .definition
        .flags
        .iter()
        .position(|flag| flag.name == "pi_throneA")
        .unwrap();
    assert_eq!(world.flags()[flag], 0);
    world.prepare_spatial().unwrap();
    world.refresh_families().unwrap();
    let pose = world.spatial(lever).unwrap().query_pose().unwrap();
    let query = QueryInputs {
        player: Some(PlayerQuery {
            position: pose.position,
            heading: pose.wrapped_angles()[1],
        }),
        distance_override: Some(false),
        fallback_position: None,
        linked_position: None,
    };
    let initial_pitch = world.spatial(lever).unwrap().local.angles[0];
    // Explicit caller inputs isolate this sequence; they do not establish ordinary eligibility.
    world
        .bind_animation(player, &animations, AnimationGroup::PANIC)
        .unwrap();
    let state = ActivationActor {
        state: LivingState::ORDINARY,
        on_rope: false,
        water_state: cyrus_assets::surface::Surface::UNKNOWN,
        torch_burning: 0,
        weapon_assigned: false,
        weapon_drawn: false,
        animation: None,
    };
    let mut activation = ActivationInputs {
        player,
        actors: BTreeMap::from([(player.index, state), (lever.index, state)]),
        labels: hud.labels,
        lockout: 0,
        dialogue_open: false,
        lineup_result: 0,
        use_held: true,
        item_system_ready: true,
        shell_execution: false,
        render_disabled: false,
    };
    let mut sounds = Vec::new();
    let mut player_frames = Vec::new();
    let mut saw_player_task = false;
    for _ in 0..64 {
        let inputs = ScriptInputs {
            activation: Some(&activation),
            clock: ScriptClock::nominal(1),
            player: PlayerInputs {
                player_query: Some(query),
                ..Default::default()
            },
            ..Default::default()
        };
        for (id, stage) in [
            (player, ScriptStage::Animation),
            (player, ScriptStage::Tasks),
            (lever, ScriptStage::Tasks),
            (lever, ScriptStage::Body(Thread::Main)),
        ] {
            world
                .advance(
                    id,
                    stage,
                    inputs,
                    Some(&mut |owner, sound| {
                        sounds.push((owner, sound));
                        Ok(())
                    }),
                    None,
                    100,
                )
                .unwrap();
        }
        saw_player_task |= world.actors()[player.index]
            .runtime()
            .unwrap()
            .active_tasks()
            != 0;
        if let Some(frame) = world.animation_frame(player).unwrap() {
            animations.resolve_frame("CYRUS", frame).unwrap();
            player_frames.push(frame);
        }
        world.refresh_families().unwrap();
        world
            .activation_overlay(&activation, 1, false, hud.override_ticks)
            .unwrap();
        activation.use_held = false;
        if world.flags()[flag] == 1 {
            break;
        }
    }
    assert!(
        saw_player_task,
        "lever did not allocate the player's animation task"
    );
    assert!(
        player_frames
            .windows(2)
            .any(|frames| frames[0] != frames[1])
    );
    assert_eq!(world.flags()[flag], 1);
    assert_eq!(
        world.spatial(lever).unwrap().local.angles[0],
        wrap(initial_pitch.wrapping_sub(256))
    );
    assert_eq!(
        sounds
            .iter()
            .filter(|(_, sound)| matches!(sound, ScriptSound::Flat { .. }))
            .collect::<Vec<_>>(),
        vec![&(
            lever,
            ScriptSound::Flat {
                effect: 37,
                volume: 0,
                rate_offset_hz: 0
            }
        )]
    );
}

#[test]
fn installed_island_mechanism_moves_its_master_and_refreshes_attached_poses() {
    use cyrus_script::script::{ScriptClock, ScriptInputs, ScriptStage};
    use cyrus_soup::Thread;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP axis movement)");
        return;
    }
    let path = std::fs::read_dir(root.join("maps"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("ISLAND.RGM")
        })
        .unwrap();
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(path).unwrap()).unwrap();
    let mut scripts = cyrus_assets::script_export::prepare(&map, &root, 0).unwrap();
    // Supply the scenario's enabling flag without replacing its authored program.
    scripts
        .definition
        .flags
        .iter_mut()
        .find(|flag| flag.name == "dr_boiler_move")
        .unwrap()
        .initial_value = 1;
    scripts.content_id = scripts.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_spatial().unwrap();
    world.refresh_families().unwrap();
    let id = world
        .id(world
            .actors()
            .iter()
            .position(|actor| actor.name() == "DR_EXMB1")
            .unwrap())
        .unwrap();
    let child = (0..world.actors().len())
        .filter_map(|index| {
            let candidate = world.id(index).unwrap();
            (world.spatial(candidate).ok()?.parent == Some(id.index)).then_some(candidate)
        })
        .next()
        .expect("installed mechanism has an attached child");
    let initial = world.spatial(id).unwrap().local.position;
    let child_before = world.spatial(child).unwrap().effective.unwrap().position;
    let inputs = ScriptInputs {
        clock: ScriptClock::nominal(1),
        ..Default::default()
    };
    let mut sounds = Vec::new();
    let mut emit = |receiver, sound| {
        sounds.push((receiver, sound));
        Ok(())
    };
    world
        .advance(
            id,
            ScriptStage::Body(Thread::Main),
            inputs,
            Some(&mut emit),
            None,
            100,
        )
        .unwrap();
    assert_eq!(
        world.spatial(id).unwrap().local.position[0],
        initial[0] - 1792
    );
    for _ in 0..18 {
        world
            .advance(id, ScriptStage::Tasks, inputs, Some(&mut emit), None, 100)
            .unwrap();
    }
    assert_eq!(
        world.spatial(id).unwrap().local.position,
        [initial[0] - 32768, initial[1], initial[2]]
    );
    assert_eq!(
        world.actors()[id.index].runtime().unwrap().active_tasks(),
        0
    );
    assert_eq!(
        world.spatial(child).unwrap().effective.unwrap().position,
        child_before
    );
    world.refresh_families().unwrap();
    assert_eq!(
        world.spatial(child).unwrap().effective.unwrap().position,
        [child_before[0] - 32768, child_before[1], child_before[2]]
    );
    assert_eq!(sounds.len(), 1);
    assert_eq!(sounds[0].0, id);
}

#[test]
fn installed_hideout_explicit_hook_reports_its_out_of_range_marker() {
    use cyrus_script::script::{ScriptClock, ScriptInputs, ScriptStage};
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP node marker hook)");
        return;
    }
    let path = std::fs::read_dir(root.join("maps"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("HIDEOUT.RGM")
        })
        .unwrap();
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(path).unwrap()).unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 0).unwrap();
    let hook_actor = scripts
        .actors
        .iter()
        .find(|(_, actor)| {
            actor
                .native_hook
                .as_ref()
                .is_some_and(|call| call.function == Native::AtNodeMarker)
        })
        .unwrap()
        .0;
    let mut metadata = rgpre::import::rgm::export_rgm_metadata_json(&map, None);
    metadata["script_content_id"] = scripts.content_id.clone().into();
    let data = cyrus_assets::animation::Animations {
        version: 2,
        world: scripts.world,
        metadata,
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_markers(&data).unwrap();
    world.prepare_spatial().unwrap();
    let index = world
        .actors()
        .iter()
        .position(|actor| actor.name() == hook_actor)
        .unwrap();
    let id = world.id(index).unwrap();
    let before = world.actors()[index]
        .runtime()
        .unwrap()
        .program_counter(cyrus_soup::Thread::Main);
    let error = world
        .advance(
            id,
            ScriptStage::OrdinaryHook,
            ScriptInputs {
                clock: ScriptClock::nominal(0),
                ..Default::default()
            },
            None,
            None,
            20,
        )
        .unwrap_err();
    let error = format!("{error:#}");
    assert!(error.contains("actor MARINE"), "{error}");
    assert!(error.contains(Native::AtNodeMarker.name()), "{error}");
    assert!(
        error.contains("marker 262144: outside the world's marker table"),
        "{error}"
    );
    assert_eq!(
        world.actors()[index]
            .runtime()
            .unwrap()
            .program_counter(cyrus_soup::Thread::Main),
        before
    );
    assert!(world.actors()[index].failure().is_some());
}

#[test]
fn installed_viledog_selects_its_branch_from_the_shared_random_draw() {
    use cyrus_game::random::EngineRandom;
    use cyrus_script::script::ScriptStage;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP random branch)");
        return;
    }
    let map =
        rgpre::import::rgm::parse_rgm_file(&std::fs::read(root.join("maps/VILE.RGM")).unwrap())
            .unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 14).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let index = world
        .actors()
        .iter()
        .position(|actor| actor.name() == "VILEDOG")
        .unwrap();
    let mut random = EngineRandom::default();
    world
        .advance(
            world.id(index).unwrap(),
            ScriptStage::Body(cyrus_soup::Thread::Main),
            Default::default(),
            None,
            Some(&mut random),
            100,
        )
        .unwrap();
    assert_eq!(
        world.actors()[index].runtime().unwrap().variables(),
        [4, 0, 1, 6]
    );
    assert_eq!(random.state(), 1103527590);
    assert!(world.actors()[index].failure().is_none());
}

#[test]
fn installed_island_observatory_pieces_are_admitted_near_their_placements() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (ISLAND observatory placement admission)");
        return;
    }
    let map =
        rgpre::import::rgm::parse_rgm_file(&std::fs::read(root.join("maps/ISLAND.RGM")).unwrap())
            .unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 1).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let pieces: Vec<_> = world
        .actors()
        .iter()
        .enumerate()
        .filter(|(_, actor)| {
            actor.placement().is_some_and(|placement| {
                placement
                    .model_name
                    .to_ascii_uppercase()
                    .starts_with("OB_EXT")
            })
        })
        .map(|(index, actor)| (index, actor.placement().unwrap().clone()))
        .collect();
    assert_eq!(pieces.len(), 10, "ISLAND observatory exterior pieces");
    for (index, placement) in pieces {
        let id = world.id(index).unwrap();
        let view = [placement.map_position[0], placement.map_position[2]]
            .map(|coordinate| i32::try_from(coordinate).unwrap());
        assert!(
            world.ordinary_actors(view).unwrap().contains(&id),
            "{placement:?}"
        );
        assert!(!world.outside_view_window(id), "{placement:?}");
        let control = world.actors()[index].control_state().unwrap();
        assert!(!control.hidden && !control.invisible, "{placement:?}");
        assert!(!world.ordinary_actors([4608, 4608]).unwrap().contains(&id));
        assert!(world.outside_view_window(id));
    }
}

#[test]
fn installed_palace_actor_is_selected_at_its_authored_world_position() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP ordinary actor coordinates)");
        return;
    }
    let map =
        rgpre::import::rgm::parse_rgm_file(&std::fs::read(root.join("maps/PALACE.RGM")).unwrap())
            .unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 3).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let id = world.id(0).unwrap();
    let placement = world.actors()[0].placement().unwrap();
    assert_eq!(placement.actor, "GUARDPL1");
    assert_eq!(placement.active, 0);
    let view = [placement.map_position[0], placement.map_position[2]]
        .map(|coordinate| i32::try_from(coordinate).unwrap());
    assert!(
        view.iter()
            .all(|coordinate| (9216..56319).contains(coordinate))
    );
    // Before the first window selection every cell actor is still listed, and therefore drawn.
    assert!(!world.outside_view_window(id));
    assert!(world.ordinary_actors(view).unwrap().contains(&id));
    assert!(!world.outside_view_window(id));
    assert!(!world.ordinary_actors([4608, 4608]).unwrap().contains(&id));
    assert!(world.outside_view_window(id));
}

#[test]
fn installed_viledog_wander_hook_consumes_random_without_walk_maps() {
    use cyrus_game::random::EngineRandom;
    use cyrus_script::script::{ScriptClock, ScriptInputs, ScriptStage};
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP Wander hook)");
        return;
    }
    let map =
        rgpre::import::rgm::parse_rgm_file(&std::fs::read(root.join("maps/VILE.RGM")).unwrap())
            .unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 14).unwrap();
    let mut metadata = rgpre::import::rgm::export_rgm_metadata_json(&map, None);
    metadata["script_content_id"] = scripts.content_id.clone().into();
    let data = cyrus_assets::animation::Animations {
        version: 2,
        world: scripts.world,
        metadata,
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    };
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_navigation(&data).unwrap();
    world.prepare_spatial().unwrap();
    let index = world
        .actors()
        .iter()
        .position(|actor| actor.name() == "VILEDOG")
        .unwrap();
    let id = world.id(index).unwrap();
    let before = world.spatial(id).unwrap().local.position;
    let mut random = EngineRandom::default();
    world
        .advance(
            id,
            ScriptStage::NativeHook,
            ScriptInputs {
                clock: ScriptClock::nominal(0),
                ..Default::default()
            },
            None,
            Some(&mut random),
            100,
        )
        .unwrap();
    assert_eq!(random.state(), 2524885223);
    assert_eq!(world.actors()[index].attributes()[Attribute::NodeInUse], 1);
    assert_eq!(world.spatial(id).unwrap().local.position, before);
    assert!(world.actors()[index].failure().is_none());
}

#[test]
fn installed_map_taunts_reach_logical_actors_before_explicit_ordered_selection() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP ordered combat taunts)");
        return;
    }
    let mut exercised = 0;
    let mut maps = 0;
    let mut random = cyrus_game::random::EngineRandom::default();
    for entry in std::fs::read_dir(root.join("maps")).unwrap() {
        let path = entry.unwrap().path();
        if !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rgm"))
        {
            continue;
        }
        let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(&path).unwrap()).unwrap();
        let scripts = cyrus_assets::script_export::prepare(&map, &root, 0).unwrap();
        let world = ScriptWorld::prepare(&scripts, 1).unwrap();
        for (index, actor) in world.actors().iter().enumerate() {
            let Some(authored) = scripts.actors.get(actor.name()) else {
                continue;
            };
            for trigger in [
                TauntType::BEGIN_COMBAT,
                TauntType::HURT_BY_OPPONENT,
                TauntType::DEATH,
                TauntType::UNARMED_MALE_OPPONENT,
                TauntType::UNARMED_FEMALE_OPPONENT,
            ] {
                let has = |trigger| {
                    authored
                        .combat_taunts
                        .iter()
                        .any(|taunt| taunt.trigger == trigger && taunt.label != [0; 4])
                };
                let expected_type = if trigger == TauntType::DEATH && !has(TauntType::DEATH) {
                    TauntType::HURT_BY_OPPONENT
                } else {
                    trigger
                };
                let selected = world
                    .select_ordered_combat_taunt(world.id(index).unwrap(), trigger, &mut random)
                    .unwrap();
                assert_eq!(
                    selected.is_some(),
                    has(expected_type),
                    "{} actor {} trigger {trigger}",
                    path.display(),
                    actor.name()
                );
                if let Some(selected) = selected {
                    assert_eq!(selected.trigger, expected_type);
                    assert_ne!(selected.label, [0; 4]);
                    assert!(authored.combat_taunts.contains(selected));
                    exercised += 1;
                }
            }
        }
        maps += 1;
    }
    assert!(maps > 0);
    assert!(
        exercised > 0,
        "installed maps must exercise authored ordered-taunt candidates"
    );
}

#[test]
fn installed_player_stand_query_advances_nonstanding_receiver() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP PlayerStand receiver)");
        return;
    }
    let map =
        rgpre::import::rgm::parse_rgm_file(&std::fs::read(root.join("maps/ISLAND.RGM")).unwrap())
            .unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 1).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let receiver = world
        .actors()
        .iter()
        .position(|actor| actor.name() == "KOTAROTB")
        .unwrap();
    let player = world
        .actors()
        .iter()
        .position(|actor| matches!(actor.source, ScriptActorSource::Player))
        .unwrap();
    let player = world.id(player).unwrap();
    assert_eq!(world.model_support(player).unwrap().actor, None);
    let flags = world.flags().to_vec();
    world
        .step(world.id(receiver).unwrap(), cyrus_soup::Thread::Main, 100)
        .unwrap();
    assert!(world.actors()[receiver].failure().is_none());
    assert_eq!(world.flags(), flags);
    assert_eq!(world.model_support(player).unwrap().actor, None);
}

#[test]
fn installed_player_arc_receiver_advances_with_distant_player() {
    use cyrus_script::script::{
        PlayerInputs, PlayerQuery, QueryInputs, ScriptClock, ScriptInputs, ScriptStage,
    };
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP PlayerArc receiver)");
        return;
    }
    let map =
        rgpre::import::rgm::parse_rgm_file(&std::fs::read(root.join("maps/ISLAND.RGM")).unwrap())
            .unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 1).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_spatial().unwrap();
    let receiver = world
        .actors()
        .iter()
        .position(|actor| actor.name() == "CAMPDIRG")
        .unwrap();
    let id = world.id(receiver).unwrap();
    let origin = world.spatial(id).unwrap().local.position;
    let flags = world.flags().to_vec();
    world
        .advance(
            id,
            ScriptStage::Body(cyrus_soup::Thread::Main),
            ScriptInputs {
                clock: ScriptClock::nominal(1),
                player: PlayerInputs {
                    player_query: Some(QueryInputs {
                        player: Some(PlayerQuery {
                            position: [origin[0], origin[1], origin[2].wrapping_sub(10_000_000)],
                            heading: 777,
                        }),
                        linked_position: None,
                        distance_override: Some(false),
                        fallback_position: None,
                    }),
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
            None,
            100,
        )
        .unwrap();
    assert!(world.actors()[receiver].failure().is_none());
    assert_eq!(world.flags(), flags);
}

#[test]
fn installed_shrines_read_player_heading_before_nonstanding_branch() {
    use cyrus_script::script::ScriptActorSource;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP shrine heading property)");
        return;
    }
    let map =
        rgpre::import::rgm::parse_rgm_file(&std::fs::read(root.join("maps/ISLAND.RGM")).unwrap())
            .unwrap();
    let scripts = cyrus_assets::script_export::prepare(&map, &root, 1).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_spatial().unwrap();
    let player_index = world
        .actors()
        .iter()
        .position(|actor| matches!(actor.source, ScriptActorSource::Player))
        .unwrap();
    let player = world.id(player_index).unwrap();
    world
        .initialize_player_spatial(player, [0; 3], [0, 668, 0])
        .unwrap();
    let heading = world.spatial(player).unwrap().local.angles[1];
    let support = world.model_support(player).unwrap();
    assert!(support.actor.is_none());
    let flags = world.flags().to_vec();
    let shrines: Vec<_> = world
        .actors()
        .iter()
        .enumerate()
        .filter_map(|(index, actor)| actor.name().starts_with("SHRINE").then_some(index))
        .collect();
    assert!(!shrines.is_empty());
    for index in shrines {
        let id = world.id(index).unwrap();
        world
            .advance(
                id,
                cyrus_script::script::ScriptStage::Body(cyrus_soup::Thread::Main),
                cyrus_script::script::ScriptInputs {
                    clock: cyrus_script::script::ScriptClock::nominal(1),
                    ..Default::default()
                },
                None,
                None,
                100,
            )
            .unwrap();
        assert_eq!(
            world.actors()[index].runtime().unwrap().variables()[2],
            heading
        );
        assert!(world.actors()[index].failure().is_none());
    }
    assert_eq!(world.flags(), flags);
    assert_eq!(world.model_support(player).unwrap(), support);
}

#[test]
fn installed_start_combat_constructors_retain_original_spacing_ranges() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let Ok(install) = cyrus_assets::install::GameInstall::locate(Some(&root)) else {
        eprintln!("skipped: no install (START combat constructor spacing)");
        return;
    };
    let files = cyrus_assets::native::Files::open(&install).unwrap();
    let prepared = cyrus_assets::game::prepare(&files, "START.scripts").unwrap();
    let scripts: cyrus_assets::script::Scripts =
        serde_json::from_slice(&prepared["START.scripts"]).unwrap();
    let data: cyrus_assets::animation::Animations =
        serde_json::from_slice(&prepared["START.animations"]).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    world.prepare_spatial().unwrap();
    let mut names = Vec::new();
    for index in 0..world.actors().len() {
        if world.actors()[index].attributes()[Attribute::Combat] == 0 {
            continue;
        }
        let id = world.id(index).unwrap();
        match world.actors()[index].source {
            ScriptActorSource::Map(_) => world
                .initialize_map_animation(id, &data, 0, &mut |_, _| Ok(()))
                .unwrap(),
            ScriptActorSource::Player | ScriptActorSource::AlternatePlayer => world
                .initialize_player_animation(id, &data, 0, &mut |_| Ok(()))
                .unwrap(),
            ScriptActorSource::Camera => panic!("camera unexpectedly has combat attributes"),
            ScriptActorSource::Shell(_)
            | ScriptActorSource::Created(_)
            | ScriptActorSource::RestoredCreated(_) => {
                panic!("shell or created object unexpectedly has combat attributes")
            }
        }
        let actor = &world.actors()[index];
        let combat = actor.control_state().unwrap().combat.as_ref().unwrap();
        // Read from the running original in START: the pirates' five attack slots all contribute
        // (near 0, far 45000, midpoint sum 97500 over 5); every other nonplayer combat actor has
        // none. The original's player record holds no attack slots at all (default ranges), while
        // the player cache populates them here; fight spacing never reads a player's ranges, so
        // the player is not compared.
        if !matches!(
            actor.source,
            ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
        ) {
            assert_eq!(
                combat.spacing_ranges,
                if matches!(actor.name(), "SPIRATE1" | "SPIRATE2") {
                    [0, 45000, 19500]
                } else {
                    [10000, 30000, 20000]
                },
                "{}",
                actor.name()
            );
        }
        assert_eq!(
            combat.spacing_period,
            if matches!(actor.name(), "SPIRATE1" | "SPIRATE2") {
                29
            } else {
                129
            }
        );
        eprintln!(
            "START constructor {}: ranges {:?}, period {}",
            actor.name(),
            combat.spacing_ranges,
            combat.spacing_period
        );
        names.push(actor.name().to_owned());
    }
    names.sort();
    assert_eq!(
        names,
        [
            "CYRUS", "GREMLIN", "SBRENNAN", "SPIRATE1", "SPIRATE2", "SPIRATE3", "SPIRATE4",
            "SPIRATE5", "SVANDAR"
        ]
    );
}

#[test]
fn installed_world_collision_shapes_prepare_for_every_ordinary_actor() {
    use cyrus_assets::animation::Animations;
    use cyrus_assets::script::Scripts;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard");
    if !root.join("RGFX.EXE").exists() {
        eprintln!("skipped: no install (SOUP ordinary collision shapes)");
        return;
    }
    let install = cyrus_assets::install::GameInstall::open(&root).unwrap();
    let files = cyrus_assets::native::Files::open(&install).unwrap();
    let prepared = cyrus_assets::game::prepare(&files, "SILVER2.scripts").unwrap();
    let scripts: Scripts = serde_json::from_slice(&prepared["SILVER2.scripts"]).unwrap();
    let data: Animations = serde_json::from_slice(&prepared["SILVER2.animations"]).unwrap();
    let scene =
        cyrus_script::player::data::PlayerScene::decode(&prepared["SILVER2.player"]).unwrap();
    let mut world = ScriptWorld::prepare(&scripts, 1).unwrap();
    let mut failures = Vec::new();
    for index in 0..world.actors().len() {
        let actor = &world.actors()[index];
        if actor
            .placement()
            .is_none_or(|placement| placement.object_type != PlacementType::MODEL)
        {
            continue;
        }
        let name = actor.name().to_string();
        let id = world.id(index).unwrap();
        if let Err(error) = world.prepare_ordinary_collision_shape(id, &data, &scene) {
            failures.push(format!("{index} {name}: {error:#}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
