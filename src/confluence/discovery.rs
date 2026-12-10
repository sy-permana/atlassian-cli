use serde_json::{Value, json};

const PAGE_DOCS: &str = "https://developer.atlassian.com/cloud/confluence/rest/v2/api-group-page/";
const COMMENT_DOCS: &str = "https://developer.atlassian.com/cloud/confluence/rest/v2/api-group-comment/";
const SPACE_DOCS: &str = "https://developer.atlassian.com/cloud/confluence/rest/v2/api-group-space/";
const SEARCH_DOCS: &str = "https://developer.atlassian.com/cloud/confluence/rest/v1/api-group-search/";
const SPEC: &str = "https://dac-static.atlassian.com/cloud/confluence/openapi-v2.v3.json";

fn parameter(name: &str, kind: &str, required: bool, rules: &str) -> Value {
    json!({"name":name,"type":kind,"required":required,"rules":rules})
}
fn id(name: &str) -> Value {
    parameter(name, "string", true, "Canonical positive decimal signed-64-bit ID, without leading zeros; not a URL or key.")
}
fn body_parameters(parameters: &mut Vec<Value>) {
    parameters.extend([
        parameter("--representation", "enum", true, "storage or atlas_doc_format. No Markdown/HTML conversion; storage must already be Confluence storage XML. ADF must be a JSON doc with version 1 and a content array."),
        parameter("--body", "string", false, "Exactly one of --body or --body-file; nonblank native body. ADF is JSON encoded in this string."),
        parameter("--body-file", "path", false, "Explicit UTF-8 native-body file; mutually exclusive with --body. Read once before credentials/network; no stdin or shell evaluation."),
        parameter("--execute", "boolean", false, "Default false. Preview performs fresh reads only. True sends exactly one write, never retries; it does not grant user authorization."),
    ]);
}
fn pagination(parameters: &mut Vec<Value>) {
    parameters.extend([
        parameter("--cursor", "string", false, "Opaque nonblank cursor without controls, encoded as a query value. No response URL is followed."),
        json!({"name":"--limit","type":"integer","required":false,"default":25,"minimum":1,"maximum":250}),
    ]);
}
fn format() -> Value {
    json!({"name":"--body-format","type":"enum","required":false,"default":"storage","values":["storage","atlas_doc_format"],"rules":"Native provider body is retained without conversion."})
}
fn kind() -> Value {
    json!({"name":"--kind","type":"enum","required":true,"values":["footer","inline"]})
}

struct Definition {
    name: &'static str,
    description: &'static str,
    usage: &'static str,
    write: bool,
    parameters: Parameters,
    example: &'static [&'static str],
    semantics: &'static str,
    scopes: &'static [&'static str],
    source: &'static str,
}
impl Definition {
    fn summary(&self) -> Value {
        json!({"name":self.name,"description":self.description,"usage":self.usage,
            "effect":if self.write {"write"} else {"read"},"requires_execute":self.write})
    }
    fn description(&self) -> Value {
        let mut result = self.summary();
        result["parameters"] = json!(self.parameters.build());
        result["examples"] = json!([{"argv": self.example}]);
        result["semantics"] = json!(self.semantics);
        result["scopes"] = json!({"granular":self.scopes,"note":"Scopes describe provider requirements, not current-account permission. Confluence uses CONFLUENCE_SITE/CONFLUENCE_EMAIL/CONFLUENCE_API_TOKEN or confluence-credentials.env (configured with atl auth login --confluence), falling back to shared ATLASSIAN_* or credentials.env when unset; JIRA_* and BITBUCKET_* are ignored. No OAuth login is added. Additional preflight/readback scopes are included."});
        result["sources"] = json!([self.source, SPEC]);
        result["output"] = if self.write {
            json!({"data_shape":{"mode":"preview|execute","method":"POST|PUT","body":"exact native request JSON","before":"fresh preflight provider objects","write_attempted":"boolean","write_http_status":"integer|null","write_error":"safe code|null","after":"independent provider readback|null","verification_http_status":"integer|null","verification_error":"safe code|null","verified":"boolean"},"verification":"Success requires the documented write status, usable matching identity and requested fields on a single constructed readback. Known-ID PUTs are read once even after write failure; POSTs with unknown identities are never searched/retried. Storage comparison is exact; ADF is compared structurally as JSON. Server normalization may cause an unverified result; inspect observations instead of retrying."})
        } else {
            json!({"data_shape":"Native provider resource or results collection, preserving body, inline/thread metadata and JSON pagination links. One requested page only; links are never followed."})
        };
        result
    }
}

