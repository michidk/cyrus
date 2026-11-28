//! Session item ownership and selection from installed inventory definitions.
use anyhow::{Context, Result};
use cyrus_assets::hud::{HudAsset, InventoryItem};
use std::collections::BTreeMap;

#[cfg(feature = "original-save-import")]
mod original_export;

// Items the engine addresses by fixed index (preservation `engine/hud.md`, `engine/SOUP.md`), named
// after the installed ITEM.INI comments.
pub(super) const SABRE: u16 = 1;
pub(super) const HEALTH_POTION: u16 = 4;
pub(super) const SOUL_SWORD: u16 = 13;
/// The charged weapon `chargeWeapon(1)` swaps in for the sabre.
pub(super) const FLAMING_SABRE: u16 = 75;

// ITEM.INI `flags` bits (preservation `config/item-ini.md`).
/// Dropping the item removes it entirely, whatever the owned count.
const REMOVE_ON_DROP: u32 = 1;
/// Using the item drops one unit when the use changed its count.
const DROP_AFTER_USE: u32 = 2;
/// Using the item then empties it.
const REMOVE_AFTER_USE: u32 = 4;

/// Current item presentation. Ownership includes hidden items; cycling excludes them.
pub struct InventoryView {
    pub selected: Option<u16>,
    pub counts: BTreeMap<u16, u32>,
}

/// Complete inventory continuation, separate from the original SVIT file codec.
/// Installed definitions are retained to reject restoration against different content.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct InventorySnapshot {
    version: u32,
    definitions: BTreeMap<u16, InventoryItem>,
    items: BTreeMap<u16, SavedItem>,
    selected: Option<u16>,
    #[serde(default)]
    saved_counts: BTreeMap<u16, SavedCount>,
    #[serde(default)]
    original_encoding: Option<OriginalEncoding>,
}

/// Original flag representations and selection identity retained across native saves.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct OriginalEncoding {
    flags: BTreeMap<u16, OriginalItemEncoding>,
    selected: i32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct OriginalItemEncoding {
    hide: u8,
    pushed: u8,
}

/// PushItem keeps the first saved word until PopItem clears its flag.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SavedCount {
    value: u32,
    pushed: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SavedItem {
    count: u32,
    total: u32,
    player_max: u32,
    hidden: bool,
    #[serde(default)]
    used: Option<u32>,
}

/// What using an owned item starts: its type and its use script with the instance limit.
pub(super) struct ItemUse {
    pub item_type: cyrus_assets::hud::ItemKind,
    pub script: Option<(String, i32)>,
}

/// Opaque replacement inventory for whole-session candidate assembly.
/// Construction from a snapshot never runs startup, acquisition or weapon callbacks.
#[derive(Clone)]
pub struct Inventory {
    definitions: BTreeMap<u16, InventoryItem>,
    items: BTreeMap<u16, InventoryItem>,
    selected: Option<u16>,
    saved_counts: BTreeMap<u16, SavedCount>,
    used: BTreeMap<u16, Option<u32>>,
    original_encoding: Option<OriginalEncoding>,
}
impl Inventory {
    /// Capture every item, including hidden, empty and final installed records.
    pub fn snapshot(&self) -> InventorySnapshot {
        InventorySnapshot {
            version: 1,
            definitions: self.definitions.clone(),
            items: self
                .items
                .iter()
                .map(|(&id, item)| {
                    (
                        id,
                        SavedItem {
                            count: item.count,
                            total: item.total,
                            player_max: item.player_max,
                            hidden: item.hidden,
                            used: self.used[&id],
                        },
                    )
                })
                .collect(),
            selected: self.selected,
            saved_counts: self.saved_counts.clone(),
            original_encoding: self.original_encoding.clone(),
        }
    }

