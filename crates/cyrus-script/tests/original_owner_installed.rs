//! Public owner staging and exact compact allocation binding against supplied saves.
//! This does not establish complete native-service or session restoration.
#![cfg(feature = "original-save-import")]
// Keep both packed inverses in the selected installed-consumer executable.
#[path = "original_actor_state_installed.rs"]
mod packed_actor_state;
use anyhow::{Context, Result, ensure};
use cyrus_script::script::original_save::{
    OriginalActorBinding, OriginalCodeAllocation, OriginalCodeBinding, OriginalOwnerContinuation,
    OriginalShellBinding,
};
use cyrus_soup::{
    CodeOrigin, TaskSource, Thread,
    persistence::ContinuationTask,
    program::{CallKind, Operation, Program},
};
use rgpre::import::savegame::*;
use std::{collections::BTreeMap, sync::Arc};

type Sources = BTreeMap<CodeOrigin, Arc<Program>>;
type Operands = BTreeMap<u32, TaskSource>;

fn installed_sources(scripts: &cyrus_assets::script::Scripts) -> Result<(Sources, Operands)> {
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
            if call.kind == CallKind::Function {
                continue;
            }
            let source = TaskSource {
                origin,
                instruction,
                object_call,
                thread: Thread::Main,
            };
            operands.insert(source.operand()?, source);
        }
    }
    Ok((sources, operands))
}

fn tasks(slots: [SaveTaskSlot; 6], operands: &Operands) -> Result<[Option<ContinuationTask>; 6]> {
    let mut tasks = [None; 6];
    for (index, slot) in slots.into_iter().enumerate() {
        if slot.callback != 0 {
            tasks[index] = Some(ContinuationTask {
                token: index as u64 + 1,
                source: *operands
                    .get(&slot.callback)
                    .context("saved callback has no installed task operand")?,
            });
        }
    }
    Ok(tasks)
}

#[test]
fn supplied_original_save_stages_every_semantic_owner_without_execution() -> Result<()> {
    let Some(path) = std::env::var_os("CYRUS_ORIGINAL_SAVE") else {
        eprintln!("skipped: no original save supplied with CYRUS_ORIGINAL_SAVE");
        return Ok(());
    };
    let slot = load_save_slot(path)?;
    let install = cyrus_assets::install::GameInstall::locate(None)?;
    let worlds = cyrus_assets::scene::read_worlds(&install)?;
    let entry = worlds
        .entries
        .iter()
        .find(|entry| entry.index == slot.game.metadata.world_id)
        .context("saved world absent from installed WORLD.INI")?;
    let filename = entry
        .map
        .rsplit(['\\', '/'])
        .next()
        .context("empty world map path")?;
    let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(
        cyrus_assets::scene::find_file(&install.root.join("maps"), filename)
            .context("installed map missing")?,
    )?)?;
    let scripts = cyrus_assets::script_export::prepare(&map, &install.root, entry.index)?;
    let (sources, operands) = installed_sources(&scripts)?;
    let section = |name| -> Result<&[u8]> {
        Ok(&slot
            .game
            .sections
            .iter()
            .find(|section| section.name == name)
            .context("save section missing")?
            .data)
    };
    let locals = parse_save_script_locals(section(*b"SVRG")?)?;
    let codes = parse_save_code_owners(section(*b"SMCO")?)?;
    stage_codes(&codes, &locals, &scripts, &sources, &operands)?;
    let shells = parse_save_shells(section(*b"SMSH")?)?;
    stage_shells(&shells, &scripts, &sources, &operands)?;
    let objects = parse_save_objects(section(*b"SMOB")?)?;
    let actors = stage_actors(&objects, &locals, &scripts, &sources, &operands)?;
    validate_population(&objects, &codes, &locals, &scripts, &sources, &operands)?;
    eprintln!(
        "staged {actors} actors, {} code owners ({} active callback owners) and {} shells",
        codes.len(),
        codes
            .iter()
            .filter(|owner| owner.task_slots().iter().any(|slot| slot.callback != 0))
            .count(),
        shells.len()
    );
    Ok(())
}

