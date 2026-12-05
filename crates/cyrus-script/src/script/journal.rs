//! Accepted journal text and AddLog duplicate history, independent of presentation.
use anyhow::{Context, Result};
use cyrus_assets::hud::HudAsset;
use cyrus_game::preferences::{PreferenceKey, PreferenceStore, Preferences};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

mod text;
pub use text::OriginalJournal;

/// Complete journal state tied to the installed RTX definitions.
/// Decode first, then construct a replacement with [`Journal::from_snapshot`].
/// This is a Cyrus snapshot, not an original save-file record.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JournalSnapshot {
    version: u32,
    labels: BTreeMap<String, String>,
    seen: Vec<i32>,
    entries: Vec<String>,
    notification: bool,
    #[serde(default)]
    original: Option<text::TextHistory>,
}

/// Current AddLog duplicate history in original SVG2 table order.
/// Zero fills unused slots; signed native tags retain their complete word bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginalJournalTags([u32; 400]);

impl OriginalJournalTags {
    /// Original little-endian word values; encoding belongs to preservation.
    pub fn as_words(&self) -> &[u32; 400] {
        &self.0
    }
}

impl JournalSnapshot {
    /// Validate the installed owner and capture current duplicate history without I/O.
    /// Follows preservation's SAVEGAME engine globals and HUD AddLog contracts.
    /// Text and notification are not encoded or consumed by this projection.
    pub fn original_tags(&self, hud: &HudAsset) -> Result<OriginalJournalTags> {
        anyhow::ensure!(
            self.version == 1,
            "SVG2 journal: unsupported snapshot version {}",
            self.version
        );
        anyhow::ensure!(
            self.labels == hud.labels,
            "SVG2 journal: installed RTX definitions differ"
        );
        anyhow::ensure!(
            self.seen.len() <= 400,
            "SVG2 journal: duplicate tag table exceeds 400 slots"
        );
        let mut unique = std::collections::BTreeSet::new();
        let mut words = [0; 400];
        for (slot, tag) in self.seen.iter().enumerate() {
            anyhow::ensure!(
                *tag != 0 && unique.insert(*tag),
                "SVG2 journal: invalid duplicate tag at slot {slot}"
            );
            words[slot] = *tag as u32;
        }
        Ok(OriginalJournalTags(words))
    }
}

/// Accepted text, duplicate history and pending icon request for one session.
/// Rules follow preservation's `docs/engine/hud.md#script-logbook-entries`.
/// Storage is attached by the host and is never part of a snapshot.
pub struct Journal {
    labels: BTreeMap<String, String>,
    seen: Vec<i32>,
    entries: Result<Vec<String>, String>,
    notification: bool,
    original: Option<text::TextHistory>,
    store: Option<Arc<dyn PreferenceStore>>,
}

impl Journal {
    pub(super) fn load(hud: &HudAsset, preferences: &Preferences) -> Self {
        let store = preferences.store();
        let entries = (|| -> Result<Vec<String>> {
            let text = store
                .as_ref()
                .context("local logbook store unavailable")?
                .load(PreferenceKey::Logbook)?;
            Ok(text
                .map(|text| serde_json::from_str(&text))
                .transpose()?
                .unwrap_or_default())
        })()
        .map_err(|error| format!("local logbook: {error:#}"));
        let original = entries
            .as_ref()
            .is_ok_and(|v| v.is_empty())
            .then(text::TextHistory::default);
        Self {
            original,
            labels: hud.labels.clone(),
            seen: Vec::new(),
            entries,
            notification: false,
            store,
        }
    }

    /// Capture without consuming notification or reading/writing the backend.
    /// A retained local load error prevents capture of an accepted journal.
    pub fn snapshot(&self) -> Result<JournalSnapshot> {
        Ok(JournalSnapshot {
            version: 1,
            labels: self.labels.clone(),
            seen: self.seen.clone(),
            entries: self.entries()?.to_vec(),
            notification: self.notification,
            original: self.original.clone(),
        })
    }

    /// Validate and construct a separate owner without loading or saving storage,
    /// replaying AddLog, consuming notification, or changing any live HUD.
    /// Unknown tags are valid: AddLog retains tags before installed-text lookup.
    pub fn from_snapshot(
        hud: &HudAsset,
        preferences: &Preferences,
        snapshot: JournalSnapshot,
    ) -> Result<Self> {
        anyhow::ensure!(
            snapshot.version == 1,
            "journal snapshot version {} is unsupported",
            snapshot.version
        );
        anyhow::ensure!(
            snapshot.labels == hud.labels,
            "journal installed RTX definitions differ"
        );
        anyhow::ensure!(
            snapshot.seen.len() <= 400,
            "journal duplicate tag table exceeds 400 slots"
        );
        let mut seen = std::collections::BTreeSet::new();
        for tag in &snapshot.seen {
            anyhow::ensure!(
                *tag != 0,
                "journal duplicate tag table contains empty sentinel"
            );
            anyhow::ensure!(
                seen.insert(*tag),
                "journal duplicate tag table repeats tag {tag}"
            );
        }
        let original = snapshot
            .original
            .or_else(|| snapshot.entries.is_empty().then(text::TextHistory::default));
        Ok(Self {
            original,
            labels: snapshot.labels,
            seen: snapshot.seen,
            entries: Ok(snapshot.entries),
            notification: snapshot.notification,
            store: preferences.store(),
        })
    }