    /// Validate exact installed acquisition definitions and return an off-live replacement.
    /// Mutable limits need not match installed limits or contain the saved count.
    /// Selection may name an empty or hidden item and is not repaired during restoration.
    pub fn from_snapshot(hud: &HudAsset, snapshot: InventorySnapshot) -> Result<Self> {
        anyhow::ensure!(
            snapshot.version == 1,
            "inventory snapshot version {} is unsupported",
            snapshot.version
        );
        anyhow::ensure!(
            snapshot.definitions.keys().eq(hud.inventory.keys())
                && snapshot.items.keys().eq(hud.inventory.keys()),
            "inventory snapshot item census differs from ITEM.INI"
        );
        for (&id, installed) in &hud.inventory {
            let saved = &snapshot.definitions[&id];
            anyhow::ensure!(
                saved.weapon == installed.weapon
                    && saved.count == installed.count
                    && saved.total == installed.total
                    && saved.player_max == installed.player_max
                    && saved.hidden == installed.hidden
                    && saved.flags == installed.flags
                    && saved.required_items == installed.required_items
                    && saved.drop_add_items == installed.drop_add_items
                    && saved.add_items == installed.add_items
                    && saved.remove_drop_items == installed.remove_drop_items
                    && saved.item_type == installed.item_type
                    && saved.use_script == installed.use_script
                    && saved.script_instances == installed.script_instances
                    && saved.drop_use_items == installed.drop_use_items,
                "inventory snapshot item {id}: installed definition differs"
            );
        }
        if let Some(id) = snapshot.selected {
            anyhow::ensure!(
                hud.inventory.contains_key(&id),
                "inventory snapshot selected item {id}: definition absent"
            );
        }
        for id in snapshot.saved_counts.keys() {
            anyhow::ensure!(
                hud.inventory.contains_key(id),
                "inventory snapshot saved count item {id}: definition absent"
            );
        }
        let mut items = hud.inventory.clone();
        let mut used = BTreeMap::new();
        for (id, saved) in snapshot.items {
            let item = items.get_mut(&id).expect("validated inventory census");
            item.count = saved.count;
            item.total = saved.total;
            item.player_max = saved.player_max;
            item.hidden = saved.hidden;
            used.insert(id, saved.used);
        }
        Ok(Self {
            definitions: hud.inventory.clone(),
            items,
            selected: snapshot.selected,
            saved_counts: snapshot.saved_counts,
            original_encoding: snapshot.original_encoding,
            used,
        })
    }

    /// Restore original SVIT ownership without acquisition or pickup callbacks.
    /// The final initialized item has no saved record and retains its defaults.
    #[cfg(feature = "original-save-import")]
    pub(super) fn from_original(
        hud: &HudAsset,
        saved: &rgpre::import::savegame::SaveInventory,
    ) -> Result<Self> {
        anyhow::ensure!(
            saved.items.len() + 1 == hud.inventory.len(),
            "original SVIT item count differs from ITEM.INI"
        );
        let mut items = hud.inventory.clone();
        let mut saved_counts = BTreeMap::new();
        let mut used = items
            .keys()
            .map(|&id| (id, None))
            .collect::<BTreeMap<_, _>>();
        for ((&id, item), saved) in items.iter_mut().zip(&saved.items) {
            used.insert(id, Some(saved.item_used()));
            item.count = saved
                .player_total
                .try_into()
                .with_context(|| format!("original SVIT item {id}: negative count"))?;
            item.total = saved
                .total
                .try_into()
                .with_context(|| format!("original SVIT item {id}: negative total"))?;
            item.player_max = saved
                .player_max
                .try_into()
                .with_context(|| format!("original SVIT item {id}: negative player_max"))?;
            item.hidden = saved.hide != 0;
            saved_counts.insert(
                id,
                SavedCount {
                    value: saved.unknown_12,
                    pushed: saved.unknown_01 != 0,
                },
            );
        }
        let selected = u16::try_from(saved.selected_item)
            .ok()
            .filter(|id| items.contains_key(id));
        Ok(Self {
            definitions: hud.inventory.clone(),
            used,
            items,
            selected,
            saved_counts,
            original_encoding: Some(OriginalEncoding {
                flags: hud
                    .inventory
                    .keys()
                    .copied()
                    .zip(saved.items.iter().map(|item| OriginalItemEncoding {
                        hide: item.hide,
                        pushed: item.unknown_01,
                    }))
                    .collect(),
                selected: saved.selected_item,
            }),
        })
    }

