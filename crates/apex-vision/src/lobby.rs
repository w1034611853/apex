use crate::{
    geometry::{FrameGeometry, unstretch_roi_rgb},
    layout::{self, Roi},
    ppocr::OcrLayout,
    summary_ocr::{self, OcrBackend},
};
use image::RgbImage;

const RANK_PANEL: Roi = [0.015, 0.52, 0.36, 0.28];
const RANK_TIER: Roi = [0.29166666, 0.525, 0.2777778, 0.15];
const RANK_BADGE: Roi = [0.03611111, 0.595, 0.125, 0.3];
const RANK_BADGE_DIVISION: Roi = [0.045, 0.75, 0.11, 0.13];
const RANK_PROGRESS: Roi = [0.16666667, 0.67, 0.41666666, 0.2];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LobbyRank {
    pub rank_tier: String,
    pub rank_points: i64,
}

fn division_bounds(tier: &str) -> Option<(i64, i64)> {
    apex_rank::bounds(tier)
}

fn panel_bounds(img: &RgbImage, [x, y, width, height]: Roi) -> Option<(u32, u32, u32, u32)> {
    let left = (x * img.width() as f64).round().max(0.) as u32;
    let top = (y * img.height() as f64).round().max(0.) as u32;
    let right = ((x + width) * img.width() as f64).round().max(0.) as u32;
    let bottom = ((y + height) * img.height() as f64).round().max(0.) as u32;
    (right <= img.width() && bottom <= img.height() && left < right && top < bottom).then_some((
        left,
        top,
        right - left,
        bottom - top,
    ))
}

fn roman_division(text: &str) -> Option<String> {
    static ROMAN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:^|[^A-Z])(IV|III|IIT|II|I)(?:[^A-Z]|$)").unwrap()
    });
    let division = ROMAN.captures(text)?.get(1)?.as_str().to_ascii_uppercase();
    Some(if division == "IIT" {
        "III".into()
    } else {
        division
    })
}

fn badge_tier(
    img: &RgbImage,
    geometry: FrameGeometry,
    text: &str,
    ocr: &dyn OcrBackend,
) -> Option<String> {
    let rect = panel_bounds(img, RANK_BADGE)?;
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        rect,
        geometry.horizontal_stretch_factor,
    );
    let badge = RgbImage::from_raw(width, height, pixels)?;
    let (mut cyan, mut blue, mut gold) = (0, 0, 0);
    for [r, g, b] in badge.pixels().map(|pixel| pixel.0) {
        cyan += i32::from(g > 90 && g > r.saturating_add(25) && b > r.saturating_add(20));
        blue += i32::from(b > 100 && b > g.saturating_add(20) && b > r.saturating_add(30));
        gold +=
            i32::from(r > 110 && g > 80 && r > b.saturating_add(50) && g > b.saturating_add(30));
    }
    let panel_major = summary_ocr::semantic(text)
        .rank_tier
        .as_deref()
        .and_then(apex_rank::major)
        .or_else(|| apex_rank::major(text))
        .map(|major| major.base);
    let mut scores = [("黄金", gold), ("白金", cyan), ("钻石", blue)];
    for (name, score) in &mut scores {
        if apex_rank::major(name).map(|major| major.base) == panel_major {
            *score += 1000;
        }
    }
    let (major, score) = scores.into_iter().max_by_key(|(_, score)| *score)?;
    if score <= 100 {
        return None;
    }

    let mut division_text = String::new();
    if let Some(rect) = panel_bounds(img, RANK_BADGE_DIVISION) {
        let (pixels, width, height) = unstretch_roi_rgb(
            img.as_raw(),
            img.width(),
            rect,
            geometry.horizontal_stretch_factor,
        );
        if let Some(division) = RgbImage::from_raw(width, height, pixels) {
            let enlarged = image::imageops::resize(
                &division,
                width * 3,
                height * 3,
                image::imageops::FilterType::CatmullRom,
            );
            if let Ok(raw) = ocr.recognize_text(&enlarged) {
                division_text.push_str(&raw);
            }
            let gray = image::imageops::grayscale(&enlarged);
            let mask = image::GrayImage::from_fn(gray.width(), gray.height(), |x, y| {
                image::Luma([if gray.get_pixel(x, y)[0] > 105 {
                    0
                } else {
                    255
                }])
            });
            if let Ok(raw) = ocr.recognize_text(&image::DynamicImage::ImageLuma8(mask).into_rgb8())
            {
                division_text.push('\n');
                division_text.push_str(&raw);
            }
        }
    }
    let division = roman_division(&division_text).or_else(|| roman_division(text))?;
    Some(format!("{major} {division}"))
}

