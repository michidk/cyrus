//! Inventory screen list, cursor, layout and lifecycle, independent of screen presentation.
//! Rules follow preservation's `docs/engine/hud.md` inventory screen section.
use anyhow::Context;
use cyrus_soup::Attribute;

/// Directions held during one screen update, after the host resolves installed bindings.
#[derive(Clone, Copy, Default)]
pub struct Directions {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
}

/// One drawn grid cell, top-left in 640×480 screen coordinates.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Cell {
    pub id: u16,
    pub count: u32,
    pub at: [i32; 2],
    pub cursor: bool,
}

/// What one screen update draws besides the border.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Layout {
    pub cells: Vec<Cell>,
    pub up_arrow: bool,
    pub down_arrow: bool,
}

/// The four-column grid. The cursor and first visible row are kept between openings;
/// the original keeps both in static storage that starts at zero.
#[derive(Default)]
pub struct InventoryGrid {
    items: Vec<(u16, u32)>,
    cursor: i32,
    top: i32,
    delay: u8,
}

impl InventoryGrid {
    /// Start an opening with the listed items, in ID order, and the HUD selection.
    pub fn open(&mut self, items: Vec<(u16, u32)>, selected: Option<u16>) {
        if let Some(index) = selected.and_then(|id| items.iter().position(|item| item.0 == id)) {
            self.cursor = index as i32;
        }
        if items.is_empty() {
            self.cursor = -1;
        }
        self.items = items;
        self.delay = 0;
        self.scroll();
    }

    fn scroll(&mut self) {
        while self.cursor < self.top * 4 {
            self.top -= 1;
        }
        while self.top * 4 + 12 <= self.cursor {
            self.top += 1;
        }
    }

    /// One screen update. Returns whether the cursor moved, which plays sound effect 13.
    pub fn update(&mut self, held: Directions) -> bool {
        if !(held.left || held.right || held.up || held.down) || self.items.is_empty() {
            self.delay = 0;
            return false;
        }
        if self.delay > 0 {
            self.delay -= 1;
            return false;
        }
        let previous = self.cursor;
        let mut cursor = self.cursor;
        cursor += i32::from(held.right) - i32::from(held.left);
        cursor += 4 * (i32::from(held.down) - i32::from(held.up));
        self.cursor = cursor.min(self.items.len() as i32 - 1).max(0);
        self.scroll();
        let moved = self.cursor != previous;
        if moved {
            self.delay = 3;
        }
        moved
    }

    /// The item under the cursor, which Activate and Enter select.
    pub fn selection(&self) -> Option<u16> {
        usize::try_from(self.cursor)
            .ok()
            .and_then(|index| self.items.get(index))
            .map(|item| item.0)
    }

    /// The cursor item with its visible row and column, which the examine view flies from.
    pub fn cell(&self) -> Option<(u16, i32, i32)> {
        let item = self.selection()?;
        Some((item, self.cursor / 4 - self.top, self.cursor % 4))
    }

    /// Cells advance 105 pixels across from x = 100; a row ends past x = 519 and the next
    /// starts 102 pixels lower. Drawing stops after three visible rows.
    pub fn layout(&self) -> Layout {
        let mut layout = Layout {
            up_arrow: self.top != 0,
            ..Default::default()
        };
        let ([mut x, mut y], mut row) = ([100, 87], 0);
        for (index, &(id, count)) in self.items.iter().enumerate() {
            if self.top <= row {
                layout.cells.push(Cell {
                    id,
                    count,
                    at: [x, y],
                    cursor: index as i32 == self.cursor,
                });
            }
            x += 105;
            if x > 519 {
                x = 100;
                if self.top <= row {
                    y += 102;
                }
                row += 1;
                if row - self.top > 2 {
                    layout.down_arrow = self.items.len() as i32 > self.top * 4 + 12;
                    break;
                }
            }
        }
        layout
    }
}

/// Split an item name into lines with a 13-byte [`wrap_lines`] step.
pub fn name_lines(text: &str) -> Vec<&str> {
    wrap_lines(text, 13)
}

