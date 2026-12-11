use serde_json::{Value, json};

struct Tool { name: &'static str, description: &'static str, usage: &'static str, write: bool }
const TOOLS: &[Tool] = &[
    Tool { name:"bitbucket.repo.list", description:"Read one repository page in a workspace.", usage:"atl bitbucket repo list <WORKSPACE> [--page <PAGE>] [--pagelen <PAGELEN>]", write:false },
    Tool { name:"bitbucket.repo.get", description:"Read repository context, preserving provider JSON.", usage:"atl bitbucket repo get <WORKSPACE> <REPO>", write:false },
    Tool { name:"bitbucket.branch.list", description:"Read one branch page in a repository.", usage:"atl bitbucket branch list <WORKSPACE> <REPO> [--page <PAGE>] [--pagelen <PAGELEN>]", write:false },
    Tool { name:"bitbucket.branch.get", description:"Read one branch, including its target commit.", usage:"atl bitbucket branch get <WORKSPACE> <REPO> <BRANCH>", write:false },
    Tool { name:"bitbucket.pr.list", description:"Read one PR page with optional explicit states.", usage:"atl bitbucket pr list <WORKSPACE> <REPO> [--state <STATE>] [--page <PAGE>] [--pagelen <PAGELEN>]", write:false },
    Tool { name:"bitbucket.pr.diff", description:"Read a topic diff from freshly resolved immutable PR commit hashes, without following the PR diff redirect.", usage:"atl bitbucket pr diff <WORKSPACE> <REPO> <PR_ID>", write:false },
    Tool { name:"bitbucket.pr.update", description:"Preview selected title, description, reviewer-set or draft changes on an OPEN PR; execute once and independently verify.", usage:"atl bitbucket pr update <WORKSPACE> <REPO> <PR_ID> [--title <TITLE>] [--description <TEXT> | --description-file <PATH>] [--reviewer <UUID> | --clear-reviewers] [--draft <true|false>] [--execute]", write:true },
    Tool { name:"bitbucket.pr.comment.get", description:"Read one PR comment with parent, inline and thread metadata intact.", usage:"atl bitbucket pr comment get <WORKSPACE> <REPO> <PR_ID> <COMMENT_ID>", write:false },
    Tool { name:"bitbucket.pr.comment.add", description:"Preview a new top-level or inline PR comment; execute once and verify only its returned immutable ID.", usage:"atl bitbucket pr comment add <WORKSPACE> <REPO> <PR_ID> (--content <TEXT> | --content-file <PATH>) [--path <FILE> (--to <LINE> | --from <LINE>)] [--execute]", write:true },
    Tool { name:"bitbucket.pr.comment.edit", description:"Preview a content-only edit to a live PR comment; preserve parent, inline anchor and thread metadata.", usage:"atl bitbucket pr comment edit <WORKSPACE> <REPO> <PR_ID> <COMMENT_ID> (--content <TEXT> | --content-file <PATH>) [--execute]", write:true },
    Tool { name:"bitbucket.pipeline.list", description:"Read one page of repository pipeline statuses; never trigger builds.", usage:"atl bitbucket pipeline list <WORKSPACE> <REPO> [--page <PAGE>] [--pagelen <PAGELEN>]", write:false },
    Tool { name:"bitbucket.pipeline.get", description:"Read one pipeline's provider status and metadata.", usage:"atl bitbucket pipeline get <WORKSPACE> <REPO> <PIPELINE_UUID>", write:false },
    Tool { name:"bitbucket.pipeline.steps", description:"Read one page of pipeline steps and their statuses.", usage:"atl bitbucket pipeline steps <WORKSPACE> <REPO> <PIPELINE_UUID> [--page <PAGE>] [--pagelen <PAGELEN>]", write:false },
    Tool { name:"bitbucket.pipeline.log", description:"Read UTF-8 step log text directly from the API, optionally by explicit byte range; storage redirects fail and are never followed.", usage:"atl bitbucket pipeline log <WORKSPACE> <REPO> <PIPELINE_UUID> <STEP_UUID> [--range <BYTES>]", write:false },
];
fn summary(tool: &Tool) -> Value {
    json!({"name":tool.name,"description":tool.description,"usage":tool.usage,"effect":if tool.write {"write"} else {"read"},"requires_execute":tool.write})
}
pub fn catalog() -> Vec<Value> { TOOLS.iter().map(summary).collect() }
fn parameter(name: &str, kind: &str, typ: &str, required: bool, rule: &str) -> Value {
    json!({"name":name,"kind":kind,"type":typ,"required":required,"rule":rule})
}
pub fn describe(name: &str) -> Option<Value> {
    let tool = TOOLS.iter().find(|tool| tool.name == name)?;
    let mut data = summary(tool);
    let mut params = vec![parameter("WORKSPACE", "positional", "string", true, "Nonblank single path segment; not . or ..; no slash, backslash or control characters. URL-encoded, never a URL.")];
    if name != "bitbucket.repo.list" { params.push(parameter("REPO", "positional", "string", true, "Same segment rules as WORKSPACE; repository slug or UUID.")); }
    let paged = name.ends_with(".list") || name == "bitbucket.pipeline.steps";
    if paged {
        params.push(json!({"name":"--page","kind":"option","type":"integer","required":false,"default":1,"rule":"Positive u32 page number; exactly one requested page."}));
        params.push(json!({"name":"--pagelen","kind":"option","type":"integer","required":false,"default":100,"rule":"1 through 100 inclusive."}));
    }
    if name.starts_with("bitbucket.pr.") && name != "bitbucket.pr.list" {
        params.push(parameter("PR_ID", "positional", "integer", true, "Positive u64 immutable pull request ID."));
    }
    if matches!(name, "bitbucket.pr.comment.get" | "bitbucket.pr.comment.edit") {
        params.push(parameter("COMMENT_ID", "positional", "integer", true, "Positive u64 immutable comment ID in this PR; never a PR ID."));
    }
    if name == "bitbucket.branch.get" { params.push(parameter("BRANCH", "positional", "string", true, "Nonblank branch name; slash allowed and URL-encoded once; no backslash or control characters; not the dot or double-dot segment.")); }
    if name.starts_with("bitbucket.pipeline.") && name != "bitbucket.pipeline.list" {
        params.push(parameter("PIPELINE_UUID", "positional", "string", true, "UUID, with or without braces; normalized to a braced UUID path segment."));
    }
    if name == "bitbucket.pipeline.log" {
        params.push(parameter("STEP_UUID", "positional", "string", true, "UUID, with or without braces; normalized to a braced UUID path segment."));
        params.push(parameter("--range", "option", "string", false, "Single HTTP byte range: bytes=START-END, bytes=START-, or bytes=-SUFFIX_LENGTH. Decimal u64 bounds, END >= START, positive suffix length; no spaces or multiple ranges. Omitted: full log, no silent truncation."));
    }
    if name == "bitbucket.pr.list" {
        params.push(parameter("--state", "repeatable option", "string", false, "OPEN, MERGED, DECLINED or SUPERSEDED. Each repetition is a separate state query parameter. Omitted: provider default OPEN."));
    }
    if name == "bitbucket.pr.update" {
        params.extend([
            parameter("--title", "option", "string", false, "Nonblank single-line title; no control characters. Omitted: unchanged."),
            parameter("--description", "option", "string", false, "Markdown; empty string explicitly clears description. Exclusive with --description-file. CR/LF/tab allowed; other controls rejected."),
            parameter("--description-file", "option", "path", false, "Explicit UTF-8 file, loaded once before credentials/network. Same text rules; not stdin; exclusive with --description."),
            parameter("--reviewer", "repeatable option", "UUID", false, "Replace the entire reviewer set, not append. Repeat unique UUIDs (braced/unbraced accepted); exclusive with --clear-reviewers."),
            json!({"name":"--clear-reviewers","kind":"flag","type":"boolean","required":false,"default":false,"rule":"Send reviewers: []; exclusive with --reviewer. Omission leaves reviewers unchanged."}),
            parameter("--draft", "option", "boolean", false, "Requires explicit true or false. Omission leaves draft unchanged."),
        ]);
    }
    if matches!(name, "bitbucket.pr.comment.add" | "bitbucket.pr.comment.edit") {
        params.extend([
            parameter("--content", "option", "string", false, "Exactly one of --content/--content-file required. Nonblank Markdown; CR/LF/tab allowed, other controls rejected."),
            parameter("--content-file", "option", "path", false, "Explicit UTF-8 file loaded once before credentials/network; not stdin. Same required content rules; exclusive with --content."),
        ]);
    }
    if name == "bitbucket.pr.comment.add" {
        params.extend([
            parameter("--path", "option", "string", false, "Repository-relative file path; sends inline.path. Requires exactly one of --to or --from. Nonblank; no leading or trailing whitespace, leading slash or ./, backslash or control characters. Omitted: top-level comment, no inline field sent."),
            parameter("--to", "option", "integer", false, "Positive line number in the new version of the file; sends inline.to. Requires --path; exclusive with --from."),
            parameter("--from", "option", "integer", false, "Positive line number in the old version of the file, for removed lines; sends inline.from. Requires --path; exclusive with --to."),
        ]);
    }
    if tool.write { params.push(json!({"name":"--execute","kind":"flag","type":"boolean","required":false,"default":false,"rule":"Preview otherwise. Sends at most one write after fresh preflight. Does not grant user authorization."})); }
    data["parameters"] = json!(params);
    data["output"] = json!({"data_shape":if tool.write {
        json!({"mode":"preview|execute","method":"POST|PUT","workspace":"string","repo":"string","pr_id":"integer","comment_id":"integer|null","body":"exact selected fields","before":"fresh PR or PR+comment","write_attempted":"boolean","write_http_status":"integer|null","write_error":"safe code|null","resource":"write response|null","after":"provider resource|null","verification_http_status":"integer|null","verification_error":"safe code|null","verified":"boolean"})
    } else if matches!(name, "bitbucket.pr.diff" | "bitbucket.pipeline.log") {
        json!({"text":"UTF-8 text preserving newlines and controls as JSON escapes","context":"requested resource identifiers; diff includes source_commit, destination_commit and topic:true"})
    } else { json!({"provider_json":true,"pagination_metadata_preserved":paged,"all_fields_preserved":true}) }});
    data["semantics"] = json!({"success_http_status":200,"response_links_followed":false,"automatic_pagination":false,"one_page":paged});
    if tool.write {
        data["semantics"]["write_success_http_status"] = json!(if name.ends_with(".add") {201} else {200});
        data["semantics"]["preview"] = json!("Fresh read-only preflight on every invocation, including execute; not atomic compare-and-swap. Preview never writes.");
        data["semantics"]["readback"] = json!(if name.ends_with(".add") {
            "Exactly one constructed GET only after documented HTTP 201 with usable positive created ID. Unknown ID: exit 4 without search/retry. Verify raw content, nondeleted state and absence of parent. Without --path the inline anchor must be absent; with --path the returned inline.path and the sent inline.to or inline.from must match (other provider inline fields are allowed)."
        } else { "Exactly one independently constructed known-ID GET after every PUT, including HTTP/timeout/disconnect errors. Success requires HTTP 200 write response with matching immutable ID AND requested fields on readback. An uncertain write stays exit 4 even if desired state is observed." });
        if name == "bitbucket.pr.update" {
            data["semantics"]["preconditions"] = json!("Fresh matching PR identity and state OPEN. At least one editable field must be selected. Only selected fields are sent. Reviewer UUID sets must match exactly on readback; other provider-added fields are allowed.");
        } else if name.ends_with(".edit") {
            data["semantics"]["preconditions"] = json!("Fresh matching PR and comment identities; deleted:false required. PUT sends content.raw only. Readback must retain parent, inline, resolution and pending metadata from fresh preflight.");
        } else { data["semantics"]["preconditions"] = json!("Fresh matching PR identity. New top-level comment, or a new inline comment when --path is given (single line, --to or --from; no ranges). Replies use bitbucket.pr.reply and retain their existing post_* outcome."); }
    }
    if name == "bitbucket.pr.diff" {
        data["semantics"]["diff"] = json!("Fresh PR GET resolves hex source/destination commit hashes; GET repository /diff/{source}..{destination}?topic=true. Provider spec direction is opposite git diff. Topic diff compares source against source/destination merge base. No PR /diff redirect, links or Location followed. Non-UTF-8 response is invalid_response.");
    }
    if name == "bitbucket.pipeline.log" {
        data["semantics"]["log"] = json!("One authenticated GET to the documented API step /log endpoint. Requires HTTP 200, or 206 only when --range was requested (Content-Range required). Returns UTF-8 text, http_status, content_range and requested range so partial results are explicit. If the provider ignores Range and returns 200, output is the full log. No silent tail/truncation. Provider also documents HTTP 307 to storage: return redacted http_error with status 307, without following or exposing Location/signed URLs. Logs served only by redirect cannot be fetched by this CLI. No invented logs, build triggers or stops.");
        data["output"]["data_shape"]["http_status"] = json!("200|206");
        data["output"]["data_shape"]["content_range"] = json!("provider Content-Range string|null");
        data["output"]["data_shape"]["range"] = json!("requested single byte range|null");
    }
    let pipeline = name.starts_with("bitbucket.pipeline.");
    let repository = name.starts_with("bitbucket.repo.") || name.starts_with("bitbucket.branch.") || name == "bitbucket.pr.diff";
    let mut scopes = vec![if pipeline {"read:pipeline:bitbucket"} else if repository {"read:repository:bitbucket"} else {"read:pullrequest:bitbucket"}];
    if name == "bitbucket.pr.diff" { scopes.push("read:pullrequest:bitbucket"); }
    if name == "bitbucket.pr.update" { scopes.push("write:pullrequest:bitbucket"); }
    data["scopes"] = json!({"api_token":scopes,
        "oauth2_connect":if pipeline { vec!["pipeline"] } else if name == "bitbucket.pr.diff" {vec!["pullrequest","repository"]}
            else if repository {vec!["repository"]} else if name == "bitbucket.pr.update" {vec!["pullrequest:write"]} else {vec!["pullrequest"]},
        "note":"Scopes reflect official endpoint documentation, not resource permissions or authorization to write. The provider documents read:pullrequest:bitbucket even for comment POST/PUT; these operations still mutate content and require user authorization."});
    data["sources"] = json!([if pipeline {"https://developer.atlassian.com/cloud/bitbucket/rest/api-group-pipelines/"} else if name.starts_with("bitbucket.branch.") {"https://developer.atlassian.com/cloud/bitbucket/rest/api-group-refs/"} else if name.starts_with("bitbucket.repo.") {"https://developer.atlassian.com/cloud/bitbucket/rest/api-group-repositories/"} else {"https://developer.atlassian.com/cloud/bitbucket/rest/api-group-pullrequests/"}, "https://developer.atlassian.com/cloud/bitbucket/rest/intro/#pagination"]);
    if name == "bitbucket.pr.diff" { data["sources"].as_array_mut().expect("sources").push(json!("https://developer.atlassian.com/cloud/bitbucket/rest/api-group-commits/#api-repositories-workspace-repo-slug-diff-spec-get")); }
    let parts: Vec<_> = name.split('.').collect();
    let mut argv = vec!["atl", "bitbucket"];
    argv.extend(parts.iter().skip(1).copied());
    argv.push("example-workspace");
    if name != "bitbucket.repo.list" { argv.push("example-repo"); }
    if name.starts_with("bitbucket.pr.") && name != "bitbucket.pr.list" { argv.push("7"); }
    if matches!(name, "bitbucket.pr.comment.get" | "bitbucket.pr.comment.edit") { argv.push("11"); }
    if name == "bitbucket.branch.get" { argv.push("feature/example"); }
    if pipeline && name != "bitbucket.pipeline.list" { argv.push("11111111-1111-4111-8111-111111111111"); }
    if name == "bitbucket.pipeline.log" { argv.push("22222222-2222-4222-8222-222222222222"); }
    if name == "bitbucket.pr.update" { argv.extend(["--title", "Example revised title", "--draft", "false"]); }
    if matches!(name, "bitbucket.pr.comment.add" | "bitbucket.pr.comment.edit") { argv.extend(["--content", "Example comment"]); }
    if paged { argv.extend(["--page", "1", "--pagelen", "20"]); }
    let note = "Synthetic input only; not live verification evidence. Writes preview by default.";
    let mut examples = vec![json!({"note":note,"argv":argv.clone()})];
    if name == "bitbucket.pr.comment.add" {
        argv.extend(["--path", "src/example.rs", "--to", "12"]);
        examples.push(json!({"note":format!("{note} Inline comment on line 12 of the new file."),"argv":argv}));
    }
    data["examples"] = json!(examples);
    Some(data)
}
