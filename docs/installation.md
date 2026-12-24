# Installing SolaScope

SolaScope's default build provides indexing, lexical search, symbol lookup, and the MCP server with read-only lookup and explicit index-maintenance tools without a model. Optional model providers require separate configuration; the installer does not enable them or install Ollama, model files, or ONNX Runtime.

## Windows: precompiled installation

The installer targets **Windows 10/11 x64**, using Windows PowerShell 5.1 already supplied by Windows. It does not require Rust/Cargo, Git, Node.js, Python, PowerShell 7, a package manager, or administrator privileges. Windows ARM64, x86, older Windows versions, and enterprise policies that prohibit script execution are not supported by this installation method.

Windows release builds enable static CRT linking, bundle SQLite, and check both executable import tables for non-system DLL dependencies. These checks are not a substitute for running the release on a clean supported machine; see [verification boundaries](implementation-status.md).

### Online installation

Run directly from PowerShell or Command Prompt:

```powershell
powershell -c "irm https://raw.githubusercontent.com/wchiway/SolaScope/main/install.ps1|iex"
```

`irm` (`Invoke-RestMethod`) fetches the script from remote `main`, and `iex` (`Invoke-Expression`) executes it in the child PowerShell process without saving an installer file. The script follows `main` updates; binaries come from the latest published stable release. Initial script retrieval requires HTTPS/TLS support in that PowerShell environment.

For a saved installer or a fixed release's scripts:

1. Open the repository's [published releases](https://github.com/wchiway/SolaScope/releases). Download `install.ps1` and `install.cmd` from **the same release** into a new folder.
2. Inspect the scripts before executing them. Release `SHA256SUMS` includes hashes for both standalone scripts as well as the archives; it detects corruption but is not independent publisher authentication.
3. Double-click `install.cmd`, or run the downloaded PowerShell script:

```powershell
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
```

This downloads the latest published stable release. To select a particular published version:

```powershell
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 -Version 0.1.1
```

Replace the example version with an available release. Drafts are not installable; an explicitly selected version may be a prerelease. Resolution is performed once, and the archive and checksum are downloaded from that same frozen release. GitHub access, HTTPS, and applicable proxy configuration are required for online installation.

`-ExecutionPolicy Bypass` applies only to this PowerShell process. It does not permanently change machine/user policy and does not override Group Policy, AppLocker, or Windows Defender Application Control. If organizational policy disallows the installer, use an approved deployment method rather than disabling the policy.

### Location and PATH

The default layout is:

```text
%LOCALAPPDATA%\Programs\SolaScope\
  bin\solascope.exe
  bin\sas.exe
  install.ps1
  install.cmd
  LICENSE
  README.md
  README.zh-CN.md
  docs\...
```

The installer also accepts the exact published `v0.1.0` layout, which has both binaries and the original public documentation but no bundled installers, `docs/installation.md`, or `docs/releases.md`. It does not download replacements for these missing resources. Later releases still require their complete layout. The `v0.1.0` binaries predate static-CRT and DLL-import verification; compatibility with their archive does not establish clean-machine runtime independence.

Only the **User** PATH is updated; unrelated entries and the Machine PATH are preserved. Open a new terminal and restart existing IDEs to pick up the change. The invoking PowerShell process can be refreshed independently, but an installer child process cannot change an existing parent CMD/terminal's environment. If another SolaScope installation has higher PATH precedence, use the new executables' absolute paths or adjust PATH explicitly.

Supported options:

| Option | Purpose |
| --- | --- |
| `-Version VERSION` | Select a published SemVer version, optionally prefixed with `v` |
| `-InstallDir PATH` | Use a new absolute local-drive directory rather than the default |
| `-NoPath` | Leave persistent and process PATH unchanged |
| `-ArchivePath FILE` | Install a local ZIP without making network requests |
| `-ChecksumPath FILE` | Use a local checksum file in offline mode |
| `-ExpectedSha256 HASH` | Use an explicitly supplied archive hash in offline mode |

Existing directories must have this installer's ownership marker and contain only installation-owned files. An unrelated or manually unpacked directory is not replaced. Install into a new directory instead. Root, system, configuration, broad user-data directories, network locations, and reparse-point paths are rejected.

### Offline installation

Transfer the Windows ZIP, its matching release `SHA256SUMS`, and the installer to a local drive. Keep the input ZIP/checksum and executing script outside the chosen installation directory.

