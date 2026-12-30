use apex_events::{derive::is_counted, models::Event};
use apex_store::{CombatEvent, TrackPoint};

/// Input fixes must be strictly increasing. Only use fixes within window_ms
/// on each side, so long tracking gaps never create fictitious crossings.
pub fn position(points: &[TrackPoint], t: i64, window_ms: u64) -> Option<(f64, f64)> {
    let personal: Vec<_> = points.iter().filter(|p| p.actor == "self").collect();
    let i = personal.partition_point(|p| p.timestamp_ms < t);
    let nearby = |p: &&&TrackPoint| p.timestamp_ms.abs_diff(t) <= window_ms;
    let left = personal[..i].last().filter(nearby);
    let right = personal.get(i).filter(nearby);
    match (left, right) {
        (Some(a), Some(b)) if a.segment_id == b.segment_id => {
            let u =
                t.abs_diff(a.timestamp_ms) as f64 / b.timestamp_ms.abs_diff(a.timestamp_ms) as f64;
            Some((
                a.map_x + (b.map_x - a.map_x) * u,
                a.map_y + (b.map_y - a.map_y) * u,
            ))
        }
        (Some(a), Some(b)) => {
            let p = if t.abs_diff(a.timestamp_ms) <= t.abs_diff(b.timestamp_ms) {
                a
            } else {
                b
            };
            Some((p.map_x, p.map_y))
        }
        (Some(p), None) | (None, Some(p)) => Some((p.map_x, p.map_y)),
        _ => None,
    }
}
pub fn align(events: &[Event], points: &[TrackPoint], window_ms: u64) -> Vec<CombatEvent> {
    events
        .iter()
        .filter(|e| !e.deleted)
        .map(|e| {
            let timestamp_ms = (e.t * 1000.).round() as i64;
            let (map_x, map_y) = position(points, timestamp_ms, window_ms).unzip();
            CombatEvent {
                id: e.id.clone(),
                timestamp_ms,
                kind: e.kind.clone(),
                map_x,
                map_y,
                confidence: e.score.clamp(0., 1.),
                counted: is_counted(e),
                label: None,
            }
        })
        .collect()
}
#[test]
fn sparse() {
    let p = [0, 10].map(|t| TrackPoint {
        timestamp_ms: t,
        map_x: t as f64,
        map_y: 2. * t as f64,
        ..Default::default()
    });
    assert_eq!(position(&p, 4, 6), Some((4., 8.)));
    assert_eq!(position(&p, 4, 4), Some((0., 0.)));
    assert_eq!(position(&p, 6, 4), Some((10., 20.)));
    assert_eq!(position(&p, 5, 4), None);
    assert_eq!(position(&p, 10, 0), Some((10., 20.)));
}
