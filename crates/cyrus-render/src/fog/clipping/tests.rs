//! Tests for `clipping`.
use super::*;

fn material() -> ModelExtension {
    ModelExtension {
        solid_color: Vec4::ZERO,
        chroma_key: Vec4::ZERO,
        texture_layout: UVec4::ZERO,
        texture_scale: Vec4::ZERO,
        fog: super::super::FogExtension {
            ambient: Vec4::ZERO,
            directional: Vec4::ZERO,
            direction: Vec4::ZERO,
            lighting: Vec4::ZERO,
            color: Vec4::ZERO,
            clipping: Vec4::new(1.0, 100.0, 0.0, 0.0),
            water: Vec4::ZERO,
            obstruction: Vec4::ZERO,
            table: [Vec4::ZERO; 16],
        },
        lights: Handle::default(),
        placement: Mat4::IDENTITY,
        lighting: Vec4::ZERO,
        compositing: Vec4::splat(-1.0),
        calm_water: false,
        camera_subject: false,
    }
}

fn model() -> Model {
    Model::parse(r#"{"rgpre_admission":{"version":1,"radius_fixed":768,"polygons":[{"vertices":[0,1,2],"normal":[0,0,1]}]}}"#).unwrap().unwrap()
}

#[test]
fn generated_material_parts_use_active_draw_layers_in_both_lighting_modes() {
    let mut world = World::new();
    let layers = RenderLayers::layer(3);
    let draw = world.spawn(layers.clone()).id();
    let source = world
        .spawn((
            RenderLayers::none(),
            Source {
                draw,
                polygons: model(),
                pixels: None,
                previous: None,
                pending: true,
            },
        ))
        .id();
    assert_eq!(model_render_layers(&world, source), Some(layers.clone()));
    world.entity_mut(draw).insert(RenderLayers::none());
    world
        .entity_mut(source)
        .insert((layers.clone(), ModernDrawn(layers.clone())));
    assert_eq!(model_render_layers(&world, source), Some(layers.clone()));
    let unclipped = world.spawn(layers.clone()).id();
    assert_eq!(model_render_layers(&world, unclipped), Some(layers));
}

fn mesh() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [-0.25 / 20., 0.25 / 20., -0.5 / 20.],
            [0.25 / 20., 0.25 / 20., -2. / 20.],
            [0., -0.25 / 20., -2. / 20.],
        ],
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0., 0., 1.]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0., 0.], [1., 0.], [0., 1.]]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0., 1.]; 3]);
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_COLOR,
        vec![
            [20. / 255., 40. / 255., 60. / 255., 0.],
            [100. / 255., 120. / 255., 140. / 255., 0.],
            [180. / 255., 200. / 255., 220. / 255., 0.],
        ],
    );
    mesh
}

#[test]
fn animated_facing_uses_frame_face_normal_without_changing_shading() {
    let mut source = mesh();
    // The shading normal faces away, but the frame polygon faces the camera.
    source.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0., 0., -1.]; 3]);
    source.insert_attribute(
        crate::animation::ATTRIBUTE_FACE_NORMAL,
        vec![[0., 0., 1.]; 3],
    );
    let draw = |source: &Mesh| {
        draw_mesh(
            source,
            &model(),
            None,
            Mat4::IDENTITY,
            Mat4::IDENTITY,
            Vec2::ONE,
            [640., 480.],
            &material(),
            &Image::default(),
            true,
            &mut Preparation::default(),
        )
        .unwrap()
    };
    assert_eq!(draw(&source).count_vertices(), 6);
    assert_eq!(
        source.attribute(Mesh::ATTRIBUTE_NORMAL),
        Some(&VertexAttributeValues::Float32x3(vec![[0., 0., -1.]; 3]))
    );
    // A subsequent frame turns the polygon away while retaining its shading.
    source.insert_attribute(
        crate::animation::ATTRIBUTE_FACE_NORMAL,
        vec![[0., 0., -1.]; 3],
    );
    assert_eq!(draw(&source).count_vertices(), 0);
}

