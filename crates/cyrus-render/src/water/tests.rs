//! Tests for `water`.
use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::PrimitiveTopology;
use std::time::Duration;

/// A provider moving the waves in the terrain shader leaves the mesh on the base grid.
fn shader_waves(app: &mut App, on: bool) {
    let mut inputs = app
        .world_mut()
        .get_resource_or_insert_with(crate::hooks::EffectSlots::default);
    inputs.0.clear();
    if on {
        inputs.0.insert(
            crate::hooks::TERRAIN_SURFACE.into(),
            [1.0, 0.0, 1.2, CELL_SIZE],
        );
    }
    app.update();
}

#[test]
fn documented_wave_samples_have_the_bias_and_export_sign() {
    let water = Water {
        parameters: [24.0, 512.0, 0.0],
        side: 2,
        animated_vertices: vec![false, false, false, true],
    };
    for (ticks, expected) in [(0, -0.6), (1, 0.6), (2, 1.8), (3, 0.6), (4, -0.6)] {
        assert!((displacement(&water, 3, ticks) - expected).abs() < 0.00001);
    }
    let spatial = Water {
        parameters: [24.0, 0.0, 256.0],
        ..water
    };
    assert!((displacement(&spatial, 0, 0) - 0.6).abs() < 0.00001);
    assert!((displacement(&spatial, 3, 0) + 0.6).abs() < 0.00001);
}

#[test]
fn wave_uses_initialized_rounded_angle_samples() {
    let water = Water {
        parameters: [24.0, 1.0, 0.0],
        side: 2,
        animated_vertices: vec![false, false, false, true],
    };
    // Inferred wave displacement from observed initialized samples and published wave rules.
    for (ticks, expected) in [(777, 0x3fbc_5e68), (1536, 0x3f19_99a0), (1901, 0xbef5_c510)] {
        assert_eq!(displacement(&water, 3, ticks).to_bits(), expected);
    }
}

