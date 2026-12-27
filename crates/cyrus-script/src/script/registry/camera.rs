//! Live session camera services: first pose establishment and one atomic update.
use super::{ScriptActorId, ScriptWorld};
use crate::script::LivingState;
use crate::script::ScriptControl;
use crate::script::camera::{
    CameraGeometry, CameraHitSelection, CameraPose, CameraUpdateInputs, CameraUpdateSettings,
    GlidePlayer,
};
use anyhow::{Context, Result};
use cyrus_soup::Attribute;

/// The camera of one world: the live session, the installed settings it reloads from, and the
/// transient input state that steers it.
#[derive(Default)]
pub(super) struct WorldCamera {
    /// Camera session owned by the CAMERA instance; absent when the world has no
    /// selected player or CAMERA actor.
    pub(super) state: Option<crate::script::camera::CameraState>,
    /// Installed render-camera glide factors.
    pub(super) glide: crate::script::camera::GlideSettings,
    /// Installed shared camera limits.
    pub(super) limits: cyrus_assets::script::CameraLimits,
    /// Installed `[camera]` values, kept to reload record zero on a camera reset.
    pub(super) settings: cyrus_assets::script::CameraSettings,
    /// The state word of the `yeahbaby` Insert step: set when the camera limiter was suspended on
    /// the first held update, cleared when it is restored on release.
    pub(super) insert_flag: bool,
    /// Modern mouse camera: the heading the follow camera reads for the selected player in
    /// place of its own. Transient, never saved.
    pub(super) follow_heading: Option<u16>,
}

// Static-rope records bind their orientation to installed aim vectors instead of the player.
fn camera_aim(
    settings: &cyrus_assets::script::CameraSettings,
    slot: u8,
    angles: [u16; 3],
) -> [u16; 3] {
    match slot {
        6 | 7 => settings.static_rope_aim[usize::from(slot - 6)]
            .map(|angle| cyrus_world::heading::wrap(angle as u16)),
        _ => angles,
    }
}

fn rope_camera_slot(maximum: i32, threshold: i32, node: i32, links: usize) -> Result<u8> {
    let node = usize::try_from(node).context("rope camera: negative attachment link")?;
    anyhow::ensure!(
        node < links,
        "rope camera: attachment link {node} outside {links} links"
    );
    Ok(if maximum >= threshold {
        5
    } else if node < links * 2 / 3 {
        6
    } else {
        7
    })
}

fn wrapped_angles(angles: [i32; 3]) -> Result<[u16; 3]> {
    anyhow::ensure!(
        angles.iter().all(|angle| (0..2048).contains(angle)),
        "camera pose angles {angles:?} outside the wrapped range"
    );
    Ok(angles.map(|angle| angle as u16))
}

impl ScriptWorld {
    /// The position and angles the camera reads from an actor it binds or targets: the composed
    /// pose of an attached actor (nonzero slave attribute) and the local pose otherwise.
    /// **Inferred**: the original binds the camera's pose reads to a second pose set when the
    /// slave attribute is nonzero, which preservation's attached position maps to; an attached
    /// actor whose pose no family refresh has composed fails instead of falling back to local.
    pub(super) fn camera_binding_pose(&self, index: usize) -> Result<([i32; 3], [u16; 3])> {
        let spatial = self
            .spatial
            .as_ref()
            .context("camera spatial state not prepared")?
            .actor(index)?;
        let pose = if self.actors[index].attributes[Attribute::Slave] != 0 {
            spatial
                .effective
                .context("attached actor's pose requires an explicit family refresh")?
        } else {
            spatial.local
        };
        Ok((pose.position, pose.wrapped_angles()))
    }

    /// Read the vector binding reconstructed by original loading, or the ordinary
    /// actor-selected binding installed by a camera native.
    pub(super) fn camera_record_pose(
        &self,
        record: &super::super::camera::CameraRecord,
    ) -> Result<([i32; 3], [u16; 3])> {
        let index = self.resolve(record.actor)?;
        if record.binding == super::super::camera::CameraBinding::LocalPose {
            let pose = self
                .spatial
                .as_ref()
                .context("original camera spatial owner absent")?
                .actor(index)?
                .local;
            Ok((pose.position, pose.wrapped_angles()))
        } else {
            self.camera_follow_pose(index)
        }
    }

