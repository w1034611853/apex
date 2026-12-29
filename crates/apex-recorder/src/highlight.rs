#[cfg(not(target_os = "windows"))]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_PRE_PADDING_S: f64 = 8.0;
pub const DEFAULT_POST_PADDING_S: f64 = 4.0;
pub const DEFAULT_MERGE_GAP_S: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HighlightEvent {
    pub ts_s: f64,
    pub kind: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlannedClip {
    pub start_s: f64,
    pub end_s: f64,
    pub duration_s: f64,
    pub event_count: usize,
    pub events: Vec<HighlightEvent>,
}

impl PlannedClip {
    fn from_event(event: HighlightEvent, duration_s: f64, pre: f64, post: f64) -> Option<Self> {
        let start_s = (event.ts_s - pre).max(0.0);
        let end_s = (event.ts_s + post).min(duration_s);
        (end_s > start_s).then(|| Self {
            start_s,
            end_s,
            duration_s: end_s - start_s,
            event_count: 1,
            events: vec![event],
        })
    }

    fn merge(&mut self, other: Self) {
        self.start_s = self.start_s.min(other.start_s);
        self.end_s = self.end_s.max(other.end_s);
        self.duration_s = self.end_s - self.start_s;
        self.event_count += other.event_count;
        self.events.extend(other.events);
        self.events.sort_by(|a, b| a.ts_s.total_cmp(&b.ts_s));
    }
}

fn validate_padding(pre: f64, post: f64, merge_gap: f64) -> Result<()> {
    ensure!(
        pre.is_finite() && (1.0..=30.0).contains(&pre),
        "事件前缓冲必须在 1–30 秒之间"
    );
    ensure!(
        post.is_finite() && (1.0..=30.0).contains(&post),
        "事件后缓冲必须在 1–30 秒之间"
    );
    ensure!(
        merge_gap.is_finite() && (0.0..=30.0).contains(&merge_gap),
        "相邻合并阈值必须在 0–30 秒之间"
    );
    Ok(())
}

pub fn plan_highlights(
    duration_s: f64,
    events: &[HighlightEvent],
    pre_padding_s: f64,
    post_padding_s: f64,
    merge_gap_s: f64,
) -> Result<Vec<PlannedClip>> {
    ensure!(
        duration_s.is_finite() && duration_s > 0.0,
        "录像总时长必须是大于 0 的有限数值"
    );
    validate_padding(pre_padding_s, post_padding_s, merge_gap_s)?;
    ensure!(!events.is_empty(), "请至少选择一个高光事件");
    ensure!(
        events.iter().all(|event| event.ts_s.is_finite()),
        "高光时间点必须是有限数值"
    );

    let mut clips: Vec<PlannedClip> = events
        .iter()
        .filter_map(|event| {
            PlannedClip::from_event(event.clone(), duration_s, pre_padding_s, post_padding_s)
        })
        .collect();
    clips.sort_by(|a, b| {
        a.start_s
            .total_cmp(&b.start_s)
            .then(a.end_s.total_cmp(&b.end_s))
    });
    let mut merged: Vec<PlannedClip> = Vec::with_capacity(clips.len());
    for clip in clips {
        if let Some(previous) = merged.last_mut()
            && clip.start_s <= previous.end_s + merge_gap_s
        {
            previous.merge(clip);
        } else {
            merged.push(clip);
        }
    }
    ensure!(!merged.is_empty(), "所选事件不在录像时间范围内");
    Ok(merged)
}

pub fn planned_duration(clips: &[PlannedClip]) -> f64 {
    clips.iter().map(|clip| clip.duration_s).sum()
}

#[derive(Debug, Clone)]
pub struct ReelRequest {
    pub source_video: PathBuf,
    pub output_path: PathBuf,
    pub clips: Vec<PlannedClip>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReelResult {
    pub output_path: PathBuf,
    pub clip_count: usize,
    pub duration_sec: f64,
    pub bytes_written: u64,
}

fn validate_reel_request(request: &ReelRequest) -> Result<ReelRequest> {
    ensure!(request.source_video.is_file(), "找不到源录像");
    ensure!(
        request.source_video != request.output_path,
        "输出文件不能覆盖源录像"
    );
    ensure!(!request.clips.is_empty(), "请至少选择一个高光事件");
    let mut previous_end = 0.0;
    for clip in &request.clips {
        ensure!(
            clip.start_s.is_finite() && clip.end_s.is_finite(),
            "高光片段时间必须是有限数值"
        );
        ensure!(
            clip.start_s >= previous_end && clip.end_s > clip.start_s,
            "高光片段必须按时间升序且不能重叠"
        );
        ensure!(
            (clip.end_s - clip.start_s - clip.duration_s).abs() < 0.000_001,
            "高光片段时长与时间范围不一致"
        );
        ensure!(
            clip.event_count == clip.events.len() && clip.event_count > 0,
            "高光片段缺少事件信息"
        );
        previous_end = clip.end_s;
    }
    if let Some(parent) = request
        .output_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).context("创建高光输出目录")?;
    }
    Ok(ReelRequest {
        source_video: apex_pipeline::strip_windows_verbatim_prefix(&request.source_video),
        output_path: apex_pipeline::strip_windows_verbatim_prefix(&request.output_path),
        clips: request.clips.clone(),
    })
}

