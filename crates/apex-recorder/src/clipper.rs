use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::path::{Path, PathBuf};

use crate::highlight::{HighlightEvent, PlannedClip, ReelRequest, export_highlight_reel};

pub const MAX_CLIP_SECONDS: f64 = 180.0;

#[derive(Debug, Clone)]
pub struct ClipRequest {
    pub source_video: PathBuf,
    pub start_sec: f64,
    pub end_sec: f64,
    pub output_path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClipResult {
    pub output_path: PathBuf,
    pub duration_sec: f64,
    pub bytes_written: u64,
}

fn validate(request: &ClipRequest) -> Result<ClipRequest> {
    ensure!(
        request.start_sec.is_finite() && request.end_sec.is_finite(),
        "剪辑时间必须是有限数值"
    );
    let start_sec = request.start_sec.max(0.0);
    ensure!(request.end_sec > start_sec, "剪辑结束时间必须晚于开始时间");
    let end_sec = request.end_sec.min(start_sec + MAX_CLIP_SECONDS);
    ensure!(request.source_video.is_file(), "找不到源录像");
    ensure!(
        request.source_video != request.output_path,
        "输出文件不能覆盖源录像"
    );
    if let Some(parent) = request
        .output_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).context("创建剪辑输出目录")?;
    }
    Ok(ClipRequest {
        source_video: apex_pipeline::strip_windows_verbatim_prefix(&request.source_video),
        start_sec,
        end_sec,
        output_path: apex_pipeline::strip_windows_verbatim_prefix(&request.output_path),
    })
}

fn safe_file_part(value: &str) -> String {
    let mut result = String::new();
    let mut separator = false;
    for ch in value.trim().chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
            if separator && !result.is_empty() {
                result.push('_');
            }
            separator = false;
            result.push(ch);
        } else {
            separator = true;
        }
    }
    result
}

pub fn default_clip_path(
    source_video: &Path,
    output_dir: &Path,
    label: &str,
    start_sec: f64,
) -> PathBuf {
    let stem = source_video
        .file_stem()
        .and_then(|value| value.to_str())
        .map(safe_file_part)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "match".into());
    let label = safe_file_part(label);
    let label = if label.is_empty() {
        "highlight"
    } else {
        &label
    };
    let seconds = start_sec.max(0.0).floor() as u64;
    let timestamp = format!("{:02}{:02}", seconds / 60, seconds % 60);
    output_dir
        .join("clips")
        .join(format!("{stem}_{label}_{timestamp}.mp4"))
}

pub fn clip(request: ClipRequest) -> Result<ClipResult> {
    let request = validate(&request)?;
    let duration_sec = request.end_sec - request.start_sec;
    let result = export_highlight_reel(ReelRequest {
        source_video: request.source_video,
        output_path: request.output_path,
        clips: vec![PlannedClip {
            start_s: request.start_sec,
            end_s: request.end_sec,
            duration_s: duration_sec,
            event_count: 1,
            events: vec![HighlightEvent {
                ts_s: request.start_sec,
                kind: "clip".into(),
                label: None,
            }],
        }],
    })?;
    Ok(ClipResult {
        output_path: result.output_path,
        duration_sec,
        bytes_written: result.bytes_written,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(start: f64, end: f64) -> (tempfile::TempDir, ClipRequest) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.mp4");
        std::fs::write(&source, b"source").unwrap();
        let request = ClipRequest {
            source_video: source,
            start_sec: start,
            end_sec: end,
            output_path: dir.path().join("nested").join("clip.mp4"),
        };
        (dir, request)
    }

    #[test]
    fn clamps_start_and_caps_duration() {
        let (_dir, request) = request(-4.0, 200.0);
        let normalized = validate(&request).unwrap();
        assert_eq!(normalized.start_sec, 0.0);
        assert_eq!(normalized.end_sec, MAX_CLIP_SECONDS);
        assert!(normalized.output_path.parent().unwrap().is_dir());
    }

    #[test]
    fn rejects_invalid_ranges_and_non_finite_values() {
        for (start, end) in [
            (10.0, 10.0),
            (11.0, 10.0),
            (f64::NAN, 10.0),
            (0.0, f64::INFINITY),
        ] {
            let (_dir, request) = request(start, end);
            assert!(validate(&request).is_err());
        }
    }

    #[test]
    fn default_filename_uses_stem_label_and_mmss() {
        assert_eq!(
            default_clip_path(
                Path::new("G:/recordings/match one.mp4"),
                Path::new("G:/exports"),
                "击杀 / 团灭",
                125.9,
            ),
            Path::new("G:/exports/clips/match_one_击杀_团灭_0205.mp4")
        );
    }

    #[test]
    fn request_paths_remove_windows_verbatim_prefixes() {
        let normalized = ClipRequest {
            source_video: PathBuf::from(r"\\?\G:\recordings\source.mp4"),
            start_sec: 0.0,
            end_sec: 1.0,
            output_path: PathBuf::from(r"\\?\G:\exports\clip.mp4"),
        };
        assert_eq!(
            apex_pipeline::strip_windows_verbatim_prefix(&normalized.source_video),
            PathBuf::from(r"G:\recordings\source.mp4")
        );
        assert_eq!(
            apex_pipeline::strip_windows_verbatim_prefix(&normalized.output_path),
            PathBuf::from(r"G:\exports\clip.mp4")
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn arbitrary_gop_cut_reencodes_and_short_audio_does_not_truncate_video() -> Result<()> {
        let available = std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if !available {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.mp4");
        let status = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("testsrc2=size=320x180:rate=30:duration=4")
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
            .args([
                "-c:v", "libx264", "-g", "120", "-bf", "2", "-pix_fmt", "yuv420p", "-c:a", "aac",
                "-t", "4", "-y",
            ])
            .arg(&source)
            .status()?;
        ensure!(status.success(), "create smoke-test video");
        let output = dir.path().join("exports").join("clip.mp4");
        let result = clip(ClipRequest {
            source_video: source,
            start_sec: 1.1,
            end_sec: 3.5,
            output_path: output,
        })?;
        assert!(result.bytes_written > 0);
        assert!((result.duration_sec - 2.4).abs() < 0.001);
        let probe = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "csv=p=0",
            ])
            .arg(&result.output_path)
            .output()?;
        ensure!(probe.status.success(), "probe exported clip");
        let duration: f64 = String::from_utf8(probe.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(
            duration > 2.2 && duration < 2.7,
            "short audio truncated video: {duration}"
        );
        let decoded = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&result.output_path)
            .args(["-f", "null", "-"])
            .status()?;
        ensure!(decoded.success(), "decode exported clip");
        assert!(
            !std::fs::read_dir(result.output_path.parent().unwrap())?.any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp.mp4"))
        );
        Ok(())
    }
}