    /// The pose the follow camera places itself from: [`Self::camera_binding_pose`], with the
    /// Modern mouse camera's heading for the selected player.
    pub(super) fn camera_follow_pose(&self, index: usize) -> Result<([i32; 3], [u16; 3])> {
        let (position, mut angles) = self.camera_binding_pose(index)?;
        if let Some(heading) = self.camera.follow_heading
            && self.selected_player_index() == Some(index)
        {
            angles[1] = heading;
        }
        Ok((position, angles))
    }

    /// Modern mouse camera: turn the follow camera's heading by `turn` 1/2048 turns, starting
    /// from the selected player's heading once it has a pose. `None` returns the camera to the
    /// player's heading.
    pub fn turn_follow_camera(&mut self, turn: Option<i32>) {
        let start = || {
            let index = self.selected_player_index()?;
            Some(self.camera_binding_pose(index).ok()?.1[1])
        };
        self.camera.follow_heading = turn.and_then(|turn| {
            let heading = self.camera.follow_heading.or_else(start)?;
            Some(cyrus_world::heading::wrap(
                heading.wrapping_add(turn as u16),
            ))
        });
    }

    /// The `cameraController` native, the CAMERA actor's per-update hook: one pose update for the
    /// selected record's bound actor through `service`, then the logical camera actors take the
    /// published positions. Nothing changes when the update fails.
    pub(super) fn run_camera_controller(
        &mut self,
        service: &dyn crate::script::camera::CameraUpdateService,
        inputs: super::ScriptInputs<'_>,
    ) -> Result<()> {
        let camera = self
            .camera
            .state
            .as_ref()
            .with_context(|| format!("world {}: camera session unavailable", self.world))?;
        let mut state = camera.clone();
        // Automatic reselection precedes the pose update unless a scripted camera or the
        // selected record's 0x20 bit holds the slot.
        if !state.reselection_inhibited() {
            state.select(self.automatic_camera_slot(inputs)?)?;
        }
        let (position, angles) = self.camera_record_pose(&state.records[state.selected.index()])?;
        let angles = camera_aim(&self.camera.settings, state.selected.index() as u8, angles);
        let updated = service.update(&mut state, position, angles);
        let published = service.take_published();
        updated?;
        self.apply_camera_publication(published)?;
        self.camera.state = Some(state);
        if let Some(driver) = inputs.services.ambient_sound {
            self.publish_sound_listener(driver);
        }
        Ok(())
    }

    /// The slot the ordinary camera update chooses for the selected player: 3 while it holds a
    /// weapon, 4 while it hangs (`HANGING`), 5 on a swinging rope, otherwise the
    /// default slot zero. Static ropes select the upper or lower fixed-aim record from the
    /// installed threshold and held link. The shared debug word is zero; free-look is not modelled.
    fn automatic_camera_slot(&self, inputs: super::ScriptInputs<'_>) -> Result<u8> {
        let index = self
            .selected_player_index()
            .context("automatic camera slot: selected player unavailable")?;
        let actor = &self.actors[index];
        let control = actor
            .control
            .as_ref()
            .context("automatic camera slot: selected player control unavailable")?;
        let (holding, _, _) = super::super::activation::weapon_predicates(
            control.living_state,
            Some(super::super::ActivationAnimation {
                group: actor
                    .animation
                    .as_ref()
                    .and_then(|animation| animation.playback.current_group()),
            }),
            control.combat_death_default.is_some(),
            control.weapon_drawn,
            actor.attributes[Attribute::HoldingWeapon],
            inputs
                .hud
                .map(|hud| hud.inventory_ready())
                .transpose()?
                .unwrap_or(false),
            inputs.shell_execution.unwrap_or(false),
        );
        if holding {
            return Ok(3);
        }
        if control.living_state == LivingState::HANGING {
            return Ok(4);
        }
        if control.rope_attached {
            let (rope, attachment) = self
                .ropes
                .iter()
                .find_map(|rope| {
                    rope.attachments
                        .iter()
                        .find(|attachment| attachment.actor == index)
                        .map(|attachment| (rope, attachment))
                })
                .context("automatic camera slot: selected player's rope attachment unavailable")?;
            return rope_camera_slot(
                rope.maximum,
                self.camera.settings.static_rope_threshold,
                attachment.node,
                rope.links,
            );
        }
        Ok(0)
    }

