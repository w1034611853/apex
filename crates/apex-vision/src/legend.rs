//! Legend Select and local gameplay HUD. No player data or artwork is embedded.
use crate::{
    geometry::{FrameGeometry, unstretch_roi_rgb},
    summary_ocr::OcrBackend,
};
#[cfg(test)]
use image::imageops;
use image::{Rgb, RgbImage};

struct Reference {
    en: &'static str,
    zh: &'static str,
    portrait: [i8; 400],
    q: [i8; 256],
    z: [i8; 256],
}
include!("legend_features.rs");

pub fn is_anonymous_account_name(name: &str) -> bool {
    let name = name.trim();
    ROSTER.iter().any(|legend| {
        if let Some(suffix) = name.strip_prefix(legend.zh) {
            let length = suffix.chars().count();
            return (3..=6).contains(&length)
                && suffix.chars().any(|c| c.is_ascii_digit())
                && suffix.chars().all(char::is_alphanumeric);
        }
        let english = legend.en.replace(' ', "");
        let Some(prefix) = name.get(..english.len()) else {
            return false;
        };
        let Some(suffix) = name.get(english.len()..) else {
            return false;
        };
        prefix.eq_ignore_ascii_case(&english)
            && suffix.len() == 4
            && suffix.chars().all(|c| c.is_ascii_digit())
    })
}

#[derive(Clone, Copy)]
enum Anchor {
    Portrait,
    Tactical,
    Ultimate,
}

#[derive(Default)]
struct Scores([f32; 28]);

impl Scores {
    // Normalized correlation is invariant to brightness and contrast (hover
    // tint, ability cooldown). Search each alignment before comparing legends.
    fn sample(&mut self, img: &RgbImage, anchor: Anchor, center: (f32, f32), size: (f32, f32)) {
        let n = if matches!(anchor, Anchor::Portrait) {
            20
        } else {
            16
        };
        let (w, h) = size;
        let (x, y) = (center.0 - w / 2., center.1 - h / 2.);
        if x < 0. || y < 0. || x + w >= img.width() as f32 || y + h >= img.height() as f32 {
            return;
        }
        let mut pixels = [0i32; 400];
        let mut sum = 0;
        for j in 0..n {
            for i in 0..n {
                let mut luma = 0;
                for dy in [0.25, 0.75] {
                    for dx in [0.25, 0.75] {
                        let [r, g, b] = img
                            .get_pixel(
                                (x + (i as f32 + dx) * w / n as f32) as u32,
                                (y + (j as f32 + dy) * h / n as f32) as u32,
                            )
                            .0;
                        luma += 77 * r as i32 + 150 * g as i32 + 29 * b as i32;
                    }
                }
                pixels[j * n + i] = luma >> 10;
                sum += luma >> 10;
            }
        }
        let pixels = &mut pixels[..n * n];
        let mut energy = 0;
        for v in pixels.iter_mut() {
            *v -= sum / (n * n) as i32;
            energy += *v * *v;
        }
        if energy < (n * n) as i32 * 64 {
            return;
        }
        let norm = (energy as f32).sqrt() * 450.;
        for (score, r) in self.0.iter_mut().zip(&ROSTER) {
            let template: &[i8] = match anchor {
                Anchor::Portrait => &r.portrait,
                Anchor::Tactical => &r.q,
                Anchor::Ultimate => &r.z,
            };
            let dot: i32 = pixels
                .iter()
                .zip(template)
                .map(|(v, t)| v * (*t as i32))
                .sum();
            *score = score.max(dot as f32 / norm);
        }
    }
    fn winner(&self, min: f32, margin: f32) -> Option<&'static str> {
        let (i, &best) = self
            .0
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))?;
        (best >= min
            && self
                .0
                .iter()
                .enumerate()
                .all(|(j, v)| i == j || best - v >= margin))
        .then_some(ROSTER[i].zh)
    }
}

// Both layouts use the same face crop, with small per-legend offsets.
// Units below are 1080p HUD pixels relative to the face.
fn portrait(img: &RgbImage, x: f32, y: f32, sx: f32, sy: f32) -> Option<&'static str> {
    let mut scores = Scores::default();
    for dx in [-9., -6., -3., 0., 3., 6.] {
        for dy in [-3., 0., 3.] {
            for scale in [0.95, 1.05] {
                scores.sample(
                    img,
                    Anchor::Portrait,
                    (x + dx * sx, y + dy * sy),
                    (45. * scale * sx, 42. * scale * sy),
                );
            }
        }
    }
    scores.winner(0.68, 0.13)
}

