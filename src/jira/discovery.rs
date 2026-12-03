use serde_json::{Value, json};

const TOOLS: &[(&str, &str, &str, bool)] = &[
    ("jira.issue.search", "Enhanced JQL search with explicit cursor pagination.", "atl jira issue search --jql <JQL> [--fields <CSV>] [--next-page-token <TOKEN>] [--max-results <N>]", false),
    ("jira.issue.create", "Preview or create an issue from an explicit JSON field object, preserving custom fields and ADF.", "atl jira issue create --fields-file <PATH> [--execute]", true),
    ("jira.issue.update", "Preview or set editable issue fields from JSON, with fresh identity and field readback.", "atl jira issue update <ISSUE> --fields-file <PATH> [--execute]", true),
    ("jira.issue.assign", "Preview or assign by account ID, explicitly unassign, or apply the project default.", "atl jira issue assign <ISSUE> (--account-id <ID> | --unassign | --default-assignee) [--execute]", true),
    ("jira.project.search", "Read one page of visible projects.", "atl jira project search [--query <TEXT>] [--start-at <N>] [--max-results <N>]", false),
    ("jira.project.get", "Read a project and its default assignee settings.", "atl jira project get <PROJECT>", false),
    ("jira.project.issue-types", "Read one page of create issue-type metadata for a project.", "atl jira project issue-types <PROJECT> [--start-at <N>] [--max-results <N>]", false),
    ("jira.project.create-fields", "Read one page of required/custom field metadata for issue creation.", "atl jira project create-fields <PROJECT> <ISSUE_TYPE> [--start-at <N>] [--max-results <N>]", false),
    ("jira.field.search", "Read one page of field identifiers, names and schemas.", "atl jira field search [--query <TEXT>] [--start-at <N>] [--max-results <N>]", false),
    ("jira.user.assignable", "Read one explicit range of assignable users for a project or issue.", "atl jira user assignable (--project <PROJECT> | --issue <ISSUE>) [--query <TEXT>] [--start-at <N>] [--max-results <N>]", false),
    ("jira.comment.list", "Read one issue comments page with pagination and original ADF.", "atl jira comment list <ISSUE> [--start-at <N>] [--max-results <N>]", false),
    ("jira.comment.get", "Read one root comment scoped to a freshly resolved issue.", "atl jira comment get <ISSUE> <COMMENT>", false),
    ("jira.comment.add", "Preview or add a root Jira comment from text or an unchanged ADF document.", "atl jira comment add <ISSUE> (--text <TEXT> | --text-file <PATH> | --document-file <PATH>) [--execute]", true),
    ("jira.comment.edit", "Preview or replace a root comment body, verifying identity, ADF and preserved visibility.", "atl jira comment edit <ISSUE> <COMMENT> (--text <TEXT> | --text-file <PATH> | --document-file <PATH>) [--execute]", true),
];

fn summary((name, description, usage, write): &(&str, &str, &str, bool)) -> Value {
    json!({"name":name,"description":description,"usage":usage,"effect":if *write {"write"} else {"read"},"requires_execute":write})
}

pub fn catalog() -> Vec<Value> { TOOLS.iter().map(summary).collect() }
fn parameter(name: &str, kind: &str, ty: &str, required: bool, rule: &str) -> Value {
    json!({"name":name,"kind":kind,"type":ty,"required":required,"rule":rule})
}
fn issue() -> Value { parameter("ISSUE", "positional", "string", true, "Nonempty issue ID/key, a single URL path segment, not . or ..; no slash, backslash or controls. Freshly resolved before updates/comments; later requests bind to immutable numeric ID.") }
fn pagination(parameters: &mut Vec<Value>) {
    parameters.push(json!({"name":"--start-at","kind":"option","type":"integer","required":false,"default":0,"rule":"0 through 4294967295; explicit offset, no automatic next-page requests."}));
    parameters.push(json!({"name":"--max-results","kind":"option","type":"integer","required":false,"default":50,"rule":"1 through 100; provider may cap the returned page."}));
}
fn text_parameters(parameters: &mut Vec<Value>) {
    parameters.extend([
        parameter("--text", "option", "string", false, "Exactly one content source. Required nonblank text; CR, LF and tab allowed, other controls rejected. Converted to ADF paragraphs, never interpreted as Markdown."),
        parameter("--text-file", "option", "path", false, "Explicit UTF-8 file, read exactly once before credentials/network. Mutually exclusive with --text and --document-file."),
        parameter("--document-file", "option", "path", false, "Explicit JSON ADF document with type=doc, version=1 and content array. Nodes/marks/media preserved unchanged; provider validates its full ADF schema. Mutually exclusive with text sources."),
    ]);
}

