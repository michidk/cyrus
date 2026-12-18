//! MENU.INI-derived presentation data, shared by native and browser builds.
use super::StartupContent;
use super::book_motion::BookMotion;
use super::fit_image;
use super::settings::{adjust_value, apply_bindings, persist};
use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    input::mouse::MouseButton,
    prelude::*,
};
pub use cyrus_assets::menu::MenuItem;
use cyrus_assets::menu::{MenuAction, MenuAsset, MenuPageId};
use cyrus_assets::preferences::MenuPreferences;
use cyrus_game::AppState;
use cyrus_script::clock::{ClockCheckpoint, SimulationClock, bios_tick};
use cyrus_script::player::input::{Action, Devices, Input};
use cyrus_world::sound::SoundCue;
use serde::Serialize;
use std::collections::BTreeMap;

/// Cinematic progress exposed through the existing menu control state.
#[derive(Clone, Serialize)]
pub struct MovieStatus {
    /// Installed filename; empty until preparation completes.
    pub name: String,
    /// Last presented one-based frame, or zero before the first frame.
    pub frame: u32,
    /// Source frame count, or zero before preparation completes.
    pub frames: u32,
    /// Waiting for preparation or the first decoded frame.
    pub loading: bool,
}

#[derive(Message)]
pub(super) enum MovieRequest {
    Menu(usize),
    NewGame,
    /// A gameplay script's movie; the world resumes afterwards, loading `then_load` first if given.
    Script(usize, Option<[i32; 3]>),
}

/// Observed New Game handoff, independent of launch-time requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NewGameRoute {
    /// The Introduction driver completed successfully before world entry.
    RetailIntroduction,
    /// The explicit movie-skip path entered without playing the Introduction.
    SkippedIntroduction,
}

impl NewGameRoute {
    pub(super) fn heading(self) -> i32 {
        match self {
            Self::RetailIntroduction => 1024,
            Self::SkippedIntroduction => 0,
        }
    }
}

/// Observed New Game handoff retained across book cleanup, until another world load starts.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct NewGameEntry {
    pub route: NewGameRoute,
    pub world: u32,
    pub marker: usize,
}

/// What the startup book does by itself once it exists, instead of waiting for a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchAction {
    /// The New Game entry.
    NewGame,
    /// The Movies-page cinematic with this zero-based MENU.INI index; hidden entries play too.
    Movie(usize),
}

/// Launch-time shortcuts through the book. The action runs once; `skip_movies` stays for the session.
#[derive(Resource, Default, Debug)]
pub struct LaunchRequest {
    pub action: Option<LaunchAction>,
    /// New Game enters its world without the introduction movie.
    pub skip_movies: bool,
}

impl LaunchRequest {
    /// The shared launch options in the book's terms.
    pub fn new(new_game: bool, movie: Option<usize>, skip_movies: bool) -> Self {
        Self {
            action: if new_game {
                Some(LaunchAction::NewGame)
            } else {
                movie.map(LaunchAction::Movie)
            },
            skip_movies,
        }
    }
}

struct MenuTiming {
    checkpoint: ClockCheckpoint,
    last_tick: u32,
}

/// A dialog is drawn on its own transparent layer over the book scene.
pub(super) fn dialog_backdrop() -> image::RgbaImage {
    image::RgbaImage::new(640, 480)
}

pub(super) struct DeleteConfirmation {
    slot: super::SaveSlot,
    pub dialog: super::confirmation::LastGameConfirmation,
    pub background: image::RgbaImage,
}

impl DeleteConfirmation {
    pub fn paint(&self, book: &MenuAsset) -> anyhow::Result<image::RgbaImage> {
        self.dialog.paint(
            &book.confirmation,
            &self.background,
            &format!("DELETE GAME?\n{}", self.slot.description),
        )
    }
}

/// Original caller context selects motion and the main-page restrictions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuContext {
    #[default]
    Startup,
    Death,
    /// Escape from live gameplay: the ordinary in-game book.
    InGame,
    LastGame,
}

impl MenuContext {
    /// Contexts entered from a running world, whose Continue and Quit use the paused world.
    fn is_from_world(self) -> bool {
        matches!(self, Self::Death | Self::InGame)
    }
}

/// Current installed menu selection and explicitly unsupported activation.
#[derive(Resource, Default, Serialize)]
pub struct MenuState {
    pub context: MenuContext,
    #[serde(skip)]
    pub(super) gameplay_thumbnail: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_game: Option<super::last_game::Presentation>,
    /// True once the installed book is rendered and input can be accepted.
    pub ready: bool,
    pub page: MenuPageId,
    pub capturing: Option<i32>,
    /// Cinematic loading/playback; menu input is suspended while present.
    pub movie: Option<MovieStatus>,
    #[serde(skip)]
    pub(super) enter_world: Option<NewGameRoute>,
    /// A script movie ended: the paused world resumes without the book.
    #[serde(skip)]
    pub(super) resume_game: bool,
    /// Movie unlock flags shown by the Movies page; the movie driver keeps them current.
    #[serde(skip)]
    pub(super) movie_unlocks: cyrus_game::MovieUnlocks,
    pub preferences: Option<MenuPreferences>,
    pub entries: Vec<MenuItem>,
    pub selected: Option<usize>,
    pub slots: Vec<super::SaveSlot>,
    #[serde(skip)]
    pub(super) list_page: usize,
    #[serde(skip)]
    pub(super) slot_rows: BTreeMap<usize, usize>,
    #[serde(skip)]
    pub(super) delete_confirmation: Option<DeleteConfirmation>,
    #[serde(skip)]
    pub(super) description_editor: Option<super::save_load::DescriptionEditor>,
    pub unavailable: Option<String>,
    #[serde(skip)]
    pub(super) image: Handle<Image>,
    /// The last redraw, until the book scene uploads it.
    #[serde(skip)]
    pub(super) painted: Option<super::menu_raster::Painted>,
    #[serde(skip)]
    pub(super) selections: BTreeMap<MenuPageId, Option<usize>>,
    #[serde(skip)]
    pub(super) blink_on: bool,
    #[serde(skip)]
    blink_seconds: f32,
    #[serde(skip)]
    pub(super) dirty: bool,
    #[serde(skip)]
    pub(super) persistence_error: Option<String>,
    #[serde(skip)]
    pub(super) motion: Option<BookMotion>,
    #[serde(skip)]
    timing: Option<MenuTiming>,
    #[serde(skip)]
    closing: bool,
    #[serde(skip)]
    pub(super) asset: Handle<MenuAsset>,
    #[serde(skip)]
    repeat_seconds: f32,
    #[serde(skip)]
    held_seconds: f32,
    #[serde(skip)]
    pub(super) main_disabled: [bool; 2],
    /// Page a gameplay shortcut opens directly; zero for the main page.
    #[serde(skip)]
    entry_page: MenuPageId,
    /// Quit waits for its automatic-save preparation to finish.
    #[serde(skip)]
    quit_pending: bool,
}

impl MenuState {
    pub(super) fn main_entry_disabled(&self, page: MenuPageId, index: usize) -> bool {
        page == MenuPageId::Main
            && match index {
                0 => self.main_disabled[0],
                5 => self.main_disabled[1],
                _ => false,
            }
    }

    // shortcut: only the first list page is exposed; #197 owns later-page input and selection.
    fn fill_load_rows(&mut self) {
        self.slot_rows.clear();
        for (row, (index, entry)) in self
            .entries
            .iter_mut()
            .enumerate()
            .filter(|(_, entry)| {
                matches!(entry.action, MenuAction::SaveSlot | MenuAction::LoadSlot)
            })
            .enumerate()
        {
            let base = if self.page == MenuPageId::Save {
                if self.list_page == 0 {
                    0
                } else {
                    8 + (self.list_page - 1) * 9
                }
            } else {
                self.list_page * 9
            };
            let slot_index = self
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| {
                    self.page != MenuPageId::Save
                        || (slot.source == super::SaveSlotSource::Native
                            && slot.slot != 0
                            && slot.slot != 1)
                })
                .skip(base)
                .nth(row)
                .map(|(index, _)| index);
            let slot = slot_index.and_then(|index| self.slots.get(index));
            entry.text = slot
                .map(|slot| slot.description.chars().take(40).collect())
                .unwrap_or_default();
            entry.grayed = slot.is_none();
            if let Some(slot_index) = slot_index {
                self.slot_rows.insert(index, slot_index);
            }
        }
        if self
            .selected
            .is_none_or(|index| !self.entries[index].eligible())
        {
            self.selected = self.entries.iter().position(|entry| entry.eligible());
        }
        self.dirty = true;
    }

    fn change_list_page(&mut self, direction: isize) {
        self.list_page = (self.list_page as isize + direction).max(0) as usize;
        self.fill_load_rows();
        self.selected = self.entries.iter().position(MenuItem::eligible);
    }

    fn navigate(&mut self, direction: isize) -> bool {
        let Some(selected) = self.selected else {
            return false;
        };
        let len = self.entries.len();
        for step in 1..=len {
            let index =
                (selected as isize + direction * step as isize).rem_euclid(len as isize) as usize;
            if self.entries[index].eligible() {
                self.selected = Some(index);
                self.unavailable = None;
                return true;
            }
        }
        false
    }
}

