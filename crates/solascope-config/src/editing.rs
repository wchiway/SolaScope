//! Side-effect-free configuration helpers for interactive editors.

use super::{
    absolute, configuration_environment, default_config_path, discover_config_directory,
    global_config_path, invalid, load_with_staged_sources, merge, resolve_paths, Config,
};
use solascope_core::Result;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Select the user file actually used by the loader, including legacy fallbacks.
/// If none exists, return the preferred new-file location without creating it.
pub fn editable_user_config_path() -> Result<PathBuf> {
    global_config_path()
}

/// Select a project settings file using the same directory/filename discovery
/// rules as the loader. This never creates a configuration or an index.
pub fn project_config_path(root: Option<&Path>) -> Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    let explicit = root.map(|path| absolute(path, &cwd)).or_else(|| {
        std::env::var_os("SOLASCOPE__PROJECT__ROOT").map(|path| absolute(Path::new(&path), &cwd))
    });
    default_config_path(&explicit.unwrap_or_else(|| discover_config_directory(&cwd)))
}

/// Render the same portable user defaults as `init`, without writing a file.
pub fn default_config_text() -> Result<String> {
    let mut template = toml::Value::try_from(Config::default())
        .map_err(|_| invalid("cannot render default configuration"))?;
    let project = template["project"]
        .as_table_mut()
        .ok_or_else(|| invalid("invalid default project settings"))?;
    project.remove("root");
    project.remove("index_dir");
    let body = toml::to_string_pretty(&template)
        .map_err(|_| invalid("cannot render default configuration"))?;
    Ok(format!("# User defaults; project root and index directory are determined per command.\n# Configure cloud embedding and reranking providers once for MCP search.\n# Configured remote models are allowed by default and may send source and incur charges.\n# Set privacy.remote_opt_in = false to block remote models.\n# Providers remain disabled until configured; API keys belong in the neighboring .env or process environment.\n{body}"))
}

/// Validate an unsaved TOML document against built-in defaults. Relative paths
/// resolve beside its eventual file; TOML cannot change the selected root.
/// User/project/environment overlays are deliberately not applied: they must
/// not hide invalid fields or turn credentials into editable file contents.
/// No file is read or written, and no model provider is constructed.
pub fn validate_config_text(root: &Path, path: &Path, text: &str) -> Result<Config> {
    let config = typed_document(root, path, text)?;
    config.validate()?;
    Ok(config)
}

fn typed_document(root: &Path, path: &Path, text: &str) -> Result<Config> {
    let defaults = Config::default_for_root(root)?;
    let mut value =
        toml::Value::try_from(&defaults).map_err(|_| invalid("cannot serialize defaults"))?;
    let mut overlay: toml::Value = toml::from_str(text)
        .map_err(|_| invalid("invalid TOML configuration (values redacted)"))?;
    let explicit_index = overlay
        .get("project")
        .and_then(|group| group.get("index_dir"))
        .is_some();
    let cwd = std::env::current_dir()?;
    let path = absolute(path, &cwd);
    resolve_paths(&mut overlay, path.parent().unwrap_or(&cwd))?;
    merge(&mut value, overlay);
    value["project"]["root"] =
        toml::Value::String(defaults.project.root.to_string_lossy().into_owned());
    let mut config: Config = value.try_into().map_err(|_| {
        invalid("configuration has unknown fields or invalid field types (values redacted)")
    })?;
    if !explicit_index {
        config.project.index_dir = config.project.root.join(".solascope");
    }
    Ok(config)
}

/// Source selection for validating an editor's unsaved document. The target's
/// raw fields are type-checked first, then the normal loader applies its user,
/// dotenv and process layers without ever publishing the draft to disk.
pub struct ConfigEditContext {
    root: PathBuf,
    path: PathBuf,
    cwd: PathBuf,
    global: Option<PathBuf>,
    environment: BTreeMap<String, String>,
    user_defaults: bool,
}

impl ConfigEditContext {
    /// Capture the current process and applicable user-file selection. Editing
    /// user defaults does not inherit an unrelated project's higher layer.
    pub fn current(root: &Path, path: &Path, user_defaults: bool) -> Result<Self> {
        let mut context = Self::standalone(root, path)?;
        context.user_defaults = user_defaults;
        context.global = Some(if user_defaults {
            context.path.clone()
        } else {
            resolve_directory_alias(global_config_path()?)
        });
        context.environment = configuration_environment()?;
        Ok(context)
    }

