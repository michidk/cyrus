//! Tests for `checkpoint`.
use super::super::{CELL_SIZE, EnvironmentRequest, Fidelity, Water, animate_water};
use super::*;
use anyhow::Result;
use bevy::prelude::*;
use bevy::{asset::RenderAssetUsages, mesh::PrimitiveTopology};
use std::time::Duration;

/// A four by four environment with level ground and one animated water vertex.
fn flat_environment() -> Environment {
    Environment {
        world_palette: Vec::new(),
        effects: None,
        terrain_heights: Some(cyrus_assets::environment::TerrainHeights {
            side: 4,
            offset: 0,
            heights: vec![0.0; 16],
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
            side: 4,
            ambient: [64.0; 3],
            directional: [128.0; 3],
            direction: [0.0, -1.0, 0.0],
        }),
        water: Some(Water {
            side: 4,
            parameters: [24.0, 512.0, 0.0],
            animated_vertices: (0..16).map(|i| i == 10).collect(),
        }),
    }
}

/// The terrain mesh of that environment: sixteen vertices in a grid, two triangles a cell.
fn flat_terrain_mesh() -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        (0..16)
            .map(|i| {
                [
                    -((i % 4) as f32) * CELL_SIZE,
                    0.0,
                    -((i / 4) as f32) * CELL_SIZE,
                ]
            })
            .collect::<Vec<_>>(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 16]);
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_UV_0,
        (0..16)
            .map(|i| [(i % 4) as f32 / 3.0, (i / 4) as f32 / 3.0])
            .collect::<Vec<_>>(),
    );
    mesh.insert_indices(bevy::mesh::Indices::U32(
        (0..3)
            .flat_map(|row| {
                (0..3).flat_map(move |x| {
                    let i = row * 4 + x;
                    [i, i + 5, i + 1, i + 5, i, i + 4]
                })
            })
            .collect(),
    ));
    mesh
}

fn fixture(surface: Surface, projected: bool) -> (App, Entity, Entity) {
    let mut app = App::new();
    app.world_mut().spawn_empty();
    let mut camera = Camera::default();
    if projected {
        camera.computed.clip_from_view =
            bevy::camera::CameraProjection::get_clip_from_view(&PerspectiveProjection::default());
        camera.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(640, 480),
            scale_factor: 1.0,
        });
    }
    let camera = app
        .world_mut()
        .spawn((
            camera,
            crate::camera::ViewCamera,
            GlobalTransform::from(
                Transform::from_xyz(-CELL_SIZE, 25.0, 25.0)
                    .looking_at(Vec3::new(-CELL_SIZE, 0.0, -CELL_SIZE), Vec3::Y),
            ),
        ))
        .id();
    let mut environments = Assets::default();
    let env = environments.add(flat_environment());
    app.insert_resource(environments)
        .insert_resource(EnvironmentRequest(env))
        .init_resource::<Fidelity>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<WaterPlayback>()
        .init_resource::<Time<Real>>()
        .add_systems(Update, animate_water);
    if surface == Surface::Shader {
        let mut inputs = crate::hooks::EffectSlots::default();
        inputs.0.insert(
            crate::hooks::TERRAIN_SURFACE.into(),
            [1.0, 0.0, 1.2, CELL_SIZE],
        );
        app.insert_resource(inputs);
    }
    let mesh = flat_terrain_mesh();
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    let entity = app
        .world_mut()
        .spawn((
            Name::new("Terrain"),
            Mesh3d(mesh),
            GlobalTransform::IDENTITY,
            Visibility::Inherited,
        ))
        .id();
    app.update();
    (app, camera, entity)
}

fn fresh_fixture(surface: Surface, projected: bool) -> (App, Entity, Entity) {
    let (mut app, camera, old_entity) = fixture(surface, projected);
    let original = app.world().resource::<WaterPlayback>().terrain[0]
        .original
        .clone();
    app.world_mut().despawn(old_entity);
    let entity = app
        .world_mut()
        .spawn((
            Name::new("Terrain"),
            Mesh3d(original),
            GlobalTransform::IDENTITY,
            Visibility::Inherited,
        ))
        .id();
    assert_ne!(entity, old_entity);
    app.update();
    (app, camera, entity)
}

fn environment(app: &App) -> &Environment {
    app.world()
        .resource::<Assets<Environment>>()
        .get(&app.world().resource::<EnvironmentRequest>().0)
        .unwrap()
}

