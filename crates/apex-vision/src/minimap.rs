use image::{GrayImage, Luma, Rgb, RgbImage};
use serde::Serialize;
#[derive(Clone, Copy, Serialize, Debug)]
pub struct Fix {
    pub x: f32,
    pub y: f32,
    pub confidence: f32,
}
fn edges(i: &GrayImage, d: u32) -> GrayImage {
    GrayImage::from_fn(i.width(), i.height(), |x, y| {
        let p = |x, y| i.get_pixel(x, y)[0];
        Luma([p(x, y)
            .abs_diff(p((x + d).min(i.width() - 1), y))
            .saturating_add(p(x, y).abs_diff(p(x, (y + d).min(i.height() - 1))))
            .min(100)])
    })
}
pub struct Tracker {
    fine: GrayImage,
    coarse: GrayImage,
    pyramid: GrayImage,
    prior: Option<Fix>,
    prior_t: Option<i64>,
    #[cfg(test)]
    local_attempts: usize,
    #[cfg(test)]
    full_attempts: usize,
}
impl Tracker {
    pub fn new(map: &GrayImage) -> Self {
        let pyramid = image::imageops::resize(
            &image::imageops::blur(map, 2.0),
            (map.width() / 4).max(1),
            (map.height() / 4).max(1),
            image::imageops::FilterType::Triangle,
        );
        Self {
            fine: edges(map, 1),
            coarse: edges(&image::imageops::blur(map, 2.0), 4),
            pyramid: edges(&pyramid, 1),
            prior: None,
            prior_t: None,
            #[cfg(test)]
            local_attempts: 0,
            #[cfg(test)]
            full_attempts: 0,
        }
    }
    pub fn locate(&mut self, t: &GrayImage) -> Option<Fix> {
        self.locate_inner(t, None)
    }
    pub fn locate_at(&mut self, t: &GrayImage, timestamp_ms: i64) -> Option<Fix> {
        self.locate_inner(t, Some(timestamp_ms))
    }
    fn locate_inner(&mut self, t: &GrayImage, timestamp_ms: Option<i64>) -> Option<Fix> {
        let elapsed_ms = match (timestamp_ms, self.prior_t) {
            (Some(now), Some(previous)) => now.saturating_sub(previous).max(0),
            _ => 0,
        };
        if self.prior.is_some() {
            #[cfg(test)]
            {
                self.local_attempts += 1;
            }
        }
        let local = self
            .prior
            .and_then(|p| self.search_inner(t, Some(p), Some(self.local_radius(t, elapsed_ms))));
        let accepted = local.filter(|p| p.confidence >= 0.45);
        self.prior = if accepted.is_some() {
            accepted
        } else {
            #[cfg(test)]
            {
                self.full_attempts += 1;
            }
            self.search_inner(t, None, None)
                .filter(|p| p.confidence >= 0.38)
        };
        self.prior_t = self.prior.and(timestamp_ms);
        self.prior
    }

    fn local_radius(&self, t: &GrayImage, elapsed_ms: i64) -> i32 {
        let scale = self.fine.width().max(self.fine.height()) as f32 / 2048.;
        let elapsed_secs = (elapsed_ms as f32 / 1000.).clamp(0., 5.);
        ((150. + 48. * elapsed_secs) * scale)
            .max(t.width().min(t.height()) as f32 / 2.)
            .round() as i32
    }

    /// Search locally around an existing fix, expanding with elapsed time.
    pub fn search_local(&self, t: &GrayImage, prior: Fix, elapsed_ms: i64) -> Option<Fix> {
        self.search_inner(t, Some(prior), Some(self.local_radius(t, elapsed_ms)))
    }

    /// Return the peak (including weak competitors) in unpadded map coordinates.
    /// A prior restricts the search to a local window, even after a scale change.
    pub fn search(&self, t: &GrayImage, prior: Option<Fix>) -> Option<Fix> {
        let radius = prior.map(|_| self.local_radius(t, 0));
        self.search_inner(t, prior, radius)
    }

