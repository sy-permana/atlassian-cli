use clap::{Parser, Subcommand};
use crate::{bitbucket::cli::BitbucketCommand, confluence::cli::ConfluenceCommand, jira::cli::JiraCommand, skills::SkillsCommand};

pub(crate) const CREDENTIAL_HELP: &str = "Credentials: run atl auth login once to save private credentials. Precedence: --site/--email flags, then ATLASSIAN_SITE/ATLASSIAN_EMAIL/ATLASSIAN_API_TOKEN, then the saved credentials.env. Jira and Confluence use the configured Atlassian site. Bitbucket uses the same email/token but not the site. Token is never a flag. ATL_CONFIG_DIR overrides the user configuration directory (absolute path). Product commands never prompt. Product writes are read-only previews unless --execute is explicitly supplied.";

#[derive(Parser, Debug)]
#[command(name = "atl", version, about = "Unofficial personal Atlassian Cloud CLI with JSON results", after_help = CREDENTIAL_HELP, color = clap::ColorChoice::Never)]
pub struct Cli {
    /// HTTPS Atlassian site origin; overrides ATLASSIAN_SITE
    #[arg(long, global = true, value_name = "URL")]
    pub site: Option<String>,
    /// Account email; overrides ATLASSIAN_EMAIL
    #[arg(long, global = true, value_name = "EMAIL")]
    pub email: Option<String>,
    /// Show readable text instead of the default JSON (same behavior and exit codes)
    #[arg(long, global = true)]
    pub human: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Save credentials interactively or inspect configuration without exposing the token
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// Install the bundled atl skill for coding agents, without credentials or network access
    Skills {
        #[command(subcommand)]
        command: SkillsCommand,
    },
    /// Discover implemented operations without credentials or network access
    Tools {
        #[command(subcommand)]
        command: ToolsCommand,
    },
    /// Operate on Jira Cloud
    Jira {
        #[command(subcommand)]
        command: JiraCommand,
    },
    /// Read Bitbucket repositories, PRs, comments and pipelines, or preview guarded writes
    Bitbucket {
        #[command(subcommand)]
        command: BitbucketCommand,
    },
    /// Read Confluence pages and comments, or preview guarded writes
    Confluence {
        #[command(subcommand)]
        command: ConfluenceCommand,
    },
}

#[derive(Subcommand, Debug)]
pub enum AuthCommand {
    /// Save site, email and a hidden token in the user configuration directory (no network)
    #[command(after_help = "Requires an interactive terminal. Prompts go to the terminal; stdout is JSON by default, or readable text with --human. Replaces saved credentials only after local validation. Does not verify remote access. Token is stored as plaintext with owner-only Unix permissions, never in this repository.")]
    Login,
    /// Inspect effective configuration and token source offline; never print the token
    #[command(after_help = CREDENTIAL_HELP)]
    Status,
}

#[derive(Subcommand, Debug)]
pub enum ToolsCommand {
    /// Return the offline JSON operation catalog
    List,
    /// Describe one catalog operation offline, including its output and safety contract
    Describe {
        #[arg(value_name = "OPERATION")]
        operation: String,
    },
}

impl Cli {
    pub fn operation(&self) -> &'static str {
        match &self.command {
            Command::Tools { command: ToolsCommand::List } => "tools.list",
            Command::Tools { command: ToolsCommand::Describe { .. } } => "tools.describe",
            Command::Auth { command: AuthCommand::Login } => "auth.login",
            Command::Auth { command: AuthCommand::Status } => "auth.status",
            Command::Skills { .. } => "skills.install",
            Command::Jira { command } => command.operation(),
            Command::Bitbucket { command } => command.operation(),
            Command::Confluence { command } => command.operation(),
        }
    }
}

