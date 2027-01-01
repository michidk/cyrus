//! Load the bundled camera-dither guest and check its transient target requests.
use super::*;
use crate::{Catalog, Entry, add_components_to_linker};
use bevy::asset::AssetPlugin;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Resource)]
struct GuestPath(String);

fn setup(
    guest: Res<GuestPath>,
    mut mods: Mods,
    mut catalog: ResMut<Catalog>,
    mut host: Query<(&mut Settings, &mut Player)>,
) {
    let entry = &mut catalog.entries[0];
    let instance = mods.spawn(guest.0.clone(), Some(entry.manifest.name.clone()));
    mods.enable_access(instance, ModAccess::World);
    entry.instance = Some(instance);
    let (mut settings, mut player) = host.single_mut().unwrap();
    settings.numbers.insert("camera-dither/radius".into(), 1.5);
    player.position = vec![-40., -60., 65_535.996 + 80.0];
}

#[test]
#[ignore = "requires CYRUS_CAMERA_DITHER_WASM pointing to camera_dither.wasm"]
fn wasm_camera_dither_targets_the_player_without_camera_takeover() {
    let wasm = PathBuf::from(
        std::env::var_os("CYRUS_CAMERA_DITHER_WASM").expect("set CYRUS_CAMERA_DITHER_WASM"),
    );
    assert!(wasm.is_file());
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: wasm.parent().unwrap().to_string_lossy().into(),
            ..default()
        },
    ))
    .add_plugins(ModLoaderPlugin::default().add_functionality(add_components_to_linker))
    .register_type::<Vec<f32>>()
    .insert_resource(GuestPath(
        wasm.file_name().unwrap().to_string_lossy().into(),
    ))
    .insert_resource(Catalog {
        entries: vec![
            Entry::read(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/camera-dither"),
                true,
            )
            .unwrap(),
        ],
        ..default()
    })
    .add_systems(Startup, (spawn_host, setup).chain());
    app.finish();
    app.cleanup();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        app.update();
        let mut host = app.world_mut().query::<(&mut Effects, &Camera)>();
        let (mut effects, camera) = host.single_mut(app.world_mut()).unwrap();
        let values = take_effect_slots(&mut effects);
        assert!(camera.takeover.is_none());
        if let Some(target) = values.get(cyrus_render::hooks::CAMERA_OBSTRUCTION) {
            assert!(
                (Vec3::from_array([target[0], target[1], target[2]]) - Vec3::new(2., 4., 4.))
                    .length()
                    < 0.01
            );
            assert_eq!(target[3], 1.5);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "camera dither never filled its target"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut host = app.world_mut().query::<&mut Player>();
    host.single_mut(app.world_mut()).unwrap().position.clear();
    let mut empty_frames = 0;
    for _ in 0..50 {
        app.update();
        let mut host = app.world_mut().query::<&mut Effects>();
        let values = take_effect_slots(&mut host.single_mut(app.world_mut()).unwrap());
        empty_frames = if values.is_empty() {
            empty_frames + 1
        } else {
            0
        };
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        empty_frames >= 10,
        "missing player kept a stale obstruction target"
    );
}
