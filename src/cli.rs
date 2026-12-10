use clap::{Parser, Subcommand};
use crate::{bitbucket::cli::BitbucketCommand, confluence::cli::ConfluenceCommand, jira::cli::JiraCommand, skills::SkillsCommand};

pub(crate) const CREDENTIAL_HELP: &str = "Credentials: atl auth login saves shared unscoped Atlassian credentials (credentials.env); --jira, --confluence, and --bitbucket save separate product-scoped credentials (jira-credentials.env, confluence-credentials.env, bitbucket-credentials.env). Precedence: --site/--email flags, then product environment (JIRA_*/CONFLUENCE_*/BITBUCKET_*), then the product's saved file, falling back to shared ATLASSIAN_* and credentials.env when product settings are unset. Token is never a flag. ATL_CONFIG_DIR overrides the user configuration directory (absolute path). Product commands never prompt. Product writes are read-only previews unless --execute is explicitly supplied.";

#[derive(Parser, Debug)]
#[command(name = "atl", version, about = "Unofficial personal Atlassian Cloud CLI with JSON results", after_help = CREDENTIAL_HELP, color = clap::ColorChoice::Never)]
pub struct Cli {
    /// HTTPS Atlassian site origin; overrides JIRA_SITE, CONFLUENCE_SITE, or ATLASSIAN_SITE
    #[arg(long, global = true, value_name = "URL")]
    pub site: Option<String>,
    /// Account email; overrides JIRA_EMAIL, CONFLUENCE_EMAIL, BITBUCKET_EMAIL, or ATLASSIAN_EMAIL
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
    /// Save a hidden token interactively; --jira, --confluence, or --bitbucket selects product-scoped credentials
    #[command(after_help = "Requires an interactive terminal. Prompts go to the terminal; stdout is JSON by default, or readable text with --human. Replaces only the selected product's (or shared) saved credentials after local validation. Does not verify remote access. Token is stored as plaintext with owner-only Unix permissions, never in this repository.")]
    Login {
        /// Save Jira-scoped site/email/token separately (jira-credentials.env)
        #[arg(long, conflicts_with_all = ["confluence", "bitbucket"])]
        jira: bool,
        /// Save Confluence-scoped site/email/token separately (confluence-credentials.env)
        #[arg(long, conflicts_with_all = ["jira", "bitbucket"])]
        confluence: bool,
        /// Save Bitbucket-scoped email/token separately; no Atlassian site is required
        #[arg(long, conflicts_with_all = ["jira", "confluence"])]
        bitbucket: bool,
    },
    /// Inspect effective configuration offline; --jira, --confluence, or --bitbucket selects a product
    #[command(after_help = CREDENTIAL_HELP)]
    Status {
        /// Inspect effective Jira credentials (including shared ATLASSIAN_* fallback), without exposing the token
        #[arg(long, conflicts_with_all = ["confluence", "bitbucket"])]
        jira: bool,
        /// Inspect effective Confluence credentials (including shared ATLASSIAN_* fallback), without exposing the token
        #[arg(long, conflicts_with_all = ["jira", "bitbucket"])]
        confluence: bool,
        /// Inspect effective Bitbucket credentials (including shared ATLASSIAN_* fallback), without exposing the token
        #[arg(long, conflicts_with_all = ["jira", "confluence"])]
        bitbucket: bool,
    },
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
            Command::Auth { command: AuthCommand::Login { .. } } => "auth.login",
            Command::Auth { command: AuthCommand::Status { .. } } => "auth.status",
            Command::Skills { .. } => "skills.install",
            Command::Jira { command } => command.operation(),
            Command::Bitbucket { command } => command.operation(),
            Command::Confluence { command } => command.operation(),
        }
    }
}

