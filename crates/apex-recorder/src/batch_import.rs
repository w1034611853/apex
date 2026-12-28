use crate::simulator::{SimulateRequest, simulate_live_video};
use anyhow::{Context, Result, ensure};
use apex_store::Store;
use apex_vision::geometry::AspectMode;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

fn default_skip_existing() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportRequest {
    pub folder_path: PathBuf,
    pub account_override: Option<String>,
    pub fps: f64,
    #[serde(default = "default_skip_existing")]
    pub skip_existing: bool,
    pub aspect_mode: AspectMode,
}

impl BatchImportRequest {
    fn prepare(mut self) -> Result<Self> {
        ensure!(!self.folder_path.as_os_str().is_empty(), "请选择录像文件夹");
        self.folder_path = apex_pipeline::strip_windows_verbatim_prefix(
            &self
                .folder_path
                .canonicalize()
                .context("无法访问录像文件夹")?,
        );
        ensure!(self.folder_path.is_dir(), "录像路径不是文件夹");
        self.account_override = self
            .account_override
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        self.fps = if self.fps.is_finite() {
            self.fps.clamp(0.5, 4.0)
        } else {
            1.0
        };
        Ok(self)
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BatchImportStatus {
    pub running: bool,
    pub cancelled: bool,
    pub folder_path: String,
    pub total_files: usize,
    pub processed_files: usize,
    pub imported_matches: usize,
    pub skipped_files: usize,
    pub failed_files: usize,
    pub current_file: Option<String>,
    pub last_error: Option<String>,
    pub finished: bool,
}

#[derive(Default)]
struct Shared {
    status: Mutex<BatchImportStatus>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct BatchImportController {
    shared: Arc<Shared>,
}

impl BatchImportController {
    pub fn start(&self, request: BatchImportRequest, db_path: PathBuf) -> Result<()> {
        let request = request.prepare()?;
        {
            let mut status = self.shared.status.lock().unwrap();
            ensure!(!status.running, "批量导入已在运行");
            self.shared.cancel.store(false, Ordering::Relaxed);
            *status = BatchImportStatus {
                running: true,
                folder_path: request.folder_path.display().to_string(),
                ..Default::default()
            };
        }
        let shared = self.shared.clone();
        if let Err(error) = thread::Builder::new()
            .name("apex-batch-import".into())
            .spawn(move || {
                run_with(&shared, request, db_path, |path, request, db, cancel| {
                    let report = simulate_live_video(SimulateRequest {
                        input_path: path.to_path_buf(),
                        db_path: Some(db.to_path_buf()),
                        sample_fps: request.fps as f32,
                        account_override: request.account_override.clone(),
                        aspect_mode: request.aspect_mode,
                        cancel: Some(cancel),
                        ..Default::default()
                    })?;
                    Ok(report
                        .matches
                        .iter()
                        .filter(|saved| saved.match_id.is_some())
                        .count())
                });
            })
        {
            let mut status = self.shared.status.lock().unwrap();
            status.running = false;
            status.finished = true;
            status.last_error = Some(format!("无法启动批量导入：{error}"));
            return Err(error.into());
        }
        Ok(())
    }

    pub fn status(&self) -> BatchImportStatus {
        self.shared.status.lock().unwrap().clone()
    }

    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
        let mut status = self.shared.status.lock().unwrap();
        if status.running {
            status.cancelled = true;
        }
    }
}

fn hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.'))
}

fn discover_videos(root: &Path) -> Result<Vec<PathBuf>> {
    fn walk(dir: &Path, files: &mut Vec<(PathBuf, Option<std::time::SystemTime>)>) -> Result<()> {
        for entry in fs::read_dir(dir).with_context(|| format!("无法扫描 {}", dir.display()))? {
            let entry = entry?;
            let path = entry.path();
            if hidden(&path) {
                continue;
            }
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                walk(&path, files)?;
                continue;
            }
            if !file_type.is_file()
                || !path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        matches!(ext.to_ascii_lowercase().as_str(), "mp4" | "mkv" | "mov")
                    })
            {
                continue;
            }
            let metadata = entry.metadata()?;
            if metadata.len() > 0 {
                files.push((path, metadata.modified().ok()));
            }
        }
        Ok(())
    }

    let mut files = Vec::new();
    walk(root, &mut files)?;
    files.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    Ok(files.into_iter().map(|(path, _)| path).collect())
}

