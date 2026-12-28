#![cfg(all(feature = "native", not(target_arch = "wasm32")))]

use anyhow::Result;
use cyrus_assets::{
    animation::Animations, environment::Environment, install::GameInstall, player::SceneData,
    script::Scripts,
};
use std::{cell::Cell, path::PathBuf, time::Instant};

struct ExportDirectory(PathBuf);

fn assert_same_json<T: serde::Serialize>(prepared: &T, decoded: &T, label: &str) -> Result<()> {
    if serde_json::to_vec(prepared)? == serde_json::to_vec(decoded)? {
        return Ok(());
    }
    let prepared = serde_json::to_value(prepared)?;
    let decoded = serde_json::to_value(decoded)?;
    fn difference(
        left: &serde_json::Value,
        right: &serde_json::Value,
        path: &str,
    ) -> Option<String> {
        match (left, right) {
            (serde_json::Value::Object(left), serde_json::Value::Object(right)) => {
                for (key, value) in left {
                    let next = format!("{path}/{key}");
                    let Some(other) = right.get(key) else {
                        return Some(format!("{next}: absent"));
                    };
                    if let Some(found) = difference(value, other, &next) {
                        return Some(found);
                    }
                }
                (left.len() != right.len()).then(|| format!("{path}: object lengths differ"))
            }
            (serde_json::Value::Array(left), serde_json::Value::Array(right)) => {
                if left.len() != right.len() {
                    return Some(format!("{path}: array lengths differ"));
                }
                left.iter()
                    .zip(right)
                    .enumerate()
                    .find_map(|(index, (left, right))| {
                        difference(left, right, &format!("{path}/{index}"))
                    })
            }
            _ => (left != right).then(|| format!("{path}: {left} != {right}")),
        }
    }
    if let Some(difference) = difference(&prepared, &decoded, "") {
        anyhow::bail!("{label}: prepared/decoded mismatch {difference}");
    }
    anyhow::bail!("{label}: serialized bytes differ despite equivalent JSON values")
}

impl Drop for ExportDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn installed_scene_sources_match_disk_decode_and_replace_stale_sidecars() -> Result<()> {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let Ok(install) = GameInstall::open(&root) else {
        eprintln!("skipped: no install (prepared scene sources)");
        return Ok(());
    };
    let directory = ExportDirectory(
        std::env::temp_dir().join(format!("cyrus-scene-sources-{}", std::process::id())),
    );
    std::fs::create_dir_all(&directory.0)?;
    for name in ["DRINT", "START"] {
        let out = directory.0.join(format!("{name}.glb"));
        let mut expected = None;
        for request in 0..2 {
            for extension in ["scripts", "animations", "player", "environment"] {
                std::fs::write(out.with_extension(extension), b"stale invalid sidecar")?;
            }
            let started = Instant::now();
            let ready = Cell::new(None);
            let prepared = cyrus_assets::scene::export_scene_sources_reporting(
                &install,
                name,
                &out,
                &|done, total, _| {
                    if done == total {
                        ready.set(Some(Instant::now()));
                    }
                },
            )?;
            let export_elapsed = started.elapsed();
            let handoff_elapsed = ready
                .get()
                .expect("complete export reports readiness")
                .elapsed();
            let started = Instant::now();
            let script_bytes = std::fs::read(out.with_extension("scripts"))?;
            let animation_bytes = std::fs::read(out.with_extension("animations"))?;
            let player_bytes = std::fs::read(out.with_extension("player"))?;
            let environment_bytes = std::fs::read(out.with_extension("environment"))?;
            let scripts: Scripts = serde_json::from_slice(&script_bytes)?;
            let animations: Animations = serde_json::from_slice(&animation_bytes)?;
            let player: SceneData = serde_json::from_slice(&player_bytes)?;
            let environment: Environment = serde_json::from_slice(&environment_bytes)?;
            let decode_elapsed = started.elapsed();
            assert_same_json(&prepared.scripts, &scripts, "scripts")?;
            assert_same_json(&prepared.animations, &animations, "animations")?;
            assert_same_json(&prepared.player, &player, "player")?;
            assert_same_json(&prepared.environment, &environment, "environment")?;
            let mut identity = blake3::Hasher::new();
            identity.update(&script_bytes);
            identity.update(&animation_bytes);
            identity.update(&player_bytes);
            identity.update(&environment_bytes);
            let actual = identity.finalize();
            if let Some(expected) = expected {
                assert_eq!(actual, expected, "{name}: fresh request changed sources");
            }
            expected = Some(actual);
            for extension in ["glb", "player", "environment"] {
                assert!(out.with_extension(extension).is_file());
            }
            eprintln!(
                "scene sources world={name} request={request} export={export_elapsed:?} legacy_read_decode={decode_elapsed:?} retained_handoff={handoff_elapsed:?}"
            );
        }
        std::fs::remove_dir_all(&directory.0)?;
        std::fs::create_dir_all(&directory.0)?;
    }
    let blocked = directory.0.join("blocked");
    std::fs::write(&blocked, b"not a directory")?;
    assert!(
        cyrus_assets::scene::export_scene_sources_reporting(
            &install,
            "START",
            &blocked.join("START.glb"),
            &|_, _, _| {},
        )
        .is_err()
    );
    assert!(
        cyrus_assets::scene::export_scene_sources_reporting(
            &install,
            "MISSING_WORLD",
            &directory.0.join("missing.glb"),
            &|_, _, _| {},
        )
        .is_err()
    );
    Ok(())
}
