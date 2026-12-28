//! Tests for `fog`.
use super::*;

// Modern lighting casts shadows and fills the depth prepass from these materials. The
// prepass runs Bevy's own shader on the standard attributes, so the original's extra
// attributes must stay out of it; keyed meshes and flats write nothing there.
#[test]
fn scene_materials_cast_shadows_through_the_standard_prepass() {
    use bevy::render::render_resource::{
        CompareFunction, DepthStencilState, RenderPipelineDescriptor,
    };
    assert!(<SceneMaterial as Material>::enable_prepass());
    assert!(<TerrainMaterial as Material>::enable_shadows());
    let mut prepass = RenderPipelineDescriptor::default();
    prepass.vertex.shader_defs.push("PREPASS_PIPELINE".into());
    prepass.depth_stencil = Some(DepthStencilState {
        format: bevy::render::render_resource::TextureFormat::Depth32Float,
        depth_write_enabled: Some(true),
        depth_compare: Some(CompareFunction::GreaterEqual),
        stencil: default(),
        bias: default(),
    });
    assert!(is_prepass(&prepass));
    assert!(!is_prepass(&RenderPipelineDescriptor::default()));
    skip_prepass(&mut prepass);
    let depth = prepass.depth_stencil.unwrap();
    assert_eq!(depth.depth_compare, Some(CompareFunction::Never));
    assert_eq!(depth.depth_write_enabled, Some(false));
}

#[test]
fn scene_light_bindings_recover_a_removed_table_without_input_changes() {
    let environment = Environment {
        world_palette: Vec::new(),
        effects: None,
        texture_scale: [1, 1],
        sky: None,
        background: [0; 3],
        clipping: [7.0, 3800.0],
        fog_table: [[0; 4]; 16],
        terrain_heights: None,
        water: None,
        terrain_lighting: None,
        model_lighting: cyrus_assets::environment::ModelLighting {
            ambient: [64.0; 3],
            directional: [0.0; 3],
            direction: [0.0, -1.0, 0.0],
        },
        prelighting: Default::default(),
        water_textures: Vec::new(),
        object_lights: vec![cyrus_assets::environment::LocalLight {
            position: [512, 0, 512],
            radius: 100,
            rgb: [255, -30, 40],
        }],
    };
    let fidelity = Fidelity::default();
    let material = model_material(
        &StandardMaterial::default(),
        &fog_extension(&environment, &fidelity, environment.clipping),
        false,
        None,
        None,
        0,
        None,
        Some(0),
        Vec4::ZERO,
        UVec4::ZERO,
        Vec4::ZERO,
        &Handle::default(),
    );
    let mut app = App::new();
    app.init_resource::<Assets<Environment>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<SceneMaterial>>()
        .init_resource::<Assets<TerrainMaterial>>()
        .insert_resource(fidelity)
        .insert_resource(RenderDistance {
            original: Some(environment.clipping),
            override_far: None,
        })
        .add_systems(Update, apply_scene_fog);
    let source = app
        .world_mut()
        .resource_mut::<Assets<Environment>>()
        .add(environment);
    app.insert_resource(EnvironmentRequest(source.clone()));
    app.world_mut().spawn((
        ViewCamera,
        Transform::from_xyz(0.0, 0.0, -3276.7998),
        Projection::custom(crate::camera::projection::GameProjection::default()),
    ));
    let material = app
        .world_mut()
        .resource_mut::<Assets<SceneMaterial>>()
        .add(material);
    app.world_mut().spawn(MeshMaterial3d(material.clone()));
    let bound = |app: &App| {
        app.world()
            .resource::<Assets<SceneMaterial>>()
            .get(&material)
            .unwrap()
            .extension
            .lights
            .clone()
    };
    app.update();
    let original = bound(&app);
    let expected = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .remove(original.id())
        .expect("initial light table");
    assert_eq!(expected.height(), 257);
    app.update();
    let restored = bound(&app);
    let images = app.world().resource::<Assets<Image>>();
    let image = images
        .get(&restored)
        .expect("unchanged light inputs must recreate a lost table");
    assert_eq!(image.data, expected.data);
    assert_eq!(
        image.texture_descriptor.size,
        expected.texture_descriptor.size
    );
    app.update();
    assert_eq!(
        bound(&app),
        restored,
        "recovery must settle without reallocating each update"
    );
    app.world_mut()
        .resource_mut::<Assets<Environment>>()
        .get_mut(&source)
        .unwrap()
        .object_lights
        .clear();
    app.update();
    assert_eq!(bound(&app), restored);
    assert_eq!(
        app.world()
            .resource::<Assets<Image>>()
            .get(&restored)
            .unwrap()
            .height(),
        256
    );
    app.world_mut()
        .resource_mut::<Assets<Environment>>()
        .get_mut(&source)
        .unwrap()
        .object_lights
        .push(cyrus_assets::environment::LocalLight {
            position: [512, 0, 512],
            radius: 100,
            rgb: [255, -30, 40],
        });
    app.update();
    assert_eq!(bound(&app), restored);
    assert_eq!(
        app.world()
            .resource::<Assets<Image>>()
            .get(&restored)
            .unwrap()
            .data,
        expected.data
    );
}

