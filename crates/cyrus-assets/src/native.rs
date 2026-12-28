//! Read-only filesystem adapter and optional disk cache for the shared runtime parsers.
use crate::{
    Catalog, Preview,
    install::GameInstall,
    runtime,
    source::{FileInfo, Manifest, ReadAssets},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

pub mod geometry;

pub struct Files {
    manifest: Manifest,
    manifest_index: BTreeMap<String, usize>,
    paths: BTreeMap<String, PathBuf>,
    /// Files an active mod's `[[ini-patch]]` changed, by manifest path: served from memory, so the
    /// install and the overlay folders stay as they are.
    patched: BTreeMap<String, Vec<u8>>,
}

static OVERLAYS: OnceLock<Vec<PathBuf>> = OnceLock::new();

/// Sets the folders whose files replace or add to the install's for the rest of the process,
/// before the first scan. A path in an earlier folder wins over the same path in a later one;
/// paths are matched to the install's ignoring case. The install itself is never written.
/// Returns whether the folders were taken: they are fixed by the first call.
pub fn set_overlays(folders: Vec<PathBuf>) -> bool {
    OVERLAYS.set(folders).is_ok()
}

impl Files {
    pub fn open(install: &GameInstall) -> Result<Self> {
        Self::scan(install, true)
    }
    pub(crate) fn scan(install: &GameInstall, fingerprint: bool) -> Result<Self> {
        let overlays = OVERLAYS.get().map_or(&[][..], Vec::as_slice);
        Self::scan_with(
            install,
            fingerprint,
            overlays,
            crate::ini_patch::ini_patches(),
            crate::text_patch::digest(crate::text_patch::text_patches()).as_deref(),
        )
    }
    fn scan_with(
        install: &GameInstall,
        fingerprint: bool,
        overlays: &[PathBuf],
        ini_patches: &[crate::ini_patch::IniPatch],
        text_patches_digest: Option<&str>,
    ) -> Result<Self> {
        let mut paths = BTreeMap::new();
        for item in walkdir::WalkDir::new(&install.root).follow_links(true) {
            let item = item?;
            if item.file_type().is_file() {
                let relative = item
                    .path()
                    .strip_prefix(&install.root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                paths.insert(relative, item.into_path());
            }
        }
        add_disc_images(&install.root, &mut paths)?;
        overlay_folders(&mut paths, overlays)?;
        let patched = patch_ini_files(&paths, ini_patches)?;
        let mut files = Vec::new();
        for (relative, path) in &paths {
            let mut hash = blake3::Hasher::new();
            if let Some(bytes) = patched.get(relative) {
                hash.update(bytes);
                files.push(FileInfo {
                    path: relative.clone(),
                    bytes: bytes.len() as u64,
                    digest: hash.finalize().to_hex().to_string(),
                });
                continue;
            }
            if !fingerprint || relative.starts_with("disc/") {
                // Preparation scans and large CD images use size/mtime; catalog files use content.
                let metadata = path.metadata()?;
                hash.update(&metadata.len().to_le_bytes());
                let modified = metadata.modified()?.duration_since(std::time::UNIX_EPOCH)?;
                hash.update(&modified.as_nanos().to_le_bytes());
            } else {
                hash.update_reader(std::fs::File::open(path)?)?;
            }
            if let Some(digest) = text_patches_digest
                && relative.to_ascii_lowercase().ends_with(".rtx")
            {
                // The dialogue file's text is served patched: caches made from it must not be
                // shared with a run that has other patches.
                hash.update(digest.as_bytes());
            }
            files.push(FileInfo {
                path: relative.clone(),
                bytes: path.metadata()?.len(),
                digest: hash.finalize().to_hex().to_string(),
            });
        }
        let mut manifest_index = BTreeMap::new();
        for (index, file) in files.iter().enumerate() {
            manifest_index
                .entry(file.path.to_ascii_lowercase())
                .or_insert(index);
        }
        Ok(Self {
            manifest: Manifest { files },
            manifest_index,
            paths,
            patched,
        })
    }
}

/// The text of each file an INI patch is for, with the patches applied. A patch for a file the
/// install does not have is an error naming it.
fn patch_ini_files(
    paths: &BTreeMap<String, PathBuf>,
    patches: &[crate::ini_patch::IniPatch],
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut patched = BTreeMap::new();
    for patch in patches {
        let (relative, path) = paths
            .iter()
            .find(|(relative, _)| patch.applies_to(relative))
            .with_context(|| format!("ini patch: the install has no {}", patch.file))?;
        if patched.contains_key(relative) {
            continue;
        }
        let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
        let text = String::from_utf8(bytes).with_context(|| format!("{relative}: not UTF-8"))?;
        if let Some(text) = crate::ini_patch::apply_all(patches, relative, &text)? {
            patched.insert(relative.clone(), text.into_bytes());
        }
    }
    Ok(patched)
}
/// Adds the disc images and the splash files that sit beside the install folder.
fn add_disc_images(root: &Path, paths: &mut BTreeMap<String, PathBuf>) -> Result<()> {
    if let Some(parent) = root.parent() {
        for name in ["game.gog", "game.ins"] {
            let path = parent.join(name);
            if path.is_file() {
                paths.insert(format!("disc/{name}"), path);
            }
        }
        // CD-edition repack: the disc's files as a plain `CDROM/` directory (movies), and
        // its ripped `Soundtrack/` MP3s placed beside it (CD audio tracks).
        let soundtrack = |name: &str| {
            crate::music::soundtrack_track(name).map(|track| format!("track{track:02}.mp3"))
        };
        for (dir, disc_name) in [
            (
                "CDROM",
                (|name: &str| Some(name.to_owned())) as fn(&str) -> Option<String>,
            ),
            ("Soundtrack", soundtrack),
        ] {
            for entry in std::fs::read_dir(parent.join(dir))
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .filter(|entry| entry.path().is_file())
            {
                if let Some(name) = disc_name(&entry.file_name().to_string_lossy()) {
                    let alias = format!("disc/{name}");
                    if let Some((_, existing)) = paths
                        .iter()
                        .find(|(path, _)| path.eq_ignore_ascii_case(&alias))
                    {
                        anyhow::bail!(
                            "{alias}: conflicting media files {} and {}",
                            existing.display(),
                            entry.path().display()
                        );
                    }
                    paths.insert(alias, entry.path());
                }
            }
        }
        if let Some(path) = [
            root.join("glide2x_emu.ovl"),
            parent.join("DOSBOX/glide2x_emu.ovl"),
        ]
        .into_iter()
        .find(|path| path.is_file())
        {
            paths.insert("splash/glide2x_emu.ovl".into(), path);
        }
        if let Some(path) = std::fs::read_dir(parent.join("DOSBOX"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.is_file()
                    && path
                        .file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("3DfxSpl2.dll"))
            })
        {
            paths.insert("splash/3DfxSpl2.dll".into(), path);
        }
    }
    Ok(())
}

/// Replaces or adds the files of each overlay folder; the first folder holding a path wins.
fn overlay_folders(paths: &mut BTreeMap<String, PathBuf>, overlays: &[PathBuf]) -> Result<()> {
    let by_lowercase: BTreeMap<String, String> = paths
        .keys()
        .map(|key| (key.to_lowercase(), key.clone()))
        .collect();
    let mut overlaid = std::collections::BTreeSet::new();
    for folder in overlays {
        for item in walkdir::WalkDir::new(folder).follow_links(false) {
            let item = item.with_context(|| folder.display().to_string())?;
            if !item.file_type().is_file() {
                continue;
            }
            let relative = item
                .path()
                .strip_prefix(folder)?
                .to_string_lossy()
                .replace('\\', "/");
            let key = by_lowercase
                .get(&relative.to_lowercase())
                .cloned()
                .unwrap_or(relative);
            if overlaid.insert(key.clone()) {
                paths.insert(key, item.into_path());
            }
        }
    }
    Ok(())
}

impl Files {
    fn file_info(&self, path: &str) -> Option<&FileInfo> {
        self.manifest_index
            .get(&path.to_ascii_lowercase())
            .map(|index| &self.manifest.files[*index])
    }

    /// The file on disk behind a manifest path (case-insensitive), including disc and overlay files.
    pub fn local(&self, path: &str) -> Option<&Path> {
        self.paths
            .get(&self.file_info(path)?.path)
            .map(PathBuf::as_path)
    }
}

impl ReadAssets for Files {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn read_range(&self, path: &str, start: u64, length: usize) -> Result<Vec<u8>> {
        let info = self
            .file_info(path)
            .with_context(|| format!("unknown original file {path}"))?;
        ensure!(
            start <= info.bytes && length as u64 <= info.bytes - start,
            "{path}: range outside original file"
        );
        if let Some(bytes) = self.patched.get(&info.path) {
            let start = usize::try_from(start)?;
            return Ok(bytes[start..start + length].to_vec());
        }
        let path = self
            .paths
            .get(&info.path)
            .context("original source disappeared")?;
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0; length];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

pub struct Library {
    pub install: GameInstall,
    pub catalog: Catalog,
    pub cache: PathBuf,
    runtime: Mutex<runtime::Library<Files>>,
}
impl Library {
    pub fn open(
        install: GameInstall,
        cache: PathBuf,
        progress: impl Fn(usize, usize, &str),
    ) -> Result<Self> {
        let cache = install.cache_path(&cache)?;
        let runtime = runtime::Library::open(Files::open(&install)?, progress)?;
        let catalog = runtime.catalog.clone();
        let bytes = serde_json::to_vec(&catalog)?;
        publish(
            &cache
                .join("viewer")
                .join(&catalog.generation)
                .join("catalog.json"),
            &bytes,
        )?;
        publish(&cache.join("viewer/catalog.json"), &bytes)?;
        Ok(Self {
            install,
            catalog,
            cache,
            runtime: Mutex::new(runtime),
        })
    }
    /// Reads an archive index and returns the updated runtime catalog.
    pub fn expand(&self, path: &str) -> Result<Catalog> {
        let mut runtime = self
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("asset decoder unavailable"))?;
        runtime.expand(path)?;
        Ok(runtime.catalog.clone())
    }
    /// Locates an asset by ID, reading archive indexes as needed, and returns the updated catalog.
    pub fn resolve(&self, id: &str, path: Option<&str>) -> Result<Catalog> {
        let mut runtime = self
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("asset decoder unavailable"))?;
        runtime.resolve(id, path)?;
        Ok(runtime.catalog.clone())
    }
    pub fn prepare(&self, id: &str, palette: Option<&str>) -> Result<PathBuf> {
        let mut runtime = self
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("asset decoder unavailable"))?;
        let entry = runtime
            .catalog
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .context("unknown catalog item")?;
        let path = self.cache.join(self.catalog.preview_path(entry, palette));
        if let Ok(bytes) = std::fs::read(&path)
            && let Ok(preview) = serde_json::from_slice::<Preview>(&bytes)
            && preview.validate().is_ok()
            && !matches!(preview.content, crate::Content::Unavailable { .. })
            && preview.files().iter().all(|file| {
                self.cache
                    .join(file)
                    .metadata()
                    .is_ok_and(|meta| meta.len() > 0)
            })
        {
            return Ok(path);
        }
        let prepared = runtime.prepare(id, palette)?;
        for (file, bytes) in prepared.files {
            publish(&self.cache.join(file), &bytes)?;
        }
        publish(&path, &serde_json::to_vec(&prepared.preview)?)?;
        Ok(path)
    }
}

