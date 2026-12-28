//! Synchronous source reader, owned by the analysis thread.
use anyhow::{Context, Result, ensure};
use std::path::Path;
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::*},
    core::HSTRING,
};
pub struct Runtime(std::marker::PhantomData<std::rc::Rc<()>>);
impl Runtime {
    pub fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(e.into());
            }
            Ok(Self(Default::default()))
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize()
        }
    }
}
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
struct Reader(IMFSourceReader, Runtime);
impl Reader {
    fn open(path: &Path) -> Result<Self> {
        let runtime = Runtime::start()?;
        unsafe {
            let mut a = None;
            MFCreateAttributes(&mut a, 1)?;
            let a = a.context("reader attributes")?;
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let path = crate::strip_windows_verbatim_prefix(path);
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_path()), &a)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(VIDEO, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            r.SetCurrentMediaType(VIDEO, None, &t)?;
            Ok(Self(r, runtime))
        }
    }
    fn layout(&self) -> Result<(u32, u32, i32)> {
        unsafe {
            let media = self.0.GetCurrentMediaType(VIDEO)?;
            ensure!(
                media.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_RGB32,
                "expected RGB32 output"
            );
            let size = media.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as u32, size as u32);
            ensure!(
                w > 0 && h > 0 && w <= i32::MAX as u32 / 4,
                "invalid RGB32 dimensions"
            );
            // MF stores the signed row stride as a UINT32. Negative means bottom-up.
            let stride = media.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(w * 4) as i32;
            ensure!(stride.unsigned_abs() >= w * 4, "invalid RGB32 stride");
            Ok((w, h, stride))
        }
    }
    fn duration(&self) -> Result<u64> {
        unsafe {
            let duration = self
                .0
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
            Ok(u64::try_from(&duration)?)
        }
    }
}
/// Width, height and duration in 100 ns units.
pub fn probe_mp4_meta(path: &Path) -> Result<(u32, u32, u64)> {
    let reader = Reader::open(path)?;
    let (w, h, _) = reader.layout()?;
    Ok((w, h, reader.duration()?))
}
pub fn decode_mp4_frames(path: &Path, fps: f64, out: &Path, checkpoint: impl Fn()) -> Result<()> {
    stream_frames(path, fps, checkpoint, |i, rgb| {
        rgb.save(out.join(format!("{i:09}.png")))?;
        Ok(())
    })
}
pub fn stream_frames(
    path: &Path,
    fps: f64,
    checkpoint: impl Fn(),
    mut consume: impl FnMut(u64, &image::RgbImage) -> Result<()>,
) -> Result<()> {
    ensure!(
        fps.is_finite() && fps > 0. && fps <= 1000.,
        "invalid sample rate"
    );
    let r = Reader::open(path)?;

    let (mut w, mut h, mut stride) = r.layout()?;
    let mut rgb = image::RgbImage::new(w, h);
    for i in 0u64.. {
        checkpoint();
        let target = (i as f64 * 10_000_000. / fps).round() as i64;

        unsafe {
            // Decode forward to EOS. Seeking each sample repeatedly decodes the same GOP.
            loop {
                let (mut flags, mut time, mut sample) = (0, 0, None);
                r.0.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )?;
                ensure!(
                    flags & MF_SOURCE_READERF_ERROR.0 as u32 == 0,
                    "video decoder failed (flags {flags:#x})"
                );
                // H.264 sequence headers can update the output layout before the
                // first frame, or together with a sample already in the new layout.
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    (w, h, stride) = r.layout()?;
                    if rgb.dimensions() != (w, h) {
                        rgb = image::RgbImage::new(w, h);
                    }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Ok(());
                }
                let Some(sample) = sample else { continue };
                if time < target && time + sample.GetSampleDuration().unwrap_or(0) <= target {
                    continue;
                }
                let buf = sample.ConvertToContiguousBuffer()?;
                let mut bytes = vec![0; buf.GetCurrentLength()? as usize];
                let mut read = 0;
                let mut ptr = std::ptr::null_mut();
                buf.Lock(&mut ptr, None, Some(&mut read))?;
                if read > 0 && read as usize <= bytes.len() {
                    std::ptr::copy_nonoverlapping(ptr, bytes.as_mut_ptr(), read as usize);
                }
                buf.Unlock()?;
                let pitch = stride.unsigned_abs() as usize;
                ensure!(
                    pitch <= read as usize / h as usize && read as usize <= bytes.len(),
                    "invalid RGB32 buffer"
                );
                for (y, row) in rgb.rows_mut().enumerate() {
                    let src = if stride < 0 { h as usize - 1 - y } else { y };
                    for (dst, p) in row.zip(bytes[src * pitch..].chunks_exact(4)) {
                        dst.0 = [p[2], p[1], p[0]];
                    }
                }
                break;
            }
        }
        consume(i, &rgb)?;
    }
    Ok(())
}
