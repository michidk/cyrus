//! Pickup contracts.
use super::*;

#[test]
fn overlapping_pickups_retain_one_owner_and_removed_records_cannot_restart_after_restore() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{
        ActivationOverlay, PlayerInputs, ScriptActors, ScriptClock, ScriptHud, ScriptInputs,
        WorldRestoreContext, WorldSnapshotSources,
    };
    let (source, data, asset) = overlapping_pickup_sources();
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    let mut actors = ScriptActors::default();
    actors.current = Some(ScriptWorld::prepare(&source, 7).unwrap());
    actors.begin_new_game();
    let mut world = actors.current.take().unwrap();
    let player = world.id(2).unwrap();
    world
        .initialize_player_animation(player, &data, 0, &mut |_| Ok(()))
        .unwrap();
    let advance = |world: &mut ScriptWorld, index, stage| {
        world
            .advance(
                world.id(index).unwrap(),
                stage,
                ScriptInputs {
                    hud: Some(&hud),
                    player: PlayerInputs {
                        activation_use_held: Some(true),
                        ..Default::default()
                    },
                    shell_execution: Some(false),
                    clock: ScriptClock::nominal(0),
                    ..Default::default()
                },
                Some(&mut |_, _| Ok(())),
                None,
                100,
            )
            .unwrap();
    };
    advance(&mut world, 0, ScriptStage::OrdinaryMain);
    assert_eq!(world.activation().owner(), Some(world.id(0).unwrap()));
    assert_eq!(hud.inventory(None).unwrap().counts[&4], 0);
    assert_eq!(
        world
            .ordinary_activation_overlay(&hud, 22, false, 24)
            .unwrap(),
        ActivationOverlay::Hidden
    );
    assert_eq!(
        world
            .ordinary_activation_overlay(&hud, 0, false, 24)
            .unwrap(),
        ActivationOverlay::Prompt("Pick up".into())
    );
    advance(&mut world, 1, ScriptStage::OrdinaryMain);
    assert_eq!(world.actors()[1].runtime().unwrap().variables(), [0]);
    assert_eq!(world.activation().owner(), Some(world.id(0).unwrap()));
    advance(&mut world, 0, ScriptStage::OrdinaryMain);
    assert!(world.actors()[0].control_state().unwrap().killed);
    assert_eq!(hud.inventory(None).unwrap().counts[&4], 1);
    assert_eq!(world.activation().owner(), None);
    let collision = cyrus_assets::collision::CollisionScene::default();
    let sources = WorldSnapshotSources {
        identity_memo: None,
        effects: None,
        player: None,
        scripts: &source,
        animations: &data,
        collision: &collision,
    };
    let snapshot = serde_json::to_vec(&world.snapshot(&sources).unwrap()).unwrap();
    let old = world.id(0).unwrap();
    let mut restored = ScriptWorld::from_snapshot(
        serde_json::from_slice(&snapshot).unwrap(),
        &sources,
        WorldRestoreContext {
            generation: 19,
            globals: std::mem::take(world.globals_mut()),
            samples: &BTreeMap::new(),
        },
    )
    .unwrap();
    assert!(
        restored
            .advance(
                old,
                ScriptStage::OrdinaryMain,
                ScriptInputs::default(),
                None,
                None,
                100
            )
            .is_err()
    );
    let before = serde_json::to_value(restored.snapshot(&sources).unwrap()).unwrap();
    for stage in [ScriptStage::OrdinaryMain, ScriptStage::OrdinaryHook] {
        advance(&mut restored, 0, stage);
    }
    assert_eq!(
        serde_json::to_value(restored.snapshot(&sources).unwrap()).unwrap(),
        before
    );
    assert_eq!(hud.inventory(None).unwrap().counts[&4], 1);
    // The surviving pickup still owns its authored continuation and can be acquired once.
    advance(&mut restored, 1, ScriptStage::OrdinaryMain);
    assert_eq!(restored.activation().owner(), Some(restored.id(1).unwrap()));
    advance(&mut restored, 1, ScriptStage::OrdinaryMain);
    assert_eq!(hud.inventory(None).unwrap().counts[&4], 2);
    assert!(restored.actors()[1].control_state().unwrap().killed);
    assert_eq!(restored.activation().owner(), None);
}