fn stage_codes(
    codes: &[SaveCodeOwner],
    locals: &SaveScriptLocals,
    scripts: &cyrus_assets::script::Scripts,
    sources: &Sources,
    operands: &Operands,
) -> Result<()> {
    let allocations = OriginalCodeAllocation::bind(scripts, codes)?;
    let mut reordered = codes.to_vec();
    reordered.reverse();
    ensure!(
        OriginalCodeAllocation::bind(scripts, &reordered)? == allocations,
        "save traversal must not determine allocation identity"
    );
    if !codes.is_empty() {
        let mut invalid = codes.to_vec();
        invalid[0].owner_id = u32::MAX;
        ensure!(
            OriginalCodeAllocation::bind(scripts, &invalid).is_err(),
            "foreign allocation accepted"
        );
        ensure!(
            OriginalCodeAllocation::bind(scripts, &codes[1..]).is_err(),
            "partial population accepted"
        );
    }
    if codes.len() > 1 {
        let mut duplicate = codes.to_vec();
        duplicate[0] = duplicate[1].clone();
        ensure!(
            OriginalCodeAllocation::bind(scripts, &duplicate).is_err(),
            "duplicate owner accepted"
        );
    }
    for owner in codes {
        let allocation = allocations
            .iter()
            .find(|allocation| allocation.owner_id == owner.owner_id)
            .context("saved allocation absent")?;
        let name = &scripts.instances[allocation.placement_index].actor;
        let definition = &scripts.actors[name];
        let mut imported = OriginalOwnerContinuation::decode_code(
            owner,
            locals,
            OriginalCodeBinding {
                owner_id: owner.owner_id,
                origin: CodeOrigin(definition.code_origin),
                tasks: tasks(owner.task_slots(), operands)?,
            },
            sources,
        )
        .with_context(|| format!("code owner {} {}", owner.owner_id, name))?;
        let binding = || -> Result<OriginalCodeBinding> {
            Ok(OriginalCodeBinding {
                owner_id: owner.owner_id,
                origin: allocation.origin,
                tasks: tasks(owner.task_slots(), operands)?,
            })
        };
        let unchanged = imported.export_code_execution(owner, binding()?, sources)?;
        ensure!(
            unchanged.continuation == owner.script_continuation(),
            "SMCO continuation roundtrip"
        );
        ensure!(
            unchanged.tasks == owner.task_slots(),
            "SMCO six task sets roundtrip"
        );
        let before_owner = owner.clone();
        let mut state = imported.vm.continuation(allocation.origin, sources)?;
        state.result = state.result.wrapping_add(1);
        state.saved_result = state.saved_result.wrapping_add(2);
        for index in 0..6 {
            state.timers[index] = state.timers[index].wrapping_add(17 + index as u16);
            state.status[index] = state.status[index].wrapping_add(3);
            imported.invocation_words[index] = [index as u32, 42, u32::MAX, 91];
        }
        imported.vm = cyrus_soup::persistence::Snapshot::from_continuation(
            allocation.origin,
            state,
            sources,
        )?;
        let exported = imported.export_code_execution(owner, binding()?, sources)?;
        ensure!(
            exported.continuation.result == owner.script_continuation().result.wrapping_add(1),
            "changed result lost"
        );
        for (index, task) in exported.tasks.iter().enumerate() {
            ensure!(
                task.variables == imported.invocation_words[index],
                "invocation set lost"
            );
            ensure!(
                task.status == owner.task_slots()[index].status.wrapping_add(3),
                "changed status lost"
            );
            ensure!(
                task.timer
                    == owner.task_slots()[index]
                        .timer
                        .wrapping_add(17 + index as u16),
                "changed timer lost"
            );
        }
        // Feed the exported semantic fields back through the public VM boundary.
        let mut state = imported.vm.continuation(allocation.origin, sources)?;
        state.result = exported.continuation.result;
        state.saved_result = exported.continuation.saved_result;
        state.status = exported.tasks.map(|task| task.status);
        state.timers = exported.tasks.map(|task| task.timer);
        let reimported = OriginalOwnerContinuation {
            vm: cyrus_soup::persistence::Snapshot::from_continuation(
                allocation.origin,
                state,
                sources,
            )?,
            invocation_words: exported.tasks.map(|task| task.variables),
        };
        ensure!(
            reimported
                .export_code_execution(owner, binding()?, sources)?
                .tasks
                == exported.tasks,
            "changed semantic roundtrip lost state"
        );
        let before_vm = serde_json::to_value(&imported.vm)?;
        let mut wrong_owner = binding()?;
        wrong_owner.owner_id = wrong_owner.owner_id.wrapping_add(1);
        ensure!(
            imported
                .export_code_execution(owner, wrong_owner, sources)
                .is_err(),
            "wrong owner accepted"
        );
        let mut wrong_source = owner.clone();
        wrong_source.body = [0; 204];
        ensure!(
            imported
                .export_code_execution(&wrong_source, binding()?, sources)
                .is_err(),
            "wrong source accepted"
        );
        let mut changed_sources = sources.clone();
        changed_sources.remove(&allocation.origin);
        ensure!(
            imported
                .export_code_execution(owner, binding()?, &changed_sources)
                .is_err(),
            "missing source accepted"
        );
        let mut wrong_task = binding()?;
        if let Some(task) = wrong_task.tasks.iter_mut().flatten().next() {
            task.token += 100;
        } else {
            wrong_task.tasks[0] = Some(ContinuationTask {
                token: 99,
                source: *operands
                    .values()
                    .next()
                    .context("no installed task source")?,
            });
        }
        ensure!(
            imported
                .export_code_execution(owner, wrong_task, sources)
                .is_err(),
            "wrong task accepted"
        );
        for paused in [false, true] {
            let mut state = imported.vm.continuation(allocation.origin, sources)?;
            if paused {
                state.pause[5] = 1;
            } else {
                state.anchor = 1;
            }
            let invalid = OriginalOwnerContinuation {
                vm: cyrus_soup::persistence::Snapshot::from_continuation(
                    allocation.origin,
                    state,
                    sources,
                )?,
                invocation_words: imported.invocation_words,
            };
            let error = invalid
                .export_code_execution(owner, binding()?, sources)
                .err()
                .context("temporary state accepted")?;
            ensure!(
                format!("{error:#}").contains(if paused {
                    "temporary pause"
                } else {
                    "temporary Anchor"
                }),
                "{error:#}"
            );
        }
        ensure!(
            serde_json::to_value(&imported.vm)? == before_vm && *owner == before_owner,
            "rejection mutated source"
        );
    }
    Ok(())
}

