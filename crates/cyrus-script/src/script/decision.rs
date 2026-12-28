//! Nonplayer decision-stage executors. The pure state machines follow the original's attack
//! executor; callers own the animation request and the combat record fields they pass in.
use super::combat::{CombatDecision, CombatFlags, ExecutorState};
use anyhow::{Context, Result, ensure};
use cyrus_soup::AnimationGroup;
use cyrus_world::heading::{FULL_TURN, HALF_TURN, wrap};

/// Signed difference of two headings, each masked to 0..2047 and wrapped into -1024..=1024.
pub fn heading_difference(first: i32, second: i32) -> i32 {
    let difference = wrap(first) - wrap(second);
    if difference > HALF_TURN {
        difference - FULL_TURN
    } else if difference < -HALF_TURN {
        difference + FULL_TURN
    } else {
        difference
    }
}

/// The facing test of the counter-attack selection: the target's heading minus the actor's is
/// more than 0x300 from zero, so the two face each other.
pub fn facing_each_other(target_heading: i32, own_heading: i32) -> bool {
    heading_difference(target_heading, own_heading).abs() > 0x300
}

/// The same-facing test of the defence selection: the headings differ by less than 0x100.
pub fn facing_alike(own_heading: i32, target_heading: i32) -> bool {
    heading_difference(own_heading, target_heading).abs() < 0x100
}

/// Facts read from the first motion of one populated attack slot for a defence pick. Timing values are nominal animation frames;
/// range values use the same signed distance units as the actor-to-target distance query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefenceCandidate {
    pub min_range: i32,
    pub max_range: i32,
    pub near_timing: i32,
    /// Authored one-based counter-attack reference, before wrapping subtraction.
    pub counter_attack: i32,
}

impl DefenceCandidate {
    /// A defence admits only distances strictly inside its authored range window.
    pub fn usable_at(self, distance: i32) -> bool {
        distance > self.min_range && distance < self.max_range
    }
}

/// Best usable defence kind from nine slots, following preservation's
/// [picker rules](https://github.com/michidk/redguard-preservation/pull/112).
/// Slots six through eight return kind four; equal timings retain the first slot.
/// The caller supplies the original actor-to-target distance query result.
pub fn best_defence(slots: &[Option<DefenceCandidate>; 9], distance: i32) -> Option<i32> {
    pick_defence(slots, distance, None)
}

/// Best usable defence excluding the receiver's current counter-attack index.
/// `current_counter_attack` is already zero-based, as returned by the current-move query.
pub fn open_defence(
    slots: &[Option<DefenceCandidate>; 9],
    distance: i32,
    current_counter_attack: i32,
) -> Option<i32> {
    pick_defence(slots, distance, Some(current_counter_attack))
}

/// Lazy first-motion queries for best/open selection. Counter metadata is required
/// only by open selection after the slot passes its strict distance window.
pub trait DefenceQueries {
    fn window(&mut self, slot: usize) -> Result<Option<(i32, i32)>>;
    fn near_timing(&mut self, slot: usize) -> Result<i32>;
    fn counter_attack(&mut self, slot: usize) -> Result<i32>;
    fn current_counter_attack(&mut self) -> Result<i32>;
}

/// Scan nine slots, preserving open's per-admitted-slot counter query before timing.
/// `open` excludes the live current counter; best selection never queries counters.
pub fn pick_defence_with_queries(
    queries: &mut impl DefenceQueries,
    distance: i32,
    open: bool,
) -> Result<Option<i32>> {
    let mut best_timing = 65536;
    let mut best_kind = None;
    for slot in 0..9 {
        let Some((min, max)) = queries.window(slot)? else {
            continue;
        };
        if distance <= min || distance >= max {
            continue;
        }
        if open {
            let counter = queries.counter_attack(slot)?.wrapping_sub(1);
            if queries.current_counter_attack()? == counter {
                continue;
            }
        }
        let timing = queries.near_timing(slot)?;
        if timing < best_timing {
            best_timing = timing;
            best_kind = Some(if slot >= 6 { 4 } else { slot as i32 });
        }
    }
    Ok(best_kind)
}

