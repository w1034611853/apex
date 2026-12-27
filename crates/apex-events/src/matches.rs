use crate::scene::SceneFrame;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Match {
    pub start: f64,
    pub end: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MatchEvent {
    pub r#type: String,
    pub t: f64,
    pub reason: String,
}
pub struct MatchTracker {
    max_gap: f64,
    first: Option<f64>,
    last: Option<f64>,
    active: Option<f64>,
    pending: Option<f64>,
    selecting: bool,
    pre_last: Option<f64>,
    pre_active_first: Option<f64>,
    confirm_next_opening: bool,
    end_delay: f64,
    hud_first: Option<f64>,
    lobby_first: Option<f64>,
    blank_first: Option<f64>,
    end_pending: Option<f64>,
    end_pending_left: bool,
    recover_initial: bool,
    backdate_openings: bool,
    opening_hint: Option<f64>,
    finished: bool,
    pub matches: Vec<Match>,
    pub events: Vec<MatchEvent>,
}
impl MatchTracker {
    pub fn new(sample_period: f64) -> Result<Self> {
        if !sample_period.is_finite() || sample_period <= 0. {
            bail!("Sampling interval must be a finite positive number");
        }
        Ok(Self {
            max_gap: 2.5 * sample_period,
            first: None,
            last: None,
            active: None,
            pending: None,
            selecting: false,
            pre_last: None,
            pre_active_first: None,
            confirm_next_opening: false,
            end_delay: 3.,
            hud_first: None,
            lobby_first: None,
            blank_first: None,
            end_pending: None,
            end_pending_left: false,
            recover_initial: true,
            backdate_openings: false,
            opening_hint: None,
            finished: false,
            matches: vec![],
            events: vec![],
        })
    }
    /// Offline only: a match recovered from the HUD starts at an opening screen seen shortly before it.
    /// Live keeps the plain HUD start because footage before a match is pruned after a few seconds.
    pub fn backdate_openings(mut self) -> Self {
        self.backdate_openings = true;
        self
    }
    pub fn confirm_next_opening(mut self) -> Self {
        self.confirm_next_opening = true;
        self.end_delay = 8.;
        self
    }
    fn event(&mut self, kind: &str, t: f64, reason: &str) {
        self.events.push(MatchEvent {
            r#type: kind.into(),
            t,
            reason: reason.into(),
        });
    }
    fn start(&mut self, t: f64, reason: &str) {
        self.active = Some(t);
        self.recover_initial = false;
        self.hud_first = None;
        self.opening_hint = None;
        self.event("match_start", t, reason);
    }
    fn end(&mut self, t: f64, reason: &str) {
        self.selecting = false;
        if let Some(start) = self.active.take() {
            if t > start {
                self.matches.push(Match { start, end: t });
                self.event("match_end", t, reason);
            }
        }
    }
    fn settle(&mut self) {
        if let Some(t) = self.end_pending.take() {
            self.end(t, "lobby");
            self.end_pending_left = false;
        }
    }
    pub fn feed(&mut self, t: f64, scene: &SceneFrame) -> Result<Vec<MatchEvent>> {
        if self.finished {
            bail!("Match stream has ended");
        }
        if !t.is_finite() || t < 0. || self.last.is_some_and(|v| t <= v) {
            bail!("Frame timestamps must be finite, non-negative, and strictly increasing");
        }
        let n = self.events.len();
        let first = *self.first.get_or_insert(t);
        if t - first > 10. {
            self.recover_initial = false;
        }
        let gap = self.last.is_some_and(|v| t - v > self.max_gap);
        self.last = Some(t);
        if gap || scene.kind != "lobby" && !scene.match_context {
            self.lobby_first = None;
        }
        if gap || scene.kind != "in_match_hud" {
            self.hud_first = None;
        }
        if gap || scene.kind != "pre_match" {
            self.pre_active_first = None;
        }
        if gap || !scene.blank {
            self.blank_first = None;
        }
        if gap || self.opening_hint.is_some_and(|v| t - v > 180.) {
            self.opening_hint = None;
        }
        if self.backdate_openings
            && self.active.is_none()
            && self.pending.is_none()
            && scene.opening_hint()
        {
            self.opening_hint.get_or_insert(t);
        }
        if self.pending.is_some_and(|v| t - v > 180.) {
            self.event("match_cancel", t, "timeout");
            self.pending = None;
        }
        if scene.blank {
            let start = *self.blank_first.get_or_insert(t);
            if t - start >= 60. {
                self.settle();
                self.end(start, "hidden");
                self.recover_initial = false;
                self.opening_hint = None;
            }
        }
        match scene.kind {
            "pre_match" => {
                let select = scene.scores.get("legend_select") == Some(&1.);
                let first = *self.pre_active_first.get_or_insert(t);
                // Repeated picks, gaps during animation and the loading footer all
                // belong to this opening until gameplay has actually appeared.
                if self.selecting && self.end_pending.is_none() {
                    self.pre_last = Some(t);
                } else if self.active.is_none() || !self.confirm_next_opening || t - first >= 2. {
                    let new = self.pre_last.is_none_or(|v| t - v >= 10.);
                    self.pre_last = Some(t);
                    self.recover_initial = false;
                    self.opening_hint = None;
                    if (new || select && self.end_pending.is_some()) && self.pending.is_none() {
                        let boundary = if self.active.is_some() { first } else { t };
                        if self.end_pending.is_some() {
                            self.settle();
                        } else {
                            self.end(boundary, "next_match");
                        }
                        self.pending = Some(boundary);
                        if !select {
                            self.event("match_pending", boundary, "pre_match");
                        }
                    }
                    if select {
                        if let Some(start) = self.pending.take() {
                            self.start(start, "legend_select");
                            self.selecting = true;
                        }
                    }
                }
            }
            "lobby" => {
                self.recover_initial = false;
                self.opening_hint = None;
                if self.pending.take().is_some() {
                    self.event("match_cancel", t, "lobby");
                }
                self.pre_last = None;
                let first = *self.lobby_first.get_or_insert(t);
                if self.active.is_some() {
                    self.end_pending = Some(first);
                    self.end_pending_left = false;
                }
            }
            _ if scene.match_context && self.active.is_some() => {
                let first = *self.lobby_first.get_or_insert(t);
                self.end_pending = Some(first);
                self.end_pending_left = false;
            }
            "in_match_hud" => {
                self.selecting = false;
                self.end_pending = None;
                self.end_pending_left = false;
                if let Some(start) = self.pending.take() {
                    self.start(start, "opening_confirmed");
                } else if self.active.is_none() && self.recover_initial {
                    self.start(first, "initial_match");
                } else if self.active.is_none() {
                    let start = *self.hud_first.get_or_insert(t);
                    if t - start >= 3. {
                        match self.opening_hint {
                            Some(opening) => self.start(opening, "opening_screen"),
                            None => self.start(start, "hud_resume"),
                        }
                    }
                }
            }
            _ if scene.match_context && self.active.is_none() && self.recover_initial => {
                self.start(first, "initial_summary")
            }
            _ => (),
        }
        if self.end_pending.is_some()
            && scene.kind != "lobby"
            && scene.kind != "in_match_hud"
            && !scene.match_context
        {
            self.end_pending_left = true;
        }
        if self.end_pending.is_some_and(|v| t - v >= self.end_delay) {
            self.settle();
        }
        Ok(self.events[n..].to_vec())
    }
    pub fn finish(&mut self, end: f64) -> Result<Vec<MatchEvent>> {
        if !end.is_finite() || end < self.last.unwrap_or(0.) {
            bail!("End time cannot precede the last frame");
        }
        if self.finished {
            return Ok(vec![]);
        }
        let n = self.events.len();
        if self.end_pending_left {
            self.settle();
        }
        self.end(end, "eof");
        if self.pending.take().is_some() {
            self.event("match_cancel", end, "eof");
        }
        self.finished = true;
        Ok(self.events[n..].to_vec())
    }
}

#[test]
fn continuous_summaries_finalize_each_match_without_requiring_lobby_frames() {
    let mut tracker = MatchTracker::new(1.).unwrap();
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    tracker.feed(0., &SceneFrame::new("in_match_hud")).unwrap();
    for t in 1..=4 {
        tracker.feed(t as f64, &summary).unwrap();
    }
    for t in 5..=8 {
        tracker
            .feed(t as f64, &SceneFrame::new("in_match_hud"))
            .unwrap();
    }
    for t in 9..=12 {
        tracker.feed(t as f64, &summary).unwrap();
    }
    assert_eq!(
        tracker.matches,
        [Match { start: 0., end: 1. }, Match { start: 5., end: 9. },]
    );
}

#[test]
fn replay_ignores_an_isolated_next_match_frame() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    tracker.feed(0., &SceneFrame::new("in_match_hud")).unwrap();
    tracker.feed(1., &SceneFrame::new("pre_match")).unwrap();
    tracker.feed(2., &SceneFrame::new("in_match_hud")).unwrap();
    assert!(tracker.matches.is_empty());
    for t in 3..=5 {
        tracker
            .feed(t as f64, &SceneFrame::new("pre_match"))
            .unwrap();
    }
    assert_eq!(tracker.matches, [Match { start: 0., end: 3. }]);
}

