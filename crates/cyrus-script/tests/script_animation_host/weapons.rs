//! Weapons contracts.
use super::*;

#[test]
fn disabled_animation_system_keeps_standalone_roles_unposed() {
    for enabled in [false, true] {
        let mut data = scripts(vec![Operation::End { target: 0 }]);
        data.updates.animation_system = enabled;
        for name in ["CYRUS", "GREMLIN"] {
            let mut role = data.actors["OTHER"].clone();
            role.namespace = Some(name.into());
            data.actors.insert(name.into(), role);
        }
        data.content_id = data.content_identity().unwrap();
        let mut animation = animations(&data, false);
        animation.metadata["actors"] = json!(["CYRUS", "GREMLIN"].map(|name| json!({
            "script_name":name,"animation_groups":[{"group_index":0,"anim_type":0,"anim_id":1,
                "commands":[{"opcode":4,"sound_param":9,"volume_shift":0},
                    {"opcode":0,"frame_reference":3},{"opcode":0,"frame_reference":4},{"opcode":2,"value":0}]}]
        })));
        let mut world = ScriptWorld::prepare(&data, 7).unwrap();
        let mut sounds = Vec::new();
        for index in [2, 3] {
            let id = world.id(index).unwrap();
            world
                .initialize_player_animation(id, &animation, 1, &mut |sound| {
                    sounds.push(sound);
                    Ok(())
                })
                .unwrap();
            assert!(world.actors()[index].animation_initialized());
            assert_eq!(world.animation_frame(id).unwrap(), enabled.then_some(3));
            assert_eq!(
                world.actors()[index].control_state().unwrap().hidden,
                index == 3
            );
        }
        assert_eq!(sounds.len(), if enabled { 2 } else { 0 });
    }
}

#[test]
fn standalone_role_initialization_owns_combat_and_rejects_repeated_or_failed_entry() {
    for combat in [false, true] {
        let mut data = scripts(vec![Operation::End { target: 0 }]);
        for (name, origin) in [("CYRUS", 200), ("GREMLIN", 300)] {
            let mut role = data.actors["OTHER"].clone();
            role.namespace = Some(name.into());
            role.code_origin = origin;
            role.attributes[Attribute::Combat] = u8::from(combat);
            data.actors.insert(name.into(), role);
        }
        data.content_id = data.content_identity().unwrap();
        let mut animation = animations(&data, false);
        animation.metadata["actors"] = json!(["CYRUS", "GREMLIN"].map(|name| json!({
            "script_name":name,"animation_groups":[{"group_index":0,"anim_type":0,"anim_id":1,
                "commands":[{"opcode":4,"sound_param":9,"volume_shift":0},
                    {"opcode":0,"frame_reference":3},{"opcode":0,"frame_reference":4},{"opcode":2,"value":0}]}]
        })));
        let mut world = ScriptWorld::prepare(&data, 7).unwrap();
        assert!(
            world
                .globals_mut()
                .begin_player_controller(1, JumpMotion::NONE, JumpMotion::NONE)
                .is_err()
        );
        let mut sounds = Vec::new();
        for index in [2, 3] {
            let id = world.id(index).unwrap();
            world
                .initialize_player_animation(id, &animation, 1, &mut |sound| {
                    sounds.push(sound);
                    Ok(())
                })
                .unwrap();
            assert_eq!(world.globals().lockout(), None);
            let error = world
                .globals_mut()
                .begin_player_controller(u32::MAX, JumpMotion::NONE, JumpMotion::NONE)
                .unwrap_err();
            assert!(error.to_string().contains("lockout unavailable"));
            assert_eq!(world.animation_frame(id).unwrap(), Some(3));
            assert_eq!(world.actor_surface(id).unwrap(), Surface::UNKNOWN);
            let control = world.actors()[index].control_state().unwrap();
            assert_eq!(control.combat.is_some(), combat);
            assert_eq!(control.combat_death_default, combat.then_some(0));
            assert_eq!(control.hidden, index == 3);
            assert!(!control.object_update_excluded);
            assert!(
                world
                    .initialize_player_animation(id, &animation, 1, &mut |_| panic!(
                        "replayed entry"
                    ))
                    .is_err()
            );
        }
        assert_eq!(sounds.len(), 2);
        let mut failed = ScriptWorld::prepare(&data, 8).unwrap();
        let id = failed.id(2).unwrap();
        let error = failed
            .initialize_player_animation(id, &animation, 1, &mut |_| {
                anyhow::bail!("sample unavailable")
            })
            .unwrap_err();
        assert!(format!("{error:#}").contains("sample unavailable"));
        assert!(
            failed.actors()[2]
                .animation_failure()
                .unwrap()
                .contains("sample unavailable")
        );
        assert!(
            failed
                .initialize_player_animation(id, &animation, 1, &mut |_| panic!(
                    "retried failed sound"
                ))
                .is_err()
        );
    }
}

