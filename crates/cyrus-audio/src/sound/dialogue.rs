//! Portable, per-label dialogue assets and their audio dependencies.
use anyhow::{Result, ensure};
use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    prelude::*,
};

/// A dialogue export must finish before a coherent session can be captured.
/// Callers may retry capture without consuming or cancelling the export.
#[derive(Debug)]
pub struct DialogueSnapshotPending(pub [u8; 4]);

impl std::fmt::Display for DialogueSnapshotPending {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "dialogue {:?}: export still in flight at save boundary",
            self.0
        )
    }
}

impl std::error::Error for DialogueSnapshotPending {}

/// One prepared RTX entry, with playback-owned optional audio dependency.
#[derive(Asset, TypePath, Clone)]
pub struct DialogueClip {
    pub entry: cyrus_assets::sound::DialogueEntry,
    #[dependency]
    pub audio: Option<Handle<AudioSource>>,
}

#[derive(Default, TypePath)]
pub(super) struct DialogueClipLoader;
impl AssetLoader for DialogueClipLoader {
    type Asset = DialogueClip;
    type Settings = ();
    type Error = anyhow::Error;
    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> Result<DialogueClip> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let entry: cyrus_assets::sound::DialogueEntry =
            anyhow::Context::context(serde_json::from_slice(&bytes), "dialogue entry metadata")?;
        ensure!(
            entry.version == 1,
            "dialogue entry: unsupported schema {}",
            entry.version
        );
        let key = entry
            .label
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        ensure!(
            context.path().path() == std::path::Path::new(&format!("dialogue/{key}.dialogue")),
            "dialogue entry: authored label does not match cache path"
        );
        let audio = entry
            .voice
            .as_ref()
            .map(|voice| {
                ensure!(
                    voice.audio == format!("dialogue/{key}.wav"),
                    "dialogue entry {key}: audio path mismatch"
                );
                ensure!(
                    voice.sample_rate > 0
                        && matches!(voice.channels, 1 | 2)
                        && matches!(voice.bits_per_sample, 8 | 16),
                    "dialogue entry {key}: unsupported PCM layout"
                );
                Ok(context.load(format!("cache://{}", voice.audio)))
            })
            .transpose()?;
        Ok(DialogueClip { entry, audio })
    }
    fn extensions(&self) -> &[&str] {
        &["dialogue"]
    }
}

/// Shared RTX allocation result. A sample is an original reusable slot in 0..16;
/// lifetime uses the original signed counter before display formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogueStart {
    pub sample: Option<u8>,
    pub lifetime: i32,
}

impl cyrus_assets::sound::DialoguePayload for DialogueClip {
    fn has_voice(&self) -> bool {
        self.entry.voice.is_some()
    }
    fn release_text(&mut self) {
        self.entry.text = String::new();
    }
}

/// In-flight per-label preparation. Completed payloads move into DialogueCache,
/// so this owner retains only requests that have not yet been consumed.
#[derive(Default)]
pub(super) struct DialoguePreparation {
    requests: std::collections::HashMap<[u8; 4], DialogueRequest>,
    /// Scanned by the first export task; later tasks of the same world reuse it.
    #[cfg(not(target_arch = "wasm32"))]
    exporter: std::sync::Arc<
        std::sync::OnceLock<Result<cyrus_assets::sound::dialogue::export::Exporter, String>>,
    >,
}

enum DialogueRequest {
    #[cfg(not(target_arch = "wasm32"))]
    Exporting(bevy::tasks::Task<Result<()>>),
    Loading(Handle<DialogueClip>),
    Failed(String),
}

