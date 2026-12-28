//! Tests for `inventory_screen`.
use super::*;

fn items(count: u16) -> Vec<(u16, u32)> {
    (0..count).map(|id| (id, 1)).collect()
}
const RIGHT: Directions = Directions {
    right: true,
    left: false,
    up: false,
    down: false,
};
const DOWN: Directions = Directions {
    down: true,
    left: false,
    up: false,
    right: false,
};

#[test]
fn cursor_starts_on_selection_and_keeps_its_value_otherwise() {
    let mut grid = InventoryGrid::default();
    grid.open(items(6), Some(4));
    assert_eq!(grid.selection(), Some(4));
    grid.open(vec![(1, 1), (2, 1), (3, 1), (9, 1), (10, 1)], Some(7));
    assert_eq!(grid.selection(), Some(10));
    grid.open(Vec::new(), Some(1));
    assert_eq!(grid.selection(), None);
    grid.open(items(3), Some(8));
    assert_eq!(
        grid.selection(),
        None,
        "an empty opening leaves the cursor at -1"
    );
}

#[test]
fn moves_clamp_and_repeat_every_fourth_held_update() {
    let mut grid = InventoryGrid::default();
    grid.open(items(6), Some(0));
    let moves: Vec<_> = (0..9).map(|_| grid.update(RIGHT)).collect();
    assert_eq!(
        moves,
        [true, false, false, false, true, false, false, false, true]
    );
    assert_eq!(grid.selection(), Some(3));
    assert!(!grid.update(DOWN), "the delay holds any direction");
    assert_eq!(grid.selection(), Some(3));
    grid.update(Directions::default());
    assert!(grid.update(DOWN));
    assert_eq!(grid.selection(), Some(5), "down clamps to the last item");
    grid.update(Directions::default());
    assert!(
        !grid.update(DOWN),
        "a clamped move does not change the cursor"
    );
    assert!(!grid.update(DOWN), "and sets no delay");
}

#[test]
fn layout_shows_three_rows_and_scroll_arrows() {
    let mut grid = InventoryGrid::default();
    grid.open(items(14), Some(0));
    let layout = grid.layout();
    assert_eq!(layout.cells.len(), 12);
    assert_eq!(layout.cells[0].at, [100, 87]);
    assert_eq!(layout.cells[3].at, [415, 87]);
    assert_eq!(layout.cells[4].at, [100, 189]);
    assert_eq!(layout.cells[11].at, [415, 291]);
    assert!(layout.cells[0].cursor);
    assert!(!layout.up_arrow && layout.down_arrow);

    grid.open(items(14), Some(13));
    let layout = grid.layout();
    assert_eq!(
        layout.cells.first().map(|c| (c.id, c.at)),
        Some((4, [100, 87]))
    );
    assert_eq!(layout.cells.len(), 10);
    assert!(layout.up_arrow && !layout.down_arrow);
    assert!(layout.cells.iter().any(|c| c.id == 13 && c.cursor));

    grid.open(items(12), Some(0));
    let layout = grid.layout();
    assert_eq!(layout.cells.len(), 12);
    assert!(!layout.up_arrow && !layout.down_arrow);
}

#[test]
fn open_screen_suspends_the_shared_lock_but_not_the_reader() {
    use bevy::prelude::*;
    let mut app = App::new();
    app.init_resource::<InventoryScreen>()
        .init_resource::<crate::logbook::LogbookScreen>()
        .add_systems(Update, publish_lock);
    app.update();
    assert!(
        !app.world()
            .resource::<crate::logbook::LogbookScreen>()
            .suspended()
    );
    app.world_mut()
        .resource_mut::<InventoryScreen>()
        .waiting_for_release = true;
    app.update();
    let logbook = app.world().resource::<crate::logbook::LogbookScreen>();
    assert!(logbook.suspended() && !logbook.reading());
    app.world_mut()
        .resource_mut::<InventoryScreen>()
        .waiting_for_release = false;
    app.update();
    assert!(
        !app.world()
            .resource::<crate::logbook::LogbookScreen>()
            .suspended()
    );
}

#[test]
fn names_break_at_spaces_from_byte_thirteen() {
    assert_eq!(name_lines("BONE KEY"), ["BONE KEY"]);
    assert_eq!(
        name_lines("'ELVEN ARTIFACTS VIII'"),
        ["'ELVEN ARTIFACTS", "VIII'"]
    );
    assert_eq!(name_lines("ABCDEFGHIJKLMNOP "), ["ABCDEFGHIJKLMNOP "]);
}

