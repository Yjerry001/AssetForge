use crate::{bridge, catalog, plans, plans::string, Af};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};

const PROTOCOL: &str = "2025-11-25";
const MAX_FRAME: u64 = 1024 * 1024;

#[derive(Clone, Copy, Default)]
pub struct Access {
    pub plans: bool,
    pub ui: bool,
}
impl From<bool> for Access {
    fn from(plans: bool) -> Self {
        Self { plans, ui: false }
    }
}

pub fn tools(access: impl Into<Access>) -> Vec<Value> {
    let access = access.into();
    let mut tools = Vec::new();
    let mut push =
        |name: &str, description: &str, properties: Value, required: &[&str], read_only: bool| {
            tools.push(json!({"name":name,"description":description,"inputSchema":{
            "type":"object","properties":properties,"required":required,"additionalProperties":false
        },"annotations":{"readOnlyHint":read_only,"destructiveHint":false,"openWorldHint":false}}));
        };
    let id = json!({"type":"string","pattern":"^[a-f0-9]{32}$"});
    let asset = json!({"assetId":id});
    let query = json!({"type":"string","maxLength":200});
    push(
        "list_libraries",
        "List registered asset libraries and counts. No local roots are returned.",
        json!({}),
        &[],
        true,
    );
    push("search_assets","Search visible library assets. Attached texture names return their models. The texture filter lists standalone images.",
       json!({"libraryId":id,"kind":{"type":"string","enum":crate::ue_index::KINDS},"query":query,
         "limit":{"type":"integer","minimum":1,"maximum":200},"offset":{"type":"integer","minimum":0}}),&[],true);
    push(
        "get_asset_manifest",
        "Read indexed metadata, attached texture assets, UE slots and project bindings by asset ID.",
        asset.clone(),
        &["assetId"],
        true,
    );
    push("inspect_asset","Compute the current SHA-256 and inspect supported local sidecar files. Large assets can take time.",
        asset.clone(),&["assetId"],true);
    push(
        "inspect_dependencies",
        "List supported model sidecars within the registered library.",
        asset.clone(),
        &["assetId"],
        true,
    );
    push(
        "check_unreal_import_status",
        "Read successful import bindings, target, engine and saved UE object paths.",
        asset,
        &["assetId"],
        true,
    );
    push(
        "list_unreal_projects",
        "List projects already paired by the local desktop app and their latest heartbeat.",
        json!({}),
        &[],
        true,
    );
    push(
        "list_project_assets",
        "Query the last UE Asset Registry snapshot. Refresh in the desktop app for live changes.",
        json!({"projectId":id,"query":query}),
        &["projectId"],
        true,
    );
    push(
        "get_plan_status",
        "Read the state and results of a plan. Pending plans require desktop confirmation.",
        json!({"planId":id}),
        &["planId"],
        true,
    );
    push(
        "validate_import_plan",
        "Recheck the editor session, source and dependency fingerprints. Does not run the plan.",
        json!({"planId":id}),
        &["planId"],
        true,
    );
    if access.plans {
        let ids = json!({"type":"array","minItems":1,"maxItems":32,"items":id});
        let include_textures = json!({"type":"boolean","default":false,"description":"Include linked TGA files from UE-exported FBX models. Shared files are imported once. 32 files maximum including textures."});
        push("prepare_import_plan","Submit a local review plan to import indexed sources. Target is a /Game folder. Only a person in AssetForge can approve it.",
            json!({"projectId":id,"assetIds":ids,"includeTextures":include_textures,"target":{"type":"string","pattern":"^/Game(/|$)"}}),&["projectId","assetIds","target"],false);
        push("prepare_export_plan","Request review of a UE mesh, texture or SoundWave export. Target is a /Game object path. Never writes directly to a chosen filesystem path.",
            json!({"projectId":id,"target":{"type":"string","pattern":"^/Game/"}}),&["projectId","target"],false);
        push("prepare_content_plugin","Request a version-specific content plugin from indexed sources. Target is a new name such as AF_Props.",
            json!({"projectId":id,"assetIds":ids,"includeTextures":include_textures,"target":{"type":"string","pattern":"^AF_[A-Za-z0-9_]{1,45}$"}}),&["projectId","assetIds","target"],false);
    }
    if access.ui {
        tools.extend(crate::control::tools());
    }
    tools
}

