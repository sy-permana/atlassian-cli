use clap::{Args, Subcommand};
use std::path::PathBuf;

const WRITE_HELP: &str = "Writes preview by default. --execute performs exactly one write and readback; it is not user authorization. No retries or atomic compare-and-swap. Credentials: atl auth login --jira (or atl auth login for shared fallback), JIRA_SITE/JIRA_EMAIL/JIRA_API_TOKEN or ATLASSIAN_*; --site and --email override configuration.";

#[derive(Subcommand, Debug)]
pub enum JiraCommand {
    /// Read, search and modify issues
    Issue { #[command(subcommand)] command: IssueCommand },
    /// Discover projects and paginated create metadata
    Project { #[command(subcommand)] command: ProjectCommand },
    /// Discover field identifiers and schemas
    Field { #[command(subcommand)] command: FieldCommand },
    /// Find assignable account IDs
    User { #[command(subcommand)] command: UserCommand },
    /// Read and write root issue comments (no threaded replies)
    Comment { #[command(subcommand)] command: CommentCommand },
}

impl JiraCommand {
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Issue { command } => command.operation(),
            Self::Project { command } => match command {
                ProjectCommand::Search { .. } => "jira.project.search",
                ProjectCommand::Get { .. } => "jira.project.get",
                ProjectCommand::IssueTypes { .. } => "jira.project.issue-types",
                ProjectCommand::CreateFields { .. } => "jira.project.create-fields",
            },
            Self::Field { .. } => "jira.field.search",
            Self::User { .. } => "jira.user.assignable",
            Self::Comment { command } => match command {
                CommentCommand::List { .. } => "jira.comment.list",
                CommentCommand::Get { .. } => "jira.comment.get",
                CommentCommand::Add { .. } => "jira.comment.add",
                CommentCommand::Edit { .. } => "jira.comment.edit",
            },
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum IssueCommand {
    /// Read one issue, preserving the provider JSON
    #[command(after_help = WRITE_HELP)]
    Get {
        #[arg(value_name = "ISSUE")] issue: String,
        #[arg(long, default_value = "summary,status", value_name = "CSV")] fields: String,
    },
    /// List transition metadata, including unsupported transitions
    #[command(after_help = WRITE_HELP)]
    Transitions { #[arg(value_name = "ISSUE")] issue: String },
    /// Preview a fieldless, screenless status change
    #[command(after_help = WRITE_HELP)]
    Transition {
        #[arg(value_name = "ISSUE")] issue: String,
        #[arg(long, value_name = "ID")] transition_id: String,
        #[arg(long, value_name = "ID")] expect_status_id: String,
        #[arg(long, value_name = "ID")] to_status_id: String,
        #[arg(long)] execute: bool,
    },
    /// Enhanced JQL search; fetch exactly one page
    Search {
        #[arg(long)] jql: String,
        #[arg(long, default_value = "summary,status")] fields: String,
        #[arg(long)] next_page_token: Option<String>,
        #[arg(long, default_value_t = 50)] max_results: u32,
    },
    /// Create an issue using a JSON field object, including custom fields and ADF
    #[command(after_help = WRITE_HELP)]
    Create {
        /// File contains the fields object, NOT a {fields: ...} envelope
        #[arg(long, value_name = "PATH")] fields_file: PathBuf,
        #[arg(long)] execute: bool,
    },
    /// Set editable fields from JSON; status changes require issue transition
    #[command(after_help = WRITE_HELP)]
    Update {
        issue: String,
        #[arg(long, value_name = "PATH")] fields_file: PathBuf,
        #[arg(long)] execute: bool,
    },
    /// Assign by account ID, explicitly unassign, or use the project's default
    #[command(after_help = WRITE_HELP)]
    Assign {
        issue: String,
        #[arg(long, group = "assignee", required_unless_present_any = ["unassign", "default_assignee"])] account_id: Option<String>,
        #[arg(long, group = "assignee")] unassign: bool,
        #[arg(long, group = "assignee")] default_assignee: bool,
        #[arg(long)] execute: bool,
    },
}

impl IssueCommand {
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Get { .. } => "jira.issue.get",
            Self::Transitions { .. } => "jira.issue.transitions",
            Self::Transition { .. } => "jira.issue.transition",
            Self::Search { .. } => "jira.issue.search",
            Self::Create { .. } => "jira.issue.create",
            Self::Update { .. } => "jira.issue.update",
            Self::Assign { .. } => "jira.issue.assign",
        }
    }
}

#[derive(Args, Debug)]
pub struct Page {
    #[arg(long, default_value_t = 0)] pub start_at: u32,
    #[arg(long, default_value_t = 50)] pub max_results: u32,
}

#[derive(Subcommand, Debug)]
pub enum ProjectCommand {
    /// Search visible projects; one provider page
    Search { #[arg(long)] query: Option<String>, #[command(flatten)] page: Page },
    /// Read one project and its default assignee settings
    Get { project: String },
    /// Paginated issue types available for creation
    IssueTypes { project: String, #[command(flatten)] page: Page },
    /// Paginated create field schemas, requirements and allowed values
    CreateFields { project: String, issue_type: String, #[command(flatten)] page: Page },
}

#[derive(Subcommand, Debug)]
pub enum FieldCommand {
    /// Search system/custom field metadata, one page
    Search { #[arg(long)] query: Option<String>, #[command(flatten)] page: Page },
}

#[derive(Subcommand, Debug)]
pub enum UserCommand {
    /// Search assignable users in exactly one project or issue context
    Assignable {
        #[arg(long, group = "context", required_unless_present = "issue")] project: Option<String>,
        #[arg(long, group = "context")] issue: Option<String>,
        #[arg(long)] query: Option<String>,
        #[command(flatten)] page: Page,
    },
}

#[derive(Args, Debug)]
pub struct CommentBody {
    /// Plain text converted to a version-1 ADF document
    #[arg(long, group = "content", required_unless_present_any = ["text_file", "document_file"])] pub text: Option<String>,
    #[arg(long, group = "content", value_name = "PATH")] pub text_file: Option<PathBuf>,
    /// Explicit JSON ADF document, preserved without conversion
    #[arg(long, group = "content", value_name = "PATH")] pub document_file: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum CommentCommand {
    /// Read one comments page, retaining pagination and ADF
    List { issue: String, #[command(flatten)] page: Page },
    /// Read a comment scoped to its freshly resolved issue
    Get { issue: String, comment: String },
    /// Add a root Jira comment; no reply/thread options
    #[command(after_help = WRITE_HELP)]
    Add { issue: String, #[command(flatten)] body: CommentBody, #[arg(long)] execute: bool },
    /// Replace one root comment's ADF body, preserving visibility
    #[command(after_help = WRITE_HELP)]
    Edit { issue: String, comment: String, #[command(flatten)] body: CommentBody, #[arg(long)] execute: bool },
}
