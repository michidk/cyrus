//! Original SVIT conversion produces resumable native inventory state.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result};
use cyrus_assets::hud::HudAsset;
use cyrus_script::script::{Inventory, InventorySnapshot};
use rgpre::import::savegame::{SaveInventory, load_save_slot, parse_save_inventory};
use serde_json::{Value, json};

fn installed() -> Result<Option<(HudAsset, SaveInventory, Vec<u8>)>> {
    let Some(root) = std::env::var_os("REDGUARD_DIR") else {
        eprintln!("skipped: inventory import requires REDGUARD_DIR");
        return Ok(None);
    };
    let Some(path) = std::env::var_os("CYRUS_ORIGINAL_SAVE") else {
        eprintln!("skipped: inventory import requires CYRUS_ORIGINAL_SAVE");
        return Ok(None);
    };
    let install = cyrus_assets::install::GameInstall::locate(Some(std::path::Path::new(&root)))?;
    let files = cyrus_assets::native::Files::open(&install)?;
    let prepared = cyrus_assets::game::prepare(&files, "hud/overlay.hud")?;
    let hud: HudAsset = serde_json::from_slice(&prepared["hud/overlay.hud"])?;
    let slot = load_save_slot(&path)?;
    let original = slot
        .game
        .sections
        .iter()
        .find(|s| s.name == *b"SVIT")
        .context("installed SAVEGAME.SAV SVIT absent")?
        .data
        .clone();
    let saved = parse_save_inventory(
        &original,
        hud.inventory
            .len()
            .checked_sub(1)
            .context("empty ITEM.INI")?,
    )?;
    eprintln!(
        "SVIT native conversion world {} slot {}",
        slot.game.metadata.world_id,
        std::path::Path::new(&path).display()
    );
    Ok(Some((hud, saved, original)))
}

fn native(hud: &HudAsset, value: Value) -> Result<InventorySnapshot> {
    let snapshot: InventorySnapshot = serde_json::from_value(value)?;
    Ok(Inventory::from_snapshot(hud, snapshot)?.snapshot())
}

fn import_original(hud: &HudAsset, saved: &SaveInventory) -> Result<InventorySnapshot> {
    let current = cyrus_script::script::ScriptHud::default();
    current.configure(hud, &cyrus_game::preferences::Preferences::default());
    let mut prior = serde_json::to_value(current.snapshot_inventory()?)?;
    let terminal = hud
        .inventory
        .keys()
        .last()
        .context("empty ITEM.INI")?
        .to_string();
    prior["items"][&terminal]["count"] = 73.into();
    prior["items"][&terminal]["used"] = 42.into();
    prior["saved_counts"][&terminal] = json!({"value":83,"pushed":true});
    let prior = native(hud, prior)?;
    let before = serde_json::to_value(&prior)?;
    let imported = InventorySnapshot::from_original_load(hud, saved, &prior)?;
    let actual = serde_json::to_value(&imported)?;
    assert_eq!(actual["items"][&terminal], before["items"][&terminal]);
    assert_eq!(
        actual["saved_counts"][&terminal],
        before["saved_counts"][&terminal]
    );
    assert_eq!(serde_json::to_value(&prior)?, before);
    Ok(imported)
}

#[test]
fn installed_conversion_resumes_through_native_snapshot_serialization() -> Result<()> {
    let Some((hud, saved, _)) = installed()? else {
        return Ok(());
    };
    let snapshot = import_original(&hud, &saved)?;
    let encoded = serde_json::to_value(&snapshot)?;
    assert!(encoded.get("original_encoding").is_none());
    let resumed = native(&hud, encoded.clone())?;
    assert_eq!(serde_json::to_value(resumed)?, encoded);
    for (&id, item) in hud.inventory.keys().zip(&saved.items) {
        let key = id.to_string();
        assert_eq!(encoded["items"][&key]["count"], json!(item.player_total));
        assert_eq!(encoded["items"][&key]["hidden"], json!(item.hide != 0));
        assert_eq!(
            encoded["saved_counts"][&key]["pushed"],
            json!(item.unknown_01 != 0)
        );
        assert_eq!(
            encoded["saved_counts"][&key]["value"],
            json!(item.unknown_12)
        );
    }
    let mut legacy = encoded.clone();
    legacy["original_encoding"] = json!({"flags":{},"selected":saved.selected_item});
    assert_eq!(serde_json::to_value(native(&hud, legacy)?)?, encoded);
    Ok(())
}