#[test]
fn modern_lighting_selects_the_shader_branch_only_for_lit_surfaces() {
    let mut fidelity = Fidelity::default();
    let environment = Environment {
        world_palette: Vec::new(),
        effects: None,
        texture_scale: [1, 1],
        sky: None,
        background: [0; 3],
        clipping: [7.0, 3800.0],
        fog_table: [[0; 4]; 16],
        terrain_heights: None,
        water: None,
        terrain_lighting: None,
        model_lighting: cyrus_assets::environment::ModelLighting {
            ambient: [64.0; 3],
            directional: [0.0; 3],
            direction: [0.0, -1.0, 0.0],
        },
        prelighting: Default::default(),
        water_textures: Vec::new(),
        object_lights: Vec::new(),
    };
    let faithful = fog_extension(&environment, &fidelity, [7.0, 3800.0]);
    assert!(!faithful.modern_lighting());
    fidelity.set(Area::Lighting, Mode::Modern);
    let modern = fog_extension(&environment, &fidelity, [7.0, 3800.0]);
    assert!(modern.modern_lighting());
    assert!(
        TerrainKey::from(&TerrainExtension {
            fog: modern.clone()
        })
        .modern
    );
    // Texture filtering switches separately from lighting.
    assert_eq!(modern.lighting.y, 0.0);
    fidelity.set(Area::Textures, Mode::Modern);
    let unfiltered = fog_extension(&environment, &fidelity, [7.0, 3800.0]);
    assert_eq!(unfiltered.lighting.y, 1.0);
    assert_eq!(unfiltered.lighting.z, 0.0);
    fidelity.set(Area::AnisotropicFiltering, Mode::Modern);
    let filtered = fog_extension(&environment, &fidelity, [7.0, 3800.0]);
    assert_eq!(filtered.lighting.z, 1.0);
    assert_eq!(filtered.lighting.y, unfiltered.lighting.y);
}

