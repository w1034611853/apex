use crate::{RecorderConfig, RecordingSink};
use anyhow::{Context, Result, ensure};
use replayed_replay::MemoryRingBuffer;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
};

struct Writer {
    ring: MemoryRingBuffer,
    active: Option<Output>,
}
struct Output {
    file: File,
    path: PathBuf,
    start: u64,
    next: Option<u64>,
}
impl Writer {
    // Keep the most recent lobby confirmation window in RAM until the
    // tracker has had a chance to backdate the end. Cut on keyframes.
    fn flush_until(&mut self, end: u64) -> Result<()> {
        let Some(out) = &mut self.active else {
            return Ok(());
        };
        for seg in self.ring.segments() {
            if seg.start_ms >= end {
                break;
            }
            if let Some(next) = out.next {
                if seg.seq < next {
                    continue;
                }
                ensure!(seg.seq == next, "recording fell behind replay ring");
            } else {
                if seg.is_closed() && seg.end_ms <= out.start {
                    continue;
                }
                out.file
                    .write_all(self.ring.header().context("missing MP4 header")?)?;
            }
            out.file.write_all(&seg.bytes)?;
            out.next = Some(seg.seq + 1);
        }
        Ok(())
    }
}
/// The reader owns all continuous disk writes. Join it after closing the
/// encoder and before finalizing an EOF match to include the encoder tail.
pub struct FragmentSink {
    writer: Arc<Mutex<Writer>>,
    dir: PathBuf,
    epoch: i64,
}
impl FragmentSink {
    pub fn spawn(
        c: &RecorderConfig,
        epoch: i64,
        mut stream: impl Read + Send + 'static,
    ) -> Result<(Self, JoinHandle<Result<()>>)> {
        fs::create_dir_all(&c.output_dir)?;
        let writer = Arc::new(Mutex::new(Writer {
            ring: MemoryRingBuffer::new(
                128 * 1024 * 1024,
                u64::from(c.pre_roll_secs.max(5)) * 1000,
            ),
            active: None,
        }));
        let sink = Self {
            writer: writer.clone(),
            dir: c.output_dir.clone(),
            epoch,
        };
        let handle = thread::spawn(move || {
            let mut bytes = [0; 65536];
            loop {
                let n = stream.read(&mut bytes)?;
                if n == 0 {
                    return Ok(());
                }
                let mut w = writer.lock().expect("writer");
                if w.ring.push(&bytes[..n])? > 0 {
                    let cutoff = w.ring.span_ms().saturating_sub(4000);
                    w.flush_until(cutoff)?;
                }
            }
        });
        Ok((sink, handle))
    }
}
impl RecordingSink for FragmentSink {
    // Preserve the whole countdown even if HUD confirmation takes longer than the ring.
    fn arm(&mut self, at: u64) -> Result<()> {
        self.start(at)
    }
    fn cancel(&mut self) -> Result<()> {
        let out = self
            .writer
            .lock()
            .expect("writer")
            .active
            .take()
            .context("not armed")?;
        drop(out.file);
        fs::remove_file(out.path)?;
        Ok(())
    }
    fn start(&mut self, at: u64) -> Result<()> {
        let mut w = self.writer.lock().expect("writer");
        if w.active.as_ref().is_some_and(|out| out.start == at) {
            return Ok(());
        }
        ensure!(w.active.is_none(), "already recording");
        let path = self
            .dir
            .join(format!("apex-{}.mp4", self.epoch + at as i64));
        let file = File::create_new(&path)?;
        w.active = Some(Output {
            file,
            path,
            start: at,
            next: None,
        });
        Ok(())
    }
    fn finish(&mut self, at: u64) -> Result<PathBuf> {
        let mut w = self.writer.lock().expect("writer");
        w.flush_until(at)?;
        let mut out = w.active.take().context("not recording")?;
        ensure!(out.next.is_some(), "no complete media fragments");
        out.file.flush()?;
        Ok(out.path)
    }
}
