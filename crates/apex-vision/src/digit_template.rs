//! Small pooled ink-density profiles. Each cell stores the mean foreground
//! coverage of a normalized 4x4 patch (0..16), averaged by glyph and font.
//! Only the numeric features are embedded, no frames or player identifiers.
use crate::summary_ocr::{SummaryStats, card_counts, card_damage};
use image::{GrayImage, RgbImage, imageops};

fn runs(width: u32, height: u32, ink: impl Fn(u32, u32) -> bool) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut left = None;
    for x in 0..=width {
        if x < width && (0..height).filter(|&y| ink(x, y)).take(2).count() == 2 {
            left.get_or_insert(x);
        } else if let Some(l) = left.take() {
            out.push((l, x));
        }
    }
    out
}

fn glyph(w: u32, h: u32, ink: impl Fn(u32, u32) -> bool, font: &[[u8; 80]]) -> Option<usize> {
    glyph_with_limit(w, h, ink, font, 1800)
}

fn glyph_with_limit(
    w: u32,
    h: u32,
    ink: impl Fn(u32, u32) -> bool,
    font: &[[u8; 80]],
    limit: u32,
) -> Option<usize> {
    let mut profile = [0u8; 80];
    for y in 0..40 {
        for x in 0..32 {
            profile[(y / 4 * 8 + x / 4) as usize] +=
                u8::from(ink((2 * x + 1) * w / 64, (2 * y + 1) * h / 80));
        }
    }
    let mut best = (u32::MAX, 0);
    let mut second = u32::MAX;
    for (i, model) in font.iter().enumerate() {
        let cost = model
            .iter()
            .zip(profile)
            .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2))
            .sum();
        if cost < best.0 {
            second = best.0;
            best = (cost, i);
        } else {
            second = second.min(cost);
        }
    }
    (best.0 < limit && second - best.0 > 180).then_some(best.1)
}

// Ranked uses black digits on the white participation plate. The icon
// ends about 48 pixels after the assist, even as the entire row moves.
pub(crate) fn participations(gray: &GrayImage, assist_end: u32) -> Option<i64> {
    let start = assist_end + 50;
    let ink = |x, y| gray.get_pixel(start + x, 77 + y)[0] < 145;
    let mut value = None;
    for (l, r) in runs(27, 12, ink) {
        if l > 14 {
            break;
        }
        let w = r - l;
        if w == 1 {
            continue;
        }
        if !(2..=10).contains(&w) || value.is_none() && l > 6 {
            return None;
        }
        let digit = if w <= 4 {
            (l..r)
                .any(|x| (0..12).filter(|&y| ink(x, y)).count() >= 9)
                .then_some(1)?
        } else {
            glyph_with_limit(w, 12, |x, y| ink(l + x, y), &HUD, 3600)?
        };
        value = Some(value.unwrap_or(0) * 10 + digit as i64);
    }
    value.filter(|v| *v <= 60)
}

pub(crate) fn damage(gray: &GrayImage, start: u32) -> Option<i64> {
    damage_with_limit(gray, start, false)
}

pub(crate) fn damage_tail(gray: &GrayImage, start: u32) -> Option<i64> {
    damage_with_limit(gray, start, true)
}

fn damage_with_limit(gray: &GrayImage, start: u32, tail: bool) -> Option<i64> {
    // Bright sky shows through the plate and fills the upper bowl of 6.
    // Estimate the background just above the digits and keep 60 levels
    // of contrast. Broken runs still fall through to the OCR backend.
    let background = (start..373)
        .map(|x| u32::from(gray.get_pixel(x, 74)[0]))
        .sum::<u32>()
        / (373 - start);
    let threshold = (background + 60).clamp(190, 215) as u8;
    let ink = |x, y| gray.get_pixel(start + x, 77 + y)[0] > threshold;
    let mut digits = String::new();
    for (l, r) in runs(373 - start, 12, ink) {
        let read = |l: u32, r: u32| {
            let w = r - l;
            if !(3..=11).contains(&w) {
                return None;
            }
            let d = glyph_with_limit(
                w,
                12,
                |x, y| ink(l + x, y),
                &HUD,
                if tail { 2600 } else { 1800 },
            )?;
            ((w <= 6) == (d == 1)).then_some(char::from(b'0' + d as u8))
        };
        if let Some(d) = read(l, r) {
            digits.push(d);
        } else if tail && digits.is_empty() && r - l < 3 {
            continue;
        } else if (12..=21).contains(&(r - l)) {
            // Compression can bridge the gap between a wide digit and a 1.
            let (a, b) = (l + 3..=r - 3)
                .filter_map(|x| Some((read(l, x)?, read(x, r)?)))
                .next()?;
            digits.push(a);
            digits.push(b);
        } else {
            return None;
        }
    }
    if digits.len() > 4 {
        return None;
    }
    card_damage(&digits)
}

