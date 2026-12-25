use image::{GenericImageView, GrayImage};
use serde::Deserialize;
use std::collections::BTreeMap;
pub type Roi = [f64; 4];
#[derive(Deserialize)]
pub struct Pack {
    pub season: String,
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