#[test]
fn solid_tint_precedes_clipping_and_is_not_reapplied_to_retained_rgb() {
    let mut source = mesh();
    source.remove_attribute(Mesh::ATTRIBUTE_COLOR);
    let mut material = material();
    material.fog.ambient = Vec4::splat(128.0);
    material.solid_color = Vec4::new(16.0, 28.0, 44.0, 1.0);
    assert_eq!(
        light_colors(&source, Mat4::IDENTITY, &material, &Image::default()).unwrap(),
        vec![[8.0, 14.0, 22.0, 1.0]; 3]
    );
    material.solid_color = Vec4::new(0.0, 0.0, 0.0, 1.0);
    assert_eq!(
        light_colors(&source, Mat4::IDENTITY, &material, &Image::default()).unwrap(),
        vec![[0.0, 0.0, 0.0, 1.0]; 3]
    );
    source.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0, 1.0, 1.0, 1.0]; 3]);
    assert_eq!(
        light_colors(&source, Mat4::IDENTITY, &material, &Image::default()).unwrap(),
        vec![[255.0, 255.0, 255.0, 1.0]; 3]
    );
}

#[test]
fn near_crossing_clips_source_rgb_and_keeps_pose_topology() {
    let source = mesh();
    let mut clip = Preparation::default();
    let draw = draw_mesh(
        &source,
        &model(),
        None,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Vec2::ONE,
        [640.0, 480.0],
        &material(),
        &Image::default(),
        false,
        &mut clip,
    )
    .unwrap();
    assert_eq!(source.count_vertices(), 3);
    assert_eq!(draw.count_vertices(), 6);
    let Some(VertexAttributeValues::Float32x4(colors)) = draw.attribute(Mesh::ATTRIBUTE_COLOR)
    else {
        panic!("missing clipped colors")
    };
    // Original-instruction near-edge RGB, before screen interpolation.
    for (actual, expected) in colors[0][..3]
        .iter()
        .zip([73.333336, 93.333336, 113.333336])
    {
        assert!((actual * 255.0 - expected).abs() < 0.00002);
    }
    assert!((colors[0][0] * 255.0 - 126.66667).abs() > 50.0);
    assert_eq!(colors[0], colors[3]);
    // A subsequent pose can replace the original three positions without clipped indices.
    let mut moved = source.clone();
    moved.insert_attribute(
        crate::animation::ATTRIBUTE_FACE_NORMAL,
        vec![[0., 0., 1.]; 3],
    );
    moved.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [-0.25 / 20., 0.25 / 20., -2. / 20.],
            [0.25 / 20., 0.25 / 20., -2. / 20.],
            [0., -0.25 / 20., -2. / 20.],
        ],
    );
    let draw = draw_mesh(
        &moved,
        &model(),
        None,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Vec2::ONE,
        [640.0, 480.0],
        &material(),
        &Image::default(),
        true,
        &mut clip,
    )
    .unwrap();
    assert_eq!(draw.count_vertices(), 3);
    assert_eq!(moved.count_vertices(), 3);
}
#[test]
fn clipped_model_uses_source_pixels_before_texture_setup() {
    let mut source = mesh();
    source.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[99.0, -77.0]; 3]);
    let mut material = material();
    material.texture_layout = UVec4::new(64, 64, 1, 1);
    material.texture_scale = Vec4::new(4.0, 4.0, 2.0, 0.0);
    let pixels = [[0.0, 0.0], [64.0, 0.0], [0.0, 64.0]];
    let draw = draw_mesh(
        &source,
        &model(),
        Some(&pixels),
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Vec2::ONE,
        [640.0, 480.0],
        &material,
        &Image::default(),
        false,
        &mut Preparation::default(),
    )
    .unwrap();
    let Some(VertexAttributeValues::Float32x2(uv)) = draw.attribute(Mesh::ATTRIBUTE_UV_0) else {
        panic!("missing clipped texture coordinates")
    };
    assert_eq!(uv[0][0], 0.0);
    assert!((uv[0][1] - 85.333336).abs() < 0.00002);
    assert_eq!(draw.count_vertices(), 6);
    for attribute in crate::terrain::TEXTURE {
        let Some(VertexAttributeValues::Uint32x4(planes)) = draw.attribute(attribute) else {
            panic!("missing fixed texture plane")
        };
        assert_eq!(planes.len(), 6);
        assert_eq!(planes[0], planes[1]);
        assert_eq!(planes[1], planes[2]);
    }
}