#[derive(Default, TypePath)]
struct MenuLoader;
impl AssetLoader for MenuLoader {
    type Asset = MenuAsset;
    type Settings = ();
    type Error = anyhow::Error;
    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<MenuAsset, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let menu: MenuAsset = serde_json::from_slice(&bytes)?;
        menu.validate()?;
        Ok(menu)
    }
    fn extensions(&self) -> &[&str] {
        &["menu"]
    }
}

#[derive(Resource)]
struct MenuAssetsRegistered;

/// Register the shared cache type and loader without replacing assets held by another plugin.
pub(super) fn register_assets(app: &mut App) {
    if app.world().contains_resource::<MenuAssetsRegistered>() {
        return;
    }
    if !app.world().contains_resource::<Assets<MenuAsset>>() {
        app.init_asset::<MenuAsset>();
    }
    app.init_asset_loader::<MenuLoader>()
        .insert_resource(MenuAssetsRegistered);
}

pub(super) fn register(app: &mut App) {
    register_assets(app);
    app.init_resource::<cyrus_game::random::EngineRandom>()
        .init_resource::<cyrus_game::preferences::Preferences>()
        .init_resource::<super::SaveLoadHost>()
        .init_resource::<LaunchRequest>()
        .add_message::<MovieRequest>()
        .add_message::<bevy::input::keyboard::KeyboardInput>()
        .add_systems(
            OnEnter(AppState::Menu),
            (pause_cameras, setup, load_unlocks).chain(),
        )
        .add_systems(OnEnter(AppState::InGame), restore_cameras)
        .add_systems(
            Update,
            (
                sync_thumbnail.before(drive),
                fit_image,
                super::last_game::drive.before(drive),
                description_text.before(drive),
                drive.before(cyrus_audio::ApplyPreferences),
                launch.after(drive),
                super::book_scene::present.after(drive),
            )
                .run_if(in_state(AppState::Menu)),
        )
        .add_systems(OnExit(AppState::Menu), cleanup)
        .add_systems(
            PreUpdate,
            super::gamepad::gamepad_keys.after(bevy::input::InputSystems),
        );
}

fn sync_thumbnail(capture: Option<Res<super::GameplayThumbnail>>, mut menu: ResMut<MenuState>) {
    let current = capture.and_then(|capture| capture.0.clone());
    if menu.gameplay_thumbnail != current {
        menu.gameplay_thumbnail = current;
        menu.dirty = true;
    }
}

// Only the browser host needs `commands`; the native book exits through its closing motion.
#[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))]
fn begin_quit(menu: &mut MenuState, commands: &mut Commands) {
    menu.quit_pending = false;
    // The browser host owns closing; the native book plays its closing motion first.
    #[cfg(target_arch = "wasm32")]
    commands.write_message(super::QuitRequest);
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(motion) = menu.motion.as_mut() {
            motion.close();
        }
        menu.closing = true;
    }
}

/// Session reset the New Game entry performs before its movie or world entry.
fn reset_for_new_game(commands: &mut Commands) {
    commands.queue(|world: &mut World| {
        world
            .resource_mut::<cyrus_script::script::ScriptActors>()
            .begin_new_game();
        // The session initializer reinitializes the movie table (preservation engine/movies.md).
        if let Some(mut unlocks) = world.get_resource_mut::<cyrus_game::MovieUnlocks>() {
            unlocks.reset();
        }
        // The original stops every sound channel before its New Game initializer
        // (preservation engine/menu.md); world entry does not.
        world.write_message(cyrus_audio::sound::SoundRequest::StopAll);
        if let Some(hud) = world.get_resource::<cyrus_script::script::ScriptHud>() {
            hud.begin_new_game();
        }
    });
}

/// Runs the launch request once the book has its opening motion, as a key press on the entry would.
pub(super) fn launch(
    mut request: ResMut<LaunchRequest>,
    menu: Res<MenuState>,
    mut commands: Commands,
    mut movies: MessageWriter<MovieRequest>,
) {
    if request.action.is_none()
        || menu.motion.is_none()
        || menu.movie.is_some()
        || menu.last_game.is_some()
        || menu.context != MenuContext::Startup
    {
        return;
    }
    match request.action.take() {
        Some(LaunchAction::NewGame) => {
            reset_for_new_game(&mut commands);
            movies.write(MovieRequest::NewGame);
        }
        Some(LaunchAction::Movie(index)) => {
            movies.write(MovieRequest::Menu(index));
        }
        None => {}
    }
}

fn setup(
    mut commands: Commands,
    assets: Res<AssetServer>,
    startup: Res<super::StartupPresentation>,
    (death, pause): (
        Option<Res<cyrus_script::script::DeathBookEntry>>,
        Option<Res<cyrus_game::PauseBookEntry>>,
    ),
    last_game: Option<Res<cyrus_script::script::LastGameEntry>>,
    mut dispatch: Option<ResMut<cyrus_script::script::DeathDispatch>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    if let Some(entry) = last_game.as_deref() {
        super::last_game::request_capture(&mut commands, &windows);
        commands.insert_resource(MenuState {
            context: MenuContext::LastGame,
            last_game: Some(super::last_game::Presentation::new(entry)),
            asset: if startup.menu == Handle::default() {
                assets.load("cache://menu/book.menu")
            } else {
                startup.menu.clone()
            },
            ..default()
        });
        return;
    }
    if let Some(dispatch) = dispatch.as_deref_mut() {
        dispatch.book_context = Some(if death.is_some() { 3 } else { 1 });
    }
    super::spawn_camera(&mut commands);
    commands.spawn((Sprite::default(), StartupContent));
    commands.insert_resource(MenuState {
        context: if death.is_some() {
            MenuContext::Death
        } else if pause.is_some() {
            MenuContext::InGame
        } else {
            MenuContext::Startup
        },
        entry_page: pause
            .as_ref()
            .map_or(MenuPageId::Main, |entry| entry.page.into()),
        main_disabled: match (&death, &pause) {
            (Some(entry), _) => [entry.override_group != 0; 2],
            (None, Some(_)) => [false; 2],
            (None, None) => [true, true],
        },
        asset: if startup.menu == Handle::default() {
            assets.load("cache://menu/book.menu")
        } else {
            startup.menu.clone()
        },
        ..default()
    });
}

/// Frame time, keyboard, real time and mouse buttons (absent in headless hosts;
/// Controls capture reads their releases).
type Inputs<'w> = (
    Res<'w, Time>,
    Res<'w, ButtonInput<KeyCode>>,
    Res<'w, Time<Real>>,
    Option<Res<'w, ButtonInput<MouseButton>>>,
    Option<Res<'w, cyrus_script::player::input::JoystickState>>,
    // The debug flycam owns the keyboard while it is enabled, as it owns the player's in a world.
    Option<Res<'w, cyrus_script::player::input::InputSuppressed>>,
);

type MenuRuntime<'w, 's> = (
    ResMut<'w, cyrus_game::preferences::Preferences>,
    ResMut<'w, cyrus_script::player::input::PlayerBindings>,
    Commands<'w, 's>,
    ResMut<'w, NextState<AppState>>,
    ResMut<'w, super::SaveLoadHost>,
);

fn description_text(
    mut events: MessageReader<bevy::input::keyboard::KeyboardInput>,
    mut menu: ResMut<MenuState>,
    flying: Option<Res<cyrus_script::player::input::InputSuppressed>>,
) {
    // The debug flycam owns the keyboard while it is enabled, so its keys do not type.
    if flying.is_some_and(|flying| flying.0) {
        events.clear();
        return;
    }
    for event in events.read() {
        if event.state != bevy::input::ButtonState::Pressed
            || matches!(
                event.key_code,
                KeyCode::Enter | KeyCode::Backspace | KeyCode::Escape
            )
        {
            continue;
        }
        if let Some(editor) = &mut menu.description_editor
            && let Some(text) = &event.text
        {
            editor.append(text);
            menu.dirty = true;
        }
    }
}

