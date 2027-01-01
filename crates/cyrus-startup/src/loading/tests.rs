//! Tests for `loading`.
use super::*;

#[test]
fn saved_session_picture_survives_internal_book_and_waits_for_publication() {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .insert_resource(State::new(AppState::Loading))
        .init_resource::<super::super::SavedSessionLoading>()
        .add_systems(Last, present_saved_session);
    let image = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::default());
    app.insert_resource(StartGame {
        image: image.clone(),
        ..default()
    });
    app.update();
    let picture = app
        .world_mut()
        .query_filtered::<Entity, With<SavedSessionPicture>>()
        .single(app.world())
        .unwrap();
    let child = app.world().get::<Children>(picture).unwrap()[0];
    assert_eq!(app.world().get::<ImageNode>(child).unwrap().image, image);
    app.world_mut().remove_resource::<StartGame>();
    for state in [AppState::InGame, AppState::Menu, AppState::InGame] {
        app.insert_resource(State::new(state));
        app.update();
        assert!(app.world().get_entity(picture).is_ok());
    }
    app.world_mut()
        .resource_mut::<super::super::SavedSessionLoading>()
        .complete();
    app.update();
    assert!(app.world().get_entity(picture).is_ok());
    app.world_mut()
        .remove_resource::<super::super::SavedSessionLoading>();
    app.update();
    assert!(app.world().get_entity(picture).is_err());
    assert!(app.world().get_entity(child).is_err());
}