fn pick_defence(
    slots: &[Option<DefenceCandidate>; 9],
    distance: i32,
    excluded_counter_attack: Option<i32>,
) -> Option<i32> {
    struct Sampled<'a> {
        slots: &'a [Option<DefenceCandidate>; 9],
        counter: Option<i32>,
    }
    impl DefenceQueries for Sampled<'_> {
        fn window(&mut self, slot: usize) -> Result<Option<(i32, i32)>> {
            Ok(self.slots[slot].map(|c| (c.min_range, c.max_range)))
        }
        fn near_timing(&mut self, slot: usize) -> Result<i32> {
            Ok(self.slots[slot].context("absent defence slot")?.near_timing)
        }
        fn counter_attack(&mut self, slot: usize) -> Result<i32> {
            Ok(self.slots[slot]
                .context("absent defence slot")?
                .counter_attack)
        }
        fn current_counter_attack(&mut self) -> Result<i32> {
            self.counter.context("absent current counter")
        }
    }
    pick_defence_with_queries(
        &mut Sampled {
            slots,
            counter: excluded_counter_attack,
        },
        distance,
        excluded_counter_attack.is_some(),
    )
    .expect("sampled defence queries are complete")
}

/// One slot's paced-selection facts. Geometry queries must use this receiver and target.
#[derive(Clone, Copy, Debug)]
pub struct PacedDefenceCandidate {
    pub defence: DefenceCandidate,
    /// Signed accumulated attack damage read by the same-facing/unarmed-target branch.
    pub damage: i32,
    pub in_arc: bool,
    pub in_reach: bool,
}

/// Shared values sampled for one paced pick. The random draw is inclusive 0..=32767.
#[derive(Clone, Copy, Debug)]
pub struct PacedDefenceInput {
    pub distance: i32,
    pub random_draw: u16,
    pub pacing_sum: i32,
    pub facing_alike: bool,
    pub target_in_combat_stance: bool,
    pub aggression: u8,
}

/// Receiver-owned queries sampled only when the paced picker reaches their branch.
/// Slots are zero-based. Geometry must use the same receiver and target throughout a pick.
pub trait PacedDefenceQueries {
    /// First-motion strict distance window; an unpopulated slot returns `None`.
    fn window(&mut self, slot: usize) -> Result<Option<(i32, i32)>>;
    /// First-motion horizontal arc admission.
    fn in_arc(&mut self, slot: usize) -> Result<bool>;
    /// First-motion elevation admission using bounds-query coordinates.
    fn in_reach(&mut self, slot: usize) -> Result<bool>;
    /// Signed wrapping sum of all authored motion damage values.
    fn damage(&mut self, slot: usize) -> Result<i32>;
    /// First-motion near timing in nominal animation frames.
    fn near_timing(&mut self, slot: usize) -> Result<i32>;
}

impl PacedDefenceQueries for [Option<PacedDefenceCandidate>; 9] {
    fn window(&mut self, slot: usize) -> Result<Option<(i32, i32)>> {
        Ok(self[slot].map(|candidate| (candidate.defence.min_range, candidate.defence.max_range)))
    }
    fn in_arc(&mut self, slot: usize) -> Result<bool> {
        Ok(self[slot].context("paced defence: absent arc slot")?.in_arc)
    }
    fn in_reach(&mut self, slot: usize) -> Result<bool> {
        Ok(self[slot]
            .context("paced defence: absent reach slot")?
            .in_reach)
    }
    fn damage(&mut self, slot: usize) -> Result<i32> {
        Ok(self[slot]
            .context("paced defence: absent damage slot")?
            .damage)
    }
    fn near_timing(&mut self, slot: usize) -> Result<i32> {
        Ok(self[slot]
            .context("paced defence: absent timing slot")?
            .defence
            .near_timing)
    }
}

/// Paced selection from already sampled candidates. Live owners use
/// [`paced_defence_with_queries`] to preserve branch-specific field reads.
pub fn paced_defence(
    decision: &mut CombatDecision,
    slots: &[Option<PacedDefenceCandidate>; 9],
    input: PacedDefenceInput,
) -> Result<i32> {
    let mut queries = *slots;
    paced_defence_with_queries(decision, &mut queries, input)
}