impl DialoguePreparation {
    pub(super) fn clear(&mut self) {
        self.requests.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.exporter = Default::default();
        }
    }

    pub(super) fn read(
        &mut self,
        label: [u8; 4],
        server: &AssetServer,
        clips: &Assets<DialogueClip>,
        #[cfg(not(target_arch = "wasm32"))] install: Option<&cyrus_assets::install::GameInstall>,
    ) -> Result<std::task::Poll<DialogueClip>> {
        let result = self.read_requested(
            label,
            server,
            clips,
            #[cfg(not(target_arch = "wasm32"))]
            install,
        );
        if let Err(error) = &result {
            self.requests
                .insert(label, DialogueRequest::Failed(format!("{error:#}")));
        }
        result
    }

    /// Advance every outstanding export and load without consuming a clip, and report whether
    /// any is still unfinished. A replay holds ordinary updates while this is true, so a speech
    /// line becomes ready at the same update in every run instead of at a wall-clock moment.
    pub(super) fn advance_pending(&mut self, server: &AssetServer) -> bool {
        let mut pending = false;
        for (label, request) in self.requests.iter_mut() {
            #[cfg(target_arch = "wasm32")]
            let _ = label;
            #[cfg(not(target_arch = "wasm32"))]
            if let DialogueRequest::Exporting(task) = &mut *request {
                let key = label
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                match bevy::tasks::futures::check_ready(task) {
                    Some(Ok(())) => {
                        *request = DialogueRequest::Loading(
                            server.load(format!("cache://dialogue/{key}.dialogue")),
                        );
                    }
                    Some(Err(error)) => {
                        *request = DialogueRequest::Failed(format!(
                            "dialogue {key} preparation: {error:#}"
                        ));
                    }
                    None => {
                        pending = true;
                        continue;
                    }
                }
            }
            if let DialogueRequest::Loading(handle) = &*request {
                let failed = matches!(
                    server.get_load_state(handle.id()),
                    Some(bevy::asset::LoadState::Failed(_))
                ) || matches!(
                    server.get_recursive_dependency_load_state(handle.id()),
                    Some(bevy::asset::RecursiveDependencyLoadState::Failed(_))
                );
                if !failed && !server.is_loaded_with_dependencies(handle.id()) {
                    pending = true;
                }
            }
        }
        pending
    }

    fn read_requested(
        &mut self,
        label: [u8; 4],
        server: &AssetServer,
        clips: &Assets<DialogueClip>,
        #[cfg(not(target_arch = "wasm32"))] install: Option<&cyrus_assets::install::GameInstall>,
    ) -> Result<std::task::Poll<DialogueClip>> {
        use std::task::Poll;
        let key = label
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let path = format!("cache://dialogue/{key}.dialogue");
        if let std::collections::hash_map::Entry::Vacant(entry) = self.requests.entry(label) {
            #[cfg(not(target_arch = "wasm32"))]
            let request = {
                let install =
                    anyhow::Context::context(install, "dialogue preparation: install unavailable")?
                        .clone();
                let cache = install.cache_path(cyrus_config::cache_dir())?;
                let exporter = self.exporter.clone();
                DialogueRequest::Exporting(bevy::tasks::IoTaskPool::get().spawn(async move {
                    match exporter.get_or_init(|| {
                        cyrus_assets::sound::dialogue::export::Exporter::open(&install, &cache)
                            .map_err(|error| format!("{error:#}"))
                    }) {
                        Ok(exporter) => exporter.export(label),
                        Err(error) => anyhow::bail!("{error}"),
                    }
                }))
            };
            #[cfg(target_arch = "wasm32")]
            let request = DialogueRequest::Loading(server.load(path.clone()));
            entry.insert(request);
        }
        let request = self
            .requests
            .get_mut(&label)
            .expect("inserted dialogue request");
        #[cfg(not(target_arch = "wasm32"))]
        if let DialogueRequest::Exporting(task) = request {
            match bevy::tasks::futures::check_ready(task) {
                Some(Ok(())) => *request = DialogueRequest::Loading(server.load(path.clone())),
                Some(Err(error)) => {
                    *request =
                        DialogueRequest::Failed(format!("dialogue {key} preparation: {error:#}"))
                }
                None => return Ok(Poll::Pending),
            }
        }
        let handle = match request {
            DialogueRequest::Loading(handle) => handle,
            DialogueRequest::Failed(error) => anyhow::bail!("{error}"),
            #[cfg(not(target_arch = "wasm32"))]
            DialogueRequest::Exporting(_) => unreachable!("exporting dialogue was polled above"),
        };
        if let Some(bevy::asset::LoadState::Failed(error)) = server.get_load_state(handle.id()) {
            anyhow::bail!("dialogue {key} metadata: {error}");
        }
        if let Some(bevy::asset::RecursiveDependencyLoadState::Failed(error)) =
            server.get_recursive_dependency_load_state(handle.id())
        {
            anyhow::bail!("dialogue {key} dependency: {error}");
        }
        if !server.is_loaded_with_dependencies(handle.id()) {
            return Ok(Poll::Pending);
        }
        let clip = anyhow::Context::context(clips.get(&*handle), "loaded dialogue payload absent")?
            .clone();
        ensure!(
            clip.entry.label == label,
            "dialogue {key}: prepared label mismatch"
        );
        self.requests.remove(&label);
        Ok(Poll::Ready(clip))
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use super::*;
    use bevy::asset::io::{
        AssetSourceBuilder,
        memory::{Dir, MemoryAssetReader},
    };
    use std::{
        path::Path,
        task::Poll,
        time::{Duration, Instant},
    };

    #[test]
    fn pending_dialogue_preparation_roundtrips_more_than_twenty_labels() -> Result<()> {
        let directory = Dir::default();
        for index in 0u32..21 {
            directory.insert_asset_text(
                Path::new(&format!("dialogue/{index:02x}000000.dialogue")),
                &serde_json::json!({"version":1,"label":index.to_le_bytes(),
                    "text":"Pending metadata","text_lifetime":1,"voice":null})
                .to_string(),
            );
        }
        let mut app = App::new();
        app.register_asset_source(
            "cache",
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: directory.clone(),
                })
            }),
        )
        .add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<AudioSource>()
        .init_asset::<DialogueClip>()
        .init_asset_loader::<DialogueClipLoader>();
        app.finish();
        app.cleanup();
        let server = app.world().resource::<AssetServer>().clone();
        let prepared: std::collections::BTreeMap<_, Handle<DialogueClip>> = (0u32..21)
            .map(|index| {
                (
                    index.to_le_bytes(),
                    server.load(format!("cache://dialogue/{index:02x}000000.dialogue")),
                )
            })
            .collect();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !prepared
            .values()
            .all(|handle| server.is_loaded_with_dependencies(handle.id()))
        {
            ensure!(
                Instant::now() < deadline,
                "synthetic dialogue metadata did not load"
            );
            app.update();
            std::thread::yield_now();
        }
        let original = DialoguePreparation {
            requests: prepared
                .iter()
                .map(|(&label, handle)| (label, DialogueRequest::Loading(handle.clone())))
                .collect(),
            ..Default::default()
        };
        let saved = original.snapshot(&server)?;
        let restored = DialoguePreparation::from_snapshot(
            saved,
            &prepared,
            &server,
            app.world().resource::<Assets<DialogueClip>>(),
        )?;
        assert_eq!(
            restored
                .snapshot(&server)?
                .required_labels()
                .collect::<Vec<_>>(),
            original
                .snapshot(&server)?
                .required_labels()
                .collect::<Vec<_>>()
        );
        Ok(())
    }

    #[test]
    fn dialogue_preparation_waits_for_voice_and_reports_dependency_failure() {
        for valid_audio in [true, false] {
            let directory = Dir::default();
            directory.insert_asset_text(Path::new("dialogue/54455354.dialogue"), &serde_json::json!({
                "version": 1, "label": [84,69,83,84], "text": "Prepared voice", "text_lifetime": 210,
                "voice": { "audio": "dialogue/54455354.wav", "base_volume": 113,
                    "sample_rate": 11025, "channels": 1, "bits_per_sample": 8,
                    "loop_flag": 0, "loop_offset": 0, "loop_end": 0, "lifetime": 128 }
            }).to_string());
            if valid_audio {
                directory.insert_asset(
                    Path::new("dialogue/54455354.wav"),
                    cyrus_assets::audio::pcm_wav(
                        rgpre::import::sfx::AudioType::Mono8,
                        11025,
                        &[128; 64],
                    )
                    .unwrap(),
                );
            }
            let mut app = App::new();
            app.register_asset_source(
                "cache",
                AssetSourceBuilder::new(move || {
                    Box::new(MemoryAssetReader {
                        root: directory.clone(),
                    })
                }),
            )
            .add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<AudioSource>()
            .init_asset_loader::<bevy::audio::AudioLoader>()
            .init_asset::<DialogueClip>()
            .init_asset_loader::<DialogueClipLoader>();
            app.finish();
            app.cleanup();
            let server = app.world().resource::<AssetServer>().clone();
            let handle = server.load("cache://dialogue/54455354.dialogue");
            let mut preparation = DialoguePreparation::default();
            let Err(missing) = preparation.read(
                *b"MISS",
                &server,
                app.world().resource::<Assets<DialogueClip>>(),
                None,
            ) else {
                panic!("missing install must fail");
            };
            assert!(format!("{missing:#}").contains("install unavailable"));
            let saved = preparation.snapshot(&server).unwrap();
            let mut restored = DialoguePreparation::from_snapshot(
                saved,
                &std::collections::BTreeMap::new(),
                &server,
                app.world().resource::<Assets<DialogueClip>>(),
            )
            .unwrap();
            let Err(missing_again) = restored.read(
                *b"MISS",
                &server,
                app.world().resource::<Assets<DialogueClip>>(),
                None,
            ) else {
                panic!("retained missing install must fail");
            };
            assert_eq!(format!("{missing:#}"), format!("{missing_again:#}"));
            preparation
                .requests
                .insert(*b"TEST", DialogueRequest::Loading(handle));
            assert!(matches!(
                preparation
                    .read(
                        *b"TEST",
                        &server,
                        app.world().resource::<Assets<DialogueClip>>(),
                        None
                    )
                    .unwrap(),
                Poll::Pending
            ));
            assert!(
                preparation.advance_pending(&server),
                "an unloaded line is pending"
            );
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                app.update();
                let result = preparation.read(
                    *b"TEST",
                    &server,
                    app.world().resource::<Assets<DialogueClip>>(),
                    None,
                );
                match result {
                    Ok(Poll::Pending) => {
                        assert!(
                            Instant::now() < deadline,
                            "dialogue dependency never resolved"
                        );
                        std::thread::yield_now();
                    }
                    Ok(Poll::Ready(clip)) => {
                        assert!(valid_audio);
                        let voice = clip.audio.unwrap();
                        assert!(
                            app.world()
                                .resource::<Assets<AudioSource>>()
                                .contains(voice.id())
                        );
                        assert_eq!(clip.entry.text, "Prepared voice");
                        assert!(
                            !preparation.requests.contains_key(b"TEST"),
                            "consumed preparation must release its root handle"
                        );
                        assert!(!preparation.advance_pending(&server));
                        break;
                    }
                    Err(error) => {
                        assert!(!valid_audio, "valid voice failed: {error:#}");
                        assert!(
                            error.to_string().contains("54455354 dependency"),
                            "{error:#}"
                        );
                        assert!(!preparation.advance_pending(&server));
                        break;
                    }
                }
            }
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct DialoguePreparationSnapshot {
    requests: Vec<([u8; 4], Option<String>)>,
}
impl DialoguePreparationSnapshot {
    pub(super) fn required_labels(&self) -> impl Iterator<Item = [u8; 4]> + '_ {
        self.requests
            .iter()
            .filter_map(|(label, failure)| failure.is_none().then_some(*label))
    }
}
impl DialoguePreparation {
    /// Export tasks must reach an asset request before a coherent save boundary.
    /// Capture does not poll them or consume their completion.
    pub(super) fn snapshot(&self, server: &AssetServer) -> Result<DialoguePreparationSnapshot> {
        let mut requests = Vec::with_capacity(self.requests.len());
        for (&label, request) in &self.requests {
            let key = label
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            let failure = match request {
                #[cfg(not(target_arch = "wasm32"))]
                DialogueRequest::Exporting(_) => {
                    return Err(DialogueSnapshotPending(label).into());
                }
                DialogueRequest::Failed(error) => Some(error.clone()),
                DialogueRequest::Loading(handle) => {
                    if let Some(bevy::asset::LoadState::Failed(error)) =
                        server.get_load_state(handle.id())
                    {
                        Some(format!("dialogue {key} metadata: {error}"))
                    } else if let Some(bevy::asset::RecursiveDependencyLoadState::Failed(error)) =
                        server.get_recursive_dependency_load_state(handle.id())
                    {
                        Some(format!("dialogue {key} dependency: {error}"))
                    } else {
                        None
                    }
                }
            };
            requests.push((label, failure));
        }
        requests.sort_by_key(|(label, _)| *label);
        Ok(DialoguePreparationSnapshot { requests })
    }

