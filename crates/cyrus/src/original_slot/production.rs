//! Native-snapshot-bound world admission and complete original-slot production.
use super::{
    CompleteSlot, CompleteSlotValidator, SlotLayout,
    assembly::{SavedImages, assemble_current_images},
    worlds::WorldFiles,
};
use anyhow::{Context, Result, ensure};
use cyrus_session::RuntimeSessionSnapshot;
use rgpre::import::{
    savegame::{SaveGame, SaveImageKind, SaveSection, SaveSlot},
    world_ini::WorldIni,
};
use std::collections::BTreeMap;

/// Full inverse semantics evaluated against the exact immutable native capture.
///
/// Every method receives the same snapshot. Derive the ordered census from native
/// and installed owners, not the proposal. Reject unsupported record fields,
/// references, controllers and native services; require the complete journal and
/// cross-world semantics. Framing, retained original bytes and execution proofs
/// alone cannot implement this contract. There is no default implementation.
pub trait NativeSlotValidator {
    /// Complete ordered files/records and journal presence required by this capture.
    fn layout(&self, snapshot: &RuntimeSessionSnapshot) -> Result<SlotLayout>;
    /// Independently admit every proposed record against its native owner.
    fn validate_record(
        &self,
        snapshot: &RuntimeSessionSnapshot,
        file: &str,
        world: u32,
        record: &SaveSection,
    ) -> Result<()>;
    /// Validate the exact final proposal, including all cross-file and journal state.
    fn validate_slot(&self, snapshot: &RuntimeSessionSnapshot, slot: &SaveSlot) -> Result<()>;
}

/// A privately frozen world document admitted against one complete native capture.
/// No public constructor or mutable record access can manufacture or edit a proof.
#[derive(Debug)]
pub struct AdmittedWorld {
    snapshot: blake3::Hash,
    file: String,
    game: SaveGame,
}

/// Assemble only independently admitted world documents from the same native capture.
///
/// This producer never writes storage. Supply the resulting CompleteSlot through
/// ExportRequest so the player still makes the matching create/replace decision.
/// A complete native residual validator remains mandatory; this type supplies no
/// opaque-record fallback and does not enable production menu export by itself.
pub struct NativeSlotProducer<'a, V> {
    validator: SnapshotValidator<'a, V>,
    worlds: WorldFiles,
    snapshot: blake3::Hash,
}

impl<'a, V: NativeSlotValidator> NativeSlotProducer<'a, V> {
    /// Capture one authoritative layout and bind admissions to the full native state.
    pub fn new(
        snapshot: &'a RuntimeSessionSnapshot,
        worlds: &WorldIni,
        remaining: &'a V,
    ) -> Result<Self> {
        let world = snapshot.current_world();
        (|| -> Result<Self> {
            let worlds = WorldFiles::from_session(snapshot, worlds)?;
            let layout = remaining
                .layout(snapshot)
                .context("native residual layout")?;
            let files = layout
                .files
                .iter()
                .map(|(file, entry)| (file.clone(), entry.world))
                .collect();
            worlds.validate_files(&files)?;
            let identity = blake3::hash(&snapshot.encode_document()?);
            Ok(Self {
                validator: SnapshotValidator {
                    snapshot,
                    remaining,
                    layout,
                },
                worlds,
                snapshot: identity,
            })
        })()
        .with_context(|| format!("SAVEGAME.SAV world {world}: native complete-slot producer"))
    }

    /// Install matching captured images before admitting all current-world records.
    /// No non-image state is invented or filled in.
    pub fn admit_current(&self, game: SaveGame, images: SavedImages) -> Result<AdmittedWorld> {
        let game = assemble_current_images(game, images, &self.validator.layout)
            .context("SAVEGAME.SAV native image assembly")?;
        self.admit_world("SAVEGAME.SAV", game)
    }

