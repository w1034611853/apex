use super::*;
use std::{fs, sync::Mutex};
use tauri::{WebviewUrl, WebviewWindowBuilder};

#[derive(Clone, Serialize, Deserialize)]
pub struct Preferences {
    output_dir: String,
    auto_analyze: bool,
    overlay_enabled: bool,
}
struct Settings {
    file: PathBuf,
    current: Mutex<Preferences>,
}
impl Settings {
    fn update(&self, change: impl FnOnce(&mut Preferences)) -> Result<()> {
        let mut current = self.current.lock().unwrap();
        let mut next = current.clone();
        change(&mut next);
        let tmp = self.file.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec(&next).unwrap())
            .and_then(|_| fs::rename(tmp, &self.file))
            .map_err(|e| e.to_string())?;
        *current = next;
        Ok(())
    }
}
pub fn setup(app: &mut tauri::App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = app.path().app_local_data_dir()?;
    fs::create_dir_all(&dir)?;
    let file = dir.join("preferences.json");
    let prefs = fs::read(&file)
        .ok()
        .and_then(|v| serde_json::from_slice(&v).ok())
        .unwrap_or(Preferences {
            output_dir: dir.join("recordings").to_string_lossy().into_owned(),
            auto_analyze: true,
            overlay_enabled: true,
        });
    app.manage(Settings {
        file,
        current: Mutex::new(prefs),
    });
    if let Some(m) = app.primary_monitor()? {
        let scale = m.scale_factor();
        let x = (m.position().x as f64 + m.size().width as f64) / scale - 380.;
        let y = m.position().y as f64 / scale + 24.;
        let hud = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
            .inner_size(360., 110.)
            .position(x, y)
            .visible(false)
            .focused(false)
            .focusable(false)
            .skip_taskbar(true)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .resizable(false)
            .build()?;
        hud.set_ignore_cursor_events(true)?;
        let handle = app.handle().clone();
        std::thread::spawn(move || {
            use tauri::Emitter;
            let mut seq = 0;
            let mut until = std::time::Instant::now();
            let mut visible = false;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let enabled = handle
                    .state::<Settings>()
                    .current
                    .lock()
                    .unwrap()
                    .overlay_enabled;
                let s = handle.state::<RecorderController>().status_snapshot();
                if let Some(event) = &s.last_event {
                    if event.seq != seq {
                        seq = event.seq;
                        until = std::time::Instant::now() + std::time::Duration::from_secs(4);
                    }
                }
                let toast = enabled && std::time::Instant::now() < until;
                let show = enabled && (toast || s.state == "recording");
                if !enabled {
                    until = std::time::Instant::now();
                }
                if show || visible {
                    let _ = hud.emit_to("overlay", "hud", (&s, toast));
                }
                if show != visible {
                    if (if show { hud.show() } else { hud.hide() }).is_err() {
                        break;
                    }
                    visible = show;
                }
            }
        });
    }
    Ok(())
}
#[tauri::command]
pub fn get_preferences(app: AppHandle) -> Preferences {
    app.state::<Settings>().current.lock().unwrap().clone()
}
#[tauri::command]
pub fn save_recording_preferences(
    app: AppHandle,
    output_dir: String,
    auto_analyze: bool,
) -> Result<()> {
    app.state::<Settings>().update(|p| {
        p.output_dir = output_dir;
        p.auto_analyze = auto_analyze
    })
}
#[tauri::command]
pub fn set_overlay_enabled(app: AppHandle, enabled: bool) -> Result<()> {
    app.state::<Settings>()
        .update(|p| p.overlay_enabled = enabled)
}
fn dialog(initial_dir: Option<String>) -> rfd::AsyncFileDialog {
    let d = rfd::AsyncFileDialog::new();
    if let Some(path) = initial_dir.filter(|p| std::path::Path::new(p).is_dir()) {
        d.set_directory(path)
    } else {
        d
    }
}
#[tauri::command]
pub async fn pick_folder(initial_dir: Option<String>) -> Result<Option<String>> {
    Ok(dialog(initial_dir)
        .pick_folder()
        .await
        .map(|f| f.path().to_string_lossy().into_owned()))
}
#[tauri::command]
pub async fn pick_video_file(initial_dir: Option<String>) -> Result<Option<String>> {
    Ok(dialog(initial_dir)
        .add_filter("MP4", &["mp4"])
        .pick_file()
        .await
        .map(|f| f.path().to_string_lossy().into_owned()))
}
#[tauri::command]
pub fn open_folder(app: AppHandle, path: String) -> Result<()> {
    let dir = if path.trim().is_empty() {
        app.path()
            .app_local_data_dir()
            .map_err(|e| e.to_string())?
            .join("recordings")
    } else {
        PathBuf::from(path)
    };
    if !dir.is_absolute() {
        return Err("请选择绝对路径".into());
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
#[derive(Deserialize, Default)]
pub struct Overrides {
    pack_path: Option<PathBuf>,
    map_image: Option<PathBuf>,
    map_name: Option<String>,
    legend: Option<String>,
    summary: Option<PathBuf>,
    fps: Option<f64>,
}
#[tauri::command]
pub async fn analyze_match_auto(
    app: AppHandle,
    video_path: PathBuf,
    overrides: Option<Overrides>,
    recorded: Option<bool>,
) -> Result<String> {
    let db = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("review.sqlite");
    tauri::async_runtime::spawn_blocking(move || {
        let mut opts = overrides.map(|o| apex_pipeline::AutoOverrides {
            pack_path: o.pack_path,
            map_image: o.map_image,
            map_name: o.map_name,
            legend: o.legend,
            summary: o.summary,
            fps: o.fps,
            ..Default::default()
        });
        if recorded == Some(true) {
            let options = opts.get_or_insert_with(Default::default);
            options.started_at = video_path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("apex-"))
                .and_then(|s| s.parse().ok());
            let snapshot = video_path.with_extension("summary.png");
            options.summary = snapshot.is_file().then_some(snapshot);
        }
        apex_pipeline::analyze_match_auto(&video_path, &db, None, opts)
            .map(|r| r.game.id)
            .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}
