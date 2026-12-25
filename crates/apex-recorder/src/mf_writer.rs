//! One sink writer per file. The capture thread owns COM and all stream calls.
use ::windows::{
    Win32::{Graphics::Direct3D11::ID3D11Texture2D, Media::MediaFoundation::*},
    core::{GUID, HSTRING, Interface},
};
use anyhow::{Context, Result, ensure};
use replayed_capture::{AudioBuffer, GpuTexture};
use std::{path::Path, time::Duration};

pub struct MfMp4Writer {
    writer: IMFSinkWriter,
    video: u32,
    audio: u32,
    origin: Duration,
    next_audio: i64,
    interval: i64,
    finalized: bool,
}
fn ticks(t: Duration) -> i64 {
    (t.as_nanos() / 100) as i64
}
fn media(major: GUID, sub: GUID) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
        t.SetGUID(&MF_MT_SUBTYPE, &sub)?;
        Ok(t)
    }
}
impl MfMp4Writer {
    pub fn open(
        path: &Path,
        gpu: Option<&GpuTexture>,
        input: (u32, u32),
        (w, h): (u32, u32),
        fps: u32,
        origin: Duration,
    ) -> Result<Self> {
        ensure!(fps > 0 && w % 2 == 0 && h % 2 == 0, "invalid H.264 format");
        ensure!(!path.exists(), "recording already exists");
        unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.context("sink attributes")?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            if let Some(gpu) = gpu {
                let mut token = 0;
                let mut mgr = None;
                MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
                let mgr = mgr.context("DXGI manager")?;
                mgr.ResetDevice(&gpu.as_raw().GetDevice()?, token)?;
                attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &mgr)?;
            }
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &attrs)?;
            let video_type = |sub, (w, h): (u32, u32)| -> Result<IMFMediaType> {
                let t = media(MFMediaType_Video, sub)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
                t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                Ok(t)
            };
            let out = video_type(MFVideoFormat_H264, (w, h))?;
            out.SetUINT32(
                &MF_MT_AVG_BITRATE,
                if w * h > 1920 * 1080 {
                    24_000_000
                } else {
                    16_000_000
                },
            )?;
            let video = writer.AddStream(&out)?;
            let audio_type = |sub, rate| -> Result<IMFMediaType> {
                let t = media(MFMediaType_Audio, sub)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate)?;
                Ok(t)
            };
            let audio = writer.AddStream(&audio_type(MFAudioFormat_AAC, 24000)?)?;
            writer.SetInputMediaType(video, &video_type(MFVideoFormat_RGB32, input)?, None)?;
            let pcm = audio_type(MFAudioFormat_PCM, 192000)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            writer.SetInputMediaType(audio, &pcm, None)?;
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                video,
                audio,
                origin,
                next_audio: 0,
                interval: 10_000_000 / fps as i64,
                finalized: false,
            })
        }
    }
    fn write(&self, stream: u32, b: &IMFMediaBuffer, time: i64, duration: i64) -> Result<()> {
        unsafe {
            let sample = MFCreateSample()?;
            sample.AddBuffer(b)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            self.writer.WriteSample(stream, &sample)?;
            Ok(())
        }
    }
    pub fn video(&self, gpu: Option<&GpuTexture>, data: &[u8], pts: Duration) -> Result<()> {
        let time = ticks(pts.saturating_sub(self.origin));
        let Some(gpu) = gpu else {
            ensure!(!data.is_empty(), "missing BGRA pixels");
            return self.write(self.video, &memory(data)?, time, self.interval);
        };
        unsafe {
            let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, gpu.as_raw(), 0, false)?;
            // Keep WGC's pooled slot leased until the async transform releases its buffer.
            b.cast::<IMFDXGIBuffer>()?.SetUnknown(
                &GUID::from_u128(0xf3eaee12_862a_437c_a12e_8ddf7945b48a),
                &gpu.owner(),
            )?;
            self.write(
                self.video,
                &b,
                ticks(pts.saturating_sub(self.origin)),
                self.interval,
            )
        }
    }
    pub fn audio(&mut self, a: AudioBuffer) -> Result<()> {
        if a.pts < self.origin || a.frames == 0 {
            return Ok(());
        }
        ensure!(
            a.format.sample_rate == 48000 && a.format.channels == 2 && a.data.len() == a.frames * 4,
            "expected stereo PCM16"
        );

        let duration = a.frames as i64 * 10_000_000 / 48000;
        let time = ticks(a.pts - self.origin).max(self.next_audio);
        self.write(self.audio, &memory(&a.data)?, time, duration)?;
        self.next_audio = time + duration;
        Ok(())
    }
    pub fn finalize(mut self) -> Result<()> {
        self.finalized = true;
        unsafe { self.writer.Finalize()? }
        Ok(())
    }
}
impl Drop for MfMp4Writer {
    fn drop(&mut self) {
        if !self.finalized {
            unsafe {
                let _ = self.writer.Finalize();
            }
        }
    }
}
fn memory(data: &[u8]) -> Result<IMFMediaBuffer> {
    let n = u32::try_from(data.len())?;
    unsafe {
        let b = MFCreateMemoryBuffer(n)?;
        let mut ptr = std::ptr::null_mut();
        b.Lock(&mut ptr, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        b.Unlock()?;
        b.SetCurrentLength(n)?;
        Ok(b)
    }
}
#[test]
fn native_mp4_round_trip() -> Result<()> {
    use apex_pipeline::decode::*;
    let _runtime = Runtime::start()?;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("视频.mp4");
    let mut w = MfMp4Writer::open(&path, None, (640, 360), (640, 360), 10, Duration::ZERO)?;
    let pixels = vec![128; 640 * 360 * 4];
    for i in 0..10 {
        let pts = Duration::from_millis(i * 100);
        w.video(None, &pixels, pts)?;
        w.audio(AudioBuffer {
            pts,
            frames: 4800,
            data: vec![0; 19200],
            format: Default::default(),
        })?;
    }
    w.finalize()?;
    let (width, height, duration) = probe_mp4_meta(&path)?;
    assert_eq!((width, height), (640, 360));
    assert!(duration >= 9_000_000);
    decode_mp4_frames(&path, 2., tmp.path(), || {})?;
    assert!(tmp.path().join("000000001.png").is_file());
    Ok(())
}
