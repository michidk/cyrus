//! Nonplayer locomotion decisions follow preservation's engine/SOUP.md "MoveBackward".
//! The functions are pure: the caller owns the animation request, probe query and writes.
use crate::script::JumpMotion;
use crate::script::LivingState;
use cyrus_soup::AnimationGroup;
use cyrus_world::heading::wrap;

/// Receiver state read by `MoveBackward`'s admission and animation choice.
#[derive(Clone, Copy, Debug, Default)]
pub struct BackwardState {
    pub rope_attached: bool,
    pub slide_flag: u8,
    pub falling_state: JumpMotion,
    pub queued_motion: JumpMotion,
    pub living_state: LivingState,
    pub holding_weapon: bool,
    /// Combat flag `0x04`.
    pub combat_mode: bool,
    /// The actor's stored surface class.
    pub surface: cyrus_assets::surface::Surface,
    pub torch_burning: bool,
    /// Attribute bytes 9 (ordinary) and 18 (combat stance) give the step length.
    pub step_attribute: u8,
    pub combat_step_attribute: u8,
    /// Attribute bytes 83 and 84 give a combat-stance strafe's step length and turn rate.
    pub strafe_step_attribute: u8,
    pub strafe_turn_attribute: u8,
    /// `attr_side_speed` gives an ordinary (outside combat stance) strafe's step length.
    pub lateral_step_attribute: u8,
    /// Attribute bytes 8 (ordinary) and 17 (combat stance) give `MoveForward`'s step length.
    pub forward_step_attribute: u8,
    pub forward_combat_step_attribute: u8,
    /// `attr_fight_lunge_speed` gives the selected player's lunge step length.
    pub lunge_step_attribute: u8,
    /// Attribute bytes 12 and 19 give WalkForward ordinary and combat step lengths.
    pub walk_step_attribute: u8,
    pub walk_combat_step_attribute: u8,
    /// Attribute bytes 13 and 20 give WalkBackward's ordinary and combat step lengths.
    pub walk_backward_step_attribute: u8,
    pub walk_backward_combat_step_attribute: u8,
    /// A combat move is already selected (the action selector is not -1).
    pub move_selected: bool,
    /// Selected-player mode byte (`attr_player_type`) blocks WalkBackward while set.
    pub selected_player_mode_one: bool,
    /// `attr_step_type` selects the initial distance ramp, independently of animation suppression.
    pub step_adjustment: u8,
}

/// Outcome of `MoveBackward`'s admission and animation choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackwardAdmission {
    /// The call completes immediately without changing the receiver.
    Refused,
    /// The combat-stance probe was blocked: the call completes after setting motion direction 7.
    Blocked,
    /// Request `group`, then move by `step` whole units.
    Proceed { group: AnimationGroup, step: u8 },
}

/// Motion-direction byte, also retained as the movement classification that `last_direction`
/// exposes (preservation SOUP.md and player.md). Movement producers store it once admitted; the
/// deep-water probe steps forward for 2 and 6, backward for 3 and 7, left for 4 and right for 5.
/// Other values, including those scripts write, are retained.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct MotionDirection(u8);

impl MotionDirection {
    pub const NONE: Self = Self(0);
    /// Ordinary forward running (`MoveForward`) and queued forward movement.
    pub const FORWARD: Self = Self(2);
    /// Queued backward movement after a rope release with a negative speed.
    pub const BACKWARD: Self = Self(3);
    pub const LEFT: Self = Self(4);
    pub const RIGHT: Self = Self(5);
    /// Ordinary forward walking.
    pub const WALK_FORWARD: Self = Self(6);
    /// `MoveBackward`.
    pub const WALK_BACKWARD: Self = Self(7);
    /// Runs the selected player's ledge update before the falling and queued-motion branch.
    pub const LEDGE: Self = Self(15);
    /// The left circle step.
    pub const CIRCLE_LEFT: Self = Self(25);

    pub const fn from_byte(byte: u8) -> Self {
        Self(byte)
    }

    pub const fn byte(self) -> u8 {
        self.0
    }
}

