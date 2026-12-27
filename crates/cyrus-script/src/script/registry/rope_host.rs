//! The selected player on a rope: the attach test, the attached controls, the release and the
//! placement on the node. Rules are preservation's engine/SOUP.md "Rope attachment", "Rope control
//! while attached" and "Rope attachment removal"; the rope model itself is [`cyrus_game::rope`].
//!
//! Shortcuts, each recorded in docs/DIFFERENCES.md: the climb helpers' animation-record byte checks
//! are not modelled, and a host without collision data skips the hand-height link choice's floor clamp.
use super::{ScriptActorId, ScriptWorld};
use crate::player::input::PlayerInput;
use crate::script::JumpMotion;
use crate::script::LivingState;
use crate::script::MotionDirection;
use crate::script::decision::heading_difference;
use anyhow::{Context, Result, ensure};
use cyrus_assets::animation::Animations;
use cyrus_game::rope::{Attachment, PumpKeys};
use cyrus_soup::{AnimationGroup, Attribute};
use cyrus_world::heading::{HALF_TURN, wrap};

/// Links searched below the requested one start this many before it.
const HAND_SEARCH_BACK: i32 = 8;
/// The ordinary jump entry's queued motion after a rope release.
/// The live world data the hand-height link choice reads for its floor probe. Absent when the
/// host has no collision scene; the clamp is then skipped.
#[derive(Clone, Copy)]
pub(super) struct RopeProbe<'a> {
    pub scene: &'a crate::player::data::PlayerScene,
    pub view: [i32; 2],
    pub actors: &'a [ScriptActorId],
}

/// Retained state of the selected player's rope handling. The rope model itself is saved with the
/// world snapshot. Main sessions also save the jump latch; other history is rebuilt on rebinding.
#[derive(Clone, Debug, Default)]
pub(super) struct PlayerRope {
    /// The rope the player last held; skipped while the 24-tick countdown (the runtime jump
    /// selector) runs.
    last_rope: Option<usize>,
    /// The jump key was held when the rope was grabbed; the release waits for it to be up.
    pub(super) latch: bool,
    turn_rate: i32,
    turn_total: i32,
    /// The node position of the previous update, engine map units, for the node's measured speed.
    previous_node: Option<[f64; 3]>,
}

/// The shorter heading difference of an actor to a rope heading or to its opposite.
fn rope_heading_difference(rope_heading: i32, actor_heading: i32) -> i32 {
    let first = heading_difference(rope_heading, actor_heading);
    let second = heading_difference(wrap(rope_heading + HALF_TURN), actor_heading);
    if first.abs() < second.abs() {
        first
    } else {
        second
    }
}

use cyrus_game::rope::engine_position as to_engine;

