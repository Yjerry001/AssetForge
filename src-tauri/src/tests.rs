use super::*;
use bridge::{fresh_id, Editor};
use rusqlite::Connection;
use std::{io::Cursor, path::Path};

struct Fixture {
    root: tempfile::TempDir,
    db: Connection,
    asset: String,
    project: String,
}

// Exercise deletion only on copies in a temporary library. Use two exported
// meshes which share the same set of maps, plus an independent duplicate.
#[test]
#[ignore]
fn isolated_shared_mesh_recycle_and_restore() -> Af<()> {
    let sample = catalog::directory(Path::new(&std::env::var("ASSETFORGE_TEST_BATCH")?))?;
    let manifest = ue_index::read_manifest(&sample)?;
    let meshes: Vec<_> = manifest["assets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| {
            a["kind"] == "static_mesh" && a["textures"].as_array().is_some_and(|v| !v.is_empty())
        })
        .take(2)
        .collect();
    assert_eq!(meshes.len(), 2);
    let maps = meshes[0]["textures"].as_array().unwrap();
    assert!(maps
        .iter()
        .all(|m| meshes[1]["textures"].as_array().unwrap().contains(m)));
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("test-library");
    fs::create_dir(&root)?;
    for entry in meshes
        .iter()
        .map(|m| &m["libraryRelative"])
        .chain(maps.iter())
    {
        let name = entry.as_str().filter(|s| ue_index::relative(s)).unwrap();
        let src = catalog::checked_child(&sample, Path::new(name))?;
        let dest = root.join(name);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::copy(src, dest)?;
    }
    fs::write(root.join(ue_index::MANIFEST), manifest.to_string())?;
    let db_path = temp.path().join("test.sqlite");
    let mut db = catalog::open(&db_path)?;
    let scan = catalog::scan(&mut db, &root)?;
    assert_eq!(scan["count"], 2);
    let results = catalog::search(&db, &json!({}))?;
    let a = string(&results["assets"][0], "id")?;
    let b = string(&results["assets"][1], "id")?;
    let linked = catalog::textures(&db, a)?;
    assert_eq!(linked.as_array().unwrap().len(), maps.len());
    let shared = string(&linked[0], "id")?;
    let relative = string(&linked[0], "relativePath")?;
    let duplicate = root
        .join("Other")
        .join(Path::new(relative).file_name().unwrap());
    fs::create_dir(root.join("Other"))?;
    fs::copy(root.join(relative), &duplicate)?;
    catalog::scan(&mut db, &root)?;
    let single = catalog::search(&db, &json!({"kind":"texture"}))?;
    assert_eq!(single["total"], 1);
    let standalone = string(&single["assets"][0], "id")?;
    assert_ne!(standalone, shared);
    assert!(catalog::delete_assets(&mut db, &json!({"assetIds":[shared]})).is_err());
    let check = catalog::delete_candidates(&db, &json!({"assetIds":[a]}))?;
    assert!(check["textures"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["removable"] == false));
    let first = catalog::delete_assets(&mut db, &json!({"assetIds":[a],"deleteTextures":true}))?;
    assert_eq!(first["deleted"], 1);
    assert_eq!(first["keptTextures"], maps.len());
    let second = catalog::delete_assets(&mut db, &json!({"assetIds":[b]}))?;
    assert_eq!(second["deleted"], 1);
    assert_eq!(
        catalog::search(&db, &json!({"kind":"texture"}))?["total"],
        maps.len() + 1
    );
    drop(db);
    let mut db = catalog::open(&db_path)?;
    for (result, asset) in [
        (&first, &results["assets"][0]),
        (&second, &results["assets"][1]),
    ] {
        let rel = string(asset, "relativePath")?;
        let trash = Path::new(string(result, "trashFolder")?);
        assert!(trash.starts_with(catalog::directory(&root)?.join(".assetforge/trash")));
        assert!(!root.join(rel).exists());
        fs::rename(trash.join(rel), root.join(rel))?;
    }
    catalog::scan(&mut db, &root)?;
    assert_eq!(catalog::get(&db, a)?.texture_count, maps.len());
    assert_eq!(catalog::get(&db, b)?.texture_count, maps.len());
    assert_eq!(catalog::textures(&db, a)?[0]["id"], shared);
    let both = catalog::delete_candidates(&db, &json!({"assetIds":[a,b]}))?;
    assert!(both["textures"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["removable"] == true));
    let all = catalog::delete_assets(&mut db, &json!({"assetIds":[a,b],"deleteTextures":true}))?;
    assert_eq!(all["deleted"], maps.len() + 2);
    catalog::scan(&mut db, &root)?;
    assert_eq!(catalog::search(&db, &json!({}))?["total"], 1);
    assert_eq!(
        catalog::file(&db, &catalog::get(&db, standalone)?)?,
        dunce::canonicalize(duplicate)?
    );
    Ok(())
}

#[test]
fn classify_nested_exports_rescan_and_keep_native_packages_out_of_imports() -> Af<()> {
    let mut f = data()?;
    let root = f.root.path().join("素材 库");
    let batch = root.join("UE/导出 示例");
    fs::create_dir_all(batch.join("Textures"))?;
    for name in [
        "Thing.uasset",
        "T.uasset",
        "BP.uasset",
        "Map.umap",
        "Unknown.uasset",
        "Shape.fbx",
        "Sound.wav",
        "Textures/Shared.tga",
    ] {
        fs::write(batch.join(name), b"demo")?;
    }
    catalog::scan(&mut f.db, &root)?;
    let search = |db: &Connection, term: &str| -> Af<Value> {
        Ok(catalog::search(db, &json!({"query":term}))?["assets"][0].clone())
    };
    assert_eq!(search(&f.db, "Thing")?["kind"], "unreal");
    let doc = json!({"schemaVersion":"3","engineVersion":"5.7.4","assets":[
        {"status":"preserved","libraryRelative":"Thing.uasset","ueClass":"MaterialInstanceConstant","assetPath":"/Game/A.A","kind":"blueprint"},
        {"status":"preserved","libraryRelative":"T.uasset","ueClass":"TextureCube","assetPath":"/Game/T.T"},
        {"status":"preserved","libraryRelative":"BP.uasset","ueClass":"WidgetBlueprint","assetPath":"/Game/BP.BP"},
        {"status":"preserved","libraryRelative":"../Unknown.uasset","ueClass":"SoundCue","assetPath":"/Game/Bad.Bad"},
        {"status":"exported","libraryRelative":"Shape.fbx","ueClass":"SkeletalMesh","assetPath":"/Game/B.B",
         "textures":["Textures/Shared.tga","../../escape.tga","C:/bad.tga"],"slots":[{"slot":"S","textures":["Textures/Shared.tga"]}]}
    ]});
    fs::write(batch.join(ue_index::MANIFEST), doc.to_string())?;
    catalog::scan(&mut f.db, &root)?;
    assert_eq!(search(&f.db, "Thing")?["kind"], "material");
    assert_eq!(search(&f.db, "MaterialInstance")?["name"], "Thing");
    assert_eq!(search(&f.db, "WidgetBlueprint")?["kind"], "blueprint");
    assert_eq!(search(&f.db, "Sound.wav")?["kind"], "audio");
    assert_eq!(search(&f.db, "Map.umap")?["kind"], "level");
    assert_eq!(search(&f.db, "Unknown")?["kind"], "unreal");
    let mesh = search(&f.db, "Shape.fbx")?;
    assert_eq!(mesh["kind"], "skeletal_mesh");
    assert_eq!(mesh["ueClass"], "SkeletalMesh");
    let deps = mcp::call(
        &f.db,
        "inspect_dependencies",
        &json!({"assetId":mesh["id"]}),
        false,
        "mcp",
    )?;
    assert_eq!(
        deps["dependencies"],
        json!(["UE/导出 示例/Textures/Shared.tga"])
    );
    let mut attempt = args(&f);
    attempt["assetIds"] = json!([search(&f.db, "TextureCube")?["id"]]);
    assert!(plans::prepare(&f.db, "import", &attempt, "desktop").is_err());
    for kind in ue_index::KINDS {
        control::validate("browse_assets", &json!({"kind":kind}))?;
        mcp::call(&f.db, "search_assets", &json!({"kind":kind}), false, "mcp")?;
    }
    fs::write(batch.join(ue_index::MANIFEST), b"malformed")?;
    catalog::scan(&mut f.db, &root)?;
    assert_eq!(search(&f.db, "Thing")?["kind"], "unreal");
    assert!(search(&f.db, "Thing")?["ueClass"].is_null());
    Ok(())
}

