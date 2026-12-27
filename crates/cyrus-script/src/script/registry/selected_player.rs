//! Transient state of a world's selected player that hosts and mods set between updates.
use super::rope_host;
use crate::player::input::{PlayerRequests, PlayerTuning};

/// The selected player's unsaved state.
pub(super) struct SelectedPlayer {
    /// A mod's jump scales for the selected player.
    pub(super) tuning: PlayerTuning,
    /// What a mod asks of the selected player this update.
    pub(super) requests: PlayerRequests,
    /// The selected player's animation pace this update and the fraction of a tick carried
    /// between updates.
    pub(super) tempo: (f32, f32),
    /// The selected player's placement raised by `MovePlayerAboveMe`, applied at the end of the
    /// frame loop.
    pub(super) pending_placement: Option<([i32; 3], u16)>,
    /// The selected player's rope handling state.
    pub(super) rope: rope_host::PlayerRope,
}

impl Default for SelectedPlayer {
    fn default() -> Self {
        Self {
            tuning: Default::default(),
            requests: Default::default(),
            tempo: (1.0, 0.0),
            pending_placement: None,
            rope: Default::default(),
        }
    }
}
