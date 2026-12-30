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

// Uncompressed UE TGAs can be hundreds of MiB. Read a single row at a
// time, storing only a short-lived working buffer plus a <= 1K on-disk copy.
// Full-size files are used for import, hashing and texture inspection.
fn proxy_name(path: &Path) -> Af<String> {
    let meta = path.metadata()?;
    let key = format!(
        "{}:{}:{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        catalog::stamp(&meta)?,
        meta.len()
    );
    Ok(format!("{}.tga", &catalog::digest(key.as_bytes())[..24]))
}

pub fn build_proxy(path: &Path) -> Af<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut input = fs::File::open(path)?;
    let mut header = [0u8; 18];
    input.read_exact(&mut header)?;
    if header[1] != 0 || header[2] != 2 || !matches!(header[16], 24 | 32) {
        return Ok(());
    }
    let w = u16::from_le_bytes([header[12], header[13]]) as usize;
    let h = u16::from_le_bytes([header[14], header[15]]) as usize;
    let channels = header[16] as usize / 8;
    let offset = 18 + header[0] as usize;
    if w == 0
        || h == 0
        || w.max(h) <= 1024
        || (offset + w * h * channels) as u64 > input.metadata()?.len()
    {
        return Ok(());
    }
    let parent = path.parent().ok_or("缺少贴图目录")?;
    let dir = parent.join(".assetforge");
    if !dir.try_exists()? {
        fs::create_dir(&dir)?;
    }
    let dir = catalog::checked_child(parent, Path::new(".assetforge"))?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    let out_w = (w * 1024 / w.max(h)).max(1);
    let out_h = (h * 1024 / w.max(h)).max(1);
    header[0] = 0;
    header[12..14].copy_from_slice(&(out_w as u16).to_le_bytes());
    header[14..16].copy_from_slice(&(out_h as u16).to_le_bytes());
    tmp.write_all(&header)?;
    let mut line = vec![0u8; w * channels];
    let mut small = vec![0u8; out_w * channels];
    let columns: Vec<_> = (0..out_w)
        .map(|x| ((2 * x + 1) * w / (2 * out_w)) * channels)
        .collect();
    for y in 0..out_h {
        let sy = (2 * y + 1) * h / (2 * out_h);
        input.seek(SeekFrom::Start((offset + sy * w * channels) as u64))?;
        input.read_exact(&mut line)?;
        for (&from, pixel) in columns.iter().zip(small.chunks_exact_mut(channels)) {
            pixel.copy_from_slice(&line[from..from + channels]);
        }
        tmp.write_all(&small)?;
    }
    tmp.persist_noclobber(dir.join(proxy_name(path)?))?;
    Ok(())
}

fn proxy(path: &Path) -> Option<PathBuf> {
    let name = proxy_name(path).ok()?;
    let preview =
        catalog::checked_child(path.parent()?, &Path::new(".assetforge").join(name)).ok()?;
    let (w, h) = dimensions(&preview).ok()??;
    let len = preview.metadata().ok()?.len();
    (w > 0
        && h > 0
        && w.max(h) <= 1024
        && len >= 18 + 3 * w as u64 * h as u64
        && len <= 18 + 4 * 1024 * 1024)
        .then_some(preview)
}

