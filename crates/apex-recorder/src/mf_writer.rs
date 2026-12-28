//! One sink writer per file. The capture thread owns COM and all stream calls.
use ::windows::{
    Win32::{Graphics::Direct3D11::ID3D11Texture2D, Media::MediaFoundation::*},
    core::{GUID, HSTRING, Interface},
};
use anyhow::{Context, Result, ensure};
use replayed_capture::{AudioBuffer, Frame, GpuTexture};
use std::{path::Path, time::Duration};

// Both operations have run. Preserve the original capture error across shutdown.
pub(crate) fn after_cleanup(capture: Result<()>, cleanup: Result<()>) -> Result<()> {
    capture.and(cleanup)
}

#[derive(Default)]
pub struct Recording {
    writer: Option<MfMp4Writer>,
    seen: u64,
    written: u64,
    size: (u32, u32),
    direct: bool,
}

fn first_sample<T>(
    path: &Path,
    direct: &mut bool,
    attempt: impl Fn(bool) -> Result<T>,
) -> Result<T> {
    match attempt(*direct) {
        Err(err) if *direct => {
            *direct = false;
            let _ = std::fs::remove_file(path);
            attempt(false)
                .with_context(|| format!("first_write_err=DXGI {err:#}, RGB32 memory retry failed"))
        }
        result => result,
    }
}

impl Recording {
    pub fn video(&mut self, path: &Path, frame: &Frame, fps: u32, audio: bool) -> Result<()> {
        self.seen += 1;
        let input = (frame.width, frame.height);
        let (seen, written) = (self.seen, self.written);
        let diagnostic = || {
            format!(
                "wgc_frames={}, written={}, BGRA8 {}x{} -> RGB32",
                seen, written, input.0, input.1
            )
        };
        if self.writer.is_none() {
            ensure!(!path.try_exists()?, "recording already exists");
            self.size = (input.0 & !1, input.1 & !1);
            self.direct = frame.texture.is_some() && input == self.size;
            let attempt = |direct: bool| -> Result<MfMp4Writer> {
                let gpu = if direct { frame.texture.as_ref() } else { None };
                let w = MfMp4Writer::open(path, gpu, self.size, fps, frame.pts, audio)
                    .context("open sink")?;
                submit(&w, frame, self.size, direct).context("first video sample")?;
                Ok(w)
            };
            let result = first_sample(path, &mut self.direct, attempt);
            if result.is_err() {
                let _ = std::fs::remove_file(path);
            }
            self.writer = Some(result.with_context(diagnostic)?);
        } else if let Some(w) = &self.writer {
            submit(w, frame, self.size, self.direct && input == self.size)
                .with_context(diagnostic)?;
        }
        self.written += 1;
        if let Some(w) = &mut self.writer {
            w.fill_silence(ticks(frame.pts.saturating_sub(w.origin)))
                .with_context(diagnostic)?;
        }
        Ok(())
    }
    pub fn audio(&mut self, block: AudioBuffer) -> Result<()> {
        if let Some(w) = &mut self.writer {
            w.audio(block).with_context(|| {
                format!(
                    "audio PCM16 48000 stereo, video RGB32 {}x{}, wgc_frames={}, written={}",
                    self.size.0, self.size.1, self.seen, self.written
                )
            })?;
        }
        Ok(())
    }
    pub fn finish(self) -> Result<()> {
        let w = self
            .writer
            .with_context(|| format!("no video samples: wgc_frames={}, written=0", self.seen))?;
        w.finalize().with_context(|| {
            format!(
                "Finalize RGB32 {}x{}, wgc_frames={}, written={}",
                self.size.0, self.size.1, self.seen, self.written
            )
        })
    }
    pub fn started(&self) -> bool {
        self.writer.is_some()
    }
}

fn submit(w: &MfMp4Writer, frame: &Frame, size: (u32, u32), direct: bool) -> Result<()> {
    if direct && frame.texture.is_some() {
        return w.video(frame.texture.as_ref(), &[], frame.pts);
    }
    let pixels = if let Some(gpu) = &frame.texture {
        readback(gpu, size).context("D3D11 staging readback")?
    } else {
        fit(
            &frame.data,
            frame.width as usize * 4,
            (frame.width, frame.height),
            size,
        )?
    };
    w.video(None, &pixels, frame.pts)
}

