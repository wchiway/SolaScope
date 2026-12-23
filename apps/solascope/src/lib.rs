//! Shared CLI and stdio MCP entry point for both executable names.

mod cli;
mod logging;
mod mcp;
mod tui;
mod update;

use std::{
    fs::OpenOptions,
    io::{self, Write},
    path::{Path, PathBuf},
};

use clap::Parser;
use serde::Serialize;
use serde_json::json;
use solascope_config::Config;
use solascope_core::{
    ContextResponse, Error, Result, SearchRequest, SearchResponse, SymbolRequest,
};
use solascope_engine::Engine;
use tokio_util::sync::CancellationToken;

use cli::{Cli, Command};

/// Parse arguments and run either entry point, returning the shared core exit code.
/// Help and version return before configuration, database, or runtime initialization.
pub fn run() -> i32 {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() {
                Error::InvalidInput(error.to_string()).exit_code()
            } else {
                0
            };
            let _ = error.print();
            return code;
        }
    };
    if let Command::Update(options) = &cli.command {
        return match update::run(options) {
            Ok(report) => match update::print_report(&report, cli.json) {
                Ok(()) => 0,
                Err(error) => report_error(error, cli.json),
            },
            Err(error) => report_error(error, cli.json),
        };
    }
    if let Command::Tui(options) = &cli.command {
        let result = if cli.json {
            Err(Error::InvalidInput(
                "tui is interactive and cannot use --json".into(),
            ))
        } else {
            tui::run(options, cli.root.as_deref(), cli.config.as_deref())
        };
        return match result {
            Ok(()) => 0,
            Err(error) => report_error(error, cli.json),
        };
    }
    let config = match configuration(&cli) {
        Ok(config) => config,
        Err(error) => return report_error(error, cli.json),
    };
    if let Err(error) = logging::initialize(&config, cli.verbose) {
        return report_error(error, cli.json);
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return report_error(Error::Io(error), cli.json),
    };
    let json_output = cli.json;
    match runtime.block_on(execute(cli, config)) {
        Ok(()) => 0,
        Err(error) => report_error(error, json_output),
    }
}

fn configuration(cli: &Cli) -> Result<Config> {
    let root = cli.command.project_path().or(cli.root.as_deref());
    Config::load(root, cli.config.as_deref())
}

fn write_default_ignore(root: &Path) -> Result<PathBuf> {
    let path = root.join(".solascopeignore");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                Error::Config(format!(
                    "{} already exists and was left unchanged",
                    path.display()
                ))
            } else {
                Error::Io(error)
            }
        })?;
    file.write_all(
        concat!(
            "# SolaScope ignore rules (gitignore syntax).\n",
            "# Patterns are relative to this project root.\n",
            "# Uncomment and customize the examples below:\n",
            "# generated/\n",
            "# *.log\n",
            "# !important.log\n",
        )
        .as_bytes(),
    )?;
    Ok(path)
}

async fn execute(cli: Cli, config: Config) -> Result<()> {
    if let Command::Ignore { .. } = &cli.command {
        let path = write_default_ignore(&config.project.root)?;
        if cli.json {
            emit(&json!({"ignore_path": path}), true)?;
        } else {
            writeln!(io::stdout().lock(), "Created {}", path.display())?;
        }
        return Ok(());
    }

    if let Command::Init { probe, .. } = &cli.command {
        let destination = solascope_config::user_config_path()?;
        let directory = destination
            .parent()
            .ok_or_else(|| Error::Config("invalid user configuration path".into()))?;
        let path =
            solascope_config::write_default_config(directory).map_err(|error| match error {
                Error::Io(io) if io.kind() == io::ErrorKind::AlreadyExists => {
                    Error::Config(format!(
                        "{} already exists and was left unchanged",
                        destination.display()
                    ))
                }
                other => other,
            })?;
        let checks = if *probe {
            let engine = Engine::new(config.clone())?;
            let (cancel, signal) = interrupt_signal();
            let checked = probe_checks(&engine, &cancel).await;
            signal.abort();
            checked?
        } else {
            Vec::new()
        };
        if cli.json {
            if *probe {
                emit(
                    &json!({"config_path": path, "checks": checks, "healthy": checks.iter().all(|check| check.status != "error")}),
                    true,
                )?;
            } else {
                emit(&json!({"config_path": path}), true)?;
            }
        } else {
            writeln!(io::stdout().lock(), "Created {}", path.display())?;
            for check in &checks {
                writeln!(
                    io::stdout().lock(),
                    "{}: {} — {}",
                    check.name,
                    check.status,
                    check.detail
                )?;
            }
        }
        eprintln!(
            "Next: connect solascope mcp to your client, then call the MCP index tool for {}",
            config.project.root.display()
        );
        return require_healthy_probes(&checks);
    }

    let engine = Engine::new(config)?;
    let defaults = mcp::Defaults {
        limit: cli.limit,
        mode: cli.mode.map(Into::into),
        path_filter: cli.path_filter,
        rerank: !cli.no_rerank,
    };
    match cli.command {
        Command::Tui(_) | Command::Update(_) | Command::Init { .. } | Command::Ignore { .. } => {
            unreachable!("interactive and file creation commands handled above")
        }
        Command::Index {
            rebuild,
            watch,
            no_watch,
            probe,
            ..
        } => {
            let watching = !no_watch && (watch || engine.config().index.watch);
            let (cancel, signal) = interrupt_signal();
            let result = async {
                if probe {
                    startup_probe(&engine, &cancel).await?;
                }
                let report = engine.index_with_cancel(rebuild, cancel.clone()).await?;
                for warning in &report.warnings {
                    eprintln!("warning: {warning}");
                }
                emit(&report, cli.json)?;
                if watching {
                    match engine.watch(cancel).await {
                        Ok(()) | Err(Error::Cancelled) => Ok(()),
                        Err(error) => Err(error),
                    }
                } else {
                    Ok(())
                }
            }
            .await;
            signal.abort();
            result
        }
        Command::Search { query } => {
            let request = SearchRequest {
                query,
                mode: defaults.mode.unwrap_or(engine.config().search.mode),
                limit: defaults.limit.unwrap_or(engine.config().search.limit),
                path_filter: defaults.path_filter,
                rerank: defaults.rerank,
            };
            request.validate()?;
            let response = engine.search(request).await?;
            emit_search(&response, cli.json)
        }
        Command::Symbol { name, kind } => {
            let request = SymbolRequest {
                name,
                kind,
                path_filter: defaults.path_filter,
                limit: defaults.limit.unwrap_or(engine.config().search.limit),
            };
            request.validate()?;
            emit_search(&engine.find_symbol(request)?, cli.json)
        }
        Command::Status => emit(&engine.status()?, cli.json),
        Command::Context(args) => emit_context(&engine.context(args.request()?)?, cli.json),
        Command::Doctor {
            models,
            prune_cache,
        } => {
            let pruned = if prune_cache {
                Some(engine.prune_cache()?)
            } else {
                None
            };
            let report = engine.doctor(models).await?;
            if let Some(count) = pruned {
                emit(
                    &json!({"checks": report.checks, "healthy": report.healthy, "pruned_cache_entries": count}),
                    cli.json,
                )?;
            } else {
                emit(&report, cli.json)?;
            }
            if let Some(check) = report.checks.iter().find(|check| check.status == "error") {
                if check.name == "database" {
                    return Err(Error::Storage(
                        "doctor found database errors; see the diagnostic report".into(),
                    ));
                }
                return Err(Error::ModelUnavailable(
                    "doctor found provider errors; see the diagnostic report".into(),
                ));
            }
            Ok(())
        }
        Command::Watch { probe, .. } => {
            let (cancel, signal) = interrupt_signal();
            let result = async {
                if probe {
                    startup_probe(&engine, &cancel).await?;
                }
                engine.watch(cancel).await
            }
            .await;
            signal.abort();
            match result {
                Ok(()) | Err(Error::Cancelled) => emit(&json!({"stopped": true}), cli.json),
                Err(error) => Err(error),
            }
        }
        Command::Mcp { probe } => {
            let (cancel, signal) = interrupt_signal();
            let result = async {
                if probe {
                    startup_probe(&engine, &cancel).await?;
                }
                mcp::serve(engine, defaults, cli.config, cancel).await
            }
            .await;
            signal.abort();
            result
        }
    }
}