pub fn describe(name: &str) -> Option<Value> {
    let mut data = summary(TOOLS.iter().find(|(operation, ..)| *operation == name)?);
    let write = data["requires_execute"].as_bool().expect("static boolean");
    let mut parameters = Vec::new();
    let mut semantics = json!({"success_http_status":200,"automatic_pagination":false,"follows_response_urls":false,"preserves_provider_json":true});
    let (argv, shape, source) = match name {
        "jira.issue.search" => {
            parameters.extend([
                parameter("--jql", "option", "string", true, "Nonblank JQL with no controls. Query encoded; requires a bounded query supported by enhanced Jira search."),
                json!({"name":"--fields","kind":"option","type":"string","required":false,"default":"summary,status","rule":"CSV with no empty entries, replacing the default."}),
                parameter("--next-page-token", "option", "string", false, "Nonblank opaque token from the previous page; sent unchanged and query encoded. No implicit pagination."),
                json!({"name":"--max-results","kind":"option","type":"integer","required":false,"default":50,"rule":"1 through 100."}),
            ]);
            semantics["endpoint"] = json!("GET /rest/api/3/search/jql (not the removed legacy /search)");
            semantics["consistency"] = json!("Enhanced search can be eventually consistent. Use direct issue readback for writes; no search-based creation recovery.");
            (json!(["atl","jira","issue","search","--jql","project = TEST ORDER BY key","--next-page-token","synthetic-cursor"]), json!({"kind":"provider_enhanced_search_page","required_fields":{"issues":"array of issue objects with id/key","isLast":"boolean"},"preserved":"nextPageToken and all provider metadata/fields"}), "issue-search")
        }
        "jira.issue.create" | "jira.issue.update" => {
            let create = name == "jira.issue.create";
            if !create { parameters.push(issue()); }
            parameters.push(parameter("--fields-file", "option", "path", true, "Explicit JSON nonempty fields OBJECT, not {fields:...}; read/parsed once before credentials/network. Field IDs use ASCII letters/digits/underscore. Arbitrary project/custom set fields are retained. description must be null or ADF doc version 1. No status, transition(s), update, fields envelope, worklog, comment, issuelinks, timetracking or attachment; these require other APIs/representations. Assignee accepts null or exactly {accountId:...}, excluding -1 (use assign --default-assignee)."));
            semantics["set_field_verification"] = json!("Read requested fields only. Scalars/null compare exactly; object selectors compare every requested member, allowing server-added members; empty objects compare exactly; ordered arrays compare length/order and each element. ADF documents compare exactly, without lossy conversion. Provider-specific transformations not represented on GET remain exit 4, not inferred success. No update-operation arrays, add/remove actions, status or write-only side effects.");
            if create {
                semantics["input_required_fields"] = json!({"project":"Exactly {id:<ASCII decimal string>} or {key:<single segment>}; fresh project read binds request to project ID.","issuetype":"Exactly {id:<ASCII decimal string>}","summary":"Nonblank string","additional_required_fields":"Use paginated project create-fields metadata and provide project-required/custom fields in the same object."});
                semantics["endpoint"] = json!("POST /rest/api/3/issue; expected 201");
                semantics["preflight"] = json!("Fresh project read, normalizes project selector to immutable id. No create metadata auto-pagination; provider validates issue type and required fields.");
                (json!(["atl","jira","issue","create","--fields-file","synthetic-fields.json"]), json!({"kind":"write_observation","context":["issue id/key after recognized creation","before.project"],"request":"{fields:<file object, project bound to id>}"}), "issues")
            } else {
                semantics["endpoint"] = json!("PUT /rest/api/3/issue/{immutable-id}; expected 204");
                semantics["preflight"] = json!("Fresh requested-field snapshot and editmeta scoped to immutable issue ID. Every field must be present in GET and advertise the set operation. No status field; use issue transition. No atomic locking or race prevention claimed.");
                (json!(["atl","jira","issue","update","TEST-1","--fields-file","synthetic-update.json"]), json!({"kind":"write_observation","context":["requested_issue","issue.id/key","before: fresh issue"],"request":"{fields:<file object>}"}), "issues")
            }
        }
        "jira.issue.assign" => {
            parameters.push(issue());
            parameters.extend([
                parameter("--account-id", "option", "string", false, "Exactly one assignee selector. Nonblank account ID, no controls; literal -1 rejected in favor of --default-assignee."),
                parameter("--unassign", "flag", "boolean", false, "Explicitly send accountId:null, not an omitted property. Project must permit unassigned issues."),
                parameter("--default-assignee", "flag", "boolean", false, "Explicitly send accountId:-1 as a string. Fresh project assigneeType UNASSIGNED or PROJECT_LEAD and lead.accountId determine expected readback; missing/unsupported defaults fail before writing."),
            ]);
            semantics["endpoint"] = json!("PUT /rest/api/3/issue/{immutable-id}/assignee; expected 204");
            semantics["preflight"] = json!("Fresh assignee/project snapshot. Default selection additionally reads project settings. Defaults can race; observed current lead/default is not an atomic lock.");
            (json!(["atl","jira","issue","assign","TEST-1","--unassign"]), json!({"kind":"write_observation","context":["requested_issue","issue.id/key","expected_account_id: string|null","default_project: object|null"],"request":"{accountId:string|null}"}), "issues")
        }
        "jira.project.get" => {
            parameters.push(parameter("PROJECT", "positional", "string", true, "Project ID/key, single segment; not . or .., no slash, backslash or controls."));
            (json!(["atl","jira","project","get","TEST"]), json!({"kind":"provider_project","required_fields":{"id":"numeric string","key":"string"}}), "projects")
        }
        "jira.project.search" | "jira.field.search" => {
            parameters.push(parameter("--query", "option", "string", false, "Optional nonblank search text with no controls; provider filtering, not local fuzzy matching."));
            pagination(&mut parameters);
            let product = if name == "jira.project.search" { "project" } else { "field" };
            (json!(["atl","jira",product,"search","--query","Example","--start-at","0"]), json!({"kind":"provider_page","required_fields":{"values":"array","startAt":"integer","maxResults":"integer","total":"integer"},"preserves_pagination":true}), if product == "project" { "projects" } else { "issue-fields" })
        }
        "jira.project.issue-types" | "jira.project.create-fields" => {
            parameters.push(parameter("PROJECT", "positional", "string", true, "Project ID/key, single segment; no slash, backslash, controls, . or ..."));
            let types = name == "jira.project.issue-types";
            if !types { parameters.push(parameter("ISSUE_TYPE", "positional", "string", true, "Nonempty ASCII decimal issue-type ID.")); }
            pagination(&mut parameters);
            semantics["endpoint"] = json!(if types { "GET /rest/api/3/issue/createmeta/{project}/issuetypes" } else { "GET /rest/api/3/issue/createmeta/{project}/issuetypes/{issueTypeId}" });
            semantics["pagination"] = json!("Modern paginated create metadata, not the removed legacy createmeta route. Request each offset explicitly; required fields may continue on later pages.");
            let argv = if types { json!(["atl","jira","project","issue-types","TEST"]) } else { json!(["atl","jira","project","create-fields","TEST","10001"]) };
            (argv, json!({"kind":"provider_create_metadata_page","array_member":if types {"issueTypes"} else {"fields"},"required_fields":{"startAt":"integer","maxResults":"integer","total":"integer"},"preserved":"schemas, required, operations, allowedValues, defaults, pagination"}), "issues")
        }
        "jira.user.assignable" => {
            parameters.extend([
                parameter("--project", "option", "string", false, "Exactly one context: project ID/key (single segment)."),
                parameter("--issue", "option", "string", false, "Exactly one context: issue ID/key; freshly resolved and sent as immutable issueId."),
                parameter("--query", "option", "string", false, "Optional nonblank query without controls; privacy settings can hide email addresses."),
            ]);
            pagination(&mut parameters);
            semantics["endpoint"] = json!("GET /rest/api/3/user/assignable/search");
            semantics["pagination"] = json!("Provider returns an array, not total/next. A short or empty result is not evidence that all candidates were scanned; advance start-at explicitly. Provider limits its scanned user range.");
            (json!(["atl","jira","user","assignable","--project","TEST","--query","Example"]), json!({"kind":"provider_user_array","required_fields":{"accountId":"string for each entry"},"preserves_provider_fields":true}), "user-search")
        }
        "jira.comment.list" | "jira.comment.get" | "jira.comment.add" | "jira.comment.edit" => {
            parameters.push(issue());
            if matches!(name, "jira.comment.get" | "jira.comment.edit") { parameters.push(parameter("COMMENT", "positional", "string", true, "Nonempty ASCII decimal comment ID. Must match returned ID and issue ownership in self URL.")); }
            if name == "jira.comment.list" { pagination(&mut parameters); }
            if write { text_parameters(&mut parameters); }
            semantics["identity"] = json!("Fresh issue read, all comment calls scoped to immutable issue ID. Returned numeric comment ID/self path must match issue/comment identity and approved site/API origin. No returned URL is followed. Non-null parent/parentId is rejected; no Jira threaded replies.");
            semantics["ADF"] = json!("Original ADF preserved. Explicit document files are never converted to plain text. Jira comment visibility is not JSM public/internal state; no public/internal toggle is provided.");
            let (argv, shape) = match name {
                "jira.comment.list" => (json!(["atl","jira","comment","list","TEST-1","--start-at","0"]), json!({"kind":"provider_comment_page","required_fields":{"comments":"array of root ADF comments","startAt":"integer","maxResults":"integer","total":"integer"},"preserves_pagination":true})),
                "jira.comment.get" => (json!(["atl","jira","comment","get","TEST-1","20001"]), json!({"kind":"provider_comment","required_fields":{"id":"matching numeric string","self":"owned issue/comment URL","body":"ADF document"}})),
                "jira.comment.add" => {
                    semantics["endpoint"] = json!("POST /rest/api/3/issue/{immutable-id}/comment; expected 201");
                    (json!(["atl","jira","comment","add","TEST-1","--text","Synthetic comment"]), json!({"kind":"write_observation","context":["requested_issue","issue.id/key","comment_id after recognized creation"],"request":"{body:ADF}"}))
                }
                _ => {
                    semantics["endpoint"] = json!("PUT /rest/api/3/issue/{immutable-id}/comment/{comment}; expected 200");
                    semantics["preflight"] = json!("Fresh issue and owned root comment. Replaces body and explicitly carries forward any existing visibility restriction; readback compares original visibility and exact requested ADF. Snapshot is not an atomic lock.");
                    (json!(["atl","jira","comment","edit","TEST-1","20001","--document-file","synthetic-comment.json"]), json!({"kind":"write_observation","context":["requested_issue","issue.id/key","comment_id","before: owned comment"],"request":"{body:ADF,visibility:<fresh restriction if present>}"}))
                }
            };
            (argv, shape, "issue-comments")
        }
        _ => unreachable!("catalog names covered"),
    };
    data["parameters"] = json!(parameters);
    data["output"] = json!({"data_shape":shape});
    if write {
        data["parameters"].as_array_mut().expect("parameters array").push(json!({"name":"--execute","kind":"flag","type":"boolean","required":false,"default":false,"rule":"One write after fresh preflight, then readback; not user authorization."}));
        semantics["default_mode"] = json!("preview");
        semantics["atomic_compare_and_swap"] = json!(false);
        semantics["execution"] = json!("At most one write; no retry/rollback. Known IDs always get exactly one constructed readback, including after HTTP/transport failure. Creations read back exactly once only after the documented success status and usable identity; unknown identities exit 4 without searching or retrying. A successful observed state after an uncertain write is NOT verified.");
        semantics["success"] = json!("Documented write status AND valid response identity where returned AND matching requested fields/content on a successful readback. Otherwise exit 4, retaining both observations.");
        data["output"]["data_shape"]["observation_fields"] = json!({"mode":"preview|execute","method":"POST|PUT","site":"string","body":"exact request object","before":"fresh snapshot|null","write_attempted":"boolean","write_http_status":"integer|null","write_error":"http_error|timeout|connection|request|invalid_response|unexpected_status|null","after":"readback object|null","verification_http_status":"integer|null","verification_error":"http_error|transport_error|invalid_response|content_mismatch|unknown_identity|null","verified":"boolean; always false in preview"});
    }
    data["semantics"] = semantics;
    data["examples"] = json!([{"note":"Synthetic arguments; file examples below must be saved explicitly before invocation. Not live-write evidence.","argv":argv}]);
    if matches!(name, "jira.issue.create" | "jira.issue.update") {
        data["input_examples"] = if name == "jira.issue.create" {
            json!({"synthetic-fields.json":{"project":{"key":"TEST"},"issuetype":{"id":"10001"},"summary":"Synthetic task","customfield_10000":"Example","description":{"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"Example"}]}]}}})
        } else { json!({"synthetic-update.json":{"summary":"Updated synthetic task","labels":["example"]}}) };
    }
    if name == "jira.comment.edit" { data["input_examples"] = json!({"synthetic-comment.json":{"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"Synthetic rich comment","marks":[{"type":"strong"}]}]}]}}); }
    data["scopes"] = json!({"classic_oauth":if write {vec!["read:jira-work","write:jira-work"]} else if name == "jira.user.assignable" {vec!["read:jira-user"]} else {vec!["read:jira-work"]},"policy":"Scopes describe provider APIs, not account permission or authorization; do not broaden credentials to bypass denial. Assignable issue context also reads the issue (read:jira-work)."});
    data["documentation_urls"] = json!([format!("https://developer.atlassian.com/cloud/jira/platform/rest/v3/api-group-{source}/"),"https://github.com/sooperset/mcp-atlassian/tree/main/src/mcp_atlassian/jira"]);
    Some(data)
}
