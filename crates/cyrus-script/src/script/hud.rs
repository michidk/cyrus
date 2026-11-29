//! Session inventory, candle feedback, compass use, power-up slots and logbook writes.
use anyhow::{Context, Result};
use bevy::prelude::Resource;
use cyrus_assets::hud::HudAsset;
use cyrus_game::preferences::Preferences;
use cyrus_soup::Argument;
use cyrus_soup::Native;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// Owned item IDs with counts in ID order, and the selected item ID.
pub type InventoryList = (Vec<(u16, u32)>, Option<u16>);

/// Complete configured HUD state for a replacement session candidate.
/// This Cyrus snapshot is not an original save record. Unconfigured state and
/// retained initialization/load errors cannot be captured or silently repaired.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScriptHudSnapshot {
    version: u32,
    frames: usize,
    inventory: super::InventorySnapshot,
    journal: super::JournalSnapshot,
    powerups: [Option<(u8, u8)>; 2],
    next_slot: usize,
    compass_on: bool,
    use_consumed: bool,
    health_feedback_ticks: u32,
}

impl ScriptHudSnapshot {
    /// Capture only the journal tag inverse; every other HUD field remains separate.
    pub fn original_journal_tags(&self, hud: &HudAsset) -> Result<super::OriginalJournalTags> {
        anyhow::ensure!(
            self.version == 2,
            "SVG2 journal: unsupported HUD snapshot version {}",
            self.version
        );
        self.journal.original_tags(hud)
    }

    /// Capture current original text and tags together, with validated storage provenance.
    pub fn original_journal(&self, hud: &HudAsset) -> Result<super::OriginalJournal> {
        anyhow::ensure!(
            self.version == 2,
            "SVG2 journal: unsupported HUD snapshot version {}",
            self.version
        );
        self.journal.original_journal(hud)
    }
}

/// Result of the current item-use gates, before consuming the held-use latch.
#[derive(Clone, Copy)]
pub enum CompassUse {
    /// Lockout, edge state or another interaction defers the attempt.
    Blocked,
    /// This attempt consumes the press without using an owned compass.
    Rejected,
    /// The selected, owned compass passed item-use eligibility.
    Accepted,
}

/// Shared native/browser script HUD state. Rules follow preservation's engine/hud.md.
/// Inventory, slots, compass state and duplicate tags survive world changes within the session.
#[derive(Resource, Default)]
pub struct ScriptHud(Mutex<State>);

#[derive(Default)]
struct State {
    data: Option<usize>,
    inventory: Option<super::inventory::Inventory>,
    /// The installed ITEMS start list applied to a fresh inventory, replayed by New Game.
    start_inventory: Option<super::inventory::Inventory>,
    inventory_error: Option<String>,
    powerups: [Option<(u8, u8)>; 2],
    next_slot: usize,
    journal: Option<super::Journal>,
    compass_on: bool,
    use_consumed: bool,
    health_feedback_ticks: u32,
    /// Installed ITEM.INI `torch_time`, in seconds.
    torch_time: Option<i32>,
}

impl std::fmt::Debug for ScriptHud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptHud").finish_non_exhaustive()
    }
}

