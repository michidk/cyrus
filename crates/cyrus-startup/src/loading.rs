//! The installed title stays visible until menu or world assets are ready.
use super::{StartGame, StartupPresentation};
use bevy::asset::{AssetLoader, LoadContext, io::Reader};
use bevy::world_serialization::WorldInstance;
use bevy::{asset::RecursiveDependencyLoadState, prelude::*};
use cyrus_assets::loading_artwork::LoadingArtwork;
use cyrus_assets::menu::MenuAsset;
use cyrus_game::AppState;
use cyrus_world::lifecycle::{PreparationProgress, PreparedWorld, SceneLoadError};

#[derive(Resource)]
struct WorldAssets(Vec<UntypedHandle>);
/// Six sidecar handles plus the spawn and entry steps counted after preparation.
const WORLD_ASSET_STEPS: usize = 8;

#[derive(bevy::ecs::system::SystemParam)]
struct WorldEntry<'w, 's> {
    game: Option<ResMut<'w, StartGame>>,
    playback: ResMut<'w, super::Playback>,
    prepared: Option<Res<'w, PreparedWorld>>,
    preparation: Option<Res<'w, PreparationProgress>>,
    world_assets: Option<Res<'w, WorldAssets>>,
    scene_error: Option<Res<'w, SceneLoadError>>,
    #[cfg(not(target_arch = "wasm32"))]
    menu_prepared: Option<Res<'w, crate::preparation::MenuPrepared>>,
    #[cfg(target_arch = "wasm32")]
    sound_bank: Option<Res<'w, cyrus_audio::SoundBankHandle>>,
    #[cfg(target_arch = "wasm32")]
    sound_settings: Option<Res<'w, cyrus_audio::sound::SoundSettings>>,
    spawner: Res<'w, WorldInstanceSpawner>,
    instances: Query<'w, 's, Option<&'static WorldInstance>, With<WorldAssetRoot>>,
    clock: Option<Res<'w, cyrus_script::clock::SimulationClock>>,
    fades: Query<'w, 's, &'static super::fade::Fade>,
}

#[derive(Default, TypePath)]
struct LoadingArtworkLoader;
impl AssetLoader for LoadingArtworkLoader {
    type Asset = LoadingArtwork;
    type Settings = ();
    type Error = anyhow::Error;
    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<LoadingArtwork, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let artwork: LoadingArtwork = serde_json::from_slice(&bytes)?;
        artwork.validate()?;
        Ok(artwork)
    }
    fn extensions(&self) -> &[&str] {
        &["loading"]
    }
}

pub(super) fn register(app: &mut App) {
    app.init_asset::<LoadingArtwork>()
        .init_asset_loader::<LoadingArtworkLoader>();
    app.add_systems(Update, begin_requested_world)
        .add_systems(OnEnter(AppState::Loading), suspend_world_cameras)
        .add_systems(OnExit(AppState::Loading), resume_world_cameras)
        .add_systems(Update, poll.run_if(in_state(AppState::Loading)))
        .add_systems(
            Update,
            super::fade::advance
                .after(cyrus_script::script::OrdinaryUpdates)
                .after(poll),
        )
        .add_systems(
            Update,
            present_loading_fade
                .after(super::fade::advance)
                .run_if(in_state(AppState::Loading)),
        )
        .add_systems(OnEnter(AppState::InGame), fade_in_world)
        .add_systems(Last, present_saved_session)
        .add_systems(OnExit(AppState::Loading), cleanup);
}

#[derive(Component)]
struct SavedSessionPicture;

type SavedSessionReadiness<'w> = (
    Res<'w, State<AppState>>,
    Option<Res<'w, cyrus_script::script::CameraFrameState>>,
    Option<Res<'w, cyrus_script::script::ScriptActors>>,
    Option<Res<'w, cyrus_script::script::WorldClockSample>>,
);