async fn probe_checks(
    engine: &Engine,
    cancel: &CancellationToken,
) -> Result<Vec<solascope_core::DiagnosticCheck>> {
    tokio::select! {
        _ = cancel.cancelled() => Err(Error::Cancelled),
        checks = engine.probe_models() => Ok(checks),
    }
}

fn require_healthy_probes(checks: &[solascope_core::DiagnosticCheck]) -> Result<()> {
    if checks.iter().any(|check| check.status == "error") {
        return Err(Error::ModelUnavailable("startup probe failed; check provider configuration or omit --probe to use permitted search fallback".into()));
    }
    Ok(())
}

async fn startup_probe(engine: &Engine, cancel: &CancellationToken) -> Result<()> {
    let checks = probe_checks(engine, cancel).await?;
    for check in &checks {
        eprintln!("{}: {} — {}", check.name, check.status, check.detail);
    }
    require_healthy_probes(&checks)
}

fn interrupt_signal() -> (CancellationToken, tokio::task::JoinHandle<()>) {
    let token = CancellationToken::new();
    let signal_token = token.clone();
    let handle = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            signal_token.cancel();
        }
    });
    (token, handle)
}

fn report_error(error: Error, json_output: bool) -> i32 {
    let code = error.exit_code();
    logging::record_error(&error);
    if json_output {
        eprintln!(
            "{}",
            json!({ "error": { "message": error.to_string(), "exit_code": code, "reason": error.reason() } })
        );
    } else {
        eprintln!("error: {error}");
    }
    code
}

fn emit<T: Serialize>(value: &T, json_output: bool) -> Result<()> {
    let mut output = io::stdout().lock();
    if json_output {
        serde_json::to_writer(&mut output, value)
    } else {
        serde_json::to_writer_pretty(&mut output, value)
    }
    .map_err(|error| Error::Storage(format!("serialize output: {error}")))?;
    writeln!(output)?;
    Ok(())
}

fn emit_search(response: &SearchResponse, json_output: bool) -> Result<()> {
    for warning in &response.warnings {
        eprintln!("warning: {warning}");
    }
    if json_output {
        return emit(response, true);
    }
    let mut output = io::stdout().lock();
    for result in &response.results {
        writeln!(
            output,
            "{}:{}:{}  {}  {:.4}",
            result.relative_path,
            result.start_line,
            result.end_line,
            result.symbol.as_deref().unwrap_or(&result.kind),
            result.score
        )?;
        writeln!(output, "{}", result.snippet)?;
    }
    Ok(())
}

fn emit_context(response: &ContextResponse, json_output: bool) -> Result<()> {
    if json_output {
        return emit(response, true);
    }
    let mut output = io::stdout().lock();
    for line in &response.lines {
        writeln!(
            output,
            "{}:{}: {}",
            response.relative_path, line.line, line.text
        )?;
    }
    if let Some(next) = response.next_start_line {
        writeln!(output, "[partial page: next_start_line={next}, end_line={}, expected_revision={}; use --overflow paginate to continue]",
            response.requested_end_line, response.source_revision)?;
    }
    Ok(())
}
