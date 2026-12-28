//! Player alignment arithmetic from preservation's engine/SOUP.md "Player alignment ownership and
//! targets", "Alignment distance thresholds" and "PlayerFaceObj". The functions are pure.
//! `PlayerFaceObj` runs on them as a native task; the `PlayerLineUp` native that owns the mode,
//! fallback flag and reference, and the player's movement, is not implemented.
use cyrus_soup::{AnimationGroup, Attribute, Attributes};
use cyrus_world::heading::wrap;

/// Attribute holding the speed byte for the player's current animation group, or `None` when
/// the group selects no speed (the speed is then zero).
pub fn speed_attribute(group: AnimationGroup) -> Option<Attribute> {
    match group {
        AnimationGroup::RUN | AnimationGroup::RUN_TORCH | AnimationGroup::SWIM_FORWARD => {
            Some(Attribute::ForwardSpeed)
        }
        AnimationGroup::RUN_BACKWARD | AnimationGroup::SWIM_BACKWARD => {
            Some(Attribute::BackwardSpeed)
        }
        AnimationGroup::WALK | AnimationGroup::WALK_FORWARD_TORCH => Some(Attribute::ForwardWalk),
        AnimationGroup::WALK_BACKWARD | AnimationGroup::WALK_BACKWARD_TORCH => {
            Some(Attribute::BackwardWalk)
        }
        AnimationGroup::STEP_LEFT
        | AnimationGroup::STEP_LEFT_TORCH
        | AnimationGroup::STEP_RIGHT
        | AnimationGroup::STEP_RIGHT_TORCH => Some(Attribute::SideSpeed),
        AnimationGroup::FIGHT_RUN => Some(Attribute::FightForwardWalk),
        AnimationGroup::FIGHT_FORW | AnimationGroup::FIGHT_BACK => {
            Some(Attribute::FightForwardSpeed)
        }
        _ => None,
    }
}

/// Speed byte for `group`: zero without a current group or attribute table, and for groups that
/// select no attribute.
pub fn speed(group: Option<AnimationGroup>, attributes: Option<&Attributes>) -> u8 {
    group
        .and_then(speed_attribute)
        .zip(attributes)
        .map_or(0, |(attribute, attributes)| attributes[attribute])
}

fn scaled(value: i32, scale: i32) -> i32 {
    value.wrapping_mul(scale) >> 8
}

/// Arrival test: a horizontal distance at or below this snaps the player to the target.
pub fn arrival_threshold(speed: u8, scale: i32) -> i32 {
    scaled((2 * i32::from(speed) - 1).wrapping_shl(8), scale)
}

/// The facing helper's arrival threshold.
pub fn facing_threshold(speed: u8, scale: i32) -> i32 {
    scaled((i32::from(speed) + 1).wrapping_shl(8), scale)
}

/// The movement-distance threshold, a third test that never snaps.
pub fn movement_threshold(speed: u8, scale: i32) -> i32 {
    (i32::from(speed) * 512 - 1).wrapping_mul(scale) >> 8
}

/// Whether a movement attempt is permitted: point navigation, speed zero, a nonpositive
/// threshold, or a distance strictly greater than the threshold.
pub fn movement_permitted(ai_type: super::AiType, speed: u8, scale: i32, distance: i32) -> bool {
    let threshold = movement_threshold(speed, scale);
    ai_type == super::AiType::POINT_NAVIGATION
        || speed == 0
        || threshold <= 0
        || distance > threshold
}

/// Bearing from the player to the target relative to the player's heading, wrapped to 2048: `b` of
/// the movement-step selection. It is the player's heading minus the target's heading (the query
/// bearing of the displacement, as the facing step turns to). `displacement` is the target minus
/// the player, X then Z.
pub fn relative_bearing(displacement: [i32; 2], heading: u16) -> u16 {
    let target = i32::from(super::spatial::query_bearing(
        displacement[0],
        displacement[1],
    ));
    wrap(i32::from(heading) - target) as u16
}

/// Close alignment's directional movement helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseStep {
    Right,
    Backward,
    Left,
    Forward,
}

impl From<CloseStep> for super::locomotion::StepDirection {
    fn from(step: CloseStep) -> Self {
        match step {
            CloseStep::Right => Self::Right,
            CloseStep::Backward => Self::Backward,
            CloseStep::Left => Self::Left,
            CloseStep::Forward => Self::Forward,
        }
    }
}