pub(super) fn drive(
    assets: (Res<AssetServer>, Res<Assets<MenuAsset>>),
    (launch, clock, mut random): (
        Res<LaunchRequest>,
        Option<ResMut<SimulationClock>>,
        ResMut<cyrus_game::random::EngineRandom>,
    ),
    input: Inputs,
    mut menu: ResMut<MenuState>,
    mut images: ResMut<Assets<Image>>,
    mut output: (
        MessageWriter<AppExit>,
        Query<&mut Text, With<MenuNotice>>,
        MessageWriter<SoundCue>,
    ),
    runtime: MenuRuntime,
) {
    if menu.last_game.is_some() {
        return;
    }
    let (assets, definitions) = assets;
    let (mut preferences_state, mut bindings, mut commands, mut next, mut save_load) = runtime;
    if let Some(bevy::asset::LoadState::Failed(error)) = assets.get_load_state(menu.asset.id()) {
        if menu.unavailable.is_none() {
            let text = format!("Menu assets unavailable: {error}");
            error!("{text}");
            menu.unavailable = Some(text.clone());
            notice(&mut commands, &assets, text);
        }
        return;
    }
    let Some(book) = definitions.get(&menu.asset) else {
        return;
    };
    let Some(mut clock) = clock else {
        match SimulationClock::new(book.clock) {
            Ok(clock) => commands.insert_resource(clock),
            Err(error) => {
                let text = format!("Menu clock unavailable: {error:#}");
                if menu.unavailable.as_ref() != Some(&text) {
                    notice(&mut commands, &assets, text.clone());
                    menu.unavailable = Some(text);
                }
                menu.ready = false;
            }
        }
        return;
    };
    if clock.settings() != book.clock {
        menu.ready = false;
        let text = "Menu clock settings differ from the active game's installed settings.";
        if menu.unavailable.as_deref() != Some(text) {
            notice(&mut commands, &assets, text.into());
            menu.unavailable = Some(text.into());
        }
        return;
    }
    let sample = bios_tick(input.2.elapsed());
    let timing = menu.timing.get_or_insert_with(|| MenuTiming {
        checkpoint: clock.checkpoint(),
        last_tick: sample,
    });
    let menu_tick = timing.last_tick != sample;
    if menu.preferences.is_none() {
        menu.preferences = Some(match preferences_state.menu().clone() {
            Ok(Some(preferences)) => preferences,
            Ok(None) => {
                let mut defaults = book.defaults.clone();
                // Older exported menus predate explicit setting ownership.
                defaults.overrides = Some(Default::default());
                defaults
            }
            Err(error) => {
                let message =
                    format!("Menu preferences unavailable: {error}. Changes are disabled.");
                menu.persistence_error = Some(message.clone());
                menu.unavailable = Some(message.clone());
                notice(&mut commands, &assets, message);
                book.defaults.clone()
            }
        });
        menu.selections = book
            .pages
            .iter()
            .map(|(id, page)| (*id, page.selected))
            .collect();
        menu.repeat_seconds = book.repeat_seconds;
        let frames = std::array::from_fn(|i| book.models[i].frames.len());
        menu.motion = Some(match menu.context {
            MenuContext::Startup => BookMotion::opening(frames),
            MenuContext::InGame if menu.entry_page.is_settings() => {
                BookMotion::settled_on(menu.entry_page, frames)
            }
            MenuContext::InGame if menu.entry_page != MenuPageId::Main => {
                BookMotion::settled(frames)
            }
            MenuContext::Death | MenuContext::InGame => BookMotion::death_entry(frames),
            MenuContext::LastGame => return,
        });
        // The first page opened needs no transition; a settings shortcut never shows the main page.
        if !menu.entry_page.is_settings() {
            menu.open(book, MenuPageId::Main);
        }
        if menu.entry_page != MenuPageId::Main {
            let entry_page = menu.entry_page;
            menu.open(book, entry_page);
            if entry_page.is_slot_list()
                && let Err(error) = save_load.start(super::SaveLoadRequest::List)
            {
                menu.unavailable = Some(error);
            }
        }
        menu.blink_on = true;
        apply_bindings(&menu, &mut bindings);
    }
    if let Some(result) = save_load.take_result() {
        match result {
            Ok(_) if menu.quit_pending => begin_quit(&mut menu, &mut commands),
            Ok(value) if value.get("slots").is_some() => {
                match serde_json::from_value::<Vec<super::SaveSlot>>(value["slots"].clone()) {
                    Ok(slots) => {
                        menu.slots = slots;
                        menu.unavailable = menu.persistence_error.clone();
                        if menu.page.is_slot_list() {
                            menu.fill_load_rows();
                        }
                    }
                    Err(error) => menu.unavailable = Some(format!("Save list: {error}")),
                }
            }
            Ok(value) if value.get("deleted").is_some() || value.get("slot").is_some() => {
                if let Err(error) = save_load.start(super::SaveLoadRequest::List) {
                    menu.unavailable = Some(error);
                }
            }
            Ok(_) => {}
            Err(error) => {
                menu.quit_pending = false;
                menu.unavailable = Some(error);
            }
        }
        menu.dirty = true;
    }
    if menu.resume_game {
        menu.resume_game = false;
        next.set(AppState::InGame);
        return;
    }
    if let Some(route) = menu.enter_world.take() {
        begin_world_entry(
            &mut commands,
            &mut images,
            &mut next,
            book,
            route,
            &mut random,
        );
        menu.ready = false;
        return;
    }
    // Keep the title visible until the launch action has handed off to its movie/world.
    if menu.movie.is_some() || (menu.context == MenuContext::Startup && launch.action.is_some()) {
        menu.ready = false;
        return;
    }
    let mut moving = menu.motion.as_ref().is_some_and(BookMotion::busy);
    if moving
        && menu_tick
        && let Some(motion) = menu.motion.as_mut()
    {
        motion.tick(|effect| {
            output.2.write(flat_sound(effect));
        });
    }
    if menu_tick {
        clock.advance(sample);
        if let Some(timing) = menu.timing.as_mut() {
            timing.last_tick = sample;
        }
    }
    if menu.closing && !moving && menu_tick {
        output.0.write(AppExit::Success);
        return;
    }
    let keys = &input.1;
    let previous = (menu.page, menu.selected, menu.capturing, menu.blink_on);
    let flying = input.5.as_deref().is_some_and(|suppressed| suppressed.0);
    if !moving && !menu.closing && !save_load.busy() && !flying {
        if let Some(mut editor) = menu.description_editor.take() {
            let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
            if keys.just_pressed(KeyCode::Escape) {
                menu.dirty = true;
            } else if keys.just_pressed(KeyCode::Enter)
                && !shift
                && let Some(request) = editor.request()
            {
                if let Err(error) = save_load.start(request) {
                    menu.unavailable = Some(error);
                }
                menu.dirty = true;
            } else {
                if keys.just_pressed(KeyCode::Backspace) {
                    if shift {
                        editor.append("\r");
                    } else {
                        editor.text.pop();
                    }
                }
                if keys.just_pressed(KeyCode::Enter) && shift {
                    editor.append("\u{b}");
                }
                menu.description_editor = Some(editor);
                menu.dirty = true;
            }
        } else if let Some(mut confirmation) = menu.delete_confirmation.take() {
            let logical = bindings.sample_with_mouse(keys, input.3.as_deref());
            let result = confirmation.dialog.update(
                sample,
                super::confirmation::ConfirmationInput {
                    up: logical.forward,
                    down: logical.backward,
                    enter: keys.pressed(KeyCode::Enter),
                    action_d: logical.action,
                },
            );
            match result {
                Some(super::confirmation::ConfirmationChoice::Yes) => {
                    if let Err(error) = save_load.start(super::SaveLoadRequest::Delete {
                        slot: confirmation.slot.slot,
                        revision: confirmation.slot.revision,
                    }) {
                        menu.unavailable = Some(error);
                    }
                }
                Some(super::confirmation::ConfirmationChoice::No) => {}
                None => menu.delete_confirmation = Some(confirmation),
            }
            menu.dirty = true;
        } else if menu.page.is_slot_list() && keys.just_pressed(KeyCode::Delete) {
            let slot = menu
                .selected
                .and_then(|index| menu.slot_rows.get(&index))
                .and_then(|row| menu.slots.get(*row))
                .cloned();
            if let Some(slot) = slot {
                if slot.source != super::SaveSlotSource::Native {
                    menu.unavailable =
                        Some(format!("Original save slot {} is read-only.", slot.slot));
                    menu.dirty = true;
                    return;
                }
                menu.unavailable = menu.persistence_error.clone();
                menu.delete_confirmation = Some(DeleteConfirmation {
                    slot,
                    dialog: super::confirmation::LastGameConfirmation::displayed(0, sample),
                    background: dialog_backdrop(),
                });
                menu.dirty = true;
            }
        } else if menu.page.is_slot_list() && keys.just_pressed(KeyCode::PageDown) {
            menu.change_list_page(1);
        } else if menu.page.is_slot_list() && keys.just_pressed(KeyCode::PageUp) {
            menu.change_list_page(-1);
        } else if menu.capturing.is_some() {
            menu.blink_seconds += input.0.delta_secs();
            // Blink cadence is presentation policy; the original toggles on menu updates.
            if menu.blink_seconds >= 0.25 {
                menu.blink_on = !menu.blink_on;
                menu.blink_seconds %= 0.25;
            }
            if keys.just_pressed(KeyCode::Escape) {
                menu.capturing = None;
            } else {
                let captured = Input::captured(Devices {
                    keys: Some(keys),
                    mouse: input.3.as_deref(),
                    joystick: input.4.as_deref(),
                });
                if let Some(captured) = captured {
                    if captured.reserved() {
                        menu.unavailable = Some("That key is reserved.".into());
                        output.2.write(flat_sound(18));
                    } else if let (Some(mut preferences), Some(capturing)) =
                        (menu.preferences.clone(), menu.capturing)
                    {
                        preferences.rebind((capturing - 710) as usize, captured.into());
                        if persist(&mut menu, preferences, &mut preferences_state) {
                            menu.capturing = None;
                            apply_bindings(&menu, &mut bindings);
                            output.2.write(flat_sound(13));
                        }
                    }
                }
            }
        } else if keys.just_released(KeyCode::Escape) {
            if menu.page != MenuPageId::Main {
                let target = menu.page.parent();
                menu.open(book, target);
            } else if menu.context.is_from_world() && !menu.main_disabled[1] {
                next.set(AppState::InGame);
            }
        } else {
            let directions = [
                (KeyCode::ArrowUp, -1, false),
                (KeyCode::ArrowDown, 1, false),
                (KeyCode::ArrowLeft, -1, true),
                (KeyCode::ArrowRight, 1, true),
            ];
            let held: Vec<_> = directions
                .into_iter()
                .filter(|(key, _, _)| keys.pressed(*key))
                .collect();
            if held.len() != 1 {
                menu.held_seconds = 0.0;
            } else {
                let (key, direction, adjust) = held[0];
                menu.held_seconds += input.0.delta_secs();
                if keys.just_pressed(key) || menu.held_seconds >= menu.repeat_seconds {
                    menu.held_seconds = 0.0;
                    let changed = if adjust {
                        adjust_value(
                            book,
                            &mut menu,
                            direction as i32,
                            false,
                            &mut preferences_state,
                        )
                    } else {
                        menu.navigate(direction)
                    };
                    if changed {
                        output.2.write(flat_sound(13));
                    }
                }
            }
            // The book activates on Enter or the keyboard-slot jump key only.
            let activation = bindings.keyboard(Action::Jump).is_some_and(
                |input| matches!(input, Input::Key(scan) if keys.just_pressed(scan.key())),
            );
            if (keys.just_pressed(KeyCode::Enter) || activation)
                && activate(
                    &mut menu,
                    book,
                    &mut commands,
                    &mut next,
                    &mut save_load,
                    &mut preferences_state,
                    &mut output.2,
                )
            {
                return;
            }
        }
    }
    moving |= menu.motion.as_ref().is_some_and(BookMotion::busy);
    let page = menu.page;
    let selected = menu.selected;
    menu.selections.insert(page, selected);
    menu.dirty |= previous != (menu.page, menu.selected, menu.capturing, menu.blink_on);
    if menu.dirty {
        match super::menu_raster::paint(book, &menu) {
            Ok(painted) => {
                menu.painted = Some(painted);
                menu.ready = !moving && !menu.closing;
                menu.dirty = false;
            }
            Err(error) => {
                menu.ready = false;
                menu.unavailable = Some(format!("Menu rendering unavailable: {error}"));
            }
        }
    }
    if !menu.dirty {
        menu.ready = !moving && !menu.closing;
    }
    let message = menu.unavailable.clone().unwrap_or_default();
    if let Ok(mut notice) = output.1.single_mut() {
        **notice = message;
    } else if !message.is_empty() {
        notice(&mut commands, &assets, message);
    }
}

