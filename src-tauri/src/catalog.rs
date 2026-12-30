use crate::{bridge::fresh_id, now, ue_index, Af};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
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
         CREATE INDEX IF NOT EXISTS ix_asset_paths ON assets(library,relative COLLATE NOCASE);
         CREATE TABLE IF NOT EXISTS asset_identity (
            id TEXT PRIMARY KEY,
            library TEXT NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
            relative TEXT NOT NULL,
            format TEXT NOT NULL,
            kind TEXT NOT NULL,
            bytes INTEGER NOT NULL,
            hash TEXT,
            deleted INTEGER NOT NULL DEFAULT 0,
            created INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS ix_asset_identity_path ON asset_identity(library,relative COLLATE NOCASE);
         CREATE INDEX IF NOT EXISTS ix_asset_identity_signature ON asset_identity(library,format,bytes,hash);
         CREATE TABLE IF NOT EXISTS ue_metadata (
            asset TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE, class TEXT NOT NULL,
            path TEXT NOT NULL, engine TEXT NOT NULL, detail TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS model_textures (
            model TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
            texture TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
            PRIMARY KEY(model,texture));
         CREATE INDEX IF NOT EXISTS ix_texture_owners ON model_textures(texture,model);
         CREATE VIEW IF NOT EXISTS asset_details AS
            SELECT a.*,m.class AS ue_class,m.path AS ue_path,m.engine AS ue_engine,
                   (SELECT count(*) FROM model_textures t WHERE t.model=a.id) AS texture_count
            FROM assets a LEFT JOIN ue_metadata m ON m.asset=a.id;
         CREATE VIEW IF NOT EXISTS library_entries AS
            SELECT * FROM asset_details a WHERE a.kind<>'texture' OR NOT EXISTS
                (SELECT 1 FROM model_textures r WHERE r.texture=a.id);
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
    db.execute_batch(
        "INSERT OR IGNORE INTO asset_identity
         (id,library,relative,format,kind,bytes,hash,deleted,created)
         SELECT id,library,relative,format,kind,bytes,hash,0,0 FROM assets",
    )?;
    // Existing UE exports already carry exact batch-relative references. Upgrade
    // their index once without reopening the models or changing library files.
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 0 {
        db.execute_batch(
            "BEGIN IMMEDIATE;
            INSERT OR IGNORE INTO model_textures(model,texture)
            SELECT a.id,t.id FROM assets a JOIN ue_metadata m ON m.asset=a.id
            JOIN json_each(m.detail,'$.textures') ref
            JOIN assets t ON t.library=a.library AND t.relative=ref.value COLLATE NOCASE
            WHERE a.kind IN ('static_mesh','skeletal_mesh') AND t.kind='texture';
            PRAGMA user_version=1; COMMIT;",
        )?;
    }
    crate::extraction::init(&db)?;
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
        "PNG" | "JPG" | "JPEG" | "TGA" | "EXR" | "HDR" | "WEBP" | "BMP" => "texture",
        "WAV" | "OGG" | "MP3" | "FLAC" | "AIFF" => "audio",
        "MAT" | "MATERIAL" => "material",
        "UASSET" => "unreal",
        "UMAP" => "level",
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
        "SELECT l.id,l.name,l.root,l.scanned,count(a.id),coalesce(sum(a.bytes),0),
            sum(CASE WHEN a.kind='texture' AND EXISTS (SELECT 1 FROM model_textures t WHERE t.texture=a.id) THEN 1 ELSE 0 END)
         FROM libraries l LEFT JOIN assets a ON l.id=a.library GROUP BY l.id ORDER BY l.scanned DESC,l.name")?;
    let rows = query.query_map([], |r| {
        let mut item = json!({"id":r.get::<_,String>(0)?, "name":r.get::<_,String>(1)?,
            "scannedAt":r.get::<_,i64>(3)?, "count":r.get::<_,i64>(4)?-r.get::<_,i64>(6)?, "attachedTextures":r.get::<_,i64>(6)?, "bytes":r.get::<_,i64>(5)?, "kind":"local"});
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
    scan_scope(db, root, None)
}

// Publishing an extraction should neither enumerate the rest of a large library
// nor invalidate thumbnails and registry identities from unrelated batches.
pub fn scan_batch(db: &mut Connection, root: &Path, folder: &str) -> Af<Value> {
    if !folder.starts_with("UE/") || !ue_index::relative(folder) {
        return Err("无效的提取目录".into());
    }
    scan_scope(db, root, Some(folder))
}

fn scan_scope(db: &mut Connection, root: &Path, folder: Option<&str>) -> Af<Value> {
    let root = directory(root)?;
    let start = match folder {
        Some(path) => checked_child(&root, Path::new(path))?,
        None => root.clone(),
    };
    let id = path_id(&root);
    let name = root
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or("文件夹名称无效")?;
    let generation = uuid::Uuid::new_v4().simple().to_string();
    let mut identities = ue_index::registered(db, &root)?;
    // Asset IDs live in this table independently from the current path. The
    // exact path is preferred, then a content match lets a moved file keep its
    // original ID. New files receive a random ID once and keep it thereafter.
    let prior = {
        let mut stmt = db.prepare(
            "SELECT id,relative,format,kind,bytes,hash,deleted FROM asset_identity WHERE library=?",
        )?;
        let rows = stmt.query_map([&id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, u64>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, bool>(6)?,
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    // Stage metadata in a connection-local table. A slow library scan should not lock out AI clients.
    db.execute_batch(
        "DROP TABLE IF EXISTS temp.scan;
        DROP TABLE IF EXISTS temp.scan_ue;
        DROP TABLE IF EXISTS temp.scan_maps;
        DROP TABLE IF EXISTS temp.scan_identity;
        CREATE TEMP TABLE scan_maps(model TEXT NOT NULL,relative TEXT NOT NULL, PRIMARY KEY(model,relative));
        CREATE TEMP TABLE scan_ue AS SELECT * FROM ue_metadata WHERE 0;
        CREATE TEMP TABLE scan_identity(id TEXT PRIMARY KEY,hash TEXT);
        CREATE TEMP TABLE scan AS SELECT * FROM assets WHERE 0;",
    )?;
    let mut dirs = vec![(start, false)];
    let mut skipped = 0;
    let mut count = 0u64;
    {
        let mut stage = db.prepare("INSERT INTO temp.scan VALUES (?,?,?,?,?,?,?,?,NULL,?)")?;
        let mut identity_stage = db.prepare("INSERT INTO temp.scan_identity VALUES (?,?)")?;
        let mut meta = db.prepare("INSERT INTO temp.scan_ue VALUES (?,?,?,?,?)")?;
        let mut links = db.prepare("INSERT OR IGNORE INTO temp.scan_maps VALUES (?,?)")?;
        let mut claimed = HashSet::new();
        while let Some((dir, mut managed)) = dirs.pop() {
            if let Ok(doc) = ue_index::read_manifest(&dir) {
                managed = true;
                ue_index::extend_manifest(&mut identities, &root, &dir, &doc);
            }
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
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if matches!(name.as_str(), ".assetforge" | ".git" | "node_modules") {
                        continue;
                    }
                    // These are valid package names within exported UE content.
                    if !managed
                        && matches!(
                            name.as_str(),
                            "target" | "dist" | "intermediate" | "saved" | "binaries"
                        )
                    {
                        continue;
                    }
                    dirs.push((path, managed));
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
                let Some(mut kind) = classify(&format) else {
                    continue;
                };
                let rel = path
                    .strip_prefix(&root)?
                    .to_str()
                    .ok_or("无法解码文件路径")?
                    .replace('\\', "/");
                let modified = stamp(&metadata)?;
                let previous = prior.iter().find(|item| item.1.eq_ignore_ascii_case(&rel));
                let content_hash = if let Some(item) = previous {
                    if item.4 == metadata.len() && item.5.is_some() {
                        item.5.clone()
                    } else {
                        Some(hash_file(&path)?)
                    }
                } else {
                    Some(hash_file(&path)?)
                };
                let asset_id = previous
                    .filter(|item| !item.6 || item.5.as_deref() == content_hash.as_deref())
                    .map(|item| item.0.clone())
                    .or_else(|| {
                        prior
                            .iter()
                            .find(|item| {
                                !item.6
                                    && !claimed.contains(&item.0)
                                    && item.2 == format
                                    && item.4 == metadata.len()
                                    && !root.join(&item.1).is_file()
                                    && item.5.as_deref() == content_hash.as_deref()
                            })
                            .map(|item| item.0.clone())
                    })
                    .unwrap_or_else(fresh_id);
                claimed.insert(asset_id.clone());
                identity_stage.execute(params![&asset_id, content_hash])?;
                let identity = identities.get(&rel.to_lowercase());
                if let Some(identity) = identity {
                    kind = ue_index::class_kind(&identity.class);
                    ue_index::stage(&mut meta, &asset_id, identity)?;
                }
                if matches!(kind, "static_mesh" | "skeletal_mesh") {
                    if let Some(list) = identity.and_then(|m| m.detail["textures"].as_array()) {
                        for texture in list.iter().filter_map(Value::as_str) {
                            links.execute(params![&asset_id, texture])?;
                        }
                    } else if matches!(format.as_str(), "GLTF" | "GLB" | "OBJ" | "FBX") {
                        // Only explicit references establish ownership. A neighboring
                        // image can be independent even if a loader probes for it.
                        if let Ok((refs, _)) = read_model_files(&root, &path, &format, None, true) {
                            for name in refs.keys() {
                                links.execute(params![&asset_id, name])?;
                            }
                        }
                    }
                }
                stage.execute(params![
                    &asset_id,
                    id,
                    rel,
                    path.file_stem().unwrap_or_default().to_string_lossy(),
                    format,
                    kind,
                    metadata.len(),
                    modified,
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
                         library=excluded.library,relative=excluded.relative,name=excluded.name,
                         hash=excluded.hash,
                         kind=excluded.kind,format=excluded.format,
                         bytes=excluded.bytes,modified=excluded.modified,generation=excluded.generation;")?;
    tx.execute(
        "INSERT INTO asset_identity
             (id,library,relative,format,kind,bytes,hash,deleted,created)
             SELECT s.id,s.library,s.relative,s.format,s.kind,s.bytes,i.hash,0,? FROM temp.scan s
             JOIN temp.scan_identity i ON i.id=s.id WHERE true
             ON CONFLICT(id) DO UPDATE SET library=excluded.library,relative=excluded.relative,
               format=excluded.format,kind=excluded.kind,bytes=excluded.bytes,hash=excluded.hash,deleted=0",
        [now()],
    )?;
    tx.execute_batch("DROP TABLE temp.scan; DROP TABLE temp.scan_identity;")?;
    if let Some(path) = folder {
        // Half-open range for exactly the prefix "path/" (the character after
        // '/' is '0'). This also uses ix_assets and cannot match a sibling.
        tx.execute(
            "DELETE FROM assets WHERE library=? AND relative>=? AND relative<? AND generation<>?",
            params![id, format!("{path}/"), format!("{path}0"), generation],
        )?;
    } else {
        tx.execute(
            "DELETE FROM assets WHERE library=? AND generation<>?",
            params![id, generation],
        )?;
    }
    tx.execute(
        "DELETE FROM ue_metadata WHERE asset IN (SELECT id FROM assets WHERE library=? AND generation=?)",
        params![id, generation],
    )?;
    tx.execute_batch(
        "INSERT INTO ue_metadata SELECT * FROM temp.scan_ue; DROP TABLE temp.scan_ue;",
    )?;
    // Rebuild only the scanned models' edges. Cascading deletion releases an
    // image only when its last owner disappears. No source file is moved.
    tx.execute("DELETE FROM model_textures WHERE model IN (SELECT id FROM assets WHERE library=? AND generation=?)",
        params![id, generation])?;
    tx.execute(
        "INSERT OR IGNORE INTO model_textures(model,texture)
        SELECT s.model,t.id FROM temp.scan_maps s JOIN assets t
            ON t.library=? AND t.relative=s.relative COLLATE NOCASE
        WHERE t.kind='texture'",
        [&id],
    )?;
    tx.execute_batch("DROP TABLE temp.scan_maps;")?;
    let attached: u64 = tx.query_row(
        "SELECT count(*) FROM assets a WHERE library=? AND generation=? AND kind='texture'
         AND EXISTS (SELECT 1 FROM model_textures t WHERE t.texture=a.id)",
        params![id, generation],
        |r| r.get(0),
    )?;
    // External material files may change independently of the indexed model.
    tx.execute(
        "DELETE FROM thumbnails WHERE asset IN (
            SELECT a.id FROM assets a JOIN thumbnails t ON a.id=t.asset
            WHERE a.library=? AND a.generation=? AND (a.modified<>t.modified OR a.bytes<>t.bytes OR t.sidecars=1))",
        params![id, generation],
    )?;
    tx.commit()?;
    Ok(json!({"libraryId":id,"count":count-attached,"attachedTextures":attached,"skipped":skipped}))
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
    pub texture_count: usize,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ue_class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ue_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ue_version: Option<String>,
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
        ue_class: r.get(10)?,
        ue_path: r.get(11)?,
        ue_version: r.get(12)?,
        texture_count: r.get(13)?,
    })
}

pub fn get(db: &Connection, id: &str) -> Af<Asset> {
    Ok(db
        .query_row("SELECT * FROM asset_details WHERE id=?", [id], asset_row)
        .optional()?
        .ok_or("请先选择已入库的资产")?)
}

pub fn delete_candidates(db: &Connection, args: &Value) -> Af<Value> {
    let ids = args["assetIds"]
        .as_array()
        .filter(|items| (1..=32).contains(&items.len()))
        .ok_or("请选择 1 到 32 个资产")?;
    let chosen = ids
        .iter()
        .map(|id| get(db, id.as_str().ok_or("资产 ID 无效")?))
        .collect::<Af<Vec<_>>>()?;
    let library = chosen[0].library_id.clone();
    if chosen.iter().any(|a| a.library_id != library) {
        return Err("请选择同一资产库的文件".into());
    }
    let selected: HashSet<_> = chosen.iter().map(|a| a.id.as_str()).collect();
    let mut textures = BTreeMap::new();
    for model in chosen
        .iter()
        .filter(|a| matches!(a.kind.as_str(), "static_mesh" | "skeletal_mesh"))
    {
        let mut stmt = db.prepare(
            "SELECT t.*,COUNT(all_links.model)
             FROM model_textures link JOIN asset_details t ON t.id=link.texture
             JOIN model_textures all_links ON all_links.texture=t.id
             WHERE link.model=? GROUP BY t.id ORDER BY t.relative COLLATE NOCASE",
        )?;
        for row in stmt.query_map([&model.id], asset_row_with_owner_count)? {
            let (asset, owners) = row?;
            let mut owners_stmt = db.prepare("SELECT model FROM model_textures WHERE texture=?")?;
            let owner_ids = owners_stmt
                .query_map([&asset.id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let selected_owners = owner_ids
                .iter()
                .filter(|id| selected.contains(id.as_str()))
                .count() as i64;
            textures.insert(
                asset.id.clone(),
                json!({
                    "asset": asset, "ownerCount": owners, "selectedOwnerCount": selected_owners,
                    "removable": owners == selected_owners
                }),
            );
        }
    }
    Ok(json!({"assets":chosen,"textures":textures.into_values().collect::<Vec<_>>() }))
}

fn asset_row_with_owner_count(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Asset, i64)> {
    Ok((asset_row(row)?, row.get(14)?))
}

pub fn delete_assets(db: &mut Connection, args: &Value) -> Af<Value> {
    let ids = args["assetIds"]
        .as_array()
        .filter(|items| (1..=32).contains(&items.len()))
        .ok_or("请选择 1 到 32 个资产")?;
    let chosen = ids
        .iter()
        .map(|id| get(db, id.as_str().ok_or("资产 ID 无效")?))
        .collect::<Af<Vec<_>>>()?;
    let library = chosen[0].library_id.clone();
    if chosen.iter().any(|a| a.library_id != library) {
        return Err("请选择同一资产库的文件".into());
    }
    let selected: HashSet<String> = chosen.iter().map(|a| a.id.clone()).collect();
    let mut delete = chosen.clone();
    let mut linked = BTreeMap::new();
    for model in chosen
        .iter()
        .filter(|a| matches!(a.kind.as_str(), "static_mesh" | "skeletal_mesh"))
    {
        let mut stmt = db.prepare(
            "SELECT t.* FROM model_textures link JOIN asset_details t ON t.id=link.texture WHERE link.model=?",
        )?;
        for row in stmt.query_map([&model.id], asset_row)? {
            let texture = row?;
            linked.insert(texture.id.clone(), texture);
        }
    }
    if args["deleteTextures"] == true {
        for texture in linked.values() {
            let owners: i64 = db.query_row(
                "SELECT COUNT(*) FROM model_textures WHERE texture=?",
                [&texture.id],
                |r| r.get(0),
            )?;
            let mut owners_stmt = db.prepare("SELECT model FROM model_textures WHERE texture=?")?;
            let owner_ids = owners_stmt
                .query_map([&texture.id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let selected_owners = owner_ids
                .iter()
                .filter(|id| selected.contains(id.as_str()))
                .count() as i64;
            if owners == selected_owners {
                delete.push(texture.clone());
            }
        }
    }
    for texture in chosen.iter().filter(|a| a.kind == "texture") {
        let owners: i64 = db.query_row(
            "SELECT COUNT(*) FROM model_textures WHERE texture=?",
            [&texture.id],
            |r| r.get(0),
        )?;
        if owners > 0 {
            let mut owners_stmt = db.prepare("SELECT model FROM model_textures WHERE texture=?")?;
            let owner_ids = owners_stmt
                .query_map([&texture.id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let selected_owners = owner_ids
                .iter()
                .filter(|id| selected.contains(id.as_str()))
                .count() as i64;
            if selected_owners != owners {
                return Err(format!(
                    "贴图 {} 仍被未选中的模型使用，请保留它或从模型详情发起删除",
                    texture.name
                )
                .into());
            }
        }
    }
    delete.sort_by(|a, b| a.id.cmp(&b.id));
    delete.dedup_by(|a, b| a.id == b.id);
    let root = library_root(db, &library)?;
    let trash_id = fresh_id();
    let trash = root.join(".assetforge").join("trash").join(&trash_id);
    let sources = delete
        .iter()
        .map(|asset| Ok((asset.clone(), file(db, asset)?)))
        .collect::<Af<Vec<(Asset, PathBuf)>>>()?;
    for (asset, source) in &sources {
        if !source.is_file() {
            return Err(format!("找不到待删除文件 {}", asset.relative_path).into());
        }
        if trash.join(&asset.relative_path).exists() {
            return Err("回收站目标已存在，请重试".into());
        }
    }
    let mut moved = Vec::new();
    for (asset, source) in &sources {
        let destination = trash.join(&asset.relative_path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&source, &destination)?;
        moved.push((asset.id.clone(), asset.relative_path.clone()));
        if matches!(asset.format.as_str(), "UASSET" | "UMAP") {
            for ext in ["uexp", "ubulk", "uptnl", "m.ubulk"] {
                let sidecar = source.with_extension(ext);
                if sidecar.is_file() {
                    let side_destination = destination.with_extension(ext);
                    fs::rename(sidecar, side_destination)?;
                }
            }
        }
    }
    let tx = db.transaction()?;
    for (id, _) in &moved {
        tx.execute("UPDATE asset_identity SET deleted=1 WHERE id=?", [id])?;
        tx.execute("DELETE FROM assets WHERE id=?", [id])?;
    }
    tx.execute(
        "UPDATE libraries SET scanned=? WHERE id=?",
        params![now(), library],
    )?;
    tx.commit()?;
    Ok(
        json!({"deleted":moved.len(),"trashFolder":trash,"keptTextures":linked.len().saturating_sub(moved.iter().filter(|(id,_)| linked.contains_key(id)).count())}),
    )
}

pub(crate) fn ue_model_textures(db: &Connection, model: &str) -> Af<Vec<(String, String)>> {
    let mut stmt = db.prepare(
        "SELECT t.id, t.relative FROM model_textures link
         JOIN assets t ON t.id=link.texture
         JOIN assets m ON m.id=link.model AND m.library=t.library
         JOIN ue_metadata meta ON meta.asset=m.id
         WHERE m.id=? AND m.format='FBX' AND m.kind IN ('static_mesh','skeletal_mesh')
           AND t.kind='texture' AND t.format='TGA'
         ORDER BY t.relative COLLATE NOCASE,t.id",
    )?;
    let rows = stmt.query_map([model], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn textures(db: &Connection, id: &str) -> Af<Value> {
    let mut stmt = db.prepare(
        "SELECT a.*, (SELECT count(*) FROM model_textures shared WHERE shared.texture=t.texture)
         FROM model_textures t JOIN asset_details a ON a.id=t.texture
         WHERE t.model=? ORDER BY a.relative COLLATE NOCASE,a.id",
    )?;
    let result = stmt.query_map([id], |row| Ok((asset_row(row)?, row.get::<_, usize>(14)?)))?;
    let mut items = Vec::new();
    for entry in result {
        let (asset, owners) = entry?;
        let mut child = serde_json::to_value(asset)?;
        child["modelCount"] = json!(owners);
        items.push(child);
    }
    Ok(Value::Array(items))
}

pub fn search(db: &Connection, args: &Value) -> Af<Value> {
    let library = args["libraryId"].as_str().unwrap_or("");
    let query = args["query"].as_str().unwrap_or("").trim();
    let kind = args["kind"].as_str().unwrap_or("");
    let limit = args["limit"].as_u64().unwrap_or(50).clamp(1, 200);
    let offset = args["offset"].as_u64().unwrap_or(0).min(i32::MAX as u64);
    let filter = "FROM library_entries a WHERE (?1='' OR library=?1) AND (?2='' OR kind=?2)
        AND (?3='' OR instr(lower(relative),lower(?3))>0 OR instr(lower(ue_class),lower(?3))>0
             OR (a.kind IN ('static_mesh','skeletal_mesh') AND EXISTS (
                SELECT 1 FROM model_textures link JOIN assets t ON t.id=link.texture
                WHERE link.model=a.id AND instr(lower(t.relative),lower(?3))>0)))";
    let total: i64 = db.query_row(
        &format!("SELECT count(*) {filter}"),
        params![library, kind, query],
        |r| r.get(0),
    )?;
    let mut stmt = db.prepare(&format!(
        "SELECT a.* {filter} ORDER BY relative COLLATE NOCASE,id LIMIT ?4 OFFSET ?5"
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
    let owner = db
        .query_row(
            "SELECT a.* FROM model_textures t JOIN asset_details a ON a.id=t.model
             WHERE t.texture=? ORDER BY a.relative COLLATE NOCASE,a.id LIMIT 1",
            [&first.id],
            asset_row,
        )
        .optional()?;
    let first = owner.as_ref().unwrap_or(first);
    let rank: i64 = db.query_row(
        "SELECT count(*) FROM library_entries WHERE library=?1 AND
        (relative COLLATE NOCASE < ?2 OR (relative COLLATE NOCASE = ?2 AND id < ?3))",
        params![first.library_id, first.relative_path, first.id],
        |r| r.get(0),
    )?;
    let mut page = search(
        db,
        &json!({"libraryId":first.library_id,"offset":rank/PAGE*PAGE,"limit":PAGE}),
    )?;
    page["owner"] = json!(owner);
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

pub(crate) fn hash_file(path: &Path) -> Af<String> {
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
    let source = file(db, a)?;
    let root = library_root(db, &a.library_id)?;
    let detail = if a.ue_class.is_some() {
        Some(ue_index::detail(db, &a.id)?)
    } else {
        None
    };
    read_model_files(&root, &source, &a.format, detail.as_ref(), false)
}

fn read_model_files(
    root: &Path,
    source: &Path,
    format: &str,
    detail: Option<&Value>,
    indexing: bool,
) -> Af<(BTreeMap<String, PathBuf>, u64)> {
    use std::io::{BufRead, BufReader};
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
    match format {
        "GLB" | "GLTF" => {
            let mut input = fs::File::open(&source)?;
            let len = if format == "GLB" {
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
                        if indexing && key == "buffers" {
                            continue;
                        }
                        let found = add(uri, parent);
                        if !indexing {
                            found?;
                        }
                    }
                }
            }
        }
        "OBJ" => {
            // Locate material libraries without parsing millions of vertex records.
            let limit = if indexing { 2 * 1024 * 1024 } else { u64::MAX };
            let mut materials = std::collections::HashSet::new();
            for line in BufReader::new(fs::File::open(source)?.take(limit)).lines() {
                let line = line?;
                if let Some(mtl) = line.trim().strip_prefix("mtllib ") {
                    let mtl = mtl.trim();
                    if !mtl.to_ascii_lowercase().ends_with(".mtl") {
                        if indexing {
                            continue;
                        }
                        return Err("OBJ 材质库必须是 .mtl 文件".into());
                    }
                    let path = match add(mtl, parent) {
                        Ok(path) => path,
                        Err(_) if indexing => continue,
                        Err(e) => return Err(e),
                    };
                    if !materials.insert(path.clone()) {
                        continue;
                    }
                    for material in BufReader::new(fs::File::open(&path)?.take(limit)).lines() {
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
                            let found = add(uri, path.parent().ok_or("材质文件路径无效")?);
                            if !indexing {
                                found?;
                            }
                        }
                    }
                }
            }
        }
        // Embedded media is covered by the source digest. Treat sibling textures as conservative
        // dependencies for binary FBX, whose importer can resolve sidecars by filename.
        "FBX" => {
            if let Some(textures) = detail.and_then(|doc| doc["textures"].as_array()) {
                for name in textures {
                    let rel = name
                        .as_str()
                        .filter(|s| ue_index::relative(s) && s.to_lowercase().ends_with(".tga"))
                        .ok_or("导出贴图路径无效")?;
                    add(&rel.replace('%', "%25"), &root)?;
                }
                return Ok((refs, triangles));
            }
            let explicit = crate::fbx::texture_paths(source).unwrap_or_default();
            let mut resolved = false;
            if indexing || !explicit.is_empty() {
                for reference in explicit {
                    resolved |= add(&reference.replace('%', "%25"), parent).is_ok();
                }
                if indexing || resolved {
                    return Ok((refs, triangles));
                }
            }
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