#[test]
fn large_registry_snapshot_is_complete_or_preserves_the_previous_index() -> Af<()> {
    let mut f = data()?;
    let id = fresh_id();
    let count = bridge::registry_pages(&mut f.db, &f.project, |cmd| {
        let start = cmd["offset"].as_u64().unwrap_or(0);
        assert_eq!(cmd["pageSize"], 2000);
        if start > 0 {
            assert_eq!(cmd["snapshotId"], id);
        }
        let end = (start + 2000).min(4001);
        let objects: Vec<_> = (start..end)
            .map(|i| json!({"path":format!("/Game/M{i}.M{i}"), "kind":"StaticMesh"}))
            .collect();
        Ok(
            json!({"requestId":id,"snapshotId":id,"objects":objects,"total":4001,"nextOffset":(end<4001).then_some(end)}),
        )
    })?;
    assert_eq!(count, 4001);
    assert_eq!(bridge::projects(&f.db, true)?[0]["objectCount"], 4001);
    assert_eq!(
        bridge::objects(&f.db, &f.project, "M4000")?["objects"][0]["kind"],
        "StaticMesh"
    );
    for problem in [
        json!({"registryLoading":true}),
        json!({"snapshotId":fresh_id()}),
        json!({"nextOffset":0}),
    ] {
        let result = bridge::registry_pages(&mut f.db, &f.project, |cmd| {
            let row = json!({"path":"/Game/Other.Other", "kind":"Texture2D"});
            if cmd["offset"].is_null() {
                Ok(json!({"requestId":id,"snapshotId":id,"objects":[row],"total":2,"nextOffset":1}))
            } else {
                let mut page = json!({"snapshotId":id,"objects":[{"path":"/Game/T.T","kind":"Texture2D"}],"total":2});
                for (key, v) in problem.as_object().unwrap() {
                    page[key] = v.clone();
                }
                Ok(page)
            }
        });
        assert!(result.is_err());
        assert_eq!(bridge::projects(&f.db, true)?[0]["objectCount"], 4001);
    }
    let legacy = bridge::registry_pages(&mut f.db, &f.project, |_| {
        Ok(json!({"objects":[{"path":"/Game/X.X","kind":"Blueprint"}],"total":8000}))
    })?;
    assert_eq!(legacy, 1);
    Ok(())
}

#[test]
fn registry_identity_requires_the_correct_project_and_content_path() -> Af<()> {
    let mut f = data()?;
    let dir = f.root.path().join("Project/Content/Fab");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("Unprefixed.uasset"), b"fixture")?;
    fs::write(
        f.root.path().join("素材 库/Unprefixed.uasset"),
        b"unrelated",
    )?;
    f.db.execute(
        "INSERT INTO ue_objects VALUES(?,'/Game/Fab/Unprefixed.Unprefixed','SoundCue')",
        [&f.project],
    )?;
    let id = catalog::scan(&mut f.db, &dir)?["libraryId"].clone();
    catalog::scan(&mut f.db, &f.root.path().join("素材 库"))?;
    let native = catalog::search(&f.db, &json!({"kind":"audio"}))?;
    assert_eq!(native["total"], 1);
    assert_eq!(native["assets"][0]["libraryId"], id);
    assert_eq!(
        bridge::objects(&f.db, &f.project, "SoundCue")?["objects"][0]["kind"],
        "SoundCue"
    );
    Ok(())
}

fn extraction_fixture() -> Af<(Fixture, Editor, String)> {
    let f = data()?;
    let editor = Editor::open(&f.db, &f.project)?;
    let mut status = bridge::read_json(&editor.root.join("status.json"))?;
    status["batchExtraction"] = json!(true);
    fs::write(editor.root.join("status.json"), status.to_string())?;
    fs::create_dir(editor.root.join("selections"))?;
    let library = catalog::get(&f.db, &f.asset)?.library_id;
    Ok((f, editor, library))
}

#[test]
fn editor_handoff_is_scoped_idempotent_and_automatically_indexes() -> Af<()> {
    let (mut f, editor, library) = extraction_fixture()?;
    let mut first = Value::Null;
    for iteration in 0..4 {
        let id = fresh_id();
        let selection = json!({"requestId":id,"mode":"all","sessionId":editor.status.session_id,
            "expiresAt":now()+120,"sourcePaths":["/Game/Fab"],"outputRoot":"D:/"});
        fs::write(
            editor.root.join(format!("selections/{id}.json")),
            selection.to_string(),
        )?;
        extraction::handoff(&f.db, &id)?;
        extraction::handoff(&f.db, &id)?;
        let event = extraction::sync(&mut f.db)?;
        assert_eq!(event["state"], "running");
        let cmd = bridge::read_json(&editor.root.join(format!("inbox/{id}.json")))?;
        assert_eq!(cmd["operation"], "export_batch");
        let stage = PathBuf::from(string(&cmd, "outputRoot")?);
        let lib = catalog::library_root(&f.db, &library)?;
        assert_eq!(stage, lib.join(".assetforge").join(&id));
        fs::create_dir(stage.join("payload"))?;
        fs::write(stage.join("payload/M.uasset"), b"data")?;
        let doc = json!({"schemaVersion":"3","engineVersion":editor.status.engine_version,
             "mode":"all","sourcePaths":["/Game/Fab"],"assets":[{"libraryRelative":"M.uasset",
             "ueClass":"Material","assetPath":"/Game/Fab/M.M","status":"preserved","bytes":4}]});
        fs::write(
            stage.join("payload").join(ue_index::MANIFEST),
            doc.to_string(),
        )?;
        fs::write(editor.root.join(format!("outbox/{id}.json")),json!({
            "requestId":id,"operation":"export_batch","schemaVersion":"2","engineVersion":editor.status.engine_version,
            "sessionId":editor.status.session_id,"ok":true,"total":1,"directExports":0,"preservedPackages":1,"failed":0
        }).to_string())?;
        let event = extraction::sync(&mut f.db)?;
        assert_eq!(event["state"], "succeeded", "{event}");
        assert_eq!(event["result"]["counts"], json!({"material":1}));
        assert_eq!(event["result"]["reused"], iteration == 1 || iteration == 3);
        if iteration == 0 {
            first = event["result"]["folder"].clone();
        }
        assert_eq!(event["result"]["folder"] == first, iteration < 2);
        let existing = lib.join(first.as_str().unwrap()).join("M.uasset");
        if iteration == 1 {
            fs::write(&existing, b"edit")?;
        }
        if iteration == 2 {
            assert_eq!(fs::read(&existing)?, b"edit");
        }
        assert_eq!(
            catalog::search(&f.db, &json!({"kind":"material"}))?["total"],
            if iteration < 2 { 1 } else { 2 }
        );
        assert!(catalog::get(&f.db, &f.asset).is_ok());
        assert!(!stage.exists());
    }
    Ok(())
}

