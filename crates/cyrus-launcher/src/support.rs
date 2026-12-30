//! Monitor the launched game and export a local diagnostic ZIP with an optional native save.
use anyhow::{Context, Result, ensure};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zip::{ZipWriter, write::SimpleFileOptions};

// Keep the launcher small even if a driver floods stderr. The daily log is on disk.
const STDERR_BYTES: usize = 64 * 1024;
const LOG_BYTES: u64 = 512 * 1024;

pub struct Game {
    child: Child,
    stderr: mpsc::Receiver<Vec<u8>>,
}

pub enum Exit {
    Clean,
    Failed(Diagnostics),
}

#[derive(Default, Clone)]
pub struct Diagnostics {
    pub failure: Option<String>,
    stderr: Vec<u8>,
}

impl Game {
    pub fn stop(&mut self) -> io::Result<()> {
        if self.child.try_wait()?.is_none() {
            self.child.kill()?;
        }
        self.child.wait()?;
        Ok(())
    }
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        let mut child = command.stderr(Stdio::piped()).spawn()?;
        let (sender, stderr) = mpsc::channel();
        if let Some(pipe) = child.stderr.take() {
            std::thread::spawn(move || {
                let _ = sender.send(tail(pipe));
            });
        }
        Ok(Self { child, stderr })
    }

    /// Pending, a normal exit, or a failure (including signals and Windows exceptions).
    pub fn poll(&mut self) -> io::Result<Option<Exit>> {
        let Some(status) = self.child.try_wait()? else {
            return Ok(None);
        };
        if status.success() {
            return Ok(Some(Exit::Clean));
        }
        // A descendant can inherit the pipe. Never wait indefinitely for EOF.
        let stderr = self
            .stderr
            .recv_timeout(Duration::from_millis(100))
            .unwrap_or_default();
        Ok(Some(Exit::Failed(Diagnostics {
            failure: Some(format!(
                "Game process {} ended unexpectedly ({status}).",
                self.child.id()
            )),
            stderr,
        })))
    }
}

impl Diagnostics {
    pub fn summary(&self) -> String {
        format!(
            "{} {}",
            self.failure
                .as_deref()
                .unwrap_or("Asset generation failed."),
            String::from_utf8_lossy(&self.stderr)
        )
    }
}

