//! Confirm each counter independently so ongoing damage cannot mask a kill.
use crate::{
    geometry::{FrameGeometry, unstretch_roi_rgb},
    layout,
    summary_ocr::OcrBackend,
};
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
    damage_seen_ms: Option<i64>,
    damage_jump: Option<(i64, i64, u8)>,
    damage_drop: Option<(i64, i64, u8)>,
    pending: [Option<(i64, i64)>; 3],
}
pub fn read(img: &RgbImage, ocr: &dyn OcrBackend) -> Option<[i64; 3]> {
    let (x, y, w, h) = layout::bounds(img.width(), img.height(), [0.72, 0.02, 0.27, 0.12])?;
    let strip = imageops::crop_imm(img, x, y, w, h).to_image();
    read_strip(strip, img.width(), img.height(), ocr)
}

pub fn read_with_geometry(
    img: &RgbImage,
    ocr: &dyn OcrBackend,
    geometry: FrameGeometry,
) -> Option<[i64; 3]> {
    if geometry.horizontal_stretch_factor == 1.0 {
        return read(img, ocr);
    }
    let (x, y, w, h) = layout::bounds_with_geometry(geometry, [0.72, 0.02, 0.27, 0.12])?;
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        (x, y, w, h),
        geometry.horizontal_stretch_factor,
    );
    read_strip(
        RgbImage::from_raw(width, height, pixels)?,
        img.width(),
        img.height(),
        ocr,
    )
}