    fn search_inner(&self, t: &GrayImage, prior: Option<Fix>, radius: Option<i32>) -> Option<Fix> {
        let (w, h) = t.dimensions();
        if w.min(h) < 16 || w > self.fine.width() || h > self.fine.height() {
            return None;
        }
        let bounds = |size: u32, len: u32, center: Option<f32>, radius: Option<i32>| {
            // The legacy 26px view has too few samples for a partial match.
            let pad = if len < 32 {
                0
            } else {
                (size / 8).min(len / 2) as i32
            };
            let lo = -pad;
            let hi = (size - len) as i32 + pad;
            center.map_or((lo, hi), |c| {
                let x = (c - len as f32 / 2.).round() as i32;
                let r = radius.unwrap_or(len as i32 / 2);
                ((x - r).max(lo), (x + r).min(hi))
            })
        };
        let (l, right) = bounds(self.fine.width(), w, prior.map(|p| p.x), radius);
        let (u, bottom) = bounds(self.fine.height(), h, prior.map(|p| p.y), radius);
        let fine = edges(t, 1);
        // A single straight overlay edge can have high variance but is not
        // terrain. Require texture beyond a thin header or loading bar.
        if fine.as_raw().iter().filter(|&&v| v > 12).count() * 20 < fine.as_raw().len() {
            return None;
        }
        if prior.is_none() && w.min(h) >= 64 {
            return self.search_pyramid(t, &fine, (l, right, u, bottom));
        }
        let coarse = edges(&image::imageops::blur(t, 2.0), 4);
        let step = (w.min(h) / 32).clamp(1, 6) as i32;
        let mut peaks = [[(-1f32, 0, 0); 8]; 2];
        let stride = (w.min(h) / 16).max(1);
        let template = NccTemplate::new(&coarse, stride);
        for y in (u..=bottom).step_by(step as usize) {
            for x in (l..=right).step_by(step as usize) {
                // Partial windows have noisier scores. Reserve separate
                // refinement slots so they cannot displace interior peaks.
                let border = x < 0
                    || y < 0
                    || x + w as i32 > self.fine.width() as i32
                    || y + h as i32 > self.fine.height() as i32;
                let best = &mut peaks[border as usize];
                let score = ncc_with_template(&self.coarse, &coarse, x, y, stride, &template);
                if score > best[0].0 {
                    best[0] = (score, x, y);
                    best.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                }
            }
        }
        self.refine(
            t,
            &fine,
            (l, right, u, bottom),
            peaks.into_iter().flatten(),
            step,
        )
    }

    fn search_pyramid(
        &self,
        t: &GrayImage,
        fine: &GrayImage,
        (l, right, u, bottom): (i32, i32, i32, i32),
    ) -> Option<Fix> {
        let coarse = image::imageops::resize(
            &image::imageops::blur(t, 2.0),
            (t.width() / 4).max(1),
            (t.height() / 4).max(1),
            image::imageops::FilterType::Triangle,
        );
        let coarse = edges(&coarse, 1);
        let (cl, cr) = (l.div_euclid(4), right.div_euclid(4));
        let (cu, cb) = (u.div_euclid(4), bottom.div_euclid(4));
        let stride = if coarse.width().min(coarse.height()) <= 16 {
            1
        } else {
            (coarse.width().min(coarse.height()) / 8).max(1)
        };
        let mut peaks = [[(-1f32, 0, 0); 4]; 2];
        let template = NccTemplate::new(&coarse, stride);
        for y in cu..=cb {
            for x in cl..=cr {
                let border = x < 0
                    || y < 0
                    || (x + 1) * 4 + t.width() as i32 > self.fine.width() as i32 + 3
                    || (y + 1) * 4 + t.height() as i32 > self.fine.height() as i32 + 3;
                let best = &mut peaks[border as usize];
                let score = ncc_with_template(&self.pyramid, &coarse, x, y, stride, &template);
                if score > best[0].0 {
                    best[0] = (score, x * 4, y * 4);
                    best.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                }
            }
        }
        self.refine(
            t,
            fine,
            (l, right, u, bottom),
            peaks.into_iter().flatten(),
            17,
        )
    }

    fn refine(
        &self,
        t: &GrayImage,
        fine: &GrayImage,
        (l, right, u, bottom): (i32, i32, i32, i32),
        peaks: impl IntoIterator<Item = (f32, i32, i32)>,
        radius: i32,
    ) -> Option<Fix> {
        let mut peak = (0., 0, 0);
        let stride = (t.width().min(t.height()) / 48).max(1);
        let template = NccTemplate::new(fine, stride);
        let mut scores = std::collections::HashMap::new();
        for (score, x, y) in peaks {
            if score <= 0. {
                continue;
            }
            for j in (y - radius + 1).max(u)..=(y + radius - 1).min(bottom) {
                for i in (x - radius + 1).max(l)..=(x + radius - 1).min(right) {
                    let c = *scores.entry((i, j)).or_insert_with(|| {
                        ncc_with_template(&self.fine, fine, i, j, stride, &template)
                    });
                    if c > peak.0 {
                        peak = (c, i, j)
                    }
                }
            }
        }
        let (c, x, y) = peak;
        (c > 0.).then_some(Fix {
            x: x as f32 + t.width() as f32 / 2.,
            y: y as f32 + t.height() as f32 / 2.,
            confidence: c,
        })
    }
}
struct NccTemplate {
    samples: Vec<(u32, u32, f32)>,
    n: f32,
}

