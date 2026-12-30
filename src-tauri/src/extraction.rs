//! Right-click and desktop extraction share one durable queue. The Editor only
//! receives a fresh staging directory below an already registered library.
use crate::{
    bridge::{self, Editor},
    catalog, now,
    plans::{self, string},
    ue_index, Af,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

static SYNC: Mutex<()> = Mutex::new(());

pub fn init(db: &Connection) -> Af<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS extraction_targets(
        project TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
        library TEXT NOT NULL REFERENCES libraries(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS extractions(
        id TEXT PRIMARY KEY,project TEXT NOT NULL,library TEXT NOT NULL,created INTEGER NOT NULL,
        state TEXT NOT NULL,selection TEXT NOT NULL,result TEXT NOT NULL DEFAULT '{}',seen INTEGER NOT NULL DEFAULT 0);
        CREATE INDEX IF NOT EXISTS extraction_state ON extractions(state,created);")?;
    Ok(())
}

pub fn target(db: &Connection, project: &str) -> Af<Option<String>> {
    Ok(db
        .query_row(
            "SELECT library FROM extraction_targets WHERE project=?",
            [project],
            |r| r.get(0),
        )
        .optional()?
        .or(db
            .query_row("SELECT min(id) FROM libraries HAVING count(*)=1", [], |r| {
                r.get(0)
            })
            .optional()?))
}

pub fn remember(db: &Connection, project: &str, library: &str) -> Af<()> {
    bridge::registered(db, project)?;
    catalog::library_root(db, library)?;
    db.execute(
        "INSERT OR REPLACE INTO extraction_targets VALUES(?,?)",
        [project, library],
    )?;
    Ok(())
}

fn selection(input: &Value) -> Af<Value> {
    let mode = string(input, "mode")?;
    if !matches!(mode, "all" | "static_mesh")
        || input.get("sourcePaths").is_some() == input.get("assetPaths").is_some()
    {
        return Err("请选择一种提取方式和一个选区".into());
    }
    let folders = input.get("sourcePaths").is_some();
    let key = if folders { "sourcePaths" } else { "assetPaths" };
    let paths = input[key]
        .as_array()
        .filter(|p| (1..=4096).contains(&p.len()))
        .ok_or("请选取资产或文件夹")?;
    for path in paths {
        let path = path.as_str().ok_or("无效的 UE 路径")?;
        if !(if folders {
            plans::valid_folder(path)
        } else {
            path.contains('.') && plans::valid_target("export", path)
        }) {
            return Err(format!("请选择 /Game 下的有效项目路径，无法读取 {path}").into());
        }
    }
    let mut result = json!({"mode":mode});
    result[key] = input[key].clone();
    Ok(result)
}

fn enqueue(
    db: &Connection,
    id: &str,
    editor: &Editor,
    input: &Value,
    library: Option<String>,
) -> Af<()> {
    if !editor.status.batch_extraction {
        return Err("该工程使用旧版桥接器，请先更新插件并重启 UE".into());
    }
    let mut command = selection(input)?;
    command["sessionId"] = json!(editor.status.session_id);
    command["engineVersion"] = json!(editor.status.engine_version);
    let state = if library.is_some() {
        "queued"
    } else {
        "choosing"
    };
    db.execute("INSERT OR IGNORE INTO extractions(id,project,library,created,state,selection) VALUES(?,?,?,?,?,?)",
        params![id,editor.id,library.unwrap_or_default(),now(),state,command.to_string()])?;
    Ok(())
}

fn receive(db: &Connection, id: &str) -> Af<()> {
    if !bridge::valid_id(id) {
        return Err("选区编号无效".into());
    }
    let mut stmt = db.prepare("SELECT id FROM projects ORDER BY connected DESC")?;
    for project in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let Ok(editor) = Editor::open(db, &project?) else {
            continue;
        };
        let Ok(path) = catalog::checked_child(
            &editor.root,
            &Path::new("selections").join(format!("{id}.json")),
        ) else {
            continue;
        };
        let request = bridge::read_json(&path)?;
        let time = now();
        if request["requestId"] != id
            || request["sessionId"] != editor.status.session_id
            || !request["expiresAt"]
                .as_i64()
                .is_some_and(|t| (time..=time + 300).contains(&t))
        {
            return Err("选区已过期，请回 UE 重新右键提取".into());
        }
        enqueue(db, id, &editor, &request, target(db, &editor.id)?)?;
        // Insertion is durable and idempotent before the one-time selection is consumed.
        let _ = fs::remove_file(path);
        return Ok(());
    }
    Err("未找到已连接的在线工程。请在 Unreal 工程页连接一次，再从 UE 右键提取。".into())
}

pub fn handoff(db: &Connection, id: &str) -> Af<()> {
    if let Err(error) = receive(db, id) {
        db.execute("INSERT OR IGNORE INTO extractions(id,project,library,created,state,selection,result) VALUES(?,'','',?,'failed','{}',?)",
                   params![id,now(),json!({"error":error.to_string()}).to_string()])?;
    }
    Ok(())
}

pub fn start(db: &Connection, args: &Value) -> Af<Value> {
    let project = string(args, "projectId")?;
    let library = string(args, "libraryId")?;
    let editor = Editor::open(db, project)?;
    let id = bridge::fresh_id();
    let selection = selection(args)?;
    remember(db, project, library)?;
    enqueue(db, &id, &editor, &selection, Some(library.to_string()))?;
    Ok(json!({"id":id}))
}

pub fn action(db: &Connection, args: &Value) -> Af<Value> {
    let id = string(args, "id")?;
    if !bridge::valid_id(id) {
        return Err("任务编号无效".into());
    }
    let (project, state, data): (String, String, String) = db.query_row(
        "SELECT project,state,selection FROM extractions WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let selection: Value = serde_json::from_str(&data)?;
    match string(args, "action")? {
        "choose" if state == "choosing" => {
            let lib = string(args, "libraryId")?;
            remember(db, &project, lib)?;
            db.execute("UPDATE extractions SET library=?,state='queued',seen=0 WHERE id=? AND state='choosing'",[lib,id])?;
        }
        "retry" if matches!(state.as_str(), "failed" | "partial" | "cancelled") => {
            let editor = Editor::open(db, &project)?;
            enqueue(
                db,
                &bridge::fresh_id(),
                &editor,
                &selection,
                target(db, &project)?,
            )?;
        }
        "cancel" if state == "running" => {
            let root = bridge::bridge_root(&bridge::registered(db, &project)?)?;
            let outbox = catalog::checked_child(&root, Path::new("outbox"))?;
            fs::File::create_new(outbox.join(format!("{id}.cancel")))?;
        }
        "cancel" if matches!(state.as_str(), "queued" | "choosing") => {
            db.execute("UPDATE extractions SET state='cancelled',seen=1 WHERE id=? AND state IN ('choosing','queued')",[id])?;
        }
        _ => return Err("任务状态已变化，请刷新".into()),
    }
    Ok(Value::Null)
}

pub fn recent(db: &Connection) -> Af<Value> {
    let mut stmt = db.prepare(
        "SELECT id,project,library,state,created,selection,result FROM extractions
        ORDER BY (state IN ('running','queued','choosing','indexing')) DESC, created DESC,rowid DESC LIMIT 40",
    )?;
    let mut records = Vec::new();
    let mut cursor = stmt.query([])?;
    while let Some(r) = cursor.next()? {
        let selected: Value = serde_json::from_str(&r.get::<_, String>(5)?)?;
        let detail: Value = serde_json::from_str(&r.get::<_, String>(6)?)?;
        let paths = selected["sourcePaths"]
            .as_array()
            .or_else(|| selected["assetPaths"].as_array());
        records.push(json!({"id":r.get::<_,String>(0)?,"projectId":r.get::<_,String>(1)?,"libraryId":r.get::<_,String>(2)?,
            "state":r.get::<_,String>(3)?,"createdAt":r.get::<_,i64>(4)?,"mode":selected["mode"],
            "source":paths.and_then(|v|v.first()),"count":paths.map(Vec::len).unwrap_or(0),"result":detail}));
    }
    Ok(Value::Array(records))
}

fn subdir(root: &Path, name: &str) -> Af<PathBuf> {
    let path = root.join(name);
    if !path.try_exists()? {
        fs::create_dir(&path)?;
    }
    let canonical = catalog::checked_child(root, Path::new(name))?;
    if !canonical.is_dir() {
        return Err("提取目标不是文件夹".into());
    }
    Ok(canonical)
}

fn stage(root: &Path, id: &str, session: &str) -> Af<PathBuf> {
    let parent = subdir(root, ".assetforge")?;
    fs::create_dir(parent.join(id))?;
    let path = catalog::checked_child(&parent, Path::new(id))?;
    let mut marker = fs::File::create_new(path.join("target.json"))?;
    serde_json::to_writer(&mut marker, &json!({"requestId":id,"sessionId":session}))?;
    marker.sync_all()?;
    Ok(path)
}

fn verify_stage(root: &Path, id: &str, session: &str) -> Af<PathBuf> {
    let dir = catalog::checked_child(root, &Path::new(".assetforge").join(id))?;
    let marker = bridge::read_json(&dir.join("target.json"))?;
    if marker["requestId"] != id || marker["sessionId"] != session {
        return Err("资产库任务标记不匹配".into());
    }
    Ok(dir)
}

fn label(path: &str) -> String {
    let name: String = path
        .split('.')
        .next()
        .unwrap_or_default()
        .split('/')
        .next_back()
        .unwrap_or_default()
        .chars()
        .take(42)
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        "Game".into()
    } else {
        name
    }
}

fn check_files(dir: &Path, doc: &Value) -> Af<usize> {
    let mut files = BTreeSet::new();
    for row in doc["assets"].as_array().ok_or("清单缺少资产条目")? {
        if row["status"] == "failed" {
            continue;
        }
        let rel = row["libraryRelative"]
            .as_str()
            .filter(|p| ue_index::relative(p))
            .ok_or("清单包含无效路径")?;
        if !matches!(row["status"].as_str(), Some("preserved" | "exported"))
            || !files.insert(rel.to_lowercase())
        {
            return Err(format!("无效或重复的导出文件 {rel}").into());
        }
        let meta = catalog::checked_child(dir, Path::new(rel))?.metadata()?;
        if !meta.is_file() || meta.len() == 0 || row["bytes"].as_u64() != Some(meta.len()) {
            return Err(format!("导出文件大小不符 {rel}").into());
        }
    }
    Ok(files.len())
}

// FBX exports can contain a new timestamp on every run. Compare the previous
// publication with its own receipt, not with freshly encoded FBX bytes.
fn fingerprint(dir: &Path, doc: &Value) -> Af<String> {
    let mut files = Vec::new();
    for row in doc["assets"].as_array().ok_or("清单缺少资产条目")? {
        if row["status"] == "failed" {
            continue;
        }
        let rel = Path::new(string(row, "libraryRelative")?);
        let path = catalog::checked_child(dir, rel)?;
        files.push((rel.to_owned(), catalog::hash_file(&path)?));
        if row["status"] == "preserved" {
            for ext in ["uexp", "ubulk", "uptnl", "m.ubulk"] {
                let sidecar = rel.with_extension(ext);
                if dir.join(&sidecar).try_exists()? {
                    let path = catalog::checked_child(dir, &sidecar)?;
                    files.push((sidecar, catalog::hash_file(&path)?));
                }
            }
        }
    }
    Ok(catalog::digest(&serde_json::to_vec(&files)?))
}

fn matches_receipt(dir: &Path, doc: &Value, count: usize) -> Af<bool> {
    let receipt = catalog::checked_child(dir, Path::new(".assetforge/publication.json"))?;
    let record = bridge::read_json(&receipt)?;
    Ok(ue_index::read_manifest(dir)? == *doc
        && check_files(dir, doc)? == count
        && record["sha256"] == fingerprint(dir, doc)?)
}

// Only discard a newly created, positively identified, unpublished staging tree.
// Never remove an existing batch or follow a junction in the staging path.
fn discard(root: &Path, id: &str, session: &str) -> Af<()> {
    if !bridge::valid_id(id) {
        return Err("无效任务编号".into());
    }
    let stage = verify_stage(root, id, session)?;
    if stage != root.join(".assetforge").join(id) {
        return Err("临时目录已移动".into());
    }
    fs::remove_dir_all(stage)?;
    Ok(())
}

fn publish(db: &mut Connection, job: &Job, root: &Path, reply: &Value) -> Af<Value> {
    let session = string(&job.input, "sessionId")?;
    let dir = verify_stage(root, &job.id, session)?;
    let payload = catalog::checked_child(&dir, Path::new("payload"))?;
    let doc = ue_index::read_manifest(&payload)?;
    if doc["schemaVersion"] != "3"
        || doc["engineVersion"] != job.input["engineVersion"]
        || doc["mode"] != job.input["mode"]
        || selection(&doc)? != selection(&job.input)?
        || doc["assets"].as_array().map(Vec::len) != reply["total"].as_u64().map(|x| x as usize)
    {
        return Err("提取清单和本次任务不匹配".into());
    }
    let count = check_files(&payload, &doc)?;
    if count == 0 {
        return Err("没有可入库的文件，请检查 UE 导出日志".into());
    }
    let project = bridge::registered(db, &job.project)?;
    let game = project.file_stem().unwrap_or_default().to_string_lossy();
    let base = subdir(root, "UE")?;
    let project_dir = subdir(&base, &format!("{}-{}", label(&game), &job.project[..8]))?;
    let source = doc["sourcePaths"][0]
        .as_str()
        .or_else(|| doc["assetPaths"][0].as_str())
        .unwrap_or("Game");
    let hash = catalog::digest(&serde_json::to_vec(&doc)?);
    let batch = format!("{}-{}", label(source), &hash[..12]);
    let mut destination = project_dir.join(&batch);
    // If a user edited the first copy, a later unmodified replacement can
    // still be reused. Never overwrite or follow a link to an existing batch.
    let mut reused = false;
    if destination.try_exists()? {
        for item in fs::read_dir(&project_dir)? {
            let name = item?.file_name();
            let Some(name) = name.to_str() else { continue };
            if name != batch
                && !name
                    .strip_prefix(&batch)
                    .and_then(|s| s.strip_prefix('-'))
                    .is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                continue;
            }
            if let Ok(candidate) = catalog::checked_child(&project_dir, Path::new(name)) {
                if matches_receipt(&candidate, &doc, count).unwrap_or(false) {
                    destination = candidate;
                    reused = true;
                    break;
                }
            }
        }
    }
    if !reused {
        if destination.try_exists()? {
            destination = project_dir.join(format!("{}-{}", batch, &job.id[..8]));
        }
        if destination.try_exists()? {
            return Err("同名文件夹已存在，已保留原文件".into());
        }
        for row in doc["assets"].as_array().into_iter().flatten() {
            if row["format"] == "tga" && row["status"] == "exported" {
                let file = catalog::checked_child(
                    &payload,
                    Path::new(row["libraryRelative"].as_str().ok_or("贴图路径无效")?),
                )?;
                // The original stays usable even when the preview cache cannot be built.
                let _ = crate::preview::build_proxy(&file);
            }
        }
        let checksum = fingerprint(&payload, &doc)?;
        let dir = subdir(&payload, ".assetforge")?;
        let mut receipt = fs::File::create_new(dir.join("publication.json"))?;
        serde_json::to_writer(&mut receipt, &json!({"sha256":checksum}))?;
        receipt.sync_all()?;
        drop(receipt);
        fs::rename(&payload, &destination)?;
    }
    let relative = destination
        .strip_prefix(root)?
        .to_string_lossy()
        .replace('\\', "/");
    let mut counts = std::collections::BTreeMap::new();
    for row in doc["assets"].as_array().into_iter().flatten() {
        if row["status"] != "failed" {
            let kind = ue_index::class_kind(row["ueClass"].as_str().unwrap_or_default());
            *counts.entry(kind).or_insert(0usize) += 1;
        }
    }
    let mut result = json!({"folder":relative,"total":count,"reused":reused,"counts":counts});
    for k in [
        "directExports",
        "preservedPackages",
        "failed",
        "warnings",
        "selected",
    ] {
        result[k] = reply[k].clone();
    }
    let issues: Vec<_> = doc["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let reason = row["error"].as_str().or_else(|| row["warning"].as_str())?;
            Some(format!(
                "{} · {}",
                row["assetPath"].as_str().unwrap_or("?"),
                reason
            ))
        })
        .take(5)
        .collect();
    result["issues"] = json!(issues);
    let _ = discard(root, &job.id, session);
    // Record publication before scanning. If the app exits now, the next startup
    // resumes indexing only. No UE command is submitted a second time.
    update(db, &job.id, "indexing", &result)?;
    Ok(result)
}

