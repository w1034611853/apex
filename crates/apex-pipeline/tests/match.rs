use apex_pipeline::{Analysis, analyze};
use apex_store::{Match, Review, Store};
use apex_vision::{
    layout::{Pack, bounds},
    summary_ocr::{DIGITS, Templates},
};
use image::{Rgb, RgbImage, imageops};
use std::path::Path;

#[test]
fn real_detector_through_store_and_exports() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let input = root.join("frames");
    std::fs::create_dir(&input)?;
    let pack = Pack {
        minimap: [0., 0., 48. / 1920., 48. / 1080.],
        map_width_fraction: 0.2,
        ..Pack::default()
    };
    let mut seed = 123u32;
    let map = RgbImage::from_fn(240, 160, |_, _| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        Rgb([(seed >> 24) as u8; 3])
    });
    let reference = root.join("map.png");
    map.save(&reference)?;
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../apex-events/tests/fixtures/mixtape");
    for i in 0..3 {
        let mut frame = RgbImage::new(1920, 1080);
        if i != 1 {
            imageops::replace(
                &mut frame,
                &imageops::crop_imm(&map, 10 + i * 5, 41, 48, 48).to_image(),
                0,
                0,
            );
        }
        if i > 0 {
            for (file, x, y) in [("kill_banner.png", 560, 700), ("kill_spec.png", 60, 950)] {
                imageops::replace(
                    &mut frame,
                    &image::open(fixtures.join(file))?.to_rgb8(),
                    x,
                    y,
                );
            }
        }
        frame.save(input.join(format!("{i}.png")))?;
    }
    let ring = root.join("ring.png");
    RgbImage::from_fn(240, 160, |x, y| {
        if ((x as f64 - 120.).hypot(y as f64 - 80.) - 54.).abs() < 1.5 {
            Rgb([255, 140, 20])
        } else {
            Rgb([0; 3])
        }
    })
    .save(&ring)?;
    let summary = root.join("summary.png");
    let mut img = RgbImage::new(1600, 900);
    for (key, roi) in &pack.summary {
        let (x, y, _, _) = bounds(1600, 900, *roi).unwrap();
        let text = if key == "survival_time" { "0:01" } else { "1" };
        for (k, c) in text.chars().enumerate() {
            let glyph = if c == ':' {
                [0, 2, 0, 2, 0]
            } else {
                DIGITS[c.to_digit(10).unwrap() as usize]
            };
            for j in 0..20 {
                for i in 0..12 {
                    if glyph[j / 4] & (4 >> (i / 4)) != 0 {
                        img.put_pixel(x + k as u32 * 16 + i, y + j as u32, Rgb([255; 3]));
                    }
                }
            }
        }
    }
    img.save(&summary)?;
    let db = root.join("matches.db");
    let game = Match {
        id: "test".into(),
        map_name: "Olympus".into(),
        mode: "ranked".into(),
        ..Default::default()
    };
    let review = analyze(
        &mut Store::open(&db)?,
        game,
        &Analysis {
            input: &input,
            map: &reference,
            pack: &pack,
            fps: 4.,
            window_ms: 250,
            summary: Some(&summary),
            ocr: &Templates,
            rings: vec![(250, &ring)],
            deaths_ms: vec![500],
            out: root,
            overlay: true,
        },
    )?;
    assert_eq!(review.stats.as_ref().unwrap().kills, Some(1));
    assert_eq!(review.track_points.len(), 2);
    assert!((review.ring_zones[0].radius - 54.).abs() < 1.);
    let kill = &review.combat_events[0];
    assert_eq!(
        (&*kill.kind, kill.timestamp_ms, kill.counted),
        ("kill", 250, true)
    );
    assert_eq!((kill.map_x, kill.map_y), (Some(39.), Some(65.)));
    let mut store = Store::open(&db)?;
    assert_eq!(store.review("test")?, Some(review.clone()));
    assert_eq!(
        serde_json::from_slice::<Review>(&std::fs::read(root.join("match_review.json"))?)?,
        review
    );
    let heat = store.heatmap("Olympus")?;
    assert_eq!(heat.len(), 1);
    assert_eq!(&*heat[0].kind, "death");
    assert_eq!(
        image::open(root.join("trajectory_overlay.png"))?.to_rgb8()[(39, 65)],
        Rgb([255, 85, 20])
    );
    Ok(())
}

#[test]
fn automatic_map_and_death() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let input = root.join("frames");
    std::fs::create_dir(&input)?;
    let map = root.join("map.png");
    RgbImage::new(160, 160).save(&map)?;
    let frame = RgbImage::from_fn(640, 360, |x, y| {
        let dx = (x as f64 - 320.5) / (40. * 317. / 1000.);
        let dy = (y as f64 - 169.) / (40. * 280. / 1000.);
        if !(158..482).contains(&x) || !(18..342).contains(&y) {
            Rgb([0; 3])
        } else if (dx.hypot(dy) - 1.).abs() < 0.04 {
            Rgb([255; 3])
        } else {
            Rgb([90; 3])
        }
    });
    for i in 0..21 {
        frame.save(input.join(format!("{i:02}.png")))?;
    }
    let mut recap = RgbImage::new(640, 360);
    for y in 234..239 {
        for x in 240..390 {
            recap.put_pixel(x, y, Rgb(if x < 300 { [220, 40, 40] } else { [255; 3] }));
        }
    }
    recap.save(input.join("21.png"))?;
    recap.save(input.join("22.png"))?;
    let review = analyze(
        &mut Store::open(root.join("auto.db"))?,
        Match {
            id: "auto".into(),
            map_name: "Storm Point".into(),
            ..Default::default()
        },
        &Analysis {
            input: &input,
            map: &map,
            pack: &Pack::default(),
            fps: 4.,
            window_ms: 250,
            summary: None,
            ocr: &Templates,
            rings: vec![],
            deaths_ms: vec![],
            out: root,
            overlay: false,
        },
    )?;
    assert_eq!(review.ring_zones.len(), 1);
    assert!(
        (review.ring_zones[0].radius - 40.).abs() < 1.,
        "{:?}",
        review.ring_zones
    );
    assert_eq!(
        review
            .combat_events
            .iter()
            .filter(|e| e.kind == "death")
            .map(|e| e.timestamp_ms)
            .collect::<Vec<_>>(),
        [5250]
    );
    Ok(())
}
