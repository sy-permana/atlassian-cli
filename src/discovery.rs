use serde::Serialize;
use serde_json::{Value, json};
use crate::config::Product;

#[derive(Clone, Copy)]
enum Kind { Get, Transitions, Transition, PrGet, PrComments, PrCreate, PrReply }

#[derive(Serialize)]
struct Tool {
    name: &'static str,
    description: &'static str,
    usage: &'static str,
    effect: &'static str,
    requires_execute: bool,
    #[serde(skip)]
    kind: Kind,
}

const TOOLS: [Tool; 7] = [
    Tool {
        name: "jira.issue.get",
        description: "Read one Jira issue with selected fields, preserving provider JSON.",
        usage: "atl jira issue get <ISSUE> [--fields <CSV>]",
        effect: "read", requires_execute: false, kind: Kind::Get,
    },
    Tool {
        name: "jira.issue.transitions",
        description: "List current Jira transition metadata, including field requirements.",
        usage: "atl jira issue transitions <ISSUE>",
        effect: "read", requires_execute: false, kind: Kind::Transitions,
    },
    Tool {
        name: "jira.issue.transition",
        description: "Preview a status change by default; --execute performs one guarded write and readback. Only available, fieldless, screenless transitions are supported. This is not an atomic compare-and-swap.",
        usage: "atl jira issue transition <ISSUE> --transition-id <ID> --expect-status-id <ID> --to-status-id <ID> [--execute]",
        effect: "write", requires_execute: true, kind: Kind::Transition,
    },
    Tool {
        name: "bitbucket.pr.get",
        description: "Read a full Bitbucket Cloud pull request, including description, branches, author and reviewers.",
        usage: "atl bitbucket pr get <WORKSPACE> <REPO> <PR_ID>",
        effect: "read", requires_execute: false, kind: Kind::PrGet,
    },
    Tool {
        name: "bitbucket.pr.comments",
        description: "Read one page of PR comments, including inline comments, replies and deleted entries; preserve pagination metadata.",
        usage: "atl bitbucket pr comments <WORKSPACE> <REPO> <PR_ID> [--page <PAGE>] [--pagelen <PAGELEN>]",
        effect: "read", requires_execute: false, kind: Kind::PrComments,
    },
    Tool {
        name: "bitbucket.pr.create",
        description: "Preview a same-repository PR after fresh branch checks; --execute creates once and verifies the returned ID.",
        usage: "atl bitbucket pr create <WORKSPACE> <REPO> --source <SOURCE> --destination <DESTINATION> --title <TITLE> [--description <TEXT> | --description-file <PATH>] [--reviewer <UUID>] [--draft] [--close-source-branch] [--execute]",
        effect: "write", requires_execute: true, kind: Kind::PrCreate,
    },
    Tool {
        name: "bitbucket.pr.reply",
        description: "Preview a reply to a nondeleted PR comment; --execute publishes once and verifies parent and content.",
        usage: "atl bitbucket pr reply <WORKSPACE> <REPO> <PR_ID> --parent-id <ID> (--content <TEXT> | --content-file <PATH>) [--execute]",
        effect: "write", requires_execute: true, kind: Kind::PrReply,
    },
];

pub fn catalog() -> Value {
    let mut tools: Vec<Value> = TOOLS.iter()
        .map(|tool| serde_json::to_value(tool).expect("static tool metadata is serializable")).collect();
    tools.extend(crate::jira::discovery::catalog());
    tools.extend(crate::bitbucket::discovery::catalog());
    tools.extend(crate::confluence::discovery::catalog());
    json!({"tools":tools,"describe_usage":"atl tools describe <OPERATION>"})
}

