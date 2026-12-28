use super::*;

#[derive(Default)]
pub struct AutoOverrides {
    pub fps: Option<f64>,
    pub pack_path: Option<PathBuf>,
    pub map_image: Option<PathBuf>,
    pub map_name: Option<String>,
    pub legend: Option<String>,
    pub player_hint: Option<String>,
    pub summary: Option<PathBuf>,
    pub started_at: Option<i64>,
    pub recording: Option<(PathBuf, i64)>,
}

macro_rules! pack {
    ($name:literal) => {{
        const JPEG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".jpg"));
        const _: () = assert!(!JPEG.is_empty(), "empty embedded map");
        (
            $name,
            include_str!(concat!("../../../packs/s2026-ranked/", $name, ".json")),
            JPEG,
        )
    }};
}
const EMBEDDED: &[(&str, &str, &[u8])] = &[
    pack!("storm_point"),
    pack!("e_district"),
    pack!("worlds_edge"),
];

pub const EMBEDDED_PACK_COUNT: usize = EMBEDDED.len();

pub fn embedded_map_jpeg(map_name_or_id: &str) -> Option<&'static [u8]> {
    let name = match map_name_or_id.trim().to_lowercase().as_str() {
        "世界尽头" | "worlds_edge" | "world's edge" | "s2026-ranked/worlds_edge" => {
            "worlds_edge"
        }
        "风暴点" | "storm_point" | "storm point" | "s2026-ranked/storm_point" => "storm_point",
        "电涌区" | "e_district" | "e-district" | "s2026-ranked/e_district" => "e_district",
        _ => return None,
    };
    EMBEDDED
        .iter()
        .find_map(|(key, _, jpeg)| (*key == name).then_some(*jpeg))
}

/// Live capture and startup diagnostics use the same bytes, independently
/// of the launch directory, loose JSON files, and temporary directories.
pub fn embedded_maps() -> impl Iterator<Item = (Pack, image::GrayImage)> {
    EMBEDDED.iter().filter_map(|(_, json, jpeg)| {
        let pack = serde_json::from_str(json).ok()?;
        let img = image::load_from_memory(jpeg).ok()?;
        Some((pack, img.thumbnail(512, 512).to_luma8()))
    })
}

fn embedded_packs() -> &'static Path {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let d = tempfile::tempdir().expect("pack directory");
        let maps = d.path().join("maps");
        fs::create_dir(&maps).unwrap();
        for (name, json, jpeg) in EMBEDDED {
            fs::write(d.path().join(format!("{name}.json")), json).unwrap();
            fs::write(maps.join(format!("{name}.jpg")), jpeg).unwrap();
        }
        d
    })
    .path()
}
pub fn bundled_packs() -> Vec<PathBuf> {
    let dirs = apex_events::resource_dirs("packs/s2026-ranked");
    EMBEDDED
        .iter()
        .map(|(name, _, _)| {
            let json = format!("{name}.json");
            dirs.iter()
                .find(|d| {
                    d.join(&json).is_file()
                        && ["png", "jpg"]
                            .iter()
                            .any(|ext| d.join("maps").join(format!("{name}.{ext}")).is_file())
                })
                .map_or_else(|| embedded_packs().join(&json), |d| d.join(&json))
        })
        .collect()
}

#[test]
fn embedded_maps_are_present_and_decodable() {
    let maps: Vec<_> = embedded_maps().collect();
    assert_eq!(maps.len(), 3);
    for ((pack, img), (name, _, _)) in maps.iter().zip(EMBEDDED) {
        assert_eq!(pack.season, format!("s2026-ranked/{name}"));
        assert_eq!(img.dimensions(), (512, 512));
    }
}

#[test]
fn embedded_map_jpeg_accepts_ids_and_display_names() {
    for names in [
        ["世界尽头", "worlds_edge", "World's Edge"],
        ["风暴点", "storm_point", "Storm Point"],
        ["电涌区", "e_district", "E-District"],
    ] {
        for name in names {
            let jpeg = embedded_map_jpeg(name).unwrap();
            assert!(jpeg.len() > 4);
            assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
            assert_eq!(&jpeg[jpeg.len() - 2..], &[0xff, 0xd9]);
        }
    }
    assert!(embedded_map_jpeg("unknown").is_none());
}

pub fn analyze_match_auto(
    video_path: &Path,
    db_path: &Path,
    output_dir: Option<&Path>,
    overrides: Option<AutoOverrides>,
) -> Result<Review> {
    analyze_auto_with_checkpoint(
        video_path,
        db_path,
        output_dir,
        overrides.unwrap_or_default(),
        || {},
    )
}

