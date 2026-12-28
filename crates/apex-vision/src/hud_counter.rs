//! Confirm each counter independently so ongoing damage cannot mask a kill.
use crate::{
    geometry::{FrameGeometry, unstretch_roi_rgb},
    layout,
    summary_ocr::OcrBackend,
};
use image::{GrayImage, RgbImage, imageops};
#[derive(Debug, Clone)]
pub struct HudDeltaEvent {
    pub timestamp_ms: i64,
    pub kind: &'static str,
    pub new_total: i64,
    pub damage: Option<i64>,
}
#[derive(Default)]
pub struct HudCounterTracker {
    confirmed: [Option<i64>; 4],
    damage_seen_ms: Option<i64>,
    damage_jump: Option<(i64, i64, u8)>,
    pending: [Option<(i64, i64)>; 4],
}
pub fn read(img: &RgbImage, ocr: &dyn OcrBackend) -> Option<[i64; 4]> {
    let (x, y, w, h) = layout::bounds(img.width(), img.height(), [0.72, 0.02, 0.27, 0.12])?;
    let strip = imageops::crop_imm(img, x, y, w, h).to_image();
    read_strip(strip, img.width(), img.height(), ocr)
}

pub fn read_with_geometry(
    img: &RgbImage,
    ocr: &dyn OcrBackend,
    geometry: FrameGeometry,
) -> Option<[i64; 4]> {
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

fn ranked_digit(gray: &image::GrayImage, start: u32, width: u32) -> Option<i64> {
    let (top_y, height) = (75, 15);
    let ink = |x, y| gray.get_pixel(x, y)[0] > 190;
    // Sample the four vertical and three horizontal strokes in a
    // normalized ten-column glyph. Each density is on a 0..=9 scale.
    let density = |left: u32, right: u32, top: u32| {
        let mut n = 0;
        for i in left..right {
            for y in top..top + 3 {
                n += i32::from(ink(start + (2 * i + 1) * width / 20, top_y + y));
            }
        }
        3 * n / (right - left) as i32
    };
    let strokes = [
        density(0, 3, height / 5),
        density(7, 10, height / 5),
        density(0, 3, height * 3 / 5),
        density(7, 10, height * 3 / 5),
        density(3, 7, (height - 3) / 2),
        density(3, 7, height - 3),
        density(3, 7, 0),
    ];
    let patterns = [
        [8, 8, 6, 8, 0, 7, 7],
        [0, 9, 0, 9, 4, 4, 8],
        [5, 9, 2, 0, 3, 8, 7],
        [0, 1, 5, 9, 6, 7, 7],
        [1, 6, 6, 8, 2, 1, 4],
        [8, 0, 5, 9, 6, 6, 6],
        [9, 4, 9, 9, 6, 6, 6],
        [0, 5, 0, 0, 5, 3, 6],
        [9, 9, 9, 9, 6, 6, 6],
        [9, 9, 3, 9, 6, 6, 6],
    ];
    let (error, digit) = patterns
        .iter()
        .enumerate()
        .map(|(d, pattern)| {
            (
                pattern
                    .iter()
                    .zip(strokes)
                    .map(|(p, v)| (p - v).pow(2))
                    .sum::<i32>(),
                d as i64,
            )
        })
        .min()?;
    (error < 25 && (width <= height / 2) == (digit == 1)).then_some(digit)
}

// The ranked plate moves with the widths of all four counters. Find ink
// runs first so a moving icon or a clipped digit cannot become a new total.
fn ranked_counters(gray: &image::GrayImage) -> Option<(i64, i64, i64)> {
    let ink = |x, y| gray.get_pixel(x, y)[0] > 190;
    let active = |x| (75..90).filter(|&y| ink(x, y)).count() >= 2;
    let mut values = [None, None];
    let mut x = 80;
    while x < 230 {
        if !active(x) {
            x += 1;
            continue;
        }
        let start = x;
        while x < 230 && active(x) {
            x += 1;
        }
        let width = x - start;
        if !(4..=13).contains(&width) {
            continue;
        }
        let Some(digit) = ranked_digit(gray, start, width) else {
            continue;
        };
        let slot = match start {
            88..=149 => &mut values[0],
            150..=213 => &mut values[1],
            _ => continue,
        };
        *slot = Some(match *slot {
            None => (digit, x),
            Some((first, end)) if start - end <= 5 && (1..=6).contains(&first) => {
                (10 * first + digit, x)
            }
            _ => return None,
        });
    }
    let (kills, k_end) = values[0]?;
    let (assists, a_end) = values[1]?;
    ((48..=78).contains(&(a_end - k_end)) && kills <= 60 && assists <= 60).then(|| {
        (
            kills,
            assists,
            crate::digit_template::participations(gray, a_end).unwrap_or(-1),
        )
    })
}

pub const TAIL_WIDTH: u32 = 519;
pub const TAIL_HEIGHT: u32 = 40;
const TAIL_TOP: u32 = 60;

pub fn tail_roi(geometry: FrameGeometry) -> Option<(u32, u32, u32, u32)> {
    let (x, y, w, h) = layout::bounds_with_geometry(geometry, [0.72, 0.02, 0.27, 0.12])?;
    let top = y + h * TAIL_TOP / 129;
    let bottom = y + h * (TAIL_TOP + TAIL_HEIGHT) / 129;
    Some((x, top, w, bottom.saturating_sub(top)))
}

fn tail_ink(img: &RgbImage) -> GrayImage {
    GrayImage::from_fn(img.width(), img.height(), |x, y| {
        let [r, g, b] = img.get_pixel(x, y).0;
        let luma = ((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29) >> 8) as u8;
        image::Luma([if r.saturating_sub(g.max(b)) > 35 {
            r
        } else {
            luma
        }])
    })
}

pub fn tail_plate(img: &RgbImage, geometry: FrameGeometry) -> Option<GrayImage> {
    let (x, y, w, h) = tail_roi(geometry)?;
    if geometry.horizontal_stretch_factor == 1.0 {
        let strip = imageops::crop_imm(img, x, y, w, h).to_image();
        return Some(tail_ink(&imageops::resize(
            &strip,
            TAIL_WIDTH,
            TAIL_HEIGHT,
            imageops::Triangle,
        )));
    }
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        (x, y, w, h),
        geometry.horizontal_stretch_factor,
    );
    let strip = RgbImage::from_raw(width, height, pixels)?;
    Some(tail_ink(&imageops::resize(
        &strip,
        TAIL_WIDTH,
        TAIL_HEIGHT,
        imageops::Triangle,
    )))
}