fn present_saved_session(
    mut commands: Commands,
    retained: Option<Res<super::SavedSessionLoading>>,
    game: Option<Res<StartGame>>,
    (state, camera, actors, sample): SavedSessionReadiness,
    pictures: Query<Entity, With<SavedSessionPicture>>,
) {
    let ready = *state.get() == AppState::InGame
        && camera.is_some_and(|camera| camera.published.is_some())
        && actors
            .as_ref()
            .and_then(|actors| actors.current.as_ref())
            .is_some_and(|world| {
                world.ordinary_updates() > 0
                    && sample
                        .as_ref()
                        .and_then(|sample| sample.presentation_step(world.generation()))
                        .is_some()
            });
    if retained
        .as_ref()
        .is_none_or(|retained| retained.committed && ready)
    {
        for entity in &pictures {
            commands.entity(entity).despawn();
        }
        if retained.is_some() {
            commands.remove_resource::<super::SavedSessionLoading>();
        }
        return;
    }
    if !pictures.is_empty() {
        return;
    }
    let Some(game) = game.filter(|game| !game.uses_world_entry_fades()) else {
        return;
    };
    commands
        .spawn((
            SavedSessionPicture,
            GlobalZIndex(i32::MAX),
            BackgroundColor(Color::BLACK),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .with_children(|parent| {
            parent.spawn((
                ImageNode::new(game.image.clone()),
                Node {
                    height: percent(100),
                    max_width: percent(100),
                    aspect_ratio: Some(640. / 480.),
                    ..default()
                },
            ));
        });
}

#[derive(bevy::ecs::system::SystemParam)]
struct ArtworkAssets<'w, 's> {
    images: Res<'w, Assets<LoadingArtwork>>,
    pending: Local<'s, Option<(String, Handle<LoadingArtwork>)>>,
    #[cfg(not(target_arch = "wasm32"))]
    install: Option<Res<'w, cyrus_assets::install::GameInstall>>,
    #[cfg(not(target_arch = "wasm32"))]
    preparation: Local<'s, Option<(String, bevy::tasks::Task<anyhow::Result<()>>)>>,
}

#[derive(bevy::ecs::system::SystemParam)]
struct WorldRequests<'w> {
    inspection: Option<Res<'w, super::WorldLoadRequest>>,
    saved: Option<Res<'w, super::SavedWorldLoadRequest>>,
    reload: Option<Res<'w, cyrus_world::lifecycle::ReloadScene>>,
    scene: Option<Res<'w, cyrus_world::lifecycle::SceneRequest>>,
}

fn begin_requested_world(
    mut commands: Commands,
    requests: WorldRequests,
    assets: (
        Res<AssetServer>,
        Res<Assets<MenuAsset>>,
        ResMut<Assets<Image>>,
    ),
    mut artwork: ArtworkAssets,
    mut startup: ResMut<StartupPresentation>,
    mut next: ResMut<NextState<AppState>>,
    (state, mut random): (
        Res<State<AppState>>,
        ResMut<cyrus_game::random::EngineRandom>,
    ),
) {
    let (assets, menus, mut images) = assets;
    let WorldRequests {
        inspection,
        saved,
        reload,
        scene,
    } = requests;
    let scripted = reload.is_some() && inspection.is_none() && saved.is_none();
    let saved_world = saved.as_ref().map(|saved| saved.world.to_string());
    let request = saved_world
        .as_ref()
        .or_else(|| inspection.as_ref().map(|request| &request.0))
        .or_else(|| {
            if scripted {
                scene.as_ref().map(|scene| &scene.0)
            } else {
                None
            }
        });
    let Some(request) = request else { return };
    if !matches!(state.get(), AppState::InGame | AppState::Menu) {
        return;
    }
    if startup.menu == Handle::default() {
        startup.menu = assets.load("cache://menu/book.menu");
    }
    let Some(book) = menus.get(&startup.menu) else {
        if let Some(bevy::asset::LoadState::Failed(error)) =
            assets.get_load_state(startup.menu.id())
        {
            let message = format!("World {} loading artwork: {error}", *request);
            error!("{message}");
            commands.insert_resource(SceneLoadError(message));
            commands.remove_resource::<super::WorldLoadRequest>();
            commands.remove_resource::<super::SavedWorldLoadRequest>();
            commands.remove_resource::<cyrus_world::lifecycle::ReloadScene>();
            // Re-enter the loader on the next explicit request after cache repair.
            startup.menu = Handle::default();
        }
        return;
    };
    let (world, pictures) = if let Some(saved) = saved.as_ref() {
        (saved.world, std::slice::from_ref(&saved.screen))
    } else if *request == book.new_game.world.to_string() {
        (book.new_game.world, book.new_game.loading.as_slice())
    } else {
        if artwork
            .pending
            .as_ref()
            .is_none_or(|(world, _)| *world != *request)
        {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(install) = artwork.install.as_ref() {
                use bevy::tasks::{IoTaskPool, block_on, poll_once};
                let install = (**install).clone();
                if artwork
                    .preparation
                    .as_ref()
                    .is_none_or(|(world, _)| *world != *request)
                {
                    let name = request.clone();
                    *artwork.preparation = Some((
                        name.clone(),
                        IoTaskPool::get().spawn(async move {
                            cyrus_assets::loading_artwork::export(
                                &install,
                                &name,
                                cyrus_config::cache_dir(),
                            )
                        }),
                    ));
                }
                let Some((_, preparation)) = artwork.preparation.as_mut() else {
                    return;
                };
                let Some(result) = block_on(poll_once(preparation)) else {
                    return;
                };
                *artwork.preparation = None;
                if let Err(error) = result {
                    commands.insert_resource(SceneLoadError(format!(
                        "World {} loading artwork: {error:#}",
                        *request
                    )));
                    commands.remove_resource::<super::WorldLoadRequest>();
                    commands.remove_resource::<cyrus_world::lifecycle::ReloadScene>();
                    return;
                }
            }
            *artwork.pending = Some((
                request.clone(),
                assets.load(format!("cache://loading/{request}.loading")),
            ));
        }
        let Some((_, handle)) = artwork.pending.as_ref() else {
            return;
        };
        let Some(artwork) = artwork.images.get(handle) else {
            if let Some(bevy::asset::LoadState::Failed(error)) = assets.get_load_state(handle.id())
            {
                commands.insert_resource(SceneLoadError(format!(
                    "World {} loading artwork: {error}",
                    *request
                )));
                commands.remove_resource::<super::WorldLoadRequest>();
                commands.remove_resource::<cyrus_world::lifecycle::ReloadScene>();
                // A later explicit request must ask AssetServer to load again. Retaining
                // this failed handle bypasses its retry path even after the file is repaired.
                *artwork.pending = None;
            }
            return;
        };
        (artwork.world, artwork.pictures.as_slice())
    };
    commands.insert_resource(cyrus_world::lifecycle::SceneRequest(request.clone()));
    commands.insert_resource(cyrus_world::lifecycle::ReloadScene);
    if !scripted {
        commands.insert_resource(cyrus_script::player::placement::MarkerEntry::default());
    }
    commands.remove_resource::<super::WorldLoadRequest>();
    commands.remove_resource::<super::SavedWorldLoadRequest>();
    commands.remove_resource::<cyrus_game::PauseBookEntry>();
    commands.remove_resource::<cyrus_script::PausedGameplay>();
    super::menu::begin_world_loading(
        &mut commands,
        &mut images,
        &mut next,
        book,
        if saved.is_some() {
            super::menu::WorldLoadingBackground::Saved(&pictures[0])
        } else {
            super::menu::WorldLoadingBackground::Artwork { world, pictures }
        },
        &mut random,
    );
}

#[derive(Component)]
struct LoadingPausedCamera;

fn suspend_world_cameras(
    mut commands: Commands,
    mut cameras: Query<(Entity, &mut Camera), super::view3d::GameplayCameras>,
) {
    for (entity, mut camera) in &mut cameras {
        if camera.is_active {
            camera.is_active = false;
            commands.entity(entity).insert(LoadingPausedCamera);
        }
    }
}

fn resume_world_cameras(
    mut commands: Commands,
    mut cameras: Query<(Entity, &mut Camera), With<LoadingPausedCamera>>,
) {
    for (entity, mut camera) in &mut cameras {
        camera.is_active = true;
        commands.entity(entity).remove::<LoadingPausedCamera>();
    }
}

fn poll(
    mut commands: Commands,
    assets: Res<AssetServer>,
    mut startup: ResMut<StartupPresentation>,
    input: (Res<ButtonInput<KeyCode>>, ResMut<NextState<AppState>>),
    entry: WorldEntry,
    rendering: (
        ResMut<Assets<Image>>,
        Query<Entity, With<super::menu::MenuNotice>>,
    ),
) {
    let (keys, mut next) = input;
    let WorldEntry {
        mut game,
        mut playback,
        prepared,
        preparation,
        world_assets,
        scene_error,
        #[cfg(not(target_arch = "wasm32"))]
        menu_prepared,
        #[cfg(target_arch = "wasm32")]
        sound_bank,
        #[cfg(target_arch = "wasm32")]
        sound_settings,
        spawner,
        instances,
        clock,
        fades,
    } = entry;
    let (mut images, notices) = rendering;
    if !startup.title_visible {
        return;
    }
    // Direct inspections show the title without menu-entry fades.
    let fade_clock = clock
        .filter(|_| {
            game.as_ref()
                .is_some_and(|game| game.uses_world_entry_fades())
        })
        .map(|clock| clock.settings());
    let loading_fade_in = fade_clock.is_some()
        && (game.as_ref().is_some_and(|game| !game.faded_in)
            || fades.iter().any(super::fade::Fade::fading_in));
    if let (Some(game), Some(settings)) = (game.as_mut(), fade_clock)
        && !game.faded_in
    {
        super::fade::spawn(&mut commands, settings, true);
        game.faded_in = true;
    }
    if game.is_some() {
        if let Some(error) = scene_error {
            startup.error = Some(error.0.clone());
        }
        let offset = preparation.as_ref().map_or(0, |p| p.total);
        if prepared.is_none()
            && startup.error.is_none()
            && let Some(game) = game.as_mut()
        {
            let (done, total) = preparation
                .as_ref()
                .map_or((0, WORLD_ASSET_STEPS), |stage| {
                    (stage.done, offset + WORLD_ASSET_STEPS)
                });
            update_progress(game, &mut images, done, total);
        }
        if startup.error.is_none()
            && let Some(prepared) = prepared
        {
            if let Some(handles) = world_assets {
                let mut loaded = 0;
                for handle in &handles.0 {
                    if let Some(bevy::asset::LoadState::Failed(error)) =
                        assets.get_load_state(handle.id())
                    {
                        startup.error = Some(format!("World {}: {error}", prepared.requested_name));
                        break;
                    }
                    if let Some(RecursiveDependencyLoadState::Failed(error)) =
                        assets.get_recursive_dependency_load_state(handle.id())
                    {
                        startup.error = Some(format!("World {}: {error}", prepared.requested_name));
                        break;
                    }
                    if assets.is_loaded_with_dependencies(handle.id()) {
                        loaded += 1;
                    }
                }
                let spawned = !instances.is_empty()
                    && instances.iter().all(|instance| {
                        instance.is_some_and(|instance| spawner.instance_is_ready(**instance))
                    });
                if let Some(game) = game.as_mut() {
                    let total = offset + handles.0.len() + 2;
                    let done = offset + loaded + 1 + usize::from(spawned);
                    update_progress(game, &mut images, done, total);
                }
                if loaded == handles.0.len()
                    && spawned
                    && startup.error.is_none()
                    && !loading_fade_in
                {
                    let fade_out = game.as_ref().and_then(|game| game.fade_out);
                    match (fade_out, fade_clock) {
                        (None, Some(settings)) => {
                            if let Some(game) = game.as_mut() {
                                game.fade_out =
                                    Some(super::fade::spawn(&mut commands, settings, false));
                            }
                        }
                        (Some(fade), _) if !fades.get(fade).is_ok_and(|f| f.black()) => {}
                        _ => {
                            commands.remove_resource::<StartGame>();
                            next.set(AppState::InGame);
                        }
                    }
                }
            } else {
                let handles = vec![
                    prepared.animations.clone().untyped(),
                    prepared.scripts.clone().untyped(),
                    assets
                        .load::<cyrus_script::player::data::PlayerScene>(
                            prepared.player_path.clone(),
                        )
                        .untyped(),
                    assets
                        .load::<cyrus_assets::environment::Environment>(
                            prepared.environment_path.clone(),
                        )
                        .untyped(),
                    assets.load::<Gltf>(prepared.scene_path.clone()).untyped(),
                    assets
                        .load::<cyrus_assets::hud::HudAsset>("cache://hud/overlay.hud")
                        .untyped(),
                ];
                for handle in &handles {
                    if (matches!(
                        assets.get_load_state(handle.id()),
                        Some(bevy::asset::LoadState::Failed(_))
                    ) || matches!(
                        assets.get_recursive_dependency_load_state(handle.id()),
                        Some(RecursiveDependencyLoadState::Failed(_))
                    )) && let Some(path) = assets.get_path(handle.id())
                    {
                        assets.reload(path);
                    }
                }
                if let Some(game) = game.as_mut() {
                    update_progress(game, &mut images, offset + 1, offset + handles.len() + 2);
                }
                commands.insert_resource(WorldAssets(handles));
            }
        }
        if startup.error.is_some() && keys.just_pressed(KeyCode::Escape) {
            commands.remove_resource::<StartGame>();
            commands.remove_resource::<SceneLoadError>();
            next.set(AppState::Menu);
        }
    } else {
        #[cfg(not(target_arch = "wasm32"))]
        let title = if menu_prepared.is_some() {
            super::title::Status::Menu
        } else {
            super::title::Status::Preparing
        };
        #[cfg(target_arch = "wasm32")]
        let title = super::title::Status::Menu;
        playback.title_status = title;
        #[cfg(not(target_arch = "wasm32"))]
        if menu_prepared.is_none() && startup.error.is_none() {
            return;
        }
        if startup.error.is_none() {
            if startup.menu == Handle::default() {
                startup.menu = assets.load::<MenuAsset>("cache://menu/book.menu");
            }
            match assets.get_recursive_dependency_load_state(startup.menu.id()) {
                Some(RecursiveDependencyLoadState::Loaded) => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        if sound_settings.is_none() {
                            playback.title_status = super::title::Status::Sound;
                            let Some(bank) = sound_bank else {
                                return;
                            };
                            if let Some(bevy::asset::LoadState::Failed(error)) =
                                assets.get_load_state(bank.0.id())
                            {
                                startup.error = Some(format!("Menu effects unavailable: {error}"));
                            } else if let Some(RecursiveDependencyLoadState::Failed(error)) =
                                assets.get_recursive_dependency_load_state(bank.0.id())
                            {
                                startup.error = Some(format!("Menu effects unavailable: {error}"));
                            } else {
                                return;
                            }
                        }
                    }
                    if startup.error.is_none() {
                        next.set(AppState::Menu);
                    }
                }
                Some(RecursiveDependencyLoadState::Failed(error)) => {
                    startup.error = Some(format!(
                        "Menu assets unavailable: {error}. Re-export startup assets."
                    ))
                }
                _ => {
                    if let Some(bevy::asset::LoadState::Failed(error)) =
                        assets.get_load_state(startup.menu.id())
                    {
                        startup.error = Some(format!(
                            "Menu assets unavailable: {error}. Re-export startup assets."
                        ));
                    }
                }
            }
        }
    }
    if let Some(error) = &startup.error
        && notices.is_empty()
    {
        super::menu::notice(
            &mut commands,
            if game.is_some() {
                format!("{error}\nPress Escape to return to the menu.")
            } else {
                error.clone()
            },
        );
    }
}

