//! WGC, WASAPI and MFT run on the owning capture thread.
use crate::*;
use anyhow::{Context, Result};
use apex_events::cv::Image;
use replayed_capture::{
    AudioBackend, CaptureBackend as Video, GpuTexture, platform, target::CaptureTarget,
    wgc::WgcCapture,
};
use replayed_encoder::{
    EncodeConfig, EncodeOutput, Encoder, FfmpegEncoder, Vendor, VideoCodec, VideoInput, mft,
};
use replayed_media::binaries::FfmpegBinaries;
use std::{
    process::ChildStdout,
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
    encoder: FfmpegEncoder,
    samples: SyncSender<(u64, GpuTexture)>,
    origin: Option<Duration>,
    next: Duration,
    interval: Duration,
    slot: Duration,
    measured: std::time::Instant,
    submitted: u64,
    encoder_drops: u64,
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
    ) -> Result<(Self, Samples<F>, ChildStdout)> {
        let mut video = WgcCapture::for_pid(&target, pid)?;
        let mut audio = if pid.is_some() {
            platform::isolated_audio_backend(Box::new(move || pid))?
        } else {
            platform::default_audio_backend(Default::default())?
        };
        video.deliver_textures(true);
        let size = video.size();
        let bitrate = if size.0 as u64 * size.1 as u64 > 1920 * 1080 {
            24000
        } else {
            16000
        };
        let vendor = [Vendor::Nvenc, Vendor::Qsv, Vendor::Amf]
            .into_iter()
            .find(|v| mft::can_encode_with_textures(*v, VideoCodec::H264, size, bitrate, c.fps))
            .context("no compatible hardware H.264 MFT for native capture size")?;
        let mut cfg = EncodeConfig::hardware(
            VideoCodec::H264,
            vendor,
            size,
            size,
            c.fps,
            bitrate,
            1000,
            c.output_dir.clone(),
        );
        cfg.video = VideoInput::EncodedBitstream;
        cfg.output = EncodeOutput::FragmentedStream;
        let mut encoder = FfmpegEncoder::spawn(&FfmpegBinaries::discover(None)?, &cfg)?;
        let stream = encoder
            .take_output_stream()
            .context("missing fragmented stream")?;
        audio.start()?;
        video.start()?;
        let (samples, rx) = mpsc::sync_channel(1);
        Ok((
            Self {
                video,
                audio,
                encoder,
                samples,
                origin: None,
                next: Duration::ZERO,
                interval: Duration::from_secs_f64(1. / c.fps as f64),
                slot: Duration::ZERO,
                measured: std::time::Instant::now(),
                submitted: 0,
                encoder_drops: 0,
            },
            Samples(rx, thumbnail),
            stream,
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
                self.encoder.submit_video(frame)?;
                self.submitted += 1;
            }
        }
        while let Some(audio) = self.audio.next_buffer(Duration::ZERO)? {
            self.encoder.submit_audio(audio)?
        }
        Ok(())
    }
    pub fn metrics(&mut self) -> Option<(f32, u64)> {
        let elapsed = self.measured.elapsed();
        if elapsed < Duration::from_secs(1) {
            return None;
        }
        self.measured = std::time::Instant::now();
        let total = self.encoder.dropped_frames();
        let lost = total.saturating_sub(self.encoder_drops);
        self.encoder_drops = total;
        let accepted = std::mem::take(&mut self.submitted).saturating_sub(lost);
        Some((
            accepted as f32 / elapsed.as_secs_f32(),
            self.video.take_handover_drops() + lost,
        ))
    }
    pub fn stop(mut self) -> Result<()> {
        let video = self.video.stop();
        let audio = self.audio.stop();
        self.encoder.finish()?;
        video.and(audio)
    }
}
