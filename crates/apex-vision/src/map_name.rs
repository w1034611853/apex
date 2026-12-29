use crate::{
    game_mode::{self, GameMode},
    geometry::{FrameGeometry, unstretch_roi_rgb},
    layout::{self, Anchor, Roi},
    ppocr::OcrLayout,
    summary_ocr::OcrBackend,
};
use image::RgbImage;

const MAP_HEADER: Roi = [0.0, 0.0, 0.34, 0.13];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapName {
    pub name: &'static str,
    pub pack_id: Option<&'static str>,
}

const MAPS: &[(&[&str], &[&str], MapName)] = &[
    (
        &["世界尽头", "世界盡頭"],
        &["worldsedge"],
        MapName {
            name: "世界尽头",
            pack_id: Some("s2026-ranked/worlds_edge"),
        },
    ),
    (
        &["电涌区", "電湧區"],
        &["edistrict"],
        MapName {
            name: "电涌区",
            pack_id: Some("s2026-ranked/e_district"),
        },
    ),
    (
        &["风暴点", "風暴點"],
        &["stormpoint"],
        MapName {
            name: "风暴点",
            pack_id: Some("s2026-ranked/storm_point"),
        },
    ),
    (
        &["奥林匹斯", "奧林匹斯"],
        &["olympus"],
        MapName {
            name: "奥林匹斯",
            pack_id: None,
        },
    ),
    (
        &["残月", "殘月"],
        &["brokenmoon"],
        MapName {
            name: "残月",
            pack_id: None,
        },
    ),
    (
        &["诸王峡谷", "諸王峽谷"],
        &["kingscanyon"],
        MapName {
            name: "诸王峡谷",
            pack_id: None,
        },
    ),
];

pub fn parse_map_name(text: &str) -> Option<MapName> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let english: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let mut matches = MAPS.iter().filter(|(chinese, aliases, _)| {
        chinese.iter().any(|name| compact.contains(name))
            || aliases.iter().any(|name| english.contains(name))
    });
    let (_, _, map) = matches.next()?;
    matches.next().is_none().then_some(*map)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionHeader {
    pub map: Option<MapName>,
    pub mode: GameMode,
}

pub fn read_legend_select_header(
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn OcrBackend,
) -> Option<SelectionHeader> {
    let rect = layout::bounds_anchored(
        geometry.frame_width,
        geometry.frame_height,
        MAP_HEADER,
        Anchor::TopLeft,
        geometry.horizontal_stretch_factor,
    )?;
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        rect,
        geometry.horizontal_stretch_factor,
    );
    let panel = RgbImage::from_raw(width, height, pixels)?;
    let boxes = ocr.recognize_layout(&panel, OcrLayout::LobbyPanel).ok()?;
    let text = boxes
        .into_iter()
        .map(|item| item.text)
        .collect::<Vec<_>>()
        .join("\n");
    let header = SelectionHeader {
        map: parse_map_name(&text),
        mode: game_mode::parse_game_mode(&text),
    };
    (header.map.is_some() || header.mode != GameMode::Unknown).then_some(header)
}

pub fn read_legend_select_map(
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn OcrBackend,
) -> Option<MapName> {
    read_legend_select_header(img, geometry, ocr)?.map
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{geometry::AspectMode, summary_ocr, summary_ocr::OcrBox};
    use image::GrayImage;
    use std::io;

    #[test]
    fn all_rotating_maps_are_canonical_and_only_unambiguous_text_locks() {
        for (text, expected, embedded) in [
            (
                "排位赛 - 空降地点\n世界尽头 - 空降地点：工作台",
                "世界尽头",
                true,
            ),
            (
                "Ranked - Drop Location\nWorld's Edge - Workbench",
                "世界尽头",
                true,
            ),
            ("世界 尽头 = 空降 地 点 : 工作 台", "世界尽头", true),
            ("电涌区", "电涌区", true),
            ("Storm Point", "风暴点", true),
            ("奥林匹斯 - 空降地点", "奥林匹斯", false),
            ("Broken Moon", "残月", false),
            ("诸王峡谷", "诸王峡谷", false),
        ] {
            let map = parse_map_name(text).unwrap();
            assert_eq!(map.name, expected);
            assert_eq!(map.pack_id.is_some(), embedded);
        }
        assert_eq!(parse_map_name("世界尽头与风暴点"), None);
        assert_eq!(parse_map_name("排位赛 - 空降地点"), None);
    }

    struct Header;
    impl OcrBackend for Header {
        fn read(&self, _: &GrayImage) -> io::Result<String> {
            Ok(String::new())
        }
        fn recognize_layout(&self, img: &RgbImage, _: OcrLayout) -> io::Result<Vec<OcrBox>> {
            assert!(img.width() > 100 && img.height() > 30);
            Ok(vec![OcrBox {
                text: "世界尽头 - 空降地点：工作台".into(),
                x: 0.,
                y: 0.4,
                w: 0.8,
                h: 0.2,
            }])
        }
    }

    #[test]
    fn header_reader_tracks_resolution_and_stretch() {
        for (width, height, mode) in [
            (1920, 1080, AspectMode::Native),
            (1280, 720, AspectMode::Native),
            (1920, 1080, AspectMode::Stretch4x3),
        ] {
            let img = RgbImage::new(width, height);
            let map =
                read_legend_select_map(&img, FrameGeometry::new(width, height, mode), &Header)
                    .unwrap();
            assert_eq!(map.name, "世界尽头");
        }
    }

    #[test]
    #[ignore = "requires APEX_LEGEND_SELECT_JPEG and the embedded PP-OCR model"]
    fn real_selection_header_reads_worlds_edge() {
        let img = image::open(std::env::var("APEX_LEGEND_SELECT_JPEG").unwrap())
            .unwrap()
            .to_rgb8();
        let map = read_legend_select_map(
            &img,
            FrameGeometry::new(img.width(), img.height(), AspectMode::Auto),
            &summary_ocr::default_ocr_backend(),
        )
        .unwrap();
        assert_eq!(map.name, "世界尽头");
    }
}
