//! Lossless, unpaced replay through the capture analyzer.
use crate::live_analyzer::LiveMatchAnalyzer;
use anyhow::{Result, ensure};
use apex_events::{cv::Image, layout::Layout, matches::MatchTracker};
use apex_store::Store;
use apex_vision::{geometry::AspectMode, summary_ocr::SummaryStats};
use image::{RgbImage, imageops};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone)]
pub struct SimulateRequest {
    pub input_path: PathBuf,
    pub db_path: Option<PathBuf>,
    pub sample_fps: f32,
    pub persist_to_db: bool,
    pub local_player_hint: Option<String>,
    pub account_override: Option<String>,
    pub aspect_mode: AspectMode,
    pub hardware_accel: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    pub db_write_lock: Option<Arc<Mutex<()>>>,
}
impl Default for SimulateRequest {
    fn default() -> Self {
        Self {
            input_path: Default::default(),
            db_path: None,
            sample_fps: 4.,
            persist_to_db: true,
            local_player_hint: None,
            account_override: None,
            aspect_mode: AspectMode::Auto,
            hardware_accel: true,
            cancel: None,
            db_write_lock: None,
        }
    }
}
#[derive(Debug, Serialize, Default)]
pub struct SimulationReport {
    pub input_path: PathBuf,
    pub frames_processed: u64,
    pub video_duration_ms: i64,
    pub elapsed_ms: u64,
    pub speedup_factor: f64,
    pub used_hardware_decode: bool,
    pub transitions: Vec<SimTransition>,
    pub matches: Vec<SimulatedMatchReport>,
}
#[derive(Debug, Serialize)]
pub struct SimTransition {
    pub timestamp_ms: i64,
    pub scene_kind: String,
    pub match_state: String,
}
#[derive(Debug, Serialize, Default)]
pub struct EventCounts {
    pub elim: usize,
    pub knock: usize,
    pub assist: usize,
    pub death: usize,
}
#[derive(Debug, Serialize)]
pub struct SimulatedMatchReport {
    pub match_id: Option<i64>,
    pub started_ms: i64,
    pub ended_ms: i64,
    pub map_name: String,
    pub events_total: usize,
    pub events_by_kind: EventCounts,
    pub hud_counter_elims: Option<i64>,
    pub hud_counter_damage: Option<i64>,
    pub track_points_count: usize,
    pub rings_count: usize,
    pub summary_stats: SummaryStats,
    pub ocr_samples: Vec<String>,
}

