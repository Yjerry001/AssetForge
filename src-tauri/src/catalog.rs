use crate::{now, Af};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

pub fn open(path: &Path) -> Af<Connection> {
    let db = Connection::open(path)?;
    let timeout = Duration::from_secs(8);
    db.busy_timeout(timeout)?;
    // Concurrent first opens can both hold read locks. SQLite may return BUSY
    // immediately when upgrading to WAL, bypassing the normal busy handler.
    let started = Instant::now();
    let mut delay = Duration::from_millis(5);
    while let Err(err) = db.execute_batch("PRAGMA journal_mode=WAL;") {
        if err.sqlite_error_code() != Some(rusqlite::ErrorCode::DatabaseBusy)
            || started.elapsed() >= timeout
        {
            return Err(err.into());
        }
        std::thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_millis(100));
    }
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE IF NOT EXISTS libraries (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, root TEXT NOT NULL UNIQUE, scanned INTEGER DEFAULT 0);
         CREATE TABLE IF NOT EXISTS assets (
            id TEXT PRIMARY KEY, library TEXT NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
            relative TEXT NOT NULL, name TEXT NOT NULL, format TEXT NOT NULL, kind TEXT NOT NULL,
            bytes INTEGER NOT NULL, modified INTEGER NOT NULL, hash TEXT, generation TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS ix_assets ON assets(library, relative);
         CREATE TABLE IF NOT EXISTS thumbnails (
            asset TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
            modified INTEGER NOT NULL, bytes INTEGER NOT NULL, sidecars INTEGER NOT NULL,
            url TEXT NOT NULL, created INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS projects (
            id TEXT PRIMARY KEY, file TEXT NOT NULL UNIQUE, engine TEXT NOT NULL, connected INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS plans (
            id TEXT PRIMARY KEY, project TEXT NOT NULL REFERENCES projects(id), op TEXT NOT NULL,
            state TEXT NOT NULL, created INTEGER NOT NULL, client TEXT NOT NULL, body TEXT NOT NULL, result TEXT);
         CREATE INDEX IF NOT EXISTS ix_plans ON plans(created DESC);
         CREATE TABLE IF NOT EXISTS imports (
            project TEXT NOT NULL, asset TEXT NOT NULL, fingerprint TEXT NOT NULL,
            engine TEXT NOT NULL, destination TEXT NOT NULL, sha256 TEXT NOT NULL,
            objects TEXT NOT NULL, request TEXT NOT NULL, created INTEGER NOT NULL,
            PRIMARY KEY(project, asset, fingerprint));
         CREATE INDEX IF NOT EXISTS ix_imports_key ON imports(project,fingerprint);
         CREATE TABLE IF NOT EXISTS ue_objects (
            project TEXT NOT NULL, path TEXT NOT NULL, kind TEXT NOT NULL, PRIMARY KEY(project,path));"
    )?;
    Ok(db)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut value = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(value, "{b:02x}").unwrap();
    }
    value
}

pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn path_id(path: &Path) -> String {
    let key = path.to_string_lossy().replace('\\', "/");
    let key = if cfg!(windows) {
        key.to_lowercase()
    } else {
        key
    };
    digest(key.as_bytes())[..32].to_string()
}

pub fn linked(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.is_symlink()
}

pub fn directory(path: &Path) -> Af<PathBuf> {
    let root = dunce::canonicalize(path)?;
    if !root.is_dir() || root.parent().is_none() || !root.is_absolute() {
        return Err("请选一个具体的资产文件夹，不能把整个磁盘或共享卷添加为库".into());
    }
    Ok(root)
}