#[test]
fn moving_window_rebuilds_base_normals_without_waiting_for_a_tick() {
    let mut app = App::new();
    let camera = app
        .world_mut()
        .spawn((
            Camera::default(),
            crate::camera::ViewCamera,
            GlobalTransform::from_translation(Vec3::new(-5.0 * CELL_SIZE, 0.0, -20.0 * CELL_SIZE)),
        ))
        .id();
    let mut environments = Assets::<Environment>::default();
    let mut selected = vec![false; 40 * 40];
    selected[20 * 40 + 20] = true;
    let environment = environments.add(Environment {
        world_palette: Vec::new(),
        effects: None,
        terrain_heights: Some(cyrus_assets::environment::TerrainHeights {
            side: 40,
            offset: 0,
            heights: vec![0.0; 1600],
        }),
        texture_scale: [1, 1],
        water_textures: Vec::new(),
        object_lights: Vec::new(),
        prelighting: Default::default(),
        model_lighting: Default::default(),
        sky: None,
        background: [0; 3],
        clipping: [7.0, 3800.0],
        fog_table: [[0; 4]; 16],
        terrain_lighting: None,
        water: Some(Water {
            parameters: [24.0, 512.0, 0.0],
            side: 40,
            animated_vertices: selected,
        }),
    });
    app.insert_resource(environments)
        .insert_resource(EnvironmentRequest(environment))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<WaterPlayback>()
        .init_resource::<Fidelity>()
        .init_resource::<Time<Real>>()
        .add_systems(Update, animate_water);
    let base: Vec<_> = (0..40 * 40)
        .map(|i| {
            [
                -(i % 40) as f32 * CELL_SIZE,
                0.0,
                -(i / 40) as f32 * CELL_SIZE,
            ]
        })
        .collect();
    let mut mesh = triangle(base);
    mesh.insert_indices(bevy::mesh::Indices::U32(
        (0..39)
            .flat_map(|row| {
                (0..39).flat_map(move |x| {
                    let a = row * 40 + x;
                    [a, a + 41, a + 1, a + 41, a, a + 40]
                })
            })
            .collect(),
    ));
    let original = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    let terrain = app
        .world_mut()
        .spawn((
            Name::new("Terrain"),
            Mesh3d(original),
            GlobalTransform::IDENTITY,
        ))
        .id();
    app.update();
    let animated = app.world().get::<Mesh3d>(terrain).unwrap().0.clone();
    let camera_height = |app: &App| {
        let source = app.world().resource::<EnvironmentRequest>().0.id();
        let environment = app
            .world()
            .resource::<Assets<Environment>>()
            .get(source)
            .unwrap();
        let view = app
            .world()
            .resource::<WaterPlayback>()
            .camera_terrain(source, environment)
            .unwrap();
        cyrus_script::script::camera::sample_terrain([20 * 256, 20 * 256], &view)
            .unwrap()
            .0
    };
    assert_eq!(camera_height(&app), 12.0);
    assert_eq!(positions(&app, &animated)[820][1], -0.6);
    let normal = |app: &App| {
        let mesh = app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&animated)
            .unwrap();
        let VertexAttributeValues::Float32x3(normals) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap()
        else {
            panic!("missing normals")
        };
        normals[819]
    };
    assert_ne!(normal(&app), [0.0, 0.99609375, 0.0]);
    app.world_mut()
        .entity_mut(camera)
        .insert(GlobalTransform::from_translation(Vec3::new(
            -4.0 * CELL_SIZE,
            0.0,
            -20.0 * CELL_SIZE,
        )));
    app.update();
    assert_eq!(positions(&app, &animated)[820][1], 0.0);
    assert_eq!(camera_height(&app), 0.0);
    assert_eq!(normal(&app), [0.0, 0.99609375, 0.0]);
    app.world_mut()
        .entity_mut(camera)
        .insert(GlobalTransform::from_translation(Vec3::new(
            -5.0 * CELL_SIZE,
            0.0,
            -20.0 * CELL_SIZE,
        )));
    app.update();
    assert_eq!(positions(&app, &animated)[820][1], -0.6);
    assert_ne!(normal(&app), [0.0, 0.99609375, 0.0]);

    app.world_mut()
        .entity_mut(camera)
        .insert(GlobalTransform::from_translation(Vec3::new(
            0.0,
            0.0,
            -20.0 * CELL_SIZE,
        )));
    app.insert_resource(crate::fog::RenderDistance {
        original: Some([7.0, 3800.0]),
        override_far: Some(1300.0),
    });
    app.world_mut()
        .resource_mut::<Fidelity>()
        .set(Area::Fog, Mode::Modern);
    app.update();
    assert_eq!(positions(&app, &animated)[820][1], 0.0);
    app.world_mut()
        .resource_mut::<crate::fog::RenderDistance>()
        .override_far = Some(7600.0);
    app.update();
    assert_eq!(
        camera_height(&app),
        0.0,
        "Modern frustum must not expand camera retained-height admission"
    );
    assert_eq!(positions(&app, &animated)[820][1], -0.6);
    app.world_mut()
        .resource_mut::<Fidelity>()
        .set(Area::Fog, Mode::Faithful);
    app.update();
    assert_eq!(positions(&app, &animated)[820][1], 0.0);
}

fn triangle(positions: Vec<[f32; 3]>) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_NORMAL,
        vec![[0.0, 1.0, 0.0]; positions.len()],
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0; 2]; positions.len()]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh
}

fn positions(app: &App, handle: &Handle<Mesh>) -> Vec<[f32; 3]> {
    let mesh = app.world().resource::<Assets<Mesh>>().get(handle).unwrap();
    match mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
        VertexAttributeValues::Float32x3(positions) => positions.clone(),
        _ => panic!("wrong position format"),
    }
}