impl NccTemplate {
    fn new(t: &GrayImage, stride: u32) -> Self {
        let mut samples = Vec::new();
        let (mut b, mut bb, mut n) = (0., 0., 0.);
        for j in (2..t.height() - 4).step_by(stride as usize) {
            for i in (2..t.width() - 4).step_by(stride as usize) {
                let v = t.as_raw()[(j * t.width() + i) as usize] as f32;
                b += v;
                bb += v * v;
                n += 1.;
                samples.push((i, j, v));
            }
        }
        if n < 16. || bb - b * b / n < 9. * n {
            return Self {
                samples: Vec::new(),
                n: 0.,
            };
        }
        let normalizer = (bb - b * b / n).sqrt();
        for (_, _, v) in &mut samples {
            *v = (*v - b / n) / normalizer;
        }
        Self { samples, n }
    }
}

fn ncc_with_template(
    m: &GrayImage,
    t: &GrayImage,
    x: i32,
    y: i32,
    stride: u32,
    template: &NccTemplate,
) -> f32 {
    if x < 0
        || y < 0
        || x + t.width() as i32 > m.width() as i32
        || y + t.height() as i32 > m.height() as i32
    {
        return ncc(m, t, x, y, stride);
    }
    if template.n == 0. {
        return 0.;
    }
    let (mut a, mut aa, mut ab) = (0., 0., 0.);
    for &(i, j, v) in &template.samples {
        let u =
            m.as_raw()[((y + j as i32) as u32 * m.width() + (x + i as i32) as u32) as usize] as f32;
        a += u;
        aa += u * u;
        ab += u * v;
    }
    let va = aa - a * a / template.n;
    if va < 9. * template.n {
        return 0.;
    }
    ab / va.sqrt()
}

fn ncc(m: &GrayImage, t: &GrayImage, x: i32, y: i32, s: u32) -> f32 {
    // Clip the support, never correlate against invented black pixels.
    let span = |offset: i32, size: u32, len: u32| {
        let start = (-offset).max(0) as u32;
        let end = len.min((size as i32 - offset) as u32);
        (start, end)
    };
    let (l, r) = span(x, m.width(), t.width());
    let (u, bottom) = span(y, m.height(), t.height());
    if (r - l) * (bottom - u) * 2 < t.width() * t.height() {
        return 0.;
    }
    let (mut a, mut b, mut aa, mut bb, mut ab, mut n) = (0., 0., 0., 0., 0., 0.);
    // Exclude the atlas rim as well as the tile rim. In particular the
    // first two rows of World's Edge correlate with the recap header.
    for j in (u + 2..bottom - 4).step_by(s as usize) {
        for i in (l + 2..r - 4).step_by(s as usize) {
            let u = m.as_raw()[((y + j as i32) as u32 * m.width() + (x + i as i32) as u32) as usize]
                as f32;
            let v = t.as_raw()[(j * t.width() + i) as usize] as f32;
            a += u;
            b += v;
            aa += u * u;
            bb += v * v;
            ab += u * v;
            n += 1.;
        }
    }
    if n < 16. {
        return 0.;
    }
    let va = aa - a * a / n;
    let vb = bb - b * b / n;
    if va < 9. * n || vb < 9. * n {
        return 0.;
    }
    (ab - a * b / n) / (va * vb).sqrt()
}
fn normalized_jump(a: (i64, Fix), b: (i64, Fix)) -> f32 {
    let dt_secs = (b.0 - a.0).max(0) as f32 / 1000.;
    0.14_f32.max(0.045 * dt_secs)
}

fn coherent(path: &[(i64, Option<Fix>)], indices: &[usize]) -> bool {
    indices.windows(2).all(|pair| {
        let (a, b) = (path[pair[0]], path[pair[1]]);
        match (a, b) {
            ((at, Some(a)), (bt, Some(b))) => {
                (a.x - b.x).hypot(a.y - b.y) <= normalized_jump((at, a), (bt, b))
            }
            _ => false,
        }
    })
}

