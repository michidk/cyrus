//! Retained rope preparation and per-update rope motion.
use super::*;

impl ScriptWorld {
    /// Build the world's ropes from the exported `MPRP` records. Only the shipped link models
    /// (`ROPELINK`, `CHAINLNK`, both 0.8 world units tall) are supported; another model, or more
    /// than 255 ropes, is a contextual error. A cache without the records has no ropes.
    pub fn prepare_ropes(&mut self, data: &Animations) -> Result<()> {
        anyhow::ensure!(
            self.ropes.is_empty(),
            "world {} ropes already prepared",
            self.world
        );
        let Some(records) = data.metadata["ropes"].as_array() else {
            return Ok(());
        };
        let load = self
            .updates
            .ropes_load
            .context("world rope preparation requires SYSTEM.INI [system] ropes_load")?;
        if !load {
            return Ok(());
        }
        anyhow::ensure!(
            records.len() <= cyrus_game::rope::MAX_ROPES,
            "world {}: {} ropes exceed the engine's {}",
            self.world,
            records.len(),
            cyrus_game::rope::MAX_ROPES
        );
        for (index, value) in records.iter().enumerate() {
            let record = cyrus_game::rope::RopeRecord::from_metadata(value)
                .with_context(|| format!("world {} rope {index}", self.world))?;
            let model = value["rope_model"].as_str().unwrap_or_default();
            anyhow::ensure!(
                ["ROPELINK", "CHAINLNK"]
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(model.trim_end_matches(".3D"))),
                "world {} rope {index}: link model {model:?} has no recovered height",
                self.world
            );
            self.ropes.push(cyrus_game::rope::Rope::new(&record, 0.8));
        }
        Ok(())
    }

    /// The world's ropes, in construction order (the engine lists the newest first).
    pub fn ropes(&self) -> &[cyrus_game::rope::Rope] {
        &self.ropes
    }

    /// One rope-system step: publish incoming geometry, service amplitude (playing swing sounds
    /// at the base, owned by the first attached actor), then advance swing and attachment climbs.
    pub(in crate::script) fn update_ropes(
        &mut self,
        frame_scale: i32,
        ticks: i32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let view = self
            .actor_lists
            .as_ref()
            .and_then(|lists| lists.rope_view());
        for rope_index in 0..self.ropes.len() {
            let rope = &mut self.ropes[rope_index];
            if !Self::rope_in_retained_window(rope, view) {
                continue;
            }
            rope.clamp_nodes();
            rope.publish_geometry();
            let sum = rope.step_sum();
            let owner = rope.attachments.first().map(|attachment| attachment.actor);
            let base = rope.position;
            if let (Some(sound), Some(owner)) = (rope.amplitude_service(sum), owner) {
                let engine = cyrus_game::rope::engine_position(base);
                sounds(
                    self.id(owner)?,
                    super::super::ScriptSound::Positional {
                        effect: sound.effect,
                        volume: 0,
                        rate_offset_hz: 0,
                        position: engine.map(|value| (value * 256.0).round() as i32),
                        start_index: Some(6),
                    },
                )?;
            }
        }
        let actors = &self.actors;
        for rope in &mut self.ropes {
            if !Self::rope_in_retained_window(rope, view) {
                continue;
            }
            rope.update(
                frame_scale,
                ticks,
                |actor| {
                    actors
                        .get(actor)
                        .and_then(|actor| actor.animation.as_ref())
                        .and_then(|animation| animation.playback.current_group())
                        .map_or(0, i32::from)
                },
                // Only the selected player computes the limit; other attachments step freely.
                |rope, actor, node| match rope.down_limit {
                    Some((owner, limit)) if owner == actor => limit,
                    _ => node,
                },
            );
        }
        Ok(())
    }
}