/// Admission and group choice. `blocked_ahead_30` is evaluated only in combat stance, as the
/// original probes only then.
pub fn backward_admission(
    state: BackwardState,
    blocked_ahead_30: impl FnOnce() -> bool,
) -> BackwardAdmission {
    // Unlike the strafes, MoveBackward admits only lifecycle byte 0: byte 15 is refused too.
    if !idle_admitted(&state) || state.living_state != LivingState::ORDINARY {
        return BackwardAdmission::Refused;
    }
    if state.holding_weapon || state.combat_mode {
        if blocked_ahead_30() {
            return BackwardAdmission::Blocked;
        }
        return BackwardAdmission::Proceed {
            group: AnimationGroup::FIGHT_BACK,
            step: state.combat_step_attribute,
        };
    }
    let group = if state.surface.is_deep_water() {
        AnimationGroup::SWIM_BACKWARD
    } else if state.torch_burning {
        AnimationGroup::WALK_BACKWARD_TORCH
    } else {
        AnimationGroup::RUN_BACKWARD
    };
    BackwardAdmission::Proceed {
        group,
        step: state.step_attribute,
    }
}

/// `WalkBackward`'s admission before its step check: the idle admission with lifecycle byte 0,
/// plus the selected player's retained mode-one refusal.
pub fn walk_backward_admitted(state: &BackwardState) -> bool {
    idle_admitted(state)
        && state.living_state == LivingState::ORDINARY
        && !state.selected_player_mode_one
}

/// The admission shared by every nonplayer stepper: no rope, sliding, falling or queued motion,
/// and a lifecycle byte of 0 or 15.
fn idle_admitted(state: &BackwardState) -> bool {
    !(state.rope_attached
        || state.slide_flag != 0
        || state.falling_state != JumpMotion::NONE
        || state.queued_motion != JumpMotion::NONE
        || !matches!(
            state.living_state,
            LivingState::ORDINARY | LivingState::HANGING
        ))
}

/// Strafe direction of `MoveLeft` and `MoveRight`, per preservation's engine/SOUP.md.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Strafe {
    Left,
    Right,
}

impl Strafe {
    /// Motion-direction byte stored once admitted.
    pub fn motion_direction(self) -> MotionDirection {
        match self {
            Self::Left => MotionDirection::LEFT,
            Self::Right => MotionDirection::RIGHT,
        }
    }

    /// Animation group of the combat-stance strafe.
    pub fn combat_group(self) -> AnimationGroup {
        match self {
            Self::Left => AnimationGroup::FIGHT_CIRCLE_LEFT,
            Self::Right => AnimationGroup::FIGHT_CIRCLE_RIGHT,
        }
    }

    /// Both strafe groups; a receiver already in either completes without moving.
    pub const COMBAT_GROUPS: [AnimationGroup; 2] = [
        AnimationGroup::FIGHT_CIRCLE_LEFT,
        AnimationGroup::FIGHT_CIRCLE_RIGHT,
    ];

    /// Animation group of the sidestep along a ledge.
    pub fn ledge_group(self) -> AnimationGroup {
        match self {
            Self::Left => AnimationGroup::SHIMMY_LEFT_LEDGE,
            Self::Right => AnimationGroup::SHIMMY_RIGHT_LEDGE,
        }
    }

    /// Animation group of the ordinary (outside combat stance, dry) strafe.
    pub fn ordinary_group(self, torch_burning: bool) -> AnimationGroup {
        match (self, torch_burning) {
            (Self::Left, false) => AnimationGroup::STEP_LEFT,
            (Self::Left, true) => AnimationGroup::STEP_LEFT_TORCH,
            (Self::Right, false) => AnimationGroup::STEP_RIGHT,
            (Self::Right, true) => AnimationGroup::STEP_RIGHT_TORCH,
        }
    }

    /// The packed-counter direction this strafe steps in.
    pub fn step_direction(self) -> StepDirection {
        match self {
            Self::Left => StepDirection::Left,
            Self::Right => StepDirection::Right,
        }
    }

    /// Bit of the shared direction-called flags the stepper sets once it moves.
    pub fn called_flag(self) -> u8 {
        self.step_direction().called_flag()
    }

    /// Shift of this direction's packed step counter.
    pub fn counter_shift(self) -> u8 {
        self.step_direction().counter_shift()
    }
}

/// A direction of the actor's packed `move_counter` byte and of the shared direction-called
/// flags. The byte holds a two-bit counter per direction and the flags one bit per direction,
/// both from least significant: left, right, forward/walk, backward (preservation
/// `docs/engine/SOUP.md`, movement; `docs/engine/SOUPPROPS.md`, packed movement counter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepDirection {
    Left,
    Right,
    Forward,
    Backward,
}

