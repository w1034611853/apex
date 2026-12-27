use crate::{
    geometry::{FrameGeometry, unstretch_roi_rgb},
    layout,
    summary_ocr::OcrBackend,
};
use image::{Rgb, RgbImage, imageops};

const NAMEPLATE_ROI: layout::Roi = [0.34, 0.88, 0.32, 0.075];

pub fn nameplate(img: &RgbImage, geometry: FrameGeometry) -> Option<RgbImage> {
    let rect = layout::bounds_with_geometry(geometry, NAMEPLATE_ROI)?;
    let crop = if geometry.horizontal_stretch_factor == 1.0 {
        let (x, y, w, h) = rect;
        imageops::crop_imm(img, x, y, w, h).to_image()
    } else {
        let (pixels, width, height) = unstretch_roi_rgb(
            img.as_raw(),
            img.width(),
            rect,
            geometry.horizontal_stretch_factor,
        );
        RgbImage::from_raw(width, height, pixels)?
    };
    let crop = imageops::resize(
        &crop,
        crop.width().max(1) * 3,
        crop.height().max(1) * 3,
        imageops::CatmullRom,
    );
    Some(RgbImage::from_fn(crop.width(), crop.height(), |x, y| {
        let [r, g, b] = crop.get_pixel(x, y).0;
        let bright = r.min(g).min(b) > 135 && r.max(g).max(b) - r.min(g).min(b) < 100;
        Rgb(if bright { [0; 3] } else { [255; 3] })
    }))
}

pub fn read_nameplate(
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn OcrBackend,
) -> Option<String> {
    let plate = nameplate(img, geometry)?;
    clean_name(&ocr.recognize_username(&plate).ok()?)
}

pub fn clean_name(raw: &str) -> Option<String> {
    let mut name = raw.trim();
    for prefix in ["正在观战", "正在觀戰", "观战", "觀戰"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest.trim();
        }
    }
    let lower = name.to_ascii_lowercase();
    for prefix in ["spectating", "spectator"] {
        if lower.starts_with(prefix) {
            name = name[prefix.len()..].trim();
            break;
        }
    }
    let name = name
        .trim_matches(|c: char| matches!(c, ':' | '：' | '-' | '—' | '[' | ']'))
        .split_whitespace()
        .collect::<String>();
    (!name.is_empty() && name.chars().count() <= 40 && !name.chars().any(char::is_control))
        .then_some(name)
}

pub fn normalized_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b = b.chars().collect::<Vec<_>>();
    let mut row = (0..=b.len()).collect::<Vec<_>>();
    for (i, a) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &b) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if a == b {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

pub fn names_match(observed: &str, candidate: &str) -> bool {
    let a = normalized_name(observed);
    let b = normalized_name(candidate);
    if a.len() < 3 || b.len() < 3 {
        return !a.is_empty() && a == b;
    }
    if a == b || a.contains(&b) || b.contains(&a) {
        return true;
    }
    let length = a.chars().count().max(b.chars().count());
    edit_distance(&a, &b) * 4 <= length
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::AspectMode;

    #[test]
    fn spectator_names_are_cleaned_and_fuzzy_matched() {
        assert_eq!(
            clean_name(" Spectating: Alpha_1 ").as_deref(),
            Some("Alpha_1")
        );
        assert_eq!(clean_name("正在观战 Bravo").as_deref(), Some("Bravo"));
        assert_eq!(clean_name("Spectating"), None);
        assert!(names_match("alpha-one", "AlphaOne"));
        assert!(names_match("MisakaMikotoO08", "MisakaMikoto008"));
        assert!(!names_match("EnemySquad", "AlphaOne"));
    }

    #[test]
    fn nameplate_roi_tracks_resolution_and_stretch() {
        for (width, height, mode) in [
            (1920, 1080, AspectMode::Native),
            (2560, 1440, AspectMode::Native),
            (1920, 1080, AspectMode::Stretch4x3),
        ] {
            let img = RgbImage::new(width, height);
            let plate = nameplate(&img, FrameGeometry::new(width, height, mode)).unwrap();
            assert!(plate.width() > 500 && plate.height() > 100);
        }
    }
}
