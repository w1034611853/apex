use crate::{
    geometry::{FrameGeometry, unstretch_roi_rgb},
    layout::{self, Roi},
    ppocr::OcrLayout,
    summary_ocr::{self, OcrBackend},
};
use image::RgbImage;

const RANK_PANEL: Roi = [0.015, 0.70, 0.36, 0.27];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LobbyRank {
    pub rank_tier: String,
    pub rank_points: i64,
}

fn division_bounds(tier: &str) -> Option<(i64, i64)> {
    let normalized = tier.to_ascii_lowercase();
    let (base, span) = if ["菜鸟", "菜鳥", "rookie"]
        .iter()
        .any(|v| normalized.contains(v))
    {
        (0, 1000)
    } else if ["青铜", "青銅", "bronze"]
        .iter()
        .any(|v| normalized.contains(v))
    {
        (1000, 4000)
    } else if ["白银", "白銀", "silver"]
        .iter()
        .any(|v| normalized.contains(v))
    {
        (3000, 4000)
    } else if ["黄金", "黃金", "gold"]
        .iter()
        .any(|v| normalized.contains(v))
    {
        (5000, 4000)
    } else if ["白金", "铂金", "鉑金", "platinum"]
        .iter()
        .any(|v| normalized.contains(v))
    {
        (8000, 4000)
    } else if ["钻石", "鑽石", "diamond"]
        .iter()
        .any(|v| normalized.contains(v))
    {
        (11000, 4000)
    } else if ["大师", "大師", "猎杀", "獵殺", "master", "predator"]
        .iter()
        .any(|v| normalized.contains(v))
    {
        return Some((15000, 999_999));
    } else {
        return None;
    };
    let division = if base == 0 {
        0
    } else if normalized.contains(" iv") || normalized.contains('Ⅳ') {
        0
    } else if normalized.contains(" iii") || normalized.contains('Ⅲ') {
        1000
    } else if normalized.contains(" ii") || normalized.contains('Ⅱ') {
        2000
    } else if normalized.contains(" i") || normalized.contains('Ⅰ') {
        3000
    } else {
        return None;
    };
    let minimum = base + division;
    (minimum < base + span).then_some((minimum, minimum + 999))
}

pub fn parse_lobby_rank_text(text: &str) -> Option<LobbyRank> {
    let parsed = summary_ocr::semantic(text);
    let rank_tier = parsed.rank_tier?;
    let rank_points = parsed.rank_points?;
    let (minimum, maximum) = division_bounds(&rank_tier)?;
    (minimum..=maximum)
        .contains(&rank_points)
        .then_some(LobbyRank {
            rank_tier,
            rank_points,
        })
}

pub fn rank_panel_roi(geometry: FrameGeometry) -> Option<(u32, u32, u32, u32)> {
    layout::bounds_anchored(
        geometry.frame_width,
        geometry.frame_height,
        RANK_PANEL,
        layout::Anchor::TopLeft,
        geometry.horizontal_stretch_factor,
    )
}

pub fn read_lobby_rank_panel(img: &RgbImage, ocr: &dyn OcrBackend) -> Option<LobbyRank> {
    let mut boxes = ocr.recognize_layout(img, OcrLayout::LobbyPanel).ok()?;
    boxes.sort_by(|a, b| a.y.total_cmp(&b.y).then_with(|| a.x.total_cmp(&b.x)));
    let text = boxes
        .into_iter()
        .map(|item| item.text)
        .collect::<Vec<_>>()
        .join("\n");
    parse_lobby_rank_text(&text)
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
            parse_lobby_rank_text("Platinum II Total RP 10,450"),
            Some(LobbyRank {
                rank_tier: "Platinum II".into(),
                rank_points: 10450,
            })
        );
        assert_eq!(
            parse_lobby_rank_text("铂金 II 总积分 10450")
                .unwrap()
                .rank_points,
            10450
        );
        assert_eq!(parse_lobby_rank_text("Total RP 10,450"), None);
        assert_eq!(parse_lobby_rank_text("Platinum II Total RP 450"), None);
        assert_eq!(parse_lobby_rank_text("Platinum II Total RP 12,450"), None);
        assert_eq!(parse_lobby_rank_text("Platinum Total RP 10,450"), None);
        assert_eq!(
            parse_lobby_rank_text("钻石 III 总积分 12310"),
            Some(LobbyRank {
                rank_tier: "钻石 III".into(),
                rank_points: 12310,
            })
        );
    }

    struct Panel;
    impl OcrBackend for Panel {
        fn read(&self, _: &GrayImage) -> io::Result<String> {
            Ok(String::new())
        }
        fn full_frame(&self, img: &GrayImage) -> io::Result<String> {
            assert!(img.width() >= 450 && img.height() >= 90);
            Ok("Platinum II Total RP 10,450".into())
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
                10450
            );
        }
    }

    #[test]
    fn two_consistent_readings_are_required() {
        let rank = LobbyRank {
            rank_tier: "Platinum II".into(),
            rank_points: 10450,
        };
        let mut stabilizer = LobbyRankStabilizer::default();
        assert_eq!(stabilizer.observe(0, Some(rank.clone())), None);
        assert_eq!(stabilizer.observe(500, Some(rank.clone())), Some(rank));
        assert_eq!(stabilizer.observe(1000, None), None);
        assert_eq!(stabilizer.observe(1500, None), None);
    }
}