/// The center player's K/A/N row is orange and contains two slashes.
/// A white damage row alone is insufficient evidence of a player card.
pub fn player_card(img: &RgbImage) -> Option<SummaryStats> {
    let (w, h) = img.dimensions();
    if h < 720 || w * 9 != h * 16 {
        return None;
    }
    let orange =
        |[r, g, b]: [u8; 3]| r > 145 && r.saturating_sub(g) > 38 && g.saturating_sub(b) > 30;
    if !(763..780).any(|x| {
        (428..448)
            .step_by(3)
            .any(|y| orange(img.get_pixel(x * w / 1920, y * h / 1080).0))
    }) {
        return None;
    }
    let roi = imageops::crop_imm(
        img,
        756 * w / 1920,
        428 * h / 1080,
        124 * w / 1920,
        82 * h / 1080,
    )
    .to_image();
    let card = imageops::resize(&roi, 124, 82, imageops::Triangle);
    let row = |counts: bool| -> Option<String> {
        let ink = |x, y| {
            if counts {
                orange(card.get_pixel(x, y).0)
            } else {
                card.get_pixel(x, 62 + y).0.iter().all(|&v| v > 148)
            }
        };
        let mut text = String::new();
        let mut end = 0;
        for (l, r) in runs(if counts { 124 } else { 90 }, 20, ink) {
            if l > end + 10 {
                break;
            }
            let w = r - l;
            if !counts && w <= 4 && text.len() == 1 && !(0..12).any(|y| ink(l, y)) {
                text.push(',');
            } else if (13..=18).contains(&w)
                && (5..=7).any(|a| {
                    (5..=7).any(|b| {
                        // A faint bridge can join two narrow ones. Require two
                        // independently matched stems and a sparse valley.
                        a + b < w
                            && (l + a..r - b).all(|x| (0..20).filter(|&y| ink(x, y)).count() <= 4)
                            && glyph(a, 20, |x, y| ink(l + x, y), &CARD) == Some(2)
                            && glyph(b, 20, |x, y| ink(r - b + x, y), &CARD) == Some(2)
                    })
                })
            {
                text.push_str("11");
            } else {
                if !(5..=16).contains(&w) {
                    return None;
                }
                let d = glyph(w, 20, |x, y| ink(l + x, y), &CARD)?;
                if (w <= 10) != (d == 0 || d == 2) {
                    return None;
                }
                text.push(char::from(b'/' + d as u8));
            }
            end = r;
        }
        Some(text)
    };
    let [kills, assists, knocks] = card_counts(&row(true)?)?;
    Some(SummaryStats {
        kills: Some(kills),
        assists: Some(assists),
        knocks: Some(knocks),
        damage: row(false).and_then(|v| card_damage(&v)),
        ..Default::default()
    })
}
#[rustfmt::skip]
const CARD: [[u8;80];11] = [
    [0,0,0,0,0,0,6,8,0,0,0,0,2,8,16,16,0,0,0,0,8,16,16,6,0,0,0,2,16,16,11,0,0,0,3,9,16,15,0,0,0,0,9,16,16,5,0,0,0,3,16,16,10,0,0,0,3,9,16,15,0,0,0,0,9,16,15,5,0,0,0,0,16,16,7,0,0,0,0,0], // /
    [0,8,13,16,16,14,8,2,12,16,10,8,8,10,16,12,16,11,1,0,0,0,8,16,16,11,1,0,0,0,8,16,16,11,1,0,0,0,8,16,16,11,1,0,0,0,8,16,16,11,1,0,0,0,8,16,16,11,1,0,0,0,8,16,12,15,8,5,4,7,13,14,3,13,16,16,16,16,14,4], // 0
    [8,8,8,8,8,8,7,4,8,8,9,14,16,16,16,16,0,0,2,8,12,15,16,16,0,0,2,8,12,15,16,16,0,0,2,8,12,15,16,16,0,0,2,8,12,15,16,16,0,0,2,8,12,15,16,16,0,0,2,8,12,15,16,16,0,0,2,8,12,15,16,16,0,0,1,4,11,15,14,9], // 1
    [3,7,12,16,16,11,7,2,14,15,9,8,8,11,15,13,16,12,0,0,0,0,12,16,7,4,0,0,0,0,12,15,0,0,0,0,0,11,16,9,0,0,0,2,14,16,7,0,0,0,4,16,16,3,0,0,0,8,16,11,1,0,0,0,12,16,15,8,8,8,8,6,15,16,16,16,16,16,16,13], // 2
    [5,8,8,8,8,8,8,6,5,8,8,8,9,15,16,9,0,0,0,0,12,16,8,0,0,0,1,9,16,7,0,0,0,0,9,16,16,16,10,4,0,0,3,8,8,9,15,13,3,4,0,0,0,1,13,16,16,13,2,0,0,1,13,16,11,15,9,7,7,9,15,14,3,11,16,16,16,16,13,4], // 3
    [0,0,0,0,2,6,6,0,0,0,0,2,12,16,14,3,0,0,2,12,15,16,14,2,0,0,9,15,3,10,14,3,0,6,15,4,0,10,14,3,4,14,6,0,0,10,14,3,16,16,14,13,13,16,16,12,8,8,8,8,8,15,16,10,0,0,0,0,0,10,14,3,0,0,0,0,0,9,12,1], // 4
    [2,7,8,8,8,8,8,4,9,15,11,8,8,8,8,5,9,16,5,0,0,0,0,0,8,15,5,0,0,0,0,0,10,16,16,16,16,16,12,2,1,2,3,4,5,9,15,13,1,0,0,0,0,1,11,15,16,11,0,0,0,1,11,16,16,13,6,3,2,7,15,13,2,13,16,16,16,16,13,3], // 5
    [0,6,13,16,16,11,6,0,11,16,10,8,8,10,16,8,16,13,1,0,0,3,15,9,16,13,1,0,0,0,4,3,16,16,16,16,16,16,10,3,16,15,9,8,8,9,15,14,16,13,1,0,0,0,12,16,16,13,1,0,0,0,12,16,11,15,9,6,6,7,15,14,3,11,16,16,16,16,14,4], // 6
    [8,8,8,8,8,8,8,8,8,8,8,8,8,12,16,14,0,0,0,0,0,10,16,8,0,0,0,0,1,16,13,2,0,0,0,0,11,16,6,0,0,0,0,2,16,10,1,0,0,0,1,14,16,4,0,0,0,0,3,16,11,0,0,0,0,2,13,15,3,0,0,0,0,4,15,8,0,0,0,0], // 7
    [0,6,13,16,16,13,7,2,12,15,10,8,8,10,15,13,13,12,1,0,0,1,12,16,13,12,1,0,0,1,12,16,7,14,11,8,8,10,15,8,9,15,11,8,8,10,16,10,15,12,1,0,0,0,10,16,16,12,1,0,0,0,10,16,14,14,7,4,4,6,15,16,3,12,16,16,16,16,14,4], // 8
    [1,7,12,16,16,13,7,3,13,15,9,8,8,9,15,12,16,13,1,0,0,1,13,16,16,13,1,0,0,1,13,16,15,15,7,5,5,7,15,16,4,13,16,16,16,16,16,16,0,0,0,0,0,1,13,16,11,15,3,0,0,1,13,16,9,16,11,7,5,8,15,15,1,9,16,16,16,16,13,3], // 9
];
#[rustfmt::skip]
const HUD: [[u8;80];10] = [
    [7,16,16,14,13,14,16,6,14,15,12,6,3,6,14,16,14,13,3,0,0,1,13,16,15,13,3,0,0,2,13,16,16,13,2,0,0,3,13,16,16,13,2,0,0,2,13,16,16,13,3,0,0,1,13,16,14,14,5,0,0,4,13,16,7,16,14,12,12,14,16,13,1,6,12,13,13,13,7,3], // 0
    [16,16,16,16,16,14,12,10,13,13,13,15,16,16,15,14,3,3,5,12,16,15,14,14,3,3,5,12,16,14,13,13,3,3,5,12,16,14,12,10,3,3,5,12,16,14,14,14,3,3,5,11,15,16,16,16,3,3,5,11,15,15,14,14,3,3,5,12,16,14,12,10,1,1,1,3,4,3,3,2], // 1
    [11,16,16,14,14,16,16,11,16,16,12,7,7,13,16,16,16,10,0,0,0,2,16,16,4,1,0,0,0,7,16,16,0,0,0,0,11,14,16,4,0,0,5,16,16,12,1,0,0,4,16,16,11,0,0,0,8,15,16,10,2,3,5,0,16,16,16,13,13,13,14,12,6,6,6,8,14,7,8,4], // 2
    [10,16,16,16,16,16,16,12,2,12,12,12,14,16,15,7,0,0,0,5,13,15,7,0,0,0,4,14,16,14,1,0,0,0,10,16,16,15,12,7,1,0,0,0,0,7,16,16,6,4,1,0,0,2,15,16,16,14,4,0,0,5,16,16,14,15,13,12,12,14,16,9,3,5,11,14,14,14,5,2], // 3
    [0,0,0,2,10,16,16,8,0,0,0,10,16,16,16,8,0,0,4,16,8,12,16,8,0,6,14,10,0,8,16,8,6,14,16,2,0,8,16,8,16,16,10,4,4,10,16,10,16,16,16,16,16,16,16,16,8,8,8,8,8,12,16,12,0,0,0,0,0,8,16,8,0,0,0,0,0,2,4,2], // 4
    [11,16,16,16,16,16,16,8,16,16,12,12,12,12,12,2,16,16,2,0,0,0,0,0,16,16,13,12,12,12,10,0,14,16,16,16,16,16,15,12,0,0,0,0,0,0,16,16,4,4,0,0,0,0,16,16,16,16,0,0,0,0,16,16,16,16,12,12,12,12,16,16,4,6,11,11,14,6,4,4], // 5
    [4,16,15,12,12,16,14,3,16,16,9,0,1,13,16,13,16,15,0,0,0,1,8,6,16,16,7,8,5,7,0,0,16,16,14,15,14,14,12,10,16,15,0,0,0,2,16,14,16,15,0,0,0,2,16,16,16,15,0,0,0,2,16,14,11,16,12,12,12,13,16,13,2,4,9,16,14,9,4,3], // 6
    [16,16,16,15,15,16,16,16,12,12,12,10,11,15,15,15,0,0,0,0,7,14,10,5,0,0,0,4,12,12,9,0,0,0,0,7,15,11,5,0,0,0,5,9,11,9,0,0,0,1,6,14,10,7,0,0,0,5,12,13,8,0,0,0,0,8,16,11,4,0,0,0,0,2,4,3,1,0,0,0], // 7
    [2,16,16,14,13,15,16,3,8,16,13,4,3,11,16,13,8,15,9,0,0,6,14,16,5,16,12,3,3,11,16,10,1,16,15,13,13,15,16,2,10,16,11,3,3,10,15,16,16,14,6,0,0,0,12,16,16,14,8,0,0,3,13,16,7,16,14,12,12,14,16,13,1,5,9,14,13,11,6,3], // 8
    [3,16,16,14,13,15,16,4,12,16,13,6,4,11,15,16,16,15,8,0,0,2,13,16,16,15,8,0,0,3,13,16,8,16,14,12,12,13,15,16,0,6,12,12,12,13,15,16,1,4,3,0,0,3,13,16,3,16,12,0,0,4,13,16,0,16,15,12,12,14,16,4,0,5,9,14,14,12,6,0], // 9
];

