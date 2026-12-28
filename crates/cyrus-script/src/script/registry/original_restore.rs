//! Original-save state applied to an initialized candidate world.
use super::*;

impl ScriptWorld {
    /// Apply validated original-save scalar state to an off-live initialized world.
    /// The caller discards the candidate on error; continuations are not restored.
    #[cfg(feature = "original-save-import")]
    pub(in crate::script) fn restore_original_player(
        &mut self,
        position: [i32; 3],
        heading: u16,
        health: u8,
        flags: super::super::GlobalFlagsSnapshot,
    ) -> Result<()> {
        let player = self
            .selected_player()
            .context("original save: selected player unavailable")?;
        anyhow::ensure!(
            matches!(self.actors[player.index].source, ScriptActorSource::Player),
            "original save: native selected player is transformed; base player required"
        );
        let spatial = self
            .spatial(player)
            .context("original save: player spatial state unavailable")?;
        anyhow::ensure!(
            spatial.parent.is_none() && spatial.link.is_none(),
            "original save: native linked-player coordinate continuation is unsupported"
        );
        self.restore_flags(flags)?;
        self.place_selected_player(position, heading)?;
        self.set_model_support(player, super::super::ModelSupportOwners::default())?;
        let index = self.resolve(player)?;
        self.actors[index].attributes[Attribute::Health] = health;
        self.globals.selected_health = Some(super::super::SelectedHealthState::initialized(health));
        Ok(())
    }

    #[cfg(feature = "original-save-import")]
    pub(in crate::script) fn restore_original_animations(
        &mut self,
        saved: &[super::super::original_save::OriginalActorPlayback],
        data: &Animations,
    ) -> Result<()> {
        use cyrus_world::animation::OriginalPlaybackRestore;
        for record in saved {
            let id = if let Some(identity) = record.identity {
                let mut matches = self
                    .actors
                    .iter()
                    .enumerate()
                    .filter(|(_, actor)| actor.runtime_identifier == Some(identity));
                let Some((index, _)) = matches.next() else {
                    log::warn!(
                        "original save world {} actor {identity}: animation owner absent; native baseline retained",
                        self.world
                    );
                    continue;
                };
                anyhow::ensure!(
                    matches.next().is_none(),
                    "original save world {} actor {identity}: ambiguous animation owner",
                    self.world
                );
                self.id(index)?
            } else {
                self.selected_player()
                    .context("original animation import: player missing")?
            };
            let index = self.resolve(id)?;
            if record.model_frame != record.last_model_frame
                || record.model_handle != record.last_model_handle
            {
                log::warn!(
                    "original save world {} actor {}: distinct last model/frame binding unsupported; native baseline retained",
                    self.world,
                    self.actors[index].name()
                );
                continue;
            }
            if self.actors[index].animation.is_none() {
                self.bind_animation(id, data, record.default)?;
            }
            let animation = self.actors[index]
                .animation
                .as_mut()
                .context("original animation import: animation not bound")?;
            let result = animation.playback.restore_original(&record.playback)?;
            let OriginalPlaybackRestore::Restored { frame } = result else {
                log::warn!(
                    "original save world {} actor {}: selected pose outside ShowFrame unsupported; native baseline retained",
                    self.world,
                    self.actors[index].name()
                );
                continue;
            };
            if let Some(reference) = frame {
                let resolved = match self.actors[index].source {
                    ScriptActorSource::Map(_) => data.resolve_map_frame(index, reference)?,
                    _ => data.resolve_frame(self.actors[index].name(), reference)?,
                };
                anyhow::ensure!(
                    i32::try_from(resolved.frame)? == i32::from(record.model_frame),
                    "original save world {} actor {}: saved model frame {} differs from installed animation selection {}",
                    self.world,
                    self.actors[index].name(),
                    record.model_frame,
                    resolved.frame
                );
            } else {
                anyhow::ensure!(
                    record.model_frame == -1,
                    "original save world {} actor {}: retained pose without a ShowFrame binding is unsupported",
                    self.world,
                    self.actors[index].name()
                );
            }
            // Ordinary living-default selection reads the actor attribute each update,
            // independently of the playback record's stored default. Restore both so
            // its first selection does not replace imported playback with the baseline.
            if let Some(group) = record.panic_group {
                self.actors[index].attributes[Attribute::PanicGroup] = group;
            }
            let animation = self.actors[index]
                .animation
                .as_mut()
                .context("original animation import: animation not bound")?;
            animation.playback.set_stored_default(record.default);
            animation.playback.set_last_frame(frame);
            animation.frame = frame;
        }
        Ok(())
    }

    /// Restore an unanimated support owner before publishing an imported candidate.
    #[cfg(feature = "original-save-import")]
    pub(in crate::script) fn restore_original_support(
        &mut self,
        saved: super::super::original_save::OriginalSupport,
    ) -> Result<()> {
        let mut matches = self
            .actors
            .iter()
            .enumerate()
            .filter(|(_, actor)| actor.runtime_identifier == Some(saved.identity));
        let (index, actor) = matches
            .next()
            .context("original save support: initialized actor missing")?;
        anyhow::ensure!(
            matches.next().is_none(),
            "original save support: ambiguous initialized actor {}",
            saved.identity
        );
        let normalize = |name: &str| name.trim_end_matches(".3").to_ascii_uppercase();
        anyhow::ensure!(
            actor
                .model
                .static_model
                .as_deref()
                .is_some_and(|name| normalize(name) == normalize(&saved.model))
                && actor.model.static_radius.is_some(),
            "original save support {}: initialized static model does not match {}",
            saved.identity,
            saved.model
        );
        anyhow::ensure!(
            actor.native_hook.is_none(),
            "original save support {}: native hook unsupported",
            saved.identity
        );
        let actor = &mut self.actors[index];
        if let Some(runtime) = actor.runtime.as_mut() {
            runtime.discard_execution_with(|token| actor.tasks.cancel(token))?;
        }
        let id = self.id(index)?;
        let spatial = self.spatial(id)?;
        anyhow::ensure!(
            spatial.parent.is_none() && spatial.link.is_none(),
            "original save support {}: native attachment unsupported",
            saved.identity
        );
        let spatial = self
            .spatial
            .as_mut()
            .context("original save support: spatial state missing")?
            .actor_mut(index)?;
        spatial.relocate(saved.position, (saved.angles[1] & 2047) as u16);
        spatial.local.angles = saved.angles;
        spatial.local.matrix = cyrus_world::transform::Matrix::orientation(
            saved.angles.map(|angle| (angle & 2047) as u16),
        );
        spatial.angle_history = saved.angles;
        spatial.effective = Some(spatial.local);
        spatial.previous_effective_position = Some(saved.position);
        spatial.previous_effective_angles = Some(saved.angles);
        let pose = spatial.local;
        self.actors[index].attributes = saved.attributes.into();
        self.actors[index].model.show_static(pose);
        self.map_updates.register(index)?;
        let player = self
            .selected_player()
            .context("original save support: player missing")?;
        self.flush_map_updates(self.spatial(player)?.local.position, false)?;
        self.set_model_support(
            player,
            super::super::ModelSupportOwners {
                actor: Some(id),
                static_placement: None,
            },
        )?;
        Ok(())
    }
}
