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
    let image = catalog::search(&db, &json!({"query":"T_Forge.png"}))?["assets"][0]["id"].clone();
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