/// Attachment and descent use different authored hand-height targets.
#[derive(Clone, Copy)]
enum HandLinkSearch {
    Attachment,
    Descent,
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl ScriptWorld {
    // The main-save global latch is independent of per-world rope records. See preservation's
    // SAVEGAME rope-jump-latch contract; temporary world revisits do not restore this owner.
    pub(super) fn session_rope_jump_latch(&self) -> Result<bool> {
        self.validate_session_rope_attachment()?;
        Ok(self.player_state.rope.latch)
    }

    pub(super) fn restore_session_rope_jump_latch(&mut self, saved: Option<bool>) -> Result<()> {
        let attached = self.validate_session_rope_attachment()?;
        ensure!(
            saved.is_some() || attached.is_none(),
            "world {} actor {}: legacy selected rope jump latch unavailable; save again",
            self.world,
            attached.unwrap_or_default()
        );
        ensure!(
            self.selected_player_index().is_some() || saved != Some(true),
            "world {}: selected rope jump latch has no selected player",
            self.world
        );
        // Legacy detached sessions retain their existing default-false migration.
        self.player_state.rope.latch = saved.unwrap_or(false);
        Ok(())
    }

    fn validate_session_rope_attachment(&self) -> Result<Option<usize>> {
        let selected = self.selected_player_index();
        let mut selected_count = 0;
        for (rope_index, rope) in self.ropes.iter().enumerate() {
            for attachment in &rope.attachments {
                ensure!(
                    attachment.actor < self.actors.len()
                        && usize::try_from(attachment.node).is_ok_and(|node| node < rope.links),
                    "world {} rope {rope_index} actor {}: invalid session attachment node {}",
                    self.world,
                    attachment.actor,
                    attachment.node
                );
                if Some(attachment.actor) == selected {
                    selected_count += 1;
                }
            }
        }
        if let Some(index) = selected {
            let flagged = self.actors[index]
                .control
                .as_ref()
                .is_some_and(|control| control.rope_attached);
            ensure!(
                selected_count == usize::from(flagged),
                "world {} actor {index}: selected rope attachment count {selected_count} disagrees with control flag {flagged}",
                self.world
            );
            Ok(flagged.then_some(index))
        } else {
            Ok(None)
        }
    }

    /// Whether the selected player hangs on a rope; the movement stages skip while it does.
    pub fn selected_player_on_rope(&self) -> bool {
        self.selected_player_index()
            .and_then(|index| self.actors[index].control.as_ref())
            .is_some_and(|control| control.rope_attached)
    }

    /// Run attached controls before ordinary movement admission. A release returns false so the
    /// ordinary controller and subsequent attachment test see its newly queued motion.
    #[allow(clippy::too_many_arguments)] // The update reads the keys, clock, probe data and sound sink.
    pub(super) fn control_player_rope(
        &mut self,
        id: ScriptActorId,
        data: &Animations,
        held: Option<&PlayerInput>,
        frame_scale: i32,
        ticks: u32,
        probe: Option<RopeProbe<'_>>,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<bool> {
        let index = self.resolve(id)?;
        let Some(settings) = self.updates.rope else {
            return Ok(false);
        };
        let attached = self.actors[index]
            .control
            .as_ref()
            .is_some_and(|control| control.rope_attached);
        let holder = self
            .ropes
            .iter()
            .position(|rope| rope.attachments.iter().any(|a| a.actor == index));
        if attached && holder.is_none() {
            // A restored session keeps the flag but not the rope: let go.
            if let Some(control) = self.actors[index].control.as_mut() {
                control.rope_attached = false;
            }
            return Ok(false);
        }
        if let Some(rope) = holder {
            self.run_rope_controls(
                id,
                rope,
                data,
                held,
                frame_scale,
                ticks,
                settings,
                probe,
                sounds,
            )?;
            return Ok(self.actors[index]
                .control
                .as_ref()
                .is_some_and(|control| control.rope_attached));
        }
        Ok(false)
    }

    /// Test attachment after the ordinary controller, including its new jump or rope release.
    pub(super) fn admit_player_rope(
        &mut self,
        id: ScriptActorId,
        data: &Animations,
        held: Option<&PlayerInput>,
        ticks: u32,
        probe: Option<RopeProbe<'_>>,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<bool> {
        let Some(settings) = self.updates.rope else {
            return Ok(false);
        };
        if self.ropes.is_empty() {
            return Ok(false);
        }
        let Some((rope, link)) = self.rope_attach_candidate(id, data, settings, ticks)? else {
            return Ok(false);
        };
        let link = self.rope_hand_link(id, rope, link, data, probe, HandLinkSearch::Attachment)?;
        self.attach_player(id, rope, link, held, ticks, sounds)?;
        Ok(true)
    }

    fn holding_weapon(&self, index: usize) -> bool {
        let actor = &self.actors[index];
        actor.attributes[Attribute::HoldingWeapon] != 0
            || actor
                .control
                .as_ref()
                .is_some_and(|control| control.weapon_drawn)
    }

    /// The attach test of preservation "Rope attachment": a rope and link when the airborne,
    /// weaponless player touches one.
    fn rope_attach_candidate(
        &mut self,
        id: ScriptActorId,
        data: &Animations,
        settings: cyrus_assets::script::RopeSettings,
        ticks: u32,
    ) -> Result<Option<(usize, i32)>> {
        let index = self.resolve(id)?;
        if self.holding_weapon(index) || self.actors[index].animation.is_none() {
            return Ok(None);
        }
        let control = self.actors[index]
            .control
            .as_mut()
            .context("rope attach control unavailable")?;
        if control.falling_state == JumpMotion::NONE && control.queued_motion == JumpMotion::NONE {
            return Ok(None);
        }
        if control.rope_wait != 0 {
            let ticks = u8::try_from(ticks).unwrap_or(u8::MAX);
            if control.rope_wait > ticks {
                control.rope_wait -= ticks;
            } else {
                control.rope_wait = 0;
                self.player_state.rope.last_rope = None;
            }
        }
        let skipped = self.actors[index]
            .control
            .as_ref()
            .is_some_and(|control| control.rope_wait != 0)
            .then_some(self.player_state.rope.last_rope)
            .flatten();
        let Ok(spheres) = self.ordinary_overlap_spheres(id, data) else {
            return Ok(None);
        };
        let heading = self.spatial(id)?.local.angles[1];
        // The engine tests the retained rope list head first.  Keep that order here: when
        // several ropes overlap the player's contact spheres, the first authored rope owns the
        // grab (the selected link is resolved below).
        for (rope_index, rope) in self.ropes.iter().enumerate() {
            if rope.links <= 1 || skipped == Some(rope_index) {
                continue;
            }
            if rope.kind & 1 != 0
                && rope_heading_difference(rope.heading, heading).abs() > settings.attach_angle
            {
                continue;
            }
            let radius = f64::from(rope.link_length) * f64::from(cyrus_game::ENGINE_UNIT_SCALE);
            let mut lowest: Option<usize> = None;
            let links: Vec<[f64; 3]> = rope
                .chain()
                .iter()
                .map(|pose| to_engine(pose.position))
                .collect();
            for sphere in &spheres {
                let center = sphere.center.map(f64::from);
                for (link, position) in links.iter().enumerate() {
                    let reach = f64::from(sphere.radius) + radius;
                    let measured = (distance(center, *position) * 256.0).round();
                    if measured < (reach * 256.0).trunc() && lowest.is_none_or(|l| link < l) {
                        lowest = Some(link);
                    }
                }
            }
            if let Some(link) = lowest {
                let last = i32::try_from(rope.links).unwrap_or(i32::MAX) - 1;
                return Ok(Some((rope_index, i32::try_from(link)?.clamp(0, last))));
            }
        }
        Ok(None)
    }

    #[allow(clippy::too_many_arguments)] // The grab reads the keys, clock and sound sink of one update.
    fn attach_player(
        &mut self,
        id: ScriptActorId,
        rope_index: usize,
        link: i32,
        held: Option<&PlayerInput>,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        self.request_ordinary_group(id, AnimationGroup::ROPE_GRAB, false, ticks, sounds)?;
        let pose = self.spatial(id)?.local;
        let heading = pose.angles[1];
        let step = {
            let previous = self.spatial(id)?.previous_local_position;
            let dx = f64::from(pose.position[0] - previous[0]);
            let dz = f64::from(pose.position[2] - previous[2]);
            dx.hypot(dz).round() as i64
        };
        let control = self.actors[index]
            .control
            .as_mut()
            .context("rope attach control unavailable")?;
        let airborne = control.queued_motion > JumpMotion::STANDING
            || control.falling_state > JumpMotion::STANDING;
        let backward = matches!(
            control.motion_classification,
            MotionDirection::BACKWARD | MotionDirection::WALK_BACKWARD
        );
        control.rope_attached = true;
        control.falling_state = JumpMotion::NONE;
        control.queued_motion = JumpMotion::NONE;
        control.slide_flag = 0;
        control.living_state = LivingState::ORDINARY;
        control.actions = Default::default();
        control.rope_wait = 0;
        let rope = &mut self.ropes[rope_index];
        // The engine links a newly attached node at the rope-list head.  Chain
        // updates and owner scans are list-order sensitive, so appending here
        // would make a second attachment run after older nodes.
        rope.attachments.insert(
            0,
            Attachment {
                actor: index,
                node: link,
                motion: 0,
            },
        );
        if rope.kind & 1 == 0 {
            rope.heading = heading;
        } else {
            let shifted =
                wrap(heading.wrapping_add(rope_heading_difference(rope.heading, heading)));
            self.spatial
                .as_mut()
                .context("rope attach spatial state unavailable")?
                .actor_mut(index)?
                .local
                .angles[1] = shifted;
        }
        let rope = &mut self.ropes[rope_index];
        if airborne {
            rope.phase = if backward { 0 } else { 0x40000 };
            let links = i64::try_from(rope.links).unwrap_or(i64::MAX);
            let divisor = i64::from(link.max(1));
            rope.amplitude = i32::try_from((step / 1000) * links / divisor).unwrap_or(i32::MAX);
        }
        rope.push = 0;
        self.player_state.rope = PlayerRope {
            last_rope: Some(rope_index),
            latch: held.is_some_and(|keys| keys.jump),
            turn_rate: 0,
            turn_total: 0,
            previous_node: None,
        };
        Ok(())
    }

    #[allow(clippy::too_many_arguments)] // The controls read the keys, clock, sound sink and installed values.
    fn run_rope_controls(
        &mut self,
        id: ScriptActorId,
        rope_index: usize,
        data: &Animations,
        held: Option<&PlayerInput>,
        frame_scale: i32,
        ticks: u32,
        settings: cyrus_assets::script::RopeSettings,
        probe: Option<RopeProbe<'_>>,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let keys = held;
        let pressed = |select: fn(&PlayerInput) -> bool| keys.is_some_and(select);
        let (up, down) = (pressed(|k| k.forward), pressed(|k| k.backward));
        let (left, right) = (pressed(|k| k.left), pressed(|k| k.right));
        let (walk, jump, look) = (
            pressed(|k| k.walk),
            pressed(|k| k.jump),
            pressed(|k| k.look),
        );
        let weapon = self.holding_weapon(index);
        if weapon || (!up && !down) {
            self.request_ordinary_group(id, AnimationGroup::IDLE_ROPE, false, ticks, sounds)?;
        }
        if jump {
            if !self.player_state.rope.latch {
                self.release_player(
                    id,
                    rope_index,
                    up,
                    down,
                    frame_scale,
                    ticks,
                    settings,
                    sounds,
                )?;
                return Ok(());
            }
        } else {
            self.player_state.rope.latch = false;
        }
        if !weapon && !look {
            if up {
                self.climb(id, rope_index, data, true, ticks, probe, sounds)?;
            } else if down {
                self.climb(id, rope_index, data, false, ticks, probe, sounds)?;
            }
        }
        let node = self.ropes[rope_index]
            .attachments
            .iter()
            .find(|a| a.actor == index)
            .map(|a| a.node)
            .context("rope update: attachment unavailable")?;
        let limit = self.rope_hand_link(
            id,
            rope_index,
            node + 1,
            data,
            probe,
            HandLinkSearch::Descent,
        )?;
        self.ropes[rope_index].down_limit = Some((index, limit));
        // The selected player's ordinary update repeats the key's climb group while attached,
        // whether or not the climb helper's node bounds accepted it.
        if let Some(group) = ordinary_climb_group(up, down, look) {
            self.request_ordinary_group(id, group, false, ticks, sounds)?;
        }
        let heading = self.spatial(id)?.local.angles[1];
        let mut turned = heading;
        if self.player_state.rope.turn_rate != 0 {
            let rate = self.player_state.rope.turn_rate;
            let step = ((rate >> 4) * frame_scale) >> 8;
            turned = wrap(heading.wrapping_add(step));
            self.player_state.rope.turn_total += step;
            if self.player_state.rope.turn_total.abs() > rate.abs() {
                self.player_state.rope.turn_rate = 0;
            }
        } else if walk {
            let rope = &self.ropes[rope_index];
            if rope.amplitude < 5 {
                if rope.kind & 1 != 0 {
                    if left {
                        self.player_state.rope.turn_rate = 0x400;
                        self.player_state.rope.turn_total = 0;
                    } else if right {
                        self.player_state.rope.turn_rate = -0x400;
                        self.player_state.rope.turn_total = 0;
                    }
                } else {
                    let step = self.globals.turn.delta(frame_scale.max(0) as u32);
                    turned = wrap(i64::from(heading).wrapping_add(step)) as i32;
                }
            }
        } else if !look {
            let difference = heading_difference(self.ropes[rope_index].heading, heading).abs();
            self.ropes[rope_index].pump(PumpKeys { left, right }, difference);
        }
        if turned != heading {
            self.spatial
                .as_mut()
                .context("rope turn spatial state unavailable")?
                .actor_mut(index)?
                .local
                .angles[1] = turned;
        }
        self.place_player_on_rope(id, rope_index, data)?;
        if !up && !down {
            self.promote_hanging_group(id, rope_index, ticks, sounds)?;
        }
        Ok(())
    }

    /// The chain update's pose choice for a hanging selected player (preservation "Rope control
    /// while attached"): with no group pending, or the plain hanging group, and neither Up nor Down
    /// held, a rope with a nonzero direction byte requests `anim_rope_swing_forward`, otherwise `anim_rope_swing_back` while the
    /// player is pitched.
    fn promote_hanging_group(
        &mut self,
        id: ScriptActorId,
        rope_index: usize,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let pending = self.actors[index]
            .animation
            .as_ref()
            .context("rope hang: ordinary animation unavailable")?
            .playback
            .pending_group();
        let pitch = self.spatial(id)?.local.angles[0];
        match hanging_group(
            pending,
            self.ropes[rope_index].direction,
            (pitch & 2047) as u16,
        ) {
            Some(group) => self.request_ordinary_group(id, group, false, ticks, sounds),
            None => Ok(()),
        }
    }

    /// The link nearest below the player's hand, searched from eight links before `start`: the
    /// hand point is the grip vertex of the first frame of `anim_rope_panic` plus the player's height.
    /// Descent adds two Q8 link lengths minus one before the integer conversion; initial
    /// attachment uses the unbiased hand target. The closest eligible link wins. Without that
    /// frame `start` stands. Near the ground the hand height is clamped a margin (the grip's height
    /// plus the actor's feet extent) above the floor probe.
    fn rope_hand_link(
        &mut self,
        id: ScriptActorId,
        rope_index: usize,
        start: i32,
        data: &Animations,
        probe: Option<RopeProbe<'_>>,
        search: HandLinkSearch,
    ) -> Result<i32> {
        let Some(grip) = self.group_hand_vertex(id, data, AnimationGroup::ROPE_PANIC)? else {
            return Ok(start);
        };
        let offset = match search {
            HandLinkSearch::Attachment => 0,
            HandLinkSearch::Descent => {
                let length = (f64::from(self.ropes[rope_index].link_length)
                    * f64::from(cyrus_game::ENGINE_UNIT_SCALE)
                    * 256.0)
                    .round() as i32;
                length.wrapping_mul(2).wrapping_sub(1)
            }
        };
        let mut target = grip[1]
            .wrapping_add(self.spatial(id)?.local.position[1])
            .wrapping_add(offset)
            >> 8;
        if let Some(probe) = probe {
            let floor = self.rope_floor_height(id, probe, data)? >> 8;
            let margin = (grip[1].wrapping_abs() >> 8)
                .wrapping_add(self.ordinary_collision_shape(id)?.positive_extent[1]);
            if (floor.wrapping_sub(target)).wrapping_abs() < margin {
                target = floor.wrapping_sub(margin);
            }
        }
        let target = f64::from(target);
        let rope = &self.ropes[rope_index];
        let mut best = (f64::from(999_999), None);
        for (link, pose) in rope
            .chain()
            .iter()
            .enumerate()
            .skip((start - HAND_SEARCH_BACK).max(0) as usize)
        {
            let height = to_engine(pose.position)[1];
            let gap = (height - target).round().abs();
            if gap < best.0 && height <= target {
                best = (gap, Some(link));
            }
        }
        Ok(best.1.map_or(start, |link| link as i32))
    }

    /// The actor floor probe the hand-height link choice clamps against, in Q8 engine units: the
    /// lowest class 2 or 4 face crossing the vertical column from the actor's head extent down to
    /// twice its feet extent, replaced by the terrain sample when that lies strictly inside the
    /// column and above the face; 0x3e800 below the actor when nothing is found. The terrain
    /// height truncates like the queued clearance's (Inferred: the same conversion service).
    fn rope_floor_height(
        &mut self,
        id: ScriptActorId,
        probe: RopeProbe<'_>,
        data: &Animations,
    ) -> Result<i32> {
        let prepared =
            self.prepare_ordinary_collision_query(id, probe.scene, data, probe.view, probe.actors)?;
        let current = self.spatial(id)?.query_pose()?.position;
        let (positive, negative) = {
            let shape = self.ordinary_collision_shape(id)?;
            (shape.positive_extent[1], shape.negative_extent[1])
        };
        let column = current.map(|value| value >> 8);
        let top = column[1].wrapping_sub(negative);
        let bottom = column[1].wrapping_add(positive.wrapping_mul(2));
        let poses = self.ordinary_collision_poses(&prepared)?;
        let models = probe
            .scene
            .actor_collision
            .as_ref()
            .context("rope floor probe live geometry unavailable; re-export world")?;
        let contacts = probe.scene.static_collision.runtime_segment_contacts(
            &prepared.candidates,
            models,
            &poses,
            [column[0], top, column[2]],
            [column[0], bottom, column[2]],
            false,
            None,
        )?;
        let mut floor = 999_999;
        for (_, contact) in contacts {
            let contact = contact.integer()?;
            let support = cyrus_collision::ground::GroundSupport {
                height: f64::from(contact.point[1]),
                normal: contact.normal,
            };
            if support.classification().is_ground() && contact.point[1] < floor {
                floor = contact.point[1];
            }
        }
        if let Some(terrain) = &probe.scene.terrain {
            let sample = terrain
                .height(current.map(i64::from))
                .with_context(|| {
                    format!(
                        "world {} instance {} rope floor probe terrain height-grid edge unsupported",
                        self.world, id.index
                    )
                })?
                .trunc();
            anyhow::ensure!(
                sample.is_finite()
                    && sample >= f64::from(i32::MIN)
                    && sample <= f64::from(i32::MAX),
                "rope floor probe terrain height outside integer range"
            );
            let sample = sample as i32;
            if top < sample && sample < bottom && sample < floor {
                floor = sample;
            }
        }
        Ok(if floor == 999_999 {
            current[1].wrapping_add(0x3e800)
        } else {
            floor.wrapping_shl(8)
        })
    }

    /// The climb helpers of preservation "Rope control while attached".
    #[allow(clippy::too_many_arguments)] // The climb reads the keys' direction, clock, probe data and sound sink.
    fn climb(
        &mut self,
        id: ScriptActorId,
        rope_index: usize,
        data: &Animations,
        up: bool,
        ticks: u32,
        probe: Option<RopeProbe<'_>>,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let node = self.ropes[rope_index]
            .attachments
            .iter()
            .find(|a| a.actor == index)
            .map(|a| a.node)
            .context("rope climb: attachment unavailable")?;
        if up && node - 1 <= 0
            || !up
                && self.rope_hand_link(
                    id,
                    rope_index,
                    node + 1,
                    data,
                    probe,
                    HandLinkSearch::Descent,
                )? <= node
        {
            return Ok(());
        }
        let group = if up {
            AnimationGroup::ROPE_UP
        } else {
            AnimationGroup::ROPE_DOWN
        };
        if up {
            let playback = &self.actors[index]
                .animation
                .as_ref()
                .context("rope climb animation unavailable")?
                .playback;
            if !repeats_climb_up_request(playback.current_group(), playback.exit_reached()) {
                return Ok(());
            }
        }
        self.request_ordinary_group(id, group, false, ticks, sounds)
    }

    /// The original's detach routine: removes the actor's attachment from the rope, applies the
    /// detach motion (speed from the node motion, amplitude, the rope direction and the held
    /// vertical keys), clears the actor's attachment flag and pitch and starts its 24-tick rope
    /// countdown.
    fn detach_attachment(
        &mut self,
        id: ScriptActorId,
        rope_index: usize,
        up: bool,
        down: bool,
        frame_scale: i32,
        settings: cyrus_assets::script::RopeSettings,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let heading = self.spatial(id)?.local.angles[1];
        let rope = &mut self.ropes[rope_index];
        let position = rope
            .attachments
            .iter()
            .position(|a| a.actor == index)
            .context("rope release: attachment unavailable")?;
        let attachment = rope.attachments.remove(position);
        rope.down_limit = None;
        let mut direction = rope.direction;
        if rope.kind & 1 != 0 && heading_difference(heading, rope.heading).abs() > 0x10 {
            direction = (direction + 1) & 1;
        }
        let speed = detach_word(
            settings.jump_add,
            attachment.motion,
            frame_scale,
            rope.amplitude,
            direction,
            [up, down],
        );
        self.spatial
            .as_mut()
            .context("rope detach spatial state unavailable")?
            .actor_mut(index)?
            .local
            .angles[0] = 0;
        let control = self.actors[index]
            .control
            .as_mut()
            .context("rope detach control unavailable")?;
        control.rope_attached = false;
        control.motion_vector[2] = speed;
        control.rope_wait = 24;
        self.player_state.rope.last_rope = Some(rope_index);
        Ok(())
    }

    /// The health services' rope detach: the selected player lets go with no vertical key held.
    /// Unknown: whether the original reads the held keys here; neutral keys are assumed.
    pub(super) fn detach_selected_from_rope(
        &mut self,
        id: ScriptActorId,
        inputs: super::ScriptInputs<'_>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let settings = self
            .updates
            .rope
            .context("rope detach settings unavailable")?;
        let frame_scale = i32::try_from(
            inputs
                .clock
                .frame_scale
                .context("rope detach frame scale unavailable")?,
        )?;
        let rope_index = self
            .ropes
            .iter()
            .position(|rope| rope.attachments.iter().any(|a| a.actor == index))
            .context("rope detach: attachment unavailable")?;
        self.detach_attachment(id, rope_index, false, false, frame_scale, settings)
    }

    /// The jump-key release: the removal's detach motion, then the ordinary jump entry with the
    /// 24-tick countdown running, which queues motion 24 and forces the rope-jump group.
    #[allow(clippy::too_many_arguments)] // The release reads the keys, clock, installed values and sound sink.
    fn release_player(
        &mut self,
        id: ScriptActorId,
        rope_index: usize,
        up: bool,
        down: bool,
        frame_scale: i32,
        ticks: u32,
        settings: cyrus_assets::script::RopeSettings,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let origin_y = self.spatial(id)?.local.position[1];
        self.detach_attachment(id, rope_index, up, down, frame_scale, settings)?;
        let control = self.actors[index]
            .control
            .as_mut()
            .context("rope release control unavailable")?;
        control.stable_position_valid = false;
        control.fall_origin_y = origin_y;
        control.fall_timer = 0;
        control.sliding_distance = 0;
        control.queued_motion = JumpMotion::ROPE;
        self.player_state.rope.latch = true;
        self.player_state.rope.turn_rate = 0;
        self.player_state.rope.previous_node = None;
        self.request_ordinary_group(id, AnimationGroup::ROPE_JUMP, true, ticks, sounds)?;
        self.actors[index]
            .control
            .as_mut()
            .context("rope release control unavailable")?
            .motion_classification = MotionDirection::FORWARD;
        Ok(())
    }

    /// Puts the player on its link, measures the node's speed and sets the actor's pitch from the
    /// accumulated step angle, as the chain update does for each attachment.
    fn place_player_on_rope(
        &mut self,
        id: ScriptActorId,
        rope_index: usize,
        data: &Animations,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let rope = &mut self.ropes[rope_index];
        rope.clamp_nodes();
        let node = rope
            .attachments
            .iter()
            .find(|a| a.actor == index)
            .map(|a| a.node)
            .context("rope placement: attachment unavailable")?;
        let chain = rope.chain();
        let pose = chain
            .get(usize::try_from(node)?)
            .context("rope placement: node outside the chain")?;
        let engine = to_engine(pose.position);
        let speed = self
            .player_state
            .rope
            .previous_node
            .map_or(0.0, |previous| (distance(engine, previous) * 256.0).round());
        self.player_state.rope.previous_node = Some(engine);
        let rope = &mut self.ropes[rope_index];
        if let Some(attachment) = rope.attachments.iter_mut().find(|a| a.actor == index) {
            let signed = speed as i32;
            attachment.motion = if rope.direction == 0 { -signed } else { signed };
            attachment.node = node;
        }
        let accumulated = rope.step * (node - 1).max(0);
        let heading = self.spatial(id)?.local.angles[1];
        let close = heading_difference(heading, self.ropes[rope_index].heading).abs() < 0x10;
        let pitch = if close {
            wrap(accumulated >> 8)
        } else {
            wrap(-(accumulated >> 8))
        };
        let mut position = engine.map(|value| (value * 256.0).round() as i32);
        // The hand sits on the node: the player moves by the grip vertex of the `anim_rope_panic` pose,
        // negated and rotated by its own orientation (heading, rope pitch, no roll).
        if let Some(grip) = self.group_hand_vertex(id, data, AnimationGroup::ROPE_PANIC)? {
            let offset =
                cyrus_world::transform::Matrix::orientation([pitch as u16, heading as u16, 0])
                    .transform([0, grip[1].wrapping_neg(), grip[2].wrapping_neg()])?;
            for axis in 0..3 {
                position[axis] = position[axis].wrapping_add(offset[axis]);
            }
        }
        let preserve_height = self.actors[index]
            .animation
            .as_ref()
            .map(|animation| {
                animation
                    .playback
                    .frame_wait_state()
                    .map(|(_, _, progress)| {
                        animation.playback.current_group() == Some(AnimationGroup::ROPE_GRAB)
                            && progress < 3
                    })
            })
            .transpose()?
            .unwrap_or(false);
        if preserve_height {
            position[1] = self.spatial(id)?.local.position[1];
        }
        let spatial = self
            .spatial
            .as_mut()
            .context("rope placement spatial state unavailable")?
            .actor_mut(index)?;
        spatial.local.position = position;
        spatial.previous_local_position = position;
        spatial.local.angles[0] = pitch;
        spatial.local.angles[2] = 0;
        self.refresh_transform(id)
    }
}

/// The group the selected player's ordinary update requests while attached with the view key up:
/// 83 for Down, otherwise 82 for Up (preservation "Rope control while attached").
fn ordinary_climb_group(up: bool, down: bool, look: bool) -> Option<AnimationGroup> {
    match (look, down, up) {
        (true, ..) => None,
        (false, true, _) => Some(AnimationGroup::ROPE_DOWN),
        (false, false, true) => Some(AnimationGroup::ROPE_UP),
        _ => None,
    }
}

/// Whether the climb-up helper requests `anim_rope_up`: always when another group is current, and again
/// for the current group only while its exit marker is clear (preservation "Rope control while
/// attached"). Climb down requests `anim_rope_down` every update.
fn repeats_climb_up_request(current: Option<AnimationGroup>, exit_reached: bool) -> bool {
    current != Some(AnimationGroup::ROPE_UP) || !exit_reached
}

/// The group a hanging player is promoted to, if any; see `promote_hanging_group`.
fn hanging_group(
    pending: Option<AnimationGroup>,
    direction: u8,
    pitch: u16,
) -> Option<AnimationGroup> {
    if pending.is_some_and(|group| group != AnimationGroup::ROPE_PANIC) {
        None
    } else if direction != 0 {
        Some(AnimationGroup::ROPE_SWING_FORWARD)
    } else if pitch != 0 {
        Some(AnimationGroup::ROPE_SWING_BACK)
    } else {
        None
    }
}

/// The detach motion word (preservation SOUP.md, "Rope attachment removal"): a quiet rope
/// (amplitude below 6 and node speed below `frame scale * 0x1800 >> 8`) releases at zero, or at
/// `+-jump_add` for a held Up or Down; otherwise the rope's direction byte, already flipped for
/// a turned actor, gives `jump_add + |motion| * 256 / frame scale` when one and its negation
/// when zero.
fn detach_word(
    jump_add: i32,
    motion: i32,
    frame_scale: i32,
    amplitude: i32,
    direction: u8,
    [up, down]: [bool; 2],
) -> i32 {
    let motion = i64::from(motion).abs();
    let scale = i64::from(frame_scale.max(1));
    if amplitude < 6 && motion < (scale * 0x1800) >> 8 {
        return if up {
            jump_add
        } else if down {
            -jump_add
        } else {
            0
        };
    }
    let extra = i32::try_from((motion << 8) / scale).unwrap_or(i32::MAX);
    let word = jump_add.saturating_add(extra);
    if direction == 1 { word } else { -word }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swinging_rope_detaches_with_the_jump_add_plus_the_node_speed_in_its_direction() {
        // Motion 512 at frame scale 256 adds 512; the jump add is 4608.
        assert_eq!(
            detach_word(4608, 512, 256, 8, 1, [false, false]),
            4608 + 512
        );
        assert_eq!(
            detach_word(4608, -512, 256, 8, 0, [false, false]),
            -4608 - 512
        );
        // A fast node releases swinging even when the amplitude is low, and held keys do not matter.
        assert_eq!(
            detach_word(4608, 0x1800, 256, 0, 0, [true, false]),
            -4608 - 0x1800
        );
    }

    #[test]
    fn a_quiet_rope_detaches_at_zero_or_the_jump_add_of_the_held_vertical_key() {
        assert_eq!(detach_word(4608, 100, 256, 5, 1, [false, false]), 0);
        assert_eq!(detach_word(4608, 100, 256, 5, 1, [true, false]), 4608);
        assert_eq!(detach_word(4608, 100, 256, 5, 1, [false, true]), -4608);
    }

    #[test]
    fn a_hanging_player_is_promoted_by_the_rope_direction_then_its_pitch() {
        assert_eq!(
            hanging_group(None, 1, 0),
            Some(AnimationGroup::ROPE_SWING_FORWARD)
        );
        assert_eq!(
            hanging_group(Some(AnimationGroup::ROPE_PANIC), 1, 0),
            Some(AnimationGroup::ROPE_SWING_FORWARD)
        );
        assert_eq!(
            hanging_group(None, 0, 5),
            Some(AnimationGroup::ROPE_SWING_BACK)
        );
        assert_eq!(hanging_group(None, 0, 0), None);
        assert_eq!(hanging_group(Some(AnimationGroup::ROPE_UP), 1, 5), None);
    }

    #[test]
    fn the_ordinary_update_requests_83_for_down_else_82_for_up_unless_look_is_held() {
        assert_eq!(
            ordinary_climb_group(false, true, false),
            Some(AnimationGroup::ROPE_DOWN)
        );
        assert_eq!(
            ordinary_climb_group(true, true, false),
            Some(AnimationGroup::ROPE_DOWN)
        );
        assert_eq!(
            ordinary_climb_group(true, false, false),
            Some(AnimationGroup::ROPE_UP)
        );
        assert_eq!(ordinary_climb_group(false, false, false), None);
        assert_eq!(ordinary_climb_group(true, true, true), None);
    }

    #[test]
    fn climb_up_repeats_its_request_only_before_the_exit_marker() {
        assert!(repeats_climb_up_request(
            Some(AnimationGroup::ROPE_SWING_FORWARD),
            true
        ));
        assert!(repeats_climb_up_request(None, false));
        assert!(repeats_climb_up_request(
            Some(AnimationGroup::ROPE_UP),
            false
        ));
        assert!(!repeats_climb_up_request(
            Some(AnimationGroup::ROPE_UP),
            true
        ));
    }

    #[test]
    fn a_rope_heading_matches_either_end_of_its_line() {
        assert_eq!(rope_heading_difference(0, 5), -5);
        assert_eq!(rope_heading_difference(0, HALF_TURN + 5), -5);
        assert!(rope_heading_difference(0, 0x200).abs() == 0x200);
    }

    #[test]
    fn exported_positions_map_back_to_the_engine_frame() {
        // World 24's player stands at engine map units (2174, -64, 2067).
        let engine = to_engine([-108.7, 3.2, -3173.45]);
        assert!((engine[0] - 2174.0).abs() < 1e-2);
        assert!((engine[1] + 64.0).abs() < 1e-2);
        assert!((engine[2] - 2067.0).abs() < 1e-1);
    }
}
