//! Public owner staging and exact compact allocation binding against supplied saves.
//! This does not establish complete native-service or session restoration.
#![cfg(feature = "original-save-import")]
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
        OriginalOwnerContinuation::decode(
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
        actors += 1;
    }
    Ok(actors)
}
