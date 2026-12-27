//! Native off-live document preparation; shared boundary owns validation and commit.
mod original_import;
mod original_rollback;
mod original_slots;
pub(crate) mod slots;

use anyhow::{Context, Result, ensure};
use bevy::prelude::{AssetServer, Local, Resource, World};
use cyrus_assets::{hud::HudAsset, install::GameInstall};
use cyrus_control::SlotOperation;
use cyrus_session::{
    RuntimeSessionSnapshot, SessionBoundary, SessionBoundaryResult, SessionLoadAssets,
    SessionWorldAssets,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, mpsc},
};

#[derive(Resource, Default)]
pub(crate) struct NativeSessionLoad {
    worker: Option<Mutex<mpsc::Receiver<Result<PreparedLoad>>>>,
    original_capture: bool,
    original_entry: Option<OriginalEntry>,
    original_rollback: Option<original_rollback::Checkpoint>,
    rollback_error: Option<anyhow::Error>,
    rollback_menu: bool,
    original: Option<rgpre::import::savegame::SaveSlot>,
    original_notice: bool,
    submitted: bool,
    result: Option<Result<()>>,
    path: String,
    slot_result: Option<Result<Value>>,
    slot_worker: Option<Mutex<mpsc::Receiver<Result<Value>>>>,
    capture: Option<slots::SavePlan>,
    slot_load: bool,
    last_game: bool,
    book: bool,
    quick: bool,
    mod_save: Option<ModSave>,
}

struct OriginalEntry {
    saved: rgpre::import::savegame::SaveSlot,
    loading: Option<cyrus_startup::SavedWorldLoadRequest>,
}

struct ModSave {
    previous: Option<cyrus_script::script::LastSaveSelection>,
}

struct PreparedLoad {
    original: Option<cyrus_session::OriginalRuntimeAdmission>,
    snapshot: RuntimeSessionSnapshot,
    worlds: BTreeMap<u32, String>,
    hud: HudAsset,
    samples: BTreeMap<String, String>,
}

impl NativeSessionLoad {
    pub(crate) fn start(&mut self, path: String, install: GameInstall) -> Result<()> {
        ensure!(
            !self.busy() && self.result.is_none() && self.slot_result.is_none(),
            "native session load already pending or result unread"
        );
        let requested_path = path.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("prepare session load".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let result = prepare(Path::new(&path), &install)
                    .with_context(|| format!("loading session {path}"));
                let _ = sender.send(result);
            })
            .context("starting native session preparation worker")?;
        self.worker = Some(Mutex::new(receiver));
        self.path = requested_path;
        Ok(())
    }

    pub(crate) fn busy(&self) -> bool {
        self.rollback_menu
            || self.original_capture
            || self.original_entry.is_some()
            || self.worker.is_some()
            || self.submitted
            || self.slot_worker.is_some()
            || self.capture.is_some()
    }

    pub(crate) fn completion(&self) -> Option<std::result::Result<(), String>> {
        self.result.as_ref().map(|result| {
            result
                .as_ref()
                .copied()
                .map_err(|error| format!("loading session {}: {error:#}", self.path))
        })
    }

    pub(crate) fn acknowledge(&mut self) -> Result<()> {
        ensure!(
            self.result.is_some(),
            "native session load has no terminal result"
        );
        self.result = None;
        self.path.clear();
        Ok(())
    }
}

/// `--load-slot`: restore the newest revision of this slot once the startup book is ready.
#[derive(Resource)]
pub(crate) struct LaunchSlot(pub u16);

/// Submits the launch slot through the same host as the control command, then waits for its
/// commit. A failure is fatal: the player asked for that save, not the book.
pub(crate) fn launch_slot(world: &mut World, mut requested: Local<bool>) {
    let Some(&LaunchSlot(slot)) = world.get_resource::<LaunchSlot>() else {
        return;
    };
    if !*requested {
        if !world
            .get_resource::<cyrus_startup::MenuState>()
            .is_some_and(|menu| menu.ready)
        {
            return;
        }
        *requested = true;
        let metadata = world.resource::<slots::SlotStore>().metadata(slot, None);
        let submitted = metadata.and_then(|metadata| {
            request_slots(
                world,
                SlotOperation::Load {
                    slot,
                    revision: metadata.revision,
                },
            )
        });
        if let Err(error) = submitted {
            fail_launch_slot(world, slot, &error);
        }
        return;
    }
    match slots_result(world, false) {
        Ok(value) if value["pending"] == true => {}
        result => {
            let _ = slots_result(world, true);
            world.remove_resource::<LaunchSlot>();
            if let Err(error) = result {
                fail_launch_slot(world, slot, &error);
            }
        }
    }
}

fn fail_launch_slot(world: &mut World, slot: u16, error: &anyhow::Error) {
    bevy::log::error!("--load-slot {slot}: {error:#}");
    world.remove_resource::<LaunchSlot>();
    world.write_message(bevy::app::AppExit::error());
}