#[test]
fn wave_ticks_update_the_window_exactly_as_a_complete_rebuild() {
    let side = 48;
    let heights: Vec<f32> = (0..side * side)
        .map(|i| ((i * 7919) % 211) as f32 * 3.0 - 300.0)
        .collect();
    let mut environments = Assets::<Environment>::default();
    let environment = environments.add(Environment {
        world_palette: Vec::new(),
        effects: None,
        terrain_heights: Some(cyrus_assets::environment::TerrainHeights {
            side,
            offset: 0,
            heights: heights.clone(),
        }),
        texture_scale: [1, 1],
        water_textures: Vec::new(),
        object_lights: Vec::new(),
        prelighting: Default::default(),
        model_lighting: Default::default(),
        sky: None,
        background: [0; 3],
        clipping: [7.0, 3800.0],
        fog_table: [[0; 4]; 16],
        terrain_lighting: None,
        water: Some(Water {
            parameters: [24.0, 37.0, 5.0],
            side,
            animated_vertices: (0..side * side).map(|i| i % 3 != 0).collect(),
        }),
    });
    let mut app = App::new();
    app.world_mut().spawn((
        Camera::default(),
        crate::camera::ViewCamera,
        GlobalTransform::from_translation(Vec3::new(-20.0 * CELL_SIZE, 0.0, -25.0 * CELL_SIZE)),
    ));
    app.insert_resource(environments)
        .insert_resource(EnvironmentRequest(environment))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<WaterPlayback>()
        .init_resource::<Fidelity>()
        .init_resource::<Time<Real>>()
        .add_systems(Update, animate_water);
    let base: Vec<_> = (0..side * side)
        .map(|i| {
            [
                -((i % side) as f32) * CELL_SIZE,
                -heights[i] / 20.0,
                -((i / side) as f32) * CELL_SIZE,
            ]
        })
        .collect();
    let mut mesh = triangle(base);
    mesh.insert_indices(bevy::mesh::Indices::U32(
        (0..side as u32 - 1)
            .flat_map(|row| {
                (0..side as u32 - 1).flat_map(move |x| {
                    let a = row * side as u32 + x;
                    [
                        a,
                        a + side as u32 + 1,
                        a + 1,
                        a + side as u32 + 1,
                        a,
                        a + side as u32,
                    ]
                })
            })
            .collect(),
    ));
    let original = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    app.world_mut().spawn((
        Name::new("Terrain"),
        Mesh3d(original),
        GlobalTransform::IDENTITY,
    ));
    let start = app.world().resource::<Time<Real>>().startup();
    let advance = |app: &mut App, seconds: f64| {
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .update_with_instant(start + Duration::from_secs_f64(seconds));
        app.update();
    };
    advance(&mut app, 0.0);
    let snapshot = |app: &App| {
        let playback = app.world().resource::<WaterPlayback>();
        let bits = |values: &[[f32; 3]]| -> Vec<[u32; 3]> {
            values.iter().map(|v| v.map(f32::to_bits)).collect()
        };
        (
            playback.tick,
            bits(&playback.grid),
            bits(&playback.normals),
            bits(&playback.rgb),
            playback
                .engine_heights
                .iter()
                .map(|h| h.to_bits())
                .collect::<Vec<_>>(),
        )
    };
    for seconds in [0.06, 0.2, 0.31, 1.7] {
        advance(&mut app, seconds);
        let incremental = snapshot(&app);
        app.world_mut().resource_mut::<WaterPlayback>().tick = None;
        advance(&mut app, seconds);
        assert_eq!(incremental, snapshot(&app), "after {seconds} s");
    }
}

