use crate::{
    catalog::{checked_child, directory, path_id},
    now, Af,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub fn fresh_id() -> String {
    Uuid::new_v4().simple().to_string()
}

pub fn valid_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub schema_version: String,
    pub bridge_version: String,
    pub engine_version: String,
    pub session_id: String,
    pub project_file: PathBuf,
    #[serde(default)]
    registry_loading: bool,
    #[serde(default)]
    pub batch_extraction: bool,
    online: bool,
    unix_time: i64,
}

pub struct Editor {
    pub id: String,
    pub status: Status,
    pub root: PathBuf,
}

pub(crate) fn read_json(path: &Path) -> Af<Value> {
    let m = fs::symlink_metadata(path)?;
    if crate::catalog::linked(&m) || !m.is_file() || m.len() > 8 * 1024 * 1024 {
        return Err("桥接文件不是有效的本地 JSON".into());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub fn project_file(file: &Path) -> Af<PathBuf> {
    let path = dunce::canonicalize(file)?;
    if path.extension().and_then(|v| v.to_str()) != Some("uproject")
        || read_json(&path)?["FileVersion"].as_u64().is_none()
    {
        return Err("请从系统对话框选择 .uproject 文件".into());
    }
    directory(path.parent().ok_or("请选择一个工程目录")?)?;
    Ok(path)
}

pub fn bridge_root(file: &Path) -> Af<PathBuf> {
    let project = project_file(file)?;
    let root = checked_child(
        project.parent().ok_or("无效工程")?,
        Path::new("Saved/AssetForgeBridge"),
    )
    .map_err(|_| "请在该工程启用 AssetForge Bridge 0.2 并打开编辑器")?;
    for leaf in ["inbox", "outbox"] {
        if !checked_child(&root, Path::new(leaf))?.is_dir() {
            return Err("桥接队列目录无效".into());
        }
    }
    Ok(root)
}

impl Editor {
    pub fn from_file(file: &Path) -> Af<Self> {
        let file = project_file(file)?;
        let root = bridge_root(&file)?;
        let status: Status = serde_json::from_value(read_json(&root.join("status.json"))?)
            .map_err(|_| "桥接器协议不兼容，请更新项目插件")?;
        let engine = &status.engine_version;
        if status.schema_version != "2"
            || !valid_id(&status.session_id)
            || status.bridge_version.is_empty()
            || engine.split('.').count() != 3
            || !engine.split('.').all(|s| s.parse::<u16>().is_ok())
            || path_id(&file) != path_id(&status.project_file)
        {
            return Err("工程身份或协议不匹配，请检查插件并重新连接".into());
        }
        if !status.online || now().abs_diff(status.unix_time) > 20 {
            return Err("编辑器已离线或正在处理任务，请稍后重试".into());
        }
        Ok(Self {
            id: path_id(&file),
            status,
            root,
        })
    }

    pub fn open(db: &Connection, project: &str) -> Af<Self> {
        let saved = registered(db, project)?;
        let editor = Self::from_file(&saved)?;
        if editor.id != project {
            return Err("工程路径已变化，请重新选择".into());
        }
        Ok(editor)
    }

    pub fn submit(&self, id: &str, mut command: Value) -> Af<()> {
        if !valid_id(id) {
            return Err("请求 ID 无效".into());
        }
        let inbox = checked_child(&self.root, Path::new("inbox"))?;
        let outbox = checked_child(&self.root, Path::new("outbox"))?;
        if outbox.join(format!("{id}.json")).exists()
            || inbox.join(format!("{id}.json.processing")).exists()
        {
            return Err("请求已执行或正在执行".into());
        }
        command["schemaVersion"] = json!("2");
        command["requestId"] = json!(id);
        command["sessionId"] = json!(self.status.session_id);
        command["expiresAt"] = json!(now() + 120);
        let payload = serde_json::to_vec(&command)?;
        if payload.len() > 1024 * 1024 {
            return Err("请求过大，请分批导入".into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&inbox)?;
        tmp.write_all(&payload)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(inbox.join(format!("{id}.json")))?;
        Ok(())
    }

    pub fn wait(&self, id: &str, op: &str, seconds: u64) -> Af<Option<Value>> {
        let start = Instant::now();
        loop {
            if let Some(reply) = response(
                &self.root,
                id,
                &self.status.session_id,
                op,
                &self.status.engine_version,
            )? {
                return Ok(Some(reply));
            }
            if start.elapsed() >= Duration::from_secs(seconds) {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(240));
        }
    }

    fn query(&self, op: &str, mut command: Value) -> Af<Value> {
        let id = fresh_id();
        command["operation"] = json!(op);
        command["destinationPath"] = json!("/Game");
        self.submit(&id, command)?;
        let reply = self
            .wait(&id, op, if op == "ping" { 12 } else { 45 })?
            .ok_or("UE 没有响应，请检查编辑器是否处于播放或繁忙状态")?;
        if reply["ok"] != true {
            return Err(reply["error"]
                .as_str()
                .unwrap_or("UE 请求失败")
                .to_owned()
                .into());
        }
        Ok(reply)
    }
}

pub fn response(root: &Path, id: &str, session: &str, op: &str, engine: &str) -> Af<Option<Value>> {
    if !valid_id(id) {
        return Err("请求 ID 无效".into());
    }
    let outbox = checked_child(root, Path::new("outbox"))?;
    let path = outbox.join(format!("{id}.json"));
    if !path.try_exists()? {
        return Ok(None);
    }
    let data = read_json(&path)?;
    if data["requestId"] != id
        || data["sessionId"] != session
        || data["operation"] != op
        || data["engineVersion"] != engine
        || data["schemaVersion"] != "2"
        || !data["ok"].is_boolean()
    {
        return Err("编辑器响应与任务身份不匹配".into());
    }
    Ok(Some(data))
}

pub fn registered(db: &Connection, id: &str) -> Af<PathBuf> {
    let file: String = db
        .query_row("SELECT file FROM projects WHERE id=?", [id], |r| r.get(0))
        .optional()?
        .ok_or("请在桌面端先连接目标工程")?;
    if path_id(Path::new(&file)) != id {
        return Err("工程记录无效".into());
    }
    Ok(PathBuf::from(file))
}

pub fn connect(db: &mut Connection, file: &Path) -> Af<Value> {
    let editor = Editor::from_file(file)?;
    editor.query("ping", json!({}))?;
    db.execute(
        "INSERT INTO projects(id,file,engine,connected) VALUES (?,?,?,?)
        ON CONFLICT(id) DO UPDATE SET engine=excluded.engine,connected=excluded.connected",
        params![
            editor.id,
            dunce::canonicalize(file)?.to_string_lossy(),
            editor.status.engine_version,
            now()
        ],
    )?;
    let mut result = json!({"projectId":editor.id,"engineVersion":editor.status.engine_version,
        "registryLoading":editor.status.registry_loading});
    match sync_registry(db, &editor) {
        Ok(total) => result["total"] = json!(total),
        Err(e) => result["warning"] = json!(e.to_string()),
    }
    Ok(result)
}

pub fn sync_registry(db: &mut Connection, editor: &Editor) -> Af<u64> {
    registry_pages(db, &editor.id, |command| editor.query("list", command))
}

// Keep the last complete snapshot available to the UI and MCP while waiting
// for editor pages. Only the final swap takes the catalog's write lock.
pub(crate) fn registry_pages(
    db: &mut Connection,
    project: &str,
    mut fetch: impl FnMut(Value) -> Af<Value>,
) -> Af<u64> {
    db.execute_batch(
        "DROP TABLE IF EXISTS temp.registry_page;
        CREATE TEMP TABLE registry_page(path TEXT PRIMARY KEY, kind TEXT NOT NULL);",
    )?;
    let mut offset = 0_u64;
    let mut snapshot = Value::Null;
    let mut expected = None;
    loop {
        let mut command = json!({"pageSize":2000});
        if offset > 0 {
            command["snapshotId"] = snapshot.clone();
            command["offset"] = json!(offset);
        }
        let response = fetch(command)?;
        if response["registryLoading"] == true {
            return Err("注册表仍在扫描，请稍后刷新对象".into());
        }
        let objects = response["objects"].as_array().ok_or("UE 未返回对象列表")?;
        let total = response["total"].as_u64().unwrap_or(objects.len() as u64);
        let end = offset + objects.len() as u64;
        if objects.len() > 2000 || total < end || expected.is_some_and(|n| n != total) {
            return Err("工程对象数量变动，请重新刷新".into());
        }
        expected = Some(total);
        if offset == 0 && !response["snapshotId"].is_null() {
            snapshot = response["snapshotId"].clone();
            if snapshot != response["requestId"] || !snapshot.as_str().is_some_and(valid_id) {
                return Err("工程快照标识无效".into());
            }
        } else if response["snapshotId"] != snapshot {
            return Err("工程快照已过期，请重新刷新".into());
        }
        {
            let mut insert = db.prepare("INSERT INTO temp.registry_page VALUES(?,?)")?;
            for row in objects {
                insert.execute(params![
                    row["path"].as_str().ok_or("缺少对象路径")?,
                    row["kind"].as_str().ok_or("缺少对象类型")?
                ])?;
            }
        }
        // Older bridge versions only return the first page without a token.
        if response["nextOffset"].is_null() {
            if !snapshot.is_null() && end != total {
                return Err("工程快照不完整，请重新刷新".into());
            }
            offset = end;
            break;
        }
        if snapshot.is_null()
            || end <= offset
            || end >= total
            || response["nextOffset"].as_u64() != Some(end)
        {
            return Err("工程快照分页无效".into());
        }
        offset = end;
    }
    let tx = db.transaction()?;
    tx.execute("DELETE FROM ue_objects WHERE project=?", [project])?;
    tx.execute(
        "INSERT INTO ue_objects SELECT ?,path,kind FROM temp.registry_page",
        [project],
    )?;
    tx.execute_batch("DROP TABLE temp.registry_page;")?;
    tx.commit()?;
    Ok(offset)
}

pub fn projects(db: &Connection, desktop: bool) -> Af<Value> {
    let mut s =
        db.prepare("SELECT id,file,engine,connected,(SELECT count(*) FROM ue_objects WHERE project=projects.id) FROM projects ORDER BY connected DESC")?;
    let items=s.query_map([],|r| {
        let path=PathBuf::from(r.get::<_,String>(1)?);
        let editor = Editor::from_file(&path).ok();
        let mut item=json!({"id":r.get::<_,String>(0)?,"name":path.file_stem().unwrap_or_default().to_string_lossy(),
            "engineVersion":r.get::<_,String>(2)?,"connectedAt":r.get::<_,i64>(3)?,"objectCount":r.get::<_,u64>(4)?,"online":editor.is_some(),
            "batchExtraction":editor.as_ref().is_some_and(|e|e.status.batch_extraction),
            "registryLoading":editor.is_some_and(|e|e.status.registry_loading)});
        if desktop{
            item["file"]=json!(path);
            item["targetLibraryId"]=json!(crate::extraction::target(db,&r.get::<_,String>(0)?).ok().flatten());
        }
        Ok(item)
    })?.collect::<Result<Vec<_>,_>>()?;
    Ok(Value::Array(items))
}

pub fn objects(db: &Connection, project: &str, query: &str) -> Af<Value> {
    let mut stmt=db.prepare("SELECT path,kind FROM ue_objects WHERE project=? AND (instr(lower(path),lower(?2))>0 OR instr(lower(kind),lower(?2))>0) ORDER BY path LIMIT 200")?;
    let rows = stmt
        .query_map(params![project, query], |r| {
            Ok(json!({"path":r.get::<_,String>(0)?,"kind":r.get::<_,String>(1)?}))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"objects":rows}))
}

// Only the exact, locally deployed editor module and descriptor are copied into a selected project.
pub fn install(file: &Path, app_dir: &Path) -> Af<Value> {
    let file = project_file(file)?;
    let parent = file.parent().ok_or("缺少工程路径")?;
    let info = read_json(&file)?;
    let version = info["EngineAssociation"]
        .as_str()
        .ok_or("工程没有声明 UE 版本")?;
    if !matches!(version, "5.7" | "5.9") {
        return Err("当前预编译插件仅适用于本机的 UE 5.7 和 5.9。其他版本请从源码编译".into());
    }
    let modules = dunce::canonicalize(app_dir)?
        .join("ue-plugins")
        .join(format!("UE{version}"))
        .join("AssetForgeBridge");
    let desc = "AssetForgeBridge.uplugin";
    let artifacts = [
        "Binaries/Win64/UnrealEditor.modules",
        "Binaries/Win64/UnrealEditor-AssetForgeBridge.dll",
    ];
    let mut descriptor =
        read_json(&modules.join(desc)).map_err(|_| "应用目录下缺少对应的桥接器文件")?;
    if descriptor["Modules"][0]["Name"] != "AssetForgeBridge"
        || descriptor["Modules"][0]["Type"] != "Editor"
        || descriptor["VersionName"] != env!("CARGO_PKG_VERSION")
    {
        return Err("无效的插件描述".into());
    }
    let info = read_json(&checked_child(&modules, Path::new(artifacts[0]))?)?;
    if info["Modules"]["AssetForgeBridge"] != "UnrealEditor-AssetForgeBridge.dll"
        || info["BuildId"].as_str().is_none_or(str::is_empty)
        || checked_child(&modules, Path::new(artifacts[1]))?
            .metadata()?
            .len()
            == 0
    {
        return Err("预编译桥接器不完整，请重新部署此 UE 版本的插件".into());
    }
    let plugins = parent.join("Plugins");
    if !plugins.try_exists()? {
        fs::create_dir(&plugins)?;
    }
    let plugins = checked_child(parent, Path::new("Plugins"))?;
    let target = plugins.join("AssetForgeBridge");
    if target.try_exists()? {
        return Err("项目已有同名插件，已保留现有文件".into());
    }
    let temp = tempfile::Builder::new()
        .prefix(".af-install-")
        .tempdir_in(&plugins)?;
    fs::create_dir_all(temp.path().join("Binaries/Win64"))?;
    for part in artifacts {
        let src = checked_child(&modules, Path::new(part))?;
        fs::copy(src, temp.path().join(part))?;
    }
    descriptor["EnabledByDefault"] = json!(true);
    fs::write(
        temp.path().join(desc),
        serde_json::to_vec_pretty(&descriptor)?,
    )?;
    fs::rename(temp.path(), &target)?;
    Ok(json!({"installed":target,"engineVersion":version}))
}