#[derive(Clone, Copy)]
enum Parameters {
    Search, PageGet, PageCreate, PageUpdate, SpaceList, SpaceGet,
    CommentList, CommentGet, CommentAdd, CommentReply, InlineCreate,
}
impl Parameters {
    fn build(self) -> Vec<Value> {
        let mut parameters = match self {
            Self::Search => vec![parameter("--cql", "string", true, "Full nonblank CQL without controls; include type=page to restrict to pages. User-specific CQL fields are not supported by this content-search endpoint.")],
            Self::PageGet => vec![id("page_id"), format()],
            Self::PageCreate => vec![id("--space-id"), parameter("--title", "string", true, "Nonblank title without control characters."), parameter("--parent-id", "string", false, "Canonical positive page ID in the same space; omitted uses the freshly read space homepage, if any. No root-level or move operation.")],
            Self::PageUpdate => vec![id("page_id"), parameter("--expect-version", "integer", true, "1..2147483646; must equal freshly read current version. Sends exactly version+1. No force/retry or draft restoration."), parameter("--title", "string", false, "Nonblank title without controls; omission preserves the freshly read title.")],
            Self::SpaceList => vec![parameter("--key", "string", false, "One exact space key, nonblank without controls, sent as v2 keys query value.")],
            Self::SpaceGet => vec![id("space_id")],
            Self::CommentList => vec![id("page_id"), kind(), parameter("--parent-id", "string", false, "Existing comment of the selected kind on this exact page. Omit for root comments; provide to list its immediate children. Not recursive."), format()],
            Self::CommentGet => vec![id("comment_id"), kind(), format()],
            Self::CommentAdd => vec![id("page_id")],
            Self::CommentReply => vec![id("page_id"), id("--parent-id"), kind()],
            Self::InlineCreate => vec![id("page_id"), parameter("--text-selection", "string", true, "Exact nonblank provider-rendered text; newline/tab allowed. Not an XML/ADF substring offset."), parameter("--match-count", "integer", true, "1..2147483647, explicit total occurrences on the rendered page. Never inferred by the CLI."), parameter("--match-index", "integer", true, "Zero-based selected occurrence; 0 <= index < match-count. Required even for a single match (count 1/index 0).")],
        };
        match self {
            Self::Search | Self::SpaceList | Self::CommentList => pagination(&mut parameters),
            Self::PageCreate | Self::PageUpdate | Self::CommentAdd | Self::CommentReply | Self::InlineCreate => body_parameters(&mut parameters),
            _ => {}
        }
        parameters
    }
}