pub(super) fn summary_frame(files: &[PathBuf], checkpoint: &impl Fn()) -> Option<PathBuf> {
    let matcher = apex_events::SceneMatcher::new(None).ok()?;
    for file in files.iter().rev().take(240).step_by(4) {
        checkpoint();
        let img = image::open(file).ok()?;
        if img.width() < 640 || img.height() < 360 {
            continue;
        }
        let layout =
            apex_events::layout::Layout::from_ratio(img.width() as f64 / img.height() as f64);
        let thumb = img.resize_exact(640, 360, Triangle).to_luma8();
        let gray = Image::new(640, 360, 1, thumb.into_raw()).ok()?;
        if matcher
            .match_score(&layout.reference_thumb(&gray).ok()?, "summary_tabs")
            .ok()?
            >= 0.8
        {
            return Some(file.clone());
        }
    }
    None
}

pub fn analyze_auto_with_checkpoint(
    input: &Path,
    db: &Path,
    out: Option<&Path>,
    o: AutoOverrides,
    checkpoint: impl Fn(),
) -> Result<Review> {
    analyze_candidates(input, db, out, o, checkpoint, bundled_packs())
}

fn analyze_candidates(
    input: &Path,
    db: &Path,
    out: Option<&Path>,
    o: AutoOverrides,
    checkpoint: impl Fn(),
    packs: Vec<PathBuf>,
) -> Result<Review> {
    // Keep COM initialized on the worker through WinRT OCR, after Reader drops.
    #[cfg(windows)]
    let _runtime = decode::Runtime::start()?;
    let tmp = tempfile::tempdir()?;
    let fps = o.fps.unwrap_or(4.);
    anyhow::ensure!((4.0..=60.0).contains(&fps), "采样帧率应为 4–60");
    let files = frames(input, fps, tmp.path())?;
    let start = o.started_at.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
    });
    let id = format!("apex-{start}");
    let default_out = db.with_file_name(&id);
    // All ranked maps share this HUD layout. Keep it available without external assets.
    let mut pack: Pack =
        serde_json::from_str(include_str!("../../../packs/s2026-ranked/storm_point.json"))?;
    pack.name_zh.clear();
    pack.name.clear();
    pack.season = "s2026-ranked".into();
    let explicit_image = o.map_image.is_some();
    let mut map = o.map_image;
    let mut best = 0.;
    let mut name = o.map_name;
    let manual = o.pack_path.is_some();
    let candidates = o.pack_path.map(|p| vec![p]).unwrap_or(packs);
    let samples: Vec<_> = files
        .iter()
        .skip(files.len() / 5)
        .step_by((files.len() / 5).max(1))
        .take(4)
        .map(|p| {
            checkpoint();
            image::open(p).map(|i| i.to_luma8())
        })
        .collect::<Result<_, _>>()?;
    for path in candidates {
        checkpoint();
        let candidate: Pack = serde_json::from_slice(&fs::read(&path)?)?;
        let stem = path.file_stem().context("pack filename")?;
        let png = path.with_file_name("maps").join(stem).with_extension("png");
        let png = if png.is_file() {
            png
        } else {
            png.with_extension("jpg")
        };
        let selected = manual
            || name.as_ref().is_some_and(|n| {
                n == &candidate.name || n == &candidate.name_zh || n == &stem.to_string_lossy()
            })
            || map
                .as_ref()
                .is_some_and(|p| p.file_stem() == Some(stem) && explicit_image);
        if selected {
            pack = candidate;
            if map.is_none() && png.is_file() {
                map = Some(png)
            }
            break;
        }
        if name.is_some() || explicit_image || !png.is_file() {
            continue;
        }
        // Bound the global search independently of 2K/4K asset resolution.
        let backdrop = image::open(&png)?;
        let backdrop = if backdrop.width() > 512 {
            backdrop.thumbnail(512, 512)
        } else {
            backdrop
        }
        .to_luma8();
        let side = (backdrop.width() as f64 * candidate.map_width_fraction).round() as u32;
        if side < 16 || side > backdrop.width().min(backdrop.height()) {
            continue;
        }
        let mut tracker = minimap::Tracker::new(&backdrop);
        let mut score = 0.;
        for sample in &samples {
            checkpoint();
            if let Some(tile) = layout::crop(sample, candidate.minimap) {
                if let Some(fix) = tracker.locate(&imageops::resize(&tile, side, side, Triangle)) {
                    score += fix.confidence;
                }
            }
        }
        if score > best {
            best = score;
            pack = candidate;
            map = Some(png);
        }
    }
    if name.is_none() && (best > 0. || manual || map.is_some()) && !pack.name_zh.is_empty() {
        name = Some(pack.name_zh.clone())
    }
    let mut game = Match {
        capture: "import".into(),
        id,
        started_at: start,
        map_name: name.unwrap_or_else(|| "未知地图".into()),
        legend: o.legend.unwrap_or_else(|| "未知传奇".into()),
        account_name: o.player_hint.as_deref().unwrap_or_default().trim().into(),
        ..Default::default()
    };
    let summary = o
        .summary
        .filter(|p| p.is_file())
        .or_else(|| summary_frame(&files, &checkpoint));
    let opts = Analysis {
        input: files[0].parent().unwrap(),
        map: map.as_deref().unwrap_or(Path::new("")),
        pack: &pack,
        fps,
        window_ms: 1000,
        summary: summary.as_deref(),
        ocr: &summary_ocr::default_ocr_backend(),
        rings: vec![],
        deaths_ms: vec![],
        out: out.unwrap_or(&default_out),
        overlay: false,
    };
    if game.legend == "未知传奇" {
        if let Some(text) = summary
            .as_ref()
            .and_then(|p| image::open(p).ok())
            .and_then(|img| {
                let gray = img.to_luma8();
                layout::crop_with_geometry(
                    &gray,
                    *pack.summary.get("legend")?,
                    apex_vision::geometry::AspectMode::Auto,
                )
            })
            .and_then(|roi| opts.ocr.read(&roi).ok())
            .filter(|s| s.chars().any(char::is_alphabetic))
        {
            game.legend = text;
        }
    }
    let recording = o
        .recording
        .as_ref()
        .map(|(p, end)| (p.as_path(), *end))
        .or_else(|| {
            input.is_file().then_some((
                input,
                start + (files.len() as f64 * 1000. / fps).round() as i64,
            ))
        });
    analyze_inner(
        &mut Store::open(db)?,
        game,
        &opts,
        recording,
        checkpoint,
        true,
    )
}