/// Paced defence choice following preservation's
/// [picker rules](https://github.com/michidk/redguard-preservation/pull/112).
/// Returns zero even when no slot qualifies. The armed, differently-facing branch
/// updates the counter and timing threshold without replacing the fallback choice.
/// Queries and divisors are consumed only on admitted branches. An error preserves
/// earlier decision writes, including the armed branch's counter reset.
pub fn paced_defence_with_queries(
    decision: &mut CombatDecision,
    queries: &mut impl PacedDefenceQueries,
    input: PacedDefenceInput,
) -> Result<i32> {
    ensure!(
        input.random_draw <= 32767,
        "paced defence: random draw exceeds 32767"
    );
    let fallback = usize::from(input.random_draw) * 6 / 32767;
    let mut chosen = if queries
        .window(fallback)?
        .is_some_and(|(near, far)| input.distance > near && input.distance < far)
    {
        fallback as i32
    } else {
        0
    };
    let mut damage = 0;
    let mut near_timing = 65536;
    for index in 0..6 {
        let Some((near, far)) = queries.window(index)? else {
            continue;
        };
        if input.distance <= near
            || input.distance >= far
            || !queries.in_arc(index)?
            || !queries.in_reach(index)?
        {
            continue;
        }
        if input.facing_alike || !input.target_in_combat_stance {
            let candidate_damage = queries.damage(index)?;
            if candidate_damage > damage
                && input
                    .pacing_sum
                    .checked_rem(decision.defence_pacing)
                    .context("paced defence: invalid defence pacing divisor")?
                    == 0
            {
                damage = candidate_damage;
                chosen = index as i32;
            }
        } else {
            decision.defence_counter = 129 - i32::from(input.aggression);
            let candidate_timing = queries.near_timing(index)?;
            if candidate_timing < near_timing
                && input
                    .pacing_sum
                    .checked_rem(decision.defence_pacing)
                    .context("paced defence: invalid defence pacing divisor")?
                    == 0
            {
                near_timing = candidate_timing;
            }
        }
    }
    Ok(chosen)
}

/// One coordinate of the combat bounds query, in signed fixed-point position units.
/// Extents are integer model units. Arithmetic wraps before division toward zero.
pub fn combat_bounds_coordinate(position: i32, negative_extent: i32, positive_extent: i32) -> i32 {
    position
        .wrapping_sub(negative_extent.wrapping_shl(8))
        .wrapping_add(positive_extent.wrapping_shl(8))
        / 2
}

/// Elevation admission from the first motion of a receiver-owned attack slot.
/// The y inputs are bounds-query coordinates, not actor origins. The x extents
/// are integer model units. Follows preservation's
/// [defence geometry rules](https://github.com/michidk/redguard-preservation/pull/112).
pub fn defence_elevation(
    elevation: i32,
    own_bounds_y: i32,
    target_bounds_y: i32,
    positive_x: i32,
    negative_x: i32,
) -> bool {
    let delta = target_bounds_y.wrapping_sub(own_bounds_y);
    let width = positive_x
        .wrapping_shl(8)
        .wrapping_add(negative_x.wrapping_shl(8));
    let half = width / 2;
    let outer = width.wrapping_add(half);
    let required = if half.wrapping_neg() > delta && outer.wrapping_neg() < delta {
        1
    } else if delta > half && outer > delta {
        2
    } else {
        0
    };
    elevation == required
}

/// Strict arc admission from a first motion. Headings use 2048 units per turn.
/// The host supplies the bearing of the wrapping target-minus-receiver position
/// vector after each coordinate is arithmetic-shifted right eight bits.
pub fn defence_arc(own_heading: i32, bearing: i32, arc: i32, arc_center: i32) -> bool {
    let angle = heading_difference(own_heading, bearing).abs();
    let center = arc_center.wrapping_add(512);
    center.wrapping_add(arc) > angle && center.wrapping_sub(arc) < angle
}

/// [`defence_arc`] with the half-width scaled by `scale`, evaluated in single precision as the
/// forward-move reach test does with its factor of six.
pub fn defence_arc_scaled(
    own_heading: i32,
    bearing: i32,
    arc: i32,
    arc_center: i32,
    scale: f32,
) -> bool {
    let angle = heading_difference(own_heading, bearing).abs() as f32;
    let center = arc_center.wrapping_add(512) as f32;
    let half = arc as f32 * scale;
    angle < center + half && center - half < angle
}

/// Arc admission from the actors' ordinary Q8 origins and receiver heading.
/// Follows preservation's [bearing inputs](https://github.com/michidk/redguard-preservation/pull/113):
/// wrapping differences shift eight bits, then Z/Y/X is normalized before polar conversion.
pub fn defence_arc_from_positions(
    own_position: [i32; 3],
    target_position: [i32; 3],
    own_heading: i32,
    arc: i32,
    arc_center: i32,
) -> bool {
    defence_arc_from_positions_scaled(
        own_position,
        target_position,
        own_heading,
        arc,
        arc_center,
        1.0,
    )
}

