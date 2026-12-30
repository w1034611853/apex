use crate::{
    geometry::{FrameGeometry, unstretch_roi_rgb},
    layout,
    summary_ocr::OcrBackend,
};
use image::{RgbImage, imageops};
use serde::Serialize;

#[derive(Serialize, Debug, Clone, Copy)]
pub struct Ring {
    pub cx: f64,
    pub cy: f64,
    pub radius: f64,
    pub confidence: f64,
}
pub type Point = (f64, f64);

// Centered normal equations for x²+y² = 2ax + 2by + c.
fn least_squares(p: &[Point]) -> Option<Ring> {
    let n = p.len() as f64;
    if n < 3. {
        return None;
    }
    let x = p.iter().map(|p| p.0).sum::<f64>() / n;
    let y = p.iter().map(|p| p.1).sum::<f64>() / n;
    let (mut xx, mut yy, mut xy, mut xz, mut yz) = (0., 0., 0., 0., 0.);
    for &(u, v) in p {
        let (a, b) = (u - x, v - y);
        let z = a * a + b * b;
        xx += a * a;
        yy += b * b;
        xy += a * b;
        xz += a * z;
        yz += b * z;
    }
    let d = 2. * (xx * yy - xy * xy);
    if d.abs() < 1e-6 {
        return None;
    }
    let a = (xz * yy - yz * xy) / d;
    let b = (yz * xx - xz * xy) / d;
    let radius = ((xx + yy) / n + a * a + b * b).max(0.).sqrt();
    (radius.is_finite() && radius > 0.).then_some(Ring {
        cx: x + a,
        cy: y + b,
        radius,
        confidence: 0.,
    })
}

fn residual(ring: &Ring, point: Point) -> f64 {
    ((point.0 - ring.cx).hypot(point.1 - ring.cy) - ring.radius).abs()
}

/// Fit the dominant circle with deterministic RANSAC and two trimmed least-squares passes.
pub fn fit_robust_points(
    points: &[Point],
    radius_range: (f64, f64),
    minimum_confidence: f64,
) -> Option<Ring> {
    if points.len() < 24
        || !radius_range.0.is_finite()
        || !radius_range.1.is_finite()
        || radius_range.0 <= 0.
        || radius_range.0 > radius_range.1
    {
        return None;
    }
    let mut seed = 17u64;
    let mut pick = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        points[(seed >> 32) as usize % points.len()]
    };
    let tolerance = (radius_range.1 * 0.012).clamp(1.5, 4.);
    let stride = (points.len() / 3000).max(1);
    let sample = points.iter().step_by(stride);
    let candidate = (0..480)
        .filter_map(|_| least_squares(&[pick(), pick(), pick()]))
        .filter(|r| (radius_range.0..=radius_range.1).contains(&r.radius))
        .max_by_key(|r| {
            sample
                .clone()
                .filter(|&&p| residual(r, p) <= tolerance)
                .count()
        })?;
    let mut best = candidate;
    for _ in 0..2 {
        let support: Vec<_> = points
            .iter()
            .copied()
            .filter(|&p| residual(&best, p) <= tolerance)
            .collect();
        best = least_squares(&support)?;
    }
    let support: Vec<_> = points
        .iter()
        .copied()
        .filter(|&p| residual(&best, p) <= tolerance)
        .collect();
    if support.len() < 24 || !(radius_range.0..=radius_range.1).contains(&best.radius) {
        return None;
    }
    let mut bins = [false; 36];
    let mut squared_error = 0.;
    for &point in &support {
        let angle = (point.1 - best.cy).atan2(point.0 - best.cx).to_degrees() + 180.;
        bins[(angle / 10.) as usize % 36] = true;
        squared_error += residual(&best, point).powi(2);
    }
    let coverage = bins.iter().filter(|&&v| v).count() as f64 / 36.;
    let rms = (squared_error / support.len() as f64).sqrt();
    let inlier_ratio = support.len() as f64 / points.len() as f64;
    best.confidence =
        coverage * (0.65 + 0.35 * inlier_ratio) * (1. / (1. + (rms / tolerance).powi(2)));
    (best.confidence >= minimum_confidence).then_some(best)
}