pub fn default_highlight_path(source_video: &Path, output_dir: &Path) -> PathBuf {
    let stem = source_video
        .file_stem()
        .and_then(|value| value.to_str())
        .map(|value| {
            value
                .chars()
                .map(|ch| {
                    if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
                        ch
                    } else {
                        '_'
                    }
                })
                .collect::<String>()
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "match".into());
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    output_dir
        .join("highlights")
        .join(format!("{stem}_highlight_{timestamp}.mp4"))
}

pub fn export_highlight_reel(request: ReelRequest) -> Result<ReelResult> {
    let request = validate_reel_request(&request)?;
    let duration_sec = planned_duration(&request.clips);
    let clip_count = request.clips.len();
    let existed = request.output_path.exists();
    let result = platform::export(&request);
    if result.is_err() && !existed {
        let _ = std::fs::remove_file(&request.output_path);
    }
    result?;
    let bytes_written = std::fs::metadata(&request.output_path)
        .context("读取高光文件信息")?
        .len();
    ensure!(bytes_written > 0, "高光导出未生成有效文件");
    Ok(ReelResult {
        output_path: request.output_path,
        clip_count,
        duration_sec,
        bytes_written,
    })
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OutputSample {
    pts: i64,
    duration: i64,
}

// Decoded samples are in presentation order. The encoder owns DTS generation.
#[cfg(any(windows, test))]
fn retime_sample(
    offset: i64,
    start: i64,
    source_pts: i64,
    duration: i64,
    end: i64,
    previous: Option<i64>,
) -> Option<OutputSample> {
    if !(start..end).contains(&source_pts) {
        return None;
    }
    let pts = offset.checked_add(source_pts - start)?;
    if previous.is_some_and(|last| pts <= last) {
        return None;
    }
    Some(OutputSample {
        pts,
        duration: duration.max(1).min(end - source_pts),
    })
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::*;

    pub fn export(_request: &ReelRequest) -> Result<()> {
        bail!("高光一键成片目前仅支持 Windows Media Foundation 导出")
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

    fn ticks(seconds: f64) -> Result<i64> {
        let value = seconds * 10_000_000.0;
        ensure!(
            value.is_finite() && value.abs() <= i64::MAX as f64,
            "高光片段超出可处理的时间范围"
        );
        Ok(value.round() as i64)
    }

    pub fn export(request: &ReelRequest) -> Result<()> {
        let _runtime = Runtime::start()?;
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
            let mut video_source = None;
            let mut pcm = None;
            let mut audio_added = false;
            for source_index in 0..16u32 {
                let Ok(media_type) = reader.GetNativeMediaType(source_index, 0) else {
                    break;
                };
                let major = media_type.GetGUID(&MF_MT_MAJOR_TYPE)?;
                let should_add = (major == MFMediaType_Video && video_source.is_none())
                    || (major == MFMediaType_Audio && !audio_added);
                if !should_add {
                    continue;
                }
                reader.SetStreamSelection(source_index, true)?;
                // Request decoded samples so the reader resolves references during seek preroll.
                let video = major == MFMediaType_Video;
                let decoded = MFCreateMediaType()?;
                decoded.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
                decoded.SetGUID(
                    &MF_MT_SUBTYPE,
                    if video {
                        &MFVideoFormat_NV12
                    } else {
                        &MFAudioFormat_PCM
                    },
                )?;
                reader.SetCurrentMediaType(source_index, None, &decoded)?;
                let input = reader.GetCurrentMediaType(source_index)?;
                let output = MFCreateMediaType()?;
                output.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
                if video {
                    output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
                    for key in [MF_MT_FRAME_SIZE, MF_MT_FRAME_RATE] {
                        output.SetUINT64(
                            &key,
                            input
                                .GetUINT64(&key)
                                .or_else(|_| media_type.GetUINT64(&key))?,
                        )?;
                    }
                    output.SetUINT64(
                        &MF_MT_PIXEL_ASPECT_RATIO,
                        input
                            .GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO)
                            .unwrap_or((1 << 32) | 1),
                    )?;
                    output
                        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                    output.SetUINT32(&MF_MT_AVG_BITRATE, 16_000_000)?;
                } else {
                    pcm = Some((
                        input.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
                        input.GetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT)?,
                    ));
                    output.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                    for key in [MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND] {
                        output.SetUINT32(&key, input.GetUINT32(&key)?)?;
                    }
                    output.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
                }
                let sink_index = writer.AddStream(&output)?;
                writer.SetInputMediaType(sink_index, &input, None)?;
                streams.insert(source_index, sink_index);
                if major == MFMediaType_Video {
                    video_source = Some(source_index);
                }
                audio_added |= major == MFMediaType_Audio;
            }
            let video_source = video_source.context("源录像没有可写入的视频流")?;
            writer.BeginWriting()?;

            let mut output_offset = 0i64;
            let mut last_pts = BTreeMap::<u32, i64>::new();
            let mut video_samples = 0u64;
            for clip in &request.clips {
                let start = ticks(clip.start_s)?;
                let requested_end = ticks(clip.end_s)?;
                for &index in streams.keys() {
                    reader.SetStreamSelection(index, true)?;
                }
                let position = PROPVARIANT::from(start);
                reader.SetCurrentPosition(&GUID::default(), &position)?;

                let mut finished = BTreeSet::new();
                let mut segment_video_end = output_offset;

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

                    let Some(sink_index) = streams.get(&source_index).copied() else {
                        continue;
                    };
                    if flags & END_OF_STREAM != 0 || timestamp >= requested_end {
                        finished.insert(source_index);
                        if finished.len() == streams.len() {
                            break;
                        }
                        reader.SetStreamSelection(source_index, false)?;
                        continue;
                    }
                    let Some(sample) = sample else { continue };
                    let duration = sample.GetSampleDuration()?;
                    let Some(output) = retime_sample(
                        output_offset,
                        start,
                        timestamp,
                        duration,
                        requested_end,
                        last_pts.get(&source_index).copied(),
                    ) else {
                        continue;
                    };
                    if source_index != video_source
                        && output.duration < duration
                        && let Some((rate, align)) = pcm
                    {
                        // The AAC encoder consumes bytes, so trim the PCM buffer as well as its duration.
                        let frames = output.duration * rate as i64 / 10_000_000;
                        if frames == 0 {
                            continue;
                        }
                        let buffer = sample.ConvertToContiguousBuffer()?;
                        buffer.SetCurrentLength(
                            buffer.GetCurrentLength()?.min(frames as u32 * align),
                        )?;
                    }
                    sample.SetSampleTime(output.pts)?;
                    sample.SetSampleDuration(output.duration)?;
                    sample.DeleteItem(&MFSampleExtension_DecodeTimestamp)?;
                    writer.WriteSample(sink_index, &sample)?;
                    last_pts.insert(source_index, output.pts);
                    if source_index == video_source {
                        video_samples += 1;
                        segment_video_end = segment_video_end.max(output.pts + output.duration);
                    }
                }
                ensure!(
                    segment_video_end > output_offset,
                    "片段 {:.3}s–{:.3}s 内没有可导出的视频帧",
                    clip.start_s,
                    clip.end_s
                );
                output_offset += requested_end - start;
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

    fn event(ts_s: f64, kind: &str) -> HighlightEvent {
        HighlightEvent {
            ts_s,
            kind: kind.into(),
            label: Some(format!("{kind}@{ts_s}")),
        }
    }

    fn plan(duration: f64, events: &[HighlightEvent], gap: f64) -> Result<Vec<PlannedClip>> {
        plan_highlights(
            duration,
            events,
            DEFAULT_PRE_PADDING_S,
            DEFAULT_POST_PADDING_S,
            gap,
        )
    }

    #[test]
    fn legacy_segment_and_absolute_media_use_the_same_original_frame() {
        for (duration, manual) in [(1800., 1200. + 50.), (2100., 1250.)] {
            let clips = plan(
                duration,
                &[event(1250., "kill"), event(manual, "custom")],
                2.,
            )
            .unwrap();
            assert_eq!(
                (clips[0].start_s, clips[0].end_s, clips[0].event_count),
                (1242., 1254., 2)
            );
        }
    }
    #[test]
    fn rapid_kills_merge_into_one_clip_without_duplicate_playback() {
        let clips = plan(
            120.0,
            &[
                event(40.0, "kill"),
                event(41.5, "kill"),
                event(42.8, "kill"),
            ],
            2.0,
        )
        .unwrap();
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].start_s, 32.0);
        assert_eq!(clips[0].end_s, 46.8);
        assert_eq!(clips[0].event_count, 3);
        assert!((clips[0].duration_s - 14.8).abs() < 0.000_001);
    }

    #[test]
    fn nearby_and_overlapping_clips_merge_in_timestamp_order() {
        let clips = plan(
            200.0,
            &[
                event(100.0, "ring"),
                event(20.0, "kill"),
                event(34.0, "knock"),
            ],
            2.0,
        )
        .unwrap();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].start_s, 12.0);
        assert_eq!(clips[0].end_s, 38.0);
        assert_eq!(clips[0].events[0].kind, "kill");
        assert_eq!(clips[0].events[1].kind, "knock");
        assert_eq!(
            planned_duration(&clips),
            clips[0].duration_s + clips[1].duration_s
        );
    }

    #[test]
    fn clips_are_clamped_to_zero_and_recording_end() {
        let clips = plan_highlights(
            10.0,
            &[event(0.0, "kill"), event(10.0, "kill")],
            1.0,
            1.0,
            0.0,
        )
        .unwrap();
        assert_eq!(clips.len(), 2);
        assert_eq!((clips[0].start_s, clips[0].end_s), (0.0, 1.0));
        assert_eq!((clips[1].start_s, clips[1].end_s), (9.0, 10.0));
    }

    #[test]
    fn out_of_range_events_keep_only_real_intersections() {
        let clips = plan(10.0, &[event(-2.0, "kill"), event(11.0, "kill")], 0.0).unwrap();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].start_s, 0.0);
        assert_eq!(clips[1].end_s, 10.0);
        assert!(plan(10.0, &[event(-100.0, "kill")], 0.0).is_err());
    }

    #[test]
    fn empty_events_invalid_duration_and_padding_are_rejected() {
        assert!(plan(100.0, &[], 2.0).is_err());
        assert!(plan(0.0, &[event(1.0, "kill")], 2.0).is_err());
        assert!(plan_highlights(100.0, &[event(1.0, "kill")], 0.0, 4.0, 2.0).is_err());
        assert!(plan_highlights(100.0, &[event(1.0, "kill")], 8.0, 31.0, 2.0).is_err());
        assert!(plan(100.0, &[event(f64::NAN, "kill")], 2.0).is_err());
    }

    #[test]
    fn timestamp_rebasing_is_continuous_across_segments() {
        let video = retime_sample(0, 100, 115, 66, 200, None).unwrap();
        let audio = retime_sample(0, 100, 104, 20, 200, None).unwrap();
        assert_eq!((video.pts, audio.pts), (15, 4));
        let tail = retime_sample(0, 100, 181, 66, 200, Some(video.pts)).unwrap();
        assert_eq!(tail.pts + tail.duration, 100);
        let next = retime_sample(100, 500, 500, 33, 600, Some(tail.pts)).unwrap();
        assert_eq!(next.pts, 100);
        assert!(retime_sample(100, 500, 500, 33, 600, Some(next.pts)).is_none());
    }
    #[test]
    fn retiming_drops_pre_keyframe_and_tail_samples() {
        assert!(retime_sample(0, 100, 99, 33, 200, None).is_none());
        assert!(retime_sample(0, 100, 200, 33, 200, None).is_none());
        let tail = retime_sample(0, 100, 190, 33, 200, None).unwrap();
        assert_eq!(tail.duration, 10);
    }

    #[test]
    fn request_validation_rejects_unsorted_and_inconsistent_clips() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.mp4");
        std::fs::write(&source, b"source").unwrap();
        let clips = plan(100.0, &[event(20.0, "kill"), event(60.0, "kill")], 2.0).unwrap();
        let request = ReelRequest {
            source_video: source.clone(),
            output_path: dir.path().join("highlights/reel.mp4"),
            clips: clips.clone(),
        };
        assert!(validate_reel_request(&request).is_ok());
        let mut reversed = request.clone();
        reversed.clips.reverse();
        assert!(validate_reel_request(&reversed).is_err());
        let mut bad_duration = request.clone();
        bad_duration.clips[0].duration_s += 1.0;
        assert!(validate_reel_request(&bad_duration).is_err());
        let overwrite = ReelRequest {
            output_path: source,
            ..request
        };
        assert!(validate_reel_request(&overwrite).is_err());
    }

    #[test]
    fn default_output_is_a_timestamped_highlights_mp4() {
        let path = default_highlight_path(
            Path::new("G:/recordings/match one.mp4"),
            Path::new("G:/recordings"),
        );
        let name = path.file_name().unwrap().to_string_lossy();
        assert_eq!(
            path.parent().unwrap(),
            Path::new("G:/recordings/highlights")
        );
        assert!(name.starts_with("match_one_highlight_"));
        assert!(name.ends_with(".mp4"));
    }
}