impl StepDirection {
    /// Every direction's called flag.
    pub const ALL_CALLED: u8 = 0xf;

    /// Bit of the shared direction-called flags.
    pub const fn called_flag(self) -> u8 {
        1 << self as u8
    }

    /// Shift of this direction's two-bit counter in `move_counter`.
    pub const fn counter_shift(self) -> u8 {
        2 * self as u8
    }

    /// This direction's counter field; setting it saturates the counter at three.
    pub const fn counter_mask(self) -> u8 {
        3 << self.counter_shift()
    }

    /// This direction's counter in a packed `move_counter` byte.
    pub const fn counter(self, move_counter: u8) -> u8 {
        (move_counter >> self.counter_shift()) & 3
    }
}

/// Outcome of a strafe's admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrafeAdmission {
    /// The call completes immediately without changing the receiver.
    Refused,
    /// Hanging at an edge (lifecycle byte 15): after the ledge scan finds a record one step to the
    /// side, request `group` (`anim_shimmy_left_ledge` or `anim_shimmy_right_ledge`) and move along the ledge by the `attr_side_speed`
    /// step.
    Ledge { group: AnimationGroup },
    /// Outside combat stance in deep water: after the lateral step check and the edge probe pass,
    /// request `group` (`anim_swim_backward`) and move by the `attr_side_speed` step.
    DeepWater { group: AnimationGroup },
    /// Outside combat stance, on dry ground: after the lateral step check passes, request `group`
    /// and move by the `attr_side_speed` step.
    OutsideCombat { group: AnimationGroup },
    /// Combat stance: request `group`, turn by `turn` and move by `step` whole units.
    Combat {
        group: AnimationGroup,
        step: u8,
        turn: u8,
    },
}

/// Admission for `MoveLeft` and `MoveRight`: the shared idle admission, then the combat stance.
pub fn strafe_admission(state: BackwardState, strafe: Strafe) -> StrafeAdmission {
    if !idle_admitted(&state) {
        return StrafeAdmission::Refused;
    }
    if state.holding_weapon || state.combat_mode {
        StrafeAdmission::Combat {
            group: strafe.combat_group(),
            step: state.strafe_step_attribute,
            turn: state.strafe_turn_attribute,
        }
    } else if state.living_state == LivingState::HANGING {
        StrafeAdmission::Ledge {
            group: strafe.ledge_group(),
        }
    } else if state.surface.is_deep_water() {
        StrafeAdmission::DeepWater {
            group: AnimationGroup::SWIM_BACKWARD,
        }
    } else {
        StrafeAdmission::OutsideCombat {
            group: strafe.ordinary_group(state.torch_burning),
        }
    }
}

/// One combat-stance strafe step: the receiver's new heading (the left call subtracts the scaled
/// turn rate, the right call adds it) and the translation (movement heading and distance), or
/// `None` when no movement happens. The movement heading is the new heading plus 512 for left and
/// minus 512 for right. `distance` is the Q8 step after the packed step counter's adjustment.
pub fn strafe_motion(
    strafe: Strafe,
    angle_y: u16,
    turn: u8,
    distance: i32,
    frame_scale: i32,
    translation_suppressed: bool,
) -> (u16, Option<(u16, i32)>) {
    let delta = i32::from(turn).wrapping_mul(frame_scale) >> 8;
    let signed = match strafe {
        Strafe::Left => -delta,
        Strafe::Right => delta,
    };
    let angle = wrap(i32::from(angle_y).wrapping_add(signed)) as u16;
    let movement = strafe_translation(strafe, angle, distance, frame_scale, translation_suppressed);
    (angle, movement)
}

/// One ordinary strafe step: the movement heading (the receiver's heading plus 512 for left and
/// minus 512 for right, wrapped) and the Q8 `distance` scaled by the frame scale, or `None` when
/// the translation-suppression marker or a nonpositive distance means no movement. The ordinary
/// strafe never turns the receiver.
pub fn strafe_translation(
    strafe: Strafe,
    angle_y: u16,
    distance: i32,
    frame_scale: i32,
    translation_suppressed: bool,
) -> Option<(u16, i32)> {
    if translation_suppressed {
        return None;
    }
    let offset = match strafe {
        Strafe::Left => 512,
        Strafe::Right => -512,
    };
    let heading = wrap(i32::from(angle_y).wrapping_add(offset)) as u16;
    let distance = distance.wrapping_mul(frame_scale) >> 8;
    (distance > 0).then_some((heading, distance))
}