#[test]
fn incremental_scan_preserves_neighbors_and_unrelated_ue_metadata() -> Af<()> {
    let mut f = data()?;
    let root = f.root.path().join("素材 库");
    let manifest = json!({"schemaVersion":"3","assets":[{"status":"preserved","libraryRelative":"Saved/M.uasset",
        "ueClass":"Material","assetPath":"/Game/Saved/M.M"}]});
    for name in ["UE/import", "UE/import-2"] {
        let folder = root.join(name);
        fs::create_dir_all(folder.join("Saved"))?;
        fs::write(folder.join("Saved/M.uasset"), b"abc")?;
        fs::write(folder.join(ue_index::MANIFEST), manifest.to_string())?;
    }
    assert_eq!(catalog::scan(&mut f.db, &root)?["count"], 3);
    fs::write(root.join("photo.png"), b"not in the batch")?;
    fs::remove_file(root.join("UE/import/Saved/M.uasset"))?;
    fs::write(root.join("UE/import/updated.wav"), b"new")?;
    assert_eq!(
        catalog::scan_batch(&mut f.db, &root, "UE/import")?["count"],
        1
    );
    assert_eq!(catalog::search(&f.db, &json!({}))?["total"], 3);
    let neighbors = catalog::search(&f.db, &json!({"kind":"material"}))?;
    assert_eq!(neighbors["total"], 1);
    assert_eq!(neighbors["assets"][0]["ueClass"], "Material");
    assert_eq!(
        neighbors["assets"][0]["relativePath"],
        "UE/import-2/Saved/M.uasset"
    );
    assert!(catalog::scan_batch(&mut f.db, &root, "UE/../other").is_err());
    assert!(catalog::scan_batch(&mut f.db, &root, "outside").is_err());
    assert_eq!(catalog::scan(&mut f.db, &root)?["count"], 4);
    Ok(())
}

#[test]
fn abandoned_editor_job_does_not_block_following_extractions() -> Af<()> {
    let (mut f, editor, library) = extraction_fixture()?;
    let input =
        json!({"projectId":f.project,"libraryId":library,"mode":"all","sourcePaths":["/Game/Fab"]});
    let req = extraction::start(&f.db, &input)?;
    let id = string(&req, "id")?;
    assert_eq!(extraction::sync(&mut f.db)?["state"], "running");
    let status_path = editor.root.join("status.json");
    let mut status = bridge::read_json(&status_path)?;
    let old = now() - 360;
    status["unixTime"] = json!(old);
    fs::write(&status_path, status.to_string())?;
    fs::rename(
        editor.root.join(format!("inbox/{id}.json")),
        editor.root.join(format!("inbox/{id}.json.processing")),
    )?;
    f.db.execute(
        "UPDATE extractions SET result=? WHERE id=?",
        rusqlite::params![json!({"started":old}).to_string(), id],
    )?;
    assert_eq!(extraction::sync(&mut f.db)?["state"], "failed");
    assert!(editor.root.join(format!("outbox/{id}.cancel")).exists());
    status["unixTime"] = json!(now());
    fs::write(status_path, status.to_string())?;
    extraction::start(&f.db, &input)?;
    assert_eq!(extraction::sync(&mut f.db)?["state"], "running");
    Ok(())
}

#[test]
fn reject_stale_unauthorized_and_ambiguous_selections() -> Af<()> {
    let (mut f, editor, library) = extraction_fixture()?;
    let id = fresh_id();
    let file = editor.root.join(format!("selections/{id}.json"));
    fs::write(
        &file,
        json!({"requestId":id,"sessionId":editor.status.session_id,"mode":"all",
        "expiresAt":now()-1,"sourcePaths":["/Game"]})
        .to_string(),
    )?;
    extraction::handoff(&f.db, &id)?;
    assert_eq!(extraction::sync(&mut f.db)?["state"], "failed");
    assert!(!editor.root.join(format!("inbox/{id}.json")).exists());
    assert!(extraction::start(&f.db,&json!({"projectId":f.project,"libraryId":library,"mode":"all","sourcePaths":["/Game/../bad"]})).is_err());
    assert!(extraction::start(
        &f.db,
        &json!({"projectId":f.project,"libraryId":"D:/","mode":"all","sourcePaths":["/Game"]})
    )
    .is_err());
    assert!(extraction::start(&f.db,&json!({"projectId":f.project,"libraryId":library,"mode":"all","sourcePaths":["/Game"],"assetPaths":["/Game/A.A"]})).is_err());
    let other = f.root.path().join("second");
    fs::create_dir(&other)?;
    catalog::scan(&mut f.db, &other)?;
    assert!(extraction::target(&f.db, &f.project)?.is_none());
    let id = fresh_id();
    fs::write(
        editor.root.join(format!("selections/{id}.json")),
        json!({"requestId":id,"sessionId":editor.status.session_id,
        "mode":"all","expiresAt":now()+120,"assetPaths":["/Game/A.A"]})
        .to_string(),
    )?;
    extraction::handoff(&f.db, &id)?;
    assert_eq!(extraction::sync(&mut f.db)?["state"], "choosing");
    extraction::action(
        &f.db,
        &json!({"action":"choose","id":id,"libraryId":library}),
    )?;
    assert_eq!(extraction::target(&f.db, &f.project)?, Some(library));
    assert_eq!(extraction::sync(&mut f.db)?["state"], "running");
    extraction::action(&f.db, &json!({"action":"cancel","id":id}))?;
    assert!(editor.root.join(format!("outbox/{id}.cancel")).exists());
    Ok(())
}

#[test]
fn native_thumbnail_is_optional_bounded_and_never_indexed_as_a_separate_asset() -> Af<()> {
    let mut f = data()?;
    let root = f.root.path().join("素材 库");
    let cache = root.join(".assetforge");
    fs::create_dir(&cache)?;
    fs::write(root.join("Graph.uasset"), b"material")?;
    let doc = json!({"schemaVersion":"3","assets":[{
        "status":"preserved","libraryRelative":"Graph.uasset","thumbnail":"png",
        "assetPath":"/Game/Graph.Graph","ueClass":"Material"
    }]});
    fs::write(root.join(ue_index::MANIFEST), doc.to_string())?;
    let path = cache.join("Graph.uasset.png");
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(&128u32.to_be_bytes());
    png.extend_from_slice(&128u32.to_be_bytes());
    fs::write(&path, &png)?;
    assert_eq!(catalog::scan(&mut f.db, &root)?["count"], 2);
    let id = catalog::search(&f.db, &json!({"kind":"material"}))?["assets"][0]["id"].clone();
    let args = json!({"assetId":id});
    let output = control::call(&f.db, "get_asset_thumbnail", &args)?;
    assert!(string(&output, "imageUrl")?.starts_with("data:image/png;base64,"));
    png[16..20].copy_from_slice(&4096u32.to_be_bytes());
    fs::write(&path, &png)?;
    assert_eq!(
        control::call(&f.db, "get_asset_thumbnail", &args)?["cached"],
        false
    );
    fs::remove_file(path)?;
    assert_eq!(
        control::call(&f.db, "get_asset_thumbnail", &args)?["cached"],
        false
    );
    Ok(())
}

