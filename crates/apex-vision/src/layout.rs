use crate::geometry::{AspectMode, FrameGeometry, unstretch_gray};
use image::{GenericImageView, GrayImage};
use serde::Deserialize;
use std::collections::BTreeMap;
pub type Roi = [f64; 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopRight,
    Center,
}

impl Anchor {
    pub fn for_roi([x, y, width, _]: Roi) -> Self {
        if y >= 0.45 {
            if x < 0.34 {
                Self::TopLeft
            } else if x + width > 0.66 {
                Self::TopRight
            } else {
                Self::Center
            }
        } else if x < 0.1 && y < 0.3 {
            Self::TopLeft
        } else if x + width > 0.95 && y < 0.3 {
            Self::TopRight
        } else {
            Self::Center
        }
    }
}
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
    #[serde(default = "default_ring_map")]
    pub ring_map: Roi,
    #[serde(default = "default_ring_radius_ranges")]
    pub ring_radius_ranges: [[f64; 2]; crate::calibration::MAX_RING_ROUNDS],
    pub minimap: Roi,
    pub map_width_fraction: f64,
    pub summary: BTreeMap<String, Roi>,
}
impl Default for Pack {
    fn default() -> Self {
        serde_json::from_str(include_str!("../../../packs/schema/map-pack.example.json")).unwrap()
    }
}
pub fn bounds(w: u32, h: u32, roi: Roi) -> Option<(u32, u32, u32, u32)> {
    if roi == [0., 0., 1., 1.] {
        return proportional_bounds(w, h, roi);
    }
    bounds_anchored(w, h, roi, Anchor::for_roi(roi), 1.0)
}

pub fn bounds_with_geometry(geometry: FrameGeometry, roi: Roi) -> Option<(u32, u32, u32, u32)> {
    let (width, height) = geometry.content_size();
    let (x, y, w, h) = bounds_anchored(
        width,
        height,
        roi,
        Anchor::for_roi(roi),
        geometry.horizontal_stretch_factor,
    )?;
    Some((
        x + geometry.black_bars.left,
        y + geometry.black_bars.top,
        w,
        h,
    ))
}

pub fn bounds_anchored(
    w: u32,
    h: u32,
    [x, y, a, b]: Roi,
    anchor: Anchor,
    stretch_x: f32,
) -> Option<(u32, u32, u32, u32)> {
    if !(x >= 0. && y >= 0. && a > 0. && b > 0. && x + a <= 1. && y + b <= 1.) {
        return None;
    }
    let stretch_x = if stretch_x.is_finite() {
        stretch_x.max(1.0) as f64
    } else {
        1.0
    };
    if stretch_x == 1.0 && w as u64 * 9 == h as u64 * 16 {
        return proportional_bounds(w, h, [x, y, a, b]);
    }
    let (w, h) = (w as f64, h as f64);
    let reference_width = 1920. * h / 1080. * stretch_x;
    let (left, right) = match anchor {
        Anchor::TopLeft => (x * reference_width, (x + a) * reference_width),
        Anchor::TopRight => (
            w - (1. - x) * reference_width,
            w - (1. - x - a) * reference_width,
        ),
        Anchor::Center => (
            w / 2. + (x - 0.5) * reference_width,
            w / 2. + (x + a - 0.5) * reference_width,
        ),
    };
    let (left, right) = (left.round(), right.round());
    let (top, bottom) = ((y * h).round(), ((y + b) * h).round());
    if left < 0. || top < 0. || right > w || bottom > h || right <= left || bottom <= top {
        return None;
    }
    Some((
        left as u32,
        top as u32,
        (right - left) as u32,
        (bottom - top) as u32,
    ))
}

