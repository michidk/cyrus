//! Background native scene export; commit cache references only after preparation succeeds.

use bevy::prelude::*;
use cyrus_assets::install::GameInstall;
use cyrus_assets::scene::export_scene_reporting;
use cyrus_game::AppState;
pub struct ScenePlugin;

/// Must run before `AssetPlugin` is added (Bevy builds sources at that point).
pub fn register_cache_source(app: &mut App) -> anyhow::Result<()> {
    cyrus_app::register_cache(app)
}

use cyrus_world::lifecycle::{
    CurrentScene, PreparationProgress, PreparedWorld, ReloadScene, SceneLoadError, SceneRequest,
    WorldChange,
};
use std::sync::{Mutex, mpsc};

enum Message {
    Stage(usize, usize, String),
    Done(anyhow::Result<u32>),
}
#[derive(Resource)]
struct Preparation {
    name: String,
    result: Mutex<mpsc::Receiver<Message>>,
    started: std::time::Instant,
}

#[derive(Resource)]
struct LastAttempt(String);

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CurrentScene>()
            .add_systems(OnEnter(AppState::InGame), load_requested)
            .add_systems(
                OnEnter(AppState::Loading),
                (clear_attempt, load_requested)
                    .chain()
                    .run_if(resource_exists::<cyrus_startup::StartGame>),
            )
            .add_systems(Update, finish.before(WorldChange))
            .add_systems(
                Update,
                load_requested.before(WorldChange).after(finish).run_if(
                    in_state(AppState::InGame).or_else(
                        in_state(AppState::Loading)
                            .and_then(resource_exists::<cyrus_startup::StartGame>),
                    ),
                ),
            );
    }
}

/// Cancel the receiver before rollback; a late export cannot publish over it.
pub(crate) fn cancel_preparation(world: &mut World) {
    world.remove_resource::<Preparation>();
    world.remove_resource::<cyrus_world::lifecycle::WorldPreparationPending>();
    world.remove_resource::<PreparationProgress>();
}

fn clear_attempt(mut commands: Commands) {
    commands.remove_resource::<LastAttempt>();
}

#[derive(bevy::ecs::system::SystemParam)]
struct LoadingEntry<'w> {
    game: Option<Res<'w, cyrus_startup::StartGame>>,
    reload: Option<Res<'w, ReloadScene>>,
    startup: Option<Res<'w, cyrus_startup::StartupPresentation>>,
    error: Option<Res<'w, SceneLoadError>>,
    state: Option<Res<'w, State<AppState>>>,
}

// Script reloads wait for startup to select installed artwork and enter Loading.
fn load_requested(
    mut commands: Commands,
    request: Res<SceneRequest>,
    install: Res<GameInstall>,
    current: Res<CurrentScene>,
    pending: Option<Res<Preparation>>,
    last: Option<Res<LastAttempt>>,
    entry: LoadingEntry,
) {
    let LoadingEntry {
        game,
        reload,
        startup,
        error,
        state,
    } = entry;
    let name = request.0.to_ascii_uppercase();
    if (startup.is_some()
        && (reload.is_some() || error.is_some())
        && state.is_some_and(|state| *state.get() != AppState::Loading))
        || pending.is_some()
        || (!request.is_changed() && last.is_some_and(|last| last.0 == name))
        || (game.is_none() && reload.is_none() && current.name == name)
    {
        return;
    }
    commands.remove_resource::<ReloadScene>();
    commands.remove_resource::<SceneLoadError>();
    commands.remove_resource::<PreparationProgress>();
    commands.insert_resource(LastAttempt(name.clone()));
    info!("world {name}: preparing");
    let install = install.clone();
    let requested = name.clone();
    let (sender, receiver) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name(format!("prepare world {name}"))
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let stages = sender.clone();
            let result = (|| {
                let world = cyrus_assets::scene::world_index(&install, &requested)?;
                let glb = cyrus_config::cache_dir().join(format!("{requested}.glb"));
                export_scene_reporting(&install, &requested, &glb, &|done, total, stage| {
                    let _ = stages.send(Message::Stage(done, total, stage.into()));
                })?;
                cyrus_assets::hud_export::export_hud(&install, cyrus_config::cache_dir())?;
                cyrus_assets::sound_export::export(&install, cyrus_config::cache_dir())?;
                Ok(world)
            })();
            let _ = sender.send(Message::Done(result));
        });
    match worker {
        Ok(_) => {
            commands.insert_resource(cyrus_world::lifecycle::WorldPreparationPending);
            commands.insert_resource(Preparation {
                name,
                result: Mutex::new(receiver),
                started: std::time::Instant::now(),
            });
        }
        Err(error) => {
            let error = format!("World {name} preparation worker: {error}");
            error!("{error}");
            commands.insert_resource(SceneLoadError(error));
        }
    }
}