    /// Give the logical camera actors the positions a pose update published.
    pub(super) fn apply_camera_publication(
        &mut self,
        published: Vec<(ScriptActorId, [i32; 3])>,
    ) -> Result<()> {
        for (id, position) in published {
            let index = self.resolve(id)?;
            let spatial = self
                .spatial
                .as_mut()
                .context("camera publication: spatial state not prepared")?
                .actor_mut(index)?;
            spatial.local.position = position;
            if let Some(effective) = &mut spatial.effective {
                effective.position = position;
            }
        }
        Ok(())
    }

    /// `XResetCamera` for the selected player `player`: reload record zero's defaults, select it,
    /// zero the scripted-camera words, recompute the first published pose through `service` as
    /// setup does (limiter bypassed, current and previous equal), clear the player's and the
    /// camera actor's tasks, and rebuild the player's matrix with its retained angles set to the
    /// current ones. The new camera state is built first, so a camera-service failure changes
    /// nothing. Task cancellation also releases script, hook, task, object and combat inhibition,
    /// preserving the other control bits and the actor's motion state.
    pub(super) fn reset_camera_session(
        &mut self,
        player: usize,
        service: &dyn crate::script::camera::CameraUpdateService,
    ) -> Result<()> {
        let camera = self
            .camera
            .state
            .as_ref()
            .with_context(|| format!("world {}: camera session unavailable", self.world))?;
        let camera_actor = self.resolve(camera.camera_actor)?;
        let (position, angles) = self.camera_follow_pose(player)?;
        let mut state = camera.clone();
        state.reload_player_defaults(
            &self.camera.settings,
            self.id(player)?,
            self.actors[player].attributes[Attribute::PlayerType],
        )?;
        state.scripted_active = 0;
        state.scripted_nesting = 0;
        let candidate = state.records[0].clone().candidate(position, angles)?;
        let first = CameraPose {
            position: candidate,
            angles: [0; 3],
        };
        state.current = first;
        state.previous = first;
        state.records[0]
            .flags
            .insert(crate::script::camera::CameraFlags::UNLIMITED_MOVEMENT);
        service.update(&mut state, position, angles)?;
        state.records[0]
            .flags
            .remove(crate::script::camera::CameraFlags::UNLIMITED_MOVEMENT);
        state.previous = state.current;
        state.reset_render();
        for index in [player, camera_actor] {
            self.cancel_actor_tasks(index)?;
            if let Some(control) = self.actors[index].control.as_mut() {
                control.script_control.remove(ScriptControl::KNOWN_MASKS);
            }
        }
        let actor = self
            .spatial
            .as_mut()
            .context("camera reset: spatial state not prepared")?
            .actor_mut(player)?;
        actor.reset_rotation([false; 3])?;
        actor.initial_angles = actor.local.angles;
        self.camera.state = Some(state);
        Ok(())
    }

    /// Clear all six task slots of another actor, as `KillMyTasks` does for its receiver.
    fn cancel_actor_tasks(&mut self, index: usize) -> Result<()> {
        let actor = &mut self.actors[index];
        match actor.runtime.as_mut() {
            Some(runtime) => runtime.cancel_tasks_with(|token| actor.tasks.cancel(token)),
            None if actor.unavailable.is_some() => Ok(()),
            None => anyhow::bail!(
                "world {} instance {index}: script runtime is active, its tasks cannot be cleared",
                self.world
            ),
        }
    }

    /// Establish the camera's first published pose. Setup computes it with one pose pass
    /// that omits movement limiting; the caller supplies that pose. Both history poses
    /// start equal, and the CAMERA actor's spatial state is created once.
    pub fn initialize_camera_pose(&mut self, pose: CameraPose) -> Result<()> {
        self.set_camera_pose(pose, false)
    }

