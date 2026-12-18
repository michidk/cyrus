//! Inventory contracts.
use super::*;

#[test]
fn inventory_snapshot_restores_direct_state_without_acquisition_or_selection_repair() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{Inventory, ScriptHud};
    let mut asset = inventory_fixture(&[(1, 0), (2, 1), (65535, 0)]);
    asset.start_items = vec![1];
    asset.inventory.get_mut(&1).unwrap().add_items = vec![2];
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    let mut saved = serde_json::to_value(hud.snapshot_inventory().unwrap()).unwrap();
    saved["items"]["1"] = serde_json::json!({"count": 77, "total": 2, "player_max": 3, "hidden": true, "used": 0x8000_0001_u32});
    saved["items"]["2"]["count"] = 0.into();
    saved["items"]["65535"]["count"] = 9.into();
    saved["selected"] = 2.into();
    let replacement =
        Inventory::from_snapshot(&asset, serde_json::from_value(saved.clone()).unwrap()).unwrap();
    assert_eq!(serde_json::to_value(replacement.snapshot()).unwrap(), saved);
    assert_eq!(hud.inventory(None).unwrap().counts[&1], 1);
    assert_eq!(hud.inventory(None).unwrap().counts[&2], 2);
}

#[test]
fn inventory_snapshot_rejects_content_census_and_selection_mismatches() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{Inventory, ScriptHud};
    let asset = inventory_fixture(&[(1, 1), (2, 0)]);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    let saved = serde_json::to_value(hud.snapshot_inventory().unwrap()).unwrap();
    for field in [
        "version",
        "selected",
        "definition",
        "missing",
        "extra",
        "item_type",
        "use_script",
        "script_instances",
        "drop_use_items",
    ] {
        let mut invalid = saved.clone();
        match field {
            "version" => invalid["version"] = 99.into(),
            "selected" => invalid["selected"] = 3.into(),
            "definition" => invalid["definitions"]["1"]["flags"] = 1.into(),
            "missing" => {
                invalid["items"].as_object_mut().unwrap().remove("2");
            }
            "extra" => {
                invalid["items"]["3"] = invalid["items"]["2"].clone();
            }
            "item_type" => invalid["definitions"]["1"]["item_type"] = 3.into(),
            "use_script" => invalid["definitions"]["1"]["use_script"] = "IHEALTH".into(),
            "script_instances" => invalid["definitions"]["1"]["script_instances"] = 2.into(),
            "drop_use_items" => {
                invalid["definitions"]["1"]["drop_use_items"] = serde_json::json!([2])
            }
            _ => unreachable!(),
        }
        assert!(
            Inventory::from_snapshot(&asset, serde_json::from_value(invalid).unwrap()).is_err(),
            "{field}"
        );
        assert_eq!(
            serde_json::to_value(hud.snapshot_inventory().unwrap()).unwrap(),
            saved
        );
    }
}

#[test]
fn inventory_scripts_share_counts_caps_selection_and_requirements() {
    use cyrus_assets::hud::InventoryItem;
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = hud_asset();
    asset.inventory = [
        (
            0,
            InventoryItem {
                count: 0,
                total: 1,
                player_max: 1,
                hidden: false,
                ..Default::default()
            },
        ),
        (
            2,
            InventoryItem {
                count: 3,
                total: 8,
                player_max: 6,
                hidden: false,
                ..Default::default()
            },
        ),
        (
            3,
            InventoryItem {
                count: 1,
                total: 1,
                player_max: 1,
                hidden: true,
                required_items: vec![3],
                ..Default::default()
            },
        ),
        (
            4,
            InventoryItem {
                count: 0,
                total: 2,
                player_max: 2,
                hidden: false,
                required_items: vec![3],
                ..Default::default()
            },
        ),
    ]
    .into();
    asset.selected = Some(2);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud_call(Some(&hud), Native::AddItem, &[0, 9]).unwrap();
    hud_call(Some(&hud), Native::AddItem, &[2, 9]).unwrap();
    hud_call(Some(&hud), Native::AddItem, &[2, -5]).unwrap();
    hud_call(Some(&hud), Native::SelectItem, &[0]).unwrap();
    assert_eq!(hud_call(Some(&hud), Native::HaveItem, &[0]).unwrap(), 1);
    assert_eq!(hud_call(Some(&hud), Native::HaveItem, &[2]).unwrap(), 6);
    let view = hud.inventory(None).unwrap();
    assert_eq!(view.selected, Some(0));
    assert_eq!(view.counts, [(0, 1), (2, 6), (3, 1), (4, 0)].into());
    assert_eq!(hud.inspect()["compass_on"], false);
    assert_eq!(hud.inventory(Some(true)).unwrap().selected, Some(2));
    assert_eq!(hud.inventory(Some(true)).unwrap().selected, Some(0));
    assert_eq!(hud.inventory(Some(false)).unwrap().selected, Some(2));
    let error = hud_call(Some(&hud), Native::AddItem, &[4, 1]).unwrap_err();
    assert!(format!("{error:#}").contains("required_item_list cycle"));
    assert_eq!(hud.inventory(None).unwrap().counts[&4], 0);
    hud_call(Some(&hud), Native::SelectItem, &[4]).unwrap();
    assert_eq!(hud.inventory(None).unwrap().selected, Some(0));
    assert!(hud_call(Some(&hud), Native::AddItem, &[90, 1]).is_err());
    assert!(hud_call(Some(&hud), Native::SelectItem, &[-1]).is_err());
    // Reconfiguration on a new world cannot restore initial counts or selection.
    hud.configure(&asset, &Preferences::default());
    assert_eq!(hud.inventory(None).unwrap().counts[&0], 1);
}

