//! Generate the optional local model pack without starting the game or a graphics device.
fn main() -> anyhow::Result<()> {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let install = cyrus_assets::install::GameInstall::locate(path.as_deref())?;
    let models = std::env::args()
        .skip(2)
        .collect::<std::collections::BTreeSet<_>>();
    let folder = cyrus_assets::model_pack::native::directory();
    let progress = |message: &str| eprintln!("{message}");
    if models.is_empty() {
        cyrus_assets::model_pack::native::generate(&install, &folder, &progress)?;
    } else {
        eprintln!("Diagnostic subset only: {models:?}");
        cyrus_assets::model_pack::native::generate_models(&install, &folder, &progress, &models)?;
    }
    Ok(())
}
