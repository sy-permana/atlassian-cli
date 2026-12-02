use atlassian_cli::{cli::Cli, config::Environment, output::{Failure, Outcome}};
use clap::{Parser, error::ErrorKind};
use std::{io::{self, Write}, process::ExitCode};

fn main() -> ExitCode {
    let outcome = match Cli::try_parse() {
        Ok(cli) => atlassian_cli::run(cli, Environment::capture()),
        Err(error) if matches!(error.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) => {
            return if error.print().is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        Err(_) => Outcome::failure(None, Failure::new("invalid_arguments", "Invalid command arguments. Use --help for usage.", 2), None),
    };
    let stdout = io::stdout();
    let mut output = stdout.lock();
    if serde_json::to_writer(&mut output, &outcome.value).is_err() || writeln!(output).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(outcome.exit_code)
}