    /// Camera setup for a world entered again from its saved state: the CAMERA actor already has
    /// a pose, and setup runs on every world entry and replaces it.
    pub(super) fn replace_camera_pose(&mut self, pose: CameraPose) -> Result<()> {
        self.set_camera_pose(pose, true)
    }

    fn set_camera_pose(&mut self, pose: CameraPose, replace: bool) -> Result<()> {
        let camera = self
            .camera
            .state
            .as_ref()
            .with_context(|| format!("world {}: camera session unavailable", self.world))?;
        // Camera setup can publish its logical actor before the selected player has
        // spatial state (some host stages initialize the actor records in separate
        // passes).  Seed the native history when that live pose is available, but
        // keep setup admission independent of this optional retained-state detail.
        let bound_position = self
            .resolve(camera.records[camera.selected.index()].actor)
            .ok()
            .and_then(|bound| {
                self.camera_binding_pose(bound)
                    .ok()
                    .map(|(position, _)| position)
            });
        let index = self.resolve(camera.camera_actor)?;
        let angles = wrapped_angles(pose.angles)?;
        self.spatial
            .as_mut()
            .context("spatial state not prepared")?
            .place_player(index, &self.actors[index], pose.position, angles, replace)
            .with_context(|| {
                format!(
                    "world {} camera actor {index}: pose initialization",
                    self.world
                )
            })?;
        let camera = self.camera.state.as_mut().expect("checked above");
        // Setup leaves the selected record's history at the bound actor's current
        // position.  The first pose update may rewrite it after correction, but a
        // session snapshot taken between those stages must still carry the native
        // initial history rather than the zeroed construction placeholder.
        if let Some(bound_position) = bound_position {
            camera.records[camera.selected.index()].bound_position_history = bound_position;
        }
        camera.current = pose;
        camera.previous = pose;
        camera.reset_render();
        Ok(())
    }

    /// The render camera's per-frame step: glide to the published pose or cut to it. The caller
    /// supplies the selected player's weapon and rope state, whether the frame is a normal
    /// main-loop frame, and the terrain correction for a gliding position (Q8 units, in place).
    /// See `CameraState::present`; a failed correction leaves the camera untouched.
    pub fn present_camera(
        &mut self,
        player: GlidePlayer,
        in_frame: bool,
        terrain: &mut dyn FnMut(&mut [i32; 3]) -> Result<()>,
    ) -> Result<()> {
        let camera = self
            .camera
            .state
            .as_mut()
            .with_context(|| format!("world {}: camera session unavailable", self.world))?;
        camera.present(&self.camera.glide, &player, in_frame, terrain)
    }

    /// Run one camera update for the selected record's bound actor and publish it: the
    /// session state, the hit history and both logical actor positions change together.
    /// Every identity and pose is validated before any state changes, and a geometry or
    /// correction error leaves the world and `hits` untouched.
    /// An attached bound actor binds through its composed pose (see `camera_binding_pose`).
    pub fn update_camera(
        &mut self,
        hits: &mut CameraHitSelection,
        settings: &CameraUpdateSettings,
        geometry: &mut impl CameraGeometry,
    ) -> Result<CameraPose> {
        let context = |what: &str| format!("world {} camera update: {what}", self.world);
        let camera = self
            .camera
            .state
            .as_ref()
            .with_context(|| context("session unavailable"))?;
        let (bound_position, bound_angles) = self
            .camera_record_pose(&camera.records[camera.selected.index()])
            .with_context(|| context("bound actor pose"))?;
        let bound_angles = camera_aim(
            &self.camera.settings,
            camera.selected.index() as u8,
            bound_angles,
        );
        let spatial = self
            .spatial
            .as_ref()
            .with_context(|| context("spatial state not prepared"))?;
        for id in [camera.camera_actor, camera.alternate_actor] {
            let id: ScriptActorId = id;
            spatial
                .actor(self.resolve(id)?)
                .with_context(|| context("published camera actor pose"))?;
        }
        let update = camera.prepare_pose(
            hits,
            &CameraUpdateInputs {
                bound_position,
                bound_angles,
                movement: settings.movement,
                body_radius: settings.body_radius,
                body_clearance: settings.body_clearance,
                terrain_enabled: settings.terrain_enabled,
            },
            geometry,
        )?;
        let spatial = self.spatial.as_mut().expect("checked above");
        for (id, position) in update.actor_positions {
            let actor = spatial
                .actor_mut(id.index)
                .expect("published actor pose checked above");
            actor.local.position = position;
            if let Some(effective) = &mut actor.effective {
                effective.position = position;
            }
        }
        let pose = update.state.current;
        *hits = update.hits;
        self.camera.state = Some(update.state);
        Ok(pose)
    }
}