pub fn describe(name: &str) -> Option<Value> {
    let tool = match TOOLS.iter().find(|tool| tool.name == name) {
        Some(tool) => tool,
        None => {
            let mut data = crate::jira::discovery::describe(name)
                .or_else(|| crate::bitbucket::discovery::describe(name))
                .or_else(|| crate::confluence::discovery::describe(name))?;
            let product = if name.starts_with("bitbucket.") {
                Product::Bitbucket
            } else if name.starts_with("confluence.") {
                Product::Confluence
            } else {
                Product::Jira
            };
            common(&mut data, product);
            return Some(data);
        }
    };
    let mut data = serde_json::to_value(tool).expect("static tool metadata is serializable");
    let bitbucket = matches!(tool.kind, Kind::PrGet | Kind::PrComments | Kind::PrCreate | Kind::PrReply);
    common(&mut data, if bitbucket { Product::Bitbucket } else { Product::Jira });
    let mut parameters = Vec::new();
    if !bitbucket {
        parameters.push(json!({
            "name":"ISSUE","kind":"positional","type":"string","required":true,
            "rule":"Nonempty single path segment, not . or ..; no slash, backslash, or control characters. Encoded as a URL path segment; accepts an issue ID or key, not a browse URL."
        }));
    }
    match tool.kind {
        Kind::Get => {
            parameters.push(json!({"name":"--fields","kind":"option","type":"string","required":false,"default":"summary,status","rule":"Comma-separated field names with no empty entries; replaces the default and is query-encoded."}));
            data["output"]["data_shape"] = json!({"kind":"provider_issue","required_fields":{"id":"string","key":"string"},"preserves_provider_fields":true,"optional_fields_may_be_null":true});
            data["semantics"] = json!({"success_http_status":200,"update_history":false,"canonical_key":"The returned key may differ from ISSUE if Jira resolves a moved key."});
            data["examples"] = json!([{
                "note":"Synthetic example, not live verification evidence.",
                "argv":["atl","jira","issue","get","TEST-1","--fields","summary,status"],
                "exit_code":0,
                "output":{"ok":true,"command":tool.name,"data":{"id":"10001","key":"TEST-1","fields":{"summary":"Example task","status":{"id":"10","name":"Open"}}},"error":null}
            }]);
        }
        Kind::Transitions => {
            data["output"]["data_shape"] = json!({"kind":"provider_transitions","required_fields":{"transitions":"array"},"preserves_provider_fields":true});
            data["semantics"] = json!({"success_http_status":200,"expand":"transitions.fields","empty_array_is_success":true,"unsupported_transitions":"Returned unchanged, including screens and field metadata; visibility is not permission to execute."});
            data["examples"] = json!([{
                "note":"Synthetic example; available IDs vary by issue and workflow.",
                "argv":["atl","jira","issue","transitions","TEST-1"],"exit_code":0,
                "output":{"ok":true,"command":tool.name,"data":{"transitions":[{"id":"20","name":"Complete","to":{"id":"30","name":"Done"},"isAvailable":true,"hasScreen":false,"fields":{}}]},"error":null}
            }]);
        }
        Kind::Transition => {
            parameters.extend([
                json!({"name":"--transition-id","kind":"option","type":"string","required":true,"rule":"Nonempty ASCII decimal transition ID."}),
                json!({"name":"--expect-status-id","kind":"option","type":"string","required":true,"rule":"Nonempty ASCII decimal current status ID; must differ from --to-status-id."}),
                json!({"name":"--to-status-id","kind":"option","type":"string","required":true,"rule":"Nonempty ASCII decimal destination status ID."}),
                json!({"name":"--execute","kind":"flag","type":"boolean","required":false,"default":false}),
            ]);
            data["output"]["data_shape"] = json!({"kind":"transition_outcome","fields":{
                "mode":"preview | noop | execute","site":"string","requested_issue":"string",
                "issue":"{id: string, key: string, url: string}","before":"{id: string, name: string}",
                "transition":"{id: string, name: string, to: {id: string, name: string}} | null",
                "body":"{transition: {id: string}} | null","post_attempted":"boolean",
                "post_http_status":"integer | null","post_error":"http_error | timeout | connection | request | null",
                "after":"{id: string, name: string} | null","verification_http_status":"integer | null",
                "verification_error":"http_error | transport_error | invalid_response | status_mismatch | null","verified":"boolean"
            }});
            data["semantics"] = json!({
                "default_mode":"preview","atomic_compare_and_swap":false,
                "authorization":"--execute is an accident-prevention flag, not authorization. The calling agent must obtain action-specific user approval and honor organizational restrictions.",
                "preflight":"Every invocation freshly reads fields=status, binds later requests to the immutable issue ID, and checks the selected transition. A previous preview is not authoritative.",
                "noop":{"when":"Current status ID equals --to-status-id","requires_expected_status_match":false,"post_attempted":false,"verified":true,"transition":null,"body":null,"after":"Equals before; target observed, not evidence of a successful write."},
                "preconditions":["Current status equals --expect-status-id unless already at target.","Exactly one matching transition ID with the requested destination and a string name.","isAvailable is true, hasScreen is false, fields is exactly {}."],
                "preview":{"post_attempted":false,"verified":false,"body":"Only {transition: {id: <selected transition ID>}}"},
                "execute":{"maximum_posts":1,"verification_gets_after_post":1,"automatic_retry":false,"body_properties":["transition"],"success":"POST is 2xx AND readback is HTTP 200 with valid target status.","reconciliation":"Readback occurs even after POST HTTP failure, timeout, or disconnect. A target observed after a failed or uncertain POST is NOT a verified write."},
                "recovery":"On exit 4 inspect post_http_status, post_error, after, verification_http_status and verification_error. Read the current issue as needed; do not automatically resend the transition, roll back, or change other fields."
            });
            data["examples"] = transition_examples(tool.name);
        }
        Kind::PrGet | Kind::PrComments | Kind::PrCreate | Kind::PrReply => return Some(describe_bitbucket(tool, data)),
    }
    data["parameters"] = json!(parameters);
    Some(data)
}

