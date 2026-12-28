use crate::*;
use anyhow::{Context, Result, ensure};
use apex_events::{
    SceneFrame, SceneMatcher,
    cv::Image,
    layout::Layout,
    matches::{MatchEvent, MatchTracker},
};
use std::path::PathBuf;

pub(crate) fn bundled_matcher() -> Result<SceneMatcher> {
    SceneMatcher::new(None)
}

pub(crate) fn check_select(
    scene: &mut SceneFrame,
    rgb: &image::RgbImage,
    mode: apex_vision::geometry::AspectMode,
) {
    use apex_vision::{geometry::FrameGeometry, legend};
    if matches!(scene.kind, "other" | "pre_match")
        && !scene.blank
        && !scene.match_context
        // The amber local-name rail identifies Legend Select even when the
        // default or animated portrait does not match a roster template.
        && legend::self_row(rgb, FrameGeometry::new(rgb.width(), rgb.height(), mode)).is_some()
    {
        *scene = SceneFrame::legend_select();
    }
}
pub(crate) fn classify(
    matcher: &SceneMatcher,
    mut frame: Image<u8>,
    mode: apex_vision::geometry::AspectMode,
) -> Result<SceneFrame> {
    let mut scene = matcher.classify_frame(
        &frame,
        Layout::from_ratio(frame.width as f64 / frame.height as f64),
        false,
    )?;
    if frame.channels == 3 && matches!(scene.kind, "other" | "pre_match") && !scene.blank {
        for px in frame.data.chunks_exact_mut(3) {
            px.swap(0, 2)
        }
        if let Some(rgb) =
            image::RgbImage::from_raw(frame.width as u32, frame.height as u32, frame.data)
        {
            check_select(&mut scene, &rgb, mode);
        }
    }
    Ok(scene)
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
    alive_hud_since: Option<u64>,
    queue: Option<Queue>,
    pub(crate) auto_analyze: bool,
    pub(crate) before_enqueue: Option<Box<dyn Fn(&CompletedRecording) -> Result<()> + Send>>,
}
impl<S: RecordingSink> Session<S> {
    pub fn new(sink: S, epoch_ms: i64, queue: Queue) -> Result<Self> {
        Self::build(sink, epoch_ms, Some(queue))
    }
    #[cfg(any(windows, test))]
    pub(crate) fn live(sink: S, epoch_ms: i64) -> Result<Self> {
        Self::build(sink, epoch_ms, None)
    }
    fn build(sink: S, epoch_ms: i64, queue: Option<Queue>) -> Result<Self> {
        Ok(Self {
            sink,
            tracker: if queue.is_none() {
                MatchTracker::new(1.)?.confirm_next_opening()
            } else {
                MatchTracker::new(1.)?
            },
            matcher: Some(bundled_matcher()?),
            state: State::Idle,
            last: None,
            epoch: epoch_ms,
            start: 0,
            markers: vec![],
            summary: None,
            alive_hud_since: None,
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
            matches!(
                self.state,
                State::InMatch | State::Spectating | State::TentativeEnd
            ) && t >= self.start,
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
        let scene = classify(
            self.matcher
                .as_ref()
                .context("scene matcher moved to worker")?,
            frame,
            apex_vision::geometry::AspectMode::Auto,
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
        // Scene samples may arrive just inside the tracker debounce interval.
        if scene.match_context
            && summary.is_some()
            && matches!(
                self.state,
                State::InMatch | State::Spectating | State::TentativeEnd
            )
        {
            self.summary = summary;
        }
        if !self.due(t) {
            return Ok(None);
        }
        let events = self.tracker.feed(t as f64 / 1000., scene)?;
        self.last = Some(t);
        let done = self.apply(events)?;
        if scene.kind != "in_match_hud" {
            self.alive_hud_since = None;
        }
        if matches!(
            self.state,
            State::InMatch | State::Spectating | State::TentativeEnd
        ) {
            if scene.match_context {
                self.state = State::TentativeEnd
            } else if scene.kind == "lobby" && self.state != State::Spectating {
                self.state = State::TentativeEnd
            } else if scene.kind == "in_match_hud" {
                if self.state == State::Spectating {
                    let first = *self.alive_hud_since.get_or_insert(t);
                    if t.saturating_sub(first) >= 2000 {
                        self.state = State::InMatch;
                        self.alive_hud_since = None;
                    }
                } else {
                    self.state = State::InMatch
                }
            } else if scene.kind == "spectating" {
                self.state = State::Spectating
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
                    if let Some(q) = &self.queue {
                        q.busy(true)
                    }
                    self.sink.arm(t)?;
                    self.state = State::Countdown
                }
                "match_cancel" => {
                    self.sink.cancel()?;
                    self.state = State::Idle
                }
                "match_start" => {
                    if let Some(q) = &self.queue {
                        q.busy(true)
                    }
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
            if self.auto_analyze
                && let Some(q) = &self.queue
            {
                q.enqueue(job.clone())?
            }
        }
        if let Some(q) = &self.queue {
            q.busy(self.state != State::Idle)
        }
        Ok(done)
    }
}
impl<S> Drop for Session<S> {
    fn drop(&mut self) {
        if let Some(q) = &self.queue {
            q.busy(false)
        }
    }
}

#[test]
fn armed_loading_then_select_keeps_one_native_path() -> Result<()> {
    #[derive(Default)]
    struct Strict(Option<u64>);
    impl RecordingSink for Strict {
        fn arm(&mut self, t: u64) -> Result<()> {
            self.start(t)
        }
        fn start(&mut self, t: u64) -> Result<()> {
            ensure!(*self.0.get_or_insert(t) == t, "overlapping recordings");
            Ok(())
        }
        fn finish(&mut self, _: u64) -> Result<PathBuf> {
            Ok(self.0.take().unwrap().to_string().into())
        }
    }
    let mut session = Session::live(Strict::default(), 10000)?;
    for (i, scene) in [
        SceneFrame::new("lobby"),
        SceneFrame::new("pre_match"),
        SceneFrame::legend_select(),
        SceneFrame::new("in_match_hud"),
        SceneFrame::new("lobby"),
        SceneFrame::new("lobby"),
    ]
    .iter()
    .enumerate()
    {
        assert!(session.feed(i as u64 * 1000, scene, None)?.is_none());
    }
    let job = session
        .feed(6000, &SceneFrame::new("lobby"), None)?
        .unwrap();
    assert_eq!(
        (job.path, job.started_at, job.ended_at),
        (PathBuf::from("1000"), 11000, 14000)
    );
    Ok(())
}
#[test]
#[ignore = "requires APEX_SCENE_JPEG"]
fn real_gameplay_false_select_does_not_split_match() -> Result<()> {
    let mut rgb = image::open(std::env::var("APEX_SCENE_JPEG")?)?.to_rgb8();
    for pixel in rgb.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let (width, height) = rgb.dimensions();
    let frame = Image::new(width as usize, height as usize, 3, rgb.into_raw())?;
    let scene = classify(
        &bundled_matcher()?,
        frame,
        apex_vision::geometry::AspectMode::Auto,
    )?;
    let mut tracker = MatchTracker::new(1.)?.confirm_next_opening();
    tracker.feed(0., &SceneFrame::new("in_match_hud"))?;
    let events = tracker.feed(1., &scene)?;
    assert!(
        events.iter().all(|event| event.r#type != "match_end"),
        "{scene:?} {events:?}"
    );
    Ok(())
}

#[test]
fn live_select_rollover_isolates_recordings_and_markers() -> Result<()> {
    let mut s = Session::build(FileSink(["a".into(), "b".into()].into()), 100000, None)?;
    let select = SceneFrame::legend_select();
    s.feed(0, &select, None)?;
    assert_eq!(s.state(), State::InMatch);
    s.feed(20000, &SceneFrame::new("in_match_hud"), None)?;
    s.bookmark(21000)?;
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    s.feed(70000, &summary, Some("card".into()))?;
    s.feed(71000, &SceneFrame::new("other"), None)?;
    let first = s.feed(72000, &select, None)?.unwrap();
    assert_eq!(first.ended_at, 172000);
    assert_eq!(first.summary, Some("card".into()));
    assert_eq!(first.bookmarks, [21000]);
    assert_eq!(s.state(), State::InMatch);
    let second = s.finish(90000)?.unwrap();
    assert_eq!(second.started_at, 172000);
    assert_ne!(first.path, second.path);
    assert_eq!(second.summary, None);
    assert!(second.bookmarks.is_empty());
    Ok(())
}

#[test]
fn spectating_is_a_first_class_session_phase_until_a_confirmed_boundary() -> Result<()> {
    let mut session = Session::build(FileSink(["a".into(), "b".into()].into()), 10000, None)?;
    session.feed(0, &SceneFrame::legend_select(), None)?;
    session.feed(1000, &SceneFrame::new("in_match_hud"), None)?;
    session.feed(2000, &SceneFrame::new("spectating"), None)?;
    assert_eq!(session.state(), State::Spectating);
    for (t, kind) in [
        (3000, "other"),
        (4000, "lobby"),
        (5000, "spectating"),
        (6000, "other"),
    ] {
        assert!(session.feed(t, &SceneFrame::new(kind), None)?.is_none());
        assert_eq!(session.state(), State::Spectating);
    }
    assert_eq!(session.state(), State::Spectating);
    session.feed(7000, &SceneFrame::new("in_match_hud"), None)?;
    assert_eq!(session.state(), State::Spectating);
    session.feed(8000, &SceneFrame::new("other"), None)?;
    assert_eq!(session.state(), State::Spectating);
    for t in [9000, 10000, 11000] {
        session.feed(t, &SceneFrame::new("in_match_hud"), None)?;
    }
    assert_eq!(session.state(), State::InMatch);
    session.feed(12000, &SceneFrame::new("spectating"), None)?;
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    session.feed(13000, &summary, None)?;
    assert!(
        session
            .feed(14000, &SceneFrame::legend_select(), None)?
            .is_none()
    );
    let done = session
        .feed(15000, &SceneFrame::legend_select(), None)?
        .unwrap();
    assert_eq!(done.path, PathBuf::from("a"));
    assert_eq!(session.state(), State::InMatch);
    Ok(())
}

#[test]
#[ignore = "requires APEX_SPECTATOR_JPEG"]
fn real_spectator_hud_is_a_spectating_scene() -> Result<()> {
    let rgb = image::open(std::env::var("APEX_SPECTATOR_JPEG")?)?.to_rgb8();
    let (width, height) = rgb.dimensions();
    let mut bgr = rgb.into_raw();
    for pixel in bgr.chunks_exact_mut(3) {
        pixel.swap(0, 2);
    }
    let scene = classify(
        &bundled_matcher()?,
        Image::new(width as usize, height as usize, 3, bgr)?,
        apex_vision::geometry::AspectMode::Auto,
    )?;
    assert_eq!(scene.kind, "spectating", "{scene:?}");
    Ok(())
}
