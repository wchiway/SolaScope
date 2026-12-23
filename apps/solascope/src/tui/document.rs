#[cfg(test)]
use solascope_config::validate_config_text;
use solascope_config::{default_config_text, Config, ConfigEditContext};
use solascope_core::{Error, Result};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use toml_edit::{DocumentMut, Item, Table};

pub(super) const MAX_CONFIG_BYTES: usize = 1024 * 1024;
pub(super) const MAX_INPUT_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    User,
    Project,
    Explicit,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "User defaults",
            Self::Project => "Project overrides",
            Self::Explicit => "Explicit file",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Boolean,
    Integer,
    Toml,
}

#[derive(Clone, Debug)]
pub(super) struct Field {
    pub section: String,
    pub name: String,
    pub path: Vec<String>,
    pub default: Option<toml::Value>,
    pub kind: Kind,
}

impl Field {
    pub fn key(&self) -> String {
        self.path.join(".")
    }

    pub fn sensitive(&self) -> bool {
        let key = self.key().to_ascii_lowercase();
        !matches!(self.kind, Kind::Integer | Kind::Boolean)
            && !key.ends_with("_env")
            && ["api_key", "password", "token", "secret", "headers"]
                .iter()
                .any(|part| key.contains(part))
    }

    pub fn description(&self) -> &'static str {
        match self.name.as_str() {
            "provider" => "Provider identifier. disabled turns this adapter off; saving never contacts it.",
            "model" => "Model identifier. Embedding-model changes may require rebuilding the index.",
            "endpoint" => "HTTP endpoint. Do not include credentials, a query string, or a fragment.",
            "api_key_env" => "Environment variable NAME, not a key. Keep credentials in a sibling .env or the process environment.",
            "dimensions" => "Embedding vector dimensions must agree with the provider and the index.",
            "requests_per_minute" | "tokens_per_minute" => "Optional provider budget. Remove the file override to leave it unset.",
            "remote_opt_in" => "Allow configured remote model requests. They may send source and incur charges; the editor itself makes none.",
            "index_dir" => "Index storage, not source selection. Relative paths resolve beside this configuration file.",
            "exclude" | "ignore_files" => "A TOML array of strings. Preserve quotes and brackets, for example [\"generated/**\"].",
            "root" => "Legacy compatibility field: TOML does not select the source directory. Use --root when running commands.",
            "max_lines" => "Optional context-page line limit. Remove the override to leave it unset.",
            "output" => "stderr names the stream; other values are project-confined file paths relative to this file.",
            "persist" => "Persist diagnostic logs beside the active configuration. Restart running services after edits.",
            _ => "Edit the file value, not merged runtime settings. Built-in defaults are shown for missing fields; other configuration and environment layers may override them.",
        }
    }
}

pub(super) struct ConfigDocument {
    pub path: PathBuf,
    validation: ConfigEditContext,
    pub scope: Scope,
    pub fields: Vec<Field>,
    document: DocumentMut,
    original: Option<Vec<u8>>,
    baseline: String,
}

impl ConfigDocument {
    pub fn open(path: PathBuf, root: &Path, scope: Scope) -> Result<Self> {
        Self::open_with_sources(path, root, scope, true)
    }

    #[cfg(test)]
    pub(super) fn isolated(path: PathBuf, root: &Path, scope: Scope) -> Result<Self> {
        Self::open_with_sources(path, root, scope, false)
    }

    fn open_with_sources(path: PathBuf, root: &Path, scope: Scope, ambient: bool) -> Result<Self> {
        let root = Config::default_for_root(root)?.project.root;
        let cwd = std::env::current_dir()?;
        let path = if path.is_absolute() {
            path
        } else {
            cwd.join(path)
        };
        let path = resolve_destination(&path)?;
        let validation = if ambient {
            ConfigEditContext::current(&root, &path, scope == Scope::User)?
        } else {
            ConfigEditContext::standalone(&root, &path)?
        };
        let original = read_current(&path)?;
        let text = match &original {
            Some(bytes) => std::str::from_utf8(bytes)
                .map_err(|_| Error::Config("configuration must be UTF-8".into()))?
                .trim_start_matches('\u{feff}')
                .to_owned(),
            None if scope == Scope::User => default_config_text()?,
            None => {
                "# SolaScope configuration overrides. Credentials belong in the sibling .env.\n"
                    .into()
            }
        };
        let document = text.parse::<DocumentMut>().map_err(|_| {
            Error::Config("invalid TOML configuration (values redacted); repair its syntax before opening the editor".into())
        })?;
        let baseline = document.to_string();
        let fields = collect_fields(&document)?;
        Ok(Self {
            path,
            validation,
            scope,
            fields,
            document,
            original,
            baseline,
        })
    }