fn snapshot(app: &App) -> TerrainPlaybackSnapshot {
    app.world()
        .resource::<WaterPlayback>()
        .snapshot_playback(environment(app), app.world())
        .unwrap()
}

fn camera_sample(app: &App) -> (f32, [i32; 3]) {
    let owner = app.world().resource::<WaterPlayback>();
    let source = app.world().resource::<EnvironmentRequest>().0.id();
    let view = owner.camera_terrain(source, environment(app)).unwrap();
    cyrus_script::script::camera::sample_terrain([512, 512], &view).unwrap()
}

#[test]
fn camera_reads_engine_height_without_inverse_mesh_scaling() -> Result<()> {
    use cyrus_script::script::camera::CameraTerrainHeights;
    for surface in [Surface::Original, Surface::Shader] {
        let (mut app, _, _) = fixture(surface, false);
        let source = app.world().resource::<EnvironmentRequest>().0.clone();
        {
            let mut environments = app.world_mut().resource_mut::<Assets<Environment>>();
            let mut environment = environments.get_mut(&source).unwrap();
            environment
                .terrain_heights
                .as_mut()
                .unwrap()
                .heights
                .fill(-680.0);
            environment.water.as_mut().unwrap().parameters = [24.0, 28.0, 5.0];
        }
        app.world_mut().resource_mut::<WaterPlayback>().invalidate();
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_millis(171));
        app.update();
        let owner = app.world().resource::<WaterPlayback>();
        let view = owner.camera_terrain(source.id(), environment(&app))?;
        assert_eq!(view.map_height([2, 2])?, -680.0);
        let sampled = view.retained_height([2, 2])?;
        assert_ne!(sampled, -680.0);
        assert_eq!(camera_sample(&app).0, sampled);
        assert!(view.map_height([-1, 2]).is_err());
        assert!(
            owner
                .camera_terrain(Handle::<Environment>::default().id(), environment(&app))
                .is_err()
        );
        if surface == Surface::Original {
            assert_eq!(owner.grid[10][1], -sampled / 20.0);
            assert_ne!(
                owner.grid[10][1] * -20.0,
                sampled,
                "inverse mesh scaling loses a bit needed by the camera source"
            );
        }
        let saved = snapshot(&app);
        assert_eq!(saved.engine_heights[10], sampled);
    }
    Ok(())
}

fn mesh_state(app: &App) -> Vec<String> {
    let playback = app.world().resource::<WaterPlayback>();
    playback
        .terrain
        .iter()
        .filter(|terrain| {
            app.world().get::<Visibility>(terrain.entity) != Some(&Visibility::Hidden)
        })
        .map(|terrain| {
            let mesh = app
                .world()
                .resource::<Assets<Mesh>>()
                .get(&terrain.animated)
                .unwrap();
            [
                Mesh::ATTRIBUTE_POSITION,
                Mesh::ATTRIBUTE_NORMAL,
                Mesh::ATTRIBUTE_COLOR,
                Mesh::ATTRIBUTE_UV_0,
                Mesh::ATTRIBUTE_UV_1,
                crate::terrain::PROJECTED,
                crate::terrain::RED,
                crate::terrain::GREEN,
                crate::terrain::BLUE,
            ]
            .iter()
            .chain(crate::terrain::TEXTURE.iter())
            .map(|attribute| format!("{:?}", mesh.attribute(attribute.id)))
            .collect::<Vec<_>>()
            .join("\n")
        })
        .collect()
}

fn publish(app: &mut App, candidate: TerrainCandidate) {
    let (playback, replacements) = candidate.into_parts();
    for replacement in replacements {
        *app.world_mut()
            .resource_mut::<Assets<Mesh>>()
            .get_mut(&replacement.handle)
            .unwrap() = replacement.mesh;
        app.world_mut().entity_mut(replacement.entity).insert((
            replacement.visibility,
            crate::terrain::TextureAdmission(replacement.texture_admitted),
        ));
    }
    app.insert_resource(playback);
}

#[test]
fn ordinary_terrain_binding_excludes_staged_scene_descendants() {
    let (mut app, _, _) = fixture(Surface::Original, false);
    let live_mesh = app.world().resource::<WaterPlayback>().terrain[0]
        .original
        .clone();
    let root = app
        .world_mut()
        .spawn((
            crate::persistence::StagedRenderRoot,
            Visibility::Hidden,
            Name::new("Terrain"),
        ))
        .id();
    let staged = app
        .world_mut()
        .spawn((ChildOf(root), Mesh3d(live_mesh.clone())))
        .id();
    app.world_mut().resource_mut::<WaterPlayback>().invalidate();
    app.update();
    assert!(
        !app.world()
            .resource::<WaterPlayback>()
            .terrain_entities()
            .contains(&staged)
    );
    assert_eq!(app.world().get::<Mesh3d>(staged).unwrap().0, live_mesh);
}