#[test]
fn saved_screen_loading_keeps_the_picture_while_artwork_entries_fade() {
    let mut images = Assets::<Image>::default();
    let mut game = StartGame {
        image: images.add(Image::default()),
        ..default()
    };
    assert!(!game.uses_world_entry_fades());
    game.artwork_world = Some(0);
    assert!(game.uses_world_entry_fades());
    game.image = Handle::default();
    assert!(!game.uses_world_entry_fades());
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MissingAsset {
    Artwork,
    Menu,
}
#[test]
fn loading_fade_stores_encoded_channels_at_the_requested_tick() {
    use bevy::{
        asset::RenderAssetUsages,
        render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    };
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .add_systems(Update, present_loading_fade);
    let image = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::new(
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![128, 64, 32, 255],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        ));
    app.insert_resource(StartGame {
        image: image.clone(),
        background: vec![128, 64, 32, 255],
        ..default()
    });
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let fade = super::super::fade::spawn(
        &mut Commands::new(&mut queue, app.world()),
        cyrus_assets::script::ClockSettings {
            normal_frame_rate: 12,
            min_frame_rate: 6,
            max_frame_rate: 60,
            use_smooth_fps: false,
            use_smooth_divisor: false,
        },
        true,
    );
    queue.apply(app.world_mut());
    for (opacity, expected) in [
        (160, [41, 20, 8, 255]),
        (0, [123, 60, 24, 255]),
        (256, [0, 0, 0, 255]),
    ] {
        app.world_mut().get_mut::<BackgroundColor>(fade).unwrap().0 =
            Color::BLACK.with_alpha(opacity as f32 / 256.0);
        app.update();
        assert_eq!(
            app.world()
                .resource::<Assets<Image>>()
                .get(&image)
                .unwrap()
                .data
                .as_deref()
                .unwrap(),
            expected
        );
        assert_eq!(
            *app.world().get::<Visibility>(fade).unwrap(),
            Visibility::Hidden
        );
        assert_eq!(
            app.world().get::<BackgroundColor>(fade).unwrap().0.alpha(),
            opacity as f32 / 256.0
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn debug_world_entry_uses_loading_artwork_and_recreates_the_player() {
    world_entry_recreates_player(false, 0, None, false, false, false);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn world_entry_from_paused_book_recreates_the_retained_player() {
    world_entry_recreates_player(true, 0, None, false, false, false);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn destination_world_entry_presents_its_configured_artwork() {
    world_entry_recreates_player(false, 2, None, false, false, false);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn world_entry_retries_repaired_loading_artwork() {
    world_entry_recreates_player(false, 2, Some(MissingAsset::Artwork), false, false, false);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn world_entry_retries_repaired_book_asset() {
    world_entry_recreates_player(false, 2, Some(MissingAsset::Menu), false, false, false);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn script_world_request_presents_artwork_and_preserves_entry() {
    world_entry_recreates_player(false, 5, None, true, false, false);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn single_frame_world_entry_preserves_engine_random() {
    world_entry_recreates_player(false, 0, None, false, true, false);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn saved_world_entry_uses_saved_screen_without_artwork_or_random_draw() {
    world_entry_recreates_player(true, 30, None, false, false, true);
}

#[cfg(not(target_arch = "wasm32"))]
fn world_entry_recreates_player(
    from_book: bool,
    destination: u32,
    repair: Option<MissingAsset>,
    scripted: bool,
    single_frame: bool,
    saved: bool,
) {
    use cyrus_script::player::{Player, PlayerPlugin};
    let Ok(install) = cyrus_assets::install::GameInstall::locate(None) else {
        eprintln!("skipped: no install (debug world loading)");
        return;
    };
    let cache = std::env::temp_dir().join(format!(
        "cyrus-debug-loading-{}-{from_book}-{destination}-{repair:?}-{single_frame}",
        std::process::id()
    ));
    cyrus_assets::startup::export_menu(&install, &cache).unwrap();
    let mut book: MenuAsset =
        serde_json::from_slice(&std::fs::read(cache.join("menu/book.menu")).unwrap()).unwrap();
    cyrus_assets::loading_artwork::export(&install, &destination.to_string(), &cache).unwrap();
    let mut destination_artwork: LoadingArtwork = serde_json::from_slice(
        &std::fs::read(cache.join(format!("loading/{destination}.loading"))).unwrap(),
    )
    .unwrap();
    std::fs::remove_dir_all(cache).unwrap();
    if single_frame {
        book.new_game.loading.truncate(1);
        destination_artwork.pictures.truncate(1);
    }
    let artwork = destination_artwork
        .pictures
        .iter()
        .map(|picture| picture.rgba.clone())
        .collect::<Vec<_>>();
    let new_game_artwork = book
        .new_game
        .loading
        .iter()
        .map(|picture| picture.rgba.clone())
        .collect::<Vec<_>>();
    let mut app = App::new();
    let directory = bevy::asset::io::memory::Dir::default();
    let artwork_path = format!("loading/{destination}.loading");
    let path = if repair == Some(MissingAsset::Menu) {
        "menu/book.menu".to_string()
    } else {
        artwork_path.clone()
    };
    let repair_bytes = if repair == Some(MissingAsset::Menu) {
        serde_json::to_vec(&book).unwrap()
    } else {
        serde_json::to_vec(&destination_artwork).unwrap()
    };
    if repair != Some(MissingAsset::Artwork) && !saved {
        directory.insert_asset(
            std::path::Path::new(&artwork_path),
            serde_json::to_vec(&destination_artwork).unwrap(),
        );
    }
    let source_directory = directory.clone();
    app.register_asset_source(
        "cache",
        bevy::asset::io::AssetSourceBuilder::new(move || {
            Box::new(bevy::asset::io::memory::MemoryAssetReader {
                root: source_directory.clone(),
            })
        }),
    );
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::state::app::StatesPlugin,
    ))
    .insert_state(AppState::InGame)
    .init_asset::<MenuAsset>()
    .init_asset::<LoadingArtwork>()
    .init_asset::<Image>()
    .init_resource::<cyrus_game::fidelity::Fidelity>()
    .init_resource::<cyrus_game::random::EngineRandom>()
    .init_resource::<ButtonInput<KeyCode>>()
    .init_resource::<ButtonInput<MouseButton>>()
    .init_resource::<cyrus_script::player::input::PlayerBindings>()
    .add_plugins(PlayerPlugin)
    .add_systems(Update, begin_requested_world)
    .add_systems(OnEnter(AppState::Loading), suspend_world_cameras)
    .add_systems(OnExit(AppState::Loading), resume_world_cameras);
    super::super::menu::register_assets(&mut app);
    let menu = if repair == Some(MissingAsset::Menu) {
        Handle::default()
    } else {
        app.world_mut()
            .resource_mut::<Assets<MenuAsset>>()
            .add(book)
    };
    app.insert_resource(StartupPresentation { menu, ..default() });
    app.init_asset_loader::<LoadingArtworkLoader>();
    let camera = app
        .world_mut()
        .spawn((Camera3d::default(), Camera::default()))
        .id();
    app.update();
    let old_player = app
        .world_mut()
        .query_filtered::<Entity, With<Player>>()
        .single(app.world())
        .unwrap();
    if from_book {
        app.insert_state(AppState::Menu);
        app.insert_resource(cyrus_game::PauseBookEntry { page: 0 });
    }
    app.insert_resource(cyrus_script::player::placement::MarkerEntry {
        marker: 9,
        heading: 512,
    });
    let saved_pixels = vec![73; 640 * 480 * 4];
    if saved {
        app.insert_resource(
            super::super::SavedWorldLoadRequest::new(
                destination,
                cyrus_assets::menu::MenuPicture {
                    width: 640,
                    height: 480,
                    rgba: saved_pixels.clone(),
                },
            )
            .unwrap(),
        );
    } else if scripted {
        let mut commands = app.world_mut().commands();
        cyrus_script::script::request_world(&mut commands, [destination as i32, 9, 2560]).unwrap();
        app.world_mut().flush();
    } else {
        app.insert_resource(super::super::WorldLoadRequest(destination.to_string()));
    }
    if matches!(repair, Some(MissingAsset::Artwork | MissingAsset::Menu)) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.world().contains_resource::<SceneLoadError>()
            && std::time::Instant::now() < deadline
        {
            app.update();
            std::thread::yield_now();
        }
        assert!(app.world().resource::<SceneLoadError>().0.contains(&path));
        assert!(!app.world().contains_resource::<StartGame>());
        assert!(app.world().get_entity(old_player).is_ok());
        assert!(
            !app.world()
                .contains_resource::<super::super::WorldLoadRequest>()
        );
        directory.insert_asset(std::path::Path::new(&path), repair_bytes);
        app.insert_resource(super::super::WorldLoadRequest(destination.to_string()));
    }
    if repair == Some(MissingAsset::Menu) {
        // Let the request initiate its own retry, then synchronize with that
        // load rather than timing JSON decoding against concurrent tests.
        app.update();
        let menu = app.world().resource::<StartupPresentation>().menu.clone();
        let server = app.world().resource::<AssetServer>().clone();
        let mut completion = std::pin::pin!(server.wait_for_asset(&menu));
        loop {
            app.update();
            if let Some(result) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut completion)) {
                result.expect("repaired installed menu must finish loading");
                break;
            }
            std::thread::yield_now();
        }
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.world().get_resource::<StartGame>().is_none() && std::time::Instant::now() < deadline
    {
        app.update();
        std::thread::yield_now();
    }
    assert_eq!(
        app.world().resource::<StartGame>().background.len(),
        640 * 480 * 4
    );
    let mut expected_random = cyrus_game::random::EngineRandom::default();
    let frame = if saved || artwork.len() == 1 {
        0
    } else {
        expected_random.rnd(artwork.len() as i32).unwrap() as usize
    };
    assert_eq!(
        app.world()
            .resource::<cyrus_game::random::EngineRandom>()
            .state(),
        expected_random.state(),
        "save restoration never selects destination artwork; ordinary multi-frame artwork uses one draw"
    );
    assert_eq!(
        app.world().resource::<StartGame>().background,
        if saved {
            saved_pixels
        } else {
            artwork[frame].clone()
        }
    );
    assert_eq!(
        app.world().resource::<StartGame>().artwork_world(),
        if saved { None } else { Some(destination) }
    );
    if destination != 0 {
        assert!(!new_game_artwork.contains(&app.world().resource::<StartGame>().background));
    }
    assert_eq!(
        app.world()
            .resource::<cyrus_world::lifecycle::SceneRequest>()
            .0,
        destination.to_string()
    );
    assert_eq!(
        *app.world()
            .resource::<cyrus_script::player::placement::MarkerEntry>(),
        if scripted {
            cyrus_script::player::placement::MarkerEntry {
                marker: 9,
                heading: 512,
            }
        } else {
            default()
        }
    );
    app.update();
    assert_eq!(
        *app.world().resource::<State<AppState>>().get(),
        AppState::Loading
    );
    assert!(app.world().get_entity(old_player).is_err());
    assert!(!app.world().get::<Camera>(camera).unwrap().is_active);
    // The host consumes this marker when it admits destination preparation.
    assert!(
        app.world_mut()
            .remove_resource::<cyrus_world::lifecycle::ReloadScene>()
            .is_some()
    );
    if scripted {
        use bevy::world_serialization::{WorldAsset, WorldSerializationPlugin};
        app.add_plugins(WorldSerializationPlugin)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f32(1.0 / 12.0),
            ))
            .insert_resource(
                cyrus_script::clock::SimulationClock::new(cyrus_assets::script::ClockSettings {
                    normal_frame_rate: 12,
                    min_frame_rate: 6,
                    max_frame_rate: 60,
                    use_smooth_fps: false,
                    use_smooth_divisor: false,
                })
                .unwrap(),
            )
            .insert_resource(super::super::Playback {
                count: 0,
                live: None,
                title: default(),
                title_status: default(),
                title_fills_window: false,
                elapsed: 0.0,
                failed: false,
            })
            .add_systems(
                Update,
                (
                    poll.run_if(in_state(AppState::Loading)),
                    super::super::fade::advance,
                )
                    .chain(),
            )
            .add_systems(OnEnter(AppState::InGame), fade_in_world)
            .add_systems(OnExit(AppState::Loading), cleanup);
        app.world_mut()
            .resource_mut::<StartupPresentation>()
            .title_visible = true;
        let root = app
            .world_mut()
            .resource_mut::<Assets<WorldAsset>>()
            .add(WorldAsset::new(World::new()));
        app.world_mut().spawn(WorldAssetRoot(root));
        app.insert_resource(PreparedWorld {
            requested_name: destination.to_string(),
            world: Some(destination),
            animations: default(),
            scripts: default(),
            player_path: "empty.player".into(),
            scene_path: "empty.glb".into(),
            environment_path: "empty.environment".into(),
        })
        .insert_resource(WorldAssets(Vec::new()));
        let mut fade_steps = Vec::new();
        let mut saw_fade = false;
        let mut saw_clear_artwork = false;
        for _ in 0..100 {
            app.update();
            let loading = *app.world().resource::<State<AppState>>().get() == AppState::Loading;
            let colors = app
                .world_mut()
                .query_filtered::<&BackgroundColor, With<super::super::WorldEntryFade>>()
                .iter(app.world())
                .map(|color| color.0.alpha())
                .collect::<Vec<_>>();
            if loading && let Some(alpha) = colors.first() {
                fade_steps.push((alpha * 256.0).round() as u16);
            }
            saw_fade |= !colors.is_empty();
            saw_clear_artwork |= loading && saw_fade && colors.is_empty();
            if !loading {
                break;
            }
        }
        assert!(saw_fade, "script entry omitted its loading fade");
        let clear = fade_steps
            .windows(2)
            .position(|steps| steps[1] > steps[0])
            .unwrap();
        let fade_in = &fade_steps[..=clear];
        let expected: Vec<u16> = (1..22).map(|tick| 256 - 12 * tick).collect();
        assert_eq!(
            fade_in, expected,
            "one capture per nominal tick must retain all loading fade steps"
        );
        let expected: Vec<u16> = (1..=22).map(|tick| (12 * tick).min(256)).collect();
        assert_eq!(
            &fade_steps[clear + 1..clear + 1 + expected.len()],
            expected,
            "loading fade-out must retain each nominal step through black"
        );
        assert!(
            fade_steps[clear + 1 + expected.len()..]
                .iter()
                .all(|step| *step == 256)
        );
        assert!(
            saw_clear_artwork,
            "ready caches hid artwork behind overlapping fades"
        );
        assert_eq!(
            *app.world().resource::<State<AppState>>().get(),
            AppState::InGame
        );
        assert!(!app.world().contains_resource::<StartGame>());
        assert!(
            app.world_mut()
                .query::<&super::super::WorldEntryFade>()
                .iter(app.world())
                .next()
                .is_some(),
            "world entry must retain the final black overlay until gameplay publishes"
        );
    } else {
        app.world_mut()
            .resource_mut::<NextState<AppState>>()
            .set(AppState::InGame);
    }
    app.update();
    let new_player = app
        .world_mut()
        .query_filtered::<Entity, With<Player>>()
        .single(app.world())
        .unwrap();
    assert_ne!(old_player, new_player);
    assert!(app.world().get::<Camera>(camera).unwrap().is_active);
}

#[test]
fn world_loading_draws_only_the_bar_and_percentage() {
    let mut images = Assets::<Image>::default();
    let background = [17, 18, 19, 255].repeat(640 * 480);
    let image = images.add(Image::new(
        bevy::render::render_resource::Extent3d {
            width: 640,
            height: 480,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        background.clone(),
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    ));
    let mut game = StartGame {
        image,
        background: background.clone(),
        font: cyrus_text::Font {
            start: b'%'.into(),
            glyphs: vec![
                cyrus_text::Glyph {
                    enabled: true,
                    width: 2,
                    height: 1,
                    pixels: vec![1, 1],
                    offset: [0, 6],
                };
                usize::from(b'9' - b'%' + 1)
            ],
            palette: vec![[0; 3], [63, 39, 1]],
            ..default()
        },
        ..default()
    };
    update_progress(&mut game, &mut images, 0, 6);
    assert_eq!(
        images.get(&game.image).unwrap().data.as_ref().unwrap(),
        &background
    );
    update_progress(&mut game, &mut images, 1, 6);
    let pixels = images.get(&game.image).unwrap().data.as_ref().unwrap();
    // Glyph colour (252, 156, 4) at alpha 180 over the (17, 18, 19) artwork.
    assert_eq!(&pixels[(457 * 640 + 32) * 4..][..4], &[183, 115, 8, 255]);
    assert_eq!(&pixels[(448 * 640 + 128) * 4..][..4], &[216, 20, 16, 255]);
    assert_eq!(&pixels[(448 * 640 + 129) * 4..][..4], &[11, 12, 13, 255]);
    for y in 455..480 {
        assert_eq!(
            &pixels[(y * 640 + 320) * 4..(y * 640 + 640) * 4],
            &background[(y * 640 + 320) * 4..(y * 640 + 640) * 4],
        );
    }
    let before = pixels.clone();
    update_progress(&mut game, &mut images, 0, 6);
    assert_eq!(game.progress, (1, 6));
    assert_eq!(
        images.get(&game.image).unwrap().data.as_ref().unwrap(),
        &before
    );
}

#[test]
fn progress_uses_the_original_rectangle_and_preserves_artwork() {
    let mut pixels = [17, 18, 19, 255].repeat(640 * 480);
    let pixel = |pixels: &[u8], x: usize, y: usize| {
        pixels[(y * 640 + x) * 4..(y * 640 + x + 1) * 4].to_vec()
    };
    paint_progress(&mut pixels, &default(), 0, 2);
    assert_eq!(pixel(&pixels, 32, 448), [17, 18, 19, 255]);
    paint_progress(&mut pixels, &default(), 1, 2);
    assert_eq!(pixel(&pixels, 31, 448), [17, 18, 19, 255]);
    assert_eq!(pixel(&pixels, 32, 447), [17, 18, 19, 255]);
    assert_eq!(pixel(&pixels, 320, 448), [216, 20, 16, 255]);
    assert_eq!(pixel(&pixels, 321, 448), [11, 12, 13, 255]);
    assert_eq!(pixel(&pixels, 608, 454), [11, 12, 13, 255]);
    assert_eq!(pixel(&pixels, 609, 454), [17, 18, 19, 255]);
    assert_eq!(pixel(&pixels, 608, 455), [17, 18, 19, 255]);
    assert_eq!(pixel(&pixels, 32, 455), [17, 18, 19, 255]);
    // Each update paints onto a fresh copy of the artwork, as `update_progress` does.
    let mut pixels = [17, 18, 19, 255].repeat(640 * 480);
    paint_progress(&mut pixels, &default(), 1, 6);
    assert_eq!(pixel(&pixels, 128, 448), [216, 20, 16, 255]);
    assert_eq!(pixel(&pixels, 129, 448), [11, 12, 13, 255]);
    let mut pixels = [17, 18, 19, 255].repeat(640 * 480);
    paint_progress(&mut pixels, &default(), 2, 2);
    assert_eq!(pixel(&pixels, 608, 454), [216, 20, 16, 255]);
    assert_eq!(pixel(&pixels, 609, 454), [17, 18, 19, 255]);
}