    pub fn sections(&self) -> Vec<String> {
        let mut sections = Vec::new();
        for section in [
            "embedding",
            "rerank",
            "search",
            "index",
            "parser",
            "context",
            "privacy",
            "log",
            "project",
        ] {
            if self.fields.iter().any(|field| field.section == section) {
                sections.push(section.to_owned());
            }
        }
        for field in &self.fields {
            if !sections.contains(&field.section) {
                sections.push(field.section.clone());
            }
        }
        sections
    }

    pub fn dirty(&self) -> bool {
        self.document.to_string() != self.baseline
    }

    pub fn is_new(&self) -> bool {
        self.original.is_none()
    }

    pub fn item(&self, field: &Field) -> Option<&Item> {
        let mut item = self.document.as_item();
        for part in &field.path {
            item = item.get(part)?;
        }
        (!item.is_none()).then_some(item)
    }

    pub fn input(&self, field: &Field) -> String {
        if let Some(item) = self.item(field) {
            if field.kind == Kind::Text {
                return item
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| item.to_string().trim().to_owned());
            }
            if let Some(mut value) = item.as_value().cloned() {
                value.decor_mut().clear();
                return value.to_string();
            }
            if let Some(table) = item.as_table() {
                return table.clone().into_inline_table().to_string();
            }
            return item.to_string().trim().to_owned();
        }
        match &field.default {
            Some(toml::Value::String(value)) => value.clone(),
            Some(value) => value.to_string(),
            None => String::new(),
        }
    }

    pub fn display(&self, field: &Field) -> String {
        if field.sensitive() && self.item(field).is_some() {
            return "[hidden]".into();
        }
        if self.item(field).is_none() && field.default.is_none() {
            return "Unset".into();
        }
        self.input(field)
    }

    pub fn set(&mut self, field: &Field, input: &str) -> Result<()> {
        if input.len() > MAX_INPUT_BYTES {
            return Err(Error::InvalidInput(
                "value exceeds the editor's 64 KiB limit".into(),
            ));
        }
        let mut item = if field.kind == Kind::Text {
            toml_edit::value(input)
        } else {
            let mut value = format!("value = {input}\n").parse::<DocumentMut>().map_err(|_| {
                Error::Config("invalid TOML value (values redacted); use a boolean, integer, array, or inline table".into())
            })?;
            if value.as_table().len() != 1 {
                return Err(Error::Config("enter one TOML value, not a document".into()));
            }
            value
                .as_table_mut()
                .remove("value")
                .ok_or_else(|| Error::Config("missing TOML value".into()))?
        };
        let correct_type = match field.kind {
            Kind::Text => item.is_str(),
            Kind::Boolean => item.is_bool(),
            Kind::Integer => item.is_integer(),
            Kind::Toml => item.is_value(),
        };
        if !correct_type {
            return Err(Error::Config(
                "value has the wrong type for this field".into(),
            ));
        }
        // Preserve the original value's spacing and trailing comment.
        if let (Some(old), Some(new)) = (
            self.item(field).and_then(Item::as_value),
            item.as_value_mut(),
        ) {
            *new.decor_mut() = old.decor().clone();
        }
        let mut changed = self.document.clone();
        let mut parent = changed.as_item_mut();
        for part in &field.path[..field.path.len() - 1] {
            if parent.get(part).is_none_or(Item::is_none) {
                parent[part] = Item::Table(Table::new());
            }
            parent = parent
                .get_mut(part)
                .ok_or_else(|| Error::Config("field parent is not a table".into()))?;
            if !parent.is_table_like() {
                return Err(Error::Config(
                    "field parent is not a table; remove its invalid override first".into(),
                ));
            }
        }
        parent[field.path.last().unwrap()] = item;
        if changed.to_string().len() > MAX_CONFIG_BYTES {
            return Err(Error::Config(
                "configuration exceeds the editor's 1 MiB limit".into(),
            ));
        }
        self.document = changed;
        Ok(())
    }

    pub fn remove(&mut self, field: &Field) {
        let mut parent = self.document.as_item_mut();
        for part in &field.path[..field.path.len() - 1] {
            let Some(next) = parent.get_mut(part) else {
                return;
            };
            parent = next;
        }
        if let Some(table) = parent.as_table_like_mut() {
            table.remove(field.path.last().unwrap());
        }
        // Removing the final typo in an unknown section must also remove the
        // empty section, otherwise strict configuration validation still fails.
        if field.path.len() == 2
            && !self
                .fields
                .iter()
                .any(|other| other.section == field.section && other.default.is_some())
            && self
                .document
                .get(&field.path[0])
                .and_then(Item::as_table_like)
                .is_some_and(|table| table.is_empty())
        {
            self.document.as_table_mut().remove(&field.path[0]);
        }
    }

    pub fn save(&mut self) -> Result<()> {
        let text = self.document.to_string();
        self.validation.validate(&text)?;
        check_destination(&self.path)?;
        if read_current(&self.path)? != self.original {
            return Err(Error::Config("file changed on disk; exit and reopen before saving. Your unsaved edits are still here".into()));
        }
        let permissions = if self.original.is_some() {
            let permissions = fs::metadata(&self.path)?.permissions();
            if permissions.readonly() {
                return Err(Error::Config(
                    "configuration is read-only; no changes were written".into(),
                ));
            }
            Some(permissions)
        } else {
            None
        };
        let parent = self
            .path
            .parent()
            .ok_or_else(|| Error::Config("configuration needs a parent directory".into()))?;
        fs::create_dir_all(parent)?;
        check_destination(&self.path)?;
        let (mut file, temporary) = PendingFile::create(parent)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        check_destination(&self.path)?;
        if read_current(&self.path)? != self.original {
            return Err(Error::Config(
                "file changed on disk; no changes were written".into(),
            ));
        }
        // Same-directory rename works for both new and existing files, including
        // filesystems without hard links. The preceding revision check is
        // optimistic; callers must avoid simultaneous writers.
        fs::rename(&temporary.path, &self.path)?;
        self.original = Some(text.into_bytes());
        self.baseline = self.document.to_string();
        Ok(())
    }
}

