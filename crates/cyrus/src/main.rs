#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(clippy::unwrap_used)]

//! Native install, persistence and control adapters with game/presentation assembly.
mod audit;
mod control;
mod scene;
mod session;
mod settings;
mod subtitles;
use crate::control::ControlAddr;
use crate::settings::Settings;
mod bindings;
mod cheats;
mod console;
mod debug;
mod preferences;
mod rendering;
use bevy::prelude::*;
use clap::Parser;
use cyrus_script::GamePlugin;

#[derive(Parser, Debug)]
#[command(version, about = "Redguard in Bevy, from your own GOG install.")]
struct Args {
    #[command(flatten)]
    source: cyrus_app::launch::InstallArgs,
    #[command(flatten)]
    launch: cyrus_app::launch::GameOptions,
    #[command(flatten)]
    log: cyrus_app::logging::LogArgs,
    /// Run without a window, retaining scene assembly, gameplay and cinematic playback.
    #[arg(long)]
    headless: bool,
    /// Use the real output device in a headless host for paced audio capture.
    #[arg(long, requires = "headless")]
    headless_audio: bool,
    /// Diagnostic replay input: advance the host clock by this many microseconds per app update.
    #[arg(long, requires = "headless", value_parser = clap::value_parser!(u64).range(1..))]
    replay_step_micros: Option<u64>,
    /// Hold ordinary work before a new world's first body; advance with recorded replay frames.
    #[arg(long, requires = "replay_step_micros")]
    replay_hold_entry: bool,
    /// Audit every installed WORLD.INI entry without a window; reports go under the Cyrus cache directory.
    #[arg(long)]
    audit_worlds: bool,
    /// Export the selected scene and exit.
    #[arg(long, requires = "scene")]
    export_scene: bool,
    /// Print accepted world names as JSON and exit.
    #[arg(long)]
    list_worlds: bool,
    /// Export every WORLD.INI world to the browser cache and exit.
    #[arg(long)]
    export_all_worlds: bool,
    /// Generate the optional local static-model refinement pack and exit, without starting the game.
    #[arg(long)]
    generate_reworked_models: bool,
    /// Export splash, title, book-menu, cinematics and HUD assets to the browser cache and exit.
    #[arg(long)]
    export_startup: bool,
    /// Restore the newest save in this slot of game-config/slots through the book. Implies
    /// --skip-startup.
    #[arg(
        long,
        value_name = "SLOT",
        conflicts_with_all = ["scene", "new_game", "movie", "headless"]
    )]
    load_slot: Option<u16>,
    /// Print the saved slots as JSON and exit.
    #[arg(long)]
    list_slots: bool,
    /// Control server bind address.
    #[arg(long, env = "CYRUS_CONTROL_ADDR")]
    control: Option<String>,
}

fn main() -> anyhow::Result<()> {
    // Bevy's task-pool threads take the default 2 MiB stack, which a debug build overflows while
    // loading ISLAND (an IO pool thread, minutes after load). Set before any thread exists.
    if std::env::var_os("RUST_MIN_STACK").is_none() {
        // SAFETY: nothing else is running yet; the process is still single-threaded.
        unsafe { std::env::set_var("RUST_MIN_STACK", "33554432") };
    }
    cyrus_app::logging::attach_parent_console();
    let args = Args::parse();
    if !args.headless {
        // Before anything scans the install: active mods may replace game files, patch settings and patch scripts.
        cyrus_assets::native::set_overlays(cyrus_mods::file_overlays());
        cyrus_assets::script_patch::set_script_patches(cyrus_mods::script_patches());
        cyrus_assets::ini_patch::set_ini_patches(cyrus_mods::ini_patches());
        cyrus_assets::text_patch::set_text_patches(cyrus_mods::text_patches());
    }
    let mut app = App::new();
    // First, so the export and audit modes log too, and a failure reaches the log file.
    let logging = args.log.plugin(&mut app, "cyrus");
    app.add_plugins(logging);
    cyrus_app::logging::log_panics();
    args.log.announce("cyrus");
    run(args, app).inspect_err(|error| error!("fatal: {error:#}"))
}