pub fn parse_lobby_rank_text(text: &str) -> Option<LobbyRank> {
    let parsed = summary_ocr::semantic(text);
    let rank_tier = parsed.rank_tier?;
    let normalized = text.replace(' ', "").to_ascii_uppercase();
    let has_total = ["TOTALRP", "总RP", "總RP", "总积分", "總積分"]
        .iter()
        .any(|label| normalized.contains(label));
    if let Some(rank_points) = parsed.rank_points.filter(|_| has_total) {
        return division_bounds(&rank_tier)
            .is_some_and(|(minimum, maximum)| (minimum..=maximum).contains(&rank_points))
            .then_some(LobbyRank {
                rank_tier,
                rank_points,
            });
    }
    static PROGRESS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)([\dG]{1,4}?)\s*(?:/|\s)\s*(250|500|750|1000)\s*(?:RP)?").unwrap()
    });
    static CONCATENATED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)([\dG]{1,4}?)7(250|500|750|1000)(?:RP)?").unwrap()
    });
    static SPAN_ONLY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)/\s*(250|500|750|1000)\s*(?:RP)?").unwrap()
    });
    let (whole_end, local, span, needs_remaining) = if let Some(progress) = PROGRESS.captures(text)
    {
        (
            progress.get(0)?.end(),
            Some(progress.get(1)?.as_str()),
            progress.get(2)?.as_str(),
            false,
        )
    } else if let Some(progress) = CONCATENATED.captures(text) {
        (
            progress.get(0)?.end(),
            Some(progress.get(1)?.as_str()),
            progress.get(2)?.as_str(),
            true,
        )
    } else {
        let progress = SPAN_ONLY.captures(text)?;
        (
            progress.get(0)?.end(),
            None,
            progress.get(1)?.as_str(),
            true,
        )
    };
    let local = local.and_then(|local| local.replace(['G', 'g'], "6").parse::<i64>().ok());
    let span = span.parse::<i64>().ok()?;
    let floor = apex_rank::division_floor(&rank_tier)?;
    if apex_rank::division_span(&rank_tier) != Some(span)
        || local.is_some_and(|local| local >= span)
    {
        return None;
    }
    static REMAINING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^\s*(?:RP)?\s*(?:A|▶|>|→)?\s*(\d{1,4})\s*(?:RP)?").unwrap()
    });
    let remaining = REMAINING.captures(&text[whole_end..]);
    if needs_remaining && remaining.is_none() {
        return None;
    }
    let remaining = remaining.and_then(|remaining| remaining.get(1)?.as_str().parse::<i64>().ok());
    let local = match (local, remaining) {
        (Some(local), Some(remaining)) if local + remaining != span => return None,
        (Some(local), _) => local,
        (None, Some(remaining)) if remaining <= span => span - remaining,
        _ => return None,
    };
    let rank_points = floor + local;
    division_bounds(&rank_tier)
        .is_some_and(|(minimum, maximum)| (minimum..=maximum).contains(&rank_points))
        .then_some(LobbyRank {
            rank_tier,
            rank_points,
        })
}

pub fn rank_panel_roi(geometry: FrameGeometry) -> Option<(u32, u32, u32, u32)> {
    layout::bounds_with_geometry(geometry, RANK_PANEL)
}