/// White, cyan and orange map lines are fitted independently. Safe-zone white
/// takes precedence over the current-zone cyan/orange ring in the same frame.
pub fn classified_points(img: &RgbImage) -> [Vec<Point>; 3] {
    let mut groups = [vec![], vec![], vec![]];
    for (x, y, c) in img.enumerate_pixels() {
        let [r, g, b] = c.0;
        let point = (x as f64, y as f64);
        if r.min(g).min(b) > 215 {
            groups[0].push(point);
        } else if (g > 145 && b > 145 && g.abs_diff(b) < 75 && g.saturating_sub(r) > 25)
            || (b > 140 && r > 90 && b.saturating_sub(g) > 35)
        {
            groups[1].push(point);
        } else if r > 200 && (65..205).contains(&g) && b < 110 && r.saturating_sub(g) > 35 {
            groups[2].push(point);
        }
    }
    groups
}

fn detect_groups(groups: &[Vec<Point>; 3], radius_range: (f64, f64)) -> Option<Ring> {
    groups
        .iter()
        .filter_map(|points| fit_robust_points(points, radius_range, 0.))
        .max_by(|a, b| a.confidence.total_cmp(&b.confidence))
}

pub fn detect(img: &RgbImage) -> Option<Ring> {
    detect_groups(
        &classified_points(img),
        (4., img.width().max(img.height()) as f64),
    )
}

#[derive(Clone, Copy)]
struct GradientPoint {
    x: f64,
    y: f64,
    nx: f64,
    ny: f64,
}

fn gradient_points(img: &RgbImage) -> Vec<GradientPoint> {
    let mut points = Vec::new();
    let luma = |x: u32, y: u32| {
        let pixel = img.get_pixel(x, y).0;
        (pixel[0] as f64 + pixel[1] as f64 + pixel[2] as f64) / 3.
    };
    for y in 1..img.height() - 1 {
        for x in 1..img.width() - 1 {
            let gx = luma(x + 1, y) - luma(x - 1, y);
            let gy = luma(x, y + 1) - luma(x, y - 1);
            let magnitude = gx.hypot(gy);
            if magnitude >= 10. {
                points.push(GradientPoint {
                    x: x as f64,
                    y: y as f64,
                    nx: gx / magnitude,
                    ny: gy / magnitude,
                });
            }
        }
    }
    points
}