static DEFINITIONS: &[Definition] = &[
    Definition { name:"confluence.page.search", description:"Search one CQL result page using the supported Confluence search API.", usage:"atl confluence page search --cql <CQL> [--cursor <CURSOR>] [--limit <N>]", write:false, parameters:Parameters::Search,
        example:&["atl","confluence","page","search","--cql","type=page AND space=DOCS","--limit","25"],
        semantics:"GET gateway /wiki/rest/api/search, not the removed v1 content search/read APIs. The v1 search API still documents OAuth scopes and the standard gateway route; no tenant-direct fallback is attempted. Query is passed unchanged and may return nonpages unless type=page is specified. One explicit cursor page; preserve provider metadata; no link following or automatic pagination.", scopes:&["read:content-details:confluence"], source:SEARCH_DOCS },
    Definition { name:"confluence.page.get", description:"Read one page with its native storage or ADF body.", usage:"atl confluence page get <PAGE_ID> [--body-format <FORMAT>]", write:false, parameters:Parameters::PageGet,
        example:&["atl","confluence","page","get","100","--body-format","atlas_doc_format"],
        semantics:"GET v2 /pages/{id}; returned immutable ID must match the request. Retains native body/version/space/parent/provider metadata without flattening or Markdown conversion.", scopes:&["read:page:confluence"], source:PAGE_DOCS },
    Definition { name:"confluence.page.create", description:"Preview or create one published page with explicit native body and space.", usage:"atl confluence page create --space-id <ID> --title <TITLE> --representation <FORMAT> (--body <NATIVE>|--body-file <FILE>) [--parent-id <ID>] [--execute]", write:true, parameters:Parameters::PageCreate,
        example:&["atl","confluence","page","create","--space-id","10","--title","Example","--representation","storage","--body","<p>Example</p>"],
        semantics:"Freshly GET the space and an explicitly requested parent; require same-space current parent. Omitted parent binds the freshly read homepage when present. POST /pages requires documented HTTP 200 (not 201), then a returned usable ID permits exactly one GET. Readback checks identity, title, body, status, space and parent. Published pages only; no live docs, drafts, owner changes, root-level placement or moves.", scopes:&["read:space:confluence","read:page:confluence","write:page:confluence"], source:PAGE_DOCS },
    Definition { name:"confluence.page.update", description:"Preview or update native page content after a fresh exact version check.", usage:"atl confluence page update <PAGE_ID> --expect-version <N> --representation <FORMAT> (--body <NATIVE>|--body-file <FILE>) [--title <TITLE>] [--execute]", write:true, parameters:Parameters::PageUpdate,
        example:&["atl","confluence","page","update","100","--expect-version","3","--representation","storage","--body","<p>Updated</p>"],
        semantics:"Fresh GET validates immutable ID and current published status/version. A stale expected version sends zero PUTs. PUT /pages/{id} includes ID/current status/title/body/version+1; omits spaceId/parentId/ownerId, preserving location/ownership. After any PUT attempt, independently GET once; require HTTP 200, matching write identity, title/body/version+1 and unchanged space/parent. No force/retry/noop optimization. Provider reconciliation can affect existing drafts; preflight is not atomic compare-and-swap.", scopes:&["read:page:confluence","write:page:confluence"], source:PAGE_DOCS },
    Definition { name:"confluence.space.list", description:"List one cursor page of visible spaces for page creation context.", usage:"atl confluence space list [--key <KEY>] [--cursor <CURSOR>] [--limit <N>]", write:false, parameters:Parameters::SpaceList,
        example:&["atl","confluence","space","list","--key","DOCS","--limit","25"],
        semantics:"GET v2 /spaces; one explicit cursor page with native metadata. Only visible spaces are returned. No spaces are created or modified.", scopes:&["read:space:confluence"], source:SPACE_DOCS },
    Definition { name:"confluence.space.get", description:"Read an exact space ID and its native creation context.", usage:"atl confluence space get <SPACE_ID>", write:false, parameters:Parameters::SpaceGet,
        example:&["atl","confluence","space","get","10"],
        semantics:"GET v2 /spaces/{id}; require matching immutable ID. Native homepage ID and other metadata are retained.", scopes:&["read:space:confluence"], source:SPACE_DOCS },
    Definition { name:"confluence.comment.list", description:"Read a page of root footer/inline comments or immediate replies.", usage:"atl confluence comment list <PAGE_ID> --kind <footer|inline> [--parent-id <ID>] [--body-format <FORMAT>] [--cursor <CURSOR>] [--limit <N>]", write:false, parameters:Parameters::CommentList,
        example:&["atl","confluence","comment","list","100","--kind","inline","--limit","25"],
        semantics:"Freshly resolve the page. Without parent, GET /pages/{id}/{footer-comments|inline-comments} (roots only). With parent, freshly GET the exact selected-kind current parent, require its pageId and no foreign container, then GET /{kind}-comments/{parent}/children (immediate children only). Preserve native metadata/inline markers/resolution and pagination. Never recurse or follow links.", scopes:&["read:page:confluence","read:comment:confluence"], source:COMMENT_DOCS },
    Definition { name:"confluence.comment.get", description:"Read one footer or inline comment with its native thread/anchor metadata.", usage:"atl confluence comment get <COMMENT_ID> --kind <footer|inline> [--body-format <FORMAT>]", write:false, parameters:Parameters::CommentGet,
        example:&["atl","confluence","comment","get","200","--kind","inline"],
        semantics:"GET /{footer-comments|inline-comments}/{id}?include-properties=true. Require exact immutable ID. Retain body, page/parent, inlineOriginalSelection, inlineMarkerRef and resolution metadata; no conversion or hidden comment updates.", scopes:&["read:comment:confluence"], source:COMMENT_DOCS },
    Definition { name:"confluence.comment.add", description:"Preview or publish a top-level page footer comment.", usage:"atl confluence comment add <PAGE_ID> --representation <FORMAT> (--body <NATIVE>|--body-file <FILE>) [--execute]", write:true, parameters:Parameters::CommentAdd,
        example:&["atl","confluence","comment","add","100","--representation","storage","--body","<p>Example comment</p>"],
        semantics:"Freshly read exact current page; POST /footer-comments with pageId and native body. Require HTTP 201 with usable comment ID, then one GET checking body, current status, page container and absence of parentCommentId. No update/delete endpoints.", scopes:&["read:page:confluence","read:comment:confluence","write:comment:confluence"], source:COMMENT_DOCS },
    Definition { name:"confluence.comment.reply", description:"Preview or reply to an exact footer or inline page comment.", usage:"atl confluence comment reply <PAGE_ID> --parent-id <ID> --kind <footer|inline> --representation <FORMAT> (--body <NATIVE>|--body-file <FILE>) [--execute]", write:true, parameters:Parameters::CommentReply,
        example:&["atl","confluence","comment","reply","100","--parent-id","200","--kind","inline","--representation","storage","--body","<p>Example reply</p>"],
        semantics:"Freshly GET exact current page and same-kind current parent; require its pageId matches, rejecting blogpost/attachment/custom containers. Both official v2 create models support parentCommentId; reply payload contains only parentCommentId/body, never pageId or inlineCommentProperties. POST selected comment endpoint; require HTTP 201/new ID and readback body/pageId/exact parentCommentId. Inline replies inherit the thread anchor; they do not create a new selection.", scopes:&["read:page:confluence","read:comment:confluence","write:comment:confluence"], source:COMMENT_DOCS },
    Definition { name:"confluence.comment.inline-create", description:"Preview or create a new inline thread at an explicit text occurrence.", usage:"atl confluence comment inline-create <PAGE_ID> --text-selection <TEXT> --match-count <N> --match-index <ZERO_BASED_N> --representation <FORMAT> (--body <NATIVE>|--body-file <FILE>) [--execute]", write:true, parameters:Parameters::InlineCreate,
        example:&["atl","confluence","comment","inline-create","100","--text-selection","Example text","--match-count","1","--match-index","0","--representation","storage","--body","<p>Example inline comment</p>"],
        semantics:"Freshly read the exact current page. POST /inline-comments with pageId/body/inlineCommentProperties (not inlineProperties): textSelection, explicit positive textSelectionMatchCount, explicit zero-based textSelectionMatchIndex strictly less than count. The caller supplies provider-rendered text/count/index; CLI does not count raw XML/ADF substrings or guess an occurrence. The provider resolves the selection; no atomic page-version guard is offered by this endpoint. HTTP 201/new ID then GET must match page/body/no parent and properties.inlineOriginalSelection, with a nonempty inlineMarkerRef. Readback cannot independently prove the visual occurrence position. Metadata is preserved; no resolve/update/delete APIs.", scopes:&["read:page:confluence","read:comment:confluence","write:comment:confluence"], source:COMMENT_DOCS },
];

pub fn catalog() -> Vec<Value> { DEFINITIONS.iter().map(Definition::summary).collect() }
pub fn describe(name: &str) -> Option<Value> {
    DEFINITIONS.iter().find(|definition| definition.name == name).map(Definition::description)
}