fn transition_examples(command: &str) -> Value {
    let argv = json!(["atl","jira","issue","transition","TEST-1","--transition-id","20","--expect-status-id","10","--to-status-id","30"]);
    let preview = json!({
        "mode":"preview","site":"https://example.atlassian.net/","requested_issue":"TEST-1",
        "issue":{"id":"10001","key":"TEST-1","url":"https://example.atlassian.net/browse/TEST-1"},
        "before":{"id":"10","name":"Open"},"transition":{"id":"20","name":"Complete","to":{"id":"30","name":"Done"}},
        "body":{"transition":{"id":"20"}},"post_attempted":false,"post_http_status":null,"post_error":null,
        "after":null,"verification_http_status":null,"verification_error":null,"verified":false
    });
    let mut uncertain = preview.clone();
    uncertain["mode"] = json!("execute");
    uncertain["post_attempted"] = json!(true);
    uncertain["post_error"] = json!("timeout");
    uncertain["after"] = json!({"id":"30","name":"Done"});
    uncertain["verification_http_status"] = json!(200);
    let mut execute_argv = argv.clone();
    execute_argv.as_array_mut().expect("example array").push(json!("--execute"));
    json!([
        {"note":"Synthetic preview; IDs must be discovered for the actual issue.","argv":argv,"exit_code":0,"output":{"ok":true,"command":command,"data":preview,"error":null}},
        {"note":"Synthetic uncertain POST despite target observed. Do not automatically retry.","argv":execute_argv,"exit_code":4,"output":{"ok":false,"command":command,"data":uncertain,"error":{"code":"write_not_verified","message":"The attempted write was not verified; inspect the independent POST and readback observations. Do not retry automatically.","http_status":null}}}
    ])
}

