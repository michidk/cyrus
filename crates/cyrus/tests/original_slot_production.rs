//! Snapshot-bound complete-slot production keeps all residual inverses mandatory.
use anyhow::{Context, Result, ensure};
use bevy::{
    asset::{AssetApp, AssetPlugin},
    audio::AudioSource,
    prelude::{App, Assets, MinimalPlugins, Name, State, Transform, Visibility},
};
use cyrus::original_slot::{
    FileLayout, SlotLayout,
    assembly::SavedImages,
    journal::NativeJournalValidator,
    production::{NativeSlotProducer, NativeSlotValidator},
    request::{ExportDecision, ExportOutcome, ExportRequest},
};
use cyrus_assets::{animation::Animations, hud::HudAsset, install::GameInstall, script::Scripts};
use cyrus_audio::sound::{Panned, SoundPlugin, dialogue::DialogueClip};
use cyrus_game::{
    preferences::{PreferenceKey, PreferenceStore, Preferences},
    random::EngineRandom,
};
use cyrus_script::{
    player::{
        Player, data::PlayerScene, input::PlayerToggles, placement::*, runtime::PlayerRuntime,
    },
    script::*,
};
use cyrus_session::*;
use rgpre::import::savegame::*;
use std::{collections::BTreeMap, path::Path};
#[path = "../../cyrus-session/tests/original_runtime_support/host.rs"]
mod host;
#[path = "../../cyrus-session/tests/original_runtime_support/inputs.rs"]
mod inputs;

struct NoWrites;
impl PreferenceStore for NoWrites {
    fn load(&self, _: PreferenceKey) -> Result<Option<String>> {
        Ok(None)
    }
    fn save(&self, _: PreferenceKey, _: &str) -> Result<()> {
        anyhow::bail!("fixture wrote preferences")
    }
}

// This exact-state fixture witness is deliberately not a native inverse implementation.
struct Witness<'a> {
    snapshot: &'a RuntimeSessionSnapshot,
    compass: bool,
    proposed: SaveSlot,
    reject: bool,
}
impl Witness<'_> {
    fn check(&self, native: &RuntimeSessionSnapshot) -> Result<()> {
        ensure!(
            std::ptr::eq(native, self.snapshot),
            "foreign native fixture capture"
        );
        Ok(())
    }
}
impl NativeSlotValidator for Witness<'_> {
    fn layout(&self, native: &RuntimeSessionSnapshot) -> Result<SlotLayout> {
        self.check(native)?;
        Ok(SlotLayout {
            files: std::iter::once(("SAVEGAME.SAV".to_owned(), &self.proposed.game))
                .chain(self.proposed.maps.iter().map(|(f, g)| (f.clone(), g)))
                .map(|(f, g)| {
                    (
                        f,
                        FileLayout {
                            world: g.metadata.world_id,
                            records: g.sections.iter().map(|r| r.name).collect(),
                        },
                    )
                })
                .collect(),
            logbook: self.proposed.logbook.is_some(),
        })
    }
    fn validate_record(
        &self,
        native: &RuntimeSessionSnapshot,
        file: &str,
        world: u32,
        record: &SaveSection,
    ) -> Result<()> {
        self.check(native)?;
        ensure!(
            !self.reject,
            "SMOB native-service residual inverse unsupported"
        );
        if file == "SAVEGAME.SAV" && record.name == *b"SVG2" {
            ensure!(
                (SaveSessionGlobals::parse(&record.data)?.compass_display != 0) == self.compass,
                "native compass differs from proposed SVG2"
            );
        }
        let game = if file == "SAVEGAME.SAV" {
            &self.proposed.game
        } else {
            self.proposed
                .maps
                .get(file)
                .context("foreign fixture file")?
        };
        let matches = if file == "SAVEGAME.SAV" && record.name == *b"SVG2" {
            // The independent journal adapter owns tag comparison. This fixture
            // witness admits only the other SVG2 fields, so it cannot mask that guard.
            let expected = SaveSessionGlobals::parse(
                &game
                    .sections
                    .iter()
                    .find(|r| r.name == *b"SVG2")
                    .context("fixture SVG2 absent")?
                    .data,
            )?;
            let mut remaining = SaveSessionGlobals::parse(&record.data)?;
            remaining.journal_tags = expected.journal_tags;
            remaining == expected
        } else {
            game.sections.contains(record)
        };
        ensure!(
            game.metadata.world_id == world && matches,
            "unsupported changed native fixture record"
        );
        Ok(())
    }
    fn validate_slot(&self, native: &RuntimeSessionSnapshot, proposed: &SaveSlot) -> Result<()> {
        self.check(native)?;
        let mut remaining = proposed.clone();
        // NativeJournalValidator owns text admission; this witness cannot mask it.
        remaining.logbook = self.proposed.logbook.clone();
        ensure!(
            remaining == self.proposed,
            "cross-file native fixture mismatch"
        );
        Ok(())
    }
}