    /// The host prepares asset requests before construction; this never starts I/O.
    pub(super) fn from_snapshot(
        snapshot: DialoguePreparationSnapshot,
        prepared: &std::collections::BTreeMap<[u8; 4], Handle<DialogueClip>>,
        server: &AssetServer,
        clips: &Assets<DialogueClip>,
    ) -> Result<Self> {
        // Preparation owns pending metadata by label, independently of playback slots.
        // Restore every request accepted by read_requested, retaining duplicate checks below.
        let mut requests = std::collections::HashMap::new();
        for (label, failure) in snapshot.requests {
            let request = if let Some(failure) = failure {
                DialogueRequest::Failed(failure)
            } else {
                let handle = anyhow::Context::with_context(prepared.get(&label), || {
                    format!("saved dialogue {label:?}: prepared request absent")
                })?;
                ensure!(
                    server.is_loaded_with_dependencies(handle.id()),
                    "saved dialogue {label:?}: replacement dependencies not ready"
                );
                let clip =
                    anyhow::Context::context(clips.get(handle), "restored dialogue asset absent")?;
                ensure!(
                    clip.entry.label == label,
                    "saved dialogue {label:?}: replacement label differs"
                );
                DialogueRequest::Loading(handle.clone())
            };
            ensure!(
                requests.insert(label, request).is_none(),
                "saved dialogue {label:?}: duplicate preparation"
            );
        }
        Ok(Self {
            requests,
            ..Self::default()
        })
    }
}

