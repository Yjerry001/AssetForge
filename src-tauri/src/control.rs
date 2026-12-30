//! A local, request/response channel between the stdio MCP process and this profile's
//! WebView. Only the UI tool allowlist crosses the pipe. There is no script evaluator.
use crate::{
    bridge::{fresh_id, valid_id},
    mcp, Af,
};
use rusqlite::Connection;
use serde_json::{json, Value};

pub fn tools() -> Vec<Value> {
    let mut list = Vec::new();
    let mut register = |name: &str,
                        description: &str,
                        properties: Value,
                        required: &[&str],
                        readonly: bool| {
        list.push(json!({
            "name":name, "description":description,
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
            "annotations":{"readOnlyHint":readonly,"destructiveHint":false,"openWorldHint":false}
        }));
    };
    let id = json!({"type":"string","pattern":"^[a-f0-9]{32}$"});
    let angle =
        json!({"type":"string","enum":["iso","front","back","left","right","top","bottom"]});
    let zoom = json!({"type":"number","minimum":0.5,"maximum":4});
    let capture = json!({"type":"boolean","description":"Return only the preview surface as a small PNG image."});
    register("get_workspace_state","Read live navigation, active library, selected asset IDs, preview, project and pending review status. Returns online=false if the desktop is closed.",json!({}),&[],true);
    register("open_workspace","Launch AssetForge if closed, or bring the existing workspace to the foreground. Returns the actual desktop state.",json!({}),&[],false);
    register("show_workspace","Navigate to a desktop page. The optional projectId selects a registered UE project. Does not open an editor.",json!({
        "page":{"type":"string","enum":["assets","ue","plans","agent"]},"projectId":id
    }),&["page"],false);
    register("browse_assets","Show indexed assets in the desktop. Optional filters, library, layout and page. Returns the IDs and names of matching items. Use preview_asset to see one.",json!({
        "libraryId":id, "kind":{"type":"string","enum":crate::ue_index::KINDS},
        "query":{"type":"string","maxLength":200},"layout":{"type":"string","enum":["list","grid"]},
        "offset":{"type":"integer","minimum":0,"maximum":2147483647}
    }),&[],false);
    register("select_assets","Select up to 32 indexed source models, textures or WAV files in one library. The first becomes the active preview. Pass [] to clear checkboxes.",json!({
        "assetIds":{"type":"array","minItems":0,"maxItems":32,"uniqueItems":true,"items":id}
    }),&["assetIds"],false);
    register("preview_asset","Open one indexed asset, optionally choose the camera angle and zoom and return its rendered preview. Large assets still require a local click. No arbitrary files.",json!({
        "assetId":id,"angle":angle,"zoom":zoom,"capture":capture
    }),&["assetId"],false);
    register("set_preview_camera","Change the active model's camera. Use iso and zoom 1 to reset. An optional assetId prevents changing the wrong model.",json!({
        "assetId":id,"angle":angle,"zoom":zoom,"capture":capture
    }),&["angle"],false);
    register("capture_preview","Return only the current asset preview as a PNG. No screen or desktop capture. Optional assetId checks the active selection.",json!({"assetId":id}),&[],true);
    register("get_asset_thumbnail","Fetch an indexed asset's cached thumbnail (WebP, JPEG or PNG). Works offline. Use preview_asset if not cached yet.",json!({"assetId":id}),&["assetId"],true);
    register("show_plan","Display a pending or completed plan for human review in the desktop. Never confirms or executes it.",json!({"planId":id}),&["planId"],false);
    register("request_library_picker","Ask the user to select an asset folder in the desktop's system picker. The user decides the path.",json!({}),&[],false);
    register("request_project_picker","Open the desktop picker for a running Unreal project. The user chooses a .uproject. Does not install a plugin.",json!({}),&[],false);
    list
}

pub fn validate(name: &str, args: &Value) -> Af<()> {
    let spec = tools()
        .into_iter()
        .find(|t| t["name"] == name)
        .ok_or("不允许该桌面操作")?;
    mcp::check_args(&spec["inputSchema"], args)?;
    if name == "show_workspace" && args.get("projectId").is_some() && args["page"] != "ue" {
        return Err("projectId 需要搭配 ue 页面".into());
    }
    Ok(())
}

