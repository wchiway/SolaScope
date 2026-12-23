use std::path::{Path, PathBuf};

use clap::{Args, Parser, Subcommand, ValueEnum};
use schemars::JsonSchema;
use serde::Deserialize;
use solascope_core::{ContextOverflow, ContextRequest, Error, Result, SearchMode};

#[derive(Debug, Parser)]
#[command(
    name = "solascope",
    bin_name = "solascope",
    version,
    about = "MCP-first code search with cloud embeddings and reranking",
    disable_help_subcommand = true
)]
pub(crate) struct Cli {
    /// Explicit configuration file.
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,
    /// Project root (defaults to the current directory; positional paths take precedence).
    #[arg(long, global = true)]
    pub root: Option<PathBuf>,
    /// Emit one JSON result; diagnostics always go to stderr.
    #[arg(long, global = true)]
    pub json: bool,
    /// Maximum search results (1..=100); otherwise use configuration.
    #[arg(long, global = true, value_parser = parse_limit)]
    pub limit: Option<usize>,
    /// Retrieval mode; otherwise use configuration.
    #[arg(long, global = true, value_enum)]
    pub mode: Option<Mode>,
    /// Disable result reranking.
    #[arg(long, global = true)]
    pub no_rerank: bool,
    /// Restrict search to a project-relative path or prefix.
    #[arg(long = "path", global = true)]
    pub path_filter: Option<String>,
    /// Enable diagnostic logs on stderr.
    #[arg(short, long, global = true)]
    pub verbose: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Edit user or project configuration in an interactive terminal interface.
    Tui(crate::tui::Options),
    /// Update both CLI entry points from the latest stable GitHub Release.
    Update(crate::update::Options),
    /// Create the user configuration under ~/.solascope without overwriting it.
    Init {
        /// Probe models from the supplied configuration using a fixed sentence.
        #[arg(long)]
        probe: bool,
    },
    /// Create .solascopeignore in the project root without overwriting it.
    Ignore {
        /// Project directory; defaults to the current directory.
        path: Option<PathBuf>,
    },
    /// Recursively index the current directory or an explicit path.
    Index {
        /// Directory to index; defaults to the current directory.
        path: Option<PathBuf>,
        #[arg(long)]
        rebuild: bool,
        /// Keep watching after indexing (also enabled by index.watch).
        #[arg(long, conflicts_with = "no_watch")]
        watch: bool,
        /// Override index.watch and exit after the initial scan.
        #[arg(long, conflicts_with = "watch")]
        no_watch: bool,
        #[arg(long)]
        probe: bool,
    },
    /// Search indexed source code.
    Search {
        #[arg(value_parser = parse_query)]
        query: String,
    },
    /// Find symbol definitions.
    Symbol {
        #[arg(value_parser = parse_query)]
        name: String,
        #[arg(long, value_parser = parse_query)]
        kind: Option<String>,
    },
    /// Show index generation and model status.
    Status,
    /// Serve code search and explicit index/reindex MCP tools over stdio.
    Mcp {
        #[arg(long)]
        probe: bool,
    },
    /// Recursively watch source changes until interrupted.
    Watch {
        /// Directory to watch; defaults to the current directory.
        path: Option<PathBuf>,
        #[arg(long)]
        probe: bool,
    },
    /// Read at most 200 lines / 64 KiB of project source.
    Context(ContextArgs),
    /// Diagnose configuration, storage, and optionally model services.
    Doctor {
        #[arg(long)]
        models: bool,
        #[arg(long)]
        prune_cache: bool,
    },
}

