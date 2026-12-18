//! Session checkpoints, world admission, retirement and new-game reset.
use super::*;

impl Default for ScriptActors {
    fn default() -> Self {
        Self {
            world_loop_outcome: None,
            current: None,
            visited: BTreeMap::new(),
            discard_current_on_release: false,
            retained_flags: None,
            retained_health: None,
            restored_generation: None,
            generation: 0,
            requested: None,
            globals: super::super::GameplayGlobals::new_session(),
            error: None,
        }
    }
}
impl ScriptActors {
    /// Whether the active world is a published saved continuation, rather than a
    /// fresh world that still needs its initial ordinary updates. Diagnostic update
    /// counters restart at zero on load and cannot distinguish those two cases.
    pub fn current_is_restored(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|world| self.restored_generation == Some(world.generation()))
    }

    /// Restore a no-world checkpoint after rejected preliminary world entry.
    /// Preserve the generation high-water mark so retired actor bindings cannot
    /// alias the next world even when the checkpoint predates that entry.
    pub fn restore_empty_checkpoint(&mut self, mut checkpoint: Self) -> Result<()> {
        anyhow::ensure!(
            checkpoint.current.is_none(),
            "startup rollback checkpoint contains a current world"
        );
        checkpoint.generation = checkpoint.generation.max(self.generation);
        checkpoint.requested = None;
        *self = checkpoint;
        Ok(())
    }
}

impl ScriptActors {
    /// SYSTEM.INI `[debug] final_version` of the current world, which enables the gameplay book
    /// shortcuts (preservation engine/menu.md).
    pub fn final_version(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|world| world.updates.final_version)
    }

    /// Run after death confirmation or the book returns, before loading another game. Clear only
    /// hit inhibition, retaining the override group, death progress and falling timer.
    /// A replacement session must not apply this operation to its restored state.
    pub fn finish_death_book(&mut self) -> Result<()> {
        let globals = self
            .current
            .as_mut()
            .map_or(&mut self.globals, |world| &mut world.globals);
        globals
            .selected_health
            .as_mut()
            .context("death book return: selected health unavailable")?
            .set_hit_inhibited(false);
        self.world_loop_outcome = None;
        Ok(())
    }

    /// Apply New Game's lockout cleanup, combat-queue reset and selected-player reset (CYRUS selected,
    /// as the session initializer clears the swap state) before world replacement.
    /// Ordinary world reloads retain globals and must not call this operation.
    pub fn begin_new_game(&mut self) {
        self.world_loop_outcome = None;
        self.retained_flags = None;
        self.retained_health = None;
        if let Some(world) = self.current.as_mut() {
            let player = world.selected_player_index();
            let lockout = world.globals.lockout_player(0);
            apply_player_lockout(&mut world.actors, &mut world.activation, player, lockout);
            world.globals.combat_messages.reset();
            world.globals.player_swapped = false;
        } else {
            self.globals.lockout_player(0);
            self.globals.combat_messages.reset();
            self.globals.player_swapped = false;
        }
        self.discard_current_on_release = self.current.is_some();
        self.visited.clear();
    }

    pub(super) fn release_world(&mut self) {
        self.restored_generation = None;
        if let Some(mut world) = self.current.take() {
            let teardown_error = if self.discard_current_on_release {
                world
                    .cancel_native_tasks()
                    .err()
                    .map(|error| format!("world {} native task teardown: {error:#}", world.world))
            } else {
                None
            };
            self.globals = std::mem::take(&mut world.globals);
            // The original's world teardown clears every dialogue record, so a line active at the
            // switch must not keep a speaker from the released world.
            if let Some(dialogue) = self.globals.dialogue.as_mut() {
                dialogue.clear_world_lines();
            }
            if !self.discard_current_on_release {
                self.retained_flags = Some(world.snapshot_flags());
                // shortcut: read at release; the original mirrors it at each health change, so a raw
                // SetAttribute(3) from a script persists here but not there. Upgrade with evidence.
                self.retained_health = world
                    .selected_player_index()
                    .map(|player| world.actors[player].attributes[Attribute::Health]);
                // An unfinished revisit must not overwrite its retained actor state.
                self.visited.entry(world.world).or_insert(world);
            }
            self.discard_current_on_release = false;
            if let Some(error) = teardown_error {
                self.error.get_or_insert(error);
            }
        }
    }

    /// Record a host failure without replacing the first failure in this world.
    /// World preparation clears it alongside the logical registry.
    pub fn report_runtime_error(&mut self, error: String) {
        if self.error.is_none() {
            log::error!(
                "script updates stopped in world {:?}: {error}",
                self.current.as_ref().map(|world| world.world)
            );
            self.error = Some(error);
        }
    }
}