#[test]
fn reviewed_ue_bundles_deduplicate_maps_and_reject_modified_files() -> Af<()> {
    let mut f = data()?;
    let root = f.root.path().join("素材 库");
    let dir = root.join("UE/Batch");
    fs::create_dir_all(&dir)?;
    for name in ["A.fbx", "B.fbx", "Shared.tga", "Standalone.tga"] {
        fs::write(dir.join(name), name.as_bytes())?;
    }
    let doc = json!({"schemaVersion":"3","assets":[
        {"libraryRelative":"A.fbx","status":"exported","assetPath":"/Game/A.A","ueClass":"StaticMesh","textures":["Shared.tga"]},
        {"libraryRelative":"B.fbx","status":"exported","assetPath":"/Game/B.B","ueClass":"StaticMesh","textures":["Shared.tga"]}
    ]});
    fs::write(dir.join(ue_index::MANIFEST), doc.to_string())?;
    catalog::scan(&mut f.db, &root)?;
    let list = catalog::search(&f.db, &json!({"kind":"static_mesh"}))?;
    assert_eq!(list["total"], 2);
    let mut req = json!({"assetIds":[list["assets"][0]["id"],list["assets"][1]["id"]],
        "projectId":f.project,"target":"/Game/Preview"});
    let basic = plans::prepare(&f.db, "import", &req, "desktop")?;
    assert_eq!(basic["items"].as_array().unwrap().len(), 2);
    assert!(basic["linkedTextureIds"].is_null());
    req["includeTextures"] = json!(true);
    let plan = mcp::call(&f.db, "prepare_import_plan", &req, true, "mcp")?;
    assert_eq!(plan["items"].as_array().unwrap().len(), 3);
    assert_eq!(
        plan["linkedTextureIds"],
        json!([plan["items"][0]["assetId"]])
    );
    assert_eq!(plan["items"][0]["name"], "UE/Batch/Shared.tga");
    let id = string(&plan, "id")?;
    assert_eq!(
        plans::validate(&f.db, id)?["requiresUserConfirmation"],
        true
    );
    req["target"] = json!("AF_Test");
    let plugin = mcp::call(&f.db, "prepare_content_plugin", &req, true, "mcp")?;
    assert_eq!(plugin["items"].as_array().unwrap().len(), 3);
    fs::write(dir.join("Standalone.tga"), b"unrelated")?;
    plans::validate(&f.db, id)?;
    fs::write(dir.join("Shared.tga"), b"changed")?;
    assert!(plans::validate(&f.db, id).is_err());
    assert!(plans::validate(&f.db, string(&plugin, "id")?).is_err());
    Ok(())
}

#[test]
fn binary_fbx_reads_only_declared_media_paths_for_both_offset_sizes() -> Af<()> {
    fn node(
        buf: &mut Vec<u8>,
        width: usize,
        key: &str,
        data: &[u8],
        children: impl FnOnce(&mut Vec<u8>),
    ) {
        let start = buf.len();
        buf.resize(start + 3 * width, 0);
        buf[start + width] = u8::from(!data.is_empty());
        buf[start + width * 2..start + width * 3]
            .copy_from_slice(&(data.len() as u64).to_le_bytes()[..width]);
        buf.push(key.len() as u8);
        buf.extend_from_slice(key.as_bytes());
        buf.extend_from_slice(data);
        children(buf);
        let end = (buf.len() as u64).to_le_bytes();
        buf[start..start + width].copy_from_slice(&end[..width]);
    }
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("fixture.fbx");
    for (version, w) in [(7400_u32, 4), (7500, 8)] {
        let mut file = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
        file.extend_from_slice(&version.to_le_bytes());
        node(&mut file, w, "Objects", &[], |file| {
            for (kind, name) in [
                ("Geometry", "ignore.png"),
                ("Video", r"Maps\diffuse.png"),
                ("Texture", "../normal.tga"),
                ("Texture", "D:/orphan.jpg"),
            ] {
                node(file, w, kind, &[], |file| {
                    let mut prop = vec![b'S'];
                    prop.extend_from_slice(&(name.len() as u32).to_le_bytes());
                    prop.extend_from_slice(name.as_bytes());
                    node(file, w, "RelativeFilename", &prop, |_| {});
                });
            }
        });
        fs::write(&path, &file)?;
        assert_eq!(
            fbx::texture_paths(&path)?.into_iter().collect::<Vec<_>>(),
            ["../normal.tga", "Maps/diffuse.png"]
        );
        file[27..27 + w].fill(0xff);
        fs::write(&path, &file)?;
        assert!(fbx::texture_paths(&path).is_err());
    }
    Ok(())
}

#[test]
fn shared_maps_live_under_their_models_and_standalone_textures_stay_visible() -> Af<()> {
    let mut f = data()?;
    let root = f.root.path().join("素材 库");
    let dir = root.join("UE/One");
    fs::create_dir_all(dir.join("Textures"))?;
    for name in [
        "Mesh.fbx",
        "Other.fbx",
        "Textures/Shared.tga",
        "Textures/Standalone.tga",
    ] {
        fs::write(dir.join(name), b"test")?;
    }
    let doc = json!({"schemaVersion":"3","assets":[
        {"libraryRelative":"Mesh.fbx","status":"exported","assetPath":"/Game/M.M","ueClass":"StaticMesh",
            "textures":["Textures/Shared.tga","Textures/Shared.tga","Textures/Missing.tga","../Other/Textures/Shared.tga"]},
        {"libraryRelative":"Other.fbx","status":"exported","assetPath":"/Game/N.N","ueClass":"SkeletalMesh","textures":["Textures/Shared.tga"]},
        {"libraryRelative":"Textures/Standalone.tga","status":"exported","assetPath":"/Game/S.S","ueClass":"Texture2D"}
    ]});
    fs::write(dir.join(ue_index::MANIFEST), doc.to_string())?;
    let summary = catalog::scan(&mut f.db, &root)?;
    let lib = string(&summary, "libraryId")?;
    assert_eq!(summary["count"], 4);
    assert_eq!(summary["attachedTextures"], 1);
    let all = catalog::search(&f.db, &json!({"libraryId":lib}))?;
    assert_eq!(all["total"], 4);
    let gallery = catalog::libraries(&f.db, true)?;
    assert_eq!(gallery[0]["count"], 4);
    assert_eq!(gallery[0]["attachedTextures"], 1);
    assert_eq!(gallery[0]["bytes"], 19);
    assert_eq!(
        catalog::search(&f.db, &json!({"kind":"texture"}))?["total"],
        2
    );
    let by_name = catalog::search(&f.db, &json!({"query":"Shared.tga"}))?;
    assert_eq!(by_name["total"], 2);
    assert_eq!(
        catalog::search(&f.db, &json!({"kind":"texture","query":"Shared.tga"}))?["total"],
        0
    );
    let mut texture = Value::Null;
    for model in by_name["assets"].as_array().unwrap() {
        assert_eq!(model["textureCount"], 1);
        let manifest = mcp::call(
            &f.db,
            "get_asset_manifest",
            &json!({"assetId":model["id"]}),
            false,
            "mcp",
        )?;
        let maps = manifest["textures"].as_array().unwrap();
        assert_eq!(maps.len(), 1);
        assert_eq!(maps[0]["modelCount"], 2);
        if !texture.is_null() {
            assert_eq!(maps[0]["id"], texture);
        }
        texture = maps[0]["id"].clone();
    }
    let located = catalog::locate(&f.db, &json!({"assetIds":[texture]}))?;
    assert_eq!(located["owner"]["name"], "Mesh");
    assert_eq!(located["chosen"][0]["id"], texture);
    assert_eq!(located["total"], 4);
    assert!(located["assets"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["id"] != texture));
    // The exact same name in a separate batch is an independent asset.
    fs::create_dir_all(root.join("UE/Other/Textures"))?;
    fs::write(root.join("UE/Other/Textures/Shared.tga"), b"elsewhere")?;
    assert_eq!(
        catalog::scan_batch(&mut f.db, &root, "UE/Other")?["count"],
        1
    );
    assert_eq!(
        catalog::search(&f.db, &json!({"kind":"texture","query":"Shared.tga"}))?["total"],
        1
    );
    // Removing one model must not detach the shared file from the other.
    fs::remove_file(dir.join("Mesh.fbx"))?;
    assert_eq!(
        catalog::scan_batch(&mut f.db, &root, "UE/One")?["attachedTextures"],
        1
    );
    assert_eq!(
        catalog::locate(&f.db, &json!({"assetIds":[texture]}))?["owner"]["name"],
        "Other"
    );
    fs::remove_file(dir.join("Other.fbx"))?;
    assert_eq!(
        catalog::scan_batch(&mut f.db, &root, "UE/One")?["attachedTextures"],
        0
    );
    assert_eq!(
        catalog::search(&f.db, &json!({"kind":"texture","query":"Shared.tga"}))?["total"],
        2
    );
    assert_eq!(fs::read(dir.join("Textures/Shared.tga"))?, b"test");
    Ok(())
}