// Crop right/bottom edges and pad smaller windows with black.
fn fit(data: &[u8], pitch: usize, (sw, sh): (u32, u32), (w, h): (u32, u32)) -> Result<Vec<u8>> {
    let stride = w as usize * 4;
    let bytes = sw.min(w) as usize * 4;
    ensure!(
        pitch >= bytes && data.len() >= pitch * sh as usize,
        "invalid BGRA stride or buffer"
    );
    let mut out = vec![0; stride * h as usize];
    for y in 0..sh.min(h) as usize {
        out[y * stride..y * stride + bytes].copy_from_slice(&data[y * pitch..y * pitch + bytes]);
    }
    Ok(out)
}

pub(crate) fn readback(frame: &GpuTexture, size: (u32, u32)) -> Result<Vec<u8>> {
    readback_rect(frame, size, None)
}

pub(crate) fn readback_region(frame: &GpuTexture, region: (u32, u32, u32, u32)) -> Result<Vec<u8>> {
    readback_rect(frame, (region.2, region.3), Some(region))
}

fn readback_rect(
    frame: &GpuTexture,
    size: (u32, u32),
    region: Option<(u32, u32, u32, u32)>,
) -> Result<Vec<u8>> {
    use ::windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM};
    let src = frame.as_raw();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: all COM references stay alive through the copy and map. WGC protects
    // its immediate context for shared use with the encoder.
    unsafe {
        src.GetDesc(&mut desc);
        anyhow::ensure!(
            desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM && desc.Width > 0 && desc.Height > 0,
            "invalid BGRA texture"
        );
        if let Some((x, y, w, h)) = region {
            anyhow::ensure!(
                w > 0 && h > 0 && x + w <= desc.Width && y + h <= desc.Height,
                "invalid readback region"
            );
            desc.Width = w;
            desc.Height = h;
        }
        let device = src.GetDevice()?;
        let ctx = device.GetImmediateContext()?;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let dst = staging.context("missing staging texture")?;
        if let Some((x, y, w, h)) = region {
            let area = D3D11_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + w,
                bottom: y + h,
                back: 1,
            };
            ctx.CopySubresourceRegion(&dst, 0, 0, 0, 0, src, 0, Some(&area));
        } else {
            ctx.CopyResource(&dst, src);
        }
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&dst, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let pitch = map.RowPitch as usize;
        let result = if map.pData.is_null() {
            Err(anyhow::anyhow!("null staging mapping"))
        } else {
            fit(
                std::slice::from_raw_parts(map.pData.cast(), pitch * desc.Height as usize),
                pitch,
                (desc.Width, desc.Height),
                size,
            )
        };
        ctx.Unmap(&dst, 0);
        result
    }
}
struct MfMp4Writer {
    writer: IMFSinkWriter,
    video: u32,
    audio: Option<u32>,
    origin: Duration,
    next_audio: i64,
    interval: i64,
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