#[test]
fn video_and_db_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let frames = dir.path().join("frames");
    fs::create_dir(&frames)?;
    let frame = RgbImage::new(640, 360);
    for i in 0..2 {
        frame.save(frames.join(format!("{i:09}.png")))?;
    }
    let db = dir.path().join("review.db");
    let review = analyze_match_auto(&frames, &db, None, None)?;
    let saved = Store::open(&db)?.review(&review.game.id)?.unwrap();
    assert_eq!(saved.game.map_name, "未知地图");
    assert_eq!(saved.game.legend, "未知传奇");
    assert!(saved.game.video_path.is_none());
    assert!(saved.track_points.is_empty());
    Ok(())
}

#[cfg(not(windows))]
#[test]
#[ignore = "requires ffmpeg on PATH"]
fn mp4_and_db_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let video = dir.path().join("test.mp4");
    let db = dir.path().join("review.db");
    let status = replayed_media::binaries::ffmpeg_command()?
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=size=640x360:rate=4:duration=0.5",
            "-c:v",
            "mpeg4",
        ])
        .arg(&video)
        .status()?;
    assert!(status.success());
    let review = analyze_match_auto(&video, &db, None, None)?;
    let saved = Store::open(&db)?.review(&review.game.id)?.unwrap();
    assert_eq!(saved.game.map_name, "未知地图");
    assert_eq!(saved.game.legend, "未知传奇");
    assert_eq!(saved.game.video_path.as_deref(), video.to_str());
    assert!(saved.track_points.is_empty());
    Ok(())
}

#[test]
fn selects_matching_backdrop() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let maps = root.join("maps");
    let frames = root.join("frames");
    fs::create_dir(&maps)?;
    fs::create_dir(&frames)?;
    let packs = bundled_packs()
        .into_iter()
        .map(|p| {
            let dest = root.join(p.file_name().unwrap());
            fs::copy(p, &dest)?;
            Ok(dest)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut seed = 17u32;
    for pack in &packs {
        let map = image::GrayImage::from_fn(125, 125, |_, _| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            image::Luma([(seed >> 24) as u8])
        });
        let stem = pack.file_stem().unwrap();
        map.save(maps.join(stem).with_extension("png"))?;
        if stem == "e_district" {
            let tile = imageops::crop_imm(&map, 42, 24, 27, 27).to_image();
            let mut frame = image::GrayImage::new(640, 360);
            imageops::replace(
                &mut frame,
                &imageops::resize(&tile, 75, 66, imageops::Nearest),
                19,
                20,
            );
            frame.save(frames.join("000.png"))?;
        }
    }
    let review = analyze_candidates(
        &frames,
        &root.join("test.db"),
        None,
        Default::default(),
        || {},
        packs,
    )?;
    assert_eq!(
        review.game.pack_id.as_deref(),
        Some("s2026-ranked/e_district")
    );
    Ok(())
}

#[test]
fn embedded_ranked_packs_parse() -> Result<()> {
    for name in ["storm_point", "e_district", "worlds_edge"] {
        let _: Pack =
            serde_json::from_slice(&fs::read(embedded_packs().join(format!("{name}.json")))?)?;
    }
    Ok(())
}
