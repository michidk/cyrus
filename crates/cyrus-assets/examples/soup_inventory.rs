//! Read-only installed census; keep investigation output outside tracked source files.
#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
fn main() -> anyhow::Result<()> {
    use anyhow::Context;
    use cyrus_assets::{install::GameInstall, scene::find_file, script::inventory, script_export};
    use rgpre::import::{rgm, world_ini};
    let install = GameInstall::locate(None)?;
    let path = world_ini::find_world_ini(&install.root).context("WORLD.INI absent")?;
    let worlds = world_ini::WorldIni::parse(&std::fs::read_to_string(path)?);
    anyhow::ensure!(!worlds.entries.is_empty(), "WORLD.INI contains no worlds");
    let mut reports = Vec::new();
    let mut failures = 0;
    // Maps no WORLD.INI entry names (HIDEOUT) are inventoried too, under the index of their stem
    // when WORLD.INI has none; the census must cover every installed map file.
    let named: std::collections::BTreeSet<String> = worlds
        .entries
        .iter()
        .filter_map(|world| world.map.rsplit(['\\', '/']).next())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut entries = worlds.entries;
    if let Ok(listing) = std::fs::read_dir(install.maps()) {
        for file in listing.flatten() {
            let name = file.file_name().to_string_lossy().to_string();
            if name.to_ascii_lowercase().ends_with(".rgm")
                && !named.contains(&name.to_ascii_lowercase())
            {
                let mut extra = entries[0].clone();
                extra.map = name;
                extra.index = 0;
                entries.push(extra);
            }
        }
    }
    for world in entries {
        let result = (|| -> anyhow::Result<_> {
            let filename = world
                .map
                .rsplit(['\\', '/'])
                .next()
                .context("empty map path")?;
            let path = find_file(&install.maps(), filename).context("map absent")?;
            let map = rgm::parse_rgm_file(&std::fs::read(&path)?)?;
            let scripts = script_export::prepare(&map, &install.root, world.index)?;
            Ok(inventory::inspect(&scripts))
        })();
        let report = match result {
            Ok(report) => serde_json::json!({"inventory": report}),
            Err(error) => {
                failures += 1;
                serde_json::json!({"error": format!("{error:#}")})
            }
        };
        reports.push(serde_json::json!({
            "world": world.index, "map": world.map, "palette": world.palette,
            "report": report
        }));
    }
    serde_json::to_writer_pretty(
        std::io::stdout().lock(),
        &serde_json::json!({
            "evidence": "static authored occurrences only; execution, host support and original parity not assessed",
            "worlds": reports
        }),
    )?;
    anyhow::ensure!(
        failures == 0,
        "{failures} worlds could not be inventoried; see report"
    );
    Ok(())
}

#[cfg(not(all(feature = "native", not(target_arch = "wasm32"))))]
fn main() {
    eprintln!("soup_inventory requires the native feature and a native target");
    std::process::exit(1);
}