/// The first world view fades in from the black left by the loading fade-out.
fn fade_in_world(mut fades: Query<(&mut super::fade::Fade, &mut Visibility)>) {
    for (mut fade, mut visibility) in &mut fades {
        if fade.black() {
            fade.reverse();
            *visibility = Visibility::Inherited;
        }
    }
}

#[derive(PartialEq)]
struct LoadingRasterKey(bevy::asset::AssetId<Image>, u16, (usize, usize));

/// Composite the installed black rectangle in encoded framebuffer channels.
/// Preservation's HUD rectangle, movie blend and sky destination-reconstruction
/// contracts apply before the next RGB565 store, rather than linear UI blending.
fn present_loading_fade(
    game: Option<Res<StartGame>>,
    mut images: ResMut<Assets<Image>>,
    mut fades: Query<(&BackgroundColor, &mut Visibility), With<super::fade::Fade>>,
    mut previous: Local<Option<LoadingRasterKey>>,
) {
    let Some(game) = game.filter(|game| !game.background.is_empty()) else {
        return;
    };
    let mut opacity = 0;
    for (colour, mut visibility) in &mut fades {
        opacity = (colour.0.alpha() * 256.0).round() as u16;
        *visibility = Visibility::Hidden;
    }
    let key = LoadingRasterKey(game.image.id(), opacity, game.progress);
    if previous.as_ref() == Some(&key) {
        return;
    }
    let Some(mut image) = images.get_mut(&game.image) else {
        return;
    };
    let mut pixels = game.background.clone();
    paint_progress(&mut pixels, &game.font, game.progress.0, game.progress.1);
    for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = index as u32 % 640;
        let y = index as u32 / 640;
        let mut colour = cyrus_assets::framebuffer::store([pixel[0], pixel[1], pixel[2]], x, y);
        if opacity != 0 {
            colour = cyrus_assets::framebuffer::blend(colour, [0; 3], opacity, x, y);
        }
        pixel[..3].copy_from_slice(&colour);
        pixel[3] = 255;
    }
    image.data = Some(pixels);
    *previous = Some(key);
}

