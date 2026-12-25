use anyhow::{Context, Result, ensure};
use apex_vision::{
    layout::{self, Pack},
    minimap, ring,
    summary_ocr::{self, Templates, Tesseract},
};
use clap::{Parser, Subcommand};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
#[derive(Parser)]
struct Args {
    #[arg(long, global = true)]
    pack: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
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
    },
    Summary {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        tesseract: bool,
    },
}
fn frames(input: &Path, fps: f64, tmp: &Path) -> Result<Vec<PathBuf>> {
    let dir = if input.is_dir() {
        input
    } else {
        let status = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(input)
            .args(["-vf", &format!("fps={fps}")])
            .arg(tmp.join("%09d.png"))
            .status()
            .context("launch ffmpeg")?;
        ensure!(status.success(), "ffmpeg failed");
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
fn main() -> Result<()> {
    let args = Args::parse();
    let pack: Pack = match args.pack {
        Some(p) => serde_json::from_slice(&fs::read(p)?)?,
        None => Pack::default(),
    };
    match args.cmd {
        Cmd::Ring { input } => println!(
            "{}",
            serde_json::to_string_pretty(&ring::detect(&image::open(input)?.to_rgb8()))?
        ),
        Cmd::Summary { input, tesseract } => println!(
            "{}",
            serde_json::to_string_pretty(&summary_ocr::parse(
                &image::open(input)?.to_luma8(),
                &pack,
                if tesseract { &Tesseract } else { &Templates }
            )?)?
        ),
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