fn proportional_bounds(w: u32, h: u32, [x, y, a, b]: Roi) -> Option<(u32, u32, u32, u32)> {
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

pub fn crop_with_geometry(i: &GrayImage, r: Roi, aspect_mode: AspectMode) -> Option<GrayImage> {
    let geometry = FrameGeometry::from_frame(i.as_raw(), i.width(), i.height(), aspect_mode);
    crop_geometry(i, r, geometry)
}

pub fn crop_geometry(i: &GrayImage, r: Roi, geometry: FrameGeometry) -> Option<GrayImage> {
    let (x, y, w, h) = bounds_with_geometry(geometry, r)?;
    let (pixels, width, height) = unstretch_gray(
        i.as_raw(),
        i.width(),
        (x, y, w, h),
        geometry.horizontal_stretch_factor,
    );
    GrayImage::from_raw(width, height, pixels)
}

fn default_big_map() -> Roi {
    [0.246875, 0.05, 0.50625, 0.9]
}

fn default_ring_map() -> Roi {
    [
        0.2526041666666667,
        0.08148148148148149,
        0.4947916666666667,
        0.7777777777777778,
    ]
}

fn default_ring_radius_ranges() -> [[f64; 2]; crate::calibration::MAX_RING_ROUNDS] {
    crate::calibration::DEFAULT_RING_RADIUS_RANGES
}

#[test]
fn minimap_anchors_across_resolutions_and_stretch() {
    let minimap = Pack::default().minimap;
    for (w, h, expected) in [
        (1920, 1080, (48, 43, 259, 259)),
        (2560, 1440, (64, 58, 346, 345)),
        (3840, 2160, (96, 86, 518, 519)),
        (2560, 1600, (71, 64, 384, 384)),
        (3440, 1440, (64, 58, 346, 345)),
    ] {
        assert_eq!(bounds(w, h, minimap), Some(expected), "{w}x{h}");
    }
    for (mode, expected) in [
        (AspectMode::Stretch4x3, (64, 43, 346, 259)),
        (AspectMode::Stretch16x10, (53, 43, 288, 259)),
    ] {
        assert_eq!(
            bounds_with_geometry(FrameGeometry::new(1920, 1080, mode), minimap),
            Some(expected)
        );
    }
}

#[test]
fn right_and_center_anchors_track_frame_edges() {
    let counter = [0.72, 0.02, 0.27, 0.12];
    assert_eq!(bounds(3440, 1440, counter), Some((2723, 29, 691, 173)));
    assert_eq!(bounds(2560, 1600, counter), Some((1764, 32, 768, 192)));
    assert_eq!(
        bounds_with_geometry(
            FrameGeometry::new(1920, 1080, AspectMode::Stretch4x3),
            counter,
        ),
        Some((1203, 22, 691, 129))
    );
    let big_map = Pack::default().big_map;
    assert_eq!(bounds(2560, 1600, big_map), Some((560, 80, 1440, 1440)));
    assert_eq!(bounds(3440, 1440, big_map), Some((1072, 72, 1296, 1296)));
    assert_eq!(
        bounds_with_geometry(
            FrameGeometry::new(1920, 1080, AspectMode::Stretch16x10),
            big_map,
        ),
        Some((420, 54, 1080, 972))
    );
}

#[test]
fn auto_crop_restores_square_minimap_pixels() {
    let minimap = Pack::default().minimap;
    for mode in [
        AspectMode::Native,
        AspectMode::Stretch4x3,
        AspectMode::Stretch16x10,
    ] {
        let geometry = FrameGeometry::new(640, 360, mode);
        let (x, y, w, h) = bounds_with_geometry(geometry, minimap).unwrap();
        let mut frame = GrayImage::from_pixel(640, 360, image::Luma([12]));
        for py in y..y + h {
            for px in x..x + w {
                if px < x + 2 || px + 2 >= x + w || py < y + 2 || py + 2 >= y + h {
                    frame.put_pixel(px, py, image::Luma([235]));
                }
            }
        }
        let cropped = crop_with_geometry(&frame, minimap, AspectMode::Auto).unwrap();
        assert_eq!(cropped.height(), h);
        assert_eq!(
            cropped.width(),
            (w as f32 / geometry.horizontal_stretch_factor).round() as u32
        );
    }
}

#[test]
fn axis_mapping_and_black_bar_origins_use_the_effective_content_frame() {
    let roi = [0.25, 0.25, 0.5, 0.5];
    assert_eq!(bounds(1440, 1080, roi), Some((240, 270, 960, 540)));
    assert_eq!(bounds(1920, 1200, roi), Some((427, 300, 1066, 600)));
    assert_eq!(bounds(3440, 1440, roi), Some((1080, 360, 1280, 720)));
    let geometry = FrameGeometry::new(1920, 1200, AspectMode::Native).with_black_bars(
        crate::geometry::BlackBars {
            top: 60,
            bottom: 60,
            left: 0,
            right: 0,
        },
    );
    assert_eq!(
        bounds_with_geometry(geometry, roi),
        Some((480, 330, 960, 540))
    );
}

#[test]
fn bottom_columns_stay_inside_all_supported_frames() {
    let rois = [
        [0.36, 0.14, 0.28, 0.26],
        [0.02, 0.50, 0.30, 0.34],
        [0.35, 0.50, 0.30, 0.34],
        [0.68, 0.50, 0.30, 0.34],
    ];
    for (width, height, mode, bars) in [
        (
            1920,
            1200,
            AspectMode::Native,
            crate::geometry::BlackBars::default(),
        ),
        (
            1728,
            1080,
            AspectMode::Native,
            crate::geometry::BlackBars::default(),
        ),
        (
            1440,
            1080,
            AspectMode::Native,
            crate::geometry::BlackBars::default(),
        ),
        (
            1920,
            1080,
            AspectMode::Stretch4x3,
            crate::geometry::BlackBars::default(),
        ),
        (
            2560,
            1440,
            AspectMode::Stretch16x10,
            crate::geometry::BlackBars::default(),
        ),
        (
            2560,
            1440,
            AspectMode::Native,
            crate::geometry::BlackBars {
                left: 320,
                ..Default::default()
            },
        ),
    ] {
        let geometry = FrameGeometry::new(width, height, mode).with_black_bars(bars);
        for roi in rois {
            assert!(
                bounds_with_geometry(geometry, roi).is_some(),
                "{mode:?} {width}x{height} {roi:?}"
            );
        }
    }
}

#[test]
fn native_1080p_is_pixel_equivalent() {
    // proportional_bounds is the unmodified 80882c1 implementation.
    for pack in [
        Pack::default(),
        serde_json::from_str(include_str!("../../../packs/s2026-ranked/storm_point.json")).unwrap(),
        serde_json::from_str(include_str!("../../../packs/s2026-ranked/e_district.json")).unwrap(),
        serde_json::from_str(include_str!("../../../packs/s2026-ranked/worlds_edge.json")).unwrap(),
    ] {
        let rois = [
            pack.minimap,
            pack.big_map,
            [0.72, 0.02, 0.27, 0.12],
            [0., 0., 1., 1.],
        ]
        .into_iter()
        .chain(pack.summary.values().copied());
        for roi in rois {
            let expected = proportional_bounds(1920, 1080, roi);
            assert_eq!(bounds(1920, 1080, roi), expected);
            for mode in [AspectMode::Auto, AspectMode::Native] {
                assert_eq!(
                    bounds_with_geometry(FrameGeometry::new(1920, 1080, mode), roi),
                    expected
                );
            }
        }
    }
}

#[test]
fn ranked_packs() {
    for json in [
        include_str!("../../../packs/s2026-ranked/storm_point.json"),
        include_str!("../../../packs/s2026-ranked/e_district.json"),
        include_str!("../../../packs/s2026-ranked/worlds_edge.json"),
    ] {
        let p: Pack = serde_json::from_str(json).unwrap();
        assert_eq!(bounds(1920, 1080, p.minimap), Some((58, 60, 224, 198)));
        assert_eq!(
            (512. * p.map_width_fraction).round() as u32,
            match p.season.as_str() {
                "s2026-ranked/worlds_edge" => 133,
                "s2026-ranked/storm_point" => 93,
                _ => 111,
            }
        );
        assert!(!p.name.is_empty() && !p.name_zh.is_empty() && !p.pois.is_empty());
        assert!(p.pois.values().flatten().all(|v| (0.0..=1.0).contains(v)));
        assert_eq!(p.summary.len(), 8);
        assert!(p.summary.values().all(|r| bounds(640, 360, *r).is_some()));
        assert_eq!(bounds(640, 360, p.big_map), Some((158, 18, 324, 324)));
    }
}