/// [`defence_arc_from_positions`] with the arc half-width scaled by `scale`.
pub fn defence_arc_from_positions_scaled(
    own_position: [i32; 3],
    target_position: [i32; 3],
    own_heading: i32,
    arc: i32,
    arc_center: i32,
    scale: f32,
) -> bool {
    let delta: [i32; 3] =
        std::array::from_fn(|axis| target_position[axis].wrapping_sub(own_position[axis]) >> 8);
    let [x, _, z] = super::spatial::normalized_direction([delta[2], delta[1], delta[0]]);
    let bearing = wrap(1024 - i32::from(super::spatial::query_bearing(x, z)));
    if scale == 1.0 {
        defence_arc(own_heading, bearing, arc, arc_center)
    } else {
        defence_arc_scaled(own_heading, bearing, arc, arc_center, scale)
    }
}

/// Ordinary defence forward-arc admission from local Q8 actor positions.
/// Wrapping differences shift right eight bits before full vector normalization.
/// The converted bearing and receiver yaw must differ by strictly less than
/// 256 heading units, following preservation's
/// [local arc inputs](https://github.com/michidk/redguard-preservation/commit/79b518b6e53acc58e02a315b47c7a0c994170ac5).
pub fn ordinary_defence_forward_arc(
    own_position: [i32; 3],
    target_position: [i32; 3],
    own_heading: i32,
) -> bool {
    let delta =
        std::array::from_fn(|axis| target_position[axis].wrapping_sub(own_position[axis]) >> 8);
    let [x, _, z] = super::spatial::normalized_direction(delta);
    heading_difference(own_heading, i32::from(super::spatial::query_bearing(x, z))).abs() < 256
}

/// Receiver facts consumed by one defence starter. Slot presence refers to the
/// requested kind's attack slot. Weapon queries are needed only for kinds four/eight.
#[derive(Clone, Copy, Debug)]
pub struct DefenceStartInput {
    pub slot_present: bool,
    pub selected_player: bool,
    pub cooldown: u32,
    pub drawing: bool,
    pub sheathing: bool,
    pub fight_lunge_speed: u8,
}

/// Start an admitted defence synchronously, following preservation's
/// [starter rules](https://github.com/michidk/redguard-preservation/pull/112).
/// Selected-player kind four calls movement with `attr_fight_lunge_speed` shifted eight bits
/// and mode one before either selector write. Movement failure is an unsupported
/// host error; a supported movement result never gates admission. The executor
/// receives request zero and may change both selectors before this call returns.
pub fn start_defence(
    kind: i32,
    input: DefenceStartInput,
    selected: &mut i32,
    defence_selector: &mut i32,
    movement: impl FnOnce(i32, i32) -> Result<()>,
    execute: impl FnOnce(&mut i32, &mut i32, i32) -> Result<()>,
) -> Result<bool> {
    use super::combat::CombatControlState as Slot;
    if !input.slot_present {
        return Ok(false);
    }
    let admitted = match kind {
        Slot::SINGLE_ACTION | Slot::THRUST_ACTION | Slot::LOW_ACTION | Slot::JUMP_UP_ACTION => {
            *selected == Slot::NO_ACTION
        }
        Slot::DOUBLE_ACTION | Slot::TRIPLE_ACTION => {
            !input.selected_player || *selected == kind - 1
        }
        Slot::LUNGE_ACTION | Slot::DISARM_ACTION => {
            *selected == Slot::NO_ACTION
                && input.cooldown == 0
                && !input.drawing
                && !input.sheathing
        }
        _ => false,
    };
    if !admitted {
        return Ok(false);
    }
    if kind == Slot::LUNGE_ACTION && input.selected_player {
        movement(i32::from(input.fight_lunge_speed) << 8, 1)?;
    }
    *defence_selector = kind;
    *selected = kind;
    execute(selected, defence_selector, 0)?;
    Ok(true)
}

/// What the attack executor asks its caller to do besides updating the record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackEffect {
    /// Nothing beyond the record changes.
    None,
    /// Force `group` with modifier zero, set its finite loop count to one, then clear
    /// the animation's pending request.
    Start { group: i32 },
}

