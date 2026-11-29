//! Execution admission supplements every remaining complete-slot inverse guard.
use anyhow::{Result, ensure};
use cyrus::original_slot::{
    CompleteSlot, CompleteSlotValidator, FileLayout, SlotLayout,
    execution::{ExecutionRecords, ExecutionValidator},
    request::ExportRequest,
};
use cyrus_assets::script::*;
use cyrus_script::script::original_save::OriginalExecutionPopulation;
use cyrus_soup::program::Definition;
use rgpre::import::savegame::*;
use std::collections::BTreeMap;

fn scripts(world: u32) -> Scripts {
    Scripts {
        version: 30,
        weapons: Default::default(),
        torches: Default::default(),
        camera: Default::default(),
        combat_attacks: vec![],
        combat_defenses: vec![],
        in_combat_threshold: None,
        lineup_distance: None,
        view_distance: None,
        texture_frames: Default::default(),
        non_engaged_spacing: None,
        combat_clank_effects: [None; 2],
        node_timer: None,
        dialogue: DialogueSettings {
            menu_start: [0; 2],
            max_menu_items: 1,
            max_dialog_lines: 1,
            max_text_width: 1,
            menu_traverse_delay: 1,
            print_text: true,
            use_speech: true,
            max_distance: 1,
            rtx_filename: String::new(),
        },
        player_distance_override: false,
        updates: UpdateSettings {
            rope: None,
            ropes_load: Some(true),
            fall_death_ticks: 1,
            fall_landing: None,
            dummy_model_manager: false,
            task_system: true,
            animation_system: true,
            disable_slaves: false,
            disable_master_slaves: false,
            final_version: false,
        },
        clock: ClockSettings {
            normal_frame_rate: 12,
            min_frame_rate: 6,
            max_frame_rate: 300,
            use_smooth_fps: true,
            use_smooth_divisor: true,
        },
        actor_pool_capacity: 10,
        content_id: "test-content".into(),
        shells: vec![],
        world,
        definition: Definition {
            functions: vec![],
            flags: vec![],
            references: vec![],
            attributes: vec![],
        },
        actors: BTreeMap::new(),
        instances: vec![],
        unsupported: BTreeMap::new(),
    }
}
fn game(world: u32) -> SaveGame {
    let mut metadata = vec![0; 272];
    metadata[..4].copy_from_slice(b"1.31");
    metadata[140..144].copy_from_slice(&world.to_le_bytes());
    let sections = vec![
        SaveSection {
            name: *b"SVGM",
            data: metadata,
        },
        SaveSection {
            name: *b"SMOB",
            data: vec![],
        },
        SaveSection {
            name: *b"SMCO",
            data: vec![],
        },
        SaveSection {
            name: *b"SVRG",
            data: vec![0; 4],
        },
    ];
    parse_savegame_file(&encode_savegame_file(&sections).unwrap()).unwrap()
}
fn proof(game: &SaveGame) -> Result<ExecutionRecords> {
    let scripts = scripts(game.metadata.world_id);
    let pool = SaveScriptLocals::from(vec![0]);
    ExecutionRecords::validate(
        game,
        &scripts,
        OriginalExecutionPopulation {
            world: scripts.world,
            content_id: &scripts.content_id,
            authored_locals: &pool,
            actors: vec![],
            codes: vec![],
        },
    )
}
struct Residual {
    game: SaveGame,
    reject: bool,
}
impl CompleteSlotValidator for Residual {
    fn layout(&self) -> Result<SlotLayout> {
        Ok(SlotLayout {
            files: BTreeMap::from([(
                "SAVEGAME.SAV".into(),
                FileLayout {
                    world: self.game.metadata.world_id,
                    records: self.game.sections.iter().map(|r| r.name).collect(),
                },
            )]),
            logbook: false,
        })
    }
    fn validate_record(&self, _file: &str, _world: u32, _record: &SaveSection) -> Result<()> {
        ensure!(
            !self.reject,
            "packed object/native services remain unsupported"
        );
        Ok(())
    }
    fn validate_slot(&self, _slot: &SaveSlot) -> Result<()> {
        Ok(())
    }
}
fn slot(game: SaveGame) -> SaveSlot {
    SaveSlot {
        game,
        maps: BTreeMap::new(),
        logbook: None,
    }
}

