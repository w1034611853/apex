use crate::simulator::{SimulateRequest, simulate_live_video};
use anyhow::{Context, Result, ensure};
use apex_store::Store;
use apex_vision::geometry::AspectMode;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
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

fn default_hardware_accel() -> bool {
    true
}

fn effective_concurrency(requested: usize) -> usize {
    if requested == 0 {
        (std::thread::available_parallelism().map_or(2, usize::from) / 2).clamp(2, 4)
    } else {
        requested.clamp(1, 8)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportRequest {
    pub folder_path: PathBuf,
    pub account_override: Option<String>,
    pub fps: f64,
    #[serde(default = "default_skip_existing")]
    pub skip_existing: bool,
    #[serde(default = "default_hardware_accel")]
    pub hardware_accel: bool,
    #[serde(default)]
    pub concurrency: usize,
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
    pub active_workers: usize,
    pub hardware_accel: bool,
    pub effective_concurrency: usize,
}

#[derive(Default)]
struct Shared {
    status: Mutex<BatchImportStatus>,
    active_files: Mutex<Vec<String>>,
    db_write: Arc<Mutex<()>>,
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
                hardware_accel: request.hardware_accel,
                effective_concurrency: effective_concurrency(request.concurrency),
                ..Default::default()
            };
        }
        let shared = self.shared.clone();
        if let Err(error) = thread::Builder::new()
            .name("apex-batch-import".into())
            .spawn(move || {
                run_with(
                    &shared,
                    request,
                    db_path,
                    |path, request, db, cancel, db_write| {
                        let report = simulate_live_video(simulation_request(
                            path, request, db, cancel, db_write,
                        ))?;
                        Ok(report
                            .matches
                            .iter()
                            .filter(|saved| saved.match_id.is_some())
                            .count())
                    },
                );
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

fn simulation_request(
    path: &Path,
    request: &BatchImportRequest,
    db_path: &Path,
    cancel: Arc<AtomicBool>,
    db_write: Arc<Mutex<()>>,
) -> SimulateRequest {
    SimulateRequest {
        input_path: path.to_path_buf(),
        db_path: Some(db_path.to_path_buf()),
        sample_fps: request.fps as f32,
        account_override: request.account_override.clone(),
        aspect_mode: request.aspect_mode,
        hardware_accel: request.hardware_accel,
        cancel: Some(cancel),
        db_write_lock: Some(db_write),
        ..Default::default()
    }
}

fn current_file(active: &[String]) -> Option<String> {
    let first = active.first()?;
    if active.len() == 1 {
        Some(first.clone())
    } else {
        let name = Path::new(first)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(first);
        Some(format!("{name} (+{} 并行)", active.len() - 1))
    }
}

fn run_with<F>(shared: &Shared, request: BatchImportRequest, db_path: PathBuf, process: F)
where
    F: Fn(&Path, &BatchImportRequest, &Path, Arc<AtomicBool>, Arc<Mutex<()>>) -> Result<usize>
        + Send
        + Sync,
{
    let result = (|| -> Result<()> {
        {
            let mut status = shared.status.lock().unwrap();
            status.hardware_accel = request.hardware_accel;
            status.effective_concurrency = effective_concurrency(request.concurrency);
        }
        let files = discover_videos(&request.folder_path)?;
        shared.status.lock().unwrap().total_files = files.len();
        let existing = request
            .skip_existing
            .then(|| Store::open(&db_path))
            .transpose()?;
        let mut queue = VecDeque::new();
        for path in files {
            if shared.cancel.load(Ordering::Relaxed) {
                break;
            }
            let display = path.display().to_string();
            if let Some(store) = &existing
                && store.has_video_path(&display)?
            {
                let mut status = shared.status.lock().unwrap();
                status.processed_files += 1;
                status.skipped_files += 1;
            } else {
                queue.push_back(path);
            }
        }
        let queue = Mutex::new(queue);
        let worker_count =
            effective_concurrency(request.concurrency).min(queue.lock().unwrap().len());
        thread::scope(|scope| {
            for _ in 0..worker_count {
                let queue = &queue;
                let process = &process;
                let request = &request;
                let db_path = &db_path;
                scope.spawn(move || {
                    loop {
                        if shared.cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let Some(path) = queue.lock().unwrap().pop_front() else {
                            break;
                        };
                        if shared.cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let display = path.display().to_string();
                        {
                            let mut active = shared.active_files.lock().unwrap();
                            active.push(display.clone());
                            let mut status = shared.status.lock().unwrap();
                            status.active_workers = active.len();
                            status.current_file = current_file(&active);
                        }
                        let outcome = process(
                            &path,
                            request,
                            db_path,
                            shared.cancel.clone(),
                            shared.db_write.clone(),
                        );
                        {
                            let mut active = shared.active_files.lock().unwrap();
                            active.retain(|active| active != &display);
                            let mut status = shared.status.lock().unwrap();
                            status.active_workers = active.len();
                            status.current_file = current_file(&active);
                            match outcome {
                                Ok(imported) => {
                                    status.processed_files += 1;
                                    status.imported_matches += imported;
                                }
                                Err(_) if shared.cancel.load(Ordering::Relaxed) => {}
                                Err(error) => {
                                    status.processed_files += 1;
                                    status.failed_files += 1;
                                    status.last_error = Some(format!("{display}：{error:#}"));
                                }
                            }
                        }
                        if shared.cancel.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                });
            }
        });
        Ok(())
    })();
    let mut status = shared.status.lock().unwrap();
    if let Err(error) = result {
        status.last_error = Some(format!("{error:#}"));
    }
    status.cancelled |= shared.cancel.load(Ordering::Relaxed);
    status.active_workers = 0;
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
            hardware_accel: true,
            concurrency: 0,
            aspect_mode: AspectMode::Auto,
        }
    }

    #[test]
    fn concurrency_is_clamped_and_hardware_reaches_simulation() -> Result<()> {
        assert!((2..=4).contains(&effective_concurrency(0)));
        for (requested, expected) in [(1, 1), (2, 2), (4, 4), (6, 6), (8, 8), (20, 8)] {
            assert_eq!(effective_concurrency(requested), expected);
        }
        let tmp = tempfile::tempdir()?;
        let mut request = request(tmp.path());
        request.hardware_accel = false;
        request.concurrency = 6;
        let request = request.prepare()?;
        let simulated = simulation_request(
            &tmp.path().join("video.mp4"),
            &request,
            &tmp.path().join("review.sqlite"),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(())),
        );
        assert!(!simulated.hardware_accel);
        assert_eq!(request.concurrency, 6);
        Ok(())
    }

    #[test]
    fn parallel_workers_dedup_and_save_without_sqlite_contention() -> Result<()> {
        use std::sync::atomic::AtomicUsize;

        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("videos");
        for name in ["one.mp4", "two.mp4", "three.mp4", "four.mp4", "five.mp4"] {
            video(&root.join(name));
        }
        let db = tmp.path().join("review.sqlite");
        Store::open(&db)?.save(&Review {
            game: Match {
                id: "existing".into(),
                video_path: Some(
                    apex_pipeline::strip_windows_verbatim_prefix(
                        &root.join("one.mp4").canonicalize()?,
                    )
                    .display()
                    .to_string(),
                ),
                ..Default::default()
            },
            ..Default::default()
        })?;
        let controller = BatchImportController::default();
        let mut request = request(&root);
        request.concurrency = 4;
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        run_with(
            &controller.shared,
            request.prepare()?,
            db.clone(),
            |path, _, db, _, db_write| {
                let running = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(running, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(25));
                let saved = {
                    let _guard = db_write.lock().unwrap();
                    Store::open(db)?.save(&Review {
                        game: Match {
                            id: path.file_stem().unwrap().to_string_lossy().into_owned(),
                            video_path: Some(path.display().to_string()),
                            ..Default::default()
                        },
                        ..Default::default()
                    })
                };
                active.fetch_sub(1, Ordering::SeqCst);
                saved?;
                Ok(1)
            },
        );
        let status = controller.status();
        assert_eq!(status.total_files, 5);
        assert_eq!(status.processed_files, 5);
        assert_eq!(status.skipped_files, 1);
        assert_eq!(status.imported_matches, 4);
        assert_eq!(status.failed_files, 0, "{:?}", status.last_error);
        assert_eq!(status.active_workers, 0);
        assert!(peak.load(Ordering::SeqCst) >= 2);
        assert_eq!(
            Store::open(&db)?.list(apex_store::Filter::default())?.len(),
            5
        );
        Ok(())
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
            |path, request, db, _, db_write| {
                assert_eq!(request.fps, 4.0);
                let _guard = db_write.lock().unwrap();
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
        run_with(&controller.shared, req, db, |_, _, _, _, _| {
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
        let mut req = request(&root);
        req.concurrency = 1;
        run_with(
            &controller.shared,
            req.prepare()?,
            tmp.path().join("review.sqlite"),
            |_, _, _, cancel, _| {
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
    fn cancellation_joins_parallel_workers_without_failures() -> Result<()> {
        use std::sync::atomic::AtomicUsize;

        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("videos");
        for name in ["one.mp4", "two.mp4", "three.mp4", "four.mp4"] {
            video(&root.join(name));
        }
        let controller = BatchImportController::default();
        let mut request = request(&root);
        request.concurrency = 4;
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = calls.clone();
        run_with(
            &controller.shared,
            request.prepare()?,
            tmp.path().join("review.sqlite"),
            |_, _, _, cancel, _| {
                if worker_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    cancel.store(true, Ordering::Relaxed);
                }
                anyhow::bail!("simulation cancelled")
            },
        );
        let status = controller.status();
        assert!(calls.load(Ordering::SeqCst) >= 1);
        assert!(status.cancelled);
        assert!(status.finished);
        assert_eq!(status.failed_files, 0);
        assert_eq!(status.active_workers, 0);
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
        run_with(
            &controller.shared,
            req,
            tmp.path().join("review.sqlite"),
            |path, _, _, _, _| {
                if path.file_name().is_some_and(|name| name == "bad.mp4") {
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