pub fn hud_portrait(img: &RgbImage, g: FrameGeometry) -> Option<&'static str> {
    let sy = g.frame_height as f32 / 1080.;
    let sx = sy * g.horizontal_stretch_factor;
    portrait(img, 125. * sx, 988. * sy, sx, sy)
}

pub fn abilities(img: &RgbImage, g: FrameGeometry) -> Option<&'static str> {
    let sy = g.frame_height as f32 / 1080.;
    let sx = sy * g.horizontal_stretch_factor;
    let mut q = Scores::default();
    let mut z = Scores::default();
    // Current HUDs can show one or two tactical charges in either slot.
    for x in [593.5, 600., 604.5, 646., 652., 658., 664.] {
        for w in [32., 35., 42.] {
            q.sample(
                img,
                Anchor::Tactical,
                (x * sx, 1001. * sy),
                (w * sx, w * sy),
            );
        }
    }
    for y in [979., 983.] {
        for w in [57., 61., 70.] {
            z.sample(
                img,
                Anchor::Ultimate,
                (g.frame_width as f32 / 2., y * sy),
                (w * sx, w * sy),
            );
        }
    }
    match (q.winner(0.72, 0.14), z.winner(0.64, 0.12)) {
        (Some(a), Some(b)) if a != b => None,
        (a, b) => a.or(b),
    }
}

fn amber([r, g, b]: [u8; 3]) -> bool {
    r > 160 && g > 100 && r.saturating_sub(g) > 30 && g.saturating_sub(b) > 65
}

fn local_name_ink([r, g, b]: [u8; 3]) -> bool {
    r > 100 && g > 110 && r.min(g).saturating_sub(b) > 40 && r.max(g) - r.min(g) < 110
}

#[derive(Debug, Clone)]
pub struct SelectRow {
    pub legend: Option<&'static str>,
    pub local: bool,
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
    stretch_factor: f32,
}
fn clean_username(raw: String) -> Option<String> {
    let text = raw.split_whitespace().collect::<String>();
    (!text.is_empty() && text.chars().count() <= 40).then_some(text)
}

fn logical_crop(img: &RgbImage, rect: (u32, u32, u32, u32), stretch: f32) -> Option<RgbImage> {
    let (pixels, width, height) = unstretch_roi_rgb(img.as_raw(), img.width(), rect, stretch);
    RgbImage::from_raw(width, height, pixels)
}

fn read_username(
    crop: &RgbImage,
    ocr: &dyn OcrBackend,
    ink: impl Fn([u8; 3]) -> bool,
) -> Option<String> {
    if let Some(name) = ocr.recognize_username(crop).ok().and_then(clean_username) {
        return Some(name);
    }
    let mask = RgbImage::from_fn(crop.width(), crop.height(), |x, y| {
        if ink(crop.get_pixel(x, y).0) {
            Rgb([0; 3])
        } else {
            Rgb([255; 3])
        }
    });
    ocr.recognize_username(&mask).ok().and_then(clean_username)
}

impl SelectRow {
    fn central_select_card(&self, img: &RgbImage) -> bool {
        self.x >= img.width() as f32 * 0.12 && self.y < img.height() as f32 * 0.78
    }