pub(in crate::script) fn prepare(
    prepared: Res<PreparedWorld>,
    assets: Res<Assets<Scripts>>,
    animations: Res<Assets<Animations>>,
    mut actors: ResMut<ScriptActors>,
    clock: Option<Res<crate::clock::SimulationClock>>,
    mut commands: Commands,
) {
    // A replacement registry adopts its already validated world without entry work.
    if actors.restored_generation.is_some() && actors.requested.is_none() {
        let (Some(scripts), Some(animation_data)) = (
            assets.get(&prepared.scripts),
            animations.get(&prepared.animations),
        ) else {
            return;
        };
        let compatible = actors.current.as_ref().is_some_and(|world| {
            world.world == scripts.world
                && world.content_id == scripts.content_id
                && prepared.world.is_none_or(|id| id == world.world)
                && animation_data.world == world.world
                && animation_data.metadata["script_content_id"].as_str()
                    == Some(world.content_id.as_str())
        });
        if compatible {
            actors.requested = Some(prepared.scripts.clone());
        } else {
            actors.report_runtime_error(
                "restored registry does not match prepared world assets".into(),
            );
        }
        return;
    }
    if prepared.is_changed() {
        actors.error = None;
        actors.release_world();
        actors.requested = Some(prepared.scripts.clone());
        let Some(generation) = actors.generation.checked_add(1) else {
            actors.error = Some("script world generation exhausted".into());
            actors.requested = None;
            return;
        };
        actors.generation = generation;
    }
    if actors.current.is_some() || actors.requested.as_ref() != Some(&prepared.scripts) {
        return;
    }
    let Some(scripts) = assets.get(&prepared.scripts) else {
        return;
    };
    let Some(animation_data) = animations.get(&prepared.animations) else {
        return;
    };
    let expected_world = prepared.world.unwrap_or(animation_data.world);
    let result = (|| {
        anyhow::ensure!(
            expected_world == scripts.world && animation_data.world == scripts.world,
            "world {} script identity differs from prepared world {}",
            scripts.world,
            expected_world
        );
        anyhow::ensure!(
            animation_data.metadata["script_content_id"].as_str() == Some(&scripts.content_id),
            "world {} animation/script cache generation mismatch; re-export the world",
            scripts.world
        );
        if let Some(clock) = &clock {
            anyhow::ensure!(
                clock.settings() == scripts.clock,
                "world {} clock settings differ from the active game's installed settings",
                scripts.world
            );
        }
        actors.globals.prepare_dialogue(&scripts.dialogue)?;
        let mut world = ScriptWorld::prepare(scripts, actors.generation)?;
        if let Some(snapshot) = actors.retained_flags.clone() {
            world.restore_flags(snapshot)?;
        }
        if let Some(health) = actors.retained_health {
            for actor in world.actors.iter_mut().filter(|actor| {
                matches!(
                    actor.source,
                    ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
                )
            }) {
                actor.attributes[Attribute::Health] = health;
            }
        }
        world.prepare_markers(animation_data)?;
        world.prepare_navigation(animation_data)?;
        world.prepare_ropes(animation_data)?;
        if clock.is_none() {
            commands.insert_resource(crate::clock::SimulationClock::new(scripts.clock)?);
        }
        Ok(world)
    })();
    let result = result.and_then(|mut world| {
        world.globals = std::mem::take(&mut actors.globals);
        // A retained swap state rebinds the world's camera to the selected role, as the swap
        // itself does; the fresh camera starts bound to CYRUS.
        let has_alternate = world
            .actors
            .iter()
            .any(|actor| matches!(actor.source, ScriptActorSource::AlternatePlayer));
        if world.globals.player_swapped()
            && has_alternate
            && let Err(error) = world.select_player(true)
        {
            actors.globals = std::mem::take(&mut world.globals);
            return Err(error);
        }
        Ok(world)
    });
    match result {
        Ok(mut world) => {
            actors.retained_flags = None;
            actors.retained_health = None;
            // A retained swap state excludes the other role before the first update, including
            // the model presentation that runs ahead of the first world-loop admission.
            reassert_player_update_exclusion(&mut world.actors, &world.globals);
            world.globals.sound_maintenance.enter_world();
            world.globals.world_loop_frame = 0;
            world.globals.group_sync = Default::default();
            world.globals.group_sync.register_actors(&world.actors);
            actors.world_loop_outcome = None;
            actors.current = Some(world);
        }
        Err(error) => {
            actors.error = Some(format!(
                "world {} script preparation: {error:#}",
                scripts.world
            ));
            actors.requested = None;
        }
    }
}

#[cfg(test)]
mod startup_checkpoint_tests {
    use super::super::*;
    #[test]
    fn restoring_empty_checkpoint_preserves_retired_generation_high_water() {
        let mut retired = ScriptActors {
            generation: 73,
            ..Default::default()
        };
        retired
            .restore_empty_checkpoint(ScriptActors::default())
            .unwrap();
        assert!(retired.current.is_none());
        assert_eq!(retired.generation, 73);
        assert!(retired.requested.is_none());
    }
}
