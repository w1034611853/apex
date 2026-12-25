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
    let Some((x, y, w, h)) = crate::layout::bounds(img.width(), img.height(), layout.big_map)
    else {
        return false;
    };
    let d = (w / 50).max(1);
    if w < 32 || w.abs_diff(h) > 1 || x < d || x + w + d > img.width() {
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
