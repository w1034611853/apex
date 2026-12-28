use apex_store::TrackPoint;

const MAX_SPEED: f64 = 45.;
const POSITION_TOLERANCE: f64 = 50.;
const RELOCATION_GAP_MS: i64 = 12_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Actor {
    SelfPlayer,
    Teammate1,
    Teammate2,
}

impl Actor {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::SelfPlayer => "self",
            Self::Teammate1 => "teammate_1",
            Self::Teammate2 => "teammate_2",
        }
    }
    fn index(self) -> usize {
        match self {
            Self::SelfPlayer => 0,
            Self::Teammate1 => 1,
            Self::Teammate2 => 2,
        }
    }
}

#[derive(Default)]
struct ActorTrack {
    points: Vec<TrackPoint>,
    last: Option<TrackPoint>,
    pending: Vec<TrackPoint>,
    segment_id: i64,
}

fn reachable(a: &TrackPoint, b: &TrackPoint) -> bool {
    let dt = b.timestamp_ms.saturating_sub(a.timestamp_ms).max(0) as f64 / 1000.;
    (a.map_x - b.map_x).hypot(a.map_y - b.map_y) <= POSITION_TOLERANCE + MAX_SPEED * dt
}

impl ActorTrack {
    fn observe(&mut self, mut point: TrackPoint) {
        if self
            .last
            .as_ref()
            .is_some_and(|last| point.timestamp_ms <= last.timestamp_ms)
        {
            return;
        }
        point.segment_id = self.segment_id;
        let continuous = self.last.as_ref().is_some_and(|last| {
            reachable(last, &point) && point.timestamp_ms - last.timestamp_ms <= RELOCATION_GAP_MS
        });
        if self.last.is_none() || continuous {
            self.pending.clear();
            self.last = Some(point.clone());
            self.points.push(point);
            return;
        }

        if self.pending.last().is_some_and(|last| {
            !reachable(last, &point) || point.timestamp_ms - last.timestamp_ms > RELOCATION_GAP_MS
        }) {
            self.pending.clear();
        }
        self.pending.push(point);
        if self.pending.len() == 3 {
            self.segment_id += 1;
            for mut point in self.pending.drain(..) {
                point.segment_id = self.segment_id;
                self.last = Some(point.clone());
                self.points.push(point);
            }
        }
    }

    fn rollback_death(&mut self, death_at: i64) {
        self.pending.clear();
        let cutoff = death_at.saturating_sub(2000);
        let Some(anchor) = self
            .points
            .iter()
            .rposition(|point| point.timestamp_ms <= cutoff)
        else {
            return;
        };
        let mut previous = anchor;
        for index in anchor + 1..self.points.len() {
            if self.points[index].timestamp_ms > death_at {
                break;
            }
            if !reachable(&self.points[previous], &self.points[index]) {
                self.points.truncate(index);
                break;
            }
            previous = index;
        }
        self.last = self.points.last().cloned();
    }

    fn respawn(&mut self) {
        self.pending.clear();
        self.last = None;
        self.segment_id += 1;
    }
}

pub(crate) struct TrajectoryTracker {
    tracks: [ActorTrack; 3],
}

impl Default for TrajectoryTracker {
    fn default() -> Self {
        Self {
            tracks: std::array::from_fn(|_| ActorTrack::default()),
        }
    }
}

impl TrajectoryTracker {
    pub(crate) fn observe(
        &mut self,
        actor: Actor,
        timestamp_ms: i64,
        map_x: f64,
        map_y: f64,
        confidence: f64,
    ) {
        self.tracks[actor.index()].observe(TrackPoint {
            timestamp_ms,
            map_x,
            map_y,
            confidence,
            actor: actor.as_str().into(),
            segment_id: 0,
        });
    }

    #[cfg(test)]
    pub(crate) fn proximity_actor(
        &self,
        timestamp_ms: i64,
        map_x: f64,
        map_y: f64,
    ) -> Option<Actor> {
        let point = TrackPoint {
            timestamp_ms,
            map_x,
            map_y,
            ..Default::default()
        };
        let mut candidates = [Actor::Teammate1, Actor::Teammate2]
            .into_iter()
            .filter(|actor| {
                self.tracks[actor.index()]
                    .last
                    .as_ref()
                    .is_some_and(|last| reachable(last, &point))
            });
        let actor = candidates.next()?;
        candidates.next().is_none().then_some(actor)
    }

    pub(crate) fn rollback_death(&mut self, death_at: i64) {
        self.tracks[0].rollback_death(death_at);
    }

    pub(crate) fn respawn(&mut self) {
        self.tracks[0].respawn();
    }

    pub(crate) fn points(&self) -> Vec<TrackPoint> {
        let mut points = self
            .tracks
            .iter()
            .flat_map(|track| track.points.iter().cloned())
            .collect::<Vec<_>>();
        points.sort_by(|a, b| {
            a.timestamp_ms
                .cmp(&b.timestamp_ms)
                .then_with(|| a.actor.cmp(&b.actor))
                .then_with(|| a.segment_id.cmp(&b.segment_id))
        });
        points
    }