/// The RTX text wrap the inventory and examine view share: from byte `step`, the first space
/// found becomes a line break and the search resumes `step + 1` bytes later. The final byte is
/// never replaced.
pub fn wrap_lines(text: &str, step: usize) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let (mut start, mut index) = (0, step);
    while index + 1 < bytes.len() {
        if bytes[index] == b' ' {
            lines.push(&text[start..index]);
            start = index + 1;
            index += step;
        }
        index += 1;
    }
    lines.push(&text[start..]);
    lines
}

#[derive(Default)]
enum CloseWait {
    #[default]
    Inventory,
    Escape,
    Walk,
    Activate,
    Enter,
}

/// Shared inventory-screen lifecycle. Presentation draws [`InventoryScreen::layout`].
/// Opening waits for the inventory key's release; closing keeps input suspended until
/// the ordered Inventory, Escape, Walk, Activate and Enter release waits complete.
#[derive(bevy::prelude::Resource, Default, serde::Serialize)]
pub struct InventoryScreen {
    pub open: bool,
    pub waiting_for_release: bool,
    /// Gameplay keeps the opening key until it is released, before the first update.
    pub opening: bool,
    /// True only for the current application update when a changed BIOS tick admits a draw.
    /// Presentation advances the shared candle once, including the final exit draw.
    #[serde(skip)]
    pub draw_admitted: bool,
    pub layout: Layout,
    pub error: Option<String>,
    #[serde(skip)]
    pub grid: InventoryGrid,
    #[serde(skip)]
    close_wait: CloseWait,
    #[serde(skip)]
    checkpoint: Option<crate::clock::ClockCheckpoint>,
    #[serde(skip)]
    last_tick: Option<u32>,
    #[serde(skip)]
    paused_virtual_time: bool,
    /// Mouse buttons held at the previous update's input poll.
    #[serde(skip)]
    mouse_held: [bool; 2],
    /// The examine view closed the screen, which leaves the selection alone.
    #[serde(skip)]
    skip_selection: bool,
}
impl InventoryScreen {
    /// Includes exit-key release, during which gameplay still must not consume input.
    pub fn suspended(&self) -> bool {
        self.open || self.waiting_for_release
    }
    /// The item under the cursor while the screen is open.
    pub fn cursor(&self) -> Option<u16> {
        self.open.then(|| self.grid.selection()).flatten()
    }

    // Selection is sampled once, after the first two waits, not at the close request.
    fn poll_close(
        &mut self,
        held: &impl Fn(crate::player::input::Action) -> bool,
        escape: bool,
        enter: bool,
        hud: Option<&crate::script::ScriptHud>,
    ) -> bool {
        use crate::player::input::Action;
        loop {
            if match self.close_wait {
                CloseWait::Inventory => held(Action::Inventory),
                CloseWait::Escape => escape,
                CloseWait::Walk => held(Action::Walk),
                CloseWait::Activate => held(Action::Use),
                CloseWait::Enter => enter,
            } {
                return false;
            }
            self.close_wait = match self.close_wait {
                CloseWait::Inventory => CloseWait::Escape,
                CloseWait::Escape => {
                    if let Some(hud) = hud {
                        hud.set_inventory_candle(false);
                    }
                    if !self.skip_selection
                        && (held(Action::Use) || enter)
                        && let (Some(id), Some(hud)) = (self.grid.selection(), hud)
                        && let Err(error) = hud.select_item(id)
                    {
                        log::warn!("inventory: selecting item {id}: {error:#}");
                    }
                    CloseWait::Walk
                }
                CloseWait::Walk => CloseWait::Activate,
                CloseWait::Activate => CloseWait::Enter,
                CloseWait::Enter => {
                    self.waiting_for_release = false;
                    return true;
                }
            };
        }
    }
}
pub(crate) fn register(app: &mut bevy::prelude::App) {
    use bevy::prelude::*;
    app.init_resource::<InventoryScreen>().add_systems(
        PreUpdate,
        (drive, publish_lock)
            .chain()
            .after(cyrus_console::ConsoleInput)
            .after(bevy::input::InputSystems),
    );
}

