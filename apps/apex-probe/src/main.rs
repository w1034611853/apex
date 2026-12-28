use anyhow::{Context, Result, ensure};
use apex_pipeline::{Analysis, analyze, calibrated_zone, frames};
use apex_store::{Filter, Match, Store};
use apex_vision::{
    layout::{self, Pack},
    minimap, ring,
    summary_ocr::{self, Tesseract},
};
use clap::{Parser, Subcommand};
use std::{fs, path::PathBuf};
#[derive(Parser)]
struct Args {
    #[arg(long, global = true)]
    pack: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}
#[derive(clap::Args)]
struct AnalyzeArgs {
    #[arg(long)]
    input: PathBuf,
    /// Reference map image.
    #[arg(long)]
    map: PathBuf,
    #[arg(long)]
    map_name: Option<String>,
    #[arg(long)]
    db: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// An existing ID replaces its complete snapshot.
    #[arg(long)]
    id: Option<String>,
    /// Unix milliseconds, defaults to input creation time or modification time.
    #[arg(long)]
    started_at: Option<i64>,
    #[arg(long, default_value = "unknown")]
    legend: String,
    #[arg(long, default_value = "unknown")]
    mode: String,
    #[arg(long, default_value_t = 4.)]
    fps: f64,
    #[arg(long, default_value_t = 1000)]
    window_ms: u64,
    #[arg(long)]
    summary: Option<PathBuf>,
    #[arg(long)]
    tesseract: bool,
    /// Full map crops in round order. Supply a matching --ring-ms for each (default 0).
    #[arg(long)]
    big_map: Vec<PathBuf>,
    #[arg(long, value_delimiter = ',')]
    ring_ms: Vec<i64>,
    /// Explicit death timestamps relative to match start.
    #[arg(long, value_delimiter = ',')]
    death_ms: Vec<i64>,
}
#[derive(Subcommand)]
enum Cmd {
    /// Replay a video or ordered PNG frames through live recognition. Add --db to save matches.
    SimulateLive {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        db: Option<PathBuf>,
        #[arg(long, default_value_t = 4.)]
        fps: f32,
        #[arg(long)]
        player: Option<String>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Analyze one trimmed recording or a directory of lexically ordered frames.
    AnalyzeMatch(Box<AnalyzeArgs>),
    ListMatches {
        #[arg(long)]
        db: PathBuf,
    },
    Heatmap {
        #[arg(long)]
        db: PathBuf,
        #[arg(long)]
        map: String,
    },

    Track {
        #[arg(long)]
        map: PathBuf,
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value_t = 1.)]
        fps: f64,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_delimiter = ',')]
        events: Vec<usize>,
    },
    Ring {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        full_map: bool,
        #[arg(long)]
        minimap: bool,
        #[arg(long)]
        map: Option<PathBuf>,
    },
    Summary {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        tesseract: bool,
    },
}
fn main() -> Result<()> {
    let args = Args::parse();
    let pack: Pack = match args.pack {
        Some(p) => serde_json::from_slice(&fs::read(p)?)?,
        None => Pack::default(),
    };
    match args.cmd {
        Cmd::SimulateLive {
            input,
            db,
            fps,
            player,
            out,
        } => {
            use apex_recorder::simulator::*;
            let report = simulate_live_video(SimulateRequest {
                input_path: input,
                persist_to_db: db.is_some(),
                db_path: db,
                sample_fps: fps,
                local_player_hint: player,
                ..Default::default()
            })?;
            println!(
                "{} frames · {} ms video · {} ms elapsed · {:.1}x · {} matches",
                report.frames_processed,
                report.video_duration_ms,
                report.elapsed_ms,
                report.speedup_factor,
                report.matches.len()
            );
            println!("Start–end (ms) | Map | Elim Knock Assist Death | Track Rings | ID");
            for m in &report.matches {
                let c = &m.events_by_kind;
                println!(
                    "{}–{} | {} | {} {} {} {} | {} {} | {}",
                    m.started_ms,
                    m.ended_ms,
                    m.map_name,
                    c.elim,
                    c.knock,
                    c.assist,
                    c.death,
                    m.track_points_count,
                    m.rings_count,
                    m.match_id.map(|id| id.to_string()).unwrap_or("-".into())
                );
            }
            if let Some(file) = out {
                fs::write(file, serde_json::to_vec_pretty(&report)?)?
            }
        }
        Cmd::AnalyzeMatch(options) => {
            let AnalyzeArgs {
                input,
                map,
                map_name,
                db,
                out,
                id,
                started_at,
                legend,
                mode,
                fps,
                window_ms,
                summary,
                tesseract,
                big_map,
                ring_ms,
                death_ms,
            } = *options;
            ensure!(
                ring_ms.is_empty() || ring_ms.len() == big_map.len(),
                "supply one --ring-ms per big map"
            );
            let rings = big_map
                .iter()
                .enumerate()
                .map(|(i, p)| (ring_ms.get(i).copied().unwrap_or(0), p.as_path()))
                .collect();
            let started_at = match started_at {
                Some(t) => t,
                None => {
                    let meta = fs::metadata(&input)?;
                    meta.created()
                        .or_else(|_| meta.modified())?
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_millis()
                        .try_into()?
                }
            };
            let map_name = map_name.unwrap_or_else(|| {
                map.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
            let id = id.unwrap_or_else(|| {
                format!(
                    "match-{}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                )
            });
            let game = Match {
                id,
                map_name,
                started_at,
                legend,
                mode,
                ..Default::default()
            };
            let auto = summary_ocr::default_ocr_backend();
            let backend: &dyn summary_ocr::OcrBackend = if tesseract { &Tesseract } else { &auto };
            let review = analyze(
                &mut Store::open(db)?,
                game,
                &Analysis {
                    input: &input,
                    map: &map,
                    pack: &pack,
                    fps,
                    window_ms,
                    summary: summary.as_deref(),
                    ocr: backend,
                    rings,
                    deaths_ms: death_ms,
                    out: &out,
                    overlay: true,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&review.game)?);
        }
        Cmd::ListMatches { db } => {
            ensure!(db.is_file(), "database not found");
            let store = Store::open(db)?;
            let mut rows = vec![];
            for game in store.list(Filter::default())? {
                let stats = store.stats(&game.id)?;
                rows.push(serde_json::json!({"game":game,"stats":stats}));
            }
            println!("{}", serde_json::to_string_pretty(&rows)?);
        }
        Cmd::Heatmap { db, map } => {
            ensure!(db.is_file(), "database not found");
            println!(
                "{}",
                serde_json::to_string_pretty(&Store::open(db)?.heatmap(&map)?)?
            );
        }

        Cmd::Ring {
            input,
            full_map,
            minimap: use_minimap,
            map,
        } => {
            ensure!(!(full_map && use_minimap), "choose one ring input mode");
            if use_minimap {
                let map = image::open(map.context("minimap mode requires --map")?)?;
                let side = (map.width() as f64 * pack.map_width_fraction).round() as u32;
                let tracker = minimap::Tracker::new(&map.to_luma8());
                let mut calibrator = apex_vision::calibration::RingCalibrator::new(
                    map.width() as f64,
                    pack.ring_radius_ranges,
                );
                let mut files = fs::read_dir(input)?
                    .map(|entry| entry.map(|entry| entry.path()))
                    .collect::<std::io::Result<Vec<_>>>()?;
                files.sort();
                for (index, file) in files.iter().enumerate() {
                    let frame = image::open(file)?.to_rgb8();
                    let Some((x, y, w, h)) =
                        layout::bounds(frame.width(), frame.height(), pack.minimap)
                    else {
                        continue;
                    };
                    let tile = image::imageops::crop_imm(&frame, x, y, w, h).to_image();
                    let gray = image::imageops::grayscale(&tile);
                    let timestamp = index as i64 * 5000;
                    let mut scales = vec![side];
                    if pack.season == "s2026-ranked/e_district" {
                        scales.extend([map.width() * 79 / 512, map.width() * 100 / 512]);
                    } else if pack.season == "s2026-ranked/worlds_edge" {
                        scales.extend([map.width() * 106 / 512, map.width() * 95 / 512]);
                    }
                    let fix = scales
                        .into_iter()
                        .filter_map(|scale| {
                            tracker
                                .search(
                                    &image::imageops::resize(
                                        &gray,
                                        scale,
                                        scale,
                                        image::imageops::FilterType::Triangle,
                                    ),
                                    None,
                                )
                                .filter(|fix| fix.confidence >= 0.38)
                        })
                        .max_by(|a, b| a.confidence.total_cmp(&b.confidence));
                    if let Some(fix) = fix {
                        calibrator.observe_minimap(
                            &tile,
                            fix,
                            map.width() as f64 * pack.map_width_fraction,
                            timestamp,
                        );
                    }
                }
                let zones: Vec<_> = calibrator
                    .zones()
                    .iter()
                    .map(|zone| calibrated_zone(zone, 1000. / map.width() as f64))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&zones)?);
                return Ok(());
            }
            let frame = image::open(input)?.to_rgb8();
            let result = if full_map {
                let (x, y, w, h) = layout::bounds(frame.width(), frame.height(), pack.ring_map)
                    .context("invalid full-map ROI")?;
                let crop = image::imageops::crop_imm(&frame, x, y, w, h).to_image();
                let registration = map
                    .map(|path| -> Result<_> {
                        let map = image::open(path)?;
                        let gray = image::imageops::grayscale(&crop);
                        let tracker = minimap::Tracker::new(&map.thumbnail(512, 512).to_luma8());
                        let registration = [512, 384, 256, 192]
                            .into_iter()
                            .filter_map(|viewport| {
                                let tile = image::imageops::resize(
                                    &gray,
                                    viewport,
                                    viewport,
                                    image::imageops::FilterType::Triangle,
                                );
                                let fix = tracker
                                    .search(&tile, None)
                                    .filter(|fix| fix.confidence >= 0.38)?;
                                Some((fix, viewport))
                            })
                            .max_by(|a, b| a.0.confidence.total_cmp(&b.0.confidence));
                        Ok(registration)
                    })
                    .transpose()?;
                ring::detect_full_map(&crop).map(|(mut ring, side)| {
                    if let Some(Some((fix, viewport))) = registration {
                        let scale = viewport as f64 * 1000. / (512. * side as f64);
                        ring.cx =
                            fix.x as f64 / 512. * 1000. + (ring.cx - side as f64 / 2.) * scale;
                        ring.cy =
                            fix.y as f64 / 512. * 1000. + (ring.cy - side as f64 / 2.) * scale;
                        ring.radius *= scale;
                        ring.confidence *= fix.confidence as f64;
                    } else {
                        let scale = 1000. / side as f64;
                        ring.cx *= scale;
                        ring.cy *= scale;
                        ring.radius *= scale;
                    }
                    ring
                })
            } else {
                ring::detect(&frame)
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Cmd::Summary { input, tesseract } => {
            let image = image::open(input)?.to_luma8();
            let geometry = apex_vision::geometry::FrameGeometry::from_frame(
                image.as_raw(),
                image.width(),
                image.height(),
                apex_vision::geometry::AspectMode::Auto,
            );
            let auto = summary_ocr::default_ocr_backend();
            let backend: &dyn summary_ocr::OcrBackend = if tesseract { &Tesseract } else { &auto };
            println!(
                "{}",
                serde_json::to_string_pretty(&summary_ocr::parse(
                    &image, &pack, geometry, backend
                )?)?
            )
        }
        Cmd::Track {
            map,
            input,
            fps,
            out,
            events,
        } => {
            ensure!(fps.is_finite() && fps > 0., "invalid fps");
            let map = image::open(map)?;
            let side = (map.width() as f64 * pack.map_width_fraction).round() as u32;
            ensure!(
                side >= 16 && side <= map.width().min(map.height()),
                "invalid minimap scale"
            );
            let mut tracker = minimap::Tracker::new(&map.to_luma8());
            let tmp = tempfile::tempdir()?;
            let mut path = vec![];
            for file in frames(&input, fps, tmp.path())? {
                let img = image::open(&file)
                    .with_context(|| file.display().to_string())?
                    .to_luma8();
                let tile = layout::crop(&img, pack.minimap).context("invalid minimap ROI")?;
                path.push(tracker.locate(&image::imageops::resize(
                    &tile,
                    side,
                    side,
                    image::imageops::Triangle,
                )));
            }
            minimap::smooth(&mut path, side as f32 / 2.);
            let mut canvas = map.to_rgb8();
            minimap::overlay(&mut canvas, &path, &events);
            fs::create_dir_all(&out)?;
            canvas.save(out.join("trajectory_overlay.png"))?;
            fs::write(
                out.join("trajectory.json"),
                serde_json::to_vec_pretty(
                    &serde_json::json!({"season":pack.season,"fps":fps,"samples":path,"events":events}),
                )?,
            )?;
        }
    }
    Ok(())
}
