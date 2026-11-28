//! Lossless inverse mapping of retained inventory state to original SVIT records.
use super::*;
use rgpre::import::savegame::{SaveInventory, SaveItem, encode_save_inventory};

impl InventorySnapshot {
    /// Stage one parsed SVIT against the caller's exact installed item allocation.
    /// The record carries no IDs, so its association with this ITEM.INI must be
    /// established by the enclosing save/session admission. The required current
    /// snapshot supplies the unsaved terminal item; no defaults are substituted.
    /// This performs neither acquisition effects nor live publication.
    pub fn from_original_load(hud: &HudAsset, saved: &SaveInventory, prior: &Self) -> Result<Self> {
        prior.validate_original_schema(hud)?;
        Inventory::from_original_load(hud, saved, prior)
            .map(|inventory| inventory.snapshot())
            .context("SAVEGAME.SAV SVIT: original inventory record validation")
    }

    fn validate_original_schema(&self, hud: &HudAsset) -> Result<Inventory> {
        let inventory = Inventory::from_snapshot(hud, self.clone())
            .context("SAVEGAME.SAV SVIT: native inventory snapshot validation")?;
        for (&id, installed) in &hud.inventory {
            let retained = &self.definitions[&id];
            anyhow::ensure!(
                retained.hand_model == installed.hand_model
                    && retained.inventory_model == installed.inventory_model
                    && retained.inventory_extents == installed.inventory_extents
                    && retained.description == installed.description,
                "SAVEGAME.SAV SVIT item {id}: installed presentation identity differs"
            );
        }
        Ok(inventory)
    }

    /// Encode the saved initialized item range, excluding the unsaved terminal item.
    /// Requires retained original representations and complete current push/use history.
    /// This produces one record payload, not a complete SAVEGAME slot.
    pub fn export_original(&self, hud: &HudAsset) -> Result<Vec<u8>> {
        let inventory = self.validate_original_schema(hud)?;
        let encoding = inventory
            .original_encoding
            .as_ref()
            .context("SAVEGAME.SAV SVIT: original encoding metadata absent")?;
        let count = hud
            .inventory
            .len()
            .checked_sub(1)
            .context("SAVEGAME.SAV SVIT: initialized item list is empty")?;
        anyhow::ensure!(
            encoding
                .flags
                .keys()
                .copied()
                .eq(hud.inventory.keys().copied().take(count)),
            "SAVEGAME.SAV SVIT: original item owner/order census differs from ITEM.INI"
        );
        let mut items = Vec::with_capacity(count);
        for (&id, item) in inventory.items.iter().take(count) {
            let original = &encoding.flags[&id];
            let history = inventory.saved_counts.get(&id).with_context(|| {
                format!("SAVEGAME.SAV SVIT item {id}: saved push history absent")
            })?;
            let flag = |raw: u8, current: bool, field: &str| -> Result<u8> {
                if (raw != 0) == current {
                    return Ok(raw);
                }
                anyhow::ensure!(
                    raw <= 1,
                    "SAVEGAME.SAV SVIT item {id}: changed noncanonical {field} representation unsupported"
                );
                Ok(u8::from(current))
            };
            let signed = |value: u32, field: &str| -> Result<i32> {
                value.try_into().with_context(|| {
                    format!("SAVEGAME.SAV SVIT item {id}: {field} exceeds supported signed range")
                })
            };
            items.push(SaveItem {
                hide: flag(original.hide, item.hidden, "hide")?,
                // Published 0.20.9 names these fields before their semantic accessors;
                // SAVEGAME's inventory contract defines their push/use ownership.
                unknown_01: flag(original.pushed, history.pushed, "pushed")?,
                total: signed(item.total, "total")?,
                player_max: signed(item.player_max, "player_max")?,
                player_total: signed(item.count, "player_total")?,
                unknown_0e: inventory.used[&id]
                    .with_context(|| format!("SAVEGAME.SAV SVIT item {id}: use counter absent"))?,
                unknown_12: history.value,
            });
        }
        let selected_item = match inventory.selected {
            Some(id) => i32::from(id),
            None => {
                anyhow::ensure!(
                    encoding.selected == -1
                        || u16::try_from(encoding.selected)
                            .is_ok_and(|id| hud.inventory.contains_key(&id)),
                    "SAVEGAME.SAV SVIT: absent selection has unsupported retained identity {}",
                    encoding.selected
                );
                -1
            }
        };
        encode_save_inventory(&SaveInventory {
            items,
            selected_item,
        })
        .map_err(Into::into)
    }
}
