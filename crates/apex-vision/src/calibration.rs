use crate::{
    minimap::Fix,
    ring::{self, Point, Ring},
};
use image::RgbImage;
use serde::{Deserialize, Serialize};

pub const MAX_RING_ROUNDS: usize = 6;
pub const DEFAULT_RING_RADIUS_RANGES: [[f64; 2]; MAX_RING_ROUNDS] = [
    [180., 650.],
    [130., 280.],
    [75., 175.],
    [40., 105.],
    [18., 60.],
    [5., 32.],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RingSource {
    FullMap,
    MinimapArc,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CalibratedZone {
    pub round: usize,
    pub discovered_at_ms: i64,
    pub center_x: f64,
    pub center_y: f64,
    pub radius: f64,
    pub confidence: f64,
    pub source: RingSource,
    pub closing_started_at_ms: Option<i64>,
    pub closed_at_ms: Option<i64>,
}

#[derive(Default)]
struct ArcBucket {
    frames: usize,
    points: Vec<Point>,
    first_seen_ms: Option<i64>,
}

pub struct RingCalibrator {
    map_size: f64,
    radius_ranges: [[f64; 2]; MAX_RING_ROUNDS],
    zones: Vec<CalibratedZone>,
    arcs: Vec<ArcBucket>,
    pending: ArcBucket,
}

impl Default for RingCalibrator {
    fn default() -> Self {
        Self::new(1000., DEFAULT_RING_RADIUS_RANGES)
    }
}

impl RingCalibrator {
    pub fn new(map_size: f64, radius_ranges: [[f64; 2]; MAX_RING_ROUNDS]) -> Self {
        let scale = map_size / 1000.;
        Self {
            map_size,
            radius_ranges: radius_ranges.map(|range| [range[0] * scale, range[1] * scale]),
            zones: Vec::new(),
            arcs: (0..MAX_RING_ROUNDS).map(|_| ArcBucket::default()).collect(),
            pending: ArcBucket::default(),
        }
    }

    pub fn zones(&self) -> &[CalibratedZone] {
        &self.zones
    }

    pub fn observe_full_map(&mut self, ring: Ring, timestamp_ms: i64) -> Option<usize> {
        if ring.confidence < 0.08 {
            return None;
        }
        let round = self.round_for(ring)?;
        let candidate = CalibratedZone {
            round: round + 1,
            discovered_at_ms: timestamp_ms,
            center_x: ring.cx,
            center_y: ring.cy,
            radius: ring.radius,
            confidence: ring.confidence.clamp(0., 1.),
            source: RingSource::FullMap,
            closing_started_at_ms: None,
            closed_at_ms: None,
        };
        self.insert(candidate, true)
    }

    /// Project minimap pixels using the terrain tracker's player fix and the
    /// minimap's known viewport width in map-pack coordinates.
    pub fn observe_minimap(
        &mut self,
        img: &RgbImage,
        fix: Fix,
        viewport_width: f64,
        timestamp_ms: i64,
    ) -> Option<usize> {
        if img.width() < 16 || img.height() < 16 || viewport_width <= 0. {
            return None;
        }
        let scale = viewport_width / img.width() as f64;
        let left = fix.x as f64 - viewport_width / 2.;
        let top = fix.y as f64 - viewport_width / 2.;
        let groups = ring::classified_points(img);
        let mut fallback = None;
        let mut unassigned = None;
        for group in groups {
            let points: Vec<_> = group
                .into_iter()
                .map(|(x, y)| (left + x * scale, top + y * scale))
                .collect();
            if unassigned.is_none() && points.len() >= 12 {
                unassigned = Some(points.clone());
            }
            if let Some(candidate) = ring::fit_robust_points(
                &points,
                (self.map_size * 0.004, self.map_size * 0.65),
                0.025,
            ) {
                return self.accumulate_arc(points, candidate, timestamp_ms);
            }
            if fallback.is_none()
                && let Some(candidate) = ring::fit_robust_points(
                    &points,
                    (self.map_size * 0.004, self.map_size * 0.65),
                    0.,
                )
            {
                fallback = Some((points, candidate));
            }
        }
        if let Some((points, candidate)) = fallback {
            return self.accumulate_arc(points, candidate, timestamp_ms);
        }
        self.accumulate_unassigned(unassigned?, timestamp_ms)
    }

    fn accumulate_unassigned(&mut self, points: Vec<Point>, timestamp_ms: i64) -> Option<usize> {
        if self.pending.frames == 0 {
            self.pending.first_seen_ms = Some(timestamp_ms);
        }
        self.pending.frames += 1;
        self.pending.points.extend(points);
        if self.pending.frames < 3 || self.pending.points.len() < 24 {
            return None;
        }
        let candidate = ring::fit_robust_points(
            &self.pending.points,
            (self.map_size * 0.004, self.radius_ranges[0][1]),
            0.01,
        );
        let candidate = candidate?;
        if candidate.confidence < 0.18 {
            return None;
        }
        let round = self.round_for(candidate)?;
        self.arcs[round].frames = self.pending.frames;
        self.arcs[round].points = std::mem::take(&mut self.pending.points);
        self.arcs[round].first_seen_ms = self.pending.first_seen_ms;
        self.pending.frames = 0;
        self.pending.first_seen_ms = None;
        self.fit_arc(round, timestamp_ms)
    }

    fn accumulate_arc(
        &mut self,
        projected: Vec<Point>,
        candidate: Ring,
        timestamp_ms: i64,
    ) -> Option<usize> {
        if self.zones.is_empty() {
            return self.accumulate_unassigned(projected, timestamp_ms);
        }
        if let Some(previous) = self
            .zones
            .last()
            .filter(|zone| zone.source == RingSource::MinimapArc && zone.confidence < 0.3)
        {
            let round = previous.round - 1;
            let prior = Ring {
                cx: previous.center_x,
                cy: previous.center_y,
                radius: previous.radius,
                confidence: previous.confidence,
            };
            let tolerance = (previous.radius * 0.2).max(8.);
            let inliers: Vec<_> = projected
                .into_iter()
                .filter(|&point| ring_distance(point, prior) <= tolerance)
                .collect();
            if inliers.len() < 6 {
                return None;
            }
            let bucket = &mut self.arcs[round];
            bucket.frames += 1;
            bucket.points.extend(inliers);
            return self.fit_arc(round, timestamp_ms);
        }
        let Some(round) = self.round_for(candidate) else {
            return self.accumulate_unassigned(projected, timestamp_ms);
        };
        let tolerance = (self.radius_ranges[round][1] * 0.025).max(2.);
        let inliers: Vec<_> = projected
            .into_iter()
            .filter(|&point| ring_distance(point, candidate) <= tolerance)
            .collect();
        if inliers.len() < 6 {
            return None;
        }
        let bucket = &mut self.arcs[round];
        if bucket.frames == 0 {
            bucket.first_seen_ms = Some(timestamp_ms);
        }
        bucket.frames += 1;
        bucket.points.extend(inliers);
        self.fit_arc(round, timestamp_ms)
    }

    fn fit_arc(&mut self, round: usize, timestamp_ms: i64) -> Option<usize> {
        let bucket = &mut self.arcs[round];
        if bucket.frames < 3 || bucket.points.len() < 24 {
            return None;
        }
        if bucket.points.len() > 12000 {
            bucket.points = bucket.points.iter().step_by(2).copied().collect();
        }
        let fitted = ring::fit_robust_points(
            &bucket.points,
            (self.radius_ranges[round][0], self.radius_ranges[round][1]),
            0.02,
        )?;
        let previous = self.zones.iter().find(|zone| zone.round == round + 1);
        let zone = CalibratedZone {
            round: round + 1,
            discovered_at_ms: previous.map_or_else(
                || bucket.first_seen_ms.unwrap_or(timestamp_ms),
                |zone| zone.discovered_at_ms.min(timestamp_ms),
            ),
            center_x: fitted.cx,
            center_y: fitted.cy,
            radius: fitted.radius,
            confidence: (fitted.confidence * 0.85).clamp(0., 1.),
            source: RingSource::MinimapArc,
            closing_started_at_ms: previous.and_then(|zone| zone.closing_started_at_ms),
            closed_at_ms: previous.and_then(|zone| zone.closed_at_ms),
        };
        self.insert(zone, false)
    }

    fn round_for(&self, ring: Ring) -> Option<usize> {
        if let Some(zone) = self.zones.iter().find(|zone| {
            let ratio = ring.radius / zone.radius;
            (0.84..=1.16).contains(&ratio)
        }) {
            return Some(zone.round - 1);
        }
        if let Some(last) = self.zones.last()
            && ring.radius < last.radius * 0.88
            && last.round < MAX_RING_ROUNDS
        {
            return Some(last.round);
        }
        if self.zones.is_empty() {
            return self
                .radius_ranges
                .iter()
                .position(|range| ring.radius >= range[0] && ring.radius <= range[1]);
        }
        None
    }

    fn insert(&mut self, mut candidate: CalibratedZone, authoritative: bool) -> Option<usize> {
        let index = candidate.round.checked_sub(1)?;
        if index >= MAX_RING_ROUNDS || !self.valid(&candidate) {
            return None;
        }
        if let Some(position) = self
            .zones
            .iter()
            .position(|zone| zone.round == candidate.round)
        {
            let previous = &self.zones[position];
            candidate.discovered_at_ms = candidate.discovered_at_ms.min(previous.discovered_at_ms);
            candidate.closing_started_at_ms = candidate
                .closing_started_at_ms
                .or(previous.closing_started_at_ms);
            candidate.closed_at_ms = candidate.closed_at_ms.or(previous.closed_at_ms);
            if previous.source == RingSource::FullMap && !authoritative {
                return Some(index);
            }
            if authoritative
                && previous.source == RingSource::FullMap
                && candidate.confidence + 0.04 < previous.confidence
            {
                return Some(index);
            }
            self.zones[position] = candidate;
        } else if self.zones.is_empty()
            || self
                .zones
                .last()
                .is_some_and(|zone| zone.round + 1 == candidate.round)
        {
            self.zones.push(candidate);
        } else {
            return None;
        }
        Some(index)
    }

    fn valid(&self, candidate: &CalibratedZone) -> bool {
        let index = candidate.round - 1;
        let range = self.radius_ranges[index];
        if !candidate.center_x.is_finite()
            || !candidate.center_y.is_finite()
            || !(range[0]..=range[1]).contains(&candidate.radius)
            || candidate.center_x < 0.
            || candidate.center_y < 0.
            || candidate.center_x > self.map_size
            || candidate.center_y > self.map_size
        {
            return false;
        }
        let contains = |outer: &CalibratedZone| {
            let distance =
                (outer.center_x - candidate.center_x).hypot(outer.center_y - candidate.center_y);
            distance + candidate.radius <= outer.radius + (outer.radius * 0.02).max(2.)
        };
        if self
            .zones
            .iter()
            .find(|zone| zone.round + 1 == candidate.round)
            .is_some_and(|zone| !contains(zone))
        {
            return false;
        }
        if let Some(next) = self
            .zones
            .iter()
            .find(|zone| zone.round == candidate.round + 1)
        {
            let distance =
                (next.center_x - candidate.center_x).hypot(next.center_y - candidate.center_y);
            if distance + next.radius > candidate.radius + (candidate.radius * 0.02).max(2.) {
                return false;
            }
        }
        true
    }
}

fn ring_distance(point: Point, ring: Ring) -> f64 {
    ((point.0 - ring.cx).hypot(point.1 - ring.cy) - ring.radius).abs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn ring(_round: usize, cx: f64, cy: f64, radius: f64) -> Ring {
        Ring {
            cx,
            cy,
            radius,
            confidence: 0.9,
        }
    }

    #[test]
    fn full_map_updates_are_nested_and_wild_circles_are_rejected() {
        let mut calibrator = RingCalibrator::default();
        assert_eq!(
            calibrator.observe_full_map(ring(1, 500., 500., 320.), 1000),
            Some(0)
        );
        assert_eq!(
            calibrator.observe_full_map(ring(2, 515., 490., 190.), 2000),
            Some(1)
        );
        assert_eq!(
            calibrator.observe_full_map(ring(3, 900., 900., 120.), 3000),
            None
        );
        assert_eq!(
            calibrator.observe_full_map(ring(4, 510., 500., 900.), 4000),
            None
        );
        assert_eq!(calibrator.zones().len(), 2);
    }

    #[test]
    fn late_recording_keeps_absolute_round_and_nested_refinement() {
        let mut calibrator = RingCalibrator::default();
        assert_eq!(
            calibrator.observe_full_map(ring(4, 500., 500., 60.), 4000),
            Some(3)
        );
        assert_eq!(calibrator.zones()[0].round, 4);
        assert_eq!(
            calibrator.observe_full_map(ring(5, 505., 500., 25.), 5000),
            Some(4)
        );
        assert_eq!(calibrator.zones().len(), 2);
    }

    #[test]
    fn full_map_replaces_lower_confidence_minimap_arc() {
        let mut calibrator = RingCalibrator::default();
        let exact = ring(1, 500., 500., 300.);
        calibrator.observe_full_map(exact, 1000);
        let points: Vec<_> = (0..60)
            .map(|i| {
                let angle = i as f64 * 0.02;
                (500. + 300. * angle.cos(), 500. + 300. * angle.sin())
            })
            .collect();
        for frame in 0..3 {
            calibrator.accumulate_arc(points.clone(), exact, 2000 + frame);
        }
        assert_eq!(calibrator.zones()[0].source, RingSource::FullMap);
        assert_eq!(calibrator.zones()[0].discovered_at_ms, 1000);
    }

    #[test]
    fn minimap_arcs_accumulate_across_frames_without_single_arc_divergence() {
        let mut calibrator = RingCalibrator::default();
        let exact = ring(1, 500., 500., 300.);
        for frame in 0..5 {
            let points: Vec<_> = (0..48)
                .map(|i| {
                    let angle = frame as f64 * 0.42 + i as f64 * 0.009;
                    (
                        exact.cx + exact.radius * angle.cos(),
                        exact.cy + exact.radius * angle.sin(),
                    )
                })
                .collect();
            calibrator.accumulate_arc(points, exact, frame * 1000);
        }
        let zone = &calibrator.zones()[0];
        assert_eq!(zone.source, RingSource::MinimapArc);
        assert!((zone.center_x - exact.cx).abs() < 0.1, "{zone:?}");
        assert!((zone.center_y - exact.cy).abs() < 0.1, "{zone:?}");
        assert!((zone.radius - exact.radius).abs() < 0.1, "{zone:?}");
    }

    #[test]
    fn minimap_projection_uses_player_fix_and_viewport_scale() {
        let mut calibrator = RingCalibrator::default();
        let mut images = Vec::new();
        for frame in 0..8 {
            let image = RgbImage::from_fn(96, 96, |x, y| {
                let angle = (y as f64 - 48.).atan2(x as f64 - 48.);
                let in_arc =
                    angle > frame as f64 * 0.45 - 1.2 && angle < frame as f64 * 0.45 - 0.75;
                if in_arc && ((x as f64 - 48.).hypot(y as f64 - 48.) - 36.).abs() < 1. {
                    Rgb([240, 240, 235])
                } else {
                    Rgb([20, 30, 35])
                }
            });
            images.push(image);
        }
        for (frame, image) in images.iter().enumerate() {
            calibrator.observe_minimap(
                image,
                Fix {
                    x: 512.,
                    y: 512.,
                    confidence: 0.9,
                },
                640.,
                frame as i64 * 1000,
            );
        }
        let zone = &calibrator.zones()[0];
        assert_eq!(zone.source, RingSource::MinimapArc);
        assert!((zone.center_x - 512.).abs() < 5., "{zone:?}");
        assert!((zone.center_y - 512.).abs() < 5., "{zone:?}");
        assert!((zone.radius - 240.).abs() < 1.5, "{zone:?}");
        assert_eq!(zone.discovered_at_ms, 0);
    }
}
