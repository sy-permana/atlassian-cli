use clap::{Parser, Subcommand};
use std::path::PathBuf;

const CREDENTIAL_HELP: &str = "Credentials: run atl auth login once to save private credentials. Precedence: --site/--email flags, then ATLASSIAN_SITE/ATLASSIAN_EMAIL/ATLASSIAN_API_TOKEN, then the saved credentials.env. Bitbucket uses the same email/token but does not use the Jira site. Token is never a flag. ATL_CONFIG_DIR overrides the user configuration directory (absolute path). Product commands never prompt. Writes are read-only previews unless --execute is explicitly supplied.";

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
    /// Read Bitbucket Cloud pull requests and comments, or preview guarded writes
    Bitbucket {
        #[command(subcommand)]
        command: BitbucketCommand,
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

#[derive(Subcommand, Debug)]
pub enum BitbucketCommand {
    /// Read pull requests and comments, create PRs, or reply to existing comments
    Pr {
        #[command(subcommand)]
        command: PrCommand,
    },
}

#[derive(Subcommand, Debug)]
pub enum PrCommand {
    /// Read a full pull request, including description, branches and reviewers
    #[command(after_help = CREDENTIAL_HELP)]
    Get {
        workspace: String,
        repo: String,
        pr_id: u64,
    },
    /// Read one comment page, including inline comments, replies and deleted entries
    #[command(after_help = "Returns one page with provider pagination metadata; no next links are followed. Use --page to request another page. Credentials: atl auth login, or ATLASSIAN_EMAIL and ATLASSIAN_API_TOKEN.")]
    Comments {
        workspace: String,
        repo: String,
        pr_id: u64,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        page: u32,
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=100))]
        pagelen: u16,
    },
    /// Preview a same-repository PR; use --execute to create it and verify readback
    #[command(after_help = CREDENTIAL_HELP)]
    Create {
        workspace: String,
        repo: String,
        /// Existing source branch in this repository
        #[arg(long)]
        source: String,
        /// Explicit existing destination branch
        #[arg(long)]
        destination: String,
        #[arg(long)]
        title: String,
        /// Markdown description; mutually exclusive with --description-file
        #[arg(long, conflicts_with = "description_file")]
        description: Option<String>,
        /// Read the description from a UTF-8 file (not stdin)
        #[arg(long)]
        description_file: Option<PathBuf>,
        /// Reviewer UUID; repeat for multiple reviewers
        #[arg(long, value_name = "UUID")]
        reviewer: Vec<String>,
        #[arg(long)]
        draft: bool,
        /// Request source-branch deletion on merge (off by default)
        #[arg(long)]
        close_source_branch: bool,
        /// Create once after fresh branch checks; verify the returned PR ID
        #[arg(long)]
        execute: bool,
    },
    /// Preview a reply to an existing PR comment; use --execute to publish it
    #[command(after_help = CREDENTIAL_HELP)]
    Reply {
        workspace: String,
        repo: String,
        pr_id: u64,
        /// Existing parent comment ID, not the PR ID
        #[arg(long)]
        parent_id: u64,
        /// Markdown reply; exactly one of --content or --content-file is required
        #[arg(long, required_unless_present = "content_file", conflicts_with = "content_file")]
        content: Option<String>,
        /// Read the reply from a UTF-8 file (not stdin)
        #[arg(long)]
        content_file: Option<PathBuf>,
        /// Publish once after fresh PR/parent checks, then verify the new comment ID
        #[arg(long)]
        execute: bool,
    },
}

impl Cli {
    pub fn operation(&self) -> &'static str {
        match &self.command {
            Command::Tools { command: ToolsCommand::List } => "tools.list",
            Command::Tools { command: ToolsCommand::Describe { .. } } => "tools.describe",
            Command::Auth { command: AuthCommand::Login } => "auth.login",
            Command::Auth { command: AuthCommand::Status } => "auth.status",
            Command::Jira { command: JiraCommand::Issue { command } } => match command {
                IssueCommand::Get { .. } => "jira.issue.get",
                IssueCommand::Transitions { .. } => "jira.issue.transitions",
                IssueCommand::Transition { .. } => "jira.issue.transition",
            },
            Command::Bitbucket { command: BitbucketCommand::Pr { command } } => match command {
                PrCommand::Get { .. } => "bitbucket.pr.get",
                PrCommand::Comments { .. } => "bitbucket.pr.comments",
                PrCommand::Create { .. } => "bitbucket.pr.create",
                PrCommand::Reply { .. } => "bitbucket.pr.reply",
            },
        }
    }
}

