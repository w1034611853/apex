use crate::*;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, Serialize)]
pub struct Diagnostics {
    pub os: String,
    pub zero_copy_supported: bool,
    pub apex_running: bool,
    pub detected_encoders: Vec<String>,
    pub ffmpeg_available: bool,
}
pub fn probe_capabilities() -> Result<Diagnostics> {
    #[cfg(windows)]
    {
        use replayed_encoder::{Vendor, VideoCodec, mft};
        let detected_encoders: Vec<_> = [Vendor::Nvenc, Vendor::Qsv, Vendor::Amf]
            .into_iter()
            .filter(|v| {
                mft::can_encode_with_textures(*v, VideoCodec::H264, (1920, 1080), 12000, 60)
            })
            .map(|v| v.as_str().to_string())
            .collect();
        Ok(Diagnostics {
            os: "windows".into(),
            zero_copy_supported: !detected_encoders.is_empty(),
            detected_encoders,
            apex_running: replayed_capture::wgc::apex_window()?.is_some(),
            ffmpeg_available: replayed_media::binaries::FfmpegBinaries::discover(None).is_ok(),
        })
    }
    #[cfg(not(windows))]
    Ok(Diagnostics {
        os: std::env::consts::OS.into(),
        ffmpeg_available: replayed_media::binaries::ffmpeg_command().is_ok_and(|mut cmd| {
            cmd.arg("-version")
                .output()
                .is_ok_and(|o| o.status.success())
        }),
        ..Default::default()
    })
}
#[derive(Clone, Default, Serialize)]
pub struct RecorderStatus {
    #[serde(flatten)]
    pub capabilities: Diagnostics,
    pub state: &'static str,
    pub output: Option<PathBuf>,
    pub bookmark_count: usize,
    pub analysis: String,
    pub last_error: Option<String>,
    pub auto: bool,
}
#[derive(Default)]
struct Inner {
    status: RecorderStatus,
    stop: Option<bool>,
    start: Option<Instant>,
    marks: Vec<(u64, String)>,
    #[cfg(windows)]
    last_poll: Option<Instant>,
    #[cfg(windows)]
    detected_pid: Option<u32>,
}
type Shared = Arc<Mutex<Inner>>;
pub struct RecorderController(Shared);
impl Default for RecorderController {
    fn default() -> Self {
        let shared = Shared::default();
        shared.lock().unwrap().status.state = "idle";
        let weak = Arc::downgrade(&shared);
        thread::spawn(move || {
            let result = probe_capabilities();
            if let Some(s) = weak.upgrade() {
                let mut i = s.lock().unwrap();
                match result {
                    Ok(d) => i.status.capabilities = d,
                    Err(e) => i.status.last_error = Some(e.to_string()),
                }
            }
            #[cfg(windows)]
            loop {
                thread::sleep(Duration::from_millis(1500));
                let Some(s) = weak.upgrade() else { break };
                {
                    let i = s.lock().unwrap();
                    if i.status.state == "waiting"
                        || i.status.state == "idle"
                            && i.last_poll
                                .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
                    {
                        continue;
                    }
                }
                if let Ok(target) = replayed_capture::wgc::apex_window() {
                    let mut i = s.lock().unwrap();
                    i.detected_pid = target.map(|(_, pid)| pid);
                    i.status.capabilities.apex_running = i.detected_pid.is_some()
                }
            }
        });
        Self(shared)
    }
}
impl Drop for RecorderController {
    fn drop(&mut self) {
        let _ = self.stop_manual_recording(false);
    }
}
impl RecorderController {
    pub fn status(&self) -> RecorderStatus {
        #[cfg(windows)]
        {
            self.0.lock().unwrap().last_poll = Some(Instant::now());
        }
        self.0.lock().unwrap().status.clone()
    }
    pub fn start_manual_recording(&self, mut c: RecorderConfig) -> Result<()> {
        c.mode = RecordingMode::FullSession;
        self.start(c)
    }
    pub fn start_auto_watch(&self, mut c: RecorderConfig) -> Result<()> {
        c.mode = RecordingMode::PerMatch;
        self.start(c)
    }
    fn start(&self, c: RecorderConfig) -> Result<()> {
        let mut i = self.0.lock().unwrap();
        ensure!(i.status.state == "idle", "recorder busy");
        ensure!((1..=120).contains(&c.fps), "invalid FPS");
        i.stop = None;
        i.marks.clear();
        i.status.bookmark_count = 0;
        i.status.output = None;
        i.status.last_error = None;
        i.status.auto = c.mode == RecordingMode::PerMatch;
        i.status.state = if i.status.auto { "waiting" } else { "starting" };
        let s = self.0.clone();
        thread::spawn(move || {
            let result = record(&c, &s);
            let mut i = s.lock().unwrap();
            if let Err(e) = result {
                i.status.last_error = Some(format!("{e:#}"))
            }
            i.start = None;
            i.status.state = "idle";
        });
        Ok(())
    }
    pub fn stop_manual_recording(&self, run_analysis: bool) -> Result<()> {
        let mut i = self.0.lock().unwrap();
        ensure!(
            i.status.state != "idle" && i.stop.is_none(),
            "no active recorder"
        );
        i.stop = Some(run_analysis);
        i.status.state = "stopping";
        Ok(())
    }
    pub fn add_bookmark(&self, label: String) -> Result<()> {
        let mut i = self.0.lock().unwrap();
        ensure!(i.status.state == "recording", "outside recording");
        let t = i.start.unwrap().elapsed().as_millis() as u64;
        i.marks.push((t, label));
        i.status.bookmark_count = i.marks.len();
        Ok(())
    }
}
fn queue(c: &RecorderConfig, s: &Shared) -> Queue {
    let (q, events) = Queue::spawn(c.clone());
    let s = s.clone();
    thread::spawn(move || {
        for e in events {
            let mut i = s.lock().unwrap();
            i.status.analysis = match e {
                Status::Queued => "排队中",
                Status::Analyzing => "分析中",
                Status::Completed { .. } => "已完成",
                Status::Failed { error } => {
                    i.status.last_error = Some(error);
                    "失败"
                }
            }
            .into();
        }
    });
    q
}
fn begin(s: &Shared, path: PathBuf, start: Instant) {
    let mut i = s.lock().unwrap();
    i.start = Some(start);
    i.status.output = Some(path);
    i.status.bookmark_count = 0;
    i.marks.clear();
    if i.stop.is_none() {
        i.status.state = "recording"
    }
}
fn markers(s: &Shared, path: &std::path::Path, duration: u64) -> Result<Vec<u64>> {
    let mut i = s.lock().unwrap();
    i.start = None;
    if i.stop.is_none() {
        i.status.state = "watching"
    }
    let mut marks = std::mem::take(&mut i.marks);
    marks.retain(|m| m.0 < duration);
    i.status.bookmark_count = marks.len();
    drop(i);
    if !marks.is_empty() {
        fs::write(
            path.with_extension("bookmarks.json"),
            serde_json::to_vec(&marks)?,
        )?
    }
    Ok(marks.into_iter().map(|m| m.0).collect())
}
fn epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn manual_done(
    c: &RecorderConfig,
    s: &Shared,
    path: PathBuf,
    started_at: i64,
    start: Instant,
) -> Result<()> {
    let duration = start.elapsed().as_millis() as u64;
    let bookmarks = markers(s, &path, duration)?;
    if s.lock().unwrap().stop == Some(true) && !c.map_pack.as_os_str().is_empty() {
        queue(c, s).enqueue(CompletedRecording {
            path,
            started_at,
            ended_at: started_at + duration as i64,
            bookmarks,
            summary: None,
        })?
    }
    Ok(())
}
#[cfg(not(windows))]
fn record(c: &RecorderConfig, s: &Shared) -> Result<()> {
    let auto = c.mode == RecordingMode::PerMatch;
    let ts = epoch();
    let path = c.output_dir.join(format!("apex-{ts}.mp4"));
    let start = Instant::now();
    if !auto {
        fs::create_dir_all(&c.output_dir)?;
        begin(s, path.clone(), start)
    }
    while s.lock().unwrap().stop.is_none() {
        thread::sleep(Duration::from_millis(20))
    }
    if auto {
        return Ok(());
    }
    let status = replayed_media::binaries::ffmpeg_command()?
        .args([
            "-nostdin",
            "-v",
            "error",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=10",
            "-t",
            &start.elapsed().as_secs_f64().max(0.2).to_string(),
            "-c:v",
            "mpeg4",
        ])
        .arg(&path)
        .status()?;
    ensure!(status.success(), "stub MP4 generation failed");
    manual_done(c, s, path, ts, start)
}

