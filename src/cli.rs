use clap::{Parser, Subcommand};

const CREDENTIAL_HELP: &str = "Credentials: --site and --email override ATLASSIAN_SITE and ATLASSIAN_EMAIL. ATLASSIAN_API_TOKEN supplies the secret (environment only). Jira commands require all three values. Writes are read-only previews unless --execute is explicitly supplied. No prompts are used.";

#[derive(Parser, Debug)]
#[command(name = "atl", version, about = "Unofficial personal Atlassian Cloud CLI with JSON results", after_help = CREDENTIAL_HELP, color = clap::ColorChoice::Never)]
pub struct Cli {
    /// HTTPS Atlassian site origin; overrides ATLASSIAN_SITE
    #[arg(long, global = true, value_name = "URL")]
    pub site: Option<String>,
    /// Account email; overrides ATLASSIAN_EMAIL
    #[arg(long, global = true, value_name = "EMAIL")]
    pub email: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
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

#[derive(Subcommand, Debug)]
pub enum JiraCommand {
    /// Read issues and perform guarded status changes
    Issue {
        #[command(subcommand)]
        command: IssueCommand,
    },
}

#[derive(Subcommand, Debug)]
pub enum IssueCommand {
    /// Read one issue, preserving the provider JSON
    #[command(after_help = CREDENTIAL_HELP)]
    Get {
        #[arg(value_name = "ISSUE")]
        issue: String,
        /// Comma-separated field selection (replaces the default)
        #[arg(long, default_value = "summary,status", value_name = "CSV")]
        fields: String,
    },
    /// List transitions, including availability, screens and field requirements
    #[command(after_help = CREDENTIAL_HELP)]
    Transitions {
        #[arg(value_name = "ISSUE")]
        issue: String,
    },
    /// Preview a fieldless, screenless status change; use --execute to write
    #[command(after_help = CREDENTIAL_HELP)]
    Transition {
        #[arg(value_name = "ISSUE")]
        issue: String,
        /// Exact workflow transition ID (ASCII decimal)
        #[arg(long, value_name = "ID")]
        transition_id: String,
        /// Required current status ID (ASCII decimal)
        #[arg(long, value_name = "ID")]
        expect_status_id: String,
        /// Required destination status ID (ASCII decimal)
        #[arg(long, value_name = "ID")]
        to_status_id: String,
        /// Perform one POST after fresh preflight reads, then verify the status
        #[arg(long)]
        execute: bool,
    },
}

impl Cli {
    pub fn operation(&self) -> &'static str {
        match &self.command {
            Command::Tools { command: ToolsCommand::List } => "tools.list",
            Command::Tools { command: ToolsCommand::Describe { .. } } => "tools.describe",
            Command::Jira { command: JiraCommand::Issue { command } } => match command {
                IssueCommand::Get { .. } => "jira.issue.get",
                IssueCommand::Transitions { .. } => "jira.issue.transitions",
                IssueCommand::Transition { .. } => "jira.issue.transition",
            },
        }
    }
}

