use std::{
    path::Path,
    process::{Command, Output},
};

use serde_json::Value;
use tempfile::TempDir;

const SOLASCOPE: &str = env!("CARGO_BIN_EXE_solascope");
const SAS: &str = env!("CARGO_BIN_EXE_sas");

fn command(binary: &str, root: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .current_dir(root)
        .env("XDG_CONFIG_HOME", root.join("user-config"))
        .env("HOME", root.join("user-home"))
        .env("USERPROFILE", root.join("user-home"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("SOLASCOPE_") {
            command.env_remove(key);
        }
    }
    // Do not inherit an unrelated project marker from a shared temporary parent.
    command.env("SOLASCOPE__PROJECT__ROOT", root);
    command
}

fn json_ok(output: Output) -> Value {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("stdout must contain exactly one JSON result")
}

fn fixture() -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("fixture.rs"),
        "pub fn sparkling_fixture_symbol() -> usize {\n    42\n}\n",
    )
    .unwrap();
    directory
}

#[test]
fn both_names_have_identical_help_and_version_without_config_or_database() {
    let root = tempfile::tempdir().unwrap();
    for args in [
        vec!["--help"],
        vec!["--version"],
        vec!["ignore", "--help"],
        vec!["index", "--help"],
        vec!["search", "--help"],
        vec!["context", "--help"],
        vec!["mcp", "--help"],
        vec!["update", "--help"],
    ] {
        let long = command(SOLASCOPE, root.path())
            .args(&args)
            .output()
            .unwrap();
        let short = command(SAS, root.path()).args(&args).output().unwrap();
        assert!(long.status.success());
        assert!(short.status.success());
        assert_eq!(long.stdout, short.stdout);
        assert!(long.stderr.is_empty());
        assert!(short.stderr.is_empty());
        assert!(String::from_utf8_lossy(&long.stdout).contains("solascope"));
    }
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn init_json_reports_path_and_does_not_overwrite() {
    let root = tempfile::tempdir().unwrap();
    let value = json_ok(
        command(SAS, root.path())
            .args(["init", "--json"])
            .output()
            .unwrap(),
    );
    let config = value["config_path"].as_str().unwrap();
    assert_eq!(
        Path::new(config),
        root.path()
            .join("user-home/.solascope/config.toml")
            .canonicalize()
            .unwrap()
    );
    assert!(!root.path().join(".solascope.toml").exists());
    assert!(!root.path().join("config.toml").exists());
    assert!(!root
        .path()
        .join("user-home/.solascope/.solascope.toml")
        .exists());
    let original = std::fs::read(config).unwrap();
    assert!(!std::str::from_utf8(&original)
        .unwrap()
        .lines()
        .any(|line| line.starts_with("root = ") || line.starts_with("index_dir = ")));
    let second = command(SOLASCOPE, root.path())
        .args(["init", "--json"])
        .output()
        .unwrap();
    assert!(!second.status.success());
    assert!(second.stdout.is_empty());
    assert_eq!(std::fs::read(config).unwrap(), original);
}

#[test]
fn init_existing_config_reports_native_paths_for_both_entry_points() {
    let root = tempfile::tempdir().unwrap();
    let path = root
        .path()
        .join("user-home")
        .join(".solascope")
        .join("config.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = "# Existing user configuration must remain untouched.\n[log]\npersist = false\n";
    std::fs::write(&path, original).unwrap();
    let expected = format!("{} already exists and was left unchanged", path.display());

    for binary in [SOLASCOPE, SAS] {
        for json in [false, true] {
            let mut cmd = command(binary, root.path());
            cmd.arg("init");
            if json {
                cmd.arg("--json");
            }
            let output = cmd.output().unwrap();
            assert_eq!(output.status.code(), Some(2));
            assert!(output.stdout.is_empty());
            let stderr = String::from_utf8(output.stderr).unwrap();
            let message = if json {
                let error: Value = serde_json::from_str(&stderr)
                    .expect("stderr must contain exactly one JSON error");
                assert_eq!(error["error"]["exit_code"], 2);
                error["error"]["message"]
                    .as_str()
                    .expect("JSON error must contain a message")
                    .to_owned()
            } else {
                stderr
            };
            assert!(message.contains(&expected), "message: {message}");
            #[cfg(windows)]
            assert!(!message.contains('/'), "message: {message}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
    }
}

#[test]
fn init_creates_new_config_and_preserves_existing_legacy_config() {
    for binary in [SOLASCOPE, SAS] {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("user-home/.solascope");
        std::fs::create_dir_all(&home).unwrap();
        let legacy = home.join(".solascope.toml");
        let original = "[search]\nlimit=3\n";
        std::fs::write(&legacy, original).unwrap();
        let report = json_ok(
            command(binary, root.path())
                .args(["init", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(
            Path::new(report["config_path"].as_str().unwrap()),
            home.join("config.toml").canonicalize().unwrap()
        );
        assert_eq!(std::fs::read_to_string(&legacy).unwrap(), original);
        assert!(!root.path().join("config.toml").exists());
    }
}

#[test]
fn user_config_prefers_new_name_then_legacy_and_project_settings_still_win() {
    for binary in [SOLASCOPE, SAS] {
        let root = fixture();
        let home = root.path().join("user-home/.solascope");
        std::fs::create_dir_all(&home).unwrap();
        let legacy = home.join(".solascope.toml");
        std::fs::write(&legacy, "[project]\nindex_dir='legacy-index'\n").unwrap();
        json_ok(
            command(binary, root.path())
                .args(["index", "--json"])
                .output()
                .unwrap(),
        );
        assert!(home.join("legacy-index").is_dir());
        std::fs::write(
            home.join("config.toml"),
            "[project]\nindex_dir='preferred-index'\n",
        )
        .unwrap();
        std::fs::write(&legacy, "not valid TOML").unwrap();
        json_ok(
            command(binary, root.path())
                .args(["index", "--json"])
                .output()
                .unwrap(),
        );
        assert!(home.join("preferred-index").is_dir());
        std::fs::write(
            root.path().join("config.toml"),
            "[project]\nindex_dir='project-index'\n",
        )
        .unwrap();
        json_ok(
            command(binary, root.path())
                .args(["index", "--json"])
                .output()
                .unwrap(),
        );
        assert!(root.path().join("project-index").is_dir());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn user_config_retains_platform_fallback_below_both_home_names() {
    for binary in [SOLASCOPE, SAS] {
        let root = fixture();
        let platform = root.path().join("user-config/solascope");
        std::fs::create_dir_all(&platform).unwrap();
        std::fs::write(
            platform.join("config.toml"),
            "[project]\nindex_dir='platform-index'\n",
        )
        .unwrap();
        json_ok(
            command(binary, root.path())
                .args(["index", "--json"])
                .output()
                .unwrap(),
        );
        assert!(platform.join("platform-index").is_dir());
        let home = root.path().join("user-home/.solascope");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join(".solascope.toml"),
            "[project]\nindex_dir='legacy-index'\n",
        )
        .unwrap();
        std::fs::write(platform.join("config.toml"), "not valid TOML").unwrap();
        json_ok(
            command(binary, root.path())
                .args(["index", "--json"])
                .output()
                .unwrap(),
        );
        assert!(home.join("legacy-index").is_dir());
    }
}

#[test]
fn ignore_json_creates_project_rules_without_overwriting() {
    for binary in [SOLASCOPE, SAS] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(".solascopeignore");
        let value = json_ok(
            command(binary, root.path())
                .args(["ignore", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(
            Path::new(value["ignore_path"].as_str().unwrap()),
            path.canonicalize().unwrap()
        );
        let template = std::fs::read_to_string(&path).unwrap();
        assert!(template.contains("gitignore syntax"));
        assert!(template.contains("# generated/\n"));
        assert!(template.contains("# !important.log\n"));
        assert!(template
            .lines()
            .all(|line| line.is_empty() || line.starts_with('#')));
        assert!(!root.path().join(".solaignore").exists());
        assert!(!root.path().join(".solascope").exists());
        assert!(!root.path().join(".solascope.toml").exists());
        assert!(!root
            .path()
            .join("user-home/.solascope/config.toml")
            .exists());

        let rules = "generated/\n*.log\n!important.log\n";
        std::fs::write(&path, rules).unwrap();
        let second = command(binary, root.path())
            .args(["ignore", "--json"])
            .output()
            .unwrap();
        assert_eq!(second.status.code(), Some(2));
        assert!(second.stdout.is_empty());
        assert!(String::from_utf8_lossy(&second.stderr).contains("left unchanged"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), rules);
    }
}

#[test]
fn ignore_text_reports_the_created_path() {
    for binary in [SOLASCOPE, SAS] {
        let root = tempfile::tempdir().unwrap();
        let output = command(binary, root.path()).arg("ignore").output().unwrap();
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let path = root.path().join(".solascopeignore").canonicalize().unwrap();
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("Created {}\n", path.display())
        );
    }
}

#[test]
fn ignore_uses_cwd_environment_root_flag_and_positional_path() {
    for binary in [SOLASCOPE, SAS] {
        let root = tempfile::tempdir().unwrap();
        let environment = root.path().join("environment");
        let flag = root.path().join("flag");
        let positional = root.path().join("positional");
        let configured = root.path().join("configured");
        for directory in [&environment, &flag, &positional, &configured] {
            std::fs::create_dir(directory).unwrap();
        }
        std::fs::write(
            root.path().join(".solascope.toml"),
            "[project]\nroot='configured'\n",
        )
        .unwrap();
        for (args, process_root, expected_root) in [
            (vec!["ignore", "--json"], None, root.path()),
            (
                vec!["ignore", "--json"],
                Some(environment.as_path()),
                environment.as_path(),
            ),
            (
                vec!["ignore", "--root", flag.to_str().unwrap(), "--json"],
                Some(environment.as_path()),
                flag.as_path(),
            ),
            (
                vec![
                    "--root",
                    flag.to_str().unwrap(),
                    "ignore",
                    positional.to_str().unwrap(),
                    "--json",
                ],
                Some(environment.as_path()),
                positional.as_path(),
            ),
        ] {
            let mut invocation = command(binary, root.path());
            if let Some(process_root) = process_root {
                invocation.env("SOLASCOPE__PROJECT__ROOT", process_root);
            } else {
                invocation.env_remove("SOLASCOPE__PROJECT__ROOT");
            }
            let value = json_ok(invocation.args(args).output().unwrap());
            assert_eq!(
                Path::new(value["ignore_path"].as_str().unwrap()),
                expected_root
                    .join(".solascopeignore")
                    .canonicalize()
                    .unwrap()
            );
        }
        assert!(!configured.join(".solascopeignore").exists());
    }
}

#[test]
fn created_ignore_rules_apply_to_index_search_symbols_and_context() {
    let root = fixture();
    std::fs::create_dir(root.path().join("generated")).unwrap();
    for (path, source) in [
        ("generated/hidden.rs", "pub fn blocked_ignore_symbol() {}\n"),
        ("excluded.rs", "pub fn wildcard_ignore_symbol() {}\n"),
    ] {
        std::fs::write(root.path().join(path), source).unwrap();
    }
    json_ok(
        command(SOLASCOPE, root.path())
            .args(["ignore", "--json"])
            .output()
            .unwrap(),
    );
    json_ok(
        command(SAS, root.path())
            .args(["index", "--json"])
            .output()
            .unwrap(),
    );
    for name in ["blocked_ignore_symbol", "wildcard_ignore_symbol"] {
        let response = json_ok(
            command(SAS, root.path())
                .args(["symbol", name, "--json"])
                .output()
                .unwrap(),
        );
        assert!(!response["results"].as_array().unwrap().is_empty());
    }

    std::fs::write(
        root.path().join(".solascopeignore"),
        "generated/\n*.rs\n!fixture.rs\n",
    )
    .unwrap();
    for (path, name) in [
        ("generated/hidden.rs", "blocked_ignore_symbol"),
        ("excluded.rs", "wildcard_ignore_symbol"),
    ] {
        for args in [
            vec!["search", name, "--mode", "lexical", "--json"],
            vec!["symbol", name, "--json"],
        ] {
            let response = json_ok(command(SAS, root.path()).args(args).output().unwrap());
            assert!(response["results"].as_array().unwrap().is_empty());
        }
        let context = command(SOLASCOPE, root.path())
            .args(["context", path, "--json"])
            .output()
            .unwrap();
        assert!(!context.status.success());
        assert!(context.stdout.is_empty());
    }
    let report = json_ok(
        command(SAS, root.path())
            .args(["index", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(report["files_total"], 2);
    let retained = json_ok(
        command(SAS, root.path())
            .args(["symbol", "sparkling_fixture_symbol", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(retained["results"][0]["relative_path"], "fixture.rs");
}

#[cfg(unix)]
#[test]
fn ignore_does_not_overwrite_an_existing_symlink_target() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("rules");
    std::fs::write(&target, "original rules\n").unwrap();
    std::os::unix::fs::symlink(&target, root.path().join(".solascopeignore")).unwrap();
    let output = command(SAS, root.path())
        .args(["ignore", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(std::fs::read_to_string(target).unwrap(), "original rules\n");
    assert!(
        std::fs::symlink_metadata(root.path().join(".solascopeignore"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn user_initialization_is_shared_but_index_roots_remain_project_specific() {
    let home = tempfile::tempdir().unwrap();
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    for (root, name) in [
        (first.path(), "first_project"),
        (second.path(), "second_project"),
    ] {
        std::fs::create_dir(root.join(".git")).unwrap();
        std::fs::write(root.join("lib.rs"), format!("fn {name}() {{}}\n")).unwrap();
    }
    let initialized = json_ok(
        command(SAS, first.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .args(["init", "--json"])
            .output()
            .unwrap(),
    );
    let expected = home
        .path()
        .join(".solascope/config.toml")
        .canonicalize()
        .unwrap();
    assert_eq!(
        Path::new(initialized["config_path"].as_str().unwrap()),
        expected
    );
    for (root, name) in [
        (first.path(), "first_project"),
        (second.path(), "second_project"),
    ] {
        let indexed = json_ok(
            command(SOLASCOPE, root)
                .env("HOME", home.path())
                .env("USERPROFILE", home.path())
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args(["index", "--no-watch", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(indexed["files_total"], 1);
        let found = json_ok(
            command(SAS, root)
                .env("HOME", home.path())
                .env("USERPROFILE", home.path())
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args(["symbol", name, "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(found["results"][0]["symbol"], name);
        assert!(!root.join(".solascope.toml").exists());
    }
}

#[test]
fn lexical_workflow_runs_without_models_and_aliases_return_identical_data() {
    let root = fixture();
    let report = json_ok(
        command(SOLASCOPE, root.path())
            .args(["index", "--json"])
            .output()
            .unwrap(),
    );
    assert!(report["chunks"].as_u64().unwrap() > 0);
    let args = [
        "search",
        "sparkling_fixture_symbol",
        "--mode",
        "lexical",
        "--no-rerank",
        "--json",
    ];
    let mut long = json_ok(command(SOLASCOPE, root.path()).args(args).output().unwrap());
    let mut short = json_ok(command(SAS, root.path()).args(args).output().unwrap());
    // Everything but the per-run timings must be identical.
    for response in [&mut long, &mut short] {
        let timings = response.as_object_mut().unwrap().remove("timings").unwrap();
        assert!(timings["total_ms"].as_f64().unwrap() >= timings["retrieval_ms"].as_f64().unwrap());
    }
    assert_eq!(long, short);
    assert!(!long["results"].as_array().unwrap().is_empty());
    assert_eq!(long["results"][0]["relative_path"], "fixture.rs");
    json_ok(
        command(SAS, root.path())
            .args(["status", "--json"])
            .output()
            .unwrap(),
    );
    let symbols = json_ok(
        command(SAS, root.path())
            .args([
                "symbol",
                "sparkling_fixture_symbol",
                "--kind",
                "function",
                "--json",
            ])
            .output()
            .unwrap(),
    );
    assert!(!symbols["results"].as_array().unwrap().is_empty());
    let center = json_ok(
        command(SAS, root.path())
            .args([
                "context",
                "fixture.rs:2",
                "--before",
                "1",
                "--after",
                "1",
                "--json",
            ])
            .output()
            .unwrap(),
    );
    let range = json_ok(
        command(SOLASCOPE, root.path())
            .args([
                "context",
                "fixture.rs",
                "--start-line",
                "1",
                "--end-line",
                "3",
                "--json",
            ])
            .output()
            .unwrap(),
    );
    assert_eq!(center, range);
    assert_eq!(center["lines"].as_array().unwrap().len(), 3);
    let human = command(SAS, root.path())
        .args(["context", "fixture.rs:2"])
        .output()
        .unwrap();
    assert!(human.status.success());
    assert!(String::from_utf8_lossy(&human.stdout).contains("fixture.rs:2:"));
    json_ok(
        command(SAS, root.path())
            .args(["doctor", "--json"])
            .output()
            .unwrap(),
    );
    json_ok(
        command(SAS, root.path())
            .args(["doctor", "--prune-cache", "--json"])
            .output()
            .unwrap(),
    );
}

#[test]
fn positional_index_path_takes_precedence_over_root() {
    let ignored = tempfile::tempdir().unwrap();
    let root = fixture();
    json_ok(
        command(SAS, ignored.path())
            .args([
                "--root",
                ignored.path().to_str().unwrap(),
                "index",
                root.path().to_str().unwrap(),
                "--json",
            ])
            .output()
            .unwrap(),
    );
    let result = json_ok(
        command(SAS, ignored.path())
            .args([
                "--root",
                root.path().to_str().unwrap(),
                "search",
                "sparkling_fixture_symbol",
                "--mode",
                "lexical",
                "--json",
            ])
            .output()
            .unwrap(),
    );
    assert!(!result["results"].as_array().unwrap().is_empty());
}

#[test]
fn default_index_recursively_scans_cwd_instead_of_toml_root() {
    for binary in [SOLASCOPE, SAS] {
        let root = fixture();
        std::fs::create_dir(root.path().join("configured")).unwrap();
        std::fs::create_dir_all(root.path().join("nested/level2")).unwrap();
        std::fs::write(
            root.path().join(".solascope.toml"),
            "[project]\nroot='configured'\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("configured/configured.rs"),
            "pub fn configured_fixture_symbol() {}\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("nested/level2/deep.rs"),
            "pub fn recursive_nested_symbol() {}\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("nested/notes.txt"),
            "recursive plain text fixture\n",
        )
        .unwrap();
        let report = json_ok(
            command(binary, root.path())
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args(["index", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(report["files_total"], 4);
        let symbols = json_ok(
            command(binary, root.path())
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args(["symbol", "recursive_nested_symbol", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(
            symbols["results"][0]["relative_path"],
            "nested/level2/deep.rs"
        );
    }
}

#[test]
fn default_index_keeps_cwd_while_loading_parent_configuration() {
    for binary in [SOLASCOPE, SAS] {
        let root = fixture();
        let cwd = root.path().join("src/deep");
        std::fs::create_dir_all(cwd.join("nested/level2")).unwrap();
        std::fs::create_dir(root.path().join(".git")).unwrap();
        std::fs::write(
            root.path().join(".solascope.toml"),
            "[project]\nroot='.'\n[search]\nlimit=1\n",
        )
        .unwrap();
        for path in ["local.rs", "nested/level2/deep.rs"] {
            std::fs::write(cwd.join(path), "pub fn inherited_config_symbol() {}\n").unwrap();
        }
        let report = json_ok(
            command(binary, &cwd)
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args(["index", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(report["files_total"], 2);
        assert!(cwd.join(".solascope").is_dir());
        assert!(!root.path().join(".solascope").exists());
        let symbols = json_ok(
            command(binary, &cwd)
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args(["symbol", "inherited_config_symbol", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(symbols["results"].as_array().unwrap().len(), 1);
        let status = json_ok(
            command(binary, &cwd)
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args(["status", "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(
            status["root"],
            cwd.canonicalize().unwrap().to_str().unwrap()
        );
    }
}

#[test]
fn default_index_uses_external_configuration_without_changing_cwd() {
    for binary in [SOLASCOPE, SAS] {
        let root = fixture();
        let settings = tempfile::tempdir().unwrap();
        let config = settings.path().join("custom.toml");
        std::fs::write(
            &config,
            "[project]\nroot='missing-source-directory'\n[search]\nlimit=1\n",
        )
        .unwrap();
        let report = json_ok(
            command(binary, root.path())
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args(["index", "--config", config.to_str().unwrap(), "--json"])
                .output()
                .unwrap(),
        );
        assert_eq!(report["files_total"], 1);
        assert!(root.path().join(".solascope").is_dir());
        assert!(!settings.path().join(".solascope").exists());
        let symbols = json_ok(
            command(binary, root.path())
                .env_remove("SOLASCOPE__PROJECT__ROOT")
                .args([
                    "symbol",
                    "sparkling_fixture_symbol",
                    "--config",
                    config.to_str().unwrap(),
                    "--json",
                ])
                .output()
                .unwrap(),
        );
        assert_eq!(symbols["results"][0]["relative_path"], "fixture.rs");
    }
}

#[test]
fn invalid_arguments_are_stderr_only_and_use_core_input_exit_code() {
    let root = fixture();
    let excessive = "x".repeat(4097);
    for args in [
        vec!["search", "hello", "--limit", "0"],
        vec!["search", "hello", "--limit", "101"],
        vec!["search", "hello", "--mode", "unknown"],
        vec!["search", "   "],
        vec!["search", excessive.as_str()],
        vec!["context", "fixture.rs:0"],
        vec!["context", "fixture.rs", "--start", "1"],
        vec!["context", "fixture.rs", "--start", "2", "--end", "1"],
        vec!["context", "fixture.rs", "--max-bytes", "0"],
        vec!["context", "fixture.rs", "--max-lines", "0"],
        vec!["context", "fixture.rs", "--overflow", "unknown"],
        vec![
            "context",
            "fixture.rs",
            "--expected-revision",
            "not-a-digest",
        ],
        vec!["context", "fixture.rs:1", "--line", "2"],
    ] {
        let output = command(SAS, root.path())
            .args(&args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(solascope_core::Error::InvalidInput(String::new()).exit_code()),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn missing_index_uses_typed_exit_code_and_json_error_goes_to_stderr() {
    let root = fixture();
    let output = command(SAS, root.path())
        .args(["search", "fixture", "--mode", "lexical", "--json"])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(solascope_core::Error::IndexMissing.exit_code())
    );
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert!(error["error"]["message"]
        .as_str()
        .unwrap()
        .contains("index"));
}

#[test]
fn context_reads_more_than_200_lines_without_an_index_or_index_size_limit() {
    let root = fixture();
    let source: String = (1..=260)
        .map(|line| format!("// source line {line}\n"))
        .collect();
    std::fs::write(root.path().join("fixture.rs"), &source).unwrap();
    std::fs::write(
        root.path().join(".solascope.toml"),
        "[project]\nmax_file_size = 32\n[context]\nmax_scan_bytes = 65536\n",
    )
    .unwrap();
    for binary in [SOLASCOPE, SAS] {
        for selection in [
            ["--start-line", "1", "--end-line", "260"].as_slice(),
            ["--line", "260", "--before", "259", "--after", "0"].as_slice(),
        ] {
            let response = json_ok(
                command(binary, root.path())
                    .args(["context", "fixture.rs", "--json"])
                    .args(selection)
                    .output()
                    .unwrap(),
            );
            assert_eq!(response["start_line"], 1);
            assert_eq!(response["end_line"], 260);
            assert_eq!(response["lines"].as_array().unwrap().len(), 260);
            assert_eq!(response["complete"], true);
            assert_eq!(response["stop_reason"], Value::Null);
            assert_eq!(response["next_start_line"], Value::Null);
            assert_eq!(response["requested_end_line"], 260);
            assert_eq!(response["source_revision"].as_str().unwrap().len(), 64);
        }
    }
    assert!(!root.path().join(".solascope").exists());
}

#[test]
fn context_byte_and_line_pages_continue_without_gaps_and_reject_changed_source() {
    let root = fixture();
    let texts: Vec<_> = (1..=12)
        .map(|line| format!("// source line {line}: {}", "x".repeat(80)))
        .collect();
    let source = format!("{}\n", texts.join("\n"));
    for binary in [SOLASCOPE, SAS] {
        for (max_bytes, max_lines, reason) in [
            (512, None, "response_budget"),
            (4096, Some(3), "line_budget"),
        ] {
            std::fs::write(root.path().join("fixture.rs"), &source).unwrap();
            let mut start = 1;
            let mut revision: Option<String> = None;
            let mut actual = Vec::new();
            let mut first_page = None;
            loop {
                let mut request = command(binary, root.path());
                request
                    .args(["context", "fixture.rs", "--json", "--start-line"])
                    .arg(start.to_string())
                    .args(["--end-line", "12", "--overflow", "paginate", "--max-bytes"])
                    .arg(max_bytes.to_string());
                if let Some(max_lines) = max_lines {
                    request.arg("--max-lines").arg(max_lines.to_string());
                }
                if let Some(revision) = &revision {
                    request.arg("--expected-revision").arg(revision);
                }
                let page = json_ok(request.output().unwrap());
                assert!(serde_json::to_vec(&page).unwrap().len() <= max_bytes);
                assert_eq!(page["start_line"], start);
                assert_eq!(page["requested_end_line"], 12);
                let page_revision = page["source_revision"].as_str().unwrap();
                if let Some(revision) = &revision {
                    assert_eq!(page_revision, revision);
                } else {
                    revision = Some(page_revision.to_owned());
                    first_page = Some(page.clone());
                }
                let lines = page["lines"].as_array().unwrap();
                assert!(!lines.is_empty(), "pagination must make progress: {page}");
                if let Some(max_lines) = max_lines {
                    assert!(lines.len() <= max_lines);
                }
                for line in lines {
                    assert_eq!(line["line"], actual.len() + 1);
                    actual.push(line["text"].as_str().unwrap().to_owned());
                }
                if page["complete"] == true {
                    assert_eq!(page["stop_reason"], Value::Null);
                    assert_eq!(page["next_start_line"], Value::Null);
                    break;
                }
                assert_eq!(page["stop_reason"], reason);
                start = page["next_start_line"].as_u64().unwrap() as usize;
                assert_eq!(start, actual.len() + 1);
                assert!(start <= 12);
            }
            assert_eq!(actual, texts);
            let first_page = first_page.unwrap();
            assert_eq!(first_page["complete"], false);
            std::fs::write(
                root.path().join("fixture.rs"),
                format!("{source}// changed\n"),
            )
            .unwrap();
            let output = command(binary, root.path())
                .args(["context", "fixture.rs", "--json", "--start-line"])
                .arg(first_page["next_start_line"].as_u64().unwrap().to_string())
                .args([
                    "--end-line",
                    "12",
                    "--overflow",
                    "paginate",
                    "--expected-revision",
                ])
                .arg(revision.unwrap())
                .output()
                .unwrap();
            assert!(!output.status.success());
            assert!(output.stdout.is_empty());
            let error: Value = serde_json::from_slice(&output.stderr).unwrap();
            assert_eq!(error["error"]["reason"], "source_changed");
        }
    }
}

#[test]
fn context_budget_errors_are_stderr_only_and_huge_lines_do_not_return_empty_pages() {
    let root = fixture();
    std::fs::write(
        root.path().join(".solascope.toml"),
        "[context]\ndefault_max_bytes = 512\nmax_response_bytes = 512\n",
    )
    .unwrap();
    for binary in [SOLASCOPE, SAS] {
        let output = command(binary, root.path())
            .args(["context", "fixture.rs", "--max-bytes", "513", "--json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"]["reason"], "response_budget");
        assert!(error["error"]["message"].as_str().unwrap().contains("512"));

        std::fs::write(
            root.path().join("huge.rs"),
            format!("// {}\n", "x".repeat(4096)),
        )
        .unwrap();
        let output = command(binary, root.path())
            .args([
                "context",
                "huge.rs",
                "--overflow",
                "paginate",
                "--max-bytes",
                "512",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"]["reason"], "line_exceeds_budget");
    }
}

#[test]
fn context_text_partial_page_reports_continuation_and_revision() {
    let root = fixture();
    for binary in [SOLASCOPE, SAS] {
        let output = command(binary, root.path())
            .args([
                "context",
                "fixture.rs",
                "--start-line",
                "1",
                "--end-line",
                "3",
                "--max-lines",
                "1",
                "--overflow",
                "paginate",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("fixture.rs:1:"), "{text}");
        assert!(!text.contains("fixture.rs:2:"), "{text}");
        assert!(text.contains("partial page"), "{text}");
        assert!(text.contains("next_start_line=2"), "{text}");
        assert!(text.contains("end_line=3"), "{text}");
        assert!(text.contains("expected_revision="), "{text}");
        assert!(text.contains("--overflow paginate"), "{text}");
    }
}