fn run(args: Args, mut app: App) -> anyhow::Result<()> {
    if args.generate_reworked_models {
        let install = args.source.locate()?;
        cyrus_assets::model_pack::native::generate(
            &install,
            &cyrus_assets::model_pack::native::directory(),
            &|stage| info!("{stage}"),
        )?;
        return Ok(());
    }
    if args.list_slots {
        println!(
            "{}",
            serde_json::to_string(&session::slots::SlotStore::default().list()?)?
        );
        return Ok(());
    }
    if let Some(slot) = args.load_slot {
        // Fail before a window opens when the slot is absent or unreadable.
        session::slots::SlotStore::default().metadata(slot, None)?;
        app.insert_resource(session::LaunchSlot(slot));
    }
    if args.audit_worlds {
        let install =
            anyhow::Context::context(args.source.locate(), "resolve install for --audit-worlds")?;
        return audit::run(&install);
    }
    if args.list_worlds {
        let install =
            anyhow::Context::context(args.source.locate(), "resolve install for --list-worlds")?;
        println!(
            "{}",
            serde_json::to_string(&cyrus_assets::scene::world_names(&install)?)?
        );
        return Ok(());
    }
    let install =
        if args.headless || args.export_scene || args.export_all_worlds || args.export_startup {
            Some(anyhow::Context::context(
                args.source.locate(),
                "resolve install for headless launch or asset export",
            )?)
        } else {
            None
        };
    let startup = args.launch.scene.is_none();
    let mut settings = Settings::load()?;
    if let Some(scene) = args.launch.scene {
        settings.scene = scene;
    }
    if let Some(install) = &install {
        install.cache_path(cyrus_config::cache_dir())?;
        if args.export_startup || args.export_all_worlds {
            cyrus_assets::music::export(install, cyrus_config::cache_dir())?;
        }
    }
    let mode = |value: &str| {
        if value == "modern" {
            cyrus_game::fidelity::Mode::Modern
        } else {
            cyrus_game::fidelity::Mode::Faithful
        }
    };
    // `--mode` sets every area; the per-area flags below override it.
    if let Some(value) = &args.launch.mode {
        for area in cyrus_game::fidelity::Area::ALL {
            settings.fidelity.set(area, mode(value));
        }
    }
    for (area, value) in [
        (cyrus_game::fidelity::Area::Fog, args.launch.fog),
        (cyrus_game::fidelity::Area::Sky, args.launch.sky),
        (cyrus_game::fidelity::Area::Music, args.launch.music),
    ] {
        if let Some(value) = value {
            settings.fidelity.set(area, mode(&value));
        }
    }
    if let Some(install) = &install {
        if args.export_scene {
            return cyrus_assets::scene::export_scene(
                install,
                &settings.scene,
                &cyrus_config::cache_dir().join(format!("{}.glb", settings.scene)),
            );
        }
        if args.export_startup {
            cyrus_assets::startup::export_movies(install, cyrus_config::cache_dir())?;
            cyrus_assets::startup::export_menu(install, cyrus_config::cache_dir())?;
            cyrus_assets::hud_export::export_hud(install, cyrus_config::cache_dir())?;
            let menu: cyrus_assets::menu::MenuAsset = serde_json::from_slice(&std::fs::read(
                cyrus_config::cache_dir().join("menu/book.menu"),
            )?)?;
            let name = menu.new_game.world.to_string();
            cyrus_assets::scene::export_scene(
                install,
                &name,
                &cyrus_config::cache_dir().join(format!("{name}.glb")),
            )?;
            return cyrus_assets::startup::export_startup(install, cyrus_config::cache_dir());
        }
        if args.export_all_worlds {
            return cyrus_assets::scene::export_all_worlds(install, cyrus_config::cache_dir());
        }
    }
    let control = ControlAddr(
        args.control
            .unwrap_or_else(|| settings.control_addr.clone()),
    );

    if !args.headless
        && let Some(view) = args.launch.view
    {
        app.insert_resource(cyrus_render::camera::InitialView(view));
    }
    if !args.headless {
        app.add_systems(Last, exit_when_primary_window_closes);
    }
    app.insert_resource(cyrus_game::preferences::Preferences::new(
        preferences::LocalPreferences,
    ));
    crate::scene::register_cache_source(&mut app)?;
    if !args.headless {
        cyrus_mods::register_source(&mut app);
    }
    let plugins = DefaultPlugins
        .set(cyrus_app::window(concat!(
            "The Elder Scrolls Adventures: Redguard (Cyrus v",
            env!("CARGO_PKG_VERSION"),
            ")"
        )))
        .set(bevy::audio::AudioPlugin {
            global_volume: bevy::audio::GlobalVolume::new(bevy::audio::Volume::Linear(
                cyrus_app::launch::volume_gain(args.launch.volume),
            )),
            ..default()
        })
        .add_before::<bevy::pbr::PbrPlugin>(rendering::SoftwareRenderingPlugin)
        .disable::<bevy::log::LogPlugin>();
    if args.headless {
        app.add_plugins(
            plugins
                .set(bevy::render::RenderPlugin {
                    render_creation: bevy::render::settings::WgpuSettings {
                        backends: None,
                        ..default()
                    }
                    .into(),
                    ..default()
                })
                .set(bevy::window::WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>(),
        )
        .add_plugins(bevy::app::ScheduleRunnerPlugin::run_loop(
            std::time::Duration::from_millis(10),
        ));
    } else {
        app.add_plugins(plugins);
    }
    if let Some(micros) = args.replay_step_micros {
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_micros(micros),
        ));
        app.init_resource::<cyrus_script::script::ReplayHold>();
        if args.replay_hold_entry {
            app.insert_resource(control::ReplayEntryHold);
        }
        app.insert_resource(control::ReplayStep(std::time::Duration::from_micros(
            micros,
        )));
    }
    app.add_plugins((
        cyrus_world::animation::AnimationPlugin,
        cyrus_world::lifecycle::WorldPlugin,
    ));
    app.add_plugins((
        cyrus_render::WorldRenderPlugin,
        cyrus_render::hud::HudPlugin,
        cyrus_render::fog::ModernLightingPlugin,
    ));
    if !args.headless {
        app.add_plugins((
            cyrus_debug::DebugMenuPlugin { flycam: false },
            cyrus_mods::ModsPlugin,
        ));
    }
    #[cfg(feature = "raytracing")]
    if !args.headless {
        app.add_plugins(cyrus_render::fog::RayTracingPlugin);
        if let Some(value) = &args.launch.ray_tracing {
            app.world_mut()
                .resource_mut::<cyrus_render::fog::RayTracing>()
                .enabled = value == "on";
        }
    }
    #[cfg(not(feature = "raytracing"))]
    if args.launch.ray_tracing.is_some() {
        warn!("--ray-tracing ignored: this build has no ray tracing (cargo feature `raytracing`)");
    }
    app.add_systems(
        Update,
        cyrus_audio::follow_listener::<cyrus_render::camera::ViewCamera>
            .before(cyrus_audio::ApplyPreferences),
    );
    if !args.headless {
        debug::register(&mut app);
    }
    app.add_plugins(cyrus_startup::StartupPlugin);
    let direct =
        !startup || args.launch.new_game || args.launch.movie.is_some() || args.load_slot.is_some();
    app.insert_resource(cyrus_startup::LaunchRequest::new(
        args.launch.new_game,
        args.launch.movie,
        args.launch.skip_movies,
    ));
    let presentation = if args.launch.skip_startup || direct {
        cyrus_startup::StartupPresentation::without_splash()
    } else {
        cyrus_startup::StartupPresentation::default()
    };
    app.insert_resource(presentation);
    if !startup {
        app.insert_resource(cyrus_startup::StartGame::default());
    }
    if let Some(install) = install {
        app.insert_resource(install);
    } else {
        args.source.select(&mut app);
    }
    app.insert_state(cyrus_game::AppState::SelectingInstall)
        .insert_resource(cyrus_audio::AudioReadiness { prepare: false })
        .add_systems(
            Update,
            prepare_install.run_if(in_state(cyrus_game::AppState::SelectingInstall)),
        )
        .add_systems(
            OnExit(cyrus_game::AppState::SelectingInstall),
            (bindings::load, cheats::load),
        );
    app.init_resource::<cyrus_script::script::ScriptHud>()
        .insert_resource(control)
        .insert_resource(settings.fidelity.clone())
        .insert_resource(cyrus_world::lifecycle::SceneRequest(settings.scene.clone()))
        .add_plugins((
            GamePlugin,
            cyrus_session::SessionBoundaryPlugin,
            cyrus_startup::LoadingPlugin,
            cyrus_app::loading::LoadingOverlayPlugin,
            scene::ScenePlugin,
            control::ControlPlugin,
            cyrus_audio::sound::SoundPlugin,
            cyrus_audio::music::MusicPlugin,
            cyrus_render::subtitles::SubtitlePlugin,
        ));
    if args.headless && !args.headless_audio {
        app.add_plugins(cyrus_audio::SilentAudioPlugin);
    }
    subtitles::register(&mut app);
    app.run();
    Ok(())
}

