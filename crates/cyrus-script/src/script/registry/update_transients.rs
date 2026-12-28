//! State a world keeps only while an ordinary update runs; none of it is saved.
use super::SurfaceTransition;

/// The per-update transients of one world.
#[derive(Default)]
pub(super) struct UpdateTransients {
    /// While a call routed to another actor runs, the actor that made it: the original's current
    /// script actor, which `Offset` attaches. Transient.
    pub(super) routed_caller: Option<usize>,
    /// The model candidate list of the latest ordinary candidate gather. The original keeps one
    /// global list, so a receiver that gathers none reads its predecessor's; transient, never saved.
    pub(super) retained_candidates: cyrus_collision::candidates::CollisionCandidates,
    /// Frame transient models the hand and hilt display natives placed; emptied at the start of
    /// every ordinary update (the original's per-frame pool reset), never saved.
    pub(super) display_attachments: Vec<crate::script::attachment::DisplayAttachment>,
    /// Whether the actor now updating was rolled back this update (the original's shared changed
    /// flag): the stable-position or water rollback restored its pose. Cleared as each ordinary
    /// update starts; never saved.
    pub(super) rolled_back: bool,
    /// Water and lava transitions the selected player's forward probes noticed, in query order;
    /// the caller that owns the random stream and sound sink runs them right after the probe.
    pub(super) pending_surface_transitions: Vec<SurfaceTransition>,
}