pub(crate) fn check_args(schema: &Value, args: &Value) -> Af<()> {
    let fields = args.as_object().ok_or("参数必须为 JSON 对象")?;
    let allowed = schema["properties"].as_object().ok_or("参数声明异常")?;
    for field in schema["required"].as_array().into_iter().flatten() {
        if !fields.contains_key(field.as_str().unwrap_or_default()) {
            return Err(format!("缺少参数 {field}").into());
        }
    }
    for (key, value) in fields {
        let s = allowed
            .get(key)
            .ok_or_else(|| format!("不允许传入 {key}"))?;
        let ok = match s["type"].as_str() {
            Some("array") => value.as_array().is_some_and(|a| {
                let min = s["minItems"].as_u64().unwrap_or(1) as usize;
                (min..=32).contains(&a.len())
                    && (s["uniqueItems"] != true || (0..a.len()).all(|i| !a[..i].contains(&a[i])))
                    && a.iter().all(|x| x.as_str().is_some_and(bridge::valid_id))
            }),
            Some("string") => value.as_str().is_some_and(|v| {
                if key.ends_with("Id") {
                    return bridge::valid_id(v);
                }
                if s["enum"].is_array() {
                    return s["enum"].as_array().is_some_and(|a| a.contains(value));
                }
                !v.contains('\0') && v.chars().count() <= 200
            }),
            Some("boolean") => value.is_boolean(),
            Some("number") => value.as_f64().is_some_and(|x| {
                x.is_finite()
                    && x >= s["minimum"].as_f64().unwrap_or(f64::MIN)
                    && x <= s["maximum"].as_f64().unwrap_or(f64::MAX)
            }),
            Some("integer") => value.as_u64().is_some_and(|v| {
                if key == "limit" {
                    (1..=200).contains(&v)
                } else {
                    v <= i32::MAX as u64
                }
            }),
            _ => false,
        };
        if !ok {
            return Err(format!("参数 {key} 无效").into());
        }
    }
    Ok(())
}

