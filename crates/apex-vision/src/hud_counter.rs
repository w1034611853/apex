//! Confirm each counter independently so ongoing damage cannot mask a kill.
use crate::{layout, summary_ocr::OcrBackend};
use image::{RgbImage, imageops};
#[derive(Debug, Clone)]
pub struct HudDeltaEvent {
    pub timestamp_ms: i64,
    pub kind: &'static str,
    pub new_total: i64,
    pub damage: Option<i64>,
}
#[derive(Default)]
pub struct HudCounterTracker {
    confirmed: [Option<i64>; 3],
    pending: [Option<(i64, i64)>; 3],
}
pub fn read(img: &RgbImage, ocr: &dyn OcrBackend) -> Option<[i64; 3]> {
    let (x, y, w, h) = layout::bounds(img.width(), img.height(), [0.72, 0.02, 0.27, 0.12])?;
    let strip = imageops::crop_imm(img, x, y, w, h).to_image();
    let mut boxes = ocr.recognize_boxes(&strip).ok()?;
    boxes.sort_by(|a, b| a.x.total_cmp(&b.x));
    // Reject ambiguous rows (e.g. remaining squads and player counts).
    for row in &boxes {
        let values: Vec<_> = boxes
            .iter()
            .filter(|b| (b.y + b.h / 2. - row.y - row.h / 2.).abs() < 0.10)
            .flat_map(|b| b.text.split_whitespace())
            .filter_map(|v| v.replace(',', "").parse::<u32>().ok().map(i64::from))
            .collect();
        if let [k @ 0..=60, a @ 0..=60, d @ 0..=30000] = values[..] {
            return Some([k, a, d]);
        }
    }
    None
}
impl HudCounterTracker {
    pub fn elims(&self) -> Option<i64> {
        self.confirmed[0]
    }
    pub fn damage(&self) -> Option<i64> {
        self.confirmed[2]
    }
    pub fn update(
        &mut self,
        t: i64,
        sample: Option<[i64; 3]>,
        spectating: bool,
    ) -> Vec<HudDeltaEvent> {
        let mut events = vec![];
        let Some(values) = sample.filter(|_| !spectating) else {
            self.pending = [None; 3];
            return events;
        };
        for i in [2, 0, 1] {
            let v = values[i];
            if v < 0 || self.confirmed[i].is_some_and(|old| old >= v) {
                self.pending[i] = None;
                continue;
            }
            if let Some((prev, at)) = self.pending[i]
                && prev == v
                && (1..=2500).contains(&(t - at))
            {
                self.pending[i] = None;
                if let Some(old) = self.confirmed[i].replace(v)
                    && i < 2
                {
                    for new_total in old + 1..=v {
                        events.push(HudDeltaEvent {
                            timestamp_ms: at,
                            kind: ["elim", "assist"][i],
                            new_total,
                            damage: self.damage(),
                        });
                    }
                }
            } else {
                self.pending[i] = Some((v, t))
            }
        }
        events
    }
}
#[test]
fn confirmation() {
    let mut h = HudCounterTracker::default();
    for (i, k) in [0, 0, 9, 0, 1, 1, 1].into_iter().enumerate() {
        assert!(
            h.update(i as i64 * 1000, Some([k, 0, 400]), i == 5)
                .is_empty()
        );
    }
    let e = h.update(7000, Some([1, 1, 500]), false);
    assert_eq!((e.len(), e[0].timestamp_ms, e[0].kind), (1, 6000, "elim"));
    assert_eq!(h.update(8000, Some([0, 1, 500]), false)[0].kind, "assist");
    for t in [9000, 10000] {
        assert!(h.update(t, Some([0, 0, 100]), false).is_empty())
    }
    assert_eq!(h.damage(), Some(500));
}
