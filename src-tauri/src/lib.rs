use serde::Serialize;
use std::path::Path;
use tauri::State;
use std::sync::Mutex;

#[derive(Default)]
pub struct AppState {
    pub active_library: Mutex<Option<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub root: String,
    pub files_found: usize,
    pub status: String,
}

#[tauri::command]
fn scan_library(root: String, state: State<'_, AppState>) -> Result<ScanSummary, String> {
    let path = Path::new(&root);
    if !path.exists() {
        return Err(format!("存储根目录不存在: {root}"));
    }
    let files_found = walk_count(path)?;
    *state.active_library.lock().map_err(|_| "无法锁定应用状态")? = Some(root.clone());
    Ok(ScanSummary { root, files_found, status: "completed".into() })
}

fn walk_count(path: &Path) -> Result<usize, String> {
    let mut total = 0;
    let entries = std::fs::read_dir(path).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let entry_path = entry.path();
        if entry_path.is_dir() {
            total += walk_count(&entry_path)?;
        } else if entry_path.is_file() {
            total += 1;
        }
    }
    Ok(total)
}

#[tauri::command]
fn get_app_status() -> serde_json::Value {
    serde_json::json!({ "version": "0.1.0", "indexer": "ready", "mode": "local" })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::default())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![scan_library, get_app_status])
        .run(tauri::generate_context!())
        .expect("error while running AssetForge");
}
