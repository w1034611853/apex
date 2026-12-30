use super::*;
use std::{fs, sync::Mutex};
use tauri::{WebviewUrl, WebviewWindowBuilder};

#[derive(Clone, Serialize, Deserialize)]
pub struct Preferences {
    output_dir: String,
    auto_analyze: bool,
    #[serde(default)]
    system_fallback: bool,
    #[serde(default)]
    microphone: bool,
    overlay_enabled: bool,
    #[serde(default)]
    aspect_mode: apex_vision::geometry::AspectMode,
    #[serde(default = "default_minimize_to_tray")]
    minimize_to_tray: bool,
    #[serde(default)]
    pub(crate) hwapex_unlocked: bool,
    #[serde(default)]
    onboarding_completed: bool,
}
fn default_minimize_to_tray() -> bool {
    true
}
struct Settings {
    file: PathBuf,
    current: Mutex<Preferences>,
}
impl Settings {
    // An absent preferences file is normal on first run. A failed read must
    // never authorize a later write of fresh-install defaults over an old file.
    fn load(&self) -> Result<std::sync::MutexGuard<'_, Preferences>> {
        let mut current = self.current.lock().unwrap();
        match fs::read(&self.file) {
            Ok(bytes) => {
                *current =
                    serde_json::from_slice(&bytes).map_err(|e| format!("读取偏好设置失败: {e}"))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("读取偏好设置失败: {e}")),
        }
        Ok(current)
    }
    fn update(&self, change: impl FnOnce(&mut Preferences)) -> Result<()> {
        let mut current = self.load()?;
        let mut next = current.clone();
        change(&mut next);
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let tmp = self.file.with_extension(format!(
            "{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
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
            system_fallback: false,
            microphone: false,
            overlay_enabled: true,
            aspect_mode: Default::default(),
            minimize_to_tray: true,
            hwapex_unlocked: false,
            onboarding_completed: false,
        });
    app.manage(Settings {
        file,
        current: Mutex::new(prefs),
    });
    if let Some(m) = app.primary_monitor()? {
        let scale = m.scale_factor();
        let width = ((m.size().width as f64) / scale - 32.).clamp(360., 560.);
        let height = 160.;
        let x = (m.position().x as f64 + m.size().width as f64) / scale - width - 20.;
        let y = m.position().y as f64 / scale + 20.;
        let hud = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
            .inner_size(width, height)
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
            let mut ranked_rev = 0;
            let mut saved_count = 0;
            let mut was_ranked_captured = false;
            let mut until = std::time::Instant::now();
            let mut visible = false;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let enabled = handle
                    .state::<Settings>()
                    .current
                    .lock()
                    .unwrap()
                    .overlay_enabled;
                if !enabled {
                    until = std::time::Instant::now();
                    if visible {
                        if hud.hide().is_err() {
                            break;
                        }
                        visible = false;
                    }
                    continue;
                }
                let s = handle.state::<RecorderController>().status_snapshot();
                if let Some(event) = &s.last_event
                    && event.seq != seq
                {
                    seq = event.seq;
                    if event.kind == "analysis_ready" {
                        let _ = handle.emit_to("main", "analysis_ready", &s);
                    }
                    until = std::time::Instant::now() + std::time::Duration::from_millis(6500);
                }
                if s.ranked_revision != ranked_rev {
                    ranked_rev = s.ranked_revision;
                    let _ = handle.emit_to("main", "analysis_ready", &s);
                    until = std::time::Instant::now() + std::time::Duration::from_millis(6500);
                }
                if s.saved_matches_count != saved_count {
                    saved_count = s.saved_matches_count;
                    until = std::time::Instant::now() + std::time::Duration::from_millis(5500);
                }
                if s.live_ranked_captured && !was_ranked_captured {
                    until = std::time::Instant::now() + std::time::Duration::from_millis(6500);
                }
                was_ranked_captured = s.live_ranked_captured;
                let toast = enabled && std::time::Instant::now() < until;
                let show = enabled
                    && (toast
                        || matches!(s.state, "recording" | "watching" | "starting")
                        || s.live_ranked_watching);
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
pub fn get_preferences(app: AppHandle) -> Result<Preferences> {
    Ok(app.state::<Settings>().load()?.clone())
}
pub(crate) fn output_dir(app: &AppHandle) -> PathBuf {
    let configured = app
        .state::<Settings>()
        .current
        .lock()
        .unwrap()
        .output_dir
        .clone();
    if configured.trim().is_empty() {
        app.path()
            .app_local_data_dir()
            .map(|dir| dir.join("recordings"))
            .unwrap_or_else(|_| PathBuf::from("recordings"))
    } else {
        PathBuf::from(configured)
    }
}
#[tauri::command]
pub fn save_recording_preferences(
    app: AppHandle,
    output_dir: String,
    auto_analyze: bool,
    microphone: bool,
    system_fallback: Option<bool>,
    aspect_mode: apex_vision::geometry::AspectMode,
) -> Result<()> {
    // The tray may start monitoring between the last UI poll and this command.
    if app.state::<RecorderController>().status_snapshot().state != "idle" {
        return Err("录制配置已锁定，请先停止监控再修改。".into());
    }
    app.state::<Settings>().update(|p| {
        p.output_dir = output_dir;
        p.auto_analyze = auto_analyze;
        p.microphone = microphone;
        p.system_fallback = system_fallback.unwrap_or(false);
        p.aspect_mode = aspect_mode;
    })
}
#[tauri::command]
pub fn set_overlay_enabled(app: AppHandle, enabled: bool) -> Result<()> {
    app.state::<Settings>()
        .update(|p| p.overlay_enabled = enabled)
}

#[tauri::command]
pub fn set_minimize_to_tray(app: AppHandle, enabled: bool) -> Result<()> {
    app.state::<Settings>()
        .update(|p| p.minimize_to_tray = enabled)
}

#[tauri::command]
pub fn set_onboarding_completed(app: AppHandle, completed: bool) -> Result<()> {
    app.state::<Settings>()
        .update(|p| p.onboarding_completed = completed)
}

#[tauri::command]
pub fn set_hwapex_unlocked(app: AppHandle, unlocked: bool) -> Result<()> {
    if unlocked {
        return Err("请先完成认证".into());
    }
    app.state::<crate::hwapex_sync::HwapexSync>()
        .hide(|| set_hwapex_unlocked_setting(&app, false))
}

pub(crate) fn set_hwapex_unlocked_setting(app: &AppHandle, unlocked: bool) -> Result<()> {
    app.state::<Settings>()
        .update(|p| p.hwapex_unlocked = unlocked)
}

#[test]
fn legacy_preferences_leave_onboarding_incomplete() {
    let preferences: Preferences = serde_json::from_str(
        r#"{"output_dir":"recordings","auto_analyze":true,"overlay_enabled":true}"#,
    )
    .unwrap();
    assert!(!preferences.onboarding_completed);
    assert!(!preferences.microphone);
    assert!(!preferences.system_fallback);
    let next = Preferences {
        microphone: true,
        ..preferences.clone()
    };
    assert!(
        serde_json::from_slice::<Preferences>(&serde_json::to_vec(&next).unwrap())
            .unwrap()
            .microphone
    );
    assert!(preferences.minimize_to_tray);
}

pub fn minimize_to_tray(app: &AppHandle) -> bool {
    app.state::<Settings>()
        .current
        .lock()
        .unwrap()
        .minimize_to_tray
}

pub fn toggle_auto_watch(app: &AppHandle) -> Result<()> {
    let recorder = app.state::<RecorderController>();
    let status = recorder.status();
    if status.state == "idle" {
        let preferences = app.state::<Settings>().load()?.clone();
        let settings = RecorderConfig {
            output_dir: preferences.output_dir.into(),
            auto_analyze: preferences.auto_analyze,
            microphone: preferences.microphone,
            system_fallback: preferences.system_fallback,
            aspect_mode: preferences.aspect_mode,
            ..Default::default()
        };
        recorder
            .start_auto_watch(config(app, settings)?)
            .map_err(|error| error.to_string())
    } else if status.auto {
        recorder
            .stop_manual_recording(true)
            .map_err(|error| error.to_string())
    } else {
        Ok(())
    }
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
    player_hint: Option<String>,
) -> Result<String> {
    let db = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("review.sqlite");
    tauri::async_runtime::spawn_blocking(move || {
        let mut opts = overrides
            .map(|o| apex_pipeline::AutoOverrides {
                pack_path: o.pack_path,
                map_image: o.map_image,
                map_name: o.map_name,
                legend: o.legend,
                summary: o.summary,
                fps: o.fps,
                ..Default::default()
            })
            .unwrap_or_default();
        opts.player_hint = player_hint;
        apex_pipeline::analyze_match_auto(&video_path, &db, None, Some(opts))
            .map(|r| r.game.id)
            .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[test]
fn unreadable_preferences_require_a_successful_retry_before_saving() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("preferences.json");
    let valid =
        br#"{"output_dir":"saved","auto_analyze":true,"overlay_enabled":true,"microphone":true}"#;
    let settings = Settings {
        file: file.clone(),
        current: Mutex::new(serde_json::from_slice(valid).unwrap()),
    };
    fs::write(&file, "{").unwrap();
    assert!(settings.load().is_err());
    assert!(settings.update(|p| p.onboarding_completed = true).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "{");
    fs::write(&file, valid).unwrap();
    settings.update(|p| p.onboarding_completed = true).unwrap();
    let prefs = settings.load().unwrap();
    assert!(prefs.microphone && prefs.onboarding_completed);
}