fn describe_bitbucket(tool: &Tool, mut data: Value) -> Value {
    let create = matches!(tool.kind, Kind::PrCreate);
    let reply = matches!(tool.kind, Kind::PrReply);
    let mut parameters = vec![
        json!({"name":"WORKSPACE","kind":"positional","type":"string","required":true,"rule":"Nonblank single URL path segment, not . or ..; no slash, backslash or control characters."}),
        json!({"name":"REPO","kind":"positional","type":"string","required":true,"rule":"Repository slug or UUID; same segment rules as WORKSPACE. Do not supply a URL."}),
    ];
    if !create {
        parameters.push(json!({"name":"PR_ID","kind":"positional","type":"integer","required":true,"rule":"Positive unsigned 64-bit integer."}));
    }
    data["configuration"]["api_token_scopes"] = match tool.kind {
        Kind::PrCreate => json!(["read:repository:bitbucket","read:pullrequest:bitbucket","write:pullrequest:bitbucket"]),
        _ => json!(["read:pullrequest:bitbucket"]),
    };
    data["configuration"]["scope_policy"] = json!("Use the minimum scopes documented for the operation. A denial is not permission to broaden credentials. No app-password fallback.");
    data["semantics"] = json!({"success_http_status":200,"follows_response_urls":false});
    let (argv, example_data) = match tool.kind {
        Kind::PrComments => {
            parameters.extend([
                json!({"name":"--page","kind":"option","type":"integer","required":false,"default":1,"rule":"1 through 4294967295."}),
                json!({"name":"--pagelen","kind":"option","type":"integer","required":false,"default":100,"rule":"1 through 100."}),
            ]);
            data["output"]["data_shape"] = json!({"kind":"provider_comment_page","required_fields":{"values":"array of comment objects with positive numeric id"},"preserves_provider_fields":true});
            data["semantics"]["pagination"] = json!("One explicit page per call, oldest first by provider default. Preserve next/previous/size/page metadata; do not follow returned links. Request subsequent pages explicitly with --page. Includes root comments, inline comments, replies and deleted entries.");
            (json!(["atl","bitbucket","pr","comments","example-workspace","example-repo","42","--page","1","--pagelen","100"]),
             json!({"page":1,"pagelen":100,"size":1,"values":[{"id":7,"deleted":false,"content":{"raw":"Example comment"},"inline":{"path":"src/example.rs","to":12}}]}))
        }
        Kind::PrGet => {
            data["output"]["data_shape"] = json!({"kind":"provider_pull_request","required_fields":{"id":"positive integer matching PR_ID","title":"string","state":"string"},"preserves_provider_fields":true,"description":"Provider Markdown, including empty or null values."});
            (json!(["atl","bitbucket","pr","get","example-workspace","example-repo","42"]),
             json!({"id":42,"title":"Example PR","description":"Review this change.","state":"OPEN","source":{"branch":{"name":"feature"}},"destination":{"branch":{"name":"main"}}}))
        }
        _ => {
            parameters.push(json!({"name":"--execute","kind":"flag","type":"boolean","required":false,"default":false}));
            if create {
                parameters.extend([
                    json!({"name":"--source","kind":"option","type":"string","required":true,"rule":"Existing branch in the requested repository; slash-containing names are supported."}),
                    json!({"name":"--destination","kind":"option","type":"string","required":true,"rule":"Explicit existing branch, different from --source."}),
                    json!({"name":"--title","kind":"option","type":"string","required":true,"rule":"Nonblank single-line title without control characters."}),
                    json!({"name":"--description","kind":"option","type":"string","required":false,"conflicts_with":"--description-file"}),
                    json!({"name":"--description-file","kind":"option","type":"path","required":false,"conflicts_with":"--description","rule":"Read UTF-8 Markdown once before network access; no stdin or shell expansion."}),
                    json!({"name":"--reviewer","kind":"option","type":"string","required":false,"repeatable":true,"rule":"Reviewer UUID, canonicalized with braces; duplicate semantic UUIDs rejected."}),
                    json!({"name":"--draft","kind":"flag","type":"boolean","required":false,"default":false}),
                    json!({"name":"--close-source-branch","kind":"flag","type":"boolean","required":false,"default":false}),
                ]);
            } else {
                parameters.extend([
                    json!({"name":"--parent-id","kind":"option","type":"integer","required":true,"rule":"Positive comment ID, not the PR ID; must exist in this PR and not be deleted."}),
                    json!({"name":"--content","kind":"option","type":"string","required":false,"required_unless_present":"--content-file","conflicts_with":"--content-file"}),
                    json!({"name":"--content-file","kind":"option","type":"path","required":false,"required_unless_present":"--content","conflicts_with":"--content","rule":"Read UTF-8 Markdown once before network access; no stdin."}),
                ]);
            }
            data["output"]["data_shape"] = json!({"kind":"bitbucket_write_outcome","fields":{
                "mode":"preview | execute","workspace":"string","repo":"string","pr_id":"integer | null","parent_id":"integer | null",
                "body":"exact POST object","preflight":if create {"{source: provider branch, destination: provider branch}"} else {"{pull_request: provider PR, parent: provider comment}"},
                "post_attempted":"boolean","post_http_status":"integer | null","post_error":"http_error | timeout | connection | request | invalid_response | null",
                "resource":"confirmed HTTP-201 provider resource with usable id | null","after":"provider readback | null",
                "verification_http_status":"integer | null","verification_error":"http_error | transport_error | invalid_response | content_mismatch | null","verified":"boolean"
            }});
            data["semantics"] = json!({
                "default_mode":"preview","atomic_compare_and_swap":false,"idempotent":false,
                "authorization":"--execute prevents accidents; it is not user or organizational authorization. Obtain approval for the exact target and content before live writes.",
                "preflight":if create {"Freshly read both branch names and hashes in this repository. Source and destination must differ. Branch tips can race with the POST; they are not atomically pinned. Fork PRs are not supported."} else {"Freshly read this PR and the exact parent comment. Require matching IDs and a nondeleted parent; merged PRs are not locally prohibited. Replies inherit their parent thread, including inline context."},
                "text":"Descriptions may be empty. Replies must be nonblank. UTF-8 text allows line breaks (CR/LF) and tabs but no other control characters; values are preserved, not trimmed.",
                "preview":{"post_attempted":false,"verified":false},
                "execute":{"maximum_posts":1,"automatic_retry":false,"success_http_status":201,"verification_gets_with_usable_201_id":1,"verification_gets_without_usable_201_id":0,
                    "success":"Confirmed HTTP 201 with usable ID, then HTTP 200 readback of that ID with requested contents. PR checks include title, branches, explicit description, draft/close-source settings and requested reviewers. Reply checks include content, parent and not-deleted state."},
                "recovery":"On exit 4 inspect independent POST/readback observations. An unknown created ID cannot be reconciled safely by this command; no search or automatic resend is attempted. Inspect the repository/PR and reconcile with the user before any retry. Never auto-delete or roll back."
            });
            let (argv, body, preflight) = if create {
                (json!(["atl","bitbucket","pr","create","example-workspace","example-repo","--source","feature","--destination","main","--title","Example PR"]),
                 json!({"title":"Example PR","source":{"branch":{"name":"feature"}},"destination":{"branch":{"name":"main"}},"draft":false,"close_source_branch":false}),
                 json!({"source":{"name":"feature","target":{"hash":"source-commit"}},"destination":{"name":"main","target":{"hash":"destination-commit"}}}))
            } else {
                (json!(["atl","bitbucket","pr","reply","example-workspace","example-repo","42","--parent-id","7","--content","Thanks, fixed."]),
                 json!({"parent":{"id":7},"content":{"raw":"Thanks, fixed."}}),
                 json!({"pull_request":{"id":42,"title":"Example PR","state":"OPEN"},"parent":{"id":7,"deleted":false,"content":{"raw":"Please adjust this."}}}))
            };
            (argv, json!({"mode":"preview","workspace":"example-workspace","repo":"example-repo","pr_id":if reply {Some(42)} else {None},"parent_id":if reply {Some(7)} else {None},
                "body":body,"preflight":preflight,"post_attempted":false,"post_http_status":null,"post_error":null,"resource":null,"after":null,
                "verification_http_status":null,"verification_error":null,"verified":false}))
        }
    };
    data["parameters"] = json!(parameters);
    data["examples"] = json!([{"note":"Synthetic example, not live verification evidence.","argv":argv,"exit_code":0,"output":{"ok":true,"command":tool.name,"data":example_data,"error":null}}]);
    data
}