struct Job {
    id: String,
    project: String,
    library: String,
    state: String,
    input: Value,
    result: Value,
    created: i64,
}

fn update(db: &Connection, id: &str, state: &str, result: &Value) -> Af<()> {
    db.execute("UPDATE extractions SET state=?,result=?,seen=CASE WHEN state=? THEN seen ELSE 0 END WHERE id=?",
        params![state,result.to_string(),state,id])?;
    Ok(())
}

fn advance(db: &mut Connection, job: &Job) -> Af<()> {
    let id = &job.id;
    let session = string(&job.input, "sessionId")?;
    if !bridge::valid_id(id) || !bridge::valid_id(&job.project) || !bridge::valid_id(session) {
        return Err("提取任务标识无效".into());
    }
    let root = catalog::library_root(db, &job.library)?;
    if job.state == "queued" {
        let editor = Editor::open(db, &job.project)?;
        if editor.status.session_id != session {
            return Err("编辑器已重启，请重试".into());
        }
        let mut cmd = selection(&job.input)?;
        cmd["operation"] = json!("export_batch");
        cmd["outputRoot"] = json!(stage(&root, id, session)?);
        update(db, id, "running", &json!({"started":now()}))?;
        if let Err(e) = editor.submit(id, cmd) {
            let _ = discard(&root, id, session);
            return Err(e);
        }
        return Ok(());
    }
    let result = if job.state == "indexing" {
        job.result.clone()
    } else {
        let project = bridge::registered(db, &job.project)?;
        let queue = bridge::bridge_root(&project)?;
        let Some(reply) = bridge::response(
            &queue,
            id,
            session,
            "export_batch",
            string(&job.input, "engineVersion")?,
        )?
        else {
            let mut heartbeat = 0;
            if let Ok(current) = bridge::read_json(&queue.join("status.json")) {
                heartbeat = current["unixTime"].as_i64().unwrap_or_default().min(now());
                if current["sessionId"] != session || current["online"] == false {
                    return Err("编辑器已关闭或切换，提取未完成。请重试。".into());
                }
            }
            let out = catalog::checked_child(&queue, Path::new("outbox"))?;
            let mut progress = job.result.clone();
            if let Ok(p) = bridge::read_json(&out.join(format!("{id}.progress"))) {
                for k in ["done", "total", "current"] {
                    progress[k] = p[k].clone();
                }
            }
            if progress != job.result {
                progress["advanced"] = json!(now());
                update(db, id, "running", &progress)?;
            }
            let since = job.result["started"].as_i64().unwrap_or(job.created);
            let latest = progress["advanced"]
                .as_i64()
                .unwrap_or(since)
                .max(heartbeat);
            if now() - latest > 300 {
                // Do not discard an editor's working directory while it may still
                // be inside a long exporter. Stop at the next tick if it recovers.
                let _ = fs::File::create_new(out.join(format!("{id}.cancel")));
                return Err(
                    "编辑器已超过 5 分钟没有响应，已停止等待。请确认 UE 恢复后重试。".into(),
                );
            }
            if now() - since > 180 && !queue.join(format!("inbox/{id}.json.processing")).exists() {
                return Err("编辑器未接收请求，请退出播放模式后重试".into());
            }
            return Ok(());
        };
        if reply["cancelled"] == true {
            let _ = discard(&root, id, session);
            return update(db, id, "cancelled", &json!({}));
        }
        if reply["ok"] != true && reply["total"].as_u64().is_none() {
            let _ = discard(&root, id, session);
            return Err(reply["error"]
                .as_str()
                .unwrap_or("UE 提取失败")
                .to_owned()
                .into());
        }
        publish(db, job, &root, &reply)?
    };
    let scan = catalog::scan_batch(db, &root, string(&result, "folder")?)?;
    let mut result = result;
    result["visible"] = scan["count"].clone();
    result["attachedTextures"] = scan["attachedTextures"].clone();
    let partial =
        result["failed"].as_u64().unwrap_or(0) > 0 || result["warnings"].as_u64().unwrap_or(0) > 0;
    update(
        db,
        id,
        if partial { "partial" } else { "succeeded" },
        &result,
    )
}