fn read_lobby_rank_panel_layout(img: &RgbImage, ocr: &dyn OcrBackend) -> Option<LobbyRank> {
    let geometry = FrameGeometry::new(
        img.width(),
        img.height(),
        crate::geometry::AspectMode::Native,
    );
    let mut boxes = ocr.recognize_layout(img, OcrLayout::LobbyPanel).ok()?;
    boxes.sort_by(|a, b| a.y.total_cmp(&b.y).then_with(|| a.x.total_cmp(&b.x)));
    let mut text = boxes
        .into_iter()
        .map(|item| item.text)
        .collect::<Vec<_>>()
        .join("\n");
    if summary_ocr::semantic(&text).rank_tier.is_none()
        && let Some(rect) = panel_bounds(img, RANK_TIER)
    {
        let (pixels, width, height) = unstretch_roi_rgb(
            img.as_raw(),
            img.width(),
            rect,
            geometry.horizontal_stretch_factor,
        );
        if let Some(tier) = RgbImage::from_raw(width, height, pixels) {
            let gray = image::imageops::grayscale(&tier);
            let mask = image::GrayImage::from_fn(width, height, |x, y| {
                image::Luma([if gray.get_pixel(x, y)[0] > 110 {
                    0
                } else {
                    255
                }])
            });
            for candidate in [tier, image::DynamicImage::ImageLuma8(mask).into_rgb8()] {
                if let Ok(boxes) = ocr.recognize_layout(&candidate, OcrLayout::LobbyPanel) {
                    for item in boxes {
                        text.push('\n');
                        text.push_str(&item.text);
                    }
                }
                if summary_ocr::semantic(&text).rank_tier.is_some() {
                    break;
                }
            }
        }
    }
    if summary_ocr::semantic(&text).rank_tier.is_none()
        && let Some(tier) = badge_tier(img, geometry, &text, ocr)
    {
        text = format!("{tier}\n{text}");
    }
    let normalized = text.replace(' ', "").to_ascii_uppercase();
    if ["TOTALRP", "总RP", "總RP", "总积分", "總積分"]
        .iter()
        .any(|label| normalized.contains(label))
        && let Some(rank) = parse_lobby_rank_text(&text)
    {
        return Some(rank);
    }
    if let Some(rect) = panel_bounds(img, RANK_PROGRESS) {
        let (pixels, width, height) = unstretch_roi_rgb(
            img.as_raw(),
            img.width(),
            rect,
            geometry.horizontal_stretch_factor,
        );
        if let Some(progress) = RgbImage::from_raw(width, height, pixels) {
            let gray = image::imageops::grayscale(&progress);
            let luminance = image::GrayImage::from_fn(width, height, |x, y| {
                image::Luma([if gray.get_pixel(x, y)[0] > 80 { 0 } else { 255 }])
            });
            let colored = image::GrayImage::from_fn(width, height, |x, y| {
                let [r, g, b] = progress.get_pixel(x, y).0;
                let text = r.min(g).min(b) > 120
                    || r > 120 && r > g.saturating_add(40) && r > b.saturating_add(30);
                image::Luma([if text { 0 } else { 255 }])
            });
            let tier_text = summary_ocr::semantic(&text).rank_tier.unwrap_or_default();
            let mut readings = Vec::new();
            for masked in [gray.clone(), luminance, colored] {
                let mut candidate_text = tier_text.clone();
                if let Ok(raw) = ocr.read(&masked) {
                    candidate_text.push('\n');
                    candidate_text.push_str(&raw);
                }
                if let Some(rank) = parse_lobby_rank_text(&candidate_text) {
                    readings.push(rank);
                }
            }
            return readings.last().cloned();
        }
    }
    parse_lobby_rank_text(&text)
}

pub fn read_lobby_rank_panel(img: &RgbImage, ocr: &dyn OcrBackend) -> Option<LobbyRank> {
    read_lobby_rank_panel_layout(img, ocr).or_else(|| {
        let standard_height = img.height() * 5 / 7;
        if standard_height == 0 || standard_height == img.height() {
            return None;
        }
        let standard =
            image::imageops::crop_imm(img, 0, 0, img.width(), standard_height).to_image();
        read_lobby_rank_panel_layout(&standard, ocr)
    })
}

pub fn read_lobby_rank(
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn OcrBackend,
) -> Option<LobbyRank> {
    let (x, y, width, height) = rank_panel_roi(geometry)?;
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        (x, y, width, height),
        geometry.horizontal_stretch_factor,
    );
    let panel = RgbImage::from_raw(width, height, pixels)?;
    read_lobby_rank_panel(&panel, ocr)
}

#[derive(Default)]
pub struct LobbyRankStabilizer {
    candidate: Option<(LobbyRank, i64)>,
}

