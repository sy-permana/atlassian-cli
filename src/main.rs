use atlassian_cli::{cli::Cli, config::Environment, output::{Failure, Outcome}};
use clap::{Parser, error::ErrorKind};
use std::{io, process::ExitCode};

fn main() -> ExitCode {
    // Honor the presentation flag on parse failures too, but never interpret
    // positional values after -- as flags or echo Clap's raw input diagnostics.
    let mut human = false;
    let mut options = true;
    let args = std::env::args_os().enumerate().map(|(index, arg)| {
        if index > 0 && options {
            if arg == "--" { options = false; }
            else if arg == "--human" { human = true; }
        }
        arg
    });
    let parsed = Cli::try_parse_from(args);
    let outcome = match parsed {
        Ok(cli) => {
            human = cli.human;
            atlassian_cli::run(cli, Environment::capture())
        }
        Err(error) if matches!(error.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) => {
            return if error.print().is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        Err(_) => Outcome::failure(None, Failure::new("invalid_arguments", "Invalid command arguments. Use --help for usage.", 2), None),
    };
    let stdout = io::stdout();
    let mut output = stdout.lock();
    if outcome.write_to(&mut output, human).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(outcome.exit_code)
}