/// Result of one attack executor invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttackStep {
    /// True while an attack is in progress: the state is nonzero and a move is pending.
    pub active: bool,
    pub effect: AttackEffect,
}

/// The attack executor (`move` is the requested move, -1 for cleanup).
///
/// `selected` is the selected move index (the action selector), `pending` the pending move
/// index, `current_group` the actor's current animation group and `pending_group` the animation
/// group of the pending move's four-slot defense record. Idle with a move requested and the actor not in the
/// pending move's group, it starts the attack: state 2 and the aggression budget drops by 10.
/// While attacking, once the actor leaves the pending move's group the attack ends: state 0, a
/// selected index of 9 resets to -1 and the pending move clears.
pub fn attack_step(
    decision: &mut CombatDecision,
    selected: &mut i32,
    pending: &mut i32,
    requested: i32,
    current_group: Option<i32>,
    pending_group: impl FnOnce() -> Option<i32>,
) -> Result<AttackStep> {
    attack_step_with_animation(
        decision,
        selected,
        pending,
        requested,
        current_group,
        pending_group,
        &mut |_| Ok(()),
    )
}

/// Run animation services before committing combat start state and aggression.
/// A service failure retains its earlier animation writes and leaves combat unchanged.
pub(crate) fn attack_step_with_animation(
    decision: &mut CombatDecision,
    selected: &mut i32,
    pending: &mut i32,
    requested: i32,
    current_group: Option<i32>,
    pending_group: impl FnOnce() -> Option<i32>,
    request_animation: &mut dyn FnMut(i32) -> Result<()>,
) -> Result<AttackStep> {
    let mut effect = AttackEffect::None;
    if decision.attack_state.is_idle() {
        if requested != -1 {
            let group = pending_group();
            ensure!(
                group.is_some(),
                "attack executor: pending move {pending} has no attack record"
            );
            if current_group != group {
                effect = AttackEffect::Start {
                    group: group.expect("checked"),
                };
                request_animation(group.expect("checked"))?;
                decision.attack_state = ExecutorState::ATTACKING;
                decision.aggression = decision.aggression.wrapping_sub(10);
            }
        }
    } else if *pending != -1 {
        let group = pending_group();
        ensure!(
            group.is_some(),
            "attack executor: pending move {pending} has no attack record"
        );
        if current_group != group {
            decision.attack_state = ExecutorState::IDLE;
            if *selected == 9 {
                *selected = -1;
            }
            *pending = -1;
        }
    }
    Ok(AttackStep {
        active: !decision.attack_state.is_idle() && *pending != -1,
        effect,
    })
}

/// What the defence executor asks its caller to do besides updating the record and flag byte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DefenceEffect {
    /// Request this animation group with flag zero.
    pub request_group: Option<i32>,
    /// Set the animation interpreter's finite loop countdown to one.
    pub mark_animation: bool,
    /// An attack taunt request follows a defence start.
    pub attack_taunt: bool,
}

/// Receiver and move-table facts the defence executor reads. The closures answer for a move
/// selector value because the executor advances the selector between reads.
pub struct DefenceView<'a> {
    pub current_group: Option<i32>,
    /// The animation record's pending group.
    pub pending_group: Option<i32>,
    /// Animation group of the selected defence for a move selector.
    pub defence_group: &'a dyn Fn(i32) -> Option<i32>,
    /// Whether the motion slot following this selector is populated: the loader marks every
    /// motion it fills with one, and unfilled slots stay zero.
    pub next_motion_populated: &'a dyn Fn(i32) -> bool,
}

/// Result of one defence executor invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefenceStep {
    /// True while a defence is in progress: the state is nonzero, a defence selector is set and
    /// the selected index is not 9.
    pub active: bool,
    pub effect: DefenceEffect,
}

/// Ends a defence: state 0, the defence selector -1 and a selected index other than 9 reset.
fn end_defence(decision: &mut CombatDecision, selected: &mut i32, defence_selector: &mut i32) {
    decision.attack_state = ExecutorState::IDLE;
    *defence_selector = -1;
    if *selected != 9 {
        *selected = -1;
    }
}

