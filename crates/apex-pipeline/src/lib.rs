//! Analyze one pre-trimmed match. Directory frames are lexically ordered at a fixed cadence.
pub mod align;
mod auto;
pub mod heatmap;
mod media_path;
pub use media_path::strip_windows_verbatim_prefix;
#[cfg(windows)]
pub mod decode;
use anyhow::{Context, Result, ensure};
use apex_events::{cv::Image, derive::derive, detect::Detector, events::EventTracker};
use apex_store::{CombatEvent, Match, Review, RingZone, Stats, Store, TrackPoint};
use apex_vision::{
    calibration::{CalibratedZone, RingCalibrator},
    geometry::{AspectMode, FrameGeometry},
    layout::{self, Pack},
    minimap, ring, summary_ocr,
};
pub use auto::*;
use image::{
    RgbImage,
    imageops::{self, Triangle},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Analysis<'a> {
    pub input: &'a Path,
    pub map: &'a Path,
    pub pack: &'a Pack,
    pub fps: f64,
    pub window_ms: u64,
    pub summary: Option<&'a Path>,
    pub ocr: &'a dyn summary_ocr::OcrBackend,
    /// Full map crops in reference-map aspect ratio, ordered by round.
    pub rings: Vec<(i64, &'a Path)>,
    pub deaths_ms: Vec<i64>,
    pub out: &'a Path,
    pub overlay: bool,
}
pub fn frames(input: &Path, fps: f64, tmp: &Path) -> Result<Vec<PathBuf>> {
    let dir = if input.is_dir() {
        input
    } else {
        #[cfg(windows)]
        decode::decode_mp4_frames(input, fps, tmp, || {})?;
        #[cfg(not(windows))]
        {
            let status = replayed_media::binaries::ffmpeg_command()?
                .args(["-nostdin", "-v", "error", "-i"])
                .arg(input)
                .args(["-vf", &format!("fps={fps}")])
                .arg(tmp.join("%09d.png"))
                .status()
                .context("launch ffmpeg")?;
            ensure!(status.success(), "ffmpeg failed");
        }
        tmp
    };
    let mut files = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    files.retain(|p| {
        p.is_file()
            && p.extension().is_some_and(|e| {
                matches!(
                    e.to_string_lossy().to_lowercase().as_str(),
                    "png" | "jpg" | "jpeg"
                )
            })
    });
    files.sort();
    ensure!(!files.is_empty(), "no frames");
    Ok(files)
}

pub fn hud(
    img: &RgbImage,
    profile: &apex_events::profile::Profile,
) -> Result<(Image<u8>, Image<u8>)> {
    use apex_events::layout::{BANNER_ANCHOR, SPEC_ANCHOR};
    Ok((
        hud_crop(img, profile.banner_roi, BANNER_ANCHOR)?,
        hud_crop(img, profile.spec_roi, SPEC_ANCHOR)?,
    ))
}
fn hud_crop(
    img: &RgbImage,
    [x, y, w, h]: [i32; 4],
    anchor: apex_events::layout::Anchor,
) -> Result<Image<u8>> {
    use apex_events::layout::Layout;
    let (iw, ih) = img.dimensions();
    let layout = Layout::from_ratio(iw as f64 / ih as f64);
    let [left, top, width, height] = layout.source_rect([x, y, w, h], anchor);
    let sx = |v: f64| (v * iw as f64 / 1920.).round() as u32;
    let sy = |v: f64| (v * ih as f64 / 1080.).round() as u32;
    let (x, y) = (sx(left), sy(top));
    let (right, bottom) = (sx(left + width), sy(top + height));
    ensure!(
        right > x && bottom > y && right <= iw && bottom <= ih,
        "invalid HUD crop"
    );
    let (a, b) = (right - x, bottom - y);
    let crop = imageops::crop_imm(img, x, y, a, b);
    let mut rgb = imageops::resize(&*crop, w as u32, h as u32, Triangle);
    for px in rgb.pixels_mut() {
        px.0.swap(0, 2);
    }
    Image::new(w as usize, h as usize, 3, rgb.into_raw())
}
fn stats(path: &Path, opts: &Analysis, partial: bool) -> Result<Stats> {
    let image = image::open(path)?.to_luma8();
    let geometry = FrameGeometry::from_frame(
        image.as_raw(),
        image.width(),
        image.height(),
        AspectMode::Auto,
    );
    let fields = summary_ocr::parse(&image, opts.pack, geometry, opts.ocr)?;
    let get = |key: &str| fields.get(key).copied().flatten();
    ensure!(
        fields.iter().any(|(k, v)| k != "legend" && v.is_some()),
        "no summary fields"
    );
    let required = |key: &str| -> Result<Option<i64>> {
        let value = get(key);
        ensure!(partial || value.is_some(), "missing summary field {key}");
        Ok(value)
    };
    Ok(Stats {
        placement: get("placement"),
        kills: required("kills")?,
        assists: required("assists")?,
        participations: required("participations")?,
        damage: required("damage")?,
        survival_secs: required("survival_time")?,
        rp_delta: get("rp_delta"),
        ..Default::default()
    })
}
pub fn analyze(store: &mut Store, game: Match, opts: &Analysis) -> Result<Review> {
    analyze_with_checkpoint(store, game, opts, None, || {})
}

/// The caller can park its analysis thread between expensive frame operations.
/// Supply a frame directory when decoding also needs cooperative scheduling.
pub fn analyze_with_checkpoint(
    store: &mut Store,
    game: Match,
    opts: &Analysis,
    // Original media and authoritative Unix end time for predecoded inputs.
    recording: Option<(&Path, i64)>,
    checkpoint: impl Fn(),
) -> Result<Review> {
    analyze_inner(store, game, opts, recording, checkpoint, false)
}
fn analyze_inner(
    store: &mut Store,
    mut game: Match,
    opts: &Analysis,
    // Original media and authoritative Unix end time for predecoded inputs.
    recording: Option<(&Path, i64)>,
    checkpoint: impl Fn(),
    auto: bool,
) -> Result<Review> {
    checkpoint();
    ensure!(!game.id.is_empty(), "missing match ID");
    let fps = opts.fps;
    ensure!(
        (4.0..=1000.).contains(&fps),
        "event tracking requires 4–1000 fps"
    );
    let map = if auto && opts.map.as_os_str().is_empty() {
        None
    } else {
        Some(image::open(opts.map)?)
    };
    let (width, height) = map
        .as_ref()
        .map(|m| (m.width(), m.height()))
        .unwrap_or_default();
    let side = (width as f64 * opts.pack.map_width_fraction).round() as u32;
    ensure!(
        map.is_none() || side >= 16 && side <= width.min(height),
        "invalid minimap scale"
    );
    let mut tracker = map.as_ref().map(|m| minimap::Tracker::new(&m.to_luma8()));
    let registration_tracker = map
        .as_ref()
        .map(|map| minimap::Tracker::new(&map.thumbnail(512, 512).to_luma8()));
    let profile = apex_events::load_default_profile()?;
    let detector = Detector::new(&profile, 1., None, None)?;
    let mut events = EventTracker::new(&profile, None);
    let tmp = tempfile::tempdir()?;
    let ms = |i: usize| (i as f64 * 1000. / fps).round() as i64;
    let mut path = Vec::new();
    let mut deaths = opts.deaths_ms.clone();
    let mut death = apex_vision::death::LifeDetector::default();
    let mut ring_zones = Vec::new();
    let mut calibrator = RingCalibrator::new(width as f64, opts.pack.ring_radius_ranges);
    let mut next_scan = 0;
    let files = frames(opts.input, fps, tmp.path())?;
    for (i, file) in files.iter().enumerate() {
        checkpoint();
        let img = image::open(file).with_context(|| file.display().to_string())?;
        let rgb = img.to_rgb8();
        let (banner, spec) = hud(&rgb, &profile)?;
        let frame = detector.detect(&banner, &spec)?;
        let t = ms(i);
        let cue = apex_vision::death::signal(&rgb);
        if opts.deaths_ms.is_empty()
            && let Some(start) = death
                .feed(
                    t,
                    cue,
                    frame.spectating,
                    cue == Some(apex_vision::death::Signal::Recap),
                    !frame.spectating && cue.is_none(),
                )
                .death
        {
            deaths.push(start);
        }
        events.feed(i as f64 / fps, frame);
        let Some(tracker) = tracker.as_mut() else {
            path.push(None);
            continue;
        };
        let big_map = opts.rings.is_empty()
            && width == height
            && t >= next_scan
            && ring::is_big_map_frame(&rgb, opts.pack);
        if big_map {
            next_scan = t + 1000;
            if let Some((x, y, w, h)) =
                layout::bounds(rgb.width(), rgb.height(), opts.pack.ring_map)
            {
                let crop = imageops::crop_imm(&rgb, x, y, w, h).to_image();
                let gray = imageops::grayscale(&crop);
                let registration = registration_tracker.as_ref().and_then(|tracker| {
                    [512, 384, 256, 192]
                        .into_iter()
                        .filter_map(|viewport| {
                            let tile = imageops::resize(&gray, viewport, viewport, Triangle);
                            let fix = tracker
                                .search(&tile, None)
                                .filter(|fix| fix.confidence >= 0.38)?;
                            Some((fix, viewport))
                        })
                        .max_by(|a, b| a.0.confidence.total_cmp(&b.0.confidence))
                });
                if let Some((r, side)) = ring::detect_full_map(&crop) {
                    let mut calibrated = if let Some((fix, viewport)) = registration {
                        let scale = viewport as f64 * width as f64 / (512. * side as f64);
                        ring::Ring {
                            cx: fix.x as f64 / 512. * width as f64
                                + (r.cx - side as f64 / 2.) * scale,
                            cy: fix.y as f64 / 512. * width as f64
                                + (r.cy - side as f64 / 2.) * scale,
                            radius: r.radius * scale,
                            confidence: r.confidence * fix.confidence as f64,
                        }
                    } else {
                        let scale = width as f64 / side as f64;
                        ring::Ring {
                            cx: r.cx * scale,
                            cy: r.cy * scale,
                            radius: r.radius * scale,
                            confidence: r.confidence,
                        }
                    };
                    calibrated.confidence = calibrated.confidence.clamp(0., 1.);
                    calibrator.observe_full_map(calibrated, t);
                }
            }
            path.push(None);
            continue;
        }
        let (x, y, w, h) = layout::bounds(rgb.width(), rgb.height(), opts.pack.minimap)
            .context("invalid minimap ROI")?;
        let rgb_tile = imageops::crop_imm(&rgb, x, y, w, h).to_image();
        let tile = imageops::grayscale(&rgb_tile);
        let fix = tracker.locate_at(&imageops::resize(&tile, side, side, Triangle), t);
        if width == height
            && let Some(fix) = fix
        {
            calibrator.observe_minimap(
                &rgb_tile,
                fix,
                width as f64 * opts.pack.map_width_fraction,
                t,
            );
        }
        path.push(fix);
    }
    checkpoint();
    let map_scale = 1000. / width as f64;
    ring_zones.extend(
        calibrator
            .zones()
            .iter()
            .map(|zone| calibrated_zone(zone, map_scale)),
    );
    minimap::smooth(&mut path, side as f32 / 2.);
    let duration = ms(path.len());
    game.ended_at = Some(
        game.started_at
            .checked_add(duration)
            .context("match time overflow")?,
    );
    game.pack_id = map.as_ref().map(|_| opts.pack.season.clone());
    game.video_path = opts
        .input
        .is_file()
        .then(|| opts.input.display().to_string());
    if let Some((source, end)) = recording {
        ensure!(end >= game.started_at, "invalid recording interval");
        game.video_path = Some(source.display().to_string());
        game.ended_at = Some(end);
    }
    game.status = "complete".into();
    let track_points: Vec<_> = path
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            p.map(|f| TrackPoint {
                timestamp_ms: ms(i),
                map_x: f.x.into(),
                map_y: f.y.into(),
                confidence: f.confidence.clamp(0., 1.).into(),
                ..Default::default()
            })
        })
        .collect();
    let (raw, spec) = events.finish();
    let mut combat_events = align::align(
        &derive(&raw, &spec, &profile),
        &track_points,
        opts.window_ms,
    );
    for &t in &deaths {
        ensure!((0..duration).contains(&t), "death outside match");
        let (map_x, map_y) = align::position(&track_points, t, opts.window_ms).unzip();
        combat_events.push(CombatEvent {
            id: format!("death-{t}"),
            timestamp_ms: t,
            kind: "death".into(),
            map_x,
            map_y,
            confidence: if opts.deaths_ms.is_empty() { 0.75 } else { 1. },
            counted: true,
            label: None,
        });
    }
    combat_events.sort_by_key(|e| e.timestamp_ms);

    for (i, &(t, file)) in opts.rings.iter().enumerate() {
        ensure!(
            (0..duration).contains(&t) && (i == 0 || t >= opts.rings[i - 1].0),
            "invalid ring time"
        );
        let crop = image::open(file)?.to_rgb8();
        ensure!(
            crop.width() as u64 * height as u64 == crop.height() as u64 * width as u64,
            "big map must match reference aspect ratio"
        );
        let scale = width as f64 / crop.width() as f64;
        let r = ring::detect(&crop).context("ring not detected")?;
        ring_zones.push(zone(&r, scale, t, i));
    }
    checkpoint();
    let review = Review {
        game,
        stats: if auto {
            opts.summary
                .and_then(|p| stats(p, opts, true).ok())
                .or_else(|| {
                    let snapshot = opts.summary?;
                    if snapshot.parent() == Some(opts.input) {
                        return None;
                    }
                    let file = auto::summary_frame(&files, &checkpoint)?;
                    stats(&file, opts, true).ok()
                })
        } else {
            opts.summary.map(|p| stats(p, opts, false)).transpose()?
        },
        combat_events,
        track_points,
        ring_zones,
        squad_members: Vec::new(),
    };
    if auto {
        store.save(&review)?;
    }
    fs::create_dir_all(opts.out)?;
    let staging = tempfile::tempdir_in(opts.out)?;
    let json = "match_review.json";
    let png = "trajectory_overlay.png";
    fs::write(
        staging.path().join(json),
        serde_json::to_vec_pretty(&review)?,
    )?;
    if opts.overlay {
        let mut canvas = map.context("missing overlay map")?.to_rgb8();
        minimap::overlay(&mut canvas, &path, &[]);
        for e in review.combat_events.iter().filter(|e| e.counted) {
            if let Some((x, y)) = e.map_x.zip(e.map_y) {
                minimap::overlay(
                    &mut canvas,
                    &[Some(minimap::Fix {
                        x: x as f32,
                        y: y as f32,
                        confidence: e.confidence as f32,
                    })],
                    &[0],
                );
            }
        }
        canvas.save(staging.path().join(png))?;
    }
    if !auto {
        store.save(&review)?;
    }
    for name in [json, png]
        .into_iter()
        .take(if opts.overlay { 2 } else { 1 })
    {
        fs::rename(staging.path().join(name), opts.out.join(name))
            .context("match saved but export failed")?;
    }
    Ok(review)
}

pub fn calibrated_zone(zone: &CalibratedZone, scale: f64) -> RingZone {
    RingZone {
        round: zone.round as i64,
        timestamp_ms: zone.discovered_at_ms,
        center_x: zone.center_x * scale,
        center_y: zone.center_y * scale,
        radius: zone.radius * scale,
        kind: "ring".into(),
        confidence: zone.confidence,
        source: match zone.source {
            apex_vision::calibration::RingSource::FullMap => "full_map",
            apex_vision::calibration::RingSource::MinimapArc => "minimap_arc",
        }
        .into(),
        closing_started_at_ms: zone.closing_started_at_ms,
        closed_at_ms: zone.closed_at_ms,
    }
}

pub fn zone(r: &ring::Ring, scale: f64, t: i64, i: usize) -> RingZone {
    RingZone {
        round: i as i64 + 1,
        timestamp_ms: t,
        center_x: r.cx * scale,
        center_y: r.cy * scale,
        radius: r.radius * scale,
        kind: "ring".into(),
        confidence: r.confidence,
        source: "full_map".into(),
        closing_started_at_ms: None,
        closed_at_ms: None,
    }
}