fn collect_fields(document: &DocumentMut) -> Result<Vec<Field>> {
    let defaults: toml::Value = toml::from_str(&default_config_text()?)
        .map_err(|_| Error::Config("cannot parse built-in defaults".into()))?;
    let current: toml::Value = toml::from_str(&document.to_string())
        .map_err(|_| Error::Config("invalid TOML configuration (values redacted)".into()))?;
    let mut fields = BTreeMap::<Vec<String>, Field>::new();
    for (value, is_default) in [(&defaults, true), (&current, false)] {
        for (section, group) in value.as_table().unwrap() {
            if let Some(group) = group.as_table() {
                if group.is_empty() && !is_default && defaults.get(section).is_none() {
                    let path = vec![section.clone()];
                    fields.insert(
                        path.clone(),
                        Field {
                            section: "Other".into(),
                            name: section.clone(),
                            path,
                            default: None,
                            kind: Kind::Toml,
                        },
                    );
                }
                for (name, value) in group {
                    let path = vec![section.clone(), name.clone()];
                    fields.entry(path.clone()).or_insert_with(|| Field {
                        section: section.clone(),
                        name: name.clone(),
                        path,
                        default: is_default.then(|| value.clone()),
                        kind: kind(value),
                    });
                }
            } else {
                let path = vec![section.clone()];
                fields.insert(
                    path.clone(),
                    Field {
                        section: "Other".into(),
                        name: section.clone(),
                        path,
                        default: None,
                        kind: kind(group),
                    },
                );
            }
        }
    }
    for (section, name, field_kind) in [
        ("embedding", "requests_per_minute", Kind::Integer),
        ("embedding", "tokens_per_minute", Kind::Integer),
        ("context", "max_lines", Kind::Integer),
        ("rerank", "cache_dir", Kind::Text),
        ("project", "index_dir", Kind::Text),
    ] {
        let path = vec![section.to_owned(), name.to_owned()];
        fields
            .entry(path.clone())
            .and_modify(|field| field.kind = field_kind)
            .or_insert(Field {
                section: section.into(),
                name: name.into(),
                path,
                default: None,
                kind: field_kind,
            });
    }
    if let Some(field) = fields.get_mut(&vec!["project".into(), "root".into()]) {
        field.kind = Kind::Text;
    }
    if fields.len() > 4096 {
        return Err(Error::Config(
            "configuration has too many fields for the editor".into(),
        ));
    }
    Ok(fields.into_values().collect())
}

