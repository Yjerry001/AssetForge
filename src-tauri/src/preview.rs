use crate::{catalog, now, plans::string, Af};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const MIB: u64 = 1024 * 1024;
const MAX_THUMB: usize = 96 * 1024;

pub struct Files {
    pub source: PathBuf,
    pub dependencies: BTreeMap<String, PathBuf>,
    pub report: Value,
    pub allowed: bool,
}

// Read only enough of the image header to estimate the decoded cost. A tiny compressed
// texture can still expand to hundreds of MiB, even when the model itself is small.
fn dimensions(path: &Path) -> Af<Option<(u32, u32)>> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "tga") {
        return Ok(None);
    }
    let mut data = Vec::with_capacity(32);
    let limit = if matches!(ext.as_str(), "jpg" | "jpeg") {
        128 * 1024
    } else {
        32
    };
    fs::File::open(path)?.take(limit).read_to_end(&mut data)?;
    let result = match ext.as_str() {
        "png" if data.len() >= 24 && data.starts_with(b"\x89PNG\r\n\x1a\n") => Some((
            u32::from_be_bytes(data[16..20].try_into()?),
            u32::from_be_bytes(data[20..24].try_into()?),
        )),
        "tga" if data.len() >= 18 => Some((
            u16::from_le_bytes(data[12..14].try_into()?) as u32,
            u16::from_le_bytes(data[14..16].try_into()?) as u32,
        )),
        "jpg" | "jpeg" if data.starts_with(&[0xff, 0xd8]) => {
            let mut start = 2;
            while start + 9 <= data.len() && data[start] == 0xff {
                let marker = data[start + 1];
                if marker == 0xff {
                    start += 1;
                    continue;
                }
                if matches!(marker, 0xd9 | 0xda) {
                    break;
                }
                if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) {
                    let h = u16::from_be_bytes(data[start + 5..start + 7].try_into()?);
                    let w = u16::from_be_bytes(data[start + 7..start + 9].try_into()?);
                    return Ok(Some((w as u32, h as u32)));
                }
                let len = u16::from_be_bytes(data[start + 2..start + 4].try_into()?);
                if len < 2 {
                    break;
                }
                start += len as usize + 2;
            }
            None
        }
        _ => None,
    };
    Ok(result)
}

pub fn files(db: &Connection, args: &Value) -> Af<Files> {
    let id = string(args, "assetId")?;
    let asset = catalog::get(db, id)?;
    if !matches!(
        asset.format.as_str(),
        "GLB" | "GLTF" | "FBX" | "OBJ" | "PNG" | "JPG" | "JPEG" | "TGA"
    ) {
        return Err("此格式暂无桌面预览".into());
    }
    let source = catalog::file(db, &asset)?;
    let metadata = source.metadata()?;
    let stamp = catalog::stamp(&metadata)?;
    let generation: String = db
        .query_row(
            "SELECT generation FROM assets WHERE id=? AND modified=? AND bytes=?",
            params![id, stamp, metadata.len()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or("源文件有变化，请先扫描资产库")?;
    let background = args["thumbnail"] == true;
    let manual = !background && args["manual"] == true;
    let max_bytes = if background { 4 * MIB } else { 48 * MIB };
    let mut bytes = metadata.len();
    let mut pixels = 0u64;
    let mut edge = 0;
    // Avoid reading a very large OBJ just to discover that it needs manual loading.
    let (dependencies, triangles) = if bytes >= max_bytes && !manual {
        (BTreeMap::new(), 0)
    } else {
        catalog::model_files(db, &asset)?
    };
    for path in std::iter::once(&source).chain(dependencies.values()) {
        if path != &source {
            bytes = bytes.saturating_add(path.metadata()?.len());
        }
        if let Some((w, h)) = dimensions(path)? {
            pixels = pixels.saturating_add(w as u64 * h as u64);
            edge = edge.max(w.max(h));
        }
    }
    let heavy = bytes >= max_bytes
        || triangles >= if background { 120_000 } else { 1_000_000 }
        || pixels > if background { 4 * MIB } else { 24 * MIB }
        || edge > if background { 2048 } else { 4096 };
    let report = json!({"bytes":bytes,"triangles":triangles,"pixels":pixels,"edge":edge,
        "manualRequired":heavy&&!manual,"key":format!("{generation}:{stamp}:{}",metadata.len()),
        "sidecars":!dependencies.is_empty()||matches!(asset.format.as_str(),"FBX"|"OBJ")});
    Ok(Files {
        source,
        dependencies,
        report,
        allowed: !heavy || manual,
    })
}

pub fn save(db: &Connection, args: &Value) -> Af<Value> {
    let id = string(args, "assetId")?;
    let key = string(args, "key")?;
    let url = args["url"].as_str().ok_or("缺少缩略图")?;
    let body = url
        .strip_prefix("data:image/webp;base64,")
        .ok_or("只接受 WebP 缩略图")?;
    if url.len() > MAX_THUMB
        || body.len() < 24
        || !body.starts_with("UklGR")
        || !body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    {
        return Err("缩略图格式或大小无效".into());
    }
    // The generation check prevents a delayed renderer from writing into a newer scan.
    let written = db.execute(
        "INSERT OR REPLACE INTO thumbnails(asset,modified,bytes,sidecars,url,created)
        SELECT id,modified,bytes,?,?,? FROM assets
        WHERE id=? AND (generation||':'||modified||':'||bytes)=?",
        params![args["sidecars"] == true, url, now(), id, key],
    )?;
    if written == 1 {
        db.execute(
            "DELETE FROM thumbnails WHERE rowid IN (
            SELECT rowid FROM thumbnails ORDER BY created DESC,rowid DESC LIMIT -1 OFFSET 1536)",
            [],
        )?;
    }
    Ok(json!({"saved":written==1}))
}

pub fn cached(db: &Connection, args: &Value) -> Af<Value> {
    let ids = args["assetIds"]
        .as_array()
        .filter(|v| v.len() <= 60)
        .ok_or("每次最多读取一页缩略图")?;
    let mut select = db.prepare(
        "SELECT t.url FROM thumbnails t JOIN assets a ON a.id=t.asset
        WHERE t.asset=? AND t.modified=a.modified AND t.bytes=a.bytes",
    )?;
    let mut result = json!({});
    for value in ids {
        let id = value
            .as_str()
            .filter(|v| crate::bridge::valid_id(v))
            .ok_or("资产 ID 无效")?;
        if let Some(url) = select
            .query_row([id], |row| row.get::<_, String>(0))
            .optional()?
        {
            if url.starts_with("data:image/webp;base64,") && url.len() <= MAX_THUMB {
                result[id] = json!(url);
            }
        }
    }
    Ok(result)
}