    /// Full load overwrites every serialized item and retains the unsaved terminal
    /// initialized record. The prior allocation must belong to the same ITEM.INI.
    #[cfg(feature = "original-save-import")]
    pub(super) fn from_original_load(
        hud: &HudAsset,
        saved: &rgpre::import::savegame::SaveInventory,
        prior: &InventorySnapshot,
    ) -> Result<Self> {
        let previous = Self::from_snapshot(hud, prior.clone())?;
        let mut replacement = Self::from_original(hud, saved)?;
        let (&last, _) = hud
            .inventory
            .last_key_value()
            .context("original inventory is empty")?;
        replacement
            .items
            .insert(last, previous.items[&last].clone());
        replacement.used.insert(last, previous.used[&last]);
        if let Some(count) = previous.saved_counts.get(&last) {
            replacement.saved_counts.insert(last, count.clone());
        }
        Ok(replacement)
    }

    pub(super) fn new(hud: &HudAsset) -> Result<Self> {
        let mut inventory = Self {
            definitions: hud.inventory.clone(),
            items: hud.inventory.clone(),
            selected: hud.inventory.keys().next().copied(),
            saved_counts: BTreeMap::new(),
            original_encoding: None,
            used: hud.inventory.keys().map(|&id| (id, Some(0))).collect(),
        };
        for &id in &hud.start_items {
            inventory
                .add(id, 1, &mut |_| {
                    anyhow::bail!("startup acquisition has no initial item record")
                })
                .with_context(|| format!("ITEM.INI start_item_list item {id}"))?;
        }
        if let Some(id) = hud.selected {
            inventory.select(id).context("ITEM.INI start_item_select")?;
        }
        Ok(inventory)
    }
    pub(super) fn selected(&self) -> Option<u16> {
        self.selected
    }

    pub(super) fn inspect(&self) -> serde_json::Value {
        serde_json::json!({
            "selected": self.selected,
            "counts": self.items.iter().map(|(&id, item)| (id, item.count)).collect::<BTreeMap<_, _>>(),
        })
    }
    pub(super) fn count(&self, id: u16) -> Result<u32> {
        Ok(self
            .items
            .get(&id)
            .with_context(|| format!("ITEM.INI item {id}: definition absent"))?
            .count)
    }
    pub(super) fn add(
        &mut self,
        id: u16,
        amount: i32,
        assign_weapon: &mut dyn FnMut(u8) -> Result<()>,
    ) -> Result<()> {
        self.acquire(id, amount, &mut Vec::new(), assign_weapon)
    }

    pub(super) fn validate_weapon(&self, id: u8) -> Result<()> {
        let item = self
            .items
            .get(&u16::from(id))
            .with_context(|| format!("ITEM.INI item {id}: weapon definition absent"))?;
        anyhow::ensure!(
            item.weapon,
            "ITEM.INI item {id}: assigned item is not a weapon"
        );
        Ok(())
    }

    /// What the examine view shows for `id`; `None` is an item absent from the list.
    pub(super) fn examine_item(&self, id: u32) -> Option<crate::item_viewer::ExamineItem> {
        let item = self.definitions.get(&u16::try_from(id).ok()?)?;
        Some(crate::item_viewer::ExamineItem {
            model: match &item.inventory_model {
                cyrus_assets::hud::ItemHandModel::Model(name) => Some(name.clone()),
                _ => None,
            },
            exported: !matches!(
                item.inventory_model,
                cyrus_assets::hud::ItemHandModel::Unexported
            ),
            extents: item.inventory_extents,
            description: item.description.clone(),
        })
    }

    /// The installed item list's hand model for `id`; `None` is no match (an absent item).
    pub(super) fn hand_model(&self, id: u32) -> Option<&cyrus_assets::hud::ItemHandModel> {
        Some(&self.definitions.get(&u16::try_from(id).ok()?)?.hand_model)
    }

    pub(super) fn defined_weapon(&self, id: u8) -> bool {
        self.items
            .get(&u16::from(id))
            .is_some_and(|item| item.weapon)
    }