fn run_with(
    shared: &Shared,
    request: BatchImportRequest,
    db_path: PathBuf,
    mut process: impl FnMut(&Path, &BatchImportRequest, &Path, Arc<AtomicBool>) -> Result<usize>,
) {
    let result = (|| -> Result<()> {
        let files = discover_videos(&request.folder_path)?;
        shared.status.lock().unwrap().total_files = files.len();
        let existing = request
            .skip_existing
            .then(|| Store::open(&db_path))
            .transpose()?;
        for path in files {
            if shared.cancel.load(Ordering::Relaxed) {
                break;
            }
            let display = path.display().to_string();
            shared.status.lock().unwrap().current_file = Some(display.clone());
            if let Some(store) = &existing
                && store.has_video_path(&display)?
            {
                let mut status = shared.status.lock().unwrap();
                status.processed_files += 1;
                status.skipped_files += 1;
                continue;
            }
            match process(&path, &request, &db_path, shared.cancel.clone()) {
                Ok(imported) => {
                    let mut status = shared.status.lock().unwrap();
                    status.processed_files += 1;
                    status.imported_matches += imported;
                }
                Err(_) if shared.cancel.load(Ordering::Relaxed) => break,
                Err(error) => {
                    let mut status = shared.status.lock().unwrap();
                    status.processed_files += 1;
                    status.failed_files += 1;
                    status.last_error = Some(format!("{display}：{error:#}"));
                }
            }
        }
        Ok(())
    })();
    let mut status = shared.status.lock().unwrap();
    if let Err(error) = result {
        status.last_error = Some(format!("{error:#}"));
    }
    status.cancelled |= shared.cancel.load(Ordering::Relaxed);
    status.running = false;
    status.finished = true;
    status.current_file = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_store::{Match, Review};
    use std::time::{Duration, UNIX_EPOCH};

    fn video(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, [1]).unwrap();
    }

    fn request(root: &Path) -> BatchImportRequest {
        BatchImportRequest {
            folder_path: root.to_path_buf(),
            account_override: None,
            fps: 1.0,
            skip_existing: true,
            aspect_mode: AspectMode::Auto,
        }
    }

    #[test]
    fn discovery_recurses_sorts_and_filters_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let old = tmp.path().join("2026-01-01/old.mp4");
        let new = tmp.path().join("2026-01-02/nested/new.MKV");
        video(&new);
        video(&old);
        video(&tmp.path().join("2026-01-02/other.mov"));
        video(&tmp.path().join(".hidden/ignored.mp4"));
        video(&tmp.path().join("2026-01-02/.ignored.mp4"));
        fs::write(tmp.path().join("2026-01-02/zero.mp4"), [])?;
        fs::write(tmp.path().join("notes.txt"), "ignored")?;
        for (path, seconds) in [(&old, 100), (&new, 200)] {
            fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))?;
        }
        let files = discover_videos(tmp.path())?;
        assert_eq!(files.first(), Some(&old));
        assert!(files.contains(&new));
        assert!(files.contains(&tmp.path().join("2026-01-02/other.mov")));
        assert_eq!(files.len(), 3);
        Ok(())
    }

    #[test]
    fn dedup_and_account_override_survive_a_second_run() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("videos");
        let first = root.join("first.mp4");
        let second = root.join("second.mp4");
        video(&first);
        video(&second);
        let db = tmp.path().join("review.sqlite");
        let mut store = Store::open(&db)?;
        store.save(&Review {
            game: Match {
                id: "existing".into(),
                video_path: Some(
                    apex_pipeline::strip_windows_verbatim_prefix(&first.canonicalize()?)
                        .display()
                        .to_string(),
                ),
                ..Default::default()
            },
            ..Default::default()
        })?;
        drop(store);

        let controller = BatchImportController::default();
        let mut req = request(&root);
        req.account_override = Some("  MisakaMikoto6606  ".into());
        req.fps = 99.0;
        req = req.prepare()?;
        run_with(
            &controller.shared,
            req.clone(),
            db.clone(),
            |path, request, db, _| {
                assert_eq!(request.fps, 4.0);
                Store::open(db)?.save(&Review {
                    game: Match {
                        id: "imported".into(),
                        account_name: request.account_override.clone().unwrap_or_default(),
                        video_path: Some(path.display().to_string()),
                        ..Default::default()
                    },
                    ..Default::default()
                })?;
                Ok(1)
            },
        );
        let status = controller.status();
        assert_eq!(status.total_files, 2);
        assert_eq!(status.processed_files, 2);
        assert_eq!(status.skipped_files, 1);
        assert_eq!(status.imported_matches, 1);
        let mut store = Store::open(&db)?;
        assert_eq!(
            store.review("imported")?.unwrap().game.account_name,
            "MisakaMikoto6606"
        );

        *controller.shared.status.lock().unwrap() = BatchImportStatus::default();
        run_with(&controller.shared, req, db, |_, _, _, _| {
            panic!("existing videos must be skipped before processing")
        });
        let status = controller.status();
        assert_eq!(status.processed_files, 2);
        assert_eq!(status.skipped_files, 2);
        assert_eq!(status.imported_matches, 0);
        Ok(())
    }

    #[test]
    fn cancellation_finishes_cleanly_after_the_current_video() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("videos");
        video(&root.join("one.mp4"));
        video(&root.join("two.mp4"));
        let controller = BatchImportController::default();
        let req = request(&root).prepare()?;
        run_with(
            &controller.shared,
            req,
            tmp.path().join("review.sqlite"),
            |_, _, _, cancel| {
                cancel.store(true, Ordering::Relaxed);
                Ok(1)
            },
        );
        let status = controller.status();
        assert!(status.cancelled);
        assert!(status.finished);
        assert!(!status.running);
        assert_eq!(status.processed_files, 1);
        assert_eq!(status.imported_matches, 1);
        assert_eq!(status.failed_files, 0);
        assert_eq!(status.current_file, None);
        Ok(())
    }

    #[test]
    fn one_bad_file_does_not_stop_the_batch() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("videos");
        video(&root.join("bad.mp4"));
        video(&root.join("good.mp4"));
        let controller = BatchImportController::default();
        let req = request(&root).prepare()?;
        let mut calls = 0;
        run_with(
            &controller.shared,
            req,
            tmp.path().join("review.sqlite"),
            |_, _, _, _| {
                calls += 1;
                if calls == 1 {
                    anyhow::bail!("bad video")
                }
                Ok(1)
            },
        );
        let status = controller.status();
        assert_eq!(status.processed_files, 2);
        assert_eq!(status.failed_files, 1);
        assert_eq!(status.imported_matches, 1);
        assert!(status.last_error.unwrap().contains("bad video"));
        Ok(())
    }
}
