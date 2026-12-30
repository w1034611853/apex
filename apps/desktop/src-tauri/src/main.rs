#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod batch;
mod clip_share;
mod desktop;
mod hwapex_sync;
mod media;
mod window_focus;
use apex_store::{
    AccountSummary, Filter, HeatPoint, Match, MatchDetailsPatch, MatchListRow, Review, Store,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
use tauri::{AppHandle, Emitter, Manager};
type Result<T> = std::result::Result<T, String>;

#[derive(Serialize)]
struct DatabaseLocation {
    directory: PathBuf,
    path: PathBuf,
}

// Diagnostics must still work when opening or migrating the database fails.
#[tauri::command]
fn get_database_location(app: AppHandle) -> Result<DatabaseLocation> {
    let directory = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    Ok(DatabaseLocation {
        path: directory.join("review.sqlite"),
        directory,
    })
}

fn run<T>(app: &AppHandle, f: impl FnOnce(&mut Store, PathBuf) -> anyhow::Result<T>) -> Result<T> {
    let DatabaseLocation { directory, path } = get_database_location(app.clone())?;
    (|| -> anyhow::Result<T> {
        std::fs::create_dir_all(&directory)?;
        f(&mut Store::open(path)?, directory)
    })()
    .map_err(|e| format!("{e:#}"))
}
#[derive(Deserialize, Default)]
struct Query {
    map_name: Option<String>,
    legend: Option<String>,
    mode: Option<String>,
}
#[tauri::command]
async fn list_matches(
    app: AppHandle,
    filter: Option<Query>,
    account_name: Option<String>,
) -> Result<Vec<MatchListRow>> {
    tauri::async_runtime::spawn_blocking(move || {
        let q = filter.unwrap_or_default();
        run(&app, |db, _| {
            Ok(db.list_summaries_for_account(
                Filter {
                    map_name: q.map_name.as_deref(),
                    legend: q.legend.as_deref(),
                    mode: q.mode.as_deref(),
                },
                account_name.as_deref(),
            )?)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}
#[tauri::command]
async fn get_stats_overview(
    app: AppHandle,
    account_name: Option<String>,
) -> Result<serde_json::Value> {
    let rows = list_matches(app, None, account_name).await?;
    let (mut legends, mut maps) = (BTreeMap::new(), BTreeMap::new());
    let (mut kills, mut deaths, mut wins, mut damage, mut rp, mut n, mut ranked) =
        (0, 0, 0, 0, 0, 0, 0);
    for r in &rows {
        *legends.entry(&r.game.legend).or_insert(0) += 1;
        *maps.entry(&r.game.map_name).or_insert(0) += 1;
        if let Some(s) = &r.stats {
            if let Some(d) = s.damage {
                n += 1;
                damage += d;
            }
            if r.game.mode.eq_ignore_ascii_case("ranked") {
                rp += s.rp_delta.unwrap_or_default();
            }
            if let Some(p) = s.placement {
                ranked += 1;
                wins += i64::from(p == 1);
            }
            if let Some(k) = s.kills {
                kills += k;
                deaths += r
                    .deaths
                    .max(usize::from(s.placement.is_some_and(|p| p > 1)));
            }
        }
    }
    Ok(
        serde_json::json!({"total":rows.len(),"kd":kills as f64/deaths.max(1) as f64,"damage":damage as f64/n.max(1) as f64,"win":100.*wins as f64/ranked.max(1) as f64,"rp":rp,"legends":legends,"maps":maps}),
    )
}
#[tauri::command]
async fn get_match_review(app: AppHandle, match_id: String) -> Result<Review> {
    tauri::async_runtime::spawn_blocking(move || {
        run(&app, |db, _| {
            let r = db
                .review(&match_id)?
                .ok_or_else(|| anyhow::anyhow!("未找到对局"))?;
            if let Some(path) = &r.game.video_path {
                app.asset_protocol_scope().allow_file(path)?;
            }
            Ok(r)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let value = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for shift in [18, 12, 6, 0] {
            encoded.push(char::from(ALPHABET[((value >> shift) & 63) as usize]));
        }
        let padding = 3 - chunk.len();
        encoded.truncate(encoded.len() - padding);
        for _ in 0..padding {
            encoded.push('=');
        }
    }
    encoded
}
#[tauri::command]
fn get_map_image(map_name: String) -> Option<String> {
    apex_pipeline::embedded_map_jpeg(&map_name)
        .map(|jpeg| format!("data:image/jpeg;base64,{}", base64(jpeg)))
}
#[test]
fn map_image_data_url_uses_standard_base64() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
    assert!(
        get_map_image("世界尽头".into())
            .unwrap()
            .starts_with("data:image/jpeg;base64,/9j/")
    );
}
#[tauri::command]
fn update_match_details(
    app: AppHandle,
    match_id: String,
    details: MatchDetailsPatch,
) -> Result<bool> {
    run(&app, |db, _| {
        Ok(db.patch_match_details(&match_id, &details)?)
    })
}

#[tauri::command]
fn delete_match(app: AppHandle, match_id: String, delete_video_file: bool) -> Result<&'static str> {
    run(&app, |db, _| {
        Ok(db.delete_match_status(&match_id, delete_video_file)?)
    })
}

#[tauri::command]
fn get_match_snapshot(app: AppHandle, match_id: String) -> Result<Option<String>> {
    run(&app, |db, _| {
        let path = db
            .review(&match_id)?
            .and_then(|review| review.game.review_snapshot_path);
        let Some(path) = path else { return Ok(None) };
        match std::fs::read(path) {
            Ok(jpeg) => Ok(Some(format!("data:image/jpeg;base64,{}", base64(&jpeg)))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    })
}

#[tauri::command]
fn get_heatmap(
    app: AppHandle,
    map_name: String,
    kind_filter: Option<String>,
    account_name: Option<String>,
) -> Result<Vec<HeatPoint>> {
    run(&app, |db, _| {
        let mut pts = db.heatmap_for_account(&map_name, account_name.as_deref())?;
        pts.extend(db.landing_spots_for_account(&map_name, account_name.as_deref())?);
        pts.retain(|p| {
            kind_filter
                .as_ref()
                .is_none_or(|k| k == "all" || k == &p.kind || (k == "elim" && p.kind == "kill"))
        });
        Ok(apex_pipeline::heatmap::filter_heatmap_points(
            &map_name, pts,
        ))
    })
}
#[tauri::command]
fn list_accounts(app: AppHandle) -> Result<Vec<AccountSummary>> {
    run(&app, |db, _| Ok(db.list_accounts()?))
}
#[tauri::command]
fn delete_account(app: AppHandle, account_name: String) -> Result<u64> {
    run(&app, |db, _| Ok(db.delete_account(&account_name)?))
}
#[tauri::command]
fn rename_account(
    app: AppHandle,
    recorder: Recorder<'_>,
    old_name: String,
    new_name: String,
) -> Result<u64> {
    let status = recorder.status_snapshot();
    let saving = status.queue_status.active_video.is_some() || status.queue_status.queued_count > 0;
    if status.state != "idle" || saving {
        return Err("请先停止游戏监控并等待保存队列清空，再修改账号名称".into());
    }
    run(&app, |db, _| Ok(db.rename_account(&old_name, &new_name)?))
}
#[tauri::command]
fn seed_demo_data(app: AppHandle) -> Result<()> {
    run(&app, |db, _| {
        for mut r in serde_json::from_str::<Vec<Review>>(include_str!("../../src/demo.json"))? {
            r.game.account_name = "演示账号".into();
            r.game.capture = "demo".into();
            db.save(&r)?;
        }
        Ok(())
    })
}
#[derive(Deserialize)]
struct Request {
    input: PathBuf,
    map: PathBuf,
    pack: PathBuf,
    map_name: String,
    legend: String,
    summary: Option<PathBuf>,
    fps: f64,
}
#[tauri::command]
async fn analyze_match(app: AppHandle, req: Request) -> Result<String> {
    tauri::async_runtime::spawn_blocking(move || {
        run(&app, |db, dir| {
            let pack = serde_json::from_slice(&std::fs::read(req.pack)?)?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
            let id = format!("local-{}", now.as_nanos());
            let game = Match {
                id: id.clone(),
                capture: "import".into(),
                started_at: now.as_millis() as i64,
                map_name: req.map_name,
                legend: req.legend,
                mode: "Ranked".into(),
                ..Default::default()
            };
            let (w, h) = image::image_dimensions(&req.map)?;
            let input = apex_pipeline::strip_windows_verbatim_prefix(&req.input.canonicalize()?);
            let mut r = apex_pipeline::analyze(
                &mut Store::open(":memory:")?,
                game,
                &apex_pipeline::Analysis {
                    input: &input,
                    map: &req.map,
                    pack: &pack,
                    fps: req.fps,
                    window_ms: 2000,
                    summary: req.summary.filter(|p| !p.as_os_str().is_empty()).as_deref(),
                    ocr: &apex_vision::summary_ocr::default_ocr_backend(),
                    rings: vec![],
                    deaths_ms: vec![],
                    out: &dir.join(&id),
                    overlay: false,
                },
            )?;
            // Desktop coordinates use a common 1000-unit grid. Keep the exported JSON in source pixels.
            let scale = 1000. / w.max(h) as f64;
            for p in &mut r.track_points {
                p.map_x *= scale;
                p.map_y *= scale;
            }
            for e in &mut r.combat_events {
                e.map_x = e.map_x.map(|x| x * scale);
                e.map_y = e.map_y.map(|y| y * scale);
            }
            db.save(&r)?;
            Ok(id)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}
use apex_recorder::{RecorderConfig, RecorderController, RecorderStatus};
type Recorder<'a> = tauri::State<'a, RecorderController>;
#[tauri::command]
fn get_recorder_status(recorder: Recorder<'_>, passive: Option<bool>) -> RecorderStatus {
    if passive == Some(true) {
        recorder.status_snapshot()
    } else {
        recorder.status()
    }
}
#[tauri::command]
async fn probe_hardware_encoders(recorder: Recorder<'_>) -> Result<RecorderStatus> {
    let recorder = recorder.inner().clone();
    tauri::async_runtime::spawn_blocking(move || recorder.probe_hardware_encoders())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}
fn config(app: &AppHandle, mut config: RecorderConfig) -> Result<RecorderConfig> {
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    config.db_path = dir.join("review.sqlite");
    if config.output_dir.as_os_str().is_empty() {
        config.output_dir = dir.join("recordings")
    }
    Ok(config)
}
#[tauri::command]
fn start_auto_watch(
    app: AppHandle,
    recorder: Recorder<'_>,
    settings: RecorderConfig,
) -> Result<()> {
    recorder
        .start_auto_watch(config(&app, settings)?)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn start_manual_recording(
    app: AppHandle,
    recorder: Recorder<'_>,
    settings: RecorderConfig,
) -> Result<()> {
    recorder
        .start_manual_recording(config(&app, settings)?)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn stop_recording(recorder: Recorder<'_>, run_analysis: bool) -> Result<()> {
    recorder
        .stop_manual_recording(run_analysis)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn add_bookmark(recorder: Recorder<'_>, label: String) -> Result<()> {
    recorder.add_bookmark(label).map_err(|e| e.to_string())
}
#[tauri::command]
async fn simulate_live_video(
    app: AppHandle,
    video_path: String,
    player_hint: Option<String>,
) -> Result<apex_recorder::simulator::SimulationReport> {
    tauri::async_runtime::spawn_blocking(move || {
        use apex_recorder::simulator::*;
        let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        simulate_live_video(SimulateRequest {
            input_path: video_path.into(),
            db_path: Some(dir.join("review.sqlite")),
            local_player_hint: player_hint,
            ..Default::default()
        })
        .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}
fn restore_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        window_focus::bring_forward(&window);
    }
}

fn setup_tray(app: &mut tauri::App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    use tauri::{
        menu::{Menu, MenuItem},
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    };
    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "切换自动监控", true, None::<&str>)?;
    let update = MenuItem::with_id(app, "update", "检查更新", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "彻底退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &toggle, &update, &quit])?;
    let mut tray = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("Apex Replay")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => restore_main_window(app),
            "toggle" => {
                if let Err(error) = desktop::toggle_auto_watch(app) {
                    eprintln!("切换自动监控失败: {error}");
                }
            }
            "update" => {
                restore_main_window(app);
                let _ = app.emit_to("main", "tray-check-updates", ());
            }
            "quit" => safe_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => restore_main_window(tray.app_handle()),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        tray = tray.icon(icon);
    }
    tray.build(app)?;
    Ok(())
}

fn output_guard(app: &AppHandle, path: &std::path::Path) -> Result<apex_recorder::OutputGuard> {
    let guard = app
        .state::<RecorderController>()
        .reserve_output(path.to_owned())
        .map_err(|e| e.to_string())?;
    let db = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("review.sqlite");
    apex_recorder::check_space(path.parent().unwrap_or(path), &db).map_err(|e| format!("{e:#}"))?;
    Ok(guard)
}
#[tauri::command]
async fn retry_save(recorder: Recorder<'_>, path: PathBuf) -> Result<()> {
    let c = recorder.inner().clone();
    tauri::async_runtime::spawn_blocking(move || c.retry_save(path).map_err(|e| format!("{e:#}")))
        .await
        .map_err(|e| e.to_string())?
}
fn drain(c: &RecorderController) -> Result<()> {
    c.begin_shutdown()
        .and_then(|_| c.wait_shutdown(std::time::Duration::from_secs(45)))
        .map_err(|e| e.to_string())
}
fn safe_quit(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if drain(&app.state::<RecorderController>()).is_ok() {
            app.exit(0)
        } else {
            restore_main_window(&app)
        }
    });
}
#[tauri::command]
async fn prepare_install(recorder: Recorder<'_>) -> Result<()> {
    let c = recorder.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        c.begin_install()
            .and_then(|_| c.wait_shutdown(std::time::Duration::from_secs(45)))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn cancel_shutdown(recorder: Recorder<'_>) {
    recorder.cancel_shutdown()
}
#[tauri::command]
fn cancel_install(recorder: Recorder<'_>) {
    recorder.release_shutdown()
}

#[cfg(any(windows, test))]
fn instance_lock(dir: &std::path::Path) -> std::io::Result<Option<std::fs::File>> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("instance.lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => {
            std::fs::write(dir.join("restore.request"), [])?;
            Ok(None)
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}
#[test]
fn second_launch_signals_only_its_data_directory() -> std::io::Result<()> {
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    let first = instance_lock(a.path())?.unwrap();
    assert!(instance_lock(a.path())?.is_none());
    assert!(a.path().join("restore.request").exists());
    assert!(instance_lock(b.path())?.is_some());
    drop(first);
    assert!(instance_lock(a.path())?.is_some());
    Ok(())
}
#[cfg(windows)]
fn single_instance(app: &tauri::App) -> std::io::Result<()> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(std::io::Error::other)?;
    std::fs::create_dir_all(&dir)?;
    let Some(lock) = instance_lock(&dir)? else {
        std::process::exit(0)
    };
    app.manage(lock);
    let signal = dir.join("restore.request");
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        loop {
            if std::fs::remove_file(&signal).is_ok() {
                restore_main_window(&handle)
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
    Ok(())
}
fn main() {
    let builder = tauri::Builder::default().plugin(tauri_plugin_process::init());
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ));
    builder
        .register_asynchronous_uri_scheme_protocol("apexmedia", |ctx, request, responder| {
            let scope = ctx.app_handle().asset_protocol_scope();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(media::serve(request, |path| scope.is_allowed(path)))
            });
        })
        .manage(apex_recorder::batch_import::BatchImportController::default())
        .setup(|app| {
            #[cfg(windows)]
            single_instance(app)?;
            app.manage(RecorderController::default());
            desktop::setup(app)?;
            app.manage(hwapex_sync::setup(app.handle())?);
            setup_tray(app)
        })
        .on_window_event(|w, e| {
            if w.label() != "main" {
                return;
            }
            match e {
                tauri::WindowEvent::CloseRequested { api, .. }
                    if desktop::minimize_to_tray(w.app_handle()) =>
                {
                    api.prevent_close();
                    let _ = w.hide();
                }
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    safe_quit(w.app_handle())
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            prepare_install,
            cancel_shutdown,
            cancel_install,
            retry_save,
            simulate_live_video,
            desktop::get_preferences,
            desktop::save_recording_preferences,
            desktop::set_overlay_enabled,
            desktop::set_minimize_to_tray,
            desktop::set_hwapex_unlocked,
            desktop::set_onboarding_completed,
            desktop::pick_folder,
            desktop::pick_video_file,
            desktop::open_folder,
            get_database_location,
            clip_share::export_highlight_clip,
            clip_share::export_highlight_reel,
            clip_share::reveal_file_in_explorer,
            clip_share::save_share_png,
            desktop::analyze_match_auto,
            get_recorder_status,
            probe_hardware_encoders,
            start_auto_watch,
            start_manual_recording,
            stop_recording,
            add_bookmark,
            list_matches,
            get_stats_overview,
            get_match_review,
            update_match_details,
            delete_match,
            get_match_snapshot,
            get_map_image,
            get_heatmap,
            list_accounts,
            delete_account,
            rename_account,
            seed_demo_data,
            analyze_match,
            batch::start_batch_folder_import,
            batch::get_batch_import_status,
            batch::cancel_batch_folder_import,
            hwapex_sync::verify_community_activation_code,
            hwapex_sync::hwapex_sync_status,
            hwapex_sync::hwapex_login_start,
            hwapex_sync::hwapex_login_cancel,
            hwapex_sync::hwapex_logout,
            hwapex_sync::hwapex_bind_account,
            hwapex_sync::hwapex_update_binding,
            hwapex_sync::hwapex_sync_now,
            hwapex_sync::hwapex_open_settings
        ])
        .run(tauri::generate_context!())
        .expect("launch desktop")
}