/// Helper chosen by the pre-step relative bearing: right for 257 through 768, backward for 769
/// through 1280, left for 1281 through 1792, forward otherwise.
pub fn close_step(bearing: u16) -> CloseStep {
    match bearing {
        257..=768 => CloseStep::Right,
        769..=1280 => CloseStep::Backward,
        1281..=1792 => CloseStep::Left,
        _ => CloseStep::Forward,
    }
}

/// Whether a directional helper keeps its step, given the bearing measured again after it
/// (`after`) and, for backward, the distances before and after. Forward is also approach mode's
/// test.
pub fn keeps_step(step: CloseStep, after: u16, distance: (i32, i32)) -> bool {
    match step {
        CloseStep::Right => (257..=767).contains(&after),
        CloseStep::Left => (1281..=1791).contains(&after),
        CloseStep::Forward => !(256..=1792).contains(&after),
        CloseStep::Backward => distance.1 <= distance.0,
    }
}

/// Roll after the alignment's roll leveling by `ticks`: upper-half rolls advance toward the wrap and
/// lower-half rolls fall toward zero by the tick count, reaching zero when within one step. The
/// helper's return is ignored by alignment.
pub fn level_roll(roll: u16, ticks: u32) -> u16 {
    let roll = u32::from(roll);
    if roll > 0x400 {
        if roll + 0x800 < ticks {
            0
        } else {
            wrap(roll + ticks) as u16
        }
    } else if roll > 0 {
        if roll < ticks {
            0
        } else {
            wrap(roll - ticks) as u16
        }
    } else {
        0
    }
}

/// Whether the player's collision-response word carries a mark that makes alignment fall back:
/// the `0x01e2` mask, a wall hit or any directional step refusal.
pub fn fallback_response(flags: super::CollisionFlags) -> bool {
    use super::CollisionFlags as F;
    flags.intersects(
        F::HIT_WALL
            | F::CHECK_LEFT_FAIL
            | F::CHECK_RIGHT_FAIL
            | F::CHECK_FORWARD_FAIL
            | F::CHECK_BACKWARD_FAIL,
    )
}

/// Whether a collision response older than eight updates abandons alignment: a nonzero packed
/// response word with an age above eight.
pub fn response_expired(word_nonzero: bool, age: u8) -> bool {
    word_nonzero && age > 8
}

/// The facing helper's inputs: the player's pose and animation-derived values, and the target.
#[derive(Clone, Copy, Debug)]
pub struct FacingInput {
    pub position: [i32; 3],
    pub heading: u16,
    pub target: [i32; 3],
    /// [`speed`] of the player's current group.
    pub speed: u8,
    pub frame_scale: u32,
    /// `attr_fight_turn_speed` holding a weapon or in combat mode, otherwise `attr_turn_speed`.
    pub rate_attribute: u8,
    pub holding_weapon: bool,
    pub torch: bool,
}

/// One facing step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    /// Within the facing arrival threshold: the player's X/Z snap to the target's. Reports zero.
    Arrived,
    /// The heading after the step and the turn animation it requests. No requested group means the
    /// heading reached the target, which reports zero; otherwise the step reports nonzero.
    Turning {
        heading: u16,
        group: Option<AnimationGroup>,
    },
}

impl Facing {
    /// Whether the facing helper reports an unfinished turn.
    pub fn ongoing(self) -> bool {
        matches!(self, Self::Turning { group: Some(_), .. })
    }
}

/// The facing helper behind `PlayerFaceObj`: snaps onto the target within the facing arrival
/// threshold of the horizontal distance, otherwise turns toward the target's bearing by the
/// [support-response turn](super::ordinary_slope_turn).
pub fn face(input: FacingInput) -> anyhow::Result<Facing> {
    let FacingInput {
        position,
        heading,
        target,
        ..
    } = input;
    let distance = super::spatial::rounded_distance([
        position[0].wrapping_sub(target[0]),
        0,
        position[2].wrapping_sub(target[2]),
    ])?;
    if distance <= facing_threshold(input.speed, input.frame_scale as i32) {
        return Ok(Facing::Arrived);
    }
    // The query bearing is already the negated angle the helper turns to.
    let bearing = super::spatial::query_bearing(
        target[0].wrapping_sub(position[0]),
        target[2].wrapping_sub(position[2]),
    );
    let turn = super::ordinary_slope_turn(
        heading,
        wrap(bearing),
        input.rate_attribute,
        input.frame_scale,
        input.holding_weapon,
        input.torch,
    );
    Ok(Facing::Turning {
        heading: turn.heading,
        group: turn.group,
    })
}

#[cfg(test)]
mod tests;