/// Normal-guided RANSAC handles faint, translucent rings without lowering the
/// color threshold enough to admit map labels and terrain as ring pixels.
fn fit_gradient(img: &RgbImage, radius_range: (f64, f64), prior: Option<Ring>) -> Option<Ring> {
    let points = gradient_points(img);
    if points.len() < 48 {
        return None;
    }
    let cross = |ax: f64, ay: f64, bx: f64, by: f64| ax * by - ay * bx;
    let mut seed = 91u64;
    let mut pick = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        points[(seed >> 32) as usize % points.len()]
    };
    let stride = (points.len() / 4000).max(1);
    let tolerance = (radius_range.1 * 0.008).clamp(1.5, 3.5);
    let candidate = (0..6000)
        .filter_map(|_| {
            let a = pick();
            let b = pick();
            let denominator = cross(a.nx, a.ny, b.nx, b.ny);
            if denominator.abs() < 0.12 {
                return None;
            }
            let t = cross(b.x - a.x, b.y - a.y, b.nx, b.ny) / denominator;
            let cx = a.x + t * a.nx;
            let cy = a.y + t * a.ny;
            let radius = ((a.x - cx).hypot(a.y - cy) + (b.x - cx).hypot(b.y - cy)) / 2.;
            if !(radius_range.0..=radius_range.1).contains(&radius)
                || cx < -radius
                || cy < -radius
                || cx > img.width() as f64 + radius
                || cy > img.height() as f64 + radius
                || prior.is_some_and(|prior| {
                    (cx - prior.cx).hypot(cy - prior.cy) > prior.radius * 0.2
                        || (radius - prior.radius).abs() > prior.radius * 0.2
                })
            {
                return None;
            }
            Some(Ring {
                cx,
                cy,
                radius,
                confidence: 0.,
            })
        })
        .max_by_key(|ring| {
            points
                .iter()
                .step_by(stride)
                .filter(|point| {
                    let dx = point.x - ring.cx;
                    let dy = point.y - ring.cy;
                    let distance = dx.hypot(dy);
                    (distance - ring.radius).abs() <= tolerance
                        && distance > 0.
                        && ((point.nx * dx + point.ny * dy) / distance).abs() > 0.65
                })
                .count()
        })?;
    let support: Vec<Point> = points
        .iter()
        .filter(|point| {
            let dx = point.x - candidate.cx;
            let dy = point.y - candidate.cy;
            let distance = dx.hypot(dy);
            (distance - candidate.radius).abs() <= tolerance
                && distance > 0.
                && ((point.nx * dx + point.ny * dy) / distance).abs() > 0.6
        })
        .map(|point| (point.x, point.y))
        .collect();
    let mut best = least_squares(&support)?;
    let mut bins = [false; 36];
    for &(x, y) in &support {
        let angle = (y - best.cy).atan2(x - best.cx).to_degrees() + 180.;
        bins[(angle / 10.) as usize % 36] = true;
    }
    let coverage = bins.iter().filter(|&&v| v).count() as f64 / 36.;
    best.confidence = coverage * support.len() as f64 / points.len() as f64;
    (support.len() >= 36 && best.confidence >= 0.025).then_some(best)
}

fn fit_shaded_circle(img: &RgbImage) -> Option<Ring> {
    let gray = imageops::grayscale(&imageops::resize(
        img,
        240,
        240,
        imageops::FilterType::Triangle,
    ));
    let score = |cx: i32, cy: i32, radius: i32, samples: usize| {
        let mut score = 0;
        for i in 0..samples {
            let angle = i as f64 * std::f64::consts::TAU / samples as f64;
            let point = |r: f64| {
                (
                    (cx as f64 + angle.cos() * r).round() as i32,
                    (cy as f64 + angle.sin() * r).round() as i32,
                )
            };
            let inside = point(radius as f64 - 2.);
            let outside = point(radius as f64 + 2.);
            if [inside, outside]
                .into_iter()
                .any(|(x, y)| x < 0 || y < 0 || x >= 240 || y >= 240)
            {
                continue;
            }
            let a = gray.get_pixel(inside.0 as u32, inside.1 as u32)[0] as i32;
            let b = gray.get_pixel(outside.0 as u32, outside.1 as u32)[0] as i32;
            score += (a - b).clamp(-20, 20);
        }
        score
    };
    let mut best = (0, 0, 0, 0);
    for radius in (40..=112).step_by(4) {
        for cy in (24..216).step_by(4) {
            for cx in (24..216).step_by(4) {
                let score = score(cx, cy, radius, 48);
                if score > best.0 {
                    best = (score, cx, cy, radius);
                }
            }
        }
    }
    if best.0 == 0 {
        return None;
    }
    let (_, coarse_x, coarse_y, coarse_radius) = best;
    best = (0, 0, 0, 0);
    for radius in coarse_radius - 4..=coarse_radius + 4 {
        for cy in coarse_y - 4..=coarse_y + 4 {
            for cx in coarse_x - 4..=coarse_x + 4 {
                let score = score(cx, cy, radius, 96);
                if score > best.0 {
                    best = (score, cx, cy, radius);
                }
            }
        }
    }
    let scale = img.width() as f64 / 240.;
    Some(Ring {
        cx: best.1 as f64 * scale,
        cy: best.2 as f64 * scale,
        radius: best.3 as f64 * scale,
        confidence: best.0 as f64 / (96. * 20.),
    })
}

