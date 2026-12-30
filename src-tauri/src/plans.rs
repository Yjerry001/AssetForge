use crate::{
    bridge::{self, fresh_id, Editor},
    catalog::{self, digest},
    now, Af,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

const PROFILE: &str = "AssetTools/2:engine-defaults,save=true,replace=false";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Source {
    asset_id: String,
    name: String,
    library_id: String,
    size: u64,
    sha256: String,
    fingerprint: String,
    dependencies: Vec<Value>,
    existing: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    id: String,
    operation: String,
    project_id: String,
    project_name: String,
    engine_version: String,
    session_id: String,
    target: String,
    items: Vec<Source>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    linked_texture_ids: Vec<String>,
    created_at: i64,
    client: String,
}

pub fn string<'a>(v: &'a Value, name: &str) -> Af<&'a str> {
    v[name]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 512)
        .ok_or_else(|| format!("缺少有效参数 {name}").into())
}

pub(crate) fn valid_folder(path: &str) -> bool {
    if path == "/Game" {
        return true;
    }
    path.len() <= 160
        && path.strip_prefix("/Game/").is_some_and(|v| {
            v.split('/').all(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
            })
        })
}

pub(crate) fn valid_target(op: &str, t: &str) -> bool {
    match op {
        "import" => valid_folder(t),
        "export" => {
            let (package, object) = t.split_once('.').unwrap_or((t, ""));
            package != "/Game"
                && valid_folder(package)
                && (!t.contains('.')
                    || (!object.is_empty()
                        && object
                            .chars()
                            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')))
        }
        "content" => {
            t.starts_with("AF_")
                && (4..=48).contains(&t.len())
                && t.bytes().all(|ch| ch == b'_' || ch.is_ascii_alphanumeric())
        }
        _ => false,
    }
}

fn source(db: &Connection, editor: &Editor, op: &str, target: &str, id: &str) -> Af<Source> {
    let asset = catalog::get(db, id)?;
    if !matches!(
        asset.format.as_str(),
        "GLB" | "GLTF" | "FBX" | "OBJ" | "PNG" | "JPG" | "JPEG" | "TGA" | "EXR" | "HDR" | "WAV"
    ) {
        return Err("请用源模型、贴图或 WAV，不能直接跨工程导入 .uasset 和地图".into());
    }
    let asset = catalog::inspect(db, id)?;
    if asset.size == 0 {
        return Err(format!("空文件 {}", asset.name).into());
    }
    let dependencies = catalog::dependency_hashes(db, &asset)?;
    let sha256 = asset.content_hash.ok_or("没有源文件哈希")?;
    let fingerprint = digest(&serde_json::to_vec(&json!([
        PROFILE,
        editor.status.engine_version,
        editor.status.bridge_version,
        editor.id,
        op,
        target,
        asset.format,
        sha256,
        dependencies
    ]))?);
    let existing = if op == "import" {
        db.query_row("SELECT objects FROM imports WHERE project=? AND fingerprint=? ORDER BY created DESC LIMIT 1",
            params![editor.id,fingerprint], |row|row.get::<_,String>(0))
            .optional()?.map(|s|serde_json::from_str(&s)).transpose()?.unwrap_or_default()
    } else {
        vec![]
    };
    Ok(Source {
        asset_id: asset.id,
        library_id: asset.library_id,
        name: asset.relative_path,
        size: asset.size,
        sha256,
        fingerprint,
        dependencies,
        existing,
    })
}

pub fn prepare(db: &Connection, op: &str, args: &Value, client: &str) -> Af<Value> {
    let project = string(args, "projectId")?;
    let target = string(args, "target")?.trim();
    if !valid_target(op, target) {
        return Err("目标格式有误。导入目录以 /Game 开头，导出填写工程对象路径，内容插件名用 AF_ 加英文字母、数字或下划线".into());
    }
    let editor = Editor::open(db, project)?;
    let mut items = vec![];
    let mut linked_texture_ids = vec![];
    if op != "export" {
        let ids = args["assetIds"].as_array().ok_or("需要 assetIds")?;
        if !(1..=32).contains(&ids.len()) {
            return Err("请选择 1 至 32 个源资产".into());
        }
        let mut seen = HashSet::new();
        let mut selected = HashSet::new();
        for id in ids {
            let id = id.as_str().ok_or("资产 ID 无效")?;
            if !selected.insert(id.to_owned()) {
                continue;
            }
            let item = source(db, &editor, op, target, id)?;
            if seen.insert(item.fingerprint.clone()) {
                items.push(item);
            }
        }
        if args["includeTextures"] == true {
            // UE exports sidecar TGAs separately from the FBX. Include only
            // declared files from the reviewed models, never folder neighbors.
            let mut linked = Vec::new();
            for model in &items {
                if model.dependencies.is_empty() {
                    continue;
                }
                for (id, name) in catalog::ue_model_textures(db, &model.asset_id)? {
                    if !selected.insert(id.clone()) {
                        continue;
                    }
                    let expected = model
                        .dependencies
                        .iter()
                        .find(|dep| dep["relativePath"] == name)
                        .ok_or("贴图关联已变化，请重新扫描资产库")?;
                    let texture = source(db, &editor, op, target, &id)?;
                    if expected["sha256"] != texture.sha256 {
                        return Err("贴图在生成计划时已变化，请重试".into());
                    }
                    if seen.insert(texture.fingerprint.clone()) {
                        linked_texture_ids.push(id);
                        linked.push(texture);
                        if items.len() + linked.len() > 32 {
                            return Err(
                                "模型和关联贴图合计超过 32 个文件，请分批导入或取消随附贴图".into(),
                            );
                        }
                    }
                }
            }
            linked.append(&mut items);
            items = linked;
        }
    }
    let id = fresh_id();
    let plan = Plan {
        id: id.clone(),
        project_id: project.to_string(),
        operation: op.to_string(),
        project_name: editor
            .status
            .project_file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        session_id: editor.status.session_id,
        engine_version: editor.status.engine_version,
        created_at: now(),
        client: client.to_string(),
        target: target.to_string(),
        items,
        linked_texture_ids,
    };
    db.execute("INSERT INTO plans (id,project,op,state,created,client,body) VALUES (?,?,?,'pending',?,?,?)",
                params![id,project,op,plan.created_at,client,serde_json::to_string(&plan)?])?;
    status(db, &id, false)
}

fn read(db: &Connection, id: &str) -> Af<Plan> {
    let body: String = db
        .query_row("SELECT body FROM plans WHERE id=?", [id], |r| r.get(0))
        .optional()?
        .ok_or("找不到计划")?;
    let plan: Plan = serde_json::from_str(&body)?;
    if plan.id != id || !bridge::valid_id(id) || !valid_target(&plan.operation, &plan.target) {
        return Err("计划数据异常".into());
    }
    Ok(plan)
}

pub fn status(db: &Connection, id: &str, desktop: bool) -> Af<Value> {
    let (body, state, result): (String, String, Option<String>) = db
        .query_row(
            "SELECT body,state,result FROM plans WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or("找不到计划")?;
    let mut body: Value = serde_json::from_str(&body)?;
    body.as_object_mut()
        .ok_or("计划数据错误")?
        .remove("sessionId");
    body["state"] = json!(state);
    if let Some(raw) = result {
        let mut reply: Value = serde_json::from_str(&raw)?;
        if let Some(data) = reply.as_object_mut() {
            data.remove("sessionId");
            if !desktop {
                data.remove("output");
            }
        }
        body["result"] = reply;
    }
    Ok(body)
}

pub fn recent(db: &Connection) -> Af<Value> {
    let mut s=db.prepare("SELECT id FROM plans ORDER BY CASE WHEN state IN ('pending','running','unknown') THEN 0 ELSE 1 END, created DESC,rowid DESC LIMIT 60")?;
    let ids = s
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut list = vec![];
    for id in ids {
        list.push(status(db, &id, true)?);
    }
    Ok(Value::Array(list))
}

pub fn bindings(db: &Connection, id: &str) -> Af<Value> {
    let mut stmt = db.prepare(
        "SELECT project,engine,destination,sha256,objects,created,request FROM imports
        WHERE asset=? ORDER BY created DESC LIMIT 50",
    )?;
    let rows=stmt.query_map([id],|r|Ok(json!({"projectId":r.get::<_,String>(0)?,
        "engineVersion":r.get::<_,String>(1)?,"destination":r.get::<_,String>(2)?,
        "sha256":r.get::<_,String>(3)?,"objectPaths":serde_json::from_str::<Vec<String>>(&r.get::<_,String>(4)?).unwrap_or_default(),
        "createdAt":r.get::<_,i64>(5)?,"planId":r.get::<_,String>(6)?})))?.collect::<Result<Vec<_>,_>>()?;
    Ok(json!({"assetId":id,"bindings":rows}))
}

fn recheck(db: &Connection, p: &Plan) -> Af<(Editor, Value)> {
    let editor = Editor::open(db, &p.project_id)?;
    if p.session_id != editor.status.session_id || p.engine_version != editor.status.engine_version
    {
        return Err("目标工程或会话已变更，请重新生成计划".into());
    }
    let mut command = json!({"operation":p.operation});
    match p.operation.as_str() {
        "import" | "content" => {
            let mut inputs = vec![];
            for item in &p.items {
                let fresh = source(db, &editor, &p.operation, &p.target, &item.asset_id)?;
                if *item != fresh {
                    return Err(format!(
                        "{} 的内容、依赖或导入记录有变化，请重新生成计划",
                        item.name
                    )
                    .into());
                }
                let path = catalog::file(db, &catalog::get(db, &item.asset_id)?)?;
                inputs.push(json!({"source":path.to_string_lossy().replace('\\',"/"),
                    "sha256":fresh.sha256,"existing":fresh.existing}));
            }
            command["items"] = json!(inputs);
            if p.operation == "content" {
                command["pluginName"] = json!(p.target);
            } else {
                command["destinationPath"] = json!(p.target);
            }
        }
        "export" => command["assetPath"] = json!(p.target),
        _ => return Err("不支持该操作".into()),
    }
    Ok((editor, command))
}

pub fn validate(db: &Connection, id: &str) -> Af<Value> {
    if status(db, id, false)?["state"] != "pending" {
        return Err("计划已处理".into());
    }
    recheck(db, &read(db, id)?)?;
    Ok(json!({"planId":id,"valid":true,"requiresUserConfirmation":true}))
}

pub fn cancel(db: &Connection, id: &str) -> Af<Value> {
    if db.execute(
        "UPDATE plans SET state='cancelled' WHERE id=? AND state='pending'",
        [id],
    )? != 1
    {
        return Err("只能取消待确认的计划".into());
    }
    status(db, id, true)
}

pub fn output_path(db: &Connection, id: &str) -> Af<PathBuf> {
    let p = read(db, id)?;
    let row = status(db, id, true)?;
    if row["state"] != "succeeded" {
        return Err("任务尚未成功".into());
    }
    let root = bridge::bridge_root(&bridge::registered(db, &p.project_id)?)?;
    validate_output(&root, &p, &row["result"])
}

fn validate_output(root: &Path, p: &Plan, reply: &Value) -> Af<PathBuf> {
    let out = Path::new(string(reply, "output")?);
    let expected = if p.operation == "export" {
        let name = out.file_name().ok_or("导出文件名无效")?;
        if !matches!(
            out.extension().and_then(|s| s.to_str()),
            Some("tga" | "fbx" | "wav")
        ) {
            return Err("导出格式无效".into());
        }
        Path::new("exports").join(&p.id).join(name)
    } else if p.operation == "content" {
        Path::new("content")
            .join(format!("UE{}", p.engine_version))
            .join(&p.target)
    } else {
        return Err("该任务没有外部文件".into());
    };
    let safe = catalog::checked_child(root, &expected)?;
    if catalog::path_id(out) != catalog::path_id(&safe) {
        return Err("响应路径与预期不符".into());
    }
    if p.operation == "export" {
        if !safe.is_file() || safe.metadata()?.len() == 0 {
            return Err("未找到有效的导出文件".into());
        }
    } else {
        catalog::checked_child(&safe, Path::new(&format!("{}.uplugin", p.target)))?;
        catalog::checked_child(&safe, Path::new("AssetForgeManifest.json"))?;
    }
    Ok(safe)
}

fn finish(db: &mut Connection, root: &Path, p: &Plan, response: Value) -> Af<Value> {
    let mut complete = 0;
    if response["ok"] == true && matches!(p.operation.as_str(), "export" | "content") {
        validate_output(root, p, &response)?;
    }
    let tx = db.transaction()?;
    if let Some(rows) = response["results"].as_array() {
        if rows.len() != p.items.len() {
            return Err("回执文件数量与计划不符".into());
        }
        for (item, row) in p.items.iter().zip(rows) {
            if row["sha256"] != item.sha256 {
                return Err("回执文件哈希与计划不符".into());
            }
            if row["status"] == "failed" {
                continue;
            }
            if row["status"] != "imported" && row["status"] != "skipped" {
                return Err("未知的导入结果".into());
            }
            let paths: Vec<String> = serde_json::from_value(row["objectPaths"].clone())?;
            let (prefix, base) = if p.operation == "content" {
                (
                    format!("/{}/Shared/", p.target),
                    root.join("content")
                        .join(format!("UE{}", p.engine_version))
                        .join(&p.target)
                        .join("Content"),
                )
            } else {
                (
                    format!("{}/", p.target),
                    root.parent()
                        .and_then(Path::parent)
                        .ok_or("找不到工程")?
                        .join("Content"),
                )
            };
            if paths.is_empty() {
                return Err("编辑器没有返回对象路径".into());
            }
            for path in &paths {
                let package = path.split_once('.').ok_or("无效的对象路径")?.0;
                let relative = package
                    .trim_start_matches('/')
                    .split_once('/')
                    .ok_or("无效的包路径")?
                    .1;
                if !path.starts_with(&prefix)
                    || !catalog::checked_child(
                        &base,
                        &Path::new(relative).with_extension("uasset"),
                    )?
                    .is_file()
                {
                    return Err("磁盘上找不到对应的 .uasset 文件".into());
                }
            }
            if p.operation == "import" {
                tx.execute(
                    "INSERT OR REPLACE INTO imports
                    (project,asset,fingerprint,engine,destination,sha256,objects,request,created)
                    VALUES (?,?,?,?,?,?,?,?,?)",
                    params![
                        p.project_id,
                        item.asset_id,
                        item.fingerprint,
                        p.engine_version,
                        p.target,
                        item.sha256,
                        serde_json::to_string(&paths)?,
                        p.id,
                        now()
                    ],
                )?;
            }
            complete += 1;
        }
    }
    let state = if response["ok"] == true && complete == p.items.len() {
        "succeeded"
    } else if complete > 0 {
        "partial"
    } else {
        "failed"
    };
    tx.execute(
        "UPDATE plans SET state=?,result=? WHERE id=? AND state IN ('running','unknown')",
        params![state, serde_json::to_string(&response)?, p.id],
    )?;
    tx.commit()?;
    status(db, &p.id, true)
}

fn record_error(db: &Connection, id: &str, state: &str, error: &str) -> Af<Value> {
    db.execute(
        "UPDATE plans SET state=?,result=? WHERE id=? AND state='running'",
        params![state, json!({"ok":false,"error":error}).to_string(), id],
    )?;
    status(db, id, true)
}

// This entry point is reserved for the native desktop confirmation flow, never MCP.
pub fn execute(db: &mut Connection, id: &str) -> Af<Value> {
    let p = read(db, id)?;
    if db.execute(
        "UPDATE plans SET state='running' WHERE id=? AND state='pending'
        AND NOT EXISTS (SELECT 1 FROM plans WHERE project=? AND state='running')",
        params![id, p.project_id],
    )? != 1
    {
        return Err("任务已处理，或该工程仍有运行中的任务".into());
    }
    let editor = match recheck(db, &p).and_then(|(editor, cmd)| {
        editor.submit(id, cmd)?;
        Ok(editor)
    }) {
        Ok(editor) => editor,
        Err(e) => return record_error(db, id, "failed", &e.to_string()),
    };
    match editor.wait(id, &p.operation, 180) {
        Ok(Some(reply)) => match finish(db, &editor.root, &p, reply) {
            Ok(value) => Ok(value),
            Err(e) => record_error(
                db,
                id,
                "unknown",
                &format!("无法核验回执，请先检查 UE 工程。{e}"),
            ),
        },
        Ok(None) => record_error(db, id, "unknown", "等待 UE 超时。请查询回执，避免重复提交"),
        Err(e) => record_error(db, id, "unknown", &e.to_string()),
    }
}

// Never resubmit writes on timeout or restart. Only reconcile their original receipts.
pub fn reconcile(db: &mut Connection, id: &str) -> Af<Value> {
    let p = read(db, id)?;
    let row = status(db, id, true)?;
    if row["state"] != "running" && row["state"] != "unknown" {
        return Ok(row);
    }
    let file = bridge::registered(db, &p.project_id)?;
    let root = bridge::bridge_root(&file)?;
    if let Some(reply) =
        bridge::response(&root, id, &p.session_id, &p.operation, &p.engine_version)?
    {
        return finish(db, &root, &p, reply);
    }
    if Editor::from_file(&file).is_ok_and(|ed| ed.status.session_id != p.session_id) {
        return record_error(
            db,
            id,
            "unknown",
            "原编辑器会话已结束，没有有效回执。请核对工程后再生成计划",
        );
    }
    Ok(row)
}
