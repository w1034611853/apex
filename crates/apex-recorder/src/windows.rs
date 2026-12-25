//! WGC, WASAPI and MFT run on the owning capture thread.
use crate::mf_writer::MfMp4Writer;
use crate::*;
use anyhow::{Context, Result};
use apex_events::cv::Image;
use replayed_capture::{
    AudioBackend, CaptureBackend as Video, GpuTexture, platform, target::CaptureTarget,
    wgc::WgcCapture,
};
use replayed_encoder::{Vendor, VideoCodec, mft};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
#[derive(Clone, Default)]
pub struct NativeSink {
    pub dir: PathBuf,
    pub epoch: i64,
    active: Rc<RefCell<Option<(PathBuf, Option<MfMp4Writer>)>>>,
}
impl NativeSink {
    pub fn new(dir: PathBuf, epoch: i64) -> Self {
        Self {
            dir,
            epoch,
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
            *active = Some((path, None));
        }
        Ok(())
    }
    fn cancel(&mut self) -> Result<()> {
        if let Some((path, Some(w))) = self.active.borrow_mut().take() {
            w.finalize()?;
            std::fs::remove_file(path)?;
        }
        Ok(())
    }
    fn finish(&mut self, _: u64) -> Result<PathBuf> {
        let (path, w) = self.active.borrow_mut().take().context("no recording")?;
        w.context("no video frames")?.finalize()?;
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
pub struct LiveCapture {
    video: WgcCapture,
    audio: Box<dyn AudioBackend>,
    mic: Option<Box<dyn AudioBackend>>,
    pending: [std::collections::VecDeque<replayed_capture::AudioBuffer>; 2],
    sink: NativeSink,
    fps: u32,
    resolution: (u32, u32),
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
        let mut audio = if pid.is_some() {
            platform::isolated_audio_backend(Box::new(move || pid))?
        } else {
            platform::default_audio_backend(Default::default())?
        };
        let mut mic = if c.microphone {
            Some(replayed_capture::wasapi_mic::microphone_backend("")?)
        } else {
            None
        };
        if let Some(m) = mic.as_mut() {
            m.start()?;
        }
        video.deliver_textures(true);
        audio.start()?;
        video.start()?;
        let (samples, rx) = mpsc::sync_channel(1);
        Ok((
            Self {
                video,
                audio,
                mic,
                pending: Default::default(),
                sink,
                fps: c.fps,
                resolution: c.resolution,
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
        if let Some(frame) = self.video.next_frame(timeout)? {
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
                if let Some((path, writer)) = self.sink.active.borrow_mut().as_mut() {
                    let gpu = frame.texture.as_ref();
                    if writer.is_none() {
                        *writer = Some(MfMp4Writer::open(
                            path,
                            gpu,
                            (frame.width, frame.height),
                            self.resolution,
                            self.fps,
                            frame.pts,
                        )?);
                    }
                    writer
                        .as_ref()
                        .unwrap()
                        .video(gpu, &frame.data, frame.pts)?;
                }
                self.submitted += 1;
            }
        }
        while let Some(audio) = self.audio.next_buffer(Duration::ZERO)? {
            self.pending[0].push_back(audio);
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
            if let Some((_, Some(w))) = self.sink.active.borrow_mut().as_mut() {
                w.audio(block)?;
            }
        }
        Ok(())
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
        let audio = self.audio.stop();

        if let Some(mic) = self.mic.as_mut() {
            mic.stop()?;
        }
        video.and(audio)
    }
}
