//! Original inventory records retain identity while exporting current native values.
#![cfg(feature = "original-save-import")]
use anyhow::{Context, Result};
use cyrus_assets::hud::HudAsset;
use cyrus_script::script::{Inventory, InventorySnapshot};
use rgpre::import::savegame::{
    SaveInventory, encode_save_inventory, load_save_slot, parse_save_inventory,
};
use serde_json::{Value, json};

fn installed() -> Result<Option<(HudAsset, SaveInventory, Vec<u8>)>> {
    let Some(root) = std::env::var_os("REDGUARD_DIR") else {
        eprintln!("skipped: inventory export requires REDGUARD_DIR");
        return Ok(None);
    };
    let Some(path) = std::env::var_os("CYRUS_ORIGINAL_SAVE") else {
        eprintln!("skipped: inventory export requires CYRUS_ORIGINAL_SAVE");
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
        "SVIT public roundtrip world {} slot {}",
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

fn rejects(hud: &HudAsset, value: Value, expected: &str) {
    let snapshot: InventorySnapshot = serde_json::from_value(value).unwrap();
    let before = serde_json::to_value(&snapshot).unwrap();
    let error = format!("{:#}", snapshot.export_original(hud).unwrap_err());
    assert!(
        error.contains("SAVEGAME.SAV SVIT") && error.contains(expected),
        "{error}"
    );
    assert_eq!(serde_json::to_value(&snapshot).unwrap(), before);
}

#[test]
fn installed_changed_native_inventory_roundtrip() -> Result<()> {
    let Some((hud, saved, original)) = installed()? else {
        return Ok(());
    };
    let snapshot = import_original(&hud, &saved)?;
    assert_eq!(snapshot.export_original(&hud)?, original);
    let id = *hud.inventory.keys().next().context("empty ITEM.INI")?;
    let terminal = *hud.inventory.keys().last().unwrap();
    let key = id.to_string();
    let mut value = serde_json::to_value(snapshot)?;
    value["items"][&key]["count"] = 17.into();
    value["items"][&key]["total"] = 31.into();
    value["items"][&key]["player_max"] = 29.into();
    value["items"][&key]["used"] = u32::MAX.into();
    value["saved_counts"][&key] = json!({"value":23,"pushed":true});
    value["selected"] = id.into();
    value["items"][terminal.to_string()]["count"] = 77.into();
    let snapshot = native(&hud, value)?;
    // Snapshot serialization and validated native restoration must retain the encoding owner.
    let snapshot = native(
        &hud,
        serde_json::from_slice(&serde_json::to_vec(&snapshot)?)?,
    )?;
    let before = serde_json::to_value(&snapshot)?;
    let bytes = snapshot.export_original(&hud)?;
    assert_ne!(bytes, original);
    let decoded = parse_save_inventory(&bytes, saved.items.len())?;
    let item = &decoded.items[0];
    assert_eq!(
        (item.player_total, item.total, item.player_max),
        (17, 31, 29)
    );
    assert_eq!(item.hide, saved.items[0].hide);
    // The published 0.20.9 SaveItem field names predate its semantic convenience API.
    assert_eq!((item.item_used(), item.unknown_12), (u32::MAX, 23));
    assert_ne!(item.unknown_01, 0);
    assert_eq!(decoded.items[1..], saved.items[1..]);
    assert_eq!(decoded.selected_item, i32::from(id));
    assert_eq!(serde_json::to_value(&snapshot)?, before);
    assert_eq!(before["items"][terminal.to_string()]["count"], 77);
    let mut selected_source = saved.clone();
    selected_source.selected_item = i32::from(id);
    let mut cleared = serde_json::to_value(import_original(&hud, &selected_source)?)?;
    cleared["selected"] = Value::Null;
    let cleared = native(&hud, cleared)?;
    assert_eq!(
        parse_save_inventory(&cleared.export_original(&hud)?, saved.items.len())?.selected_item,
        -1
    );
    Ok(())
}

#[test]
fn installed_missing_and_unsupported_inventory_rejects_atomically() -> Result<()> {
    let Some((hud, saved, original)) = installed()? else {
        return Ok(());
    };
    let snapshot = import_original(&hud, &saved)?;
    let value = serde_json::to_value(&snapshot)?;
    let id = *hud.inventory.keys().next().context("empty ITEM.INI")?;
    let key = id.to_string();
    let mut missing = value.clone();
    missing.as_object_mut().unwrap().remove("original_encoding");
    // Legacy native saves remain loadable, but cannot synthesize original metadata.
    let legacy = native(&hud, missing.clone())?;
    assert!(legacy.export_original(&hud).is_err());
    rejects(&hud, missing, "metadata absent");
    for (path, replacement, message) in [
        (
            vec!["items", &key, "used"],
            Value::Null,
            "use counter absent",
        ),
        (
            vec!["items", &key, "count"],
            u32::MAX.into(),
            "player_total exceeds",
        ),
        (
            vec!["items", &key, "total"],
            u32::MAX.into(),
            "total exceeds",
        ),
        (
            vec!["items", &key, "player_max"],
            u32::MAX.into(),
            "player_max exceeds",
        ),
        (vec!["version"], 99.into(), "version 99"),
        (
            vec!["definitions", &key, "total"],
            123456.into(),
            "installed definition differs",
        ),
        (
            vec!["definitions", &key, "description"],
            "Different installed identity".into(),
            "presentation identity differs",
        ),
    ] {
        let mut invalid = value.clone();
        let mut target = &mut invalid;
        for key in path {
            target = &mut target[key];
        }
        assert_ne!(
            *target, replacement,
            "negative control must change the input"
        );
        *target = replacement;
        rejects(&hud, invalid, message);
    }
    let mut missing = value.clone();
    missing["saved_counts"]
        .as_object_mut()
        .unwrap()
        .remove(&key);
    rejects(&hud, missing, "push history absent");
    let mut missing = value.clone();
    missing["items"].as_object_mut().unwrap().remove(&key);
    rejects(&hud, missing, "item census differs");
    let mut mismatch = value.clone();
    mismatch["original_encoding"]["flags"]
        .as_object_mut()
        .unwrap()
        .remove(&key);
    rejects(&hud, mismatch, "owner/order census differs");
    let mut mismatch = value.clone();
    let terminal = hud.inventory.keys().last().unwrap().to_string();
    mismatch["original_encoding"]["flags"][terminal] = json!({"hide":0,"pushed":0});
    rejects(&hud, mismatch, "owner/order census differs");
    let mut invalid = value.clone();
    invalid["selected"] = Value::Null;
    invalid["original_encoding"]["selected"] = i32::MAX.into();
    rejects(&hud, invalid, "unsupported retained identity");
    let mut invalid = value;
    invalid["selected"] = u16::MAX.into();
    rejects(&hud, invalid, "selected item");
    let mut incomplete = saved.clone();
    incomplete.items.pop();
    assert!(import_original(&hud, &incomplete).is_err());
    let mut wrong_prior = serde_json::to_value(&snapshot)?;
    wrong_prior["definitions"][&key]["description"] = "Other allocation".into();
    let wrong_prior: InventorySnapshot = serde_json::from_value(wrong_prior)?;
    let before = serde_json::to_value(&wrong_prior)?;
    assert!(InventorySnapshot::from_original_load(&hud, &saved, &wrong_prior).is_err());
    assert_eq!(serde_json::to_value(&wrong_prior)?, before);
    assert_eq!(snapshot.export_original(&hud)?, original);
    Ok(())
}

#[test]
fn installed_noncanonical_flag_representation_is_retained_or_rejected() -> Result<()> {
    let Some((hud, mut saved, _)) = installed()? else {
        return Ok(());
    };
    let id = hud
        .inventory
        .keys()
        .next()
        .context("empty ITEM.INI")?
        .to_string();
    saved.items[0].hide = 129;
    saved.items[0].unknown_01 = 254;
    saved.items[0].unknown_12 = u32::MAX;
    saved.selected_item = -1;
    let snapshot = import_original(&hud, &saved)?;
    assert_eq!(
        snapshot.export_original(&hud)?,
        encode_save_inventory(&saved)?
    );
    let value = serde_json::to_value(&snapshot)?;
    let mut invalid = value.clone();
    invalid["items"][&id]["hidden"] = false.into();
    rejects(&hud, invalid, "noncanonical hide");
    let mut invalid = value;
    invalid["saved_counts"][&id]["pushed"] = false.into();
    rejects(&hud, invalid, "noncanonical pushed");
    saved.items[0].hide = 0;
    saved.items[0].unknown_01 = 0;
    let mut value = serde_json::to_value(import_original(&hud, &saved)?)?;
    value["items"][&id]["hidden"] = true.into();
    value["saved_counts"][&id]["pushed"] = true.into();
    let snapshot = native(&hud, value)?;
    let decoded = parse_save_inventory(&snapshot.export_original(&hud)?, saved.items.len())?;
    assert_eq!((decoded.items[0].hide, decoded.items[0].unknown_01), (1, 1));
    assert_eq!(decoded.items[0].unknown_12, u32::MAX);
    Ok(())
}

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
fn installed_push_pop_exports_current_flag_lifetime() -> Result<()> {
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
    for (function, arguments, expected_count, expected_flag) in [
        (Native::PushItem, vec![id, 19], 19, 254),
        (Native::PopItem, vec![id], 23, 0),
        (Native::PushItem, vec![id, 17], 17, 1),
        (Native::RemoveItem, vec![id], 0, 1),
        (Native::PopItem, vec![id], 23, 0),
    ] {
        run_item_native(&current, function, &arguments)?;
        let snapshot = current.snapshot_inventory()?;
        let decoded = parse_save_inventory(&snapshot.export_original(&hud)?, saved.items.len())?;
        assert_eq!(
            (decoded.items[0].player_total, decoded.items[0].unknown_01),
            (expected_count, expected_flag),
            "{function}"
        );
        assert_eq!(decoded.items[0].unknown_12, 23);
    }
    let before = serde_json::to_value(current.snapshot_inventory()?)?;
    assert!(run_item_native(&current, Native::PushItem, &[i32::from(u16::MAX), 7]).is_err());
    assert_eq!(serde_json::to_value(current.snapshot_inventory()?)?, before);
    Ok(())
}