fn finish(
    mut commands: Commands,
    pending: Option<Res<Preparation>>,
    request: Res<SceneRequest>,
    assets: Res<AssetServer>,
    script_hud: Option<Res<cyrus_script::script::ScriptHud>>,
    preferences: Option<Res<cyrus_game::preferences::Preferences>>,
) {
    let Some(pending) = pending else {
        return;
    };
    let result = loop {
        match pending
            .result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .try_recv()
        {
            Ok(Message::Stage(done, total, label)) => {
                debug!("world {}: {label} ({done}/{total})", pending.name);
                commands.insert_resource(PreparationProgress { done, total, label });
            }
            Ok(Message::Done(result)) => break result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                break Err(anyhow::anyhow!("preparation worker disconnected"));
            }
        }
    };
    commands.remove_resource::<Preparation>();
    commands.remove_resource::<cyrus_world::lifecycle::WorldPreparationPending>();
    if pending.name != request.0.to_ascii_uppercase() {
        debug!("world {}: superseded by a newer request", pending.name);
        return;
    }
    let result = result.and_then(|world| {
        if let (Some(hud), Some(preferences)) = (script_hud, preferences) {
            let path = cyrus_config::cache_dir().join("hud/overlay.hud");
            let data: cyrus_assets::hud::HudAsset = serde_json::from_slice(
                &std::fs::read(&path)
                    .map_err(|error| anyhow::anyhow!("{}: {error}", path.display()))?,
            )?;
            hud.configure(&data, &preferences);
        }
        Ok(world)
    });
    match result {
        Ok(world) => {
            info!(
                "world {}: prepared as world {world} in {:.1?}",
                pending.name,
                pending.started.elapsed()
            );
            for extension in ["animations", "scripts"] {
                let path = format!("cache://{}.{extension}", pending.name);
                if assets.get_path_id(path.clone()).is_some() {
                    assets.reload(path);
                }
            }
            let mut prepared = PreparedWorld::from_cache(pending.name.clone(), &assets);
            for path in [
                &prepared.player_path,
                &prepared.environment_path,
                &prepared.scene_path,
            ] {
                assets.reload(path.clone());
            }
            prepared.world = Some(world);
            commands.insert_resource(prepared);
        }
        Err(error) => {
            let error = format!("World {}: {error:#}", pending.name);
            error!("{error}");
            commands.insert_resource(SceneLoadError(error));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::{AssetLoader, LoadContext, io::Reader};
    use cyrus_assets::animation::{AnimationLoader, Animations};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(TypePath)]
    struct CountingAnimationLoader(Arc<AtomicUsize>);

    impl AssetLoader for CountingAnimationLoader {
        type Asset = Animations;
        type Settings = ();
        type Error = anyhow::Error;

        async fn load(
            &self,
            reader: &mut dyn Reader,
            settings: &(),
            context: &mut LoadContext<'_>,
        ) -> anyhow::Result<Animations> {
            self.0.fetch_add(1, Ordering::SeqCst);
            AnimationLoader.load(reader, settings, context).await
        }

        fn extensions(&self) -> &[&str] {
            &["animations"]
        }
    }

    fn publish_preparation(app: &mut App, world: u32) {
        let (sender, receiver) = mpsc::channel();
        sender.send(Message::Done(Ok(world))).unwrap();
        app.insert_resource(Preparation {
            name: "TEST".into(),
            result: Mutex::new(receiver),
            started: std::time::Instant::now(),
        });
        app.update();
    }

    fn wait_for_animation(app: &mut App, world: u32) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut settled = None;
        loop {
            app.update();
            let prepared = app.world().resource::<PreparedWorld>();
            let loaded = app
                .world()
                .resource::<Assets<Animations>>()
                .get(&prepared.animations)
                .is_some_and(|animation| animation.world == world);
            if loaded {
                let ready = settled.get_or_insert_with(std::time::Instant::now);
                if ready.elapsed() >= std::time::Duration::from_millis(100) {
                    return;
                }
            } else {
                settled = None;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "animation did not settle"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn publication_loads_cold_animation_once_and_refreshes_existing_handle() {
        use bevy::asset::io::{
            AssetSourceBuilder,
            memory::{Dir, MemoryAssetReader},
        };
        let directory = Dir::default();
        let write_animation = |world| {
            directory.insert_asset_text(
                std::path::Path::new("TEST.animations"),
                &serde_json::json!({"version":2,"world":world,"metadata":{"actors":[]},
                    "sections":{},"models":{},"unsupported":{}})
                .to_string(),
            );
        };
        write_animation(17);
        let source = directory.clone();
        let loads = Arc::new(AtomicUsize::new(0));
        let mut app = App::new();
        app.register_asset_source(
            "cache",
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: source.clone(),
                })
            }),
        )
        .add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Animations>()
        .init_asset::<cyrus_assets::script::Scripts>()
        .register_asset_loader(CountingAnimationLoader(loads.clone()))
        .insert_resource(SceneRequest("TEST".into()))
        .add_systems(Update, finish);
        app.finish();
        app.cleanup();
        publish_preparation(&mut app, 17);
        wait_for_animation(&mut app, 17);
        assert_eq!(
            loads.load(Ordering::SeqCst),
            1,
            "cold publication decoded twice"
        );
        let original = app.world().resource::<PreparedWorld>().animations.clone();
        write_animation(18);
        publish_preparation(&mut app, 18);
        wait_for_animation(&mut app, 18);
        assert_eq!(loads.load(Ordering::SeqCst), 2);
        assert_eq!(app.world().resource::<PreparedWorld>().animations, original);
        directory.insert_asset_text(std::path::Path::new("TEST.animations"),
            r#"{"version":1,"world":18,"metadata":{"actors":[]},"sections":{},"models":{},"unsupported":{}}"#);
        publish_preparation(&mut app, 18);
        let server = app.world().resource::<AssetServer>().clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !server.load_state(original.id()).is_failed() {
            app.update();
            assert!(
                std::time::Instant::now() < deadline,
                "invalid animation was not rejected"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn menu_request_waits_for_loading_before_starting_preparation() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::state::app::StatesPlugin,
            AssetPlugin::default(),
        ))
        .insert_state(AppState::Menu)
        .insert_resource(GameInstall {
            root: std::env::temp_dir().join("cyrus-absent-install"),
        })
        .insert_resource(SceneRequest("START".into()))
        .insert_resource(cyrus_startup::StartGame::default())
        .add_plugins(ScenePlugin);
        app.update();
        assert!(!app.world().contains_resource::<Preparation>());
        assert!(!app.world().contains_resource::<LastAttempt>());
    }

    #[test]
    fn reload_request_prepares_the_current_world_once() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::state::app::StatesPlugin,
            AssetPlugin::default(),
        ))
        .insert_state(AppState::InGame)
        .insert_resource(GameInstall {
            root: std::env::temp_dir().join("cyrus-absent-install"),
        })
        .insert_resource(SceneRequest("START".into()))
        .insert_resource(CurrentScene {
            name: "START".into(),
            world: Some(1),
        })
        .add_systems(Update, load_requested);
        app.update();
        assert!(!app.world().contains_resource::<Preparation>());
        app.insert_resource(ReloadScene);
        app.update();
        assert!(app.world().contains_resource::<Preparation>());
        assert!(!app.world().contains_resource::<ReloadScene>());
    }

    #[test]
    fn script_reload_waits_for_loading_presentation_before_preparing() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_state(AppState::InGame)
            .insert_resource(GameInstall {
                root: std::env::temp_dir().join("cyrus-absent-install"),
            })
            .init_resource::<cyrus_startup::StartupPresentation>()
            .init_resource::<CurrentScene>()
            .insert_resource(SceneRequest("3".into()))
            .add_systems(Update, load_requested);
        let mut commands = app.world_mut().commands();
        cyrus_script::script::request_world(&mut commands, [5, 9, 2560]).unwrap();
        app.world_mut().flush();
        app.update();
        assert!(!app.world().contains_resource::<Preparation>());
        assert!(app.world().contains_resource::<ReloadScene>());
        app.world_mut().remove_resource::<ReloadScene>();
        app.insert_resource(SceneLoadError(
            "World 5 loading artwork: unavailable".into(),
        ));
        app.update();
        assert!(!app.world().contains_resource::<Preparation>());
        app.insert_resource(ReloadScene);
        app.insert_state(AppState::Loading);
        app.update();
        assert!(app.world().contains_resource::<Preparation>());
        assert!(!app.world().contains_resource::<ReloadScene>());
        assert_eq!(
            app.world()
                .resource::<cyrus_script::player::placement::MarkerEntry>()
                .marker,
            9
        );
    }

    #[test]
    fn completed_preparation_keeps_progress_but_releases_capture_guard() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            cyrus_world::animation::AnimationPlugin,
            cyrus_world::lifecycle::WorldPlugin,
        ))
        .insert_resource(SceneRequest("TEST".into()))
        .insert_resource(cyrus_world::lifecycle::WorldPreparationPending)
        .add_systems(Update, finish);
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Message::Stage(1, 1, "prepared".into()))
            .unwrap();
        sender.send(Message::Done(Ok(17))).unwrap();
        app.insert_resource(Preparation {
            name: "TEST".into(),
            result: Mutex::new(receiver),
            started: std::time::Instant::now(),
        });
        app.update();
        assert!(!app.world().contains_resource::<Preparation>());
        assert!(
            !app.world()
                .contains_resource::<cyrus_world::lifecycle::WorldPreparationPending>()
        );
        assert_eq!(app.world().resource::<PreparationProgress>().done, 1);
        assert_eq!(app.world().resource::<PreparedWorld>().world, Some(17));
    }

    #[test]
    fn failed_preparation_preserves_the_committed_scene_and_references() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            cyrus_world::animation::AnimationPlugin,
            cyrus_world::lifecycle::WorldPlugin,
        ))
        .insert_resource(GameInstall {
            root: std::env::temp_dir().join("cyrus-absent-install"),
        })
        .insert_resource(SceneRequest("NEW".into()))
        .insert_resource(CurrentScene {
            name: "OLD".into(),
            world: Some(17),
        })
        .add_systems(Update, (load_requested, finish).chain());
        let mut old =
            PreparedWorld::from_cache("OLD".into(), app.world().resource::<AssetServer>());
        old.world = Some(17);
        let animations = old.animations.clone();
        app.insert_resource(old);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.world().contains_resource::<SceneLoadError>() {
            app.update();
            assert!(
                std::time::Instant::now() < deadline,
                "scene failure not reported"
            );
            std::thread::yield_now();
        }
        assert!(
            !app.world()
                .contains_resource::<cyrus_world::lifecycle::WorldPreparationPending>()
        );
        assert_eq!(app.world().resource::<CurrentScene>().name, "OLD");
        assert_eq!(app.world().resource::<CurrentScene>().world, Some(17));
        assert_eq!(
            app.world().resource::<PreparedWorld>().animations,
            animations
        );
    }
}