#[test]
fn one_to_four_hud_digits_and_torn_tail() {
    let mut gray = GrayImage::new(519, 129);
    for (i, expected) in [1, 11, 111, 1111].into_iter().enumerate() {
        for y in 0..11 {
            for x in 0..4 {
                if x >= 2 || y < 2 {
                    gray.put_pixel(338 + 8 * i as u32 + x, 77 + y, image::Luma([255]));
                }
            }
        }
        assert_eq!(damage(&gray, 330), Some(expected));
    }
    for y in 77..89 {
        gray.put_pixel(370, y, image::Luma([255]));
    }
    assert_eq!(damage(&gray, 330), None);
}

#[test]
fn narrow_ones_keep_both_stems() {
    let mut frame = RgbImage::new(1920, 1080);
    let orange = image::Rgb([240, 145, 39]);
    for y in 0..20 {
        for l in [8, 18, 48, 78] {
            for x in 0..6 {
                if x >= 3 || y < 3 {
                    frame.put_pixel(756 + l + x, 428 + y, orange);
                }
            }
        }
        for l in [32, 62] {
            for dx in 0..3 {
                frame.put_pixel(756 + l + 5 - y * 5 / 19 + dx, 428 + y, orange);
            }
        }
    }
    assert_eq!(player_card(&frame).and_then(|s| s.kills), Some(11));
    for x in 14..18 {
        for y in 0..2 {
            frame.put_pixel(756 + x, 428 + y, orange);
        }
    }
    assert_eq!(player_card(&frame).and_then(|s| s.kills), Some(11));
}
