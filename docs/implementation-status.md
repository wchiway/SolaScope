# Support and limitations

Source version: v0.1.4. This version adds an interactive configuration editor and Windows/WSL project-index compatibility, retaining MCP-first guidance, remote-enabled defaults, `config.toml` filename compatibility, and configurable context pagination. GitHub Release assets are published only after the version-tag workflow completes successfully; changing the source version or pushing `main` alone does not publish them. Until that publication succeeds, v0.1.3 remains the previous available release. Existing installations and running MCP sessions are not updated automatically.

## Features

| Area | Support |
| --- | --- |
| CLI | `solascope` and `sas` share an implementation for indexing, search, symbols, context, diagnostics, watching, and an interactive configuration editor |
| Configuration | Default user/project filename `config.toml`, legacy-name fallback without merging, exact-path `--config`, and user-only `init` that creates defaults rather than migrating legacy settings; see [configuration](configuration.md#sources-and-precedence) |
| Parsing | Definition extraction for Rust, Python, JavaScript/JSX, TypeScript/TSX, and Go; line-based chunks for other text |
| Storage | SQLite/FTS5, incremental updates, schema migrations, vector caches, a single writer, and read-transaction snapshots |
| Retrieval | Lexical, symbol, and exact-vector retrieval with RRF fusion; results include line ranges, match sources, and stale status |
| Embeddings | Ollama, generic/OpenAI-compatible APIs, DashScope, and SiliconFlow |
| Reranking | Generic compatible HTTP services, DashScope, SiliconFlow, and optional FastEmbed/ONNX |
| MCP | Primary agent interface: four read-only lookup tools plus one-shot `index` and `reindex` index writes over stdio; instructions prioritize direct MCP discovery/recovery without waiting for the user to name tools, configured cloud retrieval, reuse of existing standing authorization, typed outputs, tool annotations, and per-call project selection |
| Context | Configurable JSON-byte and optional line budgets, revision-safe whole-line pagination, independently bounded streaming/full-file validation, and cooperative cancellation |
| Evaluation | Labeled-query quality metrics, indexing times, query percentiles, and Linux resident-memory sampling |

The [MCP workflow](mcp.md#agent-workflow-and-standing-authorization) is `index_status` → MCP `index` for missing/outdated indexes or stale results → `search_code` / `find_symbol` → `get_code_context` before claims or edits. Normal searches omit `mode` and `rerank`; `reindex` is for an intended full rebuild, including incompatible embedding settings. Agents recover through MCP; only when MCP is unavailable do they report the limitation and fall back to local inspection. Existing user-granted authorization covers tool calls, configured embedding/reranking, and index writes within its scope without repeated confirmation; it is not assumed for an unfamiliar client. Privacy, sensitive-path rules, explicit disablement, and host permission policy still apply. The server cannot disable client prompts or grant itself permission.

See [configuration](configuration.md), [architecture](architecture.md), and [recorded benchmarks](benchmarks.md) for details.

## Validation

Workspace tests, Clippy, formatting checks, and CLI end-to-end checks have run on Linux x86_64. HTTP model protocols use local mock services; MCP tests use both raw JSON-RPC and rmcp SDK clients. MCP coverage includes tool schemas and annotations, current-directory startup, per-call project selection, isolated project configuration and credentials, startup defaults and request overrides, independent reranking with `.env` authentication, current source visibility, index generation updates, and missing/outdated-index recovery. Mutation tests also exercise index creation, incremental edits and deletions, one-shot behavior with `index.watch = true`, explicit rebuilds and embedding-cache reuse, chunking/fingerprint recovery, writer conflicts, remote opt-in, and cancellation cleanup with the previous generation preserved. Default-policy protocol tests verify proactive MCP instructions, configured cloud embedding/reranking without an explicit opt-in field, zero requests when remote use is explicitly disabled, model-free per-call overrides, and sensitive-source exclusion. These checks use isolated temporary projects and local model mocks, not live providers, and do not establish that every host agent will choose MCP or suppress its own permission prompts. Embedding retry, cooldown, adaptive concurrency, RPM/TPM budget, and timeout behavior are exercised with local mocks and virtual time; these checks do not establish real provider throughput, quota behavior, or service-specific `Retry-After` behavior.

Context regression coverage includes more than 200 lines without an index, independent indexing/scan budgets, byte and optional line pagination, no-gap continuation, exact compact JSON sizing (including CRLF), revision changes, long skipped and oversized lines, empty-line overhead, cross-block UTF-8/private-key markers, full-file validation outside the selected range, cooperative cancellation/timeouts, and shared reader-limit cleanup. CLI/MCP tests use isolated temporary projects. These tests do not establish large-repository throughput, live-client token usage, or cross-platform context execution.

```bash
cargo test --workspace --all-targets --locked
cargo test --workspace --all-targets --locked --features local-rerank
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check
```

The POSIX installer has run on Linux x86_64 with a locally packaged pair of real release CLI binaries, including repeated offline installation into a path with spaces, both installed version outputs, and preservation of configuration, shell profiles, and unrelated files. Shell fixtures cover checksums, exact tar names/types, failed extraction, upgrades/rollback, locks, symlinks, download fallback, version timeouts/output validation, and timer cleanup. Darwin/Intel/Apple Silicon/Rosetta selection is mocked on Linux; it does not establish actual macOS execution or BSD tar behavior. Online transport tests use mocks. The published `v0.1.0` Linux archive has also been downloaded, checked against its published checksum, and installed/reinstalled offline with both entry points verified.

Windows installer offline fixtures have run on Windows 11 with the OS-provided Windows PowerShell 5.1. They cover ZIP/checksum rejection, Unicode/space paths, repeated installation, upgrade/rollback, locked executables, serialization, configuration preservation, and PATH value generation, without writing the real User PATH. Fixture executables are .NET test programs. Separately, the published `v0.1.0` Windows ZIP has been downloaded, checksum-verified, and installed/reinstalled on a development Windows host with real User PATH unchanged. Legacy/current-layout tests cover version gating, missing/extra resources, executable-version mismatches, and upgrades. Some fixture runs encountered intermittent directory access-denied errors while moving freshly compiled test programs; subsequent standalone fixtures and the isolated real-ZIP installation passed. This does not establish the cause of that transient lock or clean-machine support; `v0.1.0` predates static-CRT verification. Live model services, local ONNX inference, clean-machine macOS/Windows CLI execution, online installer downloading, persistent User PATH changes, and commercial MCP clients have not been tested. Linux/Windows CI, packaging, and tag-triggered publication are configured; macOS builds and tests are temporarily paused; remote runners/packages, live DeepSeek summaries, and GitHub Release publication still need validation.

### Interactive configuration editor

`solascope tui` and `sas tui` edit user defaults, with `--project` for project overrides and global `--config` for an exact file. The keyboard interface offers typed value editing, boolean toggles, per-field override removal, validation before save, and unsaved-change confirmation. It preserves raw TOML rather than merged runtime settings, leaves `.env` untouched, and never constructs or probes model providers. File/field budgets, symlink/reparse and nonregular-file checks, restrictive new-file permissions, same-directory staged publication, and optimistic external-change detection bound the operation. See the [editor guide](configuration.md#interactive-configuration-editor) for keys, validation scope, filesystem assumptions, and current limitations.

Regression tests cover editor state and in-memory terminal rendering, Unicode input, save/cancel/discard, typed/optional fields, portable default creation, comment preservation, invalid configurations, external edits, sensitive-value masking, unsafe paths, and noninteractive/JSON rejection through both aliases. Both entry points have also run in isolated Linux tmux terminals: user defaults were edited and saved, quitting without saving created no file, and exit restored canonical input/echo. A rebuilt `sas tui --project` saved a project inheriting its model from user settings without copying that model into TOML, changing `.env`, or creating an index. These checks do not establish native terminal behavior on Windows/macOS or cleanup after an uncatchable termination.

### Sharing a Windows project index with WSL

A Windows drive path such as `C:\work\app` (including its canonical `\\?\` spelling) and WSL's default `/mnt/c/work/app` mount can open the same index. Storage verifies the equivalent drive and directory before migrations or journal-mode changes, then retains the project's original stored ID. Existing chunks, entity IDs, generations, and embedding caches are preserved; switching systems does not by itself require `index --rebuild`. Status reports the current native source root. Source reads still use that root's confinement and visibility checks.

Drive letters are normalized, but directory names are not blindly case-folded: differing ASCII or Unicode case spellings are accepted only when filesystem identity confirms the translated owner path is the current directory. Distinct case-sensitive directories and different drives are still rejected. Custom WSL mount locations and Windows UNC aliases are not translated. Use the same model and parser settings in both environments to avoid unrelated compatibility errors, and stop MCP/watch writers before switching: concurrent Windows/WSL writers to the same SQLite index are not supported by this compatibility change. Both environments need a binary containing this fix; an older binary still enforces exact root spelling.

Root-matching and SQLite regression tests simulate both directions, including read-only opens, incremental writes, vector preservation, and legacy-schema upgrades. Engine regressions have also run in WSL on a temporary `/mnt/c` project with an opposite-platform owner record and parser-derived chunks, verifying search, unchanged generations, edits, rebuilds, and Unicode case aliases. Distinct case-variant directory checks skip when the filesystem is case-insensitive; they were skipped on that mount. The engine target also runs on native Windows CI, but native Windows execution and cross-system file-lock behavior have not been verified locally.

### Native self-update

`solascope update` and `sas update` share a native updater for the latest stable GitHub Release. It runs before project configuration, preserves indexes/model settings, verifies bounded downloads and SHA-256, stages and probes both entry points, serializes installation changes, and attempts rollback. `--check`, same-version `--force`, JSON output, and offline archive/checksum input are supported. Both names must be installed together; Cargo build directories and symlink/reparse paths are refused. Only binaries are replaced, using the default release features. Windows may retain old mapped binaries in a reported backup directory until existing processes exit.

Local-mock and filesystem tests cover metadata/redirect/checksum/archive rejection, version precedence/no downgrade, locks, staged probes, and rollback. On Linux, both copied CLI entry points have replaced themselves using a small native executable fixture, and the locally built release package has completed offline self-update through both names. Packaging CI is configured to exercise the real native package on Linux/Windows, including installer reuse after Windows updating; macOS packaging is temporarily paused. Windows/macOS self-update and live GitHub updating have not been executed locally; configured jobs alone do not establish their success.

### CI and packages

- `ci.yml` runs formatting, Clippy, default workspace tests, and Python release-tooling tests on Linux/Windows, plus POSIX installer fixtures/syntax checks on Linux and Windows PowerShell 5.1 installer fixtures on Windows. macOS builds and tests are temporarily paused. Optional `local-rerank` tests run independently on Linux. It can also be called by a release workflow.
- After validation passes, the reusable `package.yml` builds both CLI entry points for the native runner target, verifies matching versions, and packages the license and public documentation. Unix packages include `install.sh` and smoke-test repeated offline installation of the real native archive. Windows packages include `install.ps1`/`install.cmd`; Windows release builds enable static CRT, inspect ordinary/delay-loaded DLL imports, and smoke-test offline installation of the actual ZIP.
- Rust caches are separated by job/platform/build policy and saved only for `main`; superseded ordinary CI runs are cancelled. Release publication is serialized and is not cancelled during uploads.
- Archive and collection tests cover exact public content, executable permissions on Unix, combined archive/installer checksums, missing platforms, version mismatches, invalid inputs, and symlink rejection. Additional Python tests cover tag validation and bounded author-free changelog facts, PE dependencies, and DeepSeek Responses success/fallback/malformed/incomplete/error contracts. All Python release tooling uses the standard library.
- `release.yml` validates an existing version tag, runs CI on that commit, and collects only same-run assets. It optionally generates a description with DeepSeek, creates a temporary draft, verifies uploaded assets, and publishes automatically. Only publishing has `contents: write`; only description generation receives `DEEPSEEK_API_KEY`. Collection never executes downloaded package binaries; native installation smoke tests execute the binaries built in the same packaging job.

| Native platform | Runner | Archive |
| --- | --- | --- |
| Linux x86_64 (GNU) | `ubuntu-latest` | `.tar.gz` |
| macOS | Temporarily paused | No v0.1.4 archive |
| Windows x86_64 (MSVC) | `windows-latest` | `.zip` |

### Release operations

Update the workspace version and public documentation, commit the changes into `main` history, and push a matching `v<workspace version>` tag. `release.yml` checks the tag/commit/version, invokes the reusable CI and package workflow, verifies exactly the two Linux/Windows archives, exports standalone Unix/Windows installers, and publishes only after all six assets are uploaded and verified. `SHA256SUMS` covers the other five assets. The collector retains support for three-platform releases with identical Unix `install.sh` copies when macOS jobs resume. An existing release (including a partial draft) is never overwritten, and tags are never moved.

Configure the optional repository secret `DEEPSEEK_API_KEY` and optional variable `DEEPSEEK_MODEL` (default `deepseek-flash`) to generate the description through `https://api.deepseek.com/responses`. Only bounded version/commit-subject metadata is sent; no source diffs or author identities. Missing credentials and provider failures produce a warning and retain factual notes. AI summaries are labeled and are not independent verification of behavior.

To retry, rerun the failed workflow or dispatch `release.yml` on its existing version tag, for example `gh workflow run release.yml --ref v0.1.1`. Branch dispatch is rejected. SemVer prerelease tags publish as prereleases and do not become latest. See the [release guide](releases.md) for configuration, failure recovery, privacy, and exact operations, and the [installation guide](installation.md) for Unix/Windows online and offline installation.

Local validation covers workflow/ShellCheck linting and shell formatting, package content and checksum inspection, isolated Python tag/release-note tests, real Linux archive installation, POSIX installer fixtures, and Windows PowerShell 5.1 installer fixtures. These checks do not establish successful remote artifact downloads, GitHub token permissions, live DeepSeek requests, publication, or clean-machine release binary execution.

## Current limitations

- Vector retrieval uses an exact scan; there is no ANN backend.
- Parsing extracts syntax definitions without cross-file references or call graphs.
- Local embeddings require Ollama; in-process embeddings are not included.
- There is no multi-project aggregation, shared cache, daemon, quantization, or index compression.
- Reranking results are not persisted. Hybrid database retrieval channels run sequentially.
- Context pages rescan and validate the full file; there is no line-offset or validated-file cache, token budgeting, or line-internal pagination. Configurable deadlines are cooperative and cannot forcibly interrupt blocked kernel IO. MCP wrapping and duplicated text/structured output add bytes beyond the compact-response budget.
