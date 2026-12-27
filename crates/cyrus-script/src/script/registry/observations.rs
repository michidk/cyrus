//! What a world records about its own updates for hosts and mods to read; none of it is saved.
use super::{NativeCall, damage, defence, lifecycle};
use cyrus_soup::Native;
use std::collections::{BTreeMap, BTreeSet};

/// The transient logs of one world.
#[derive(Default)]
pub(super) struct Observations {
    /// Natives a mod watches.
    pub(super) native_watch: BTreeSet<Native>,
    /// Calls made to the watched natives since the log was last taken.
    pub(super) native_calls: Vec<NativeCall>,
    /// Health losses since the log was last taken.
    pub(super) damage: damage::DamageLog,
    /// Each actor's last combat entry or defence selection inputs, by actor index.
    pub(super) defence_pacing: BTreeMap<usize, defence::DefencePacingObservation>,
    /// Actor lifecycle changes for presentation.
    pub(super) lifecycle: lifecycle::LifecycleLog,
}