    // Coordinates relative to the top rail, in units of its width.
    fn pixel(&self, img: &RgbImage, x: f32, y: f32) -> [u8; 3] {
        let (x, y) = (self.x + x * self.sx, self.y + y * self.sy);
        if x < 0. || y < 0. {
            return [0; 3];
        }
        img.get_pixel_checked(x as u32, y as u32)
            .map_or([0; 3], |p| p.0)
    }
    fn ink(&self, img: &RgbImage) -> Option<(u32, u32, u32, u32)> {
        let left = (self.x + 1.25 * self.sx) as u32;
        let right = img.width().min((self.x + 4.8 * self.sx) as u32);
        let top = self.y as u32;
        let bottom = img.height().min((self.y + 0.26 * self.sy) as u32);
        let (mut first, mut last, mut count) = (right, 0, 0);
        for x in left..right {
            if last > 0 && x - last > (self.sx * 0.18).ceil() as u32 {
                break;
            }
            for y in top..bottom {
                if local_name_ink(img.get_pixel(x, y).0) {
                    first = first.min(x);
                    last = x;
                    count += 1;
                }
            }
        }
        (first as f32 <= self.x + 1.48 * self.sx
            && last > first
            && count >= 4
            && count as f32 > self.sx * self.sy * 0.003
            // A solid colored backdrop behind the Q-key plate is not text.
            && count * 4 < (last-first+1)*(bottom-top)*3)
            .then_some((first, top, last, bottom))
    }
    pub fn username(
        &self,
        img: &RgbImage,
        geometry: FrameGeometry,
        ocr: &dyn OcrBackend,
    ) -> Option<String> {
        let (x, y, end, bottom) = self.ink(img)?;
        let margin = (geometry.frame_height as f32 / 270.0).round().max(1.0) as u32;
        let left = x.saturating_sub(margin);
        let top = y.saturating_sub(margin);
        let right = (end + margin + 1).min(img.width());
        let bottom = (bottom + margin).min(img.height());
        let crop = logical_crop(
            img,
            (left, top, right - left, bottom - top),
            self.stretch_factor,
        )?;
        read_username(&crop, ocr, local_name_ink)
    }
    pub fn teammate_username(
        &self,
        img: &RgbImage,
        geometry: FrameGeometry,
        ocr: &dyn OcrBackend,
    ) -> Option<String> {
        let left = (self.x + 1.15 * self.sx).max(0.) as u32;
        let right = img.width().min((self.x + 4.9 * self.sx).max(0.) as u32);
        let margin = (geometry.frame_height as f32 / 270.0).round().max(1.0) as u32;
        let top = (self.y - margin as f32).max(0.) as u32;
        let bottom = img
            .height()
            .min((self.y + 0.30 * self.sy + margin as f32).max(0.) as u32);
        if left >= right || top >= bottom {
            return None;
        }
        let crop = logical_crop(
            img,
            (left, top, right - left, bottom - top),
            self.stretch_factor,
        )?;
        read_username(&crop, ocr, |pixel| {
            let [r, g, b] = pixel;
            amber(pixel) || r.min(g).min(b) > 140 && r.max(g).max(b) - r.min(g).min(b) < 80
        })
    }
    fn roman_runs(&self, img: &RgbImage, y: i32) -> Vec<(i32, i32)> {
        let mut runs = Vec::new();
        let mut start = None;
        for x in -153..=-107 {
            let ink = x != -107
                && self
                    .pixel(img, x as f32 / 150., y as f32 / 150.)
                    .iter()
                    .all(|&v| v > 155);
            match (start, ink) {
                (None, true) => start = Some(x),
                (Some(first), false) => {
                    if x - first >= 2 {
                        runs.push((first, x - 1));
                    }
                    start = None;
                }
                _ => {}
            }
        }
        runs
    }