/// Rename publishes a complete file; temporary names do not collide between processes.
/// A file that already holds these bytes is left alone: replacing it is wasted work, and on
/// Windows the rename fails with "Access is denied" while another program has the file open.
pub fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    if std::fs::read(path).is_ok_and(|existing| existing == bytes) {
        return Ok(());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    let temp = path.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::write(&temp, bytes).with_context(|| format!("write {}", temp.display()))?;
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(temp);
        return Err(error).with_context(|| format!("replace {}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Category, Source, runtime::entry};

    #[cfg(unix)]
    #[test]
    fn native_source_reads_shared_links_under_the_install_relative_names() -> Result<()> {
        use std::os::unix::fs::symlink;
        let root =
            std::env::temp_dir().join(format!("cyrus-shared-install-{}", std::process::id()));
        std::fs::create_dir_all(root.join("shared/maps"))?;
        std::fs::create_dir_all(root.join("run/fxart"))?;
        std::fs::write(root.join("shared/maps/example.txt"), b"shared map")?;
        std::fs::write(root.join("shared/text.txt"), b"shared text")?;
        std::fs::write(root.join("run/RGFX.EXE"), b"synthetic executable")?;
        symlink("../shared/maps", root.join("run/maps"))?;
        symlink("../shared/text.txt", root.join("run/ENGLISH.RTX"))?;
        let install = GameInstall::open(&root.join("run"))?;
        let source = Files::open(&install)?;
        let map = source.read_range("maps/example.txt", 0, 10);
        let text = source.read_range("ENGLISH.RTX", 0, 11);
        std::fs::remove_dir_all(root)?;
        assert_eq!(map?, b"shared map");
        assert_eq!(text?, b"shared text");
        Ok(())
    }

    #[test]
    fn publish_replaces_changed_files_and_skips_identical_ones() {
        let dir = std::env::temp_dir().join(format!("cyrus-publish-{}", std::process::id()));
        let path = dir.join("nested/a.bin");
        super::publish(&path, b"one").unwrap();
        // An unchanged file is not rewritten, even when it is read-only (the stand-in for
        // "open in another program" that Linux can reproduce).
        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&path, locked).unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        super::publish(&path, b"one").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
        std::fs::set_permissions(&path, writable).unwrap();
        super::publish(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let leftovers = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(leftovers, 1, "no temporary files remain");
    }
    #[test]
    fn identity_preserves_same_name_files_and_archive_members() {
        let a = entry("fxart/A.ROB", 0, Category::Models, Source::Model(0), "TREE");
        let b = entry("maps/A.ROB", 0, Category::Models, Source::Model(0), "TREE");
        let c = entry("fxart/A.ROB", 0, Category::Models, Source::Model(1), "TREE");
        assert_ne!(a.id, b.id);
        assert_ne!(a.id, c.id);
    }

    fn write(root: &Path, relative: &str, bytes: &[u8]) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn range_reads_preserve_case_resolution_bounds_and_fresh_scans() {
        let root = std::env::temp_dir().join(format!("cyrus-range-lookup-{}", std::process::id()));
        write(&root, "maps/Mixed.RGM", b"abcdef");
        let install = GameInstall { root: root.clone() };
        let source = Files::scan_with(&install, false, &[], &[], None).unwrap();
        assert_eq!(source.read_range("MAPS/mIxEd.rgm", 2, 3).unwrap(), b"cde");
        assert_eq!(
            source.local("MAPS/mIxEd.rgm"),
            Some(root.join("maps/Mixed.RGM").as_path())
        );
        assert!(
            source
                .read_range("maps/mixed.rgm", 6, 0)
                .unwrap()
                .is_empty()
        );
        for (start, length) in [(7, 0), (6, 1), (u64::MAX, usize::MAX)] {
            let error = source
                .read_range("maps/mixed.rgm", start, length)
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("maps/mixed.rgm: range outside original file")
            );
        }
        write(&root, "maps/NEW.RGM", b"new");
        assert!(source.read_range("maps/new.rgm", 0, 3).is_err());
        let fresh = Files::scan_with(&install, false, &[], &[], None).unwrap();
        assert_eq!(fresh.read_range("maps/new.rgm", 0, 3).unwrap(), b"new");
        std::fs::write(root.join("maps/Mixed.RGM"), b"a").unwrap();
        assert!(source.read_range("maps/mixed.rgm", 0, 6).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn range_reads_keep_the_first_case_insensitive_manifest_match() {
        let root = std::env::temp_dir().join(format!("cyrus-range-case-{}", std::process::id()));
        write(&root, "maps/A.RGM", b"first");
        write(&root, "maps/a.rgm", b"other");
        let install = GameInstall { root: root.clone() };
        let source = Files::scan_with(&install, false, &[], &[], None).unwrap();
        assert_eq!(
            source.manifest.find("MAPS/a.RGM").unwrap().path,
            "maps/A.RGM"
        );
        assert_eq!(source.read_range("MAPS/a.RGM", 0, 5).unwrap(), b"first");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "manual isolated range lookup measurement"]
    fn range_lookup_measurement() {
        let root = std::env::temp_dir().join(format!("cyrus-range-timing-{}", std::process::id()));
        for index in 0..2048 {
            write(&root, &format!("maps/{index:04}.RGM"), b"range data");
        }
        let install = GameInstall { root: root.clone() };
        let source = Files::scan_with(&install, false, &[], &[], None).unwrap();
        for sample in 0..3 {
            let started = std::time::Instant::now();
            for _ in 0..4096 {
                assert_eq!(source.read_range("MAPS/2047.rgm", 1, 4).unwrap(), b"ange");
            }
            eprintln!(
                "range lookup sample={sample} files=2048 reads=4096 elapsed={:?}",
                started.elapsed()
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn overlay_files_replace_match_ignoring_case_add_and_prefer_the_first_folder() {
        let dir = std::env::temp_dir().join(format!("cyrus-overlay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (install, first, second) = (dir.join("install"), dir.join("first"), dir.join("second"));
        write(&install, "fxart/Tex.3DC", b"original");
        write(&install, "maps/KEEP.RGM", b"kept");
        write(&first, "FXART/tex.3dc", b"first");
        write(&first, "sound/new.wav", b"added");
        write(&second, "fxart/Tex.3DC", b"second");
        let install = GameInstall { root: install };
        let files = Files::scan_with(&install, true, &[first, second], &[], None).unwrap();
        let read = |path: &str| {
            files
                .read_range(path, 0, files.manifest.find(path).unwrap().bytes as usize)
                .unwrap()
        };
        assert_eq!(read("fxart/Tex.3DC"), b"first");
        assert_eq!(read("maps/KEEP.RGM"), b"kept");
        assert_eq!(read("sound/new.wav"), b"added");
        assert_eq!(files.manifest.files.len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_ini_patch_changes_the_served_text_and_manifest_but_not_the_install() {
        let dir = std::env::temp_dir().join(format!("cyrus-ini-patch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let original = b"[attack65]
damage = 10
";
        write(&dir.join("install"), "COMBAT.INI", original);
        write(
            &dir.join("install"),
            "ITEM.INI",
            b"[a]
b = 1
",
        );
        let install = GameInstall {
            root: dir.join("install"),
        };
        let patch = crate::ini_patch::IniPatch {
            file: "combat.ini".into(),
            sections: vec!["attack65".into()],
            key: "damage".into(),
            value: Some("100".into()),
            find: None,
            replace: None,
        };
        let files =
            Files::scan_with(&install, true, &[], std::slice::from_ref(&patch), None).unwrap();
        let read = |path: &str| {
            files
                .read_range(path, 0, files.manifest.find(path).unwrap().bytes as usize)
                .unwrap()
        };
        assert_eq!(
            read("COMBAT.INI"),
            b"[attack65]
damage = 100
"
        );
        assert_eq!(
            read("ITEM.INI"),
            b"[a]
b = 1
"
        );
        assert_eq!(
            std::fs::read(dir.join("install/COMBAT.INI")).unwrap(),
            original
        );
        let missing = crate::ini_patch::IniPatch {
            file: "NOPE.INI".into(),
            ..patch
        };
        let error = Files::scan_with(&install, true, &[], &[missing], None)
            .err()
            .expect("a patch for an absent file fails");
        assert!(error.to_string().contains("NOPE.INI"), "{error:#}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn text_patches_change_the_dialogue_files_digest_only() {
        let dir = std::env::temp_dir().join(format!("cyrus-text-digest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write(&dir.join("install"), "ENGLISH.RTX", b"dialogue");
        write(&dir.join("install"), "ITEM.INI", b"[a]");
        let install = GameInstall {
            root: dir.join("install"),
        };
        let digests = |text: Option<&str>| {
            let files = Files::scan_with(&install, true, &[], &[], text).unwrap();
            ["ENGLISH.RTX", "ITEM.INI"]
                .map(|path| files.manifest.find(path).unwrap().digest.clone())
        };
        let (plain, patched, other) = (digests(None), digests(Some("a")), digests(Some("b")));
        assert_ne!(plain[0], patched[0]);
        assert_ne!(patched[0], other[0]);
        assert_eq!(plain[1], patched[1]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