impl Command {
    pub fn project_path(&self) -> Option<&Path> {
        match self {
            Self::Ignore { path } | Self::Index { path, .. } | Self::Watch { path, .. } => {
                path.as_deref()
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    Lexical,
    Semantic,
    Hybrid,
}

impl From<Mode> for SearchMode {
    fn from(value: Mode) -> Self {
        match value {
            Mode::Lexical => Self::Lexical,
            Mode::Semantic => Self::Semantic,
            Mode::Hybrid => Self::Hybrid,
        }
    }
}

#[derive(Debug, Args)]
pub(crate) struct ContextArgs {
    /// Project-relative path, optionally followed by :LINE.
    pub location: String,
    #[arg(long, visible_alias = "start", value_parser = parse_line, requires = "end_line", conflicts_with = "line")]
    pub start_line: Option<usize>,
    #[arg(long, visible_alias = "end", value_parser = parse_line, requires = "start_line", conflicts_with = "line")]
    pub end_line: Option<usize>,
    #[arg(long, value_parser = parse_line)]
    pub line: Option<usize>,
    #[arg(long, value_parser = parse_radius, conflicts_with = "start_line")]
    pub before: Option<usize>,
    #[arg(long, value_parser = parse_radius, conflicts_with = "start_line")]
    pub after: Option<usize>,
    /// Compact ContextResponse JSON byte budget, within server configuration.
    #[arg(long, value_parser = parse_budget)]
    pub max_bytes: Option<usize>,
    /// Optional per-page line budget, within any configured line limit.
    #[arg(long, value_parser = parse_budget)]
    pub max_lines: Option<usize>,
    /// Return an explicit partial page or require the entire requested range.
    #[arg(long, value_parser = ["error", "paginate"])]
    pub overflow: Option<String>,
    /// Require the same full-source SHA-256 revision when continuing a page.
    #[arg(long)]
    pub expected_revision: Option<String>,
}

impl ContextArgs {
    pub fn request(&self) -> Result<ContextRequest> {
        let (path, suffix) = match self.location.rsplit_once(':') {
            Some((path, line)) => {
                let line = parse_line(line).map_err(Error::InvalidInput)?;
                (path.to_owned(), Some(line))
            }
            None => (self.location.clone(), None),
        };
        if suffix.is_some()
            && (self.line.is_some() || self.start_line.is_some() || self.end_line.is_some())
        {
            return Err(Error::InvalidInput(
                "use either path:line, --line, or --start-line/--end-line".into(),
            ));
        }
        let mut request = context_request(
            path,
            self.start_line,
            self.end_line,
            suffix.or(self.line),
            self.before,
            self.after,
        )?;
        request.max_bytes = self.max_bytes;
        request.max_lines = self.max_lines;
        request.overflow = self.overflow.as_deref().map(|value| {
            if value == "paginate" {
                ContextOverflow::Paginate
            } else {
                ContextOverflow::Error
            }
        });
        request.expected_revision = self.expected_revision.clone();
        request.validate()?;
        Ok(request)
    }
}

pub(crate) fn context_request(
    path: String,
    start_line: Option<usize>,
    end_line: Option<usize>,
    line: Option<usize>,
    before: Option<usize>,
    after: Option<usize>,
) -> Result<ContextRequest> {
    if (start_line.is_some() || end_line.is_some())
        && (line.is_some() || before.is_some() || after.is_some())
    {
        return Err(Error::InvalidInput(
            "use a range or line/before/after, not both".into(),
        ));
    }
    let request = ContextRequest {
        path,
        start_line,
        end_line,
        line: if start_line.is_none() && end_line.is_none() {
            Some(line.unwrap_or(1))
        } else {
            line
        },
        before: before.unwrap_or(10),
        after: after.unwrap_or(10),
        ..Default::default()
    };
    request.validate()?;
    Ok(request)
}

pub(crate) fn parse_query(value: &str) -> std::result::Result<String, String> {
    solascope_core::validate_query(value, 1).map_err(|error| error.to_string())?;
    Ok(value.to_owned())
}

fn parse_limit(value: &str) -> std::result::Result<usize, String> {
    let value = value
        .parse::<usize>()
        .map_err(|_| "limit must be an integer")?;
    if !(1..=100).contains(&value) {
        return Err("limit must be between 1 and 100".into());
    }
    Ok(value)
}

fn parse_line(value: &str) -> std::result::Result<usize, String> {
    let value = value
        .parse::<usize>()
        .map_err(|_| "line must be a positive integer")?;
    if value == 0 {
        return Err("line must be a positive integer".into());
    }
    Ok(value)
}

fn parse_radius(value: &str) -> std::result::Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| "context radius must be a nonnegative integer".into())
}

fn parse_budget(value: &str) -> std::result::Result<usize, String> {
    let value = value
        .parse::<usize>()
        .map_err(|_| "context budget must be an integer")?;
    if value == 0 {
        return Err("context budget must be positive".into());
    }
    Ok(value)
}
