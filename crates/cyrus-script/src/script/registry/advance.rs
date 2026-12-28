//! Single-actor stepping, system switches and the admitted ordinary advance.
use super::*;

impl ScriptWorld {
    /// Deterministic inspection of one body. This does not establish actor eligibility
    /// or assign the shared native source. Use an eligible Entry or normal main stage
    /// first when the body needs native string parameters.
    pub fn step(&mut self, id: ScriptActorId, thread: Thread, budget: usize) -> Result<()> {
        self.advance(
            id,
            ScriptStage::Body(thread),
            ScriptInputs::default(),
            None,
            None,
            budget,
        )
    }
    /// Explicit task timing only. Missing scale fails before changing any actor state.
    #[cfg(feature = "test-support")]
    pub fn step_tasks(&mut self, id: ScriptActorId, frame_scale: Option<u32>) -> Result<()> {
        self.resolve(id)?;
        let frame_scale = frame_scale.with_context(|| {
            format!(
                "world {} instance {} task stage requires frame_scale",
                self.world, id.index
            )
        })?;
        self.advance(
            id,
            ScriptStage::Tasks,
            ScriptInputs {
                clock: ScriptClock {
                    frame_scale: Some(frame_scale),
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
            None,
            0,
        )
    }
    /// Invokes one explicit stage against the actor's shared native services.
    /// Worlds with any animation-bound actor require nominal ticks, including zero. Sound effects
    /// are dispatched synchronously with the receiving actor's identity.
    /// Random functions require the caller's shared engine stream; they never seed actor state.
    /// Standalone ordinary stages skip killed records, including retained world records.
    /// Explicit body and routed calls keep their own invocation semantics.
    /// The live `task` and `animation` cheat states replace the installed `SYSTEM.INI` switches the
    /// update gates read; absent inputs leave the installed values.
    pub(in crate::script) fn apply_system_switches(&mut self, inputs: &ScriptInputs<'_>) {
        if let Some(task) = inputs.switches.task_system {
            self.updates.task_system = task;
        }
        // `animation_system` is the value-one state and `animation_running` the nonzero state;
        // a host supplying only one gives both the same answer.
        if let Some(running) = inputs
            .switches
            .animation_running
            .or(inputs.switches.animation_system)
        {
            self.updates.animation_system = running;
        }
        if let Some(strict) = inputs.switches.animation_system {
            self.animation_strict = Some(strict);
        }
    }

    /// Whether the movement natives wait for their requested group to become current: the
    /// original tests the `animation` state for exactly one there, but for nonzero elsewhere.
    pub(super) fn animation_waits(&self) -> bool {
        self.animation_strict
            .unwrap_or(self.updates.animation_system)
    }

    pub fn advance(
        &mut self,
        id: ScriptActorId,
        stage: ScriptStage,
        inputs: ScriptInputs<'_>,
        sounds: Option<&mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>>,
        random: Option<&mut cyrus_game::random::EngineRandom>,
        budget: usize,
    ) -> Result<()> {
        self.apply_system_switches(&inputs);
        let index = self.resolve(id)?;
        // Killed map records survive revisits, but never re-enter ordinary script stages.
        if matches!(stage, ScriptStage::OrdinaryMain | ScriptStage::OrdinaryHook)
            && self.actors[index]
                .control
                .as_ref()
                .is_some_and(|control| control.killed)
        {
            return Ok(());
        }
        self.advance_admitted(id, stage, inputs, sounds, random, budget)
    }

    // The outer traversal checks killed state once, before the hook and main continuation.
    pub(in crate::script) fn advance_admitted(
        &mut self,
        id: ScriptActorId,
        stage: ScriptStage,
        inputs: ScriptInputs<'_>,
        sounds: Option<&mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>>,
        random: Option<&mut cyrus_game::random::EngineRandom>,
        budget: usize,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        if let Some(activation) = inputs.activation {
            self.validate_activation(activation)?;
        }
        if matches!(stage, ScriptStage::SeparateMain | ScriptStage::SeparateHook) {
            anyhow::ensure!(
                (matches!(self.actors[index].source, ScriptActorSource::Shell(_))
                    || self.actors[index]
                        .placement()
                        .is_some_and(|placement| placement.object_type.has_separate_record()))
                    && self.actors[index].control.is_some(),
                "separate stage requires admitted type-two or type-six scratch state"
            );
        }
        if matches!(stage, ScriptStage::SeparateMain | ScriptStage::SeparateHook) {
            self.retain_separate_native_source(index);
        }
        let nominal_ticks = inputs.clock.nominal_ticks;
        if matches!(
            stage,
            ScriptStage::Tasks | ScriptStage::OrdinaryMain | ScriptStage::SeparateMain
        ) {
            anyhow::ensure!(
                inputs.clock.frame_scale.is_some(),
                "task stage requires frame_scale"
            );
        }
        if self.spatial.is_some() {
            anyhow::ensure!(
                inputs.clock.frame_scale.is_some() && nominal_ticks.is_some(),
                "spatial script stages require frame_scale and nominal_ticks"
            );
        }
        if let Some(query) = inputs.player.player_query {
            anyhow::ensure!(
                query.linked_position.is_none(),
                "script query linked-position ownership must be established per receiver"
            );
        }
        if let Some(error) = self.actors[index].failure() {
            anyhow::bail!("{error}");
        }
        if self.actors.iter().any(|actor| actor.animation.is_some())
            || matches!(stage, ScriptStage::Animation)
        {
            anyhow::ensure!(
                nominal_ticks.is_some(),
                "world {} instance {index}: animation requires nominal_ticks",
                self.world
            );
        }
        // With drno on, every actor except the selected player and the camera actor skips both
        // its task update and its response timers (preservation `engine/cheats.md`), so nothing
        // runs here, including the response finish.
        if matches!(stage, ScriptStage::OrdinaryMain)
            && inputs.switches.actor_update_skipped.unwrap_or(false)
            && self.selected_player() != Some(id)
            && self.camera.state.as_ref().map(|camera| camera.camera_actor) != Some(id)
        {
            return Ok(());
        }
        if matches!(stage, ScriptStage::OrdinaryMain) && !self.updates.task_system {
            return self.finish_ordinary_script_response(id, nominal_ticks);
        }
        if matches!(stage, ScriptStage::OrdinaryHook) {
            let actor = &self.actors[index];
            let control = actor.control.as_ref().with_context(|| {
                format!(
                    "world {} instance {index}: script-control lifecycle unavailable",
                    self.world
                )
            })?;
            if control
                .script_control
                .contains(ScriptControl::HOOK_DISABLED)
                || (self.updates.task_system
                    && actor
                        .runtime
                        .as_ref()
                        .is_some_and(Runtime::has_unpaused_task))
            {
                return Ok(());
            }
        }
        if matches!(stage, ScriptStage::SeparateHook)
            && self.updates.task_system
            && self.actors[index]
                .runtime
                .as_ref()
                .is_some_and(Runtime::has_unpaused_task)
        {
            return Ok(());
        }
        let bypass_tasks = if matches!(stage, ScriptStage::OrdinaryMain) {
            let control = self.actors[index].control.as_ref().with_context(|| {
                format!(
                    "world {} instance {index}: script-control lifecycle unavailable",
                    self.world
                )
            })?;
            if control
                .script_control
                .contains(ScriptControl::SCRIPT_DISABLED)
            {
                return self.finish_ordinary_script_response(id, nominal_ticks);
            }
            control
                .script_control
                .contains(ScriptControl::TASKS_DISABLED)
        } else {
            false
        };
        let ordinary_actors = self
            .actor_lists
            .as_ref()
            .and_then(|lists| lists.retained_selected())
            .map(<[_]>::to_vec);
        let native_source_program = match self.globals.native_source {
            super::super::activation::NativeSource::Actor { generation, index }
                if generation == self.generation =>
            {
                self.actors
                    .get(index)
                    .and_then(|actor| actor.runtime.as_ref())
                    .map(Runtime::shared_program)
            }
            _ => None,
        };
        let mut host = GameHost {
            native_source_program,
            world: self.world,
            animation_system: self.updates.animation_system,
            task_system: self.updates.task_system,
            index,
            generation: self.generation,
            ordinary_actors: ordinary_actors.as_deref(),
            walk_map_count: self.walk_nodes.as_ref().map(|nodes| nodes.map_count()),
            registry: self,
            sounds,
            random,
            inputs,
        };
        if matches!(stage, ScriptStage::Animation) {
            anyhow::ensure!(
                host.registry.actors[index].animation.is_some(),
                "world {} instance {index}: actor animation not prepared",
                host.world
            );
            return host.advance_animation().map_err(|error| {
                let message = format!(
                    "world {} instance {index} animation stage: {error:#}",
                    host.world
                );
                host.registry.actors[index].animation_failure = Some(message.clone());
                anyhow::anyhow!(message)
            });
        }
        let native_hook = host.registry.actors[index].native_hook.clone();
        let actor = &mut host.registry.actors[index];
        let mut runtime = actor.runtime.take().with_context(|| {
            actor
                .unavailable
                .clone()
                .unwrap_or_else(|| "program absent".into())
        })?;
        let mut flags = std::mem::take(&mut host.registry.flags);
        // Checked here so a missing input fails the stage without losing the taken runtime.
        let frame_scale = inputs
            .clock
            .frame_scale
            .context("script main and task stages require frame_scale");
        let result = match stage {
            ScriptStage::OrdinaryMain | ScriptStage::SeparateMain => {
                frame_scale.and_then(|scale| {
                    runtime.invoke_main_stage(&mut host, &mut flags, scale, budget, bypass_tasks)
                })
            }
            ScriptStage::NativeHook | ScriptStage::OrdinaryHook | ScriptStage::SeparateHook => {
                match native_hook {
                    Some(call) => runtime
                        .invoke_native_hook(&call, &mut host, &mut flags)
                        .map(|_| ()),
                    None => Ok(()),
                }
            }
            ScriptStage::Entry => runtime.invoke_entry(&mut host, &mut flags, budget),
            ScriptStage::Body(thread) => runtime.invoke_body(thread, &mut host, &mut flags, budget),
            ScriptStage::Tasks => frame_scale
                .and_then(|scale| runtime.invoke_tasks_timed(&mut host, &mut flags, scale)),
            ScriptStage::Animation => unreachable!(),
        };
        host.registry.flags = flags;
        host.registry.actors[index].runtime = Some(runtime);
        host.registry.refresh_retained_source_locals(index);
        if matches!(stage, ScriptStage::SeparateMain | ScriptStage::SeparateHook) {
            host.registry.retain_separate_native_source(index);
        }
        result?;
        if matches!(stage, ScriptStage::OrdinaryMain) {
            self.finish_ordinary_script_response(id, nominal_ticks)?;
        }
        Ok(())
    }
}