#[test]
fn external_materials_only_attach_declared_images_and_maintain_page_offsets() -> Af<()> {
    let mut f = data()?;
    let root = f.root.path().join("素材 库");
    fs::write(root.join("a independent.png"), b"free")?;
    fs::write(root.join("a normal.jpg"), b"normal")?;
    fs::write(root.join("a.tga"), b"color")?;
    fs::write(root.join("Hammer.obj"), b"mtllib Hammer.mtl\n")?;
    fs::write(
        root.join("Hammer.mtl"),
        b"map_Kd a.tga\nbump a normal.jpg\n",
    )?;
    fs::write(
        root.join("Door.gltf"),
        br#"{"images":[{"uri":"missing.png"},{"uri":"a%20normal.jpg"}]}"#,
    )?;
    fs::write(root.join("Boat.fbx"),b"; FBX 7.4.0 project file\n RelativeFilename: \"a.tga\"\n FileName: \"D:\\outside\\test.png\"\n")?;
    for i in 0..56 {
        fs::write(root.join(format!("mesh{i}.fbx")), b"no media")?;
    }
    let scan = catalog::scan(&mut f.db, &root)?;
    assert_eq!(scan["attachedTextures"], 2);
    assert_eq!(scan["count"], 61);
    let free = catalog::search(&f.db, &json!({"kind":"texture"}))?;
    assert_eq!(free["total"], 2);
    assert_eq!(free["assets"][0]["name"], "a independent");
    let maps = catalog::search(&f.db, &json!({"query":"a normal.jpg"}))?;
    assert_eq!(maps["total"], 2);
    let owner = catalog::search(&f.db, &json!({"query":"Boat.fbx"}))?;
    assert_eq!(owner["assets"][0]["textureCount"], 1);
    let found = catalog::locate(&f.db, &json!({"assetIds":[f.asset]}))?;
    assert_eq!(found["offset"], 60);
    assert_eq!(found["assets"][0]["id"], f.asset);
    Ok(())
}

#[test]
fn texture_proxy_only_affects_preview() -> Af<()> {
    let mut f = data()?;
    let dir = f.root.path().join("素材 库");
    let path = dir.join("Tex.tga");
    let mut header = [0u8; 18];
    header[2] = 2;
    header[16] = 24;
    header[13] = 8;
    header[14] = 2;
    let mut bytes = Vec::from(header);
    bytes.resize(18 + 2048 * 2 * 3, 42);
    fs::write(&path, &bytes)?;
    preview::build_proxy(&path)?;
    fs::write(dir.join("Model.fbx"), b"fbx")?;
    fs::write(dir.join(ue_index::MANIFEST),json!({"schemaVersion":"3","assets":[
        {"ueClass":"StaticMesh","assetPath":"/Game/B.B","status":"exported","libraryRelative":"Model.fbx","textures":["Tex.tga"]},
        {"ueClass":"Texture2D","assetPath":"/Game/Tex.Tex","status":"exported","libraryRelative":"Tex.tga"}
    ]}).to_string())?;
    let summary = catalog::scan(&mut f.db, &dir)?;
    assert_eq!(summary["count"], 2);
    assert_eq!(summary["attachedTextures"], 1);
    let id = catalog::search(&f.db, &json!({"kind":"static_mesh"}))?["assets"][0]["id"].clone();
    let report = preview::files(&f.db, &json!({"assetId":id}))?;
    let texture = catalog::textures(&f.db, id.as_str().unwrap())?[0]["id"].clone();
    assert_eq!(
        catalog::search(&f.db, &json!({"query":"Tex.tga"}))?["assets"][0]["id"],
        id
    );
    assert_eq!(
        catalog::search(&f.db, &json!({"kind":"texture"}))?["total"],
        1
    );
    let card = preview::files(&f.db, &json!({"assetId":texture,"thumbnail":true}))?;
    assert_eq!(card.report["edge"], 1024);
    assert_eq!(
        preview::files(&f.db, &json!({"assetId":texture}))?.report["edge"],
        2048
    );
    assert_eq!(report.report["proxies"], 1);
    assert_eq!(report.report["edge"], 1024);
    assert_eq!(fs::read(path)?, bytes);
    assert_eq!(
        catalog::dependency_hashes(&f.db, &catalog::get(&f.db, id.as_str().unwrap())?)?[0]
            ["sha256"],
        catalog::digest(&bytes)
    );
    Ok(())
}

#[test]
#[ignore]
fn isolated_extraction_workspace() -> Af<()> {
    let profile = std::env::var("ASSETFORGE_QA_PROFILE")?;
    assert!(profile.starts_with("qa-") && bridge::valid_id(&profile[3..]));
    PROFILE.set(profile.clone()).unwrap();
    let db_file = database_path()?;
    assert!(!db_file.exists());
    let project = dunce::canonicalize(std::env::var("ASSETFORGE_TEST_PROJECT")?)?;
    assert_eq!(project.file_name().unwrap(), "ForgeCheck.uproject");
    let root = project.parent().unwrap().parent().unwrap().join(&profile);
    fs::create_dir(&root)?;
    let mut db = catalog::open(&db_file)?;
    catalog::scan(&mut db, &root)?;
    let conn = bridge::connect(&mut db, &project)?;
    assert!(conn["total"].as_i64().unwrap() > 0);
    Ok(())
}