// The desktop advances one job at a time, even across multiple projects.
// The UE tick can stay responsive and the next request cannot expire in a backlog.
pub fn sync(db: &mut Connection) -> Af<Value> {
    let Ok(_guard) = SYNC.try_lock() else {
        return Ok(Value::Null);
    };
    let next=db.query_row("SELECT id,project,library,state,selection,result,created FROM extractions
        WHERE state IN ('queued','running','indexing') ORDER BY (state='queued'),created,rowid LIMIT 1",[],|r|{
        Ok(Job{id:r.get(0)?,project:r.get(1)?,library:r.get(2)?,state:r.get(3)?,
            input:serde_json::from_str(&r.get::<_,String>(4)?).unwrap_or_default(),
            result:serde_json::from_str(&r.get::<_,String>(5)?).unwrap_or_default(),created:r.get(6)?})
    }).optional()?;
    if let Some(job) = next {
        if let Err(e) = advance(db, &job) {
            update(db, &job.id, "failed", &json!({"error":e.to_string()}))?;
        }
    }
    let event=db.query_row("SELECT id,state,library,result FROM extractions WHERE seen=0 AND state!='indexing' ORDER BY created,rowid LIMIT 1",[],|r|{
        Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?))
    }).optional()?;
    if let Some((id, state, library, data)) = event {
        db.execute(
            "UPDATE extractions SET seen=1 WHERE id=? AND state=?",
            [&id, &state],
        )?;
        return Ok(
            json!({"state":state,"id":id,"libraryId":library,"result":serde_json::from_str::<Value>(&data)?}),
        );
    }
    Ok(Value::Null)
}