// Resolve only known files below the registered root. Reject junctions as well as symlinks.
pub fn checked_child(root: &Path, relative: &Path) -> Af<PathBuf> {
    let mut cursor = root.to_owned();
    if dunce::canonicalize(root)? != root {
        return Err("根目录已变更，请重新选择".into());
    }
    for part in relative.components() {
        let std::path::Component::Normal(part) = part else {
            return Err("路径超出已授权目录".into());
        };
        cursor.push(part);
        if linked(&fs::symlink_metadata(&cursor)?) {
            return Err("禁止通过链接访问库外文件".into());
        }
    }
    let full = dunce::canonicalize(&cursor)?;
    if !full.starts_with(root) || full == root {
        return Err("路径超出已授权目录".into());
    }
    Ok(full)
}

fn classify(format: &str) -> Option<&'static str> {
    Some(match format {
        "GLB" | "GLTF" | "FBX" | "OBJ" => "static_mesh",
        "PNG" | "JPG" | "JPEG" | "TGA" | "EXR" | "HDR" => "texture",
        "MAT" | "MATERIAL" => "material",
        "UASSET" | "UMAP" => "unreal",
        _ => return None,
    })
}

pub fn library_root(db: &Connection, id: &str) -> Af<PathBuf> {
    let stored: String = db
        .query_row("SELECT root FROM libraries WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .optional()?
        .ok_or("资产库不存在")?;
    let path = directory(Path::new(&stored))?;
    if path_id(&path) != id {
        return Err("资产库位置已改变，请重新选择".into());
    }
    Ok(path)
}

pub fn libraries(db: &Connection, desktop: bool) -> Af<Value> {
    let mut query = db.prepare(
        "SELECT l.id,l.name,l.root,l.scanned,count(a.id),coalesce(sum(a.bytes),0)
         FROM libraries l LEFT JOIN assets a ON l.id=a.library GROUP BY l.id ORDER BY l.scanned DESC,l.name")?;
    let rows = query.query_map([], |r| {
        let mut item = json!({"id":r.get::<_,String>(0)?, "name":r.get::<_,String>(1)?,
            "scannedAt":r.get::<_,i64>(3)?, "count":r.get::<_,i64>(4)?, "bytes":r.get::<_,i64>(5)?, "kind":"local"});
        if desktop {item["path"] = json!(r.get::<_,String>(2)?);}
        Ok(item)
    })?;
    Ok(Value::Array(rows.collect::<Result<Vec<_>, _>>()?))
}

pub(crate) fn stamp(m: &fs::Metadata) -> Af<i64> {
    Ok(m.modified()?
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .try_into()?)
}

pub fn scan(db: &mut Connection, root: &Path) -> Af<Value> {
    let root = directory(root)?;
    let id = path_id(&root);
    let name = root
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or("文件夹名称无效")?;
    let generation = uuid::Uuid::new_v4().simple().to_string();
    // Stage metadata in a connection-local table. A slow library scan should not lock out AI clients.
    db.execute_batch(
        "DROP TABLE IF EXISTS temp.scan;
        CREATE TEMP TABLE scan AS SELECT * FROM assets WHERE 0;",
    )?;
    let mut dirs = vec![root.clone()];
    let mut skipped = 0;
    let mut count = 0;
    {
        let mut stage = db.prepare("INSERT INTO temp.scan VALUES (?,?,?,?,?,?,?,?,NULL,?)")?;
        while let Some(dir) = dirs.pop() {
            let entries = fs::read_dir(&dir)
                .map_err(|e| format!("读取 {} 失败，保留上次索引。{e}", dir.display()))?;
            for entry in entries {
                let entry = entry?;
                let path = entry.path();
                let metadata = entry.metadata()?;
                if linked(&metadata) {
                    skipped += 1;
                    continue;
                }
                if metadata.is_dir() {
                    if !matches!(
                        entry.file_name().to_string_lossy().to_lowercase().as_str(),
                        ".assetforge"
                            | ".git"
                            | "node_modules"
                            | "target"
                            | "dist"
                            | "intermediate"
                            | "saved"
                            | "binaries"
                    ) {
                        dirs.push(path);
                    }
                    continue;
                }
                if !metadata.is_file() {
                    continue;
                }
                let format = path
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_uppercase();
                let Some(kind) = classify(&format) else {
                    continue;
                };
                let rel = path
                    .strip_prefix(&root)?
                    .to_str()
                    .ok_or("无法解码文件路径")?
                    .replace('\\', "/");
                let asset_id = digest(format!("{id}/{rel}").as_bytes());
                stage.execute(params![
                    &asset_id[..32],
                    id,
                    rel,
                    path.file_stem().unwrap_or_default().to_string_lossy(),
                    format,
                    kind,
                    metadata.len(),
                    stamp(&metadata)?,
                    generation
                ])?;
                count += 1;
            }
        }
    }
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO libraries(id,name,root,scanned) VALUES (?,?,?,?) ON CONFLICT(id)
                DO UPDATE SET scanned=excluded.scanned",
        params![id, name, root.to_string_lossy(), now()],
    )?;
    tx.execute_batch("INSERT INTO assets SELECT * FROM temp.scan WHERE true ON CONFLICT(id) DO UPDATE SET
                         hash=CASE WHEN assets.modified=excluded.modified AND assets.bytes=excluded.bytes
                             THEN assets.hash ELSE NULL END,
                         bytes=excluded.bytes,modified=excluded.modified,generation=excluded.generation;
                     DROP TABLE temp.scan;")?;
    tx.execute(
        "DELETE FROM assets WHERE library=? AND generation<>?",
        params![id, generation],
    )?;
    // External material files may change independently of the indexed model.
    tx.execute(
        "DELETE FROM thumbnails WHERE asset IN (
            SELECT a.id FROM assets a JOIN thumbnails t ON a.id=t.asset
            WHERE a.library=? AND (a.modified<>t.modified OR a.bytes<>t.bytes OR t.sidecars=1))",
        [&id],
    )?;
    tx.commit()?;
    Ok(json!({"libraryId":id,"count":count,"skipped":skipped}))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: String,
    pub library_id: String,
    pub relative_path: String,
    pub name: String,
    pub format: String,
    pub kind: String,
    pub size: u64,
    pub modified_at: i64,
    pub content_hash: Option<String>,
}

fn asset_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Asset> {
    Ok(Asset {
        id: r.get(0)?,
        library_id: r.get(1)?,
        relative_path: r.get(2)?,
        name: r.get(3)?,
        format: r.get(4)?,
        kind: r.get(5)?,
        size: r.get(6)?,
        modified_at: r.get::<_, i64>(7)? / 1_000_000,
        content_hash: r.get(8)?,
    })
}

pub fn get(db: &Connection, id: &str) -> Af<Asset> {
    Ok(db
        .query_row("SELECT * FROM assets WHERE id=?", [id], asset_row)
        .optional()?
        .ok_or("请先选择已入库的资产")?)
}

pub fn search(db: &Connection, args: &Value) -> Af<Value> {
    let library = args["libraryId"].as_str().unwrap_or("");
    let query = args["query"].as_str().unwrap_or("").trim();
    let kind = args["kind"].as_str().unwrap_or("");
    let limit = args["limit"].as_u64().unwrap_or(50).clamp(1, 200);
    let offset = args["offset"].as_u64().unwrap_or(0).min(i32::MAX as u64);
    let filter = "FROM assets WHERE (?1='' OR library=?1) AND (?2='' OR kind=?2)
        AND (?3='' OR instr(lower(relative),lower(?3))>0)";
    let total: i64 = db.query_row(
        &format!("SELECT count(*) {filter}"),
        params![library, kind, query],
        |r| r.get(0),
    )?;
    let mut stmt = db.prepare(&format!(
        "SELECT * {filter} ORDER BY relative COLLATE NOCASE,id LIMIT ?4 OFFSET ?5"
    ))?;
    let rows = stmt
        .query_map(params![library, kind, query, limit, offset], asset_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"total":total,"offset":offset,"assets":rows}))
}

