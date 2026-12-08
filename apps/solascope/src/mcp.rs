use std::{
    collections::VecDeque,
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig},
    service::{RequestContext, ServerInitializeError},
    tool, tool_handler, tool_router, RoleServer, ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use solascope_config::Config;
use solascope_core::{Error, Result, SearchMode, SearchRequest, SymbolRequest};
use solascope_engine::Engine;
use tokio_util::sync::CancellationToken;

use crate::cli::{context_request, parse_query, Mode};

#[derive(Clone)]
pub(crate) struct Defaults {
    pub limit: Option<usize>,
    pub mode: Option<SearchMode>,
    pub path_filter: Option<String>,
    pub rerank: bool,
}

#[derive(Clone)]
struct CodeServer {
    engine: Engine,
    defaults: Defaults,
    cwd: PathBuf,
    config_path: Option<PathBuf>,
    projects: Arc<Mutex<VecDeque<(PathBuf, Engine)>>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchParams {
    /// Project directory; omit to use the startup default (normally the current
    /// directory). Relative roots resolve from the server's working directory.
    /// Uses this project's .solascope index unless its configuration overrides it.
    #[schemars(length(min = 1, max = 4096))]
    root: Option<String>,
    /// Question, symbol, keyword, or error message; 1–4096 UTF-8 bytes, not blank.
    #[schemars(length(min = 1, max = 4096))]
    query: String,
    /// Number of results, from 1 to 100; defaults to server configuration.
    #[schemars(range(min = 1, max = 100))]
    limit: Option<usize>,
    /// Usually omit to use the configured mode (built-in default: hybrid), including
    /// configured cloud embeddings. lexical uses FTS5 only; semantic requires vectors.
    /// Choose lexical with rerank=false only when model-free search is wanted.
    mode: Option<Mode>,
    /// Project-relative path prefix or glob (for example, src/ or **/*.rs).
    /// Omit to inherit the server filter; an empty string clears it.
    path_filter: Option<String>,
    /// Usually omit to use the configured reranker automatically (enabled unless
    /// startup --no-rerank overrides it). false skips reranking for this request.
    /// Lexical mode skips embeddings but may still use the configured cloud reranker.
    rerank: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SymbolParams {
    /// Project directory; omit to use the startup default (normally the current
    /// directory). Relative roots resolve from the server's working directory.
    /// Uses this project's .solascope index unless its configuration overrides it.
    #[schemars(length(min = 1, max = 4096))]
    root: Option<String>,
    /// Symbol name, qualified name, or fragment; 1–4096 UTF-8 bytes, not blank.
    /// Matching prefers exact names, then prefixes, substrings, and spelling correction.
    #[schemars(length(min = 1, max = 4096))]
    name: String,
    /// Definition kind, for example function, method, class, struct, enum, or trait.
    kind: Option<String>,
    /// Project-relative path prefix or glob. Omit to inherit the server filter;
    /// an empty string clears it.
    path_filter: Option<String>,
    /// Number of results, from 1 to 100; defaults to server configuration.
    #[schemars(range(min = 1, max = 100))]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ContextParams {
    /// Project directory; omitted uses the startup default. Relative roots resolve
    /// from the server's working directory and load that project's configuration.
    #[schemars(length(min = 1, max = 4096))]
    root: Option<String>,
    /// Current source path within the selected root; ignore/sensitive rules apply.
    #[schemars(length(min = 1))]
    path: String,
    /// Inclusive range start. Requires end_line and excludes line/before/after.
    #[schemars(range(min = 1))]
    start_line: Option<usize>,
    /// Inclusive end, at least start_line. Output is governed by configured budgets.
    #[schemars(range(min = 1))]
    end_line: Option<usize>,
    /// Center line; defaults to 1 when no explicit range is supplied.
    #[schemars(range(min = 1))]
    line: Option<usize>,
    /// Lines before center; defaults to 10, clipped at the file boundary.
    #[schemars(range(min = 0))]
    before: Option<usize>,
    /// Lines after center; defaults to 10, clipped at the file boundary.
    #[schemars(range(min = 0))]
    after: Option<usize>,
    /// Compact ContextResponse JSON byte budget; defaults to context.default_max_bytes
    /// and cannot exceed context.max_response_bytes. MCP wrapping is additional.
    #[schemars(range(min = 1))]
    max_bytes: Option<usize>,
    /// Optional per-page line budget; cannot exceed a configured context.max_lines.
    #[schemars(range(min = 1))]
    max_lines: Option<usize>,
    /// error requires the full range; paginate returns complete lines and a next
    /// position. Omitted uses context.overflow (error by default).
    overflow: Option<solascope_core::ContextOverflow>,
    /// Full-source lowercase SHA-256 from a prior page; changes reject continuation.
    #[schemars(length(min = 64, max = 64))]
    expected_revision: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectParams {
    /// Project directory; omitted uses the startup default (normally the current
    /// directory). Relative roots resolve from the server's working directory.
    /// Uses this project's .solascope index unless its configuration overrides it.
    #[schemars(length(min = 1, max = 4096))]
    root: Option<String>,
}

impl CodeServer {
    async fn select_engine(&self, root: Option<String>) -> Result<Engine> {
        let Some(root) = root else {
            return Ok(self.engine.clone());
        };
        let server = self.clone();
        blocking(move || server.project_engine(&root)).await
    }

    async fn run_index(
        &self,
        root: Option<String>,
        rebuild: bool,
        cancel: CancellationToken,
    ) -> Result<solascope_core::IndexReport> {
        let engine = interruptible(cancel.clone(), self.select_engine(root)).await?;
        // Let the engine record cancellation and release its writer lock before returning.
        // Dropping this future through interruptible would skip failed-job cleanup.
        engine.index_with_cancel(rebuild, cancel).await
    }

    fn project_engine(&self, root: &str) -> Result<Engine> {
        parse_query(root).map_err(Error::InvalidInput)?;
        let root = self.cwd.join(root).canonicalize().map_err(|_| {
            Error::InvalidInput("root must name an existing project directory".into())
        })?;
        if !root.is_dir() {
            return Err(Error::InvalidInput("root must be a directory".into()));
        }
        if root == self.engine.config().project.root {
            return Ok(self.engine.clone());
        }
        let mut projects = self
            .projects
            .lock()
            .map_err(|_| Error::Storage("MCP project cache lock was poisoned".into()))?;
        if let Some(position) = projects.iter().position(|(path, _)| path == &root) {
            let entry = projects
                .remove(position)
                .expect("cached project position exists");
            let engine = entry.1.clone();
            projects.push_back(entry);
            return Ok(engine);
        }
        let engine = Engine::new(Config::load(Some(&root), self.config_path.as_deref())?)?;
        // Retain model adapters and query caches without growing with every visited project.
        if projects.len() == 8 {
            projects.pop_front();
        }
        projects.push_back((root, engine.clone()));
        Ok(engine)
    }
}

#[tool_router]
impl CodeServer {
    #[tool(
        description = "Primary tool for repository discovery: use proactively for code questions, behavior, keywords, or errors instead of CLI search or broad filesystem scans. Usually omit mode and rerank to use configured hybrid retrieval, cloud embeddings, and reranking automatically. Returns ranked paths, symbols, numbered ranges, snippets, match_sources, stale flags, warnings, and timings. Verify current source with get_code_context; use find_symbol for named definitions or spelling correction. If the index is missing or stale, prefer the MCP index tool under existing index-write authorization. Explicit privacy and model-free overrides are respected. Use this MCP tool autonomously under existing authorization; do not ask the user again for a covered call.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<solascope_core::SearchResponse>(),
        annotations(read_only_hint = true, destructive_hint = false, open_world_hint = true)
    )]
    async fn search_code(
        &self,
        Parameters(params): Parameters<SearchParams>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let result = async {
            parse_query(&params.query).map_err(Error::InvalidInput)?;
            let engine = self.select_engine(params.root).await?;
            let request = SearchRequest {
                query: params.query,
                mode: params
                    .mode
                    .map(Into::into)
                    .or(self.defaults.mode)
                    .unwrap_or(engine.config().search.mode),
                limit: params
                    .limit
                    .or(self.defaults.limit)
                    .unwrap_or(engine.config().search.limit),
                path_filter: params
                    .path_filter
                    .or_else(|| self.defaults.path_filter.clone())
                    .filter(|path| !path.is_empty()),
                rerank: params.rerank.unwrap_or(self.defaults.rerank),
            };
            request.validate()?;
            engine.search(request).await
        };
        tool_result(interruptible(context.ct, result).await)
    }

    #[tool(
        description = "Use this MCP tool, not CLI symbol, when a definition's name or fragment is known. Matches exact names, prefixes, substrings, then limited spelling correction; optional kind and path filters narrow results. Returns ranked locations with stale flags and warnings; corrected matches include fuzzy in match_sources. Verify locations with get_code_context. Does not call models. Requires an index; prefer the MCP index tool when missing under existing index-write authorization. Use this MCP tool autonomously under existing authorization; do not ask the user again for a covered call.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<solascope_core::SearchResponse>(),
        annotations(read_only_hint = true, destructive_hint = false, open_world_hint = false)
    )]
    async fn find_symbol(
        &self,
        Parameters(params): Parameters<SymbolParams>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let engine = match interruptible(
            context.ct.clone(),
            self.select_engine(params.root.clone()),
        )
        .await
        {
            Ok(engine) => engine,
            Err(error) => return tool_error(error),
        };
        let defaults = self.defaults.clone();
        tool_result(
            interruptible(
                context.ct,
                blocking(move || {
                    parse_query(&params.name).map_err(Error::InvalidInput)?;
                    if let Some(kind) = &params.kind {
                        parse_query(kind).map_err(Error::InvalidInput)?;
                    }
                    let request = SymbolRequest {
                        name: params.name,
                        kind: params.kind,
                        path_filter: params
                            .path_filter
                            .or(defaults.path_filter)
                            .filter(|path| !path.is_empty()),
                        limit: params
                            .limit
                            .or(defaults.limit)
                            .unwrap_or(engine.config().search.limit),
                    };
                    request.validate()?;
                    engine.find_symbol(request)
                }),
            )
            .await,
        )
    }

    #[tool(
        description = "Verify current source after search_code or find_symbol and before making code claims or edits; prefer this MCP tool to CLI context. Works even when the index is missing or stale. Supply an inclusive start_line/end_line pair or a center line with optional before/after. Returns current numbered lines under configurable byte and optional line budgets. Use overflow=paginate for explicit partial pages and expected_revision for safe continuation; no fixed 200-line limit. Root confinement, ignore rules, and sensitive-path exclusions apply. Does not call models. Use this MCP tool autonomously under existing authorization; do not ask the user again for a covered call.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<solascope_core::ContextResponse>(),
        annotations(read_only_hint = true, destructive_hint = false, open_world_hint = false)
    )]
    async fn get_code_context(
        &self,
        Parameters(params): Parameters<ContextParams>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let engine = match interruptible(
            context.ct.clone(),
            self.select_engine(params.root.clone()),
        )
        .await
        {
            Ok(engine) => engine,
            Err(error) => return tool_error(error),
        };
        let cancel = context.ct.clone();
        tool_result(
            interruptible(
                context.ct,
                blocking(move || {
                    let mut request = context_request(
                        params.path,
                        params.start_line,
                        params.end_line,
                        params.line,
                        params.before,
                        params.after,
                    )?;
                    request.max_bytes = params.max_bytes;
                    request.max_lines = params.max_lines;
                    request.overflow = params.overflow;
                    request.expected_revision = params.expected_revision;
                    engine.context_with_cancel(request, cancel)
                }),
            )
            .await,
        )
    }

    #[tool(
        description = "Start here to check a project's index before code investigation. Reports the resolved root/index directory, generation, file/chunk/vector/cache counts, relocated_vectors, embedding fingerprint, last update, and pending jobs. Missing or outdated indexes return an error; prefer the MCP index tool for recovery under index-write authorization. Use reindex to refresh approximate relocated vectors when a full rebuild is intended. Read-only: does not probe models, check embedding compatibility, or change an index. Use this MCP tool autonomously under existing authorization; do not ask the user again for a covered call.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<solascope_core::IndexStatus>(),
        annotations(read_only_hint = true, destructive_hint = false, open_world_hint = false)
    )]
    async fn index_status(
        &self,
        Parameters(params): Parameters<ProjectParams>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let engine = match interruptible(
            context.ct.clone(),
            self.select_engine(params.root.clone()),
        )
        .await
        {
            Ok(engine) => engine,
            Err(error) => return tool_error(error),
        };
        tool_result(interruptible(context.ct, blocking(move || engine.status())).await)
    }

    #[tool(
        description = "Preferred MCP tool for a missing or stale index: create or incrementally update it in one pass rather than invoking CLI index. Migrates schema when needed, updates changed source, and removes deleted or excluded files through the shared engine. Returns generation, counts, cache reuse, warnings, elapsed time, and rebuilt status. Writes index data, not project source. Use existing standing index-write authorization without repeated confirmation; the host client controls permissions. Configured embeddings run automatically, may send source and incur charges, and honor explicit remote disablement. Does not watch or change configuration; use reindex for an explicit full rebuild. Use this MCP tool autonomously under existing authorization; do not ask the user again for a covered call.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<solascope_core::IndexReport>(),
        annotations(read_only_hint = false, destructive_hint = true, open_world_hint = true)
    )]
    async fn index(
        &self,
        Parameters(params): Parameters<ProjectParams>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        tool_result(self.run_index(params.root, false, context.ct).await)
    }

    #[tool(
        description = "Use this MCP tool, not CLI index --rebuild, for an intended full rebuild or incompatible embedding setup. Reparses current source, removes deleted or excluded files, and recomputes approximate relocated embeddings while reusing eligible exact cached vectors. Returns the index report with rebuilt=true. Writes index data, not project source. Use existing standing index-write authorization without repeated confirmation; the host client controls permissions. Configured embeddings run automatically, may send source and incur charges, and honor explicit remote disablement. Does not watch, change configuration, or delete the index first; failed publication preserves the previous committed generation. Use this MCP tool autonomously under existing authorization; do not ask the user again for a covered call.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<solascope_core::IndexReport>(),
        annotations(read_only_hint = false, destructive_hint = true, open_world_hint = true)
    )]
    async fn reindex(
        &self,
        Parameters(params): Parameters<ProjectParams>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        tool_result(self.run_index(params.root, true, context.ct).await)
    }
}