pub(crate) fn request_slots(world: &mut World, operation: SlotOperation) -> Result<()> {
    let mut state = world
        .remove_resource::<NativeSessionLoad>()
        .context("native session host absent")?;
    let result = (|| -> Result<()> {
        ensure!(
            !state.busy() && state.result.is_none() && state.slot_result.is_none(),
            "native session operation pending or result unread"
        );
        ensure!(
            world
                .get_resource::<SessionBoundary>()
                .context("native session boundary absent")?
                .is_idle(),
            "session boundary pending or result unread"
        );
        let store = world.resource::<slots::SlotStore>().clone();
        match operation {
            SlotOperation::Create { .. }
            | SlotOperation::Overwrite { .. }
            | SlotOperation::QuickSave
            | SlotOperation::AutoSave => {
                let mut plan = store.plan(operation)?;
                plan.thumbnail = world
                    .get_resource::<cyrus_startup::GameplayThumbnail>()
                    .and_then(|capture| capture.0.clone());
                plan.mods = Some(cyrus_mods::active_mods(world));
                retain_selection(world, plan.slot, plan.description.clone())?;
                world.resource_mut::<SessionBoundary>().capture_live()?;
                state.capture = Some(plan);
            }
            SlotOperation::Load { slot, revision } => {
                let metadata = store.metadata(slot, Some(&revision))?;
                if let Some(saved) = &metadata.mods {
                    let differences =
                        cyrus_mods::mod_differences(saved, &cyrus_mods::active_mods(world));
                    if !differences.is_empty() {
                        bevy::log::warn!(
                            "save slot {slot} was made with different mods: {}",
                            differences.join("; ")
                        );
                        cyrus_mods::notify_save_mods(world, differences);
                    }
                }
                let install = world
                    .get_resource::<GameInstall>()
                    .context("native session install unavailable")?
                    .clone();
                retain_selection(world, slot, metadata.description)?;
                start_slot_load(&mut state, store, slot, Some(revision), install)?;
                state.slot_load = true;
            }
            operation => {
                let install = world.get_resource::<GameInstall>().cloned();
                let (sender, receiver) = mpsc::channel();
                std::thread::Builder::new()
                    .name("native save slots".into())
                    .spawn(move || {
                        let result = match operation {
                            SlotOperation::List => (|| -> Result<Value> {
                                let mut slots = store
                                    .list()?
                                    .into_iter()
                                    .map(serde_json::to_value)
                                    .collect::<std::result::Result<Vec<_>, _>>()?;
                                if let Some(install) = install {
                                    slots.extend(
                                        original_slots::list(&install.root)?
                                            .into_iter()
                                            .map(serde_json::to_value)
                                            .collect::<std::result::Result<Vec<_>, _>>()?,
                                    );
                                }
                                Ok(json!({"slots":slots}))
                            })(),
                            SlotOperation::DiscardAutoSave => {
                                store.discard_auto_save().map(|()| json!({"deleted":1}))
                            }
                            SlotOperation::Delete { slot, revision } => store
                                .delete(slot, &revision)
                                .map(|()| json!({"deleted":slot})),
                            _ => unreachable!(),
                        };
                        let _ = sender.send(result);
                    })?;
                state.slot_worker = Some(Mutex::new(receiver));
            }
        }
        Ok(())
    })();
    world.insert_resource(state);
    result
}

fn request_original(world: &mut World, slot: u16, world_id: u32) -> Result<()> {
    let state = world.resource::<NativeSessionLoad>();
    ensure!(
        !state.busy() && state.result.is_none() && state.slot_result.is_none(),
        "native session operation pending or result unread"
    );
    ensure!(
        world.resource::<SessionBoundary>().is_idle(),
        "session boundary pending or result unread"
    );
    let install = world
        .get_resource::<GameInstall>()
        .context("original save install unavailable")?;
    let saved = original_slots::load(&install.root, slot, world_id)?;
    let matching = world
        .get_resource::<cyrus_script::script::ScriptActors>()
        .and_then(|actors| actors.current.as_ref())
        .is_some_and(|current| current.world == world_id);
    if !matching {
        begin_original_entry(world, slot, saved)?;
        return Ok(());
    }
    queue_original_capture(world, slot, saved);
    Ok(())
}

fn begin_original_entry(
    world: &mut World,
    slot: u16,
    saved: rgpre::import::savegame::SaveSlot,
) -> Result<()> {
    let world_id = saved.game.metadata.world_id;
    let loading = original_slots::loading_request(&saved.game)?;
    let checkpoint = original_rollback::begin(world)?;
    let loading = if matches!(checkpoint, original_rollback::Checkpoint::Capturing) {
        Some(loading)
    } else {
        world.remove_resource::<cyrus_world::lifecycle::SceneLoadError>();
        world.insert_resource(loading);
        None
    };
    let mut state = world.resource_mut::<NativeSessionLoad>();
    state.original_rollback = Some(checkpoint);
    state.original_entry = Some(OriginalEntry { saved, loading });
    state.original_notice = true;
    state.slot_load = true;
    state.path = format!("original slot {slot} world {world_id}");
    Ok(())
}

fn queue_original_capture(world: &mut World, slot: u16, saved: rgpre::import::savegame::SaveSlot) {
    let world_id = saved.game.metadata.world_id;
    let mut state = world.resource_mut::<NativeSessionLoad>();
    state.original_entry = Some(OriginalEntry {
        saved,
        loading: None,
    });
    state.original_notice = true;
    state.slot_load = true;
    state.path = format!("original slot {slot} world {world_id}");
}

fn poll_original_entry(state: &mut NativeSessionLoad, world: &mut World) -> Result<()> {
    if matches!(
        state.original_rollback,
        Some(original_rollback::Checkpoint::Capturing)
    ) {
        let Some(result) = world.resource_mut::<SessionBoundary>().take_result() else {
            return Ok(());
        };
        let SessionBoundaryResult::Captured(snapshot) = result? else {
            anyhow::bail!("original import rollback checkpoint received a commit");
        };
        state.original_rollback = Some(original_rollback::Checkpoint::Session(snapshot));
        let entry = state
            .original_entry
            .as_mut()
            .context("original import entry absent")?;
        world.remove_resource::<cyrus_world::lifecycle::SceneLoadError>();
        world.insert_resource(
            entry
                .loading
                .take()
                .context("original import loading screen absent")?,
        );
        return Ok(());
    }
    let entry = state
        .original_entry
        .as_ref()
        .context("original import entry absent")?;
    if let Some(error) = world.get_resource::<cyrus_world::lifecycle::SceneLoadError>() {
        anyhow::bail!("{}: {}", state.path, error.0);
    }
    let matching = world
        .get_resource::<cyrus_script::script::ScriptActors>()
        .and_then(|actors| actors.current.as_ref())
        .is_some_and(|current| {
            current.world == entry.saved.game.metadata.world_id
                && current
                    .selected_player()
                    .is_some_and(|player| current.actor_prelight(player).is_ok())
        });
    let ready = world
        .get_resource::<cyrus_world::lifecycle::PreparedWorld>()
        .zip(world.get_resource::<cyrus_render::ReadyScene>())
        .is_some_and(|(prepared, ready)| ready.0 == prepared.animations);
    if !matching || !ready || !pause_original_entry(world) {
        return Ok(());
    }
    let entry = state
        .original_entry
        .take()
        .context("original import entry disappeared")?;
    world.resource_mut::<SessionBoundary>().capture_live()?;
    state.original = Some(entry.saved);
    state.original_capture = true;
    Ok(())
}

