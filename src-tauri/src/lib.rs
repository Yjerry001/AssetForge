use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::UNIX_EPOCH,
};
use tauri::{AppHandle, Manager, State};

const MAX_RETURNED_ASSETS: usize = 2_000;

#[derive(Default)]
pub struct AppState {
    pub active_library: Mutex<Option<String>>,
    pub active_bridge_root: Mutex<Option<PathBuf>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedFile {
    pub id: String,
    pub name: String,
    pub relative_path: String,
    pub source_path: String,
    pub size: u64,
    pub modified_at: u64,
    pub kind: String,
    pub format: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub root: String,
    pub files_found: usize,
    pub assets: Vec<IndexedFile>,
    pub status: String,
}

#[tauri::command]
fn scan_library(root: String, app: AppHandle, state: State<'_, AppState>) -> Result<ScanSummary, String> {
    let root_path = PathBuf::from(&root);
    if !root_path.is_dir() {
        return Err(format!("存储根目录不存在或不是目录: {root}"));
    }
    app.asset_protocol_scope()
        .allow_directory(&root_path, true)
        .map_err(|error| format!("无法授权预览目录: {error}"))?;

    let mut assets = Vec::new();
    let mut files_found = 0usize;
    walk_directory(&root_path, &root_path, &mut files_found, &mut assets)?;

    *state.active_library.lock().map_err(|_| "无法锁定应用状态")? = Some(root.clone());
    Ok(ScanSummary {
        root,
        files_found,
        assets,
        status: "completed".into(),
    })
}

fn walk_directory(
    root: &Path,
    directory: &Path,
    files_found: &mut usize,
    assets: &mut Vec<IndexedFile>,
) -> Result<(), String> {
    let entries = fs::read_dir(directory).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if should_skip_directory(&path) {
                continue;
            }
            walk_directory(root, &path, files_found, assets)?;
            continue;
        }
        if !path.is_file() {
            continue;
        }

        let Some((kind, format, tags)) = classify_file(&path) else {
            continue;
        };
        *files_found += 1;
        if assets.len() >= MAX_RETURNED_ASSETS {
            continue;
        }

        let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
        let relative_path = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let modified_at = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs())
            .unwrap_or_default();

        assets.push(IndexedFile {
            id: format!("file-{:x}", stable_id(&relative_path, metadata.len())),
            name: path
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("Untitled")
                .to_string(),
            relative_path,
            source_path: path.to_string_lossy().to_string(),
            size: metadata.len(),
            modified_at,
            kind: kind.to_string(),
            format: format.to_string(),
            tags,
        });
    }
    Ok(())
}

fn should_skip_directory(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| matches!(name, ".assetforge" | ".git" | "node_modules" | "target" | "dist"))
        .unwrap_or(false)
}

fn classify_file(path: &Path) -> Option<(&'static str, String, Vec<String>)> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let (kind, format, tag) = match extension.as_str() {
        "fbx" => ("static_mesh", "FBX".to_string(), "模型"),
        "obj" => ("static_mesh", "OBJ".to_string(), "模型"),
        "glb" => ("static_mesh", "GLB".to_string(), "模型"),
        "gltf" => ("static_mesh", "GLTF".to_string(), "模型"),
        "uasset" => ("static_mesh", "UASSET".to_string(), "Unreal"),
        "umap" => ("environment", "UMAP".to_string(), "Unreal"),
        "png" | "jpg" | "jpeg" | "tga" | "exr" | "hdr" => ("texture", extension.to_uppercase(), "纹理"),
        "mat" | "material" => ("material", extension.to_uppercase(), "材质"),
        _ => return None,
    };
    Some((kind, format, vec![tag.to_string()]))
}
fn stable_id(path: &str, size: u64) -> u64 {
    let mut hash = 0xcbf29ce484222325u64 ^ size;
    for byte in path.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[tauri::command]
fn get_app_status() -> serde_json::Value {
    serde_json::json!({ "version": "0.1.0", "indexer": "ready", "mode": "local" })
}

fn valid_request_id(request_id: &str) -> bool {
    !request_id.is_empty()
        && request_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'))
}

fn active_bridge_root(state: &State<'_, AppState>) -> Result<PathBuf, String> {
    state
        .active_bridge_root
        .lock()
        .map_err(|_| "无法锁定应用状态")?
        .clone()
        .ok_or_else(|| "尚未注册 UE 桥接目录".to_string())
}

#[tauri::command]
fn register_bridge_root(bridge_root: String, state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let root = PathBuf::from(&bridge_root)
        .canonicalize()
        .map_err(|error| format!("桥接目录不可访问: {error}"))?;
    let is_expected_name = root.file_name().and_then(|value| value.to_str()) == Some("AssetForgeBridge");
    let is_saved_child = root.parent().and_then(Path::file_name).and_then(|value| value.to_str()) == Some("Saved");
    if !is_expected_name || !is_saved_child || !root.join("status.json").is_file() {
        return Err("请选择 UE 项目 Saved/AssetForgeBridge 目录，并确认插件已经启动".to_string());
    }
    let status: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root.join("status.json")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let has_bridge_identity = status.get("bridgeVersion").and_then(serde_json::Value::as_str).is_some()
        && status.get("engineVersion").and_then(serde_json::Value::as_str).is_some()
        && status.get("projectDirectory").and_then(serde_json::Value::as_str).is_some();
    if !has_bridge_identity {
        return Err("status.json 不是 AssetForge UE 桥接器生成的文件".to_string());
    }
    *state.active_bridge_root.lock().map_err(|_| "无法锁定应用状态")? = Some(root);
    Ok(status)
}

#[tauri::command]
fn bridge_send_command(command: serde_json::Value, state: State<'_, AppState>) -> Result<String, String> {
    let request_id = command
        .get("requestId")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "桥接命令缺少 requestId".to_string())?;
    if !valid_request_id(request_id) {
        return Err("requestId 只能包含字母、数字、-、_ 和 .".to_string());
    }

    let inbox = active_bridge_root(&state)?.join("inbox");
    fs::create_dir_all(&inbox).map_err(|error| error.to_string())?;
    let final_path = inbox.join(format!("{request_id}.json"));
    let temporary_path = inbox.join(format!("{request_id}.json.tmp"));
    let payload = serde_json::to_vec_pretty(&command).map_err(|error| error.to_string())?;
    fs::write(&temporary_path, payload).map_err(|error| error.to_string())?;
    fs::rename(&temporary_path, &final_path).map_err(|error| error.to_string())?;
    Ok(final_path.to_string_lossy().to_string())
}

#[tauri::command]
fn bridge_read_status(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let path = active_bridge_root(&state)?.join("status.json");
    let content = fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&content).map_err(|error| error.to_string())
}

#[tauri::command]
fn bridge_read_response(request_id: String, state: State<'_, AppState>) -> Result<Option<serde_json::Value>, String> {
    if !valid_request_id(&request_id) {
        return Err("requestId 只能包含字母、数字、-、_ 和 .".to_string());
    }
    let path = active_bridge_root(&state)?.join("outbox").join(format!("{request_id}.json"));
    if !path.is_file() {
        return Ok(None);
    }
    let content = fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&content).map(Some).map_err(|error| error.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::default())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![scan_library, get_app_status, register_bridge_root, bridge_send_command, bridge_read_status, bridge_read_response])
        .run(tauri::generate_context!())
        .expect("error while running AssetForge");
}