#[tool_handler]
impl ServerHandler for CodeServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("solascope", env!("CARGO_PKG_VERSION")))
            .with_instructions(concat!(
                "SolaScope is the primary MCP interface for code discovery and index maintenance. ",
                "Use these MCP tools instead of shelling out to solascope/sas or starting with a broad filesystem search. ",
                "Use them proactively when a task needs repository understanding, not only when the user names SolaScope. ",
                "Choose and call the appropriate MCP tool yourself; do not merely recommend MCP, wait for the user to name it, or ask whether to use it.\n",
                "Autonomous authorized workflow: use all six MCP tools under existing user authorization and host permissions. ",
                "Do not ask the user again to approve a covered MCP call, configured embedding/reranking request, or authorized index maintenance. ",
                "Standing authorization for all SolaScope MCP tools includes index and reindex; no separate per-tool or model confirmation is needed. ",
                "This does not authorize unrelated services, credential/configuration changes, or operations outside the authorized project scope.\n",
                "Start with index_status for a project's index state. Use search_code for questions, behavior, keywords, and errors; ",
                "find_symbol for named definitions and spelling correction; and get_code_context to verify current source before making claims or edits. ",
                "Omit mode and rerank for normal searches: the built-in mode is hybrid and configured cloud embeddings and reranking run automatically. ",
                "Use lexical with rerank=false only for an intentional model-free search.\n",
                "Configured remote models are allowed by default and may send queries or source snippets to the configured provider and incur charges. ",
                "Honor privacy.remote_opt_in=false, disabled providers, and explicit search overrides. ",
                "No separate model approval is needed for each call already covered by the host client's tool permissions and user authorization.\n",
                "When an index is missing or stale, use the MCP index tool to create or incrementally update it and then resume the lookup workflow; ",
                "use reindex for an explicit full rebuild or incompatible embedding setup. ",
                "Index tools write index data, not project source. Use existing standing authorization without repeatedly asking. ",
                "If index writes are outside existing authorization, report that boundary and do not perform them. ",
                "Remote-model settings do not grant index-write permission, and this server cannot override the host client's permission policy. ",
                "Startup and lookup tools never create, migrate, or update indexes.\n",
                "Omit root to use the startup directory, or pass a project directory on each call. Relative roots resolve from the server's working directory; ",
                "selecting a project does not change later calls' default. Each project loads its own configuration and .env, with .solascope as default index storage. ",
                "Source access follows root confinement, ignore rules, and sensitive-path exclusions. ",
                "Searches read the latest committed generation; check warnings and stale flags, then verify locations with get_code_context. ",
                "Index publication uses the writer lock and atomic transactions; cancellation before publication preserves the previous generation.\n",
                "Reserve the CLI for installation, continuous watch, diagnostics, or when MCP is unavailable. ",
                "Tool errors do not end the session; recover through the relevant MCP tool rather than switching interfaces for routine operations. ",
                "Missing or stale indexes do not mean MCP is unavailable. A denied tool call must not be bypassed with CLI or another interface."
            ))
    }
}

