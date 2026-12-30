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

fn corroborated_select(scene: &SceneFrame, cards: usize) -> bool {
    let chevron = ["mode_chevron", "ranked_chevron"]
        .into_iter()
        .any(|key| scene.scores.get(key).is_some_and(|score| *score >= 0.75));
    cards >= 2 && chevron
}

// Ranked drop-point selection puts the squad at the far left, outside
// the central username detector. Require the yellow turn timer as well.
fn ranked_turn_timer(rgb: &image::RgbImage) -> bool {
    (792..803).any(|y| {
        (1..32)
            .filter(|x| {
                let [r, g, b] = rgb
                    .get_pixel(x * rgb.width() / 32, y * rgb.height() / 810)
                    .0;
                r > 210 && g > 210 && b < 75
            })
            .count()
            >= 10
    })
}

// Sample in 1440x810 coordinates. The ship layout shifts the entire
// squad up and the compass down. Require three bounded bright bars and
// heading digits on the dark compass plate, even against bright sky.
fn squad_hud(rgb: &image::RgbImage) -> bool {
    if rgb.width() * 9 != rgb.height() * 16 {
        return false;
    }
    let light = |x: u32, y: u32| {
        *rgb.get_pixel(x * rgb.width() / 1440, y * rgb.height() / 810)
            .0
            .iter()
            .min()
            .unwrap()
    };
    let bar = |left: u32, right: u32, y: u32| {
        (y..y + 7).any(|v| {
            light(left - 7, v) < 160
                && light(right + 7, v) < 160
                && (left + 4..right - 4).step_by(6).all(|x| light(x, v) > 175)
        })
    };
    [0, 36].into_iter().any(|offset| {
        bar(133, 310, 756 - offset)
            && bar(105, 223, 630 - offset)
            && bar(105, 223, 674 - offset)
            && (69 + offset..83 + offset).any(|y| {
                let white = (697..743).filter(|&x| light(x, y) > 185).count();
                (4..32).contains(&white) && (697..743).filter(|&x| light(x, y) < 155).count() >= 8
            })
    })
}

