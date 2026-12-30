//! Map UE registry identities to catalog files. A class is never guessed from a filename.
use crate::{catalog, Af};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, io::Read, path::Path};

pub const MANIFEST: &str = "assetforge-export-manifest.json";
pub const KINDS: &[&str] = &[
    "static_mesh",
    "skeletal_mesh",
    "texture",
    "audio",
    "material",
    "blueprint",
    "level",
    "unreal",
];
pub const MAX_MANIFEST: u64 = 64 * 1024 * 1024;

pub fn class_kind(class: &str) -> &'static str {
    match class {
        "StaticMesh" => "static_mesh",
        "SkeletalMesh" => "skeletal_mesh",
        "World" => "level",
        "VirtualTexture2D" => "texture",
        "SoundWave"
        | "SoundCue"
        | "SoundWaveProcedural"
        | "SoundClass"
        | "SoundMix"
        | "SoundAttenuation" => "audio",
        c if c.starts_with("MetaSound") => "audio",
        c if c.starts_with("Texture") => "texture",
        c if c.ends_with("Blueprint") => "blueprint",
        c if c.starts_with("Material") || c == "PhysicalMaterial" => "material",
        _ => "unreal",
    }
}

pub fn read_manifest(dir: &Path) -> Af<Value> {
    let path = dir.join(MANIFEST);
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_file() || catalog::linked(&meta) || meta.len() > MAX_MANIFEST {
        return Err("提取清单无效或超过 64 MiB".into());
    }
    let doc: Value = serde_json::from_reader(std::io::BufReader::new(
        fs::File::open(path)?.take(MAX_MANIFEST),
    ))?;
    if !matches!(doc["schemaVersion"].as_str(), Some("2" | "3")) || !doc["assets"].is_array() {
        return Err("无法读取该版本的提取清单".into());
    }
    Ok(doc)
}

pub fn relative(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 1024
        && !s.contains([':', '\\', '\0'])
        && s.split('/')
            .all(|v| !matches!(v, "" | "." | "..") && !v.ends_with([' ', '.']))
}

pub struct Metadata {
    pub class: String,
    pub path: String,
    pub engine: String,
    pub detail: Value,
}

pub type Index = BTreeMap<String, Metadata>;

fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn identity(class: &str, object: &str) -> bool {
    !class.is_empty()
        && class.len() <= 128
        && class.chars().all(|c| c.is_alphanumeric() || c == '_')
        && object.strip_prefix("/Game/").is_some_and(relative)
        && object.contains('.')
}

pub fn extend_manifest(index: &mut Index, root: &Path, dir: &Path, doc: &Value) {
    let engine = doc["engineVersion"].as_str().unwrap_or_default();
    let Ok(prefix) = dir.strip_prefix(root) else {
        return;
    };
    for row in doc["assets"].as_array().into_iter().flatten() {
        let (Some(name), Some(class), Some(object)) = (
            row["libraryRelative"].as_str(),
            row["ueClass"].as_str(),
            row["assetPath"].as_str(),
        ) else {
            continue;
        };
        if !relative(name)
            || !identity(class, object)
            || !matches!(row["status"].as_str(), Some("exported" | "preserved"))
        {
            continue;
        }
        let kind = class_kind(class);
        let format = name
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(
            (format.as_str(), kind),
            ("uasset", _)
                | ("umap", "level")
                | ("fbx", "static_mesh" | "skeletal_mesh")
                | ("tga" | "png", "texture")
                | ("wav", "audio")
        ) {
            continue;
        }
        let references = |value: &Value| -> Vec<String> {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|p| relative(p) && p.to_lowercase().ends_with(".tga"))
                .take(256)
                .map(|p| prefix.join(p).to_string_lossy().replace('\\', "/"))
                .collect()
        };
        let textures = references(&row["textures"]);
        let slots:Vec<Value> = row["slots"].as_array().into_iter().flatten().take(256).map(|slot|{
            let paths:Vec<_> = references(&slot["textures"]).into_iter().filter(|v|textures.contains(v)).collect();
            let channel = |key: &str| references(&slot[key]).into_iter().filter(|v| paths.contains(v)).collect::<Vec<_>>();
            json!({"index":slot["index"].as_u64(),"slot":slot["slot"].as_str().unwrap_or_default(),
              "material":slot["material"].as_str().unwrap_or_default(),"textures":paths,
              "baseColor":channel("baseColor"),"normal":channel("normal"),"roughness":channel("roughness"),
              "metallic":channel("metallic"),"occlusion":channel("occlusion"),
              "twoSided":slot["twoSided"]==true,"translucent":slot["translucent"]==true})
        }).collect();
        index.insert(key(&prefix.join(name)),Metadata{class:class.to_owned(),path:object.to_owned(),engine:engine.chars().take(40).collect(),
            detail:json!({"slots":slots,"textures":textures,"status":row["status"].as_str(),"warning":row["warning"].as_str(),
              "thumbnail":row["thumbnail"].as_str().filter(|ext|matches!(*ext,"jpg"|"png"))})});
    }
}

// Only match raw packages to registry entries in the exact registered project's Content tree.
pub fn registered(db: &Connection, root: &Path) -> Af<Index> {
    let mut out = Index::new();
    let mut projects = db.prepare("SELECT id,file,engine FROM projects")?;
    let mut objects = db.prepare("SELECT path,kind FROM ue_objects WHERE project=?")?;
    for p in projects.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, file, engine) = p?;
        let Some(parent) = Path::new(&file).parent() else {
            continue;
        };
        let content = parent.join("Content");
        if !root.starts_with(&content) && !content.starts_with(root) {
            continue;
        }
        for row in objects.query_map([id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (path, class) = row?;
            if !identity(&class, &path) {
                continue;
            }
            let Some((package, _)) = path[6..].split_once('.') else {
                continue;
            };
            let full = content.join(package).with_extension(if class == "World" {
                "umap"
            } else {
                "uasset"
            });
            if let Ok(rel) = full.strip_prefix(root) {
                out.insert(
                    key(rel),
                    Metadata {
                        class,
                        path,
                        engine: engine.clone(),
                        detail: json!({"status":"registry"}),
                    },
                );
            }
        }
    }
    Ok(out)
}

pub fn detail(db: &Connection, id: &str) -> Af<Value> {
    let json: Option<String> = db
        .query_row("SELECT detail FROM ue_metadata WHERE asset=?", [id], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(match json {
        Some(data) => serde_json::from_str(&data)?,
        None => Value::Null,
    })
}

pub fn stage(stmt: &mut rusqlite::Statement<'_>, id: &str, metadata: &Metadata) -> Af<()> {
    stmt.execute(params![
        id,
        metadata.class,
        metadata.path,
        metadata.engine,
        metadata.detail.to_string()
    ])?;
    Ok(())
}