/// The defence executor (`requested` is the requested defence, -1 for cleanup). `flags` is the
/// combat flag byte, `defence_selector` the second selector and `selected` the selected index.
///
/// Idle with a request, it resets the move selector and, when the actor is not in the defence's
/// group, starts it: state 1, the aggression budget drops by 10, the intent field gains bit one
/// and the target mark (bit `0x10`) and mask `0x20` clear. While defending it follows the chain of up to three
/// moves, ending the defence when the actor leaves the expected group.
pub fn defence_step(
    decision: &mut CombatDecision,
    flags: &mut CombatFlags,
    selected: &mut i32,
    defence_selector: &mut i32,
    requested: i32,
    view: &DefenceView<'_>,
) -> Result<DefenceStep> {
    defence_step_with_animation(
        decision,
        flags,
        selected,
        defence_selector,
        requested,
        view,
        &mut |_| Ok(()),
    )
}

/// Execute animation services before committing start flags/state, preserving partial state
/// on failure. The caller dispatches the returned taunt after these writes are visible.
pub(crate) fn defence_step_with_animation(
    decision: &mut CombatDecision,
    flags: &mut CombatFlags,
    selected: &mut i32,
    defence_selector: &mut i32,
    requested: i32,
    view: &DefenceView<'_>,
    request_animation: &mut dyn FnMut(i32) -> Result<()>,
) -> Result<DefenceStep> {
    let mut effect = DefenceEffect::default();
    let group_for = |selector: i32| -> Result<i32> {
        (view.defence_group)(selector)
            .ok_or_else(|| anyhow::anyhow!("defence executor: no group for move {selector}"))
    };
    let mut start = |decision: &mut CombatDecision, flags: &mut CombatFlags, group: i32| {
        effect = DefenceEffect {
            request_group: Some(group),
            mark_animation: true,
            attack_taunt: false,
        };
        flags.remove(CombatFlags::ATTACKED | CombatFlags::CONTACT_TESTED);
        flags.insert(CombatFlags::MOVE_INTENT);
        decision.aggression = decision.aggression.wrapping_sub(10);
    };
    if decision.attack_state.is_idle() {
        if requested != -1 {
            decision.move_selector = 0;
            let group = group_for(0)?;
            if view.current_group != Some(group) {
                request_animation(group)?;
                start(decision, flags, group);
                decision.attack_state = ExecutorState::DEFENDING;
                effect.attack_taunt = true;
            }
        }
    } else if *defence_selector != -1 {
        let expected = group_for(decision.move_selector)?;
        if view.current_group != Some(expected) {
            if decision.move_selector + 1 < 3
                && (view.next_motion_populated)(decision.move_selector)
            {
                decision.move_selector += 1;
                let next = group_for(decision.move_selector)?;
                let attack_end = [AnimationGroup::ATTACK_1_END, AnimationGroup::ATTACK_2_END]
                    .iter()
                    .any(|group| i32::from(group.index()) == next);
                if flags.contains(CombatFlags::ATTACKED) && attack_end {
                    end_defence(decision, selected, defence_selector);
                } else {
                    request_animation(next)?;
                    start(decision, flags, next);
                }
            } else if view.pending_group != Some(expected) {
                end_defence(decision, selected, defence_selector);
            }
        }
    }
    Ok(DefenceStep {
        active: !decision.attack_state.is_idle() && *defence_selector != -1 && *selected != 9,
        effect,
    })
}

/// Facts the counter-attack selection reads, sampled by the caller from the combat records.
#[derive(Clone, Copy, Debug)]
pub struct CounterAttackInput {
    /// The actor is armed (weapon drawn, not sheathing).
    pub armed: bool,
    /// The distance to the combat target and the target's two window bounds.
    pub distance: i32,
    pub target_window: (i32, i32),
    /// The facing and range test of the actor against its target passed.
    pub facing_ok: bool,
    /// The target's and the actor's selected move indices.
    pub target_selected: i32,
    pub own_selected: i32,
    /// At least one constructor-bound defense slot is available.
    pub has_defense: bool,
    /// The target already carries the attacked mark (flag `0x10`).
    pub target_marked: bool,
    /// Target first-collision and first-defend command indices minus its signed cursor.
    pub gap_near: i32,
    pub gap_far: i32,
    /// Zero-based counter reference and receiver defense timing start/duration.
    pub counter_index: i32,
    pub counter_start: i32,
    pub counter_duration: i32,
    /// The actor's per-actor value plus the shared tick counter, and the attack pacing divisor.
    pub pacing_sum: i32,
    pub attack_pacing: i32,
    /// The target's second selector.
    pub target_selector: i32,
}