```powershell
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 `
    -ArchivePath .\solascope-0.1.1-x86_64-pc-windows-msvc.zip `
    -ChecksumPath .\SHA256SUMS
```

Replace the filename with the downloaded version. The standard `solascope-VERSION-x86_64-pc-windows-msvc.zip` filename supplies the expected version in offline mode; a conflicting `-Version` is rejected. For a renamed legacy archive, pass `-Version 0.1.0` explicitly. The executables must report that expected version. This mode makes no HTTP requests. It checks the entire archive's SHA-256 before extraction, validates its exact public-file set and Windows-safe paths, stages both executables, and verifies their version output before replacing an existing installation. Extracted content is limited to 512 MiB. Offline checksum integrity depends on obtaining the expected hash through a trusted channel.

### Upgrade and failure recovery

Run the installer again to reinstall or upgrade. It uses a per-destination installation lock and same-volume staging/backup directories; publication failures attempt to restore the previous installation. Running MCP/watch processes must be closed before replacement. The installer never terminates existing SolaScope services.

User configuration at `%USERPROFILE%\.solascope\`, project configuration, and project indexes are not changed. If User PATH cannot be persisted, the installer reports a nonzero exit even though the binaries have been installed; use their absolute paths or rerun with `-NoPath`. A backup that cannot be cleaned up is reported with its location. Filesystem checks do not defend against a hostile process racing path changes.

`install.cmd` pauses on no-argument invocation so a double-click result remains visible. For automation, call `install.ps1` directly or set `SOLASCOPE_INSTALL_NO_PAUSE=1`; both entry points preserve failure exit status.

### Portable alternative

After verifying a ZIP's checksum, manually extract it to a new folder and run `solascope.exe` or `sas.exe` directly. This requires no PATH modification. The automated installer will not treat a manually extracted folder as an owned installation.

## Linux and macOS

The portable `install.sh` follows the user-local installation interface of [zoxide's installer](https://github.com/ajeetdsouza/zoxide/blob/2f4bcebaa62a44742280172c9b4c2753266716d0/install.sh). It installs both `solascope` and `sas` into `~/.local/bin` without Rust/Cargo, Git, Node.js, Python, jq, a package manager, or sudo. It uses `/bin/sh`, standard Unix utilities including tar/gzip, and `sha256sum` (Linux) or `shasum` (macOS). Online installation additionally needs curl or wget with HTTPS support.

Download `install.sh` from a [published release](https://github.com/wchiway/SolaScope/releases) into a new directory, inspect it, and run:

```sh
sh ./install.sh
# Select a published version and/or binary directory:
sh ./install.sh --version 0.1.1 --bin-dir "$HOME/.local/bin"
```

Replace the example version with an available release. Both `--option value` and `--option=value` syntax are supported. The default resolves latest stable once through `SHA256SUMS`, then freezes the archive name, version, and expected digest before downloading the versioned archive. No GitHub JSON parser or API token is needed. Explicit versions can select a published prerelease. Release checksums also cover the standalone `install.sh`; same-source checksums establish integrity, not independent publisher identity.

The script detects Linux x86_64 with 64-bit glibc, macOS Intel, and macOS Apple Silicon. Under Rosetta it prefers the native Apple Silicon target. Only architectures actually included in that release's checksums can install: current Linux packages are x86_64 GNU. macOS builds and tests are temporarily paused, and v0.1.4 provides no macOS archive. For earlier releases with macOS packages, the published target follows the runner's native architecture; both macOS architectures are not necessarily published. Missing assets, musl/Alpine, 32-bit Linux, Linux ARM, and unsupported systems produce explicit errors. GNU packages still require a compatible system glibc; staging/version checks do not establish support for every Linux distribution.

The exact `v0.1.0` Unix layout is also supported; it predates `install.sh`, `docs/installation.md`, and `docs/releases.md` inside the archive. Version selection comes from the frozen release checksums or the verified offline archive filename and is checked against both executables. Missing files in other versions are still rejected.

Use `--arch TARGET` to explicitly select a supported release target when detection needs overriding. It does not create missing assets, provide emulation, or bypass executable compatibility checks. The script never compiles source or installs missing system tools.

### Unix offline installation

Obtain the installer, a correctly named `.tar.gz`, and its matching checksum file in advance:

```sh
sh ./install.sh \
    --archive ./solascope-0.1.1-x86_64-unknown-linux-gnu.tar.gz \
    --checksum ./SHA256SUMS