fn stage_shells(
    shells: &[SaveShell],
    scripts: &cyrus_assets::script::Scripts,
    sources: &Sources,
    operands: &Operands,
) -> Result<()> {
    for owner in shells {
        let name = std::str::from_utf8(owner.name())?.trim_end_matches('\0');
        let definition = scripts
            .actors
            .get(name)
            .context("saved shell program absent")?;
        OriginalOwnerContinuation::decode_shell(
            owner,
            OriginalShellBinding {
                name: owner.name().try_into()?,
                origin: CodeOrigin(definition.code_origin),
                tasks: tasks(owner.task_slots(), operands)?,
            },
            sources,
        )?;
    }
    Ok(())
}

fn stage_actors(
    objects: &[SaveObject],
    locals: &SaveScriptLocals,
    scripts: &cyrus_assets::script::Scripts,
    sources: &Sources,
    operands: &Operands,
) -> Result<usize> {
    let mut actors = 0;
    let mut changed_local_owners = 0;
    for owner in objects {
        let saved = owner.script_continuation();
        if saved.data == 0 {
            continue;
        }
        let (name, definition) = scripts
            .actors
            .iter()
            .find(|(_, definition)| definition.code_origin == saved.data)
            .context("saved actor source absent from installed programs")?;
        match owner.object_id {
            -2 => ensure!(name == "CYRUS", "base player source differs"),
            -3 => ensure!(name == "GREMLIN", "alternate player source differs"),
            _ => {}
        }
        let mut imported = OriginalOwnerContinuation::decode(
            owner,
            locals,
            OriginalActorBinding {
                object_id: owner.object_id,
                runtime_identifier: owner.runtime_identifier(),
                origin: CodeOrigin(definition.code_origin),
                tasks: tasks(owner.task_slots(), operands)?,
            },
            sources,
        )
        .with_context(|| format!("actor {} {name}", owner.object_id))?;
        let binding = || -> Result<OriginalActorBinding> {
            Ok(OriginalActorBinding {
                object_id: owner.object_id,
                runtime_identifier: owner.runtime_identifier(),
                origin: CodeOrigin(definition.code_origin),
                tasks: tasks(owner.task_slots(), operands)?,
            })
        };
        let export_binding =
            || -> Result<cyrus_script::script::original_save::OriginalActorExecutionBinding> {
                Ok(
                    cyrus_script::script::original_save::OriginalActorExecutionBinding {
                        actor: binding()?,
                        local_offset: owner.script_local_offset(),
                    },
                )
            };
        let unchanged =
            imported.export_actor_execution(owner, locals, export_binding()?, sources)?;
        ensure!(
            unchanged.continuation == saved && unchanged.tasks == owner.task_slots(),
            "actor execution roundtrip"
        );
        ensure!(
            unchanged.local_offset == owner.script_local_offset(),
            "actor pool range lost"
        );
        let before_owner = owner.clone();
        let mut pool = locals.clone();
        let mut state = imported
            .vm
            .continuation(CodeOrigin(definition.code_origin), sources)?;
        if let Some(value) = state.variables.first_mut() {
            let changed = value.integer()?.wrapping_add(31);
            *value = cyrus_soup::ScriptValue::Integer(changed);
            let base = usize::try_from(
                owner
                    .script_local_offset()
                    .context("actor local range absent")?
                    / 4,
            )?;
            let mut words = pool.bind_offset(0, pool.encode().len() / 4)?.to_vec();
            words[base] = changed;
            pool = SaveScriptLocals::from(words);
            changed_local_owners += 1;
        }
        state.result = state.result.wrapping_add(7);
        state.anchor = state.anchor.wrapping_add(1);
        for index in 0..6 {
            state.pause[index] = 1;
            state.status[index] = state.status[index].wrapping_add(3);
            state.timers[index] = state.timers[index].wrapping_add(19);
            imported.invocation_words[index] = [index as u32, 73, u32::MAX, 91];
        }
        imported.vm = cyrus_soup::persistence::Snapshot::from_continuation(
            CodeOrigin(definition.code_origin),
            state,
            sources,
        )?;
        let exported = imported.export_actor_execution(owner, &pool, export_binding()?, sources)?;
        ensure!(
            exported.continuation.anchor == saved.anchor.wrapping_add(1)
                && exported.continuation.result == saved.result.wrapping_add(7),
            "changed actor continuation lost"
        );
        for (index, task) in exported.tasks.iter().enumerate() {
            ensure!(
                task.pause == 1
                    && task.timer == owner.task_slots()[index].timer.wrapping_add(19)
                    && task.status == owner.task_slots()[index].status.wrapping_add(3)
                    && task.variables == imported.invocation_words[index],
                "changed actor task fields lost"
            );
        }
        let mut state = imported
            .vm
            .continuation(CodeOrigin(definition.code_origin), sources)?;
        state.anchor = exported.continuation.anchor;
        state.result = exported.continuation.result;
        state.status = exported.tasks.map(|task| task.status);
        state.pause = exported.tasks.map(|task| task.pause);
        state.timers = exported.tasks.map(|task| task.timer);
        let reimported = OriginalOwnerContinuation {
            vm: cyrus_soup::persistence::Snapshot::from_continuation(
                CodeOrigin(definition.code_origin),
                state,
                sources,
            )?,
            invocation_words: exported.tasks.map(|task| task.variables),
        };
        ensure!(
            reimported
                .export_actor_execution(owner, &pool, export_binding()?, sources)?
                .tasks
                == exported.tasks,
            "changed actor semantic roundtrip lost state"
        );
        let before = serde_json::to_value(&imported.vm)?;
        let before_pool = pool.clone();
        let mut private_owner = owner.clone();
        private_owner.private_variables = vec![0];
        ensure!(
            imported
                .export_actor_execution(&private_owner, &pool, export_binding()?, sources)
                .is_err(),
            "unsupported private allocation accepted"
        );
        let mut wrong = export_binding()?;
        wrong.local_offset = Some(wrong.local_offset.unwrap_or(0).wrapping_add(4));
        ensure!(
            imported
                .export_actor_execution(owner, &pool, wrong, sources)
                .is_err(),
            "wrong authored-local range identity accepted"
        );
        let mut wrong = export_binding()?;
        wrong.actor.runtime_identifier = wrong.actor.runtime_identifier.wrapping_add(1);
        ensure!(
            imported
                .export_actor_execution(owner, &pool, wrong, sources)
                .is_err(),
            "wrong runtime identity accepted"
        );
        let mut wrong = export_binding()?;
        wrong.actor.object_id = wrong.actor.object_id.wrapping_add(1);
        ensure!(
            imported
                .export_actor_execution(owner, &pool, wrong, sources)
                .is_err(),
            "wrong object identity accepted"
        );
        let mut wrong = export_binding()?;
        wrong.actor.origin = CodeOrigin(wrong.actor.origin.0.wrapping_add(1));
        ensure!(
            imported
                .export_actor_execution(owner, &pool, wrong, sources)
                .is_err(),
            "wrong source accepted"
        );
        let mut wrong = export_binding()?;
        if let Some(task) = wrong.actor.tasks.iter_mut().flatten().next() {
            task.token += 100;
        } else {
            wrong.actor.tasks[0] = Some(ContinuationTask {
                token: 99,
                source: *operands
                    .values()
                    .next()
                    .context("no installed task source")?,
            });
        }
        ensure!(
            imported
                .export_actor_execution(owner, &pool, wrong, sources)
                .is_err(),
            "wrong task identity accepted"
        );
        if !definition.program.variables.is_empty() {
            let base =
                usize::try_from(owner.script_local_offset().context("missing local range")? / 4)?;
            let mut words = pool.bind_offset(0, pool.encode().len() / 4)?.to_vec();
            words[base] = words[base].wrapping_add(1);
            let mut wrong_pool = SaveScriptLocals::from(words.clone());
            ensure!(
                imported
                    .export_actor_execution(owner, &wrong_pool, export_binding()?, sources)
                    .is_err(),
                "inconsistent SVRG accepted"
            );
            words.truncate(base);
            wrong_pool = SaveScriptLocals::from(words);
            ensure!(
                imported
                    .export_actor_execution(owner, &wrong_pool, export_binding()?, sources)
                    .is_err(),
                "missing SVRG range accepted"
            );
            let mut state = imported
                .vm
                .continuation(CodeOrigin(definition.code_origin), sources)?;
            state.variables[0] = cyrus_soup::ScriptValue::Actor(cyrus_soup::ActorReference {
                generation: 1,
                index: 0,
            });
            let reference = OriginalOwnerContinuation {
                vm: cyrus_soup::persistence::Snapshot::from_continuation(
                    CodeOrigin(definition.code_origin),
                    state,
                    sources,
                )?,
                invocation_words: imported.invocation_words,
            };
            ensure!(
                reference
                    .export_actor_execution(owner, &pool, export_binding()?, sources)
                    .is_err(),
                "unsupported authored reference accepted"
            );
        }
        ensure!(
            serde_json::to_value(&imported.vm)? == before
                && *owner == before_owner
                && pool == before_pool,
            "rejection mutated actor or pool"
        );

        actors += 1;
    }
    ensure!(
        changed_local_owners > 0,
        "authentic actor fixture lacks changed authored locals"
    );
    eprintln!(
        "SMOB semantic inverse: {actors} actors, {changed_local_owners} changed local ranges"
    );
    Ok(actors)
}

