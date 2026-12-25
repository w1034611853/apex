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
    prior: Option<(u32, u32)>,
}
impl Tracker {
    pub fn new(map: &GrayImage) -> Self {
        Self {
            fine: edges(map, 1),
            coarse: edges(&image::imageops::blur(map, 2.0), 4),
            prior: None,
        }
    }
    pub fn locate(&mut self, t: &GrayImage) -> Option<Fix> {
        let (w, h) = t.dimensions();
        if w.min(h) < 16 {
            return None;
        }
        let xmax = self.fine.width().checked_sub(w)?;
        let ymax = self.fine.height().checked_sub(h)?;
        let fine = edges(t, 1);
        let coarse = edges(&image::imageops::blur(t, 2.0), 4);
        let step = (w.min(h) / 32).clamp(1, 6);
        let search = |prior: Option<(u32, u32)>| {
            let r = w / 2;
            let (l, u, right, bottom) = prior.map_or((0, 0, xmax, ymax), |(x, y)| {
                (
                    x.saturating_sub(r),
                    y.saturating_sub(r),
                    (x + r).min(xmax),
                    (y + r).min(ymax),
                )
            });
            let mut best = [(-1f32, 0, 0); 8];
            let stride = (w.min(h) / 16).max(1);
            for y in (u..=bottom).step_by(step as usize) {
                for x in (l..=right).step_by(step as usize) {
                    let score = ncc(&self.coarse, &coarse, x, y, stride);
                    if score > best[0].0 {
                        best[0] = (score, x, y);
                        best.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                    }
                }
            }
            let mut peak = (0., 0, 0);
            for (_, x, y) in best {
                for j in y.saturating_sub(step - 1)..=(y + step - 1).min(ymax) {
                    for i in x.saturating_sub(step - 1)..=(x + step - 1).min(xmax) {
                        let c = ncc(&self.fine, &fine, i, j, (w.min(h) / 48).max(1));
                        if c > peak.0 {
                            peak = (c, i, j)
                        }
                    }
                }
            }
            peak
        };
        let mut p = search(self.prior);
        if self.prior.is_some() && p.0 < 0.45 {
            p = search(None)
        }
        let (c, x, y) = p;
        self.prior = (c >= 0.38).then_some((x, y));
        self.prior.map(|_| Fix {
            x: x as f32 + w as f32 / 2.,
            y: y as f32 + h as f32 / 2.,
            confidence: c,
        })
    }
}
fn ncc(m: &GrayImage, t: &GrayImage, x: u32, y: u32, s: u32) -> f32 {
    let (mut a, mut b, mut aa, mut bb, mut ab, mut n) = (0., 0., 0., 0., 0., 0.);
    for j in (2..t.height() - 4).step_by(s as usize) {
        for i in (2..t.width() - 4).step_by(s as usize) {
            let u = m.as_raw()[((y + j) * m.width() + x + i) as usize] as f32;
            let v = t.as_raw()[(j * t.width() + i) as usize] as f32;
            a += u;
            b += v;
            aa += u * u;
            bb += v * v;
            ab += u * v;
            n += 1.;
        }
    }
    (ab - a * b / n)
        / ((aa - a * a / n).max(0.) * (bb - b * b / n).max(0.))
            .sqrt()
            .max(1.)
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