fn data() -> Af<Fixture> {
    let root = tempfile::tempdir()?;
    let mut db = catalog::open(&root.path().join("index.sqlite"))?;
    let source = root.path().join("素材 库");
    fs::create_dir(&source)?;
    fs::write(source.join("test.png"), b"abc")?;
    let lib = catalog::scan(&mut db, &source)?;
    let results = catalog::search(&db, &json!({"libraryId":lib["libraryId"]}))?;
    let asset = results["assets"][0]["id"].as_str().unwrap().to_string();
    let project = root.path().join("Project");
    let bridge = project.join("Saved/AssetForgeBridge");
    for sub in ["inbox", "outbox"] {
        fs::create_dir_all(bridge.join(sub))?;
    }
    let file = project.join("Test.uproject");
    fs::write(&file, br#"{"FileVersion":3}"#)?;
    let info = json!({"schemaVersion":"2","bridgeVersion":"0.2.0","engineVersion":"5.7.4","projectFile":file,
                    "sessionId":fresh_id(),"online":true,"unixTime":now()});
    fs::write(bridge.join("status.json"), info.to_string())?;
    let project = catalog::path_id(&file);
    db.execute(
        "INSERT INTO projects VALUES (?1,?2,'5.7.4',?3)",
        rusqlite::params![project, file.to_string_lossy(), now()],
    )?;
    Ok(Fixture {
        db,
        root,
        asset,
        project,
    })
}

fn args(f: &Fixture) -> Value {
    json!({"projectId":f.project,"assetIds":[f.asset],"target":"/Game/Props"})
}

#[test]
fn concurrent_first_open_initializes_the_catalog() -> Af<()> {
    let root = tempfile::tempdir()?;
    for attempt in 0..4 {
        let path = root.path().join(format!("fresh-{attempt}.sqlite"));
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| -> Af<()> {
            let workers: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| -> Af<()> {
                        start.wait();
                        let db = catalog::open(&path)?;
                        let mode: String = db.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
                        assert_eq!(mode, "wal");
                        let keys: bool = db.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
                        assert!(keys);
                        assert_eq!(catalog::libraries(&db, true)?, json!([]));
                        Ok(())
                    })
                })
                .collect();
            for worker in workers {
                worker.join().expect("catalog worker panicked")?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn ui_permissions_and_command_validation_are_independent() -> Af<()> {
    let f = data()?;
    let ui = mcp::Access {
        ui: true,
        plans: false,
    };
    let tools = mcp::tools(ui);
    assert!(tools.iter().any(|t| t["name"] == "preview_asset"));
    assert!(!tools.iter().any(|t| t["name"] == "prepare_import_plan"));
    assert!(!mcp::tools(true)
        .iter()
        .any(|t| t["name"] == "preview_asset"));
    for name in [
        "execute_plan",
        "cancel_plan",
        "forget_library",
        "open_path",
        "eval",
        "install_bridge",
    ] {
        assert!(control::validate(name, &json!({})).is_err());
    }
    for args in [
        json!({"assetId":f.asset,"zoom":5}),
        json!({"assetId":f.asset,"angle":"script"}),
        json!({"assetId":f.asset,"manual":true}),
        json!({"assetId":f.asset,"path":"C:/other.png"}),
    ] {
        assert!(control::validate("preview_asset", &args).is_err());
    }
    control::validate(
        "preview_asset",
        &json!({"assetId":f.asset,"zoom":1.5,"angle":"front","capture":true}),
    )?;
    assert!(control::validate("select_assets", &json!({"assetIds":[f.asset,f.asset]})).is_err());
    control::validate("select_assets", &json!({"assetIds":[]}))?;
    assert!(mcp::call(
        &f.db,
        "get_asset_thumbnail",
        &json!({"assetId":f.asset}),
        false,
        "mcp"
    )
    .is_err());
    assert_eq!(
        mcp::call(
            &f.db,
            "get_asset_thumbnail",
            &json!({"assetId":f.asset}),
            ui,
            "mcp"
        )?["cached"],
        false
    );
    Ok(())
}

#[test]
fn locate_selection_beyond_first_page() -> Af<()> {
    let mut f = data()?;
    let root = f.root.path().join("素材 库");
    for i in 0..123 {
        fs::write(root.join(format!("mesh_{i:03}.obj")), b"v 0 0 0")?;
    }
    catalog::scan(&mut f.db, &root)?;
    let found = catalog::locate(&f.db, &json!({"assetIds":[f.asset]}))?;
    assert_eq!(found["offset"], 120);
    assert_eq!(found["assets"][3]["id"], f.asset);
    assert_eq!(found["chosen"][0]["id"], f.asset);
    Ok(())
}

// Explicit smoke-test setup for the real WebView. Never seed the user's default catalog.
#[test]
#[ignore]
fn isolated_preview_workspace() -> Af<()> {
    let profile = std::env::var("ASSETFORGE_QA_PROFILE")?;
    assert!(profile.starts_with("qa-") && bridge::valid_id(&profile[3..]));
    PROFILE
        .set(profile)
        .expect("test process requires a fresh profile");
    let file = database_path()?;
    assert!(!file.exists());
    let mut db = catalog::open(&file)?;
    let root = dunce::canonicalize(std::env::var("ASSETFORGE_TEST_ROOT")?)?.join("Samples");
    let summary = catalog::scan(&mut db, &root)?;
    println!("Standalone test workspace {}", summary);
    assert!(summary["count"].as_u64().unwrap() >= 4);
    Ok(())
}

#[test]
fn index_keeps_identity_and_refreshes_content() -> Af<()> {
    let mut f = data()?;
    assert!(catalog::get(&f.db, &f.asset)?.content_hash.is_none());
    let first = catalog::inspect(&f.db, &f.asset)?;
    assert_eq!(
        first.content_hash.unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let dir = f.root.path().join("素材 库");
    fs::write(dir.join("test.png"), b"new")?;
    fs::create_dir(dir.join(".git"))?;
    fs::write(dir.join(".git/ignored.png"), b"a")?;
    assert_eq!(catalog::scan(&mut f.db, &dir)?["count"], 1);
    assert_eq!(
        catalog::inspect(&f.db, &f.asset)?.content_hash.unwrap(),
        catalog::digest(b"new")
    );
    let db = catalog::open(&f.root.path().join("index.sqlite"))?;
    assert_eq!(catalog::search(&db, &json!({"query":"TEST"}))?["total"], 1);
    assert_eq!(catalog::get(&db, &f.asset)?.id, f.asset);
    assert!(catalog::directory(dir.ancestors().last().unwrap()).is_err());
    Ok(())
}

#[test]
fn no_implicit_file_or_editor_access() -> Af<()> {
    let f = data()?;
    assert!(catalog::checked_child(f.root.path(), Path::new("../file")).is_err());
    let ed = Editor::open(&f.db, &f.project)?;
    assert!(ed.submit("../escape", json!({})).is_err());
    let id = fresh_id();
    ed.submit(&id, json!({"operation":"ping"}))?;
    assert!(ed.submit(&id, json!({"operation":"ping"})).is_err());
    fs::write(
        ed.root.join(format!("outbox/{id}.json")),
        br#"{"sessionId":"stale"}"#,
    )?;
    assert!(ed.wait(&id, "ping", 0).is_err());
    let path = ed.root.join("status.json");
    let mut status: Value = serde_json::from_slice(&fs::read(&path)?)?;
    status["unixTime"] = json!(now() - 120);
    fs::write(path, status.to_string())?;
    assert!(Editor::open(&f.db, &f.project).is_err());
    Ok(())
}

#[test]
fn preview_accounts_for_external_buffers_textures_and_geometry() -> Af<()> {
    let mut f = data()?;
    let dir = f.root.path().join("素材 库");
    let blob = fs::File::create(dir.join("mesh.bin"))?;
    blob.set_len(50 * 1024 * 1024)?;
    let manifest = json!({"buffers":[{"uri":"mesh.bin"}],"images":[{"uri":"test.png"}],
        "accessors":[{"count":3_600_000}],"meshes":[{"primitives":[{"indices":0}]}]});
    fs::write(dir.join("mesh.gltf"), manifest.to_string())?;
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(&8192u32.to_be_bytes());
    png.extend_from_slice(&8192u32.to_be_bytes());
    fs::write(dir.join("test.png"), png)?;
    catalog::scan(&mut f.db, &dir)?;
    let id = catalog::search(&f.db, &json!({"query":"gltf"}))?["assets"][0]["id"].clone();
    let result = preview::files(&f.db, &json!({"assetId":id}))?;
    assert!(!result.allowed);
    assert_eq!(result.report["triangles"], 1_200_000);
    assert_eq!(result.report["edge"], 8192);
    assert_eq!(result.report["pixels"], 8192 * 8192);
    assert!(result.report["bytes"].as_u64().unwrap() > 50 * 1024 * 1024);
    assert!(preview::files(&f.db, &json!({"assetId":id,"manual":true}))?.allowed);
    assert!(!preview::files(&f.db, &json!({"assetId":id,"manual":true,"thumbnail":true}))?.allowed);
    assert!(!preview::files(&f.db, &json!({"assetId":f.asset}))?.allowed);
    Ok(())
}

#[test]
fn thumbnails_are_bounded_and_bound_to_current_scan() -> Af<()> {
    let mut f = data()?;
    let arg = json!({"assetId":f.asset});
    let image = preview::files(&f.db, &arg)?;
    let read = json!({"assetIds":[f.asset]});
    let mut save =
        json!({"assetId":f.asset,"key":image.report["key"],"url":"https://example.invalid/image"});
    assert!(preview::save(&f.db, &save).is_err());
    save["url"] =
        json!("data:image/webp;base64,UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA");
    assert_eq!(preview::save(&f.db, &save)?["saved"], true);
    let db = catalog::open(&f.root.path().join("index.sqlite"))?;
    assert_eq!(preview::cached(&db, &read)?[&f.asset], save["url"]);
    let root = f.root.path().join("素材 库");
    catalog::scan(&mut f.db, &root)?;
    assert_eq!(preview::cached(&db, &read)?[&f.asset], save["url"]);
    fs::write(root.join("test.png"), b"updated source")?;
    assert!(preview::files(&db, &arg).is_err());
    catalog::scan(&mut f.db, &root)?;
    assert_eq!(preview::save(&db, &save)?["saved"], false);
    assert_eq!(preview::cached(&db, &read)?, json!({}));
    assert!(mcp::call(&db, "save_thumbnail", &save, true, "mcp").is_err());
    Ok(())
}

#[test]
fn dependency_changes_block_the_plan() -> Af<()> {
    let mut f = data()?;
    let dir = f.root.path().join("素材 库");
    fs::write(dir.join("test.gltf"), br#"{"images":[{"uri":"test.png"}]}"#)?;
    catalog::scan(&mut f.db, &dir)?;
    let asset = catalog::search(&f.db, &json!({"query":"gltf"}))?["assets"][0]["id"].clone();
    let plan = plans::prepare(
        &f.db,
        "import",
        &json!({"projectId":f.project,"assetIds":[asset],"target":"/Game/Models"}),
        "desktop",
    )?;
    let id = string(&plan, "id")?;
    assert!(plans::validate(&f.db, id).is_ok());
    fs::write(dir.join("test.png"), b"xyz")?;
    assert!(plans::validate(&f.db, id).is_err());
    assert_eq!(plans::execute(&mut f.db, id)?["state"], "failed");
    assert_eq!(
        fs::read_dir(f.root.path().join("Project/Saved/AssetForgeBridge/inbox"))?.count(),
        0
    );
    fs::write(
        dir.join("test.gltf"),
        br#"{"images":[{"uri":"%2e%2e/out.png"}]}"#,
    )?;
    let a = catalog::get(&f.db, asset.as_str().unwrap())?;
    assert!(catalog::dependencies(&f.db, &a).is_err());
    Ok(())
}

#[test]
fn agent_has_no_write_tool_and_plans_need_approval() -> Af<()> {
    let mut f = data()?;
    let input = args(&f);
    for method in [
        "execute_plan",
        "install_bridge",
        "connect_ue",
        "scan_library",
        "bridge_send_command",
    ] {
        assert!(mcp::call(&f.db, method, &input, true, "mcp").is_err());
    }
    assert!(mcp::call(&f.db, "prepare_import_plan", &input, false, "mcp").is_err());
    assert!(mcp::call(&f.db, "search_assets", &json!({"root":"/"}), true, "mcp").is_err());
    for bad in [
        "/GameBad",
        "/Game/../Hidden",
        "/Game//Props",
        "/Game\\Path",
        "D:/",
    ] {
        let mut invalid = args(&f);
        invalid["target"] = json!(bad);
        assert!(plans::prepare(&f.db, "import", &invalid, "mcp").is_err());
    }
    let plan = mcp::call(&f.db, "prepare_import_plan", &input, true, "mcp")?;
    assert_eq!(plan["state"], "pending");
    assert!(plan.get("sessionId").is_none());
    let id = string(&plan, "id")?;
    assert_eq!(
        fs::read_dir(f.root.path().join("Project/Saved/AssetForgeBridge/inbox"))?.count(),
        0
    );
    assert_eq!(plans::cancel(&f.db, id)?["state"], "cancelled");
    assert!(plans::execute(&mut f.db, id).is_err());
    Ok(())
}

#[test]
fn mcp_stdio_framing_and_readonly_default() -> Af<()> {
    let f = data()?;
    let frames=concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-11-25\"}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"search_assets\",\"arguments\":{}}}\n",
        "invalid\n",
        "{\"jsonrpc\":\"2.0\",\"id\":\"s\",\"method\":\"ping\"}\n");
    let mut buffer = vec![];
    mcp::serve(&f.db, false, Cursor::new(frames), &mut buffer)?;
    let output = String::from_utf8(buffer)?;
    let lines = output
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<Value>, _>>()?;
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0]["result"]["protocolVersion"], "2025-11-25");
    assert!(!output.contains("prepare_import_plan") && !output.contains("素材 库"));
    assert_eq!(lines[2]["result"]["structuredContent"]["total"], 1);
    assert_eq!(lines[3]["error"]["code"], -32700);
    assert_eq!(lines[4]["id"], "s");
    Ok(())
}

#[test]
fn only_verified_receipts_enable_reuse_after_restart() -> Af<()> {
    let mut f = data()?;
    let input = args(&f);
    let plan = plans::prepare(&f.db, "import", &input, "mcp")?;
    let id = string(&plan, "id")?;
    let editor = Editor::open(&f.db, &f.project)?;
    f.db.execute("UPDATE plans SET state='running' WHERE id=?", [id])?;
    let out = json!({"schemaVersion":"2","requestId":id,"sessionId":editor.status.session_id,"engineVersion":"5.7.4",
        "operation":"import","ok":true,"results":[{"status":"imported","sha256":plan["items"][0]["sha256"],"objectPaths":["/Game/Props/test.test"]}]});
    fs::write(
        editor.root.join(format!("outbox/{id}.json")),
        out.to_string(),
    )?;
    assert!(plans::reconcile(&mut f.db, id).is_err());
    assert_eq!(plans::bindings(&f.db, &f.asset)?["bindings"], json!([]));
    let dir = f.root.path().join("Project/Content/Props");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("test.uasset"), b"test fixture")?;
    let mut db = catalog::open(&f.root.path().join("index.sqlite"))?;
    assert_eq!(plans::reconcile(&mut db, id)?["state"], "succeeded");
    assert!(plans::execute(&mut db, id).is_err());
    assert_eq!(
        plans::prepare(&db, "import", &input, "desktop")?["items"][0]["existing"],
        json!(["/Game/Props/test.test"])
    );
    let mut other = input.clone();
    other["target"] = json!("/Game/Other");
    assert_eq!(
        plans::prepare(&db, "import", &other, "desktop")?["items"][0]["existing"],
        json!([])
    );
    Ok(())
}