pub fn tail_plate_from_roi(img: &RgbImage) -> GrayImage {
    tail_ink(&imageops::resize(
        img,
        TAIL_WIDTH,
        TAIL_HEIGHT,
        imageops::Triangle,
    ))
}

pub fn read_tail(plate: &GrayImage) -> Option<[i64; 4]> {
    if plate.dimensions() != (TAIL_WIDTH, TAIL_HEIGHT) {
        return None;
    }
    let mut gray = GrayImage::new(TAIL_WIDTH, 129);
    imageops::replace(&mut gray, plate, 0, TAIL_TOP as i64);
    let border = |y| {
        (320..370)
            .filter(|&x| gray.get_pixel(x, y)[0] > 110)
            .count()
            > 40
    };
    let lower_border = |y| {
        (320..370)
            .filter(|&x| gray.get_pixel(x, y)[0] > 100)
            .count()
            > 3
    };
    if !(67..=70).any(border) || !(94..=97).any(lower_border) || border(73) {
        return None;
    }
    let bevel = (272..306).find(|&x| {
        let left = gray.get_pixel(x, 92)[0];
        left > 90 && left.saturating_sub(gray.get_pixel(x + 4, 92)[0]) > 25
    })?;
    let damage =
        crate::digit_template::damage_tail(&gray, bevel + 51).filter(|v| (1..=9999).contains(v))?;
    let (kills, assists, participations) = ranked_counters(&gray)?;
    Some([kills, assists, participations, damage])
}