#[test]
fn prepared_model_projects_on_the_original_sixteenth_pixel_grid() {
    let mut source = mesh();
    source.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [-0.12345 / 20.0, 0.23456 / 20.0, -2.0 / 20.0],
            [0.25 / 20.0, 0.25 / 20.0, -2.0 / 20.0],
            [0.0, -0.25 / 20.0, -2.0 / 20.0],
        ],
    );
    for (viewport, expected) in [
        ([640.0, 480.0], [300.25, 211.875, 0.1, 0.0]),
        ([1280.0, 960.0], [600.5, 423.6875, 0.1, 0.0]),
    ] {
        let draw = draw_mesh(
            &source,
            &model(),
            None,
            Mat4::IDENTITY,
            Mat4::IDENTITY,
            Vec2::ONE,
            viewport,
            &material(),
            &Image::default(),
            false,
            &mut Preparation::default(),
        )
        .unwrap();
        let Some(VertexAttributeValues::Float32x4(projected)) = draw.attribute(PROJECTED) else {
            panic!("missing model projection");
        };
        assert_eq!(projected[0], expected);
        assert_eq!(
            draw.attribute(Mesh::ATTRIBUTE_POSITION),
            source.attribute(Mesh::ATTRIBUTE_POSITION)
        );
    }
}

#[test]
fn model_color_planes_use_the_original_top_edge_anchor() {
    let mut source = mesh();
    source.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [-8.0 / 20.0, 8.0 / 20.0, -8.0 / 20.0],
            [0.0, 8.0 / 20.0, -8.0 / 20.0],
            [-8.0 / 20.0, 0.0, -8.0 / 20.0],
        ],
    );
    let draw = draw_mesh(
        &source,
        &model(),
        None,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Vec2::ONE,
        [8.0, 8.0],
        &material(),
        &Image::default(),
        false,
        &mut Preparation::default(),
    )
    .unwrap();
    for (attribute, expected) in [
        (crate::terrain::RED, [532_480, 81_920, 163_840, 4]),
        (crate::terrain::GREEN, [614_400, 81_920, 163_840, 0]),
        (crate::terrain::BLUE, [696_320, 81_920, 163_840, 0]),
    ] {
        assert_eq!(
            draw.attribute(attribute),
            Some(&VertexAttributeValues::Sint32x4(vec![expected; 3]))
        );
    }
}

#[test]
fn overridden_geometry_reaches_the_clipped_draw_in_the_same_frame() {
    use crate::pose_override::{PoseOverride, VertexWeights};
    use bevy::asset::AssetPlugin;
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), TransformPlugin))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<SceneMaterial>()
        .init_resource::<Fidelity>();
    register(&mut app);
    app.add_systems(
        PostUpdate,
        crate::pose_override::apply.in_set(crate::animation::PoseRender),
    );
    let mut owned_mesh = mesh();
    owned_mesh.insert_attribute(
        crate::animation::ATTRIBUTE_FACE_NORMAL,
        vec![[0., 0., 1.]; 3],
    );
    let source_mesh = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(owned_mesh);
    let lights = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::default());
    let mut extension = material();
    extension.lights = lights;
    let material_handle =
        app.world_mut()
            .resource_mut::<Assets<SceneMaterial>>()
            .add(SceneMaterial {
                base: StandardMaterial::default(),
                extension,
            });
    app.world_mut().spawn((
        ViewCamera,
        Camera {
            viewport: Some(bevy::camera::Viewport {
                physical_size: UVec2::new(640, 480),
                ..default()
            }),
            ..default()
        },
        Transform::IDENTITY,
        Projection::Perspective(PerspectiveProjection::default()),
    ));
    let owner = app
        .world_mut()
        .spawn((
            Transform::IDENTITY,
            PoseOverride {
                key: 1,
                matrices: vec![Mat4::IDENTITY],
                weights: vec![VertexWeights(vec![(0, 1.)]); 3].into(),
                source: None,
            },
        ))
        .id();
    let source = app
        .world_mut()
        .spawn((
            ChildOf(owner),
            Mesh3d(source_mesh),
            MeshMaterial3d(material_handle),
            Transform::IDENTITY,
            Visibility::Inherited,
            GltfExtras {
                value: serde_json::json!({
                    "rgpre_admission": {"version": 1, "radius_fixed": 768,
                        "polygons": [{"vertices": [0, 1, 2], "normal": [0, 0, 1]}]},
                    "rgpre_geometry": {"version": 1, "source_vertices": [[0, 0], [1, 0], [2, 0]]}
                })
                .to_string(),
            },
        ))
        .id();
    app.update();
    app.update();
    for translation in [0.002, 0.004, -0.003] {
        app.world_mut()
            .resource_mut::<Messages<AssetEvent<Mesh>>>()
            .clear();
        app.world_mut()
            .get_mut::<PoseOverride>(owner)
            .unwrap()
            .matrices[0] = Mat4::from_translation(Vec3::X * translation);
        app.update();
        let world = app.world();
        let meshes = world.resource::<Assets<Mesh>>();
        let source_handle = &world.get::<Mesh3d>(source).unwrap().0;
        let draw = world.get::<Source>(source).unwrap().draw;
        let draw_handle = &world.get::<Mesh3d>(draw).unwrap().0;
        let expected = draw_mesh(
            meshes.get(source_handle).unwrap(),
            &model(),
            None,
            Mat4::IDENTITY,
            Mat4::IDENTITY,
            Vec2::new(1.0, 1.0),
            [640., 480.],
            &material(),
            &Image::default(),
            false,
            &mut Preparation::default(),
        )
        .unwrap();
        assert_eq!(
            meshes
                .get(draw_handle)
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_POSITION),
            expected.attribute(Mesh::ATTRIBUTE_POSITION),
            "a stationary camera must consume this frame's owned deformation",
        );
    }
    app.world_mut()
        .get_mut::<PoseOverride>(owner)
        .unwrap()
        .matrices[0] = Mat4::from_rotation_translation(
        Quat::from_rotation_y(std::f32::consts::PI),
        Vec3::NEG_Z * 0.2,
    );
    app.update();
    let world = app.world();
    let draw = world.get::<Source>(source).unwrap().draw;
    let handle = &world.get::<Mesh3d>(draw).unwrap().0;
    let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
    assert!(
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()
            .is_empty(),
        "owned facing normals apply even without an ordinary frame binding"
    );
}