        (w, h): (u32, u32),
        fps: u32,
        origin: Duration,
        with_audio: bool,
    ) -> Result<Self> {
        ensure!(
            fps > 0 && w > 0 && h > 0 && w % 2 == 0 && h % 2 == 0,
            "invalid H.264 format"
        );
        ensure!(!path.exists(), "recording already exists");
        unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.context("sink attributes")?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            if let Some(gpu) = gpu {
                let mut token = 0;
                let mut mgr = None;
                MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
                let mgr = mgr.context("DXGI manager")?;
                mgr.ResetDevice(&gpu.as_raw().GetDevice()?, token)?;
                attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &mgr)?;
            }
            let path = apex_pipeline::strip_windows_verbatim_prefix(path);
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_path()), None, &attrs)?;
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
            let audio = if with_audio {
                Some(writer.AddStream(&audio_type(MFAudioFormat_AAC, 24000)?)?)
            } else {
                None
            };
            let rgb = video_type(MFVideoFormat_RGB32, (w, h))?;
            rgb.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4)?;
            writer
                .SetInputMediaType(video, &rgb, None)
                .context("SetInputMediaType RGB32")?;
            if let Some(stream) = audio {
                let pcm = audio_type(MFAudioFormat_PCM, 192000)?;
                pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                writer
                    .SetInputMediaType(stream, &pcm, None)
                    .context("SetInputMediaType PCM")?;
            }
            writer.BeginWriting().context("BeginWriting")?;
            Ok(Self {
                writer,
                video,
                audio,
                origin,
                next_audio: 0,
                interval: 10_000_000 / fps as i64,
            })
        }
    }
    fn write(&self, stream: u32, b: &IMFMediaBuffer, time: i64, duration: i64) -> Result<()> {
        unsafe {
            let sample = MFCreateSample()?;
            sample.AddBuffer(b)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            self.writer
                .WriteSample(stream, &sample)
                .context("WriteSample")?;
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
            let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, gpu.as_raw(), 0, false)
                .context("MFCreateDXGISurfaceBuffer")?;
            b.SetCurrentLength(b.GetMaxLength()?)
                .context("DXGI SetCurrentLength")?;
            // Keep WGC's pooled slot leased until the async transform releases its buffer.
            b.cast::<IMFDXGIBuffer>()?
                .SetUnknown(
                    &GUID::from_u128(0xf3eaee12_862a_437c_a12e_8ddf7945b48a),
                    &gpu.owner(),
                )
                .context("DXGI SetUnknown")?;
            self.write(
                self.video,
                &b,
                ticks(pts.saturating_sub(self.origin)),
                self.interval,
            )
        }
    }
    pub fn audio(&mut self, a: AudioBuffer) -> Result<()> {
        let Some(stream) = self.audio else {
            return Ok(());
        };
        if a.pts < self.origin || a.frames == 0 {
            return Ok(());
        }
        // Capture normalizes both endpoints to stereo PCM16. Treat malformed
        // packets as silence instead of interrupting the video stream.
        if a.format.sample_rate != 48000 || a.format.channels != 2 || a.data.len() != a.frames * 4 {
            return Ok(());
        }

        let duration = a.frames as i64 * 10_000_000 / 48000;
        let time = ticks(a.pts - self.origin).max(self.next_audio);
        self.write(stream, &memory(&a.data)?, time, duration)?;
        self.next_audio = time + duration;
        Ok(())
    }
    // Leave 100 ms for late WASAPI packets. Keep AAC moving on silent endpoints.
    fn fill_silence(&mut self, video_time: i64) -> Result<()> {
        if let Some(stream) = self.audio {
            while video_time - self.next_audio >= 1_000_000 {
                let time = (video_time - 2_000_000).max(self.next_audio);
                self.write(stream, &memory(&[0; 1920])?, time, 100_000)
                    .context("silent PCM16")?;
                self.next_audio = time + 100_000;
            }
        }
        Ok(())
    }
    pub fn finalize(mut self) -> Result<()> {
        if self.next_audio == 0 {
            self.fill_silence(1_000_000)?;
        }
        unsafe { self.writer.Finalize()? }
        drop(self);
        Ok(())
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
    let mut w = Recording::default();
    for i in 0..10 {
        let pts = Duration::from_millis(i * 100);
        let (width, height) = match i {
            0 => (1281, 721),
            1 => (640, 360),
            _ => (1280, 720),
        };
        let frame = Frame {
            width,
            height,
            pts,
            data: vec![128; (width * height * 4) as usize],
            texture: None,
            format: replayed_capture::PixelFormat::Bgra8,
        };
        w.video(&path, &frame, 10, true)?;
        w.audio(AudioBuffer {
            pts,
            frames: 4800,
            data: vec![0; 19200],
            format: Default::default(),
        })?;
    }
    w.finish()?;
    let (width, height, duration) = probe_mp4_meta(&path)?;
    assert_eq!((width, height), (1280, 720));
    assert!(duration >= 9_000_000);
    decode_mp4_frames(&path, 2., tmp.path(), || {})?;
    assert!(tmp.path().join("000000001.png").is_file());
    let db = tmp.path().join("review.sqlite");
    let review = apex_pipeline::analyze_match_auto(&path, &db, None, None)?;
    assert_eq!(review.game.video_path.as_deref(), path.to_str());
    assert!(
        apex_store::Store::open(db)?
            .review(&review.game.id)?
            .is_some()
    );
    Ok(())
}

#[test]
fn empty_stop_and_first_error() {
    let empty = Recording::default().finish().unwrap_err();
    assert!(empty.to_string().contains("wgc_frames=0, written=0"));
    let first = anyhow::anyhow!("WriteSample RGB32 1280x720 0x80070057");
    let failure =
        after_cleanup(Err(first), Err(anyhow::anyhow!("Finalize 0xC00D4A44"))).unwrap_err();
    assert_eq!(failure.to_string(), "WriteSample RGB32 1280x720 0x80070057");
}

#[test]
fn crop_and_pad_pitched_bgra() -> Result<()> {
    let data = [1; 32];
    assert_eq!(fit(&data, 16, (3, 2), (2, 2))?, vec![1; 16]);
    assert_eq!(
        fit(&data, 16, (1, 1), (2, 2))?,
        [1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    Ok(())
}

#[test]
fn rejected_surface_retries_same_sample_in_memory() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("failed.mp4");
    let mut direct = true;
    first_sample(&path, &mut direct, |gpu| {
        if gpu {
            std::fs::write(&path, [])?;
            anyhow::bail!("WriteSample 0x80070057");
        }
        ensure!(!path.exists());
        Ok(())
    })?;
    assert!(!direct);
    Ok(())
}