// Integration fixture only. Create a fresh project, then use the same copy path as the native dialog.
#[test]
#[ignore]
fn install_precompiled_bridge() -> Af<()> {
    let root = dunce::canonicalize(std::env::var("ASSETFORGE_TEST_ROOT")?)?;
    let app = dunce::canonicalize(std::env::var("ASSETFORGE_TEST_APP")?)?;
    for version in ["5.7", "5.9"] {
        let dir = root.join(format!("Binary{}", version.replace('.', "")));
        fs::create_dir(&dir)?;
        let file = dir.join("ForgeCheck.uproject");
        fs::create_dir(dir.join("Content"))?;
        fs::create_dir(dir.join("Config"))?;
        fs::write(
            dir.join("Config/DefaultEngine.ini"),
            "[/Script/EngineSettings.GameMapsSettings]\nEditorStartupMap=/Engine/Maps/Entry\nGameDefaultMap=/Engine/Maps/Entry\n[DevOptions.Shaders]\nNumUnusedShaderCompilingThreads=31\nNumUnusedShaderCompilingThreadsDuringGame=31\n",
        )?;
        fs::write(
            &file,
            json!({"FileVersion":3,"EngineAssociation":version}).to_string(),
        )?;
        let result = bridge::install(&file, &app)?;
        let plugin = dir.join("Plugins/AssetForgeBridge");
        assert_eq!(result["engineVersion"], version);
        assert_eq!(Path::new(string(&result, "installed")?), plugin);
        let descriptor: Value =
            serde_json::from_slice(&fs::read(plugin.join("AssetForgeBridge.uplugin"))?)?;
        assert_eq!(descriptor["EnabledByDefault"], true);
        let dll = plugin.join("Binaries/Win64/UnrealEditor-AssetForgeBridge.dll");
        let before = fs::read(&dll)?;
        assert!(bridge::install(&file, &app).is_err());
        assert_eq!(fs::read(&dll)?, before);
        println!(
            "UE {version} binary installed, duplicate rejected, bytes {}",
            before.len()
        );
    }
    Ok(())
}

#[test]
fn unsupported_engines_and_incomplete_modules_leave_projects_intact() -> Af<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("NoChanges.uproject");
    for version in ["5.6", "5.7", "5.9", "../5.7"] {
        let project = json!({"FileVersion":3,"EngineAssociation":version}).to_string();
        fs::write(&file, &project)?;
        assert!(bridge::install(&file, dir.path()).is_err());
        assert_eq!(fs::read_to_string(&file)?, project);
        assert!(!dir.path().join("Plugins").exists());
    }
    Ok(())
}