/// The M-key map viewport is rectangular at 1080p. Normalize it to the square
/// map-pack coordinate system before fitting so circles do not become ellipses.
pub fn detect_full_map(img: &RgbImage) -> Option<(Ring, u32)> {
    let side = img.width().max(img.height());
    if side < 32 {
        return None;
    }
    let square = imageops::resize(img, side, side, imageops::FilterType::Triangle);
    let range = (side as f64 * 0.005, side as f64 * 0.65);
    let color = detect_groups(&classified_points(&square), range);
    let gradient = fit_gradient(&square, range, None);
    let shaded = fit_shaded_circle(&square).map(|seed| {
        fit_gradient(&square, range, Some(seed))
            .map(|mut refined| {
                refined.confidence = refined.confidence.max(seed.confidence * 0.8);
                refined
            })
            .unwrap_or(seed)
    });
    [color, gradient, shaded]
        .into_iter()
        .flatten()
        .max_by(|a, b| a.confidence.total_cmp(&b.confidence))
        .map(|ring| (ring, side))
}

#[test]
fn full_circle_fit_is_subpixel_and_rejects_outliers() {
    let expected = (120.35, 87.65, 54.25);
    let mut points: Vec<_> = (0..720)
        .map(|i| {
            let a = i as f64 * std::f64::consts::TAU / 720.;
            (
                expected.0 + expected.2 * a.cos(),
                expected.1 + expected.2 * a.sin(),
            )
        })
        .collect();
    points.extend((0..200).map(|i| (i as f64 * 0.7, 173.)));
    let ring = fit_robust_points(&points, (40., 70.), 0.5).unwrap();
    assert!((ring.cx - expected.0).abs() < 0.02, "{ring:?}");
    assert!((ring.cy - expected.1).abs() < 0.02, "{ring:?}");
    assert!((ring.radius - expected.2).abs() < 0.02, "{ring:?}");
}

#[test]
fn cyan_safe_zone_is_detected_on_a_realistic_map_background() {
    let img = RgbImage::from_fn(320, 240, |x, y| {
        let d = (x as f64 - 157.4).hypot(y as f64 - 119.6);
        if (d - 82.2).abs() < 1.1 {
            image::Rgb([45, 205, 215])
        } else {
            image::Rgb([50 + (x % 30) as u8, 55 + (y % 25) as u8, 60])
        }
    });
    let ring = detect(&img).unwrap();
    assert!((ring.cx - 157.4).abs() < 0.2, "{ring:?}");
    assert!((ring.cy - 119.6).abs() < 0.2, "{ring:?}");
    assert!((ring.radius - 82.2).abs() < 0.2, "{ring:?}");
}

fn parse_hud_round(text: &str) -> Option<u32> {
    let normalized = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    if let Some(round) = (1..=6).find(|round| {
        normalized.contains(&format!("第{round}回合"))
            || normalized.contains(&format!("round{round}"))
    }) {
        return Some(round);
    }
    let round = normalized.chars().find_map(|c| match c {
        '①' => Some(1),
        '②' => Some(2),
        '③' => Some(3),
        '④' => Some(4),
        '⑤' => Some(5),
        '⑥' => Some(6),
        _ => None,
    })?;
    normalized
        .match_indices(':')
        .any(|(colon, _)| {
            let before = &normalized[..colon];
            let after = &normalized[colon + 1..];
            let minute_start = before
                .char_indices()
                .rev()
                .take_while(|(_, c)| c.is_ascii_digit())
                .last()
                .map(|(index, _)| index)
                .unwrap_or(before.len());
            let minutes = &before[minute_start..];
            let seconds = after.chars().take(2).collect::<String>();
            !minutes.is_empty()
                && minutes.len() <= 2
                && seconds.len() == 2
                && seconds.bytes().all(|b| b.is_ascii_digit())
                && minutes.parse::<u32>().is_ok_and(|value| value < 60)
                && seconds.parse::<u32>().is_ok_and(|value| value < 60)
        })
        .then_some(round)
}