    pub(super) fn owned_weapon(&self, id: u8) -> bool {
        self.items
            .get(&u16::from(id))
            .is_some_and(|item| item.weapon && item.count > 0)
    }

    fn repair_empty_selection(
        &mut self,
        assign_weapon: &mut dyn FnMut(u8) -> Result<()>,
    ) -> Result<()> {
        if self.selected.is_some() {
            return Ok(());
        }
        let candidate = self.items.contains_key(&1).then_some(1).or_else(|| {
            self.items
                .iter()
                .find(|(_, item)| item.count != 0 && item.weapon)
                .or_else(|| self.items.iter().find(|(_, item)| item.count != 0))
                .map(|(&id, _)| id)
        });
        if let Some(id) = candidate {
            assign_weapon(id as u8)?;
            self.selected = Some(id);
        }
        Ok(())
    }

    fn requirements(&self, id: u16, path: &mut Vec<u16>) -> Result<bool> {
        anyhow::ensure!(
            !path.contains(&id),
            "ITEM.INI required_item_list cycle at item {id}: {path:?}"
        );
        path.push(id);
        let item = self
            .items
            .get(&id)
            .with_context(|| format!("ITEM.INI required item {id}: definition absent"))?;
        for &required in &item.required_items {
            if self.count(required)? == 0 || !self.requirements(required, path)? {
                path.pop();
                return Ok(false);
            }
        }
        path.pop();
        Ok(true)
    }

    fn acquire(
        &mut self,
        id: u16,
        amount: i32,
        path: &mut Vec<u16>,
        assign_weapon: &mut dyn FnMut(u8) -> Result<()>,
    ) -> Result<()> {
        let item = self
            .items
            .get(&id)
            .with_context(|| format!("AddItem({id}): ITEM.INI definition absent"))?;
        let admitted = u32::try_from(amount)
            .unwrap_or(0)
            .min(item.total.saturating_sub(item.count))
            .min(item.player_max.saturating_sub(item.count));
        if admitted == 0 || !self.requirements(id, &mut Vec::new())? {
            return Ok(());
        }
        anyhow::ensure!(
            !path.contains(&id),
            "ITEM.INI add_item_list cycle at item {id}: {path:?}"
        );
        let drops = item.drop_add_items.clone();
        let adds = item.add_items.clone();
        path.push(id);
        for other in drops {
            self.remove(other, 1)
                .with_context(|| format!("ITEM.INI drop_add_item_list[{id}] item {other}"))?;
        }
        for other in adds {
            self.acquire(other, 1, path, assign_weapon)
                .with_context(|| format!("ITEM.INI add_item_list[{id}] item {other}"))?;
        }
        path.pop();
        self.repair_empty_selection(assign_weapon)?;
        let item = self.items.get_mut(&id).expect("validated item");
        item.count = item
            .count
            .checked_add(admitted)
            .with_context(|| format!("AddItem({id}): count exceeds u32"))?;
        Ok(())
    }

    /// ItemUsed returns the raw wrapping completion word, independently of ownership.
    pub(super) fn item_used(&self, id: u32) -> Result<i32> {
        let key = u16::try_from(id)
            .with_context(|| format!("ItemUsed({id}): ITEM.INI identifier outside u16 range"))?;
        let used = self
            .used
            .get(&key)
            .with_context(|| format!("ItemUsed({id}): ITEM.INI definition absent"))?
            .with_context(|| format!("ItemUsed({id}): legacy inventory has no use history"))?;
        Ok(used as i32)
    }

    pub(super) fn begin_use_definition(&self, id: u16) -> bool {
        self.items.contains_key(&id)
    }

    /// Check that `id` can be used and report what using it starts.
    pub(super) fn begin_use(&self, id: u16) -> Result<ItemUse> {
        let item = self
            .items
            .get(&id)
            .with_context(|| format!("UseItem({id}): ITEM.INI definition absent"))?;
        anyhow::ensure!((item.count as i32) > 0, "UseItem({id}): item not owned");
        Ok(ItemUse {
            item_type: item.item_type,
            script: item
                .use_script
                .clone()
                .map(|name| (name, item.script_instances)),
        })
    }