pub fn locate(db: &Connection, args: &Value) -> Af<Value> {
    const PAGE: i64 = 60;
    let ids = args["assetIds"]
        .as_array()
        .filter(|items| (1..=32).contains(&items.len()))
        .ok_or("请选择 1 到 32 个资产")?;
    let chosen = ids
        .iter()
        .map(|id| get(db, id.as_str().ok_or("资产 ID 无效")?))
        .collect::<Af<Vec<_>>>()?;
    let first = &chosen[0];
    if chosen.iter().any(|a| a.library_id != first.library_id) {
        return Err("请选择同一资产库的文件".into());
    }
    let rank: i64 = db.query_row(
        "SELECT count(*) FROM assets WHERE library=?1 AND
        (relative COLLATE NOCASE < ?2 OR (relative COLLATE NOCASE = ?2 AND id < ?3))",
        params![first.library_id, first.relative_path, first.id],
        |r| r.get(0),
    )?;
    let mut page = search(
        db,
        &json!({"libraryId":first.library_id,"offset":rank/PAGE*PAGE,"limit":PAGE}),
    )?;
    page["chosen"] = json!(chosen);
    Ok(page)
}

pub fn file(db: &Connection, asset: &Asset) -> Af<PathBuf> {
    let root = library_root(db, &asset.library_id)?;
    let path = checked_child(&root, Path::new(&asset.relative_path))?;
    if !path.is_file() {
        return Err("源文件不可用".into());
    }
    Ok(path)
}