/// Dispatch an eligible installed action after motion, modal and storage admission.
/// True means New Game handed control to the movie/world pipeline.
fn activate(
    menu: &mut MenuState,
    book: &MenuAsset,
    commands: &mut Commands,
    next: &mut NextState<AppState>,
    save_load: &mut super::SaveLoadHost,
    preferences: &mut cyrus_game::preferences::Preferences,
    sounds: &mut MessageWriter<SoundCue>,
) -> bool {
    let Some(index) = menu.selected else {
        return false;
    };
    let entry = menu.entries[index].clone();
    if let Some(page) = entry.action.destination() {
        menu.open(book, page);
        if page.is_slot_list()
            && let Err(error) = save_load.start(super::SaveLoadRequest::List)
        {
            menu.unavailable = Some(error);
        }
        return false;
    }
    match entry.action {
        MenuAction::Continue if menu.context.is_from_world() && !menu.main_disabled[1] => {
            next.set(AppState::InGame);
        }
        MenuAction::Quit if menu.context.is_from_world() => {
            // Preservation engine/menu.md: Quit saves the live world, or removes
            // the automatic save once the death override is active.
            let request = if menu.main_disabled[0] {
                Some(super::SaveLoadRequest::DiscardAutoSave)
            } else {
                menu.gameplay_thumbnail
                    .is_some()
                    .then_some(super::SaveLoadRequest::AutoSave)
            };
            match request.map(|request| save_load.start(request)) {
                None => begin_quit(menu, commands),
                Some(Ok(())) => menu.quit_pending = true,
                Some(Err(error)) => menu.unavailable = Some(error),
            }
        }
        MenuAction::Quit => begin_quit(menu, commands),
        MenuAction::NewGame => {
            reset_for_new_game(commands);
            commands.write_message(MovieRequest::NewGame);
            menu.ready = false;
            return true;
        }
        MenuAction::LoadSlot => {
            if let Some(slot) = menu
                .slot_rows
                .get(&index)
                .and_then(|row| menu.slots.get(*row))
            {
                match slot.load_request() {
                    Ok(request) => {
                        if matches!(request, super::SaveLoadRequest::ImportOriginal { .. }) {
                            menu.unavailable = Some(super::ORIGINAL_IMPORT_LIMITATION.into());
                            menu.dirty = true;
                        }
                        if let Err(error) = save_load.start(request) {
                            menu.unavailable = Some(error);
                        }
                    }
                    Err(error) => menu.unavailable = Some(error),
                }
            }
        }
        MenuAction::NewSave | MenuAction::SaveSlot => {
            let slot = menu
                .slot_rows
                .get(&index)
                .and_then(|row| menu.slots.get(*row))
                .cloned();
            if entry.action == MenuAction::NewSave || slot.is_some() {
                menu.description_editor = Some(super::save_load::DescriptionEditor {
                    text: slot
                        .as_ref()
                        .map(|slot| slot.description.clone())
                        .unwrap_or_default(),
                    slot,
                    background: dialog_backdrop(),
                });
                menu.dirty = true;
            }
        }
        MenuAction::Subtitles | MenuAction::MovieInterlace | MenuAction::Speech => {
            if adjust_value(book, menu, 0, true, preferences) {
                sounds.write(flat_sound(13));
            }
        }
        MenuAction::SoundVolume | MenuAction::MusicVolume => {}
        MenuAction::Movie(movie) => {
            menu.unavailable = None;
            commands.write_message(MovieRequest::Menu(usize::from(movie)));
        }
        MenuAction::Binding(_) => {
            menu.capturing = Some(i32::from(entry.action));
            menu.blink_on = true;
            menu.blink_seconds = 0.0;
        }
        _ => {
            menu.unavailable = Some(format!("{} is not implemented yet.", entry.text));
        }
    }
    false
}

impl MenuState {
    fn open(&mut self, book: &MenuAsset, page: MenuPageId) {
        if !self.entries.is_empty() {
            if let Some(motion) = self.motion.as_mut()
                && let Err(error) = motion.navigate(self.page, page)
            {
                self.unavailable = Some(error);
                return;
            }
            self.selections.insert(self.page, self.selected);
        }
        self.page = page;
        self.list_page = 0;
        self.entries = book.pages[&page]
            .entries
            .iter()
            .enumerate()
            .map(|(index, e)| {
                let mut item = e.item.clone();
                item.grayed |= self.main_entry_disabled(page, index);
                // Entries for movies 1 through 14 stay hidden until their movie has played.
                item.visible |=
                    movie_entry_unlocked(page, i32::from(item.action), self.movie_unlocks);
                item
            })
            .collect();
        if page.is_slot_list() {
            self.fill_load_rows();
        }
        let start = self.selections.get(&page).copied().flatten().unwrap_or(0);
        self.selected = (0..self.entries.len())
            .map(|step| (start + step) % self.entries.len())
            .find(|index| self.entries[*index].eligible());
        self.selections.insert(page, self.selected);
        self.unavailable = self.persistence_error.clone();
        self.capturing = None;
        self.held_seconds = 0.0;
        self.dirty = true;
    }
}

fn flat_sound(effect: usize) -> SoundCue {
    SoundCue::Flat {
        effect,
        volume: 0,
        rate_offset_hz: 0,
    }
}

