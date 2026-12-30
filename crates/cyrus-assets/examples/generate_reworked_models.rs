//! Generate the optional local model pack without starting the game or a graphics device.
fn main() -> anyhow::Result<()> {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let install = cyrus_assets::install::GameInstall::locate(path.as_deref())?;
    cyrus_assets::model_pack::native::generate(
        &install,
        &cyrus_assets::model_pack::native::directory(),
        &|message| eprintln!("{message}"),
    )?;
    Ok(())
}