#[test]
fn source_and_draw_keep_distinct_meshes_and_share_material_changes() {
    use bevy::asset::AssetPlugin;
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), TransformPlugin))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<SceneMaterial>()
        .init_resource::<Fidelity>();
    register(&mut app);
    let source_mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh());
    let light = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::default());
    let mut extension = material();
    extension.lights = light;
    let material = app
        .world_mut()
        .resource_mut::<Assets<SceneMaterial>>()
        .add(SceneMaterial {
            base: StandardMaterial::default(),
            extension,
        });
    app.world_mut().spawn((
        ViewCamera,
        Camera {
            viewport: Some(bevy::camera::Viewport {
                physical_size: UVec2::new(640, 480),
                ..default()
            }),
            ..default()
        },
        Transform::IDENTITY,
        GlobalTransform::IDENTITY,
        Projection::Perspective(PerspectiveProjection::default()),
    ));
    let source = app.world_mut().spawn((
            Mesh3d(source_mesh.clone()), MeshMaterial3d(material.clone()),
            Transform::IDENTITY, Visibility::Inherited,
            GltfExtras { value: r#"{"rgpre_admission":{"version":1,"radius_fixed":768,"polygons":[{"vertices":[0,1,2],"normal":[0,0,1]}]}}"#.into() },
        )).id();
    app.update();
    let draw = app.world().get::<Source>(source).unwrap().draw;
    let draw_mesh = app.world().get::<Mesh3d>(draw).unwrap().0.clone();
    assert_ne!(source_mesh, draw_mesh);
    assert_eq!(app.world().get::<Mesh3d>(source).unwrap().0, source_mesh);
    assert_eq!(
        *app.world().get::<RenderLayers>(source).unwrap(),
        RenderLayers::none()
    );
    assert_eq!(
        *app.world().get::<RenderLayers>(draw).unwrap(),
        RenderLayers::default()
    );
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .count_vertices(),
        6
    );
    // Drain initial creation before checking a new camera move's notification.
    app.update();
    app.update();
    let mut mesh_events = bevy::ecs::message::MessageCursor::<AssetEvent<Mesh>>::default();
    mesh_events.clear(app.world().resource::<Messages<AssetEvent<Mesh>>>());
    let camera = app
        .world_mut()
        .query_filtered::<Entity, With<ViewCamera>>()
        .single(app.world())
        .unwrap();
    app.world_mut()
        .get_mut::<Transform>(camera)
        .unwrap()
        .translation
        .x = 0.001;
    app.update();
    assert!(
        mesh_events
            .read(app.world().resource::<Messages<AssetEvent<Mesh>>>())
            .any(|event| matches!(event, AssetEvent::Modified { id } if *id == draw_mesh.id())),
        "camera-dependent geometry must reach render extraction in the same frame"
    );
    let projected_before = app
        .world()
        .resource::<Assets<Mesh>>()
        .get(&draw_mesh)
        .unwrap()
        .attribute(PROJECTED)
        .unwrap()
        .clone();
    {
        let world = app.world_mut();
        let mut query = world.query_filtered::<&mut Camera, With<ViewCamera>>();
        query
            .single_mut(world)
            .unwrap()
            .viewport
            .as_mut()
            .unwrap()
            .physical_size = UVec2::new(1280, 960);
    }
    app.update();
    assert_ne!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .attribute(PROJECTED)
            .unwrap(),
        &projected_before
    );
    let replacement = app
        .world()
        .resource::<Assets<SceneMaterial>>()
        .get(&material)
        .unwrap()
        .clone();
    let replacement = app
        .world_mut()
        .resource_mut::<Assets<SceneMaterial>>()
        .add(replacement);
    app.world_mut()
        .entity_mut(source)
        .insert(MeshMaterial3d(replacement.clone()));
    app.update();
    assert_eq!(
        app.world()
            .get::<MeshMaterial3d<SceneMaterial>>(draw)
            .unwrap()
            .0,
        replacement
    );
    let expected_colors = app
        .world()
        .resource::<Assets<Mesh>>()
        .get(&draw_mesh)
        .unwrap()
        .attribute(Mesh::ATTRIBUTE_COLOR)
        .unwrap()
        .clone();
    // Drain publication before an isolated same-handle material edit.
    app.update();
    app.update();
    app.update();
    app.world_mut()
        .resource_mut::<Assets<Mesh>>()
        .get_mut(&source_mesh)
        .unwrap()
        .remove_attribute(Mesh::ATTRIBUTE_COLOR);
    app.update();
    app.update();
    app.update();
    let unlit_colors = app
        .world()
        .resource::<Assets<Mesh>>()
        .get(&draw_mesh)
        .unwrap()
        .attribute(Mesh::ATTRIBUTE_COLOR)
        .unwrap()
        .clone();
    {
        let mut materials = app.world_mut().resource_mut::<Assets<SceneMaterial>>();
        materials
            .get_mut(&replacement)
            .unwrap()
            .extension
            .fog
            .ambient
            .x = 10.0;
    }
    app.update();
    assert_ne!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_COLOR),
        Some(&unlit_colors),
        "same-frame material edits must update a stationary model"
    );
    app.world_mut()
        .resource_mut::<Assets<Mesh>>()
        .get_mut(&source_mesh)
        .unwrap()
        .insert_attribute(
            Mesh::ATTRIBUTE_COLOR,
            mesh().attribute(Mesh::ATTRIBUTE_COLOR).unwrap().clone(),
        );
    app.update();
    app.update();
    app.update();
    let light = app
        .world()
        .resource::<Assets<SceneMaterial>>()
        .get(&replacement)
        .unwrap()
        .extension
        .lights
        .clone();
    let mut records = vec![0_u8; 256 * 32];
    for value in [0.0_f32, 0.0, 65_546.0, 100.0, 50.0, 50.0, 50.0, 100.0] {
        records.extend(value.to_le_bytes());
    }
    app.world_mut()
        .resource_mut::<Assets<Image>>()
        .get_mut(&light)
        .unwrap()
        .data = Some(records);
    app.update();
    assert_ne!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_COLOR),
        Some(&expected_colors),
        "same-frame light-table edits must update retained model colors"
    );
    app.world_mut()
        .resource_mut::<Assets<Image>>()
        .get_mut(&light)
        .unwrap()
        .data = None;
    app.update();
    app.update();
    for missing in [true, false] {
        {
            let mut assets = app.world_mut().resource_mut::<Assets<Mesh>>();
            let mut source = assets.get_mut(&source_mesh).unwrap();
            if missing {
                source.remove_attribute(Mesh::ATTRIBUTE_UV_1);
            } else {
                source.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0, 1.0]]);
            }
        }
        // Asset notifications arrive after preparation; consume the next boundary too.
        app.update();
        app.update();
        assert_eq!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&draw_mesh)
                .unwrap()
                .count_vertices(),
            0,
            "rejected lighting inputs must not keep the previous lit draw"
        );
        app.world_mut()
            .resource_mut::<Assets<Mesh>>()
            .get_mut(&source_mesh)
            .unwrap()
            .insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0, 1.0]; 3]);
        app.update();
        app.update();
        assert_eq!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&draw_mesh)
                .unwrap()
                .count_vertices(),
            6,
            "corrected lighting inputs must restore the prepared draw"
        );
        assert_eq!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&draw_mesh)
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_COLOR),
            Some(&expected_colors),
            "corrected input must recover every prepared RGBA component"
        );
        assert_eq!(app.world().get::<Mesh3d>(source).unwrap().0, source_mesh);
    }
    app.update();
    app.update();
    let light_image = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .remove(light.id())
        .unwrap();
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .count_vertices(),
        0,
        "a missing runtime light table must retire the previous lit draw"
    );
    app.world_mut()
        .resource_mut::<Assets<Image>>()
        .insert(light.id(), light_image)
        .unwrap();
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_COLOR),
        Some(&expected_colors),
        "restoring the same light handle must rebuild every prepared color"
    );
    app.update();
    app.update();
    let recolored = [1.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0, 0.0];
    app.world_mut()
        .resource_mut::<Assets<Mesh>>()
        .get_mut(&source_mesh)
        .unwrap()
        .insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![recolored; 3]);
    // An unmarked in-place source edit reaches preparation through its asset event.
    app.update();
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_COLOR),
        Some(&VertexAttributeValues::Float32x4(vec![recolored; 6])),
        "in-place source prelighting edits must update a stationary draw"
    );
    app.update();
    app.update();
    app.update();
    mesh_events.clear(app.world().resource::<Messages<AssetEvent<Mesh>>>());
    app.update();
    assert!(
        !mesh_events
            .read(app.world().resource::<Messages<AssetEvent<Mesh>>>())
            .any(|event| matches!(event, AssetEvent::Modified { id } if *id == draw_mesh.id())),
        "prepared output uploads must not invalidate their own settled source"
    );
    let prepared_colors = VertexAttributeValues::Float32x4(vec![recolored; 6]);
    let mesh_asset = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .remove(source_mesh.id())
        .unwrap();
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .count_vertices(),
        0,
        "a missing source mesh must retire the previous lit draw"
    );
    app.world_mut()
        .resource_mut::<Assets<Mesh>>()
        .insert(source_mesh.id(), mesh_asset)
        .unwrap();
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_COLOR),
        Some(&prepared_colors),
        "restoring the same source mesh handle must recover the lit draw"
    );
    app.update();
    app.update();
    let material_asset = app
        .world_mut()
        .resource_mut::<Assets<SceneMaterial>>()
        .remove(replacement.id())
        .unwrap();
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .count_vertices(),
        0,
        "a missing source material must retire the previous lit draw"
    );
    app.world_mut()
        .resource_mut::<Assets<SceneMaterial>>()
        .insert(replacement.id(), material_asset)
        .unwrap();
    app.update();
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&draw_mesh)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_COLOR),
        Some(&prepared_colors),
        "restoring the same material handle must recover the lit draw"
    );
    app.update();
    app.update();
    app.world_mut()
        .resource_mut::<Assets<Mesh>>()
        .remove(draw_mesh.id())
        .unwrap();
    app.update();
    let recovered = &app.world().get::<Mesh3d>(draw).unwrap().0;
    assert_ne!(recovered, &source_mesh);
    assert_eq!(app.world().get::<Mesh3d>(source).unwrap().0, source_mesh);
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(recovered)
            .expect("a missing prepared output must be rebuilt from its source")
            .attribute(Mesh::ATTRIBUTE_COLOR),
        Some(&prepared_colors),
        "recovered output must retain every prepared RGBA component"
    );
    app.world_mut().entity_mut(source).despawn();
    assert!(app.world().get_entity(draw).is_err());
}

#[test]
fn draw_children_follow_their_sources_world_transform() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    let moved = GlobalTransform::from_translation(Vec3::new(-1775.5, 9.1, -1529.0));
    let source = world.spawn(moved).id();
    let draw = world
        .spawn((Draw, GlobalTransform::IDENTITY, ChildOf(source)))
        .id();
    world.run_system_once(sync_draw_transforms).unwrap();
    assert_eq!(*world.get::<GlobalTransform>(draw).unwrap(), moved);
}