/// A sideways or backward step the selection falls back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sidestep {
    Right,
    Left,
    Back,
}

/// Outcome of the counter-attack selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CounterAttack {
    /// Nothing is chosen and nothing moves.
    Idle,
    /// Attack with the move `index`: intent bit two is added, the pending move is set,
    /// the attack starts and the target gains the attacked mark.
    Attack { index: i32 },
    /// The window did not fit: step as given (move one, with argument one).
    Sidestep(Sidestep),
}

/// The counter-attack selection. `draw` yields the original's random values (zero through 0x7fff).
///
/// With the pacing remainder at most one, the counter must fit both gaps: its timing start
/// below the far gap (or the far gap not positive), its end (start plus duration) beyond both
/// gaps and its start below the near gap. A miss steps sideways when the target's second
/// selector is 3 or 4 (right on an even pacing sum, left on an odd one) and backward otherwise.
/// With a larger remainder two random extensions of zero through four must keep the start plus
/// the first extension below the near gap and the near gap plus the second below the end,
/// compared unsigned; a miss does nothing.
pub fn counter_attack(
    input: &CounterAttackInput,
    mut draw: impl FnMut() -> i32,
) -> Result<CounterAttack> {
    let i = input;
    if !i.armed
        || i.distance <= i.target_window.0
        || i.distance >= i.target_window.1
        || !i.facing_ok
        || matches!(i.target_selected, -1 | 9)
        || i.own_selected != -1
        || !i.has_defense
        || i.target_marked
    {
        return Ok(CounterAttack::Idle);
    }
    ensure!(
        i.attack_pacing != 0,
        "counter attack: pacing divisor is zero"
    );
    let reach = i.counter_start.wrapping_add(i.counter_duration);
    let attack = CounterAttack::Attack {
        index: i.counter_index,
    };
    let remainder = i
        .pacing_sum
        .checked_rem(i.attack_pacing)
        .context("counter attack: pacing remainder overflows")?;
    if remainder <= 1 {
        let fits = (i.counter_start < i.gap_far || i.gap_far <= 0)
            && reach > i.gap_far
            && i.counter_start < i.gap_near
            && reach > i.gap_near;
        if fits {
            return Ok(attack);
        }
        return Ok(CounterAttack::Sidestep(
            if matches!(i.target_selector, 3 | 4) {
                if i.pacing_sum % 2 == 0 {
                    Sidestep::Right
                } else {
                    Sidestep::Left
                }
            } else {
                Sidestep::Back
            },
        ));
    }
    let mut extension = || -> u32 {
        let scaled = (draw() as u32).wrapping_mul(i.attack_pacing as u32) / 0x7fff;
        scaled.wrapping_mul(5) / (i.attack_pacing as u32)
    };
    let first = extension();
    if (i.counter_start as u32).wrapping_add(first) >= i.gap_near as u32 {
        return Ok(CounterAttack::Idle);
    }
    let second = extension();
    if (i.gap_near as u32).wrapping_add(second) >= reach as u32 {
        return Ok(CounterAttack::Idle);
    }
    Ok(attack)
}

/// Facts the defence selection reads, sampled by the caller from the combat records.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct DefenceSelectionInput {
    /// The actor is armed.
    pub armed: bool,
    /// The shared selected-player health-death/controller override is clear.
    pub lockout_clear: bool,
    pub own_selected: i32,
    /// The target is inside the actor's forward arc, and the distance is below the actor's own
    /// window bound.
    pub target_in_arc: bool,
    pub distance: i32,
    pub own_window_far: i32,
    /// The headings differ by less than 256 heading units.
    pub facing_alike: bool,
    /// Combat stance is the armed predicate or combat flag mask 0x04.
    pub target_in_combat_stance: bool,
    /// Actor `attr_aggression`, used when facing differs and the target is in combat stance.
    pub aggression: u8,
    /// Per-actor value plus shared tick counter, with signed 32-bit wrapping addition.
    pub pacing_sum: i32,
    /// The defence pacing divisor, required only on the admitted no-move branch.
    pub defence_pacing: i32,
    pub target_selected: i32,
    /// The target's signed animation command cursor, not its displayed frame.
    pub target_frame: i32,
    /// Current target motion's first collision frame, from its retained attack slot.
    pub target_near: i32,
    /// Current target motion's collision duration; addition to the start wraps.
    pub target_third: i32,
    /// The actor's current motion selector.
    pub own_selector: i32,
}