pub fn call(db: &Connection, name: &str, args: &Value) -> Af<Value> {
    validate(name, args)?;
    if name == "get_asset_thumbnail" {
        let id = crate::plans::string(args, "assetId")?;
        let _ = crate::catalog::get(db, id)?;
        let cache = crate::preview::cached(db, &json!({"assetIds":[id]}))?;
        let mut output = json!({"assetId":id,"cached":cache[id].is_string()});
        if cache[id].is_string() {
            output["imageUrl"] = cache[id].clone();
        }
        return Ok(output);
    }
    #[cfg(windows)]
    return local::request(db, name, args);
    #[cfg(not(windows))]
    Err("当前桌面控制通道仅支持 Windows".into())
}

#[cfg(windows)]
pub use local::{attach, reply, Control};
#[cfg(windows)]
mod local {
    use super::*;
    use rusqlite::OptionalExtension;
    use std::{
        collections::HashMap,
        io,
        process::{Command, Stdio},
        sync::Mutex,
        time::Duration,
    };
    use tauri::{AppHandle, Emitter, Manager};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
        sync::oneshot,
        time::timeout,
    };

    const MAX_REQUEST: usize = 16 * 1024;
    const MAX_REPLY: usize = 1024 * 1024;
    const ROUNDTRIP: Duration = Duration::from_secs(15);

    #[derive(Default)]
    pub struct Control {
        started: Mutex<bool>,
        pending: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    }

    fn channel(key: &str) -> String {
        format!(r"\\.\pipe\AssetForge-{}", key)
    }

    fn publish(db: &Connection, key: &str, session: &str) -> Af<()> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS workspace_session(
            slot INTEGER PRIMARY KEY CHECK(slot=1), pipe TEXT NOT NULL, session TEXT NOT NULL)",
        )?;
        db.execute(
            "INSERT OR REPLACE INTO workspace_session VALUES (1,?,?)",
            [key, session],
        )?;
        Ok(())
    }
    fn endpoint(db: &Connection) -> Af<Option<(String, String)>> {
        let present:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='workspace_session')",[],|r|r.get(0))?;
        if !present {
            return Ok(None);
        }
        let pair: Option<(String, String)> = db
            .query_row(
                "SELECT pipe,session FROM workspace_session WHERE slot=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(pair.filter(|(key, session)| valid_id(key) && valid_id(session)))
    }

    pub fn attach(app: &AppHandle, db: &Connection) -> Af<Value> {
        let control = app.state::<Control>();
        let mut started = control.started.lock().map_err(|_| "桌面控制服务启动失败")?;
        if *started {
            return Ok(json!({"ready":true}));
        }
        let key = fresh_id();
        let session = fresh_id();
        let path = channel(&key);
        // Called in a Tauri blocking task with a Tokio runtime handle.
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(&path)?;
        publish(db, &key, &session)?;
        let handle = app.clone();
        *started = true;
        tauri::async_runtime::spawn(async move {
            let mut listener = server;
            while listener.connect().await.is_ok() {
                let Ok(next) = ServerOptions::new()
                    .reject_remote_clients(true)
                    .create(&path)
                else {
                    break;
                };
                let mut connection = std::mem::replace(&mut listener, next);
                let app = handle.clone();
                let expected = session.clone();
                tauri::async_runtime::spawn(async move {
                    let answer = match timeout(
                        Duration::from_secs(3),
                        read_request(&mut connection, &expected),
                    )
                    .await
                    {
                        Ok(Ok(msg)) => route(&app, msg)
                            .await
                            .unwrap_or_else(|e| json!({"error":e.to_string()})),
                        _ => return,
                    };
                    let _ = timeout(Duration::from_secs(3), async {
                        let bytes = serde_json::to_vec(&answer)?;
                        if bytes.len() > MAX_REPLY {
                            return Err(io::Error::other("preview too large"));
                        }
                        connection.write_u32(bytes.len() as u32).await?;
                        connection.write_all(&bytes).await?;
                        // Wait for the client to consume its response before closing a Windows pipe.
                        let _ = connection.read_u8().await;
                        Ok::<(), io::Error>(())
                    })
                    .await;
                });
            }
            if let Ok(mut flag) = handle.state::<Control>().started.lock() {
                *flag = false;
            }
        });
        Ok(json!({"ready":true}))
    }

    async fn read_request(pipe: &mut NamedPipeServer, session: &str) -> Af<Value> {
        let count = pipe.read_u32().await? as usize;
        if count > MAX_REQUEST {
            return Err("请求过长".into());
        }
        let mut bytes = vec![0; count];
        pipe.read_exact(&mut bytes).await?;
        let msg: Value = serde_json::from_slice(&bytes)?;
        if msg["session"] != session {
            return Err("桌面会话已切换".into());
        }
        validate(crate::plans::string(&msg, "name")?, &msg["args"])?;
        Ok(msg)
    }

    async fn route(app: &AppHandle, msg: Value) -> Af<Value> {
        let control = app.state::<Control>();
        let (tx, rx) = oneshot::channel();
        let id = fresh_id();
        {
            let mut queue = control.pending.lock().map_err(|_| "无法获取桌面状态")?;
            if queue.len() >= 8 {
                return Err("桌面请求过多，请稍后重试".into());
            }
            queue.insert(id.clone(), tx);
        }
        let result: Af<Value> = async {
            if msg["name"] == "open_workspace" {
                let window = app.get_webview_window("main").ok_or("找不到主窗口")?;
                window.unminimize()?;
                window.show()?;
                window.set_focus()?;
            }
            app.emit_to(
                "main",
                "workspace-command",
                json!({"id":id,"name":msg["name"],"args":msg["args"]}),
            )?;
            Ok(timeout(Duration::from_secs(12), rx)
                .await
                .map_err(|_| "桌面未及时应答，请检查窗口或重新查询状态")??)
        }
        .await;
        if let Ok(mut queue) = control.pending.lock() {
            queue.remove(&id);
        }
        result
    }

    pub fn reply(app: &AppHandle, args: &Value) -> Af<Value> {
        let id = crate::plans::string(args, "id")?;
        let item = app
            .state::<Control>()
            .pending
            .lock()
            .map_err(|_| "桌面应答失败")?
            .remove(id);
        if let Some(tx) = item {
            let mut answer = if let Some(e) = args["error"].as_str() {
                json!({"error":e.chars().take(400).collect::<String>()})
            } else {
                json!({"result":args["result"]})
            };
            if serde_json::to_vec(&answer)?.len() > MAX_REPLY {
                answer = json!({"error":"返回数据过大"})
            }
            let _ = tx.send(answer);
        }
        Ok(Value::Null)
    }

    async fn rpc(db: &Connection, name: &str, args: &Value) -> Af<Option<Value>> {
        let Some((key, session)) = endpoint(db)? else {
            return Ok(None);
        };
        let mut pipe = match ClientOptions::new().open(channel(&key)) {
            Ok(pipe) => pipe,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let bytes = serde_json::to_vec(&json!({"session":session,"name":name,"args":args}))?;
        if bytes.len() > MAX_REQUEST {
            return Err("请求过长".into());
        }
        pipe.write_u32(bytes.len() as u32).await?;
        pipe.write_all(&bytes).await?;
        let count = pipe.read_u32().await? as usize;
        if count > MAX_REPLY {
            return Err("窗口应答过大".into());
        }
        let mut bytes = vec![0; count];
        pipe.read_exact(&mut bytes).await?;
        let _ = pipe.write_u8(1).await;
        let mut answer: Value = serde_json::from_slice(&bytes)?;
        if let Some(error) = answer["error"].as_str() {
            return Err(error.to_string().into());
        }
        if !answer["result"].is_object() {
            return Err("无效的桌面应答".into());
        }
        Ok(Some(answer["result"].take()))
    }

    pub fn request(db: &Connection, name: &str, args: &Value) -> Af<Value> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()?;
        let attempt = || {
            rt.block_on(async {
                timeout(ROUNDTRIP, rpc(db, name, args))
                    .await
                    .map_err(|_| "桌面通道超时")?
            })
        };
        if let Some(value) = attempt()? {
            return Ok(value);
        }
        if name == "get_workspace_state" {
            return Ok(json!({"online":false}));
        }
        if name != "open_workspace" {
            return Err("请先调用 open_workspace 打开 AssetForge".into());
        }
        let lock_path = crate::database_path()?.with_extension("launch");
        let guard = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)?;
        let mut child = None;
        if guard.try_lock().is_ok() {
            if let Some(value) = attempt()? {
                return Ok(value);
            }
            let mut cmd = Command::new(std::env::current_exe()?);
            if let Some(profile) = crate::PROFILE.get() {
                cmd.args(["--profile", profile]);
            }
            child = Some(
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?,
            );
        }
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(25) {
            if let Some(process) = child.as_mut() {
                if process.try_wait()?.is_some() {
                    return Err("桌面版启动后提前退出".into());
                }
            }
            if let Some(value) = attempt()? {
                return Ok(value);
            }
            std::thread::sleep(Duration::from_millis(70));
        }
        Err("正在等候桌面版启动，请用 get_workspace_state 检查".into())
    }
}