#[test]
fn water_edge_retains_base_lighting_until_another_wave_vertex_admits_it() {
    let mut app = App::new();
    app.world_mut().spawn((
        Camera::default(),
        crate::camera::ViewCamera,
        GlobalTransform::IDENTITY,
    ));
    let mut environments = Assets::<Environment>::default();
    let mut water = Water {
        parameters: [24.0, 512.0, 0.0],
        side: 5,
        animated_vertices: vec![false; 25],
    };
    water.animated_vertices[12] = true;
    let environment = Environment {
        world_palette: Vec::new(),
        effects: None,
        terrain_heights: Some(cyrus_assets::environment::TerrainHeights {
            side: 5,
            offset: 0,
            heights: vec![0.0; 25],
        }),
        texture_scale: [1, 1],
        water_textures: Vec::new(),
        object_lights: Vec::new(),
        prelighting: Default::default(),
        model_lighting: Default::default(),
        sky: None,
        background: [0; 3],
        clipping: [7.0, 3800.0],
        fog_table: [[0; 4]; 16],
        terrain_lighting: Some(cyrus_assets::environment::TerrainLighting {
            side: 5,
            ambient: [32.0; 3],
            directional: [128.0; 3],
            direction: [0.0, -1.0, 0.0],
        }),
        water: Some(water),
    };
    let first_world = environments.add(environment);
    app.insert_resource(environments)
        .insert_resource(EnvironmentRequest(first_world.clone()))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<WaterPlayback>()
        .init_resource::<Fidelity>()
        .init_resource::<Time<Real>>()
        .add_systems(Update, animate_water);
    let base: Vec<_> = (0..25)
        .map(|i| {
            [
                -(i % 5) as f32 * CELL_SIZE,
                0.0,
                -(i / 5) as f32 * CELL_SIZE,
            ]
        })
        .collect();
    let mut mesh = triangle(base.clone());
    let mut indices = Vec::new();
    for row in 0..4 {
        for x in 0..4 {
            let a = row * 5 + x;
            indices.extend([a, a + 6, a + 1, a + 6, a, a + 5]);
        }
    }
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));
    let original = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    let entity = app
        .world_mut()
        .spawn((
            Name::new("Terrain"),
            Mesh3d(original.clone()),
            GlobalTransform::IDENTITY,
        ))
        .id();
    let sample = |app: &App, vertex| {
        let handle = &app.world().get::<Mesh3d>(entity).unwrap().0;
        let mesh = app.world().resource::<Assets<Mesh>>().get(handle).unwrap();
        let Some(VertexAttributeValues::Float32x3(normals)) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
        else {
            panic!("missing normals")
        };
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("missing colors")
        };
        (normals[vertex], colors[vertex])
    };
    let retained = (
        [0.0, 0.99609375, 0.0],
        [159.5 / 255.0, 159.5 / 255.0, 159.5 / 255.0, 1.0],
    );
    app.update();
    // Raw-row (+1,+1) is the omitted engine-grid (+1,-1) diagonal.
    assert_eq!(sample(&app, 18), retained);
    assert_ne!(sample(&app, 17).0, retained.0);
    assert_eq!(positions(&app, &original), base);
    app.world_mut()
        .resource_mut::<Time<Real>>()
        .advance_by(Duration::from_millis(110));
    app.update();
    assert_eq!(sample(&app, 18), retained);
    // A provider moving the waves in the shader and then stopping hands water back to the
    // original wave.
    shader_waves(&mut app, true);
    shader_waves(&mut app, false);
    assert_eq!(
        sample(&app, 18),
        retained,
        "mod normals must not enter faithful retention"
    );

    let mut next = app
        .world_mut()
        .resource_mut::<Assets<Environment>>()
        .remove(&first_world)
        .unwrap();
    next.water.as_mut().unwrap().animated_vertices[19] = true;
    let next_world = app
        .world_mut()
        .resource_mut::<Assets<Environment>>()
        .add(next);
    app.world_mut().resource_mut::<EnvironmentRequest>().0 = next_world;
    app.update();
    assert_ne!(
        sample(&app, 18).0,
        retained.0,
        "a second selected water vertex admits the edge"
    );
    assert_ne!(sample(&app, 18).1, retained.1);
    assert_eq!(positions(&app, &original), base);
}

