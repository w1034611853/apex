use crate::{CompletedRecording, RecorderConfig};
use anyhow::{Context, Result, ensure};
use apex_pipeline::{Analysis, analyze_with_checkpoint};
use apex_store::{Match, Store};
use std::{
    fs,
    io::Read,
    path::Path,
    process::Stdio,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, Sender},
    },
};

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Queued,
    Analyzing,
    Completed { match_id: String },
    Failed { error: String },
}
#[derive(Default)]
struct Gate {
    busy: Mutex<bool>,
    ready: Condvar,
}
impl Gate {
    fn wait(&self) {
        drop(
            self.ready
                .wait_while(self.busy.lock().expect("gate"), |b| *b)
                .expect("gate"),
        )
    }
}
pub struct Queue {
    enabled: bool,
    jobs: Sender<CompletedRecording>,
    events: Sender<Status>,
    gate: Arc<Gate>,
    pause: bool,
}
impl Queue {
    pub fn spawn(config: RecorderConfig) -> (Self, Receiver<Status>) {
        let (jobs, rx) = mpsc::channel();
        let (events, status) = mpsc::channel();
        let queue = Self {
            enabled: !config.map_pack.as_os_str().is_empty(),
            jobs,
            events: events.clone(),
            gate: Arc::default(),
            pause: config.pause_analysis_during_match,
        };
        let gate = queue.gate.clone();
        std::thread::spawn(move || {
            for job in rx {
                gate.wait();
                let _ = events.send(Status::Analyzing);
                let result = run(&config, job, &gate);
                let _ = events.send(match result {
                    Ok(match_id) => Status::Completed { match_id },
                    Err(e) => Status::Failed {
                        error: format!("{e:#}"),
                    },
                });
            }
        });
        (queue, status)
    }
    pub fn busy(&self, value: bool) {
        if self.pause {
            *self.gate.busy.lock().expect("gate") = value;
            if !value {
                self.gate.ready.notify_one()
            }
        }
    }
    pub fn enqueue(&self, job: CompletedRecording) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let _ = self.events.send(Status::Queued);
        self.jobs
            .send(job)
            .map_err(|_| anyhow::anyhow!("analysis thread stopped"))
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        self.busy(false)
    }
}

// A bounded OS pipe backpressures ffmpeg when analysis is parked. Split PNG
// chunks by length, since arbitrary compressed bytes may contain an IEND tag.
fn decode(input: &Path, out: &Path, gate: &Gate) -> Result<()> {
    #[cfg(windows)]
    let mut cmd = replayed_media::binaries::sidecar_command(
        replayed_media::binaries::FfmpegBinaries::discover(None)?.ffmpeg,
    );
    #[cfg(not(windows))]
    let mut cmd = std::process::Command::new("ffmpeg");
    let mut child = cmd
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(input)
        .args([
            "-vf",
            "fps=4",
            "-threads",
            "1",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "-",
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let result = (|| -> Result<()> {
        let mut pipe = child.stdout.take().context("decoder stdout")?;
        for i in 0u64.. {
            gate.wait();
            let mut sig = [0; 8];
            if pipe.read(&mut sig[..1])? == 0 {
                break;
            }
            pipe.read_exact(&mut sig[1..])?;
            ensure!(&sig == b"\x89PNG\r\n\x1a\n", "bad decoder output");
            let mut data = sig.to_vec();
            loop {
                let mut header = [0; 8];
                pipe.read_exact(&mut header)?;
                let size = u32::from_be_bytes(header[..4].try_into()?) as usize + 4;
                ensure!(data.len() + size < 128 * 1024 * 1024, "oversized frame");
                data.extend(header);
                let pos = data.len();
                data.resize(pos + size, 0);
                pipe.read_exact(&mut data[pos..])?;
                if &header[4..] == b"IEND" {
                    break;
                }
            }
            fs::write(out.join(format!("{i:010}.png")), data)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    ensure!(status.success(), "ffmpeg failed: {status}");
    Ok(())
}
fn run(c: &RecorderConfig, job: CompletedRecording, gate: &Gate) -> Result<String> {
    let pack = serde_json::from_reader(fs::File::open(&c.map_pack)?)?;
    let id = format!("apex-{}", job.started_at);
    let tmp = tempfile::tempdir()?;
    let input = if job.path.is_dir() {
        &job.path as &Path
    } else {
        decode(&job.path, tmp.path(), gate)?;
        tmp.path()
    };
    gate.wait();
    let mut store = Store::open(&c.db_path)?;
    let out = c.output_dir.join(&id);
    let opts = Analysis {
        input,
        map: &c.reference_map,
        pack: &pack,
        fps: 4.,
        window_ms: 1000,
        summary: job.summary.as_deref(),
        ocr: &apex_vision::summary_ocr::default_ocr_backend(),
        rings: vec![],
        deaths_ms: vec![],
        out: &out,
        overlay: false,
    };
    let game = Match {
        id: id.clone(),
        started_at: job.started_at,
        map_name: c
            .reference_map
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        ..Default::default()
    };
    analyze_with_checkpoint(
        &mut store,
        game,
        &opts,
        Some((&job.path, job.ended_at)),
        || gate.wait(),
    )?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn running_job_parks_at_next_checkpoint() {
        let (queue, _events) = Queue::spawn(RecorderConfig::default());
        let gate = queue.gate.clone();
        let (tx, rx) = mpsc::channel();
        let (resume, ready) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            gate.wait();
            tx.send(1).unwrap();
            ready.recv().unwrap();
            gate.wait();
            tx.send(2).unwrap();
        });
        assert_eq!(rx.recv().unwrap(), 1);
        queue.busy(true);
        resume.send(()).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        queue.busy(false);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        handle.join().unwrap();
    }
}