    #[cfg(test)]
    pub(crate) fn points_for(&self, actor: Actor) -> &[TrackPoint] {
        &self.tracks[actor.index()].points
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observe(tracker: &mut TrajectoryTracker, actor: Actor, t: i64, x: f64) {
        tracker.observe(actor, t, x, 100., 0.9);
    }

    #[test]
    fn death_rolls_back_unreachable_tail_from_previous_two_seconds() {
        let mut tracker = TrajectoryTracker::default();
        observe(&mut tracker, Actor::SelfPlayer, 0, 100.);
        observe(&mut tracker, Actor::SelfPlayer, 1000, 110.);
        for (t, x) in [(1100, 900.), (1200, 910.), (1300, 920.)] {
            observe(&mut tracker, Actor::SelfPlayer, t, x);
        }
        assert_eq!(tracker.points_for(Actor::SelfPlayer).len(), 5);
        tracker.rollback_death(3000);
        let points = tracker.points_for(Actor::SelfPlayer);
        assert_eq!(points.len(), 2);
        assert_eq!(points.last().unwrap().map_x, 110.);
        assert!(points.iter().all(|point| point.segment_id == 0));
    }

    #[test]
    fn rapid_teammate_switches_keep_identity_and_break_long_gap_segments() {
        let mut tracker = TrajectoryTracker::default();
        for (t, actor, x) in [
            (0, Actor::Teammate1, 100.),
            (1000, Actor::Teammate2, 500.),
            (2000, Actor::Teammate1, 110.),
            (3000, Actor::Teammate2, 510.),
            (15000, Actor::Teammate1, 120.),
            (17000, Actor::Teammate1, 130.),
            (19000, Actor::Teammate1, 140.),
        ] {
            observe(&mut tracker, actor, t, x);
        }
        let first = tracker.points_for(Actor::Teammate1);
        assert_eq!(first.len(), 5);
        assert_eq!(first.iter().filter(|p| p.segment_id == 0).count(), 2);
        assert_eq!(first.iter().filter(|p| p.segment_id == 1).count(), 3);
        assert!(first.iter().all(|p| p.actor == "teammate_1"));
        assert_eq!(tracker.points_for(Actor::Teammate2).len(), 2);
        assert!(
            tracker
                .points_for(Actor::Teammate2)
                .iter()
                .all(|p| p.actor == "teammate_2" && p.segment_id == 0)
        );
    }

    #[test]
    fn isolated_jumps_are_rejected_but_three_frame_relocation_is_accepted() {
        let mut isolated = TrajectoryTracker::default();
        for (t, x) in [
            (0, 100.),
            (1000, 110.),
            (2000, 800.),
            (3000, 810.),
            (4000, 120.),
        ] {
            observe(&mut isolated, Actor::SelfPlayer, t, x);
        }
        assert_eq!(isolated.points_for(Actor::SelfPlayer).len(), 3);
        assert!(
            isolated
                .points_for(Actor::SelfPlayer)
                .iter()
                .all(|point| point.map_x < 200.)
        );

        let mut relocated = TrajectoryTracker::default();
        for (t, x) in [(0, 100.), (1000, 800.), (2000, 810.), (3000, 820.)] {
            observe(&mut relocated, Actor::SelfPlayer, t, x);
        }
        let points = relocated.points_for(Actor::SelfPlayer);
        assert_eq!(points.len(), 4);
        assert_eq!(points.last().unwrap().segment_id, 1);
        assert_eq!(points.iter().filter(|p| p.segment_id == 1).count(), 3);
    }

    #[test]
    fn proximity_fallback_requires_one_exclusive_teammate() {
        let mut tracker = TrajectoryTracker::default();
        observe(&mut tracker, Actor::Teammate1, 0, 100.);
        observe(&mut tracker, Actor::Teammate2, 0, 500.);
        assert_eq!(
            tracker.proximity_actor(1000, 110., 100.),
            Some(Actor::Teammate1)
        );
        assert_eq!(tracker.proximity_actor(1000, 300., 100.), None);
    }

    #[test]
    fn respawn_starts_a_new_self_segment_without_a_ruler_line() {
        let mut tracker = TrajectoryTracker::default();
        observe(&mut tracker, Actor::SelfPlayer, 0, 100.);
        observe(&mut tracker, Actor::SelfPlayer, 1000, 110.);
        tracker.respawn();
        observe(&mut tracker, Actor::SelfPlayer, 20000, 120.);
        let points = tracker.points_for(Actor::SelfPlayer);
        assert_eq!(points.len(), 3);
        assert_eq!(points.last().unwrap().segment_id, 1);
        assert_eq!(points.last().unwrap().actor, "self");
    }
}
