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
    pre_last: Option<f64>,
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
            pre_last: None,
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
    fn event(&mut self, kind: &str, t: f64, reason: &str) {
        self.events.push(MatchEvent {
            r#type: kind.into(),
            t,
            reason: reason.into(),
        });
    }
    fn start(&mut self, t: f64, reason: &str) {
        self.active = Some(t);
        self.hud_first = None;
        self.opening_hint = None;
        self.event("match_start", t, reason);
    }
    fn end(&mut self, t: f64, reason: &str) {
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
                let new = self.pre_last.is_none_or(|v| t - v >= 10.);
                self.pre_last = Some(t);
                self.recover_initial = false;
                self.opening_hint = None;
                if new && self.pending.is_none() {
                    if self.end_pending.is_some() {
                        self.settle();
                    } else {
                        self.end(t, "next_match");
                    }
                    self.pending = Some(t);
                    self.event("match_pending", t, "pre_match");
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
            "in_match_hud" => {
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
        if self.end_pending.is_some() && scene.kind != "lobby" && scene.kind != "in_match_hud" {
            self.end_pending_left = true;
        }
        if self.end_pending.is_some_and(|v| t - v >= 3.) {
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
