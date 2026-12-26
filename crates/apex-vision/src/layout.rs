use image::{GenericImageView, GrayImage};
use serde::Deserialize;
use std::collections::BTreeMap;
pub type Roi = [f64; 4];
#[derive(Deserialize)]
pub struct Pack {
    pub season: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub name_zh: String,
    #[serde(default)]
    pub pois: BTreeMap<String, [f64; 2]>,
    #[serde(default = "default_big_map")]
    pub big_map: Roi,
    pub minimap: Roi,
    pub map_width_fraction: f64,
    pub summary: BTreeMap<String, Roi>,
}
impl Default for Pack {
    fn default() -> Self {
        serde_json::from_str(include_str!("../../../packs/schema/map-pack.example.json")).unwrap()
    }
}
pub fn bounds(w: u32, h: u32, [x, y, a, b]: Roi) -> Option<(u32, u32, u32, u32)> {
    if !(x >= 0. && y >= 0. && a > 0. && b > 0. && x + a <= 1. && y + b <= 1.) {
        return None;
    }
    let (w, h) = (w as f64, h as f64);
    let s = (w / 16.).min(h / 9.);
    let (cw, ch) = (16. * s, 9. * s);
    let left = |v: f64| ((w - cw) / 2. + v * cw).round() as u32;
    let top = |v: f64| ((h - ch) / 2. + v * ch).round() as u32;
    let r = (left(x), top(y), left(x + a) - left(x), top(y + b) - top(y));
    (r.2 > 0 && r.3 > 0).then_some(r)
}
pub fn crop(i: &GrayImage, r: Roi) -> Option<GrayImage> {
    let (x, y, w, h) = bounds(i.width(), i.height(), r)?;
    Some(i.view(x, y, w, h).to_image())
}

fn default_big_map() -> Roi {
    [0.246875, 0.05, 0.50625, 0.9]
}

#[test]
fn ranked_packs() {
    for json in [
        include_str!("../../../packs/s2026-ranked/storm_point.json"),
        include_str!("../../../packs/s2026-ranked/e_district.json"),
        include_str!("../../../packs/s2026-ranked/worlds_edge.json"),
    ] {
        let p: Pack = serde_json::from_str(json).unwrap();
        if p.season == "s2026-ranked/worlds_edge" {
            // Equal map distances occupy 224 horizontal and 198 vertical HUD pixels.
            assert_eq!(bounds(1920, 1080, p.minimap), Some((58, 60, 224, 198)));
            assert_eq!((512. * p.map_width_fraction).round() as u32, 133);
        } else {
            assert_eq!(bounds(640, 360, p.minimap), Some((17, 17, 80, 80)));
        }
        assert!(!p.name.is_empty() && !p.name_zh.is_empty() && !p.pois.is_empty());
        assert!(p.pois.values().flatten().all(|v| (0.0..=1.0).contains(v)));
        assert_eq!(p.summary.len(), 8);
        assert!(p.summary.values().all(|r| bounds(640, 360, *r).is_some()));
        assert_eq!(bounds(640, 360, p.big_map), Some((158, 18, 324, 324)));
    }
}