    fn roman(&self, img: &RgbImage) -> Option<&'static str> {
        let scans = (96..=122)
            .map(|y| self.roman_runs(img, y))
            .collect::<Vec<_>>();
        let center = |run: &(i32, i32)| (run.0 + run.1) as f32 / 2.;
        let aligned = |a: &(i32, i32), b: &(i32, i32)| (center(a) - center(b)).abs() <= 5.;
        let narrow = |run: &(i32, i32)| run.1 - run.0 < 6;
        let mut converging = false;
        for (i, upper) in scans.iter().enumerate() {
            let [a, b, c] = upper.as_slice() else {
                continue;
            };
            if !upper.iter().all(narrow) {
                continue;
            }
            for (j, middle) in scans.iter().enumerate().skip(i + 1).take(6) {
                let [ma, mb, mc] = middle.as_slice() else {
                    continue;
                };
                if !middle.iter().all(narrow) {
                    continue;
                }
                let separation = |b: &(i32, i32), c: &(i32, i32)| center(c) - center(b);
                if !aligned(a, ma)
                    || !aligned(b, mb)
                    || !aligned(c, mc)
                    || separation(b, c) - separation(mb, mc) <= 1.
                {
                    continue;
                }
                converging = true;
                for lower in scans.iter().skip(j + 1).take(8) {
                    let [la, lv] = lower.as_slice() else { continue };
                    if aligned(a, la) && (center(lv) - (center(mb) + center(mc)) / 2.).abs() <= 7. {
                        return Some("IV");
                    }
                }
            }
        }
        if converging {
            return None;
        }
        let streak = |count: usize| {
            let mut best = 0;
            for start in 0..scans.len() {
                let first = &scans[start];
                if first.len() != count {
                    continue;
                }
                let length = scans[start..]
                    .iter()
                    .take_while(|current| {
                        current.len() == count
                            && current.iter().zip(first).all(|(a, b)| aligned(a, b))
                    })
                    .count();
                best = best.max(length);
            }
            best
        };
        let divisions = [streak(1), streak(2), streak(3)];
        let (index, &support) = divisions.iter().enumerate().max_by_key(|(_, v)| *v)?;
        (support >= 4).then_some(["I", "II", "III"][index])
    }

    pub fn rank(&self, img: &RgbImage) -> Option<String> {
        // Only return tiers with a distinct badge palette and visible division.
        if self.sy < 36. {
            return None;
        }
        let mut colors = [0; 3];
        for y in 10..56 {
            for x in -125..-53 {
                let [r, g, b] = self.pixel(img, x as f32 / 100., y as f32 / 100.);
                if b > 110 && b.saturating_sub(g) > 28 && b.saturating_sub(r) > 45 {
                    colors[0] += 1
                } else if g > 100 && g.saturating_sub(r) > 32 && b.saturating_sub(r) > 28 {
                    colors[1] += 1
                } else if r > 145 && g > 95 && g.saturating_sub(b) > 40 {
                    colors[2] += 1
                }
            }
        }
        let (i, &count) = colors.iter().enumerate().max_by_key(|(_, v)| *v)?;
        if count < 210 {
            return None;
        }
        Some(format!(
            "{} {}",
            ["钻石", "白金", "黄金"][i],
            self.roman(img)?
        ))
    }
}

// A thin horizontal rail followed by a hooked left edge. Search by shape,
// not a fixed squad size, absolute screen location or player name.
pub fn select_rows(img: &RgbImage, g: FrameGeometry) -> Vec<SelectRow> {
    let mut rows: Vec<SelectRow> = Vec::new();
    let min = (img.height() / 28).max(15);
    let rail = |[r, g, b]: [u8; 3]| {
        if r.min(g).min(b) > 138 && r.max(g).max(b) - r.min(g).min(b) < 45 {
            1
        } else if g > 130 && b > 125 && r < 85 {
            2
        } else if g > 135 && r > 85 && b < 70 {
            3
        } else if amber([r, g, b]) {
            4
        } else {
            0
        }
    };
    for y in 0..img.height() {
        let mut x = 0;
        while x + min < img.width() {
            let color = rail(img.get_pixel(x, y).0);
            if color == 0 {
                x += 1;
                continue;
            }
            let left = x;
            x += 1;
            while x < img.width() && rail(img.get_pixel(x, y).0) == color {
                x += 1
            }
            let w = x - left;
            if w < min || w > img.height() / 3 || left < w / 6 || x + w / 3 >= img.width() {
                continue;
            }
            let sx = w as f32;
            if rows
                .iter()
                .any(|r| (r.y - y as f32).abs() < sx * 0.5 && (r.x - left as f32).abs() < sx * 0.5)
            {
                continue;
            }
            let factors = [g.horizontal_stretch_factor, 10. / 9., 4. / 3.];
            let count = if g.aspect_mode == crate::geometry::AspectMode::Auto {
                3
            } else {
                1
            };
            for factor in &factors[..count] {
                let mut row = SelectRow {
                    x: left as f32,
                    y: y as f32,
                    sx,
                    sy: sx / factor,
                    stretch_factor: *factor,
                    local: false,
                    legend: None,
                };
                let edge = [
                    (-0.02, 0.09),
                    (-0.07, 0.17),
                    (0.01, 0.30),
                    (0.11, 0.45),
                    (0.21, 0.60),
                    (0.31, 0.75),
                ];
                if edge
                    .iter()
                    .filter(|&&(u, v)| {
                        [-0.02, 0., 0.02]
                            .iter()
                            .any(|d| rail(row.pixel(img, u + d, v)) == color)
                    })
                    .count()
                    < 5
                {
                    continue;
                }
                // Exclude solid surfaces and long horizontal scenery.
                if [(0.10, 0.11), (0.12, 0.22), (0.18, 0.34)]
                    .iter()
                    .any(|&(u, v)| rail(row.pixel(img, u, v)) == color)
                {
                    continue;
                }
                // The bottom rail extends to the colored squad number.
                if !(79..=86).any(|v| {
                    [0.46, 0.63, 0.79]
                        .iter()
                        .all(|&u| rail(row.pixel(img, u, v as f32 / 100.)) == color)
                }) {
                    continue;
                }
                row.local = row.ink(img).is_some();
                row.legend = portrait(
                    img,
                    row.x + 0.67 * sx,
                    row.y + 0.34 * row.sy,
                    sx / 75.,
                    row.sy / 75.,
                );
                rows.push(row);
                if rows.len() == 3 {
                    return rows;
                }
                break;
            }
        }
    }
    rows
}

