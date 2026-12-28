use anyhow::{Context, Result, ensure};
#[cfg(not(target_os = "windows"))]
use anyhow::bail;
use serde::Serialize;
use std::path::{Path, PathBuf};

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
    let existed = request.output_path.exists();
    let result = platform::clip(&request);
    if result.is_err() && !existed {
        let _ = std::fs::remove_file(&request.output_path);
    }
    result?;
    let bytes_written = std::fs::metadata(&request.output_path)
        .context("读取剪辑文件信息")?
        .len();
    ensure!(bytes_written > 0, "剪辑未生成有效文件");
    Ok(ClipResult {
        output_path: request.output_path,
        duration_sec,
        bytes_written,
    })
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::*;

    pub fn clip(request: &ClipRequest) -> Result<()> {
        let output = std::process::Command::new("ffmpeg")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-ss")
            .arg(format!("{:.3}", request.start_sec))
            .arg("-i")
            .arg(&request.source_video)
            .arg("-t")
            .arg(format!("{:.3}", request.end_sec - request.start_sec))
            .arg("-map")
            .arg("0:v:0")
            .arg("-map")
            .arg("0:a?")
            .arg("-c")
            .arg("copy")
            .arg("-avoid_negative_ts")
            .arg("make_zero")
            .arg("-movflags")
            .arg("+faststart")
            .arg("-y")
            .arg(&request.output_path)
            .output()
            .context("启动 ffmpeg；请安装 ffmpeg 并加入 PATH")?;
        if !output.status.success() {
            bail!(
                "ffmpeg 剪辑失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use apex_pipeline::decode::Runtime;
    use std::collections::{BTreeMap, BTreeSet};
    use windows::{
        Win32::{Media::MediaFoundation::*, System::Com::StructuredStorage::PROPVARIANT},
        core::{GUID, HSTRING},
    };

    const ANY_STREAM: u32 = MF_SOURCE_READER_ANY_STREAM.0 as u32;
    const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
    const ERROR: u32 = MF_SOURCE_READERF_ERROR.0 as u32;
    const END_OF_STREAM: u32 = MF_SOURCE_READERF_ENDOFSTREAM.0 as u32;

    pub fn clip(request: &ClipRequest) -> Result<()> {
        let _runtime = Runtime::start()?;
        let start = (request.start_sec * 10_000_000.0).round() as i64;
        let end = (request.end_sec * 10_000_000.0).round() as i64;
        unsafe {
            let reader =
                MFCreateSourceReaderFromURL(&HSTRING::from(request.source_video.as_path()), None)
                    .context("打开源录像")?;
            reader.SetStreamSelection(ALL_STREAMS, false)?;

            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.context("创建写入属性")?;
            attributes.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            let writer = MFCreateSinkWriterFromURL(
                &HSTRING::from(request.output_path.as_path()),
                None,
                &attributes,
            )
            .context("创建 MP4 写入器")?;

            let mut streams = BTreeMap::new();
            let mut video_added = false;
            let mut video_source = None;
            let mut audio_added = false;
            for source_index in 0..16u32 {
                let Ok(media_type) = reader.GetNativeMediaType(source_index, 0) else {
                    break;
                };
                let major = media_type.GetGUID(&MF_MT_MAJOR_TYPE)?;
                let should_add = (major == MFMediaType_Video && !video_added)
                    || (major == MFMediaType_Audio && !audio_added);
                if !should_add {
                    continue;
                }
                reader.SetStreamSelection(source_index, true)?;
                let sink_index = writer.AddStream(&media_type)?;
                writer.SetInputMediaType(sink_index, &media_type, None)?;
                streams.insert(source_index, sink_index);
                if major == MFMediaType_Video {
                    video_added = true;
                    video_source = Some(source_index);
                }
                audio_added |= major == MFMediaType_Audio;
            }
            ensure!(video_added, "源录像没有可写入的视频流");

            let position = PROPVARIANT::from(start);
            reader.SetCurrentPosition(&GUID::default(), &position)?;
            writer.BeginWriting()?;

            let mut origins = BTreeMap::<u32, i64>::new();
            let mut finished = BTreeSet::new();
            let mut video_samples = 0u64;
            loop {
                let (mut source_index, mut flags, mut timestamp, mut sample) = (0, 0, 0, None);
                reader.ReadSample(
                    ANY_STREAM,
                    0,
                    Some(&mut source_index),
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )?;
                ensure!(flags & ERROR == 0, "读取源录像失败（flags {flags:#x}）");
                if flags & END_OF_STREAM != 0 {
                    break;
                }
                let Some(sink_index) = streams.get(&source_index).copied() else {
                    continue;
                };
                let Some(sample) = sample else {
                    continue;
                };
                if timestamp >= end {
                    finished.insert(source_index);
                    if finished.len() == streams.len() {
                        break;
                    }
                    continue;
                }
                let duration = sample.GetSampleDuration().unwrap_or(0);
                if timestamp + duration <= start {
                    continue;
                }
                let origin = *origins.entry(source_index).or_insert(timestamp);
                let output_duration = duration.min(end - timestamp).max(1);
                sample.SetSampleTime((timestamp - origin).max(0))?;
                sample.SetSampleDuration(output_duration)?;
                writer.WriteSample(sink_index, &sample)?;
                if video_source == Some(source_index) {
                    video_samples += 1;
                }
                if timestamp + output_duration >= end {
                    finished.insert(source_index);
                    if finished.len() == streams.len() {
                        break;
                    }
                }
            }
            ensure!(video_samples > 0, "所选时间范围内没有视频样本");
            writer.Finalize()?;
        }
        Ok(())
    }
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
    fn ffmpeg_clip_smoke_test() -> Result<()> {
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
            .arg("testsrc2=size=320x180:rate=30:duration=2")
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=2"])
            .args([
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
                "-y",
            ])
            .arg(&source)
            .status()?;
        ensure!(status.success(), "create smoke-test video");
        let output = dir.path().join("exports").join("clip.mp4");
        let result = clip(ClipRequest {
            source_video: source,
            start_sec: 0.25,
            end_sec: 0.9,
            output_path: output,
        })?;
        assert!(result.bytes_written > 0);
        assert!((result.duration_sec - 0.65).abs() < 0.001);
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
            .output();
        if let Some(probe) = probe.ok().filter(|output| output.status.success()) {
            let duration: f64 = String::from_utf8(probe.stdout)
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            assert!(
                duration > 0.3 && duration < 1.5,
                "unexpected duration {duration}"
            );
        }
        Ok(())
    }
}