fn kind(value: &toml::Value) -> Kind {
    match value {
        toml::Value::String(_) => Kind::Text,
        toml::Value::Boolean(_) => Kind::Boolean,
        toml::Value::Integer(_) => Kind::Integer,
        _ => Kind::Toml,
    }
}

fn resolve_destination(path: &Path) -> Result<PathBuf> {
    check_reserved(path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if is_link(&metadata) => {
            return Err(Error::Privacy(
                "the configuration file cannot be a symbolic link or reparse point".into(),
            ))
        }
        Ok(metadata) if !metadata.is_file() => {
            return Err(Error::Config("configuration must be a regular file".into()))
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    // Resolve existing directory aliases (not the leaf), including macOS /var
    // and /tmp. Keep missing suffixes so opening a new file is side-effect free.
    let mut ancestor = path
        .parent()
        .ok_or_else(|| Error::Config("configuration needs a parent directory".into()))?;
    let mut suffix = Vec::new();
    let mut parent = loop {
        match ancestor.canonicalize() {
            Ok(parent) => break parent,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if fs::symlink_metadata(ancestor).is_ok_and(|metadata| is_link(&metadata)) {
                    return Err(Error::Privacy(
                        "configuration parent is a dangling symbolic link".into(),
                    ));
                }
                suffix.push(
                    ancestor
                        .file_name()
                        .ok_or_else(|| Error::Config("invalid configuration parent".into()))?
                        .to_owned(),
                );
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| Error::Config("invalid configuration parent".into()))?;
            }
            Err(error) => return Err(error.into()),
        }
    };
    if !parent.is_dir() {
        return Err(Error::Config(
            "configuration parent must be a directory".into(),
        ));
    }
    for part in suffix.into_iter().rev() {
        parent.push(part);
    }
    let resolved = parent.join(
        path.file_name()
            .ok_or_else(|| Error::Config("invalid configuration filename".into()))?,
    );
    check_destination(&resolved)?;
    Ok(resolved)
}

fn check_reserved(path: &Path) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name == ".env"
        || name.starts_with(".env.")
        || path
            .components()
            .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
    {
        return Err(Error::Privacy(
            "the editor cannot write credential files or Git metadata".into(),
        ));
    }
    Ok(())
}

