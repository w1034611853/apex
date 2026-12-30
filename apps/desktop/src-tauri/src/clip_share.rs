use apex_recorder::clipper::{ClipRequest, ClipResult, clip, default_clip_path};
use apex_recorder::highlight::{
    DEFAULT_MERGE_GAP_S, DEFAULT_POST_PADDING_S, DEFAULT_PRE_PADDING_S, HighlightEvent,
    ReelRequest, ReelResult, default_highlight_path, export_highlight_reel as export_reel,
    plan_highlights,
};
use std::path::{Path, PathBuf};
use tauri::AppHandle;

type Result<T> = std::result::Result<T, String>;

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
    let guard = crate::output_guard(&app, &output_path)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        clip(ClipRequest {
            source_video,
            start_sec,
            end_sec,
            output_path,
        })
        .map_err(|error| format!("{error:#}"))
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
    let guard = crate::output_guard(&app, &request.output_path)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        export_reel(request).map_err(|error| format!("{error:#}"))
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