#[test]
fn ordinary_weapon_default_uses_shared_inventory_readiness() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{OrdinaryInputs, ScriptHud, ScriptInputs};
    for (ready, expected) in [(false, 1), (true, 8)] {
        let mut source = scripts(vec![Operation::End { target: 0 }]);
        for placement in &mut source.instances {
            placement.object_type = PlacementType::MODEL;
            placement.active = 1;
        }
        for actor in source.actors.values_mut() {
            actor.attributes[Attribute::PanicGroup] = 1;
        }
        source.content_id = source.content_identity().unwrap();
        let mut data = animations(&source, false);
        for actor in data.metadata["actors"].as_array_mut().unwrap() {
            actor["animation_groups"] = json!([1, 8, 91].map(|group| json!({
                "group_index":group,"anim_type":0,"anim_id":1,
                "commands":[{"opcode":0,"frame_reference":group},{"opcode":2,"value":0}]
            })));
        }
        let mut world = ScriptWorld::prepare(&source, 1).unwrap();
        for index in 0..2 {
            let id = world.id(index).unwrap();
            world
                .bind_animation(id, &data, AnimationGroup::DRAW_SWORD)
                .unwrap();
            stage(&mut world, id, ScriptStage::Animation);
        }
        let hud = ScriptHud::default();
        if ready {
            hud.configure(&hud_asset(), &Preferences::default());
        }
        world
            .update_ordinary(
                &data,
                [0; 2],
                OrdinaryInputs {
                    scripts: ScriptInputs {
                        hud: Some(&hud),
                        nominal_ticks: Some(1),
                        frame_scale: Some(256),
                        ..Default::default()
                    },
                    scene: None,
                },
                &mut cyrus_game::random::EngineRandom::default(),
                &mut |_, _| Ok(()),
                100,
            )
            .unwrap();
        for index in 0..2 {
            assert!(
                world.actors()[index].failure().is_none(),
                "{:?}",
                world.actors()[index].failure()
            );
            assert_eq!(
                world.animation_frame(world.id(index).unwrap()).unwrap(),
                Some(expected)
            );
        }
    }
}

#[test]
fn routed_check_player_weapon_validates_the_selected_players_item_not_the_receivers() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{ScriptHud, ScriptInputs};
    // (animation bound, shell execution, item is a weapon, count, assigned item, expected item)
    for (bound, shell, weapon, count, assigned, expected) in [
        (true, false, true, 1, 1, 1),
        (true, false, true, 0, 1, 0),
        (true, false, false, 1, 1, 0),
        (false, false, true, 1, 1, 0),
        (true, true, true, 1, 1, 0),
        (true, false, true, 1, 0, 0),
    ] {
        let mut data = scripts(vec![
            Operation::Assign {
                destination: Place::Flag { index: 0 },
                formula: Formula {
                    first: Value::Call {
                        call: Box::new(Call {
                            function_id: 3,
                            kind: CallKind::Function,
                            target: Object::Named { string: 0 },
                            function: Native::CheckPlayerWeapon,
                            arguments: vec![],
                        }),
                    },
                    rest: vec![],
                },
            },
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name: Native::CheckPlayerWeapon,
            param_count: 0,
            kind: CallKind::Function,
        });
        let mut player = data.actors["OTHER"].clone();
        player.namespace = Some("CYRUS".into());
        player.code_origin = 200;
        player.attributes[Attribute::Weapon] = assigned;
        data.actors.insert("CYRUS".into(), player);
        // The named receiver keeps its own assignment: the native acts on the selected player.
        data.actors.get_mut("OTHER").unwrap().attributes[Attribute::Weapon] = 7;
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
        let hud = ScriptHud::default();
        hud.configure(&asset, &Preferences::default());
        let mut record = |_, _| Ok(());
        world
            .advance(
                world.id(0).unwrap(),
                BODY,
                ScriptInputs {
                    hud: Some(&hud),
                    shell_execution: Some(shell),
                    nominal_ticks: Some(1),
                    frame_scale: Some(256),
                    ..Default::default()
                },
                Some(&mut record),
                None,
                30,
            )
            .unwrap();
        let context = format!(
            "bound {bound}, shell {shell}, weapon {weapon}, count {count}, assigned {assigned}"
        );
        assert!(world.actors()[0].failure().is_none(), "{context}");
        assert_eq!(
            world.actors()[selected.index].attributes()[Attribute::Weapon],
            expected,
            "{context}"
        );
        assert_eq!(
            world.actors()[1].attributes()[Attribute::Weapon],
            7,
            "{context}"
        );
        assert_eq!(world.flags(), [0], "{context}");
    }
}