fn exit_when_primary_window_closes(
    mut close_requests: MessageReader<bevy::window::WindowCloseRequested>,
    mut exit: MessageWriter<AppExit>,
) {
    if close_requests.read().next().is_some() {
        exit.write(AppExit::Success);
    }
}

type PreparedStartup = anyhow::Result<()>;

/// Prepare the first visible assets without blocking the window's event loop.
fn prepare_install(
    mut commands: Commands,
    install: Option<Res<cyrus_assets::install::GameInstall>>,
    startup: Option<Res<cyrus_startup::StartupPresentation>>,
    mut pending: Local<Option<bevy::tasks::Task<PreparedStartup>>>,
    mut attempted: Local<bool>,
    mut progress: ResMut<cyrus_app::loading::LoadingProgress>,
    mut next: ResMut<NextState<cyrus_game::AppState>>,
) {
    if let Some(task) = pending.as_mut() {
        if let Some(result) = bevy::tasks::futures::check_ready(task) {
            *pending = None;
            match result {
                Ok(()) => {
                    progress.visible = false;
                    commands.insert_resource(cyrus_audio::AudioReadiness {
                        prepare: startup.is_none(),
                    });
                    next.set(cyrus_game::AppState::Loading);
                }
                Err(error) => {
                    progress.label = format!("Preparing game files: {error:#}");
                    progress.fraction = Some(0.);
                }
            }
        }
        return;
    }
    let Some(install) = install else {
        return;
    };
    if *attempted {
        return;
    }
    *attempted = true;
    progress.visible = true;
    progress.label = "Preparing game files...".into();
    progress.fraction = None;
    let install = install.clone();
    let startup = startup.is_some();
    *pending = Some(bevy::tasks::IoTaskPool::get().spawn(async move {
        let cache = cyrus_config::cache_dir();
        install.cache_path(cache)?;
        if startup {
            cyrus_assets::startup::export_startup(&install, cache)?;
        } else {
            cyrus_assets::hud_export::export_hud(&install, cache)?;
        }
        Ok(())
    }));
}