pub fn call(
    db: &Connection,
    name: &str,
    args: &Value,
    access: impl Into<Access>,
    client: &str,
) -> Af<Value> {
    let access = access.into();
    let spec = tools(access)
        .into_iter()
        .find(|item| item["name"] == name)
        .ok_or("未知工具或当前客户端只有只读权限")?;
    check_args(&spec["inputSchema"], args)?;
    let asset_id = || string(args, "assetId");
    match name {
        "list_libraries" => Ok(json!({"libraries":catalog::libraries(db,false)?})),
        "search_assets" => catalog::search(db, args),
        "get_asset_manifest" => {
            let id = asset_id()?;
            Ok(
                json!({"asset":catalog::get(db,id)?,"textures":catalog::textures(db,id)?,"unreal":crate::ue_index::detail(db,id)?,"bindings":plans::bindings(db,id)?["bindings"]}),
            )
        }
        "inspect_asset" => {
            let asset = catalog::inspect(db, asset_id()?)?;
            Ok(json!({"asset":asset,"dependencies":catalog::dependency_hashes(db,&asset)?}))
        }
        "inspect_dependencies" => {
            let asset = catalog::get(db, asset_id()?)?;
            Ok(
                json!({"assetId":asset.id,"dependencies":catalog::dependencies(db,&asset)?.keys().collect::<Vec<_>>()}),
            )
        }
        "check_unreal_import_status" => plans::bindings(db, asset_id()?),
        "list_unreal_projects" => Ok(json!({"projects":bridge::projects(db,false)?})),
        "list_project_assets" => bridge::objects(
            db,
            string(args, "projectId")?,
            args["query"].as_str().unwrap_or(""),
        ),
        "validate_import_plan" => plans::validate(db, string(args, "planId")?),
        "get_plan_status" => plans::status(db, string(args, "planId")?, false),
        "prepare_import_plan" => plans::prepare(db, "import", args, client),
        "prepare_export_plan" => plans::prepare(db, "export", args, client),
        "prepare_content_plugin" => plans::prepare(db, "content", args, client),
        _ if access.ui => crate::control::call(db, name, args),
        _ => Err("未实现该工具".into()),
    }
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn respond(db: &Connection, access: Access, initialized: &mut bool, msg: Value) -> Option<Value> {
    let id = msg["id"].clone();
    let method = msg["method"].as_str();
    if msg["jsonrpc"] != "2.0"
        || method.is_none()
        || !(id.is_null() || id.is_string() || id.is_number())
    {
        return Some(error(Value::Null, -32600, "Invalid Request"));
    }
    if msg.get("id").is_none() {
        return None;
    }
    let params = &msg["params"];
    let result = match method? {
        "initialize" => {
            let Some(version) = params["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Missing protocolVersion"));
            };
            *initialized = true;
            let version = match version {
                "2024-11-05" | "2025-03-26" | "2025-06-18" | PROTOCOL => version,
                _ => PROTOCOL,
            };
            json!({"protocolVersion":version,"serverInfo":{"name":"assetforge","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"tools":{"listChanged":false}},
                "instructions":"Use asset and project IDs from this index. Review plans must be approved in the desktop app. No file paths or executable code are accepted."})
        }
        "ping" => json!({}),
        _ if !*initialized => return Some(error(id, -32002, "Initialize first")),
        "tools/list" => json!({"tools":tools(access)}),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(error(id, -32602, "Expected a tool name"));
            };
            if !tools(access).iter().any(|s| s["name"] == name) {
                return Some(error(id, -32602, "Unknown or disabled tool"));
            }
            let empty = json!({});
            match call(
                db,
                name,
                params.get("arguments").unwrap_or(&empty),
                access,
                "mcp",
            ) {
                Ok(result) => tool_result(result),
                Err(e) => json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]}),
            }
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn tool_result(mut result: Value) -> Value {
    let image = result
        .as_object_mut()
        .and_then(|map| map.remove("imageUrl"));
    let mut content = vec![json!({"type":"text","text":result.to_string()})];
    if let Some(url) = image.as_ref().and_then(Value::as_str) {
        for format in ["png", "webp", "jpeg"] {
            if let Some(data) = url.strip_prefix(&format!("data:image/{format};base64,")) {
                content
                    .push(json!({"type":"image","data":data,"mimeType":format!("image/{format}")}));
            }
        }
    }
    json!({"isError":false,"content":content,"structuredContent":result})
}

pub fn serve(
    db: &Connection,
    access: impl Into<Access>,
    mut input: impl BufRead,
    mut output: impl Write,
) -> Af<()> {
    let access = access.into();
    let mut initialized = false;
    let mut frame = Vec::new();
    loop {
        frame.clear();
        if input
            .by_ref()
            .take(MAX_FRAME + 1)
            .read_until(b'\n', &mut frame)?
            == 0
        {
            break;
        }
        let answer = if frame.len() as u64 > MAX_FRAME {
            if frame.last() != Some(&b'\n') {
                input.skip_until(b'\n')?;
            }
            Some(error(Value::Null, -32600, "Message too large"))
        } else {
            match serde_json::from_slice(&frame) {
                Ok(msg) => respond(db, access, &mut initialized, msg),
                Err(_) => Some(error(Value::Null, -32700, "Parse error")),
            }
        };
        if let Some(reply) = answer {
            serde_json::to_writer(&mut output, &reply)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

pub fn run(access: Access) -> Af<()> {
    let db = catalog::open(&crate::database_path()?)?;
    serve(&db, access, io::stdin().lock(), io::stdout().lock())
}

pub fn once(access: Access, name: &str, raw: &str) -> Af<()> {
    if raw.len() > MAX_FRAME as usize {
        return Err("参数过长".into());
    }
    let args: Value = serde_json::from_str(raw)?;
    let db = catalog::open(&crate::database_path()?)?;
    let result = if name == "tools" {
        json!({"tools":tools(access)})
    } else {
        call(&db, name, &args, access, "mcp")?
    };
    writeln!(io::stdout().lock(), "{result}")?;
    Ok(())
}