// Match same-world Load: the book owns the baseline throughout capture and
// replacement preparation, so gameplay cannot advance the owners being saved.
fn pause_original_entry(world: &mut World) -> bool {
    use bevy::prelude::{NextState, State};
    use cyrus_game::AppState;
    match world.get_resource::<State<AppState>>().map(State::get) {
        Some(AppState::InGame) => {
            world.insert_resource(cyrus_game::PauseBookEntry { page: 2 });
            world
                .resource_mut::<NextState<AppState>>()
                .set(AppState::Menu);
            false
        }
        Some(AppState::Menu) => {
            world.contains_resource::<cyrus_script::PausedGameplay>()
                && matches!(
                    world.get_resource::<NextState<AppState>>(),
                    Some(NextState::Unchanged)
                )
                && !world
                    .get_resource::<cyrus_audio::music::Music>()
                    .is_some_and(cyrus_audio::music::Music::is_preparing)
        }
        _ => false,
    }
}

fn start_original_snapshot(
    state: &mut NativeSessionLoad,
    snapshot: RuntimeSessionSnapshot,
    world: &World,
) -> Result<()> {
    let install = world
        .get_resource::<GameInstall>()
        .context("original import install unavailable")?
        .clone();
    let context = state
        .original
        .as_ref()
        .map(|_| -> Result<_> {
            let preferences = world
                .get_resource::<cyrus_game::preferences::Preferences>()
                .context("original import preferences unavailable")?
                .clone();
            let generation = world
                .get_resource::<cyrus_script::script::ScriptActors>()
                .context("original import registry unavailable")?
                .generation_high_water();
            let bios_tick = cyrus_script::clock::bios_tick(
                world
                    .get_resource::<bevy::prelude::Time<bevy::prelude::Real>>()
                    .context("original import real clock unavailable")?
                    .elapsed(),
            );
            Ok((preferences, generation, bios_tick))
        })
        .transpose()?;
    let original = state.original.take().zip(context);
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("prepare original import".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let result = match original {
                Some((slot, (preferences, generation, bios_tick))) => original_import::prepare(
                    snapshot,
                    &slot,
                    &install,
                    &preferences,
                    generation,
                    bios_tick,
                ),
                None => snapshot
                    .encode_document()
                    .and_then(|bytes| prepare_bytes(&bytes, &install)),
            };
            let _ = sender.send(result);
        })?;
    state.worker = Some(Mutex::new(receiver));
    Ok(())
}

fn retain_selection(world: &mut World, slot: u16, description: String) -> Result<()> {
    // The save host owns the retained selection even when a diagnostic or
    // scene-started session did not install the death-book presentation.
    // The dispatcher is inert until the startup book registers its entry.
    world.init_resource::<cyrus_script::script::DeathDispatch>();
    world
        .get_resource_mut::<cyrus_script::script::DeathDispatch>()
        .context("native save selection: last-save dispatcher unavailable")?
        .last_save = Some(cyrus_script::script::LastSaveSelection { slot, description });
    Ok(())
}

fn start_slot_load(
    state: &mut NativeSessionLoad,
    store: slots::SlotStore,
    slot: u16,
    revision: Option<String>,
    install: GameInstall,
) -> Result<()> {
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("prepare saved slot".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let result = store
                .read(slot, revision.as_deref())
                .and_then(|(bytes, _)| prepare_bytes(&bytes, &install))
                .with_context(|| format!("loading save slot {slot}"));
            let _ = sender.send(result);
        })?;
    state.path = format!("slot {slot}");
    state.worker = Some(Mutex::new(receiver));
    Ok(())
}

pub(crate) fn slots_result(world: &mut World, acknowledge: bool) -> Result<Value> {
    let mut state = world.resource_mut::<NativeSessionLoad>();
    ensure!(!state.book, "book owns the native slot result");
    ensure!(state.mod_save.is_none(), "mod owns the native slot result");
    ensure!(
        !acknowledge || state.slot_result.is_some(),
        "native slots have no terminal result"
    );
    let mut result = state
        .slot_result
        .as_ref()
        .map(|result| {
            result
                .as_ref()
                .cloned()
                .map_err(|error| anyhow::anyhow!("{error:#}"))
        })
        .unwrap_or_else(|| Ok(json!({"pending":true})));
    if state.slot_result.is_some()
        && let Ok(value) = &mut result
    {
        value["pending"] = json!(false);
    }
    if acknowledge {
        state.slot_result = None;
    }
    result
}

fn restore_save_selection(
    world: &mut World,
    previous: Option<cyrus_script::script::LastSaveSelection>,
) {
    if let Some(mut dispatch) = world.get_resource_mut::<cyrus_script::script::DeathDispatch>() {
        dispatch.last_save = previous;
    }
}