#[test]
fn select_starts_once_and_requeue_keeps_the_split_guard() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    let select = SceneFrame::legend_select();
    let hud = SceneFrame::new("in_match_hud");
    let first = tracker.feed(0., &select).unwrap();
    assert_eq!(first[0].r#type, "match_start");
    for t in 15..=20 {
        assert!(tracker
            .feed(t as f64, &SceneFrame::new("pre_match"))
            .unwrap()
            .is_empty());
    }
    tracker.feed(21., &hud).unwrap();
    tracker.feed(50., &select).unwrap();
    tracker.feed(51., &hud).unwrap();
    assert!(tracker.matches.is_empty());
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    tracker.feed(90., &summary).unwrap();
    tracker.feed(91., &SceneFrame::new("other")).unwrap();
    for t in 92..=93 {
        assert!(tracker.feed(t as f64, &select).unwrap().is_empty())
    }
    let events = tracker.feed(94., &select).unwrap();
    assert_eq!(
        events
            .iter()
            .map(|e| (e.r#type.as_str(), e.t))
            .collect::<Vec<_>>(),
        [("match_end", 90.), ("match_start", 92.)]
    );
    tracker.feed(120., &hud).unwrap();
    tracker.finish(150.).unwrap();
    assert_eq!(
        tracker.matches,
        [
            Match {
                start: 0.,
                end: 90.
            },
            Match {
                start: 92.,
                end: 150.
            }
        ]
    );
}