#[derive(Component)]
pub(super) struct MenuNotice;
pub(super) fn notice(commands: &mut Commands, assets: &AssetServer, text: String) {
    commands.spawn((
        StartupContent,
        MenuNotice,
        Text::new(text),
        TextFont {
            font: assets.load("cache://menu/font.ttf").into(),
            font_size: FontSize::Px(20.0),
            ..default()
        },
        Node {
            position_type: PositionType::Absolute,
            bottom: px(8),
            left: px(8),
            ..default()
        },
    ));
}
fn cleanup(
    mut commands: Commands,
    mut menu: ResMut<MenuState>,
    clock: Option<ResMut<SimulationClock>>,
    time: Res<Time<Real>>,
    restored: Option<Res<cyrus_game::RestoredSessionEntry>>,
    death: Option<Res<cyrus_script::script::DeathBookEntry>>,
    actors: Option<ResMut<cyrus_script::script::ScriptActors>>,
) {
    if death.is_some() {
        if restored.is_none()
            && let Some(mut actors) = actors
            && let Err(error) = actors.finish_death_book()
        {
            actors.report_runtime_error(format!("{error:#}"));
        }
        commands.remove_resource::<cyrus_script::script::DeathBookEntry>();
    }
    if restored.is_none()
        && let Some(mut clock) = clock
        && let Some(timing) = menu.timing.take()
    {
        clock.restore(timing.checkpoint, bios_tick(time.elapsed()));
    }
    commands.remove_resource::<cyrus_script::script::LastGameEntry>();
    commands.remove_resource::<super::last_game::CapturedFrame>();
    commands.remove_resource::<MenuState>();
    commands.remove_resource::<super::book_scene::BookScene>();
    commands.remove_resource::<cyrus_script::PausedGameplay>();
    commands.remove_resource::<cyrus_game::PauseBookEntry>();
}

/// Whether a Movies-page entry (actions 302 through 315, movies 1 through 14) has been unlocked.
fn movie_entry_unlocked(page: MenuPageId, action: i32, unlocks: cyrus_game::MovieUnlocks) -> bool {
    page == MenuPageId::Movies
        && (302..=315).contains(&action)
        && unlocks.is_unlocked((action - 301) as usize)
}

/// The book starts from the session's movie unlock flags.
fn load_unlocks(unlocks: Option<Res<cyrus_game::MovieUnlocks>>, menu: Option<ResMut<MenuState>>) {
    if let (Some(unlocks), Some(mut menu)) = (unlocks, menu) {
        menu.movie_unlocks = *unlocks;
    }
}

#[derive(Component)]
pub(super) struct BookPausedCamera;

/// A gameplay 3D camera, not the book's own.
type ActiveGameplayCamera = super::view3d::GameplayCameras;

fn pause_cameras(
    mut commands: Commands,
    mut cameras: Query<(Entity, &mut Camera), ActiveGameplayCamera>,
    confirmation: Option<Res<cyrus_script::script::LastGameEntry>>,
    death: Option<Res<cyrus_script::script::DeathBookEntry>>,
    pause: Option<Res<cyrus_game::PauseBookEntry>>,
    clock: Option<Res<SimulationClock>>,
) {
    if confirmation.is_some() {
        return;
    }
    // Every book entry stops all sound channels first (preservation engine/menu.md).
    if pause.is_some() || death.is_some() {
        commands.queue(|world: &mut World| {
            world.write_message(cyrus_audio::sound::SoundRequest::StopAll);
        });
    }
    let mut active_cameras = Vec::new();
    for (entity, mut camera) in &mut cameras {
        if camera.is_active {
            active_cameras.push(entity);
            camera.is_active = false;
            commands.entity(entity).insert(BookPausedCamera);
        }
    }
    if (pause.is_some() || death.is_some_and(|entry| entry.override_group == 0))
        && let Some(clock) = clock
    {
        commands.insert_resource(cyrus_script::PausedGameplay {
            clock: clock.clone(),
            active_cameras,
        });
    }
}

fn restore_cameras(
    mut commands: Commands,
    mut cameras: Query<(Entity, &mut Camera), With<BookPausedCamera>>,
) {
    for (entity, mut camera) in &mut cameras {
        camera.is_active = true;
        commands.entity(entity).remove::<BookPausedCamera>();
    }
}

/// Enter the retail starting world after a completed New Game introduction.
fn begin_world_entry(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    next: &mut NextState<AppState>,
    book: &MenuAsset,
    route: NewGameRoute,
    random: &mut cyrus_game::random::EngineRandom,
) {
    commands.insert_resource(cyrus_world::lifecycle::SceneRequest(
        book.new_game.world.to_string(),
    ));
    commands.insert_resource(cyrus_script::player::placement::MarkerEntry {
        marker: book.new_game.marker as usize,
        heading: route.heading(),
    });
    begin_world_loading(
        commands,
        images,
        next,
        book,
        WorldLoadingBackground::Artwork {
            world: book.new_game.world,
            pictures: &book.new_game.loading,
        },
        random,
    );
    let entry = NewGameEntry {
        route,
        world: book.new_game.world,
        marker: book.new_game.marker as usize,
    };
    commands.queue(move |world: &mut World| {
        if !world.contains_resource::<cyrus_world::lifecycle::SceneLoadError>() {
            world.insert_resource(entry);
        }
    });
}

pub(super) enum WorldLoadingBackground<'a> {
    Artwork {
        world: u32,
        pictures: &'a [cyrus_assets::menu::MenuPicture],
    },
    Saved(&'a cyrus_assets::menu::MenuPicture),
}

