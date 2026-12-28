//! The pickup and plain player-alignment movers, as decision logic over a port.
//!
//! The decision structure follows the original movers (`PlayerPickupLineUp`'s mover and the
//! plain lineup mover it falls back to) and is checked against them in an emulator with their
//! leaf helpers logged. The port supplies the helpers: facing, arrival, movement permission, the
//! four directional steps, turning, roll leveling, the default-animation request and the
//! collision-response state.

use super::alignment::{CloseStep, close_step, keeps_step, relative_bearing};
use super::decision::heading_difference;
use cyrus_world::heading::{opposite, wrap};

/// The leaf helpers the movers call, each answering as the original helper does.
pub trait LineupPort {
    /// A collision response left unresolved for over eight updates.
    fn stale_response(&self) -> bool;
    /// Level the player's roll.
    fn level_roll(&mut self);
    /// Whether the straight path from the player to `target` is free.
    fn path_clear(&mut self, target: [i32; 3]) -> bool;
    /// Face the point; true while still turning.
    fn face_point(&mut self, x: i32, z: i32) -> bool;
    /// The facing arrival test: true after snapping onto the point.
    fn arrival(&mut self, x: i32, z: i32) -> bool;
    /// The movement-distance check.
    fn permitted(&mut self, x: i32, z: i32) -> bool;
    /// One directional step toward the point; true when it was kept.
    fn step(&mut self, step: CloseStep, x: i32, z: i32) -> bool;
    /// Turn toward a heading; true while still turning.
    fn turn_to(&mut self, heading: u16) -> bool;
    /// The player's heading.
    fn heading(&self) -> u16;
    /// The player's heading minus the heading of the displacement to the point, wrapped.
    fn relative_bearing(&self, x: i32, z: i32) -> u16;
    /// Request the default animation; the helper reports completion (always true in the original).
    fn default_animation(&mut self) -> bool;
    /// Set or clear the four directions' shared called flags.
    fn set_called_flags(&mut self, value: bool);
    /// The selected player's attribute 26 is nonzero, which starts the actor diagnostic.
    fn slave_player(&self) -> bool;
    /// Report a stale collision response: return state 6.
    fn abandon(&mut self, clear_hook_flag: bool);
    /// The packed collision-response word carries a mark that makes alignment fall back.
    fn response_masked(&self) -> bool;
    /// The collision-response age is above eight updates.
    fn response_age_over(&self) -> bool;
    /// Set the player's alignment flag (script-control bit 2).
    fn set_hook_flag(&mut self);
    /// Clear the player's alignment flag.
    fn clear_hook_flag(&mut self);
}

/// The player state a directional step helper moves and, when it rejects the step, restores.
pub trait StepPort {
    /// Position, step counter and animation state captured before the step.
    type Saved;
    fn position(&self) -> [i32; 3];
    fn heading(&self) -> u16;
    fn save(&mut self) -> Self::Saved;
    fn restore(&mut self, saved: Self::Saved);
    /// One step of the matching one-unit movement task.
    fn walk(&mut self, step: CloseStep);
    /// Clear the step's called flag.
    fn clear_called(&mut self, step: CloseStep);
    fn set_horizontal(&mut self, x: i32, z: i32);
}

/// A directional close step: walk once, test the result against the target and, when the test
/// fails, restore the saved state and snap onto the target. True when the step was kept.
pub fn close_step_run<P: StepPort>(port: &mut P, step: CloseStep, x: i32, z: i32) -> bool {
    let distance = |port: &P| {
        let [px, _, pz] = port.position();
        // The sum of squares is the original's single-precision length; coordinates fit i32.
        cyrus_collision::distance::rounded_distance([px - x, 0, pz - z]).unwrap_or(i32::MAX)
    };
    let before = distance(port);
    let saved = port.save();
    port.walk(step);
    let [px, _, pz] = port.position();
    let after = relative_bearing([x - px, z - pz], port.heading());
    if keeps_step(step, after, (before, distance(port))) {
        return true;
    }
    port.clear_called(step);
    port.restore(saved);
    port.set_horizontal(x, z);
    false
}

/// The owner of the selected player's alignment: the helpers plus the reference actor and any
/// failure a helper met (the helpers answer conservatively and the call then fails).
pub trait LineupHost: LineupPort {
    /// The reference actor and its pose: the retained actor index when one is given, otherwise the
    /// receiving actor.
    fn reference(&mut self, retained: Option<u32>) -> anyhow::Result<(u32, Reference)>;
    /// The rounded three-axis distance between the player and the receiving actor.
    fn receiver_distance(&mut self) -> anyhow::Result<i32>;
    /// The installed lineup distance in Q8 units.
    fn lineup_distance(&mut self) -> anyhow::Result<i32>;
    /// `ObjectLineUp`'s and `ObjectPickupLineUp`'s reference: the shared native-command source
    /// actor's local position and heading.
    fn source_reference(&mut self, native: &str) -> anyhow::Result<Reference>;
    /// The index of the shared native-command source actor, which `LineUp` retains as its
    /// reference on the first invocation.
    fn source_index(&mut self, native: &str) -> anyhow::Result<u32>;
    /// `PlayerFaceTalk`'s target: the receiver's local X/Z plus the X/Z of `(0, 0, distance)`
    /// through its orientation matrix (wrapping), and the receiver's heading.
    fn talk_target(&mut self, distance: i32) -> anyhow::Result<([i32; 2], u16)>;
    /// Store `PlayerLineUp`'s return value as the shared player-lineup result.
    fn set_lineup_result(&mut self, result: i32);
    /// The first failure a helper met, if any.
    fn failure(&mut self) -> Option<anyhow::Error>;
}

