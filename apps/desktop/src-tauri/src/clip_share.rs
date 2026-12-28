use apex_recorder::clipper::{ClipRequest, ClipResult, clip, default_clip_path};
use std::path::{Path, PathBuf};
use tauri::AppHandle;

type Result<T> = std::result::Result<T, String>;

fn output_dir(app: &AppHandle) -> PathBuf {
    crate::desktop::output_dir(app)
}

#[tauri::command]
pub async fn export_highlight_clip(
    app: AppHandle,
    source_video: PathBuf,
    start_sec: f64,
    end_sec: f64,
    label: String,
) -> Result<ClipResult> {
    let output_path = default_clip_path(&source_video, &output_dir(&app), &label, start_sec);
    tauri::async_runtime::spawn_blocking(move || {
        clip(ClipRequest {
            source_video,
            start_sec,
            end_sec,
            output_path,
        })
        .map_err(|error| format!("{error:#}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn reveal_file_in_explorer(path: PathBuf) -> Result<()> {
    let path = apex_pipeline::strip_windows_verbatim_prefix(&path);
    if !path.is_file() {
        return Err("找不到导出的文件".into());
    }
    let mut command = if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("explorer.exe");
        command.arg(format!("/select,{}", path.display()));
        command
    } else if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(&path);
        command
    } else {
        let parent = path.parent().unwrap_or(Path::new("."));
        let mut command = std::process::Command::new("xdg-open");
        command.arg(parent);
        command
    };
    command.spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn save_share_png(
    app: AppHandle,
    match_id: String,
    bytes: Vec<u8>,
) -> Result<Option<String>> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("分享图数据不是有效的 PNG".into());
    }
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("分享图超过 32 MB，无法保存".into());
    }
    let safe_id: String = match_id
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let safe_id = if safe_id.is_empty() {
        "match"
    } else {
        &safe_id
    };
    let directory = output_dir(&app).join("shares");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let file = rfd::AsyncFileDialog::new()
        .set_directory(&directory)
        .set_file_name(format!("{safe_id}_share.png"))
        .add_filter("PNG", &["png"])
        .save_file()
        .await;
    let Some(file) = file else {
        return Ok(None);
    };
    std::fs::write(file.path(), bytes).map_err(|error| error.to_string())?;
    Ok(Some(file.path().to_string_lossy().into_owned()))
}