/// Production camera geometry over the loaded scene and the world's live models, built once per
/// update by [`ScriptWorld::scene_camera_geometry`].
///
/// **Inferred** from the original's code, not yet compared by execution: the segment query filters
/// the engine's map list (the static window around the view, then live actors that are not
/// animation-excluded) with its own bounds rules, and the contact query gathers with the shared
/// gatherer at radius 200 excluding the bound actor's model, then queries the camera body (two
/// spheres at the body origin, radii `camera_size` and `camera_scape_size`, identity orientation)
/// without a contact cap or terrain contact. Both use the original's one-sided mode.
pub struct SceneCameraGeometry<'a, T> {
    scene: &'a crate::player::data::PlayerScene,
    view: [i32; 2],
    live: Vec<cyrus_collision::candidates::LiveActor>,
    transients: Vec<cyrus_collision::candidates::TransientModel>,
    poses: std::collections::BTreeMap<usize, cyrus_collision::collision_mesh::ModelPose>,
    limits: cyrus_assets::script::CameraLimits,
    terrain: Option<T>,
}

impl<T> SceneCameraGeometry<'_, T> {
    fn owner(&self, excluded: ScriptActorId) -> Option<cyrus_collision::candidates::ModelInstance> {
        self.live
            .iter()
            .any(|actor| actor.actor == excluded.index)
            .then_some(cyrus_collision::candidates::ModelInstance::Runtime(
                excluded.index,
            ))
    }
}

impl<T: crate::script::camera::CameraTerrainHeights> CameraGeometry for SceneCameraGeometry<'_, T> {
    fn segment(
        &mut self,
        start: [i32; 3],
        end: [i32; 3],
        excluded: ScriptActorId,
    ) -> Result<Vec<cyrus_collision::collision_mesh::IntegerSegmentContact>> {
        let mut models = self.scene.static_collision.window_models(self.view)?;
        // Only static-path live actors carry face geometry; animated actors are sphere-style
        // candidates with no mesh to test (**Inferred** for the original's segment list).
        models.extend(
            self.live
                .iter()
                .filter(|actor| !actor.animation_excluded && actor.static_model_path)
                .filter_map(|actor| actor.model),
        );
        let collected = crate::script::camera::collect_segment_models(
            start,
            end,
            self.limits.obstacle_size.wrapping_shl(8),
            self.owner(excluded),
            &models,
        )?;
        let (start, end) = (start.map(|value| value >> 8), end.map(|value| value >> 8));
        let mut contacts = Vec::new();
        for model in collected {
            for contact in self.scene.static_collision.model_segment_contacts(
                model,
                self.scene.actor_collision.as_ref(),
                &self.poses,
                start,
                end,
                false,
            )? {
                contacts.push(contact.integer()?);
            }
        }
        Ok(contacts)
    }

    fn contacts(&mut self, position: [i32; 3], excluded: ScriptActorId) -> Result<Vec<[i32; 3]>> {
        use bevy::math::{Mat3, Vec3};
        let query = cyrus_collision::candidates::CandidateQuery::without_model(
            position,
            self.owner(excluded),
        );
        let candidates = self.scene.static_collision.runtime_candidates(
            self.view,
            &query,
            &self.live,
            &self.transients,
        )?;
        let spheres = [
            (Vec3::ZERO, self.limits.camera_size as f32),
            (Vec3::ZERO, self.limits.camera_scape_size as f32),
        ];
        let actors = self
            .scene
            .actor_collision
            .as_ref()
            .context("camera contacts: live model collision unavailable (re-export)")?;
        let found = self.scene.static_collision.runtime_residual_body_contacts(
            &candidates,
            actors,
            &self.poses,
            cyrus_collision::collision_world::ResidualBodyQuery {
                probe: cyrus_collision::collision_mesh::BodyProbe {
                    position: position.map(i64::from),
                    rotation: Mat3::IDENTITY,
                    spheres: &spheres,
                    // The original's camera body routine sets the polygon-sidedness flag to one
                    // before its sphere query, so a face more than 4 units behind a sphere centre
                    // is rejected.
                    sidedness: true,
                },
                excluded_candidate_type: None,
            },
        )?;
        Ok(found.into_iter().map(|contact| contact.normal).collect())
    }

    fn terrain_height(&mut self, horizontal: [i32; 2]) -> Result<f32> {
        let terrain = self
            .terrain
            .as_ref()
            .context("camera terrain heights unavailable")?;
        Ok(crate::script::camera::sample_terrain(horizontal, terrain)?.0)
    }
}