pub(crate) fn check_select(
    scene: &mut SceneFrame,
    rgb: &image::RgbImage,
    mode: apex_vision::geometry::AspectMode,
) {
    use apex_vision::{geometry::FrameGeometry, legend};
    if !matches!(scene.kind, "other" | "pre_match") || scene.blank || scene.match_context {
        return;
    }
    if scene.kind == "other" && squad_hud(rgb) {
        scene.kind = "in_match_hud";
        scene.scores.insert("squad_hud".into(), 1.);
        return;
    }
    let geometry = FrameGeometry::new(rgb.width(), rgb.height(), mode);
    let cards = legend::local_squad_card_count(rgb, geometry).unwrap_or(0);
    if corroborated_select(scene, cards)
        || (scene
            .scores
            .get("ranked_chevron")
            .is_some_and(|&v| v >= 0.60)
            && ranked_turn_timer(rgb)
            && legend::select_rows(rgb, geometry).len() == 3)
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
    post_evidence: Option<u64>,
    alive_hud_since: Option<u64>,
    pending_select: Option<(u64, SceneFrame)>,
    confirmed_hud: bool,
    queue: Option<Queue>,
    pub(crate) auto_analyze: bool,
    pub(crate) before_enqueue: Option<Box<dyn Fn(&mut CompletedRecording) -> Result<()> + Send>>,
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
                MatchTracker::new(1.)?.live()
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
            post_evidence: None,
            alive_hud_since: None,
            pending_select: None,
            confirmed_hud: false,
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
    #[cfg(any(windows, test))]
    pub(crate) fn feed_live(
        &mut self,
        t: u64,
        scene: &SceneFrame,
        summary: Option<PathBuf>,
    ) -> Result<Option<CompletedRecording>> {
        let select = scene.kind == "pre_match" && scene.scores.get("legend_select") == Some(&1.);
        if !select {
            self.pending_select = None;
            return self.feed(t, scene, summary);
        }
        if let Some((first, scene)) = self
            .pending_select
            .take()
            .filter(|(first, _)| t > *first && t - *first <= 2500)
        {
            let done = self.feed(first, &scene, summary.clone())?;
            let next = self.feed(t, &scene, summary)?;
            return Ok(done.or(next));
        }
        self.pending_select = Some((t, scene.clone()));
        Ok(None)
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
        self.confirmed_hud |= self.tracker.sustained_hud();
        if scene.kind != "in_match_hud" {
            self.alive_hud_since = None;
        }
        if matches!(
            self.state,
            State::InMatch | State::Spectating | State::TentativeEnd
        ) {
            if scene.match_context || scene.kind == "lobby" && self.state != State::Spectating {
                self.post_evidence = Some(t);
                self.state = State::TentativeEnd
            } else if self.state == State::TentativeEnd
                && scene.kind == "other"
                && self
                    .post_evidence
                    .is_some_and(|last| t.saturating_sub(last) >= 30000)
            {
                self.state = State::InMatch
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
        self.pending_select = None;

        let events = self
            .tracker
            .finish(t.max(self.last.unwrap_or_default()) as f64 / 1000.)?;
        self.apply(events)
    }
    fn apply(&mut self, events: Vec<MatchEvent>) -> Result<Option<CompletedRecording>> {
        let mut done = None;
        for e in events {
            let t = (e.t * 1000.).round() as u64;
            match e.r#type.as_str() {
                "match_pending" => {
                    if let Some(q) = &self.queue {
                        q.busy(true);
                        self.sink.arm(t)?;
                    }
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
                    self.confirmed_hud = e.reason == "hud_resume";
                    self.state = State::InMatch
                }
                "match_end" => {
                    let path = self.sink.finish(t)?;
                    self.markers.retain(|m| *m < t - self.start);
                    done = Some(CompletedRecording {
                        confirmed_hud: self.confirmed_hud,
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
        if let Some(job) = &mut done {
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
fn lobby_cards_need_squad_or_opening_corroboration() {
    let other = SceneFrame::new("other");
    assert!(!corroborated_select(&other, 0));
    assert!(!corroborated_select(&other, 1));
    assert!(!corroborated_select(&other, 2));
    let mut opening = SceneFrame::new("other");
    opening.scores.insert("mode_chevron".into(), 0.75);
    assert!(!corroborated_select(&opening, 1));
    assert!(corroborated_select(&opening, 2));
}

#[test]
fn transient_legend_select_from_a_lobby_animation_never_starts_recording() -> Result<()> {
    let mut session = Session::build(FileSink(["unused".into()].into()), 10000, None)?;
    session.feed_live(0, &SceneFrame::new("other"), None)?;
    assert!(
        session
            .feed_live(1000, &SceneFrame::legend_select(), None)?
            .is_none()
    );
    assert_eq!(session.state(), State::Idle);
    assert!(
        session
            .feed_live(2000, &SceneFrame::new("other"), None)?
            .is_none()
    );
    assert!(session.finish(3000)?.is_none());
    Ok(())
}

#[test]
fn sustained_legend_select_starts_at_the_first_confirmed_frame() -> Result<()> {
    let mut session = Session::build(FileSink(["match".into()].into()), 10000, None)?;
    let select = SceneFrame::legend_select();
    assert!(session.feed_live(0, &select, None)?.is_none());
    assert_eq!(session.state(), State::Idle);
    assert!(session.feed_live(1000, &select, None)?.is_none());
    assert_eq!(session.state(), State::InMatch);
    session.feed_live(2000, &SceneFrame::new("in_match_hud"), None)?;
    session.feed_live(10000, &SceneFrame::new("other"), None)?;
    for t in 11000..=13000 {
        if let Some(job) = session.feed_live(t, &SceneFrame::new("lobby"), None)? {
            assert_eq!((job.started_at, job.ended_at), (10000, 21000));
            assert_eq!(job.path, PathBuf::from("match"));
            return Ok(());
        }
    }
    panic!("sustained lobby did not finish the recording")
}

#[test]
fn loading_only_observes_until_select_starts_one_native_path() -> Result<()> {
    #[derive(Default)]
    struct Strict(Option<u64>);
    impl RecordingSink for Strict {
        fn start(&mut self, t: u64) -> Result<()> {
            ensure!(*self.0.get_or_insert(t) == t, "overlapping recordings");
            Ok(())
        }
        fn finish(&mut self, _: u64) -> Result<PathBuf> {
            Ok(self.0.take().unwrap().to_string().into())
        }
    }
    let mut session = Session::live(Strict::default(), 10000)?;
    session.feed_live(0, &SceneFrame::new("lobby"), None)?;
    session.feed_live(1000, &SceneFrame::new("pre_match"), None)?;
    assert_eq!(session.state(), State::Countdown);
    assert_eq!(session.sink.0, None);
    let select = SceneFrame::legend_select();
    session.feed_live(2000, &select, None)?;
    assert_eq!(session.sink.0, None);
    session.feed_live(3000, &select, None)?;
    assert_eq!(session.sink.0, Some(2000));
    session.feed_live(4000, &SceneFrame::new("in_match_hud"), None)?;
    session.feed_live(5000, &SceneFrame::new("lobby"), None)?;
    session.feed_live(6000, &SceneFrame::new("lobby"), None)?;
    let job = session
        .feed_live(7000, &SceneFrame::new("lobby"), None)?
        .unwrap();
    assert_eq!(
        (job.path, job.started_at, job.ended_at),
        (PathBuf::from("2000"), 12000, 15000)
    );
    Ok(())
}

#[test]
fn hud_start_requires_three_seconds_of_positive_gameplay() -> Result<()> {
    let mut session = Session::build(FileSink(["hud".into()].into()), 10000, None)?;
    for t in [0, 1000, 2000] {
        assert!(
            session
                .feed_live(t, &SceneFrame::new("in_match_hud"), None)?
                .is_none()
        );
        assert_eq!(session.state(), State::Idle);
    }
    session.feed_live(3000, &SceneFrame::new("in_match_hud"), None)?;
    assert_eq!(session.state(), State::InMatch);
    session.feed_live(10000, &SceneFrame::new("other"), None)?;
    for t in 11000..=13000 {
        if let Some(job) = session.feed_live(t, &SceneFrame::new("lobby"), None)? {
            assert_eq!((job.started_at, job.ended_at), (10000, 21000));
            return Ok(());
        }
    }
    panic!("sustained lobby did not finish the HUD recording")
}
#[test]
fn loading_to_hud_starts_at_the_first_hud_frame() -> Result<()> {
    let mut session = Session::build(FileSink(["hud".into()].into()), 10000, None)?;
    session.feed_live(0, &SceneFrame::new("pre_match"), None)?;
    assert_eq!(session.state(), State::Countdown);
    for t in [1000, 2000, 3000, 4000] {
        session.feed_live(t, &SceneFrame::new("in_match_hud"), None)?;
    }
    assert_eq!(session.state(), State::InMatch);
    session.feed_live(10000, &SceneFrame::new("other"), None)?;
    for t in 11000..=13000 {
        if let Some(job) = session.feed_live(t, &SceneFrame::new("lobby"), None)? {
            assert_eq!((job.started_at, job.ended_at), (11000, 21000));
            return Ok(());
        }
    }
    panic!("sustained lobby did not finish the HUD recording")
}

#[test]
#[ignore = "requires APEX_OPENING_VIDEO"]
fn real_opening_and_hud_start_live_recording() -> Result<()> {
    let input = std::env::var("APEX_OPENING_VIDEO")?;
    let dir = tempfile::tempdir()?;
    let status = replayed_media::binaries::ffmpeg_command()?
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(input)
        .args(["-t", "120", "-vf", "fps=1"])
        .arg(dir.path().join("%04d.png"))
        .status()?;
    ensure!(status.success(), "ffmpeg failed");
    let mut files = std::fs::read_dir(dir.path())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    files.sort();
    let mut session = Session::build(FileSink(["match".into()].into()), 0, None)?;
    let matcher = bundled_matcher()?;
    let mut started = false;
    for (index, file) in files.into_iter().enumerate() {
        let rgb = image::open(file)?.to_rgb8();
        let (width, height) = rgb.dimensions();
        let mut bgr = rgb.into_raw();
        for pixel in bgr.chunks_exact_mut(3) {
            pixel.swap(0, 2);
        }
        let scene = classify(
            &matcher,
            Image::new(width as usize, height as usize, 3, bgr)?,
            apex_vision::geometry::AspectMode::Auto,
        )?;
        session.feed_live(index as u64 * 1000, &scene, None)?;
        started |= matches!(
            session.state(),
            State::InMatch | State::Spectating | State::TentativeEnd
        );
    }
    assert!(started, "real opening and HUD never started recording");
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

#[test]
fn live_hud_after_idle_and_between_games() -> Result<()> {
    for kind in ["lobby", "other", "summary"] {
        let mut session = Session::live(FileSink(["one".into(), "two".into()].into()), 0)?;
        let mut scene = SceneFrame::new(kind);
        scene.match_context = kind == "summary";
        session.feed_live(0, &scene, None)?;
        assert_eq!(session.state(), State::Idle);
        for base in [15000, 35000] {
            for t in 0..4 {
                session.feed_live(base + t * 1000, &SceneFrame::new("in_match_hud"), None)?;
            }
            assert_eq!(session.state(), State::InMatch);
            for t in 10..13 {
                session.feed_live(base + t * 1000, &SceneFrame::new("lobby"), None)?;
            }
            assert_eq!(session.state(), State::Idle);
        }
    }
    Ok(())
}

#[test]
fn loading_single_hud_never_records() -> Result<()> {
    let mut s = Session::live(FileSink(Default::default()), 0)?;
    for (i, kind) in ["pre_match", "in_match_hud", "lobby", "lobby", "lobby"]
        .into_iter()
        .enumerate()
    {
        assert!(
            s.feed_live(i as u64 * 1000, &SceneFrame::new(kind), None)?
                .is_none()
        );
        assert!(!matches!(s.state(), State::InMatch | State::TentativeEnd));
    }
    assert_eq!(s.state(), State::Idle);
    Ok(())
}

#[test]
fn squad_hud_requires_team_bars_and_heading_in_both_layouts() {
    for offset in [0, 36] {
        let mut img = image::RgbImage::new(1440, 810);
        for (left, right, y) in [(133, 310, 756), (105, 223, 630), (105, 223, 674)] {
            for x in left..right {
                img.put_pixel(x, y - offset, image::Rgb([230; 3]));
            }
        }
        assert!(!squad_hud(&img));
        for x in 710..723 {
            img.put_pixel(x, 72 + offset, image::Rgb([230; 3]));
        }
        assert!(squad_hud(&img));
        for x in 105..223 {
            img.put_pixel(x, 630 - offset, image::Rgb([0; 3]));
        }
        assert!(!squad_hud(&img));
    }
}

#[test]
fn ranked_timer_alone_does_not_confirm_selection() {
    let mut img = image::RgbImage::new(1440, 810);
    assert!(!ranked_turn_timer(&img));
    for x in 0..1440 {
        img.put_pixel(x, 796, image::Rgb([255, 255, 0]));
    }
    assert!(ranked_turn_timer(&img));
    let mut scene = SceneFrame::new("other");
    scene.scores.insert("ranked_chevron".into(), 0.67);
    check_select(&mut scene, &img, apex_vision::geometry::AspectMode::Auto);
    assert_eq!(scene.kind, "other");
}