impl LobbyRankStabilizer {
    pub fn observe(&mut self, t: i64, reading: Option<LobbyRank>) -> Option<LobbyRank> {
        let Some(reading) = reading else {
            self.candidate = None;
            return None;
        };
        match &self.candidate {
            Some((previous, last)) if *previous == reading && t > *last && t - *last <= 2000 => {
                self.candidate = Some((reading.clone(), t));
                Some(reading)
            }
            _ => {
                self.candidate = Some((reading, t));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{geometry::AspectMode, summary_ocr::OcrBackend};
    use image::GrayImage;
    use std::io;

    #[test]
    fn lobby_rank_requires_a_tier_and_division_consistent_total() {
        assert_eq!(
            parse_lobby_rank_text("Platinum I Total RP 11,450"),
            Some(LobbyRank {
                rank_tier: "Platinum I".into(),
                rank_points: 11450,
            })
        );
        assert_eq!(
            parse_lobby_rank_text("铂金 I 总积分 11450")
                .unwrap()
                .rank_points,
            11450
        );
        assert_eq!(parse_lobby_rank_text("Total RP 10,450"), None);
        assert_eq!(parse_lobby_rank_text("Platinum II Total RP 450"), None);
        assert_eq!(parse_lobby_rank_text("Platinum II Total RP 12,450"), None);
        assert_eq!(parse_lobby_rank_text("Platinum Total RP 10,450"), None);
        assert_eq!(
            parse_lobby_rank_text("钻石 III 总积分 13110"),
            Some(LobbyRank {
                rank_tier: "钻石 III".into(),
                rank_points: 13110,
            })
        );
        assert_eq!(
            parse_lobby_rank_text("黄金 III 总积分 6179")
                .unwrap()
                .rank_points,
            6179
        );
        assert_eq!(parse_lobby_rank_text("黄金 III 总积分 6750"), None);
        assert_eq!(parse_lobby_rank_text("钻石 III 总积分 11792"), None);
        assert_eq!(
            parse_lobby_rank_text("钻石 IV 总积分 11792")
                .unwrap()
                .rank_tier,
            "钻石 IV"
        );
    }

    struct Panel;
    impl OcrBackend for Panel {
        fn read(&self, _: &GrayImage) -> io::Result<String> {
            Ok(String::new())
        }
        fn full_frame(&self, img: &GrayImage) -> io::Result<String> {
            assert!(img.width() >= 450 && img.height() >= 90);
            Ok("Platinum I Total RP 11,450".into())
        }
    }

    #[test]
    fn reader_uses_resolution_and_stretch_aware_geometry() {
        for (width, height, mode) in [
            (1920, 1080, AspectMode::Native),
            (1280, 720, AspectMode::Native),
            (1920, 1080, AspectMode::Stretch4x3),
        ] {
            let image = RgbImage::new(width, height);
            let geometry = FrameGeometry::new(width, height, mode);
            let reading = read_lobby_rank(&image, geometry, &Panel);
            assert_eq!(
                reading
                    .unwrap_or_else(|| panic!("no lobby rank for {mode:?}"))
                    .rank_points,
                11450
            );
        }
    }

    #[test]
    fn lobby_division_progress_becomes_a_verified_absolute_total() {
        assert_eq!(
            parse_lobby_rank_text("黄金 III 467 / 750 RP 283 RP"),
            Some(LobbyRank {
                rank_tier: "黄金 III".into(),
                rank_points: 6467,
            })
        );
        assert_eq!(
            parse_lobby_rank_text("钻石 IV 792 / 1000 RP 208 RP")
                .unwrap()
                .rank_points,
            12542
        );
        assert_eq!(parse_lobby_rank_text("黄金 III 467 / 1000 RP"), None);
        assert_eq!(
            parse_lobby_rank_text("黄金 III 4677750 283")
                .unwrap()
                .rank_points,
            6467
        );
        assert_eq!(parse_lobby_rank_text("黄金 III 1000/750 RP"), None);
        assert_eq!(
            parse_lobby_rank_text("黄金 III 4G7/750 A283RP")
                .unwrap()
                .rank_points,
            6467
        );
        for (text, expected) in [
            ("钻石 IV 0/1000 1000 RP", 11750),
            ("钻石 IV 5 / 1000 RP 995 RP", 11755),
            ("黄金 I 9/750 741 RP", 7509),
            ("Platinum II 0/1000", 9750),
        ] {
            assert_eq!(parse_lobby_rank_text(text).unwrap().rank_points, expected);
        }
        assert_eq!(parse_lobby_rank_text("钻石 IV 5/1000 990 RP"), None);
        assert_eq!(parse_lobby_rank_text("Platinum II 5/750"), None);
        assert_eq!(
            parse_lobby_rank_text("Rookie IV 5/250 RP")
                .unwrap()
                .rank_points,
            5
        );
        assert_eq!(
            parse_lobby_rank_text("菜鸟 I 123/250 RP")
                .unwrap()
                .rank_points,
            873
        );
        assert_eq!(
            parse_lobby_rank_text("Diamond IV 17 1000 RP")
                .unwrap()
                .rank_points,
            11767
        );
        assert_eq!(parse_lobby_rank_text("Diamond IV 171000 RP"), None);
        assert_eq!(
            parse_lobby_rank_text("白金 IV / 750 RP ▶ 500 RP"),
            Some(LobbyRank {
                rank_tier: "白金 IV".into(),
                rank_points: 8500,
            })
        );
        assert_eq!(parse_lobby_rank_text("白金 IV / 750 RP"), None);
    }

    #[test]
    fn shifted_squad_lobby_card_reads_tier_span_and_remaining_rp() {
        struct ShiftedPanel;
        impl OcrBackend for ShiftedPanel {
            fn read(&self, img: &GrayImage) -> io::Result<String> {
                Ok((img.width() == 288 && img.height() >= 60)
                    .then_some("/ 750 RP ▶ 500 RP")
                    .unwrap_or("")
                    .into())
            }
            fn full_frame(&self, img: &GrayImage) -> io::Result<String> {
                Ok((img.dimensions() == (191, 45))
                    .then_some("白金 IV")
                    .unwrap_or("")
                    .into())
            }
        }
        let img = RgbImage::new(1920, 1080);
        let geometry = FrameGeometry::new(1920, 1080, AspectMode::Native);
        assert_eq!(
            read_lobby_rank(&img, geometry, &ShiftedPanel),
            Some(LobbyRank {
                rank_tier: "白金 IV".into(),
                rank_points: 8500,
            })
        );
    }

    #[test]
    fn original_lobby_card_layout_remains_readable_inside_the_expanded_roi() {
        struct StandardPanel;
        impl OcrBackend for StandardPanel {
            fn read(&self, img: &GrayImage) -> io::Result<String> {
                Ok((img.width() == 288)
                    .then_some("250 / 750 RP 500 RP")
                    .unwrap_or("")
                    .into())
            }
            fn full_frame(&self, img: &GrayImage) -> io::Result<String> {
                Ok((img.width() == 191 && img.height() < 40)
                    .then_some("白金 IV")
                    .unwrap_or("")
                    .into())
            }
        }
        let img = RgbImage::new(1920, 1080);
        let geometry = FrameGeometry::new(1920, 1080, AspectMode::Native);
        assert_eq!(
            read_lobby_rank(&img, geometry, &StandardPanel),
            Some(LobbyRank {
                rank_tier: "白金 IV".into(),
                rank_points: 8500,
            })
        );
    }

    #[test]
    fn badge_division_uses_a_separate_three_times_ocr_crop() {
        struct Badge {
            sizes: std::sync::Mutex<Vec<(u32, u32)>>,
        }
        impl OcrBackend for Badge {
            fn read(&self, _: &GrayImage) -> io::Result<String> {
                Ok(String::new())
            }
            fn full_frame(&self, img: &GrayImage) -> io::Result<String> {
                self.sizes.lock().unwrap().push(img.dimensions());
                Ok((img.dimensions() == (210, 141))
                    .then_some("IV")
                    .unwrap_or("")
                    .into())
            }
        }
        let ocr = Badge {
            sizes: Default::default(),
        };
        let img = RgbImage::from_pixel(640, 360, image::Rgb([0, 0, 255]));
        let tier = badge_tier(
            &img,
            FrameGeometry::new(640, 360, AspectMode::Native),
            "Total RP",
            &ocr,
        );
        assert_eq!(tier.as_deref(), Some("钻石 IV"));
        assert_eq!(
            ocr.sizes.lock().unwrap().as_slice(),
            &[(210, 141), (210, 141)]
        );
    }

    #[test]
    #[ignore = "requires APEX_LOBBY_JPEG and the embedded PP-OCR model"]
    fn real_lobby_rank_panel_reads_absolute_rp() {
        let img = image::open(std::env::var("APEX_LOBBY_JPEG").unwrap())
            .unwrap()
            .to_rgb8();
        let rank = read_lobby_rank(
            &img,
            FrameGeometry::new(img.width(), img.height(), AspectMode::Auto),
            &summary_ocr::default_ocr_backend(),
        )
        .unwrap();
        assert_eq!(rank.rank_tier, "黄金 III");
        assert_eq!(rank.rank_points, 6467);
    }

    #[test]
    fn two_consistent_readings_are_required() {
        let rank = LobbyRank {
            rank_tier: "Platinum I".into(),
            rank_points: 11450,
        };
        let mut stabilizer = LobbyRankStabilizer::default();
        assert_eq!(stabilizer.observe(0, Some(rank.clone())), None);
        assert_eq!(stabilizer.observe(500, Some(rank.clone())), Some(rank));
        assert_eq!(stabilizer.observe(1000, None), None);
        assert_eq!(stabilizer.observe(1500, None), None);
    }
}