#[test]
fn routed_weapon_queries_use_receiver_animation_and_preserve_early_holding_attribute() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{ScriptHud, ScriptInputs};
    for (name, attribute, group, hud_ready, shell, expected) in [
        (Native::IsHoldingWeapon, 1, None, false, None, 1),
        (Native::IsHoldingWeapon, 0, Some(1), true, Some(false), 0),
        (Native::IsDrawingSword, 0, Some(91), true, Some(false), 1),
        (Native::IsDrawingSword, 0, Some(91), true, Some(true), 0),
        (Native::IsSheathingSword, 0, Some(129), true, Some(false), 1),
        (Native::IsSheathingSword, 0, Some(91), true, Some(false), 0),
        (Native::IsDrawingSword, 1, None, true, None, 0),
        (
            Native::IsDrawingOrSheathing,
            0,
            Some(91),
            true,
            Some(false),
            1,
        ),
        (
            Native::IsDrawingOrSheathing,
            0,
            Some(129),
            true,
            Some(false),
            1,
        ),
        (
            Native::IsDrawingOrSheathing,
            0,
            Some(1),
            true,
            Some(false),
            0,
        ),
    ] {
        let mut data = scripts(vec![
            Operation::Assign {
                destination: Place::Flag { index: 0 },
                formula: Formula {
                    first: Value::Call {
                        call: Box::new(Call {
                            function_id: 3,
                            kind: CallKind::Function,
                            target: Object::Named { string: 0 },
                            function: name,
                            arguments: vec![],
                        }),
                    },
                    rest: vec![],
                },
            },
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name,
            param_count: 0,
            kind: CallKind::Function,
        });
        data.actors.get_mut("OTHER").unwrap().attributes[Attribute::HoldingWeapon] = attribute;
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 7).unwrap();
        if let Some(group) = group {
            let mut animation = animations(&data, false);
            animation.metadata["actors"][1]["animation_groups"] = json!([{
                "group_index":group,"anim_type":0,"anim_id":1,
                "commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]
            }]);
            let receiver = world.id(1).unwrap();
            world
                .bind_animation(receiver, &animation, AnimationGroup::from_index(group))
                .unwrap();
            stage(&mut world, receiver, ScriptStage::Animation);
        }
        let hud = ScriptHud::default();
        hud.configure(&inventory_fixture(&[(1, 1)]), &Preferences::default());
        let before = world.actors()[1].attributes().clone();
        world
            .advance(
                world.id(0).unwrap(),
                BODY,
                ScriptInputs {
                    hud: hud_ready.then_some(&hud),
                    shell_execution: shell,
                    nominal_ticks: Some(1),
                    frame_scale: Some(256),
                    ..Default::default()
                },
                None,
                None,
                30,
            )
            .unwrap();
        assert!(
            world.actors()[0].failure().is_none(),
            "{name}: {:?}",
            world.actors()[0].failure()
        );
        assert_eq!(
            world.flags(),
            [expected],
            "{name}, group {group:?}, shell {shell:?}"
        );
        assert_eq!(world.actors()[1].attributes(), &before);
    }
}

#[test]
fn routed_is_carrying_weapon_checks_the_selected_item_type_not_its_quantity() {
    use cyrus_game::preferences::Preferences;
    use cyrus_script::script::{ScriptHud, ScriptInputs};
    // (holding attribute, selected item byte, item defined as weapon, count, animation bound,
    // shell execution, expected result)
    for (holding, selected, weapon, count, bound, shell, expected) in [
        (1, 0, false, 1, false, true, 1),
        (0, 1, true, 0, true, false, 1),
        (0, 1, true, 3, true, false, 1),
        (0, 1, false, 3, true, false, 0),
        (0, 0, true, 3, true, false, 0),
        (0, 2, true, 3, true, false, 0),
        (0, 1, true, 3, true, true, 0),
        (0, 1, true, 3, false, false, 0),
    ] {
        let mut data = scripts(vec![
            Operation::Assign {
                destination: Place::Flag { index: 0 },
                formula: Formula {
                    first: Value::Call {
                        call: Box::new(Call {
                            function_id: 3,
                            kind: CallKind::Function,
                            target: Object::Named { string: 0 },
                            function: Native::IsCarryingWeapon,
                            arguments: vec![],
                        }),
                    },
                    rest: vec![],
                },
            },
            Operation::End { target: 0 },
        ]);
        data.definition.functions.push(Function {
            name: Native::IsCarryingWeapon,
            param_count: 0,
            kind: CallKind::Function,
        });
        let receiver_attributes = &mut data.actors.get_mut("OTHER").unwrap().attributes;
        receiver_attributes[Attribute::HoldingWeapon] = holding;
        receiver_attributes[Attribute::Weapon] = selected;
        data.content_id = data.content_identity().unwrap();
        let mut world = ScriptWorld::prepare(&data, 7).unwrap();
        if bound {
            let mut animation = animations(&data, false);
            animation.metadata["actors"][1]["animation_groups"] = json!([{
                "group_index":1,"anim_type":0,"anim_id":1,
                "commands":[{"opcode":0,"frame_reference":0},{"opcode":2,"value":0}]
            }]);
            let receiver = world.id(1).unwrap();
            world
                .bind_animation(receiver, &animation, AnimationGroup::from_index(1))
                .unwrap();
            stage(&mut world, receiver, ScriptStage::Animation);
        }
        let mut asset = inventory_fixture(&[(1, count)]);
        asset.inventory.get_mut(&1).unwrap().weapon = weapon;
        let hud = ScriptHud::default();
        hud.configure(&asset, &Preferences::default());
        let before = world.actors()[1].attributes().clone();
        world
            .advance(
                world.id(0).unwrap(),
                BODY,
                ScriptInputs {
                    hud: Some(&hud),
                    shell_execution: Some(shell),
                    nominal_ticks: Some(1),
                    frame_scale: Some(256),
                    ..Default::default()
                },
                None,
                None,
                30,
            )
            .unwrap();
        assert!(
            world.actors()[0].failure().is_none(),
            "{:?}",
            world.actors()[0].failure()
        );
        assert_eq!(
            world.flags(),
            [expected],
            "holding {holding}, selected {selected}, weapon {weapon}, count {count}, \
             bound {bound}, shell {shell}"
        );
        assert_eq!(world.actors()[1].attributes(), &before);
    }
}

