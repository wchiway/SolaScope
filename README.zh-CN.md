# SolaScope

[English](README.md) | 简体中文

面向编码 Agent 的 MCP 优先代码搜索工具，将自然语言问题、符号名、关键词或报错信息定位到文件、符号和代码行，无需通过 Shell 调用搜索 CLI。MCP 是 Agent 的主要入口；`solascope` / `sas` 用于安装、诊断、持续监听和终端操作。

一次配置云端 Embedding 和重排后，MCP 搜索默认使用混合检索并自动调用已配置的服务。远程模型默认允许，显式隐私限制始终有效。工具不会自动选择供应商或凭据；没有模型时仍可使用本地词法和符号检索。

- **增量索引**：只重新解析变化的文件，只为未命中缓存的输入请求向量。
- **源码定位**：结果包含相对路径、符号、行区间和片段；源码变化后标记 `stale`。
- **结构化解析**：使用 Tree-sitter 提取 Rust、Python、JavaScript/JSX、TypeScript/TSX 和 Go 定义，其他文本可按行分块。
- **独立模型配置**：Embedding 与重排分别选择服务，支持 Ollama、OpenAI 兼容接口、百炼 DashScope、硅基流动，以及可选的本地 ONNX 重排。
- **共用检索引擎**：CLI、MCP 和评测工具使用同一套索引与检索实现。

