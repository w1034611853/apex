//! WGC, WASAPI and MFT run on the owning capture thread.
use crate::live_analyzer::{
    Counts, LiveMatchAnalyzer, ReadFrame, SETTLEMENT_SAMPLE_INTERVAL_MS, tail_sample_due,
};
use crate::mf_writer::Recording;
use crate::*;
use anyhow::{Context, Result};
use apex_events::cv::Image;
use apex_vision::{geometry::AspectMode, hud_counter};
use replayed_capture::{
    AudioBackend, CaptureBackend as Video, GpuTexture, platform, target::CaptureTarget,
    wgc::WgcCapture,
};
use replayed_encoder::{Vendor, VideoCodec, mft};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

struct RankedTail {
    frames: SyncSender<(i64, ReadFrame)>,
    until: u64,
    next: u64,
}

struct LobbyTail {
    frames: SyncSender<(i64, ReadFrame)>,
    active: bool,
    stable_scenes: u8,
    next: u64,
}

#[derive(Default)]
struct AnalysisSlot {
    active: Option<LiveMatchAnalyzer>,
    completed: Option<LiveMatchAnalyzer>,
    ranked: Option<RankedTail>,
    origin: Option<Duration>,
    next: i64,
    next_tail: i64,
    next_probe: i64,
    post: bool,
    post_until: u64,
}
#[derive(Clone, Default)]
pub struct NativeSink {
    pub dir: PathBuf,
    pub epoch: i64,
    aspect_mode: AspectMode,
    pub(crate) geometry: crate::live_analyzer::SessionGeometry,
    analysis: Rc<RefCell<AnalysisSlot>>,
    lobby: Rc<RefCell<Option<LobbyTail>>>,
    active: Rc<RefCell<Option<(PathBuf, Recording)>>>,
    defer_analysis: Rc<std::cell::Cell<bool>>,
    finalize_error: Rc<RefCell<Option<anyhow::Error>>>,
}
impl NativeSink {
    pub(crate) fn post_match(&self, t: u64, evidence: bool, tentative: bool) {
        let mut analysis = self.analysis.borrow_mut();
        if evidence {
            analysis.post_until = t + 30000;
        }
        let post = tentative && t < analysis.post_until;
        if analysis.post != post {
            analysis.post = post;
            analysis.next = 0;
        }
    }
    pub(crate) fn defer_analysis(&self, defer: bool) {
        self.defer_analysis.set(defer);
    }
    pub(crate) fn check_finalize(&self) -> Result<()> {
        self.finalize_error.borrow_mut().take().map_or(Ok(()), Err)
    }
    pub(crate) fn completed(&self) -> Option<LiveMatchAnalyzer> {
        self.analysis.borrow_mut().completed.take()
    }
    pub(crate) fn watch_ranked(&self, t: u64, frames: SyncSender<(i64, ReadFrame)>) {
        self.analysis.borrow_mut().ranked = Some(RankedTail {
            frames,
            until: t + 30_000,
            next: t,
        });
    }
    pub(crate) fn stop_ranked(&self) {
        self.analysis.borrow_mut().ranked = None;
    }
    pub(crate) fn stop_lobby(&self) {
        self.lobby.borrow_mut().take();
    }
    pub(crate) fn watch_lobby(&self, frames: SyncSender<(i64, ReadFrame)>) {
        *self.lobby.borrow_mut() = Some(LobbyTail {
            frames,
            active: false,
            stable_scenes: 0,
            next: 0,
        });
    }
    pub(crate) fn lobby_scene(&self, lobby_scene: bool) {
        if let Some(lobby) = self.lobby.borrow_mut().as_mut() {
            if lobby_scene {
                lobby.stable_scenes = lobby.stable_scenes.saturating_add(1);
                lobby.active = lobby.stable_scenes >= 2;
            } else {
                lobby.active = false;
                lobby.stable_scenes = 0;
                lobby.next = 0;
            }
        }
    }
    pub(crate) fn ranked_watching(&self) -> bool {
        self.analysis.borrow().ranked.is_some()
    }
    pub fn new(dir: PathBuf, epoch: i64, aspect_mode: AspectMode) -> Self {
        Self {
            dir,
            epoch,
            aspect_mode,
            ..Default::default()
        }
    }
}
impl RecordingSink for NativeSink {
    fn arm(&mut self, t: u64) -> Result<()> {
        self.start(t)
    }
    fn start(&mut self, t: u64) -> Result<()> {
        let path = self.dir.join(format!("apex-{}.mp4", self.epoch + t as i64));
        let mut active = self.active.borrow_mut();
        if let Some((p, _)) = &*active {
            anyhow::ensure!(*p == path, "overlapping recordings");
        } else {
            *active = Some((path, Recording::default()));
            // finish and start can be delivered in the same scene update.
            // Keep the previous analyzer available to persist, reset all clocks.
            let mut slot = self.analysis.borrow_mut();
            *slot = AnalysisSlot {
                completed: slot.completed.take(),
                active: Some(if self.defer_analysis.get() {
                    LiveMatchAnalyzer::pending(self.epoch + t as i64)
                } else {
                    LiveMatchAnalyzer::new(
                        self.epoch + t as i64,
                        self.aspect_mode,
                        self.geometry.next_generation(),
                    )
                }),
                ..Default::default()
            };
        }
        Ok(())
    }
    fn cancel(&mut self) -> Result<()> {
        self.analysis.borrow_mut().active = None;
        if let Some((path, w)) = self.active.borrow_mut().take() {
            if !w.started() {
                return Ok(());
            }
            drop(w);
            std::fs::remove_file(path)?;
        }
        Ok(())
    }
    fn finish(&mut self, _: u64) -> Result<PathBuf> {
        let (path, w) = self.active.borrow_mut().take().context("no recording")?;
        // Let the caller enqueue evidence even if the muxer failed. Report
        // the failure after delivery so it cannot bypass the save worker.
        if !w.started() {
            *self.finalize_error.borrow_mut() = Some(crate::controller::NoSamples.into());
        } else if let Err(error) = w.finish() {
            eprintln!("MP4 finalize failed {}: {error:#}", path.display());
            *self.finalize_error.borrow_mut() = Some(error);
        }
        let mut a = self.analysis.borrow_mut();
        a.completed = a.active.take();
        if let Some(e) = &mut a.completed {
            e.seal();
        }
        Ok(path)
    }
}
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    time::Duration,
};