    /// Validate an isolated file without ambient user or process overrides.
    /// Its sibling dotenv still applies. Useful to embedding hosts and tests.
    pub fn standalone(root: &Path, path: &Path) -> Result<Self> {
        let cwd = std::env::current_dir()?;
        Ok(Self {
            root: Config::default_for_root(root)?.project.root,
            path: absolute(path, &cwd),
            cwd,
            global: None,
            environment: BTreeMap::new(),
            user_defaults: false,
        })
    }

    /// Check a draft without file writes, indexes, or model construction. Dotenv
    /// files are read in their actual locations, and remain separate from TOML.
    pub fn validate(&self, text: &str) -> Result<Config> {
        typed_document(&self.root, &self.path, text)?;
        load_with_staged_sources(
            Some(&self.root),
            Some(&self.path),
            &self.cwd,
            self.global.as_deref(),
            &self.environment,
            Some((&self.path, text)),
            !self.user_defaults,
        )
    }
}

fn resolve_directory_alias(path: PathBuf) -> PathBuf {
    // Keep the file name, even for an inherited file symlink: relative paths
    // and dotenv settings belong beside the selected file, not its link target.
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(parent) = parent.canonicalize() {
            return parent.join(name);
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(unix)]
    #[test]
    fn editing_a_user_links_real_file_does_not_inherit_its_stale_contents() {
        let root = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.toml");
        fs::write(&path, "[rerank]\nprovider='remote'\nmodel='old-model'\nendpoint='http://127.0.0.1:12345/rerank'\n").unwrap();
        let link = user.path().join("config.toml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let mut context = ConfigEditContext::standalone(root.path(), &path).unwrap();
        context.global = Some(resolve_directory_alias(link));
        // Disabling the provider and removing its model must not secretly
        // retain the old model through the user alias of the same edited file.
        let config = context.validate("[rerank]\nprovider='disabled'\n").unwrap();
        assert!(config.rerank.model.is_empty());
        assert!(context.validate("[rerank]\nprovider='remote'\n").is_err());
        assert!(fs::read_to_string(path).unwrap().contains("old-model"));
    }

    #[cfg(unix)]
    #[test]
    fn inherited_file_links_keep_the_selected_dotenv_directory() {
        let root = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let file = target.path().join("settings.toml");
        fs::write(
            &file,
            "[rerank]\nprovider='remote'\nendpoint='http://127.0.0.1:12345/rerank'\n",
        )
        .unwrap();
        let link = user.path().join("config.toml");
        std::os::unix::fs::symlink(file, &link).unwrap();
        fs::write(
            user.path().join(".env"),
            "SOLASCOPE__RERANK__MODEL=selected-user-directory\n",
        )
        .unwrap();
        let mut context =
            ConfigEditContext::standalone(root.path(), &root.path().join("config.toml")).unwrap();
        context.global = Some(resolve_directory_alias(link));
        assert!(fs::symlink_metadata(context.global.as_ref().unwrap())
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            context
                .validate("[search]\nlimit=8\n")
                .unwrap()
                .rerank
                .model,
            "selected-user-directory"
        );
    }

    #[test]
    fn project_drafts_inherit_user_settings_and_can_remove_model_overrides() {
        let root = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let user_path = user.path().join("config.toml");
        fs::write(&user_path, "[rerank]\nprovider='remote'\nmodel='user-model'\nendpoint='http://127.0.0.1:12345/rerank'\n").unwrap();
        let path = root.path().join("config.toml");
        let draft = "[rerank]\nprovider='remote'\n[search]\nlimit=8\n";
        assert!(validate_config_text(root.path(), &path, draft).is_err());
        let mut context = ConfigEditContext::standalone(root.path(), &path).unwrap();
        context.global = Some(user_path.clone());
        let config = context.validate(draft).unwrap();
        assert_eq!(config.rerank.model, "user-model");
        assert_eq!(config.search.limit, 8);
        fs::write(
            &path,
            "[rerank]\nprovider='remote'\nmodel='old-project-model'\n",
        )
        .unwrap();
        assert_eq!(context.validate(draft).unwrap().rerank.model, "user-model");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[rerank]\nprovider='remote'\nmodel='old-project-model'\n"
        );
        assert!(fs::read_to_string(user_path)
            .unwrap()
            .contains("user-model"));
    }

    #[test]
    fn virtual_new_files_use_real_dotenv_and_process_layers_without_masking_bad_types() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("not-created.toml");
        fs::write(root.path().join(".env"), "SOLASCOPE__RERANK__MODEL=dotenv-model\nSOLASCOPE__SEARCH__LIMIT=8\nTUI_TEST_KEY=not-real\n").unwrap();
        let mut context = ConfigEditContext::standalone(root.path(), &path).unwrap();
        context
            .environment
            .insert("SOLASCOPE__SEARCH__LIMIT".into(), "12".into());
        let draft = "[rerank]\nprovider='remote'\nendpoint='http://127.0.0.1:12345/rerank'\n[search]\nlimit=4\n";
        let config = context.validate(draft).unwrap();
        assert_eq!(config.rerank.model, "dotenv-model");
        assert_eq!(config.search.limit, 12);
        assert_eq!(
            config.rerank.environment.var("TUI_TEST_KEY").unwrap(),
            "not-real"
        );
        assert!(context.validate("[search]\nlimit='wrong-type'\n").is_err());
        assert!(!path.exists());
    }

    #[test]
    fn user_drafts_do_not_inherit_the_projects_old_file() {
        let root = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let path = user.path().join("config.toml");
        fs::write(&path, "[search]\nlimit=7\n").unwrap();
        fs::write(root.path().join("config.toml"), "invalid=[\n").unwrap();
        let mut context = ConfigEditContext::standalone(root.path(), &path).unwrap();
        context.global = Some(path.clone());
        context.user_defaults = true;
        assert_eq!(
            context
                .validate("[search]\nlimit=12\n")
                .unwrap()
                .search
                .limit,
            12
        );
        assert_eq!(fs::read_to_string(path).unwrap(), "[search]\nlimit=7\n");
    }

    #[test]
    fn rendered_defaults_are_portable_and_match_initialization() {
        let root = tempfile::tempdir().unwrap();
        let text = default_config_text().unwrap();
        let value: toml::Value = toml::from_str(&text).unwrap();
        assert!(value["project"].get("root").is_none());
        assert!(value["project"].get("index_dir").is_none());
        let path = super::super::write_default_config(root.path()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        validate_config_text(root.path(), &path, &text).unwrap();
    }

    #[test]
    fn unsaved_validation_uses_the_real_file_directory_without_writes() {
        let root = tempfile::tempdir().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("not-created/config.toml");
        let config = validate_config_text(root.path(), &path,
            "[project]\nroot='ignored'\nindex_dir='index'\n[rerank]\ncache_dir='models'\n[log]\noutput='stderr'\n").unwrap();
        assert_eq!(config.project.root, root.path().canonicalize().unwrap());
        assert_eq!(
            config.project.index_dir,
            path.parent().unwrap().join("index")
        );
        assert_eq!(
            config.rerank.cache_dir,
            Some(path.parent().unwrap().join("models"))
        );
        assert!(!path.parent().unwrap().exists());
        assert!(fs::read_dir(root.path()).unwrap().next().is_none());
    }

    #[test]
    fn invalid_fields_and_types_are_rejected_without_echoing_values() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        for text in [
            "[search]\nlimit=0\n",
            "[search]\nlimit='private-value'\n",
            "[search]\nlimti='private-value'\n",
            "[search]\nlimit='private-value\n",
        ] {
            let error = validate_config_text(root.path(), &path, text).unwrap_err();
            assert!(!error.to_string().contains("private-value"), "{error}");
        }
        assert!(!path.exists());
    }

    #[test]
    fn partial_documents_receive_defaults_but_not_dotenv_overrides() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join(".env"),
            "SOLASCOPE__SEARCH__LIMIT=99\nPRIVATE_KEY=not-for-toml\n",
        )
        .unwrap();
        let config = validate_config_text(
            root.path(),
            &root.path().join("config.toml"),
            "[search]\nlimit=8\n",
        )
        .unwrap();
        assert_eq!(config.search.limit, 8);
        assert_eq!(config.embedding.provider, "disabled");
        assert!(config.embedding.environment.var("PRIVATE_KEY").is_err());
    }
}