fn validate_population(
    objects: &[SaveObject],
    codes: &[SaveCodeOwner],
    locals: &SaveScriptLocals,
    scripts: &cyrus_assets::script::Scripts,
    sources: &Sources,
    operands: &Operands,
) -> Result<()> {
    use cyrus_script::script::original_save::{
        OriginalActorCandidate, OriginalActorExecutionBinding, OriginalCodeCandidate,
        OriginalExecutionPopulation, OriginalExecutionSet,
    };
    let actor_records: Vec<_> = objects
        .iter()
        .filter(|object| object.script_continuation().data != 0)
        .collect();
    let mut actor_executions = Vec::new();
    for owner in &actor_records {
        actor_executions.push(OriginalOwnerContinuation::decode(
            owner,
            locals,
            OriginalActorBinding {
                object_id: owner.object_id,
                runtime_identifier: owner.runtime_identifier(),
                origin: CodeOrigin(owner.script_continuation().data),
                tasks: tasks(owner.task_slots(), operands)?,
            },
            sources,
        )?);
    }
    let mut code_executions = Vec::new();
    for owner in codes {
        code_executions.push(OriginalOwnerContinuation::decode_code(
            owner,
            locals,
            OriginalCodeBinding {
                owner_id: owner.owner_id,
                origin: CodeOrigin(owner.script_continuation().data),
                tasks: tasks(owner.task_slots(), operands)?,
            },
            sources,
        )?);
    }
    // Change every independently retained pool allocation, including receiverless owners.
    let words: Vec<_> = locals
        .bind_offset(0, locals.encode().len() / 4)?
        .iter()
        .map(|word| word.wrapping_add(37))
        .collect();
    let pool = SaveScriptLocals::from(words.clone());
    let origins = actor_records
        .iter()
        .map(|owner| CodeOrigin(owner.script_continuation().data))
        .chain(
            codes
                .iter()
                .map(|owner| CodeOrigin(owner.script_continuation().data)),
        );
    for (execution, origin) in actor_executions
        .iter_mut()
        .chain(&mut code_executions)
        .zip(origins)
    {
        let mut state = execution.vm.continuation(origin, sources)?;
        for value in &mut state.variables {
            *value = cyrus_soup::ScriptValue::Integer(value.integer()?.wrapping_add(37));
        }
        state.result = state.result.wrapping_add(3);
        for (index, timer) in state.timers.iter_mut().enumerate() {
            *timer = timer.wrapping_add(41);
            execution.invocation_words[index] = [index as u32, 91, u32::MAX, 73];
        }
        execution.vm =
            cyrus_soup::persistence::Snapshot::from_continuation(origin, state, sources)?;
    }
    let population = || -> Result<OriginalExecutionPopulation<'_>> {
        Ok(OriginalExecutionPopulation {
            world: scripts.world,
            content_id: &scripts.content_id,
            authored_locals: &pool,
            actors: actor_records
                .iter()
                .zip(&actor_executions)
                .map(|(owner, execution)| {
                    Ok(OriginalActorCandidate {
                        binding: OriginalActorExecutionBinding {
                            actor: OriginalActorBinding {
                                object_id: owner.object_id,
                                runtime_identifier: owner.runtime_identifier(),
                                origin: CodeOrigin(owner.script_continuation().data),
                                tasks: tasks(owner.task_slots(), operands)?,
                            },
                            local_offset: owner.script_local_offset(),
                        },
                        execution,
                    })
                })
                .collect::<Result<_>>()?,
            codes: codes
                .iter()
                .zip(&code_executions)
                .map(|(owner, execution)| {
                    Ok(OriginalCodeCandidate {
                        binding: OriginalCodeBinding {
                            owner_id: owner.owner_id,
                            origin: CodeOrigin(owner.script_continuation().data),
                            tasks: tasks(owner.task_slots(), operands)?,
                        },
                        local_offset: owner.script_local_offset(),
                        execution,
                    })
                })
                .collect::<Result<_>>()?,
        })
    };
    let before_pool = pool.clone();
    let before_objects = objects.to_vec();
    let before_codes = codes.to_vec();
    let before_vms: Vec<_> = actor_executions
        .iter()
        .chain(&code_executions)
        .map(|execution| serde_json::to_value(&execution.vm))
        .collect::<std::result::Result<_, _>>()?;
    let admitted = OriginalExecutionSet::validate(scripts, &pool, objects, codes, population()?)?;
    ensure!(
        admitted.world() == scripts.world && admitted.content_id() == scripts.content_id,
        "admitted identity lost"
    );
    ensure!(
        admitted.authored_locals() == pool.encode()
            && admitted.actors().len() == actor_executions.len()
            && admitted.codes().len() == code_executions.len(),
        "complete population/pool lost"
    );
    for (actor, execution) in admitted.actors().iter().zip(&actor_executions) {
        ensure!(
            actor.tasks.map(|task| task.variables) == execution.invocation_words,
            "actor six sets lost"
        );
    }
    for ((_, code), execution) in admitted.codes().iter().zip(&code_executions) {
        ensure!(
            code.tasks.map(|task| task.variables) == execution.invocation_words,
            "code six sets lost"
        );
    }
    let packed = admitted.encode_code_owners(codes)?;
    let packed_records = parse_save_code_owners(&packed)?;
    ensure!(packed_records.len() == codes.len(), "packed census changed");
    ensure!(
        packed != encode_save_code_owners(codes),
        "changed execution not encoded"
    );
    for ((record, original), expected) in packed_records.iter().zip(codes).zip(&code_executions) {
        let binding = OriginalCodeBinding {
            owner_id: original.owner_id,
            origin: CodeOrigin(original.script_continuation().data),
            tasks: tasks(original.task_slots(), operands)?,
        };
        ensure!(
            record.owner_id == original.owner_id
                && record.script_local_offset() == original.script_local_offset(),
            "packed ownership changed"
        );
        let imported = OriginalOwnerContinuation::decode_code(record, &pool, binding, sources)?;
        ensure!(
            serde_json::to_value(&imported.vm)? == serde_json::to_value(&expected.vm)?
                && imported.invocation_words == expected.invocation_words,
            "changed packed SMCO import lost continuation/task state"
        );
        // Restoring the original execution must restore every retained byte,
        // including fields opaque to Cyrus, not merely semantic readback.
        let mut restored = record.clone();
        restored.replace_execution(original.script_continuation(), original.task_slots())?;
        ensure!(
            &restored == original,
            "packed replacement altered unrelated fields"
        );
    }
    let mut stale = codes.to_vec();
    stale[0].owner_id = stale[0].owner_id.wrapping_add(1);
    let stale_before = stale.clone();
    ensure!(
        admitted.encode_code_owners(&stale).is_err() && stale == stale_before,
        "stale owner accepted or mutated"
    );
    let mut stale = codes.to_vec();
    let mut changed = stale[0].script_continuation();
    changed.result = changed.result.wrapping_add(1);
    let tasks = stale[0].task_slots();
    stale[0].replace_execution(changed, tasks)?;
    let stale_before = stale.clone();
    ensure!(
        admitted.encode_code_owners(&stale).is_err() && stale == stale_before,
        "post-admission record mutation accepted or mutated"
    );
    ensure!(
        admitted.encode_code_owners(&codes[1..]).is_err(),
        "missing packed owner accepted"
    );
    let mut extra = codes.to_vec();
    extra.push(codes[0].clone());
    ensure!(
        admitted.encode_code_owners(&extra).is_err(),
        "duplicate packed owner accepted"
    );
    let decoded_pool = parse_save_script_locals(admitted.authored_locals())?;
    let mut reordered = population()?;
    reordered.actors.reverse();
    reordered.codes.reverse();
    let reordered_set =
        OriginalExecutionSet::validate(scripts, &decoded_pool, objects, codes, reordered)?;
    ensure!(
        reordered_set.authored_locals() == admitted.authored_locals()
            && reordered_set.encode_code_owners(codes)? == packed,
        "independent traversal changed pool or packed owner identity/order"
    );
    let mut changed_install = scripts.clone();
    let definition = changed_install
        .actors
        .values_mut()
        .find(|definition| definition.code_origin == actor_records[0].script_continuation().data)
        .context("fixture actor absent")?;
    definition.program.variables[0] = definition.program.variables[0].wrapping_add(1);
    ensure!(
        OriginalExecutionSet::validate(&changed_install, &pool, objects, codes, population()?)
            .is_err(),
        "claimed source identity bypassed exact program check"
    );
    let mut duplicated_records = objects.to_vec();
    duplicated_records.push((*actor_records[0]).clone());
    ensure!(
        OriginalExecutionSet::validate(scripts, &pool, &duplicated_records, codes, population()?)
            .is_err(),
        "duplicate saved actor accepted"
    );
    let mut extra_pool = words.clone();
    extra_pool.push(9);
    ensure!(
        OriginalExecutionSet::validate(
            scripts,
            &SaveScriptLocals::from(extra_pool),
            objects,
            codes,
            population()?
        )
        .is_err(),
        "foreign pool tail accepted"
    );
    let mut wrong = population()?;
    wrong.world = wrong.world.wrapping_add(1);
    ensure!(
        OriginalExecutionSet::validate(scripts, &pool, objects, codes, wrong).is_err(),
        "foreign world accepted"
    );
    let mut wrong = population()?;
    wrong.content_id = "foreign-content";
    ensure!(
        OriginalExecutionSet::validate(scripts, &pool, objects, codes, wrong).is_err(),
        "foreign content accepted"
    );
    let mut wrong = population()?;
    wrong.actors.pop();
    ensure!(
        OriginalExecutionSet::validate(scripts, &pool, objects, codes, wrong).is_err(),
        "missing actor accepted"
    );
    let mut wrong = population()?;
    wrong.codes.pop();
    ensure!(
        OriginalExecutionSet::validate(scripts, &pool, objects, codes, wrong).is_err(),
        "missing code accepted"
    );
    if actor_records.len() > 1 {
        let mut wrong = population()?;
        wrong.actors[0].binding.actor.object_id = wrong.actors[1].binding.actor.object_id;
        wrong.actors[0].binding.actor.runtime_identifier =
            wrong.actors[1].binding.actor.runtime_identifier;
        ensure!(
            OriginalExecutionSet::validate(scripts, &pool, objects, codes, wrong).is_err(),
            "duplicate native actor accepted"
        );
    }
    if codes.len() > 1 {
        let mut wrong = population()?;
        wrong.codes[0].binding.owner_id = wrong.codes[1].binding.owner_id;
        ensure!(
            OriginalExecutionSet::validate(scripts, &pool, objects, codes, wrong).is_err(),
            "duplicate native code accepted"
        );
    }
    let mut wrong = population()?;
    wrong.codes[0].local_offset = Some(wrong.codes[0].local_offset.unwrap_or(0).wrapping_add(4));
    ensure!(
        OriginalExecutionSet::validate(scripts, &pool, objects, codes, wrong).is_err(),
        "redirected code pool accepted"
    );
    let mut wrong = population()?;
    wrong.actors[0].binding.actor.tasks[0] = None;
    // Use a guaranteed task-presence mismatch even when the first original slot is empty.
    let current_tasks = actor_executions[0]
        .vm
        .continuation(
            CodeOrigin(actor_records[0].script_continuation().data),
            sources,
        )?
        .tasks;
    if current_tasks[0].is_none() {
        wrong.actors[0].binding.actor.tasks[0] = Some(ContinuationTask {
            token: 999,
            source: *operands.values().next().context("task source absent")?,
        });
    }
    ensure!(
        OriginalExecutionSet::validate(scripts, &pool, objects, codes, wrong).is_err(),
        "cross-record task mismatch accepted"
    );
    for owner in [
        actor_records[0].script_local_offset(),
        codes[0].script_local_offset(),
    ] {
        let offset = owner.context("fixture lacks independently retained local range")?;
        let mut wrong = words.clone();
        wrong[offset as usize / 4] = wrong[offset as usize / 4].wrapping_add(1);
        let inconsistent_pool = SaveScriptLocals::from(wrong);
        let mut inconsistent_native = population()?;
        inconsistent_native.authored_locals = &inconsistent_pool;
        ensure!(
            OriginalExecutionSet::validate(
                scripts,
                &inconsistent_pool,
                objects,
                codes,
                inconsistent_native
            )
            .is_err(),
            "inconsistent cross-record pool accepted"
        );
    }
    let mut short = words.clone();
    short.pop();
    ensure!(
        OriginalExecutionSet::validate(
            scripts,
            &SaveScriptLocals::from(short),
            objects,
            codes,
            population()?
        )
        .is_err(),
        "incomplete complete pool accepted"
    );
    ensure!(
        objects == before_objects && codes == before_codes && pool == before_pool,
        "rejection mutated records or pool"
    );
    let after: Vec<_> = actor_executions
        .iter()
        .chain(&code_executions)
        .map(|execution| serde_json::to_value(&execution.vm))
        .collect::<std::result::Result<_, _>>()?;
    ensure!(after == before_vms, "rejection mutated native execution");
    eprintln!(
        "combined world{} admission: {} actors, {} code owners, {} complete pool words",
        scripts.world,
        admitted.actors().len(),
        admitted.codes().len(),
        words.len()
    );
    Ok(())
}