/// Admission of `MoveForward` before its forward step check, per preservation's engine/SOUP.md:
/// no rope, sliding, falling or queued motion, and no lifecycle test.
pub fn forward_admitted(state: &BackwardState) -> bool {
    !(state.rope_attached
        || state.slide_flag != 0
        || state.falling_state != JumpMotion::NONE
        || state.queued_motion != JumpMotion::NONE)
}

/// What `MoveForward` does after its step check passed and the direction byte is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardPlan {
    /// Combat stance with a combat move already selected: the call completes without moving.
    Done,
    /// Deep water outside combat stance: the edge probe must pass first.
    NeedsEdgeProbe,
    /// Request `group`, then move by `step` whole units.
    Proceed { group: AnimationGroup, step: u8 },
}

pub fn forward_plan(state: &BackwardState) -> ForwardPlan {
    if state.holding_weapon || state.combat_mode {
        if state.move_selected {
            return ForwardPlan::Done;
        }
        return ForwardPlan::Proceed {
            group: AnimationGroup::FIGHT_FORW,
            step: state.forward_combat_step_attribute,
        };
    }
    if state.surface.is_deep_water() {
        return ForwardPlan::NeedsEdgeProbe;
    }
    let group = if state.torch_burning {
        AnimationGroup::RUN_TORCH
    } else {
        AnimationGroup::RUN
    };
    ForwardPlan::Proceed {
        group,
        step: state.forward_step_attribute,
    }
}

/// One forward step: the heading is the receiver's local Y angle and the distance the step in
/// Q8 units, scaled by the frame scale; `None` when no movement happens.
pub fn forward_translation(
    angle_y: u16,
    distance: i32,
    frame_scale: i32,
    translation_suppressed: bool,
) -> Option<(u16, i32)> {
    if translation_suppressed {
        return None;
    }
    let distance = distance.wrapping_mul(frame_scale) >> 8;
    (distance > 0).then_some((wrap(angle_y), distance))
}

/// One backward step: the heading (local Y angle plus 1024, wrapped) and the distance, or `None`
/// when no movement happens. `distance` is in Q8 units; the translation-suppression marker blocks
/// movement; the scale is the shared frame scale applied with an arithmetic shift right of eight.
pub fn backward_translation(
    angle_y: u16,
    distance: i32,
    frame_scale: i32,
    translation_suppressed: bool,
) -> Option<(u16, i32)> {
    if translation_suppressed {
        return None;
    }
    let heading = wrap(angle_y.wrapping_add(1024));
    let distance = distance.wrapping_mul(frame_scale) >> 8;
    (distance > 0).then_some((heading, distance))
}

/// Adjust and advance one packed directional counter before frame scaling.
/// `shift` is 0/2/4/6 for left/right/forward/backward. Arithmetic follows
/// preservation's SOUP movement contract; multiplication wraps before shifting.
pub fn initial_step_distance(packed: &mut u8, shift: u8, mode: u8, distance: i32) -> i32 {
    let counter = (*packed >> shift) & 3;
    if counter == 3 {
        return distance;
    }
    *packed = (*packed & !(3 << shift)) | ((counter + 1) << shift);
    match (mode, counter) {
        (1, 0) => distance >> 2,
        (1, 1) => distance / 3,
        (1, 2) => distance >> 1,
        (2, 0) | (3, 0..=1) => 0,
        (2, 1) => distance.wrapping_mul(85) >> 8,
        (2, 2) => distance.wrapping_mul(170) >> 8,
        (3, 2) => distance >> 1,
        _ => distance,
    }
}

/// Clear only directions not called during this ordinary wrapper.
pub fn finish_step_counters(packed: &mut u8, called: u8) {
    for direction in 0..4 {
        if called & (1 << direction) == 0 {
            *packed &= !(3 << (direction * 2));
        }
    }
}

/// The task result: one (continue) while `duration - 1 > elapsed`, zero otherwise.
pub fn continues(duration: i32, elapsed: i32) -> bool {
    duration.wrapping_sub(1) > elapsed
}

#[cfg(test)]
mod tests;
