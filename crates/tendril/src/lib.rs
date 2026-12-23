pub mod android;
pub mod camera;
pub mod capture;
pub mod cli;
pub mod clipboard;
pub mod commands;
pub mod config;
mod controls;
pub mod discovery;
pub mod elements;
pub mod error;
pub mod execution_lock;
pub mod feedback;
pub mod input;
pub mod logging;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod mac_edge;
pub mod model;
mod named_window;
pub mod person;
pub mod platform;
pub mod remote;
pub(crate) mod screen;
pub mod update;
pub(crate) mod wayland_input;
pub mod wsl;
#[cfg(target_os = "linux")]
pub(crate) mod x11;
#[cfg(target_os = "linux")]
mod x11_edge;

use std::ffi::OsString;
use std::process::ExitCode;

use clap::Parser;
use mcp_cli::JsonEnvelope;
use serde_json::Value;

pub use cli::TendrilCli;
pub use config::{
    CaptureDefaults, ConfigPaths, ExecutionLockDefaults, ImageFormat, LogLevel, LoggingDefaults,
    TendrilConfig,
};
pub use error::TendrilError;
pub use logging::{LogDestination, LoggingMode, LoggingPolicy};
pub use model::*;
pub use platform::{AdapterContext, PlatformAdapterError, current_adapter};

/// Parse and execute Tendril commands from an argument iterator.
pub fn run<I, T>(args: I) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    #[cfg(not(target_os = "windows"))]
    let _ = updatable_cli::maybe_apply_staged_update("tendril");
    let args = args.into_iter().map(Into::into).collect::<Vec<OsString>>();
    let cli = TendrilCli::parse_from(args.clone());

    if cli.remote.is_some() {
        return match remote::dispatch(&cli, &args) {
            Ok(exit_code) => exit_code,
            Err(error) => emit_error(
                &cli,
                cli.command.as_ref().map(crate::cli::Command::name),
                None,
                &error,
            ),
        };
    }

    if cli.wsl_tunnel {
        return match wsl::dispatch(&cli, &args) {
            Ok(exit_code) => exit_code,
            Err(error) => emit_error(
                &cli,
                cli.command.as_ref().map(crate::cli::Command::name),
                None,
                &error,
            ),
        };
    }

    if cli.command.is_none() {
        return match commands::dispatch(&cli, &TendrilConfig::default()) {
            Ok(output) => {
                output.print();
                ExitCode::SUCCESS
            }
            Err(error) => emit_error(&cli, None, None, &error),
        };
    }

    let config = match TendrilConfig::load() {
        Ok(config) => config,
        Err(error) => return emit_error(&cli, None, None, &error),
    };

    let logging_mode = match &cli.command {
        Some(crate::cli::Command::Mcp(crate::cli::McpCommand {
            command: crate::cli::McpSubcommand::Stdio,
        })) => LoggingMode::McpStdio,
        _ => LoggingMode::Cli,
    };

    let effective_log_level = if cli.json && config.logging.level.is_more_verbose_than_warn() {
        crate::config::LogLevel::Warn
    } else {
        config.logging.level
    };

    if let Err(error) = logging::init_logging(effective_log_level, logging_mode) {
        return emit_error(&cli, None, config.feedback.as_ref(), &error);
    }

    match commands::dispatch(&cli, &config) {
        Ok(output) => {
            output.print();
            ExitCode::SUCCESS
        }
        Err(error) => emit_error(
            &cli,
            cli.command.as_ref().map(crate::cli::Command::name),
            config.feedback.as_ref(),
            &error,
        ),
    }
}

fn emit_error(
    cli: &TendrilCli,
    command: Option<&str>,
    feedback_config: Option<&feedback_cli::FeedbackConfig>,
    error: &TendrilError,
) -> ExitCode {
    // Best-effort: route the breakage back to the owning project (caco webhook /
    // beads) when feedback is configured. Never affects the CLI's own exit path.
    feedback::report_breakage(feedback_config, command, error);
    if cli.json {
        let envelope: JsonEnvelope<Value> = match command {
            Some(command) => JsonEnvelope::error_for(command, error.to_json_error()),
            None => JsonEnvelope::error(error.to_json_error()),
        };
        let rendered = serde_json::to_string_pretty(&envelope).unwrap_or_else(|serialization_error| {
            format!(
                "{{\n  \"status\": \"error\",\n  \"meta\": {{ \"schema_version\": 1 }},\n  \"error\": {{ \"category\": \"serialization_error\", \"code\": \"serialization_error\", \"message\": \"failed to serialize error envelope: {serialization_error}\" }}\n}}"
            )
        });
        println!("{rendered}");
    } else {
        eprintln!("{error}");
    }

    ExitCode::from(1)
}