#[test]
fn examine_text_breaks_at_the_first_space_from_byte_thirty() {
    assert_eq!(
        wrap_lines(
            "ONE TWO THREE FOUR FIVE SIX SEVEN EIGHT NINE TEN ELEVEN TWELVE THIRTEEN FOURTEEN FIFTEEN",
            30
        ),
        [
            "ONE TWO THREE FOUR FIVE SIX SEVEN",
            "EIGHT NINE TEN ELEVEN TWELVE THIRTEEN",
            "FOURTEEN FIFTEEN"
        ]
    );
}
fn close_asset() -> cyrus_assets::hud::HudAsset {
    cyrus_assets::hud::HudAsset {
        labels: Default::default(),
        images: vec![],
        candle_mode: 0,
        candle: [0; 2],
        candle_size: [0; 2],
        pickup: [0; 2],
        prompt: [0; 2],
        override_ticks: 0,
        compass: [0; 2],
        compass_size: [0; 2],
        world_compass: Default::default(),
        powerup_slots: [[0; 2]; 2],
        powerup_sizes: vec![],
        logbook: [0; 2],
        logbook_size: [0; 2],
        walk_mode: false,
        auto_defend: false,
        notices: Default::default(),
        inventory: [1, 2]
            .into_iter()
            .map(|id| {
                (
                    id,
                    cyrus_assets::hud::InventoryItem {
                        count: 1,
                        total: 1,
                        player_max: 1,
                        ..Default::default()
                    },
                )
            })
            .collect(),
        start_items: vec![],
        items: vec![],
        selected: Some(1),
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

fn close_app(
    asset: &cyrus_assets::hud::HudAsset,
    bindings: crate::player::input::PlayerBindings,
) -> bevy::prelude::App {
    use bevy::prelude::*;
    let mut app = App::new();
    app.insert_resource(State::new(cyrus_game::AppState::InGame))
        .insert_resource(Time::<Real>::default())
        .insert_resource(Time::<Virtual>::default())
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<crate::logbook::LogbookScreen>()
        .insert_resource(bindings);
    register(&mut app);
    let hud = crate::script::ScriptHud::default();
    hud.configure(asset, &cyrus_game::preferences::Preferences::default());
    let (items, selected) = hud.inventory_list().unwrap();
    assert!(items.len() >= 2);
    {
        let mut screen = app.world_mut().resource_mut::<InventoryScreen>();
        screen.open = true;
        screen.grid.open(items, selected);
        assert!(screen.grid.update(RIGHT));
        screen.layout = screen.grid.layout();
        screen.paused_virtual_time = true;
    }
    app.world_mut().resource_mut::<Time<Virtual>>().pause();
    hud.set_inventory_candle(true);
    app.insert_resource(hud);
    app
}

fn close_tick(app: &mut bevy::prelude::App, held: &[bevy::prelude::KeyCode]) {
    use bevy::prelude::*;
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.reset_all();
    for &key in held {
        keys.press(key);
    }
    app.world_mut()
        .resource_mut::<Time<Real>>()
        .advance_by(std::time::Duration::from_millis(60));
    app.update();
}

#[test]
fn admitted_draw_is_one_pulse_per_changed_tick_through_exit() {
    use bevy::prelude::*;
    let mut app = close_app(&close_asset(), close_bindings());
    app.world_mut().resource_mut::<InventoryScreen>().opening = true;
    close_tick(&mut app, &[KeyCode::KeyI]);
    assert!(!app.world().resource::<InventoryScreen>().draw_admitted);
    close_tick(&mut app, &[]);
    assert!(!app.world().resource::<InventoryScreen>().draw_admitted);
    close_tick(&mut app, &[]);
    assert!(app.world().resource::<InventoryScreen>().draw_admitted);
    app.update();
    assert!(!app.world().resource::<InventoryScreen>().draw_admitted);
    app.world_mut()
        .resource_mut::<Time<Real>>()
        .advance_by(std::time::Duration::from_secs(1));
    app.update();
    assert!(app.world().resource::<InventoryScreen>().draw_admitted);
    app.update();
    assert!(!app.world().resource::<InventoryScreen>().draw_admitted);
    close_tick(&mut app, &[KeyCode::Escape]);
    assert!(app.world().resource::<InventoryScreen>().draw_admitted);
    assert!(
        app.world()
            .resource::<InventoryScreen>()
            .waiting_for_release
    );
    close_tick(&mut app, &[KeyCode::Escape]);
    assert!(!app.world().resource::<InventoryScreen>().draw_admitted);
    close_tick(&mut app, &[]);
    assert!(!app.world().resource::<InventoryScreen>().draw_admitted);
    assert!(!app.world().resource::<InventoryScreen>().suspended());
}

#[test]
fn view_requests_the_examine_view_and_a_confirmed_close_leaves_without_selecting() {
    use crate::item_viewer::{ExamineScreen, InventoryCell};
    use crate::player::input::{Action, Input};
    use bevy::prelude::KeyCode::*;
    let bindings: crate::player::input::PlayerBindings = [
        (Action::Inventory, 23),
        (Action::Walk, 42),
        (Action::Use, 29),
        (Action::View, 56),
    ]
    .into_iter()
    .map(|(action, code)| (action, Input::from_binding(code).unwrap().unwrap()))
    .collect();
    let mut app = close_app(&close_asset(), bindings);
    app.init_resource::<ExamineScreen>();
    app.world_mut().resource_mut::<ExamineScreen>().enabled = true;
    close_tick(&mut app, &[AltLeft]);
    let request = app.world().resource::<ExamineScreen>().inventory_request;
    assert_eq!(
        request,
        Some(InventoryCell {
            item: 2,
            row: 0,
            column: 1
        })
    );
    // The inventory leaves its input alone while the request is outstanding.
    close_tick(&mut app, &[Escape]);
    assert!(app.world().resource::<InventoryScreen>().open);
    // The view returns zero: the screen stays open.
    {
        let mut examine = app.world_mut().resource_mut::<ExamineScreen>();
        examine.inventory_request = None;
        examine.inventory_result = Some(false);
    }
    close_tick(&mut app, &[]);
    assert!(app.world().resource::<InventoryScreen>().open);
    // The view returns one: the screen closes and the held Activate selects nothing.
    app.world_mut()
        .resource_mut::<ExamineScreen>()
        .inventory_result = Some(true);
    close_tick(&mut app, &[ControlLeft]);
    close_tick(&mut app, &[]);
    close_state(&app, Some(1), false, 0);
}

fn close_bindings() -> crate::player::input::PlayerBindings {
    use crate::player::input::{Action, Input};
    [
        (Action::Inventory, 23),
        (Action::Walk, 42),
        (Action::Use, 29),
    ]
    .into_iter()
    .map(|(action, code)| (action, Input::from_binding(code).unwrap().unwrap()))
    .collect()
}

fn close_state(app: &bevy::prelude::App, selected: Option<u16>, waiting: bool, timer: u32) {
    use bevy::prelude::*;
    let screen = app.world().resource::<InventoryScreen>();
    assert!(!screen.open);
    assert_eq!(screen.waiting_for_release, waiting);
    assert_eq!(screen.suspended(), waiting);
    assert_eq!(
        app.world()
            .resource::<crate::logbook::LogbookScreen>()
            .suspended(),
        waiting
    );
    let hud = app.world().resource::<crate::script::ScriptHud>();
    assert_eq!(hud.inventory_list().unwrap().1, selected);
    assert_eq!(hud.health_feedback_ticks(), timer);
    assert_eq!(app.world().resource::<Time<Virtual>>().is_paused(), waiting);
}

#[test]
fn closing_samples_confirmation_after_early_release_waits() {
    use bevy::prelude::KeyCode::*;
    let mut app = close_app(&close_asset(), close_bindings());
    close_tick(&mut app, &[KeyI, Enter]);
    close_state(&app, Some(1), true, 50);
    close_tick(&mut app, &[KeyI]);
    close_tick(&mut app, &[]);
    close_state(&app, Some(1), false, 0);
    let mut app = close_app(&close_asset(), close_bindings());
    close_tick(&mut app, &[Escape]);
    close_tick(&mut app, &[Escape, ControlLeft]);
    close_state(&app, Some(1), true, 50);
    close_tick(&mut app, &[ControlLeft]);
    close_state(&app, Some(2), true, 0);
    close_tick(&mut app, &[]);
    close_state(&app, Some(2), false, 0);
}

#[test]
fn closing_does_not_restart_completed_waits_or_reselect() {
    use bevy::prelude::KeyCode::*;
    let mut app = close_app(&close_asset(), close_bindings());
    close_tick(&mut app, &[KeyI, Escape, Enter]);
    close_state(&app, Some(1), true, 50);
    close_tick(&mut app, &[Escape, Enter]);
    close_tick(&mut app, &[KeyI, ShiftLeft, ControlLeft]);
    close_state(&app, Some(2), true, 0);
    // Inventory and Escape waits are complete. Walk release advances to Activate.
    close_tick(&mut app, &[KeyI, Escape, ControlLeft]);
    // Walk is pressed again after its wait. Activate release advances to Enter.
    close_tick(&mut app, &[KeyI, Escape, ShiftLeft, Enter]);
    close_state(&app, Some(2), true, 0);
    // Even a newly re-pressed Activate cannot restart a completed wait.
    close_tick(&mut app, &[KeyI, Escape, ShiftLeft, ControlLeft]);
    close_state(&app, Some(2), false, 0);
    assert_eq!(
        app.world()
            .resource::<crate::script::ScriptHud>()
            .inventory_list()
            .unwrap()
            .0,
        vec![(1, 1), (2, 1)]
    );
}

#[test]
fn closing_empty_cursor_and_state_departure_do_not_select() {
    use bevy::prelude::*;
    let mut app = close_app(&close_asset(), close_bindings());
    app.world_mut()
        .resource_mut::<InventoryScreen>()
        .grid
        .open(vec![], None);
    close_tick(&mut app, &[KeyCode::Enter]);
    close_state(&app, Some(1), true, 0);
    close_tick(&mut app, &[]);
    close_state(&app, Some(1), false, 0);
    let mut app = close_app(&close_asset(), close_bindings());
    close_tick(&mut app, &[KeyCode::Escape, KeyCode::Enter]);
    app.insert_resource(State::new(cyrus_game::AppState::Menu));
    close_tick(&mut app, &[KeyCode::Enter]);
    assert!(!app.world().resource::<InventoryScreen>().suspended());
    assert_eq!(
        app.world()
            .resource::<crate::script::ScriptHud>()
            .inventory_list()
            .unwrap()
            .1,
        Some(1)
    );
}