#[test]
fn charge_weapon_swaps_the_weapon_items_and_remove_item_empties_one_count() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let asset = inventory_fixture(&[(1, 1), (2, 5), (75, 0)]);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud_call(Some(&hud), Native::ChargeWeapon, &[1]).unwrap();
    let view = hud.inventory(None).unwrap();
    assert_eq!(view.counts, [(1, 0), (2, 5), (75, 1)].into());
    assert_eq!(view.selected, Some(75));
    // Any other operand swaps back; only the low sixteen bits are compared with one.
    hud_call(Some(&hud), Native::ChargeWeapon, &[0]).unwrap();
    let view = hud.inventory(None).unwrap();
    assert_eq!(view.counts, [(1, 1), (2, 5), (75, 0)].into());
    assert_eq!(view.selected, Some(1));
    hud_call(Some(&hud), Native::ChargeWeapon, &[0x10001]).unwrap();
    assert_eq!(hud.inventory(None).unwrap().selected, Some(75));
    hud_call(Some(&hud), Native::RemoveItem, &[2]).unwrap();
    assert_eq!(hud.inventory(None).unwrap().counts[&2], 0);
    assert!(hud_call(Some(&hud), Native::RemoveItem, &[9]).is_err());
    assert!(hud_call(Some(&hud), Native::RemoveItem, &[]).is_err());
    // A closed inventory skips the adds and removals, then the selection has nothing to select.
    assert!(hud_call(Some(&ScriptHud::default()), Native::ChargeWeapon, &[1]).is_err());
    assert!(hud_call(None, Native::ChargeWeapon, &[1]).is_err());
}

#[test]
fn inventory_requires_recursive_owned_prerequisites_before_any_effect() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(1, 0), (2, 1), (3, 0), (4, 2)]);
    asset.inventory.get_mut(&1).unwrap().required_items = vec![2];
    asset.inventory.get_mut(&2).unwrap().required_items = vec![3];
    asset.inventory.get_mut(&1).unwrap().drop_add_items = vec![4];
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud.add_item(1, 3, &mut |_| Ok(())).unwrap();
    assert_eq!(
        hud.inventory(None).unwrap().counts,
        [(1, 0), (2, 1), (3, 0), (4, 2)].into()
    );
    hud.add_item(3, 1, &mut |_| Ok(())).unwrap();
    hud.add_item(1, 3, &mut |_| Ok(())).unwrap();
    assert_eq!(
        hud.inventory(None).unwrap().counts,
        [(1, 3), (2, 1), (3, 1), (4, 1)].into()
    );
}

#[test]
fn inventory_effects_run_once_in_authored_order_with_drop_before_recursive_add() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(1, 0), (2, 1), (3, 0), (4, 0), (5, 0), (6, 0)]);
    asset.inventory.get_mut(&1).unwrap().drop_add_items = vec![2];
    asset.inventory.get_mut(&1).unwrap().add_items = vec![3, 4, 5, 5];
    asset.inventory.get_mut(&3).unwrap().required_items = vec![2];
    asset.inventory.get_mut(&4).unwrap().add_items = vec![6];
    asset.inventory.get_mut(&5).unwrap().required_items = vec![6];
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud.add_item(1, 9, &mut |_| Ok(())).unwrap();
    assert_eq!(
        hud.inventory(None).unwrap().counts,
        [(1, 9), (2, 0), (3, 0), (4, 1), (5, 2), (6, 1)].into()
    );
}

#[test]
fn inventory_retains_admitted_quantity_when_effects_remove_source() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(1, 4), (2, 0)]);
    let source = asset.inventory.get_mut(&1).unwrap();
    source.total = 5;
    source.player_max = 5;
    source.add_items = vec![2];
    asset.inventory.get_mut(&2).unwrap().drop_add_items = vec![1];
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud.add_item(1, 10, &mut |_| Ok(())).unwrap();
    assert_eq!(hud.inventory(None).unwrap().counts, [(1, 4), (2, 1)].into());
}