#[test]
fn execution_proof_composes_with_complete_residual_admission() -> Result<()> {
    let game = game(1);
    let residual = Residual {
        game: game.clone(),
        reject: false,
    };
    let validator = ExecutionValidator::new(&residual, [proof(&game)?])?;
    CompleteSlot::validate(&slot(game), &validator)?;
    Ok(())
}
#[test]
fn missing_duplicate_and_foreign_world_proofs_reject() -> Result<()> {
    let game = game(1);
    let residual = Residual {
        game: game.clone(),
        reject: false,
    };
    assert!(ExecutionValidator::new(&residual, []).is_err());
    assert!(ExecutionValidator::new(&residual, [proof(&game)?, proof(&game)?]).is_err());
    assert!(ExecutionValidator::new(&residual, [proof(&self::game(20))?]).is_err());
    Ok(())
}
#[test]
fn post_admission_script_record_changes_reject_before_destination_inspection() -> Result<()> {
    let original = game(1);
    for name in [*b"SVRG", *b"SMOB", *b"SMCO"] {
        let residual = Residual {
            game: original.clone(),
            reject: false,
        };
        let validator = ExecutionValidator::new(&residual, [proof(&original)?])?;
        let mut changed = original.clone();
        changed
            .sections
            .iter_mut()
            .find(|r| r.name == name)
            .unwrap()
            .data
            .push(1);
        let root = tempfile::tempdir()?;
        let absent = root.path().join("absent");
        let error = ExportRequest::prepare(&absent, 1, || {
            CompleteSlot::validate(&slot(changed), &validator)
        })
        .unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("world 1") && message.contains(&*String::from_utf8_lossy(&name)));
        assert!(!absent.exists());
        assert_eq!(std::fs::read_dir(root.path())?.count(), 0);
    }
    Ok(())
}
#[test]
fn execution_admission_cannot_replace_missing_packed_inverse() -> Result<()> {
    let game = game(1);
    let residual = Residual {
        game: game.clone(),
        reject: true,
    };
    let validator = ExecutionValidator::new(&residual, [proof(&game)?])?;
    let error = CompleteSlot::validate(&slot(game), &validator).unwrap_err();
    assert!(format!("{error:#}").contains("packed object/native services remain unsupported"));
    Ok(())
}
#[test]
fn incomplete_or_duplicate_script_record_groups_are_contextual_errors() {
    let original = game(20);
    for name in [*b"SVRG", *b"SMOB", *b"SMCO"] {
        let mut missing = original.clone();
        missing.sections.retain(|r| r.name != name);
        let error = proof(&missing).err().unwrap();
        assert!(format!("{error:#}").contains("world 20"));
        let mut duplicate = original.clone();
        duplicate.sections.push(
            original
                .sections
                .iter()
                .find(|r| r.name == name)
                .unwrap()
                .clone(),
        );
        assert!(proof(&duplicate).is_err());
    }
}
#[test]
fn native_pool_and_world_identity_are_required_before_admission() {
    let game = game(1);
    let scripts = scripts(1);
    let pool = SaveScriptLocals::from(vec![7]);
    for world in [1, 20] {
        let error = ExecutionRecords::validate(
            &game,
            &scripts,
            OriginalExecutionPopulation {
                world,
                content_id: &scripts.content_id,
                authored_locals: &pool,
                actors: vec![],
                codes: vec![],
            },
        )
        .err()
        .unwrap();
        assert!(format!("{error:#}").contains("world 1"));
    }
}