#[test]
fn terrain_playback_keeps_shared_assets_and_normals_and_restores_on_world_change() {
    let mut app = App::new();
    let initial_camera = app
        .world_mut()
        .spawn((
            Camera::default(),
            crate::camera::ViewCamera,
            GlobalTransform::IDENTITY,
        ))
        .id();
    let mut environments = Assets::<Environment>::default();
    let outdoor = environments.add(Environment {
        world_palette: Vec::new(),
        effects: None,
        terrain_heights: Some(cyrus_assets::environment::TerrainHeights {
            side: 2,
            offset: 0,
            heights: vec![0.0; 4],
        }),
        texture_scale: [1, 1],
        water_textures: Vec::new(),
        object_lights: Vec::new(),
        prelighting: Default::default(),
        model_lighting: Default::default(),
        sky: None,
        background: [0; 3],
        clipping: [7.0, 3800.0],
        fog_table: [[0; 4]; 16],
        terrain_lighting: Some(cyrus_assets::environment::TerrainLighting {
            side: 2,
            ambient: [64.0; 3],
            directional: [128.0; 3],
            direction: [0.0, -1.0, 0.0],
        }),
        water: Some(Water {
            parameters: [24.0, 512.0, 0.0],
            side: 2,
            animated_vertices: vec![false, false, false, true],
        }),
    });
    app.insert_resource(environments)
        .insert_resource(EnvironmentRequest(outdoor.clone()))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<WaterPlayback>()
        .init_resource::<Fidelity>()
        .init_resource::<Time<Real>>()
        .add_systems(Update, animate_water);
    let a = [
        [0.0, 0.0, 0.0],
        [-CELL_SIZE, 0.0, -CELL_SIZE],
        [-CELL_SIZE, 0.0, 0.0],
    ];
    let b = [a[1], a[0], [0.0, 0.0, -CELL_SIZE]];
    let first = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(triangle(a.to_vec()));
    let second = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(triangle(b.to_vec()));
    let parent = app.world_mut().spawn(Name::new("Terrain")).id();
    let entity = app
        .world_mut()
        .spawn((
            Mesh3d(first.clone()),
            ChildOf(parent),
            GlobalTransform::IDENTITY,
        ))
        .id();
    let other = app
        .world_mut()
        .spawn((
            Mesh3d(second.clone()),
            ChildOf(parent),
            GlobalTransform::IDENTITY,
        ))
        .id();
    // An ordinary model can share a mesh with terrain without receiving waves.
    let model = app.world_mut().spawn(Mesh3d(first.clone())).id();
    app.update();
    let animated = app.world().get::<Mesh3d>(entity).unwrap().0.clone();
    let animated_other = app.world().get::<Mesh3d>(other).unwrap().0.clone();
    assert_ne!(animated, first);
    let colors = |app: &App, handle: &Handle<Mesh>| {
        let mesh = app.world().resource::<Assets<Mesh>>().get(handle).unwrap();
        match mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap() {
            VertexAttributeValues::Float32x4(values) => values.clone(),
            _ => panic!("wrong terrain color format"),
        }
    };
    let initial_colors = colors(&app, &animated);
    assert_eq!(initial_colors[1], colors(&app, &animated_other)[0]);
    assert!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&first)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_COLOR)
            .is_none()
    );
    assert_eq!(positions(&app, &first), a);
    assert_eq!(app.world().get::<Mesh3d>(model).unwrap().0, first);
    assert!((positions(&app, &animated)[1][1] + 0.6).abs() < 0.00001);
    assert_eq!(positions(&app, &animated)[0], a[0]);
    let meshes = app.world().resource::<Assets<Mesh>>();
    let normal = |handle: &Handle<Mesh>, vertex: usize| match meshes
        .get(handle)
        .unwrap()
        .attribute(Mesh::ATTRIBUTE_NORMAL)
        .unwrap()
    {
        VertexAttributeValues::Float32x3(normals) => normals[vertex],
        _ => panic!("wrong normal format"),
    };
    assert_eq!(normal(&animated, 1), normal(&animated_other, 0));
    assert_ne!(normal(&animated, 1), [0.0, 1.0, 0.0]);
    assert_eq!(positions(&app, &animated)[0], a[0]);
    assert_eq!(positions(&app, &first), a);
    // Returning to the original wave within the same tick restores its exact displacement.
    assert!((positions(&app, &animated)[1][1] + 0.6).abs() < 0.00001);
    // The terrain shader moving the waves keeps the base grid, and handing them back restores it.
    shader_waves(&mut app, true);
    assert!((positions(&app, &animated)[1][1] + 0.6).abs() > 0.00001);
    shader_waves(&mut app, false);
    assert!((positions(&app, &animated)[1][1] + 0.6).abs() < 0.00001);
    // Render updates in the same BIOS tick leave the mesh unchanged.
    app.update();
    assert!((positions(&app, &animated)[1][1] + 0.6).abs() < 0.00001);
    app.world_mut()
        .resource_mut::<Time<Real>>()
        .advance_by(Duration::from_millis(110));
    app.update();
    assert!((positions(&app, &animated)[1][1] - 1.8).abs() < 0.00001);
    assert_ne!(colors(&app, &animated), initial_colors);
    app.world_mut().resource_mut::<EnvironmentRequest>().0 = Handle::default();
    app.update();
    assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, first);
    assert_eq!(app.world().get::<Mesh3d>(other).unwrap().0, second);
    app.world_mut().resource_mut::<EnvironmentRequest>().0 = outdoor;
    app.update();
    let rebound = &app.world().get::<Mesh3d>(entity).unwrap().0;
    assert!(
        (positions(&app, rebound)[1][1] - 1.8).abs() < 0.00001,
        "world changes must not reset wave time"
    );
    let disabled = app
        .world_mut()
        .resource_mut::<Assets<Environment>>()
        .add(Environment {
            world_palette: Vec::new(),
            effects: None,
            terrain_heights: Some(cyrus_assets::environment::TerrainHeights {
                side: 2,
                offset: 0,
                heights: vec![0.0; 4],
            }),
            texture_scale: [1, 1],
            water_textures: Vec::new(),
            object_lights: Vec::new(),
            prelighting: Default::default(),
            model_lighting: Default::default(),
            sky: None,
            background: [0; 3],
            clipping: [7.0, 3800.0],
            fog_table: [[0; 4]; 16],
            terrain_lighting: None,
            water: Some(Water {
                parameters: [0.0, 512.0, 0.0],
                side: 2,
                animated_vertices: vec![false, false, false, true],
            }),
        });
    app.world_mut().resource_mut::<EnvironmentRequest>().0 = disabled;
    app.update();
    let disabled_mesh = &app.world().get::<Mesh3d>(entity).unwrap().0;
    assert_eq!(positions(&app, disabled_mesh), a);
    assert_eq!(positions(&app, &first), a);
    let dry = app
        .world_mut()
        .resource_mut::<Assets<Environment>>()
        .add(Environment {
            world_palette: Vec::new(),
            effects: None,
            terrain_heights: Some(cyrus_assets::environment::TerrainHeights {
                side: 2,
                offset: 0,
                heights: vec![0.0; 4],
            }),
            texture_scale: [1, 1],
            water_textures: Vec::new(),
            object_lights: Vec::new(),
            prelighting: Default::default(),
            model_lighting: Default::default(),
            sky: None,
            background: [0; 3],
            clipping: [7.0, 3800.0],
            fog_table: [[0; 4]; 16],
            water: None,
            terrain_lighting: Some(cyrus_assets::environment::TerrainLighting {
                side: 2,
                ambient: [32.0, 64.0, 128.0],
                directional: [0.0; 3],
                direction: [0.0, -1.0, 0.0],
            }),
        });
    app.world_mut().resource_mut::<EnvironmentRequest>().0 = dry;
    app.update();
    let dry_mesh = app.world().get::<Mesh3d>(entity).unwrap().0.clone();
    assert_eq!(positions(&app, &dry_mesh), a);
    assert_eq!(
        colors(&app, &dry_mesh),
        vec![[32.0 / 255.0, 64.0 / 255.0, 128.0 / 255.0, 1.0]; 3]
    );
    app.world_mut()
        .resource_mut::<Fidelity>()
        .set(Area::Lighting, Mode::Modern);
    app.update();
    assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().0, dry_mesh);
    assert_eq!(positions(&app, &first), a);
    assert!(
        app.world()
            .get::<crate::terrain::TextureAdmission>(entity)
            .unwrap()
            .0,
        "modern lighting draws the whole terrain, so its texture animations must play"
    );
    // Modern lighting draws the unprojected terrain; the camera preparation below is Faithful's.
    app.world_mut()
        .resource_mut::<Fidelity>()
        .set(Area::Lighting, Mode::Faithful);
    app.world_mut().despawn(entity);
    app.world_mut().despawn(other);
    let replacement = app
        .world_mut()
        .spawn((
            Mesh3d(first.clone()),
            ChildOf(parent),
            GlobalTransform::IDENTITY,
        ))
        .id();
    app.world_mut()
        .spawn((Mesh3d(second), ChildOf(parent), GlobalTransform::IDENTITY));
    app.update();
    let rebound = app.world().get::<Mesh3d>(replacement).unwrap().0.clone();
    assert_ne!(
        rebound, first,
        "reloading the same world must bind its new terrain entities"
    );
    assert_eq!(colors(&app, &rebound), colors(&app, &dry_mesh));
    app.world_mut()
        .entity_mut(replacement)
        .insert(GlobalTransform::IDENTITY);
    let mut camera = Camera::default();
    camera.computed.clip_from_view =
        bevy::camera::CameraProjection::get_clip_from_view(&PerspectiveProjection {
            fov: std::f32::consts::FRAC_PI_2,
            aspect_ratio: 4.0 / 3.0,
            near: 0.35,
            ..Default::default()
        });
    camera.computed.target_info = Some(bevy::camera::RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.0,
    });
    let pose = Transform::from_xyz(0.0, 50.0, 50.0).looking_at(Vec3::ZERO, Vec3::Y);
    app.world_mut().despawn(initial_camera);
    let camera_entity = app
        .world_mut()
        .spawn((
            crate::camera::ViewCamera,
            camera,
            GlobalTransform::from(pose),
        ))
        .id();
    app.update();
    let projected = |app: &App| {
        let meshes = app.world().resource::<Assets<Mesh>>();
        match meshes
            .get(&rebound)
            .unwrap()
            .attribute(crate::terrain::PROJECTED)
            .unwrap()
        {
            VertexAttributeValues::Float32x4(v) => v.clone(),
            _ => panic!("wrong prepared terrain format"),
        }
    };
    let initial = projected(&app);
    assert_eq!(initial.len(), 3);
    app.update();
    assert_eq!(projected(&app), initial);
    app.world_mut()
        .get_mut::<Camera>(camera_entity)
        .unwrap()
        .computed
        .target_info
        .as_mut()
        .unwrap()
        .physical_size *= 2;
    app.update();
    let resized = projected(&app);
    assert_ne!(initial, resized);
    assert_eq!(resized.len(), 3);
    app.world_mut()
        .get_mut::<GlobalTransform>(camera_entity)
        .unwrap()
        .clone_from(&GlobalTransform::from(
            Transform::from_xyz(10.0, 50.0, 50.0).with_rotation(pose.rotation),
        ));
    app.update();
    assert_ne!(projected(&app), resized);
    assert_eq!(positions(&app, &first), a);
    let forward_pose = *app.world().get::<GlobalTransform>(camera_entity).unwrap();
    *app.world_mut()
        .get_mut::<GlobalTransform>(camera_entity)
        .unwrap() = GlobalTransform::from(
        pose.with_rotation(pose.rotation * Quat::from_rotation_y(std::f32::consts::PI)),
    );
    app.update();
    assert_eq!(
        *app.world().get::<Visibility>(replacement).unwrap(),
        Visibility::Hidden
    );
    assert!(!positions(&app, &rebound).is_empty());
    *app.world_mut()
        .get_mut::<GlobalTransform>(camera_entity)
        .unwrap() = forward_pose;
    app.update();
    assert_eq!(
        *app.world().get::<Visibility>(replacement).unwrap(),
        Visibility::Inherited
    );
    app.world_mut().despawn(camera_entity);
    app.update();
    assert_eq!(positions(&app, &rebound), a);
    assert_eq!(
        colors(&app, &rebound),
        vec![[32.0 / 255.0, 64.0 / 255.0, 128.0 / 255.0, 1.0]; 3]
    );
}