    /// Consume a used item: drop one unit of each `drop_use_item_list` entry, drop one unit of the
    /// item itself when that changed its count and flag bit two is set, and empty it when flag bit
    /// four is set.
    pub(super) fn finish_use(&mut self, id: u16) -> Result<()> {
        let before = self.count(id)?;
        let dropped = self.items[&id].drop_use_items.clone();
        for other in dropped {
            self.remove(other, 1)
                .with_context(|| format!("ITEM.INI drop_use_item_list[{id}] item {other}"))?;
        }
        let flags = self.items[&id].flags;
        if self.count(id)? != before && flags & DROP_AFTER_USE != 0 {
            self.remove(id, 1)?;
        }
        if flags & REMOVE_AFTER_USE != 0 {
            self.clear(id)?;
        }
        if let Some(used) = self.used.get_mut(&id).expect("validated item use") {
            *used = used.wrapping_add(1);
        }
        Ok(())
    }

    pub(super) fn remove(&mut self, id: u16, amount: i32) -> Result<()> {
        if amount <= 0 {
            return Ok(());
        }
        let item = self
            .items
            .get_mut(&id)
            .with_context(|| format!("DropItem({id}): ITEM.INI definition absent"))?;
        item.count = item.count.saturating_sub(amount as u32);
        if item.flags & REMOVE_ON_DROP != 0 {
            item.count = 0;
        }
        self.remove_dependents(id, &mut Vec::new())
    }

    /// Apply SOUP `SubItem` signed normalization and wrapping subtraction without drop effects.
    pub(super) fn subtract(&mut self, id: u32, amount: i32) -> Result<()> {
        let key = u16::try_from(id)
            .with_context(|| format!("SubItem({id}): ITEM.INI identifier outside u16 range"))?;
        let item = self
            .items
            .get_mut(&key)
            .with_context(|| format!("SubItem({id}): ITEM.INI definition absent"))?;
        let current = item.count as i32;
        let amount = if amount < 0 {
            amount.wrapping_neg()
        } else {
            amount
        };
        item.count = current.wrapping_sub(amount.min(current)) as u32;
        Ok(())
    }

    /// Replace only the owned word, retaining the first saved word across repeated pushes.
    /// Preservation's SOUP PushItem contract uses unsigned identifiers and raw 32-bit values.
    pub(super) fn push_count(&mut self, id: u32, value: i32) -> Result<i32> {
        let key = u16::try_from(id)
            .with_context(|| format!("PushItem({id}): ITEM.INI identifier outside u16 range"))?;
        let item = self
            .items
            .get_mut(&key)
            .with_context(|| format!("PushItem({id}): ITEM.INI definition absent"))?;
        let saved = self.saved_counts.entry(key).or_insert(SavedCount {
            value: 0,
            pushed: false,
        });
        if !saved.pushed {
            saved.value = item.count;
            saved.pushed = true;
            if let Some(original) = self
                .original_encoding
                .as_mut()
                .and_then(|encoding| encoding.flags.get_mut(&key))
            {
                original.pushed = 1;
            }
        }
        item.count = value as u32;
        Ok(value)
    }

    /// Replace consecutive identifiers, retaining earlier writes if a later lookup fails.
    /// Preservation's PushAllItems contract enumerates identifiers, not item records.
    pub(super) fn push_all_counts(&mut self, value: i32) -> Result<()> {
        for id in 0..self.items.len() {
            self.push_count(id as u32, value)?;
        }
        Ok(())
    }

    /// Restore a pushed word once; later pops return the current word without restoring again.
    /// The saved word survives restoration, following preservation's SOUP PopItem contract.
    pub(super) fn pop_count(&mut self, id: u32) -> Result<i32> {
        let key = u16::try_from(id)
            .with_context(|| format!("PopItem({id}): ITEM.INI identifier outside u16 range"))?;
        let item = self
            .items
            .get_mut(&key)
            .with_context(|| format!("PopItem({id}): ITEM.INI definition absent"))?;
        if let Some(saved) = self.saved_counts.get_mut(&key)
            && saved.pushed
        {
            saved.pushed = false;
            item.count = saved.value;
            if let Some(original) = self
                .original_encoding
                .as_mut()
                .and_then(|encoding| encoding.flags.get_mut(&key))
            {
                original.pushed = 0;
            }
        }
        Ok(item.count as i32)
    }

