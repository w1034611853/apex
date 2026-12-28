use apex_store::HeatPoint;
use image::RgbImage;

pub fn within_playable_bounds(x: f64, y: f64) -> bool {
    x.is_finite() && y.is_finite() && (40.0..=960.0).contains(&x) && (40.0..=960.0).contains(&y)
}

fn terrain_pixel([r, g, b]: [u8; 3]) -> bool {
    let luma = (77 * u16::from(r) + 150 * u16::from(g) + 29 * u16::from(b)) >> 8;
    luma >= 12 || r.max(g).max(b) >= 36
}

fn playable_at(img: &RgbImage, x: f64, y: f64) -> bool {
    let px = (x / 1000.0 * f64::from(img.width() - 1)).round() as i32;
    let py = (y / 1000.0 * f64::from(img.height() - 1)).round() as i32;
    for dy in -2..=2 {
        for dx in -2..=2 {
            let sx = (px + dx).clamp(0, img.width() as i32 - 1) as u32;
            let sy = (py + dy).clamp(0, img.height() as i32 - 1) as u32;
            if terrain_pixel(img.get_pixel(sx, sy).0) {
                return true;
            }
        }
    }
    false
}

pub fn filter_heatmap_points(map_name: &str, points: Vec<HeatPoint>) -> Vec<HeatPoint> {
    let map = super::auto::embedded_map_jpeg(map_name)
        .and_then(|jpeg| image::load_from_memory(jpeg).ok())
        .map(|image| image.to_rgb8());
    points
        .into_iter()
        .filter(|point| {
            within_playable_bounds(point.map_x, point.map_y)
                && map
                    .as_ref()
                    .is_none_or(|img| playable_at(img, point.map_x, point.map_y))
        })
        .collect()
}

#[test]
fn void_and_extreme_edge_points_are_excluded_before_counting() {
    let map = RgbImage::from_fn(100, 100, |x, y| {
        if (10..90).contains(&x) && (10..90).contains(&y) {
            image::Rgb([42, 55, 62])
        } else {
            image::Rgb([0, 0, 0])
        }
    });
    assert!(playable_at(&map, 500., 500.));
    assert!(!playable_at(&map, 50., 550.));
    assert!(!within_playable_bounds(20., 500.));
    assert!(!within_playable_bounds(500., 980.));
}

#[test]
fn embedded_worlds_edge_void_does_not_emit_heatmap_blobs() {
    let point = |map_x, map_y| HeatPoint {
        kind: "kill".into(),
        map_x,
        map_y,
        count: 3,
    };
    let points = filter_heatmap_points(
        "世界尽头",
        vec![
            point(50., 550.),
            point(250., 50.),
            point(500., 500.),
            point(20., 500.),
        ],
    );
    assert_eq!(points.len(), 1);
    assert_eq!((points[0].map_x, points[0].map_y), (500., 500.));
}
