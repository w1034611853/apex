use crate::scene::SceneFrame;
use anyhow::{bail, Result};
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
    seen_hud: bool,
    selecting: bool,
    pre_last: Option<f64>,
    confirm_next_opening: bool,
    end_delay: f64,
    hud_first: Option<f64>,
    lobby_first: Option<f64>,
    blank_first: Option<f64>,
    end_pending: Option<f64>,
    recover_initial: bool,
    live: bool,
    post_match: bool,
    backdate_openings: bool,
    opening_hint: Option<f64>,
    spectating: bool,
    select_first: Option<f64>,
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
            seen_hud: false,
            selecting: false,
            pre_last: None,
            confirm_next_opening: false,
            end_delay: 2.,
            hud_first: None,
            lobby_first: None,
            blank_first: None,
            end_pending: None,
            recover_initial: true,
            live: false,
            post_match: false,
            backdate_openings: false,
            opening_hint: None,
            spectating: false,
            select_first: None,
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
    pub fn live(mut self) -> Self {
        self.live = true;
        self.recover_initial = false;
        self.confirm_next_opening()
    }
    pub fn confirm_next_opening(mut self) -> Self {
        self.confirm_next_opening = true;
        self
    }
    pub fn sustained_hud(&self) -> bool {
        matches!((self.hud_first, self.last), (Some(first), Some(last)) if last - first >= 3.)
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
        self.seen_hud = matches!(
            reason,
            "hud_resume" | "initial_match" | "opening_confirmed" | "opening_screen"
        );
        self.recover_initial = false;
        self.hud_first = None;
        self.opening_hint = None;
        self.post_match = false;
        self.spectating = false;
        self.select_first = None;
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
        if gap || scene.kind != "lobby" {
            self.lobby_first = None;
        }
        if gap || scene.kind != "in_match_hud" {
            self.hud_first = None;
        }
        if gap || !scene.blank {
            self.blank_first = None;
        }
        if gap || self.opening_hint.is_some_and(|v| t - v > 180.) {
            self.opening_hint = None;
        }
        let full_select =
            scene.kind == "pre_match" && scene.scores.get("legend_select") == Some(&1.);
        if gap || !full_select {
            self.select_first = None;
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
        if scene.blank && self.active.is_none() {
            let start = *self.blank_first.get_or_insert(t);
            if t - start >= 60. {
                self.recover_initial = false;
                self.opening_hint = None;
            }
        }
        match scene.kind {
            "spectating" if self.active.is_some() => {
                self.spectating = true;
                self.selecting = false;
                self.post_match = false;
                self.end_pending = None;
            }
            "pre_match" => {
                let select = full_select;
                if select
                    && self.active.is_some()
                    && (self.spectating || (self.seen_hud && !self.post_match && !self.selecting))
                {
                    self.pre_last = Some(t);
                    self.recover_initial = false;
                    self.opening_hint = None;
                    self.end_pending = None;
                    let first = *self.select_first.get_or_insert(t);
                    if t > first && t - first <= self.max_gap {
                        self.pending = None;
                        self.end(first, "next_match");
                        self.start(first, "legend_select");
                        self.selecting = true;
                    }
                } else if select && self.active.is_some() && (self.selecting || !self.post_match) {
                    // Repeated picks and false squad rails during live gameplay stay in this match.
                    self.pre_last = Some(t);
                } else if select {
                    self.pre_last = Some(t);
                    self.recover_initial = false;
                    self.opening_hint = None;
                    self.end_pending = None;
                    if self.active.is_some() {
                        self.end(t, "next_match");
                    }
                    let pending = self.pending.take();
                    let start = if self.confirm_next_opening {
                        t
                    } else {
                        pending.unwrap_or(t)
                    };

                    self.start(start, "legend_select");
                    self.selecting = true;
                } else if self.selecting && self.end_pending.is_none() {
                    // Repeated picks, gaps during animation and the loading footer all
                    // belong to this opening until gameplay has actually appeared.
                    self.pre_last = Some(t);
                } else if self.active.is_none() {
                    let new = self.pre_last.is_none_or(|v| t - v >= 10.);
                    self.pre_last = Some(t);
                    self.recover_initial = false;
                    self.opening_hint = None;
                    if new && self.pending.is_none() {
                        self.settle();
                        self.pending = Some(t);
                        self.event("match_pending", t, "pre_match");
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
                }
            }
            _ if scene.match_context && self.active.is_some() => {
                self.post_match = true;
                self.selecting = false;
            }
            "in_match_hud" => {
                let first = *self.hud_first.get_or_insert(t);
                if t - first >= 1. {
                    self.seen_hud = true;
                    self.selecting = false;
                }
                if self.spectating {
                    let first = *self.hud_first.get_or_insert(t);
                    if t - first >= 2. {
                        self.spectating = false;
                    }
                }
                self.end_pending = None;
                self.post_match = false;
                if self.live {
                    let start = *self.hud_first.get_or_insert(t);
                    if self.active.is_none() && self.sustained_hud() {
                        self.pending = None;
                        self.start(start, "hud_resume");
                    }
                } else if let Some(pending) = self.pending.take() {
                    self.start(
                        if self.confirm_next_opening {
                            t
                        } else {
                            pending
                        },
                        "opening_confirmed",
                    );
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
            _ if scene.match_context
                && self.active.is_none()
                && self.recover_initial
                && !self.live =>
            {
                self.start(first, "initial_summary")
            }
            _ => (),
        }
        if scene.kind != "lobby" {
            self.end_pending = None;
        }
        let lobby_delay = if self.spectating { 5. } else { self.end_delay };
        if scene.kind == "lobby" && self.end_pending.is_some_and(|v| t - v >= lobby_delay) {
            self.settle();
        }
        Ok(self.events[n..].to_vec())
    }
    pub fn finish(&mut self, end: f64) -> Result<Vec<MatchEvent>> {
        let end = if self.live && end.is_finite() {
            end.max(self.last.unwrap_or_default())
        } else {
            end
        };
        if !end.is_finite() || end < self.last.unwrap_or(0.) {
            bail!("End time cannot precede the last frame");
        }
        if self.finished {
            return Ok(vec![]);
        }
        let n = self.events.len();
        self.end(end, "eof");
        if self.pending.take().is_some() {
            self.event("match_cancel", end, "eof");
        }
        self.finished = true;
        Ok(self.events[n..].to_vec())
    }
}

#[test]
fn summary_death_spectating_respawn_and_dark_frames_keep_one_match() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    let mut dark = SceneFrame::new("other");
    dark.blank = true;
    let hud = SceneFrame::new("in_match_hud");
    let dropship = SceneFrame::new("pre_match");
    tracker.feed(0., &SceneFrame::legend_select()).unwrap();
    for t in 1..=20 {
        let scene = match t {
            5..=8 => &summary,
            9..=11 => &dark,
            12..=14 => &dropship,
            _ => &hud,
        };
        tracker.feed(t as f64, scene).unwrap();
    }
    assert!(tracker.matches.is_empty());
    assert_eq!(
        tracker
            .events
            .iter()
            .filter(|event| event.r#type == "match_start")
            .count(),
        1
    );
}

#[test]
fn respawn_dropship_never_splits_an_active_match() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    tracker.feed(0., &SceneFrame::legend_select()).unwrap();
    tracker.feed(1., &SceneFrame::new("in_match_hud")).unwrap();
    for t in 2..=8 {
        tracker
            .feed(t as f64, &SceneFrame::new("pre_match"))
            .unwrap();
    }
    tracker.feed(9., &SceneFrame::new("in_match_hud")).unwrap();
    assert!(tracker.matches.is_empty());
    assert_eq!(tracker.events.len(), 1);
}

#[test]
fn isolated_select_false_positive_during_live_hud_does_not_split() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    let hud = SceneFrame::new("in_match_hud");
    tracker.feed(0., &hud).unwrap();
    for t in 1..=5 {
        tracker.feed(t as f64, &hud).unwrap();
    }
    let events = tracker.feed(6., &SceneFrame::legend_select()).unwrap();
    assert!(events.is_empty());
    tracker.feed(7., &hud).unwrap();
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    tracker.feed(8., &summary).unwrap();
    tracker.feed(9., &SceneFrame::legend_select()).unwrap();
    tracker.feed(10., &hud).unwrap();
    tracker.feed(11., &SceneFrame::legend_select()).unwrap();
    assert_eq!(tracker.matches, [Match { start: 0., end: 9. }]);
}

#[test]
fn select_starts_immediately_and_requeue_rolls_over_at_the_new_select() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    let select = SceneFrame::legend_select();
    let hud = SceneFrame::new("in_match_hud");
    let first = tracker.feed(0., &select).unwrap();
    assert_eq!(first[0].r#type, "match_start");
    tracker.feed(1., &select).unwrap();
    for t in 2..=20 {
        tracker.feed(t as f64, &hud).unwrap();
    }
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    tracker.feed(21., &summary).unwrap();
    let events = tracker.feed(22., &select).unwrap();
    assert_eq!(
        events
            .iter()
            .map(|e| (e.r#type.as_str(), e.t))
            .collect::<Vec<_>>(),
        [("match_end", 22.), ("match_start", 22.)]
    );
    tracker.feed(23., &hud).unwrap();
    tracker.finish(30.).unwrap();
    assert_eq!(
        tracker.matches,
        [
            Match {
                start: 0.,
                end: 22.
            },
            Match {
                start: 22.,
                end: 30.
            }
        ]
    );
}

#[test]
fn only_sustained_lobby_finalizes_without_a_new_select() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    tracker.feed(0., &SceneFrame::legend_select()).unwrap();
    tracker.feed(1., &SceneFrame::new("in_match_hud")).unwrap();
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    for t in 2..=10 {
        tracker.feed(t as f64, &summary).unwrap();
    }
    assert!(tracker.matches.is_empty());
    tracker.feed(11., &SceneFrame::new("lobby")).unwrap();
    tracker.feed(12., &summary).unwrap();
    tracker.feed(13., &SceneFrame::new("lobby")).unwrap();
    tracker.feed(14., &SceneFrame::new("lobby")).unwrap();
    assert!(tracker.matches.is_empty());
    tracker.feed(15., &SceneFrame::new("lobby")).unwrap();
    tracker.feed(16., &SceneFrame::new("lobby")).unwrap();
    assert_eq!(
        tracker.matches,
        [Match {
            start: 0.,
            end: 13.
        }]
    );
    for t in 17..=22 {
        tracker
            .feed(t as f64, &SceneFrame::new("in_match_hud"))
            .unwrap();
    }
    assert_eq!(tracker.matches.len(), 1);
}

#[test]
fn long_spectating_never_splits_and_respawn_stays_in_the_same_match() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    let spectating = SceneFrame::new("spectating");
    let hud = SceneFrame::new("in_match_hud");
    let mut blank = SceneFrame::new("other");
    blank.blank = true;
    tracker.feed(0., &SceneFrame::legend_select()).unwrap();
    tracker.feed(1., &hud).unwrap();
    for t in 2..=80 {
        let scene = match t % 9 {
            0 => &blank,
            1 => &SceneFrame::new("other"),
            2 => &SceneFrame::new("pre_match"),
            3 => &SceneFrame::new("lobby"),
            4 => &hud,
            _ => &spectating,
        };
        let events = tracker.feed(t as f64, scene).unwrap();
        assert!(
            events.is_empty(),
            "unexpected transition at {t}: {events:?}"
        );
    }
    assert_eq!(tracker.matches, []);
    assert_eq!(
        tracker
            .events
            .iter()
            .filter(|e| e.r#type == "match_start")
            .count(),
        1
    );

    tracker.feed(81., &hud).unwrap();
    tracker.feed(82., &spectating).unwrap();
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    tracker.feed(83., &summary).unwrap();
    assert!(tracker
        .feed(84., &SceneFrame::legend_select())
        .unwrap()
        .is_empty());
    let events = tracker.feed(85., &SceneFrame::legend_select()).unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.r#type.as_str())
            .collect::<Vec<_>>(),
        ["match_end", "match_start"]
    );
    assert_eq!(
        tracker.matches,
        [Match {
            start: 0.,
            end: 84.
        }]
    );
    assert_eq!(
        tracker
            .events
            .iter()
            .filter(|e| e.r#type == "match_start")
            .count(),
        2
    );
}

#[test]
fn only_sustained_lobby_can_end_spectating_without_a_new_select() {
    let mut tracker = MatchTracker::new(1.).unwrap().confirm_next_opening();
    tracker.feed(0., &SceneFrame::legend_select()).unwrap();
    tracker.feed(1., &SceneFrame::new("in_match_hud")).unwrap();
    tracker.feed(2., &SceneFrame::new("spectating")).unwrap();
    for t in 3..=6 {
        assert!(tracker
            .feed(t as f64, &SceneFrame::new("lobby"))
            .unwrap()
            .is_empty());
    }
    tracker.feed(7., &SceneFrame::new("spectating")).unwrap();
    for t in 8..=12 {
        tracker.feed(t as f64, &SceneFrame::new("lobby")).unwrap();
    }
    assert!(tracker.matches.is_empty());
    tracker.feed(13., &SceneFrame::new("lobby")).unwrap();
    assert_eq!(tracker.matches, [Match { start: 0., end: 8. }]);
}