// Actual journal writes succeed in this isolated native owner; install files are untouched.
struct JournalWrites;
impl PreferenceStore for JournalWrites {
    fn load(&self, _: PreferenceKey) -> Result<Option<String>> {
        Ok(None)
    }
    fn save(&self, _: PreferenceKey, _: &str) -> Result<()> {
        Ok(())
    }
}

#[test]
fn authentic_active_and_retained_payloads_require_one_native_capture_and_exact_proposal()
-> Result<()> {
    let (Some(install), Some(fixtures)) = (
        std::env::var_os("REDGUARD_DIR"),
        std::env::var_os("REDGUARD_ORIGINAL_SAVE_DIR"),
    ) else {
        eprintln!(
            "SKIP native slot production: REDGUARD_DIR and REDGUARD_ORIGINAL_SAVE_DIR required"
        );
        return Ok(());
    };
    let install = GameInstall::locate(Some(Path::new(&install)))?;
    let files = cyrus_assets::native::Files::open(&install)?;
    let data = cyrus_assets::game::prepare(&files, "hud/overlay.hud")?;
    let hud: HudAsset = serde_json::from_slice(&data["hud/overlay.hud"])?;
    let preferences = Preferences::new(NoWrites);
    let worlds = cyrus_assets::scene::read_worlds(&install)?;
    let mut seen = std::collections::BTreeSet::new();
    let mut retained = 0;
    for entry in std::fs::read_dir(fixtures)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let slot = load_save_slot(entry.path())?;
        let id = slot.game.metadata.world_id;
        if ![1, 20].contains(&id) || !seen.insert(id) {
            continue;
        }
        let installed = inputs::InstalledSources::load(&slot, &files, &install)?;
        let sources = installed.sources();
        let allocations = installed.allocations();
        let host = host::prepare_host(
            installed.prior(id)?,
            &sources,
            &installed.player_bytes,
            &hud,
            &preferences,
            id,
        )?;
        assert!(host.loaded_worlds.contains_key(&id));
        assert!(
            host.app
                .world()
                .resource::<Assets<Animations>>()
                .contains(&host.animation)
        );
        assert!(
            host.app
                .world()
                .resource::<Assets<PlayerScene>>()
                .contains(&host.scene)
        );
        let prior = RuntimeSessionSnapshot::capture(host.app.world(), &sources, &hud)?;
        let admitted = prior.prepare_original(
            LogicalSessionRestoreInputs {
                sources: &sources,
                last_generation: 20,
                hud: &hud,
                preferences: &preferences,
                bios_tick: 100,
            },
            OriginalSessionImport {
                slot: &slot,
                sources: &sources,
                allocations: &allocations,
                hud: &hud,
                preferences: &preferences,
            },
        )?;
        let mut native = serde_json::to_value(admitted.snapshot())?;
        let native_hud = ScriptHud::from_snapshot(
            &hud,
            &preferences,
            serde_json::from_value(native["logical"]["hud"].clone())?,
        )?;
        native_hud.compass_input(false, CompassUse::Blocked);
        let compass = native_hud.compass_input(true, CompassUse::Accepted);
        native["logical"]["hud"] = serde_json::to_value(native_hud.snapshot()?)?;
        // Exercise the actual native AddLog owner with an unknown installed label.
        // It retains the tag without writing text, exactly as the service contract requires.
        let mut journal = Journal::from_snapshot(
            &hud,
            &Preferences::new(JournalWrites),
            serde_json::from_value(native["logical"]["hud"]["journal"].clone())?,
        )?;
        let before = journal.snapshot()?.original_tags(&hud)?;
        let tag = (1..i32::MAX)
            .find(|tag| {
                !before.as_words().contains(&(*tag as u32))
                    && std::str::from_utf8(&tag.to_le_bytes())
                        .ok()
                        .is_none_or(|label| !hud.labels.contains_key(label))
            })
            .context("no unused journal tag")?;
        journal.add_log(tag)?;
        let label = hud
            .labels
            .iter()
            .find(|(label, text)| {
                label.starts_with('$')
                    && label.len() == 4
                    && !text.is_empty()
                    && text.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
                    && !before
                        .as_words()
                        .contains(&u32::from_le_bytes(label.as_bytes().try_into().unwrap()))
            })
            .context("required unused installed journal label absent")?
            .0;
        journal.add_log(i32::from_le_bytes(label.as_bytes().try_into()?))?;
        journal.append_manual("NATIVE JOURNAL\rCONTINUED\x0bTEXT")?;
        native["logical"]["hud"]["journal"] = serde_json::to_value(journal.snapshot()?)?;
        let snapshot: RuntimeSessionSnapshot = serde_json::from_value(native)?;
        let snapshot = &snapshot;
        retained += slot.maps.len();
        let captured = snapshot.original_journal(&hud)?;
        let mut proposed = slot.clone();
        proposed.logbook = captured.logbook().map(<[u8]>::to_vec);
        assert_ne!(proposed.logbook, slot.logbook);
        // Change a typed, fully re-encoded record. The witness independently
        // admits these exact fixture values; no live globals inverse is claimed.
        let record = proposed
            .game
            .sections
            .iter_mut()
            .find(|r| r.name == *b"SVG2")
            .context("SVG2 absent")?;
        let mut globals = SaveSessionGlobals::parse(&record.data)?;
        globals.compass_display = i32::from(compass);
        let captured_tags = snapshot.original_journal_tags(&hud)?;
        ensure!(
            captured_tags != before,
            "required changed native tag history absent"
        );
        globals.journal_tags = *captured_tags.as_words();
        record.data = globals.encode();
        let witness = Witness {
            snapshot,
            compass,
            proposed: proposed.clone(),
            reject: false,
        };
        let journal_validator = NativeJournalValidator::new(snapshot, &hud, &witness)?;
        let mut replaced = slot.clone();
        journal_validator.replace_slot(&mut replaced)?;
        assert_eq!(replaced.logbook, proposed.logbook);
        assert_eq!(replaced.maps, slot.maps);
        for mutation in [
            None,
            Some(b"9,STALE\r\n".to_vec()),
            Some(b"7,BAD\0ENCODING".to_vec()),
        ] {
            let mut invalid = proposed.clone();
            invalid.logbook = mutation;
            witness.validate_slot(snapshot, &invalid)?;
            assert!(journal_validator.validate_slot(snapshot, &invalid).is_err());
        }
        let mut invalid = slot.clone();
        invalid.game.metadata.world_id = 999;
        let unchanged = invalid.clone();
        assert!(journal_validator.replace_slot(&mut invalid).is_err());
        assert_eq!(invalid, unchanged);
        let mut patched = slot.game.clone();
        journal_validator.replace_current(&mut patched)?;
        let original_svg = slot
            .game
            .sections
            .iter()
            .find(|r| r.name == *b"SVG2")
            .unwrap();
        let patched_svg = patched
            .sections
            .iter()
            .find(|r| r.name == *b"SVG2")
            .unwrap();
        let mut expected_svg = SaveSessionGlobals::parse(&original_svg.data)?;
        expected_svg.journal_tags = *captured_tags.as_words();
        assert_eq!(patched_svg.data, expected_svg.encode());
        let mut stale_journal = proposed
            .game
            .sections
            .iter()
            .find(|r| r.name == *b"SVG2")
            .unwrap()
            .clone();
        let mut stale_globals = SaveSessionGlobals::parse(&stale_journal.data)?;
        stale_globals.journal_tags = *before.as_words();
        stale_journal.data = stale_globals.encode();
        witness.validate_record(snapshot, "SAVEGAME.SAV", id, &stale_journal)?;
        assert!(
            journal_validator
                .validate_record(snapshot, "SAVEGAME.SAV", id, &stale_journal)
                .is_err()
        );
        let mut stale_slot = proposed.clone();
        *stale_slot
            .game
            .sections
            .iter_mut()
            .find(|r| r.name == *b"SVG2")
            .unwrap() = stale_journal;
        assert!(
            journal_validator
                .validate_slot(snapshot, &stale_slot)
                .is_err()
        );
        for (original, patched) in slot.game.sections.iter().zip(&patched.sections) {
            if original.name != *b"SVG2" {
                assert_eq!(original, patched);
            }
        }
        // Every failed operation must leave the supplied in-memory document intact.
        for mutation in 0..4 {
            let mut invalid = slot.game.clone();
            match mutation {
                0 => invalid.metadata.world_id = 999,
                1 => invalid.sections.retain(|r| r.name != *b"SVG2"),
                2 => invalid.sections.push(original_svg.clone()),
                _ => invalid
                    .sections
                    .iter_mut()
                    .find(|r| r.name == *b"SVG2")
                    .unwrap()
                    .data
                    .push(0),
            }
            let before = invalid.clone();
            assert!(journal_validator.replace_current(&mut invalid).is_err());
            assert_eq!(invalid, before);
        }
        // Feed the real journal inverse output, with the independently admitted
        // compass update, into production rather than manufacturing table bytes.
        let encoded = patched
            .sections
            .iter_mut()
            .find(|r| r.name == *b"SVG2")
            .unwrap();
        let mut globals = SaveSessionGlobals::parse(&encoded.data)?;
        globals.compass_display = i32::from(compass);
        encoded.data = globals.encode();
        assert_eq!(patched, proposed.game);
        let producer = NativeSlotProducer::new(snapshot, &worlds, &journal_validator)?;
        eprintln!(
            "native slot producer world {id}: native capture and {} retained documents prepared",
            slot.maps.len()
        );
        let proofs = || -> Result<Vec<_>> {
            std::iter::once(("SAVEGAME.SAV", &proposed.game))
                .chain(proposed.maps.iter().map(|(f, g)| (f.as_str(), g)))
                .map(|(f, g)| {
                    if f == "SAVEGAME.SAV" {
                        producer.admit_current(patched.clone(), SavedImages::decode(g)?)
                    } else {
                        producer.admit_world(f, g.clone())
                    }
                })
                .collect()
        };
        producer.validate_proposal(proposed.clone(), proofs()?)?;
        let root = tempfile::tempdir()?;
        let ExportOutcome::Published(result) = ExportRequest::prepare(root.path(), 7, || {
            producer.assemble(proofs()?, journal_validator.logbook())
        })?
        .respond(ExportDecision::SaveNew)?
        else {
            anyhow::bail!("unexpected cancellation")
        };
        let restored_slot = load_save_slot(result.path)?;
        assert_eq!(restored_slot, proposed);
        let record = |name| {
            restored_slot
                .game
                .sections
                .iter()
                .find(|r| r.name == name)
                .context("restored record absent")
        };
        let inventory = parse_save_inventory(
            &record(*b"SVIT")?.data,
            hud.inventory
                .len()
                .checked_sub(1)
                .context("installed inventory empty")?,
        )?;
        let globals = SaveSessionGlobals::parse(&record(*b"SVG2")?.data)?;
        let imported = ScriptHud::from_original_load(
            &native_hud,
            &hud,
            &preferences,
            &inventory,
            &globals,
            restored_slot
                .logbook
                .as_deref()
                .map(std::str::from_utf8)
                .transpose()?,
        )?;
        assert_eq!(
            imported.snapshot_journal()?.original_tags(&hud)?,
            captured_tags
        );
        assert_eq!(
            imported
                .snapshot_journal()?
                .original_journal(&hud)?
                .logbook(),
            captured.logbook()
        );
        assert_eq!(restored_slot.maps, slot.maps);
        assert_ne!(proposed.game, slot.game);
        assert_eq!(proposed.maps, slot.maps);
        let absent = root.path().join("absent");
        for mutation in 0..3 {
            let mut value = serde_json::to_value(snapshot)?;
            let journal = &mut value["logical"]["hud"]["journal"];
            match mutation {
                0 => journal["entries"][0] = serde_json::json!("STALE CURRENT TEXT"),
                1 => journal["original"] = serde_json::Value::Null,
                _ => journal["seen"] = serde_json::json!([]),
            }
            let invalid: RuntimeSessionSnapshot = serde_json::from_value(value)?;
            let error = ExportRequest::prepare(&absent, 7, || {
                NativeJournalValidator::new(&invalid, &hud, &witness)?;
                anyhow::bail!("unexpected native journal admission")
            })
            .err()
            .context("unsupported journal unexpectedly admitted")?;
            assert!(format!("{error:#}").contains("LOGBOOK.TXT"));
            assert!(!absent.exists());
        }
        for mutation in 0..6 {
            let mut bad = proposed.clone();
            match mutation {
                0 => bad
                    .game
                    .sections
                    .iter_mut()
                    .find(|r| r.name == *b"SVG2")
                    .unwrap()
                    .data
                    .push(1),
                1 => bad.logbook = Some(b"unadmitted journal".to_vec()),
                2 => {
                    bad.maps.clear();
                }
                3 => {
                    bad.game.sections.push(SaveSection {
                        name: *b"EXTR",
                        data: vec![],
                    });
                }
                4 => {
                    if let Some(game) = bad.maps.values_mut().next() {
                        game.sections[0].data.push(1);
                    }
                }
                _ => bad.game.sections.swap(1, 2),
            }
            if bad == proposed {
                continue;
            }
            assert!(
                ExportRequest::prepare(&absent, 7, || producer.validate_proposal(bad, proofs()?))
                    .is_err()
            );
            assert!(!absent.exists());
        }
        let mut missing = proofs()?;
        missing.remove(0);
        assert!(
            producer
                .assemble(missing, proposed.logbook.clone())
                .is_err()
        );
        let mut duplicate = proofs()?;
        duplicate.push(producer.admit_world("SAVEGAME.SAV", proposed.game.clone())?);
        assert!(
            producer
                .assemble(duplicate, proposed.logbook.clone())
                .is_err()
        );
        assert!(
            producer
                .admit_world("FOREIGN.TSG", proposed.game.clone())
                .is_err()
        );
        let mut stale = serde_json::to_value(snapshot)?;
        stale["logical"]["random"] = serde_json::json!(123456);
        let stale: RuntimeSessionSnapshot = serde_json::from_value(stale)?;
        assert!(journal_validator.layout(&stale).is_err());
        let stale_witness = Witness {
            snapshot: &stale,
            compass,
            proposed: proposed.clone(),
            reject: false,
        };
        let stale_producer = NativeSlotProducer::new(&stale, &worlds, &stale_witness)?;
        assert!(
            stale_producer
                .assemble(proofs()?, proposed.logbook.clone())
                .is_err()
        );
        if !proposed.maps.is_empty() {
            let mut mixed = proofs()?;
            mixed[0] = stale_producer
                .admit_current(proposed.game.clone(), SavedImages::decode(&proposed.game)?)?;
            assert!(
                stale_producer
                    .assemble(mixed, proposed.logbook.clone())
                    .is_err()
            );
        }
        let unsupported = Witness {
            snapshot,
            compass,
            proposed: proposed.clone(),
            reject: true,
        };
        let unsupported = NativeSlotProducer::new(snapshot, &worlds, &unsupported)?;
        let error = ExportRequest::prepare(&absent, 7, || {
            unsupported.assemble(proofs()?, proposed.logbook.clone())
        })
        .unwrap_err();
        assert!(format!("{error:#}").contains("native-service residual inverse unsupported"));
        assert!(!absent.exists());
        let mut missing_record = proposed.game.clone();
        missing_record.sections.retain(|r| r.name != *b"SVG2");
        assert!(
            producer
                .admit_world("SAVEGAME.SAV", missing_record)
                .is_err()
        );
        let mut wrong_world = proposed.game.clone();
        wrong_world.metadata.world_id = 999;
        assert!(producer.admit_world("SAVEGAME.SAV", wrong_world).is_err());
        let mut extra = proposed.clone();
        extra.maps.insert("EXTRA.TSG".into(), proposed.game.clone());
        let extra = Witness {
            snapshot,
            compass,
            proposed: extra,
            reject: false,
        };
        assert!(NativeSlotProducer::new(snapshot, &worlds, &extra).is_err());
        assert_eq!(load_save_slot(root.path().join("SAVEGAME.007"))?, proposed);
        eprintln!(
            "native slot producer world {id}: changed SVG2 compass/journal tags and LOGBOOK text, {} retained documents and rejection controls admitted",
            slot.maps.len()
        );
    }
    ensure!(
        seen == [1, 20].into_iter().collect(),
        "required authentic world1/world20 fixtures absent"
    );
    ensure!(retained > 0, "required retained-world fixture absent");
    Ok(())
}
