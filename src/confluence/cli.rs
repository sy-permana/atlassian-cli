use clap::{Args, Subcommand, ValueEnum};
use std::path::PathBuf;

const WRITE_HELP: &str = "Writes preview by default; --execute sends exactly one request followed by an identity/content readback. It is not user authorization. Bodies must already be native Confluence storage XML or an ADF document, never Markdown disguised as storage. Explicit UTF-8 files are read before credentials/network.";

#[derive(Subcommand, Debug)]
pub enum ConfluenceCommand {
    /// Search, read, create or version-check published pages
    Page { #[command(subcommand)] command: PageCommand },
    /// Discover spaces for page creation
    Space { #[command(subcommand)] command: SpaceCommand },
    /// Read footer/inline comments, add comments or reply
    Comment { #[command(subcommand)] command: CommentCommand },
}

impl ConfluenceCommand {
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Page { command } => match command {
                PageCommand::Search { .. } => "confluence.page.search",
                PageCommand::Get { .. } => "confluence.page.get",
                PageCommand::Create { .. } => "confluence.page.create",
                PageCommand::Update { .. } => "confluence.page.update",
            },
            Self::Space { command } => match command {
                SpaceCommand::List { .. } => "confluence.space.list",
                SpaceCommand::Get { .. } => "confluence.space.get",
            },
            Self::Comment { command } => match command {
                CommentCommand::List { .. } => "confluence.comment.list",
                CommentCommand::Get { .. } => "confluence.comment.get",
                CommentCommand::Add { .. } => "confluence.comment.add",
                CommentCommand::Reply { .. } => "confluence.comment.reply",
                CommentCommand::InlineCreate { .. } => "confluence.comment.inline-create",
            },
        }
    }
}

#[derive(ValueEnum, Debug, Clone, Copy)]
pub enum Representation {
    Storage,
    #[value(name = "atlas_doc_format")]
    AtlasDocFormat,
}
impl Representation {
    pub fn as_str(self) -> &'static str {
        match self { Self::Storage => "storage", Self::AtlasDocFormat => "atlas_doc_format" }
    }
}

#[derive(ValueEnum, Debug, Clone, Copy)]
pub enum CommentKind { Footer, Inline }
impl CommentKind {
    pub fn endpoint(self) -> &'static str {
        match self { Self::Footer => "footer-comments", Self::Inline => "inline-comments" }
    }
}

#[derive(Args, Debug)]
pub struct BodyArgs {
    /// Native storage XML or atlas_doc_format (ADF JSON encoded as a UTF-8 string)
    #[arg(long, value_enum)]
    pub representation: Representation,
    /// Exact native body; mutually exclusive with --body-file
    #[arg(long, required_unless_present = "body_file", conflicts_with = "body_file")]
    pub body: Option<String>,
    /// Read a native body from an explicit UTF-8 file, not stdin
    #[arg(long)]
    pub body_file: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct Pagination {
    /// Opaque provider cursor, passed as a query value; links are never followed
    #[arg(long)]
    pub cursor: Option<String>,
    #[arg(long, default_value_t = 25, value_parser = clap::value_parser!(u16).range(1..=250))]
    pub limit: u16,
}

#[derive(Subcommand, Debug)]
pub enum PageCommand {
    /// Read one page of CQL search results using the supported v1 search endpoint
    Search {
        /// Full CQL query; use type=page to constrain results to pages
        #[arg(long)]
        cql: String,
        #[command(flatten)]
        pagination: Pagination,
    },
    /// Read a page without converting its native body or discarding metadata
    Get {
        page_id: String,
        #[arg(long, value_enum, default_value = "storage")]
        body_format: Representation,
    },
    /// Preview creation of a published page in an explicit space
    #[command(after_help = WRITE_HELP)]
    Create {
        #[arg(long)] space_id: String,
        #[arg(long)] title: String,
        /// Existing parent page in the same space; absent means the space homepage
        #[arg(long)] parent_id: Option<String>,
        #[command(flatten)] body: BodyArgs,
        #[arg(long)] execute: bool,
    },
    /// Preview an update to a current page; require a fresh matching version
    #[command(after_help = WRITE_HELP)]
    Update {
        page_id: String,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..2147483647))]
        expect_version: u32,
        /// Omit to preserve the freshly read title; parent/space are never changed
        #[arg(long)] title: Option<String>,
        #[command(flatten)] body: BodyArgs,
        #[arg(long)] execute: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum SpaceCommand {
    /// Read one page of visible spaces, optionally filtering by exact space key
    List {
        #[arg(long)] key: Option<String>,
        #[command(flatten)] pagination: Pagination,
    },
    /// Read a space by immutable numeric ID, not its key
    Get { space_id: String },
}

#[derive(Subcommand, Debug)]
pub enum CommentCommand {
    /// List one page of root comments, or immediate replies with --parent-id
    List {
        page_id: String,
        #[arg(long, value_enum)] kind: CommentKind,
        #[arg(long)] parent_id: Option<String>,
        #[arg(long, value_enum, default_value = "storage")] body_format: Representation,
        #[command(flatten)] pagination: Pagination,
    },
    /// Read an exact footer or inline comment, retaining inline metadata
    Get {
        comment_id: String,
        #[arg(long, value_enum)] kind: CommentKind,
        #[arg(long, value_enum, default_value = "storage")] body_format: Representation,
    },
    /// Preview a new top-level page footer comment
    #[command(after_help = WRITE_HELP)]
    Add {
        page_id: String,
        #[command(flatten)] body: BodyArgs,
        #[arg(long)] execute: bool,
    },
    /// Reply to an exact footer or inline parent on the specified page
    #[command(after_help = WRITE_HELP)]
    Reply {
        page_id: String,
        #[arg(long)] parent_id: String,
        #[arg(long, value_enum)] kind: CommentKind,
        #[command(flatten)] body: BodyArgs,
        #[arg(long)] execute: bool,
    },
    /// Create a new inline thread anchored to explicit page text (not a reply)
    #[command(after_help = "Requires the exact rendered selection, total match count and zero-based occurrence index, even for one match (count 1, index 0). Counts refer to provider-rendered text, not raw XML/ADF substrings; the CLI does not infer or silently choose occurrences. The provider resolves the anchor. Readback verifies the selection/marker, not the marker's visual position. Writes preview by default; --execute is not user authorization.")]
    InlineCreate {
        page_id: String,
        #[arg(long)] text_selection: String,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=2147483647))] match_count: u32,
        #[arg(long, value_parser = clap::value_parser!(u32).range(0..2147483647))] match_index: u32,
        #[command(flatten)] body: BodyArgs,
        #[arg(long)] execute: bool,
    },
}
