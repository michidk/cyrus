//! Original journal storage from accepted native writes and imported documents.
use super::{JournalSnapshot, OriginalJournalTags};
use anyhow::{Context, Result, ensure};
use cyrus_assets::hud::HudAsset;
use serde::{Deserialize, Serialize};

/// Current journal text and duplicate tags captured from the same immutable owner.
/// Missing and empty LOGBOOK.TXT remain distinct. Only the supported ASCII byte
/// subset is admitted; no encoding conversion, storage I/O or notification occurs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginalJournal {
    tags: OriginalJournalTags,
    logbook: Option<Vec<u8>>,
}
impl OriginalJournal {
    /// Current SVG2 tag table, independently retained from journal text.
    pub fn tags(&self) -> &OriginalJournalTags {
        &self.tags
    }
    /// Exact optional LOGBOOK.TXT bytes, including original CR/LF and style prefixes.
    pub fn logbook(&self) -> Option<&[u8]> {
        self.logbook.as_deref()
    }
}

/// Import and successful native writes retain their different storage shapes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct TextHistory {
    base: Option<String>,
    appends: Vec<Append>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
enum Append {
    Script { tag: i32, text: String },
    Manual { text: String },
}
impl TextHistory {
    #[cfg(feature = "original-save-import")]
    pub(super) fn imported(text: Option<&str>) -> Self {
        Self {
            base: text.map(str::to_owned),
            appends: Vec::new(),
        }
    }
    pub(super) fn script(&mut self, tag: i32, text: &str) {
        self.appends.push(Append::Script {
            tag,
            text: text.to_owned(),
        });
    }
    pub(super) fn manual(&mut self, text: &str) {
        self.appends.push(Append::Manual {
            text: text.to_owned(),
        });
    }
}

impl JournalSnapshot {
    /// Encode only admitted original text and successful native journal writes.
    /// Legacy nonempty preference text without storage provenance is unsupported.
    /// Uses preservation's HUD shared-writer and independent tag/text contracts.
    pub fn original_journal(&self, hud: &HudAsset) -> Result<OriginalJournal> {
        let tags = self.original_tags(hud)?;
        let history = self
            .original
            .as_ref()
            .context("LOGBOOK.TXT: native text storage provenance unavailable")?;
        let mut native = Vec::new();
        let mut size = 0;
        if let Some(base) = &history.base {
            validate_text(base).context("LOGBOOK.TXT: imported document")?;
            size = add_size(size, base.len())?;
            if !base.is_empty() {
                native.push(base.clone());
            }
            ensure!(
                history.appends.is_empty() || base.is_empty() || base.ends_with(['\r', '\n']),
                "LOGBOOK.TXT: cannot append a separate native entry to an unterminated imported document"
            );
        }
        for (index, append) in history.appends.iter().enumerate() {
            let text = match append {
                Append::Script { tag, text } => {
                    let bytes = tag.to_le_bytes();
                    let label = std::str::from_utf8(&bytes)
                        .context("LOGBOOK.TXT: unsupported script label")?;
                    ensure!(
                        hud.labels.get(label) == Some(text),
                        "LOGBOOK.TXT entry {index}: installed script text differs"
                    );
                    ensure!(
                        *tag == 0 || self.seen.contains(tag) || self.seen.len() == 400,
                        "LOGBOOK.TXT entry {index}: script tag missing from current history"
                    );
                    native.push(text.clone());
                    text
                }
                Append::Manual { text } => {
                    ensure!(
                        !text.is_empty() && text.len() <= 64 && !text.contains('\n'),
                        "LOGBOOK.TXT entry {index}: manual text requires 1 to 64 supported bytes"
                    );
                    native.push(format!("9,{text}"));
                    text
                }
            };
            validate_text(text).with_context(|| format!("LOGBOOK.TXT entry {index}"))?;
            size = add_size(size, text.len())?;
            size = add_size(size, 4)?; // Style/comma and the writer's CRLF.
        }
        ensure!(
            native == self.entries,
            "LOGBOOK.TXT: storage provenance differs from current native text"
        );
        let logbook = if history.base.is_none() && history.appends.is_empty() {
            None
        } else {
            let mut bytes = Vec::with_capacity(size);
            if let Some(base) = &history.base {
                bytes.extend_from_slice(base.as_bytes());
            }
            for append in &history.appends {
                let (style, text) = match append {
                    Append::Script { text, .. } => (b'7', text),
                    Append::Manual { text } => (b'9', text),
                };
                bytes.extend_from_slice(&[style, b',']);
                bytes.extend_from_slice(text.as_bytes());
                bytes.extend_from_slice(b"\r\n");
            }
            for line in bytes.split(|b| matches!(b, b'\r' | b'\n')) {
                ensure!(
                    line.get(1) != Some(&b',') || line[0].is_ascii_digit(),
                    "LOGBOOK.TXT: unsupported journal style prefix"
                );
            }
            Some(bytes)
        };
        Ok(OriginalJournal { tags, logbook })
    }
}
fn validate_text(text: &str) -> Result<()> {
    ensure!(
        text.bytes()
            .all(|b| b.is_ascii_graphic() || matches!(b, b' ' | b'\r' | b'\n' | 11)),
        "unsupported text encoding/control byte"
    );
    Ok(())
}
fn add_size(current: usize, added: usize) -> Result<usize> {
    let size = current
        .checked_add(added)
        .context("LOGBOOK.TXT: text size overflow")?;
    ensure!(
        size < i32::MAX as usize,
        "LOGBOOK.TXT: text and reader terminator exceed signed file size"
    );
    Ok(size)
}
#[cfg(test)]
mod tests {
    #[test]
    fn original_reader_terminator_and_host_arithmetic_cannot_overflow() {
        assert_eq!(
            super::add_size(i32::MAX as usize - 2, 1).unwrap(),
            i32::MAX as usize - 1
        );
        assert!(super::add_size(i32::MAX as usize - 1, 1).is_err());
        assert!(super::add_size(usize::MAX, 1).is_err());
    }
}