fn tail(mut reader: impl Read) -> Vec<u8> {
    let mut bytes = VecDeque::with_capacity(STDERR_BYTES);
    let mut buf = [0; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                bytes.drain(..(bytes.len() + n).saturating_sub(STDERR_BYTES));
                bytes.extend(&buf[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    bytes.into()
}

#[derive(Clone, PartialEq)]
pub struct Save {
    path: PathBuf,
    modified: SystemTime,
    size: u64,
    pub name: String,
}

impl Save {
    fn open(&self) -> Result<File> {
        ensure!(
            self.path.symlink_metadata()?.is_file(),
            "Expected a regular save file"
        );
        let mut file = File::open(&self.path)?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && metadata.modified()? == self.modified
                && metadata.len() == self.size,
            "The save changed. Reopen Technical Support and select it again."
        );
        let mut magic = [0; b"CYRUS-SLOT\n".len()];
        file.read_exact(&mut magic)?;
        ensure!(&magic == b"CYRUS-SLOT\n", "Unrecognized Cyrus slot");
        file.rewind()?;
        Ok(file)
    }
}

/// Limit selection to native slot names. Never traverse the game installation.
pub fn saves(directory: &Path) -> io::Result<Vec<Save>> {
    let mut saves = Vec::new();
    for number in 0..=299 {
        let name = format!("{number:03}.cyrus");
        let path = directory.join(&name);
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => saves.push(Save {
                name,
                path,
                modified: meta.modified()?,
                size: meta.len(),
            }),
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    saves.sort_by_key(|s| std::cmp::Reverse(s.modified));
    Ok(saves)
}

fn latest_log(dir: &Path) -> io::Result<Option<File>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut latest = None;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.len() == 20
            && name.starts_with("cyrus.")
            && name.ends_with(".log")
            && name.as_bytes()[6..16]
                .iter()
                .enumerate()
                .all(|(i, b)| match i {
                    4 | 7 => *b == b'-',
                    _ => b.is_ascii_digit(),
                })
            && entry.file_type()?.is_file()
        {
            latest = latest.max(Some(entry.path()));
        }
    }
    latest.map(File::open).transpose()
}

impl Diagnostics {
    /// Publish only a finished ZIP. The player chooses any save to include.
    pub fn export(
        &self,
        folder: &Path,
        logs: &Path,
        settings: &str,
        save: Option<&Save>,
    ) -> Result<PathBuf> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let path = folder.join(format!("cyrus-support-{now}.zip"));
        fs::create_dir_all(folder).context("Creating the support folder")?;
        let mut temp = tempfile::NamedTempFile::new_in(folder)?;
        let mut zip = ZipWriter::new(temp.as_file_mut());
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("report.txt", options)?;
        writeln!(
            zip,
            "Cyrus launcher {}\nPlatform {} {}\nExport time (Unix ms) {now}\n{}\n{settings}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.failure.as_deref().unwrap_or("Manual report")
        )?;
        if !self.stderr.is_empty() {
            zip.start_file("stderr.txt", options)?;
            zip.write_all(&self.stderr)?;
        }
        if let Some(mut log) = latest_log(logs)? {
            let start = log.metadata()?.len().saturating_sub(LOG_BYTES);
            log.seek(SeekFrom::Start(start))?;
            zip.start_file("cyrus.log", options)?;
            io::copy(&mut log.take(LOG_BYTES), &mut zip)?;
        }
        if let Some(save) = save {
            let file = save
                .open()
                .with_context(|| format!("Reading {}", save.name))?;
            zip.start_file(
                format!("slots/{}", save.name),
                options.large_file(save.size >= u32::MAX as u64),
            )?;
            ensure!(
                io::copy(&mut file.take(save.size), &mut zip)? == save.size,
                "Save truncated during export"
            );
        }
        zip.finish()?.sync_all()?;
        temp.persist_noclobber(&path)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::ZipArchive;

    #[test]
    fn child_fixture() {
        if let Ok(code) = std::env::var("CYRUS_TEST_CHILD_EXIT") {
            eprintln!("diagnostic from game");
            std::process::exit(code.parse().unwrap());
        }
    }

    fn run_child(code: i32) -> Exit {
        let mut game = Game::spawn(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "support::tests::child_fixture", "--nocapture"])
                .stdout(Stdio::null())
                .env("CYRUS_TEST_CHILD_EXIT", code.to_string()),
        )
        .unwrap();
        let start = std::time::Instant::now();
        loop {
            if let Some(result) = game.poll().unwrap() {
                return result;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn clean_quit_and_failure_are_distinct() {
        assert!(matches!(run_child(0), Exit::Clean));
        let Exit::Failed(report) = run_child(17) else {
            panic!("missed failure")
        };
        assert!(report.failure.unwrap().contains("17"));
        assert!(String::from_utf8_lossy(&report.stderr).contains("diagnostic from game"));
    }

    #[test]
    fn stderr_retains_only_the_tail() {
        let mut input = vec![b'x'; STDERR_BYTES * 3];
        input.extend_from_slice(b"last");
        let output = tail(input.as_slice());
        assert_eq!(output.len(), STDERR_BYTES);
        assert!(output.ends_with(b"last"));
    }

    #[test]
    fn export_limits_logs_and_only_includes_the_selected_save() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let slot = b"CYRUS-SLOT\nexample";
        for name in [
            "002.cyrus",
            "300.cyrus",
            "install.json",
            "SAVEGAME.SAV",
            "launcher.json",
        ] {
            fs::write(root.join(name), slot)?;
        }
        let choices = saves(root)?;
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].name, "002.cyrus");
        let report = Diagnostics::default();
        let manual = report.export(root, root, "fog = Modern", None)?;
        let mut zip = ZipArchive::new(File::open(&manual)?)?;
        assert_eq!(zip.len(), 1);
        let mut text = String::new();
        zip.by_name("report.txt")?.read_to_string(&mut text)?;
        assert!(text.contains("fog = Modern"));
        drop(zip);
        fs::remove_file(manual)?;
        fs::write(root.join("cyrus.2026-01-01.log"), "old")?;
        fs::write(
            root.join("cyrus.2026-01-02.log"),
            vec![b'x'; LOG_BYTES as usize + 1],
        )?;
        fs::write(root.join("cyrus-viewer.2026-01-03.log"), "viewer")?;
        let Exit::Failed(report) = run_child(17) else {
            panic!("missed failure")
        };
        let path = report.export(root, root, "", choices.first())?;
        let mut zip = ZipArchive::new(File::open(path)?)?;
        assert_eq!(zip.len(), 4);
        assert_eq!(zip.by_name("cyrus.log")?.size(), LOG_BYTES);
        assert!(zip.by_name("stderr.txt")?.size() > 0);
        let mut bytes = Vec::new();
        zip.by_name("slots/002.cyrus")?.read_to_end(&mut bytes)?;
        assert_eq!(bytes, slot);
        assert_eq!(fs::read(root.join("002.cyrus"))?, slot);
        Ok(())
    }

    #[test]
    fn changed_slot_aborts_export_without_partial_zip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let path = root.join("001.cyrus");
        fs::write(&path, "CYRUS-SLOT\nfirst")?;
        let choices = saves(root)?;
        fs::write(&path, "CYRUS-SLOT\nreplacement")?;
        assert!(
            Diagnostics::default()
                .export(root, root, "", choices.first())
                .is_err()
        );
        assert_eq!(fs::read_dir(root)?.count(), 1);
        Ok(())
    }
}

#[cfg(test)]
#[cfg(unix)]
mod generation_tests {
    use super::*;

    #[test]
    fn cancellation_reaps_generation_process() {
        let mut command = Command::new("sh");
        command.args(["-c", "exec sleep 30"]);
        let mut generation = Game::spawn(&mut command).unwrap();
        generation.stop().unwrap();
        assert!(generation.child.try_wait().unwrap().is_some());
        generation.stop().unwrap();
    }
}