impl DialogueClip {
    /// Preserve retained text separately from immutable installed voice metadata.
    pub(super) fn from_saved_entry(
        saved: cyrus_assets::sound::DialogueEntry,
        installed: &Self,
    ) -> Result<Self> {
        ensure!(
            saved.text.is_empty() || saved.text == installed.entry.text,
            "dialogue {:?}: saved text differs from installed text",
            saved.label
        );
        let mut expected = installed.entry.clone();
        expected.text = saved.text.clone();
        ensure!(
            serde_json::to_value(&saved)? == serde_json::to_value(&expected)?,
            "dialogue {:?}: saved payload metadata differs",
            saved.label
        );
        ensure!(
            saved.voice.is_some() == installed.audio.is_some(),
            "dialogue {:?}: prepared voice dependency differs",
            saved.label
        );
        Ok(Self {
            entry: saved,
            audio: installed.audio.clone(),
        })
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct DialogueClipSnapshot {
    pub entry: cyrus_assets::sound::DialogueEntry,
    audio_hash: Option<String>,
}
impl DialogueClip {
    pub(super) fn snapshot(&self, sources: &Assets<AudioSource>) -> Result<DialogueClipSnapshot> {
        let audio_hash = self
            .audio
            .as_ref()
            .map(|handle| -> Result<_> {
                let source = anyhow::Context::context(
                    sources.get(handle),
                    "dialogue snapshot voice source absent",
                )?;
                Ok(blake3::hash(&source.bytes).to_hex().to_string())
            })
            .transpose()?;
        ensure!(
            self.entry.voice.is_some() == audio_hash.is_some(),
            "dialogue snapshot voice ownership differs"
        );
        Ok(DialogueClipSnapshot {
            entry: self.entry.clone(),
            audio_hash,
        })
    }

    pub(super) fn from_snapshot(
        saved: DialogueClipSnapshot,
        installed: &Self,
        sources: &Assets<AudioSource>,
    ) -> Result<Self> {
        let identity = installed.snapshot(sources)?;
        ensure!(
            saved.audio_hash == identity.audio_hash,
            "dialogue {:?}: saved voice content differs",
            saved.entry.label
        );
        Self::from_saved_entry(saved.entry, installed)
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn snapshot_waits_without_consuming_an_export() -> Result<()> {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        let task = bevy::tasks::IoTaskPool::get().spawn(std::future::pending::<Result<()>>());
        let mut preparation = DialoguePreparation::default();
        preparation
            .requests
            .insert(*b"TEST", DialogueRequest::Exporting(task));
        let server = app.world().resource::<AssetServer>();
        for _ in 0..2 {
            let error = preparation
                .snapshot(server)
                .err()
                .expect("export must wait");
            assert!(error.is::<DialogueSnapshotPending>());
            assert!(matches!(
                preparation.requests.get(b"TEST"),
                Some(DialogueRequest::Exporting(_))
            ));
        }
        preparation
            .requests
            .insert(*b"TEST", DialogueRequest::Failed("export failed".into()));
        let snapshot = preparation.snapshot(server)?;
        assert_eq!(
            snapshot.requests,
            vec![(*b"TEST", Some("export failed".into()))]
        );
        Ok(())
    }

    #[test]
    fn voice_replacement_rejects_changed_bytes_with_identical_metadata() -> Result<()> {
        let mut sources = Assets::<AudioSource>::default();
        let handle = sources.add(AudioSource {
            bytes: vec![1, 2, 3, 4].into(),
        });
        let mut clip = DialogueClip {
            entry: cyrus_assets::sound::DialogueEntry {
                version: 1,
                label: *b"TEST",
                text: "Retained".into(),
                text_lifetime: 120,
                voice: Some(cyrus_assets::sound::DialogueVoice {
                    audio: "dialogue/54455354.wav".into(),
                    base_volume: 127,
                    sample_rate: 22050,
                    channels: 1,
                    bits_per_sample: 8,
                    loop_flag: 0,
                    loop_offset: 0,
                    loop_end: 0,
                    lifetime: 1,
                }),
            },
            audio: Some(handle.clone()),
        };
        let saved = clip.snapshot(&sources)?;
        let restored = DialogueClip::from_snapshot(saved.clone(), &clip, &sources)?;
        assert_eq!(restored.entry.text, "Retained");
        let mut released = saved.clone();
        released.entry.text.clear();
        assert!(
            DialogueClip::from_snapshot(released, &clip, &sources)?
                .entry
                .text
                .is_empty()
        );
        clip.audio = Some(sources.add(AudioSource {
            bytes: vec![1, 2, 3, 5].into(),
        }));
        assert!(DialogueClip::from_snapshot(saved, &clip, &sources).is_err());
        assert_eq!(&*sources.get(&handle).unwrap().bytes, &[1, 2, 3, 4]);
        Ok(())
    }
}