pub(super) fn begin_world_loading(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    next: &mut NextState<AppState>,
    book: &MenuAsset,
    background: WorldLoadingBackground<'_>,
    random: &mut cyrus_game::random::EngineRandom,
) {
    commands.remove_resource::<NewGameEntry>();
    let (picture, artwork_world) = match background {
        WorldLoadingBackground::Saved(screen) => (screen, None),
        WorldLoadingBackground::Artwork { world, pictures } => {
            let variation = if pictures.len() == 1 {
                0
            } else {
                let selected = i32::try_from(pictures.len())
                    .map_err(anyhow::Error::from)
                    .and_then(|bound| random.rnd(bound));
                match selected {
                    Ok(frame) => frame as usize,
                    Err(error) => {
                        commands.insert_resource(cyrus_world::lifecycle::SceneLoadError(format!(
                            "world {world} loading artwork frame count {}: {error}",
                            pictures.len()
                        )));
                        return;
                    }
                }
            };
            (&pictures[variation], Some(world))
        }
    };
    // The book retains the paused player for Continue and Save. A fresh world entry must
    // replace it even when asset handles and the requested marker are unchanged.
    commands.queue(|world: &mut World| {
        let players = world
            .query_filtered::<Entity, With<cyrus_script::player::Player>>()
            .iter(world)
            .collect::<Vec<_>>();
        for player in players {
            world.despawn(player);
        }
    });
    commands.remove_resource::<cyrus_script::PausedGameplay>();
    commands.remove_resource::<cyrus_game::PauseBookEntry>();
    commands.remove_resource::<cyrus_world::lifecycle::PreparedWorld>();
    commands.remove_resource::<cyrus_world::lifecycle::SceneLoadError>();
    commands.remove_resource::<cyrus_world::lifecycle::PreparationProgress>();
    let image = images.add(Image::new(
        bevy::render::render_resource::Extent3d {
            width: picture.width.into(),
            height: picture.height.into(),
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        picture.rgba.clone(),
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    ));
    commands.insert_resource(super::StartGame {
        image,
        artwork_world,
        background: picture.rgba.clone(),
        font: book.new_game.font.clone(),
        progress: (0, 1),
        ..default()
    });
    next.set(AppState::Loading);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn observed_new_game_entry_binds_installed_destination_and_expires_on_reload() {
        let Ok(install) = cyrus_assets::install::GameInstall::locate(None) else {
            eprintln!("skipped: no install (New Game entry provenance)");
            return;
        };
        let cache = tempfile::tempdir().unwrap();
        cyrus_assets::startup::export_menu(&install, cache.path()).unwrap();
        let book: MenuAsset =
            serde_json::from_slice(&std::fs::read(cache.path().join("menu/book.menu")).unwrap())
                .unwrap();
        for route in [
            NewGameRoute::RetailIntroduction,
            NewGameRoute::SkippedIntroduction,
        ] {
            let mut world = World::new();
            world.init_resource::<MenuState>();
            let mut images = Assets::<Image>::default();
            let mut next = NextState::default();
            let mut random = cyrus_game::random::EngineRandom::default();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            begin_world_entry(
                &mut Commands::new(&mut queue, &world),
                &mut images,
                &mut next,
                &book,
                route,
                &mut random,
            );
            queue.apply(&mut world);
            // Book cleanup retires MenuState when the Introduction hands off to Loading.
            world.remove_resource::<MenuState>();
            let entry = *world.resource::<NewGameEntry>();
            assert_eq!(
                entry,
                NewGameEntry {
                    route,
                    world: book.new_game.world,
                    marker: book.new_game.marker as usize
                }
            );
            assert_eq!(
                world.resource::<cyrus_world::lifecycle::SceneRequest>().0,
                book.new_game.world.to_string()
            );
            let marker = world.resource::<cyrus_script::player::placement::MarkerEntry>();
            assert_eq!(marker.marker, entry.marker);
            assert_eq!(
                marker.heading,
                match route {
                    NewGameRoute::RetailIntroduction => 1024,
                    NewGameRoute::SkippedIntroduction => 0,
                }
            );
            begin_world_loading(
                &mut Commands::new(&mut queue, &world),
                &mut images,
                &mut next,
                &book,
                WorldLoadingBackground::Artwork {
                    world: book.new_game.world,
                    pictures: &book.new_game.loading,
                },
                &mut random,
            );
            queue.apply(&mut world);
            assert!(
                !world.contains_resource::<NewGameEntry>(),
                "same-world reload must expire provenance"
            );
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn installed_settings_input_emits_adjustment_cues_only_for_saved_changes() {
        use cyrus_game::preferences::{PreferenceKey, PreferenceStore, Preferences};
        struct Store(bool);
        impl PreferenceStore for Store {
            fn load(&self, _: PreferenceKey) -> anyhow::Result<Option<String>> {
                Ok(None)
            }
            fn save(&self, _: PreferenceKey, _: &str) -> anyhow::Result<()> {
                anyhow::ensure!(!self.0, "test write failure");
                Ok(())
            }
        }
        let root = std::env::var_os("REDGUARD_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard")
            });
        let Ok(install) = cyrus_assets::install::GameInstall::open(&root) else {
            eprintln!("skipped: no install (settings activation feedback)");
            return;
        };
        let cache =
            std::env::temp_dir().join(format!("cyrus-setting-feedback-{}", std::process::id()));
        cyrus_assets::startup::export_menu(&install, &cache).unwrap();
        let book: MenuAsset =
            serde_json::from_slice(&std::fs::read(cache.join("menu/book.menu")).unwrap()).unwrap();
        for (page, action, key, initial, expected, fail) in [
            (5, 504, KeyCode::Enter, 0, 1, false),
            (5, 505, KeyCode::Enter, 1, 0, false),
            (6, 603, KeyCode::Enter, 0, 1, false),
            (6, 603, KeyCode::Enter, 0, 0, true),
            (6, 601, KeyCode::ArrowRight, 19, 20, false),
            (6, 601, KeyCode::ArrowRight, 20, 20, false),
            (6, 601, KeyCode::ArrowLeft, 1, 0, false),
            (6, 601, KeyCode::ArrowLeft, 0, 0, false),
            (6, 602, KeyCode::ArrowRight, 19, 20, false),
            (6, 602, KeyCode::ArrowLeft, 1, 0, false),
            (6, 602, KeyCode::ArrowRight, 19, 19, true),
        ] {
            let mut app = App::new();
            app.add_plugins((
                MinimalPlugins,
                AssetPlugin::default(),
                bevy::state::app::StatesPlugin,
            ))
            .init_state::<AppState>()
            .init_asset::<MenuAsset>()
            .init_asset::<Image>()
            .init_asset::<Font>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(Preferences::new(Store(fail)))
            .init_resource::<cyrus_script::player::input::PlayerBindings>()
            .add_message::<AppExit>()
            .add_message::<SoundCue>()
            .init_resource::<crate::SaveLoadHost>()
            .init_resource::<LaunchRequest>()
            .init_resource::<cyrus_game::random::EngineRandom>()
            .insert_resource(SimulationClock::new(book.clock).unwrap())
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(60),
            ))
            .add_systems(Update, drive);
            let handle = app.world_mut().resource_mut::<Assets<MenuAsset>>().add(
                serde_json::from_slice::<MenuAsset>(&serde_json::to_vec(&book).unwrap()).unwrap(),
            );
            app.insert_resource(MenuState {
                asset: handle,
                context: MenuContext::InGame,
                entry_page: page.into(),
                ..default()
            });
            for _ in 0..12 {
                app.update();
            }
            let old = {
                let mut menu = app.world_mut().resource_mut::<MenuState>();
                assert!(menu.ready, "{:?}", menu.unavailable);
                menu.selected = menu
                    .entries
                    .iter()
                    .position(|entry| entry.action == MenuAction::from(action));
                assert!(menu.selected.is_some());
                menu.preferences
                    .as_mut()
                    .unwrap()
                    .values
                    .insert(action, initial);
                initial
            };
            app.world_mut().resource_mut::<Messages<SoundCue>>().clear();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            app.update();
            assert_eq!(
                app.world()
                    .resource::<MenuState>()
                    .preferences
                    .as_ref()
                    .unwrap()
                    .values[&action],
                expected
            );
            let cues: Vec<_> = app
                .world_mut()
                .resource_mut::<Messages<SoundCue>>()
                .drain()
                .collect();
            assert_eq!(
                cues.len(),
                usize::from(expected != old),
                "action {action}, {key:?}, initial {initial}: feedback must follow a saved change"
            );
            if expected == old {
                assert!(
                    app.world()
                        .resource::<Preferences>()
                        .menu()
                        .as_ref()
                        .unwrap()
                        .is_none()
                );
                continue;
            }
            let saved = app
                .world()
                .resource::<Preferences>()
                .menu()
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap();
            assert_eq!(saved.overrides, Some([action].into()));
            let mut audio = cyrus_assets::sound::SoundSettings::parse(
                "[system]\nvolume=255\nredbook_volume=200",
            );
            audio.apply_menu(saved);
            assert_eq!(
                audio.master_volume,
                if action == 601 {
                    cyrus_assets::sound::slider_volume(expected)
                } else {
                    255
                }
            );
            assert_eq!(
                audio.redbook_volume,
                if action == 602 {
                    cyrus_assets::sound::slider_volume(expected)
                } else {
                    200
                }
            );
            assert!(matches!(
                cues[0],
                SoundCue::Flat {
                    effect: 13,
                    volume: 0,
                    rate_offset_hz: 0
                }
            ));
        }
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn default_book_waits_and_explicit_new_game_shortcut_runs() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Messages<MovieRequest>>();
        world.init_resource::<cyrus_script::script::ScriptActors>();
        world.init_resource::<Messages<cyrus_audio::sound::SoundRequest>>();
        world.insert_resource(super::super::StartupPresentation::without_splash());
        world.insert_resource(MenuState {
            motion: Some(BookMotion::opening([1; 5])),
            ..default()
        });
        world.insert_resource(LaunchRequest::default());
        world.run_system_once(launch).unwrap();
        assert_eq!(world.resource::<LaunchRequest>().action, None);
        assert!(
            world
                .resource_mut::<Messages<MovieRequest>>()
                .drain()
                .next()
                .is_none()
        );
        world.insert_resource(LaunchRequest::new(true, None, false));
        world.run_system_once(launch).unwrap();
        assert!(matches!(
            world
                .resource_mut::<Messages<MovieRequest>>()
                .drain()
                .next(),
            Some(MovieRequest::NewGame)
        ));
    }

    #[test]
    fn launch_request_runs_once_and_only_when_the_startup_book_is_open() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Messages<MovieRequest>>();
        world.insert_resource(LaunchRequest::new(false, Some(3), false));
        world.init_resource::<MenuState>();
        world.run_system_once(launch).unwrap();
        assert_eq!(
            world.resource::<LaunchRequest>().action,
            Some(LaunchAction::Movie(3))
        );
        world.resource_mut::<MenuState>().motion = Some(BookMotion::opening([1; 5]));
        world.run_system_once(launch).unwrap();
        world.run_system_once(launch).unwrap();
        assert_eq!(world.resource::<LaunchRequest>().action, None);
        let movies: Vec<_> = world
            .resource_mut::<Messages<MovieRequest>>()
            .drain()
            .collect();
        assert!(matches!(movies.as_slice(), [MovieRequest::Menu(3)]));
        assert_eq!(
            LaunchRequest::new(true, None, true).action,
            Some(LaunchAction::NewGame)
        );
    }

    #[test]
    fn restored_entry_does_not_resume_the_replaced_menu_clock() {
        let mut clock = SimulationClock::new(cyrus_assets::script::ClockSettings {
            normal_frame_rate: 24,
            min_frame_rate: 6,
            max_frame_rate: 300,
            use_smooth_fps: false,
            use_smooth_divisor: false,
        })
        .unwrap();
        let checkpoint = clock.checkpoint();
        clock.advance(18);
        let expected = serde_json::to_value(clock.snapshot()).unwrap();
        let mut app = App::new();
        app.insert_resource(clock)
            .insert_resource(Time::<Real>::default())
            .insert_resource(cyrus_game::RestoredSessionEntry)
            .insert_resource(MenuState {
                timing: Some(MenuTiming {
                    checkpoint,
                    last_tick: 18,
                }),
                ..default()
            })
            .add_systems(Update, cleanup);
        app.update();
        assert!(!app.world().contains_resource::<MenuState>());
        assert_eq!(
            serde_json::to_value(app.world().resource::<SimulationClock>().snapshot()).unwrap(),
            expected
        );
    }

    #[test]
    fn menu_exit_restores_saved_clock_without_resetting_menu_warmup_or_last_step() {
        let mut clock = SimulationClock::new(cyrus_assets::script::ClockSettings {
            normal_frame_rate: 24,
            min_frame_rate: 6,
            max_frame_rate: 300,
            use_smooth_fps: false,
            use_smooth_divisor: false,
        })
        .unwrap();
        let checkpoint = clock.checkpoint();
        let menu_step = clock.advance(18);
        let mut time = Time::<Real>::default();
        time.advance_by(std::time::Duration::from_secs(10));
        let sample = bios_tick(time.elapsed());
        let mut app = App::new();
        app.insert_resource(clock)
            .insert_resource(time)
            .insert_resource(MenuState {
                timing: Some(MenuTiming {
                    checkpoint,
                    last_tick: 18,
                }),
                ..default()
            })
            .add_systems(Update, cleanup);
        app.update();
        assert!(!app.world().contains_resource::<MenuState>());
        let mut clock = app.world_mut().resource_mut::<SimulationClock>();
        assert_eq!(clock.step(), menu_step);
        for _ in 0..11 {
            assert_eq!(clock.advance(sample).nominal_ticks, 1);
        }
        assert_eq!(clock.advance(sample).frame_scale, 512);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn assert_original_keyboard_request(app: &mut App, row: usize) {
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Ok(serde_json::json!({"slots": [{
                "source": {"type":"original", "world_id":15},
                "slot": 2, "description":"Original harbour", "revision":""
            }]})));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        app.world_mut().resource_mut::<MenuState>().selected = Some(row);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert!(matches!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request(),
            Some(crate::SaveLoadRequest::ImportOriginal {
                slot: 2,
                world_id: 15
            })
        ));
        assert_eq!(
            app.world().resource::<MenuState>().unavailable.as_deref(),
            Some(crate::ORIGINAL_IMPORT_LIMITATION)
        );
        // Restore the native row for the remainder of the deletion test.
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Ok(serde_json::json!({"slots": [{
                "slot":17, "description":"Harbour save", "revision":"harbour-r1"
            }]})));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .start(crate::SaveLoadRequest::List)
            .unwrap();
        // Model the host taking the refresh before the caller supplies its result.
        // Otherwise this stale request is mistaken for a dialog-owned operation.
        assert!(matches!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request(),
            Some(crate::SaveLoadRequest::List)
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn installed_death_book_restricts_resume_and_never_loads_a_fresh_world() {
        use cyrus_assets::install::GameInstall;
        let root = std::env::var_os("REDGUARD_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard")
            });
        let Ok(install) = GameInstall::open(&root) else {
            eprintln!("skipped: no install (death book)");
            return;
        };
        let cache = std::env::temp_dir().join(format!("cyrus-death-book-{}", std::process::id()));
        cyrus_assets::startup::export_menu(&install, &cache).unwrap();
        let book: MenuAsset =
            serde_json::from_slice(&std::fs::read(cache.join("menu/book.menu")).unwrap()).unwrap();
        let clock = SimulationClock::new(book.clock).unwrap();
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::state::app::StatesPlugin,
        ))
        .init_state::<AppState>()
        .init_asset::<MenuAsset>()
        .init_asset::<Image>()
        .init_asset::<Font>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<cyrus_game::preferences::Preferences>()
        .init_resource::<cyrus_script::player::input::PlayerBindings>()
        .add_message::<AppExit>()
        .add_message::<SoundCue>()
        .init_resource::<crate::SaveLoadHost>()
        .init_resource::<LaunchRequest>()
        .init_resource::<cyrus_game::random::EngineRandom>()
        .insert_resource(clock)
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(60),
        ))
        .add_systems(Update, drive);
        let handle = app
            .world_mut()
            .resource_mut::<Assets<MenuAsset>>()
            .add(book);
        app.insert_resource(super::super::StartupPresentation {
            menu: handle,
            ..default()
        });
        app.insert_resource(cyrus_script::script::DeathBookEntry { override_group: 74 });
        bevy::ecs::system::RunSystemOnce::run_system_once(app.world_mut(), setup).unwrap();
        for _ in 0..12 {
            app.update();
        }
        let menu = app.world().resource::<MenuState>();
        assert!(menu.ready, "{:?}", menu.unavailable);
        assert!(menu.entries[0].grayed);
        assert!(menu.entries[5].grayed);
        assert_ne!(menu.selected, Some(0));
        assert_ne!(menu.selected, Some(5));
        // An installed but unsupported action keeps its label and reports unavailability.
        let selected = menu.selected.unwrap();
        let installed = menu.entries[selected].clone();
        app.world_mut().resource_mut::<MenuState>().entries[selected].action =
            MenuAction::Unavailable(999);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert_eq!(
            app.world().resource::<MenuState>().unavailable.as_deref(),
            Some(format!("{} is not implemented yet.", installed.text).as_str())
        );
        assert!(matches!(
            app.world().resource::<NextState<AppState>>(),
            NextState::Unchanged
        ));
        app.world_mut().resource_mut::<MenuState>().entries[selected] = installed;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Escape);
        app.update();
        assert!(matches!(
            app.world().resource::<NextState<AppState>>(),
            NextState::Unchanged
        ));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        let load = app
            .world()
            .resource::<MenuState>()
            .entries
            .iter()
            .position(|entry| entry.action == MenuAction::Load)
            .unwrap();
        app.world_mut().resource_mut::<MenuState>().selected = Some(load);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<MenuState>().page, MenuPageId::Load);
        assert!(matches!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request(),
            Some(crate::SaveLoadRequest::List)
        ));
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Ok(serde_json::json!({"slots": [{
                "slot": 17, "description": "Harbour save", "revision": "harbour-r1"
            }]})));
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        for _ in 0..100 {
            app.update();
        }
        let row = app
            .world()
            .resource::<MenuState>()
            .entries
            .iter()
            .position(|entry| entry.action == MenuAction::LoadSlot && entry.eligible())
            .unwrap();
        app.world_mut().resource_mut::<MenuState>().selected = Some(row);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert!(matches!(
            app.world_mut().resource_mut::<crate::SaveLoadHost>().take_request(),
            Some(crate::SaveLoadRequest::Load { slot: 17, revision }) if revision == "harbour-r1"
        ));
        assert_original_keyboard_request(&mut app, row);
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Err("save slot 17 changed; refresh the save list".into()));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        assert_eq!(app.world().resource::<MenuState>().page, MenuPageId::Load);
        assert_eq!(
            app.world().resource::<MenuState>().unavailable.as_deref(),
            Some("save slot 17 changed; refresh the save list")
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Delete);
        app.update();
        assert!(
            app.world()
                .resource::<MenuState>()
                .delete_confirmation
                .is_some()
        );
        assert!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request()
                .is_none()
        );
        let down = app
            .world()
            .resource::<MenuState>()
            .preferences
            .as_ref()
            .unwrap()
            .bindings[1];
        let Ok(Input::Key(down)) = Input::try_from(down) else {
            panic!("installed back binding {down} is not a key");
        };
        let down = down.key();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(down);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        assert!(
            app.world()
                .resource::<MenuState>()
                .delete_confirmation
                .is_none()
        );
        assert!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request()
                .is_none()
        );
        assert_eq!(app.world().resource::<MenuState>().slots.len(), 1);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Delete);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        // The dialog keeps ownership until the confirmation key is released.
        assert!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request()
                .is_none()
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        assert!(matches!(
            app.world_mut().resource_mut::<crate::SaveLoadHost>().take_request(),
            Some(crate::SaveLoadRequest::Delete { slot: 17, revision }) if revision == "harbour-r1"
        ));
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Ok(serde_json::json!({"deleted":17})));
        app.update();
        assert!(matches!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request(),
            Some(crate::SaveLoadRequest::List)
        ));
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Ok(serde_json::json!({"slots":[]})));
        app.update();
        assert!(
            app.world()
                .resource::<MenuState>()
                .entries
                .iter()
                .filter(|entry| entry.action == MenuAction::LoadSlot)
                .all(|entry| !entry.eligible() && entry.text.is_empty())
        );
        app.world_mut()
            .resource_scope(|world, mut menu: Mut<MenuState>| {
                let books = world.resource::<Assets<MenuAsset>>();
                let handle = menu.asset.clone();
                menu.open(books.get(&handle).unwrap(), MenuPageId::Main);
                while menu.motion.as_ref().is_some_and(BookMotion::busy) {
                    menu.motion.as_mut().unwrap().tick(|_| {});
                }
            });
        assert!(
            !app.world()
                .contains_resource::<cyrus_world::lifecycle::SceneRequest>()
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        let quit = app
            .world()
            .resource::<MenuState>()
            .entries
            .iter()
            .position(|entry| entry.action == MenuAction::Quit)
            .unwrap();
        app.world_mut().resource_mut::<MenuState>().selected = Some(quit);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        // The death override removes the automatic save before Quit proceeds.
        assert!(matches!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request(),
            Some(crate::SaveLoadRequest::DiscardAutoSave)
        ));
        assert!(app.world().resource::<MenuState>().quit_pending);
        assert!(!app.world().resource::<MenuState>().closing);
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Err("disk full".into()));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        // The session adapter publishes the terminal result after the menu drive system.
        app.update();
        let menu = app.world().resource::<MenuState>();
        assert_eq!(menu.unavailable.as_deref(), Some("disk full"));
        assert!(!menu.quit_pending && !menu.closing);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_scope(|world, mut menu: Mut<MenuState>| {
                menu.main_disabled = [false; 2];
                menu.entries.clear();
                let books = world.resource::<Assets<MenuAsset>>();
                let handle = menu.asset.clone();
                menu.open(books.get(&handle).unwrap(), MenuPageId::Main);
            });
        assert!(!app.world().resource::<MenuState>().entries[5].grayed);
        let save = app
            .world()
            .resource::<MenuState>()
            .entries
            .iter()
            .position(|entry| entry.action == MenuAction::Save)
            .unwrap();
        app.world_mut().resource_mut::<MenuState>().selected = Some(save);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<MenuState>().page, MenuPageId::Save);
        assert!(matches!(
            app.world_mut()
                .resource_mut::<crate::SaveLoadHost>()
                .take_request(),
            Some(crate::SaveLoadRequest::List)
        ));
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Ok(serde_json::json!({"slots":[
                {"slot":0,"description":"Quick","revision":"q0"},
                {"slot":17,"description":"Mixed case","revision":"r17"}
            ]})));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        for _ in 0..100 {
            app.update();
        }
        let existing = app
            .world()
            .resource::<MenuState>()
            .entries
            .iter()
            .position(|entry| entry.action == MenuAction::SaveSlot && entry.eligible())
            .unwrap();
        assert_eq!(
            app.world().resource::<MenuState>().entries[existing].text,
            "Mixed case"
        );
        app.world_mut().resource_mut::<MenuState>().selected = Some(existing);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert_eq!(
            app.world()
                .resource::<MenuState>()
                .description_editor
                .as_ref()
                .unwrap()
                .text,
            "Mixed case"
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert!(
            matches!(app.world_mut().resource_mut::<crate::SaveLoadHost>().take_request(), Some(crate::SaveLoadRequest::Overwrite { slot:17, revision, description }) if revision == "r17" && description == "Mixed case")
        );
        app.world_mut()
            .resource_mut::<crate::SaveLoadHost>()
            .finish(Err("save slot changed".into()));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        assert_eq!(
            app.world().resource::<MenuState>().unavailable.as_deref(),
            Some("save slot changed")
        );
        app.world_mut()
            .resource_scope(|world, mut menu: Mut<MenuState>| {
                let books = world.resource::<Assets<MenuAsset>>();
                let handle = menu.asset.clone();
                menu.open(books.get(&handle).unwrap(), MenuPageId::Main);
                while menu.motion.as_ref().is_some_and(BookMotion::busy) {
                    menu.motion.as_mut().unwrap().tick(|_| {});
                }
            });
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        assert!(matches!(
            app.world().resource::<NextState<AppState>>(),
            NextState::Unchanged
        ));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Escape);
        app.update();
        assert!(matches!(
            app.world().resource::<NextState<AppState>>(),
            NextState::Pending(AppState::InGame)
        ));
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn book_restores_only_cameras_it_paused() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let active = world.spawn((Camera3d::default(), Camera::default())).id();
        let inactive = world
            .spawn((
                Camera3d::default(),
                Camera {
                    is_active: false,
                    ..default()
                },
            ))
            .id();
        world.run_system_once(pause_cameras).unwrap();
        assert!(!world.get::<Camera>(active).unwrap().is_active);
        assert!(world.get::<BookPausedCamera>(active).is_some());
        assert!(world.get::<BookPausedCamera>(inactive).is_none());
        world.run_system_once(restore_cameras).unwrap();
        assert!(world.get::<Camera>(active).unwrap().is_active);
        assert!(!world.get::<Camera>(inactive).unwrap().is_active);
        assert!(world.get::<BookPausedCamera>(active).is_none());
    }

    #[test]
    fn gameplay_book_entry_stops_every_sound_but_the_startup_book_does_not() {
        use bevy::ecs::system::RunSystemOnce;
        use cyrus_audio::sound::SoundRequest;
        let stops = |world: &mut World| {
            world
                .resource_mut::<Messages<SoundRequest>>()
                .drain()
                .filter(|request| matches!(request, SoundRequest::StopAll))
                .count()
        };
        let mut world = World::new();
        world.init_resource::<Messages<SoundRequest>>();
        world.run_system_once(pause_cameras).unwrap();
        assert_eq!(stops(&mut world), 0);
        world.insert_resource(cyrus_game::PauseBookEntry { page: 0 });
        world.run_system_once(pause_cameras).unwrap();
        assert_eq!(stops(&mut world), 1);
    }

    #[test]
    fn navigation_wraps_and_skips_data_defined_disabled_entries() {
        let mut menu = MenuState {
            entries: vec![
                MenuItem {
                    text: "First".into(),
                    action: MenuAction::from(72),
                    selectable: true,
                    grayed: false,
                    implemented: false,
                    visible: true,
                },
                MenuItem {
                    text: "Disabled".into(),
                    action: MenuAction::from(80),
                    selectable: true,
                    grayed: true,
                    implemented: false,
                    visible: true,
                },
                MenuItem {
                    text: "Last".into(),
                    action: MenuAction::from(-2),
                    selectable: true,
                    grayed: false,
                    implemented: true,
                    visible: true,
                },
            ],
            selected: Some(0),
            ..default()
        };
        menu.navigate(1);
        assert_eq!(menu.selected, Some(2));
        menu.navigate(1);
        assert_eq!(menu.selected, Some(0));
        menu.navigate(-1);
        assert_eq!(menu.selected, Some(2));
        menu.entries[2].selectable = false;
        menu.navigate(1);
        assert_eq!(menu.selected, Some(0));
    }
    #[test]
    fn load_rows_keep_slot_identity_and_limit_authored_labels() {
        let row = || MenuItem {
            text: "placeholder".into(),
            action: MenuAction::from(202),
            selectable: true,
            grayed: false,
            implemented: true,
            visible: true,
        };
        let mut menu = MenuState {
            entries: vec![row(), row(), row()],
            slots: vec![super::super::SaveSlot {
                source: super::super::SaveSlotSource::Native,
                slot: 19,
                revision: "rev-19".into(),
                thumbnail: None,
                description: "123456789012345678901234567890123456789012345".into(),
            }],
            ..default()
        };
        menu.fill_load_rows();
        assert_eq!(
            menu.entries[0].text,
            "1234567890123456789012345678901234567890"
        );
        assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 19);
        assert_eq!(menu.slots[menu.slot_rows[&0]].revision, "rev-19");
        assert!(menu.entries[1].text.is_empty());
        assert!(!menu.entries[1].eligible());
        assert_eq!(menu.selected, Some(0));
    }

    #[test]
    fn save_and_load_pages_advance_by_their_authored_row_counts() {
        let row = |action| MenuItem {
            text: "row".into(),
            action: MenuAction::from(action),
            selectable: true,
            grayed: false,
            implemented: true,
            visible: true,
        };
        let mut menu = MenuState {
            page: MenuPageId::Load,
            entries: (0..9).map(|_| row(202)).collect(),
            slots: (0..20)
                .map(|slot| super::super::SaveSlot {
                    source: super::super::SaveSlotSource::Native,
                    slot,
                    description: format!("S{slot}"),
                    revision: format!("r{slot}"),
                    thumbnail: None,
                })
                .collect(),
            ..default()
        };
        menu.fill_load_rows();
        assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 0);
        menu.change_list_page(1);
        assert_eq!(menu.slots[menu.slot_rows[&0]].slot, 9);
        menu.page = MenuPageId::Save;
        menu.list_page = 0;
        menu.entries = std::iter::once(row(101))
            .chain((0..8).map(|_| row(102)))
            .collect();
        menu.fill_load_rows();
        assert_eq!(menu.slots[menu.slot_rows[&1]].slot, 2);
        menu.change_list_page(1);
        assert_eq!(menu.slots[menu.slot_rows[&1]].slot, 10);
        menu.slots = vec![super::super::SaveSlot {
            source: super::super::SaveSlotSource::Original { world_id: 15 },
            slot: 2,
            description: "ORIGINAL".into(),
            revision: String::new(),
            thumbnail: None,
        }];
        menu.list_page = 0;
        menu.fill_load_rows();
        assert!(
            menu.slot_rows.is_empty(),
            "original slots must never be overwrite targets"
        );
        menu.page = MenuPageId::Load;
        menu.entries = (0..9).map(|_| row(202)).collect();
        menu.fill_load_rows();
        assert_eq!(menu.slots[menu.slot_rows[&0]].description, "ORIGINAL");
    }

    #[test]
    fn movies_page_entries_unlock_with_their_movie_and_entry_one_is_never_gated() {
        let mut unlocks = cyrus_game::MovieUnlocks::default();
        assert!(!movie_entry_unlocked(MenuPageId::Movies, 305, unlocks));
        unlocks.unlock(4);
        assert!(movie_entry_unlocked(MenuPageId::Movies, 305, unlocks));
        assert!(!movie_entry_unlocked(MenuPageId::Movies, 304, unlocks));
        assert!(!movie_entry_unlocked(MenuPageId::Load, 305, unlocks));
        assert!(!movie_entry_unlocked(MenuPageId::Movies, 301, unlocks));
    }
}
