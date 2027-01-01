//! MENU.INI-derived presentation data, shared by native and browser builds.
use super::StartupContent;
use super::book_motion::{BookMotion, BookPose};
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

enum BookExitAction {
    Resume,
    Load(super::SaveLoadRequest),
}

struct BookExit {
    action: Option<BookExitAction>,
    restore_pose: BookPose,
    thumbnail: Option<Vec<u8>>,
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
            &format!("DELETE GAME?\n{}", displayed_slot_description(&self.slot)),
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
    slots_loaded: bool,
    #[serde(skip)]
    refresh_slots: bool,
    #[serde(skip)]
    list_pages: BTreeMap<MenuPageId, usize>,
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
    #[serde(skip)]
    exit: Option<BookExit>,
}

impl MenuState {
    fn begin_exit(&mut self, action: BookExitAction) -> bool {
        let Some(motion) = self.motion.as_mut() else {
            return false;
        };
        let restore_pose = motion.pose.clone();
        motion.approach_picture();
        let thumbnail = if matches!(action, BookExitAction::Load(_)) {
            self.selected
                .and_then(|index| self.slot_rows.get(&index))
                .and_then(|row| self.slots.get(*row))
                .and_then(|slot| slot.thumbnail.clone())
        } else {
            self.gameplay_thumbnail.clone()
        };
        self.exit = Some(BookExit {
            action: Some(action),
            restore_pose,
            thumbnail,
        });
        self.ready = false;
        self.dirty = true;
        true
    }

    fn cancel_exit(&mut self) {
        if let Some(exit) = self.exit.take()
            && let Some(motion) = self.motion.as_mut()
        {
            motion.pose = exit.restore_pose;
        }
    }

    pub(super) fn main_thumbnail(&self) -> Option<&Vec<u8>> {
        self.exit
            .as_ref()
            .map_or(self.gameplay_thumbnail.as_ref(), |exit| {
                exit.thumbnail.as_ref()
            })
    }

    fn visible_notice(&self) -> &str {
        match self.unavailable.as_deref() {
            Some(super::ORIGINAL_IMPORT_LIMITATION) if self.exit.is_some() => "",
            message => message.unwrap_or_default(),
        }
    }

    fn advance_exit(
        &mut self,
        save_load: &mut super::SaveLoadHost,
        next: &mut NextState<AppState>,
    ) {
        if self.motion.as_ref().is_some_and(BookMotion::busy) {
            return;
        }
        let Some(action) = self.exit.as_mut().and_then(|exit| exit.action.take()) else {
            return;
        };
        match action {
            BookExitAction::Resume => next.set(AppState::InGame),
            BookExitAction::Load(request) => {
                if let Err(error) = save_load.start(request) {
                    self.cancel_exit();
                    self.unavailable = Some(error);
                    self.dirty = true;
                }
            }
        }
    }

    pub(super) fn main_entry_disabled(&self, page: MenuPageId, index: usize) -> bool {
        page == MenuPageId::Main
            && match index {
                0 => self.main_disabled[0],
                5 => self.main_disabled[1],
                _ => false,
            }
    }

    fn fill_load_rows(&mut self) {
        let list_page = self.list_page(self.page);
        if self.page == MenuPageId::Load
            && (list_page == 0
                || self
                    .selected
                    .and_then(|index| self.entries.get(index))
                    .is_some_and(|entry| entry.action == MenuAction::LoadBack))
        {
            self.selected = None;
        }
        self.slot_rows.clear();
        for (row, (index, entry)) in self
            .entries
            .iter_mut()
            .enumerate()
            .filter(|(_, entry)| {
                matches!(
                    entry.action,
                    MenuAction::NewSave | MenuAction::SaveSlot | MenuAction::LoadSlot
                )
            })
            .enumerate()
        {
            if let Some(slot_index) =
                populate_slot_row(&self.slots, self.page, list_page, row, entry)
            {
                self.slot_rows.insert(index, slot_index);
            }
        }
        if self
            .selected
            .is_none_or(|index| !self.entries[index].eligible())
        {
            if self.selected.is_some() {
                self.navigate(-1);
            } else {
                self.selected = self.entries.iter().position(|entry| entry.eligible());
            }
        }
        self.selections.insert(self.page, self.selected);
        self.dirty = true;
    }

    pub(super) fn list_page(&self, page: MenuPageId) -> usize {
        self.list_pages
            .get(&page)
            .copied()
            .unwrap_or(0)
            .min(last_list_page(&self.slots, page))
    }