pub fn hud_round(img: &RgbImage, geometry: FrameGeometry, ocr: &dyn OcrBackend) -> Option<u32> {
    let rect = layout::bounds_with_geometry(geometry, [0.018, 0.245, 0.24, 0.07])?;
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        rect,
        geometry.horizontal_stretch_factor,
    );
    let crop = RgbImage::from_raw(width, height, pixels)?;
    parse_hud_round(&ocr.read(&imageops::grayscale(&crop)).ok()?)
}

#[test]
fn hud_round_parser_requires_a_round_label() {
    assert_eq!(parse_hud_round("第 1 回合 - 即将结束 1:23"), Some(1));
    assert_eq!(parse_hud_round("ROUND 6 closing"), Some(6));
    assert_eq!(parse_hud_round("②1:25"), Some(2));
    assert_eq!(parse_hud_round("⑥ 09:59"), Some(6));
    assert_eq!(parse_hud_round("②99:99"), None);
    assert_eq!(parse_hud_round("②即将结束"), None);
    assert_eq!(parse_hud_round("剩余小队 3 · 01:23"), None);
    assert_eq!(parse_hud_round("1:23"), None);
}

#[test]
fn hud_round_uses_single_line_recognition_for_the_small_roi() {
    struct LineOnly;
    impl OcrBackend for LineOnly {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok("②1:25".into())
        }
        fn recognize_text(&self, _: &RgbImage) -> std::io::Result<String> {
            panic!("the HUD strip must not use full-screen detection")
        }
    }
    let img = RgbImage::new(1920, 1080);
    let geometry = FrameGeometry::new(1920, 1080, crate::geometry::AspectMode::Native);
    assert_eq!(hud_round(&img, geometry, &LineOnly), Some(2));
}

#[test]
#[ignore = "requires APEX_HUD_ROUND_JPEG"]
fn real_2026_circled_round_uses_fast_single_line_ocr() {
    let img = image::open(std::env::var("APEX_HUD_ROUND_JPEG").unwrap())
        .unwrap()
        .to_rgb8();
    let geometry = FrameGeometry::new(
        img.width(),
        img.height(),
        crate::geometry::AspectMode::Native,
    );
    let ocr = crate::summary_ocr::default_ocr_backend();
    let started = std::time::Instant::now();
    assert_eq!(hud_round(&img, geometry, &ocr), Some(2));
    eprintln!("HUD round single-line OCR: {:?}", started.elapsed());
}

/// Require a square viewport with a sustained contrast step on both sides.
pub fn is_big_map_frame(img: &RgbImage, layout: &crate::layout::Pack) -> bool {
    let Some(rect) = crate::layout::bounds(img.width(), img.height(), layout.big_map) else {
        return false;
    };
    is_big_map_region(img, rect, rect.2)
}

pub fn is_big_map_frame_with_geometry(
    img: &RgbImage,
    layout: &crate::layout::Pack,
    geometry: crate::geometry::FrameGeometry,
) -> bool {
    if geometry.horizontal_stretch_factor == 1.0 {
        return is_big_map_frame(img, layout);
    }
    let Some(rect) = crate::layout::bounds_with_geometry(geometry, layout.big_map) else {
        return false;
    };
    let logical_width = (rect.2 as f32 / geometry.horizontal_stretch_factor).round() as u32;
    is_big_map_region(img, rect, logical_width)
}

fn is_big_map_region(
    img: &RgbImage,
    (x, y, w, h): (u32, u32, u32, u32),
    logical_width: u32,
) -> bool {
    let d = (w / 50).max(1);
    if logical_width < 32 || logical_width.abs_diff(h) > 1 || x < d || x + w + d > img.width() {
        return false;
    }
    let light = |u, v| img.get_pixel(u, v).0.iter().map(|&c| c as i32).sum::<i32>() / 3;
    [(x - d, x + d), (x + w + d - 1, x + w - d - 1)]
        .iter()
        .all(|&(outer, inner)| {
            (1..32)
                .filter(|i| {
                    let v = y + h * i / 32;
                    let bg = light(outer, v);
                    bg < 85 && light(inner, v) > bg + 20
                })
                .count()
                >= 20
        })
}

