//! The fighting query selects by order, distance, state and death.
use super::*;

fn query(positions: &[[i32; 3]], order: &[usize], threshold: i32, state: i32, dead: bool) -> bool {
    let receiver = ScriptActorId {
        generation: 1,
        index: 0,
    };
    let actors: Vec<_> = (0..=positions.len())
        .map(|index| ScriptActor {
            light: None,
            flat: None,
            message_read: 0,
            broadcast_index: 0,
            source: ScriptActorSource::Map(Instance {
                object_id: index as u32,
                actor: format!("ACTOR{index}"),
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
            }),
            runtime_identifier: None,
            namespace: None,
            native_hook: None,
            combat_taunts: vec![],
            runtime: None,
            pool_offsets: None,
            created_retired: false,
            unavailable: None,
            attributes: Attributes::default(),
            control: Some(ActorControlState {
                combat: (index != 0).then_some(super::super::CombatControlState {
                    target: Some(receiver),
                    attacker_selection_state: state,
                    ..Default::default()
                }),
                ai_type: if dead { AiType::DEAD } else { AiType::NONE },
                ..Default::default()
            }),
            surface: Some(Surface::UNKNOWN),
            model: Default::default(),
            collision: None,
            player_movement: None,
            location_offsets: vec![],
            tasks: Default::default(),
            native_commands: Default::default(),
            unprepared_animation_default: 0,
            animation: None,
            animation_failure: None,
            update_failure: None,
        })
        .collect();
    let mut spatial = super::super::spatial::SpatialWorld::prepare(&actors).unwrap();
    for (index, &position) in positions.iter().enumerate() {
        spatial.actor_mut(index + 1).unwrap().local.position = position;
    }
    let traversal: Vec<_> = order
        .iter()
        .map(|&index| ScriptActorId {
            generation: 1,
            index,
        })
        .collect();
    let definition = cyrus_soup::program::Definition {
        functions: vec![],
        flags: vec![],
        references: vec![],
        attributes: vec![],
    };
    let mut registry = ScriptWorld {
        authored_pool: None,
        world: 1,
        content_id: String::new(),
        generation: 1,
        flags: Vec::new(),
        flag_state: super::super::flags::Flags::prepare(&definition).unwrap(),
        updates: cyrus_assets::script::UpdateSettings {
            rope: None,
            ropes_load: None,
            fall_death_ticks: 144,
            fall_landing: None,
            dummy_model_manager: false,
            task_system: true,
            animation_system: true,
            disable_slaves: false,
            disable_master_slaves: false,
            final_version: false,
        },
        player_distance_override: false,
        actors,
        shell_templates: BTreeMap::new(),
        spatial: Some(spatial),
        activation: Default::default(),
        globals: Default::default(),
        task_calls: BTreeMap::new(),
        routed_caller: None,
        player_state: Default::default(),
        observed: Default::default(),
        combat: combat_tables::CombatTables {
            in_combat_threshold: Some(threshold),
            ..Default::default()
        },
        consumed_letters: 0,
        texture_frames: Default::default(),
        node_timer: None,
        references: definition.references,
        names: BTreeMap::new(),
        actor_lists: None,
        markers: None,
        walk_nodes: None,
        next_combat_index: 0,
        ordinary_prepared: false,
        animation_strict: None,
        ordinary_updates: 0,
        selected_wall_contacts: Default::default(),
        actor_prelighting: None,
        retained_candidates: Default::default(),
        display_attachments: Vec::new(),
        model_admission: None,
        map_updates: Default::default(),
        surface_veto: None,
        pending_surface_transitions: Vec::new(),
        rolled_back: false,
        ground_bypass_toggle: false,
        camera: Default::default(),
        standing_height: None,
        gxa_overlay: None,
        effects: None,
        ropes: Vec::new(),
    };
    let host = GameHost {
        native_source_program: None,
        registry: &mut registry,
        world: 1,
        animation_system: true,
        task_system: true,
        walk_map_count: None,
        inputs: Default::default(),
        index: 0,
        generation: 1,
        sounds: None,
        random: None,
        ordinary_actors: Some(&traversal),
    };
    host.is_fighting().unwrap()
}

#[test]
fn fighting_selection_preserves_order_and_uses_three_dimensions_before_horizontal_test() {
    let positions = [[0, 10, 0], [10, 0, 0]];
    assert!(query(&positions, &[1, 2], 5, 1, false));
    assert!(!query(&positions, &[2, 1], 5, 1, false));
    assert!(!query(&[[0, 11, 0], [10, 0, 0]], &[1, 2], 5, 1, false));
    assert!(query(&[[0, 9, 0], [10, 0, 0]], &[2, 1], 5, 1, false));
}

#[test]
fn fighting_selection_checks_strict_bounds_exact_state_and_death() {
    assert!(!query(&[[10, 0, 0]], &[1], 10, 1, false));
    assert!(query(&[[10, 0, 0]], &[1], 11, 1, false));
    assert!(!query(&[[65535, 0, 0]], &[1], 100000, 1, false));
    assert!(query(&[[65534, 0, 0]], &[1], 100000, 1, false));
    for state in [0, 2, -1] {
        assert!(!query(&[[1, 0, 0]], &[1], 10, state, false));
    }
    assert!(!query(&[[1, 0, 0]], &[1], 10, 1, true));
    assert!(!query(&[[1, 0, 0]], &[], 10, 1, false));
}