    /// Accepted text verbatim; malformed local state remains an error.
    pub fn entries(&self) -> Result<&[String]> {
        self.entries
            .as_deref()
            .map_err(|error| anyhow::anyhow!("{error}"))
    }

    /// Consume the pending icon request; capture and reconstruction never do so.
    pub fn take_notification(&mut self) -> bool {
        std::mem::take(&mut self.notification)
    }

    pub(super) fn label(&self, label: &str) -> Option<&str> {
        self.labels.get(label).map(String::as_str)
    }

    /// New Game's session initializer deletes the logbook file, so accepted text is emptied and the
    /// store rewritten. A failed write leaves the journal in the retained-error state. The duplicate
    /// tag history is untouched: nothing in the initializer clears it.
    pub(super) fn begin_new_game(&mut self) {
        let cleared = self
            .store
            .as_ref()
            .context("local logbook store unavailable")
            .and_then(|store| {
                store
                    .save(PreferenceKey::Logbook, "[]")
                    .context("New Game logbook clear")
            });
        self.original = cleared.as_ref().ok().map(|_| text::TextHistory::default());
        self.entries = match cleared {
            Ok(()) => Ok(Vec::new()),
            Err(error) => Err(format!("local logbook: {error:#}")),
        };
    }

    /// Append an accepted manual style-9 record without touching AddLog duplicate tags.
    /// Persistence succeeds before accepted entries or the notification change.
    /// Follows preservation's manual logbook entry contract.
    pub fn append_manual(&mut self, text: &str) -> Result<()> {
        anyhow::ensure!(
            !text.is_empty()
                && text.len() <= 64
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() || matches!(byte, b' ' | b'\r' | 11)),
            "manual logbook entry: expected 1 to 64 supported ASCII bytes"
        );
        let mut entries = self.entries()?.to_vec();
        entries.push(format!("9,{text}"));
        self.store
            .as_ref()
            .context("local logbook store unavailable")?
            .save(
                PreferenceKey::Logbook,
                &serde_json::to_string_pretty(&entries)?,
            )
            .context("manual logbook entry write")?;
        if let Some(original) = &mut self.original {
            original.manual(text);
        }
        self.entries = Ok(entries);
        self.notification = true;
        Ok(())
    }

    /// Apply AddLog's ordered tag retention and installed-text lookup.
    /// Failed writes preserve accepted entries and notification, but retain the tag.
    pub fn add_log(&mut self, tag: i32) -> Result<()> {
        if tag != 0 && self.seen.contains(&tag) {
            return Ok(());
        }
        if tag != 0 && self.seen.len() < 400 {
            self.seen.push(tag);
        }
        let bytes = tag.to_le_bytes();
        let text = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|label| self.labels.get(label));
        if let Some(text) = text {
            let mut entries = self.entries()?.to_vec();
            entries.push(text.clone());
            let serialized = serde_json::to_string_pretty(&entries)?;
            self.store
                .as_ref()
                .context("local logbook store unavailable")?
                .save(PreferenceKey::Logbook, &serialized)
                .context("AddLog local logbook write")?;
            if let Some(original) = &mut self.original {
                original.script(tag, text);
            }
            self.entries = Ok(entries);
            self.notification = true;
        }
        Ok(())
    }
}

#[cfg(feature = "original-save-import")]
impl Journal {
    /// Load already decoded original text verbatim, with saved duplicate tags.
    /// Original text is one accepted storage document, not replayed AddLog calls.
    pub(super) fn original_snapshot(
        mut prior: JournalSnapshot,
        hud: &HudAsset,
        tags: &[u32; 400],
        text: Option<&str>,
    ) -> Result<JournalSnapshot> {
        let mut seen = Vec::new();
        let mut unique = std::collections::BTreeSet::new();
        for &tag in tags {
            if tag != 0 {
                anyhow::ensure!(
                    unique.insert(tag),
                    "original SVG2 journal repeats duplicate tag {tag}"
                );
                seen.push(tag as i32);
            }
        }
        anyhow::ensure!(
            prior.labels == hud.labels,
            "original journal installed RTX catalog differs"
        );
        prior.original = Some(text::TextHistory::imported(text));
        prior.seen = seen;
        prior.entries = text
            .filter(|text| !text.is_empty())
            .map(|text| vec![text.to_owned()])
            .unwrap_or_default();
        Ok(prior)
    }
}