#[test]
fn map_edges() {
    let mut img = RgbImage::new(640, 360);
    let pack = crate::layout::Pack::default();
    assert!(!is_big_map_frame(&img, &pack));
    image::imageops::replace(
        &mut img,
        &RgbImage::from_pixel(324, 324, image::Rgb([100; 3])),
        158,
        18,
    );
    assert!(is_big_map_frame(&img, &pack));
    assert!(!is_big_map_frame(
        &RgbImage::from_pixel(640, 360, image::Rgb([100; 3])),
        &pack
    ));
}

/// The first SC ranked zone is a translucent disc. Undo the recorded HUD
/// aspect ratio and score the signed brightness step across its circumference.
pub fn shaded_first_zone(img: &RgbImage) -> Option<Ring> {
    let (w, h) = img.dimensions();
    if w < 640 || w * 9 != h * 16 {
        return None;
    }
    // Map controls sit on a black footer above the video letterbox.
    if (0..32)
        .filter(|&i| {
            img.get_pixel(i * w / 32, h * 253 / 270)
                .0
                .iter()
                .all(|&v| v < 36)
        })
        .count()
        < 27
    {
        return None;
    }
    let viewport = image::imageops::crop_imm(
        img,
        w * 121 / 480,
        h * 22 / 270,
        w * 238 / 480,
        h * 210 / 270,
    );
    let gray = image::imageops::grayscale(&image::imageops::resize(
        &viewport.to_image(),
        240,
        240,
        image::imageops::Triangle,
    ));
    let offset = |a: f64, r: f64| (a.sin() * r).round() as i32 * 240 + (a.cos() * r).round() as i32;
    let samples: Vec<_> = (0..96)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 96.;
            (offset(a, 69.), offset(a, 73.))
        })
        .collect();
    let mut peak = 13 * 96;
    let mut result = None;
    for y in 74..166 {
        for x in 74..166 {
            let at = |d| gray.as_raw()[(y * 240 + x + d) as usize] as i32;
            let score: i32 = samples
                .iter()
                .map(|&(a, b)| (at(a) - at(b)).clamp(-20, 20))
                .sum();
            if score > peak {
                peak = score;
                result = Some(Ring {
                    cx: x as f64,
                    cy: y as f64,
                    radius: 71.,
                    confidence: score as f64 / (96. * 20.),
                });
            }
        }
    }
    result
}

#[test]
fn stretched_map_edges_use_logical_square() {
    use crate::geometry::{AspectMode, FrameGeometry};
    let pack = crate::layout::Pack::default();
    let geometry = FrameGeometry::new(640, 360, AspectMode::Stretch4x3);
    let (x, y, w, h) = crate::layout::bounds_with_geometry(geometry, pack.big_map).unwrap();
    let mut img = RgbImage::new(640, 360);
    image::imageops::replace(
        &mut img,
        &RgbImage::from_pixel(w, h, image::Rgb([100; 3])),
        x as i64,
        y as i64,
    );
    assert!(is_big_map_frame_with_geometry(&img, &pack, geometry));
}

#[test]
fn shaded_disc_requires_map_footer() {
    let mut img = RgbImage::from_fn(960, 540, |x, y| {
        let dx = (x as f64 - 480.) / 476.;
        let dy = (y as f64 - 254.) / 420.;
        image::Rgb([if dx.hypot(dy) < 71. / 240. { 100 } else { 65 }; 3])
    });
    assert!(shaded_first_zone(&img).is_none());
    for x in 0..960 {
        img.put_pixel(x, 506, image::Rgb([0; 3]));
    }
    let r = shaded_first_zone(&img).unwrap();
    assert!((r.cx - 120.).abs() < 3. && (r.cy - 120.).abs() < 3.);
    assert!(shaded_first_zone(&RgbImage::new(960, 540)).is_none());
}