#[test]
fn inventory_removal_traverses_only_remaining_owned_sources_and_honors_flags() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    for (source_count, flags, expected) in [
        (2, 0, [1, 0, 0]),
        (1, 0, [0, 2, 3]),
        (2, 1, [0, 2, 3]),
        (2, 2, [1, 0, 0]),
        (2, 4, [1, 0, 0]),
    ] {
        let mut asset = inventory_fixture(&[(1, source_count), (2, 2), (3, 3)]);
        asset.inventory.get_mut(&1).unwrap().flags = flags;
        asset.inventory.get_mut(&1).unwrap().remove_drop_items = vec![2];
        asset.inventory.get_mut(&2).unwrap().remove_drop_items = vec![3];
        let hud = ScriptHud::default();
        hud.configure(&asset, &Preferences::default());
        hud_call(Some(&hud), Native::DropItem, &[1, 0]).unwrap();
        assert_eq!(
            hud_call(Some(&hud), Native::HaveItem, &[1]).unwrap(),
            source_count as i32
        );
        hud_call(Some(&hud), Native::DropItem, &[1, 1]).unwrap();
        let view = hud.inventory(None).unwrap();
        assert_eq!(
            [view.counts[&1], view.counts[&2], view.counts[&3]],
            expected,
            "flags {flags}, source {source_count}"
        );
    }
    let mut asset = inventory_fixture(&[(1, 2), (2, 0), (3, 3)]);
    asset.inventory.get_mut(&1).unwrap().remove_drop_items = vec![2];
    asset.inventory.get_mut(&2).unwrap().remove_drop_items = vec![3];
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud_call(Some(&hud), Native::DropItem, &[1, 1]).unwrap();
    assert_eq!(hud.inventory(None).unwrap().counts[&3], 3);
}

#[test]
fn drop_all_items_removes_every_owned_item_and_clears_the_selection() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(0, 0), (1, 2), (2, 5)]);
    asset.selected = Some(1);
    asset.inventory.get_mut(&1).unwrap().remove_drop_items = vec![0];
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    assert_eq!(hud_call(Some(&hud), Native::DropAllItems, &[]).unwrap(), 0);
    let view = hud.inventory(None).unwrap();
    assert_eq!(view.counts, [(0, 0), (1, 0), (2, 0)].into());
    assert_eq!(view.selected, None);
    // An id gap fails like the original's missing-record path.
    let gap = inventory_fixture(&[(0, 1), (2, 1)]);
    let hud = ScriptHud::default();
    hud.configure(&gap, &Preferences::default());
    assert!(hud_call(Some(&hud), Native::DropAllItems, &[]).is_err());
}

#[test]
fn inventory_startup_uses_ordered_shared_acquisition_and_retains_initial_selection() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(0, 0), (1, 0), (2, 52), (4, 5), (18, 0)]);
    asset.start_items = vec![1, 2, 4, 18];
    asset.selected = Some(1);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    assert_eq!(
        hud.inventory(None).unwrap().counts,
        [(0, 0), (1, 1), (2, 53), (4, 6), (18, 1)].into()
    );
    let mut asset = inventory_fixture(&[(0, 0), (1, 1), (2, 0), (3, 0)]);
    asset.start_items = vec![2, 1, 2, 2];
    asset.inventory.get_mut(&1).unwrap().add_items = vec![3];
    asset.inventory.get_mut(&2).unwrap().required_items = vec![3];
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    assert_eq!(hud.inspect()["inventory"]["selected"], 0);
    assert_eq!(
        hud.inventory(None).unwrap().counts,
        [(0, 0), (1, 2), (2, 2), (3, 1)].into()
    );
}

#[test]
fn new_game_restores_the_installed_start_inventory() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(0, 0), (1, 0), (2, 0)]);
    asset.start_items = vec![1];
    asset.selected = Some(1);
    let hud = ScriptHud::default();
    hud.begin_new_game(); // before configuration: nothing to restore
    hud.configure(&asset, &Preferences::default());
    hud_call(Some(&hud), Native::AddItem, &[2, 3]).unwrap();
    assert_eq!(hud.inventory(None).unwrap().counts[&2], 3);
    hud.begin_new_game();
    assert_eq!(
        hud.inventory(None).unwrap().counts,
        [(0, 0), (1, 1), (2, 0)].into()
    );
}

#[test]
fn new_game_empties_the_power_up_slots() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let asset = inventory_fixture(&[(0, 1)]);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud_call(Some(&hud), Native::ShowBitmap, &[0, 0]).unwrap();
    hud_call(Some(&hud), Native::ShowBitmap, &[1, 1]).unwrap();
    assert_eq!(
        hud.inspect()["powerups"],
        serde_json::json!([[0, 0], [1, 1]])
    );
    hud.begin_new_game();
    assert_eq!(hud.inspect()["powerups"], serde_json::json!([null, null]));
    // Alternation restarts at slot one: with both slots filled again, the next new frame
    // replaces slot one.
    hud_call(Some(&hud), Native::ShowBitmap, &[0, 0]).unwrap();
    hud_call(Some(&hud), Native::ShowBitmap, &[1, 1]).unwrap();
    hud_call(Some(&hud), Native::ShowBitmap, &[0, 2]).unwrap();
    assert_eq!(
        hud.inspect()["powerups"],
        serde_json::json!([[0, 2], [1, 1]])
    );
}