#[test]
fn modern_terrain_restores_unprojected_texture_admission() -> Result<()> {
    use cyrus_game::fidelity::{Area, Mode};
    for surface in [Surface::Original, Surface::Shader] {
        let (mut live, _, _) = fixture(surface, true);
        live.world_mut()
            .resource_mut::<Fidelity>()
            .set(Area::Lighting, Mode::Modern);
        live.update();
        let saved = snapshot(&live);
        assert!(
            saved
                .meshes
                .iter()
                .all(|mesh| { mesh.view.is_none() && mesh.visible && mesh.admitted })
        );
        let (mut fresh, _, entity) = fresh_fixture(surface, true);
        let prepared = fresh
            .world_mut()
            .remove_resource::<WaterPlayback>()
            .unwrap();
        let candidate = WaterPlayback::from_snapshot(
            prepared,
            environment(&fresh),
            saved.clone(),
            &[entity],
            fresh.world().resource(),
        )?;
        publish(&mut fresh, candidate);
        assert_eq!(mesh_state(&fresh), mesh_state(&live));
        assert_eq!(
            serde_json::to_value(snapshot(&fresh))?,
            serde_json::to_value(saved)?
        );
    }
    Ok(())
}

#[test]
fn terrain_continues_after_rebinding_with_rebased_time_and_camera_changes() -> Result<()> {
    for surface in [Surface::Original, Surface::Shader] {
        for projected in [false, true] {
            let (mut live, camera, _) = fixture(surface, projected);
            for _ in 0..3 {
                live.world_mut()
                    .resource_mut::<Time<Real>>()
                    .advance_by(Duration::from_millis(67));
                live.update();
            }
            let saved = snapshot(&live);
            if surface == Surface::Original {
                assert!(!saved.dirty_normals[15]);
                assert_eq!(saved.normals[15], [0.0, 1.0, 0.0]);
                assert_ne!(
                    saved.normals[15],
                    crate::lighting::grid_normals(&saved.grid, 4)[15],
                    "phase-only normal rebuilding must change this retained diagonal"
                );
            }
            let clock = crate::presentation_clock::PresentationClock::snapshot(
                None,
                live.world().resource(),
            );
            let (mut fresh, fresh_camera, entity) = fresh_fixture(surface, projected);
            let prepared = fresh
                .world_mut()
                .remove_resource::<WaterPlayback>()
                .unwrap();
            let candidate = WaterPlayback::from_snapshot(
                prepared,
                environment(&fresh),
                serde_json::from_value(serde_json::to_value(&saved)?)?,
                &[entity],
                fresh.world().resource(),
            )?;
            let clock = crate::presentation_clock::PresentationClock::from_snapshot(
                clock,
                fresh.world().resource(),
            )?;
            fresh.insert_resource(clock);
            publish(&mut fresh, candidate);
            assert_eq!(camera_sample(&fresh), camera_sample(&live));
            assert_eq!(mesh_state(&fresh), mesh_state(&live));
            assert_eq!(
                serde_json::to_value(snapshot(&fresh))?,
                serde_json::to_value(&saved)?
            );
            for step in 0..4 {
                for (app, camera) in [(&mut live, camera), (&mut fresh, fresh_camera)] {
                    app.world_mut()
                        .resource_mut::<Time<Real>>()
                        .advance_by(Duration::from_millis(67));
                    if step == 1 {
                        *app.world_mut().get_mut::<GlobalTransform>(camera).unwrap() =
                            GlobalTransform::from(
                                Transform::from_xyz(-CELL_SIZE, 25.0, 25.0)
                                    .looking_at(Vec3::new(-CELL_SIZE, 50.0, 50.0), Vec3::Y),
                            );
                    }
                    if step == 2 {
                        *app.world_mut().get_mut::<GlobalTransform>(camera).unwrap() =
                            GlobalTransform::from(
                                Transform::from_xyz(-2.0 * CELL_SIZE, 25.0, 25.0)
                                    .looking_at(Vec3::new(-CELL_SIZE, 0.0, -CELL_SIZE), Vec3::Y),
                            );
                    }
                    if step == 3 {
                        app.world_mut().despawn(camera);
                    }
                    app.update();
                }
                assert_eq!(camera_sample(&fresh), camera_sample(&live));
                assert_eq!(mesh_state(&fresh), mesh_state(&live));
                assert_eq!(
                    serde_json::to_value(snapshot(&fresh))?,
                    serde_json::to_value(snapshot(&live))?
                );
            }
        }
    }
    Ok(())
}