    fn change_list_page(&mut self, direction: isize) -> bool {
        if !self
            .selected
            .and_then(|index| self.entries.get(index))
            .is_some_and(|entry| {
                matches!(
                    entry.action,
                    MenuAction::NewSave | MenuAction::SaveSlot | MenuAction::LoadSlot
                )
            })
        {
            return false;
        }
        let current = self.list_page(self.page);
        let next = self
            .list_page(self.page)
            .saturating_add_signed(direction)
            .min(last_list_page(&self.slots, self.page));
        if next == current {
            return false;
        }
        self.list_pages.insert(self.page, next);
        self.fill_load_rows();
        self.unavailable = None;
        true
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

fn listed_slots(
    slots: &[super::SaveSlot],
    page: MenuPageId,
) -> impl Iterator<Item = (usize, &super::SaveSlot)> {
    slots.iter().enumerate().filter(move |(_, slot)| {
        slot.slot != 1
            && (page != MenuPageId::Save
                || (slot.source == super::SaveSlotSource::Native && slot.slot != 0))
    })
}

pub(super) fn last_list_page(slots: &[super::SaveSlot], page: MenuPageId) -> usize {
    let count = listed_slots(slots, page).count();
    if page == MenuPageId::Save {
        count / 9
    } else {
        count.saturating_sub(1) / 9
    }
}

/// Applies the published eight-plus-new/nine-row Save and nine-row Load layout to one authored row.
pub(super) fn populate_slot_row(
    slots: &[super::SaveSlot],
    page: MenuPageId,
    list_page: usize,
    row: usize,
    item: &mut MenuItem,
) -> Option<usize> {
    if page == MenuPageId::Save && list_page == 0 && row == 0 {
        item.action = MenuAction::NewSave;
        item.text = "<NEW SAVE GAME>".into();
        item.grayed = false;
        return None;
    }
    item.action = if page == MenuPageId::Save {
        MenuAction::SaveSlot
    } else {
        MenuAction::LoadSlot
    };
    let offset = (list_page * 9 + row) - usize::from(page == MenuPageId::Save);
    let slot = listed_slots(slots, page).nth(offset);
    item.text = slot
        .map(|(_, slot)| displayed_slot_description(slot).chars().take(40).collect())
        .unwrap_or_default();
    item.grayed = slot.is_none();
    slot.map(|(index, _)| index)
}

/// Keep unsupported description encoding local to its row, without changing stored metadata
/// or preventing selection of the save. Original-byte decoding remains preservation's concern.
fn displayed_slot_description(slot: &super::SaveSlot) -> std::borrow::Cow<'_, str> {
    if slot.description.is_ascii() {
        std::borrow::Cow::Borrowed(&slot.description)
    } else {
        std::borrow::Cow::Owned(format!("<SAVE {}: UNSUPPORTED DESCRIPTION>", slot.slot))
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
    app.add_systems(
        cyrus_app::bevy_egui::EguiPrimaryContextPass,
        diagnostic_notice.run_if(|state: Res<State<AppState>>| {
            matches!(state.get(), AppState::Menu | AppState::Loading)
        }),
    );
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

type MenuEntry<'w> = (
    Res<'w, LaunchRequest>,
    Option<ResMut<'w, SimulationClock>>,
    ResMut<'w, cyrus_game::random::EngineRandom>,
    Option<Res<'w, super::SavedSessionLoading>>,
);

pub(super) fn drive(
    assets: (Res<AssetServer>, Res<Assets<MenuAsset>>),
    (launch, clock, mut random, saved_loading): MenuEntry,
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
    if menu.last_game.is_some() || saved_loading.is_some() {
        return;
    }
    let (assets, definitions) = assets;
    let (mut preferences_state, mut bindings, mut commands, mut next, mut save_load) = runtime;
    if let Some(bevy::asset::LoadState::Failed(error)) = assets.get_load_state(menu.asset.id()) {
        if menu.unavailable.is_none() {
            let text = format!("Menu assets unavailable: {error}");
            error!("{text}");
            menu.unavailable = Some(text.clone());
            notice(&mut commands, text);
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
                    notice(&mut commands, text.clone());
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
            notice(&mut commands, text.into());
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
                notice(&mut commands, message);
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
        }
        menu.refresh_slots = true;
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
                        menu.slots_loaded = true;
                        menu.unavailable = menu
                            .unavailable
                            .take()
                            .filter(|message| message != super::ORIGINAL_IMPORT_LIMITATION)
                            .or_else(|| menu.persistence_error.clone());
                        if menu.page.is_slot_list() {
                            menu.fill_load_rows();
                        }
                    }
                    Err(error) => menu.unavailable = Some(format!("Save list: {error}")),
                }
            }
            Ok(value) if value.get("deleted").is_some() || value.get("slot").is_some() => {
                menu.refresh_slots = true;
            }
            Ok(_) => {}
            Err(error) => {
                menu.cancel_exit();
                menu.quit_pending = false;
                menu.unavailable = Some(error);
            }
        }
        menu.dirty = true;
    }
    if menu.refresh_slots && !save_load.busy() {
        menu.refresh_slots = false;
        if let Err(error) = save_load.start(super::SaveLoadRequest::List) {
            menu.unavailable = Some(error);
        }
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
    if !moving && menu_tick {
        menu.advance_exit(&mut save_load, &mut next);
    }
    let keys = &input.1;
    let previous = (menu.page, menu.selected, menu.capturing, menu.blink_on);
    let flying = input.5.as_deref().is_some_and(|suppressed| suppressed.0);
    if !moving && !menu.closing && menu.exit.is_none() && !save_load.busy() && !flying {
        if let Some(editor) = menu.description_editor.take() {
            edit_description(&mut menu, editor, keys, &mut save_load);
        } else if let Some(confirmation) = menu.delete_confirmation.take() {
            let logical = bindings.sample_with_mouse(keys, input.3.as_deref());
            confirm_delete(
                &mut menu,
                confirmation,
                sample,
                keys,
                logical,
                &mut save_load,
            );
        } else if menu.page.is_slot_list() && keys.just_pressed(KeyCode::Delete) {
            if !request_delete(&mut menu, sample) {
                return;
            }
        } else if menu.page.is_slot_list() && keys.just_pressed(KeyCode::PageDown) {
            menu.change_list_page(1);
        } else if menu.page.is_slot_list() && keys.just_pressed(KeyCode::PageUp) {
            menu.change_list_page(-1);
        } else if menu.capturing.is_some() {
            capture_binding(
                &mut menu,
                &input,
                &mut preferences_state,
                &mut bindings,
                &mut output.2,
            );
        } else if keys.just_released(KeyCode::Escape) {
            if menu.context == MenuContext::InGame && menu.entry_page != MenuPageId::Main {
                next.set(AppState::InGame);
            } else if menu.page != MenuPageId::Main {
                let target = menu.page.parent();
                menu.open(book, target);
            } else if menu.context.is_from_world()
                && !menu.main_disabled[1]
                && !menu.begin_exit(BookExitAction::Resume)
            {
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
                    let changed = if adjust && menu.page.is_slot_list() {
                        menu.change_list_page(direction)
                    } else if adjust {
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
                menu.ready = !moving && !menu.closing && menu.exit.is_none();
                menu.dirty = false;
            }
            Err(error) => {
                menu.ready = false;
                menu.unavailable = Some(format!("Menu rendering unavailable: {error}"));
            }
        }
    }
    if !menu.dirty {
        menu.ready = !moving && !menu.closing && menu.exit.is_none();
    }
    let message = menu.visible_notice().to_owned();
    if let Ok(mut notice) = output.1.single_mut() {
        **notice = message;
    } else if !message.is_empty() {
        notice(&mut commands, message);
    }
}

/// Dispatch an eligible installed action after motion, modal and storage admission.
/// True means New Game handed control to the movie/world pipeline.
/// One update of the open save description editor: Escape cancels, Enter saves, Shift+Enter and
/// Shift+Backspace insert the two line controls.
fn edit_description(
    menu: &mut MenuState,
    mut editor: super::save_load::DescriptionEditor,
    keys: &ButtonInput<KeyCode>,
    save_load: &mut super::SaveLoadHost,
) {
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
}

/// One update of the delete confirmation; a Yes starts the deletion.
fn confirm_delete(
    menu: &mut MenuState,
    mut confirmation: DeleteConfirmation,
    sample: u32,
    keys: &ButtonInput<KeyCode>,
    logical: cyrus_script::player::input::PlayerInput,
    save_load: &mut super::SaveLoadHost,
) {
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
}

/// Open the delete confirmation for the selected slot. False when the slot is a read-only
/// original save, which ends this menu update.
fn request_delete(menu: &mut MenuState, sample: u32) -> bool {
    let slot = menu
        .selected
        .and_then(|index| menu.slot_rows.get(&index))
        .and_then(|row| menu.slots.get(*row))
        .cloned();
    if let Some(slot) = slot {
        if slot.source != super::SaveSlotSource::Native {
            menu.unavailable = Some(format!("Original save slot {} is read-only.", slot.slot));
            menu.dirty = true;
            return false;
        }
        menu.unavailable = menu.persistence_error.clone();
        menu.delete_confirmation = Some(DeleteConfirmation {
            slot,
            dialog: super::confirmation::LastGameConfirmation::displayed(0, sample),
            background: dialog_backdrop(),
        });
        menu.dirty = true;
    }
    true
}

/// One update of a Controls capture: blink the caption and bind the first captured input.
fn capture_binding(
    menu: &mut MenuState,
    (time, keys, _, mouse, joystick, _): &Inputs,
    store: &mut cyrus_game::preferences::Preferences,
    bindings: &mut cyrus_script::player::input::PlayerBindings,
    sounds: &mut MessageWriter<SoundCue>,
) {
    menu.blink_seconds += time.delta_secs();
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
            mouse: mouse.as_deref(),
            joystick: joystick.as_deref(),
        });
        if let Some(captured) = captured {
            if captured.reserved() {
                menu.unavailable = Some("That key is reserved.".into());
                sounds.write(flat_sound(18));
            } else if let (Some(mut preferences), Some(capturing)) =
                (menu.preferences.clone(), menu.capturing)
            {
                preferences.rebind((capturing - 710) as usize, captured.into());
                if persist(menu, preferences, store) {
                    menu.capturing = None;
                    apply_bindings(menu, bindings);
                    sounds.write(flat_sound(13));
                }
            }
        }
    }
}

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
            if !menu.begin_exit(BookExitAction::Resume) {
                next.set(AppState::InGame);
            }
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
                        if !menu.begin_exit(BookExitAction::Load(request.clone()))
                            && let Err(error) = save_load.start(request)
                        {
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
        let start = self.selections.get(&page).copied().flatten().unwrap_or(0);
        self.selected = (0..self.entries.len())
            .map(|step| (start + step) % self.entries.len())
            .find(|index| self.entries[*index].eligible());
        if page.is_slot_list() {
            self.fill_load_rows();
        }
        if page.is_slot_list() && !self.slots_loaded && self.slots.is_empty() {
            self.selected = None;
        }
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
pub(super) fn notice(commands: &mut Commands, text: String) {
    commands.queue(move |world: &mut World| {
        if let Some(mut existing) = world
            .query_filtered::<&mut Text, With<MenuNotice>>()
            .iter_mut(world)
            .next()
        {
            **existing = text;
        } else {
            world.spawn((
                StartupContent,
                MenuNotice,
                Text::new(text),
                Visibility::Hidden,
            ));
        }
    });
}

fn diagnostic_notice(
    mut contexts: cyrus_app::bevy_egui::EguiContexts,
    notices: Query<&Text, With<MenuNotice>>,
    #[cfg(not(target_arch = "wasm32"))] logs: Option<Res<cyrus_app::logging::LogLocation>>,
) {
    let Some(message) = notices.iter().find(|notice| !notice.is_empty()) else {
        return;
    };
    let Ok(context) = contexts.ctx_mut() else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    let log_hint = match logs.as_deref() {
        Some(cyrus_app::logging::LogLocation(Some(path))) => {
            format!("Configured log folder: {}", path.display())
        }
        Some(cyrus_app::logging::LogLocation(None)) => {
            "File logging is disabled (--log-file off).".into()
        }
        None => "No file log location is available.".into(),
    };
    #[cfg(target_arch = "wasm32")]
    let log_hint = "Logs are available in the browser developer console.";
    draw_diagnostic(context, message, &log_hint);
}

fn draw_diagnostic(context: &cyrus_app::bevy_egui::egui::Context, message: &str, log_hint: &str) {
    use cyrus_app::bevy_egui::egui;
    let viewport = context.content_rect();
    let width = (viewport.width() - 32.).clamp(1., 560.);
    let height = (viewport.height() * 0.45).max(1.);
    egui::Window::new("Cyrus notice")
        .id(egui::Id::new("cyrus-diagnostic-notice"))
        .anchor(egui::Align2::CENTER_BOTTOM, [0., -8.])
        .collapsible(false)
        .resizable(false)
        .min_width(1.)
        .max_width(width)
        .default_width(width)
        .show(context, |ui| {
            egui::ScrollArea::vertical()
                .max_height(height)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(message).wrap().selectable(true));
                    ui.separator();
                    ui.add(egui::Label::new(log_hint).wrap().selectable(true));
                    ui.label("If this keeps happening, include these details and the recent log in your report. The desktop launcher can create a local support bundle.");
                });
            if ui.button("Copy details").clicked() {
                context.copy_text(format!("{message}\n\n{log_hint}"));
            }
        });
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
mod tests;
