mod bridge;
mod catalog;
mod control;
mod extraction;
mod fbx;
mod mcp;
mod plans;
mod preview;
#[cfg(test)]
mod tests;
mod ue_index;

use plans::string;
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

type Af<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
static PROFILE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static OPEN_COMMAND: AtomicBool = AtomicBool::new(false);

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn database_path() -> Af<PathBuf> {
    let dir = dirs::data_local_dir()
        .ok_or("无法定位用户应用数据目录")?
        .join("com.assetforge.desktop");
    fs::create_dir_all(&dir)?;
    let file = PROFILE
        .get()
        .map(|name| format!("catalog-v2-{name}.sqlite"))
        .unwrap_or_else(|| "catalog-v2.sqlite".into());
    Ok(dir.join(file))
}

fn pick_project(app: &AppHandle) -> Af<Option<PathBuf>> {
    Ok(app
        .dialog()
        .file()
        .set_title("选择 Unreal 工程文件")
        .add_filter("Unreal Engine", &["uproject"])
        .blocking_pick_file()
        .map(|p| p.into_path())
        .transpose()?)
}

fn dispatch(app: &AppHandle, action: &str, args: &Value) -> Af<Value> {
    #[cfg(windows)]
    if action == "control_reply" {
        return control::reply(app, args);
    }
    // Tool metadata is static and requested alongside the first catalog read.
    if action == "tools" {
        let mut tools = mcp::tools(true);
        #[cfg(windows)]
        for mut tool in control::tools() {
            tool["desktop"] = json!(true);
            tools.push(tool);
        }
        return Ok(json!(tools));
    }
    let mut db = catalog::open(&database_path()?)?;
    match action {
        #[cfg(windows)]
        "control_ready" => control::attach(app, &db),
        "read_plan" => plans::status(&db, string(args, "planId")?, true),
        "overview" => Ok(
            json!({"libraries":catalog::libraries(&db,true)?,"projects":bridge::projects(&db,true)?,
            "plans":plans::recent(&db)?,"extractions":extraction::recent(&db)?,"version":env!("CARGO_PKG_VERSION"),"executable":std::env::current_exe()?,"profile":PROFILE.get()}),
        ),
        "sync_extractions" => extraction::sync(&mut db),
        "extract_ue" => extraction::start(&db, args),
        "manage_extraction" => extraction::action(&db, args),
        "set_extraction_target" => {
            extraction::remember(&db, string(args, "projectId")?, string(args, "libraryId")?)?;
            Ok(Value::Null)
        }
        "add_library" => {
            let Some(selected) = app
                .dialog()
                .file()
                .set_title("添加一个资产文件夹，不支持整盘")
                .blocking_pick_folder()
            else {
                return Ok(Value::Null);
            };
            let root = catalog::directory(&selected.into_path()?)?;
            catalog::scan(&mut db, &root)
        }
        "scan_library" => {
            let root = catalog::library_root(&db, string(args, "libraryId")?)?;
            catalog::scan(&mut db, &root)
        }
        "forget_library" => {
            let id = string(args, "libraryId")?;
            if db.query_row("SELECT EXISTS(SELECT 1 FROM extractions WHERE library=? AND state IN ('queued','running','indexing'))",[id],|r|r.get::<_,bool>(0))?{
                return Err("该库正在提取资产，请完成或取消任务后移除".into())
            }
            db.execute("DELETE FROM libraries WHERE id=?", [id])?;
            Ok(json!({"removed":true}))
        }
        "delete_candidates" => catalog::delete_candidates(&db, args),
        "delete_assets" => catalog::delete_assets(&mut db, args),
        "connect_ue" => {
            let Some(file) = pick_project(app)? else {
                return Ok(Value::Null);
            };
            bridge::connect(&mut db, &file)
        }
        "refresh_ue" => {
            let file = bridge::registered(&db, string(args, "projectId")?)?;
            bridge::connect(&mut db, &file)
        }
        "install_bridge" => {
            let Some(file) = pick_project(app)? else {
                return Ok(Value::Null);
            };
            let project = bridge::project_file(&file)?;
            let ok=app.dialog().message(format!("在下列工程的 Plugins 目录安装 AssetForge Bridge？\n{}\n\n不会覆盖已有插件。安装后请重启该工程。",project.display()))
                .title("安装 UE 编辑器插件").buttons(MessageDialogButtons::OkCancel).blocking_show();
            if !ok {
                return Ok(Value::Null);
            }
            bridge::install(
                &project,
                std::env::current_exe()?.parent().ok_or("找不到应用目录")?,
            )
        }
        "preview" => {
            let files = preview::files(&db, args)?;
            let mut report = files.report;
            if !files.allowed {
                return Ok(report);
            }
            let scope = app.asset_protocol_scope();
            scope.allow_file(&files.source)?;
            for dep in files.dependencies.values() {
                scope.allow_file(dep)?;
            }
            report["path"] = json!(files.source);
            report["dependencies"] = json!(files.dependencies);
            Ok(report)
        }
        "save_thumbnail" => preview::save(&db, args),
        "cached_thumbnails" => preview::cached(&db, args),
        "reveal_asset" => {
            let asset = catalog::get(&db, string(args, "assetId")?)?;
            tauri_plugin_opener::reveal_item_in_dir(catalog::file(&db, &asset)?)?;
            Ok(Value::Null)
        }
        "reveal_output" => {
            let path = plans::output_path(&db, string(args, "planId")?)?;
            tauri_plugin_opener::reveal_item_in_dir(path)?;
            Ok(Value::Null)
        }
        "execute_plan" => plans::execute(&mut db, string(args, "planId")?),
        "cancel_plan" => plans::cancel(&db, string(args, "planId")?),
        "reconcile_plan" => plans::reconcile(&mut db, string(args, "planId")?),
        "locate_assets" => catalog::locate(&db, args),
        "validate_control" => {
            control::validate(string(args, "name")?, &args["args"])?;
            Ok(Value::Null)
        }
        _ => mcp::call(&db, action, args, true, "desktop"),
    }
}

