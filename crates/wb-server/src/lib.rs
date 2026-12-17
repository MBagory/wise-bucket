//! Wise Bucket's MCP server and command-line tool, shared by the `wisebucket` and `wbk` binaries.

mod cli;
mod commands;
mod logging;
mod mcp;
mod ui;
mod worker;

use std::process::ExitCode;

use clap::{CommandFactory, Parser};
use cli::{Cli, Command};
use wb_core::Result;

// musl's allocator serializes DataFusion's threads: a query ran 10× slower in the static Linux binaries (ADR 0027).
#[cfg(target_env = "musl")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub fn main() -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("wisebucket: cannot start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(main_async());
    // A query stopped by its timeout may still be planning on a thread of its own, and
    // would only stop at its next await: exit without waiting for it.
    runtime.shutdown_background();
    code
}

async fn main_async() -> ExitCode {
    let cli = Cli::parse();
    let serving = matches!(cli.command, None | Some(Command::Serve));
    if !serving {
        logging::init_stderr(cli.global.verbose);
    }
    let json = cli.global.json;
    match run(cli).await {
        Ok(code) => code,
        Err(e) => {
            if json {
                ui::error_json(&e);
            } else {
                ui::error(&e);
            }
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<ExitCode> {
    let g = &cli.global;
    match &cli.command {
        Some(Command::Doctor) => return commands::doctor::run(g).await,
        None | Some(Command::Serve) => mcp::serve(&g.overrides()).await,
        Some(Command::Setup(a)) => commands::setup::run(g, a).await,
        Some(Command::Roots(c)) => commands::roots::run(g, c).await,
        Some(Command::Config(c)) => commands::config_cmd::run(g, c).await,
        Some(Command::Sql { query, limit }) => commands::sql::run(g, query, *limit).await,
        Some(Command::Rerun { query, entity, url }) => {
            commands::sql::rerun(g, query, entity.as_deref(), url).await
        }
        Some(Command::Note {
            target,
            values,
            events,
            remove_events,
        }) => commands::sql::note(g, target, values, events, remove_events),
        Some(Command::Ingest { recording }) => return commands::sql::ingest(g, recording).await,
        Some(Command::Metrics { recording }) => commands::sql::metrics(g, recording),
        Some(Command::Demo(a)) => commands::demo::run(g, a),
        Some(Command::Docs(cli::DocsCommand::Gen { check, out })) => {
            commands::docs::run(out, *check)
        }
        Some(Command::Completions { shell }) => {
            // Complete the name this binary was invoked as (`wisebucket` or `wbk`).
            let name = std::env::args_os()
                .next()
                .and_then(|a| {
                    std::path::Path::new(&a)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "wisebucket".into());
            clap_complete::generate(*shell, &mut Cli::command(), name, &mut std::io::stdout());
            Ok(())
        }
    }
    .map(|()| ExitCode::SUCCESS)
}
