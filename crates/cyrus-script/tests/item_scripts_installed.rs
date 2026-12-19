//! Installed item use scripts run through the production shell update, with the player animation
//! advancing, and leave the health, flags and inventory counts their authored steps write.
use cyrus_assets::{animation::Animations, hud::HudAsset, script::Scripts};
use cyrus_script::script::test_support::GameplayGlobalsTestExt;
use cyrus_script::script::{
    AnimationData, DialogueLine, DialogueSource, EngineSwitches, PlayerInputs, ScriptActorId,
    ScriptActorSource, ScriptClock, ScriptHud, ScriptInputs, ScriptStage, ScriptWorld,
};
use cyrus_soup::program::{Call, CallKind, Object, Operation, Value};
use cyrus_soup::{Attribute, Native};

#[derive(Debug)]
struct NoLines;
impl DialogueSource for NoLines {
    fn player_line(
        &self,
        _: [u8; 4],
        _: ScriptActorId,
        _: u32,
    ) -> anyhow::Result<std::task::Poll<Option<DialogueLine>>> {
        Ok(std::task::Poll::Ready(None))
    }
    fn stop_sample(&self, _: u8) -> anyhow::Result<()> {
        Ok(())
    }
    fn update_ambient_rtx(&self, _: u8, _: [i32; 3], _: i32, _: bool) -> anyhow::Result<bool> {
        Ok(false)
    }
}

/// Script, final health (from 40), flags set beyond the START baseline, changed counts
/// `(item, before, after)`. Every potion script leaves health alone at potion state zero and swaps
/// the full bottle for the empty one; the bottle drop of an unowned item changes nothing.
type ItemExpectation = (
    &'static str,
    u8,
    &'static [usize],
    &'static [(u32, i64, i64)],
);
const EXPECTED: [ItemExpectation; 13] = [
    ("ihealth", 55, &[364], &[(4, 6, 5)]),
    ("iironsk", 40, &[367], &[]),
    ("istrenth", 40, &[366], &[]),
    ("iblood", 40, &[], &[(19, 0, 1)]),
    ("imilk", 40, &[], &[(21, 0, 1)]),
    ("iecto", 40, &[], &[(23, 0, 1)]),
    ("isap", 40, &[], &[(25, 0, 1)]),
    ("ishovel", 40, &[], &[]),
    // The flask script loops, throwing while its flag is set; it ends when used again.
    ("iflask", 40, &[361], &[]),
    ("iflag", 40, &[], &[]),
    ("ibotwat", 45, &[364], &[(64, 0, 1)]),
    ("ibotaloe", 55, &[364], &[(64, 0, 1)]),
    ("ibandage", 70, &[364], &[(69, 0, 1)]),
];
/// The item a script selects after its swap; scripts without an entry leave the selection alone.
const SELECTED: [(&str, u16); 7] = [
    ("iblood", 19),
    ("imilk", 21),
    ("iecto", 23),
    ("isap", 25),
    ("ibotwat", 64),
    ("ibotaloe", 64),
    ("ibandage", 69),
];
const BASELINE_FLAGS: [usize; 6] = [0, 194, 195, 231, 352, 353];

fn installed() -> Option<(Scripts, Animations, HudAsset)> {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let Ok(install) = cyrus_assets::install::GameInstall::locate(Some(&root)) else {
        eprintln!("skipped: no install (item use scripts)");
        return None;
    };
    let files = cyrus_assets::native::Files::open(&install).unwrap();
    let prepared = cyrus_assets::game::prepare(&files, "START.scripts").unwrap();
    let hud_files = cyrus_assets::game::prepare(&files, "hud/overlay.hud").unwrap();
    Some((
        serde_json::from_slice(&prepared["START.scripts"]).unwrap(),
        serde_json::from_slice(&prepared["START.animations"]).unwrap(),
        serde_json::from_slice(&hud_files["hud/overlay.hud"]).unwrap(),
    ))
}

