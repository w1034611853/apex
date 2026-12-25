//! Call open on a COM-initialized capture thread. The host resolves the
//! selected process's window title and PID and supplies a GPU thumbnail copier.
//! Pump on the capture clock, drain the muxer on a dedicated writer thread,
//! and run Session::poll on the scene consumer.
use crate::*;
use anyhow::{Context, Result, ensure};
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
        .any(|v| mft::can_encode_with_textures(v, VideoCodec::H264, (1920, 1080), 12000, 60))
}
pub struct LiveCapture {
    video: WgcCapture,
    audio: Box<dyn AudioBackend>,
    encoder: FfmpegEncoder,
    samples: SyncSender<(u64, GpuTexture)>,
    origin: Option<Duration>,
    next: Duration,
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
        vendor: Vendor,
        window_title: &str,
        mut find_pid: impl FnMut(&str) -> Option<u32> + Send + 'static,
        thumbnail: F,
    ) -> Result<(Self, Samples<F>, ChildStdout)> {
        ensure!(!window_title.trim().is_empty(), "select a game window");
        let process = c.target_process.clone();
        let mut audio = platform::isolated_audio_backend(Box::new(move || find_pid(&process)))?;
        let mut video = WgcCapture::new(&CaptureTarget::from_config(0, window_title))?;
        video.deliver_textures(true);
        let size = video.size();
        ensure!(
            size == c.resolution,
            "zero-copy requires native capture size {size:?}"
        );
        let mut cfg = EncodeConfig::hardware(
            VideoCodec::H264,
            vendor,
            size,
            size,
            c.fps,
            12000,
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
            self.encoder.submit_video(frame)?;
        }
        while let Some(audio) = self.audio.next_buffer(Duration::ZERO)? {
            self.encoder.submit_audio(audio)?
        }
        Ok(())
    }
    pub fn stop(mut self) -> Result<()> {
        let video = self.video.stop();
        let audio = self.audio.stop();
        self.encoder.finish()?;
        video.and(audio)
    }
}
