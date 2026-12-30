#[cfg(not(target_os = "windows"))]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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

static TEMP_FILE_ID: AtomicU64 = AtomicU64::new(0);

struct TempExport {
    path: PathBuf,
    published: bool,
}

impl TempExport {
    fn new(output_path: &Path) -> Result<Self> {
        let parent = output_path.parent().unwrap_or_else(|| Path::new("."));
        let name = output_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("highlight.mp4");
        for _ in 0..100 {
            let id = TEMP_FILE_ID.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("{}.{}.{}.tmp.mp4", name, std::process::id(), id));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => {
                    return Ok(Self {
                        path,
                        published: false,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error).context("创建独占临时导出文件"),
            }
        }
        anyhow::bail!("无法创建独占临时导出文件")
    }

    fn publish(mut self, output_path: &Path) -> Result<()> {
        validate_mp4_metadata(&self.path)?;
        atomic_replace(&self.path, output_path)?;
        self.published = true;
        Ok(())
    }
}

impl Drop for TempExport {
    fn drop(&mut self) {
        if !self.published {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn atomic_replace(temp: &Path, output: &Path) -> Result<()> {
    std::fs::rename(temp, output).context("发布完整导出文件")
}

#[cfg(target_os = "windows")]
fn atomic_replace(temp: &Path, output: &Path) -> Result<()> {
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::HSTRING;

    unsafe {
        MoveFileExW(
            &HSTRING::from(temp),
            &HSTRING::from(output),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )?;
    }
    Ok(())
}

fn validate_mp4_metadata(path: &Path) -> Result<u64> {
    let mut file = std::fs::File::open(path).context("读取导出文件信息")?;
    let length = file.metadata()?.len();
    let mut position = 0u64;
    let (mut ftyp, mut moov, mut mdat) = (false, false, false);
    while position + 8 <= length {
        file.seek(SeekFrom::Start(position))?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header)?;
        let kind = [header[4], header[5], header[6], header[7]];
        let mut size = u64::from(u32::from_be_bytes(header[..4].try_into().unwrap()));
        let mut header_size = 8u64;
        if size == 1 {
            file.read_exact(&mut header)?;
            size = u64::from_be_bytes(header);
            header_size = 16;
        } else if size == 0 {
            size = length - position;
        }
        ensure!(
            size >= header_size && position + size <= length,
            "导出 MP4 原子结构不完整"
        );
        match &kind {
            b"ftyp" => ftyp = true,
            b"moov" => moov = true,
            b"mdat" => mdat = true,
            _ => {}
        }
        position += size;
    }
    ensure!(
        position == length && ftyp && moov && mdat,
        "导出 MP4 缺少必要的封装元数据"
    );
    Ok(length)
}

pub fn export_highlight_reel(request: ReelRequest) -> Result<ReelResult> {
    let request = validate_reel_request(&request)?;
    let duration_sec = planned_duration(&request.clips);
    let clip_count = request.clips.len();
    let temp = TempExport::new(&request.output_path)?;
    let mut temp_request = request.clone();
    temp_request.output_path = temp.path.clone();
    platform::export(&temp_request)?;
    temp.publish(&request.output_path)?;
    let bytes_written = std::fs::metadata(&request.output_path)
        .context("读取导出文件信息")?
        .len();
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

#[cfg(any(windows, test))]
fn aac_average_bytes_per_second(sample_rate: u32, channels: u32, bits: u32) -> Result<u32> {
    ensure!(
        matches!(sample_rate, 44_100 | 48_000),
        "AAC 音频采样率不受支持：{sample_rate} Hz（需要 44100 或 48000 Hz）"
    );
    ensure!(bits == 16, "AAC 音频需要 16-bit PCM，当前为 {bits} bit");
    ensure!(
        matches!(channels, 1 | 2 | 6),
        "AAC 音频声道布局不受支持：{channels} 声道（需要单声道、双声道或 5.1 声道）"
    );
    Ok(if channels == 6 { 24_000 * 6 } else { 24_000 })
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::*;
    use std::process::Command;

    fn run_ffmpeg(request: &ReelRequest) -> Result<()> {
        let audio = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=index",
                "-of",
                "csv=p=0",
            ])
            .arg(&request.source_video)
            .output()
            .context("检查源录像音轨；请安装 ffprobe 并加入 PATH")?;
        ensure!(
            audio.status.success(),
            "检查源录像音轨失败：{}",
            String::from_utf8_lossy(&audio.stderr).trim()
        );
        let has_audio = !String::from_utf8_lossy(&audio.stdout).trim().is_empty();
        let mut command = Command::new("ffmpeg");
        command.args(["-hide_banner", "-loglevel", "error"]);
        if let [clip] = request.clips.as_slice() {
            command
                .arg("-ss")
                .arg(format!("{:.6}", clip.start_s))
                .arg("-i")
                .arg(&request.source_video)
                .arg("-t")
                .arg(format!("{:.6}", clip.duration_s))
                .args(["-map", "0:v:0"]);
            if has_audio {
                command.args(["-map", "0:a:0"]);
            }
        } else {
            command.arg("-i").arg(&request.source_video);
            let mut graph = String::new();
            for (index, clip) in request.clips.iter().enumerate() {
                graph.push_str(&format!(
                    "[0:v:0]trim=start={:.6}:end={:.6},setpts=PTS-STARTPTS[v{index}];",
                    clip.start_s, clip.end_s
                ));
                if has_audio {
                    graph.push_str(&format!(
                        "[0:a:0]atrim=start={:.6}:end={:.6},asetpts=PTS-STARTPTS[a{index}];",
                        clip.start_s, clip.end_s
                    ));
                }
            }
            for index in 0..request.clips.len() {
                graph.push_str(&format!("[v{index}]"));
                if has_audio {
                    graph.push_str(&format!("[a{index}]"));
                }
            }
            graph.push_str(&format!(
                "concat=n={}:v=1:a={}[v]",
                request.clips.len(),
                usize::from(has_audio)
            ));
            if has_audio {
                graph.push_str("[a]");
            }
            command
                .arg("-filter_complex")
                .arg(graph)
                .args(["-map", "[v]"]);
            if has_audio {
                command.args(["-map", "[a]"]);
            }
        }
        let output = command
            .args([
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p",
            ])
            .args(["-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-ac", "2"])
            .args(["-movflags", "+faststart", "-y"])
            .arg(&request.output_path)
            .output()
            .context("启动 ffmpeg；请安装 ffmpeg 并加入 PATH")?;
        if !output.status.success() {
            bail!(
                "ffmpeg 重编码失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }

    pub fn export(request: &ReelRequest) -> Result<()> {
        run_ffmpeg(request)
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
                if !video {
                    decoded.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                    decoded.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
                    decoded.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    decoded.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                    decoded.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 192_000)?;
                }
                let negotiated = reader.SetCurrentMediaType(source_index, None, &decoded);
                if video {
                    negotiated?;
                } else if negotiated.is_err() {
                    let fallback = MFCreateMediaType()?;
                    fallback.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
                    fallback.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                    reader.SetCurrentMediaType(source_index, None, &fallback)?;
                }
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
                    ensure!(
                        input.GetGUID(&MF_MT_SUBTYPE)? == MFAudioFormat_PCM,
                        "无法将源音轨解码为 PCM"
                    );
                    let sample_rate = input.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
                    let channels = input.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
                    let bits = input.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)?;
                    let bytes_per_second =
                        aac_average_bytes_per_second(sample_rate, channels, bits)?;
                    let alignment = input.GetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT)?;
                    ensure!(
                        alignment == channels * 2,
                        "AAC 音频 PCM 块对齐无效：{alignment} 字节，{channels} 声道 {bits} bit"
                    );
                    pcm = Some((sample_rate, alignment));
                    output.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                    output.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)?;
                    output.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, sample_rate)?;
                    output.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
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
    fn aac_bitrate_follows_the_negotiated_pcm_layout() {
        assert_eq!(aac_average_bytes_per_second(48_000, 2, 16).unwrap(), 24_000);
        assert_eq!(
            aac_average_bytes_per_second(44_100, 6, 16).unwrap(),
            144_000
        );
        for (rate, channels, bits) in [(32_000, 2, 16), (48_000, 8, 16), (48_000, 2, 24)] {
            assert!(aac_average_bytes_per_second(rate, channels, bits).is_err());
        }
    }

    #[test]
    fn invalid_temporary_mp4_never_replaces_an_existing_export() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("reel.mp4");
        std::fs::write(&output, b"known-good").unwrap();
        let temp = TempExport::new(&output).unwrap();
        let temp_path = temp.path.clone();
        std::fs::write(&temp_path, b"partial").unwrap();
        assert!(temp.publish(&output).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), b"known-good");
        assert!(!temp_path.exists());
    }

    #[test]
    fn complete_mp4_atoms_pass_validation_before_publication() {
        fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut bytes = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
            bytes.extend(kind);
            bytes.extend(payload);
            bytes
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("valid.mp4");
        let mut bytes = atom(b"ftyp", b"isom");
        bytes.extend(atom(b"mdat", b"video"));
        bytes.extend(atom(b"moov", b"metadata"));
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(validate_mp4_metadata(&path).unwrap(), bytes.len() as u64);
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