#[test]
fn malformed_original_inventory_leaves_native_state_unchanged() -> Result<()> {
    let Some((hud, saved, _)) = installed()? else {
        return Ok(());
    };
    let prior = import_original(&hud, &saved)?;
    let before = serde_json::to_value(&prior)?;
    let mut missing = saved.clone();
    missing.items.pop();
    assert!(InventorySnapshot::from_original_load(&hud, &missing, &prior).is_err());
    let mut negative = saved.clone();
    negative.items[0].player_total = -1;
    assert!(InventorySnapshot::from_original_load(&hud, &negative, &prior).is_err());
    assert_eq!(serde_json::to_value(&prior)?, before);
    Ok(())
}

#[path = "it/support/mod.rs"]
mod support;

fn run_item_native(
    hud: &cyrus_script::script::ScriptHud,
    function: cyrus_soup::Native,
    arguments: &[i32],
) -> Result<i32> {
    use cyrus_soup::program::{
        Call, CallKind, Formula, Function, Object, Operation, Place, Step, Value,
    };
    let mut scripts = support::cache();
    let function_id = scripts.definition.functions.len().try_into()?;
    scripts.definition.functions.push(Function {
        name: function,
        param_count: arguments.len().try_into()?,
        kind: CallKind::Function,
    });
    scripts.actors.get_mut("LOGIC").unwrap().program.steps = std::collections::BTreeMap::from([
        (
            0,
            Step {
                next: 1,
                operation: Operation::Assign {
                    destination: Place::Local { index: 0 },
                    formula: Formula {
                        first: Value::Call {
                            call: Box::new(Call {
                                function_id,
                                function,
                                kind: CallKind::Function,
                                target: Object::Me,
                                arguments: arguments
                                    .iter()
                                    .map(|&value| Value::Integer { value })
                                    .collect(),
                            }),
                        },
                        rest: vec![],
                    },
                },
            },
        ),
        (
            1,
            Step {
                next: 2,
                operation: Operation::End { target: 0 },
            },
        ),
    ]);
    scripts.content_id = scripts.content_identity()?;
    let mut world = cyrus_script::script::ScriptWorld::prepare(&scripts, 1)?;
    world.advance(
        world.id(0).unwrap(),
        cyrus_script::script::ScriptStage::Body(cyrus_soup::Thread::Main),
        cyrus_script::script::ScriptInputs {
            hud: Some(hud),
            ..Default::default()
        },
        None,
        None,
        100,
    )?;
    world.actors()[0].runtime().unwrap().variables()[0].integer()
}

#[test]
fn installed_conversion_retains_push_pop_continuation() -> Result<()> {
    use cyrus_game::preferences::{PreferenceKey, PreferenceStore, Preferences};
    use cyrus_soup::Native;
    struct NoWrites;
    impl PreferenceStore for NoWrites {
        fn load(&self, _: PreferenceKey) -> Result<Option<String>> {
            Ok(None)
        }
        fn save(&self, _: PreferenceKey, _: &str) -> Result<()> {
            anyhow::bail!("inventory mapping must not write preferences")
        }
    }
    let Some((hud, mut saved, _)) = installed()? else {
        return Ok(());
    };
    let id = i32::from(*hud.inventory.keys().next().context("empty ITEM.INI")?);
    saved.items[0].unknown_01 = 254;
    saved.items[0].unknown_12 = 23;
    saved.items[0].player_total = 17;
    let preferences = Preferences::new(NoWrites);
    let configured = cyrus_script::script::ScriptHud::default();
    configured.configure(&hud, &preferences);
    let mut full = serde_json::to_value(configured.snapshot()?)?;
    full["inventory"] = serde_json::to_value(import_original(&hud, &saved)?)?;
    let current = cyrus_script::script::ScriptHud::from_snapshot(
        &hud,
        &preferences,
        serde_json::from_value(full)?,
    )?;
    for (function, arguments, expected_count, expected_pushed) in [
        (Native::PushItem, vec![id, 19], 19, true),
        (Native::PopItem, vec![id], 23, false),
        (Native::PushItem, vec![id, 17], 17, true),
        (Native::RemoveItem, vec![id], 0, true),
        (Native::PopItem, vec![id], 23, false),
    ] {
        run_item_native(&current, function, &arguments)?;
        let snapshot = current.snapshot_inventory()?;
        let state = serde_json::to_value(snapshot)?;
        let key = id.to_string();
        assert_eq!(
            state["items"][&key]["count"],
            json!(expected_count),
            "{function}"
        );
        assert_eq!(
            state["saved_counts"][&key]["pushed"],
            json!(expected_pushed),
            "{function}"
        );
        assert_eq!(state["saved_counts"][&key]["value"], json!(23));
    }
    let before = serde_json::to_value(current.snapshot_inventory()?)?;
    assert!(run_item_native(&current, Native::PushItem, &[i32::from(u16::MAX), 7]).is_err());
    assert_eq!(serde_json::to_value(current.snapshot_inventory()?)?, before);
    Ok(())
}
