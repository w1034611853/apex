use crate::*;
use anyhow::{Context, Result, ensure};
use apex_events::{
    SceneFrame, SceneMatcher,
    cv::Image,
    layout::Layout,
    matches::{MatchEvent, MatchTracker},
};
use std::path::PathBuf;

// The default scene directory in apex-events points into the build checkout.
// Materialize the small template set only while the PNG loader needs paths.
pub(crate) fn bundled_matcher() -> Result<SceneMatcher> {
    if let Ok(matcher) = SceneMatcher::new(None) {
        return Ok(matcher);
    }
    let dir = tempfile::tempdir()?;
    macro_rules! load {
        ($($name:literal),+ $(,)?) => {
            $(
                std::fs::write(
                    dir.path().join(concat!($name, ".png")),
                    include_bytes!(concat!("../../../templates/apex/scene/", $name, ".png")),
                )?;
                std::fs::write(
                    dir.path().join(concat!($name, "_mask.png")),
                    include_bytes!(concat!("../../../templates/apex/scene/", $name, "_mask.png")),
                )?;
            )+
        };
    }
    load!(
        "control_objectives",
        "control_objectives_compact",
        "control_objectives_ja",
        "health_border",
        "loading_footer",
        "minimap_border",
        "mode_border",
        "mode_chevron",
        "ranked_chevron",
        "ranked_health",
        "ranked_minimap",
        "ready_border",
        "spectator_health",
        "spectator_minimap",
        "summary_tabs",
        "wildcard_footer"
    );
    SceneMatcher::new(Some(dir.path()))
}

pub trait CaptureBackend {
    /// Return a downscaled BGR or grayscale sample. Drop stale samples under load.
    fn sample(&mut self) -> Result<Option<(u64, Image<u8>)>>;
}
impl<I: Iterator<Item = (u64, Image<u8>)>> CaptureBackend for I {
    fn sample(&mut self) -> Result<Option<(u64, Image<u8>)>> {
        Ok(self.next())
    }
}
/// Called on the scene consumer. Keep the encoded ring running even before arm
/// for HUD recovery. Times are capture-relative, including backdated boundaries.
pub trait RecordingSink {
    fn arm(&mut self, _at: u64) -> Result<()> {
        Ok(())
    }
    fn cancel(&mut self) -> Result<()> {
        Ok(())
    }
    fn start(&mut self, at: u64) -> Result<()>;
    fn finish(&mut self, at: u64) -> Result<PathBuf>;
}
/// Replay an ordered list of already trimmed files or fixed-rate frame directories.
pub struct FileSink(pub std::collections::VecDeque<PathBuf>);
impl RecordingSink for FileSink {
    fn start(&mut self, _: u64) -> Result<()> {
        ensure!(!self.0.is_empty(), "missing recording");
        Ok(())
    }
    fn finish(&mut self, _: u64) -> Result<PathBuf> {
        self.0.pop_front().context("missing recording")
    }
}
pub struct Session<S> {
    sink: S,
    tracker: MatchTracker,
    matcher: Option<SceneMatcher>,
    state: State,
    last: Option<u64>,
    epoch: i64,
    start: u64,
    markers: Vec<u64>,
    summary: Option<PathBuf>,
    queue: Queue,
    pub(crate) auto_analyze: bool,
    pub(crate) before_enqueue: Option<Box<dyn Fn(&CompletedRecording) -> Result<()> + Send>>,
}
impl<S: RecordingSink> Session<S> {
    pub fn new(sink: S, epoch_ms: i64, queue: Queue) -> Result<Self> {
        Ok(Self {
            sink,
            tracker: MatchTracker::new(1.)?,
            matcher: Some(bundled_matcher()?),
            state: State::Idle,
            last: None,
            epoch: epoch_ms,
            start: 0,
            markers: vec![],
            summary: None,
            queue,
            auto_analyze: true,
            before_enqueue: None,
        })
    }
    #[cfg(windows)]
    pub(crate) fn take_matcher(&mut self) -> SceneMatcher {
        self.matcher.take().expect("fresh session")
    }
    #[cfg(windows)]
    pub(crate) fn start_ms(&self) -> u64 {
        self.start
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn bookmark(&mut self, t: u64) -> Result<()> {
        ensure!(
            matches!(self.state, State::InMatch | State::TentativeEnd) && t >= self.start,
            "outside match"
        );
        self.markers.push(t - self.start);
        Ok(())
    }
    pub fn poll(
        &mut self,
        backend: &mut impl CaptureBackend,
    ) -> Result<Option<CompletedRecording>> {
        let Some((t, frame)) = backend.sample()? else {
            return Ok(None);
        };
        if !self.due(t) {
            return Ok(None);
        }
        let scene = self
            .matcher
            .as_ref()
            .context("scene matcher moved to worker")?
            .classify_frame(
                &frame,
                Layout::from_ratio(frame.width as f64 / frame.height as f64),
                false,
            )?;
        self.feed(t, &scene, None)
    }
    fn due(&self, t: u64) -> bool {
        self.last.is_none_or(|v| t.saturating_sub(v) >= 1000)
    }
    /// Optional full-resolution summary saved by the media writer.
    pub fn feed(
        &mut self,
        t: u64,
        scene: &SceneFrame,
        summary: Option<PathBuf>,
    ) -> Result<Option<CompletedRecording>> {
        if !self.due(t) {
            return Ok(None);
        }
        let events = self.tracker.feed(t as f64 / 1000., scene)?;
        self.last = Some(t);
        let done = self.apply(events)?;
        if matches!(self.state, State::InMatch | State::TentativeEnd) {
            if scene.match_context && summary.is_some() {
                self.summary = summary
            }
            if scene.kind == "lobby" || scene.match_context {
                self.state = State::TentativeEnd
            } else if scene.kind == "in_match_hud" {
                self.state = State::InMatch
            }
        }
        Ok(done)
    }
    pub fn finish(&mut self, t: u64) -> Result<Option<CompletedRecording>> {
        let events = self.tracker.finish(t as f64 / 1000.)?;
        self.apply(events)
    }
    fn apply(&mut self, events: Vec<MatchEvent>) -> Result<Option<CompletedRecording>> {
        let mut done = None;
        for e in events {
            let t = (e.t * 1000.).round() as u64;
            match e.r#type.as_str() {
                "match_pending" => {
                    self.queue.busy(true);
                    self.sink.arm(t)?;
                    self.state = State::Countdown
                }
                "match_cancel" => {
                    self.sink.cancel()?;
                    self.state = State::Idle
                }
                "match_start" => {
                    self.queue.busy(true);
                    self.sink.start(t)?;
                    self.start = t;
                    self.state = State::InMatch
                }
                "match_end" => {
                    let path = self.sink.finish(t)?;
                    self.markers.retain(|m| *m < t - self.start);
                    done = Some(CompletedRecording {
                        path,
                        summary: self.summary.take(),
                        started_at: self.epoch + self.start as i64,
                        ended_at: self.epoch + t as i64,
                        bookmarks: std::mem::take(&mut self.markers),
                    });
                    self.state = State::Idle
                }
                _ => (),
            }
        }
        if let Some(job) = &done {
            if let Some(f) = &self.before_enqueue {
                f(job)?;
            }
            if self.auto_analyze {
                self.queue.enqueue(job.clone())?
            }
        }
        self.queue.busy(self.state != State::Idle);
        Ok(done)
    }
}
impl<S> Drop for Session<S> {
    fn drop(&mut self) {
        self.queue.busy(false)
    }
}