pub fn filter_normalized(path: &mut [(i64, Option<Fix>)]) {
    for (_, fix) in path.iter_mut() {
        if let Some(fix) = fix {
            fix.x = fix.x.clamp(0., 1.);
            fix.y = fix.y.clamp(0., 1.);
        }
    }
    let mut anchor: Option<(i64, Fix)> = None;
    let mut pending: Vec<usize> = Vec::new();
    for i in 0..path.len() {
        let (t, Some(fix)) = path[i] else {
            continue;
        };
        let Some((last_t, last)) = anchor else {
            anchor = Some((t, fix));
            continue;
        };
        if (last.x - fix.x).hypot(last.y - fix.y) <= normalized_jump((last_t, last), (t, fix)) {
            for &rejected in &pending {
                path[rejected].1 = None;
            }
            pending.clear();
            anchor = Some((t, fix));
            continue;
        }
        pending.push(i);
        if pending.len() >= 3 && coherent(path, &pending[pending.len() - 3..]) {
            for &rejected in &pending[..pending.len() - 3] {
                path[rejected].1 = None;
            }
            pending.clear();
            anchor = Some((t, fix));
        }
    }
    for rejected in pending {
        path[rejected].1 = None;
    }
}

pub fn smooth(path: &mut [Option<Fix>], jump: f32) {
    let dist = |a: Fix, b: Fix| (a.x - b.x).hypot(a.y - b.y);
    for (k, t) in path.to_vec().windows(3).enumerate() {
        if let [Some(a), Some(b), Some(c)] = t
            && dist(*a, *c) < jump
            && dist(*a, *b) > jump
            && dist(*b, *c) > jump
        {
            path[k + 1] = None
        }
    }
    for _ in 0..2 {
        let mut prev = None;
        for f in path.iter_mut() {
            if let (Some(a), Some(b)) = (prev, f.as_mut())
                && dist(a, *b) < jump
            {
                b.x = 0.8 * b.x + 0.2 * a.x;
                b.y = 0.8 * b.y + 0.2 * a.y
            }
            prev = *f;
        }
        path.reverse();
    }
}
pub fn overlay(map: &mut RgbImage, path: &[Option<Fix>], events: &[usize]) {
    let mut dot = |x: f32, y: f32, r: i32, color| {
        for i in -r..=r {
            for j in -r..=r {
                if i * i + j * j <= r * r
                    && let Some(p) = map.get_pixel_mut_checked(
                        (x.round() as i32 + i) as u32,
                        (y.round() as i32 + j) as u32,
                    )
                {
                    *p = Rgb(color)
                }
            }
        }
    };
    let mut prev = None::<Fix>;
    for f in path {
        if let Some(b) = f {
            let a = prev.unwrap_or(*b);
            let n = (b.x - a.x).hypot(b.y - a.y).ceil().max(1.) as usize;
            for k in 0..=n {
                let t = k as f32 / n as f32;
                dot(
                    a.x + t * (b.x - a.x),
                    a.y + t * (b.y - a.y),
                    2,
                    [0, 255, 210],
                )
            }
        }
        prev = *f;
    }
    for &k in events {
        if let Some(Some(f)) = path.get(k) {
            dot(f.x, f.y, 5, [255, 85, 20])
        }
    }
}

#[test]
fn normalized_filter_removes_boomerangs_and_preserves_coherent_moves() {
    let fix = |x, y| Fix {
        x,
        y,
        confidence: 0.9,
    };
    let mut spike = vec![
        (0, Some(fix(0.4, 0.7))),
        (2000, Some(fix(1.2, 0.95))),
        (4000, Some(fix(0.42, 0.71))),
        (6000, Some(fix(1.1, 0.9))),
        (8000, Some(fix(1.12, 0.91))),
        (10000, Some(fix(0.43, 0.7))),
    ];
    filter_normalized(&mut spike);
    assert!(spike[0].1.is_some());
    for i in [1, 3, 4] {
        assert!(spike[i].1.is_none());
    }
    assert!(spike[2].1.is_some());
    let end = spike[5].1.unwrap();
    assert!((end.x - 0.43).abs() < 1e-6);

    let mut smooth_curve = vec![
        (0, Some(fix(0.1, 0.1))),
        (2000, Some(fix(0.12, 0.12))),
        (4000, Some(fix(0.14, 0.13))),
        (6000, Some(fix(0.17, 0.16))),
    ];
    filter_normalized(&mut smooth_curve);
    assert!(smooth_curve.iter().all(|(_, fix)| fix.is_some()));

    let mut evac = vec![
        (0, Some(fix(0.4, 0.7))),
        (2000, Some(fix(0.8, 0.8))),
        (4000, Some(fix(0.81, 0.81))),
        (6000, Some(fix(0.8, 0.79))),
    ];
    filter_normalized(&mut evac);
    assert!(evac.iter().all(|(_, fix)| fix.is_some()));

    let mut clamped = vec![(0, Some(fix(1.2, -0.2)))];
    filter_normalized(&mut clamped);
    let end = clamped[0].1.unwrap();
    assert_eq!((end.x, end.y), (1., 0.));
}