fn mod_save_ready(world: &World) -> bool {
    use bevy::prelude::{NextState, State};
    use cyrus_game::AppState;
    let gameplay = world
        .get_resource::<State<AppState>>()
        .is_some_and(|state| *state.get() == AppState::InGame)
        && !world
            .get_resource::<NextState<AppState>>()
            .is_some_and(|next| matches!(next, NextState::Pending(_)))
        && !world.contains_resource::<cyrus_world::lifecycle::WorldPreparationPending>()
        && !world
            .get_resource::<cyrus_console::Console>()
            .is_some_and(|console| console.open || console.blocked)
        && !world
            .get_resource::<cyrus_script::logbook::LogbookScreen>()
            .is_some_and(|screen| screen.suspended())
        && !world
            .get_resource::<cyrus_script::player::input::InputSuppressed>()
            .is_some_and(|input| input.0);
    gameplay
        && world
            .get_resource::<NativeSessionLoad>()
            .is_some_and(|host| !host.busy() && host.result.is_none() && host.slot_result.is_none())
        && world
            .get_resource::<SessionBoundary>()
            .is_some_and(SessionBoundary::is_idle)
        && world
            .get_resource::<cyrus_script::script::ScriptActors>()
            .and_then(|actors| actors.current.as_ref())
            .is_some_and(|current| {
                let globals = current.globals();
                globals.lockout() == Some(0)
                    && globals.dialogue_state() == Some(0)
                    && globals.menu_state() == 0
                    && globals.dialogue().is_some_and(|lines| !lines.waiting())
                    && current
                        .locomotion_status()
                        .is_some_and(|status| !status.airborne && !status.armed)
                    && current.selected_player().is_some_and(|id| {
                        current.actors()[id.index].attributes()[cyrus_soup::Attribute::Health] > 0
                    })
            })
}

pub(crate) fn poll(world: &mut World) {
    let ready = mod_save_ready(world);
    if cyrus_mods::gameplay::take_save_request(world, ready) {
        let previous = world
            .get_resource::<cyrus_script::script::DeathDispatch>()
            .and_then(|dispatch| dispatch.last_save.clone());
        match request_slots(world, SlotOperation::AutoSave) {
            Ok(()) => {
                world.resource_mut::<NativeSessionLoad>().mod_save = Some(ModSave { previous })
            }
            Err(error) => {
                restore_save_selection(world, previous);
                cyrus_mods::gameplay::finish_save(world, Err(format!("autosave: {error:#}")));
            }
        }
    }
    if cyrus_script::quick_save_pressed(world) {
        match request_slots(world, SlotOperation::QuickSave) {
            Ok(()) => world.resource_mut::<NativeSessionLoad>().quick = true,
            Err(error) => bevy::log::error!("Quick Save Game: {error:#}"),
        }
    }
    let request = world
        .get_resource_mut::<cyrus_startup::SaveLoadHost>()
        .and_then(|mut host| host.take_request());
    if let Some(request) = request {
        let result = if let cyrus_startup::SaveLoadRequest::ImportOriginal { slot, world_id } =
            request
        {
            request_original(world, slot, world_id)
                .with_context(|| format!("original save slot {slot} world {world_id}"))
        } else {
            let operation = match request {
                cyrus_startup::SaveLoadRequest::List => SlotOperation::List,
                cyrus_startup::SaveLoadRequest::AutoSave => SlotOperation::AutoSave,
                cyrus_startup::SaveLoadRequest::DiscardAutoSave => SlotOperation::DiscardAutoSave,
                cyrus_startup::SaveLoadRequest::Create { description } => {
                    SlotOperation::Create { description }
                }
                cyrus_startup::SaveLoadRequest::Overwrite {
                    slot,
                    revision,
                    description,
                } => SlotOperation::Overwrite {
                    slot,
                    revision,
                    description,
                },
                cyrus_startup::SaveLoadRequest::Load { slot, revision } => {
                    SlotOperation::Load { slot, revision }
                }
                cyrus_startup::SaveLoadRequest::ImportOriginal { .. } => unreachable!(),
                cyrus_startup::SaveLoadRequest::Delete { slot, revision } => {
                    SlotOperation::Delete { slot, revision }
                }
            };
            request_slots(world, operation)
        };
        match result {
            Ok(()) => world.resource_mut::<NativeSessionLoad>().book = true,
            Err(error) => world
                .resource_mut::<cyrus_startup::SaveLoadHost>()
                .finish(Err(format!("{error:#}"))),
        }
    }

    let Some(mut state) = world.remove_resource::<NativeSessionLoad>() else {
        return;
    };
    if state.rollback_menu
        && world
            .get_resource::<bevy::prelude::State<cyrus_game::AppState>>()
            .is_some_and(|state| *state.get() == cyrus_game::AppState::Loading)
    {
        world
            .resource_mut::<bevy::prelude::NextState<cyrus_game::AppState>>()
            .set(cyrus_game::AppState::Menu);
        state.rollback_menu = false;
    }
    if !state.busy()
        && state.result.is_none()
        && state.slot_result.is_none()
        && world
            .get_resource::<SessionBoundary>()
            .is_some_and(SessionBoundary::is_idle)
    {
        let request = world
            .get_resource_mut::<cyrus_startup::LastGameLoader>()
            .and_then(|mut loader| loader.take_request());
        if let Some(save) = request {
            state.last_game = true;
            let result = world
                .get_resource::<GameInstall>()
                .cloned()
                .context("native session install unavailable")
                .and_then(|install| {
                    start_slot_load(
                        &mut state,
                        world.resource::<slots::SlotStore>().clone(),
                        save.slot,
                        None,
                        install,
                    )
                });
            if let Err(error) = result {
                state.result = Some(Err(error));
            }
        }
    }
    if let Some(worker) = &state.slot_worker {
        let result = match worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .try_recv()
        {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(anyhow::anyhow!("native slot worker disconnected")))
            }
        };
        if let Some(result) = result {
            state.slot_worker = None;
            state.slot_result = Some(result);
        }
    } else if state.original_entry.is_some() {
        if let Err(error) = poll_original_entry(&mut state, world) {
            state.original_entry = None;
            state.result = Some(Err(error));
        }
    } else if state.original_capture {
        if let Some(result) = world.resource_mut::<SessionBoundary>().take_result() {
            state.original_capture = false;
            let result = result.and_then(|result| match result {
                SessionBoundaryResult::Captured(snapshot) => {
                    start_original_snapshot(&mut state, *snapshot, world)
                }
                SessionBoundaryResult::Committed => anyhow::bail!(
                    "original import received a commit instead of its native baseline"
                ),
            });
            if let Err(error) = result {
                state.result = Some(Err(error));
            }
        }
    } else if state.capture.is_some() {
        if let Some(result) = world.resource_mut::<SessionBoundary>().take_result() {
            let plan = state.capture.take().expect("capture plan is pending");
            let result = result.and_then(|result| match result {
                SessionBoundaryResult::Captured(snapshot) => snapshot.encode_document(),
                SessionBoundaryResult::Committed => {
                    anyhow::bail!("native save received commit result")
                }
            });
            match result {
                Err(error) => state.slot_result = Some(Err(error)),
                Ok(document) => {
                    let store = world.resource::<slots::SlotStore>().clone();
                    let (sender, receiver) = mpsc::channel();
                    match std::thread::Builder::new()
                        .name("publish save slot".into())
                        .spawn(move || {
                            let _ = sender.send(
                                store
                                    .publish(plan, &document)
                                    .map(|slot| json!({"slot":slot})),
                            );
                        }) {
                        Ok(_) => state.slot_worker = Some(Mutex::new(receiver)),
                        Err(error) => state.slot_result = Some(Err(error.into())),
                    }
                }
            }
        }
    } else if state.submitted {
        if let Some(result) = world.resource_mut::<SessionBoundary>().take_result() {
            state.submitted = false;
            state.result = Some(result.and_then(|result| match result {
                SessionBoundaryResult::Committed => Ok(()),
                SessionBoundaryResult::Captured(_) => {
                    anyhow::bail!("native load received a capture result")
                }
            }));
        }
    } else if let Some(worker) = &state.worker {
        let result = match worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .try_recv()
        {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                "native session preparation worker disconnected"
            ))),
        };
        if let Some(result) = result {
            state.worker = None;
            match result.and_then(|prepared| {
                submit(
                    prepared,
                    world,
                    (state.slot_load || state.last_game) && state.rollback_error.is_none(),
                )
            }) {
                Ok(()) => state.submitted = true,
                Err(error) => state.result = Some(Err(error)),
            }
        }
    }
    if state.result.is_some() && state.rollback_error.is_some() {
        let original = state.rollback_error.take().expect("pending rollback error");
        state.result = Some(match state.result.take().expect("rollback completion") {
            Ok(()) => Err(original),
            Err(error) => {
                Err(error.context(format!("rollback after original rejection: {original:#}")))
            }
        });
    } else {
        original_rollback::reject(&mut state, world);
    }
    if let Some(result) = state.result.take() {
        if result.is_ok() {
            state.original_rollback = None;
        }
        let result = if state.original_notice {
            result.with_context(|| format!("{}: original session import", state.path))
        } else {
            result
        };
        if state.last_game {
            let completion = result.map_err(|error| format!("{error:#}"));
            let _ = world
                .resource_mut::<cyrus_startup::LastGameLoader>()
                .finish(completion);
            state.last_game = false;
        } else if state.slot_load {
            state.slot_result = Some(result.map(|()| json!({"committed":true})));
            state.original_notice = false;
            state.original = None;
            state.slot_load = false;
        } else {
            state.result = Some(result);
        }
    }
    if state.mod_save.is_some()
        && let Some(result) = state.slot_result.take()
    {
        let previous = state.mod_save.take().expect("pending mod save");
        if result.is_err() {
            restore_save_selection(world, previous.previous);
        }
        cyrus_mods::gameplay::finish_save(
            world,
            result
                .map(|_| ())
                .map_err(|error| format!("autosave: {error:#}")),
        );
    }
    if state.quick
        && let Some(result) = state.slot_result.take()
    {
        if let Err(error) = result {
            bevy::log::error!("Quick Save Game: {error:#}");
        }
        state.quick = false;
    }
    if state.book
        && let Some(result) = state.slot_result.take()
    {
        world
            .resource_mut::<cyrus_startup::SaveLoadHost>()
            .finish(result.map_err(|error| format!("{error:#}")));
        state.book = false;
    }
    world.insert_resource(state);
}