#[test]
fn new_game_deletes_the_logbook_text_and_keeps_the_duplicate_tag_history() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let writes = std::sync::Arc::default();
    let preferences = Preferences::new(LogStore {
        load: Some(r#"["Earlier session."]"#.into()),
        fail_save: false,
        writes: std::sync::Arc::clone(&writes),
    });
    let hud = ScriptHud::default();
    hud.configure(&hud_asset(), &preferences);
    let tag = i32::from_le_bytes(*b"TEST");
    hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
    assert_eq!(hud.entries().unwrap().len(), 2);
    hud.begin_new_game();
    assert!(hud.entries().unwrap().is_empty());
    assert_eq!(
        writes.lock().unwrap().last().map(String::as_str),
        Some("[]")
    );
    hud_call(Some(&hud), Native::AddLog, &[tag]).unwrap();
    assert!(
        hud.entries().unwrap().is_empty(),
        "a tag logged before New Game stays suppressed"
    );
}

#[test]
fn inventory_startup_reports_recursive_definition_errors_without_partial_inventory() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(1, 0), (2, 0)]);
    asset.start_items = vec![1];
    asset.inventory.get_mut(&1).unwrap().add_items = vec![2];
    asset.inventory.get_mut(&2).unwrap().add_items = vec![1];
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    assert!(hud.inventory(None).is_none());
    assert!(!hud.ready());
    let error = hud_call(Some(&hud), Native::AddItem, &[1, 1]).unwrap_err();
    assert!(format!("{error:#}").contains("add_item_list cycle"));
    assert!(
        hud.inspect()["inventory_error"]
            .as_str()
            .unwrap()
            .contains("start_item_list")
    );
}

#[test]
fn inventory_installed_startup_exports_seed_counts_and_acquires_through_shared_owner() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    if !root.is_dir() {
        eprintln!("skipped: no install ({})", root.display());
        return;
    }
    let install = cyrus_assets::install::GameInstall::locate(Some(&root)).unwrap();
    let output =
        std::env::temp_dir().join(format!("inventory-startup-test-{}", std::process::id()));
    cyrus_assets::hud_export::export_hud(&install, &output).unwrap();
    let asset: cyrus_assets::hud::HudAsset =
        serde_json::from_slice(&std::fs::read(output.join("hud/overlay.hud")).unwrap()).unwrap();
    assert_eq!(asset.start_items, [1, 2, 4, 18]);
    assert_eq!(asset.inventory[&2].count, 52);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    assert!(hud.inspect()["inventory_error"].is_null());
    let view = hud.inventory(None).unwrap();
    let owned: BTreeMap<_, _> = view
        .counts
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .collect();
    assert_eq!(owned, [(1, 1), (2, 53), (4, 6), (18, 1)].into());
    assert_eq!(view.selected, Some(1));
    hud_call(Some(&hud), Native::AddItem, &[2, 3]).unwrap();
    assert_eq!(hud_call(Some(&hud), Native::HaveItem, &[2]).unwrap(), 56);
    hud.configure(&asset, &Preferences::default());
    assert_eq!(hud.inventory(None).unwrap().counts[&2], 56);
    std::fs::remove_dir_all(output).unwrap();
}

#[test]
fn inventory_drop_list_preserves_authored_order_and_zero_admission_skips_effects() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(1, 0), (2, 2), (3, 2), (4, 1)]);
    asset.inventory.get_mut(&1).unwrap().drop_add_items = vec![2, 3];
    asset.inventory.get_mut(&1).unwrap().player_max = 1;
    asset.inventory.get_mut(&2).unwrap().remove_drop_items = vec![3];
    asset.inventory.get_mut(&3).unwrap().remove_drop_items = vec![4];
    asset.inventory.get_mut(&3).unwrap().flags = 1;
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud.add_item(1, 1, &mut |_| Ok(())).unwrap();
    assert_eq!(
        hud.inventory(None).unwrap().counts,
        [(1, 1), (2, 1), (3, 0), (4, 0)].into()
    );
    hud.add_item(1, 9, &mut |_| Ok(())).unwrap();
    assert_eq!(
        hud.inventory(None).unwrap().counts,
        [(1, 1), (2, 1), (3, 0), (4, 0)].into()
    );
}

#[test]
fn active_item_reads_selected_record_without_ownership_filter_and_takes_no_arguments() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    assert!(hud_call(None, Native::ActiveItem, &[]).is_err());
    let hud = ScriptHud::default();
    assert_eq!(hud_call(Some(&hud), Native::ActiveItem, &[]).unwrap(), 0);
    assert_eq!(hud_call(Some(&hud), Native::HaveItem, &[999]).unwrap(), 0);
    let mut asset = inventory_fixture(&[(1, 1), (257, 0)]);
    asset.inventory.get_mut(&257).unwrap().hidden = true;
    asset.selected = Some(257);
    hud.configure(&asset, &Preferences::default());
    assert_eq!(hud_call(Some(&hud), Native::ActiveItem, &[]).unwrap(), 257);
    assert!(hud_call(Some(&hud), Native::ActiveItem, &[0]).is_err());
    hud.select_item(1).unwrap();
    assert_eq!(hud_call(Some(&hud), Native::ActiveItem, &[]).unwrap(), 1);
}