/// The reference actor `PlayerLineUp` aligns to: its position and heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reference {
    pub position: [i32; 3],
    pub heading: u16,
}

/// The target and final heading of an alignment: the reference heading plus `angle`, the offsets
/// rotated by it and added to the reference's X/Z.
fn rotated_target(
    angle: i32,
    offsets: [i32; 2],
    reference: Reference,
) -> anyhow::Result<(u16, [i32; 2])> {
    let heading = wrap(i32::from(reference.heading) + angle) as u16;
    let [x, z] = cyrus_world::transform::rotate_offset(offsets, heading)?;
    Ok((
        heading,
        [
            x.wrapping_add(reference.position[0]),
            z.wrapping_add(reference.position[2]),
        ],
    ))
}

/// Complete the turn to the final heading: still turning keeps the alignment going; finished, the
/// default animation request ends it, clearing the alignment flag.
fn finish_turn<P: LineupPort + ?Sized>(port: &mut P, heading: u16) -> i32 {
    if port.turn_to(opposite(heading)) {
        return 1;
    }
    if port.default_animation() {
        port.clear_hook_flag();
        0
    } else {
        1
    }
}

/// The retained fallback flag of `PlayerLineUp`'s movers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlignState {
    pub fallback: bool,
}

/// One directional step toward the point when movement is permitted; a failed step sets the
/// fallback.
fn align_step<P: LineupPort + ?Sized>(
    port: &mut P,
    state: &mut AlignState,
    step: CloseStep,
    x: i32,
    z: i32,
) {
    if port.permitted(x, z) && !port.step(step, x, z) {
        state.fallback = true;
    }
}

/// `PlayerLineUp`'s approach mover (the player is far from the receiver): face the destination
/// and walk forward, snapping and turning to the final heading on arrival. The fallback faces the
/// reference's own position instead. Zero when done, one while continuing.
pub fn approach_mover<P: LineupPort + ?Sized>(
    port: &mut P,
    state: &mut AlignState,
    angle: i32,
    offsets: [i32; 2],
    reference: Reference,
) -> anyhow::Result<i32> {
    if state.fallback || port.response_masked() {
        if port.face_point(reference.position[0], reference.position[2]) {
            return Ok(1);
        }
        port.abandon(true);
        return Ok(0);
    }
    port.level_roll();
    port.set_hook_flag();
    let (heading, [x, z]) = rotated_target(angle, offsets, reference)?;
    if port.arrival(x, z) {
        return Ok(finish_turn(port, heading));
    }
    if !port.face_point(x, z) {
        align_step(port, state, CloseStep::Forward, x, z);
        if port.response_masked() && port.response_age_over() {
            state.fallback = true;
        }
    }
    Ok(1)
}

/// `PlayerLineUp`'s close mover: turn to the final heading, then step in the direction the
/// bearing to the destination selects. The fallback only turns to the final heading.
pub fn close_mover<P: LineupPort + ?Sized>(
    port: &mut P,
    state: &mut AlignState,
    angle: i32,
    offsets: [i32; 2],
    reference: Reference,
) -> anyhow::Result<i32> {
    let final_heading = wrap(i32::from(reference.heading) + angle) as u16;
    if state.fallback {
        if port.turn_to(opposite(final_heading)) {
            return Ok(1);
        }
        if !port.default_animation() {
            return Ok(1);
        }
        port.abandon(true);
        return Ok(0);
    }
    port.level_roll();
    port.set_hook_flag();
    let (heading, [x, z]) = rotated_target(angle, offsets, reference)?;
    if port.arrival(x, z) {
        return Ok(finish_turn(port, heading));
    }
    if port.turn_to(opposite(heading)) {
        return Ok(1);
    }
    let bearing = port.relative_bearing(x, z);
    align_step(port, state, close_step(bearing), x, z);
    if port.response_masked() {
        state.fallback = true;
    }
    Ok(1)
}