fn prepare(path: &Path, install: &GameInstall) -> Result<PreparedLoad> {
    let bytes = cyrus_config::read(path)?.context("session document does not exist")?;
    prepare_bytes(&bytes, install)
}

fn prepare_bytes(bytes: &[u8], install: &GameInstall) -> Result<PreparedLoad> {
    let snapshot = RuntimeSessionSnapshot::decode_document(bytes)?;
    let current_name = snapshot.current_scene_name();
    ensure!(
        cyrus_assets::scene::world_names(install)?
            .iter()
            .any(|name| name.eq_ignore_ascii_case(current_name)),
        "session current scene {current_name:?} is not an installed selection"
    );
    ensure!(
        cyrus_assets::scene::world_index(install, current_name)? == snapshot.current_world(),
        "session current scene/world identity differs"
    );
    let worlds = session_world_names(snapshot.current_world(), current_name, snapshot.world_ids());
    let cache = cyrus_config::cache_dir();
    for (&id, name) in &worlds {
        ensure!(
            cyrus_assets::scene::world_index(install, name)? == id,
            "session world {id}: installed identity differs"
        );
        cyrus_assets::scene::export_scene(install, name, &cache.join(format!("{name}.glb")))?;
    }
    prepare_assets(snapshot, install, worlds)
}

fn session_world_names(
    current: u32,
    current_name: &str,
    ids: impl Iterator<Item = u32>,
) -> BTreeMap<u32, String> {
    ids.map(|id| {
        let name = if id == current {
            current_name.to_ascii_uppercase()
        } else {
            id.to_string()
        };
        (id, name)
    })
    .collect()
}

