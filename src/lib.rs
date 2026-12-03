mod auth;
pub mod bitbucket;
mod credentials;
pub mod cli;
pub mod config;
pub mod discovery;
pub mod http;
mod human;
pub mod jira;
pub mod output;

use cli::{BitbucketCommand, Cli, Command, JiraCommand, ToolsCommand};
use config::{Account, Config, Environment};
use output::{Outcome, Failure};

pub fn run(cli: Cli, env: Environment) -> Outcome {
    let name = cli.operation();
    match cli.command {
        Command::Tools { command: ToolsCommand::List } => Outcome::success(name, discovery::catalog()),
        Command::Tools { command: ToolsCommand::Describe { operation } } => {
            match discovery::describe(&operation) {
                Some(data) => Outcome::success(name, data),
                None => Outcome::failure(Some(name), Failure::new("invalid_arguments", "Unknown operation. Use tools list to discover supported operations.", 2), None),
            }
        }
        Command::Auth { command } => auth::run(command, cli.site, cli.email, &env),
        Command::Bitbucket { command: BitbucketCommand::Pr { command } } => {
            let result = bitbucket::validate(&command).and_then(|()| Account::resolve(cli.email, &env));
            match result {
                Ok(account) => bitbucket::run(&command, account),
                Err(error) => Outcome::failure(Some(name), error, None),
            }
        }
        Command::Jira { command: JiraCommand::Issue { command } } => {
            let result = (|| -> Result<_, Failure> {
                jira::validate(&command)?;
                let config = Config::resolve(cli.site, cli.email, &env)?;
                let transport = http::Transport::new(&config)?;
                Ok((config, transport))
            })();
            match result {
                Ok((config, transport)) => jira::run(&command, config, transport),
                Err(error) => Outcome::failure(Some(name), error, None),
            }
        }
    }
}

#[cfg(test)]
mod tests;