fn hash_file(path: &Path) -> Af<String> {
    let mut f = fs::File::open(path)?;
    let meta = f.metadata()?;
    let mut sha = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    let after = fs::metadata(path)?;
    if meta.len() != after.len() || stamp(&meta)? != stamp(&after)? {
        return Err("文件在计算哈希时发生变化，请重试".into());
    }
    Ok(hex(&sha.finalize()))
}

pub fn inspect(db: &Connection, id: &str) -> Af<Asset> {
    let mut a = get(db, id)?;
    let path = file(db, &a)?;
    let m = fs::metadata(&path)?;
    let hash = hash_file(&path)?;
    let modified = stamp(&m)?;
    db.execute(
        "UPDATE assets SET hash=?,bytes=?,modified=? WHERE id=?",
        params![hash, m.len(), modified, id],
    )?;
    a.size = m.len();
    a.modified_at = modified / 1_000_000;
    a.content_hash = Some(hash);
    Ok(a)
}

pub fn dependencies(db: &Connection, a: &Asset) -> Af<BTreeMap<String, PathBuf>> {
    Ok(model_files(db, a)?.0)
}

pub fn model_files(db: &Connection, a: &Asset) -> Af<(BTreeMap<String, PathBuf>, u64)> {
    use std::io::{BufRead, BufReader};
    let source = file(db, a)?;
    let root = library_root(db, &a.library_id)?;
    let parent = source.parent().ok_or("找不到资产父目录")?;
    let mut refs = BTreeMap::new();
    let mut triangles = 0u64;
    let mut add = |uri: &str, base: &Path| -> Af<PathBuf> {
        if refs.len() >= 256 {
            return Err("外部依赖超过 256 个，请拆分源资产".into());
        }
        let name = percent_encoding::percent_decode_str(uri)
            .decode_utf8()?
            .replace('\\', "/");
        if name.contains(':') || name.starts_with('/') || name.contains('\0') {
            return Err("只支持库内相对引用".into());
        }
        let mut target = base.to_path_buf();
        for part in Path::new(&name).components() {
            match part {
                std::path::Component::Normal(s) => target.push(s),
                std::path::Component::CurDir => (),
                std::path::Component::ParentDir if target != root => {
                    target.pop();
                }
                _ => return Err("引用超出当前资产库".into()),
            }
        }
        let ext = target
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_uppercase();
        if !matches!(
            ext.as_str(),
            "BIN"
                | "MTL"
                | "PNG"
                | "JPEG"
                | "JPG"
                | "WEBP"
                | "KTX2"
                | "BMP"
                | "TGA"
                | "HDR"
                | "EXR"
                | "TIFF"
                | "TIF"
                | "DDS"
        ) {
            return Err(format!("不支持的外部依赖类型 {ext}").into());
        }
        let dep = checked_child(&root, target.strip_prefix(&root)?)
            .map_err(|e| format!("缺少或无法访问依赖 {uri}。{e}"))?;
        if !dep.is_file() {
            return Err(format!("找不到依赖 {uri}").into());
        }
        let relative = dep
            .strip_prefix(&root)?
            .to_string_lossy()
            .replace('\\', "/");
        refs.insert(relative, dep.clone());
        Ok(dep)
    };
    match a.format.as_str() {
        "GLB" | "GLTF" => {
            let mut input = fs::File::open(&source)?;
            let len = if a.format == "GLB" {
                let mut header = [0u8; 20];
                input.read_exact(&mut header)?;
                if &header[..4] != b"glTF" || &header[16..] != b"JSON" {
                    return Err("GLB 文件头无效".into());
                }
                u32::from_le_bytes(header[12..16].try_into()?) as u64
            } else {
                input.metadata()?.len()
            };
            if len > 32 * 1024 * 1024 {
                return Err("glTF JSON 段超过 32 MiB，请先优化模型".into());
            }
            let doc: Value = serde_json::from_reader(BufReader::new(input.take(len)))?;
            // Count primitives without loading or decompressing any geometry buffers.
            for mesh in doc["meshes"].as_array().into_iter().flatten() {
                for primitive in mesh["primitives"].as_array().into_iter().flatten() {
                    let index = primitive["indices"]
                        .as_u64()
                        .or_else(|| primitive["attributes"]["POSITION"].as_u64());
                    if let Some(i) = index {
                        let count = doc["accessors"][i as usize]["count"].as_u64().unwrap_or(0);
                        let faces = match primitive["mode"].as_u64().unwrap_or(4) {
                            4 => count / 3,
                            5 | 6 => count.saturating_sub(2),
                            _ => 0,
                        };
                        triangles = triangles.saturating_add(faces);
                    }
                }
            }
            for key in ["buffers", "images"] {
                for v in doc[key].as_array().into_iter().flatten() {
                    if let Some(uri) = v["uri"].as_str().filter(|s| !s.starts_with("data:")) {
                        add(uri, parent)?;
                    }
                }
            }
        }
        "OBJ" => {
            for line in BufReader::new(fs::File::open(&source)?).lines() {
                let line = line?;
                if let Some(mtl) = line.trim().strip_prefix("mtllib ") {
                    let path = add(mtl.trim(), parent)?;
                    for material in BufReader::new(fs::File::open(&path)?).lines() {
                        let line = material?;
                        let mut words = line.split_whitespace();
                        let op = words.next().unwrap_or_default().to_lowercase();
                        if op.starts_with("map_") || matches!(op.as_str(), "bump" | "disp" | "norm")
                        {
                            let uri = line.trim()[op.len()..].trim();
                            let uri = if uri.starts_with('-') {
                                words.next_back().unwrap_or("")
                            } else {
                                uri
                            };
                            add(uri, path.parent().ok_or("材质文件路径无效")?)?;
                        }
                    }
                }
            }
        }
        // Embedded media is covered by the source digest. Treat sibling textures as conservative
        // dependencies for binary FBX, whose importer can resolve sidecars by filename.
        "FBX" => {
            for item in fs::read_dir(parent)? {
                let item = item?;
                let ext = item
                    .path()
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_uppercase();
                if classify(&ext) == Some("texture") && item.file_type()?.is_file() {
                    add(
                        &item.file_name().to_string_lossy().replace('%', "%25"),
                        parent,
                    )?;
                }
            }
        }
        _ => (),
    }
    Ok((refs, triangles))
}

pub fn dependency_hashes(db: &Connection, a: &Asset) -> Af<Vec<Value>> {
    let mut rows = Vec::new();
    for (name, path) in dependencies(db, a)? {
        rows.push(json!({"relativePath":name,"sha256":hash_file(&path)?}));
    }
    Ok(rows)
}