fn read_strip(
    strip: RgbImage,
    source_width: u32,
    source_height: u32,
    ocr: &dyn OcrBackend,
) -> Option<[i64; 4]> {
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
            let damage = bevel
                .and_then(|edge| {
                    crate::digit_template::damage(&gray, edge + 51)
                        .or_else(|| digits(edge + 51, 373, 74, 17))
                })
                .filter(|v| (1..=9999).contains(v));
            if let Some((k, a, p)) = ranked_counters(&gray) {
                return Some([k, a, p, damage.unwrap_or(-1)]);
            }
            let full = (217..252)
                .filter(|&x| bright(x, 73) && bright(x, 91))
                .count()
                > 21;
            let unknown = if full { -1 } else { 0 };
            return Some([unknown, unknown, unknown, damage?]);
        }
    }
    let mut boxes = ocr
        .recognize_layout(&strip, crate::ppocr::OcrLayout::HudStrip)
        .ok()?;
    boxes.sort_by(|a, b| a.x.total_cmp(&b.x));
    // Reject ambiguous rows (e.g. remaining squads and player counts).
    for row in &boxes {
        let values: Vec<_> = boxes
            .iter()
            .filter(|b| (b.y + b.h / 2. - row.y - row.h / 2.).abs() < 0.10)
            .flat_map(|b| b.text.split_whitespace())
            .filter_map(crate::summary_ocr::card_damage)
            .collect();
        // Participation is displayed between assists and damage.
        if let [k @ 0..=60, a @ 0..=60, p @ 0..=60, d @ 0..=30000] = values[..]
            && (0.45..0.75).contains(&(row.y + row.h / 2.))
        {
            return Some([k, a, p, d]);
        }
        if let [k @ 0..=60, a @ 0..=60, d @ 0..=9999] = values[..]
            && (0.45..0.75).contains(&(row.y + row.h / 2.))
            && (source_height < 720 || row.x < 0.55 && row.x + row.w <= 0.78)
        {
            return Some([k, a, 0, d]);
        }
    }
    None
}
impl HudCounterTracker {
    pub fn elims(&self) -> Option<i64> {
        self.confirmed[0]
    }
    pub fn assists(&self) -> Option<i64> {
        self.confirmed[1]
    }
    pub fn participations(&self) -> Option<i64> {
        self.confirmed[2]
    }
    pub fn damage(&self) -> Option<i64> {
        self.confirmed[3]
    }
    pub fn recover_tail(
        &mut self,
        samples: impl IntoIterator<Item = (i64, Option<[i64; 4]>)>,
    ) -> Vec<HudDeltaEvent> {
        let mut events = vec![];
        for (t, sample) in samples {
            let Some(values) = sample else { continue };
            let old = self.confirmed;
            if [0, 1, 3].into_iter().any(|i| {
                values[i] < 0
                    || old[i].is_some_and(|v| values[i] < v || values[i] - v > [2, 2, 2, 450][i])
            }) {
                continue;
            }
            for i in [0, 1, 3] {
                let Some(previous) = old[i] else {
                    self.confirmed[i] = Some(values[i]);
                    continue;
                };
                self.confirmed[i] = Some(values[i]);
                if i < 2 {
                    for new_total in previous + 1..=values[i] {
                        events.push(HudDeltaEvent {
                            timestamp_ms: t,
                            kind: ["elim", "assist"][i],
                            new_total,
                            damage: self.confirmed[3],
                        });
                    }
                }
            }
            // A torn participation glyph must never veto a valid final K/A/D tick.
            self.pending[0] = None;
            self.pending[1] = None;
            self.pending[3] = None;
            self.confirm_participations(t, values[2]);
            self.damage_jump = None;
            self.damage_seen_ms = Some(t);
        }
        events
    }

    fn confirm_participations(&mut self, t: i64, value: i64) {
        if value < 0
            || self
                .participations()
                .is_some_and(|old| value <= old || value - old > 3)
        {
            self.pending[2] = None;
        } else if self.pending[2]
            .is_some_and(|(v, at)| v == value && (1..=2500).contains(&(t - at)))
        {
            self.confirmed[2] = Some(value);
            self.pending[2] = None;
        } else {
            self.pending[2] = Some((value, t));
        }
    }