fn common(data: &mut Value, product: Product) {
    let operation_output = data.as_object_mut().expect("operation metadata is an object").remove("output");
    let bitbucket = product == Product::Bitbucket;
    let (site_env, email_env, token_env, setup_cmd, inspect_cmd, file_name, format_desc, precedence, fallback_policy) = match product {
        Product::Jira => (
            "JIRA_SITE", "JIRA_EMAIL", "JIRA_API_TOKEN",
            "atl auth login --jira", "atl auth status --jira",
            "jira-credentials.env in the platform user configuration directory's atl subdirectory",
            "Literal KEY=value lines for JIRA_SITE, JIRA_EMAIL and JIRA_API_TOKEN; no shell expansion or execution, quotes are literal.",
            "Per setting: explicit --site/--email flags, then JIRA_* environment, then jira-credentials.env, falling back to ATLASSIAN_* environment and credentials.env when unset. An explicitly blank or invalid override fails rather than falling back. Saved files are read only if a setting is missing from flags/environment; malformed or insecure saved files fail closed. Missing, blank, control-containing or non-UTF-8 credentials fail before network access.",
            "Uses Jira-scoped credentials first, falling back to shared ATLASSIAN_* and credentials.env when unset; CONFLUENCE_* and BITBUCKET_* are ignored.",
        ),
        Product::Confluence => (
            "CONFLUENCE_SITE", "CONFLUENCE_EMAIL", "CONFLUENCE_API_TOKEN",
            "atl auth login --confluence", "atl auth status --confluence",
            "confluence-credentials.env in the platform user configuration directory's atl subdirectory",
            "Literal KEY=value lines for CONFLUENCE_SITE, CONFLUENCE_EMAIL and CONFLUENCE_API_TOKEN; no shell expansion or execution, quotes are literal.",
            "Per setting: explicit --site/--email flags, then CONFLUENCE_* environment, then confluence-credentials.env, falling back to ATLASSIAN_* environment and credentials.env when unset. An explicitly blank or invalid override fails rather than falling back. Saved files are read only if a setting is missing from flags/environment; malformed or insecure saved files fail closed. Missing, blank, control-containing or non-UTF-8 credentials fail before network access.",
            "Uses Confluence-scoped credentials first, falling back to shared ATLASSIAN_* and credentials.env when unset; JIRA_* and BITBUCKET_* are ignored.",
        ),
        Product::Bitbucket => (
            "ATLASSIAN_SITE", "BITBUCKET_EMAIL", "BITBUCKET_API_TOKEN",
            "atl auth login --bitbucket", "atl auth status --bitbucket",
            "bitbucket-credentials.env in the platform user configuration directory's atl subdirectory",
            "Literal KEY=value lines for BITBUCKET_EMAIL and BITBUCKET_API_TOKEN only; no shell expansion or execution, quotes are literal.",
            "Email: --email, then BITBUCKET_EMAIL, then saved Bitbucket email, falling back to ATLASSIAN_EMAIL and credentials.env when unset. Token: BITBUCKET_API_TOKEN, then saved Bitbucket token, falling back to ATLASSIAN_API_TOKEN and credentials.env when unset. No site is required or validated. An explicitly blank or invalid override fails rather than falling back. Saved files are read only if a setting is missing from flags/environment; malformed or insecure saved files fail closed. Missing, blank, control-containing or non-UTF-8 credentials fail before network access.",
            "Uses Bitbucket-scoped credentials first, falling back to shared ATLASSIAN_EMAIL/ATLASSIAN_API_TOKEN and credentials.env when unset; JIRA_* and CONFLUENCE_* are ignored.",
        ),
    };
    data["configuration"] = json!({
        "site": {
            "environment": site_env,
            "fallback_environment": if bitbucket { Value::Null } else { json!("ATLASSIAN_SITE") },
            "flag": "--site", "required": !bitbucket, "ignored": bitbucket,
            "rule": if bitbucket { "Not used by Bitbucket; requests go only to https://api.bitbucket.org/2.0." } else { "HTTPS origin with a nonempty subdomain of atlassian.net; no userinfo, nondefault port, query, fragment, or path except /. Trailing slash is normalized." }
        },
        "email": {"environment": email_env, "fallback_environment": "ATLASSIAN_EMAIL", "flag": "--email", "required": true},
        "token": {"environment": token_env, "fallback_environment": "ATLASSIAN_API_TOKEN", "required": true, "environment_only": false, "saved_key": token_env},
        "saved_credentials": {
            "setup_command": setup_cmd, "inspect_command": inspect_cmd,
            "file": file_name,
            "fallback_setup_command": "atl auth login",
            "fallback_file": "credentials.env in the platform user configuration directory's atl subdirectory",
            "directory_override": "ATL_CONFIG_DIR (absolute path)",
            "format": format_desc,
            "security": "Plaintext token; Unix directory 0700 and file 0600. Symlink directories/files and group/other permissions are rejected. No automatic repository .env loading.",
            "remote_verified": false
        },
        "precedence": precedence,
        "fallback_policy": fallback_policy,
        "offline_tools_require_credentials": false
    });
    data["transport"] = json!({
        "https_only":true,"timeout_seconds_per_request":10,
        "follow_redirects":false,"automatic_retries":false,
        "tenant_discovery":if bitbucket { None } else { Some("Unauthenticated GET to the configured site's /_edge/tenant_info, once per Jira or Confluence invocation; requires HTTP 200 and a UUID cloudId.") },
        "authentication":if bitbucket { "HTTP Basic with Bitbucket account email and a separate Bitbucket-scoped API token on individual requests to https://api.bitbucket.org only. No response URLs are followed." } else { "HTTP Basic on individual requests to https://api.atlassian.com only. No response URLs are followed." }
    });
    data["exit_codes"] = json!({
        "0":{"meaning":"Successful read, preview, observed target-state noop, or verified write.","code":null},
        "2":{"meaning":"Invalid arguments, configuration, or failed precondition; no write attempted.","codes":["invalid_arguments","configuration","precondition_failed"]},
        "3":{"meaning":"HTTP, transport, or invalid response failure before a write attempt.","codes":["http_error","transport_error","invalid_response"]},
        "4":{"meaning":"Write attempted but combined write/readback success was not verified. Inspect observations; do not automatically retry.","code":"write_not_verified","automatic_retry":false}
    });
    data["output"] = json!({
        "format":"By default, exactly one JSON object and newline on stdout; no routine stderr. --human selects readable text without changing behavior or exit codes, including when piped. Explicit help/version are plain text; auth login prompts use the terminal.",
        "human":{"flag":"--human","global":true,"default":false,"stable_machine_contract":false,"automatic_tty_detection":false,"terminal_controls_escaped":true},
        "envelope":{"ok":"boolean","command":"string | null","data":"operation data | null","error":{"code":"string","message":"string","http_status":"integer | null"}},
        "error_nullable":true,
        "failure_data":"Null before useful operation data exists. Failed attempted writes retain their full outcome.",
        "privacy":"Requested successful data and write previews can contain private content. Errors do not echo inputs, secrets, or raw provider error bodies."
    });
    if let Some(Value::Object(output)) = operation_output {
        for (key, value) in output { data["output"][key] = value; }
    }
}