/// One mutable owner for defence queries and synchronous starts.
/// Calls observe earlier decision/flag writes. Errors stop selection immediately
/// while retaining those writes and any changes made by the failing service.
pub trait DefenceSelectionServices {
    /// Best usable defence from the receiver's nine attack slots.
    fn best(&mut self, decision: &mut CombatDecision, flags: CombatFlags) -> Result<Option<i32>>;
    /// Best usable defence excluding the current counter-attack index.
    fn open(&mut self, decision: &mut CombatDecision, flags: CombatFlags) -> Result<Option<i32>>;
    /// Paced selection may update the receiver's defence counter.
    fn paced(&mut self, decision: &mut CombatDecision, flags: CombatFlags) -> Result<Option<i32>>;
    /// Elevation admission for the selected kind.
    fn in_reach(&mut self, kind: i32) -> Result<bool>;
    /// Complete the starter and executor before another service runs.
    fn start(
        &mut self,
        decision: &mut CombatDecision,
        flags: &mut CombatFlags,
        kind: i32,
    ) -> Result<()>;
}

/// Select and synchronously start defences using preservation's
/// [defence-selection rules](https://github.com/michidk/redguard-preservation/pull/112)
/// and [collision timing](https://github.com/michidk/redguard-preservation/commit/79a4f36388dc9e8563af7ed2da2e6d1bb6dc5f7b).
///
/// Armed, with the shared health-death/controller override clear and no move selected, it sets the defence counter to one when
/// the two face alike or the target is outside combat stance, and to `129 - attr_aggression`
/// otherwise. On a zero pacing remainder it picks the best usable defence when the target is
/// mid-move and its signed command cursor exceeds the wrapping sum of its motion's first
/// collision frame and collision duration, or an open defence when the target's selected move is
/// exactly 9, starting it when it is in reach; the intent field gains bit one in
/// the first case. Independently, on a zero remainder of the defence counter it raises the
/// intent field and starts the paced pick when in reach. With a move already selected, a zero
/// counter remainder starts kind one while the current motion selector is zero and kind two while it is one.
pub fn defence_selection(
    decision: &mut CombatDecision,
    flags: &mut CombatFlags,
    input: &DefenceSelectionInput,
    services: &mut impl DefenceSelectionServices,
) -> Result<()> {
    let i = input;
    if !i.armed || !i.lockout_clear {
        return Ok(());
    }
    if i.own_selected == -1 {
        if !i.target_in_arc || i.distance >= i.own_window_far {
            return Ok(());
        }
        decision.defence_counter = if i.facing_alike || !i.target_in_combat_stance {
            1
        } else {
            129 - i32::from(i.aggression)
        };
        if i.pacing_sum
            .checked_rem(i.defence_pacing)
            .context("defence selection: invalid pacing divisor")?
            == 0
        {
            if !matches!(i.target_selected, -1 | 9) {
                if i.target_frame > i.target_near.wrapping_add(i.target_third) {
                    flags.insert(CombatFlags::MOVE_INTENT);
                    if let Some(kind) = services.best(decision, *flags)?
                        && services.in_reach(kind)?
                    {
                        services.start(decision, flags, kind)?;
                    }
                }
            } else if i.target_selected == 9
                && let Some(kind) = services.open(decision, *flags)?
                && services.in_reach(kind)?
            {
                services.start(decision, flags, kind)?;
            }
        }
        if i.pacing_sum
            .checked_rem(decision.defence_counter)
            .context("defence selection: invalid defence counter")?
            == 0
        {
            flags.insert(CombatFlags::MOVE_INTENT);
            if let Some(kind) = services.paced(decision, *flags)?
                && services.in_reach(kind)?
            {
                services.start(decision, flags, kind)?;
            }
        }
    } else {
        if i.pacing_sum
            .checked_rem(decision.defence_counter)
            .context("defence selection: invalid defence counter")?
            == 0
        {
            match i.own_selector {
                0 => {
                    flags.insert(CombatFlags::MOVE_INTENT);
                    services.start(decision, flags, 1)?;
                }
                1 => {
                    flags.insert(CombatFlags::MOVE_INTENT);
                    services.start(decision, flags, 2)?;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