```

Use the appropriate version/target filename. Alternatively supply `--sha256 HASH` with `--archive`; when both checksum sources are supplied, they must agree. Offline mode never calls a downloader. Archives are copied into a fresh temporary directory, hashed, and checked for exact public names, duplicates, and non-regular entries before extracting only the two binary names to stdout. Each extracted binary is bounded by a file-size limit and must report the expected version within 30 seconds. Tar payloads are never broadly unpacked into the destination, and the bundled `install.sh` is never executed.

### Unix upgrades and PATH

Rerun the installer to upgrade/reinstall. A per-directory lock serializes updates; staged replacements preserve unrelated files. If either binary replacement fails, the installer attempts to restore both old files and reports a backup location if recovery fails. The two flat binary paths are replaced sequentially, so the pair is not a single atomic filesystem update. Symlink destinations and symlink path components are rejected. Existing manually installed regular binaries with those two names may be replaced; other names are preserved.

Shell profiles, user configuration, project indexes, and model settings are untouched. If the destination is absent from PATH, the installer prints a reminder. For POSIX shells, add the directory to your own shell configuration, for example:

```sh
export PATH="$HOME/.local/bin:$PATH"
```

Use an absolute local `--bin-dir` without dot segments or PATH separators. macOS paths under `/var` commonly resolve through symlinks; use their canonical `/private/var/...` paths when choosing temporary custom destinations. A stale `.solascope-install.lock` after SIGKILL/power loss needs inspection before removal. Ordinary failures/signals are handled; power-loss recovery and hostile filesystem races are outside this contract. See [support and limitations](implementation-status.md) for actual platform and network verification.

## Self-update

From an installed binary:

```sh
solascope update
sas update --check
solascope update --json
```

`update` resolves GitHub's latest published stable release once and selects the exact native target archive plus `SHA256SUMS`. Drafts/prereleases and downgrades are rejected or skipped; `--check` reports availability without changing the installation. `--force` reinstalls an equal version, and never permits downgrades. Build metadata does not change version precedence. This command contacts GitHub explicitly and does not load project/user model configuration, open an index, or call a model provider. GitHub HTTPS downloads and proxies follow the HTTP client's configuration, with restricted release redirects and bounded responses.

The updater replaces both `solascope` and `sas` next to the executable being run, regardless of PATH order. Both regular files must already exist in that directory. It refuses Cargo `target` directories and symlink/reparse paths; package-manager symlink installations should use their package manager instead. There is no automatic privilege elevation. The SHA-256 check detects corruption using the release's checksum file; it is not an independent publisher signature.

Archive checks permit only known public regular files, reject duplicate/unsafe paths and links, and extract only the two executables. The old `v0.1.0` archive layout remains recognized. New binaries are staged on the destination filesystem and must return the expected version within 30 seconds before any replacement. Installation locks coordinate with the shell/PowerShell installers. Replacements are sequential, not atomic as a pair; ordinary publication failures attempt rollback, while power loss, SIGKILL, and hostile filesystem races are outside that recovery contract. Failure reports retain recovery files when necessary.

On Windows, the running old executable is moved into the staging backup and may remain locked until the updater exits. For PowerShell-installer installations, backups are placed beside the owned installation tree so a later reinstall does not treat them as unrelated files. If cleanup cannot complete, a warning (or the JSON `warnings` array) reports the backup directory; remove it after the command and old MCP/watch sessions exit. Existing services are never killed. Only the two binaries are updated; bundled guides/scripts, configuration, indexes, PATH, and Cargo installation records are unchanged. Updates use the default release feature set; optional local-reranker builds should be rebuilt with their original features.

For an offline update, use an archive and checksum obtained beforehand:

```sh
solascope update --archive /path/to/solascope-VERSION-TARGET.tar.gz --checksum /path/to/SHA256SUMS
```

Windows uses the matching `.zip`. The standard filename supplies the expected version and target. Add `--force` for a same-version reinstall. Offline mode makes no release/download requests; native executable probes still run locally. The installed version must already provide the `update` command; older versions need the installer for their first upgrade.

## Build from source

From a local checkout with the repository's supported Rust toolchain:

```bash
cargo install --path apps/solascope --locked
```

Cargo normally installs both entry points into `~/.cargo/bin`. This method requires a build environment and is independent of the precompiled installers. See the [README](../README.md#install) for source builds and [release operations](releases.md) for distribution automation.
