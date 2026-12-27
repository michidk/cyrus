//! Player selection follows the retained swap state.
use super::*;

fn actor(source: ScriptActorSource) -> ScriptActor {
    ScriptActor {
        light: None,
        flat: None,
        message_read: 0,
        broadcast_index: 0,
        source,
        runtime_identifier: None,
        namespace: None,
        native_hook: None,
        combat_taunts: vec![],
        runtime: None,
        pool_offsets: None,
        created_retired: false,
        unavailable: None,
        attributes: Attributes::default(),
        control: Some(ActorControlState::default()),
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
    }
}

#[test]
fn selection_follows_the_retained_swap_state_across_snapshots() {
    let map = ScriptActorSource::Map(Instance {
        object_id: 1,
        actor: "ACTOR".into(),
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
    });
    // Creation order: ordinary actors, then CYRUS, GREMLIN and CAMERA.
    let actors: Vec<_> = [
        map,
        ScriptActorSource::Player,
        ScriptActorSource::AlternatePlayer,
        ScriptActorSource::Camera,
    ]
    .into_iter()
    .map(actor)
    .collect();
    let mut globals = super::super::GameplayGlobals::new_session();
    assert_eq!(selected_player_index(&actors, &globals), Some(1));
    globals.player_swapped = true;
    assert_eq!(selected_player_index(&actors, &globals), Some(2));
    let snapshot = serde_json::to_value(globals.snapshot()).unwrap();
    assert_eq!(snapshot["player_swapped"], true);
    // Saves written before the swap state existed restore with it clear.
    let mut legacy = snapshot;
    legacy.as_object_mut().unwrap().remove("player_swapped");
    let settings = cyrus_assets::script::DialogueSettings {
        menu_start: [35, 25],
        max_menu_items: 300,
        max_dialog_lines: 20,
        max_text_width: 500,
        menu_traverse_delay: 4,
        print_text: true,
        use_speech: true,
        max_distance: 1600,
        rtx_filename: "ENGLISH.RTX".into(),
    };
    let restore = |value| {
        super::super::GameplayGlobals::from_snapshot(
            serde_json::from_value(value).unwrap(),
            &settings,
            &[],
            &Default::default(),
        )
        .unwrap()
    };
    assert!(!restore(legacy).player_swapped());
    assert!(restore(serde_json::to_value(globals.snapshot()).unwrap()).player_swapped());
    // A world without the selected role has no selected player.
    assert_eq!(selected_player_index(&actors[..2], &globals), None);
    globals.player_swapped = false;
    assert_eq!(selected_player_index(&actors[..2], &globals), Some(1));
    assert_eq!(selected_player_index(&actors[2..], &globals), None);
}

#[test]
fn ordinary_player_exclusion_follows_the_retained_swap_state() {
    let mut actors = vec![
        actor(ScriptActorSource::Player),
        actor(ScriptActorSource::AlternatePlayer),
        actor(ScriptActorSource::Map(Instance {
            object_id: 1,
            actor: "ACTOR".into(),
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
        })),
    ];
    let mut globals = super::super::GameplayGlobals::new_session();
    reassert_player_update_exclusion(&mut actors, &globals);
    assert!(!actors[0].control_state().unwrap().object_update_excluded);
    assert!(actors[1].control_state().unwrap().object_update_excluded);
    assert!(!actors[2].control_state().unwrap().object_update_excluded);

    globals.player_swapped = true;
    reassert_player_update_exclusion(&mut actors, &globals);
    assert!(actors[0].control_state().unwrap().object_update_excluded);
    assert!(!actors[1].control_state().unwrap().object_update_excluded);
}

#[test]
fn new_game_returns_the_selected_player_to_cyrus() {
    let mut registry = ScriptActors::default();
    registry.globals.player_swapped = true;
    registry.begin_new_game();
    assert!(!registry.globals.player_swapped());
}