fn decode(
    path: &Path,
    fps: f64,
    hardware_accel: bool,
    mut feed: impl FnMut(RgbImage) -> Result<()>,
) -> Result<bool> {
    #[cfg(not(windows))]
    let _ = hardware_accel;
    if path.is_dir() {
        for file in apex_pipeline::frames(path, fps, path)? {
            feed(image::open(file)?.into_rgb8())?
        }
        return Ok(false);
    }
    #[cfg(windows)]
    return apex_pipeline::decode::stream_frames_with_options(
        path,
        fps,
        hardware_accel,
        || {},
        |_, rgb| feed(rgb.clone()),
    )
    .map(|report| report.used_hardware_decode);
    #[cfg(not(windows))]
    {
        use anyhow::Context;
        use std::{
            io::{BufRead, BufReader, Read},
            process::Stdio,
        };
        // PPM carries dimensions per frame and avoids a separate probe or PNG spool.
        let mut child = replayed_media::binaries::ffmpeg_command()?
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args([
                "-vf",
                &format!(
                    "select='isnan(prev_selected_t)+gte(t-prev_selected_t,{})'",
                    1.0 / fps
                ),
                "-fps_mode",
                "vfr",
                "-f",
                "image2pipe",
                "-vcodec",
                "ppm",
                "-",
            ])
            .stdout(Stdio::piped())
            .spawn()?;
        let result = (|| -> Result<()> {
            let mut pipe = BufReader::new(child.stdout.take().context("ffmpeg pipe")?);
            let mut line = String::new();
            loop {
                line.clear();
                if pipe.read_line(&mut line)? == 0 {
                    break;
                }
                ensure!(line.trim() == "P6", "expected PPM");
                line.clear();
                pipe.read_line(&mut line)?;
                let (w, h) = line.trim().split_once(' ').context("missing frame size")?;
                let mut img = RgbImage::new(w.parse()?, h.parse()?);
                line.clear();
                pipe.read_line(&mut line)?;
                ensure!(line.trim() == "255", "expected RGB8");
                pipe.read_exact(img.as_mut())?;
                feed(img)?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        result?;
        ensure!(status.success(), "ffmpeg failed: {status}");
        Ok(false)
    }
}

struct Segment {
    start: i64,
    confirmed: bool,
    engine: LiveMatchAnalyzer,
}
impl Segment {
    fn finish(
        self,
        end: i64,
        req: &SimulateRequest,
        db: &mut Option<Store>,
        epoch: i64,
        id: i64,
    ) -> Result<SimulatedMatchReport> {
        let snapshot = self
            .engine
            .drain(epoch + self.start, epoch + end, &req.input_path)?;
        let mut review = snapshot.review;
        if let Some(name) = req
            .account_override
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            review.game.account_name = name.to_owned();
        }
        // The workbench seeks in the original, untrimmed video.
        review.game.id = id.to_string();
        review.game.capture = "import".into();
        review.game.video_start_ms = Some(self.start);
        if let Some(store) = db {
            let _write_guard = req.db_write_lock.as_ref().map(|lock| lock.lock().unwrap());
            crate::live_analyzer::save_review_snapshot(
                &mut review,
                snapshot.review_image.as_ref(),
                req.db_path.as_deref().unwrap(),
            );
            store.save(&review)?;
        }
        let mut counts = EventCounts::default();
        let mut events_total = 0;
        for e in review.combat_events.iter().filter(|e| e.counted) {
            events_total += 1;
            match e.kind.as_str() {
                "elim" | "kill" => counts.elim += 1,
                "knock" => counts.knock += 1,
                "assist" | "assist_elim" | "assist_knock" => counts.assist += 1,
                "death" => counts.death += 1,
                _ => (),
            }
        }
        Ok(SimulatedMatchReport {
            match_id: db.is_some().then_some(id),
            started_ms: self.start,
            ended_ms: end,
            map_name: review.game.map_name,
            events_total,
            events_by_kind: counts,
            hud_counter_elims: snapshot.elims,
            hud_counter_damage: snapshot.damage,
            track_points_count: review.track_points.len(),
            rings_count: review.ring_zones.len(),
            summary_stats: snapshot.summary,
            ocr_samples: snapshot.lines,
        })
    }
}

pub fn simulate_live_video(req: SimulateRequest) -> Result<SimulationReport> {
    simulate(req, apex_pipeline::bundled_packs())
}
fn simulate(req: SimulateRequest, packs: Vec<PathBuf>) -> Result<SimulationReport> {
    let clock = Instant::now();
    let fps = f64::from(req.sample_fps);
    ensure!(
        fps.is_finite() && (1.0..=1000.).contains(&fps),
        "fps must be between 1 and 1000"
    );
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let epoch = now.as_millis() as i64;
    let mut db = if req.persist_to_db {
        let _write_guard = req.db_write_lock.as_ref().map(|lock| lock.lock().unwrap());
        Some(Store::open(
            req.db_path.as_deref().unwrap_or(Path::new("review.sqlite")),
        )?)
    } else {
        None
    };
    let mut report = SimulationReport {
        input_path: req.input_path.clone(),
        ..Default::default()
    };
    let mut tracker = MatchTracker::new(1.)?.confirm_next_opening();
    let matcher = crate::session::bundled_matcher()?;
    let mut active: Option<Segment> = None;
    let mut lobby_at = None;
    let mut scene = "";
    let mut state = "Idle";
    let mut next = 0;
    let mut finish = |segment: Segment, end, report: &mut SimulationReport| -> Result<()> {
        if !segment.confirmed || !report.matches.is_empty() && end - segment.start < 15000 {
            return Ok(());
        }
        let id = now.as_micros() as i64 + report.matches.len() as i64;
        report
            .matches
            .push(segment.finish(end, &req, &mut db, epoch, id)?);
        Ok(())
    };
    let stamp = |n: u64| (n as f64 * 1000. / fps).round() as i64;
    report.used_hardware_decode = decode(&req.input_path, fps, req.hardware_accel, |img| {
        ensure!(
            !req.cancel
                .as_ref()
                .is_some_and(|cancel| cancel.load(Ordering::Relaxed)),
            "simulation cancelled"
        );
        let t = stamp(report.frames_processed);
        report.frames_processed += 1;
        if t >= next {
            next = (t / 1000 + 1) * 1000;
            let mut thumb = imageops::resize(&img, 640, 360, imageops::Triangle).into_raw();
            for px in thumb.chunks_exact_mut(3) {
                px.swap(0, 2)
            }
            let mut frame = matcher.classify_frame(
                &Image::new(640, 360, 3, thumb)?,
                Layout::from_ratio(img.width() as f64 / img.height() as f64),
                false,
            )?;
            crate::session::check_select(&mut frame, &img, req.aspect_mode);
            scene = frame.kind;
            if scene == "lobby" {
                lobby_at.get_or_insert(t);
            } else {
                lobby_at = None;
            }
            for event in tracker.feed(t as f64 / 1000., &frame)? {
                match event.r#type.as_str() {
                    "match_end" => {
                        if let Some(segment) = active.take() {
                            finish(segment, (event.t * 1000.).round() as i64, &mut report)?
                        }
                        state = "Idle"
                    }
                    "match_pending" => {
                        if let Some(segment) = active.take()
                            && state != "Idle"
                        {
                            finish(segment, t, &mut report)?
                        }
                        state = "Countdown"
                    }
                    "match_cancel" => {
                        active = None;
                        state = "Idle"
                    }
                    "match_start" => {
                        if let Some(segment) = &mut active {
                            segment.confirmed = true;
                        }
                        state = "InMatch"
                    }
                    _ => (),
                }
            }
            // A short HUD or summary can end before the tracker confirms its start.
            if scene == "lobby"
                && active.as_ref().is_some_and(|segment| !segment.confirmed)
                && let Some(segment) = active.take()
            {
                if state != "Idle" {
                    finish(segment, t, &mut report)?
                }
                state = "Idle";
            }
            // Begin inference before HUD debounce confirms a start so short clips retain early banners.
            if active.is_none()
                && matches!(
                    scene,
                    "in_match_hud" | "spectating" | "summary" | "pre_match"
                )
            {
                active = Some(Segment {
                    start: t,
                    confirmed: matches!(scene, "in_match_hud" | "spectating" | "summary"),
                    engine: LiveMatchAnalyzer::replay(
                        req.local_player_hint.clone(),
                        packs.clone(),
                        req.aspect_mode,
                    ),
                });
            }
            if let Some(segment) = &mut active {
                if scene == "in_match_hud" {
                    segment.confirmed = true;
                    state = "InMatch"
                } else if scene == "spectating" {
                    segment.confirmed = true;
                    state = "Spectating"
                } else if scene == "summary" || scene == "lobby" {
                    segment.confirmed |= scene == "summary";
                    state = "TentativeEnd"
                }
            }
            if report
                .transitions
                .last()
                .is_none_or(|v| v.scene_kind != scene || v.match_state != state)
            {
                report.transitions.push(SimTransition {
                    timestamp_ms: t,
                    scene_kind: scene.into(),
                    match_state: state.into(),
                })
            }
        }
        if scene != "lobby"
            && let Some(s) = &active
        {
            s.engine.push(t, img, scene == "summary")?
        }
        Ok(())
    })?;
    ensure!(report.frames_processed > 0, "no video frames");
    let end = stamp(report.frames_processed);
    report.video_duration_ms = end;
    let eof = tracker.finish(end as f64 / 1000.)?;
    let boundary = lobby_at
        .or_else(|| {
            eof.iter()
                .find(|e| e.r#type == "match_end")
                .map(|e| (e.t * 1000.).round() as i64)
        })
        .unwrap_or(end);
    if let Some(segment) = active {
        finish(segment, boundary, &mut report)?;
        report.transitions.push(SimTransition {
            timestamp_ms: end,
            scene_kind: "eof".into(),
            match_state: "Idle".into(),
        });
    }
    report.elapsed_ms = clock.elapsed().as_millis() as u64;
    report.speedup_factor = end as f64 / clock.elapsed().as_secs_f64() / 1000.;
    Ok(report)
}

#[test]
fn cancellation_stops_decoding_without_saving() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let frames = tmp.path().join("frames");
    std::fs::create_dir(&frames)?;
    RgbImage::new(640, 360).save(frames.join("000.png"))?;
    let db = tmp.path().join("review.sqlite");
    let result = simulate_live_video(SimulateRequest {
        input_path: frames,
        db_path: Some(db.clone()),
        sample_fps: 1.,
        cancel: Some(Arc::new(AtomicBool::new(true))),
        ..Default::default()
    });
    assert!(result.is_err());
    assert!(
        Store::open(db)?
            .list(apex_store::Filter::default())?
            .is_empty()
    );
    Ok(())
}

#[test]
fn unconfirmed_other_frames_never_save_at_any_sampling_rate() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let frames = tmp.path().join("frames");
    std::fs::create_dir(&frames)?;
    RgbImage::new(640, 360).save(frames.join("000.png"))?;
    for sample_fps in [1., 4.] {
        let report = simulate_live_video(SimulateRequest {
            input_path: frames.clone(),
            sample_fps,
            persist_to_db: false,
            ..Default::default()
        })?;
        assert!(report.matches.is_empty(), "{sample_fps} fps: {report:?}");
    }
    Ok(())
}