#[test]
fn hand_item_routes_to_receiver_and_preserves_inventory_and_attributes() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let mut asset = inventory_fixture(&[(1, 1), (257, 0)]);
    asset.inventory.get_mut(&257).unwrap().hidden = true;
    asset.selected = Some(1);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    let mut world = hand_item_world(257, 0);
    let attributes = world.actors()[1].attributes().clone();
    world
        .advance(
            world.id(0).unwrap(),
            BODY,
            cyrus_script::script::ScriptInputs {
                hud: Some(&hud),
                shell_execution: Some(false),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
    assert!(world.actors()[0].failure().is_none());
    assert_eq!(
        world.actors()[1].control_state().unwrap().held_item,
        Some(1)
    );
    assert_eq!(world.actors()[0].control_state().unwrap().held_item, None);
    assert_eq!(world.actors()[1].attributes(), &attributes);
    assert_eq!(hud.active_item().unwrap(), 1);
    assert_eq!(hud.inventory(None).unwrap().counts[&257], 0);
    assert_eq!(world.flags(), [0]);
}

#[test]
fn hand_item_rejects_known_gates_before_lookup_and_requires_known_shell_admission() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let hud = ScriptHud::default();
    hud.configure(&inventory_fixture(&[(1, 1)]), &Preferences::default());
    for (surface, holding, shell) in [(2, 0, false), (4, 0, false), (0, 1, false), (0, 0, true)] {
        let mut world = hand_item_world(-1, holding);
        world
            .set_actor_surface(world.id(1).unwrap(), Surface::from_byte(surface))
            .unwrap();
        world
            .advance(
                world.id(0).unwrap(),
                BODY,
                cyrus_script::script::ScriptInputs {
                    hud: Some(&hud),
                    shell_execution: Some(shell),
                    ..Default::default()
                },
                None,
                None,
                30,
            )
            .unwrap();
        assert!(world.actors()[0].failure().is_none());
        assert_eq!(world.actors()[1].control_state().unwrap().held_item, None);
    }
    let mut world = hand_item_world(1, 0);
    let error = world
        .advance(
            world.id(0).unwrap(),
            BODY,
            cyrus_script::script::ScriptInputs {
                hud: Some(&hud),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("shell admission unavailable"));
    assert!(
        world.actors()[0]
            .failure()
            .unwrap()
            .contains("shell admission unavailable")
    );
}

#[test]
fn hand_item_distinguishes_closed_unknown_and_invalid_inventory() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let closed = ScriptHud::default();
    let mut world = hand_item_world(-1, 0);
    world
        .advance(
            world.id(0).unwrap(),
            BODY,
            cyrus_script::script::ScriptInputs {
                hud: Some(&closed),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(world.actors()[1].control_state().unwrap().held_item, None);
    for configured in [false, true] {
        let hud = ScriptHud::default();
        if configured {
            hud.configure(&inventory_fixture(&[(1, 1)]), &Preferences::default());
        }
        let mut world = hand_item_world(513, 0);
        let error = world
            .advance(
                world.id(0).unwrap(),
                BODY,
                cyrus_script::script::ScriptInputs {
                    hud: configured.then_some(&hud),
                    shell_execution: Some(false),
                    ..Default::default()
                },
                None,
                None,
                30,
            )
            .unwrap_err();
        assert!(format!("{error:#}").contains(if configured {
            "definition absent"
        } else {
            "inventory host unavailable"
        }));
        assert_eq!(world.actors()[1].control_state().unwrap().held_item, None);
    }
    let invalid = ScriptHud::default();
    let mut asset = inventory_fixture(&[(1, 1)]);
    asset.selected = Some(999);
    invalid.configure(&asset, &Preferences::default());
    assert!(hud_call(Some(&invalid), Native::ActiveItem, &[]).is_err());
    let mut world = hand_item_world(1, 0);
    let error = world
        .advance(
            world.id(0).unwrap(),
            BODY,
            cyrus_script::script::ScriptInputs {
                hud: Some(&invalid),
                shell_execution: Some(false),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("inventory initialization"));
}

#[test]
fn acquisition_repairs_empty_selection_before_count_and_assigns_literal_fallback() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    for (has_one, weapon, expected) in [
        (true, true, Some(1)),
        (false, true, Some(4)),
        (false, false, Some(2)),
    ] {
        let mut asset = inventory_fixture(&[(2, 1), (4, 1), (9, 0)]);
        asset.selected = Some(9);
        for item in asset.inventory.values_mut() {
            item.hidden = true;
        }
        asset.inventory.get_mut(&4).unwrap().weapon = weapon;
        if has_one {
            asset.inventory.insert(
                1,
                cyrus_assets::hud::InventoryItem {
                    count: 0,
                    total: 1,
                    player_max: 1,
                    hidden: true,
                    weapon: false,
                    ..Default::default()
                },
            );
        }
        let hud = ScriptHud::default();
        hud.configure(&asset, &Preferences::default());
        assert_eq!(hud.inventory(None).unwrap().selected, None);
        let mut assignments = Vec::new();
        hud.add_item(9, 1, &mut |id| {
            assignments.push(id);
            Ok(())
        })
        .unwrap();
        assert_eq!(assignments, [expected.unwrap()]);
        assert_eq!(hud.inspect()["inventory"]["selected"], expected.unwrap());
        assert_eq!(hud.inspect()["inventory"]["counts"]["9"], 1);
    }
    let mut asset = inventory_fixture(&[(9, 0)]);
    asset.selected = Some(9);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    assert_eq!(hud.inventory(None).unwrap().selected, None);
    let mut assignments = Vec::new();
    hud.add_item(9, 1, &mut |id| {
        assignments.push(id);
        Ok(())
    })
    .unwrap();
    assert!(assignments.is_empty());
    assert!(hud.inspect()["inventory"]["selected"].is_null());
    hud.add_item(9, 1, &mut |id| {
        assignments.push(id);
        Ok(())
    })
    .unwrap();
    assert_eq!(assignments, [9]);
    assert_eq!(hud.inspect()["inventory"]["selected"], 9);
}

#[test]
fn acquisition_keeps_existing_selection_and_rejects_unavailable_fallback_owner() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let asset = inventory_fixture(&[(1, 0), (9, 0)]);
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    hud.select_item(9).unwrap();
    hud.add_item(1, 1, &mut |_| anyhow::bail!("unexpected assignment"))
        .unwrap();
    assert_eq!(hud.active_item().unwrap(), 9);
    hud_call(Some(&hud), Native::DropItem, &[1, 1]).unwrap();
    assert_eq!(hud.inventory(None).unwrap().selected, None);
    let error = hud
        .add_item(9, 1, &mut |_| anyhow::bail!("selected player unavailable"))
        .unwrap_err();
    assert!(format!("{error:#}").contains("selected player unavailable"));
    assert_eq!(hud.inspect()["inventory"]["counts"]["9"], 0);
}

#[test]
fn routed_acquisition_fallback_assigns_selected_player_not_receiver() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{ScriptHud, ScriptInputs};
    let mut data = scripts(vec![
        Operation::ObjectCall {
            call: Call {
                function_id: 3,
                kind: CallKind::Function,
                target: Object::Named { string: 0 },
                function: Native::AddItem,
                arguments: vec![Value::Integer { value: 9 }, Value::Integer { value: 1 }],
            },
        },
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::AddItem,
        param_count: 2,
        kind: CallKind::Function,
    });
    let mut player = data.actors["OTHER"].clone();
    player.namespace = Some("CYRUS".into());
    player.code_origin = 200;
    player.attributes[Attribute::Weapon] = 7;
    data.actors.insert("CYRUS".into(), player);
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 7).unwrap();
    let hud = ScriptHud::default();
    hud.configure(
        &inventory_fixture(&[(1, 0), (9, 0)]),
        &Preferences::default(),
    );
    assert_eq!(hud.inventory(None).unwrap().selected, None);
    world
        .advance(
            world.id(0).unwrap(),
            BODY,
            ScriptInputs {
                hud: Some(&hud),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
    assert_eq!(world.actors()[0].attributes()[Attribute::Weapon], 0);
    assert_eq!(world.actors()[1].attributes()[Attribute::Weapon], 0);
    assert_eq!(world.actors()[2].attributes()[Attribute::Weapon], 1);
    assert_eq!(hud.active_item().unwrap(), 1);
    assert_eq!(hud.inspect()["inventory"]["counts"]["9"], 1);
}

#[test]
fn selected_player_weapon_validation_uses_type_ownership_animation_and_shell() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    for (bound, shell, defined, weapon, count, assigned, expected) in [
        (true, false, true, true, 1, 1, 1),
        (true, false, true, false, 1, 1, 0),
        (true, false, true, true, 0, 1, 0),
        (true, false, false, true, 1, 1, 0),
        (false, false, true, true, 1, 1, 0),
        (true, true, true, true, 1, 1, 0),
        (true, false, true, true, 1, 0, 0),
    ] {
        let mut data = scripts(vec![Operation::End { target: 0 }]);
        let mut player = data.actors["OTHER"].clone();
        player.namespace = Some("CYRUS".into());
        player.code_origin = 200;
        player.attributes[Attribute::Weapon] = assigned;
        data.actors.insert("CYRUS".into(), player);
        data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::Weapon] = 7;
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 7).unwrap();
        let selected = world.id(2).unwrap();
        if bound {
            let mut animation = animations(&data, false);
            animation.metadata["actors"][0]["script_name"] = json!("CYRUS");
            world
                .bind_animation(selected, &animation, AnimationGroup::IDLE1)
                .unwrap();
        }
        let mut asset = inventory_fixture(&[(1, count)]);
        asset.inventory.get_mut(&1).unwrap().weapon = weapon;
        asset.inventory.get_mut(&1).unwrap().hidden = true;
        if !defined {
            asset.inventory.clear();
            asset.selected = None;
        }
        let hud = ScriptHud::default();
        hud.configure(&asset, &Preferences::default());
        let mut cues = Vec::new();
        world
            .check_player_weapon(selected, &hud, shell, 0, &mut |id, cue| {
                cues.push((id, cue));
                Ok(())
            })
            .unwrap();
        assert_eq!(
            world.actors()[selected.index].attributes()[Attribute::Weapon],
            expected
        );
        assert_eq!(world.actors()[0].attributes()[Attribute::Weapon], 7);
        assert!(cues.is_empty());
    }
}

