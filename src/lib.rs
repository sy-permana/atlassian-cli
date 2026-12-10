mod auth;
pub mod bitbucket;
mod credentials;
pub mod cli;
pub mod config;
pub mod confluence;
pub mod discovery;
pub mod http;
mod human;
mod input;
pub mod jira;
pub mod output;
pub mod skills;

use cli::{Cli, Command, ToolsCommand};
use config::{Account, Config, Environment, Product};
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
        Command::Skills { command } => skills::run(command),
        Command::Bitbucket { command } => {
            let result = bitbucket::prepare(command).and_then(|prepared| {
                Account::resolve(cli.email, &env).map(|account| (prepared, account))
            });
            match result {
                Ok((prepared, account)) => bitbucket::dispatch(prepared, account),
                Err(error) => Outcome::failure(Some(name), error, None),
            }
        }
        Command::Jira { command } => {
            let result = (|| -> Result<_, Failure> {
                let prepared = jira::prepare(command)?;
                let config = Config::resolve_product(Product::Jira, cli.site, cli.email, &env)?.config;
                let transport = http::Transport::new(&config)?;
                Ok((prepared, config, transport))
            })();
            match result {
                Ok((prepared, config, transport)) => jira::dispatch(prepared, config, transport),
                Err(error) => Outcome::failure(Some(name), error, None),
            }
        }
        Command::Confluence { command } => {
            let result = (|| -> Result<_, Failure> {
                let prepared = confluence::prepare(command)?;
                let config = Config::resolve_product(Product::Confluence, cli.site, cli.email, &env)?.config;
                let transport = http::Transport::new(&config)?;
                Ok((prepared, config, transport))
            })();
            match result {
                Ok((prepared, config, transport)) => confluence::dispatch(prepared, config, transport),
                Err(error) => Outcome::failure(Some(name), error, None),
            }
        }
    }
}

#[cfg(test)]
mod tests;