#[test]
fn is_carrying_weapon_without_the_item_owner_reports_a_contextual_error() {
    use cyrus_script::script::ScriptInputs;
    let mut data = scripts(vec![
        Operation::Assign {
            destination: Place::Flag { index: 0 },
            formula: Formula {
                first: Value::Call {
                    call: Box::new(Call {
                        function_id: 3,
                        kind: CallKind::Function,
                        target: Object::Named { string: 0 },
                        function: Native::IsCarryingWeapon,
                        arguments: vec![],
                    }),
                },
                rest: vec![],
            },
        },
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::IsCarryingWeapon,
        param_count: 0,
        kind: CallKind::Function,
    });
    data.content_id = data.content_identity().unwrap();
    let mut world = ScriptWorld::prepare(&data, 7).unwrap();
    let error = world
        .advance(
            world.id(0).unwrap(),
            BODY,
            ScriptInputs {
                shell_execution: Some(false),
                ..Default::default()
            },
            None,
            None,
            30,
        )
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("IsCarryingWeapon: inventory owner unavailable"),
        "{error:#}"
    );
}

#[test]
fn fighting_query_rejects_unprepared_ordinary_traversal() {
    use cyrus_script::script::ScriptInputs;
    let mut data = scripts(vec![
        Operation::Assign {
            destination: Place::Flag { index: 0 },
            formula: Formula {
                first: Value::Call {
                    call: Box::new(Call {
                        function_id: 3,
                        kind: CallKind::Function,
                        target: Object::Named { string: 0 },
                        function: Native::IsFighting,
                        arguments: vec![],
                    }),
                },
                rest: vec![],
            },
        },
        Operation::End { target: 0 },
    ]);
    data.definition.functions.push(Function {
        name: Native::IsFighting,
        param_count: 0,
        kind: CallKind::Function,
    });
    let mut camera = data.actors["OTHER"].clone();
    camera.code_origin = 200;
    camera.namespace = Some("CAMERA".into());
    data.actors.insert("CAMERA".into(), camera);
    data.content_id = data.content_identity().unwrap();
    for prepared in [false, true] {
        let mut world = ScriptWorld::prepare(&data, 7).unwrap();
        if prepared {
            let camera = world
                .actors()
                .iter()
                .position(|actor| {
                    matches!(
                        actor.source,
                        cyrus_script::script::ScriptActorSource::Camera
                    )
                })
                .unwrap();
            assert!(
                world.actors()[camera]
                    .control_state()
                    .expect("camera retains its actor controller")
                    .combat
                    .is_none()
            );
            let camera = world.id(camera).unwrap();
            assert!(world.ordinary_actors([0, 0]).unwrap().contains(&camera));
        }
        let result = world.advance(
            world.id(0).unwrap(),
            BODY,
            ScriptInputs {
                nominal_ticks: Some(1),
                frame_scale: Some(256),
                ..Default::default()
            },
            None,
            None,
            30,
        );
        if prepared {
            result.unwrap();
            assert_eq!(world.flags(), [0]);
        } else {
            assert!(
                format!("{:#}", result.unwrap_err()).contains("ordinary traversal unavailable")
            );
        }
    }
}