#[test]
fn replay_png_sequence() -> Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let dir = root.join("frames");
    fs::create_dir(&dir)?;
    fs::create_dir(root.join("maps"))?;
    let pack = root.join("test.json");
    fs::write(
        &pack,
        include_str!("../../../packs/s2026-ranked/storm_point.json"),
    )?;
    let map = image::GrayImage::from_fn(512, 512, |x, y| {
        image::Luma([((x * 317 + y * 53 + x * y * 27) % 251) as u8])
    });
    map.save(root.join("maps/test.png"))?;
    let build = |parts: &[(&str, i64, i64)]| -> Result<RgbImage> {
        let mut thumb = RgbImage::new(640, 360);
        for (name, x, y) in parts {
            let tile = image::open(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("../../templates/apex/scene/{name}.png")),
            )?
            .into_rgb8();
            imageops::replace(&mut thumb, &tile, *x, *y);
        }
        Ok(imageops::resize(&thumb, 1920, 1080, imageops::Nearest))
    };
    let lobby = build(&[("ready_border", 247, 297), ("mode_border", 0, 268)])?;
    let mut hud = build(&[("health_border", 37, 313), ("control_objectives", 287, 24)])?;
    let tile = imageops::crop_imm(&map, 12, 18, 93, 93).to_image();
    imageops::replace(
        &mut hud,
        &image::DynamicImage::ImageLuma8(imageops::resize(&tile, 224, 198, imageops::Nearest))
            .into_rgb8(),
        58,
        60,
    );
    let skull = image::load_from_memory(include_bytes!("../../../templates/apex/icons/skull.png"))?
        .into_rgb8();
    imageops::replace(&mut hud, &skull, 800, 760);
    let summary = build(&[("summary_tabs", 196, 20)])?;
    for (i, img) in [
        &lobby, &hud, &hud, &hud, &hud, &hud, &hud, &hud, &summary, &lobby, &lobby, &lobby, &lobby,
    ]
    .iter()
    .enumerate()
    {
        let path = dir.join(format!("{i:03}-0.png"));
        img.save(&path)?;
        for j in 1..4 {
            fs::hard_link(&path, dir.join(format!("{i:03}-{j}.png")))?;
        }
    }
    let db = root.join("test.sqlite");
    let report = simulate(
        SimulateRequest {
            input_path: dir,
            db_path: Some(db.clone()),
            account_override: Some(" MisakaMikoto6606 ".into()),
            ..Default::default()
        },
        vec![pack],
    )?;
    assert_eq!(
        report
            .transitions
            .iter()
            .map(|v| v.scene_kind.as_str())
            .collect::<Vec<_>>(),
        ["lobby", "in_match_hud", "summary", "lobby", "lobby"],
        "{report:?}"
    );
    let m = &report.matches[0];
    assert!(
        m.events_by_kind.elim > 0 && m.track_points_count > 0,
        "{report:?}"
    );
    let review = Store::open(db)?
        .review(&m.match_id.unwrap().to_string())?
        .unwrap();
    assert_eq!(review.game.capture, "import");
    assert_eq!(review.track_points.len(), m.track_points_count);
    assert_eq!(
        review.game.video_path.as_deref(),
        report.input_path.to_str()
    );
    assert_eq!(review.game.account_name, "MisakaMikoto6606");
    assert_eq!(
        review.combat_events.iter().filter(|e| e.counted).count(),
        m.events_total
    );
    // Exercise the public entry point without any installed reference maps.
    let short = root.join("short");
    fs::create_dir(&short)?;
    for (i, img) in [&summary, &lobby, &lobby, &lobby, &lobby, &hud]
        .into_iter()
        .enumerate()
    {
        img.save(short.join(format!("{i}.png")))?;
    }
    let clip = simulate_live_video(SimulateRequest {
        input_path: short,
        sample_fps: 1.,
        persist_to_db: false,
        ..Default::default()
    })?;
    assert_eq!(clip.matches.len(), 1, "{clip:?}");
    assert_eq!(clip.matches[0].ended_ms, 1000);
    assert!(clip.matches.iter().all(|m| m.match_id.is_none()));
    Ok(())
}
