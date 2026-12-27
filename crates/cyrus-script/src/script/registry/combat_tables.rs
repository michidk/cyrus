//! Installed combat tables and thresholds one world's actors share.
use cyrus_assets::script::{Scripts, combat, weapon};
use std::collections::BTreeMap;

/// The installed combat configuration of a world, copied from its [`Scripts`] at admission.
#[derive(Default)]
pub(super) struct CombatTables {
    /// Installed hand/hilt model identities and signed ROB weapon lengths.
    pub(super) weapons: BTreeMap<u16, weapon::Weapon>,
    /// Installed type-three held model identities and signed negative-Y bounds.
    pub(super) torches: BTreeMap<u16, weapon::Torch>,
    /// Contiguous installed attack table, shared by all combat-capable actors.
    pub(super) attacks: Vec<combat::Attack>,
    /// Contiguous installed defense table used by the four receiver defense slots.
    pub(super) defenses: Vec<combat::Defense>,
    /// Installed fighting-query horizontal threshold in Q8 units.
    pub(super) in_combat_threshold: Option<i32>,
    /// Installed `lineup_distance` in Q8 units.
    pub(super) lineup_distance: Option<i32>,
    /// Installed view-test distance in map units.
    pub(super) view_distance: Option<i32>,
    /// Installed multiple-attacker angular spacing threshold, without scaling.
    pub(super) non_engaged_spacing: Option<i32>,
    /// Installed sword-clank effect IDs; omissions remain unavailable.
    pub(super) clank_effects: [Option<i32>; 2],
}

impl From<&Scripts> for CombatTables {
    fn from(scripts: &Scripts) -> Self {
        Self {
            weapons: scripts.weapons.clone(),
            torches: scripts.torches.clone(),
            attacks: scripts.combat_attacks.clone(),
            defenses: scripts.combat_defenses.clone(),
            in_combat_threshold: scripts.in_combat_threshold,
            lineup_distance: scripts.lineup_distance,
            view_distance: scripts.view_distance,
            non_engaged_spacing: scripts.non_engaged_spacing,
            clank_effects: scripts.combat_clank_effects,
        }
    }
}