fn prepare_assets(
    snapshot: RuntimeSessionSnapshot,
    install: &GameInstall,
    worlds: BTreeMap<u32, String>,
) -> Result<PreparedLoad> {
    ensure!(
        worlds
            .keys()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            == snapshot.world_ids().collect(),
        "session prepared world census differs from the replacement"
    );
    let cache = cyrus_config::cache_dir();
    cyrus_assets::hud_export::export_hud(install, cache)?;
    cyrus_assets::sound_export::export(install, cache)?;
    let mut audio_paths = Vec::new();
    let bank: cyrus_assets::sound::SoundBank =
        serde_json::from_slice(&std::fs::read(cache.join("sounds/bank.sounds"))?)?;
    for index in 0..bank.effects.len() {
        audio_paths.push(format!("sounds/{index:03}.wav"));
    }
    let dialogue_exporter = cyrus_assets::sound::dialogue::export::Exporter::open(install, cache)?;
    for label in snapshot.required_dialogue_labels() {
        dialogue_exporter.export(label)?;
        let key = label
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let entry: cyrus_assets::sound::DialogueEntry = serde_json::from_slice(&std::fs::read(
            cache.join(format!("dialogue/{key}.dialogue")),
        )?)?;
        if let Some(voice) = entry.voice {
            audio_paths.push(voice.audio);
        }
    }
    if let Some(track) = snapshot.music().track() {
        let cue = cyrus_assets::music::music_source(install).context("session CD audio absent")?;
        let bytes = cyrus_assets::music::read_track(&cue, track).map_err(anyhow::Error::msg)?;
        std::fs::create_dir_all(cache.join("music"))?;
        std::fs::write(cache.join(format!("music/{track:02}.wav")), bytes)?;
    }
    let wanted = snapshot
        .sample_playback()
        .sources()
        .map(|source| source.source_identity.to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let mut samples = BTreeMap::new();
    for path in audio_paths {
        let bytes =
            std::fs::read(cache.join(&path)).with_context(|| format!("session audio {path}"))?;
        let identity = blake3::hash(&bytes).to_hex().to_string();
        if wanted.contains(&identity) {
            samples.insert(identity, path);
        }
    }
    ensure!(
        samples.len() == wanted.len(),
        "session sample source not found in prepared installed effects/dialogue"
    );
    let hud = serde_json::from_slice(&std::fs::read(cache.join("hud/overlay.hud"))?)?;
    Ok(PreparedLoad {
        original: None,
        snapshot,
        worlds,
        hud,
        samples,
    })
}

fn submit(prepared: PreparedLoad, world: &mut World, saved_game: bool) -> Result<()> {
    let server = world
        .get_resource::<AssetServer>()
        .context("native session asset server absent")?;
    let worlds = prepared
        .worlds
        .into_iter()
        .map(|(id, name)| {
            let mut prepared = cyrus_world::lifecycle::PreparedWorld::from_cache(name, server);
            prepared.world = Some(id);
            (id, prepared)
        })
        .collect();
    let assets = SessionLoadAssets {
        sources: SessionWorldAssets::request(&prepared.snapshot, worlds, server)?,
        hud: server.load("cache://hud/overlay.hud"),
        hud_images: prepared
            .snapshot
            .has_hud_presentation()
            .then(|| cyrus_render::hud::HudPresentationAssets::request(&prepared.hud, server)),
        samples: prepared
            .samples
            .into_iter()
            .map(|(identity, path)| (identity, server.load(format!("cache://{path}"))))
            .collect(),
        dialogue: prepared
            .snapshot
            .required_dialogue_labels()
            .into_iter()
            .map(|label| {
                let key = label
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                (
                    label,
                    server.load(format!("cache://dialogue/{key}.dialogue")),
                )
            })
            .collect(),
        music: prepared
            .snapshot
            .music()
            .track()
            .map(|track| server.load(format!("cache://music/{track:02}.wav"))),
    };
    let mut boundary = world
        .get_resource_mut::<SessionBoundary>()
        .context("native session boundary absent")?;
    if let Some(original) = prepared.original {
        boundary.import_original_session(original, assets)
    } else if saved_game {
        boundary.load_saved_game(prepared.snapshot, assets)
    } else {
        boundary.load(prepared.snapshot, assets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::Name;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn prepared_world_names_keep_current_alias_and_complete_world_census() {
        assert_eq!(
            session_world_names(8, "drint", [27, 8, 1].into_iter()),
            BTreeMap::from([(1, "1".into()), (8, "DRINT".into()), (27, "27".into())])
        );
        assert_eq!(
            session_world_names(8, "8", [8].into_iter()),
            BTreeMap::from([(8, "8".into())])
        );
    }

    #[test]
    fn original_menu_request_without_install_keeps_live_state() {
        let mut world = World::new();
        world.init_resource::<NativeSessionLoad>();
        world.init_resource::<SessionBoundary>();
        world.init_resource::<cyrus_startup::SaveLoadHost>();
        let live = world.spawn(Name::new("untouched native session")).id();
        world
            .resource_mut::<cyrus_startup::SaveLoadHost>()
            .start(cyrus_startup::SaveLoadRequest::ImportOriginal {
                slot: 2,
                world_id: 15,
            })
            .unwrap();
        poll(&mut world);
        let result = world
            .resource_mut::<cyrus_startup::SaveLoadHost>()
            .take_result()
            .unwrap();
        let error = result.unwrap_err();
        assert!(error.contains("slot 2") && error.contains("world 15"));
        assert!(error.contains("install unavailable"));
        assert!(world.get_entity(live).is_ok());
        assert!(world.resource::<SessionBoundary>().is_idle());
        assert!(!world.resource::<NativeSessionLoad>().busy());
    }

    fn synthetic_original_entry(world_id: u32) -> rgpre::import::savegame::SaveSlot {
        use rgpre::import::savegame::{SaveGame, SaveMetadata};
        rgpre::import::savegame::SaveSlot {
            game: SaveGame {
                metadata: SaveMetadata {
                    version: *b"1.31",
                    unknown_04: 0,
                    unknown_08: 0,
                    description: "Synthetic entry".into(),
                    world_id,
                    bitmap_filename: String::new(),
                },
                sections: vec![rgpre::import::savegame::SaveSection {
                    name: *b"SCR3",
                    data: vec![0; 640 * 480 * 2],
                }],
            },
            maps: BTreeMap::new(),
            logbook: None,
        }
    }

    #[test]
    fn original_loading_screen_decodes_saved_framebuffer_without_bitmap_path() {
        let mut saved = synthetic_original_entry(30);
        saved.game.metadata.bitmap_filename = "not-a-host-path.bmp".into();
        let (pixels, _) = saved.game.sections[0].data.as_chunks_mut::<2>();
        for (target, value) in pixels.iter_mut().zip([0xf800_u16, 0x07e0, 0x001f, 0x8410]) {
            target.copy_from_slice(&value.to_le_bytes());
        }
        let request = original_slots::loading_request(&saved.game).unwrap();
        assert_eq!(request.world(), 30);
        assert_eq!(
            (request.screen().width, request.screen().height),
            (640, 480)
        );
        assert_eq!(
            &request.screen().rgba[..16],
            &[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 132, 130, 132, 255
            ]
        );
        assert!(
            cyrus_startup::SavedWorldLoadRequest::new(
                30,
                cyrus_assets::menu::MenuPicture {
                    width: 640,
                    height: 480,
                    rgba: vec![0; 3],
                }
            )
            .is_err()
        );
    }

    #[test]
    fn original_entry_rejects_missing_or_malformed_screen_before_checkpoint() {
        for malformed in [false, true] {
            let mut world = World::new();
            world.init_resource::<NativeSessionLoad>();
            world.init_resource::<SessionBoundary>();
            let live = world
                .spawn(Name::new("live scene survives invalid screen"))
                .id();
            let mut saved = synthetic_original_entry(30);
            if malformed {
                saved.game.sections[0].data.pop();
            } else {
                saved.game.sections.clear();
            }
            let error = begin_original_entry(&mut world, 0, saved)
                .unwrap_err()
                .to_string();
            assert!(error.contains("30") && error.contains("SCR3"), "{error}");
            assert!(world.get_entity(live).is_ok());
            assert!(world.resource::<SessionBoundary>().is_idle());
            assert!(!world.resource::<NativeSessionLoad>().busy());
            assert!(!world.contains_resource::<cyrus_startup::SavedWorldLoadRequest>());
            assert!(!world.contains_resource::<cyrus_startup::WorldLoadRequest>());
        }
    }

    #[test]
    fn same_world_original_load_defers_capture_until_entry_is_ready() {
        let mut world = World::new();
        world.init_resource::<NativeSessionLoad>();
        world.init_resource::<SessionBoundary>();
        queue_original_capture(&mut world, 2, synthetic_original_entry(15));
        assert!(world.resource::<SessionBoundary>().is_idle());
        let state = world.resource::<NativeSessionLoad>();
        assert!(state.busy());
        assert!(state.original_entry.is_some());
        assert!(!state.original_capture);
        assert!(state.original.is_none());
        assert_eq!(state.path, "original slot 2 world 15");
    }

    #[test]
    fn original_world_entry_returns_to_load_book_before_capturing() {
        use bevy::prelude::{NextState, State};
        use cyrus_game::AppState;
        let mut world = World::new();
        world.insert_resource(State::new(AppState::InGame));
        world.init_resource::<NextState<AppState>>();
        world.init_resource::<SessionBoundary>();
        assert!(!pause_original_entry(&mut world));
        assert_eq!(world.resource::<cyrus_game::PauseBookEntry>().page, 2);
        assert!(matches!(
            world.resource::<NextState<AppState>>(),
            NextState::Pending(AppState::Menu)
        ));
        assert!(world.resource::<SessionBoundary>().is_idle());
        world.insert_resource(State::new(AppState::Menu));
        world.insert_resource(NextState::<AppState>::Unchanged);
        // A startup menu alone is not a paused gameplay baseline.
        assert!(!pause_original_entry(&mut world));
    }

    #[test]
    fn original_startup_entry_requests_the_saved_world_and_waits_for_its_baseline() {
        let mut world = World::new();
        world.init_resource::<NativeSessionLoad>();
        world.init_resource::<SessionBoundary>();
        begin_original_entry(&mut world, 2, synthetic_original_entry(15)).unwrap();
        assert!(
            !world.contains_resource::<cyrus_startup::WorldLoadRequest>(),
            "save restoration must not request randomized destination artwork"
        );
        assert_eq!(
            world
                .resource::<cyrus_startup::SavedWorldLoadRequest>()
                .world(),
            15
        );
        let mut state = world.remove_resource::<NativeSessionLoad>().unwrap();
        poll_original_entry(&mut state, &mut world).unwrap();
        assert!(state.busy());
        assert_eq!(
            state
                .original_entry
                .as_ref()
                .unwrap()
                .saved
                .game
                .metadata
                .world_id,
            15
        );
        assert!(!state.original_capture);
        assert!(world.resource::<SessionBoundary>().is_idle());
    }

    #[test]
    fn original_cross_world_entry_does_not_capture_the_previous_world() {
        let mut world = World::new();
        world.init_resource::<NativeSessionLoad>();
        world.init_resource::<SessionBoundary>();
        world.insert_resource(cyrus_world::lifecycle::CurrentScene {
            name: "ISLAND".into(),
            world: Some(1),
        });
        let previous = world.spawn(Name::new("previous world")).id();
        begin_original_entry(&mut world, 2, synthetic_original_entry(0)).unwrap();
        assert_eq!(
            world
                .resource::<cyrus_startup::SavedWorldLoadRequest>()
                .world(),
            0
        );
        let mut state = world.remove_resource::<NativeSessionLoad>().unwrap();
        poll_original_entry(&mut state, &mut world).unwrap();
        assert!(state.original_entry.is_some());
        assert!(!state.original_capture);
        assert!(world.resource::<SessionBoundary>().is_idle());
        assert!(world.get_entity(previous).is_ok());
        assert_eq!(
            world
                .resource::<cyrus_world::lifecycle::CurrentScene>()
                .world,
            Some(1)
        );
    }

    #[test]
    fn original_world_entry_reports_preparation_failure_before_capture() {
        let mut world = World::new();
        world.init_resource::<NativeSessionLoad>();
        world.init_resource::<SessionBoundary>();
        begin_original_entry(&mut world, 2, synthetic_original_entry(15)).unwrap();
        world.insert_resource(cyrus_world::lifecycle::SceneLoadError(
            "synthetic failure".into(),
        ));
        let mut state = world.remove_resource::<NativeSessionLoad>().unwrap();
        let error = poll_original_entry(&mut state, &mut world)
            .unwrap_err()
            .to_string();
        assert!(error.contains("original slot 2 world 15") && error.contains("synthetic failure"));
        assert!(world.resource::<SessionBoundary>().is_idle());
    }

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn diagnostics_cannot_consume_book_slot_completion() {
        let mut world = World::new();
        world.insert_resource(NativeSessionLoad {
            book: true,
            slot_result: Some(Ok(json!({"slots":[]}))),
            ..Default::default()
        });
        world.init_resource::<cyrus_startup::SaveLoadHost>();
        for acknowledge in [false, true] {
            let error = slots_result(&mut world, acknowledge).unwrap_err();
            assert_eq!(error.to_string(), "book owns the native slot result");
            assert!(world.resource::<NativeSessionLoad>().slot_result.is_some());
        }
        poll(&mut world);
        assert!(!world.resource::<NativeSessionLoad>().book);
        assert!(world.resource::<NativeSessionLoad>().slot_result.is_none());
        assert_eq!(
            slots_result(&mut world, false).unwrap(),
            json!({"pending":true})
        );
    }

    #[test]
    fn mod_save_completion_is_owned_and_failure_restores_previous_reload_target() {
        use cyrus_script::script::{DeathDispatch, LastSaveSelection};
        for failed in [false, true] {
            let mut world = World::new();
            world.insert_resource(DeathDispatch {
                last_save: Some(LastSaveSelection {
                    slot: 1,
                    description: "Redguard AutoSave".into(),
                }),
                ..Default::default()
            });
            world.insert_resource(NativeSessionLoad {
                mod_save: Some(ModSave {
                    previous: Some(LastSaveSelection {
                        slot: 7,
                        description: "Manual save".into(),
                    }),
                }),
                slot_result: Some(if failed {
                    Err(anyhow::anyhow!("publication failed"))
                } else {
                    Ok(json!({"slot":1}))
                }),
                ..Default::default()
            });
            assert_eq!(
                slots_result(&mut world, true).unwrap_err().to_string(),
                "mod owns the native slot result"
            );
            poll(&mut world);
            assert!(world.resource::<NativeSessionLoad>().mod_save.is_none());
            assert!(world.resource::<NativeSessionLoad>().slot_result.is_none());
            let selection = world
                .resource::<DeathDispatch>()
                .last_save
                .as_ref()
                .unwrap();
            assert_eq!(selection.slot, if failed { 7 } else { 1 });
        }
    }

    #[test]
    fn slots_reject_competing_owners_and_retain_admitted_selection() -> Result<()> {
        let mut world = World::new();
        world.init_resource::<NativeSessionLoad>();
        world.init_resource::<SessionBoundary>();
        let root = std::env::temp_dir().join(format!(
            "cyrus-slot-admission-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        world.insert_resource(slots::SlotStore { root });
        world.init_resource::<cyrus_script::script::DeathDispatch>();
        world.resource_mut::<SessionBoundary>().capture_live()?;
        assert!(request_slots(&mut world, SlotOperation::List).is_err());
        assert!(
            world
                .resource::<cyrus_script::script::DeathDispatch>()
                .last_save
                .is_none()
        );
        // A fresh boundary models completion of the unrelated owner's operation.
        world.insert_resource(SessionBoundary::default());
        request_slots(
            &mut world,
            SlotOperation::Create {
                description: "Retained description".into(),
            },
        )?;
        let retained = world
            .resource::<cyrus_script::script::DeathDispatch>()
            .last_save
            .as_ref()
            .unwrap();
        assert_eq!(retained.description, "Retained description");
        assert!((2..=299).contains(&retained.slot));
        assert!(request_slots(&mut world, SlotOperation::List).is_err());
        assert!(slots_result(&mut world, true).is_err());
        Ok(())
    }

    #[test]
    fn malformed_document_finishes_with_path_context_without_replacing_live_state() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "cyrus-session-load-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root)?;
        let path = root.join("malformed.cyrus");
        std::fs::write(&path, b"not a session document")?;
        let install = GameInstall {
            root: root.join("absent-install"),
        };
        let mut world = World::new();
        world.init_resource::<NativeSessionLoad>();
        world.init_resource::<SessionBoundary>();
        let live = world.spawn(Name::new("retained live session")).id();
        world
            .resource_mut::<NativeSessionLoad>()
            .start(path.display().to_string(), install.clone())?;
        assert!(
            world
                .resource_mut::<NativeSessionLoad>()
                .start(path.display().to_string(), install.clone())
                .is_err()
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while world.resource::<NativeSessionLoad>().busy() {
            ensure!(
                std::time::Instant::now() < deadline,
                "native load worker did not finish"
            );
            poll(&mut world);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            world
                .resource_mut::<NativeSessionLoad>()
                .start(path.display().to_string(), install)
                .is_err()
        );
        let first = world.resource::<NativeSessionLoad>().completion().unwrap();
        assert_eq!(
            world.resource::<NativeSessionLoad>().completion(),
            Some(first.clone())
        );
        let error = first.unwrap_err();
        world.resource_mut::<NativeSessionLoad>().acknowledge()?;
        assert!(world.resource::<NativeSessionLoad>().completion().is_none());
        assert!(error.contains(path.to_str().unwrap()), "{error}");
        assert!(error.contains("format/version unsupported"), "{error}");
        assert_eq!(
            world.get::<Name>(live).unwrap().as_str(),
            "retained live session"
        );
        assert!(
            world
                .resource_mut::<SessionBoundary>()
                .take_result()
                .is_none()
        );
        assert_eq!(std::fs::read(&path)?, b"not a session document");
        std::fs::remove_file(path)?;
        std::fs::remove_dir(root)?;
        Ok(())
    }
}
