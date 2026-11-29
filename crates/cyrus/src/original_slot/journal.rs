//! Current native journal tag inversion composed with mandatory residual semantics.
use super::{SlotLayout, production::NativeSlotValidator};
use anyhow::{Context, Result, ensure};
use cyrus_assets::hud::HudAsset;
use cyrus_script::script::OriginalJournalTags;
use cyrus_session::RuntimeSessionSnapshot;
use rgpre::import::savegame::{
    SaveGame, SaveSection, SaveSessionGlobals, SaveSlot, encode_savegame_file, parse_savegame_file,
};

/// The current session-wide AddLog history from one immutable native capture.
///
/// Only journal tags are proved here. Every record and the final slot still
/// reaches `remaining`, including other SVG2 fields and LOGBOOK text. No default
/// residual, opaque-byte fallback, storage write or replacement consent is supplied.
pub struct NativeJournalValidator<'a, V> {
    snapshot: &'a RuntimeSessionSnapshot,
    tags: OriginalJournalTags,
    remaining: &'a V,
}

impl<'a, V: NativeSlotValidator> NativeJournalValidator<'a, V> {
    /// Validate the installed RTX owner and capture current tags without I/O.
    pub fn new(
        snapshot: &'a RuntimeSessionSnapshot,
        hud: &HudAsset,
        remaining: &'a V,
    ) -> Result<Self> {
        let tags = snapshot.original_journal_tags(hud).with_context(|| {
            format!(
                "SAVEGAME.SAV world {} SVG2 journal capture",
                snapshot.current_world()
            )
        })?;
        Ok(Self {
            snapshot,
            tags,
            remaining,
        })
    }

    /// Atomically replace only the current world's journal table in memory.
    /// Validate framing, world identity and the unique typed SVG2 before mutation.
    /// Missing, duplicate, malformed or foreign records leave `game` untouched.
    /// Retained TSG documents are not rewritten with this session-wide owner.
    pub fn replace_current(&self, game: &mut SaveGame) -> Result<()> {
        let world = game.metadata.world_id;
        (|| -> Result<()> {
            ensure!(
                world == self.snapshot.current_world(),
                "journal capture belongs to world {}",
                self.snapshot.current_world()
            );
            let framed = parse_savegame_file(&encode_savegame_file(&game.sections)?)?;
            ensure!(
                framed.metadata == game.metadata,
                "SVGM identity differs from decoded metadata"
            );
            let index = svg2_index(game)?;
            let mut globals = SaveSessionGlobals::parse(&game.sections[index].data)?;
            globals.journal_tags = *self.tags.as_words();
            let encoded = globals.encode();
            game.sections[index].data = encoded;
            Ok(())
        })()
        .with_context(|| format!("SAVEGAME.SAV world {world} SVG2 journal replacement"))
    }

    fn capture(&self, snapshot: &RuntimeSessionSnapshot) -> Result<()> {
        ensure!(
            std::ptr::eq(snapshot, self.snapshot),
            "SAVEGAME.SAV world {} SVG2 journal: foreign native capture",
            snapshot.current_world()
        );
        Ok(())
    }

    fn record(&self, world: u32, record: &SaveSection) -> Result<()> {
        ensure!(
            world == self.snapshot.current_world(),
            "SAVEGAME.SAV world {world} SVG2 journal: current world differs"
        );
        let globals = SaveSessionGlobals::parse(&record.data)
            .with_context(|| format!("SAVEGAME.SAV world {world} SVG2 journal framing"))?;
        ensure!(
            globals.journal_tags == *self.tags.as_words(),
            "SAVEGAME.SAV world {world} SVG2 journal: tags differ from current native history"
        );
        Ok(())
    }
}

impl<V: NativeSlotValidator> NativeSlotValidator for NativeJournalValidator<'_, V> {
    fn layout(&self, snapshot: &RuntimeSessionSnapshot) -> Result<SlotLayout> {
        self.capture(snapshot)?;
        let layout = self.remaining.layout(snapshot)?;
        let world = snapshot.current_world();
        let current = layout
            .files
            .get("SAVEGAME.SAV")
            .with_context(|| format!("SAVEGAME.SAV world {world} SVG2 journal: layout absent"))?;
        ensure!(
            current.world == world
                && current
                    .records
                    .iter()
                    .filter(|name| **name == *b"SVG2")
                    .count()
                    == 1,
            "SAVEGAME.SAV world {world} SVG2 journal: exact current record required"
        );
        Ok(layout)
    }

    fn validate_record(
        &self,
        snapshot: &RuntimeSessionSnapshot,
        file: &str,
        world: u32,
        record: &SaveSection,
    ) -> Result<()> {
        self.capture(snapshot)?;
        if file == "SAVEGAME.SAV" && record.name == *b"SVG2" {
            self.record(world, record)?;
        }
        self.remaining
            .validate_record(snapshot, file, world, record)
    }

    fn validate_slot(&self, snapshot: &RuntimeSessionSnapshot, slot: &SaveSlot) -> Result<()> {
        self.capture(snapshot)?;
        let world = slot.game.metadata.world_id;
        let index = svg2_index(&slot.game)
            .with_context(|| format!("SAVEGAME.SAV world {world} SVG2 journal admission"))?;
        self.record(world, &slot.game.sections[index])?;
        self.remaining.validate_slot(snapshot, slot)
    }
}

fn svg2_index(game: &SaveGame) -> Result<usize> {
    let mut found = game
        .sections
        .iter()
        .enumerate()
        .filter(|(_, record)| record.name == *b"SVG2");
    let (index, _) = found
        .next()
        .context("SVG2 journal: required record absent")?;
    ensure!(found.next().is_none(), "SVG2 journal: duplicate record");
    Ok(index)
}