/// A START world with its selected player placed, animated and at health 40.
fn world_with_player(scripts: &Scripts, animations: &Animations) -> (ScriptWorld, ScriptActorId) {
    let mut world = ScriptWorld::prepare(scripts, 1).unwrap();
    world.prepare_spatial().unwrap();
    let player = world
        .id(world
            .actors()
            .iter()
            .position(|actor| matches!(actor.source, ScriptActorSource::Player))
            .unwrap())
        .unwrap();
    world
        .initialize_player_spatial(player, [0; 3], [0; 3])
        .unwrap();
    world
        .initialize_player_animation(player, animations, 0, &mut |_| Ok(()))
        .unwrap();
    world
        .set_actor_attribute((player).index, (Attribute::Health).index(), 40)
        .unwrap();
    world.globals_mut().initialize_selected_health_for_test(40);
    (world, player)
}

#[test]
fn installed_item_scripts_run_to_completion() {
    let Some((scripts, animations, asset)) = installed() else {
        return;
    };
    for (name, health, flags, counts) in EXPECTED {
        let (mut world, player) = world_with_player(&scripts, &animations);
        let hud = ScriptHud::default();
        hud.configure(&asset, &cyrus_game::preferences::Preferences::default());
        let before = hud.inventory(None).unwrap().counts;
        let selected_before = hud.inventory(None).unwrap().selected;
        world.spawn_shell(name).unwrap();
        let mut random = cyrus_game::random::EngineRandom::default();
        let mut finished = false;
        for tick in 0..600 {
            let inputs = ScriptInputs {
                hud: Some(&hud),
                clock: ScriptClock::nominal(1),
                switches: EngineSwitches {
                    sound_reset: Some(false),
                    ..Default::default()
                },
                services: cyrus_script::script::ScriptServices {
                    dialogue_source: Some(&NoLines),
                    ..Default::default()
                },
                animations: Some(AnimationData(&animations)),
                ..Default::default()
            };
            let result = world
                .advance(
                    player,
                    ScriptStage::Animation,
                    inputs,
                    Some(&mut |_, _| Ok(())),
                    Some(&mut random),
                    30,
                )
                .and_then(|()| world.update_shells(inputs, &mut random, &mut |_, _| Ok(()), 30));
            result.unwrap_or_else(|error| panic!("{name} tick {tick}: {error:#}"));
            if let Some(failure) = world.actors().last().and_then(|actor| actor.failure()) {
                panic!("{name} tick {tick}: {failure}");
            }
            if world.running_shells(name) == 0 {
                finished = true;
                break;
            }
        }
        let after = hud.inventory(None).unwrap().counts;
        let changed: Vec<_> = after
            .iter()
            .map(|(id, count)| {
                (
                    u32::from(*id),
                    i64::from(before.get(id).copied().unwrap_or(0)),
                    i64::from(*count),
                )
            })
            .filter(|(_, was, now)| was != now)
            .collect();
        assert_eq!(finished, name != "iflask", "{name}: completion");
        assert_eq!(
            world.actors()[player.index].attributes()[Attribute::Health],
            health,
            "{name}: health"
        );
        let set: Vec<usize> = world
            .flags()
            .iter()
            .enumerate()
            .filter(|(_, value)| **value != 0)
            .map(|(index, _)| index)
            .filter(|index| !BASELINE_FLAGS.contains(index))
            .collect();
        assert_eq!(set, flags, "{name}: flags");
        assert_eq!(changed, counts, "{name}: inventory counts");
        let selected = SELECTED
            .iter()
            .find(|(script, _)| *script == name)
            .map_or(selected_before, |(_, item)| Some(*item));
        assert_eq!(
            hud.inventory(None).unwrap().selected,
            selected,
            "{name}: selected item"
        );
    }
}