fn read_strip(
    strip: RgbImage,
    source_width: u32,
    source_height: u32,
    ocr: &dyn OcrBackend,
) -> Option<[i64; 3]> {
    // Ranked HUD at 1080p. Damage has a separate outlined plate even
    // when the skull/handshake/participation strip is entirely hidden.
    if source_width * 9 == source_height * 16 && source_height >= 720 {
        let roi = imageops::resize(&strip, 519, 129, imageops::Triangle);
        let gray = imageops::grayscale(&roi);
        let bright = |x, y| gray.get_pixel(x, y)[0] > 190;
        let border = |y| {
            (320..370)
                .filter(|&x| gray.get_pixel(x, y)[0] > 165)
                .count()
                > 40
        };
        if (67..=70).any(border) && (94..=97).any(border) && !border(73) {
            let digits = |left: u32, right: u32, top: u32, height: u32| {
                let mask =
                    image::GrayImage::from_fn((right - left) * 4 + 24, height * 4 + 24, |x, y| {
                        let ink = x >= 12
                            && y >= 12
                            && x < 12 + (right - left) * 4
                            && y < 12 + height * 4
                            && bright(left + (x - 12) / 4, top + (y - 12) / 4);
                        image::Luma([if ink { 0 } else { 255 }])
                    });
                ocr.read(&mask)
                    .ok()?
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .map(i64::from)
            };
            // The left bevel moves by ~6px for each extra digit.
            let bevel = (272..306)
                .find(|&x| gray.get_pixel(x, 92)[0] > 165 && gray.get_pixel(x + 4, 92)[0] < 165);
            {
                let edge = bevel?;
                let d = digits(edge + 51, 373, 74, 17).filter(|v| (1..=9999).contains(v))?;
                let full = (217..252)
                    .filter(|&x| bright(x, 73) && bright(x, 91))
                    .count()
                    > 21;
                let (k, a) = if full {
                    (
                        digits(114, 132, 73, 20).filter(|v| *v <= 9).unwrap_or(-1),
                        digits(178, 196, 73, 20).filter(|v| *v <= 9).unwrap_or(-1),
                    )
                } else {
                    (0, 0)
                };
                return Some([k, a, d]);
            }
        }
    }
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
        // Participation is displayed between assists and damage.
        if let [k @ 0..=60, a @ 0..=60, 0..=60, d @ 0..=30000] = values[..]
            && (0.45..0.75).contains(&(row.y + row.h / 2.))
        {
            return Some([k, a, d]);
        }
        if let [k @ 0..=60, a @ 0..=60, d @ 0..=9999] = values[..]
            && (0.45..0.75).contains(&(row.y + row.h / 2.))
            && (source_height < 720 || row.x < 0.55 && row.x + row.w <= 0.78)
        {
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
            self.damage_jump = None;
            self.damage_drop = None;
            return events;
        };
        for i in [2, 0, 1] {
            let v = values[i];
            if i == 2
                && let Some(old) = self.damage()
            {
                if (1..old).contains(&v) && old - v > 450 {
                    self.pending[i] = None;
                    self.damage_jump = None;
                    let streak = match self.damage_drop {
                        Some((prev, last, n)) if prev == v && (1..=2500).contains(&(t - last)) => {
                            n + 1
                        }
                        _ => 1,
                    };
                    self.damage_drop = Some((v, t, streak));
                    if streak >= 3 {
                        self.confirmed[i] = Some(v);
                        self.damage_seen_ms = Some(t);
                        self.damage_drop = None;
                    }
                    continue;
                }
                self.damage_drop = None;
                if old == v {
                    self.damage_seen_ms = Some(t);
                    self.damage_jump = None;
                } else if let Some(at) = self.damage_seen_ms {
                    let dt = (t - at).clamp(0, 60000) / 1000;
                    if v - old > (600 * dt).max(450) {
                        self.pending[i] = None;
                        let streak = match self.damage_jump {
                            Some((prev, last, n))
                                if prev == v && (1..=2500).contains(&(t - last)) =>
                            {
                                n + 1
                            }
                            _ => 1,
                        };
                        self.damage_jump = Some((v, t, streak));
                        if streak >= 3 {
                            self.confirmed[i] = Some(v);
                            self.damage_seen_ms = Some(t);
                            self.damage_jump = None;
                        }
                        continue;
                    }
                }
                self.damage_jump = None;
            }
            // A single bad digit must not synthesize a whole squad of events.
            if i < 2 && self.confirmed[i].is_some_and(|old| v - old > 3) {
                self.pending[i] = None;
                continue;
            }
            if v < 0 || self.confirmed[i].is_some_and(|old| old >= v) {
                self.pending[i] = None;
                continue;
            }
            if let Some((prev, at)) = self.pending[i]
                && prev == v
                && (1..=2500).contains(&(t - at))
            {
                self.pending[i] = None;
                if i == 2 {
                    self.damage_seen_ms = Some(t);
                }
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

#[test]
fn participation_is_not_damage() {
    struct Row;
    impl OcrBackend for Row {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok("1 2 3 271".into())
        }
    }
    assert_eq!(read(&RgbImage::new(640, 360), &Row), Some([1, 2, 271]));
}

#[test]
fn repeated_ocr_spike_cannot_create_eight_assists() {
    let mut tracker = HudCounterTracker::default();
    for (t, row) in [[0, 0, 90], [0, 0, 90], [7, 8, 100], [7, 8, 100]]
        .into_iter()
        .enumerate()
    {
        assert!(tracker.update(t as i64 * 1000, Some(row), false).is_empty());
    }
    assert_eq!(tracker.elims(), Some(0));
    assert_eq!(tracker.damage(), Some(100));
}

#[test]
fn repeated_damage_digit_error_does_not_poison_later_reads() {
    let mut h = HudCounterTracker::default();
    for (i, d) in [568, 568, 7568, 7568, 601, 601].into_iter().enumerate() {
        h.update(i as i64 * 1000, Some([0, 0, d]), false);
    }
    assert_eq!(h.damage(), Some(601));
}

#[test]
fn damage_spike_needs_three_consecutive_ticks() {
    let mut h = HudCounterTracker::default();
    for (i, d) in [3398, 3398, 6495, 6495, 3398, 3398].into_iter().enumerate() {
        h.update(i as i64 * 1000, Some([0, 0, d]), false);
    }
    assert_eq!(h.damage(), Some(3398));
    for t in 6..=7 {
        h.update(t * 1000, Some([0, 0, 5403]), false);
    }
    h.update(8000, Some([0, 0, 3398]), false);
    assert_eq!(h.damage(), Some(3398));
    for t in 9..=10 {
        h.update(t * 1000, Some([0, 0, 5403]), false);
    }
    h.update(11000, Some([0, 0, 5403]), false);
    assert_eq!(h.damage(), Some(5403));
    for t in 12..=14 {
        h.update(t * 1000, Some([0, 0, 4001]), false);
    }
    assert_eq!(h.damage(), Some(4001));
}