impl ScriptWorld {
    /// Gather the live models and stored poses the camera's geometry queries need. `actors` is the
    /// ordinary update order, `view` the map-unit position the engine builds its map list around
    /// (the published camera position), and `terrain` the retained and map heights when terrain
    /// correction is enabled.
    pub fn scene_camera_geometry<'a, T: crate::script::camera::CameraTerrainHeights>(
        &self,
        scene: &'a crate::player::data::PlayerScene,
        view: [i32; 2],
        actors: &[ScriptActorId],
        limits: cyrus_assets::script::CameraLimits,
        terrain: Option<T>,
    ) -> Result<SceneCameraGeometry<'a, T>> {
        anyhow::ensure!(
            scene.world == self.world,
            "world {} camera geometry scene identity mismatch",
            self.world
        );
        let live = self.live_collision_inputs(actors)?;
        let mut poses = std::collections::BTreeMap::new();
        for actor in &live {
            if let Some(record) = self.model_presentation(self.id(actor.actor)?)? {
                poses.insert(actor.actor, record.collision_pose()?);
            }
        }
        let transients = self.transient_collision_models(scene)?;
        for record in &transients {
            if let Some(model) = record.model
                && let cyrus_collision::candidates::ModelInstance::Runtime(key) = model.instance
            {
                poses.insert(key, self.transient_collision_pose(key)?);
            }
        }
        Ok(SceneCameraGeometry {
            scene,
            view,
            live,
            transients,
            poses,
            limits,
            terrain,
        })
    }
}

/// The pose update the location natives run, over the loaded scene: the same geometry and hit
/// history as the per-frame update, behind the shared handle `ScriptInputs::camera_update` takes.
pub struct SceneCameraUpdate<'a, T> {
    geometry: std::cell::RefCell<SceneCameraGeometry<'a, T>>,
    hits: std::cell::RefCell<CameraHitSelection>,
    settings: CameraUpdateSettings,
    published: std::cell::RefCell<Vec<(ScriptActorId, [i32; 3])>>,
}

impl<T> std::fmt::Debug for SceneCameraUpdate<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SceneCameraUpdate")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl<T> SceneCameraUpdate<'_, T> {
    /// The hit history after the updates so far, for the owner to retain between frames.
    pub fn into_hits(self) -> CameraHitSelection {
        self.hits.into_inner()
    }
}

impl<T: crate::script::camera::CameraTerrainHeights> crate::script::camera::CameraUpdateService
    for SceneCameraUpdate<'_, T>
{
    fn update(
        &self,
        state: &mut crate::script::camera::CameraState,
        bound_position: [i32; 3],
        bound_angles: [u16; 3],
    ) -> Result<()> {
        let update = state.prepare_pose(
            &self.hits.borrow(),
            &CameraUpdateInputs {
                bound_position,
                bound_angles,
                movement: self.settings.movement,
                body_radius: self.settings.body_radius,
                body_clearance: self.settings.body_clearance,
                terrain_enabled: self.settings.terrain_enabled,
            },
            &mut *self.geometry.borrow_mut(),
        )?;
        *state = update.state;
        *self.hits.borrow_mut() = update.hits;
        *self.published.borrow_mut() = update.actor_positions.to_vec();
        Ok(())
    }

    fn take_published(&self) -> Vec<(ScriptActorId, [i32; 3])> {
        std::mem::take(&mut *self.published.borrow_mut())
    }
}