#[test]
fn authentic_worlds_require_current_native_actor_and_code_execution() -> Result<()> {
    use anyhow::Context;
    use cyrus_script::script::original_save::{
        OriginalActorBinding, OriginalActorCandidate, OriginalActorExecutionBinding,
        OriginalCodeBinding, OriginalCodeCandidate, OriginalOwnerContinuation,
    };
    use cyrus_soup::{
        CodeOrigin, TaskSource, Thread,
        persistence::ContinuationTask,
        program::{CallKind, Operation},
    };
    use std::sync::Arc;
    let Some(install) = std::env::var_os("REDGUARD_DIR") else {
        eprintln!("SKIP execution records: REDGUARD_DIR required");
        return Ok(());
    };
    let Some(fixtures) = std::env::var_os("REDGUARD_ORIGINAL_SAVE_INSTALL") else {
        eprintln!("SKIP execution records: REDGUARD_ORIGINAL_SAVE_INSTALL required");
        return Ok(());
    };
    let install = cyrus_assets::install::GameInstall::locate(Some(std::path::Path::new(&install)))?;
    let worlds = cyrus_assets::scene::read_worlds(&install)?;
    let mut seen = std::collections::BTreeSet::new();
    let mut checked_actor = false;
    let mut checked_code = false;
    for entry in std::fs::read_dir(std::path::Path::new(&fixtures).join("SAVEGAME"))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let slot = load_save_slot(entry.path())?;
        let world = slot.game.metadata.world_id;
        if ![1, 20].contains(&world) || !seen.insert(world) {
            continue;
        }
        let world_entry = worlds
            .entries
            .iter()
            .find(|e| e.index == world)
            .context("installed saved world missing")?;
        let filename = world_entry
            .map
            .rsplit(['\\', '/'])
            .next()
            .context("map filename missing")?;
        let map = rgpre::import::rgm::parse_rgm_file(&std::fs::read(
            cyrus_assets::scene::find_file(&install.root.join("maps"), filename)
                .context("installed map missing")?,
        )?)?;
        let scripts = cyrus_assets::script_export::prepare(&map, &install.root, world)?;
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
        // Fixture restoration supplies independent native snapshots and task identities.
        let tasks = |slots: [SaveTaskSlot; 6]| -> Result<[Option<ContinuationTask>; 6]> {
            let mut tasks = [None; 6];
            for (index, slot) in slots.into_iter().enumerate() {
                if slot.callback != 0 {
                    tasks[index] = Some(ContinuationTask {
                        token: index as u64 + 1,
                        source: *operands
                            .get(&slot.callback)
                            .context("installed callback missing")?,
                    });
                }
            }
            Ok(tasks)
        };
        let record = |name| -> Result<&[u8]> {
            Ok(&slot
                .game
                .sections
                .iter()
                .find(|r| r.name == name)
                .context("fixture record missing")?
                .data)
        };
        let pool = parse_save_script_locals(record(*b"SVRG")?)?;
        let objects = parse_save_objects(record(*b"SMOB")?)?;
        let owners: Vec<_> = objects
            .iter()
            .filter(|o| o.script_continuation().data != 0)
            .collect();
        let codes = parse_save_code_owners(record(*b"SMCO")?)?;
        let actor_binding = |o: &SaveObject| -> Result<OriginalActorBinding> {
            Ok(OriginalActorBinding {
                object_id: o.object_id,
                runtime_identifier: o.runtime_identifier(),
                origin: CodeOrigin(o.script_continuation().data),
                tasks: tasks(o.task_slots())?,
            })
        };
        let code_binding = |o: &SaveCodeOwner| -> Result<OriginalCodeBinding> {
            Ok(OriginalCodeBinding {
                owner_id: o.owner_id,
                origin: CodeOrigin(o.script_continuation().data),
                tasks: tasks(o.task_slots())?,
            })
        };
        let mut actors = owners
            .iter()
            .map(|o| OriginalOwnerContinuation::decode(o, &pool, actor_binding(o)?, &sources))
            .collect::<Result<Vec<_>>>()?;
        let mut native_codes = codes
            .iter()
            .map(|o| OriginalOwnerContinuation::decode_code(o, &pool, code_binding(o)?, &sources))
            .collect::<Result<Vec<_>>>()?;
        let validate = |actors: &[OriginalOwnerContinuation],
                        native_codes: &[OriginalOwnerContinuation]|
         -> Result<ExecutionRecords> {
            ExecutionRecords::validate(
                &slot.game,
                &scripts,
                OriginalExecutionPopulation {
                    world,
                    content_id: &scripts.content_id,
                    authored_locals: &pool,
                    actors: owners
                        .iter()
                        .zip(actors)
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
                        .zip(native_codes)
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
        };
        validate(&actors, &native_codes)?;
        if let Some(actor) = actors.first_mut() {
            actor.invocation_words[0][0] ^= 1;
            checked_actor = true;
        }
        if !actors.is_empty() {
            let error = validate(&actors, &native_codes)
                .err()
                .context("stale SMOB accepted")?;
            ensure!(
                format!("{error:#}").contains("SMOB"),
                "actor error context missing"
            );
            actors[0].invocation_words[0][0] ^= 1;
        }
        if let Some(code) = native_codes.first_mut() {
            code.invocation_words[0][0] ^= 1;
            checked_code = true;
        }
        if !native_codes.is_empty() {
            let error = validate(&actors, &native_codes)
                .err()
                .context("stale SMCO accepted")?;
            ensure!(
                format!("{error:#}").contains("SMCO"),
                "code error context missing"
            );
        }
    }
    ensure!(
        seen == std::collections::BTreeSet::from([1, 20]),
        "authentic worlds1/20 required"
    );
    ensure!(
        checked_actor && checked_code,
        "nonempty actor/code execution required"
    );
    Ok(())
}

#[test]
fn retained_worlds_cannot_reuse_the_active_world_execution_proof() -> Result<()> {
    struct Worlds(SlotLayout);
    impl CompleteSlotValidator for Worlds {
        fn layout(&self) -> Result<SlotLayout> {
            Ok(self.0.clone())
        }
        fn validate_record(&self, _file: &str, _world: u32, _record: &SaveSection) -> Result<()> {
            Ok(())
        }
        fn validate_slot(&self, _slot: &SaveSlot) -> Result<()> {
            Ok(())
        }
    }
    let active = game(20);
    let retained = game(1);
    let files = [
        ("SAVEGAME.SAV".into(), &active),
        ("ISLAND.TSG".into(), &retained),
    ]
    .into_iter()
    .map(|(file, game)| {
        (
            file,
            FileLayout {
                world: game.metadata.world_id,
                records: game.sections.iter().map(|r| r.name).collect(),
            },
        )
    })
    .collect();
    let remaining = Worlds(SlotLayout {
        files,
        logbook: false,
    });
    assert!(ExecutionValidator::new(&remaining, [proof(&active)?]).is_err());
    let validator = ExecutionValidator::new(&remaining, [proof(&active)?, proof(&retained)?])?;
    let mut slot = slot(active);
    slot.maps.insert("ISLAND.TSG".into(), retained);
    CompleteSlot::validate(&slot, &validator)?;
    slot.maps
        .get_mut("ISLAND.TSG")
        .unwrap()
        .sections
        .iter_mut()
        .find(|r| r.name == *b"SVRG")
        .unwrap()
        .data[0] = 1;
    let error = CompleteSlot::validate(&slot, &validator).unwrap_err();
    assert!(format!("{error:#}").contains("ISLAND.TSG world 1 SVRG"));
    Ok(())
}
