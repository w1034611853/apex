use apex_vision::{
    geometry::{AspectMode, FrameGeometry},
    layout::*,
    minimap::*,
    ring,
    summary_ocr::*,
};
use image::{GenericImageView, GrayImage, Luma, Rgb, RgbImage};
#[test]
fn viewport() {
    for (w, h, x, y, a, b) in [
        (1920, 1080, 0, 0, 1920, 1080),
        (2560, 1440, 0, 0, 2560, 1440),
        (3840, 2160, 0, 0, 3840, 2160),
        (2520, 1080, 300, 0, 1920, 1080),
        (1600, 1200, 0, 150, 1600, 900),
    ] {
        assert_eq!(bounds(w, h, [0., 0., 1., 1.]), Some((x, y, a, b)));
    }
}
#[test]
fn track() {
    let mut seed = 123u32;
    let map = GrayImage::from_fn(240, 160, |_, _| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        Luma([(seed >> 24) as u8])
    });
    let mut tracker = Tracker::new(&map);
    let mut path = vec![];
    for x in [10, 13, 16, 135, 138, 0, 165, 168] {
        let mut tile = map.view(x, 41, 48, 48).to_image();
        for (i, j, p) in tile.enumerate_pixels_mut() {
            p[0] = if x == 0 || (i < 14 && j < 18) {
                0
            } else {
                p[0].saturating_add(((i + j) % 6) as u8)
            }
        }
        path.push(tracker.locate(&tile));
    }
    smooth(&mut path, 24.);
    for (p, x) in path.iter().zip([10, 13, 16, 135, 138, 0, 165, 168]) {
        if x == 0 {
            assert!(p.is_none())
        } else {
            let f = p.unwrap();
            assert!((f.x - x as f32 - 24.).hypot(f.y - 65.) < 1.)
        }
    }
}
#[test]
fn circle() {
    for color in [[255, 140, 20], [255; 3]] {
        let img = RgbImage::from_fn(300, 220, |x, y| {
            Rgb(
                if ((x as f64 - 145.).hypot(y as f64 - 97.) - 74.).abs() < 1.5 || (x < 15 && y < 12)
                {
                    color
                } else {
                    [20; 3]
                },
            )
        });
        let r = ring::detect(&img).unwrap();
        assert!(
            (r.cx - 145.).hypot(r.cy - 97.) < 0.5
                && (r.radius - 74.).abs() < 0.5
                && r.confidence > 0.8,
            "{r:?}"
        );
    }
}
#[test]
fn summary() {
    let pack = Pack::default();
    let mut img = GrayImage::new(1600, 900);
    let cases = [
        ("placement", "1", 1),
        ("kills", "12", 12),
        ("assists", "3", 3),
        ("participations", "4", 4),
        ("damage", "5678", 5678),
        ("survival_time", "19:02", 1142),
        ("rp_delta", "-30", -30),
    ];
    for (name, s, _) in cases {
        let (x, y, _, _) = bounds(1600, 900, pack.summary[name]).unwrap();
        for (k, c) in s.chars().enumerate() {
            let glyph = match c {
                ':' => [0, 2, 0, 2, 0],
                '-' => [0, 0, 7, 0, 0],
                _ => DIGITS[c.to_digit(10).unwrap() as usize],
            };
            for j in 0..20 {
                for i in 0..12 {
                    if glyph[j / 4] & (4 >> (i / 4)) != 0 {
                        img.put_pixel(x + k as u32 * 16 + i, y + j as u32, Luma([255]))
                    }
                }
            }
        }
    }
    let stats = parse(
        &img,
        &pack,
        FrameGeometry::new(1600, 900, AspectMode::Native),
        &Templates,
    )
    .unwrap();
    for (name, _, v) in cases {
        assert_eq!(stats[name], Some(v), "{name}")
    }
}

#[test]
fn isolated_jump_is_a_gap() {
    let mut path = [10., 160., 12.].map(|x| {
        Some(Fix {
            x,
            y: 20.,
            confidence: 0.8,
        })
    });
    smooth(&mut path, 30.);
    assert!(path[1].is_none());
    let mut map = RgbImage::new(200, 50);
    overlay(&mut map, &path, &[0]);
    assert_eq!(map.get_pixel(10, 20).0, [255, 85, 20]);
    assert_eq!(map.get_pixel(80, 20).0, [0; 3]);
}

#[test]
fn off_grid_peak() {
    let mut seed = 31u32;
    let map = GrayImage::from_fn(400, 320, |_, _| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        Luma([(seed >> 24) as u8])
    });
    let p = Tracker::new(&map)
        .locate(&map.view(113, 73, 96, 96).to_image())
        .unwrap();
    assert_eq!((p.x, p.y), (161., 121.));
}
