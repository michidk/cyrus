//! SMOB execution staging bound to the current independent SVRG pool.
use super::{OriginalActorBinding, OriginalOwnerContinuation};
use anyhow::{Context, Result, ensure};
use cyrus_soup::{CodeOrigin, program::Program};
use rgpre::import::savegame::{SaveObject, SaveScriptContinuation, SaveScriptLocals, SaveTaskSlot};
use std::{collections::BTreeMap, sync::Arc};

/// Independently retained actor allocation and authored-local range identity.
/// The enclosing world snapshot must supply this binding, not derive it from
/// the output record being checked.
pub struct OriginalActorExecutionBinding {
    pub actor: OriginalActorBinding,
    pub local_offset: Option<u32>,
}

/// Actor execution fields validated together with their current authored-local range.
/// This excludes pose, animation, attachments and native service state. It is
/// neither a complete SMOB inverse nor encoded bytes or complete-slot admission.
pub struct OriginalActorExecution {
    pub object_id: i32,
    pub runtime_identifier: u16,
    pub local_offset: Option<u32>,
    pub continuation: SaveScriptContinuation,
    pub tasks: [SaveTaskSlot; 6],
}

impl OriginalOwnerContinuation {
    /// Stage current SMOB execution against independently bound owner, source,
    /// native task identities and the already staged current SVRG pool.
    /// All six invocation sets, including paused/empty slots, are preserved.
    /// Ordinary actors retain Anchor and pause bytes; temporary SMCO restrictions
    /// do not apply. Object-private variables remain explicitly unsupported.
    /// No source, pool or record mutates, and no native operation executes.
    pub fn export_actor_execution(
        &self,
        owner: &SaveObject,
        pool: &SaveScriptLocals,
        binding: OriginalActorExecutionBinding,
        sources: &BTreeMap<CodeOrigin, Arc<Program>>,
    ) -> Result<OriginalActorExecution> {
        let stage = || -> Result<OriginalActorExecution> {
            ensure!(
                owner.script_local_offset() == binding.local_offset,
                "retained authored-local range identity mismatch"
            );
            let binding = &binding.actor;
            ensure!(
                owner.object_id == binding.object_id
                    && owner.runtime_identifier() == binding.runtime_identifier,
                "actor owner/runtime identity mismatch"
            );
            ensure!(
                owner.script_continuation().data == binding.origin.0,
                "retained actor source identity mismatch"
            );
            ensure!(
                owner.private_variables.is_empty(),
                "object-private variable ownership unsupported"
            );
            let state = self.vm.continuation(binding.origin, sources)?;
            let words = state
                .variables
                .iter()
                .map(|value| {
                    value
                        .integer()
                        .context("authored local reference encoding unsupported")
                })
                .collect::<Result<Vec<_>>>()?;
            let bound = pool.bind_actor(owner, words.len())?;
            ensure!(
                bound.as_ref().map_or(&[][..], |bound| bound.words) == words,
                "current SVRG authored-local range differs from actor execution"
            );
            let absolute = |cursor: u32| {
                binding
                    .origin
                    .0
                    .checked_add(cursor)
                    .context("saved actor cursor overflow")
            };
            let continuation = SaveScriptContinuation {
                data: binding.origin.0,
                entry: state.cursors[1].map(absolute).transpose()?.unwrap_or(0),
                cursor: absolute(state.cursors[0].context("main continuation absent")?)?,
                return_to: state.return_to.map(absolute).transpose()?.unwrap_or(0),
                result: state.result,
                saved_result: state.saved_result,
                anchor: state.anchor,
            };
            let mut tasks = owner.task_slots();
            for (index, task) in tasks.iter_mut().enumerate() {
                task.callback = match (state.tasks[index], binding.tasks[index]) {
                    (None, None) => 0,
                    (Some(actual), Some(expected)) => {
                        ensure!(
                            actual.token == expected.token && actual.source == expected.source,
                            "task {index}: native token/source identity mismatch"
                        );
                        actual.source.operand()?
                    }
                    _ => anyhow::bail!("task {index}: native task presence mismatch"),
                };
                task.status = state.status[index];
                task.pause = state.pause[index];
                task.timer = state.timers[index];
                task.variables = self.invocation_words[index];
            }
            Ok(OriginalActorExecution {
                object_id: owner.object_id,
                runtime_identifier: owner.runtime_identifier(),
                local_offset: owner.script_local_offset(),
                continuation,
                tasks,
            })
        };
        stage().with_context(|| {
            format!(
                "SAVEGAME.SAV SMOB actor {} runtime {}",
                owner.object_id,
                owner.runtime_identifier()
            )
        })
    }
}
