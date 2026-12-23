use rusqlite::{params, Connection};
use solascope_config::Config;
use solascope_core::{project_id, Chunk, SearchMode, SearchRequest};
use solascope_engine::Engine;
use solascope_parser::{parse_file, ParserOptions};
use solascope_storage::{WriterLock, DATABASE_NAME};
use std::{fs, path::Path};

fn fixture() -> Option<tempfile::TempDir> {
    if cfg!(windows) {
        Some(tempfile::tempdir().unwrap())
    } else {
        // Native Windows CI always exercises this test. Linux can also run it
        // on WSL's real default drive mount without creating a mount itself.
        match tempfile::Builder::new()
            .prefix("solascope-root-regression-")
            .tempdir_in("/mnt/c")
        {
            Ok(root) => Some(root),
            Err(error) => {
                eprintln!("skipping shared-drive regression: /mnt/c unavailable: {error}");
                None
            }
        }
    }
}

fn other_platform_root(root: &Path) -> String {
    let native = root.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        let native = native.strip_prefix("//?/").unwrap_or(&native);
        let drive = native[..1].to_ascii_lowercase();
        format!("/mnt/{drive}/{}", &native[3..])
    } else {
        let native = native.strip_prefix("/mnt/").unwrap();
        let drive = native[..1].to_ascii_uppercase();
        format!(r"\\?\{drive}:\{}", native[2..].replace('/', r"\"))
    }
}

fn stored_chunks(database: &Path) -> Vec<Chunk> {
    let connection = Connection::open(database).unwrap();
    let mut statement = connection
        .prepare("SELECT data FROM chunks ORDER BY path, id")
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|row| serde_json::from_str(&row.unwrap()).unwrap())
        .collect()
}

#[tokio::test]
async fn shared_drive_index_rejects_distinct_case_sensitive_directories() {
    let Some(root) = fixture() else { return };
    for (upper, lower) in [("App", "app"), ("École", "école")] {
        let owner = root.path().join(upper);
        let other = root.path().join(lower);
        fs::create_dir(&owner).unwrap();
        match fs::create_dir(&other) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                eprintln!("skipping {upper}/{lower}: filesystem is case-insensitive");
                continue;
            }
            Err(error) => panic!("create case-sensitive fixture: {error}"),
        }
        assert_ne!(owner.canonicalize().unwrap(), other.canonicalize().unwrap());
        fs::write(owner.join("lib.rs"), "pub fn owner_symbol() {}\n").unwrap();
        fs::write(other.join("lib.rs"), "pub fn other_symbol() {}\n").unwrap();
        let config = Config::default_for_root(&owner).unwrap();
        let native = config.project.root.clone();
        let engine = Engine::new(config).unwrap();
        engine.index(false).await.unwrap();
        let index = native.join(".solascope");
        let database = index.join(DATABASE_NAME);
        let recorded = other_platform_root(&native);
        {
            let connection = Connection::open(&database).unwrap();
            connection
                .execute(
                    "UPDATE projects SET id=?1, root=?2",
                    params![project_id(Path::new(&recorded)), recorded],
                )
                .unwrap();
        }
        let before = stored_chunks(&database);
        let mut other_config = Config::default_for_root(&other).unwrap();
        other_config.project.index_dir = index;
        let error = Engine::new(other_config)
            .unwrap()
            .index(false)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("another project root"),
            "{error}"
        );
        assert_eq!(stored_chunks(&database), before);
    }
}

#[tokio::test]
async fn shared_drive_index_accepts_verified_unicode_case_aliases() {
    let Some(root) = fixture() else { return };
    let project = root.path().join("École");
    fs::create_dir(&project).unwrap();
    if !root.path().join("école").is_dir() {
        eprintln!("skipping Unicode case alias: filesystem is case-sensitive");
        return;
    }
    let config = Config::default_for_root(&project).unwrap();
    let native = config.project.root.clone();
    let engine = Engine::new(config).unwrap();
    engine.index(false).await.unwrap();
    let recorded = other_platform_root(&native).replace("École", "école");
    let id = project_id(Path::new(&recorded));
    let connection = Connection::open(native.join(".solascope").join(DATABASE_NAME)).unwrap();
    connection
        .execute("UPDATE projects SET id=?1, root=?2", params![id, recorded])
        .unwrap();
    drop(connection);
    assert_eq!(engine.status().unwrap().project_id, id);
}

#[tokio::test]
async fn shared_drive_index_preserves_parser_identity_across_edits_and_rebuilds() {
    let Some(root) = fixture() else { return };
    let config = Config::default_for_root(root.path()).unwrap();
    let native = config.project.root.clone();
    let owner = other_platform_root(&native);
    let owner_id = project_id(Path::new(&owner));
    assert_ne!(owner_id, project_id(&native));
    let source = "pub fn greet() -> usize { 42 }\n";
    fs::write(root.path().join("lib.rs"), source).unwrap();
    let engine = Engine::new(config).unwrap();
    let generation = engine.index(false).await.unwrap().index_version;
    let database = native.join(".solascope").join(DATABASE_NAME);
    let original = parse_file(&owner_id, "lib.rs", source, &ParserOptions::default()).unwrap();

    // Simulate a complete generation written by the other platform, including
    // the parser-derived chunk/entity IDs, not just JSON project_id fields.
    {
        let _lock = WriterLock::acquire(&native.join(".solascope")).unwrap();
        let mut connection = Connection::open(&database).unwrap();
        let tx = connection.transaction().unwrap();
        tx.execute(
            "UPDATE projects SET id=?1, root=?2",
            params![owner_id, owner],
        )
        .unwrap();
        tx.execute("DELETE FROM chunks", []).unwrap();
        for chunk in &original {
            tx.execute(
                "INSERT INTO chunks(id, path, symbol, kind, data) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    chunk.id,
                    chunk.relative_path,
                    chunk.symbol,
                    chunk.kind,
                    serde_json::to_string(chunk).unwrap()
                ],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    assert_eq!(engine.status().unwrap().project_id, owner_id);
    let unchanged = engine.index(false).await.unwrap();
    assert_eq!(unchanged.files_updated, 0);
    assert_eq!(unchanged.index_version, generation);
    assert_eq!(stored_chunks(&database), original);
    let result = engine
        .search(SearchRequest {
            query: "greet".into(),
            mode: SearchMode::Lexical,
            rerank: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(result.results.len(), 1);
    assert!(!result.results[0].stale);

    let edited = "pub fn greet() -> usize { 43 }\npub fn welcome() {}\n";
    fs::write(root.path().join("lib.rs"), edited).unwrap();
    fs::write(root.path().join("new.rs"), "pub fn added() {}\n").unwrap();
    assert_eq!(engine.index(false).await.unwrap().files_updated, 2);
    let expected = parse_file(&owner_id, "lib.rs", edited, &ParserOptions::default()).unwrap();
    let current = stored_chunks(&database);
    for chunk in &expected {
        assert!(current.contains(chunk));
    }
    assert!(current.iter().all(|chunk| chunk.project_id == owner_id));
    let greet = current
        .iter()
        .find(|chunk| chunk.symbol.as_deref() == Some("greet"))
        .unwrap();
    assert_eq!(greet.entity_id, original[0].entity_id);
    assert_eq!(greet.id, original[0].id);
    engine.index(true).await.unwrap();
    assert_eq!(stored_chunks(&database), current);
    assert_eq!(engine.status().unwrap().project_id, owner_id);
}