// The terrain shader moves the modern waves only while it draws the unprojected terrain, which
// modern lighting does; otherwise the CPU keeps moving them in the mesh.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn retained_lights_require_matching_prepared_animation_content() -> anyhow::Result<()> {
    use cyrus_assets::{
        animation::Animations, install::GameInstall, native::Files, script::Scripts,
    };
    use cyrus_script::script::{ScriptActors, ScriptWorld};
    use cyrus_world::{animation::AnimationRequest, lifecycle::PreparedWorld};
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard")
        });
    let Ok(install) = GameInstall::open(&root) else {
        eprintln!("skipped: no install (retained light world binding)");
        return Ok(());
    };
    let files = Files::open(&install)?;
    let mut environment: Environment = serde_json::from_slice(
        &cyrus_assets::game::prepare(&files, "NECRISLE.environment")?["NECRISLE.environment"],
    )?;
    let scripts: Scripts = serde_json::from_slice(
        &cyrus_assets::game::prepare(&files, "NECRISLE.scripts")?["NECRISLE.scripts"],
    )?;
    let current = ScriptWorld::prepare(&scripts, 10)?;
    let light = current
        .object_lights()
        .into_iter()
        .find(|light| light.radius > 0)
        .expect("installed light");
    // An empty fallback makes the shader texture distinguish logical ownership.
    environment.object_lights.clear();
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Environment>()
        .init_resource::<Assets<Animations>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<SceneMaterial>>()
        .init_resource::<Assets<TerrainMaterial>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Fidelity>()
        .insert_resource(RenderDistance {
            original: Some(environment.clipping),
            override_far: None,
        });
    let handle: Handle<Environment> = app
        .world()
        .resource::<AssetServer>()
        .load("NECRISLE.environment");
    app.world_mut()
        .resource_mut::<Assets<Environment>>()
        .insert(handle.id(), environment)?;
    let animation = app
        .world_mut()
        .resource_mut::<Assets<Animations>>()
        .add(Animations {
            version: 2,
            world: scripts.world,
            metadata: serde_json::json!({"script_content_id": scripts.content_id}),
            sections: Default::default(),
            models: Default::default(),
            unsupported: Default::default(),
        });
    let mut actors = ScriptActors::default();
    actors.current = Some(current);
    app.insert_resource(actors)
        .insert_resource(EnvironmentRequest(handle))
        .insert_resource(AnimationRequest(animation.clone()))
        .insert_resource(PreparedWorld {
            requested_name: "NECRISLE".into(),
            world: None,
            animations: animation.clone(),
            scripts: Handle::default(),
            player_path: "NECRISLE.player".into(),
            scene_path: "NECRISLE.glb".into(),
            environment_path: "NECRISLE.environment".into(),
        })
        .add_systems(Update, apply_scene_fog);
    app.world_mut().spawn((
        ViewCamera,
        Projection::Perspective(Default::default()),
        Transform::from_xyz(
            -light.position[0] as f32 / 20.0,
            0.0,
            ((light.position[2] as f64 - 65535.99609375) / 20.0) as f32,
        ),
    ));
    let height = |app: &App| {
        app.world()
            .resource::<Assets<Image>>()
            .iter()
            .next()
            .unwrap()
            .1
            .texture_descriptor
            .size
            .height
    };
    for declared_world in [None, Some(scripts.world)] {
        app.world_mut().resource_mut::<PreparedWorld>().world = declared_world;
        app.update();
        assert!(
            height(&app) > 256,
            "logical lights reach the shader texture"
        );
        let images = app.world().resource::<Assets<Image>>();
        let image = images.iter().next().unwrap().1;
        let rows = &image.data.as_ref().unwrap()[256 * 8 * 4..];
        let mut expected = Vec::new();
        for value in [
            light.position[0] as f32,
            light.position[1] as f32,
            light.position[2] as f32,
            f32::from(light.radius),
            f32::from(light.rgb[0]),
            f32::from(light.rgb[1]),
            f32::from(light.rgb[2]),
        ] {
            expected.extend(value.to_le_bytes());
        }
        assert!(
            rows.as_chunks::<32>()
                .0
                .iter()
                .any(|row| row[..28] == expected)
        );
        app.world_mut()
            .resource_mut::<Assets<Animations>>()
            .get_mut(&animation)
            .unwrap()
            .metadata["script_content_id"] = serde_json::json!("stale");
        app.update();
        assert_eq!(
            height(&app),
            256,
            "stale script content uses the empty authored fallback"
        );
        app.world_mut()
            .resource_mut::<Assets<Animations>>()
            .get_mut(&animation)
            .unwrap()
            .metadata["script_content_id"] = serde_json::json!(scripts.content_id);
    }
    app.world_mut().resource_mut::<PreparedWorld>().world = Some(scripts.world + 1);
    app.update();
    assert_eq!(height(&app), 256);
    app.world_mut().resource_mut::<PreparedWorld>().world = None;
    app.world_mut().resource_mut::<AnimationRequest>().0 = Handle::default();
    app.update();
    assert_eq!(height(&app), 256);
    app.world_mut().resource_mut::<AnimationRequest>().0 = animation.clone();
    app.world_mut()
        .resource_mut::<Assets<Animations>>()
        .get_mut(&animation)
        .unwrap()
        .world = scripts.world + 1;
    app.update();
    assert_eq!(height(&app), 256);
    app.world_mut()
        .resource_mut::<Assets<Animations>>()
        .get_mut(&animation)
        .unwrap()
        .world = scripts.world;
    app.world_mut()
        .resource_mut::<PreparedWorld>()
        .environment_path = "START.environment".into();
    app.update();
    assert_eq!(height(&app), 256);
    app.world_mut()
        .resource_mut::<PreparedWorld>()
        .environment_path = "NECRISLE.environment".into();
    app.update();
    assert!(height(&app) > 256);
    Ok(())
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn logical_camera_selects_bound_light_rows_before_render_glide() -> anyhow::Result<()> {
    use cyrus_assets::{install::GameInstall, native::Files, script::Scripts};
    use cyrus_script::script::{CameraDrive, CameraFrameState, PublishedCamera, ScriptView};
    use cyrus_script::script::{ScriptActors, ScriptWorld};
    use cyrus_world::lifecycle::PreparedWorld;
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard")
        });
    let Ok(install) = GameInstall::open(&root) else {
        eprintln!("skipped: no install (logical camera light region)");
        return Ok(());
    };
    let files = Files::open(&install)?;
    let mut scripts: Scripts = serde_json::from_slice(
        &cyrus_assets::game::prepare(&files, "MGUILD.scripts")?["MGUILD.scripts"],
    )?;
    for light in scripts
        .instances
        .iter_mut()
        .filter(|light| light.object_type == cyrus_assets::script::PlacementType::COLOURED_LIGHT)
    {
        light.light_radius = 0;
    }
    scripts.instances[0].map_position = [9216, 0, 9728];
    scripts.instances[0].light_radius = 100;
    scripts.instances[0].light_rgb = [255, 0, -255];
    scripts.content_id = scripts.content_identity()?;
    let mut current = ScriptWorld::prepare(&scripts, 10)?;
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Environment>();
    let environment: Handle<Environment> = app
        .world()
        .resource::<AssetServer>()
        .load("MGUILD.environment");
    app.world_mut()
        .resource_mut::<Assets<Environment>>()
        .insert(
            environment.id(),
            Environment {
                effects: None,
                texture_scale: [1, 1],
                sky: None,
                background: [0; 3],
                clipping: [7.0, 3800.0],
                fog_table: [[0; 4]; 16],
                terrain_heights: None,
                water: None,
                terrain_lighting: None,
                model_lighting: cyrus_assets::environment::ModelLighting {
                    ambient: [64.0; 3],
                    directional: [0.0; 3],
                    direction: [0.0, -1.0, 0.0],
                },
                prelighting: Default::default(),
                world_palette: Vec::new(),
                water_textures: Vec::new(),
                object_lights: vec![cyrus_assets::environment::LocalLight {
                    position: [9216, 0, 9728],
                    radius: 100,
                    rgb: [255, 0, -255],
                }],
            },
        )?;
    let mut animations = Assets::<cyrus_assets::animation::Animations>::default();
    let source = animations.add(cyrus_assets::animation::Animations {
        version: 2,
        world: scripts.world,
        metadata: serde_json::json!({"script_content_id": scripts.content_id}),
        sections: Default::default(),
        models: Default::default(),
        unsupported: Default::default(),
    });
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
    current.prepare_spatial()?;
    current.initialize_camera_pose(frame.published.unwrap().pose)?;
    let mut actors = ScriptActors::default();
    actors.current = Some(current);
    app.insert_resource(actors)
        .insert_resource(animations)
        .insert_resource(PreparedWorld {
            requested_name: "MGUILD".into(),
            world: Some(scripts.world),
            animations: source.clone(),
            scripts: Handle::default(),
            player_path: "MGUILD.player".into(),
            scene_path: "MGUILD.glb".into(),
            environment_path: "MGUILD.environment".into(),
        });
    app.insert_resource(crate::ReadyScene(source.clone()))
        .insert_resource(EnvironmentRequest(environment))
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<SceneMaterial>>()
        .init_resource::<Assets<TerrainMaterial>>()
        .init_resource::<Fidelity>()
        .insert_resource(RenderDistance {
            original: Some([7.0, 3800.0]),
            override_far: None,
        })
        .insert_resource(CameraDrive { enabled: true })
        .insert_resource(frame)
        .insert_resource(cyrus_world::animation::AnimationRequest(source.clone()))
        // The map-list view precedes this frame's camera update, so its position may differ.
        .insert_resource(ScriptView {
            source: source.clone(),
            position: [5118 * 256, 0, 10000 * 256],
        })
        .add_systems(Update, apply_scene_fog);
    app.world_mut().spawn((
        ViewCamera,
        Transform::from_xyz(
            -5119.0 / 20.0,
            0.0,
            ((10000.0_f64 - 65535.99609375) / 20.0) as f32,
        ),
        Projection::Perspective(Default::default()),
    ));
    let material = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0; 3]; 3]);
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    let scene_root = app.world_mut().spawn(crate::SceneEntity).id();
    let entity = app.world_mut().spawn((
            ChildOf(scene_root),
            MeshMaterial3d(material), Mesh3d(mesh),
            bevy::gltf::GltfExtras {
                value: r#"{"rgpre_render":{"version":1,"rob_attributes":null},"rgpre_lighting":{"version":5,"radius_fixed":0,"solid_rgb":null,"vertices":[[0,0],[64,0],[255,0]]}}"#.into(),
            },
        )).id();
    let observe = |app: &App| BoundSceneLightImage::capture(app.world(), entity);
    app.update();
    assert_eq!(
        observe(&app)?.rows_after_lookup_256,
        vec![[9216.0, 0.0, 9728.0, 100.0, 255.0, 0.0, -255.0, 40.234375]]
    );
    let first = observe(&app)?;
    assert_eq!(first.world, scripts.world);
    assert_eq!(first.generation, 10);
    assert_eq!(first.environment, "MGUILD.environment");
    assert_eq!(first.dimensions, [8, 257]);
    assert_eq!(first.format, "Rgba8Unorm");
    let bound_material = app
        .world()
        .get::<MeshMaterial3d<SceneMaterial>>(entity)
        .unwrap()
        .0
        .clone();
    assert_eq!(first.material, format!("{:?}", bound_material.id()));
    let bound_image = app
        .world()
        .resource::<Assets<SceneMaterial>>()
        .get(&bound_material)
        .unwrap()
        .extension
        .lights
        .clone();
    assert_eq!(first.image, format!("{:?}", bound_image.id()));

    // Public material inspection must retain a validated private restored environment.
    let saved_environment = serde_json::to_vec(
        app.world()
            .resource::<Assets<Environment>>()
            .get(&app.world().resource::<EnvironmentRequest>().0)
            .unwrap(),
    )?;
    let original_request = app.world().resource::<EnvironmentRequest>().0.clone();
    let private = app
        .world_mut()
        .resource_mut::<Assets<Environment>>()
        .add(serde_json::from_slice::<Environment>(&saved_environment)?);
    app.world_mut().resource_mut::<EnvironmentRequest>().0 = private.clone();
    assert!(
        observe(&app).is_err(),
        "unvalidated private asset must not acquire ownership"
    );
    app.insert_resource(crate::environment::ActiveEnvironment {
        source: Some(private.id()),
        sky: None,
        restored_path: Some("MGUILD.environment".into()),
    });
    assert_eq!(
        observe(&app)?.rows_after_lookup_256,
        first.rows_after_lookup_256
    );
    app.world_mut()
        .resource_mut::<crate::environment::ActiveEnvironment>()
        .source = None;
    assert!(
        observe(&app).is_err(),
        "retired environment cannot acquire ownership"
    );
    app.world_mut()
        .resource_mut::<crate::environment::ActiveEnvironment>()
        .source = Some(private.id());
    app.world_mut()
        .resource_mut::<crate::environment::ActiveEnvironment>()
        .restored_path = Some("START.environment".into());
    assert!(
        observe(&app).is_err(),
        "another world source cannot acquire ownership"
    );
    app.world_mut().resource_mut::<EnvironmentRequest>().0 = original_request;

    // A material with valid bytes is insufficient while its owner is staged.
    app.world_mut()
        .entity_mut(scene_root)
        .insert(crate::persistence::StagedRenderRoot);
    assert!(
        observe(&app)
            .unwrap_err()
            .to_string()
            .contains("staged hierarchy")
    );
    app.world_mut()
        .entity_mut(scene_root)
        .remove::<crate::persistence::StagedRenderRoot>();
    app.world_mut()
        .entity_mut(scene_root)
        .remove::<crate::SceneEntity>();
    assert!(
        observe(&app)
            .unwrap_err()
            .to_string()
            .contains("live scene root absent")
    );
    app.world_mut()
        .entity_mut(scene_root)
        .insert(crate::SceneEntity);

    // Reject an ownership mismatch even when an old material remains available.
    app.world_mut().resource_mut::<crate::ReadyScene>().0 = Handle::default();
    assert!(
        observe(&app)
            .unwrap_err()
            .to_string()
            .contains("mismatched prepared ownership")
    );
    app.world_mut().resource_mut::<crate::ReadyScene>().0 = source.clone();
    app.world_mut()
        .resource_mut::<PreparedWorld>()
        .environment_path = "START.environment".into();
    assert!(
        observe(&app)
            .unwrap_err()
            .to_string()
            .contains("mismatched prepared ownership")
    );
    app.world_mut()
        .resource_mut::<PreparedWorld>()
        .environment_path = "MGUILD.environment".into();

    // Read the bound asset, including changed bytes, rather than recomputing logical rows.
    {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let mut image = images.get_mut(&bound_image).unwrap();
        let data = image.data.as_mut().unwrap();
        data[256 * 32 + 4 * 4..256 * 32 + 5 * 4].copy_from_slice(&123.0_f32.to_le_bytes());
    }
    assert_eq!(observe(&app)?.rows_after_lookup_256[0][4], 123.0);
    {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let mut image = images.get_mut(&bound_image).unwrap();
        let data = image.data.as_mut().unwrap();
        data[256 * 32 + 4 * 4..256 * 32 + 5 * 4].copy_from_slice(&255.0_f32.to_le_bytes());
    }
    assert_eq!(
        observe(&app)?.rows_after_lookup_256,
        first.rows_after_lookup_256
    );
    let expected_pose = app
        .world()
        .resource::<CameraFrameState>()
        .published
        .unwrap()
        .pose;
    let mut different_pose = expected_pose;
    different_pose.position[0] = 5119 * 256;
    let mut replacement = ScriptWorld::prepare(&scripts, 11)?;
    replacement.prepare_spatial()?;
    replacement.initialize_camera_pose(different_pose)?;
    let original = app
        .world_mut()
        .resource_mut::<ScriptActors>()
        .current
        .replace(replacement);
    app.update();
    assert!(
        observe(&app)?.rows_after_lookup_256.is_empty(),
        "same-scene replacement cannot consume the previous camera publication"
    );
    assert_eq!(observe(&app)?.generation, 11);
    app.world_mut().resource_mut::<ScriptActors>().current = original;
    // Source mismatch must not read a previous world's publication.
    app.world_mut().resource_mut::<ScriptView>().source = Handle::default();
    app.update();
    assert!(observe(&app)?.rows_after_lookup_256.is_empty());
    app.world_mut().resource_mut::<ScriptView>().source = source;
    app.insert_resource(crate::camera::DetachedView {
        enabled: true,
        ..default()
    });
    app.update();
    assert!(observe(&app)?.rows_after_lookup_256.is_empty());
    app.world_mut()
        .resource_mut::<crate::camera::DetachedView>()
        .enabled = false;
    app.update();
    assert_eq!(
        observe(&app)?.rows_after_lookup_256,
        first.rows_after_lookup_256
    );
    app.world_mut().resource_mut::<CameraDrive>().enabled = false;
    app.update();
    assert!(observe(&app)?.rows_after_lookup_256.is_empty());
    Ok(())
}

