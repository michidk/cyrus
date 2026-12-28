//! Shared actor host contracts use synthetic scripts and explicit stage timing.
#[path = "it/support/mod.rs"]
mod support;
use cyrus_assets::script::PlacementType;
use cyrus_assets::surface::Surface;
use cyrus_assets::{animation::Animations, script::*};
use cyrus_script::script::CombatMessageCode;
use cyrus_script::script::JumpMotion;
use cyrus_script::script::LivingState;
use cyrus_script::script::MotionDirection;
use cyrus_script::script::ScriptSound;
use cyrus_script::script::{ScriptActorId, ScriptStage, ScriptWorld};
use cyrus_soup::Native;
use cyrus_soup::program::*;
use cyrus_soup::{AnimationGroup, Thread};
use cyrus_soup::{Attribute, Attributes};
use cyrus_world::animation::AnimationSound;
use serde_json::json;
use std::collections::BTreeMap;

fn call(function_id: u16, kind: CallKind, target: Object) -> Operation {
    let (function, arguments) = match function_id {
        1 => (
            Native::PushAnimation,
            vec![Value::Integer { value: 7 }, Value::Integer { value: 1 }],
        ),
        2 => (Native::Wait, vec![Value::Integer { value: 2 }]),
        _ => unreachable!(),
    };
    let local = target == Object::Me;
    let call = Call {
        function_id,
        kind,
        target,
        function,
        arguments,
    };
    if local {
        Operation::Call { call }
    } else {
        Operation::ObjectCall { call }
    }
}
fn flag() -> Operation {
    Operation::Assign {
        destination: Place::Flag { index: 0 },
        formula: Formula {
            first: Value::Integer { value: 9 },
            rest: vec![],
        },
    }
}
fn scripts(operations: Vec<Operation>) -> Scripts {
    let actor = |name: &str, operations: Vec<Operation>| Actor {
        header_index: 0,
        pool_offsets: None,
        code_origin: 0,
        instances: 1,
        namespace: Some(name.into()),
        instance_variables: vec![vec![]],
        location_offsets: vec![],
        attributes: Default::default(),
        combat_taunts: vec![],
        native_hook: None,
        program: Program {
            version: 4,
            entry: 0,
            variables: vec![],
            strings: vec!["OTHER".into()],
            steps: operations
                .into_iter()
                .enumerate()
                .map(|(index, operation)| {
                    (
                        index as u32,
                        Step {
                            next: index as u32 + 1,
                            operation,
                        },
                    )
                })
                .collect(),
        },
    };
    let mut base = support::cache();
    base.updates.ropes_load = None;
    let mut result = Scripts {
        actor_pool_capacity: 10,
        world: 17,
        definition: Definition {
            functions: [
                (Native::NullFunction, 0, CallKind::Function),
                (Native::PushAnimation, 2, CallKind::Task),
                (Native::Wait, 1, CallKind::Task),
            ]
            .into_iter()
            .map(|(name, param_count, kind)| Function {
                name,
                param_count,
                kind,
            })
            .collect(),
            flags: vec![Flag {
                name: "Ready".into(),
                flag_type: "NUMBER".into(),
                initial_value: 0,
            }],
            references: vec![],
            attributes: vec![],
        },
        actors: BTreeMap::from([
            ("ACTOR".into(), actor("ACTOR", operations)),
            (
                "OTHER".into(),
                actor("OTHER", vec![Operation::End { target: 0 }]),
            ),
        ]),
        instances: ["ACTOR", "OTHER"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| Instance {
                object_id: index as u32,
                actor: name.into(),
                object_type: Default::default(),
                active: 0,
                model_name: String::new(),
                model_mode: 0,
                light_intensity: 0,
                light_radius: 0,
                light_rgb: [0; 3],
                texture: 0,
                map_position: [0; 3],
                angles: [0; 3],
            })
            .collect(),
        ..base
    };
    result.actors.get_mut("OTHER").unwrap().code_origin = 100;
    result.content_id = result.content_identity().unwrap();
    result
}
fn animations(scripts: &Scripts, sound: bool) -> Animations {
    let mut commands = vec![
        json!({"opcode":0,"frame_reference":1}),
        json!({"opcode":2,"value":0}),
        json!({"opcode":1}),
    ];
    if sound {
        commands.insert(0, json!({"opcode":4,"sound_param":-17,"volume_shift":-1}));
    }
    Animations {
        version: 2,
        world: scripts.world,
        sections: BTreeMap::new(),
        models: BTreeMap::new(),
        unsupported: BTreeMap::new(),
        metadata: json!({"script_content_id": scripts.content_id, "actors": (["ACTOR", "OTHER"].map(|name| json!({"script_name":name,"animation_groups":[
            {"group_index":1,"anim_type":0,"anim_id":1,"commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]},
            {"group_index":7,"anim_type":0,"anim_id":1,"commands":commands}
        ]})))}),
    }
}
fn stage(world: &mut ScriptWorld, id: ScriptActorId, stage: ScriptStage) {
    world
        .advance(
            id,
            stage,
            cyrus_script::script::ScriptInputs {
                clock: cyrus_script::script::ScriptClock::nominal(1),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
}
const BODY: ScriptStage = ScriptStage::Body(Thread::Main);
const TASKS: ScriptStage = ScriptStage::Tasks;

fn axis_task_scripts(function: Native, axis: i32, delta: i32, duration: i32) -> Scripts {
    let mut data = scripts(vec![
        Operation::Call {
            call: Call {
                function_id: 3,
                kind: CallKind::Task,
                target: Object::Me,
                function,
                arguments: [axis, delta, duration]
                    .map(|value| Value::Integer { value })
                    .to_vec(),
            },
        },
        flag(),
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: function,
        param_count: 3,
        kind: CallKind::Task,
    });
    data.content_id = data.content_identity().unwrap();
    data
}

fn activation_world(function: Native) -> (ScriptWorld, cyrus_script::script::ActivationInputs) {
    activation_world_with_attributes(function, Attributes::default(), Attributes::default())
}

fn activation_world_with_attributes(
    function: Native,
    receiver_attributes: Attributes,
    player_attributes: Attributes,
) -> (ScriptWorld, cyrus_script::script::ActivationInputs) {
    use cyrus_script::script::{ActivationActor, ActivationInputs};
    let mut data = scripts(vec![Operation::End { target: 0 }]);
    for (name, count) in [(function, 1), (Native::Deactivate, 0)] {
        data.definition.functions.push(Function {
            name,
            param_count: count,
            kind: CallKind::Function,
        });
    }
    let mut player = data.actors["OTHER"].clone();
    player.namespace = Some("CYRUS".into());
    player.code_origin = 200;
    player.attributes = player_attributes;
    data.actors.insert("CYRUS".into(), player);
    data.actors.get_mut("OTHER").unwrap().attributes = receiver_attributes;
    for name in ["ACTOR", "OTHER"] {
        let actor = data.actors.get_mut(name).unwrap();
        if name == "OTHER" {
            actor.program.strings[0] = "ACTOR".into();
        }
        actor.program.steps = [
            Operation::Assign {
                destination: Place::Flag { index: 0 },
                formula: Formula {
                    first: Value::Call {
                        call: Box::new(Call {
                            function_id: 3,
                            kind: CallKind::Function,
                            target: Object::Named { string: 0 },
                            function,
                            arguments: vec![Value::Integer {
                                value: i32::from_le_bytes(*b"#OPN"),
                            }],
                        }),
                    },
                    rest: vec![],
                },
            },
            Operation::End { target: 0 },
        ]
        .into_iter()
        .enumerate()
        .map(|(index, operation)| {
            (
                index as u32,
                Step {
                    next: index as u32 + 1,
                    operation,
                },
            )
        })
        .collect();
        actor.program.entry = 2;
        actor.program.steps.insert(
            2,
            Step {
                next: 3,
                operation: Operation::Call {
                    call: Call {
                        function_id: 4,
                        kind: CallKind::Function,
                        target: Object::Me,
                        function: Native::Deactivate,
                        arguments: vec![],
                    },
                },
            },
        );
        actor.program.steps.insert(
            3,
            Step {
                next: 4,
                operation: Operation::End { target: 2 },
            },
        );
    }
    data.content_id = data.content_identity().unwrap();
    let world = ScriptWorld::prepare(&data, 7).unwrap();
    let actor = ActivationActor {
        state: LivingState::ORDINARY,
        on_rope: false,
        water_state: Surface::UNKNOWN,
        torch_burning: 0,
        weapon_assigned: false,
        weapon_drawn: false,
        animation: Some(cyrus_script::script::ActivationAnimation {
            group: Some(AnimationGroup::PANIC),
        }),
    };
    let inputs = ActivationInputs {
        player: world.id(2).unwrap(),
        actors: (0..3).map(|index| (index, actor)).collect(),
        labels: BTreeMap::from([("#opn".into(), "Open".into())]),
        lockout: 0,
        dialogue_open: false,
        lineup_result: 0,
        use_held: true,
        item_system_ready: true,
        shell_execution: false,
        render_disabled: false,
    };
    (world, inputs)
}

fn activate_world(world: &mut ScriptWorld, inputs: &cyrus_script::script::ActivationInputs) {
    world
        .advance(
            world.id(0).unwrap(),
            ScriptStage::Body(Thread::Interrupt),
            cyrus_script::script::ScriptInputs {
                activation: Some(inputs),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
}

fn lockout_data(value: i32, activate: bool) -> Scripts {
    let mut data = scripts(vec![Operation::End { target: 0 }]);
    data.definition.functions.extend([
        Function {
            name: Native::LockoutPlayer,
            param_count: 1,
            kind: CallKind::Function,
        },
        Function {
            name: Native::Activate,
            param_count: 1,
            kind: CallKind::Function,
        },
    ]);
    let mut player = data.actors["OTHER"].clone();
    player.namespace = Some("CYRUS".into());
    player.code_origin = 200;
    player.attributes[Attribute::LockPos] = 7;
    data.actors.insert("CYRUS".into(), player);
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::LockPos] = 8;
    data.actors.get_mut("OTHER").unwrap().attributes[Attribute::LockPos] = 9;
    let native_call = |function_id, function: Native, value| Call {
        function_id,
        function,
        kind: CallKind::Function,
        target: Object::Me,
        arguments: vec![Value::Integer { value }],
    };
    let mut operations = vec![Operation::Assign {
        destination: Place::Flag { index: 0 },
        formula: Formula {
            first: Value::Call {
                call: Box::new(native_call(3, Native::LockoutPlayer, value)),
            },
            rest: vec![],
        },
    }];
    if activate {
        operations.push(Operation::Call {
            call: native_call(4, Native::Activate, i32::from_le_bytes(*b"#OPN")),
        });
    }
    operations.push(Operation::End { target: 0 });
    data.actors.get_mut("ACTOR").unwrap().program.steps = operations
        .into_iter()
        .enumerate()
        .map(|(index, operation)| {
            (
                index as u32,
                Step {
                    next: index as u32 + 1,
                    operation,
                },
            )
        })
        .collect();
    let mut excluded = data.instances[1].clone();
    excluded.object_id = 2;
    excluded.object_type = PlacementType::SCRIPT_ONLY;
    data.instances.push(excluded);
    data.content_id = data.content_identity().unwrap();
    data
}

fn lockout_world(value: i32, activate: bool) -> ScriptWorld {
    ScriptWorld::prepare(&lockout_data(value, activate), 7).unwrap()
}

fn location_task_scripts(selector: i32, duration: i32) -> Scripts {
    let mut data = scripts(vec![
        Operation::Call {
            call: Call {
                function_id: 3,
                kind: CallKind::Task,
                target: Object::Me,
                function: Native::MoveToLocation,
                arguments: [selector, duration]
                    .map(|value| Value::Integer { value })
                    .to_vec(),
            },
        },
        flag(),
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::MoveToLocation,
        param_count: 2,
        kind: CallKind::Task,
    });
    data.actors.get_mut("ACTOR").unwrap().location_offsets = vec![[1024, 0, 0]];
    data.content_id = data.content_identity().unwrap();
    data
}

fn hud_asset() -> cyrus_assets::hud::HudAsset {
    cyrus_assets::hud::HudAsset {
        labels: [
            ("TEST".into(), "A new journal entry.".into()),
            ("EMPT".into(), String::new()),
        ]
        .into(),
        images: vec![],
        candle_mode: 0,
        candle: [0; 2],
        candle_size: [0; 2],
        pickup: [0; 2],
        prompt: [0; 2],
        override_ticks: 0,
        compass: [0; 2],
        compass_size: [0; 2],
        world_compass: BTreeMap::new(),
        powerup_slots: [[0; 2]; 2],
        powerup_sizes: vec![[1; 2]; 3],
        logbook: [0; 2],
        logbook_size: [0; 2],
        walk_mode: false,
        auto_defend: false,
        notices: Default::default(),
        inventory: BTreeMap::new(),
        start_items: vec![],
        items: vec![],
        selected: None,
        bindings: [0; 15],
        font: Default::default(),
        text_style: [0; 2].into(),
        player_text_style: [0; 2].into(),
        used_text_style: [0; 2].into(),
        torch_time: None,
        inventory_screen: Default::default(),
        island_map: Default::default(),
    }
}
struct LogStore {
    load: Option<String>,
    fail_save: bool,
    writes: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}
impl cyrus_game::preferences::PreferenceStore for LogStore {
    fn load(&self, _: cyrus_game::preferences::PreferenceKey) -> anyhow::Result<Option<String>> {
        Ok(self.load.clone())
    }
    fn save(&self, _: cyrus_game::preferences::PreferenceKey, text: &str) -> anyhow::Result<()> {
        anyhow::ensure!(!self.fail_save, "disk full");
        self.writes.lock().unwrap().push(text.into());
        Ok(())
    }
}
fn hud_call(
    hud: Option<&cyrus_script::script::ScriptHud>,
    function: Native,
    arguments: &[i32],
) -> anyhow::Result<i32> {
    let mut data = scripts(vec![
        Operation::Assign {
            destination: Place::Local { index: 0 },
            formula: Formula {
                first: Value::Call {
                    call: Box::new(Call {
                        function_id: 3,
                        kind: CallKind::Function,
                        target: Object::Me,
                        function,
                        arguments: arguments
                            .iter()
                            .map(|value| Value::Integer { value: *value })
                            .collect(),
                    }),
                },
                rest: vec![],
            },
        },
        Operation::End { target: 0 },
    ]);
    let actor = data.actors.get_mut("ACTOR").unwrap();
    actor.program.variables = vec![0];
    actor.instance_variables = vec![vec![0]];
    data.definition.functions.push(Function {
        name: function,
        param_count: arguments.len().try_into().unwrap(),
        kind: CallKind::Function,
    });
    data.content_id = data.content_identity()?;
    let mut world = ScriptWorld::prepare(&data, 1)?;
    world.advance(
        world.id(0).unwrap(),
        BODY,
        cyrus_script::script::ScriptInputs {
            hud,
            ..Default::default()
        },
        None,
        None,
        30,
    )?;
    anyhow::ensure!(
        world.actors()[0].failure().is_none(),
        "{:?}",
        world.actors()[0].failure()
    );
    world.actors()[0].runtime().unwrap().variables()[0].integer()
}

fn hud_calls(
    hud: &cyrus_script::script::ScriptHud,
    calls: &[(Native, &[i32])],
) -> anyhow::Result<i32> {
    let mut operations = vec![];
    let mut functions = vec![];
    for (index, (function, arguments)) in calls.iter().enumerate() {
        operations.push(Operation::Assign {
            destination: Place::Local { index: 0 },
            formula: Formula {
                first: Value::Call {
                    call: Box::new(Call {
                        function_id: 3 + index as u16,
                        kind: CallKind::Function,
                        target: Object::Me,
                        function: *function,
                        arguments: arguments
                            .iter()
                            .map(|value| Value::Integer { value: *value })
                            .collect(),
                    }),
                },
                rest: vec![],
            },
        });
        functions.push(Function {
            name: *function,
            param_count: arguments.len().try_into().unwrap(),
            kind: CallKind::Function,
        });
    }
    operations.push(Operation::End { target: 0 });
    let mut data = scripts(operations);
    let actor = data.actors.get_mut("ACTOR").unwrap();
    actor.program.variables = vec![0];
    actor.instance_variables = vec![vec![0]];
    data.definition.functions.extend(functions);
    data.content_id = data.content_identity()?;
    let mut world = ScriptWorld::prepare(&data, 1)?;
    world.advance(
        world.id(0).unwrap(),
        BODY,
        cyrus_script::script::ScriptInputs {
            hud: Some(hud),
            ..Default::default()
        },
        None,
        None,
        30,
    )?;
    anyhow::ensure!(
        world.actors()[0].failure().is_none(),
        "{:?}",
        world.actors()[0].failure()
    );
    world.actors()[0].runtime().unwrap().variables()[0].integer()
}

fn inventory_fixture(counts: &[(u16, u32)]) -> cyrus_assets::hud::HudAsset {
    let mut asset = hud_asset();
    asset.inventory = counts
        .iter()
        .map(|&(id, count)| {
            (
                id,
                cyrus_assets::hud::InventoryItem {
                    count,
                    total: 100,
                    player_max: 100,
                    ..Default::default()
                },
            )
        })
        .collect();
    asset
}

fn hand_item_world(item: i32, holding: u8) -> ScriptWorld {
    let mut data = scripts(vec![
        Operation::Assign {
            destination: Place::Flag { index: 0 },
            formula: Formula {
                first: Value::Call {
                    call: Box::new(Call {
                        function_id: 3,
                        kind: CallKind::Function,
                        target: Object::Named { string: 0 },
                        function: Native::HandItem,
                        arguments: vec![Value::Integer { value: item }],
                    }),
                },
                rest: vec![],
            },
        },
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::HandItem,
        param_count: 1,
        kind: CallKind::Function,
    });
    data.actors.get_mut("OTHER").unwrap().attributes[Attribute::HoldingWeapon] = holding;
    data.content_id = data.content_identity().unwrap();
    ScriptWorld::prepare(&data, 7).unwrap()
}

fn ordinary_activation_fixture(
    function: Native,
    initialize: bool,
) -> (ScriptWorld, cyrus_script::script::ScriptHud) {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::ScriptHud;
    let (world, inspection) = activation_world(function);
    let mut animation = animations(&scripts(vec![Operation::End { target: 0 }]), false);
    animation.metadata["script_content_id"] = world.inspect(0, 0)["content_id"].clone();
    animation.metadata["actors"] = json!([{"script_name":"CYRUS", "animation_groups":[{
        "group_index":0,"anim_type":0,"anim_id":1,"commands":[
            {"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]}]}]);
    let mut asset = hud_asset();
    asset.labels.insert("#opn".into(), "Installed open".into());
    let hud = ScriptHud::default();
    hud.configure(&asset, &Preferences::default());
    let mut session = cyrus_script::script::ScriptActors::default();
    session.current = Some(world);
    session.begin_new_game();
    let mut world = session.current.take().unwrap();
    if initialize {
        world
            .initialize_player_animation(inspection.player, &animation, 0, &mut |_| Ok(()))
            .unwrap();
    }
    (world, hud)
}

/// A receiver displaced by `offset` from its start, whose `FaceLocation(location, deadline)` task
/// runs with the shared tick counter `tick` on its first invocation and one more on each later one.
fn face_location_world(
    heading: i32,
    offset: [i32; 3],
    location: i32,
    deadline: i32,
) -> (ScriptWorld, cyrus_script::script::ScriptActorId) {
    let mut data = scripts(vec![
        Operation::Call {
            call: Call {
                function_id: 4,
                kind: CallKind::Function,
                target: Object::Me,
                function: Native::SetPosition,
                arguments: offset.map(|value| Value::Integer { value }).to_vec(),
            },
        },
        Operation::Call {
            call: Call {
                function_id: 3,
                kind: CallKind::Task,
                target: Object::Me,
                function: Native::FaceLocation,
                arguments: vec![
                    Value::Integer { value: location },
                    Value::Integer { value: deadline },
                ],
            },
        },
        flag(),
        Operation::End { target: 0 },
    ]);
    for (name, param_count, kind) in [
        (Native::FaceLocation, 2, CallKind::Task),
        (Native::SetPosition, 3, CallKind::Function),
    ] {
        data.definition.functions.push(Function {
            name,
            param_count,
            kind,
        });
    }
    data.instances[0].angles[1] = heading as u32;
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    // The offsets are relative to the start, which the first step's `SetPosition` receives raw.
    let home = world.spatial(id).unwrap().local.position;
    let target = [0, 1, 2].map(|axis| home[axis] + offset[axis]);
    let Operation::Call { call } = &mut data
        .actors
        .get_mut("ACTOR")
        .unwrap()
        .program
        .steps
        .get_mut(&0)
        .unwrap()
        .operation
    else {
        unreachable!()
    };
    call.arguments = target.map(|value| Value::Integer { value }).to_vec();
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    (world, id)
}

fn play_animation_scripts(arguments: [i32; 2]) -> Scripts {
    let mut data = scripts(vec![
        Operation::Call {
            call: Call {
                function_id: 3,
                kind: CallKind::Function,
                target: Object::Me,
                function: Native::PlayAnimation,
                arguments: arguments.map(|value| Value::Integer { value }).to_vec(),
            },
        },
        flag(),
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::PlayAnimation,
        param_count: 2,
        kind: CallKind::Function,
    });
    data.content_id = data.content_identity().unwrap();
    data
}

fn move_backward_scripts(step: u8) -> Scripts {
    let mut data = scripts(vec![
        Operation::Call {
            call: Call {
                function_id: 3,
                kind: CallKind::Task,
                target: Object::Me,
                function: Native::MoveBackward,
                arguments: vec![Value::Integer { value: 4 }],
            },
        },
        flag(),
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::MoveBackward,
        param_count: 1,
        kind: CallKind::Task,
    });
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::BackwardSpeed] = step;
    data.content_id = data.content_identity().unwrap();
    data
}

fn locomotion_stage(
    world: &mut ScriptWorld,
    id: ScriptActorId,
    stage: ScriptStage,
    hud: &cyrus_script::script::ScriptHud,
) {
    world
        .advance(
            id,
            stage,
            cyrus_script::script::ScriptInputs {
                clock: cyrus_script::script::ScriptClock::nominal(1),
                hud: Some(hud),
                shell_execution: Some(false),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap();
}

fn locomotion_hud() -> cyrus_script::script::ScriptHud {
    let hud = cyrus_script::script::ScriptHud::default();
    hud.configure(
        &inventory_fixture(&[(1, 1)]),
        &cyrus_game::preferences::Preferences::default(),
    );
    hud
}

fn move_backward_animations(data: &Scripts, groups: &[u16]) -> Animations {
    let mut animation = animations(data, false);
    animation.metadata["actors"][0]["animation_groups"] = serde_json::Value::Array(
        groups
            .iter()
            .map(|group| {
                json!({"group_index":group,"anim_type":0,"anim_id":1,
                    "commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]})
            })
            .collect(),
    );
    animation
}

fn strafe_world(name: Native, step: u8) -> (ScriptWorld, ScriptActorId) {
    let mut data = move_backward_scripts(8);
    for entry in data
        .actors
        .get_mut("ACTOR")
        .unwrap()
        .program
        .steps
        .values_mut()
    {
        if let Operation::Call { call } = &mut entry.operation {
            call.function = name;
        }
    }
    data.definition.functions.last_mut().unwrap().name = name;
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::SideSpeed] = step;
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    let group = if name == Native::MoveLeft { 24 } else { 26 };
    world
        .bind_animation(
            id,
            &move_backward_animations(&data, &[0, group]),
            AnimationGroup::PANIC,
        )
        .unwrap();
    (world, id)
}

fn strafe_stage(
    world: &mut ScriptWorld,
    id: ScriptActorId,
    stage: ScriptStage,
    hud: &cyrus_script::script::ScriptHud,
    clear: Option<bool>,
) -> anyhow::Result<()> {
    world.advance(
        id,
        stage,
        cyrus_script::script::ScriptInputs {
            clock: cyrus_script::script::ScriptClock::nominal(1),
            hud: Some(hud),
            shell_execution: Some(false),
            sampled_locomotion: cyrus_script::script::SampledLocomotion {
                lateral_step_clear: clear,
                ..Default::default()
            },
            ..Default::default()
        },
        None,
        None,
        30,
    )
}

fn move_forward_world(step: u8) -> (ScriptWorld, ScriptActorId, Scripts) {
    let mut data = move_backward_scripts(0);
    for step_entry in data
        .actors
        .get_mut("ACTOR")
        .unwrap()
        .program
        .steps
        .values_mut()
    {
        if let Operation::Call { call } = &mut step_entry.operation {
            call.function = Native::MoveForward;
        }
    }
    data.definition.functions.last_mut().unwrap().name = Native::MoveForward;
    // Collision attribute bits make the step check need an input.
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::Collide] = 1;
    data.actors.get_mut("ACTOR").unwrap().attributes[Attribute::ForwardSpeed] = step;
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(
            id,
            &move_backward_animations(&data, &[0, 18]),
            AnimationGroup::PANIC,
        )
        .unwrap();
    (world, id, data)
}

fn forward_stage(
    world: &mut ScriptWorld,
    id: ScriptActorId,
    stage: ScriptStage,
    hud: &cyrus_script::script::ScriptHud,
    clear: Option<bool>,
) -> anyhow::Result<()> {
    world.advance(
        id,
        stage,
        cyrus_script::script::ScriptInputs {
            clock: cyrus_script::script::ScriptClock::nominal(1),
            hud: Some(hud),
            shell_execution: Some(false),
            sampled_locomotion: cyrus_script::script::SampledLocomotion {
                forward_step_clear: clear,
                ..Default::default()
            },
            ..Default::default()
        },
        None,
        None,
        30,
    )
}

fn counter_animations(data: &Scripts) -> Animations {
    let mut animation = move_backward_animations(data, &[0, 19]);
    animation.metadata["actors"][1]["animation_groups"] =
        animation.metadata["actors"][0]["animation_groups"].clone();
    for actor in animation.metadata["actors"].as_array_mut().unwrap() {
        actor["raan_entries"] = json!([{"frame_count":1,"file_path":"TEST.3D"}]);
    }
    animation.metadata["mpob_objects"] = json!([
        {"script_name":"ACTOR"}, {"script_name":"OTHER"}
    ]);
    animation.models.insert(
        "TEST".into(),
        cyrus_assets::animation::AnimationModel {
            radius: Some(1.0),
            base_positions: vec![],
            base_normals: vec![],
            faces: vec![],
            corner_normals: vec![],
            encoding: "static_3d".into(),
            positions: vec![vec![]],
            normals: vec![vec![]],
        },
    );
    animation
}

fn walk_forward_world(surface: u8, bypass: bool) -> (ScriptWorld, ScriptActorId) {
    walk_forward_world_with(surface, bypass, u8::from(!bypass))
}

fn walk_forward_world_with(
    surface: u8,
    bypass: bool,
    collision_attribute: u8,
) -> (ScriptWorld, ScriptActorId) {
    let mut data = move_backward_scripts(0);
    let actor = data.actors.get_mut("ACTOR").unwrap();
    actor.attributes[Attribute::Collide] = collision_attribute;
    for step in actor.program.steps.values_mut() {
        if let Operation::Call { call } = &mut step.operation {
            call.function = Native::WalkForward;
        }
    }
    data.definition.functions.last_mut().unwrap().name = Native::WalkForward;
    if bypass {
        actor.attributes[Attribute::ForwardWalk] = 8;
        actor.attributes[Attribute::StepType] = 1;
        actor.program.steps = std::mem::take(&mut actor.program.steps)
            .into_iter()
            .map(|(index, mut step)| {
                step.next += 1;
                (index + 1, step)
            })
            .collect();
        actor.program.steps.insert(
            0,
            cyrus_soup::program::Step {
                next: 1,
                operation: Operation::Call {
                    call: Call {
                        function_id: 4,
                        kind: CallKind::Function,
                        target: Object::Me,
                        function: Native::SetAiType,
                        arguments: vec![Value::Integer { value: 7 }],
                    },
                },
            },
        );
        data.definition.functions.push(Function {
            name: Native::SetAiType,
            param_count: 1,
            kind: CallKind::Function,
        });
        data.updates.animation_system = false;
    }
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 1).unwrap();
    world.prepare_spatial().unwrap();
    let id = world.id(0).unwrap();
    world
        .bind_animation(
            id,
            &move_backward_animations(&data, &[0, 20]),
            AnimationGroup::PANIC,
        )
        .unwrap();
    world
        .set_actor_surface(id, Surface::from_byte(surface))
        .unwrap();
    (world, id)
}

fn overlapping_pickup_sources() -> (Scripts, Animations, cyrus_assets::hud::HudAsset) {
    let mut source = scripts(vec![Operation::End { target: 0 }]);
    for (name, param_count) in [
        (Native::Activate, 1),
        (Native::AddItem, 2),
        (Native::KillMe, 0),
    ] {
        source.definition.functions.push(Function {
            name,
            param_count,
            kind: CallKind::Function,
        });
    }
    let native = |function_id, function, values: &[i32]| Call {
        function_id,
        function,
        target: Object::Me,
        kind: CallKind::Function,
        arguments: values
            .iter()
            .map(|&value| Value::Integer { value })
            .collect(),
    };
    for name in ["ACTOR", "OTHER"] {
        let actor = source.actors.get_mut(name).unwrap();
        actor.program.variables = vec![0];
        actor.instance_variables = vec![vec![0]];
        let operations = [
            Operation::Assign {
                destination: Place::Local { index: 0 },
                formula: Formula {
                    first: Value::Call {
                        call: Box::new(native(
                            3,
                            Native::Activate,
                            &[i32::from_le_bytes(*b"#OPN")],
                        )),
                    },
                    rest: vec![],
                },
            },
            Operation::If {
                conditions: vec![Condition {
                    lhs: Value::Read {
                        place: Place::Local { index: 0 },
                    },
                    comparison: 0,
                    rhs: Value::Integer { value: 1 },
                    conjunction: 0,
                }],
                target: 6,
            },
            Operation::Yield,
            Operation::Call {
                call: native(4, Native::AddItem, &[4, 1]),
            },
            Operation::Call {
                call: native(5, Native::KillMe, &[]),
            },
            Operation::End { target: 0 },
            Operation::End { target: 0 },
        ];
        actor.program.steps = operations
            .into_iter()
            .enumerate()
            .map(|(index, operation)| {
                (
                    index as u32,
                    Step {
                        next: index as u32 + 1,
                        operation,
                    },
                )
            })
            .collect();
    }
    let mut player = source.actors["OTHER"].clone();
    player.namespace = Some("CYRUS".into());
    player.code_origin = 200;
    player.program.steps = BTreeMap::from([(
        0,
        Step {
            next: 1,
            operation: Operation::End { target: 0 },
        },
    )]);
    source.actors.insert("CYRUS".into(), player);
    source.content_id = source.content_identity().unwrap();
    let mut data = animations(&source, false);
    data.metadata["actors"].as_array_mut().unwrap().push(
        json!({"script_name":"CYRUS", "animation_groups":[{
            "group_index":0,"anim_type":0,"anim_id":1,"commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]
        }]}),
    );
    data.metadata["actors"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["raan_entries"] = json!([{"frame_count":1,"file_path":"TEST.3D"}]);
    data.models.insert(
        "TEST".into(),
        cyrus_assets::animation::AnimationModel {
            radius: Some(1.0),
            base_positions: vec![],
            base_normals: vec![],
            faces: vec![],
            corner_normals: vec![],
            encoding: "static_3d".into(),
            positions: vec![vec![]],
            normals: vec![vec![]],
        },
    );
    let mut asset = inventory_fixture(&[(4, 0)]);
    asset.labels.insert("#opn".into(), "Pick up".into());
    (source, data, asset)
}

#[path = "script_animation_host/activation.rs"]
mod activation;
#[path = "script_animation_host/facing_and_animation.rs"]
mod facing_and_animation;
#[path = "script_animation_host/hud.rs"]
mod hud;
#[path = "script_animation_host/inventory.rs"]
mod inventory;
#[path = "script_animation_host/lockout_and_location.rs"]
mod lockout_and_location;
#[path = "script_animation_host/locomotion.rs"]
mod locomotion;
#[path = "script_animation_host/pickup.rs"]
mod pickup;
#[path = "script_animation_host/playback.rs"]
mod playback;
#[path = "script_animation_host/rotation.rs"]
mod rotation;
#[path = "script_animation_host/sound.rs"]
mod sound;
#[path = "script_animation_host/weapons.rs"]
mod weapons;
#[path = "script_animation_host/world_state.rs"]
mod world_state;
