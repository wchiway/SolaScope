# MCP integration

SolaScope's stdio MCP server is the primary interface for coding agents. It offers four read-only lookup tools and two index-maintenance tools, sharing the same engine and local index as the companion CLI.

Start the server through your MCP client or from the project directory:

```bash
solascope mcp
```

No CLI pre-indexing is required. Use MCP `index` to create or update an index under the host client's index-write authorization. Configure cloud embedding and reranking providers once; normal searches use them automatically without a separate remote opt-in step.

- No startup root or index path is required. The default project is the server's current working directory. An optional startup `--root` or process `SOLASCOPE__PROJECT__ROOT` changes that default.
- All six tools accept an optional `root` project directory, so a client can select a project on each call. Absolute paths are accepted; relative roots resolve from the server's working directory. Omitting `root` or passing `null` uses the startup default, even after calls to another project.
- A selected project's index defaults to `<root>/.solascope/`. `root` selects the source project, not a database file; `project.index_dir` can still override storage through normal configuration.
- Startup never creates, updates, or migrates an index. The four lookup tools also never do so; `index` and `reindex` perform one-shot index mutations. Use standing index-write authorization when granted; search authorization alone does not authorize writes. A separate `watch` / `index --watch` process is still needed for continuous updates.
- Stdout carries protocol messages only. Diagnostics go to stderr and, by default, `logs/solascope.log` beside the active configuration. `log.persist = false` disables the automatic copy; an explicit `log.output` can redirect traces to a protected file within the project.
- Each selected project loads its own `config.toml` and sibling `.env`, including custom index storage, parser, privacy, models, and search defaults. For compatibility, the legacy `.solascope.toml` is loaded only if `config.toml` is absent in the selected configuration directory; the two files are never merged. User defaults come from `~/.solascope/config.toml` or `$env:USERPROFILE\.solascope\config.toml` on Windows, with [legacy fallbacks](configuration.md#sources-and-precedence). Startup `--config FILE` remains an exact-path settings override for every project and accepts any filename, including the legacy name. Tool arguments override startup `--limit`, `--mode`, `--path`, and `--no-rerank`, which override project defaults.
- Search, symbol lookup, and status require an existing index. Recover missing indexes and outdated schemas or chunking rules through MCP `index`; use `reindex` when a full rebuild is intended, under index-write authorization. Do not switch to CLI for routine recovery when MCP is available. Context reads current source and works without an index.
- Each search or symbol call reads the latest committed index generation. MCP `index` and `reindex`, or a separate indexing process, can publish updates while the server stays running. Current ignore and sensitive-path checks apply on every call.

## Client configuration

Clients that use an `mcpServers` configuration can launch the server as follows. For autonomous use, configure SolaScope tool permissions once in the host client, including `index` and `reindex` when index writes are authorized. Configured cloud models may receive queries/source and charge for requests. SolaScope respects client permissions but cannot change or bypass them; remote-model permission is separate from index-write authorization.

```json
{
  "mcpServers": {
    "solascope": {
      "command": "solascope",
      "args": ["mcp"]
    }
  }
}
```

For Claude Code:

```bash
claude mcp add solascope -- solascope mcp
```

If `solascope` is not on `PATH`, set `command` to the binary's absolute path. `sas` is an equivalent entry point. The current directory is the server process's working directory chosen by the client; an agent working elsewhere should pass that project's absolute `root`.

For example, tool arguments for searching another project can be:

```json
{ "root": "/abs/path/to/project", "query": "where are transactions committed" }
```

Calling `index_status` with `{}` inspects the default project; `{ "root": "/abs/path/to/project" }` reports another project's resolved root and index directory. The same optional `root` argument selects the project for `index` and `reindex`. No tool changes the process working directory or the default for subsequent calls.

With index-write authorization in place, call `index` with `{}` to create or incrementally update the startup-default project, or `{ "root": "/abs/path/to/project" }` to select another existing directory. `reindex` accepts the same arguments and requests a full rebuild. Existing standing authorization can cover these calls; it need not be obtained again for each update.

The server retains engines for up to eight additional projects to reuse model adapters and query caches. Project settings and `.env` are loaded on first access and again if an evicted project is revisited. Restart after configuration edits for consistent refresh; index generations and ignore files are checked on each call.

Remote-model keys can be stored in a `.env` beside the user configuration: `~/.solascope/.env` on Linux/macOS or `$env:USERPROFILE\.solascope\.env` on Windows (PowerShell syntax). Client-provided `env` values become process variables and take precedence. `--config FILE` also loads a `.env` beside FILE. Restart the server after editing the file. Keep keys out of arguments, URLs, and TOML values.

`privacy.remote_opt_in` defaults to `true`: configured cloud embedding and reranking run without a separate service opt-in. An explicit `false` still blocks remote providers and is never overridden by an MCP call. Existing configuration files are not rewritten; if an older file sets `false`, change that setting once and restart the server to enable cloud use. Embedding and reranking are configured independently; see the [configuration reference](configuration.md).

End-to-end protocol tests use a raw JSON-RPC client and an rmcp SDK client. The client examples have not been tested with every commercial MCP client.

### Optional startup probe

```bash
solascope mcp --probe
```

`--probe` tests the startup default project's configured models with fixed sentences, without reading source code for probe input. Requests may incur model charges, and local models require their runtime to be available. A failed probe prevents normal startup. Reports go only to stderr. Without the flag, startup does not issue an inference probe.

## Agent workflow and standing authorization

When a task needs repository understanding, agents should proactively and directly use SolaScope MCP as their primary discovery interface. Do not wait for the user to name SolaScope, merely recommend its tools, or start with shell commands or broad filesystem scans. The server's initialization instructions and tool descriptions reinforce this workflow:

1. Call `index_status` for the relevant project to check its resolved root, index generation, and pending jobs.
2. If the index is missing/outdated or lookup results are `stale`, call MCP `index` under existing index-write authorization, then retry the lookup. Do not require CLI pre-indexing or use `reindex` for routine incremental recovery.
3. Use `search_code` for questions about behavior, keywords, or errors. Normally omit `mode` and `rerank`: the built-in mode is `hybrid`, with configured cloud embeddings and reranking enabled unless settings or startup options override them.
4. Use `find_symbol` when a definition name is known, including limited spelling correction. This dedicated lookup does not need a model request.
5. Use `get_code_context` to verify current source before making claims or edits. Check warnings and `stale` flags; indexed snippets and line numbers are discovery hints, not authoritative current evidence.
6. After source changes, use MCP `index` for an incremental update. Use `reindex` only for an intended full rebuild, including incompatible embedding settings. Recover failed calls through the relevant MCP tool; only if MCP is unavailable, report that limitation and fall back to local inspection. Reserve the CLI for installation, diagnostics, and continuous watching, not routine MCP discovery or recovery.

Reuse authorization already granted for the project. When a user grants standing authorization for all six SolaScope MCP tools, call them autonomously without asking again for covered lookups, configured embedding/reranking requests, or `index` / `reindex` operations. If index writes are not covered, obtain that authorization before writing; permission to use remote models or lookup tools alone is not index-write permission.

For reusable project guidance, add the following to the host agent's instruction file (for example, `AGENTS.md` or `CLAUDE.md`). It reuses existing authorization rather than assuming every client has granted it:

```text
When repository understanding is needed, proactively use SolaScope MCP first.
Do not wait for the user to name it, merely recommend it, or start with shell
commands or broad filesystem scans. Call index_status; if the index is missing,
outdated, or results are stale, use authorized MCP index and retry the lookup.
Use search_code for questions, find_symbol for named definitions, and
get_code_context to verify current source before claims or edits. Normally omit
mode and rerank so configured embeddings and reranking run automatically.
Use index for incremental updates and reindex only for an intended full rebuild,
including incompatible embedding settings. Recover errors through the relevant
MCP tool; only if MCP is unavailable, report it and fall back to local inspection.
Reuse user-granted standing authorization without asking again for covered tool
calls, configured embedding/reranking requests, or index/reindex operations.
Honor privacy restrictions, sensitive-path exclusions, explicit disablement,
and the host's permission policy; obtain any authorization not already granted.
```

The host still chooses tools and controls approval prompts; these instructions and tool annotations cannot disable client prompts, bypass host permission policy, or grant the server permission. `privacy.remote_opt_in` governs configured model access, not host tool approval or index writes. Explicit privacy restrictions, disabled providers, and source-visibility controls remain effective. Configured cloud calls may send queries/source and incur charges; no provider or credentials are discovered automatically.

To intentionally avoid model calls for a search, use:

```json
{ "query": "transaction", "mode": "lexical", "rerank": false }
```

## Tools

`tools/list` includes parameter descriptions, typed `outputSchema` values for successful structured results, and per-tool annotations. The four lookup tools (`search_code`, `find_symbol`, `get_code_context`, and `index_status`) have `readOnlyHint: true` and `destructiveHint: false`; `search_code` has `openWorldHint: true` because configured models may use a remote service, while the other three have `openWorldHint: false`. The `index` and `reindex` tools have `readOnlyHint: false`, `destructiveHint: true`, and `openWorldHint: true`; they are not advertised as idempotent. These annotations describe behavior and do not replace client/user authorization. Configured diagnostics can still write logs.

Choose the tool by its purpose and index boundary:

| Tool | Use | Index access |
| --- | --- | --- |
| `index_status` | Start here: inspect the selected project, index generation, counts, and pending jobs | Read-only; requires an existing compatible index |
| `search_code` | Primary discovery for questions, behavior, keywords, and errors; configured embeddings/reranking run automatically | Read-only; requires an index |
| `find_symbol` | Locate named definitions and correct limited spelling errors without model calls | Read-only; requires an index |
| `get_code_context` | Verify current numbered source before claims or edits | Does not access the index; works without one |
| `index` | Create a missing index, migrate outdated storage, or incrementally refresh changed source | One-shot index write |
| `reindex` | Request an explicit full rebuild, including refreshing approximate relocated vectors | One-shot index write |

Maintenance tools write index data, not project source. Both share Engine's configuration, privacy checks, writer lock, and atomic publication. Tools do not offer watch or model-probe options.

The four lookup tools do not write or migrate indexes. The `index` and `reindex` tools can create/migrate/update them under index-write authorization, including standing authorization. All tools accept the same optional project selector:

| Parameter | Type | Description |
| --- | --- | --- |
| `root` | string | Existing project directory; omitted/null uses the startup default. Relative to the server's working directory; default index is `<root>/.solascope/` |

Source paths and `path_filter` are relative to the selected project. `root` may select another directory, while source reads still enforce that project's confinement, ignore rules, and sensitive-path exclusions.

### search_code

| Parameter | Type | Description |
| --- | --- | --- |
| `query` | string, required | 1–4096 UTF-8 bytes; cannot be blank |
| `limit` | integer | 1–100 |
| `mode` | `lexical` \| `semantic` \| `hybrid` | Usually omit; uses configured mode, with `hybrid` as the built-in default |
| `path_filter` | string | Project-relative path prefix or glob; omitted/null inherits the server filter, `""` clears it |
| `rerank` | boolean | Usually omit; configured reranker is used unless startup `--no-rerank` disables it. `false` skips it for this call |

Lexical mode uses FTS5 without embeddings, semantic mode uses vectors, and hybrid mode combines lexical, symbol, and optional vector retrieval. Reranking is independent and can run in any mode; set `rerank: false` with `mode: "lexical"` to avoid all model calls.

With models disabled, hybrid search uses lexical and symbol retrieval and returns a warning; semantic search returns a model-unavailable error. If `search.semantic_fail_open` allows it, hybrid queries fall back when embeddings are temporarily unavailable or authentication fails. Fingerprint or dimension incompatibility does not fall back. Reranker failures preserve fused order or return an error according to `rerank.fail_open`.

### find_symbol

| Parameter | Type | Description |
| --- | --- | --- |
| `name` | string, required | Symbol name, qualified name, or fragment; 1–4096 bytes |
| `kind` | string | For example, `function`, `method`, `class`, or `struct` |
| `path_filter` | string | Project-relative path prefix or glob; omitted/null inherits the server filter, `""` clears it |
| `limit` | integer | 1–100 |

Matching prefers exact names, prefixes, substrings, then limited spelling correction. Corrected results use `fuzzy` in `match_sources` and are specific to this tool. No embedding or reranking requests are made.

### get_code_context

| Parameter | Type | Description |
| --- | --- | --- |
| `path` | string, required | Project-relative source path |
| `start_line`, `end_line` | integer | Inclusive range, starting at 1 |
| `line`, `before`, `after` | integer | Center line and surrounding lines; an alternative to the explicit range |
| `max_bytes` | integer | Positive compact-response JSON budget; defaults to `context.default_max_bytes` and cannot exceed `context.max_response_bytes` |
| `max_lines` | integer | Optional positive per-page line budget; cannot exceed a configured `context.max_lines` |
| `overflow` | string | `error` or `paginate`; omitted uses `context.overflow` (`error` by default) |
| `expected_revision` | string | Full-source lowercase SHA-256 from a previous page; rejects continuation if the source changed |

Returns the original `relative_path`, `start_line`, `end_line`, and `lines` (an array of `{ "line": 1, "text": "..." }`), plus `complete`, `stop_reason`, `next_start_line`, `requested_end_line`, and `source_revision`. No index is required. Line numbers are 1-based and inclusive; explicit ranges and center lines must lie within the file, while surrounding context is clipped at file boundaries. There is no fixed 200-line ceiling. Output and scan budgets are configured separately from the indexing file-size threshold; see [context configuration](configuration.md#context).

With `overflow: "error"`, an oversized range fails rather than being silently truncated. With `overflow: "paginate"`, the result contains whole lines, `complete: false`, `stop_reason: "response_budget"` or `"line_budget"`, and a continuation position. A complete response has null `stop_reason` and `next_start_line`. `complete` refers to the requested range, not the whole file. For example:

```json
{
  "path": "src/large.rs",
  "start_line": 100,
  "end_line": 1500,
  "max_bytes": 131072,
  "overflow": "paginate"
}
```

Continue by using the returned `next_start_line` as `start_line`, the returned `requested_end_line` as `end_line`, and `source_revision` as `expected_revision`, with the same selected project, budget, and `overflow: "paginate"`. No server-side cursor is needed. A changed revision returns error reason `source_changed`; restart from current source rather than joining different versions.

The byte budget includes compact JSON escaping, line numbers, and pagination metadata, not token counts. MCP's JSON-RPC envelope and existing text/structured representations add transport overhead. A single line that cannot fit with its metadata fails with reason `line_exceeds_budget`, never an empty non-progressing page. Other resource error reasons are `response_budget`, `scan_budget`, `read_timeout`, and `readers_busy`; errors retain `message` and `exit_code` and add a nullable `reason`.

Reads remain subject to ignore and sensitive-path rules. They reject `..`, absolute paths, Windows drive/UNC escapes, and symlinks outside the root; include rules cannot override sensitive-path exclusions. The whole file is streamed and validated before returning source, including private-key markers outside the requested range. Scan/deadline exhaustion never returns unchecked source. Cancellation is checked during the read loop, but a blocked kernel IO operation cannot be forcibly interrupted by the cooperative deadline.

### index_status

Pass `{}` for the default project or `{ "root": "/abs/path/to/project" }` to select another. Returns the project ID, resolved root and index directory, index generation, file/chunk/vector counts, cache entries, `relocated_vectors`, embedding fingerprint, latest update time, and unfinished-job count.

`relocated_vectors` counts vectors reused after moving or renaming files. An explicit `reindex` recomputes these approximate entries using the current complete input. This tool checks schema and chunking compatibility, but does not probe models, check embedding fingerprint compatibility against the current configuration, or update the index.

### index

Accepts only the optional `root` selector described above and runs one indexing pass. It creates a missing index or incrementally updates changed files. A writer lock prevents concurrent writers. Engine prepares and validates the update before publishing files, chunks, vectors, metadata, and the generation atomically; a failed update leaves the previously published generation available. `rebuilt` reports the operation outcome and can be true if configuration requires rebuilding.

### reindex

Accepts only the optional `root` selector and runs one explicit full rebuild. It reparses all source and recomputes approximate embeddings reused after file moves, while reusing eligible exact embedding-cache entries. It uses the same writer lock and atomic publication as `index`. The report's `rebuilt` field is `true`.

Both tools return the shared typed `IndexReport` in `structuredContent`, also serialized as JSON text in `content`. Its fields are `project_id`, `index_version`, `files_total`, `files_updated`, `files_unchanged`, `files_deleted`, `chunks`, `embedded_chunks`, `cache_hits`, `relocated_embeddings`, `skipped_files`, `warnings`, `elapsed_ms`, and `rebuilt`. `embedded_chunks` counts newly computed embeddings; `cache_hits` counts embeddings reused from the cache; `relocated_embeddings` counts approximate vectors reused after moves; `elapsed_ms` is wall-clock duration; and `rebuilt` describes whether a rebuild occurred. Both tools run one pass even when `index.watch = true`; use the CLI watch command for continuous updates.

If the client cancels a mutation request, cancellation propagates to Engine and the handler awaits cleanup, including releasing the writer lock. Scanner/parser work already running may finish read-only work; if cancellation arrives before publication, the prior committed generation remains available. The MCP server suppresses the response for the canceled request, so clients generally receive no tool result for that call. A cancellation during or after publication must not be interpreted as rollback.

## Response structure

`search_code` and `find_symbol` return `structuredContent` with the following shape. Paths, scores, and timings are illustrative:

```json
{
  "query": "INSUFFICIENT_STOCK",
  "mode": "hybrid",
  "index_version": 2,
  "warnings": [],
  "timings": {
    "embedding_ms": 0.0,
    "retrieval_ms": 1.2,
    "rerank_ms": 0.0,
    "total_ms": 1.2
  },
  "results": [
    {
      "project_id": "example-project",
      "relative_path": "inventory.go",
      "symbol": "Inventory.Reserve",
      "kind": "method",
      "language": "go",
      "signature": "func (inventory *Inventory) Reserve(sku string, quantity int) error",
      "parent_symbol": "Inventory",
      "start_line": 13,
      "end_line": 20,
      "snippet": "...",
      "score": 0.0164,
      "rank": 1,
      "match_sources": ["lexical"],
      "index_version": 2,
      "stale": false
    }
  ]
}
```

- `score` orders results within a query. Values are not directly comparable across models or modes.
- `stale: true` means a file changed, was deleted, or changed during reading. Line numbers may be outdated; update the index. Deleted files have empty snippets. Results blocked by current privacy rules are removed.
- `match_sources` can contain `lexical`, `symbol`, `vector`, or `rerank`. Spelling corrections from `find_symbol` use `fuzzy`.
- `timings` uses wall-clock milliseconds. `retrieval_ms` includes local retrieval, fusion, and source checks, not just SQL. Unused model stages and query-vector cache hits report 0 for the corresponding model stage. Total time excludes client-side process startup.
- A query uses one SQLite read-transaction snapshot, so results share a generation. Source locations are checked again after reranking.

The same payload is also included as JSON text in `content` for clients without structured-result support. Cancellation of lookup calls interrupts waiting and discards the result. ONNX inference already running on a blocking thread cannot be forcibly preempted.

## Errors and recovery

Normal application errors return a tool result with `isError: true`; a failed tool call does not stop the server. Canceled requests are handled as described above and generally receive no tool result:

```json
{ "error": { "message": "invalid input: paths must be project-relative and cannot escape the root", "exit_code": 2 } }
```

| `exit_code` | Typical cause and action |
| --- | --- |
| 1 | Storage or I/O error; inspect with MCP `index_status` and retry the relevant tool after resolving the cause; CLI `doctor` is available for diagnostics |
| 2 | Invalid arguments, configuration, or privacy boundary; correct the request or settings |
| 3 | Missing index or outdated schema/chunking rules; prefer MCP `index` under index-write authorization; use `reindex` for an intended full rebuild |
| 4 | Unavailable model, authentication failure, or incompatible vector space; check the service and settings, then call `reindex` if a full rebuild is needed |
| 5 | Writer conflict, usually another MCP mutation, CLI `index`, or `watch` process; retry after it finishes |
| 130 | Operation cancelled |

Invalid parameter types and unknown fields also return `isError: true`, with an explanation in textual `content`. API keys and full remote error bodies are excluded from tool errors.

A tool error is not MCP unavailability: correct the request, retry the relevant tool, or recover through MCP `index` / `reindex` as appropriate, reusing existing authorization. Only if MCP is unavailable, report the limitation and fall back to local inspection or CLI indexing. CLI `watch` and `doctor` remain available for continuous updates and diagnostics. MCP selects projects per call through its six tools above. See [support and limitations](implementation-status.md) for the tested scope; protocol/default-policy tests use isolated temporary projects and local model mocks, not live-provider quality or commercial-client adoption tests.