#[test]
fn show_item_natives_leave_a_pending_viewer_request() {
    for (name, values, expected) in [
        (Native::ShowItem, vec![5, 99, 7, 8], (false, 5, [7, 8])),
        (Native::ShowItemNoRtx, vec![6, 1, 2], (true, 6, [1, 2])),
    ] {
        let mut data = scripts(vec![
            Operation::Call {
                call: Call {
                    function_id: 3,
                    kind: CallKind::Function,
                    target: Object::Me,
                    function: name,
                    arguments: values
                        .iter()
                        .map(|&value| Value::Integer { value })
                        .collect(),
                },
            },
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name,
            param_count: values.len() as u8,
            kind: CallKind::Function,
        });
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        let id = world.id(0).unwrap();
        world
            .step(id, cyrus_script::script::Thread::Main, 20)
            .unwrap();
        let request = world.globals().item_viewer_request();
        assert!(request.pending, "{name}");
        assert_eq!(
            (request.no_rtx, request.item, request.words),
            expected,
            "{name}"
        );
    }
}

#[test]
fn show_item_opens_the_examine_view_which_closes_on_an_exit_after_a_release() {
    use bevy::prelude::*;
    // Bevy's prelude also exports a `Function` trait once a dependency enables reflected functions.
    use cyrus_assets::hud::{InventoryItem, ItemHandModel};
    use cyrus_game::{AppState, preferences::Preferences};
    use cyrus_script::{
        item_viewer::ExamineScreen,
        script::{ScriptActors, ScriptHud},
    };
    use cyrus_soup::program::Function;
    for (native, values, lines) in [
        (Native::ShowItemNoRtx, vec![4, 0, 0], false),
        (Native::ShowItem, vec![4, 0, 0, 0], true),
    ] {
        let mut data = scripts(vec![
            Operation::Call {
                call: Call {
                    function_id: 3,
                    kind: CallKind::Function,
                    target: Object::Me,
                    function: native,
                    arguments: values
                        .iter()
                        .map(|&value| Value::Integer { value })
                        .collect(),
                },
            },
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name: native,
            param_count: values.len() as u8,
            kind: CallKind::Function,
        });
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 1).unwrap();
        let id = world.id(0).unwrap();
        world.step(id, Thread::Main, 20).unwrap();
        let mut asset = hud_asset();
        asset.inventory = [(
            4,
            InventoryItem {
                count: 1,
                total: 1,
                player_max: 1,
                inventory_model: ItemHandModel::Model("IHEALTH".into()),
                inventory_extents: Some([100, 60, 40]),
                description: Some("cisw".into()),
                ..Default::default()
            },
        )]
        .into();
        let hud = ScriptHud::default();
        hud.configure(&asset, &Preferences::default());
        let mut actors = ScriptActors::default();
        actors.current = Some(world);
        let mut app = App::new();
        app.insert_resource(State::new(AppState::InGame))
            .insert_resource(Time::<Real>::default())
            .insert_resource(Time::<Virtual>::default())
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<cyrus_world::sound::SoundCue>()
            .insert_resource(hud)
            .insert_resource(actors);
        cyrus_script::item_viewer::register(&mut app);
        let effects = std::cell::RefCell::new(Vec::new());
        let tick = |app: &mut App, enter: bool| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            if enter {
                keys.press(KeyCode::Enter);
            }
            app.world_mut()
                .resource_mut::<Time<Real>>()
                .advance_by(std::time::Duration::from_millis(60));
            app.update();
            effects.borrow_mut().extend(
                app.world_mut()
                    .resource_mut::<Messages<cyrus_world::sound::SoundCue>>()
                    .drain()
                    .map(|cue| match cue {
                        cyrus_world::sound::SoundCue::Flat { effect, .. } => effect,
                        other => panic!("unexpected cue {other:?}"),
                    }),
            );
        };
        // Without a presentation the request stays pending and the game keeps running.
        tick(&mut app, false);
        assert!(!app.world().resource::<ExamineScreen>().open);
        assert!(
            app.world()
                .resource::<ScriptActors>()
                .current
                .as_ref()
                .unwrap()
                .globals()
                .item_viewer_request()
                .pending
        );
        app.world_mut().resource_mut::<ExamineScreen>().enabled = true;
        tick(&mut app, false);
        {
            let screen = app.world().resource::<ExamineScreen>();
            assert!(screen.open && screen.suspended());
            assert_eq!(screen.model.as_deref(), Some("IHEALTH"));
            assert_eq!(screen.pose.unwrap().position, [0.0, 0.0, 220.0 + 1490.0]);
        }
        assert!(app.world().resource::<Time<Virtual>>().is_paused());
        let globals = |app: &App| {
            app.world()
                .resource::<ScriptActors>()
                .current
                .as_ref()
                .unwrap()
                .globals()
                .item_viewer_request()
        };
        assert!(!globals(&app).pending);
        // The first line is the item's own label; the audio owner answers with its length.
        tick(&mut app, false);
        let screen = app.world().resource::<ExamineScreen>();
        assert_eq!(screen.speech_request, lines.then_some(*b"cisw"));
        if lines {
            app.world_mut().resource_mut::<ExamineScreen>().speech_reply = Some(Some(60.0));
        }
        for _ in 0..8 {
            tick(&mut app, false);
        }
        let screen = app.world().resource::<ExamineScreen>();
        assert_eq!(screen.pose.unwrap().position, [0.0, 0.0, 220.0]);
        // The view draws the playing line's text itself.
        assert_eq!(screen.text, lines.then_some(*b"cisw"));
        // An exit held from the start would not count; this one follows released updates.
        tick(&mut app, true);
        assert!(app.world().resource::<ExamineScreen>().open);
        // The text stays while the view closes.
        assert_eq!(
            app.world().resource::<ExamineScreen>().text,
            lines.then_some(*b"cisw")
        );
        let mut updates = 0;
        while app.world().resource::<ExamineScreen>().open {
            tick(&mut app, false);
            updates += 1;
            assert!(updates < 12);
        }
        assert_eq!(*effects.borrow(), [61, 60]);
        assert!(app.world().resource::<ExamineScreen>().speech_stop);
        let screen = app.world().resource::<ExamineScreen>();
        assert!(screen.waiting_for_release && screen.suspended());
        assert_eq!(screen.text, None);
        assert!(!app.world().resource::<Time<Virtual>>().is_paused());
        assert!(!globals(&app).no_rtx);
        tick(&mut app, true);
        assert!(app.world().resource::<ExamineScreen>().waiting_for_release);
        tick(&mut app, false);
        assert!(!app.world().resource::<ExamineScreen>().suspended());
    }
}

