use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
enum Kind { Get, Transitions, Transition }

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

const TOOLS: [Tool; 3] = [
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
];

pub fn catalog() -> Value {
    json!({"tools":TOOLS,"describe_usage":"atl tools describe <OPERATION>"})
}

pub fn describe(name: &str) -> Option<Value> {
    let tool = TOOLS.iter().find(|tool| tool.name == name)?;
    let mut data = serde_json::to_value(tool).expect("static tool metadata is serializable");
    data["configuration"] = json!({
        "site": {
            "environment":"ATLASSIAN_SITE", "flag":"--site", "required":true,
            "rule":"HTTPS origin with a nonempty subdomain of atlassian.net; no userinfo, nondefault port, query, fragment, or path except /. Trailing slash is normalized."
        },
        "email":{"environment":"ATLASSIAN_EMAIL","flag":"--email","required":true},
        "token":{"environment":"ATLASSIAN_API_TOKEN","required":true,"environment_only":false,"saved_key":"ATLASSIAN_API_TOKEN"},
        "saved_credentials":{
            "setup_command":"atl auth login","inspect_command":"atl auth status",
            "file":"credentials.env in the platform user configuration directory's atl subdirectory",
            "directory_override":"ATL_CONFIG_DIR (absolute path)",
            "format":"Literal KEY=value lines for ATLASSIAN_SITE, ATLASSIAN_EMAIL and ATLASSIAN_API_TOKEN; no shell expansion or execution, quotes are literal.",
            "security":"Plaintext token; Unix directory 0700 and file 0600. Symlink directories/files and group/other permissions are rejected. No automatic repository .env loading.",
            "remote_verified":false
        },
        "precedence":"Per setting: explicit site/email flags, then environment, then saved credentials. An explicitly blank or invalid override fails rather than falling back. Saved file is read only if a setting is missing from flags/environment; malformed or insecure saved files fail closed. Missing, blank, control-containing or non-UTF-8 credentials fail before network access.",
        "offline_tools_require_credentials":false
    });
    data["transport"] = json!({
        "https_only":true,"timeout_seconds_per_request":10,
        "follow_redirects":false,"automatic_retries":false,
        "tenant_discovery":"Unauthenticated GET to the configured site's /_edge/tenant_info, once per Jira invocation; requires HTTP 200 and a UUID cloudId.",
        "authentication":"HTTP Basic on individual requests to https://api.atlassian.com only. No response URLs are followed."
    });
    data["exit_codes"] = json!({
        "0":{"meaning":"Successful read, preview, observed target-state noop, or verified write.","code":null},
        "2":{"meaning":"Invalid arguments, configuration, or failed precondition; no write attempted.","codes":["invalid_arguments","configuration","precondition_failed"]},
        "3":{"meaning":"HTTP, transport, or invalid response failure before a write attempt.","codes":["http_error","transport_error","invalid_response"]},
        "4":{"meaning":"Write attempted but combined POST/readback success was not verified. Inspect observations; do not automatically retry.","code":"write_not_verified","automatic_retry":false}
    });
    data["output"] = json!({
        "format":"By default, exactly one JSON object and newline on stdout; no routine stderr. --human selects readable text without changing behavior or exit codes, including when piped. Explicit help/version are plain text; auth login prompts use the terminal.",
        "human":{"flag":"--human","global":true,"default":false,"stable_machine_contract":false,"automatic_tty_detection":false,"terminal_controls_escaped":true},
        "envelope":{"ok":"boolean","command":"string | null","data":"operation data | null","error":{"code":"string","message":"string","http_status":"integer | null"}},
        "error_nullable":true,
        "failure_data":"Null before useful operation data exists. A failed attempted transition retains the full transition outcome.",
        "privacy":"Requested successful issue data can be private. Errors do not echo inputs, secrets, or raw provider error bodies."
    });
    let mut parameters = vec![json!({
        "name":"ISSUE","kind":"positional","type":"string","required":true,
        "rule":"Nonempty single path segment, not . or ..; no slash, backslash, or control characters. Encoded as a URL path segment; accepts an issue ID or key, not a browse URL."
    })];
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