/// Item 51 (the flask) starts two instances of its looping script. The first use holds the flask
/// and throws while flag 361 is set; the second use's instance clears the flag and puts the flask
/// away, which also ends the first. Both uses go through the production `UseItem` caller.
#[test]
fn installed_flask_second_use_ends_the_throw_loop() {
    use cyrus_script::script::QuickKeys;
    const FLASK: u16 = 51;
    const THROWING_FLAG: usize = 361;
    let Some((mut scripts, mut animations, mut asset)) = installed() else {
        return;
    };
    // The player's own script establishes the lockout state in a running game; the unused `inouse`
    // item script stands in for it here.
    let lockout = scripts
        .definition
        .functions
        .iter()
        .position(|function| function.name == Native::LockoutPlayer)
        .unwrap();
    scripts
        .actors
        .get_mut("INOUSE")
        .unwrap()
        .program
        .steps
        .get_mut(&0)
        .unwrap()
        .operation = Operation::Call {
        call: Call {
            function_id: lockout as u16,
            function: Native::LockoutPlayer,
            target: Object::Me,
            kind: CallKind::Function,
            arguments: vec![Value::Integer { value: 0 }],
        },
    };
    scripts.content_id = scripts.content_identity().unwrap();
    animations.metadata["script_content_id"] = scripts.content_id.clone().into();
    asset.selected = Some(FLASK);
    asset.inventory.get_mut(&FLASK).unwrap().count = 1;
    let (mut world, player) = world_with_player(&scripts, &animations);
    let hud = ScriptHud::default();
    hud.configure(&asset, &cyrus_game::preferences::Preferences::default());
    let mut random = cyrus_game::random::EngineRandom::default();
    let inputs = ScriptInputs {
        hud: Some(&hud),
        shell_execution: Some(false),
        player: PlayerInputs {
            quick_keys: Some(QuickKeys {
                sword: false,
                health: false,
                use_selected: true,
            }),
            ..Default::default()
        },
        clock: ScriptClock::nominal(1),
        switches: EngineSwitches {
            sound_reset: Some(false),
            ..Default::default()
        },
        services: cyrus_script::script::ScriptServices {
            dialogue_source: Some(&NoLines),
            ..Default::default()
        },
        animations: Some(AnimationData(&animations)),
        ..Default::default()
    };
    let tick = |world: &mut ScriptWorld, random: &mut cyrus_game::random::EngineRandom| {
        world
            .advance(
                player,
                ScriptStage::Animation,
                inputs,
                Some(&mut |_, _| Ok(())),
                Some(&mut *random),
                30,
            )
            .and_then(|()| world.update_shells(inputs, random, &mut |_, _| Ok(()), 30))
            .unwrap();
    };
    world.spawn_shell("inouse").unwrap();
    for _ in 0..4 {
        tick(&mut world, &mut random);
    }
    assert_eq!(
        world.globals_mut().lockout(),
        Some(0),
        "lockout is established"
    );
    world
        .run_quick_keys(inputs, &mut random, &mut |_, _| Ok(()))
        .unwrap();
    for _ in 0..300 {
        tick(&mut world, &mut random);
    }
    // The throw branch needs the script return byte to be one, which only combat message
    // handling sets; nothing in the loop does, so no thrown object is ever created.
    assert!(
        world
            .actors()
            .iter()
            .all(|actor| !matches!(actor.source, ScriptActorSource::Created(_))),
        "the idle throw loop creates no object"
    );
    assert_eq!(world.running_shells("iflask"), 1, "the first use loops");
    assert_eq!(world.flags()[THROWING_FLAG], 1, "the throw flag is set");
    world.globals_mut().end_item_use_attempt();
    world
        .run_quick_keys(inputs, &mut random, &mut |_, _| Ok(()))
        .unwrap();
    assert_eq!(
        world.running_shells("iflask"),
        2,
        "the second instance starts"
    );
    for _ in 0..200 {
        tick(&mut world, &mut random);
    }
    assert_eq!(world.running_shells("iflask"), 0, "both instances end");
    assert_eq!(world.flags()[THROWING_FLAG], 0, "the throw flag is cleared");
    assert_eq!(
        hud.inventory(None).unwrap().counts[&FLASK],
        1,
        "the flask is not consumed"
    );
}