pub fn files(db: &Connection, args: &Value) -> Af<Files> {
    let id = string(args, "assetId")?;
    let asset = catalog::get(db, id)?;
    if !matches!(
        asset.format.as_str(),
        "GLB"
            | "GLTF"
            | "FBX"
            | "OBJ"
            | "PNG"
            | "JPG"
            | "JPEG"
            | "TGA"
            | "WEBP"
            | "BMP"
            | "WAV"
            | "OGG"
            | "MP3"
            | "FLAC"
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
    // Reuse the already bounded 1K copy for texture cards as well as mesh maps.
    // Previewing the texture itself and importing always use its original file.
    let source = if background && asset.format == "TGA" && asset.ue_class.is_some() {
        proxy(&source).unwrap_or(source)
    } else {
        source
    };
    let mut bytes = source.metadata()?.len();
    let mut pixels = 0u64;
    let mut edge = 0;
    // Avoid reading a very large OBJ just to discover that it needs manual loading.
    let (mut dependencies, triangles) = if bytes >= max_bytes && !manual {
        (BTreeMap::new(), 0)
    } else {
        catalog::model_files(db, &asset)?
    };
    let mut proxies = 0;
    if asset.format == "FBX" && asset.ue_class.is_some() {
        for dep in dependencies.values_mut() {
            if let Some(file) = proxy(dep) {
                *dep = file;
                proxies += 1;
            }
        }
    }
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
    let report = json!({"proxies":proxies,"bytes":bytes,"triangles":triangles,"pixels":pixels,"edge":edge,
        "manualRequired":heavy&&!manual,"key":format!("{generation}:{stamp}:{}",metadata.len()),
        "sidecars":!dependencies.is_empty()||matches!(asset.format.as_str(),"FBX"|"OBJ")});
    let mut report = report;
    if asset.format == "FBX" && (!heavy || manual) {
        report["slots"] = crate::ue_index::detail(db, id)?["slots"].take();
    }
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

// UE's saved package thumbnails can be read before opening the full FBX, or
// even for a native material/blueprint with no desktop renderer. Derive the
// sibling cache name ourselves and never grant the WebView a directory scope.
fn package_thumbnail(db: &Connection, id: &str, ext: &str) -> Af<String> {
    use base64::prelude::{Engine as _, BASE64_STANDARD};
    let mime = match ext {
        "jpg" => "jpeg",
        "png" => "png",
        _ => return Err("未知缩略图格式".into()),
    };
    let asset = catalog::get(db, id)?;
    let source = catalog::file(db, &asset)?;
    let root = source.parent().ok_or("无效的预览目录")?;
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("缩略图文件名无效")?;
    let path = catalog::checked_child(
        root,
        &Path::new(".assetforge").join(format!("{name}.{ext}")),
    )?;
    let meta = fs::metadata(&path)?;
    let data = fs::metadata(&source)?;
    if !meta.is_file()
        || meta.len() > 72 * 1024
        || catalog::stamp(&meta)? < catalog::stamp(&data)?
        || !matches!(dimensions(&path)?, Some((1..=512, 1..=512)))
    {
        return Err("缩略图无效或过期".into());
    }
    let mut content = Vec::new();
    fs::File::open(path)?
        .take(72 * 1024 + 1)
        .read_to_end(&mut content)?;
    if content.len() as u64 != meta.len() {
        return Err("缩略图已变更".into());
    }
    Ok(format!(
        "data:image/{mime};base64,{}",
        BASE64_STANDARD.encode(content)
    ))
}

pub fn cached(db: &Connection, args: &Value) -> Af<Value> {
    let ids = args["assetIds"]
        .as_array()
        .filter(|v| v.len() <= 60)
        .ok_or("每次最多读取一页缩略图")?;
    let mut select = db.prepare(
        "SELECT t.url, json_extract(m.detail,'$.thumbnail') FROM assets a
        LEFT JOIN thumbnails t ON t.asset=a.id AND t.modified=a.modified AND t.bytes=a.bytes
        LEFT JOIN ue_metadata m ON m.asset=a.id WHERE a.id=?",
    )?;
    let mut result = json!({});
    for value in ids {
        let id = value
            .as_str()
            .filter(|v| crate::bridge::valid_id(v))
            .ok_or("资产 ID 无效")?;
        if let Some((cached, saved)) = select
            .query_row([id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            })
            .optional()?
        {
            if let Some(url) = cached
                .filter(|url| url.starts_with("data:image/webp;base64,") && url.len() <= MAX_THUMB)
            {
                result[id] = json!(url);
            } else if let Some(url) = saved.and_then(|ext| package_thumbnail(db, id, &ext).ok()) {
                result[id] = json!(url);
            }
        }
    }
    Ok(result)
}