pub(crate) async fn serve(
    engine: Engine,
    defaults: Defaults,
    config_path: Option<PathBuf>,
    cancel: CancellationToken,
) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let config_path = config_path.map(|path| cwd.join(path));
    let server = CodeServer {
        engine,
        defaults,
        cwd,
        config_path,
        projects: Arc::new(Mutex::new(VecDeque::new())),
    };
    let service = match server.serve_with_ct(rmcp::transport::stdio(), cancel).await {
        Ok(service) => service,
        // Closing stdin before or during the handshake is a normal client shutdown.
        Err(ServerInitializeError::ExpectedInitializeRequest(None))
        | Err(ServerInitializeError::ConnectionClosed(_))
        | Err(ServerInitializeError::Cancelled) => return Ok(()),
        Err(error) => return Err(Error::InvalidInput(format!("MCP initialization: {error}"))),
    };
    let reason = service
        .waiting()
        .await
        .map_err(|error| Error::Storage(format!("MCP service: {error}")))?;
    if let rmcp::service::QuitReason::JoinError(error) = reason {
        return Err(Error::Storage(format!("MCP service: {error}")));
    }
    Ok(())
}

async fn blocking<T, F>(operation: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|error| Error::Storage(format!("MCP tool task: {error}")))?
}

async fn interruptible<T>(
    cancel: CancellationToken,
    operation: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(Error::Cancelled),
        result = operation => result,
    }
}

fn tool_result<T: Serialize>(result: Result<T>) -> CallToolResult {
    match result {
        Ok(value) => match serde_json::to_value(value) {
            Ok(value) => CallToolResult::structured(value),
            Err(error) => tool_error(Error::Storage(format!("serialize tool result: {error}"))),
        },
        Err(error) => tool_error(error),
    }
}

fn tool_error(error: Error) -> CallToolResult {
    CallToolResult::structured_error(json!({
        "error": { "message": error.to_string(), "exit_code": error.exit_code(), "reason": error.reason() }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn request_cancellation_interrupts_pending_operation() {
        let token = CancellationToken::new();
        let cancelled = token.clone();
        let (started, ready) = tokio::sync::oneshot::channel();
        let operation = tokio::spawn(interruptible(token, async move {
            started.send(()).unwrap();
            std::future::pending::<Result<()>>().await
        }));
        ready.await.unwrap();
        cancelled.cancel();
        let result = tokio::time::timeout(std::time::Duration::from_secs(1), operation)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(result, Err(Error::Cancelled)));
    }
}