/// Suspension callers read the shared lock on the logbook screen.
fn publish_lock(
    screen: bevy::prelude::Res<InventoryScreen>,
    examine: Option<bevy::prelude::Res<crate::item_viewer::ExamineScreen>>,
    mut logbook: Option<bevy::prelude::ResMut<crate::logbook::LogbookScreen>>,
) {
    let suspended = screen.suspended() || examine.is_some_and(|examine| examine.suspended());
    if let Some(logbook) = logbook.as_mut()
        && logbook.inventory_open != suspended
    {
        logbook.inventory_open = suspended;
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // Owns one shared input and clock transition; the tuple only groups optional resources past the system parameter limit.
fn drive(
    state: bevy::prelude::Res<bevy::prelude::State<cyrus_game::AppState>>,
    keys: bevy::prelude::Res<bevy::prelude::ButtonInput<bevy::prelude::KeyCode>>,
    inputs: crate::player::input::Inputs,
    time: bevy::prelude::Res<bevy::prelude::Time<bevy::prelude::Real>>,
    mut screen: bevy::prelude::ResMut<InventoryScreen>,
    (hud, actors, logbook, console, mut examine): (
        Option<bevy::prelude::Res<crate::script::ScriptHud>>,
        Option<bevy::prelude::Res<crate::script::ScriptActors>>,
        Option<bevy::prelude::Res<crate::logbook::LogbookScreen>>,
        Option<bevy::prelude::Res<cyrus_console::Console>>,
        Option<bevy::prelude::ResMut<crate::item_viewer::ExamineScreen>>,
    ),
    mut clock: Option<bevy::prelude::ResMut<crate::clock::SimulationClock>>,
    mut virtual_time: Option<bevy::prelude::ResMut<bevy::prelude::Time<bevy::prelude::Virtual>>>,
    mut sounds: Option<bevy::prelude::MessageWriter<cyrus_world::sound::SoundCue>>,
) {
    use bevy::prelude::KeyCode;
    screen.draw_admitted = false;
    let tick = crate::clock::bios_tick(time.elapsed());
    let resume =
        |screen: &mut InventoryScreen,
         virtual_time: &mut Option<
            bevy::prelude::ResMut<bevy::prelude::Time<bevy::prelude::Virtual>>,
        >,
         clock: &mut Option<bevy::prelude::ResMut<crate::clock::SimulationClock>>| {
            if screen.paused_virtual_time {
                if let Some(time) = virtual_time.as_mut() {
                    time.unpause();
                }
                screen.paused_virtual_time = false;
            }
            if let (Some(clock), Some(checkpoint)) = (clock.as_mut(), screen.checkpoint.take()) {
                clock.restore(checkpoint, tick);
            }
        };
    if *state.get() != cyrus_game::AppState::InGame {
        resume(&mut screen, &mut virtual_time, &mut None);
        screen.open = false;
        screen.opening = false;
        screen.waiting_for_release = false;
        screen.close_wait = CloseWait::default();
        screen.checkpoint = None;
        screen.last_tick = None;
        return;
    }
    use crate::player::input::{Action, Input, Mouse};
    let devices = inputs.devices();
    let held = |action| inputs.pressed(action);
    let escape = keys.pressed(KeyCode::Escape);
    let enter = keys.pressed(KeyCode::Enter);
    // The examine view owns input while it runs; a close confirmed there closes this screen
    // without selecting.
    let mut view_exit = false;
    if let Some(examine) = examine.as_mut() {
        if examine.suspended() || examine.inventory_request.is_some() {
            return;
        }
        view_exit = screen.open && examine.inventory_result.take() == Some(true);
    }
    if view_exit {
        screen.open = false;
        screen.waiting_for_release = true;
        screen.close_wait = CloseWait::default();
        screen.skip_selection = true;
    }
    if screen.waiting_for_release {
        if screen.poll_close(&held, escape, enter, hud.as_deref()) {
            resume(&mut screen, &mut virtual_time, &mut clock);
        }
        return;
    }
    if !screen.open {
        let opening = inputs.just_pressed(Action::Inventory);
        if !opening
            || console.is_some_and(|c| c.open)
            || logbook.is_some_and(|screen| screen.suspended())
        {
            return;
        }
        let result = (|| {
            let hud = hud.as_ref().context("inventory: HUD state unavailable")?;
            let (items, selected) = hud
                .inventory_list()
                .context("inventory: installed inventory data unavailable")?;
            // `attr_player_type` value 1 empties the list.
            let world = actors.as_ref().and_then(|actors| actors.current.as_ref());
            let player_type = world
                .context("inventory: no world")?
                .player_activation_state()
                .ok()
                .and_then(|(id, _)| {
                    world?
                        .actors()
                        .get(id.index)
                        .map(|a| a.attributes()[Attribute::PlayerType])
                });
            let items = if player_type == Some(1) {
                Vec::new()
            } else {
                items
            };
            Ok::<_, anyhow::Error>((items, selected))
        })();
        match result {
            Ok((items, selected)) => {
                screen.error = None;
                screen.grid.open(items, selected);
                screen.layout = screen.grid.layout();
                if let Some(time) = virtual_time.as_mut()
                    && !time.is_paused()
                {
                    time.pause();
                    screen.paused_virtual_time = true;
                }
                if let Some(hud) = hud.as_ref() {
                    hud.set_inventory_candle(true);
                }
                screen.open = true;
                screen.skip_selection = false;
                screen.opening = true;
                screen.last_tick = Some(tick);
                screen.checkpoint = clock.as_ref().map(|clock| clock.checkpoint());
            }
            Err(error) => {
                log::warn!("{error:#}");
                screen.error = Some(format!("{error:#}"));
            }
        }
        return;
    }
    if screen.opening {
        screen.opening = held(Action::Inventory);
        screen.mouse_held = Mouse::ALL.map(|mouse| devices.mouse_held(mouse));
        return;
    }
    if screen.last_tick == Some(tick) {
        return;
    }
    screen.last_tick = Some(tick);
    screen.draw_admitted = true;
    // Each update polls input once, so a mouse binding reads the release since the last update.
    let mouse = Mouse::ALL.map(|mouse| devices.mouse_held(mouse));
    let previous = std::mem::replace(&mut screen.mouse_held, mouse);
    let held = |action| {
        inputs.bindings().inputs(action).any(|input| match input {
            Input::Mouse(button) => crate::player::input::polled_release(previous, mouse, button),
            input => devices.pressed(input),
        })
    };
    let directions = Directions {
        left: held(Action::Left),
        right: held(Action::Right),
        up: held(Action::Forward),
        down: held(Action::Back),
    };
    if screen.grid.update(directions)
        && let Some(sounds) = sounds.as_mut()
    {
        sounds.write(cyrus_world::sound::SoundCue::Flat {
            effect: 13,
            volume: 0,
            rate_offset_hz: 0,
        });
    }
    screen.layout = screen.grid.layout();
    // View is serviced before the ordinary exit keys, including when both are held together.
    if held(Action::View)
        && let Some((item, row, column)) = screen.grid.cell()
        && let Some(examine) = examine.as_mut()
        && examine.enabled
    {
        examine.inventory_request = Some(crate::item_viewer::InventoryCell { item, row, column });
        return;
    }
    if held(Action::Inventory) || held(Action::Use) || held(Action::Walk) || escape || enter {
        screen.open = false;
        screen.waiting_for_release = true;
        screen.close_wait = CloseWait::default();
        if screen.poll_close(&held, escape, enter, hud.as_deref()) {
            resume(&mut screen, &mut virtual_time, &mut clock);
        }
    }
}

#[cfg(test)]
mod tests;