    /// Validate one complete current or retained document against the native capture.
    /// Missing/foreign files, wrong worlds, incomplete records and unsupported
    /// semantics reject without returning a partially admitted document.
    pub fn admit_world(&self, file: &str, game: SaveGame) -> Result<AdmittedWorld> {
        let world = game.metadata.world_id;
        (|| -> Result<AdmittedWorld> {
            let layout = self
                .validator
                .layout
                .files
                .get(file)
                .context("file has no native snapshot owner")?;
            for kind in [SaveImageKind::Screen, SaveImageKind::Thumbnail] {
                let image = game.image(kind).context("saved image framing")?;
                ensure!(
                    file != "SAVEGAME.SAV" || image.is_some(),
                    "current-world {kind:?}: complete captured image required"
                );
            }
            super::validate_game(file, &game, layout, &self.validator)?;
            Ok(AdmittedWorld {
                snapshot: self.snapshot,
                file: file.into(),
                game,
            })
        })()
        .with_context(|| format!("{file} world {world}: native world-record admission"))
    }

    /// Consume the exact proof census and validate the complete final journal/state.
    /// Admitted records are copied privately before publication; later edits to a
    /// source document cannot change this payload. Journal bytes remain subject to
    /// snapshot-aware full-slot validation, including their required presence.
    pub fn assemble(
        &self,
        proofs: impl IntoIterator<Item = AdmittedWorld>,
        logbook: Option<Vec<u8>>,
    ) -> Result<CompleteSlot> {
        let slot = self.documents(proofs, logbook)?;
        CompleteSlot::validate(&slot, &self.validator)
    }

    /// Admit an externally assembled proposal only if it is exactly the proved payload.
    /// This detects byte, metadata, record-order and resource changes after world
    /// admission. The exact journal is checked against native state at final validation.
    pub fn validate_proposal(
        &self,
        slot: SaveSlot,
        proofs: impl IntoIterator<Item = AdmittedWorld>,
    ) -> Result<CompleteSlot> {
        let expected = self.documents(proofs, slot.logbook.clone())?;
        for (file, game) in std::iter::once(("SAVEGAME.SAV", &slot.game))
            .chain(slot.maps.iter().map(|(f, g)| (f.as_str(), g)))
        {
            let admitted = if file == "SAVEGAME.SAV" {
                Some(&expected.game)
            } else {
                expected.maps.get(file)
            };
            ensure!(
                admitted == Some(game),
                "{file} world {}: proposed document changed after native admission",
                game.metadata.world_id
            );
        }
        ensure!(
            slot == expected,
            "SAVEGAME.SAV world {}: proposed resource census changed after native admission",
            slot.game.metadata.world_id
        );
        CompleteSlot::validate(&slot, &self.validator)
    }

    fn documents(
        &self,
        proofs: impl IntoIterator<Item = AdmittedWorld>,
        logbook: Option<Vec<u8>>,
    ) -> Result<SaveSlot> {
        let mut documents = BTreeMap::new();
        for proof in proofs {
            let file = &proof.file;
            let world = proof.game.metadata.world_id;
            ensure!(
                proof.snapshot == self.snapshot,
                "{file} world {world}: world proof belongs to a different native snapshot"
            );
            ensure!(
                documents.insert(proof.file.clone(), proof.game).is_none(),
                "{file} world {world}: duplicate native world proof"
            );
        }
        let files = documents
            .iter()
            .map(|(f, g)| (f.clone(), g.metadata.world_id))
            .collect();
        self.worlds.validate_files(&files)?;
        let game = documents
            .remove("SAVEGAME.SAV")
            .context("SAVEGAME.SAV native current-world proof missing")?;
        Ok(SaveSlot {
            game,
            maps: documents,
            logbook,
        })
    }
}

struct SnapshotValidator<'a, V> {
    snapshot: &'a RuntimeSessionSnapshot,
    remaining: &'a V,
    layout: SlotLayout,
}

impl<V: NativeSlotValidator> CompleteSlotValidator for SnapshotValidator<'_, V> {
    fn layout(&self) -> Result<SlotLayout> {
        Ok(self.layout.clone())
    }
    fn validate_record(&self, file: &str, world: u32, record: &SaveSection) -> Result<()> {
        self.remaining
            .validate_record(self.snapshot, file, world, record)
    }
    fn validate_slot(&self, slot: &SaveSlot) -> Result<()> {
        self.remaining.validate_slot(self.snapshot, slot)
    }
}
