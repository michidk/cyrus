//! Current native journal tags are independent of retained save bytes.
use anyhow::Result;
use cyrus_game::preferences::{PreferenceKey, PreferenceStore, Preferences};
use cyrus_script::script::{Journal, JournalSnapshot};
use std::collections::BTreeMap;

struct NoStorage;
impl PreferenceStore for NoStorage {
    fn load(&self, _: PreferenceKey) -> Result<Option<String>> {
        anyhow::bail!("unexpected storage read")
    }
    fn save(&self, _: PreferenceKey, _: &str) -> Result<()> {
        anyhow::bail!("unexpected storage write")
    }
}

fn captured(seen: Vec<i32>) -> JournalSnapshot {
    serde_json::from_value(serde_json::json!({
        "version":1,"labels":hud_asset().labels,"seen":seen,
        "entries":["accepted text"],"notification":true
    }))
    .unwrap()
}

#[test]
fn current_history_retains_order_signed_words_unknown_labels_and_empty_tail() -> Result<()> {
    let hud = hud_asset();
    let mut journal =
        Journal::from_snapshot(&hud, &Preferences::new(NoStorage), captured(vec![-1, 17]))?;
    journal.add_log(23)?;
    journal.add_log(17)?;
    journal.add_log(0)?;
    let before = serde_json::to_value(journal.snapshot()?)?;
    let tags = journal.snapshot()?.original_tags(&hud)?;
    assert_eq!(&tags.as_words()[..3], &[u32::MAX, 17, 23]);
    assert!(tags.as_words()[3..].iter().all(|word| *word == 0));
    assert_eq!(serde_json::to_value(journal.snapshot()?)?, before);
    assert!(journal.take_notification());
    assert_eq!(journal.entries()?, ["accepted text"]);
    Ok(())
}

#[test]
fn full_history_preserves_all_slots_and_rejects_unvalidated_documents() -> Result<()> {
    let hud = hud_asset();
    let mut journal = Journal::from_snapshot(
        &hud,
        &Preferences::new(NoStorage),
        captured((1..=400).collect()),
    )?;
    journal.add_log(401)?;
    assert_eq!(
        journal.snapshot()?.original_tags(&hud)?.as_words()[399],
        400
    );
    for seen in [vec![0], vec![1, 1], (1..=401).collect()] {
        assert!(captured(seen).original_tags(&hud).is_err());
    }
    for field in ["version", "labels"] {
        let mut invalid = serde_json::to_value(captured(vec![1]))?;
        invalid[field] = if field == "version" {
            serde_json::json!(2)
        } else {
            serde_json::json!({})
        };
        let invalid: JournalSnapshot = serde_json::from_value(invalid)?;
        assert!(invalid.original_tags(&hud).is_err());
    }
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