    /// Restore every consecutive identifier, then ensure a selection. An absent identifier fails
    /// after the earlier restorations, as preservation's PopAllItems contract states.
    pub(super) fn pop_all_counts(
        &mut self,
        assign_weapon: &mut dyn FnMut(u8) -> Result<()>,
    ) -> Result<()> {
        for id in 0..self.items.len() {
            self.pop_count(id as u32)?;
        }
        self.repair_empty_selection(assign_weapon)
    }

    /// Empty one item's count directly: no dependent removal and no flag handling.
    pub(super) fn clear(&mut self, id: u16) -> Result<()> {
        self.items
            .get_mut(&id)
            .with_context(|| format!("RemoveItem({id}): ITEM.INI definition absent"))?
            .count = 0;
        Ok(())
    }

    fn remove_dependents(&mut self, id: u16, path: &mut Vec<u16>) -> Result<()> {
        if self.count(id)? == 0 {
            return Ok(());
        }
        anyhow::ensure!(
            !path.contains(&id),
            "ITEM.INI remove_drop_item_list cycle at item {id}: {path:?}"
        );
        path.push(id);
        let dependents = self.items[&id].remove_drop_items.clone();
        for other in dependents {
            self.remove_dependents(other, path)
                .with_context(|| format!("ITEM.INI remove_drop_item_list[{id}] item {other}"))?;
            self.items
                .get_mut(&other)
                .expect("validated dependent")
                .count = 0;
        }
        path.pop();
        Ok(())
    }
    /// Drop every owned item in id order, then clear the selection. The original walks ids
    /// zero up to the item count, so a definition gap is an error rather than skipped.
    pub(super) fn drop_all(&mut self) -> Result<()> {
        let count = u16::try_from(self.items.len()).context("item definitions exceed u16")?;
        for id in 0..count {
            let owned = self.count(id)?;
            if owned != 0 {
                self.remove(id, i32::try_from(owned).context("item count exceeds i32")?)?;
            }
        }
        self.selected = None;
        Ok(())
    }
    pub(super) fn select(&mut self, id: u16) -> Result<()> {
        self.count(id)?;
        self.selected = Some(id);
        Ok(())
    }
    /// Unhidden owned items and their counts in ID order, without repairing the selection.
    pub(super) fn listed(&self) -> (Vec<(u16, u32)>, Option<u16>) {
        let items = self
            .items
            .iter()
            .filter(|(_, item)| item.count > 0 && !item.hidden)
            .map(|(&id, item)| (id, item.count))
            .collect();
        (items, self.selected)
    }
    pub(super) fn view(&mut self, cycle: Option<bool>) -> InventoryView {
        let valid: Vec<_> = self
            .items
            .iter()
            .filter_map(|(&id, item)| (item.count > 0 && !item.hidden).then_some(id))
            .collect();
        if self
            .selected
            .is_some_and(|id| self.items.get(&id).is_none_or(|item| item.count == 0))
        {
            self.selected = self
                .selected
                .and_then(|old| valid.iter().copied().find(|id| *id > old))
                .or_else(|| valid.first().copied());
        }
        if let Some(forward) = cycle
            && let Some(old) = self.selected
        {
            self.selected = if forward {
                valid
                    .iter()
                    .copied()
                    .find(|id| *id > old)
                    .or_else(|| valid.first().copied())
            } else {
                valid
                    .iter()
                    .rev()
                    .copied()
                    .find(|id| *id < old)
                    .or_else(|| valid.last().copied())
            };
        }
        InventoryView {
            selected: self.selected,
            counts: self
                .items
                .iter()
                .map(|(&id, item)| (id, item.count))
                .collect(),
        }
    }
}