#[test]
fn original_clipping_and_material_properties_survive_debug_override_and_reset() {
    let mut app = App::new();
    let mut environments = Assets::<Environment>::default();
    let environment = environments.add(Environment {
        world_palette: Vec::new(),
        effects: None,
        terrain_heights: Some(cyrus_assets::environment::TerrainHeights {
            side: 2,
            offset: 0,
            heights: vec![0.0; 4],
        }),
        texture_scale: [1, 1],
        water_textures: Vec::new(),
        object_lights: vec![cyrus_assets::environment::LocalLight {
            position: [512, 0, 512],
            radius: 100,
            rgb: [255, 0, -255],
        }],
        prelighting: cyrus_assets::environment::Prelighting {
            instances: [(
                "static".into(),
                cyrus_assets::environment::StaticLightingInstance {
                    position: [123, 456, 789],
                    matrix: [268_435_456, 0, 0, 0, 268_435_456, 0, 0, 0, 268_435_456],
                },
            )]
            .into(),
            lights: Vec::new(),
        },
        model_lighting: cyrus_assets::environment::ModelLighting {
            ambient: [64.0; 3],
            directional: [255.0; 3],
            direction: [0.0, -1.0, 0.0],
        },
        sky: None,
        background: [200, 190, 250],
        clipping: [7.0, 3800.0],
        fog_table: [[0; 4]; 16],
        water: None,
        terrain_lighting: Some(cyrus_assets::environment::TerrainLighting {
            side: 2,
            ambient: [64.0; 3],
            directional: [255.0; 3],
            direction: [0.0, -1.0, 0.0],
        }),
    });
    let mut materials = Assets::<StandardMaterial>::default();
    let base = materials.add(StandardMaterial {
        base_color: Color::srgb(0.2, 0.4, 0.6),
        alpha_mode: AlphaMode::Mask(0.4),
        unlit: true,
        cull_mode: None,
        ..default()
    });
    app.insert_resource(environments)
        .insert_resource(EnvironmentRequest(environment))
        .insert_resource(materials)
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<SceneMaterial>>()
        .init_resource::<Assets<TerrainMaterial>>()
        .init_resource::<Fidelity>()
        .insert_resource(RenderDistance {
            original: Some([7.0, 3800.0]),
            override_far: Some(8000.0),
        })
        .add_systems(Update, apply_scene_fog);
    let camera = app
        .world_mut()
        .spawn((
            ViewCamera,
            Transform::from_xyz(0.0, 0.0, -3276.7998),
            Projection::custom(crate::camera::projection::GameProjection::default()),
        ))
        .id();
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0; 3]; 3]);
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    let extras = bevy::gltf::GltfExtras {
            value: r#"{"rgpre_render":{"version":1,"rob_attributes":null},"rgpre_lighting":{"version":5,"radius_fixed":0,"solid_rgb":null,"vertices":[[0,0],[64,0],[255,0]]}}"#.into(),
        };
    let book_mesh = app
        .world_mut()
        .spawn((
            MeshMaterial3d(base.clone()),
            Mesh3d(mesh.clone()),
            RenderLayers::layer(5),
            Visibility::Inherited,
        ))
        .id();
    let first = app
        .world_mut()
        .spawn((
            MeshMaterial3d(base.clone()),
            Mesh3d(mesh.clone()),
            extras.clone(),
        ))
        .id();
    let second = app
        .world_mut()
        .spawn((
            MeshMaterial3d(base.clone()),
            Mesh3d(mesh.clone()),
            extras.clone(),
        ))
        .id();
    let static_root = app.world_mut().spawn(Name::new("static")).id();
    let placed = app
        .world_mut()
        .spawn((
            MeshMaterial3d(base.clone()),
            Mesh3d(mesh.clone()),
            extras.clone(),
            ChildOf(static_root),
        ))
        .id();
    // Actor frame sources have no ROB attributes. Their solid palette is still
    // the world's selected palette, independently of filtering ownership.
    let actor_solid = app.world_mut().spawn((
            MeshMaterial3d(base.clone()),
            Mesh3d(mesh.clone()),
            bevy::gltf::GltfExtras {
                value: r#"{"rgpre_render":{"version":1,"rob_attributes":null},"rgpre_lighting":{"version":5,"radius_fixed":0,"solid_rgb":[19,31,47],"vertices":[[255,1],[255,1],[255,1]]},"rgpre_solid_palette":{"version":1,"index":173}}"#.into(),
            },
        )).id();
    let larger = app
        .world_mut()
        .spawn((
            MeshMaterial3d(base.clone()),
            Mesh3d(mesh.clone()),
            bevy::gltf::GltfExtras {
                value: extras
                    .value
                    .replace("\"radius_fixed\":0", "\"radius_fixed\":256"),
            },
        ))
        .id();
    let flagged: Vec<_> = [(0, false), (3, false), (0, true)]
        .into_iter()
        .map(|(flags, actor)| {
            let root = app
                .world_mut()
                .spawn(bevy::gltf::GltfExtras {
                    value: if actor {
                        format!(r#"{{"cyrus_actor_render":{{"version":1,"draw_flags":{flags}}}}}"#)
                    } else {
                        format!(r#"{{"rgpre_render":{{"version":1,"rob_attributes":{flags}}}}}"#)
                    },
                })
                .id();
            app.world_mut()
                .spawn((
                    MeshMaterial3d(base.clone()),
                    Mesh3d(mesh.clone()),
                    ChildOf(root),
                    bevy::gltf::GltfExtras {
                        value: extras
                            .value
                            .replace(r#""rgpre_render":{"version":1,"rob_attributes":null},"#, ""),
                    },
                ))
                .id()
        })
        .collect();
    let staged_root = app
        .world_mut()
        .spawn((crate::persistence::StagedRenderRoot, Visibility::Hidden))
        .id();
    let staged_mesh = app
        .world_mut()
        .spawn((
            ChildOf(staged_root),
            MeshMaterial3d(base.clone()),
            Mesh3d(mesh.clone()),
            extras.clone(),
        ))
        .id();
    let terrain_root = app.world_mut().spawn(Name::new("Terrain")).id();
    let terrain = app
        .world_mut()
        .spawn((MeshMaterial3d(base), Mesh3d(mesh), ChildOf(terrain_root)))
        .id();
    app.update();
    let actor_material = &app
        .world()
        .get::<MeshMaterial3d<SceneMaterial>>(actor_solid)
        .unwrap()
        .0;
    assert_eq!(
        app.world()
            .resource::<Assets<SceneMaterial>>()
            .get(actor_material)
            .unwrap()
            .extension
            .solid_color,
        Vec4::new(16.0, 28.0, 44.0, 1.0),
        "standalone actor solids use the converted world palette",
    );

    assert!(
        app.world()
            .get::<MeshMaterial3d<StandardMaterial>>(staged_mesh)
            .is_some()
    );
    assert!(
        app.world()
            .get::<MeshMaterial3d<SceneMaterial>>(staged_mesh)
            .is_none()
    );

    assert!(
        app.world()
            .get::<MeshMaterial3d<StandardMaterial>>(book_mesh)
            .is_some()
    );
    assert!(app.world().get::<RejectedLighting>(book_mesh).is_none());
    assert_eq!(
        app.world().get::<Visibility>(book_mesh),
        Some(&Visibility::Inherited)
    );
    assert!(validate_scene_materials(app.world(), &[staged_root]).is_err());
    let environments = app
        .world_mut()
        .remove_resource::<Assets<Environment>>()
        .unwrap();
    let environment_id = app.world().resource::<EnvironmentRequest>().0.id();
    let destination = environments.get(environment_id).unwrap();
    let before_meshes = app.world().resource::<Assets<Mesh>>().len();
    let invalid = app
        .world_mut()
        .spawn((
            ChildOf(staged_root),
            Mesh3d(Handle::default()),
            MeshMaterial3d::<StandardMaterial>(Handle::default()),
        ))
        .id();
    assert!(
        prepare_scene_materials(
            app.world_mut(),
            &[staged_root],
            destination,
            environment_id,
            &Fidelity::default(),
            [7.0, 3800.0],
            Vec3::ZERO,
            &destination.object_lights,
            &Default::default(),
        )
        .is_err()
    );
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), before_meshes);
    assert!(
        app.world()
            .get::<MeshMaterial3d<StandardMaterial>>(staged_mesh)
            .is_some()
    );
    app.world_mut().despawn(invalid);
    prepare_scene_materials(
        app.world_mut(),
        &[staged_root],
        destination,
        environment_id,
        &Fidelity::default(),
        [7.0, 3800.0],
        Vec3::ZERO,
        &destination.object_lights,
        &Default::default(),
    )
    .unwrap();
    validate_scene_materials(app.world(), &[staged_root]).unwrap();
    let staged_material = app
        .world()
        .get::<MeshMaterial3d<SceneMaterial>>(staged_mesh)
        .unwrap()
        .0
        .clone();
    let live_material = app
        .world()
        .get::<MeshMaterial3d<SceneMaterial>>(first)
        .unwrap()
        .0
        .clone();
    let store = app.world().resource::<Assets<SceneMaterial>>();
    assert!(
        store.get(&staged_material).unwrap().extension.fog
            == store.get(&live_material).unwrap().extension.fog
    );
    assert_eq!(
        store.get(&staged_material).unwrap().extension.lighting,
        store.get(&live_material).unwrap().extension.lighting
    );
    let removed = app
        .world_mut()
        .resource_mut::<Assets<SceneMaterial>>()
        .remove(staged_material.id())
        .unwrap();
    assert!(validate_scene_materials(app.world(), &[staged_root]).is_err());
    app.world_mut()
        .resource_mut::<Assets<SceneMaterial>>()
        .insert(staged_material.id(), removed)
        .unwrap();
    app.insert_resource(environments);
    let handle = app
        .world()
        .get::<MeshMaterial3d<SceneMaterial>>(first)
        .unwrap()
        .0
        .clone();
    let placed_handle = &app
        .world()
        .get::<MeshMaterial3d<SceneMaterial>>(placed)
        .unwrap()
        .0;
    let larger_handle = &app
        .world()
        .get::<MeshMaterial3d<SceneMaterial>>(larger)
        .unwrap()
        .0;
    assert_ne!(*placed_handle, handle);
    assert_ne!(*larger_handle, handle);
    let flag_handles: Vec<_> = flagged
        .iter()
        .map(|&entity| {
            app.world()
                .get::<MeshMaterial3d<SceneMaterial>>(entity)
                .unwrap()
                .0
                .clone()
        })
        .collect();
    assert_ne!(flag_handles[0], flag_handles[1]);
    let scene_materials = app.world().resource::<Assets<SceneMaterial>>();
    for (handle, flags, alpha) in [
        (&flag_handles[0], 0.0, AlphaMode::Opaque),
        (&flag_handles[1], 3.0, AlphaMode::Mask(0.4)),
        (&flag_handles[2], 0.0, AlphaMode::Opaque),
    ] {
        let material = scene_materials.get(handle).unwrap();
        assert_eq!(material.extension.lighting.w, flags);
        assert_eq!(material.base.alpha_mode, alpha);
    }

    let placement = &scene_materials.get(placed_handle).unwrap().extension;
    assert_eq!(
        placement.placement.w_axis,
        Vec4::new(123.0, 456.0, 789.0, 1.0)
    );
    assert_eq!(placement.lighting.y, 1.0);
    assert_eq!(
        scene_materials
            .get(larger_handle)
            .unwrap()
            .extension
            .lighting
            .x,
        1.0
    );
    let light_image = placement.lights.clone();
    assert_eq!(
        app.world()
            .resource::<Assets<Image>>()
            .get(&light_image)
            .unwrap()
            .height(),
        257
    );
    let terrain_handle = app
        .world()
        .get::<MeshMaterial3d<TerrainMaterial>>(terrain)
        .unwrap()
        .0
        .clone();
    let terrain_material = app
        .world()
        .resource::<Assets<TerrainMaterial>>()
        .get(&terrain_handle)
        .unwrap();
    assert_eq!(terrain_material.base.alpha_mode, AlphaMode::Mask(0.4));
    assert_eq!(terrain_material.extension.fog.water.y, 1.0);
    assert_eq!(
        app.world()
            .get::<MeshMaterial3d<SceneMaterial>>(second)
            .unwrap()
            .0,
        handle
    );
    assert!(
        app.world()
            .get::<MeshMaterial3d<StandardMaterial>>(first)
            .is_none()
    );
    let material = app
        .world()
        .resource::<Assets<SceneMaterial>>()
        .get(&handle)
        .unwrap();
    assert_eq!(
        material.extension.fog.ambient,
        Vec4::new(64.0, 64.0, 64.0, 0.0)
    );
    assert_eq!(
        material.extension.fog.directional,
        Vec4::new(255.0, 255.0, 255.0, 0.0)
    );
    assert_eq!(
        material.extension.fog.direction,
        Vec4::new(0.0, -1.0, 0.0, 0.0)
    );
    let mesh = app.world().get::<Mesh3d>(first).unwrap();
    assert!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&mesh.0)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_UV_1)
            .is_some()
    );
    assert_eq!(material.base.base_color, Color::srgb(0.2, 0.4, 0.6));
    assert_eq!(material.base.alpha_mode, AlphaMode::Mask(0.4));
    assert!(material.base.unlit);
    assert_eq!(material.base.cull_mode, None);
    app.world_mut()
        .get_mut::<Transform>(camera)
        .unwrap()
        .translation
        .x = -1000.0;
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Image>>()
            .get(&light_image)
            .unwrap()
            .height(),
        256
    );
    app.world_mut()
        .get_mut::<Transform>(camera)
        .unwrap()
        .translation
        .x = 0.0;
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Image>>()
            .get(&light_image)
            .unwrap()
            .height(),
        257
    );
    for (mode, override_far, expected) in [
        (Mode::Faithful, Some(8000.0), 190.0),
        (Mode::Modern, Some(8000.0), 400.0),
        (Mode::Modern, None, MODERN_RENDER_DISTANCE / 20.0),
    ] {
        app.world_mut()
            .resource_mut::<Fidelity>()
            .set(Area::Fog, mode);
        app.world_mut()
            .resource_mut::<RenderDistance>()
            .override_far = override_far;
        app.update();
        let Projection::Custom(custom) = app.world().get::<Projection>(camera).unwrap() else {
            panic!("expected game camera projection");
        };
        let crate::camera::projection::GameProjection(projection) = custom.get().unwrap();
        assert_eq!(projection.near, 0.35);
        assert_eq!(projection.far, expected);
        let material = app
            .world()
            .resource::<Assets<SceneMaterial>>()
            .get(&handle)
            .unwrap();
        assert_eq!(material.extension.fog.clipping.y, expected * 20.0);
        assert_eq!(material.extension.fog.table, [Vec4::ZERO; 16]);
        let terrain_material = app
            .world()
            .resource::<Assets<TerrainMaterial>>()
            .get(&terrain_handle)
            .unwrap();
        assert_eq!(
            terrain_material.extension.fog.clipping,
            material.extension.fog.clipping
        );
        assert_eq!(terrain_material.extension.fog.water.y, 1.0);
    }
    for entity in [first, second, terrain] {
        app.world_mut().despawn(entity);
    }
    app.world_mut()
        .resource_mut::<RenderDistance>()
        .override_far = Some(9000.0);
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<SceneMaterial>>()
            .get(&handle)
            .unwrap()
            .extension
            .fog
            .clipping
            .y,
        MODERN_RENDER_DISTANCE,
        "retained materials without scene entities must not be uploaded again"
    );
    assert_eq!(
        app.world()
            .resource::<Assets<TerrainMaterial>>()
            .get(&terrain_handle)
            .unwrap()
            .extension
            .fog
            .clipping
            .y,
        MODERN_RENDER_DISTANCE
    );
}
