use serde_json::Value;
use std::{path::Path, process::Command};

const BINARIES: [&str; 2] = [env!("CARGO_BIN_EXE_solascope"), env!("CARGO_BIN_EXE_sas")];

fn command(binary: &str, root: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .current_dir(root)
        .env("HOME", root.join("isolated-home"))
        .env("USERPROFILE", root.join("isolated-home"))
        .env("XDG_CONFIG_HOME", root.join("isolated-user-config"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("SOLASCOPE_") {
            command.env_remove(key);
        }
    }
    command.env("SOLASCOPE__PROJECT__ROOT", root);
    command
}

#[test]
fn both_names_expose_identical_tui_help_without_loading_invalid_configuration() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config.toml");
    std::fs::write(&config, "invalid = [\n").unwrap();
    let mut outputs = Vec::new();
    for binary in BINARIES {
        let output = command(binary, root.path())
            .args(["tui", "--help"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout.clone()).unwrap();
        assert!(
            text.contains("--project")
                && text.contains("--config")
                && text.contains("solascope tui"),
            "{text}"
        );
        outputs.push(output.stdout);
    }
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(std::fs::read_to_string(config).unwrap(), "invalid = [\n");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn noninteractive_tui_fails_before_touching_configuration_or_creating_logs() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config.toml");
    std::fs::write(&config, "invalid = [\n").unwrap();
    for binary in BINARIES {
        for project in [false, true] {
            let mut command = command(binary, root.path());
            command.arg("tui");
            if project {
                command.arg("--project");
            }
            let output = command.output().unwrap();
            assert_eq!(output.status.code(), Some(2));
            assert!(output.stdout.is_empty());
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(error.contains("interactive terminal"), "{error}");
            assert!(!error.contains("\x1b["));
        }
    }
    assert_eq!(std::fs::read_to_string(config).unwrap(), "invalid = [\n");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn tui_json_is_rejected_with_one_json_error_and_no_terminal_escape_sequences() {
    let root = tempfile::tempdir().unwrap();
    for binary in BINARIES {
        let output = command(binary, root.path())
            .args(["tui", "--json"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let value: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(value["error"]["exit_code"], 2);
        assert!(value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("cannot use --json"));
    }
    assert!(std::fs::read_dir(root.path()).unwrap().next().is_none());
}

#[test]
fn project_and_explicit_file_selection_conflict_without_side_effects() {
    let root = tempfile::tempdir().unwrap();
    for binary in BINARIES {
        let output = command(binary, root.path())
            .args(["tui", "--project", "--config", "missing.toml"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used"));
    }
    assert!(std::fs::read_dir(root.path()).unwrap().next().is_none());
}