#[test]
fn edge_fix_uses_only_real_terrain_and_keeps_map_coordinates() {
    let mut seed = 42u32;
    let map = GrayImage::from_fn(160, 160, |_, _| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        Luma([(seed >> 24) as u8])
    });
    let tracker = Tracker::new(&map);
    for (left, top) in [(-12, 70), (60, -12), (72, 126), (126, 58)] {
        let tile = GrayImage::from_fn(48, 48, |x, y| {
            map.get_pixel_checked((x as i32 + left) as u32, (y as i32 + top) as u32)
                .copied()
                .unwrap_or(Luma([0]))
        });
        let f = tracker.search(&tile, None).unwrap();
        assert_eq!((f.x, f.y), ((left + 24) as f32, (top + 24) as f32));
        assert!(f.confidence > 0.99);
        let small = GrayImage::from_fn(32, 32, |x, y| {
            map.get_pixel_checked((x as i32 + left + 8) as u32, (y as i32 + top + 8) as u32)
                .copied()
                .unwrap_or(Luma([0]))
        });
        let other = tracker.search(&small, Some(f)).unwrap();
        assert_eq!((other.x, other.y), (f.x, f.y));
    }
    assert!(tracker.search(&GrayImage::new(48, 48), None).is_none());
    let header = GrayImage::from_fn(96, 96, |_, y| Luma([if y < 20 { 90 } else { 10 }]));
    assert!(tracker.search(&header, None).is_none());
    let tile = image::imageops::crop_imm(&map, 0, 0, 48, 48).to_image();
    assert_eq!(ncc(&map, &tile, -20, -20, 1), 0.);
    assert_eq!(ncc(&GrayImage::new(160, 160), &tile, 0, 0, 1), 0.);
}

#[test]
fn pyramid_search_matches_original_resolution_peak() {
    let mut seed = 73u32;
    let map = GrayImage::from_fn(192, 192, |_, _| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        Luma([(seed >> 24) as u8])
    });
    let tile = image::imageops::crop_imm(&map, 53, 47, 64, 64).to_image();
    let tracker = Tracker::new(&map);
    let fine = edges(&tile, 1);
    let mut reference = (0f32, 0, 0);
    for y in 0..=128 {
        for x in 0..=128 {
            let confidence = ncc(&tracker.fine, &fine, x, y, 1);
            if confidence > reference.0 {
                reference = (confidence, x, y);
            }
        }
    }
    let fix = tracker.search(&tile, None).unwrap();
    assert!((fix.x - 85.).hypot(fix.y - 79.) <= 2.);
    assert!((fix.x - reference.1 as f32 - 32.).abs() <= 2.);
    assert!((fix.y - reference.2 as f32 - 32.).abs() <= 2.);
    assert!((fix.confidence - reference.0).abs() < 0.001);
}

#[test]
fn local_tracking_recovers_from_jumps_and_occlusion_with_full_search() {
    let mut seed = 91u32;
    let map = GrayImage::from_fn(512, 512, |_, _| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        Luma([(seed >> 24) as u8])
    });
    let tile = |x, y| image::imageops::crop_imm(&map, x, y, 64, 64).to_image();
    let mut tracker = Tracker::new(&map);
    let first = tracker.locate_at(&tile(50, 40), 0).unwrap();
    assert_eq!((first.x, first.y), (82., 72.));
    assert_eq!(tracker.full_attempts, 1);

    let moved = tracker.locate_at(&tile(56, 46), 1000).unwrap();
    assert_eq!((moved.x, moved.y), (88., 78.));
    assert_eq!((tracker.local_attempts, tracker.full_attempts), (1, 1));

    let jumped = tracker.locate_at(&tile(350, 300), 2000).unwrap();
    assert_eq!((jumped.x, jumped.y), (382., 332.));
    assert_eq!((tracker.local_attempts, tracker.full_attempts), (2, 2));

    assert!(tracker.locate_at(&GrayImage::new(64, 64), 3000).is_none());
    assert_eq!(tracker.full_attempts, 3);
    let restored = tracker.locate_at(&tile(370, 340), 4000).unwrap();
    assert_eq!((restored.x, restored.y), (402., 372.));
    assert_eq!(tracker.full_attempts, 4);
}
