use clap::{Args, Subcommand};
use std::path::PathBuf;

const CREDENTIAL_HELP: &str = "Credentials: run atl auth login --bitbucket (or atl auth login for shared fallback); inspect with atl auth status --bitbucket. Email: --email, then BITBUCKET_EMAIL, then saved Bitbucket email, falling back to ATLASSIAN_EMAIL / credentials.env. Token: BITBUCKET_API_TOKEN, then saved Bitbucket token, falling back to ATLASSIAN_API_TOKEN / credentials.env. Uses bitbucket-credentials.env in the user configuration directory; ATL_CONFIG_DIR overrides that directory (absolute path). No site is required or validated. Use a separate Bitbucket-scoped API token when available, never a token flag. Product commands never prompt. Writes preview unless --execute is supplied.";

#[derive(Subcommand, Debug, Clone)]
pub enum BitbucketCommand {
    /// Repository context
    Repo { #[command(subcommand)] command: RepoCommand },
    /// Branch context
    Branch { #[command(subcommand)] command: BranchCommand },
    /// Pull requests and comments
    Pr { #[command(subcommand)] command: PrCommand },
    /// Read pipeline status, steps and logs; never trigger or stop builds
    Pipeline { #[command(subcommand)] command: PipelineCommand },
}
#[derive(Args, Debug, Clone)]
pub struct Page {
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    pub page: u32,
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=100))]
    pub pagelen: u16,
}
#[derive(Subcommand, Debug, Clone)]
pub enum RepoCommand {
    /// Read one page of repositories in a workspace
    List { workspace: String, #[command(flatten)] pagination: Page },
    Get { workspace: String, repo: String },
}
#[derive(Subcommand, Debug, Clone)]
pub enum BranchCommand {
    List { workspace: String, repo: String, #[command(flatten)] pagination: Page },
    Get { workspace: String, repo: String, branch: String },
}
#[derive(Subcommand, Debug, Clone)]
pub enum PipelineCommand {
    List { workspace: String, repo: String, #[command(flatten)] pagination: Page },
    Get { workspace: String, repo: String, pipeline_uuid: String },
    Steps { workspace: String, repo: String, pipeline_uuid: String, #[command(flatten)] pagination: Page },
    /// Read raw UTF-8 log text. Provider storage redirects fail explicitly; never followed.
    Log {
        workspace: String, repo: String, pipeline_uuid: String, step_uuid: String,
        /// Single HTTP byte range, e.g. bytes=0-65535 or bytes=-65536
        #[arg(long, value_name = "BYTES")]
        range: Option<String>,
    },
}
#[derive(Subcommand, Debug, Clone)]
pub enum PrCommand {
    /// Read a full pull request, including description, branches and reviewers
    #[command(after_help = CREDENTIAL_HELP)]
    Get { workspace: String, repo: String, pr_id: u64 },
    /// Read one comment page, preserving inline, parent and deletion metadata.
    /// Returns provider pagination metadata; no next links are followed. Use --page to request another page.
    #[command(after_help = CREDENTIAL_HELP)]
    Comments {
        workspace: String, repo: String, pr_id: u64,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        page: u32,
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=100))]
        pagelen: u16,
    },
    /// Read one PR page (provider default state is OPEN)
    List {
        workspace: String, repo: String,
        #[command(flatten)] pagination: Page,
        /// Repeat to include multiple states
        #[arg(long, value_parser = ["OPEN", "MERGED", "DECLINED", "SUPERSEDED"])]
        state: Vec<String>,
    },
    /// Read a topic diff using freshly resolved immutable PR commit hashes
    Diff { workspace: String, repo: String, pr_id: u64 },
    /// Preview updates to exactly the selected PR fields; only OPEN PRs
    #[command(after_help = CREDENTIAL_HELP)]
    Update {
        workspace: String, repo: String, pr_id: u64,
        #[arg(long)] title: Option<String>,
        #[arg(long, conflicts_with = "description_file")] description: Option<String>,
        #[arg(long)] description_file: Option<PathBuf>,
        /// Replace the reviewer set; repeat for multiple UUIDs
        #[arg(long, value_name = "UUID", conflicts_with = "clear_reviewers")] reviewer: Vec<String>,
        #[arg(long)] clear_reviewers: bool,
        /// Explicit true or false; omission leaves draft unchanged
        #[arg(long, action = clap::ArgAction::Set)] draft: Option<bool>,
        #[arg(long)] execute: bool,
    },
    Comment { #[command(subcommand)] command: CommentCommand },
    /// Preview a same-repository PR; use --execute to create it and verify readback
    #[command(after_help = CREDENTIAL_HELP)]
    Create {
        workspace: String, repo: String,
        #[arg(long)] source: String,
        #[arg(long)] destination: String,
        #[arg(long)] title: String,
        #[arg(long, conflicts_with = "description_file")] description: Option<String>,
        #[arg(long)] description_file: Option<PathBuf>,
        #[arg(long, value_name = "UUID")] reviewer: Vec<String>,
        #[arg(long)] draft: bool,
        #[arg(long)] close_source_branch: bool,
        #[arg(long)] execute: bool,
    },
    /// Preview a reply to an existing PR comment; use --execute to publish it
    #[command(after_help = CREDENTIAL_HELP)]
    Reply {
        workspace: String, repo: String, pr_id: u64,
        #[arg(long)] parent_id: u64,
        #[arg(long, required_unless_present = "content_file", conflicts_with = "content_file")]
        content: Option<String>,
        #[arg(long)] content_file: Option<PathBuf>,
        #[arg(long)] execute: bool,
    },
}
#[derive(Subcommand, Debug, Clone)]
pub enum CommentCommand {
    Get { workspace: String, repo: String, pr_id: u64, comment_id: u64 },
    /// Preview a top-level comment, or an inline comment anchored with --path and --to or --from (not a reply)
    #[command(after_help = CREDENTIAL_HELP)]
    Add {
        workspace: String, repo: String, pr_id: u64,
        #[arg(long, required_unless_present = "content_file", conflicts_with = "content_file")] content: Option<String>,
        #[arg(long)] content_file: Option<PathBuf>,
        /// Repository-relative file path for an inline comment; requires exactly one of --to or --from
        #[arg(long, value_name = "FILE")] path: Option<String>,
        /// Positive line number in the new version of the file; requires --path; exclusive with --from
        #[arg(long, value_name = "LINE")] to: Option<u64>,
        /// Positive line number in the old version of the file, for removed lines; requires --path; exclusive with --to
        #[arg(long, value_name = "LINE")] from: Option<u64>,
        #[arg(long)] execute: bool,
    },
    /// Change only content; preserve parent, inline anchor and thread metadata
    #[command(after_help = CREDENTIAL_HELP)]
    Edit {
        workspace: String, repo: String, pr_id: u64, comment_id: u64,
        #[arg(long, required_unless_present = "content_file", conflicts_with = "content_file")] content: Option<String>,
        #[arg(long)] content_file: Option<PathBuf>,
        #[arg(long)] execute: bool,
    },
}
impl BitbucketCommand {
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Repo { command: RepoCommand::List { .. } } => "bitbucket.repo.list",
            Self::Repo { command: RepoCommand::Get { .. } } => "bitbucket.repo.get",
            Self::Branch { command: BranchCommand::List { .. } } => "bitbucket.branch.list",
            Self::Branch { command: BranchCommand::Get { .. } } => "bitbucket.branch.get",
            Self::Pr { command } => command.operation(),
            Self::Pipeline { command: PipelineCommand::List { .. } } => "bitbucket.pipeline.list",
            Self::Pipeline { command: PipelineCommand::Get { .. } } => "bitbucket.pipeline.get",
            Self::Pipeline { command: PipelineCommand::Steps { .. } } => "bitbucket.pipeline.steps",
            Self::Pipeline { command: PipelineCommand::Log { .. } } => "bitbucket.pipeline.log",
        }
    }
}
impl PrCommand {
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Get { .. } => "bitbucket.pr.get",
            Self::Comments { .. } => "bitbucket.pr.comments",
            Self::Create { .. } => "bitbucket.pr.create",
            Self::Reply { .. } => "bitbucket.pr.reply",
            Self::List { .. } => "bitbucket.pr.list",
            Self::Diff { .. } => "bitbucket.pr.diff",
            Self::Update { .. } => "bitbucket.pr.update",
            Self::Comment { command: CommentCommand::Get { .. } } => "bitbucket.pr.comment.get",
            Self::Comment { command: CommentCommand::Add { .. } } => "bitbucket.pr.comment.add",
            Self::Comment { command: CommentCommand::Edit { .. } } => "bitbucket.pr.comment.edit",
        }
    }
}