pub fn supported() -> bool {
    [Vendor::Nvenc, Vendor::Qsv, Vendor::Amf]
        .into_iter()
        .any(|v| mft::can_encode_with_textures(v, VideoCodec::H264, (1920, 1080), 16000, 60))
}
#[derive(Debug)]
pub(crate) struct CaptureChanged;
impl std::fmt::Display for CaptureChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WGC device or size changed")
    }
}
impl std::error::Error for CaptureChanged {}
pub struct LiveCapture {
    pid: Option<u32>,
    retries: u32,
    video: WgcCapture,
    fallback_allowed: bool,
    mode: String,
    space_check: std::time::Instant,
    db: PathBuf,
    audio: Option<Box<dyn AudioBackend>>,
    mic: Option<Box<dyn AudioBackend>>,
    pending: [std::collections::VecDeque<replayed_capture::AudioBuffer>; 2],
    sink: NativeSink,
    fps: u32,

    samples: SyncSender<(u64, GpuTexture)>,
    origin: Option<Duration>,
    next: Duration,
    interval: Duration,
    slot: Duration,
    measured: std::time::Instant,
    submitted: u64,
}
pub struct Samples<F>(Receiver<(u64, GpuTexture)>, F);
impl<F: FnMut(&GpuTexture) -> Result<Image<u8>>> CaptureBackend for Samples<F> {
    fn sample(&mut self) -> Result<Option<(u64, Image<u8>)>> {
        match self.0.try_recv() {
            Ok((t, gpu)) => Ok(Some((t, (self.1)(&gpu)?))),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}
impl LiveCapture {
    pub fn open<F: FnMut(&GpuTexture) -> Result<Image<u8>>>(
        c: &RecorderConfig,
        target: CaptureTarget,
        pid: Option<u32>,
        thumbnail: F,
        sink: NativeSink,
    ) -> Result<(Self, Samples<F>)> {
        let mut video = WgcCapture::for_pid(&target, pid)?;
        let start = |mut backend: Box<dyn AudioBackend>| -> Result<_> {
            backend.start()?;
            Ok(backend)
        };
        let mut mode = "进程音频".to_string();
        let isolated = pid
            .context("未检测到游戏进程")
            .and_then(|_| platform::isolated_audio_backend(Box::new(move || pid)))
            .and_then(start);
        let isolated_started = isolated.is_ok();
        let audio = match isolated {
            Ok(a) => Some(a),
            Err(e) if c.system_fallback => {
                mode = format!("系统混音（含其他应用声音，{e:#}）");
                platform::default_audio_backend(Default::default())
                    .and_then(start)
                    .map_err(|err| mode = format!("无游戏声音：{err:#}"))
                    .ok()
            }
            Err(e) => {
                mode = format!("无游戏声音：{e:#}");
                None
            }
        };
        let mic = if c.microphone {
            replayed_capture::wasapi_mic::microphone_backend("")
                .and_then(start)
                .map_err(|e| mode.push_str(&format!(" 麦克风启动失败：{e:#}")))
                .ok()
        } else {
            None
        };
        video.deliver_textures(true);
        video.start()?;
        let (samples, rx) = mpsc::sync_channel(1);
        Ok((
            Self {
                pid,
                retries: 0,
                video,
                fallback_allowed: c.system_fallback && isolated_started,
                mode,
                space_check: std::time::Instant::now(),
                db: c.db_path.clone(),
                audio,
                mic,
                pending: Default::default(),
                sink,
                fps: c.fps,

                samples,
                origin: None,
                next: Duration::ZERO,
                interval: Duration::from_secs_f64(1. / c.fps as f64),
                slot: Duration::ZERO,
                measured: std::time::Instant::now(),
                submitted: 0,
            },
            Samples(rx, thumbnail),
        ))
    }
    pub fn pump(&mut self, timeout: Duration) -> Result<()> {
        let origin = self.origin;
        let next_sample = self.next;
        let next_slot = self.slot;
        let interval = self.interval;
        let sink = self.sink.clone();
        let frame = self.video.next_frame_when(timeout, move |pts| {
            let Some(origin) = origin else { return true };
            let elapsed = pts.saturating_sub(origin);
            let sample_due = pts >= next_sample;
            if elapsed + interval / 2 < next_slot {
                return sample_due;
            }
            if sink.active.borrow().is_some() {
                return true;
            }
            let t = elapsed.as_millis() as u64;
            let ranked_due = sink
                .analysis
                .borrow()
                .ranked
                .as_ref()
                .is_some_and(|tail| t >= tail.next && t < tail.until);
            let lobby_due = sink
                .lobby
                .borrow()
                .as_ref()
                .is_some_and(|tail| tail.active && t >= tail.next);
            sample_due || ranked_due || lobby_due
        })?;
        if self
            .video
            .stalled_for()
            .is_some_and(|d| d >= Duration::from_secs(8))
        {
            // Hidden windows can stop producing frames indefinitely. Leave
            // exit confirmation to the process poller.
            if let Some(pid) = self.pid
                && !matches!(replayed_capture::wgc::apex_presence(Some(pid)),Ok((Some(window),true)) if window.pid==pid)
            {
                std::thread::sleep(Duration::from_millis(20));
                return self.drain_audio();
            }
            anyhow::ensure!(self.retries < 4, "WGC stalled after four restarts");
            std::thread::sleep(Duration::from_millis(100 << self.retries));
            self.retries += 1;
            self.video.stop()?;
            self.video.start()?;
            if self
                .sink
                .active
                .borrow()
                .as_ref()
                .is_some_and(|(_, w)| w.started())
            {
                return Err(CaptureChanged.into());
            }
            return Ok(());
        }
        // Recording::video fits same-device resizes to the existing stream.
        if crate::controller::requires_new_writer(
            self.video.take_size_change(),
            self.video.take_device_change(),
        ) && self
            .sink
            .active
            .borrow()
            .as_ref()
            .is_some_and(|(_, w)| w.started())
        {
            return Err(CaptureChanged.into());
        }
        if let Some(frame) = frame {
            self.retries = 0;
            // WGC and WASAPI use a process clock. The muxer starts a new
            // run-relative timeline each time capture is opened.
            let elapsed = frame
                .pts
                .saturating_sub(*self.origin.get_or_insert(frame.pts));
            if frame.pts >= self.next {
                if let Some(texture) = &frame.texture {
                    let _ = self
                        .samples
                        .try_send((elapsed.as_millis() as u64, texture.clone()));
                }
                self.next = frame.pts + Duration::from_secs(1);
            }
            if elapsed + self.interval / 2 >= self.slot {
                // Round to the nearest capture slot so sub-millisecond jitter at 60 Hz
                // does not reject a frame just before its nominal deadline.
                let index =
                    ((elapsed + self.interval / 2).as_nanos() / self.interval.as_nanos()) as u64;
                self.slot = Duration::from_nanos((index + 1) * self.interval.as_nanos() as u64);
                let pixels = std::sync::Arc::new(std::sync::OnceLock::<
                    Result<image::RgbImage, String>,
                >::new());
                let full = |gpu: GpuTexture| -> ReadFrame {
                    let pixels = pixels.clone();
                    let (w, h) = (frame.width, frame.height);
                    Box::new(move || {
                        let read = || {
                            crate::mf_writer::readback(&gpu, (w, h))
                                .and_then(|bgra| crate::live_analyzer::from_bgra(w, h, &bgra))
                                .map_err(|e| e.to_string())
                        };
                        // Each consumer owns its image. Move the cached pixels into
                        // the last consumer instead of cloning on the common path.
                        match std::sync::Arc::try_unwrap(pixels) {
                            Ok(cell) => cell.into_inner().unwrap_or_else(read),
                            Err(shared) => shared.get_or_init(read).clone(),
                        }
                        .map_err(anyhow::Error::msg)
                    })
                };
                if let Some((path, writer)) = self.sink.active.borrow_mut().as_mut() {
                    writer.video(
                        path,
                        &frame,
                        self.fps,
                        self.audio.is_some() || self.mic.is_some(),
                    )?;
                    self.submitted += 1;
                    let mut a = self.sink.analysis.borrow_mut();
                    let ms = frame
                        .pts
                        .saturating_sub(*a.origin.get_or_insert(frame.pts))
                        .as_millis() as i64;
                    let (w, h) = (frame.width, frame.height);
                    // Readbacks run on the analyzer worker; limit GPU stalls shared with WGC and MFT.
                    if tail_sample_due(ms, &mut a.next_tail)
                        && let Some(gpu) = frame.texture.clone()
                        && let Some(region) = hud_counter::tail_roi(self.sink.geometry.get(
                            w,
                            h,
                            self.sink.aspect_mode,
                        ))
                        && let Some(engine) = &a.active
                    {
                        engine.submit_tail(
                            ms,
                            Box::new(move || {
                                let bgra = crate::mf_writer::readback_region(&gpu, region)?;
                                let rgb =
                                    crate::live_analyzer::from_bgra(region.2, region.3, &bgra)?;
                                Ok(hud_counter::tail_plate_from_roi(&rgb))
                            }),
                        );
                    }
                    if a.post && elapsed.as_millis() >= a.post_until as u128 {
                        a.post = false;
                        a.next = 0;
                    }
                    let mut submitted = false;
                    if ms >= a.next
                        && let Some(gpu) = frame.texture.clone()
                    {
                        let interval = if a.post {
                            SETTLEMENT_SAMPLE_INTERVAL_MS
                        } else {
                            250
                        };
                        let t = ms / interval * interval;
                        if let Some(engine) = &a.active {
                            if engine.submit(t, full(gpu), a.post) {
                                submitted = true;
                                a.next = t + interval;
                            }
                        }
                    }
                    // Copy a single tab scanline off the capture thread. Only hits need a full frame.
                    let post = a.post;
                    let normal_due = submitted;
                    if crate::live_analyzer::settlement_probe_due(
                        ms,
                        &mut a.next_probe,
                        post,
                        normal_due,
                    ) && let Some(engine) = &a.active
                        && let Some(gpu) = frame.texture.clone()
                    {
                        let geometry = self.sink.geometry.get(w, h, self.sink.aspect_mode);
                        let strip = gpu.clone();
                        engine.probe(
                            ms,
                            geometry,
                            move || {
                                crate::mf_writer::readback_region(
                                    &strip,
                                    (0, crate::live_analyzer::settlement_row(geometry), w, 1),
                                )
                            },
                            full(gpu),
                        );
                    }
                }
                let t = elapsed.as_millis() as u64;
                let mut a = self.sink.analysis.borrow_mut();
                if let Some(tail) = &mut a.ranked {
                    if t >= tail.until {
                        a.ranked = None;
                    } else if t >= tail.next
                        && let Some(gpu) = frame.texture.clone()
                    {
                        tail.next = t + SETTLEMENT_SAMPLE_INTERVAL_MS as u64;
                        let _ = tail.frames.try_send((t as i64, full(gpu)));
                    }
                }
                let mut lobby = self.sink.lobby.borrow_mut();
                if let Some(tail) = lobby.as_mut()
                    && tail.active
                    && t >= tail.next
                    && let Some(gpu) = frame.texture.clone()
                {
                    let (w, h) = (frame.width, frame.height);
                    let geometry = self.sink.geometry.get(w, h, self.sink.aspect_mode);
                    if let Some(region) = apex_vision::lobby::rank_panel_roi(geometry) {
                        tail.next = t + 500;
                        let _ = tail.frames.try_send((
                            t as i64,
                            Box::new(move || {
                                let bgra = crate::mf_writer::readback_region(&gpu, region)?;
                                let rgb =
                                    crate::live_analyzer::from_bgra(region.2, region.3, &bgra)?;
                                let (pixels, width, height) =
                                    apex_vision::geometry::unstretch_roi_rgb(
                                        rgb.as_raw(),
                                        region.2,
                                        (0, 0, region.2, region.3),
                                        geometry.horizontal_stretch_factor,
                                    );
                                image::RgbImage::from_raw(width, height, pixels)
                                    .context("invalid lobby rank panel")
                            }),
                        ));
                    }
                }
            }
        }
        self.drain_audio()
    }
    pub fn audio_status(&self) -> String {
        let mut result = self.mode.clone();
        if let Some(a) = &self.audio {
            result.push_str(&format!(" {}", a.health()))
        }
        if let Some(m) = &self.mic {
            result.push_str(&format!(" · 麦克风 {}", m.health()))
        }
        result
    }
    fn drain_audio(&mut self) -> Result<()> {
        if self.space_check.elapsed() >= Duration::from_secs(2) {
            crate::check_space(&self.sink.dir, &self.db)?;
            self.space_check = std::time::Instant::now();
        }
        if let Some(source) = self.audio.as_mut() {
            while let Some(audio) = source.next_buffer(Duration::ZERO)? {
                self.pending[0].push_back(audio);
            }
        }
        if self.fallback_allowed
            && let Some(error) = self
                .audio
                .as_ref()
                .and_then(|a| a.activation_failure())
                .map(str::to_owned)
        {
            self.fallback_allowed = false;
            match platform::default_audio_backend(Default::default()).and_then(|mut source| {
                source.start()?;
                Ok(source)
            }) {
                Ok(system) => {
                    self.mode = format!("系统混音（含其他应用声音，进程激活失败：{error}）");
                    self.audio = Some(system);
                }
                Err(e) => self.mode = format!("进程音频（系统混音启动失败：{e:#}）"),
            }
        }
        if let Some(mic) = self.mic.as_mut() {
            while let Some(block) = mic.next_buffer(Duration::ZERO)? {
                self.pending[1].push_back(block);
            }
        }
        // Both WASAPI backends deliver 10 ms stereo PCM16 blocks on the same clock.
        // Hold up to two blocks for jitter and allow either endpoint to fall silent.
        let [game, mic] = &mut self.pending;
        let tolerance = Duration::from_millis(5);
        loop {
            let block = match (game.front(), mic.front()) {
                (Some(a), Some(b)) if a.pts.abs_diff(b.pts) <= tolerance => {
                    let mut a = game.pop_front().unwrap();
                    let b = mic.pop_front().unwrap();
                    for (dst, src) in a.data.chunks_exact_mut(2).zip(b.data.chunks_exact(2)) {
                        let x = i16::from_le_bytes([dst[0], dst[1]]);
                        let y = i16::from_le_bytes([src[0], src[1]]);
                        dst.copy_from_slice(&x.saturating_add(y).to_le_bytes());
                    }
                    a
                }
                (Some(a), Some(b)) if a.pts < b.pts => game.pop_front().unwrap(),
                (Some(_), Some(_)) => mic.pop_front().unwrap(),
                (Some(_), None) if self.mic.is_none() || game.len() > 2 => {
                    game.pop_front().unwrap()
                }
                (None, Some(_)) if mic.len() > 2 => mic.pop_front().unwrap(),
                _ => break,
            };
            if let Some((_, w)) = self.sink.active.borrow_mut().as_mut() {
                w.audio(block)?;
            }
        }
        Ok(())
    }
    pub(crate) fn counts(&self) -> Option<Counts> {
        self.sink.analysis.borrow().active.as_ref()?.counts()
    }
    pub(crate) fn ranked_watching(&self) -> bool {
        self.sink.ranked_watching()
    }
    pub fn metrics(&mut self) -> Option<(f32, u64)> {
        let elapsed = self.measured.elapsed();
        if elapsed < Duration::from_secs(1) {
            return None;
        }
        self.measured = std::time::Instant::now();
        let accepted = std::mem::take(&mut self.submitted);
        Some((
            accepted as f32 / elapsed.as_secs_f32(),
            self.video.take_handover_drops(),
        ))
    }
    pub fn stop(mut self) -> Result<()> {
        let video = self.video.stop();
        let audio = self.audio.as_mut().map_or(Ok(()), |a| a.stop());

        if let Some(mic) = self.mic.as_mut() {
            mic.stop()?;
        }
        video.and(audio)
    }
}