当前源码版本：**0.1.4**，新增交互配置编辑器（`solascope tui` / `sas tui`）和 Windows/WSL 项目索引共享兼容修复。[GitHub Releases v0.1.4](https://github.com/wchiway/SolaScope/releases/tag/v0.1.4) 仅在 tag 触发的验证与打包全部通过后发布；在此之前，可从源码构建或使用上一版本 [v0.1.3](https://github.com/wchiway/SolaScope/releases/tag/v0.1.3)。v0.1.4 预编译包面向 Windows x64 和 Linux x64（glibc）；macOS 构建与测试暂时停用；已验证范围见[支持与限制](docs/implementation-status.md)。详细文档使用英文。

## 架构概览

![Hand-drawn overview: CLI and read-only MCP share an Engine that scans repository source, reads and writes a local SQLite index, and optionally calls embedding and reranking models.](docs/assets/solascope-overview.png)

图示反映了早期只读 MCP 工具，不包含当前的 `index` 和 `reindex` 维护工具。CLI 与 MCP 共用同一引擎和索引。扫描与解析在本地完成，模型适配器按需启用。索引发布、缓存和一致性细节见[架构文档](docs/architecture.md)。

## 安装

### Windows：无需开发环境

在 PowerShell 或命令提示符中运行以下命令，直接执行[远程安装脚本](https://raw.githubusercontent.com/wchiway/SolaScope/main/install.ps1)：

```powershell
powershell -c "irm https://raw.githubusercontent.com/wchiway/SolaScope/main/install.ps1|iex"
```

脚本在 PowerShell 子进程中执行，无需保存安装脚本文件。脚本跟随远程 `main` 更新，程序从[已发布的 Release](https://github.com/wchiway/SolaScope/releases) 安装。

安装器面向 Windows 10/11 x64，使用系统自带 Windows PowerShell 5.1，无需 Rust、Git、Node.js、Python、包管理器或管理员权限。两个入口安装到 `%LOCALAPPDATA%\Programs\SolaScope\bin`，只更新用户 PATH，保留已有配置。在线模式需要访问 GitHub；离线 ZIP/校验文件安装、版本选择、升级及策略/验证边界见[安装指南](docs/installation.md)。安装后重新打开终端和 IDE。Windows 发行构建静态链接 CRT 并检查 DLL 导入，但干净机器上的实际运行仍需单独验证。

### Linux 和 macOS：预编译安装

直接执行[远程安装脚本](https://raw.githubusercontent.com/wchiway/SolaScope/main/install.sh)，无需保存安装脚本文件：

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/wchiway/SolaScope/main/install.sh | sh
# 可选：v0.1.4 发布后，指定版本和二进制目录。
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/wchiway/SolaScope/main/install.sh | sh -s -- --version 0.1.4 --bin-dir "$HOME/.local/bin"
```

上述命令执行远程 `main` 上的脚本；安装过程仍会下载已发布 Release 的二进制归档。

默认将 `solascope` 和 `sas` 安装到 `~/.local/bin`。脚本需要 POSIX shell、常用 Unix 工具、tar/gzip、SHA-256 工具，以及在线下载使用的 curl 或 wget；无需开发环境或 sudo。它校验下载哈希和暂存程序版本，支持离线安装、升级及失败回滚，只提示添加 PATH，不修改 shell 配置或已有应用配置。Linux 发行包要求 x86_64 glibc；macOS 可识别 Intel/Apple Silicon，但只能安装该 Release 实际提供的架构。平台限制与选项见[安装指南](docs/installation.md#linux-and-macos)。

### 自更新

```sh
solascope update
sas update --check
```

两个命令都会在当前可执行文件所在目录同时更新 `solascope` 和 `sas`。更新器获取 GitHub 最新正式 Release，验证 SHA-256 和暂存程序版本，保留配置及索引。不会降级到旧版本；`--force` 可重新安装同一版本。不调用 sudo 或远程安装脚本。Windows 更新前请关闭已有 MCP/watch 会话；旧程序仍在运行时，可能留下需要退出后清理的备份目录，命令会报告路径。详见[自更新说明](docs/installation.md#self-update)。

### 从源码安装

源码构建需要 Rust/Cargo、原生 C/C++ 构建工具，以及平台 SDK 或开发头文件。Windows MSVC 使用 Visual Studio C++ Build Tools 和 Windows SDK，macOS 使用 Xcode Command Line Tools，Linux/WSL 使用对应的编译器和链接器工具。上面的预编译安装器无需开发环境。

在本地源码目录安装两个 CLI 入口：

```bash
cargo install --path apps/solascope --locked
```

开发与验证使用 Rust 1.99，更早的工具链尚未测试。SQLite 随程序编译，无需数据库服务。Cargo 默认将两个入口安装到 `~/.cargo/bin`，请确保该目录在 `PATH` 中。

只构建、不安装：

```bash
cargo build --release --locked -p solascope-cli --bins
```

产物位于 `target/release/`。`solascope` 和 `sas` 的命令、参数及输出一致。

## 快速开始：Agent 使用 MCP

一次创建用户配置，再按[供应商示例](docs/configuration.md#examples)配置需要的云端 Embedding 和重排：

```bash
solascope init
```

也可输入 `solascope tui` 或 `sas tui` 交互修改配置。默认编辑用户配置；`sas tui --project` 编辑项目覆盖项，`sas --config ./settings.toml tui` 编辑指定文件。`Enter` 编辑，`Ctrl+S` 校验并保存，`q` 退出时确认未保存修改。详见[交互配置界面](docs/configuration.md#interactive-configuration-editor)和[创建配置文件说明](docs/configuration.md#create-a-configuration)。

在编码客户端配置 MCP 服务：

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

任务需要理解仓库时，Agent 应自行优先调用 SolaScope MCP，不等用户点名、不只推荐工具，也不先执行 Shell 命令或大范围扫描文件系统。流程为 `index_status` → 索引缺失、过旧或结果标记 `stale` 时调用 MCP `index` → `search_code` / `find_symbol` → 在作出判断或编辑前用 `get_code_context` 核验。普通搜索传入 `{ "query": "where are database transactions committed" }` 即可；省略 `mode` 和 `rerank`，自动使用已配置的混合检索与云端模型。已知定义名时使用 `find_symbol`；仅在明确需要全量重建（包括 Embedding 设置不兼容）时使用 `reindex`。工具错误通过相关 MCP 工具恢复；仅 MCP 不可用时报告限制并降级为本地检查。

复用用户已授予的持续授权：其覆盖的工具调用、已配置 Embedding/重排及 MCP `index` / `reindex` 无需重复询问。需要自主调用且尚未授权时，在宿主客户端一次设置工具权限，并按需包含索引写入。隐私限制、敏感路径排除、显式禁用项和宿主权限策略仍然有效；SolaScope 不能关闭客户端提示或自行授予权限。详见[Agent 流程与持续授权](docs/mcp.md#agent-workflow-and-standing-authorization)。

`init` 只创建默认用户 `config.toml`，已有文件保持不变：

| 平台 | 用户配置 |
| --- | --- |
| Linux / macOS | `~/.solascope/config.toml` |
| Windows（PowerShell） | `$env:USERPROFILE\.solascope\config.toml` |

为兼容旧配置，用户设置先回退到同目录的 `.solascope.toml`，再回退到 `<系统配置目录>/solascope/config.toml`，只加载一份用户配置。仅有旧文件时，`init` 保留旧文件并创建使用默认值的新 `config.toml`，不会自动迁移。之后新文件优先，因此使用前请手动复制需要保留的设置。

它不会创建项目配置，也不会将用户默认值绑定到当前项目。可以直接执行 `index` 使用内置默认值：默认递归扫描**执行命令时的当前目录及所有层级的子目录**，仍遵循忽略规则和隐私过滤。显式目录的优先级为命令位置参数、`--root`、进程环境变量 `SOLASCOPE__PROJECT__ROOT`；均未指定时使用当前目录，不自动扩大到上级 Git 根。

项目 `config.toml` 用于提供设置。未显式指定扫描目录时，从当前目录向上查找最近含配置文件或 `.git` 边界的目录；在该目录中，`config.toml` 优先于旧名 `.solascope.toml`，仅在新文件不存在时使用旧文件，不合并两份配置。`--config FILE` 精确选择指定文件，可使用任意文件名，包括旧名。配置文件所在位置及 TOML / 同目录 `.env` 中的 `project.root` 都不改变扫描目录。`project.index_dir` 只指定索引数据保存位置。搜索、状态和监听使用相同的目录选择规则。

创建可选的项目忽略文件：

```bash
solascope ignore
# 等价命令：sas ignore
```

命令在项目根目录创建 `.solascopeignore`，内容为注释形式的 gitignore 风格示例，不覆盖已有文件。使用 `ignore /path/to/project` 或 `ignore --root /path/to/project` 可以指定其他项目根目录。编辑该文件来忽略文件或文件夹；语法和隐私限制见[忽略文件说明](docs/configuration.md#ignore-files)。

开发时持续更新索引：

```bash
solascope index --watch
```

结果包含项目相对路径、从 1 开始的行区间、可用的符号名、分数和源码片段。源码修改后调用 MCP `index`，或保持监听进程运行。

## 命令行

CLI 用于终端操作和 MCP 尚未提供的功能。已有 MCP 连接的 Agent 应调用对应工具，而不是执行下面的搜索命令：

```bash
solascope index
sas search "where are database transactions committed"
sas status
```

| 命令 | 用途 |
| --- | --- |
| `update [--check] [--force]` | 检查或安装 GitHub 最新正式版，同时更新两个入口 |
| `init [--probe]` | 创建用户配置；可选探测已配置的模型 |
| `ignore [path]` | 在项目根目录创建 `.solascopeignore`，不覆盖已有规则 |
| `index [path] [--rebuild] [--probe]` | 递归索引当前目录或显式路径；可选全量重建 |
| `index [path] --watch` | 首次索引后持续监听；`--no-watch` 覆盖 `index.watch` |
| `search <query>` | 搜索代码，可使用向量和重排 |
| `symbol <name> [--kind K]` | 按精确、前缀、包含或有限拼写纠错查找定义 |
| `context <path>[:line]` | 按可配置字节预算和可选行数限制读取当前源码，支持显式分页 |
| `status` | 显示索引代际、数量、路径复用向量及模型指纹 |
| `watch [path] [--probe]` | 监听文件变化并增量索引 |
| `mcp [--probe]` | 启动 stdio MCP 服务；检索工具只读，并提供显式索引维护工具 |
| `doctor [--models] [--prune-cache]` | 检查配置和索引一致性，探测模型或清理未引用缓存 |

通用参数包括 `--root`、`--config`、`--json`、`--limit`（1–100）、`--mode lexical|semantic|hybrid`、`--path`、`--no-rerank` 和 `--verbose`。

上下文读取不再固定限制 200 行。示例：`sas context src/large.rs --start 1 --end 1000 --max-bytes 131072 --overflow paginate --json`；续读时使用返回的 `next_start_line`、`requested_end_line` 和 `--expected-revision <source_revision>`。`--max-lines` 可额外收紧单页行数。服务端上限和默认完整返回或报错行为由 [context 配置](docs/configuration.md#context) 控制。

- `lexical` 使用 FTS5 召回。
- `semantic` 使用向量召回，需要配置 Embedding。
- `hybrid` 使用倒数排名融合（RRF）组合词法、符号和可选向量结果。

各检索模式均可独立启用重排。使用 `--json` 时，stdout 只输出一个 JSON 结果；警告和错误写 stderr，进度遵循日志配置。监听模式只将首次索引报告写到 stdout。

退出码：`0` 成功，`1` 内部、存储或 I/O 错误，`2` 参数或配置错误，`3` 索引缺失或过旧，`4` 模型失败或不兼容，`5` 写入者锁冲突，`130` 中断。

## 检索流程

![Hand-drawn query flow: query, mode-specific retrieval, RRF fusion, source checks, optional reranking, another source check, and deduplicated file, symbol, and line results.](docs/assets/solascope-search-flow.png)

检索模式决定启用哪些召回通道。源码检查会过滤被禁止的路径并标记过期代码，在重排后再次执行；重排只使用非过期候选，最终结果按实体去重。图中标注为英文，细节见[检索流水线](docs/architecture.md#search-pipeline)。

## 模型与配置

推荐为 MCP 配置云端 Embedding 和重排。在用户配置或项目覆盖中一次选定各自的 provider、模型、endpoint 和凭据变量；配置前 provider 保持 `disabled`，配置后普通 MCP 搜索自动调用：

| 能力 | provider |
| --- | --- |
| Embedding | `ollama`、`openai`、`remote`、`dashscope`、`siliconflow` |
| 重排 | `remote`、`openai`、`dashscope`、`siliconflow`、`fastembed` |

`privacy.remote_opt_in` 默认 `true`，已配置的云端模型无需再单独启用。显式设为 `false` 可阻止 HTTP 模型服务，回环地址的 Ollama 除外。已有配置中的 `false` 不会被改写；需要云端时一次修改该设置并重启服务。重排的 `openai` provider 使用供应商兼容请求格式，配置前需核对该服务的重排 API。本地 `fastembed` 重排需要用 `--features local-rerank` 编译，并准备兼容的 ONNX Runtime 和模型文件。

API Key 可放在配置文件同目录的 `.env` 中，例如 `DASHSCOPE_API_KEY` 和 `SILICONFLOW_API_KEY`。TOML 通过 `api_key_env` 引用变量名，已有进程环境变量优先。修改 `.env` 后应重启监听进程或 MCP 服务。

CLI 诊断日志同时追加到实际配置目录下的 `logs/solascope.log`。使用默认用户配置时，Linux/macOS 为 `~/.solascope/logs/solascope.log`，Windows 为 `$env:USERPROFILE\.solascope\logs\solascope.log`。日志记录脱敏后的重试状态和最终错误；设置 `log.persist = false` 可仅保留 stderr 输出。

全部字段、优先级、服务协议和示例见[配置文档](docs/configuration.md)。

向量索引绑定 provider、模型、endpoint、维度、归一化和输入模板组成的指纹。修改 Embedding 配置后，在索引写入授权下调用 MCP `reindex`。终端等价命令为：

```bash
solascope index --rebuild
```

更换重排模型或轮换密钥无需重建。解析器配置变化后，下次索引会重新解析；只读查询遇到过旧索引会提示升级，不会自动迁移。

## MCP 接入

MCP 服务是 Agent 的主要入口。通过下面的客户端配置启动，或在项目目录运行：

```bash
solascope mcp
```

无需先用 CLI 建立索引。Agent 可在持续索引写入授权下调用 MCP `index`，随后通过同一连接进行检索。

客户端配置示例：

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

初始化指引和工具描述将 MCP 明确为 Agent 理解仓库与恢复索引的首选，自动使用已配置的云端检索，并复用已有持续授权。六个工具各有职责：

| 工具 | 用途与索引读写边界 |
| --- | --- |
| `index_status` | 只读：检查实际项目、索引代际、数量和待处理任务 |
| `search_code` | 只读：按问题、行为、关键词或报错发现代码，使用已配置的 Embedding/重排 |
| `find_symbol` | 只读：定位已知定义并进行有限拼写纠错，不调用模型 |
| `get_code_context` | 读取当前源码，在判断或编辑前核验位置，无需索引 |
| `index` | 写入：单次创建、迁移或增量更新索引 |
| `reindex` | 写入：执行明确需要的全量重建，包括刷新近似复用的路径迁移向量 |

只有 `index` 和 `reindex` 写入索引数据，不修改项目源码；服务启动和检索工具从不创建、迁移或更新索引。

每个工具都可通过可选 `root` 选择项目目录；省略或传入 `null` 时使用服务启动默认项目，各项目索引默认位于 `.solascope/`。MCP 索引操作遵循隐私设置、写入锁和原子发布。服务启动时不会写入索引，也不提供监听模式。上下文工具无需索引即可读取当前源码。Agent 指引、授权、参数、报告和恢复方式见 [MCP 文档](docs/mcp.md)。

## 隐私

已配置的远程模型默认允许调用，可能向选定服务发送查询或索引中的代码片段并产生费用；未配置前不会选择或调用供应商。需要明确阻止远程模型时设置 `privacy.remote_opt_in = false`；单次无模型 MCP 搜索使用 `mode: "lexical"` 和 `rerank: false`。

源码读取限定在项目根内并遵循忽略规则。`.env`、私钥和凭据目录等敏感路径始终禁止索引和上下文读取。API Key 通过环境变量名引用，并在应用诊断中脱敏。endpoint 不允许携带凭据、查询串或 fragment；模型 HTTP 客户端不跟随重定向。

索引包含源码片段，默认位于项目内的 `.solascope/`。不要提交到版本控制或放入共享产物。完整隐私设置和排除路径见[配置文档](docs/configuration.md#privacy)。

## 文档与开发

以下详细文档均为英文：

- [配置](docs/configuration.md)
- [MCP 接入](docs/mcp.md)
- [架构](docs/architecture.md)
- [评测工具](benchmarks/README.md)与[实测数据](docs/benchmarks.md)
- [支持与限制](docs/implementation-status.md)

```bash
cargo test --workspace --all-targets --locked
cargo test --workspace --all-targets --locked --features local-rerank
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check
```

GitHub Actions 已配置在 Linux、Windows 上执行工作区格式检查、Clippy、默认测试和打包测试，`local-rerank` 测试单独在 Linux 任务运行。macOS 的构建与测试暂时停用，v0.1.4 不提供 macOS 归档。所有检查通过后，可复用工作流构建两个 CLI 二进制，并连同公开文档及 `SHA256SUMS` 打包：Unix 使用 `.tar.gz`，Windows 使用 `.zip`，按版本和 Rust target 命名。工作流复用 Rust 依赖缓存，并取消被新提交替代的旧运行。

推送 `v0.1.4` 这样的版本 tag 后，工作流自动校验它与工作区版本一致且提交属于 `main` 历史，对该提交运行可复用的 CI/打包流程，并在全部资产验证通过后正式发布 **GitHub Release**。Unix 归档内包含 `install.sh`，Windows ZIP 内包含 `install.ps1`/`install.cmd`；三份安装脚本也作为独立资产发布。合并的 `SHA256SUMS` 覆盖 Linux、Windows 两个归档和三份安装脚本，加上校验文件共六个资产。配置仓库 Secret `DEEPSEEK_API_KEY` 后，Description 通过 DeepSeek Responses 接口生成摘要，默认模型为 `deepseek-flash`；缺少密钥或接口失败时保留事实性提交记录，不阻断已验证的发行。已有 Release/tag 不会被覆盖。配置、按 tag 重试、隐私、预发布及验证边界见[发布操作说明](docs/releases.md)。

发行工具测试也可使用 Python 3.11 或更新版本在本地运行：

```bash
python -I -B -m unittest discover -s .github/scripts -p 'test_*.py' -v
```

Linux CLI 构建、自动化测试，以及本地构建的真实 Unix 发行包离线安装与重复安装已验证。Unix 下载流程和 macOS/Rosetta 架构检测使用 Linux 上的命令夹具测试；macOS 实际安装和公开 Release 下载仍待验证。Windows 安装器离线测试已使用 Windows PowerShell 5.1 执行，未修改真实用户 PATH。模型协议和 DeepSeek Description 测试使用本地夹具/模拟接口。真实模型质量、本地 ONNX 推理、干净机器上的 macOS/Windows CLI 发行版运行、商业 MCP 客户端、远程 CI 发行包、真实 DeepSeek 生成以及 GitHub Release 正式发布仍待验证。

## 许可证

[Apache License 2.0](LICENSE)。
