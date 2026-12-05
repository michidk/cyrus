use anyhow::{Context, Result};
use cyrus_script::script::original_save::*;
use cyrus_soup::{
    CodeOrigin, TaskSource, Thread,
    persistence::ContinuationTask,
    program::{CallKind, Operation},
};
use rgpre::import::savegame::*;
use std::{collections::BTreeMap, sync::Arc};

pub fn admit(
    scripts: &cyrus_assets::script::Scripts,
    objects: &[SaveObject],
    codes: &[SaveCodeOwner],
    locals: &SaveScriptLocals,
) -> Result<OriginalExecutionSet> {
    admit_with_change(scripts, objects, codes, locals, false)
}

pub fn admit_with_change(
    scripts: &cyrus_assets::script::Scripts,
    objects: &[SaveObject],
    codes: &[SaveCodeOwner],
    locals: &SaveScriptLocals,
    changed: bool,
) -> Result<OriginalExecutionSet> {
    let mut sources = BTreeMap::new();
    let mut operands = BTreeMap::new();
    for actor in scripts.actors.values() {
        let origin = CodeOrigin(actor.code_origin);
        sources.insert(origin, Arc::new(actor.program.clone()));
        for (&instruction, step) in &actor.program.steps {
            let (call, object_call) = match &step.operation {
                Operation::Call { call } => (call, false),
                Operation::ObjectCall { call } => (call, true),
                _ => continue,
            };
            if call.kind != CallKind::Function {
                let source = TaskSource {
                    origin,
                    instruction,
                    object_call,
                    thread: Thread::Main,
                };
                operands.insert(source.operand()?, source);
            }
        }
    }
    let tasks = |slots: [SaveTaskSlot; 6]| -> Result<[Option<ContinuationTask>; 6]> {
        let mut tasks = [None; 6];
        for (index, slot) in slots.into_iter().enumerate() {
            if slot.callback != 0 {
                tasks[index] = Some(ContinuationTask {
                    token: index as u64 + 1,
                    source: *operands
                        .get(&slot.callback)
                        .context("installed callback absent")?,
                });
            }
        }
        Ok(tasks)
    };
    let actor_binding = |object: &SaveObject| -> Result<OriginalActorBinding> {
        Ok(OriginalActorBinding {
            object_id: object.object_id,
            runtime_identifier: object.runtime_identifier(),
            origin: CodeOrigin(object.script_continuation().data),
            tasks: tasks(object.task_slots())?,
        })
    };
    let code_binding = |code: &SaveCodeOwner| -> Result<OriginalCodeBinding> {
        Ok(OriginalCodeBinding {
            owner_id: code.owner_id,
            origin: CodeOrigin(code.script_continuation().data),
            tasks: tasks(code.task_slots())?,
        })
    };
    let scripted: Vec<_> = objects
        .iter()
        .filter(|o| o.script_continuation().data != 0)
        .collect();
    let mut actors = scripted
        .iter()
        .map(|o| OriginalOwnerContinuation::decode(o, locals, actor_binding(o)?, &sources))
        .collect::<Result<Vec<_>>>()?;
    if changed {
        let actor = actors.first_mut().context("scripted owner required")?;
        let origin = CodeOrigin(scripted[0].script_continuation().data);
        let mut state = actor.vm.continuation(origin, &sources)?;
        state.result = state.result.wrapping_add(1);
        state.saved_result = state.saved_result.wrapping_add(7);
        state.anchor = state.anchor.wrapping_add(1);
        for index in 0..6 {
            state.pause[index] = state.pause[index].wrapping_add(1);
            state.status[index] = state.status[index].wrapping_add(3);
            state.timers[index] = state.timers[index].wrapping_add(19);
            actor.invocation_words[index][3] ^= (1u32 << 31) | index as u32;
        }
        actor.vm = cyrus_soup::persistence::Snapshot::from_continuation(origin, state, &sources)?;
    }
    let owners = codes
        .iter()
        .map(|o| OriginalOwnerContinuation::decode_code(o, locals, code_binding(o)?, &sources))
        .collect::<Result<Vec<_>>>()?;
    OriginalExecutionSet::validate(
        scripts,
        locals,
        objects,
        codes,
        OriginalExecutionPopulation {
            world: scripts.world,
            content_id: &scripts.content_id,
            authored_locals: locals,
            actors: scripted
                .iter()
                .zip(&actors)
                .map(|(o, execution)| {
                    Ok(OriginalActorCandidate {
                        binding: OriginalActorExecutionBinding {
                            actor: actor_binding(o)?,
                            local_offset: o.script_local_offset(),
                        },
                        execution,
                    })
                })
                .collect::<Result<_>>()?,
            codes: codes
                .iter()
                .zip(&owners)
                .map(|(o, execution)| {
                    Ok(OriginalCodeCandidate {
                        binding: code_binding(o)?,
                        local_offset: o.script_local_offset(),
                        execution,
                    })
                })
                .collect::<Result<_>>()?,
        },
    )
}
