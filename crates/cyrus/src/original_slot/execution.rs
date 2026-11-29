//! Current script execution proofs composed with mandatory residual slot validation.
use super::{CompleteSlotValidator, SlotLayout};
use anyhow::{Context, Result, ensure};
use cyrus_assets::script::Scripts;
use cyrus_script::script::original_save::{OriginalExecutionPopulation, OriginalExecutionSet};
use rgpre::import::savegame::{
    SaveGame, SaveSection, SaveSlot, parse_save_code_owners, parse_save_objects,
    parse_save_script_locals,
};
use std::collections::{BTreeMap, BTreeSet};

/// Immutable script records checked against an independent native world population.
///
/// This proves execution fields and the complete current authored pool only. All
/// packed object/code fields, shells and native services still need residual
/// validation. No record is created or changed and no native task is executed.
pub struct ExecutionRecords {
    world: u32,
    records: BTreeMap<[u8; 4], Vec<u8>>,
}

impl ExecutionRecords {
    /// Admit exactly one SMOB, SMCO and SVRG using installed script definitions.
    ///
    /// `population` must come from the native snapshot independently of `game`.
    /// Proposed continuation/task fields must already equal current native state;
    /// semantic export staging alone does not establish packed inverse support.
    pub fn validate(
        game: &SaveGame,
        scripts: &Scripts,
        population: OriginalExecutionPopulation<'_>,
    ) -> Result<Self> {
        let world = game.metadata.world_id;
        (|| {
            ensure!(
                world == scripts.world,
                "installed script world identity differs"
            );
            let record = |name: [u8; 4]| -> Result<&[u8]> {
                let label = String::from_utf8_lossy(&name);
                let mut matches = game.sections.iter().filter(|r| r.name == name);
                let section = matches
                    .next()
                    .with_context(|| format!("{label}: required record missing"))?;
                ensure!(
                    matches.next().is_none(),
                    "{label}: duplicate execution record"
                );
                Ok(&section.data)
            };
            let objects = parse_save_objects(record(*b"SMOB")?).context("SMOB framing")?;
            let codes = parse_save_code_owners(record(*b"SMCO")?).context("SMCO framing")?;
            let pool = parse_save_script_locals(record(*b"SVRG")?).context("SVRG framing")?;
            let admitted =
                OriginalExecutionSet::validate(scripts, &pool, &objects, &codes, population)?;
            for actor in admitted.actors() {
                let owner = objects
                    .iter()
                    .find(|owner| {
                        owner.object_id == actor.object_id
                            && owner.runtime_identifier() == actor.runtime_identifier
                    })
                    .context("SMOB admitted actor absent")?;
                ensure!(
                    owner.script_continuation() == actor.continuation
                        && owner.task_slots() == actor.tasks,
                    "SMOB actor {} runtime {}: packed execution differs from current native state",
                    actor.object_id,
                    actor.runtime_identifier
                );
            }
            for (id, execution) in admitted.codes() {
                let owner = codes
                    .iter()
                    .find(|owner| owner.owner_id == *id)
                    .context("SMCO admitted owner absent")?;
                ensure!(
                    owner.script_continuation() == execution.continuation
                        && owner.task_slots() == execution.tasks,
                    "SMCO owner {id}: packed execution differs from current native state"
                );
            }
            let records = [*b"SMOB", *b"SMCO", *b"SVRG"]
                .into_iter()
                .map(|name| Ok((name, record(name)?.to_vec())))
                .collect::<Result<_>>()?;
            Ok(Self { world, records })
        })()
        .with_context(|| format!("world {world} SMOB/SMCO/SVRG complete-slot execution admission"))
    }
}

/// Compose one immutable execution proof per file/world with the residual inverse.
///
/// All records, including SMOB/SMCO/SVRG, still reach the residual validator.
/// Execution proofs cannot authorize unsupported object fields, native services
/// or packed inverse mappings. Use this validator with `WorldFiles::assemble`,
/// then pass the admitted `CompleteSlot` to `ExportRequest` for player consent.
pub struct ExecutionValidator<'a, V> {
    remaining: &'a V,
    layout: SlotLayout,
    worlds: BTreeMap<u32, ExecutionRecords>,
}

impl<'a, V: CompleteSlotValidator> ExecutionValidator<'a, V> {
    /// Require an exact proof census for the residual native file/world layout.
    /// Layout is captured once; no destination is inspected or modified.
    pub fn new(
        remaining: &'a V,
        proofs: impl IntoIterator<Item = ExecutionRecords>,
    ) -> Result<Self> {
        let layout = remaining
            .layout()
            .context("complete-slot execution layout")?;
        let mut worlds = BTreeMap::new();
        for proof in proofs {
            let world = proof.world;
            ensure!(
                worlds.insert(world, proof).is_none(),
                "world {world}: duplicate execution proof"
            );
        }
        let mut expected = BTreeSet::new();
        for (file, entry) in &layout.files {
            ensure!(
                expected.insert(entry.world),
                "{file} world {}: duplicate world in execution layout",
                entry.world
            );
            ensure!(
                worlds.contains_key(&entry.world),
                "{file} world {}: native execution proof missing",
                entry.world
            );
            for name in [*b"SMOB", *b"SMCO", *b"SVRG"] {
                ensure!(
                    entry.records.iter().filter(|r| **r == name).count() == 1,
                    "{file} world {} {}: complete census must require one execution record",
                    entry.world,
                    String::from_utf8_lossy(&name)
                );
            }
        }
        for world in worlds.keys() {
            ensure!(
                expected.contains(world),
                "world {world}: execution proof has no native snapshot file"
            );
        }
        Ok(Self {
            remaining,
            layout,
            worlds,
        })
    }
}

impl<V: CompleteSlotValidator> CompleteSlotValidator for ExecutionValidator<'_, V> {
    fn layout(&self) -> Result<SlotLayout> {
        Ok(self.layout.clone())
    }

    fn validate_record(&self, file: &str, world: u32, record: &SaveSection) -> Result<()> {
        ensure!(
            self.layout
                .files
                .get(file)
                .is_some_and(|entry| entry.world == world),
            "{file} world {world}: execution layout identity differs"
        );
        let proof = self
            .worlds
            .get(&world)
            .context("native execution proof missing")?;
        if let Some(expected) = proof.records.get(&record.name) {
            ensure!(
                record.data == *expected,
                "{file} world {world} {}: record changed after native execution admission",
                String::from_utf8_lossy(&record.name)
            );
        }
        self.remaining.validate_record(file, world, record)
    }

    fn validate_slot(&self, slot: &SaveSlot) -> Result<()> {
        self.remaining.validate_slot(slot)
    }
}