#[test]
fn malformed_terrain_candidates_leave_live_state_and_meshes_untouched() -> Result<()> {
    let (live, _, _) = fixture(Surface::Original, true);
    let saved = serde_json::to_value(snapshot(&live))?;
    let live_meshes = mesh_state(&live);
    let mut invalid = Vec::new();
    for (field, value) in [
        ("version", serde_json::json!(1)),
        ("grid", serde_json::json!([])),
        ("engine_heights", serde_json::json!([])),
        ("dirty_normals", serde_json::json!([])),
        ("window", serde_json::Value::Null),
        ("meshes", serde_json::json!([])),
    ] {
        let mut case = saved.clone();
        case[field] = value;
        invalid.push(case);
    }
    let mut case = saved.clone();
    case["engine_heights"][10] = serde_json::json!(123.0);
    invalid.push(case);
    let mut case = saved.clone();
    case["window"]["side"] = serde_json::json!(0);
    invalid.push(case);
    let mut case = saved.clone();
    case["normals"][0][0] = serde_json::json!(2.0);
    invalid.push(case);
    let mut case = saved.clone();
    case["meshes"][0]["mapping"] = serde_json::json!(vec![0; 32]);
    invalid.push(case);
    for (path, value) in [
        (vec!["window", "center", "0"], serde_json::json!(i32::MIN)),
        (vec!["meshes", "0", "visible"], serde_json::json!(false)),
        (
            vec!["meshes", "0", "view", "clipping", "0"],
            serde_json::json!(0.0),
        ),
        (vec!["grid", "0", "0"], serde_json::json!(123.0)),
        (vec!["grid", "0", "1"], serde_json::json!(500.0)),
        (vec!["rgb", "0", "0"], serde_json::json!(0.0)),
    ] {
        let mut case = saved.clone();
        let pointer = format!("/{}", path.join("/"));
        *case.pointer_mut(&pointer).unwrap() = value;
        invalid.push(case);
    }
    for case in invalid {
        let (mut fresh, _, entity) = fixture(Surface::Original, true);
        let prepared = fresh
            .world_mut()
            .remove_resource::<WaterPlayback>()
            .unwrap();
        assert!(
            WaterPlayback::from_snapshot(
                prepared,
                environment(&fresh),
                serde_json::from_value(case)?,
                &[entity],
                fresh.world().resource()
            )
            .is_err()
        );
        assert_eq!(serde_json::to_value(snapshot(&live))?, saved);
        assert_eq!(mesh_state(&live), live_meshes);
    }
    Ok(())
}
#[test]
fn terrain_free_environment_and_foreign_bindings_are_explicit() -> Result<()> {
    let (live, _, _) = fixture(Surface::Original, true);
    let saved = snapshot(&live);
    let (mut fresh, _, _) = fixture(Surface::Original, true);
    let prepared = fresh
        .world_mut()
        .remove_resource::<WaterPlayback>()
        .unwrap();
    assert!(
        WaterPlayback::from_snapshot(
            prepared,
            environment(&fresh),
            saved.clone(),
            &[Entity::PLACEHOLDER],
            fresh.world().resource()
        )
        .is_err()
    );
    let (mut fresh, _, entity) = fixture(Surface::Original, true);
    let prepared = fresh
        .world_mut()
        .remove_resource::<WaterPlayback>()
        .unwrap();
    let mut foreign: Environment =
        serde_json::from_value(serde_json::to_value(environment(&fresh))?)?;
    foreign.water.as_mut().unwrap().parameters[0] += 1.0;
    assert!(
        WaterPlayback::from_snapshot(
            prepared,
            &foreign,
            saved,
            &[entity],
            fresh.world().resource()
        )
        .is_err()
    );
    foreign.water = None;
    foreign.terrain_lighting = None;
    foreign.terrain_heights = None;
    let empty = WaterPlayback::default().snapshot_playback(&foreign, &World::new())?;
    let (playback, meshes) = WaterPlayback::from_snapshot(
        WaterPlayback::default(),
        &foreign,
        empty,
        &[],
        &Assets::default(),
    )?
    .into_parts();
    assert!(playback.terrain_entities().is_empty());
    assert!(meshes.is_empty());
    Ok(())
}
