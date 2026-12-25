use crate::{CompletedRecording, RecorderConfig};
use anyhow::Result;
#[cfg(not(windows))]
use anyhow::{Context, ensure};
use apex_pipeline::{AutoOverrides, analyze_auto_with_checkpoint};
#[cfg(not(windows))]
use std::{fs, io::Read, process::Stdio};

use std::{
    path::Path,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, Sender},
    },
};

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Queued,
    Analyzing(std::path::PathBuf),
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
    jobs: Sender<CompletedRecording>,
    events: Sender<Status>,
    gate: Arc<Gate>,
    pause: bool,
}
impl Queue {
    pub fn spawn(config: RecorderConfig) -> (Self, Receiver<Status>) {
        let (jobs, rx) = mpsc::channel::<CompletedRecording>();
        let (events, status) = mpsc::channel();
        let queue = Self {
            jobs,
            events: events.clone(),
            gate: Arc::default(),
            pause: config.pause_analysis_during_match,
        };
        let gate = queue.gate.clone();
        std::thread::spawn(move || {
            for job in rx {
                gate.wait();
                let _ = events.send(Status::Analyzing(job.path.clone()));
                let result = run(&config, &job, &gate).map_err(|err| {
                    if let Err(save) = save_failed(&config, &job) {
                        return err.context(format!("无法保存录像记录: {save:#}"));
                    }
                    err
                });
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

#[cfg(windows)]
fn decode(input: &Path, out: &Path, gate: &Gate) -> Result<()> {
    apex_pipeline::decode::decode_mp4_frames(input, 4., out, || gate.wait())
}
// A bounded OS pipe backpressures ffmpeg when analysis is parked. Split PNG
// chunks by length, since arbitrary compressed bytes may contain an IEND tag.
#[cfg(not(windows))]
fn decode(input: &Path, out: &Path, gate: &Gate) -> Result<()> {
    let mut cmd = replayed_media::binaries::ffmpeg_command()?;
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
fn save_failed(c: &RecorderConfig, job: &CompletedRecording) -> Result<()> {
    use apex_store::{Match, Review, Store};
    let mut db = Store::open(&c.db_path)?;
    let id = format!("apex-{}", job.started_at);
    if db.review(&id)?.is_none() {
        db.save(&Review {
            game: Match {
                id,
                started_at: job.started_at,
                ended_at: Some(job.ended_at),
                video_path: Some(job.path.display().to_string()),
                map_name: "未知地图".into(),
                legend: "未知传奇".into(),
                status: "failed".into(),
                ..Default::default()
            },
            ..Default::default()
        })?;
    }
    Ok(())
}
fn run(c: &RecorderConfig, job: &CompletedRecording, gate: &Gate) -> Result<String> {
    let id = format!("apex-{}", job.started_at);
    let tmp = tempfile::tempdir()?;
    let input = if job.path.is_dir() {
        &job.path as &Path
    } else {
        decode(&job.path, tmp.path(), gate)?;
        tmp.path()
    };
    gate.wait();
    analyze_auto_with_checkpoint(
        input,
        &c.db_path,
        Some(&c.output_dir.join(&id)),
        AutoOverrides {
            pack_path: c.map_pack.is_file().then(|| c.map_pack.clone()),
            map_image: c.reference_map.is_file().then(|| c.reference_map.clone()),
            summary: job.summary.clone(),
            started_at: Some(job.started_at),
            recording: Some((job.path.clone(), job.ended_at)),
            ..Default::default()
        },
        || gate.wait(),
    )?;
    Ok(id)
}