#[test]
fn the_inventory_entry_flies_from_its_cell_and_reports_whether_enter_closed_it() {
    use bevy::prelude::*;
    use cyrus_assets::hud::{InventoryItem, ItemHandModel};
    use cyrus_game::{AppState, preferences::Preferences};
    use cyrus_script::{
        item_viewer::{ExamineScreen, InventoryCell},
        script::ScriptHud,
    };
    let mut asset = hud_asset();
    asset.inventory = [(
        4,
        InventoryItem {
            count: 1,
            total: 1,
            player_max: 1,
            inventory_model: ItemHandModel::Model("IHEALTH".into()),
            inventory_extents: Some([100, 60, 40]),
            ..Default::default()
        },
    )]
    .into();
    for confirm in [false, true] {
        let hud = ScriptHud::default();
        hud.configure(&asset, &Preferences::default());
        let mut app = App::new();
        app.insert_resource(State::new(AppState::InGame))
            .insert_resource(Time::<Real>::default())
            .insert_resource(Time::<Virtual>::default())
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(hud);
        cyrus_script::item_viewer::register(&mut app);
        let tick = |app: &mut App, key: Option<KeyCode>| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            if let Some(key) = key {
                keys.press(key);
            }
            app.world_mut()
                .resource_mut::<Time<Real>>()
                .advance_by(std::time::Duration::from_millis(60));
            app.update();
        };
        {
            let mut screen = app.world_mut().resource_mut::<ExamineScreen>();
            screen.enabled = true;
            screen.inventory_request = Some(InventoryCell {
                item: 4,
                row: 1,
                column: 2,
            });
        }
        tick(&mut app, None);
        let screen = app.world().resource::<ExamineScreen>();
        assert!(screen.open && screen.inventory_request.is_none());
        assert_eq!(
            screen.pose.unwrap().position,
            [2.0 * 388.0 - 582.0, 378.0 - 432.0, 1490.0]
        );
        for _ in 0..8 {
            tick(&mut app, None);
        }
        assert_eq!(
            app.world()
                .resource::<ExamineScreen>()
                .pose
                .unwrap()
                .position,
            [0.0, 0.0, 220.0]
        );
        // Enter at the close request is the view's nonzero result; Escape alone is zero.
        tick(
            &mut app,
            Some(if confirm {
                KeyCode::Enter
            } else {
                KeyCode::Escape
            }),
        );
        for _ in 0..8 {
            tick(&mut app, None);
        }
        let screen = app.world().resource::<ExamineScreen>();
        assert!(!screen.open);
        assert_eq!(screen.inventory_result, Some(confirm));
    }
}
