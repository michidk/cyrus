//! Tests for `effects`.
use super::*;

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn installed_world_binding_admits_special_images_and_replaces_ready_generation()
-> anyhow::Result<()> {
    installed_binding_scenario(true)?;
    installed_binding_scenario(false)
}

#[cfg(not(target_arch = "wasm32"))]
fn installed_binding_scenario(resolved_world: bool) -> anyhow::Result<()> {
    use cyrus_assets::{install::GameInstall, native::Files, script::Scripts};
    use cyrus_script::script::ScriptWorld;
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard")
        });
    let Ok(install) = GameInstall::open(&root) else {
        eprintln!("skipped: no install (live effect world binding)");
        return Ok(());
    };
    let files = Files::open(&install)?;
    let mut environment: Environment = serde_json::from_slice(
        &cyrus_assets::game::prepare(&files, "START.environment")?["START.environment"],
    )?;
    // Generated special metadata exercises binding without claiming an installed producer.
    environment.effects.as_mut().unwrap().images.insert(
        0xfffe,
        cyrus_assets::effects::EffectImage {
            name: "SPECL0".into(),
            size: [16, 8],
            texture_scale: 256,
            delay_ms: 100,
            flags: 0x81,
            alpha: 17,
            frames: vec![vec![255; 16 * 8 * 4]],
        },
    );
    let mut scripts: Scripts = serde_json::from_slice(
        &cyrus_assets::game::prepare(&files, "START.scripts")?["START.scripts"],
    )?;
    // A boundary fixture isolates camera ownership while retaining the installed
    // effect preparation, material binding and repaint systems.
    let mut boundary_light = scripts.instances[0].clone();
    boundary_light.object_type = cyrus_assets::script::PlacementType::COLOURED_LIGHT;
    boundary_light.map_position = [9216, 0, 9728];
    boundary_light.light_radius = 100;
    boundary_light.light_rgb = [255, 0, -255];
    scripts.instances.push(boundary_light);
    scripts.content_id = scripts.content_identity()?;
    let capacity = environment
        .effects
        .as_ref()
        .expect("installed effects")
        .capacity as usize;
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Environment>()
        .init_asset::<cyrus_assets::animation::Animations>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<SceneMaterial>>()
        .init_resource::<EnvironmentRequest>()
        .init_resource::<TextureAnimations>()
        .init_resource::<Fidelity>()
        .insert_resource(super::super::RenderDistance {
            original: Some(environment.clipping),
            override_far: None,
        })
        .insert_resource(State::new(AppState::InGame));
    let handle: Handle<Environment> = app
        .world()
        .resource::<AssetServer>()
        .load("START.environment");
    let mut textures = TextureAnimations::prepare(app.world_mut(), handle.id(), &[])?;
    textures.prepare_effects(
        environment.effects.as_ref().unwrap(),
        &mut app.world_mut().resource_mut::<Assets<Image>>(),
    )?;
    app.world_mut()
        .resource_mut::<Assets<Environment>>()
        .insert(handle.id(), environment)?;
    app.insert_resource(textures)
        .insert_resource(EnvironmentRequest(handle));
    let animation = app
        .world_mut()
        .resource_mut::<Assets<cyrus_assets::animation::Animations>>()
        .add(cyrus_assets::animation::Animations {
            version: 2,
            world: scripts.world,
            metadata: serde_json::json!({"script_content_id": scripts.content_id}),
            sections: Default::default(),
            models: Default::default(),
            unsupported: Default::default(),
        });
    app.insert_resource(cyrus_world::animation::AnimationRequest(animation.clone()));
    let prepared = PreparedWorld {
        requested_name: "START".into(),
        world: resolved_world.then_some(scripts.world),
        animations: animation.clone(),
        scripts: Handle::default(),
        player_path: "START.player".into(),
        scene_path: "START.glb".into(),
        environment_path: "START.environment".into(),
    };
    let mut actors = ScriptActors::default();
    actors.current = Some(ScriptWorld::prepare(&scripts, 10)?);
    app.insert_resource(actors).insert_resource(prepared);
    app.world_mut().spawn((
        ViewCamera,
        GlobalTransform::default(),
        Projection::Perspective(PerspectiveProjection::default()),
    ));
    register(&mut app);
    app.update();
    assert!(app.world().resource::<LiveEffects>().slots.is_empty());
    assert!(
        app.world()
            .resource::<ScriptActors>()
            .current
            .as_ref()
            .unwrap()
            .environmental_effects()
            .is_none()
    );
    app.insert_resource(crate::ReadyScene(animation.clone()));
    // Loaded metadata belongs to the script content, not merely its map number.
    app.world_mut()
        .resource_mut::<Assets<cyrus_assets::animation::Animations>>()
        .get_mut(&animation)
        .unwrap()
        .metadata["script_content_id"] = serde_json::json!("stale");
    app.update();
    assert!(app.world().resource::<LiveEffects>().slots.is_empty());
    app.world_mut()
        .resource_mut::<Assets<cyrus_assets::animation::Animations>>()
        .get_mut(&animation)
        .unwrap()
        .metadata["script_content_id"] = serde_json::json!(scripts.content_id);
    app.update();
    // A prepared world without an admitted clock sample cannot submit effects.
    assert!(app.world().resource::<LiveEffects>().pending.is_none());
    let untouched = serde_json::to_value(EffectDrawClock::default())?;
    assert_eq!(
        serde_json::to_value(&app.world().resource::<TextureAnimations>().effect_clock)?,
        untouched
    );
    // Repaint a retained packet without another pool traversal or image request.
    let (descriptor, image_name) = {
        let environments = app.world().resource::<Assets<Environment>>();
        let environment = environments
            .get(&app.world().resource::<EnvironmentRequest>().0)
            .unwrap();
        let (&id, image) = environment
            .effects
            .as_ref()
            .unwrap()
            .images
            .iter()
            .next()
            .unwrap();
        (u32::from(id), image.name.clone())
    };
    let environment_id = app.world().resource::<EnvironmentRequest>().0.id();
    {
        let mut textures = app.world_mut().resource_mut::<TextureAnimations>();
        textures.hold(&image_name, Some(0))?;
        textures.effect_draws = vec![RetainedEffectDraw {
            slot: 0,
            descriptor,
            position: [100, -200, 65500],
            frame: 0,
        }];
    }
    let saved = app
        .world()
        .resource::<TextureAnimations>()
        .snapshot_playback()?;
    let before = serde_json::to_value(&saved)?;
    let environment_source = {
        let environments = app.world().resource::<Assets<Environment>>();
        environments
            .get(&app.world().resource::<EnvironmentRequest>().0)
            .unwrap()
            .effects
            .clone()
            .unwrap()
    };
    let mut replacement = TextureAnimations::prepare(app.world_mut(), environment_id, &[])?;
    replacement.prepare_effects(
        &environment_source,
        &mut app.world_mut().resource_mut::<Assets<Image>>(),
    )?;
    app.insert_resource(TextureAnimations::from_snapshot(replacement, saved)?);
    use bevy::ecs::system::RunSystemOnce;
    app.world_mut().run_system_once(draw).unwrap();
    let slot = &app.world().resource::<LiveEffects>().slots[0];
    assert!(
        app.world()
            .get::<EffectBillboard>(slot.entity)
            .unwrap()
            .admitted
    );
    assert_eq!(
        app.world()
            .get::<GlobalTransform>(slot.entity)
            .unwrap()
            .translation(),
        exported_position([100, -200, 65500])
    );
    assert_eq!(
        serde_json::to_value(
            app.world()
                .resource::<TextureAnimations>()
                .snapshot_playback()?
        )?,
        before
    );
    // The public probe must inspect the actual entity bindings, not retained packets alone.
    let observed = inspect_effect_geometry(app.world_mut())?;
    assert_eq!(observed["slots"][0]["admitted"], true);
    assert_eq!(
        observed["slots"][0]["vertices"].as_array().unwrap().len(),
        4
    );
    assert_eq!(observed["entities"].as_array().unwrap().len(), capacity);
    let entity = app.world().resource::<LiveEffects>().slots[0].entity;
    let mesh = app.world().resource::<LiveEffects>().slots[0].mesh.clone();
    app.world_mut()
        .entity_mut(entity)
        .insert(Mesh3d(Handle::default()));
    assert!(
        inspect_effect_geometry(app.world_mut())
            .unwrap_err()
            .to_string()
            .contains("binding differs")
    );
    app.world_mut().entity_mut(entity).insert(Mesh3d(mesh));
    use cyrus_script::script::{CameraDrive, CameraFrameState, PublishedCamera, ScriptView};
    let mut frame = CameraFrameState::default();
    frame.published = Some(PublishedCamera {
        pose: cyrus_script::script::camera::CameraPose {
            position: [5120 * 256, 0, 10000 * 256],
            angles: [0; 3],
        },
        render: cyrus_script::script::camera::RenderPose {
            position: [5119.0, 0.0, 10000.0],
            angles: [0; 3],
        },
        view_angles: [0; 3],
    });
    {
        let mut actors = app.world_mut().resource_mut::<ScriptActors>();
        let world = actors.current.as_mut().unwrap();
        world.prepare_spatial()?;
        world.initialize_camera_pose(frame.published.unwrap().pose)?;
    }
    app.insert_resource(frame)
        .insert_resource(CameraDrive { enabled: true })
        .insert_resource(ScriptView {
            source: animation.clone(),
            position: [5118 * 256, 0, 10000 * 256],
        });
    let mut camera_query = app
        .world_mut()
        .query_filtered::<&mut GlobalTransform, With<ViewCamera>>();
    *camera_query.single_mut(app.world_mut()).unwrap() =
        GlobalTransform::from_translation(Vec3::new(
            -5119.0 / 20.0,
            0.0,
            ((10000.0_f64 - 65535.99609375) / 20.0) as f32,
        ));
    // No repaint or new packet is requested. The already-bound image must follow the target.
    assert!(!app.world().resource::<LiveEffects>().repaint);
    app.world_mut().run_system_once(draw).unwrap();
    let rows = |app: &App| {
        let live = app.world().resource::<LiveEffects>();
        let material = &live.slots[0].material;
        let materials = app.world().resource::<Assets<SceneMaterial>>();
        let image = &materials.get(material).unwrap().extension.lights;
        let images = app.world().resource::<Assets<Image>>();
        let image = images.get(image).unwrap();
        image.data.as_ref().unwrap()[256 * 8 * 4..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(&app),
        vec![9216.0, 0.0, 9728.0, 100.0, 255.0, 0.0, -255.0, 40.234375]
    );
    app.world_mut()
        .resource_mut::<CameraFrameState>()
        .published
        .as_mut()
        .unwrap()
        .pose
        .position[0] = 5119 * 256;
    app.world_mut().run_system_once(draw).unwrap();
    assert!(rows(&app).is_empty());
    app.world_mut()
        .resource_mut::<CameraFrameState>()
        .published
        .as_mut()
        .unwrap()
        .pose
        .position[0] = 5120 * 256;
    app.world_mut().resource_mut::<ScriptView>().source = Handle::default();
    app.world_mut().run_system_once(draw).unwrap();
    assert!(
        rows(&app).is_empty(),
        "a stale source cannot select the prior world's target"
    );
    let first: Vec<_> = app
        .world()
        .resource::<LiveEffects>()
        .slots
        .iter()
        .map(|slot| slot.entity)
        .collect();
    assert_eq!(first.len(), capacity);
    assert!(
        app.world()
            .resource::<ScriptActors>()
            .current
            .as_ref()
            .unwrap()
            .environmental_effects()
            .is_some()
    );
    assert!(
        app.world()
            .resource::<TextureAnimations>()
            .effects_error
            .is_none()
    );
    app.world_mut().resource_mut::<ScriptActors>().current =
        Some(ScriptWorld::prepare(&scripts, 11)?);
    app.world_mut().run_system_once(bind).unwrap();
    app.world_mut().run_system_once(draw).unwrap();
    assert!(
        first
            .iter()
            .all(|entity| app.world().get_entity(*entity).is_err())
    );
    assert_eq!(app.world().resource::<LiveEffects>().slots.len(), capacity);
    assert!(
        app.world()
            .resource::<TextureAnimations>()
            .effect_draws
            .is_empty()
    );
    assert!(
        app.world()
            .resource::<LiveEffects>()
            .slots
            .iter()
            .all(|slot| !app
                .world()
                .get::<EffectBillboard>(slot.entity)
                .unwrap()
                .admitted)
    );
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), capacity);
    assert_eq!(
        app.world().resource::<Assets<SceneMaterial>>().len(),
        capacity
    );
    assert!(
        app.world()
            .resource::<TextureAnimations>()
            .effects_error
            .is_none()
    );
    Ok(())
}

