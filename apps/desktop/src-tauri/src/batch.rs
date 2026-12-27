use apex_recorder::batch_import::{BatchImportController, BatchImportRequest, BatchImportStatus};
use tauri::{AppHandle, Manager, State};

type Batch<'a> = State<'a, BatchImportController>;
type Result<T> = std::result::Result<T, String>;

#[tauri::command]
pub fn start_batch_folder_import(
    app: AppHandle,
    batch: Batch<'_>,
    request: BatchImportRequest,
) -> Result<()> {
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    batch
        .start(request, dir.join("review.sqlite"))
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn get_batch_import_status(batch: Batch<'_>) -> BatchImportStatus {
    batch.status()
}

#[tauri::command]
pub fn cancel_batch_folder_import(batch: Batch<'_>) {
    batch.cancel();
}