// Explicit integration target for the dedicated ForgeCheck test project. Never target a production project.
#[test]
#[ignore]
fn live_extracted_model_and_maps_roundtrip() -> Af<()> {
    let project = dunce::canonicalize(std::env::var("ASSETFORGE_TEST_PROJECT")?)?;
    assert_eq!(project.file_name().unwrap(), "ForgeCheck.uproject");
    let profile = std::env::var("ASSETFORGE_QA_PROFILE")?;
    assert!(profile.starts_with("qa-") && bridge::valid_id(&profile[3..]));
    PROFILE.set(profile.clone()).unwrap();
    let mut db = catalog::open(&database_path()?)?;
    let id = std::env::var("ASSETFORGE_TEST_MODEL")?;
    let mesh = catalog::get(&db, &id)?;
    assert_eq!(mesh.format, "FBX");
    assert!(mesh.texture_count > 0);
    let test_dir = project.parent().unwrap().parent().unwrap().join(profile);
    assert!(catalog::file(&db, &mesh)?.starts_with(dunce::canonicalize(test_dir)?));
    let conn = bridge::connect(&mut db, &project)?;
    let suffix = &fresh_id()[..8];
    let req = json!({"projectId":conn["projectId"],"target":format!("/Game/AssetForge/Bundle_{suffix}"),
        "assetIds":[id],"includeTextures":true});
    for expected in ["imported", "skipped"] {
        let plan = plans::prepare(&db, "import", &req, "desktop")?;
        assert_eq!(
            plan["linkedTextureIds"].as_array().unwrap().len(),
            mesh.texture_count
        );
        let result = plans::execute(&mut db, string(&plan, "id")?)?;
        assert_eq!(result["state"], "succeeded", "{}", result["result"]);
        let rows = result["result"]["results"].as_array().unwrap();
        assert_eq!(rows.len(), mesh.texture_count + 1);
        for row in rows {
            assert_eq!(row["status"], expected);
        }
    }
    bridge::connect(&mut db, &project)?;
    let objects = bridge::objects(&db, string(&conn, "projectId")?, suffix)?;
    let objects = objects["objects"].as_array().unwrap();
    assert_eq!(
        objects.iter().filter(|v| v["kind"] == "Texture2D").count(),
        mesh.texture_count
    );
    assert!(objects.iter().any(|v| v["kind"] == "StaticMesh"));
    Ok(())
}

#[test]
#[ignore]
fn live_ue_roundtrip() -> Af<()> {
    let project = dunce::canonicalize(std::env::var("ASSETFORGE_TEST_PROJECT")?)?;
    assert_eq!(project.file_name().unwrap(), "ForgeCheck.uproject");
    let samples = project.parent().unwrap().parent().unwrap().join("Samples");
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("live.sqlite");
    let mut db = catalog::open(&path)?;
    let lib = catalog::scan(&mut db, &samples)?;
    assert!(lib["count"].as_u64().unwrap() >= 4);
    let conn = bridge::connect(&mut db, &project)?;
    // A name search can intentionally return a parent model when this image is linked.
    let image: String = db.query_row(
        "SELECT id FROM assets WHERE library=? AND name='T_Forge' AND format='PNG'",
        [string(&lib, "libraryId")?],
        |r| r.get(0),
    )?;
    let mesh = catalog::search(&db, &json!({"query":"SM_Forge.fbx"}))?["assets"][0]["id"].clone();
    let suffix = &fresh_id()[..8];
    let mut args = json!({"projectId":conn["projectId"],"assetIds":[image,mesh],"target":format!("/Game/AssetForge/Trial_{suffix}")});
    for expected in ["imported", "skipped"] {
        let mut db = catalog::open(&path)?;
        let pending = mcp::call(&db, "prepare_import_plan", &args, true, "mcp")?;
        let result = plans::execute(&mut db, string(&pending, "id")?)?;
        println!("UE {expected} {}", result["result"]);
        assert_eq!(result["state"], "succeeded");
        for item in result["result"]["results"].as_array().unwrap() {
            assert_eq!(item["status"], expected);
        }
    }
    let conn = bridge::connect(&mut db, &project)?;
    let objects = bridge::objects(&db, string(&conn, "projectId")?, suffix)?;
    let object = objects["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "StaticMesh")
        .unwrap();
    for op in ["export", "content"] {
        args["target"] = if op == "export" {
            object["path"].clone()
        } else {
            json!(format!("AF_Trial_{suffix}"))
        };
        let plan = plans::prepare(&db, op, &args, "desktop")?;
        let id = string(&plan, "id")?;
        let result = plans::execute(&mut db, id)?;
        println!("UE {op} {}", result["result"]);
        assert_eq!(result["state"], "succeeded");
        assert!(plans::output_path(&db, id)?.exists());
    }
    Ok(())
}

#[test]
fn asset_ids_are_stable_across_moves_and_delete_respects_shared_maps() -> Af<()> {
    let mut f = data()?;
    let root = f.root.path().join("素材 库");
    let dir = root.join("UE/Delete");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("Delete.fbx"), b"delete model")?;
    fs::write(dir.join("Keep.fbx"), b"keep model")?;
    fs::write(dir.join("Shared.tga"), b"shared texture")?;
    fs::write(
        dir.join(ue_index::MANIFEST),
        json!({"schemaVersion":"3","engineVersion":"5.7.4","assets":[
            {"status":"exported","libraryRelative":"Delete.fbx","ueClass":"StaticMesh","assetPath":"/Game/Delete.Delete","textures":["Shared.tga"]},
            {"status":"exported","libraryRelative":"Keep.fbx","ueClass":"StaticMesh","assetPath":"/Game/Keep.Keep","textures":["Shared.tga"]}
        ]})
        .to_string(),
    )?;
    catalog::scan(&mut f.db, &root)?;
    let find = |db: &Connection, name: &str| -> Af<Value> {
        Ok(catalog::search(db, &json!({"query":name}))?["assets"][0].clone())
    };
    let first = find(&f.db, "Delete.fbx")?;
    let second = find(&f.db, "Keep.fbx")?;
    let texture: String = f.db.query_row(
        "SELECT id FROM assets WHERE relative='UE/Delete/Shared.tga'",
        [],
        |r| r.get(0),
    )?;
    let old_id = first["id"].as_str().unwrap().to_owned();
    fs::rename(dir.join("Delete.fbx"), dir.join("Renamed.fbx"))?;
    fs::write(
        dir.join(ue_index::MANIFEST),
        fs::read_to_string(dir.join(ue_index::MANIFEST))?.replace("Delete.fbx", "Renamed.fbx"),
    )?;
    catalog::scan(&mut f.db, &root)?;
    let moved = find(&f.db, "Renamed.fbx")?;
    assert_eq!(moved["id"], old_id);

    let info = catalog::delete_candidates(&f.db, &json!({"assetIds":[old_id]}))?;
    assert_eq!(info["textures"][0]["asset"]["id"], texture);
    assert_eq!(info["textures"][0]["removable"], false);
    let result = catalog::delete_assets(
        &mut f.db,
        &json!({"assetIds":[old_id],"deleteTextures":true}),
    )?;
    assert_eq!(result["deleted"], 1);
    assert!(catalog::get(&f.db, &old_id).is_err());
    assert!(catalog::get(&f.db, &texture).is_ok());

    let result = catalog::delete_assets(
        &mut f.db,
        &json!({"assetIds":[second["id"].clone()],"deleteTextures":true}),
    )?;
    assert_eq!(result["deleted"], 2);
    assert!(catalog::get(&f.db, &texture).is_err());
    assert!(!dir.join("Shared.tga").exists());
    Ok(())
}