#[test]
fn submission_phase_runs_with_the_real_player_and_script_plugins() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .init_state::<AppState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<EnvironmentRequest>()
        .init_resource::<Assets<Environment>>()
        .init_resource::<Assets<cyrus_assets::animation::Animations>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<SceneMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<TextureAnimations>()
        .init_resource::<Fidelity>()
        .init_resource::<super::super::RenderDistance>()
        .add_plugins((
            cyrus_script::player::PlayerPlugin,
            cyrus_script::script::ScriptPlugin,
        ));
    register(&mut app);
    app.update();
    app.update();
    assert!(app.world().resource::<LiveEffects>().owner.is_none());
    assert!(
        app.world()
            .resource::<TextureAnimations>()
            .effects_error
            .is_none()
    );
}

#[test]
fn schedule_runs_without_a_world_and_releases_previous_gpu_slots() -> anyhow::Result<()> {
    let mut app = App::new();
    app.init_resource::<Time<Real>>()
        .init_resource::<EnvironmentRequest>()
        .init_resource::<Assets<Environment>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<SceneMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<TextureAnimations>()
        .init_resource::<Fidelity>()
        .init_resource::<super::super::RenderDistance>();
    register(&mut app);
    let packet = EffectDraw {
        texture: Handle::default(),
        frame: 0,
        half_extents: Vec2::ONE,
        radius: 1.0,
        brightness: 255,
        alpha: 255,
        flags: 1,
        constant_rgb: None,
    };
    let mesh = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(geometry::mesh(&packet)?);
    let entity = app.world_mut().spawn_empty().id();
    app.world_mut()
        .resource_mut::<LiveEffects>()
        .slots
        .push(Slot {
            entity,
            mesh: mesh.clone(),
            material: Handle::default(),
            shape: None,
            position: Vec3::ZERO,
        });
    app.world_mut().resource_mut::<LiveEffects>().owner =
        Some((Handle::<Environment>::default().id(), 1, 1));
    app.update();
    assert!(app.world().get_entity(entity).is_err());
    assert!(app.world().resource::<Assets<Mesh>>().get(&mesh).is_none());
    assert!(app.world().resource::<LiveEffects>().slots.is_empty());
    assert!(
        app.world()
            .resource::<TextureAnimations>()
            .effects_error
            .is_none()
    );
    app.update();
    Ok(())
}