fn update_progress(game: &mut StartGame, images: &mut Assets<Image>, done: usize, total: usize) {
    let percent = ((done * 100 + total / 2) / total) as u8;
    let (previous_done, previous_total) = game.progress;
    let previous_percent =
        ((previous_done * 100 + previous_total / 2) / previous_total.max(1)) as u8;
    if percent <= previous_percent || game.background.is_empty() {
        return;
    }
    if let Some(mut image) = images.get_mut(&game.image) {
        let mut pixels = game.background.clone();
        game.progress = (done, total);
        paint_progress(&mut pixels, &game.font, game.progress.0, game.progress.1);
        image.data = Some(pixels);
    }
}

/// Preservation's world-loading viewport and REDSEL label, independent of host speed.
fn paint_progress(pixels: &mut [u8], font: &cyrus_text::Font, done: usize, total: usize) {
    if done == 0 {
        return;
    }
    let filled = (576 * done + total / 2) / total;
    let percent = (100 * done + total / 2) / total;
    // The fill is the system palette block's entry 147 (54, 5, 4) scaled by four, which the
    // original's nearest-colour lookup returns for its (63, 0, 0) request (it dithers between
    // (214..222, 20..24, 8..16); the mean is (218, 21, 14)). Both rectangles use inclusive edges:
    // a 577 by 7 track, and a fill reaching `filled` pixels past its left edge (measured from
    // captures of the original).
    for y in 448..=454 {
        for x in 32..=608 {
            let at = (y * 640 + x) * 4;
            if x <= 32 + filled {
                pixels[at..at + 4].copy_from_slice(&[216, 20, 16, 255]);
            } else {
                // The unfilled track darkens the picture: a 180/255 blend toward (9, 9, 10),
                // fitted to captures of the original (mean error 2.5 levels per channel).
                for (value, dark) in pixels[at..at + 3].iter_mut().zip([9u32, 9, 10]) {
                    *value = ((u32::from(*value) * 75 + dark * 180 + 127) / 255) as u8;
                }
            }
        }
    }
    // Alphas fitted to captures of the original (mean error 2.5 levels against 10.8 for the
    // previous 255 and 180): the label is translucent like the track.
    font.draw_shadowed(pixels, 640, &format!("{percent}%"), [32, 451], [180, 140]);
}

fn cleanup(mut commands: Commands) {
    commands.remove_resource::<WorldAssets>();
    commands.remove_resource::<StartGame>();
}

#[cfg(test)]
mod tests;