#[cfg(windows)]
fn record(c: &RecorderConfig, s: &Shared) -> Result<()> {
    loop {
        let result = record_target(c, s);
        if c.mode != RecordingMode::PerMatch || s.lock().unwrap().stop.is_some() {
            return result;
        }
        // Game exit ends this MP4. Avoid retrying encoder failures on a live target.
        if result.is_err() && replayed_capture::wgc::apex_window()?.is_some() {
            return result;
        }
        let mut i = s.lock().unwrap();
        if i.stop.is_some() {
            return result;
        }
        if let Err(e) = result {
            i.status.last_error = Some(format!("{e:#}"))
        }
        i.start = None;
        i.status.state = "waiting";
    }
}
#[cfg(windows)]
fn record_target(c: &RecorderConfig, s: &Shared) -> Result<()> {
    use anyhow::Context;
    use apex_events::{cv::Image, layout::Layout};
    use replayed_capture::wgc::{apex_window, scene_bgr};
    let auto = c.mode == RecordingMode::PerMatch;
    let (target, pid) = loop {
        if s.lock().unwrap().stop.is_some() {
            return Ok(());
        }
        if let Some((target, pid)) = apex_window()? {
            let mut i = s.lock().unwrap();
            i.detected_pid = Some(pid);
            i.status.capabilities.apex_running = true;
            break (target, Some(pid));
        }
        if !auto {
            break (Default::default(), None);
        }
        s.lock().unwrap().status.capabilities.apex_running = false;
        thread::sleep(Duration::from_millis(1500))
    };
    fs::create_dir_all(&c.output_dir)?;
    let (mut live, mut samples, stream) = windows::LiveCapture::open(c, target, pid, |gpu| {
        let (w, h, data) = scene_bgr(gpu)?;
        Image::new(w, h, 3, data)
    })?;
    let start = Instant::now();
    let ts = epoch();
    if !auto {
        drop(samples);
        let path = c.output_dir.join(format!("apex-{ts}.mp4"));
        let mut file = fs::File::create_new(&path)?;
        let writer = thread::spawn(move || std::io::copy(&mut { stream }, &mut file));
        begin(s, path.clone(), start);
        let result = loop {
            if s.lock().unwrap().stop.is_some() {
                break Ok(());
            }
            if let Err(e) = live.pump(Duration::from_millis(15)) {
                break Err(e);
            }
        };
        let stopped = live.stop();
        let bytes = writer
            .join()
            .map_err(|_| anyhow::anyhow!("writer crashed"))??;
        stopped?;
        result?;
        ensure!(bytes > 0, "no video captured");
        return manual_done(c, s, path, ts, start);
    }
    let (sink, writer) = FragmentSink::spawn(c, ts, stream)?;
    let mut session = Session::new(sink, ts, queue(c, s))?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let matcher = session.take_matcher();
    let consumer = thread::spawn(move || -> Result<()> {
        loop {
            match samples.sample() {
                Ok(Some((t, img))) => {
                    let scene = matcher.classify_frame(
                        &img,
                        Layout::from_ratio(img.width as f64 / img.height as f64),
                        false,
                    )?;
                    if tx.send((t, scene)).is_err() {
                        break;
                    }
                }
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Err(e) => {
                    if e.downcast_ref::<std::sync::mpsc::TryRecvError>().is_some() {
                        break;
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    });
    {
        let mut i = s.lock().unwrap();
        if i.stop.is_none() {
            i.status.state = "watching"
        }
    }
    let result = (|| -> Result<()> {
        loop {
            {
                let i = s.lock().unwrap();
                if i.stop.is_some() || i.detected_pid != pid {
                    break;
                }
            }
            live.pump(Duration::from_millis(15))?;
            ensure!(
                !writer.is_finished() && !consumer.is_finished(),
                "media worker stopped"
            );
            if let Ok((t, scene)) = rx.try_recv() {
                if let Some(job) = session.feed(t, &scene, None)? {
                    markers(s, &job.path, (job.ended_at - job.started_at) as u64)?;
                }
                if matches!(session.state(), State::InMatch | State::TentativeEnd)
                    && s.lock().unwrap().start.is_none()
                {
                    let offset = session.start_ms();
                    begin(
                        s,
                        c.output_dir
                            .join(format!("apex-{}.mp4", ts + offset as i64)),
                        start + Duration::from_millis(offset),
                    )
                }
            }
        }
        Ok(())
    })();
    drop(rx);
    let stopped = live.stop();
    let drained = writer
        .join()
        .map_err(|_| anyhow::anyhow!("writer crashed"))?;
    let scenes = consumer
        .join()
        .map_err(|_| anyhow::anyhow!("scene consumer crashed"))?;
    drained?;
    if let Some(job) = session.finish(start.elapsed().as_millis() as u64)? {
        markers(s, &job.path, (job.ended_at - job.started_at) as u64)?;
    }
    scenes.context("scene detection")?;
    stopped?;
    result
}