impl ScriptHud {
    /// Capture all configured state under one lock without consuming notifications.
    /// Missing installed data or retained inventory/journal errors prevent capture.
    pub fn snapshot(&self) -> Result<ScriptHudSnapshot> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("script HUD inventory initialization: {error}");
        }
        Ok(ScriptHudSnapshot {
            version: 2,
            frames: state
                .data
                .context("script HUD installed atlas unavailable")?,
            inventory: state
                .inventory
                .as_ref()
                .context("script HUD installed inventory unavailable")?
                .snapshot(),
            journal: state
                .journal
                .as_ref()
                .context("script HUD journal unavailable")?
                .snapshot()
                .context("script HUD journal capture")?,
            powerups: state.powerups,
            next_slot: state.next_slot,
            compass_on: state.compass_on,
            use_consumed: state.use_consumed,
            health_feedback_ticks: state.health_feedback_ticks,
        })
    }

    /// Validate before constructing an off-live replacement. Attaches storage
    /// without I/O, startup acquisitions, item effects or notification consumption.
    /// The host must also validate the complete session's installed asset identity.
    pub fn from_snapshot(
        hud: &HudAsset,
        preferences: &Preferences,
        snapshot: ScriptHudSnapshot,
    ) -> Result<Self> {
        anyhow::ensure!(
            snapshot.version == 2,
            "script HUD snapshot version {} is unsupported",
            snapshot.version
        );
        anyhow::ensure!(
            snapshot.frames == hud.powerup_sizes.len(),
            "script HUD installed power-up atlas frame count differs"
        );
        anyhow::ensure!(
            snapshot.next_slot < 2,
            "script HUD next power-up slot {} is invalid",
            snapshot.next_slot
        );
        for (slot, entry) in snapshot.powerups.iter().enumerate() {
            if let Some((id, frame)) = entry {
                anyhow::ensure!(
                    *id <= 1 && usize::from(*frame) < snapshot.frames,
                    "script HUD power-up slot {slot}: invalid id {id} or atlas frame {frame}"
                );
            }
        }
        if let [Some((_, first)), Some((_, second))] = snapshot.powerups {
            anyhow::ensure!(
                first != second,
                "script HUD power-up slots repeat frame {first}"
            );
        }
        anyhow::ensure!(
            snapshot.health_feedback_ticks <= 50,
            "script HUD health feedback timer outside 0..=50"
        );
        let inventory = super::Inventory::from_snapshot(hud, snapshot.inventory)
            .context("script HUD inventory replacement")?;
        let journal = super::Journal::from_snapshot(hud, preferences, snapshot.journal)
            .context("script HUD journal replacement")?;
        Ok(Self(Mutex::new(State {
            data: Some(snapshot.frames),
            // shortcut: a restored session that cannot rebuild the start list keeps its inventory on New Game, until saves are wired in.
            start_inventory: super::Inventory::new(hud).ok(),
            inventory: Some(inventory),
            inventory_error: None,
            powerups: snapshot.powerups,
            next_slot: snapshot.next_slot,
            journal: Some(journal),
            compass_on: snapshot.compass_on,
            use_consumed: snapshot.use_consumed,
            health_feedback_ticks: snapshot.health_feedback_ticks,
            torch_time: hud.torch_time,
        })))
    }

    /// Publish a validated original-save inventory into an initialized candidate HUD.
    /// Does not invoke item acquisition, use callbacks or notification effects.
    #[cfg(feature = "original-save-import")]
    pub(super) fn replace_original_inventory(&self, inventory: super::Inventory) -> Result<()> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        anyhow::ensure!(
            state.inventory.is_some() && state.inventory_error.is_none(),
            "original save: initialized HUD inventory unavailable"
        );
        state.inventory = Some(inventory);
        Ok(())
    }

    /// Retained candle-feedback ticks. Fifty is pinned; a fresh HUD starts at zero.
    pub fn health_feedback_ticks(&self) -> u32 {
        self.0
            .lock()
            .expect("script HUD lock poisoned")
            .health_feedback_ticks
    }

    /// Health feedback sets 25 ticks unless pinned, including unchanged health.
    /// Follows preservation's selected additive-health feedback rule.
    pub fn request_health_feedback(&self) {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if state.health_feedback_ticks < 50 {
            state.health_feedback_ticks = 25;
        }
    }

    /// Replenishing health raises feedback to 25 ticks while preserving longer timers.
    /// This differs from additive-health feedback, which replaces unpinned timers.
    pub(super) fn request_replenish_health_feedback(&self) {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        state.health_feedback_ticks = state.health_feedback_ticks.max(25);
    }

    /// The inventory screen pins the timer at 50 while open and clears it on close.
    pub fn set_inventory_candle(&self, open: bool) {
        self.0
            .lock()
            .expect("script HUD lock poisoned")
            .health_feedback_ticks = if open { 50 } else { 0 };
    }

    /// Weapon transitions explicitly replace the timer, including its pin.
    pub fn reset_health_feedback(&self) {
        self.0
            .lock()
            .expect("script HUD lock poisoned")
            .health_feedback_ticks = 25;
    }

    /// Project candle visibility before decrementing its shared nominal-tick timer.
    /// Drawn weapons pin it while unlocked; hidden or pinned feedback does not age.
    /// The caller supplies each admitted HUD clock step only once.
    pub fn advance_health_feedback(&self, drawn: bool, lockout: u16, mode: u8, ticks: u32) -> bool {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if drawn && lockout == 0 {
            state.health_feedback_ticks = 50;
        }
        let visible = (state.health_feedback_ticks != 0 || mode != 0) && lockout == 0;
        if visible && state.health_feedback_ticks < 50 {
            state.health_feedback_ticks = state.health_feedback_ticks.saturating_sub(ticks);
        }
        visible
    }

    /// Configure once from the installed atlas and RTX catalog, retaining local load errors.
    pub fn configure(&self, hud: &HudAsset, preferences: &Preferences) {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if state.data.is_some() {
            return;
        }
        match super::inventory::Inventory::new(hud) {
            Ok(inventory) => {
                state.start_inventory = Some(inventory.clone());
                state.inventory = Some(inventory);
            }
            Err(error) => state.inventory_error = Some(format!("{error:#}")),
        }
        state.data = Some(hud.powerup_sizes.len());
        state.torch_time = hud.torch_time;
        state.journal = Some(super::Journal::load(hud, preferences));
    }

    /// New Game reopens the item system, so the inventory returns to the installed start list and
    /// selection, the session initializer empties both power-up slots and restarts their
    /// alternation at slot one, and it deletes the logbook file. The compass flag is outside that
    /// initializer.
    pub fn begin_new_game(&self) {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(start) = state.start_inventory.clone() {
            state.inventory = Some(start);
        }
        state.powerups = [None, None];
        state.next_slot = 0;
        if let Some(journal) = state.journal.as_mut() {
            journal.begin_new_game();
        }
    }

    /// Installed script HUD inputs have been supplied by the host.
    pub fn ready(&self) -> bool {
        let state = self.0.lock().expect("script HUD lock poisoned");
        state.data.is_some() && state.inventory_error.is_none()
    }

    /// Installed RTX text for `label`, including entries without speech.
    pub(crate) fn rtx_text(&self, label: &str) -> Result<Option<String>> {
        self.activation_label(label)
    }

    /// Resolve installed RTX prompt text independently of journal storage errors.
    pub(super) fn activation_label(&self, label: &str) -> Result<Option<String>> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        Ok(state
            .journal
            .as_ref()
            .context("installed RTX catalog unavailable")?
            .label(label)
            .map(str::to_owned))
    }

    /// Current slots and a consumed notification request. Rendering owns icon animation.
    pub fn presentation(&self) -> ([Option<(u8, u8)>; 2], bool) {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        (
            state.powerups,
            state
                .journal
                .as_mut()
                .is_some_and(super::Journal::take_notification),
        )
    }

    /// Use item 0 once per held input. The display flag survives world changes.
    /// Release rearms use; blocked attempts retain it, rejected attempts consume it.
    /// Save-game restore and new-game reset remain owned by the unfinished lifecycle.
    pub fn compass_input(&self, held: bool, attempt: CompassUse) -> bool {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if !held {
            state.use_consumed = false;
        } else if !state.use_consumed && !matches!(attempt, CompassUse::Blocked) {
            state.use_consumed = true;
            if matches!(attempt, CompassUse::Accepted) {
                state.compass_on = !state.compass_on;
            }
        }
        state.compass_on
    }

    /// Capture inventory without repairing selection or running item effects.
    /// The replacement belongs to the host's complete session candidate, not this live HUD.
    pub fn snapshot_inventory(&self) -> Result<super::InventorySnapshot> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        Ok(state
            .inventory
            .as_ref()
            .context("installed inventory data unavailable")?
            .snapshot())
    }

    /// Repair exhausted selection and optionally cycle once through visible owned items.
    pub fn inventory(&self, cycle: Option<bool>) -> Option<super::InventoryView> {
        self.0
            .lock()
            .expect("script HUD lock poisoned")
            .inventory
            .as_mut()
            .map(|items| items.view(cycle))
    }

    /// The inventory screen's unhidden owned items with counts, in ID order, and the selection.
    pub fn inventory_list(&self) -> Option<InventoryList> {
        self.0
            .lock()
            .expect("script HUD lock poisoned")
            .inventory
            .as_ref()
            .map(|items| items.listed())
    }

    /// Apply installed recursive prerequisites and ordered acquisition effects.
    /// Empty-selection repair calls the selected-player assignment before count increment.
    /// The callback must not reenter this HUD, whose inventory lock remains held.
    pub fn add_item(
        &self,
        id: u16,
        amount: i32,
        assign_weapon: &mut dyn FnMut(u8) -> Result<()>,
    ) -> Result<()> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        state
            .inventory
            .as_mut()
            .context("installed inventory data unavailable")?
            .add(id, amount, assign_weapon)
    }

    /// SOUP `SubItem` changes only the count; closed item processing skips even ID lookup.
    pub(super) fn subtract_item(&self, id: u32, amount: i32) -> Result<()> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        match state.inventory.as_mut() {
            Some(items) => items.subtract(id, amount),
            None => Ok(()),
        }
    }

    /// Save the first owned count and replace it, or skip lookup while processing is closed.
    pub(super) fn push_item(&self, id: u32, value: i32) -> Result<i32> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        match state.inventory.as_mut() {
            Some(items) => items.push_count(id, value),
            None => Ok(0),
        }
    }

    /// Replace all consecutive item counts; closed processing skips every lookup.
    pub(super) fn push_all_items(&self, value: i32) -> Result<()> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        match state.inventory.as_mut() {
            Some(items) => items.push_all_counts(value),
            None => Ok(()),
        }
    }

    /// Read a completed-use word; closed item processing skips lookup.
    pub(super) fn item_used(&self, id: u32) -> Result<i32> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        match state.inventory.as_ref() {
            Some(items) => items.item_used(id),
            None => Ok(0),
        }
    }

    /// Restore a saved count, or return zero without lookup while item processing is closed.
    pub(super) fn pop_item(&self, id: u32) -> Result<i32> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        match state.inventory.as_mut() {
            Some(items) => items.pop_count(id),
            None => Ok(0),
        }
    }

    /// Restore every saved count and ensure a selection; a closed inventory does nothing.
    /// The callback must not reenter this HUD, whose inventory lock remains held.
    pub(super) fn pop_all_items(
        &self,
        assign_weapon: &mut dyn FnMut(u8) -> Result<()>,
    ) -> Result<()> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        match state.inventory.as_mut() {
            Some(items) => items.pop_all_counts(assign_weapon),
            None => Ok(()),
        }
    }

    /// Empty one item's count without dependents. A closed inventory ignores the call.
    pub fn remove_item(&self, id: u16) -> Result<()> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        match state.inventory.as_mut() {
            Some(items) => items.clear(id),
            None => Ok(()),
        }
    }

    pub(super) fn begin_item_use(&self, id: u16) -> Result<super::inventory::ItemUse> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        match state.inventory.as_ref() {
            Some(items) => items.begin_use(id),
            None => anyhow::bail!("UseItem({id}): inventory unavailable"),
        }
    }

    pub(super) fn finish_item_use(&self, id: u16) -> Result<()> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        match state.inventory.as_mut() {
            Some(items) => items.finish_use(id),
            None => anyhow::bail!("UseItem({id}): inventory unavailable"),
        }
    }

    /// Initial torch counter: the installed burn time in seconds, scaled by one and a half,
    /// rounded to even and capped at 255. A missing `torch_time` is unavailable, not defaulted.
    pub(super) fn torch_start(&self) -> Result<u8> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        let seconds = state
            .torch_time
            .context("ITEM.INI torch_time unavailable")?;
        Ok((f64::from(seconds.max(1)) * 1.5)
            .round_ties_even()
            .min(255.0) as u8)
    }

    /// Owned count of `id`, zero while the inventory is closed.
    pub(super) fn item_count(&self, id: u16) -> Result<u32> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        match state.inventory.as_ref() {
            Some(items) => items.count(id),
            None => Ok(0),
        }
    }

    /// Drop one unit of `id` as the `DropItem` native does.
    pub(super) fn drop_one(&self, id: u16) -> Result<()> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        match state.inventory.as_mut() {
            Some(items) => items.remove(id, 1),
            None => Ok(()),
        }
    }

    /// Whether an item definition exists, for rules that treat an unknown held item as an error.
    pub(super) fn item_defined(&self, id: u16) -> bool {
        let state = self.0.lock().expect("script HUD lock poisoned");
        state
            .inventory
            .as_ref()
            .is_some_and(|items| items.begin_use_definition(id))
    }

    /// Whether the player owns at least one unit of item `id`.
    pub fn item_owned(&self, id: u16) -> bool {
        self.item_count(id).is_ok_and(|count| count > 0)
    }

    /// Item zero is the compass: using it flips the shared flag.
    pub(super) fn toggle_compass(&self) {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        state.compass_on = !state.compass_on;
        // The later HUD input pass observes this same accepted use.
        state.use_consumed = true;
    }

    /// Selected record ID, independent of ownership or visibility; zero when closed.
    pub fn active_item(&self) -> Result<u16> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        Ok(state
            .inventory
            .as_ref()
            .and_then(super::inventory::Inventory::selected)
            .unwrap_or(0))
    }

    /// The selected item, `None` while nothing is selected or the inventory is closed.
    pub(super) fn selected_item(&self) -> Result<Option<u16>> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        Ok(state
            .inventory
            .as_ref()
            .and_then(super::inventory::Inventory::selected))
    }

    pub(super) fn inventory_ready(&self) -> Result<bool> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        Ok(state.inventory.is_some())
    }

    /// The examine view's data for item `id`; `None` is the original's absent item.
    pub fn examine_item(&self, id: u32) -> Result<Option<crate::item_viewer::ExamineItem>> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        Ok(state
            .inventory
            .as_ref()
            .and_then(|items| items.examine_item(id)))
    }

    /// The hand model of installed item `id` for the display natives. `None` is the original's
    /// no match: the item system is off or the list does not hold the id.
    pub(super) fn item_hand_model(
        &self,
        id: u32,
    ) -> Result<Option<cyrus_assets::hud::ItemHandModel>> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        Ok(state
            .inventory
            .as_ref()
            .and_then(|items| items.hand_model(id))
            .cloned())
    }

    /// Whether the installed item list defines `id` as a weapon; quantity is not tested.
    pub(super) fn defined_weapon(&self, id: u8) -> Result<bool> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        Ok(state
            .inventory
            .as_ref()
            .is_some_and(|items| items.defined_weapon(id)))
    }

    pub(super) fn owned_weapon(&self, id: u8) -> Result<bool> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        Ok(state
            .inventory
            .as_ref()
            .is_some_and(|items| items.owned_weapon(id)))
    }

    pub(super) fn validate_weapon(&self, id: u8) -> Result<()> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        if let Some(error) = &state.inventory_error {
            anyhow::bail!("inventory initialization: {error}");
        }
        state
            .inventory
            .as_ref()
            .context("installed inventory data unavailable")?
            .validate_weapon(id)
    }

    pub(super) fn validate_item(&self, id: u16) -> Result<()> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        state
            .inventory
            .as_ref()
            .context("installed inventory data unavailable")?
            .count(id)?;
        Ok(())
    }

    /// Script selection accepts any defined ID; the item overlay repairs exhausted selection.
    pub fn select_item(&self, id: u16) -> Result<()> {
        self.0
            .lock()
            .expect("script HUD lock poisoned")
            .inventory
            .as_mut()
            .context("installed inventory data unavailable")?
            .select(id)
    }

    /// Accepted logbook text, or the retained local-state load error.
    pub fn entries(&self) -> Result<Vec<String>> {
        let state = self.0.lock().expect("script HUD lock poisoned");
        Ok(state
            .journal
            .as_ref()
            .context("script HUD data unavailable")?
            .entries()?
            .to_vec())
    }

    /// Persist one accepted manual entry through the existing journal owner.
    /// Failed writes leave accepted entries and notification unchanged.
    pub fn append_manual_entry(&self, text: &str) -> Result<()> {
        self.0
            .lock()
            .expect("script HUD lock poisoned")
            .journal
            .as_mut()
            .context("script HUD journal unavailable")?
            .append_manual(text)
    }

    /// Capture accepted text, duplicate tags and pending notification without effects.
    /// Unconfigured or malformed local journal state cannot be saved.
    pub fn snapshot_journal(&self) -> Result<super::JournalSnapshot> {
        self.0
            .lock()
            .expect("script HUD lock poisoned")
            .journal
            .as_ref()
            .context("script HUD data unavailable")?
            .snapshot()
    }

    /// Control diagnostics without consuming pending presentation requests or exposing RTX text.
    pub fn inspect(&self) -> serde_json::Value {
        let state = self.0.lock().expect("script HUD lock poisoned");
        serde_json::json!({
            "ready": state.data.is_some() && state.inventory_error.is_none(),
            "powerups": state.powerups,
            "compass_on": state.compass_on,
            "inventory_error": state.inventory_error,
            "inventory": state.inventory.as_ref().map(super::inventory::Inventory::inspect),
            "logbook_entries": state.journal.as_ref().and_then(|journal| journal.entries().ok()).map(<[String]>::len),
            "logbook_error": state.journal.as_ref().and_then(|journal| journal.entries().err()).map(|error| error.to_string()),
        })
    }

    pub(super) fn handles(function: Native) -> bool {
        [
            Native::ShowBitmap,
            Native::UnShowBitmap,
            Native::AddLog,
            Native::DropItem,
            Native::DropAllItems,
            Native::HaveItem,
            Native::SelectItem,
        ]
        .contains(&function)
    }

    pub(super) fn call(&self, function: Native, arguments: &[Argument]) -> Result<i32> {
        let mut state = self.0.lock().expect("script HUD lock poisoned");
        if function == Native::DropAllItems {
            anyhow::ensure!(arguments.is_empty(), "DropAllItems requires no arguments");
            if state.inventory.is_none() && state.inventory_error.is_none() {
                return Ok(0);
            }
            if let Some(error) = &state.inventory_error {
                anyhow::bail!("inventory initialization: {error}");
            }
            state
                .inventory
                .as_mut()
                .context("installed inventory data unavailable")?
                .drop_all()?;
            return Ok(0);
        }
        if [Native::DropItem, Native::HaveItem, Native::SelectItem].contains(&function) {
            let expected = if function == Native::DropItem { 2 } else { 1 };
            anyhow::ensure!(
                arguments.len() == expected,
                "{function} requires {expected} arguments"
            );
            if (function == Native::DropItem || function == Native::HaveItem)
                && state.inventory.is_none()
                && state.inventory_error.is_none()
            {
                return Ok(0);
            }
            let id = u16::try_from(arguments[0].integer()?)
                .context("inventory item ID outside u16 range")?;
            if let Some(error) = &state.inventory_error {
                anyhow::bail!("inventory initialization: {error}");
            }
            let items = state
                .inventory
                .as_mut()
                .context("installed inventory data unavailable")?;
            if function == Native::HaveItem {
                return i32::try_from(items.count(id)?)
                    .context("item count outside script integer range");
            }
            if function == Native::DropItem {
                items.remove(id, arguments[1].integer()?)?;
            } else {
                items.select(id)?;
            }
            return Ok(0);
        }
        let frames = state
            .data
            .as_ref()
            .context("installed script HUD data unavailable")?;
        if function == Native::ShowBitmap {
            let [id, frame] = arguments else {
                anyhow::bail!("ShowBitmap requires two arguments")
            };
            let (id, frame) = (id.integer()?, frame.integer()?);
            anyhow::ensure!(
                (0..=1).contains(&id) && frame >= 0 && (frame as usize) < *frames,
                "ShowBitmap({id}, {frame}): invalid id or installed atlas frame"
            );
            let (id, frame) = (
                id as u8,
                u8::try_from(frame).context("ShowBitmap frame exceeds HUD range")?,
            );
            if !state
                .powerups
                .iter()
                .flatten()
                .any(|(_, shown)| *shown == frame)
            {
                let slot = state
                    .powerups
                    .iter()
                    .position(Option::is_none)
                    .unwrap_or(state.next_slot);
                state.powerups[slot] = Some((id, frame));
                state.next_slot = 1 - slot;
            }
        } else if function == Native::UnShowBitmap {
            let [id] = arguments else {
                anyhow::bail!("UnShowBitmap requires one argument")
            };
            let id = id.integer()?;
            if let Some(slot) = state
                .powerups
                .iter_mut()
                .find(|slot| slot.is_some_and(|(shown, _)| i32::from(shown) == id))
            {
                *slot = None;
            }
        } else {
            let [tag] = arguments else {
                anyhow::bail!("AddLog requires one argument")
            };
            state
                .journal
                .as_mut()
                .context("script HUD data unavailable")?
                .add_log(tag.integer()?)?;
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::ScriptHud;

    #[test]
    fn replenishing_health_preserves_longer_feedback_timers() {
        for (initial, expected) in [(0, 25), (24, 25), (25, 25), (26, 26), (49, 49), (50, 50)] {
            let hud = ScriptHud::default();
            hud.0.lock().unwrap().health_feedback_ticks = initial;
            hud.request_replenish_health_feedback();
            assert_eq!(hud.health_feedback_ticks(), expected);
        }
    }

    #[test]
    fn health_feedback_has_one_timer_with_ordered_visibility_and_pin_rules() {
        let hud = ScriptHud::default();
        assert_eq!(hud.health_feedback_ticks(), 0);
        assert!(!hud.advance_health_feedback(false, 0, 0, 1));
        hud.request_health_feedback();
        assert!(hud.advance_health_feedback(false, 0, 0, 24));
        assert_eq!(hud.health_feedback_ticks(), 1);
        assert!(hud.advance_health_feedback(false, 0, 0, 1));
        assert!(!hud.advance_health_feedback(false, 0, 0, 1));
        hud.request_health_feedback();
        assert!(!hud.advance_health_feedback(false, 1, 0, 100));
        assert_eq!(hud.health_feedback_ticks(), 25);
        assert!(hud.advance_health_feedback(true, 0, 0, 100));
        hud.request_health_feedback();
        assert_eq!(hud.health_feedback_ticks(), 50);
        hud.reset_health_feedback();
        assert_eq!(hud.health_feedback_ticks(), 25);
        assert!(hud.advance_health_feedback(false, 0, 1, 100));
        assert_eq!(hud.health_feedback_ticks(), 0);
    }
}

#[cfg(feature = "original-save-import")]
mod original;
