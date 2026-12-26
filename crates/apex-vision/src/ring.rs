use image::RgbImage;
use serde::Serialize;
#[derive(Serialize, Debug)]
pub struct Ring {
    pub cx: f64,
    pub cy: f64,
    pub radius: f64,
    pub confidence: f64,
}
type Point = (f64, f64);
// Centered normal equations for x²+y² = 2ax + 2by + c.
fn fit(p: &[Point]) -> Option<Ring> {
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
        yz += b * z
    }
    let d = 2. * (xx * yy - xy * xy);
    if d < 1e-6 {
        return None;
    }
    let a = (xz * yy - yz * xy) / d;
    let b = (yz * xx - xz * xy) / d;
    Some(Ring {
        cx: x + a,
        cy: y + b,
        radius: ((xx + yy) / n + a * a + b * b).sqrt(),
        confidence: 0.,
    })
}
pub fn detect(img: &RgbImage) -> Option<Ring> {
    let mut groups = [vec![], vec![]];
    for (x, y, c) in img.enumerate_pixels() {
        let [r, g, b] = c.0;
        if r.min(g).min(b) > 220 {
            groups[0].push((x as f64, y as f64))
        } else if r > 210 && (75..200).contains(&g) && b < 90 {
            groups[1].push((x as f64, y as f64))
        }
    }
    let mut best = None;
    let mut seed = 17u64;
    for points in groups {
        if points.len() < 24 {
            continue;
        }
        let mut pick = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            points[(seed >> 32) as usize % points.len()]
        };
        let near = |r: &Ring, (x, y): Point| ((x - r.cx).hypot(y - r.cy) - r.radius).abs() < 3.;
        let sample = points.iter().step_by((points.len() / 3000).max(1));
        let candidate = (0..160)
            .filter_map(|_| fit(&[pick(), pick(), pick()]))
            .filter(|r| r.radius >= 6. && r.radius <= img.width().max(img.height()) as f64)
            .max_by_key(|r| sample.clone().filter(|&&p| near(r, p)).count());
        if let Some(c) = candidate {
            let support: Vec<_> = points.iter().copied().filter(|&p| near(&c, p)).collect();
            if let Some(mut r) = fit(&support) {
                let mut bins = [false; 36];
                for &(x, y) in &support {
                    bins[(((y - r.cy).atan2(x - r.cx).to_degrees() + 180.) / 10.) as usize % 36] =
                        true
                }
                r.confidence = bins.iter().filter(|&&v| v).count() as f64 / 36.
                    * support.len() as f64
                    / points.len() as f64;
                if r.confidence > 0.12
                    && best
                        .as_ref()
                        .is_none_or(|b: &Ring| b.confidence < r.confidence)
                {
                    best = Some(r)
                }
            }
        }
    }
    best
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
