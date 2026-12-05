//! Original journal bytes come from admitted current native text, never retained guesses.
use anyhow::Result;
use cyrus_game::preferences::{PreferenceKey, PreferenceStore, Preferences};
use cyrus_script::script::{Journal, JournalSnapshot};
use std::collections::BTreeMap;
struct Storage;
impl PreferenceStore for Storage {
    fn load(&self, _: PreferenceKey) -> Result<Option<String>> {
        Ok(None)
    }
    fn save(&self, _: PreferenceKey, _: &str) -> Result<()> {
        Ok(())
    }
}
fn empty() -> JournalSnapshot {
    serde_json::from_value(serde_json::json!({"version":1,"labels":hud_asset().labels,"seen":[],"entries":[],"notification":false})).unwrap()
}
#[test]
fn successful_current_writes_encode_styles_and_preserve_controls_without_consumption() -> Result<()>
{
    let hud = hud_asset();
    let prefs = Preferences::new(Storage);
    let mut journal = Journal::from_snapshot(&hud, &prefs, empty())?;
    assert_eq!(journal.snapshot()?.original_journal(&hud)?.logbook(), None);
    journal.add_log(i32::from_le_bytes(*b"TEST"))?;
    journal.append_manual("MANUAL\rLINE\x0bEND")?;
    let snapshot = journal.snapshot()?;
    let before = serde_json::to_value(&snapshot)?;
    let current = snapshot.original_journal(&hud)?;
    assert_eq!(
        current.logbook(),
        Some(b"7,A new journal entry.\r\n9,MANUAL\rLINE\x0bEND\r\n".as_slice())
    );
    assert_eq!(current.tags().as_words()[0], u32::from_le_bytes(*b"TEST"));
    assert_eq!(serde_json::to_value(journal.snapshot()?)?, before);
    assert!(journal.take_notification());
    Ok(())
}
#[test]
fn unproven_stale_encoding_and_oversized_manual_text_reject() -> Result<()> {
    let hud = hud_asset();
    let prefs = Preferences::new(Storage);
    let mut old = serde_json::to_value(empty())?;
    old["entries"] = serde_json::json!(["retained text"]);
    let old: JournalSnapshot = serde_json::from_value(old)?;
    assert!(old.original_journal(&hud).is_err());
    let mut journal = Journal::from_snapshot(&hud, &prefs, empty())?;
    journal.add_log(i32::from_le_bytes(*b"TEST"))?;
    journal.append_manual("VALID")?;
    let good = serde_json::to_value(journal.snapshot()?)?;
    let mut stale = good.clone();
    stale["entries"][0] = serde_json::json!("STALE");
    assert!(
        serde_json::from_value::<JournalSnapshot>(stale)?
            .original_journal(&hud)
            .is_err()
    );
    let mut missing_tag = good.clone();
    missing_tag["seen"] = serde_json::json!([]);
    assert!(
        serde_json::from_value::<JournalSnapshot>(missing_tag)?
            .original_journal(&hud)
            .is_err()
    );
    for text in [
        "X".repeat(65),
        "BAD\0TEXT".into(),
        "NON ASCII é".into(),
        "BAD\tTEXT".into(),
    ] {
        let mut invalid = good.clone();
        invalid["entries"][1] = serde_json::json!(format!("9,{text}"));
        invalid["original"]["appends"][1]["Manual"]["text"] = serde_json::json!(text);
        assert!(
            serde_json::from_value::<JournalSnapshot>(invalid)?
                .original_journal(&hud)
                .is_err()
        );
    }
    let before = serde_json::to_value(journal.snapshot()?)?;
    assert!(journal.append_manual(&"X".repeat(65)).is_err());
    assert_eq!(serde_json::to_value(journal.snapshot()?)?, before);
    Ok(())
}
#[test]
fn imported_document_presence_and_unterminated_append_are_not_guessed() -> Result<()> {
    let hud = hud_asset();
    let prefs = Preferences::new(Storage);
    for base in [None, Some(""), Some("7,RETAINED\r\n")] {
        let mut value = serde_json::to_value(empty())?;
        value["original"] = serde_json::json!({"base":base,"appends":[]});
        value["entries"] = serde_json::json!(
            base.filter(|s| !s.is_empty())
                .into_iter()
                .collect::<Vec<_>>()
        );
        let snapshot: JournalSnapshot = serde_json::from_value(value)?;
        assert_eq!(
            snapshot.original_journal(&hud)?.logbook(),
            base.map(str::as_bytes)
        );
        let mut journal = Journal::from_snapshot(&hud, &prefs, snapshot)?;
        journal.append_manual("APPENDED")?;
        let expected = format!("{}9,APPENDED\r\n", base.unwrap_or(""));
        assert_eq!(
            journal.snapshot()?.original_journal(&hud)?.logbook(),
            Some(expected.as_bytes())
        );
    }
    for base in [
        "7,UNTERMINATED",
        "7,BAD\0TEXT",
        "7,é",
        "X,UNSUPPORTED STYLE",
    ] {
        let mut value = serde_json::to_value(empty())?;
        value["original"] = serde_json::json!({"base":base,"appends":[]});
        value["entries"] = serde_json::json!([base]);
        let mut journal = Journal::from_snapshot(&hud, &prefs, serde_json::from_value(value)?)?;
        journal.append_manual("APPENDED")?;
        assert!(journal.snapshot()?.original_journal(&hud).is_err());
    }
    Ok(())
}
#[test]
fn failed_script_write_retains_tag_without_inventing_text() -> Result<()> {
    struct Failed;
    impl PreferenceStore for Failed {
        fn load(&self, _: PreferenceKey) -> Result<Option<String>> {
            Ok(None)
        }
        fn save(&self, _: PreferenceKey, _: &str) -> Result<()> {
            anyhow::bail!("failed write")
        }
    }
    let hud = hud_asset();
    let mut journal = Journal::from_snapshot(&hud, &Preferences::new(Failed), empty())?;
    assert!(journal.add_log(i32::from_le_bytes(*b"TEST")).is_err());
    let captured = journal.snapshot()?.original_journal(&hud)?;
    assert_eq!(captured.tags().as_words()[0], u32::from_le_bytes(*b"TEST"));
    assert_eq!(captured.logbook(), None);
    assert!(!journal.take_notification());
    Ok(())
}

fn hud_asset() -> cyrus_assets::hud::HudAsset {
    cyrus_assets::hud::HudAsset {
        labels: [
            ("TEST".into(), "A new journal entry.".into()),
            ("EMPT".into(), String::new()),
        ]
        .into(),
        images: vec![],
        candle_mode: 0,
        candle: [0; 2],
        candle_size: [0; 2],
        pickup: [0; 2],
        prompt: [0; 2],
        override_ticks: 0,
        compass: [0; 2],
        compass_size: [0; 2],
        world_compass: BTreeMap::new(),
        powerup_slots: [[0; 2]; 2],
        powerup_sizes: vec![[1; 2]; 3],
        logbook: [0; 2],
        logbook_size: [0; 2],
        walk_mode: false,
        auto_defend: false,
        notices: Default::default(),
        inventory: BTreeMap::new(),
        start_items: vec![],
        items: vec![],
        selected: None,
        bindings: [0; 15],
        font: Default::default(),
        text_style: [0; 2].into(),
        player_text_style: [0; 2].into(),
        used_text_style: [0; 2].into(),
        torch_time: None,
        inventory_screen: Default::default(),
        island_map: Default::default(),
    }
}
