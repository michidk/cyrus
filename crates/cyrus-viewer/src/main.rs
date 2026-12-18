#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(clippy::unwrap_used)]

//! Independent native and browser entry points for the shared asset viewer.
#[cfg(target_arch = "wasm32")]
mod browser;
mod loading;
mod mesh_inspection;
mod preview;
mod terrain_inspection;
mod ui;
mod visibility_inspection;
mod world_inspection;

use bevy::prelude::*;

#[cfg(not(target_arch = "wasm32"))]
#[derive(clap::Parser)]
#[command(
    version,
    about = "Explore your original Redguard assets. The install is read only."
)]
struct Args {
    #[command(flatten)]
    source: cyrus_app::launch::InstallArgs,
    #[command(flatten)]
    selection: cyrus_app::launch::ViewerOptions,
    #[command(flatten)]
    log: cyrus_app::logging::LogArgs,
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    use clap::Parser;
    cyrus_app::logging::attach_parent_console();
    let args = Args::parse();
    let mut app = App::new();
    let logging = args.log.plugin(&mut app, "cyrus-viewer");
    let mut app = application(app, logging)?;
    cyrus_app::logging::log_panics();
    args.log.announce("cyrus-viewer");
    args.source.select(&mut app);
    app.insert_resource(args.selection)
        .add_systems(Update, loading::initial_selection.after(loading::poll));
    app.run();
    Ok(())
}
#[cfg(target_arch = "wasm32")]
fn main() {
    cyrus_app::launch::from_query::<cyrus_app::launch::ViewerOptions>()
        .expect("validated viewer URL options");
    let log = bevy::log::LogPlugin {
        filter: cyrus_app::log_filter(),
        ..default()
    };
    application(App::new(), log).expect("viewer setup").run();
}

fn application(mut app: App, log: bevy::log::LogPlugin) -> anyhow::Result<App> {
    #[cfg(not(target_arch = "wasm32"))]
    cyrus_app::register_cache(&mut app)?;
    #[cfg(target_arch = "wasm32")]
    browser::install(&mut app)?;
    app.add_plugins(
        DefaultPlugins
            .set(cyrus_app::window("cyrus · asset viewer"))
            .set(AssetPlugin {
                meta_check: bevy::asset::AssetMetaCheck::Never,
                ..default()
            })
            .set(log),
    )
    .insert_resource(ClearColor(Color::srgb(0.055, 0.073, 0.095)))
    .add_plugins((
        cyrus_app::EguiPlugin,
        cyrus_app::loading::LoadingOverlayPlugin,
    ))
    .insert_resource(cyrus_app::bevy_egui::EguiGlobalSettings {
        auto_create_primary_context: false,
        ..default()
    })
    .init_resource::<ui::Viewer>()
    .init_asset::<loading::Blob>()
    .init_asset_loader::<loading::BlobLoader>()
    .add_systems(Startup, preview::setup)
    .add_systems(
        Update,
        loading::start
            .run_if(install_ready.and_then(bevy::ecs::schedule::common_conditions::run_once)),
    )
    .add_systems(
        Update,
        (
            loading::poll,
            preview::animate,
            preview::sync,
            preview::frame_camera,
            preview::spatial,
            preview::movie,
            preview::edges,
            mesh_inspection::draw,
            terrain_inspection::draw,
            visibility_inspection::draw,
        )
            .chain()
            .run_if(install_ready),
    )
    .add_systems(
        cyrus_app::bevy_egui::EguiPrimaryContextPass,
        (
            ui::draw,
            mesh_inspection::uv_window,
            terrain_inspection::window,
            world_inspection::draw,
        )
            .chain()
            .run_if(install_ready),
    );
    Ok(app)
}

fn install_ready(
    #[cfg(not(target_arch = "wasm32"))] install: Option<Res<cyrus_assets::install::GameInstall>>,
) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        install.is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        true
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod launch_tests {
    use super::Args;
    use clap::{CommandFactory, Parser};

    #[test]
    fn viewer_launches_without_arguments() {
        Args::command().debug_assert();
        let args = Args::try_parse_from(["cyrus-viewer"]).unwrap();
        assert!(args.selection.asset.is_none());
        assert!(args.selection.file.is_none());
        assert!(args.selection.palette.is_none());
    }

    #[test]
    fn asset_file_and_log_file_are_independent() {
        let args = Args::try_parse_from([
            "cyrus-viewer",
            "--asset=model",
            "--file=fxart/A.ROB",
            "--log-file=off",
        ])
        .unwrap();
        assert_eq!(args.selection.file.as_deref(), Some("fxart/A.ROB"));
        assert_eq!(args.log.file, "off");
        assert!(Args::try_parse_from(["cyrus-viewer", "--file=fxart/A.ROB"]).is_err());
    }
}