pub fn self_row(img: &RgbImage, g: FrameGeometry) -> Option<SelectRow> {
    let mut local = select_rows(img, g)
        .into_iter()
        .filter(|row| row.local && row.central_select_card(img));
    let row = local.next()?;
    local.next().is_none().then_some(row)
}

pub fn local_squad_card_count(img: &RgbImage, g: FrameGeometry) -> Option<usize> {
    let rows = select_rows(img, g);
    let mut local = rows
        .iter()
        .filter(|row| row.local && row.central_select_card(img));
    (local.next().is_some() && local.next().is_none()).then_some(rows.len())
}

/// The large heading can describe somebody else's turn. Only use an exact
/// roster name to corroborate the local portrait, never as an independent pick.
pub fn heading(img: &RgbImage, ocr: &dyn OcrBackend) -> Option<&'static str> {
    ocr.recognize_boxes(img)
        .ok()?
        .iter()
        .filter(|b| b.y < 0.4 && b.h >= 0.035)
        .find_map(|b| {
            let name = b.text.split_whitespace().collect::<String>();
            ROSTER
                .iter()
                .find(|r| name == r.zh || name.eq_ignore_ascii_case(&r.en.replace(' ', "")))
                .map(|r| r.zh)
        })
}

#[derive(Default)]
pub struct Consensus {
    candidate: Option<(&'static str, i64)>,
    confirmed: Option<&'static str>,
}
impl Consensus {
    pub fn observe(&mut self, t: i64, name: Option<&'static str>) -> Option<&'static str> {
        if let Some(name) = name {
            if let Some((prev, at)) = self.candidate
                && prev == name
                && (250..=4000).contains(&(t - at))
            {
                self.confirmed = Some(name);
            }
            self.candidate = Some((name, t));
        }
        self.confirmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::AspectMode;

    fn squad(count: u32, local: Option<u32>) -> RgbImage {
        let mut img = RgbImage::new(720, 540);
        for row in 0..count {
            let top = 30 + row * 144;
            let rail = Rgb([203, 205, 205]);
            for y in 0..100 {
                let left = 200 + ((y as i32 - 20).abs() * 2 / 3) - 13;
                for x in left..left + 11 {
                    img.put_pixel(x as u32, top + y, rail);
                }
            }
            for y in 0..4 {
                for x in 200..320 {
                    img.put_pixel(x, top + y, rail);
                    img.put_pixel(x + 39, top + y + 98, rail);
                }
            }
            for y in top + 6..top + 23 {
                for x in 357..468 {
                    if x % 10 < 4 {
                        img.put_pixel(
                            x,
                            y,
                            if Some(row) == local {
                                Rgb([248, 168, 45])
                            } else {
                                Rgb([255; 3])
                            },
                        );
                    }
                }
            }
        }
        img
    }

    #[test]
    fn anonymous_mode_names_cover_the_full_roster_without_blocking_real_names() {
        for placeholder in [
            "变幻4010",
            "变幻8刀3",
            "变幻945J",
            "动力小子1234",
            "Alter4010",
            "Octane1234",
            "Pathfinder8821",
            "madmaggie4010",
        ] {
            assert!(is_anonymous_account_name(placeholder), "{placeholder}");
        }
        for legend in &ROSTER {
            assert!(is_anonymous_account_name(&format!("{}1234", legend.zh)));
            assert!(is_anonymous_account_name(&format!(
                "{}1234",
                legend.en.replace(' ', "")
            )));
        }
        for real_name in [
            "MisakaMikoto6606",
            "MisakaMikoto008",
            "xgboost",
            "星大派大星ovo",
            "Alter123",
            "Alter12345",
        ] {
            assert!(!is_anonymous_account_name(real_name), "{real_name}");
        }
    }

    #[test]
    fn yellow_name_in_any_row_excludes_teammates() {
        for count in 1..=3 {
            for i in 0..count {
                let img = squad(count, Some(i));
                let g = FrameGeometry::new(720, 540, AspectMode::Native);
                assert_eq!(local_squad_card_count(&img, g), Some(count as usize));
                let row = self_row(&img, g).unwrap();
                assert_eq!(row.y as u32, 30 + i * 144);
                assert_eq!(row.legend, None);
            }
        }
        assert!(
            self_row(
                &squad(3, None),
                FrameGeometry::new(720, 540, AspectMode::Native)
            )
            .is_none()
        );
        let img = imageops::resize(&squad(2, Some(1)), 960, 540, imageops::Nearest);
        assert!(self_row(&img, FrameGeometry::new(960, 540, AspectMode::Stretch4x3)).is_some());
    }

    #[test]
    fn spectator_nameplate_is_not_a_central_legend_select_card() {
        let source = squad(1, Some(0));
        let geometry = FrameGeometry::new(720, 540, AspectMode::Native);
        assert!(self_row(&source, geometry).is_some());
        let spectator = RgbImage::from_fn(720, 540, |x, y| {
            let source_x = x as i32 + 160;
            let source_y = y as i32 - 400;
            if (0..720).contains(&source_x) && (0..540).contains(&source_y) {
                *source.get_pixel(source_x as u32, source_y as u32)
            } else {
                Rgb([0; 3])
            }
        });
        for _ in 0..300 {
            assert!(self_row(&spectator, geometry).is_none());
        }
    }

    #[test]
    fn every_face_and_both_icons_discriminate_after_contrast_change() {
        for r in &ROSTER {
            for (anchor, side, descriptor) in [
                (Anchor::Portrait, 20, &r.portrait[..]),
                (Anchor::Tactical, 16, &r.q[..]),
                (Anchor::Ultimate, 16, &r.z[..]),
            ] {
                let img = RgbImage::from_fn(side + 2, side + 2, |x, y| {
                    let i = ((y % side) * side + x % side) as usize;
                    Rgb([(120 + descriptor[i] as i16 * 3 / 4 + (i % 5) as i16) as u8; 3])
                });
                let mut scores = Scores::default();
                let w = side as f32;
                scores.sample(&img, anchor, (w / 2., w / 2.), (w, w));
                assert_eq!(scores.winner(0.72, 0.14), Some(r.zh), "{}", r.en);
            }
        }
    }

    #[test]
    #[ignore = "requires APEX_LEGEND_JPEG and Tesseract"]
    fn real_amber_username_is_not_thickened_into_sixes() {
        let img = image::open(std::env::var("APEX_LEGEND_JPEG").unwrap())
            .unwrap()
            .to_rgb8();
        let row = self_row(
            &img,
            FrameGeometry::new(img.width(), img.height(), AspectMode::Auto),
        )
        .unwrap();
        assert_eq!(
            row.username(
                &img,
                FrameGeometry::new(img.width(), img.height(), AspectMode::Auto),
                &crate::summary_ocr::Tesseract
            )
            .as_deref(),
            Some("MisakaMikoto008")
        );
    }

    #[test]
    fn roman_divisions_distinguish_v_from_parallel_stems_at_every_geometry() {
        for scale in [2. / 3., 1., 4. / 3.] {
            for stretch in [1., 10. / 9., 4. / 3.] {
                for offset in [-4, 0, 4] {
                    let sy = 80. * scale;
                    let row = SelectRow {
                        legend: None,
                        local: true,
                        x: 250.,
                        y: 40.,
                        sx: sy * stretch,
                        sy,
                        stretch_factor: stretch,
                    };
                    for (expected, stems, v) in [
                        ("I", &[-137.][..], false),
                        ("II", &[-137., -122.][..], false),
                        ("III", &[-137., -125., -113.][..], false),
                        ("IV", &[-140.][..], true),
                    ] {
                        let img = RgbImage::from_fn(500, 260, |px, py| {
                            let x = (px as f32 - row.x) * 150. / row.sx;
                            let y = (py as f32 - row.y) * 150. / row.sy - offset as f32;
                            let stem = stems.iter().any(|center| {
                                ((102.0..=113.).contains(&y) && (x - center).abs() <= 2.0)
                                    || ((100.0..=101.).contains(&y) || (114.0..=115.).contains(&y))
                                        && (x - center).abs() <= 5.
                            });
                            let arm = |top: f32, bottom: f32| {
                                let t = ((y - 102.) / 12.).clamp(0., 1.);
                                (102.0..=114.).contains(&y)
                                    && (x - (top + (bottom - top) * t)).abs() <= 2.0
                            };
                            if stem || v && (arm(-130., -124.) || arm(-118., -124.)) {
                                Rgb([255; 3])
                            } else {
                                Rgb([0; 3])
                            }
                        });
                        assert_eq!(
                            row.roman(&img),
                            Some(expected),
                            "{expected} scale={scale} stretch={stretch} offset={offset}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn local_name_palette_accepts_green_and_amber_but_not_white() {
        assert!(local_name_ink([139, 168, 78]));
        assert!(local_name_ink([248, 168, 45]));
        assert!(!local_name_ink([220, 220, 220]));
    }

    #[test]
    #[ignore = "requires APEX_LEGEND_RANK_JPEG"]
    fn real_squad_rank_badges_read_all_three_divisions() {
        fn assert_ranks(img: &RgbImage) {
            let g = FrameGeometry::new(img.width(), img.height(), AspectMode::Auto);
            let rows = select_rows(img, g);
            assert_eq!(rows.len(), 3, "{}x{}", img.width(), img.height());
            assert_eq!(
                rows.iter().map(|row| row.rank(img)).collect::<Vec<_>>(),
                [
                    Some("白金 II".into()),
                    Some("白金 IV".into()),
                    Some("钻石 IV".into())
                ],
                "{}x{}",
                img.width(),
                img.height()
            );
            assert!(rows[2].local, "{}x{}", img.width(), img.height());
        }

        let img = image::open(std::env::var("APEX_LEGEND_RANK_JPEG").unwrap())
            .unwrap()
            .to_rgb8();
        assert_ranks(&img);
        let g = FrameGeometry::new(img.width(), img.height(), AspectMode::Auto);
        let rows = select_rows(&img, g);
        let ocr = crate::summary_ocr::default_ocr_backend();
        assert_eq!(
            [
                rows[0].teammate_username(&img, g, &ocr),
                rows[1].teammate_username(&img, g, &ocr),
                rows[2].username(&img, g, &ocr),
            ],
            [
                Some("prism_2719".into()),
                Some("秀！胖次！".into()),
                Some("MisakaMikoto6606".into())
            ]
        );
        for (width, height) in [(1280, 720), (1920, 1080), (2560, 1440)] {
            assert_ranks(&imageops::resize(&img, width, height, imageops::Triangle));
        }
    }

    #[test]
    #[ignore = "requires APEX_HUD_JPEG"]
    fn real_outplayed_hud_recognizes_legend() {
        let img = image::open(std::env::var("APEX_HUD_JPEG").unwrap())
            .unwrap()
            .to_rgb8();
        let g = FrameGeometry::new(img.width(), img.height(), AspectMode::Auto);
        assert_eq!(
            hud_portrait(&img, g).or_else(|| abilities(&img, g)),
            Some("动力小子")
        );
    }

    #[test]
    fn rejects_weak_ambiguous_or_single_frame_evidence() {
        let mut scores = Scores::default();
        scores.0[3] = 0.51;
        assert_eq!(scores.winner(0.68, 0.13), None);
        scores.0[3] = 0.9;
        scores.0[7] = 0.81;
        assert_eq!(scores.winner(0.68, 0.13), None);
        let mut votes = Consensus::default();
        assert_eq!(votes.observe(0, Some("恶灵")), None);
        assert_eq!(votes.observe(1000, Some("亡灵")), None);
        assert_eq!(votes.observe(6000, Some("亡灵")), None);
        assert_eq!(votes.observe(7000, Some("亡灵")), Some("亡灵"));
    }
}