#[tauri::command]
async fn desktop(app: AppHandle, action: String, args: Value) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        dispatch(&app, &action, &args).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn command_line() -> Af<bool> {
    let mut args = std::env::args().skip(1).peekable();
    let mut mcp = false;
    let mut extraction_id = None;
    let mut tool = None;
    let mut payload = None;
    let mut access = mcp::Access::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mcp" => mcp = true,
            "--ue-extract" => {
                extraction_id = Some(
                    args.next()
                        .filter(|s| bridge::valid_id(s))
                        .ok_or("选区编号无效")?,
                )
            }
            "--allow-ui" => access.ui = true,
            "--allow-plans" => access.plans = true,
            "--open-command" => OPEN_COMMAND.store(true, Ordering::Relaxed),
            "--call" => tool = Some(args.next().ok_or("缺少工具名称")?),
            "--args" => payload = Some(args.next().ok_or("缺少 JSON 参数")?),
            "--profile" => {
                let name = args.next().ok_or("缺少配置名称")?;
                if !(1..=40).contains(&name.len())
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                {
                    return Err("配置名称仅允许字母、数字、下划线和短横线".into());
                }
                PROFILE
                    .set(name.to_ascii_lowercase())
                    .map_err(|_| "配置重复")?;
            }
            _ => return Err(format!("未知参数 {arg}").into()),
        }
    }
    if let Some(id) = extraction_id {
        if mcp
            || tool.is_some()
            || payload.is_some()
            || access.ui
            || access.plans
            || OPEN_COMMAND.load(Ordering::Relaxed)
        {
            return Err("UE 选区不能混用命令行工具参数".into());
        }
        let db = catalog::open(&database_path()?)?;
        extraction::handoff(&db, &id)?;
        control::call(&db, "open_workspace", &json!({}))?;
        return Ok(true);
    }
    if mcp && tool.is_some() || tool.is_none() && payload.is_some() {
        return Err("请用 --mcp 或 --call 工具名 --args JSON".into());
    }
    if mcp {
        mcp::run(access)?;
        return Ok(true);
    }
    if let Some(name) = tool {
        mcp::once(access, &name, payload.as_deref().unwrap_or("{}"))?;
        return Ok(true);
    }
    if access.ui || access.plans {
        return Err("权限参数需搭配 --mcp 或 --call".into());
    }
    Ok(false)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    match command_line() {
        Ok(true) => return,
        Err(e) => {
            eprintln!("{}", json!({"error":e.to_string()}));
            std::process::exit(1)
        }
        Ok(false) => (),
    }
    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder.manage(control::Control::default());
    let open_command = OPEN_COMMAND.load(Ordering::Relaxed);
    builder
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![desktop])
        .on_page_load(move |webview, payload| {
            if open_command && payload.event() == tauri::webview::PageLoadEvent::Finished {
                let _ = webview.eval(
                    "window.__assetforgeOpenCommand=true;window.dispatchEvent(new Event('assetforge-open-command'))",
                );
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running AssetForge");
}