fn check_destination(path: &Path) -> Result<()> {
    check_reserved(path)?;
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if is_link(&metadata) => {
                return Err(Error::Privacy(
                    "configuration paths cannot contain symbolic links or reparse points".into(),
                ))
            }
            Ok(metadata) if ancestor == path && !metadata.is_file() => {
                return Err(Error::Config("configuration must be a regular file".into()))
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn read_current(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !file.metadata()?.is_file() {
        return Err(Error::Config("configuration must be a regular file".into()));
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(Error::Config(
            "configuration exceeds the editor's 1 MiB limit".into(),
        ));
    }
    Ok(Some(bytes))
}

struct PendingFile {
    path: PathBuf,
}

impl PendingFile {
    fn create(directory: &Path) -> Result<(File, Self)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..32 {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = directory.join(format!(
                ".solascope-config-{}-{nonce}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(file) => return Ok((file, Self { path })),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(Error::Config(
            "cannot reserve a temporary configuration file".into(),
        ))
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(document: &ConfigDocument, key: &str) -> Field {
        document
            .fields
            .iter()
            .find(|field| field.key() == key)
            .unwrap()
            .clone()
    }

    #[test]
    fn comments_do_not_change_boolean_values_and_optional_types_can_be_repaired() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        fs::write(&path, "[privacy]\nremote_opt_in = true # keep\n[context]\nmax_lines = 'invalid'\n[embedding]\ntokens_per_minute=1000\n").unwrap();
        let mut doc = ConfigDocument::isolated(path, root.path(), Scope::Project).unwrap();
        let toggle = field(&doc, "privacy.remote_opt_in");
        assert_eq!(doc.input(&toggle), "true");
        doc.set(&toggle, "false").unwrap();
        assert!(doc.document.to_string().contains("false # keep"));
        let max_lines = field(&doc, "context.max_lines");
        assert_eq!(max_lines.kind, Kind::Integer);
        doc.set(&max_lines, "300").unwrap();
        let budget = field(&doc, "embedding.tokens_per_minute");
        assert_eq!(doc.display(&budget), "1000");
        doc.save().unwrap();
    }

    #[test]
    fn unknown_sections_can_be_removed_without_losing_valid_settings() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        fs::write(
            &path,
            "[search]\nlimit=8\n[typo]\nvalue=3\n[empty_unknown]\n",
        )
        .unwrap();
        let mut doc = ConfigDocument::isolated(path.clone(), root.path(), Scope::Project).unwrap();
        doc.remove(&field(&doc, "typo.value"));
        doc.remove(&field(&doc, "empty_unknown"));
        doc.save().unwrap();
        assert_eq!(
            validate_config_text(root.path(), &path, &fs::read_to_string(&path).unwrap())
                .unwrap()
                .search
                .limit,
            8
        );
    }

    #[test]
    fn sensitive_file_values_are_masked() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        fs::write(&path, "[embedding]\nprivate_token='not-a-real-key'\n").unwrap();
        let doc = ConfigDocument::isolated(path, root.path(), Scope::Explicit).unwrap();
        let private = field(&doc, "embedding.private_token");
        assert_eq!(doc.display(&private), "[hidden]");
    }

    #[test]
    fn missing_user_file_is_not_created_until_save_and_stays_portable() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("user/config.toml");
        let mut doc = ConfigDocument::isolated(path.clone(), root.path(), Scope::User).unwrap();
        assert!(!path.parent().unwrap().exists());
        assert!(!doc.dirty());
        let setting = field(&doc, "search.limit");
        doc.set(&setting, "12").unwrap();
        doc.save().unwrap();
        assert!(!doc.dirty());
        let config: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(config["search"]["limit"].as_integer(), Some(12));
        assert!(config["project"].get("root").is_none());
        assert!(config["project"].get("index_dir").is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn edits_preserve_comments_unrelated_keys_and_literal_paths() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        let original = "# Keep this\n[search]\nlimit = 5 # trailing comment\nmode = 'lexical'\n\n[rerank]\ncache_dir = 'old'\n";
        fs::write(&path, original).unwrap();
        let mut doc = ConfigDocument::isolated(path.clone(), root.path(), Scope::Project).unwrap();
        let limit = field(&doc, "search.limit");
        doc.set(&limit, "8").unwrap();
        let cache = field(&doc, "rerank.cache_dir");
        doc.set(&cache, r"C:\models\含 空格").unwrap();
        let rendered = doc.document.to_string();
        assert!(rendered.contains("# Keep this"));
        assert!(rendered.contains("limit = 8 # trailing comment"));
        assert!(rendered.contains("mode = 'lexical'"));
        let value: toml::Value = toml::from_str(&rendered).unwrap();
        assert_eq!(
            value["rerank"]["cache_dir"].as_str(),
            Some(r"C:\models\含 空格")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        doc.remove(&limit);
        assert!(doc.item(&limit).is_none());
    }

    #[test]
    fn invalid_save_and_concurrent_edits_never_overwrite_the_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        fs::write(&path, "[search]\nlimit=5\n").unwrap();
        let mut doc = ConfigDocument::isolated(path.clone(), root.path(), Scope::Explicit).unwrap();
        let limit = field(&doc, "search.limit");
        doc.set(&limit, "0").unwrap();
        assert!(doc.save().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "[search]\nlimit=5\n");
        doc.set(&limit, "8").unwrap();
        fs::write(&path, "# External change\n[search]\nlimit=7\n").unwrap();
        assert!(doc
            .save()
            .unwrap_err()
            .to_string()
            .contains("changed on disk"));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# External change\n[search]\nlimit=7\n"
        );
        assert!(doc.dirty());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_missing_file_created_concurrently_is_not_replaced() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        let mut doc = ConfigDocument::isolated(path.clone(), root.path(), Scope::Project).unwrap();
        fs::write(&path, "# Someone else created this\n").unwrap();
        assert!(doc.save().is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# Someone else created this\n"
        );
    }

    #[test]
    fn arrays_booleans_optional_fields_and_invalid_types_are_handled() {
        let root = tempfile::tempdir().unwrap();
        let mut doc =
            ConfigDocument::isolated(root.path().join("config.toml"), root.path(), Scope::Project)
                .unwrap();
        for (key, input) in [
            ("project.exclude", "[\"generated/**\", \"*.log\"]"),
            ("privacy.remote_opt_in", "false"),
            ("context.max_lines", "300"),
        ] {
            let setting = field(&doc, key);
            doc.set(&setting, input).unwrap();
        }
        let limit = field(&doc, "search.limit");
        assert!(doc.set(&limit, "'eight'").is_err());
        assert!(doc.set(&limit, "8\nother=9").is_err());
        doc.save().unwrap();
        let config =
            validate_config_text(root.path(), &doc.path, &doc.document.to_string()).unwrap();
        assert!(!config.privacy.remote_opt_in);
        assert_eq!(config.context.max_lines, Some(300));
        assert_eq!(config.project.exclude.len(), 2);
    }

    #[test]
    fn credential_files_git_metadata_directories_and_oversized_files_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        for name in [".env", ".env.local", ".git/config.toml"] {
            assert!(
                ConfigDocument::isolated(root.path().join(name), root.path(), Scope::Explicit)
                    .is_err()
            );
        }
        assert!(
            ConfigDocument::isolated(root.path().to_path_buf(), root.path(), Scope::Explicit)
                .is_err()
        );
        let path = root.path().join("large.toml");
        fs::write(&path, vec![b' '; MAX_CONFIG_BYTES + 1]).unwrap();
        assert!(ConfigDocument::isolated(path, root.path(), Scope::Explicit).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn parent_directory_aliases_are_resolved_without_following_leaf_links() {
        let root = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let alias = workspace.path().join("alias");
        std::os::unix::fs::symlink(root.path(), &alias).unwrap();
        let path = alias.join("new/config.toml");
        let mut doc = ConfigDocument::isolated(path.clone(), root.path(), Scope::Project).unwrap();
        assert_eq!(
            doc.path,
            root.path().canonicalize().unwrap().join("new/config.toml")
        );
        assert!(!path.exists());
        let limit = field(&doc, "search.limit");
        doc.set(&limit, "8").unwrap();
        doc.save().unwrap();
        assert!(fs::symlink_metadata(alias)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            validate_config_text(root.path(), &path, &fs::read_to_string(&path).unwrap())
                .unwrap()
                .search
                .limit,
            8
        );
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_and_read_only_files_are_not_replaced() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target.toml");
        fs::write(&target, "[search]\nlimit=5\n").unwrap();
        let link = root.path().join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(ConfigDocument::isolated(link, root.path(), Scope::Explicit).is_err());
        let mut doc =
            ConfigDocument::isolated(target.clone(), root.path(), Scope::Explicit).unwrap();
        let limit = field(&doc, "search.limit");
        doc.set(&limit, "8").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o400)).unwrap();
        assert!(doc.save().is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "[search]\nlimit=5\n");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    }
}