    pub fn update(
        &mut self,
        t: i64,
        sample: Option<[i64; 4]>,
        spectating: bool,
    ) -> Vec<HudDeltaEvent> {
        let mut events = vec![];
        let Some(values) = sample.filter(|_| !spectating) else {
            self.pending = [None; 4];
            self.damage_jump = None;
            return events;
        };
        self.confirm_participations(t, values[2]);
        for i in [3, 0, 1] {
            let v = values[i];
            if i == 3
                && let Some(old) = self.damage()
            {
                // The plate is cumulative. Repeated frames with the same
                // glyph error are not independent evidence for a rollback.
                if v < old {
                    self.pending[i] = None;
                    self.damage_jump = None;
                    continue;
                }
                if old == v {
                    self.damage_seen_ms = Some(t);
                    self.damage_jump = None;
                    self.pending[i] = Some((v, t));
                    continue;
                } else if let Some(at) = self.damage_seen_ms {
                    let dt = (t - at).clamp(0, 60000) / 1000;
                    // A single changing high digit (e.g. 6 read as 8) can
                    // persist for three ticks on a translucent plate. Wait
                    // for a fourth sample before raising the monotone floor.
                    let high_digit = old >= 100 && v - old >= 200 && v % 100 == old % 100;
                    if high_digit || v - old > (600 * dt).max(450) {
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
                        if streak >= if high_digit { 4 } else { 3 } {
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
            // The final point of damage may appear for one tick. Accept +1
            // only immediately after a confirmed reading, never across a gap.
            if let Some((prev, at)) = self.pending[i]
                && (prev == v || (i == 3 && self.damage() == Some(prev) && v - prev == 1))
                && (1..=2500).contains(&(t - at))
            {
                self.pending[i] = (i == 3).then_some((v, t));
                if i == 3 {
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
fn tail_recovery_is_single_tick_monotone_and_bounded() {
    let mut h = HudCounterTracker::default();
    for t in [0, 250] {
        h.update(t, Some([9, 6, 4, 3354]), false);
    }
    let events = h.recover_tail([
        (1000, None),
        (1010, Some([10, 7, 5, 3804])),
        (1020, Some([9, 6, 4, 3354])),
        (1030, Some([12, 6, 4, 3396])),
        (1040, Some([10, 6, 4, 3396])),
    ]);
    assert_eq!(h.elims(), Some(10));
    assert_eq!(h.assists(), Some(7));
    assert_eq!(h.participations(), Some(4));
    assert_eq!(h.damage(), Some(3804));
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].timestamp_ms, 1010);
}

#[test]
fn confirmation() {
    let mut h = HudCounterTracker::default();
    for (i, k) in [0, 0, 9, 0, 1, 1, 1].into_iter().enumerate() {
        assert!(
            h.update(i as i64 * 1000, Some([k, 0, 0, 400]), i == 5)
                .is_empty()
        );
    }
    let e = h.update(7000, Some([1, 1, 0, 500]), false);
    assert_eq!((e.len(), e[0].timestamp_ms, e[0].kind), (1, 6000, "elim"));
    assert_eq!(
        h.update(8000, Some([0, 1, 0, 500]), false)[0].kind,
        "assist"
    );
    for t in [9000, 10000] {
        assert!(h.update(t, Some([0, 0, 0, 100]), false).is_empty())
    }
    assert_eq!(h.damage(), Some(500));
}

#[test]
fn ranked_and_pubs_rows_expose_participations_and_damage() {
    struct Row;
    impl OcrBackend for Row {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok("1 2 3 271".into())
        }
    }
    assert_eq!(read(&RgbImage::new(640, 360), &Row), Some([1, 2, 3, 271]));
    struct Pubs;
    impl OcrBackend for Pubs {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok("1 2 271".into())
        }
    }
    assert_eq!(read(&RgbImage::new(640, 360), &Pubs), Some([1, 2, 0, 271]));
}

#[test]
fn repeated_ocr_spike_cannot_create_eight_assists() {
    let mut tracker = HudCounterTracker::default();
    for (t, row) in [[0, 0, 0, 90], [0, 0, 0, 90], [7, 8, 0, 100], [7, 8, 0, 100]]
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
        h.update(i as i64 * 1000, Some([0, 0, 0, d]), false);
    }
    assert_eq!(h.damage(), Some(601));
}

#[test]
fn damage_spike_needs_three_consecutive_ticks() {
    let mut h = HudCounterTracker::default();
    for (i, d) in [3398, 3398, 6495, 6495, 3398, 3398].into_iter().enumerate() {
        h.update(i as i64 * 1000, Some([0, 0, 0, d]), false);
    }
    assert_eq!(h.damage(), Some(3398));
    for t in 6..=7 {
        h.update(t * 1000, Some([0, 0, 0, 5403]), false);
    }
    h.update(8000, Some([0, 0, 0, 3398]), false);
    assert_eq!(h.damage(), Some(3398));
    for t in 9..=10 {
        h.update(t * 1000, Some([0, 0, 0, 5403]), false);
    }
    h.update(11000, Some([0, 0, 0, 5403]), false);
    assert_eq!(h.damage(), Some(5403));
    for t in 12..=14 {
        h.update(t * 1000, Some([0, 0, 0, 4001]), false);
    }
    assert_eq!(h.damage(), Some(5403));
}
#[test]
fn moving_ranked_plate_reads_two_digits_without_damage_ocr() {
    for left in [94, 116, 129] {
        let mut gray = image::GrayImage::new(519, 129);
        for y in 75..90 {
            for x in 0..6 {
                if x >= 3 || y < 78 {
                    gray.put_pixel(left + x, y, image::Luma([255]));
                }
            }
            for x in 0..11 {
                if x < 3 || x >= 8 || y < 77 || y >= 88 {
                    for start in [left + 8, left + 68] {
                        gray.put_pixel(start + x, y, image::Luma([255]));
                    }
                }
            }
        }
        assert_eq!(ranked_counters(&gray), Some((10, 0, -1)));
        // A torn assist digit cannot be used as a complete counter pair.
        for x in left + 68..left + 79 {
            for y in 75..90 {
                gray.put_pixel(x, y, image::Luma([0]));
            }
        }
        assert_eq!(ranked_counters(&gray), None);
    }
}

#[test]
fn repeated_low_read_is_not_a_correction() {
    let mut h = HudCounterTracker::default();
    for (i, d) in [839, 839, 356, 356, 356].into_iter().enumerate() {
        h.update(i as i64 * 1000, Some([2, 1, 0, d]), false);
    }
    assert_eq!(h.damage(), Some(839));
}

#[test]
fn last_damage_point_requires_adjacent_confirmed_plate() {
    let mut h = HudCounterTracker::default();
    for (i, d) in [956, 956, 1071, 1071, 1072].into_iter().enumerate() {
        h.update(i as i64 * 1000, Some([2, 1, 0, d]), false);
    }
    assert_eq!(h.damage(), Some(1072));
    h.update(5000, None, true);
    h.update(6000, Some([2, 1, 0, 1073]), false);
    assert_eq!(h.damage(), Some(1072));
}

#[test]
fn changing_only_high_digits_needs_more_than_three_ticks() {
    let mut h = HudCounterTracker::default();
    for (i, d) in [635, 635, 835, 835, 835, 635, 687, 687]
        .into_iter()
        .enumerate()
    {
        h.update(i as i64 * 1000, Some([2, 4, 0, d]), false);
    }
    assert_eq!(h.damage(), Some(687));
    for t in 8..12 {
        h.update(t * 1000, Some([2, 4, 0, 887]), false);
    }
    assert_eq!(h.damage(), Some(887));
}

#[test]
fn participation_uses_inverted_plate_and_independent_confirmation() {
    let mut gray = GrayImage::from_pixel(519, 129, image::Luma([255]));
    for y in 77..89 {
        for x in 243..245 {
            gray.put_pixel(x, y, image::Luma([0]));
        }
    }
    assert_eq!(crate::digit_template::participations(&gray, 190), Some(1));
    let mut tracker = HudCounterTracker::default();
    for (t, p) in [(0, 1), (500, -1), (1000, 1)] {
        tracker.update(t, Some([2, 1, p, 664]), false);
        assert_eq!(tracker.participations(), None);
    }
    assert_eq!(tracker.damage(), Some(664));
    assert!(tracker.update(1500, Some([2, 1, 1, 664]), false).is_empty());
    assert_eq!(tracker.participations(), Some(1));
    assert_eq!(
        tracker.recover_tail([(2000, Some([3, 1, -1, 680]))]).len(),
        1
    );
    assert_eq!(tracker.damage(), Some(680));
}