#[cfg(test)]
mod install_tests {
    use super::*;

    #[test]
    fn required_install_modes_fail_before_application_setup_with_context() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("missing-redguard-cli-install");
        assert!(!path.exists(), "test requires an absent install path");
        for (flags, context) in [
            (vec!["--audit-worlds"], "--audit-worlds"),
            (vec!["--list-worlds"], "--list-worlds"),
            (vec!["--headless"], "headless launch or asset export"),
            (
                vec!["--export-scene", "--scene", "START"],
                "headless launch or asset export",
            ),
            (vec!["--export-startup"], "headless launch or asset export"),
            (
                vec!["--export-all-worlds"],
                "headless launch or asset export",
            ),
            (vec!["--audit-worlds", "--list-worlds"], "--audit-worlds"),
        ] {
            let mut command = vec!["cyrus", "--install", path.to_str().unwrap()];
            command.extend(flags);
            let args = Args::try_parse_from(command).unwrap();
            let error = run(args, App::new()).unwrap_err();
            let message = format!("{error:#}");
            assert!(message.contains(context), "{message}");
            assert!(message.contains("missing-redguard"), "{message}");
        }
    }

    const TEST: &str =
        "install_tests::default_preparation_keeps_book_launch_without_starting_a_world";
    const CHILD: &str = "CYRUS_PREPARATION_TEST_CHILD";

    /// The configuration root is chosen once per process and `cargo test` pins it to the shared
    /// checkout `game-config/`, which a container run can leave unwritable. The preparation
    /// writes the startup cache there, so the test runs itself in a child process whose
    /// configuration root is a private temporary directory.
    #[test]
    fn default_preparation_keeps_book_launch_without_starting_a_world() {
        if std::env::var_os(CHILD).is_none() {
            let root =
                std::env::temp_dir().join(format!("cyrus-preparation-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(CHILD, "1")
                .env(cyrus_config::ENV_VAR, &root)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success(), "preparation test child failed: {status}");
            return;
        }
        let Ok(install) = cyrus_assets::install::GameInstall::locate(None) else {
            eprintln!("skipped: no install (default book launch)");
            return;
        };
        let args = Args::try_parse_from(["cyrus"]).unwrap();
        assert!(args.launch.scene.is_none());
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_state(cyrus_game::AppState::SelectingInstall)
            .insert_resource(install)
            .insert_resource(cyrus_startup::StartupPresentation::default())
            .insert_resource(cyrus_startup::LaunchRequest::new(
                args.launch.new_game,
                args.launch.movie,
                args.launch.skip_movies,
            ))
            .init_resource::<cyrus_app::loading::LoadingProgress>()
            .add_systems(Update, prepare_install);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            app.update();
            assert!(
                app.world()
                    .resource::<cyrus_startup::LaunchRequest>()
                    .action
                    .is_none()
            );
            assert!(!app.world().contains_resource::<cyrus_startup::StartGame>());
            if *app.world().resource::<State<cyrus_game::AppState>>().get()
                == cyrus_game::AppState::Loading
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "startup preparation stalled: {:?}",
                app.world()
                    .resource::<cyrus_app::loading::LoadingProgress>()
                    .label
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn audible_headless_capture_requires_an_explicit_headless_host() {
        assert!(Args::try_parse_from(["cyrus", "--headless-audio"]).is_err());
        assert!(Args::try_parse_from(["cyrus", "--headless", "--headless-audio"]).is_ok());
        assert!(Args::try_parse_from(["cyrus", "--headless"]).is_ok());
    }

    #[test]
    fn replay_clock_requires_headless_and_positive_duration() {
        assert!(Args::try_parse_from(["cyrus", "--replay-step-micros", "16667"]).is_err());
        assert!(
            Args::try_parse_from(["cyrus", "--headless", "--replay-step-micros", "0"]).is_err()
        );
        let args =
            Args::try_parse_from(["cyrus", "--headless", "--replay-step-micros", "16667"]).unwrap();
        assert_eq!(args.replay_step_micros, Some(16667));
    }

    #[test]
    fn exact_entry_hold_requires_replay_mode_and_is_opt_in() {
        assert!(Args::try_parse_from(["cyrus", "--headless", "--replay-hold-entry"]).is_err());
        let args = Args::try_parse_from([
            "cyrus",
            "--headless",
            "--replay-step-micros",
            "40000",
            "--replay-hold-entry",
        ])
        .unwrap();
        assert!(args.replay_hold_entry);
        let defaults =
            Args::try_parse_from(["cyrus", "--headless", "--replay-step-micros", "40000"]).unwrap();
        assert!(!defaults.replay_hold_entry);
    }

    #[test]
    fn preparation_waits_for_selection_and_keeps_failures_in_the_same_window() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_state(cyrus_game::AppState::SelectingInstall)
            .init_resource::<cyrus_app::loading::LoadingProgress>()
            .add_systems(Update, prepare_install);
        let window = app.world_mut().spawn(Window::default()).id();
        for _ in 0..3 {
            app.update();
        }
        assert!(
            !app.world()
                .resource::<cyrus_app::loading::LoadingProgress>()
                .visible
        );
        let root =
            std::env::temp_dir().join(format!("cyrus-missing-install-{}", std::process::id()));
        assert!(!root.exists());
        app.insert_resource(cyrus_assets::install::GameInstall { root });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            app.update();
            let progress = app
                .world()
                .resource::<cyrus_app::loading::LoadingProgress>();
            if progress.fraction == Some(0.) {
                assert!(
                    progress.label.contains("cyrus-missing-install"),
                    "{}",
                    progress.label
                );
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "preparation did not report its failure"
            );
            std::thread::yield_now();
        }
        assert_eq!(
            *app.world().resource::<State<cyrus_game::AppState>>().get(),
            cyrus_game::AppState::SelectingInstall
        );
        assert!(app.world().get::<Window>(window).is_some());
        assert_eq!(
            app.world_mut().query::<&Window>().iter(app.world()).count(),
            1
        );
    }
}
