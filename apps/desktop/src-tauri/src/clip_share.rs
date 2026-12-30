use apex_recorder::clipper::{ClipRequest, ClipResult, clip, default_clip_path};
use apex_recorder::highlight::{
    DEFAULT_MERGE_GAP_S, DEFAULT_POST_PADDING_S, DEFAULT_PRE_PADDING_S, HighlightEvent,
    ReelRequest, ReelResult, default_highlight_path, export_highlight_reel as export_reel,
    plan_highlights,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use tauri::AppHandle;

type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct ExportEventKey {
    ts_s: u64,
    kind: String,
    label: Option<String>,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct ExportClipKey {
    start_s: u64,
    end_s: u64,
    events: Vec<ExportEventKey>,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
enum ExportKey {
    Clip {
        source: PathBuf,
        start_s: u64,
        end_s: u64,
        label: String,
    },
    Reel {
        source: PathBuf,
        clips: Vec<ExportClipKey>,
    },
}

#[derive(Debug, Clone)]
enum ExportValue {
    Clip(ClipResult),
    Reel(ReelResult),
}

#[derive(Default)]
struct ExportTask {
    result: Mutex<Option<Result<ExportValue>>>,
    done: Condvar,
}

#[derive(Default)]
struct CoordinatorState {
    tasks: HashMap<ExportKey, Arc<ExportTask>>,
    running: usize,
}

#[derive(Default)]
struct ExportCoordinator {
    state: Mutex<CoordinatorState>,
    ready: Condvar,
}

impl ExportCoordinator {
    #[cfg(test)]
    fn run(
        &self,
        key: ExportKey,
        operation: impl FnOnce() -> Result<ExportValue>,
    ) -> Result<ExportValue> {
        self.run_guarded(key, || Ok(()), operation)
    }

    fn run_guarded<G>(
        &self,
        key: ExportKey,
        admit: impl FnOnce() -> Result<G>,
        operation: impl FnOnce() -> Result<ExportValue>,
    ) -> Result<ExportValue> {
        let (task, owner) = {
            let mut state = self.state.lock().unwrap();
            if let Some(task) = state.tasks.get(&key) {
                (task.clone(), false)
            } else {
                let task = Arc::new(ExportTask::default());
                state.tasks.insert(key.clone(), task.clone());
                (task, true)
            }
        };
        if !owner {
            let mut result = task.result.lock().unwrap();
            while result.is_none() {
                result = task.done.wait(result).unwrap();
            }
            return result.as_ref().unwrap().clone();
        }

        // Only the owner reserves the path. Hold it while queued and through Finalize.
        let _guard = match admit() {
            Ok(guard) => guard,
            Err(error) => {
                *task.result.lock().unwrap() = Some(Err(error.clone()));
                task.done.notify_all();
                self.state.lock().unwrap().tasks.remove(&key);
                return Err(error);
            }
        };
        {
            let mut state = self.state.lock().unwrap();
            while state.running >= 2 {
                state = self.ready.wait(state).unwrap();
            }
            state.running += 1;
        }
        let result = operation();
        *task.result.lock().unwrap() = Some(result.clone());
        task.done.notify_all();
        {
            let mut state = self.state.lock().unwrap();
            state.tasks.remove(&key);
            state.running -= 1;
        }
        self.ready.notify_all();
        result
    }
}

fn exports() -> &'static ExportCoordinator {
    static EXPORTS: OnceLock<ExportCoordinator> = OnceLock::new();
    EXPORTS.get_or_init(ExportCoordinator::default)
}

fn output_dir(app: &AppHandle) -> PathBuf {
    crate::desktop::output_dir(app)
}

#[tauri::command]
pub async fn export_highlight_clip(
    app: AppHandle,
    source_video: PathBuf,
    start_sec: f64,
    end_sec: f64,
    label: String,
) -> Result<ClipResult> {
    let output_path = default_clip_path(&source_video, &output_dir(&app), &label, start_sec);
    let key = ExportKey::Clip {
        source: source_video.clone(),
        start_s: start_sec.to_bits(),
        end_s: end_sec.to_bits(),
        label,
    };
    let destination = output_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        match exports().run_guarded(
            key,
            || crate::output_guard(&app, &destination),
            || {
                clip(ClipRequest {
                    source_video,
                    start_sec,
                    end_sec,
                    output_path,
                })
                .map(ExportValue::Clip)
                .map_err(|error| format!("{error:#}"))
            },
        )? {
            ExportValue::Clip(result) => Ok(result),
            ExportValue::Reel(_) => Err("导出任务类型不匹配".into()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

fn highlight_request(
    source_video: &Path,
    recording_dir: &Path,
    duration_sec: f64,
    events: &[HighlightEvent],
    pre_padding_s: Option<f64>,
    post_padding_s: Option<f64>,
    merge_gap_s: Option<f64>,
) -> Result<ReelRequest> {
    let clips = plan_highlights(
        duration_sec,
        events,
        pre_padding_s.unwrap_or(DEFAULT_PRE_PADDING_S),
        post_padding_s.unwrap_or(DEFAULT_POST_PADDING_S),
        merge_gap_s.unwrap_or(DEFAULT_MERGE_GAP_S),
    )
    .map_err(|error| format!("{error:#}"))?;
    Ok(ReelRequest {
        source_video: source_video.to_path_buf(),
        output_path: default_highlight_path(source_video, recording_dir),
        clips,
    })
}

#[tauri::command]
pub async fn export_highlight_reel(
    app: AppHandle,
    source_video: PathBuf,
    duration_sec: f64,
    start_sec: Option<f64>,
    events: Vec<HighlightEvent>,
    pre_padding_s: Option<f64>,
    post_padding_s: Option<f64>,
    merge_gap_s: Option<f64>,
) -> Result<ReelResult> {
    let mut request = highlight_request(
        &source_video,
        &output_dir(&app),
        duration_sec,
        &events,
        pre_padding_s,
        post_padding_s,
        merge_gap_s,
    )?;
    if let Some(start) = start_sec {
        if !start.is_finite() || start < 0. || start >= duration_sec {
            return Err("导入对局时间范围无效".into());
        }
        request.clips.retain_mut(|clip| {
            clip.start_s = clip.start_s.max(start);
            clip.duration_s = clip.end_s - clip.start_s;
            clip.duration_s > 0.
        });
    }
    let key = ExportKey::Reel {
        source: request.source_video.clone(),
        clips: request
            .clips
            .iter()
            .map(|clip| ExportClipKey {
                start_s: clip.start_s.to_bits(),
                end_s: clip.end_s.to_bits(),
                events: clip
                    .events
                    .iter()
                    .map(|event| ExportEventKey {
                        ts_s: event.ts_s.to_bits(),
                        kind: event.kind.clone(),
                        label: event.label.clone(),
                    })
                    .collect(),
            })
            .collect(),
    };
    let destination = request.output_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        match exports().run_guarded(
            key,
            || crate::output_guard(&app, &destination),
            || {
                export_reel(request)
                    .map(ExportValue::Reel)
                    .map_err(|error| format!("{error:#}"))
            },
        )? {
            ExportValue::Reel(result) => Ok(result),
            ExportValue::Clip(_) => Err("导出任务类型不匹配".into()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn reveal_file_in_explorer(path: PathBuf) -> Result<()> {
    let path = apex_pipeline::strip_windows_verbatim_prefix(&path);
    if !path.is_file() {
        return Err("找不到导出的文件".into());
    }
    let mut command = if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("explorer.exe");
        command.arg(format!("/select,{}", path.display()));
        command
    } else if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(&path);
        command
    } else {
        let parent = path.parent().unwrap_or(Path::new("."));
        let mut command = std::process::Command::new("xdg-open");
        command.arg(parent);
        command
    };
    command.spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn save_share_png(
    app: AppHandle,
    match_id: String,
    bytes: Vec<u8>,
) -> Result<Option<String>> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("分享图数据不是有效的 PNG".into());
    }
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("分享图超过 32 MB，无法保存".into());
    }
    let safe_id: String = match_id
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let safe_id = if safe_id.is_empty() {
        "match"
    } else {
        &safe_id
    };
    let directory = output_dir(&app).join("shares");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let file = rfd::AsyncFileDialog::new()
        .set_directory(&directory)
        .set_file_name(format!("{safe_id}_share.png"))
        .add_filter("PNG", &["png"])
        .save_file()
        .await;
    let Some(file) = file else {
        return Ok(None);
    };
    std::fs::write(file.path(), bytes).map_err(|error| error.to_string())?;
    Ok(Some(file.path().to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(ts_s: f64) -> HighlightEvent {
        HighlightEvent {
            ts_s,
            kind: "kill".into(),
            label: Some("击杀".into()),
        }
    }

    #[test]
    fn highlight_command_uses_defaults_and_plans_before_export() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("match.mp4");
        std::fs::write(&source, b"source").unwrap();
        let request = highlight_request(
            &source,
            dir.path(),
            120.0,
            &[event(30.0), event(32.0)],
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(request.clips.len(), 1);
        assert_eq!(request.clips[0].event_count, 2);
        assert_eq!(request.clips[0].start_s, 22.0);
        assert_eq!(request.clips[0].end_s, 36.0);
        assert_eq!(
            request.output_path.parent().unwrap(),
            dir.path().join("highlights")
        );
    }

    #[test]
    fn highlight_command_rejects_invalid_parameters_and_missing_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("match.mp4");
        std::fs::write(&source, b"source").unwrap();
        for (pre, post, gap) in [
            (Some(0.0), None, None),
            (None, Some(31.0), None),
            (None, None, Some(-1.0)),
        ] {
            assert!(
                highlight_request(&source, dir.path(), 120.0, &[event(30.0)], pre, post, gap)
                    .is_err()
            );
        }
        assert!(highlight_request(&source, dir.path(), 120.0, &[], None, None, None).is_err());
        assert!(
            highlight_request(&source, dir.path(), 0.0, &[event(30.0)], None, None, None).is_err()
        );
        assert!(
            highlight_request(
                &dir.path().join("missing.mp4"),
                dir.path(),
                120.0,
                &[event(30.0)],
                None,
                None,
                None,
            )
            .and_then(|request| {
                apex_recorder::highlight::export_highlight_reel(request)
                    .map_err(|error| error.to_string())
            })
            .is_err()
        );
    }

    fn export_key(id: &str) -> ExportKey {
        ExportKey::Clip {
            source: PathBuf::from(format!("{id}.mp4")),
            start_s: 1.0f64.to_bits(),
            end_s: 2.0f64.to_bits(),
            label: id.into(),
        }
    }

    fn export_value(id: &str) -> ExportValue {
        ExportValue::Clip(ClipResult {
            output_path: PathBuf::from(format!("{id}.mp4")),
            duration_sec: 1.0,
            bytes_written: 100,
        })
    }

    #[test]
    fn shutdown_waits_for_clip_and_reel_owners_and_rejects_late_exports() {
        use apex_recorder::RecorderController;
        use std::time::Duration;
        for key in [
            export_key("single"),
            ExportKey::Reel {
                source: "source.mp4".into(),
                clips: vec![],
            },
        ] {
            let controller = RecorderController::default();
            let coordinator = ExportCoordinator::default();
            let reserve = || {
                controller
                    .reserve_output("pending.mp4".into())
                    .map_err(|e| e.to_string())
            };
            coordinator
                .run_guarded(key.clone(), reserve, || {
                    controller.begin_shutdown().unwrap();
                    assert!(
                        controller
                            .wait_shutdown(Duration::ZERO)
                            .unwrap_err()
                            .to_string()
                            .contains("pending.mp4")
                    );
                    Ok(export_value("pending"))
                })
                .unwrap();
            controller.begin_shutdown().unwrap();
            controller.wait_shutdown(Duration::ZERO).unwrap();
            assert!(
                coordinator
                    .run_guarded(key, reserve, || panic!("late export"))
                    .is_err()
            );
        }
    }

    #[test]
    fn identical_exports_share_one_running_task() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let coordinator = Arc::new(ExportCoordinator::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let first = {
            let coordinator = coordinator.clone();
            let calls = calls.clone();
            std::thread::spawn(move || {
                coordinator.run(export_key("same"), || {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(export_value("same"))
                })
            })
        };
        started_rx.recv().unwrap();
        let second = {
            let coordinator = coordinator.clone();
            let calls = calls.clone();
            std::thread::spawn(move || {
                coordinator.run(export_key("same"), || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(export_value("duplicate"))
                })
            })
        };
        std::thread::sleep(Duration::from_millis(30));
        release_tx.send(()).unwrap();
        for result in [first.join().unwrap(), second.join().unwrap()] {
            match result.unwrap() {
                ExportValue::Clip(result) => {
                    assert_eq!(result.output_path, PathBuf::from("same.mp4"))
                }
                ExportValue::Reel(_) => panic!("wrong task type"),
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn different_exports_are_limited_to_two_concurrent_tasks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let coordinator = Arc::new(ExportCoordinator::default());
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let mut workers = Vec::new();
        for id in ["a", "b", "c", "d"] {
            let coordinator = coordinator.clone();
            let active = active.clone();
            let maximum = maximum.clone();
            workers.push(std::thread::spawn(move || {
                coordinator.run(export_key(id), || {
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    maximum.fetch_max(current, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(50));
                    active.fetch_sub(1, Ordering::SeqCst);
                    Ok(export_value(id))
                })
            }));
        }
        for worker in workers {
            worker.join().unwrap().unwrap();
        }
        assert_eq!(maximum.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn highlight_event_wire_format_rejects_unknown_fields() {
        assert!(serde_json::from_str::<HighlightEvent>(r#"{"ts_s":1.0,"kind":"kill"}"#).is_ok());
        assert!(
            serde_json::from_str::<HighlightEvent>(
                r#"{"ts_s":1.0,"kind":"kill","path":"other.mp4"}"#
            )
            .is_err()
        );
    }
}
