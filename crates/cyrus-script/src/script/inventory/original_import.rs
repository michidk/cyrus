//! Convert original SVIT records into native inventory continuation.
use super::*;
use rgpre::import::savegame::SaveInventory;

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
}