/// `PlayerFaceTalk`'s mover: bring the player to the point at `target` and turn it to face the
/// receiver (`heading` is the receiver's, so the player ends facing the opposite way). Zero when
/// done, one while continuing. The diagnostic for a nonzero player attribute 26 comes after the
/// roll leveling; a stale collision response abandons before any step; a rejected step has
/// snapped the player onto the point, which finishes like an arrival without the called flags.
pub fn face_talk<P: LineupPort + ?Sized>(
    port: &mut P,
    target: [i32; 2],
    heading: u16,
) -> anyhow::Result<i32> {
    let [x, z] = target;
    port.level_roll();
    anyhow::ensure!(
        !port.slave_player(),
        "PlayerFaceTalk: original diagnostic 137: slave selected player"
    );
    if port.arrival(x, z) {
        if port.turn_to(opposite(heading)) {
            return Ok(1);
        }
        port.set_called_flags(true);
        return Ok(finish_default(port));
    }
    if port.turn_to(opposite(heading)) {
        return Ok(1);
    }
    if port.response_masked() && port.response_age_over() {
        port.abandon(true);
        return Ok(0);
    }
    let step = close_step(port.relative_bearing(x, z));
    if !port.permitted(x, z) || port.step(step, x, z) {
        return Ok(1);
    }
    if port.turn_to(opposite(heading)) {
        return Ok(1);
    }
    Ok(finish_default(port))
}

/// `ObjectLineUp`'s mover (the receiver walks to the source actor's frame): a stale collision
/// response abandons first (return state six, flag cleared); otherwise roll levelling and the
/// alignment flag, then arrival turns to the final heading and the default animation ends it,
/// else the facing step, then the movement admission and forward step, whose rejected step
/// finishes like an arrival; any other outcome repeats the stale test and continues. Zero when
/// done, one while continuing.
pub fn object_mover<P: LineupPort + ?Sized>(
    port: &mut P,
    angle: i32,
    offsets: [i32; 2],
    reference: Reference,
) -> anyhow::Result<i32> {
    if port.stale_response() {
        port.abandon(true);
        return Ok(0);
    }
    port.level_roll();
    port.set_hook_flag();
    let (heading, [x, z]) = rotated_target(angle, offsets, reference)?;
    if port.arrival(x, z) {
        return Ok(finish_turn(port, heading));
    }
    if port.face_point(x, z) {
        return Ok(1);
    }
    if port.permitted(x, z) && !port.step(CloseStep::Forward, x, z) {
        return Ok(finish_turn(port, heading));
    }
    if port.stale_response() {
        port.abandon(true);
        return Ok(0);
    }
    Ok(1)
}

/// The default animation request that ends an alignment: complete, it clears the alignment flag.
fn finish_default<P: LineupPort + ?Sized>(port: &mut P) -> i32 {
    if port.default_animation() {
        port.clear_hook_flag();
        0
    } else {
        1
    }
}

/// The pickup mover's retained state: the fallback flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PickupState {
    pub fallback: bool,
}

/// Completion: the default animation request, which reports completion.
fn finished<P: LineupPort + ?Sized>(port: &mut P) -> i32 {
    i32::from(!port.default_animation())
}

fn stale_exit<P: LineupPort + ?Sized>(port: &mut P) -> i32 {
    if port.stale_response() {
        port.abandon(true);
        0
    } else {
        1
    }
}

/// `PlayerPickupLineUp`'s mover: zero when done, one while continuing. On the first invocation
/// (elapsed zero) a blocked straight path selects the fallback, the plain mover, for good.
pub fn pickup_mover<P: LineupPort + ?Sized>(
    port: &mut P,
    state: &mut PickupState,
    elapsed: i32,
    angle: i32,
    target: [i32; 3],
) -> i32 {
    if elapsed == 0 && !state.fallback && !port.path_clear(target) {
        state.fallback = true;
    }
    if state.fallback {
        return plain_mover(port, angle, target);
    }
    let [x, _, z] = target;
    if port.stale_response() {
        port.abandon(false);
        return 0;
    }
    port.level_roll();
    if port.face_point(x, z) {
        return 1;
    }
    if port.arrival(x, z) {
        port.set_called_flags(false);
        return finished(port);
    }
    if port.permitted(x, z) && !port.step(CloseStep::Forward, x, z) {
        port.set_called_flags(false);
        return finished(port);
    }
    stale_exit(port)
}

/// The plain mover: far from the final heading it backs toward the target while turning to face
/// it, otherwise it turns to the final heading and steps in the direction the bearing selects.
pub fn plain_mover<P: LineupPort + ?Sized>(port: &mut P, angle: i32, target: [i32; 3]) -> i32 {
    let [x, _, z] = target;
    if port.stale_response() {
        port.abandon(false);
        return 0;
    }
    port.level_roll();
    let heading = wrap(angle) as u16;
    let final_heading = opposite(heading);
    let difference = heading_difference(i32::from(port.heading()), i32::from(final_heading)).abs();
    if difference > 0x300 {
        port.turn_to(opposite(final_heading));
        if port.permitted(x, z) && !port.step(CloseStep::Backward, x, z) {
            if !port.turn_to(final_heading) {
                port.set_called_flags(true);
                return finished(port);
            }
            return 1;
        }
        return stale_exit(port);
    }
    if port.turn_to(final_heading) {
        return 1;
    }
    if port.arrival(x, z) {
        port.set_called_flags(true);
        return finished(port);
    }
    let bearing = port.relative_bearing(x, z);
    if port.permitted(x, z) {
        port.step(close_step(bearing), x, z);
    }
    stale_exit(port)
}

#[cfg(test)]
mod tests;