impl ScriptWorld {
    /// Build the pose update the location natives need for one scheduler pass.
    #[allow(clippy::too_many_arguments)] // The scene, view, actor order, limits, settings, terrain and hit history are independent owners' inputs.
    pub fn scene_camera_update<'a, T: crate::script::camera::CameraTerrainHeights>(
        &self,
        scene: &'a crate::player::data::PlayerScene,
        view: [i32; 2],
        actors: &[ScriptActorId],
        limits: cyrus_assets::script::CameraLimits,
        settings: CameraUpdateSettings,
        terrain: Option<T>,
        hits: CameraHitSelection,
    ) -> Result<SceneCameraUpdate<'a, T>> {
        Ok(SceneCameraUpdate {
            geometry: std::cell::RefCell::new(
                self.scene_camera_geometry(scene, view, actors, limits, terrain)?,
            ),
            hits: std::cell::RefCell::new(hits),
            settings,
            published: Default::default(),
        })
    }

    /// One frame of the camera: the pose update (publishing the logical camera actors), then the
    /// render step. The terrain stage the glide runs uses the same geometry and clearance.
    #[cfg(feature = "test-support")]
    pub fn advance_camera_frame(
        &mut self,
        hits: &mut CameraHitSelection,
        settings: &CameraUpdateSettings,
        geometry: &mut impl CameraGeometry,
        player: GlidePlayer,
        in_frame: bool,
    ) -> Result<CameraPose> {
        let pose = self.update_camera(hits, settings, geometry)?;
        self.present_camera(player, in_frame, &mut |position| {
            if settings.terrain_enabled {
                crate::script::camera::correct_terrain(
                    position,
                    geometry,
                    settings.body_clearance,
                )?;
            }
            Ok(())
        })?;
        Ok(pose)
    }
}

#[cfg(test)]
mod static_rope_tests {
    use super::*;
    use crate::script::camera::{CameraSettings, CameraState};

    #[test]
    fn static_rope_listener_uses_the_installed_aim_instead_of_player_orientation() {
        let settings = CameraSettings {
            offset_pos: [0, -14000, 0],
            min_distance: 120,
            max_vel: 8000,
            static_rope_threshold: 5,
            static_rope_aim: [[-512, 0, 0], [512, 0, 0]],
            ..Default::default()
        };
        let actor = ScriptActorId {
            generation: 1,
            index: 0,
        };
        let mut camera = CameraState::new(&settings, actor, actor, 0).unwrap();
        let slot = rope_camera_slot(1, settings.static_rope_threshold, 35, 80).unwrap();
        assert_eq!(slot, 6);
        camera.select(slot).unwrap();
        let record = &mut camera.records[usize::from(slot)];
        record.angle_offset = [96, 128, 0];
        record.distance = 300;
        let player = [8642560, -459888, 7436992];
        let listener = record
            .candidate(player, camera_aim(&settings, slot, [0, 0, 0]))
            .unwrap();
        // Original published position, within one map unit of the settled camera correction.
        let expected = [8651091, -533381, 7471589];
        for (actual, expected) in listener.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 256, "listener {listener:?}");
        }
        let wrong = record.candidate(player, [0, 0, 0]).unwrap();
        assert_ne!(
            wrong, listener,
            "player orientation must not replace the fixed aim"
        );
    }

    #[test]
    fn rope_camera_selection_uses_maximum_amplitude_and_held_link() {
        assert_eq!(rope_camera_slot(4, 5, 3, 9).unwrap(), 6);
        assert_eq!(rope_camera_slot(4, 5, 6, 9).unwrap(), 7);
        assert_eq!(rope_camera_slot(5, 5, 3, 9).unwrap(), 5);
        assert_eq!(rope_camera_slot(6, 5, 8, 9).unwrap(), 5);
        assert!(rope_camera_slot(1, 5, -1, 9).is_err());
        assert!(rope_camera_slot(1, 5, 9, 9).is_err());
    }
}
