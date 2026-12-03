use super::{cli::JiraCommand, dispatch, prepare};
use crate::{cli::{Cli, Command}, config::{Config, Environment}, http::Transport, output::Outcome};
use clap::Parser;
use mockito::{Matcher, Mock, Server, ServerGuard};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::atomic::{AtomicU64, Ordering}, time::Duration};
use url::Url;

#[path = "socket_tests.rs"]
mod socket_tests;

const API: &str = "/ex/jira/11111111-1111-4111-8111-111111111111/rest/api/3";
const BASIC: &str = "Basic cm9ib3RAZXhhbXBsZS5jb206c3ludGhldGljLXRva2Vu";
fn config() -> Config {
    Config::resolve(None, None, &Environment { site:Some("https://example.atlassian.net".into()), email:Some("robot@example.com".into()), token:Some("synthetic-token".into()), ..Environment::default() }).unwrap_or_else(|_| panic!("synthetic configuration"))
}
fn parse(args: &[&str]) -> JiraCommand {
    let cli = Cli::try_parse_from(["atl", "jira"].into_iter().chain(args.iter().copied())).unwrap();
    match cli.command { Command::Jira { command } => command, _ => panic!("not Jira") }
}
fn rich() -> Value {
    json!({"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"Rich text λ","marks":[{"type":"strong"}]}]},{"type":"paragraph","content":[{"type":"mention","attrs":{"id":"synthetic-account","text":"Example"}}]}]})
}
fn plain() -> Value { json!({"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"Example"}]}]}) }
fn issue(fields: Value) -> Value { json!({"id":"10001","key":"MOVED-1","fields":fields}) }
fn comment(body: Value) -> Value { json!({"id":"20001","self":"https://example.atlassian.net/rest/api/3/issue/10001/comment/20001","body":body,"visibility":{"type":"role","value":"Developers"}}) }
fn project() -> Value { json!({"id":"100","key":"TEST","name":"Example","assigneeType":"PROJECT_LEAD","lead":{"accountId":"default-account"}}) }
struct Input(PathBuf);
impl Input {
    fn bytes(value: &[u8]) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("atl-jira-{}-{}.json", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::write(&path, value).unwrap(); Self(path)
    }
    fn json(value: Value) -> Self { Self::bytes(&serde_json::to_vec(&value).unwrap()) }
    fn path(&self) -> &str { self.0.to_str().unwrap() }
}
impl Drop for Input { fn drop(&mut self) { let _ = fs::remove_file(&self.0); } }
struct Fixture { server: ServerGuard, mocks: Vec<Mock> }
impl Fixture {
    fn new() -> Self {
        let mut f = Self { server:Server::new(), mocks:Vec::new() };
        f.mocks.push(f.server.mock("GET", "/_edge/tenant_info").match_header("authorization", Matcher::Missing)
            .with_status(200).with_body(json!({"cloudId":"11111111-1111-4111-8111-111111111111"}).to_string()).expect(1).create());
        f
    }
    fn reply(&mut self, method: &str, path: &str, query: &[(&str, &str)], code: usize, body: Value, request: Option<Value>, count: usize) {
        let query = if query.is_empty() { Matcher::Missing } else { Matcher::AllOf(query.iter().map(|(k,v)| Matcher::UrlEncoded((*k).into(),(*v).into())).collect()) };
        let mut mock = self.server.mock(method, format!("{API}{path}").as_str()).match_header("authorization", BASIC).match_header("accept", "application/json").match_query(query);
        if let Some(request) = request { mock = mock.match_header("content-type", "application/json").match_body(Matcher::Json(request)); }
        self.mocks.push(mock.with_status(code).with_header("content-type", "application/json").with_body(if code == 204 { String::new() } else { body.to_string() }).expect(count).create());
    }
    fn get(&mut self, path: &str, query: &[(&str, &str)], body: Value) { self.reply("GET", path, query, 200, body, None, 1); }
    fn no_writes(&mut self) {
        for method in ["POST","PUT"] { self.mocks.push(self.server.mock(method, Matcher::Any).match_query(Matcher::Any).expect(0).create()); }
    }
    fn before(&mut self, fields: &str, value: Value) { self.get("/issue/OLD-1", &[("fields", fields)], issue(value)); }
    fn run(&self, args: &[&str]) -> Outcome { self.run_prepared(prepare(parse(args)).unwrap_or_else(|_| panic!("valid args"))) }
    fn run_prepared(&self, prepared: super::Prepared) -> Outcome {
        let origin = Url::parse(&self.server.url()).unwrap();
        dispatch(prepared, config(), Transport::for_test(origin.clone(), origin, Duration::from_secs(2)))
    }
    fn assert(&self) { for mock in &self.mocks { mock.assert(); } }
}
fn good(out: &Outcome) { assert_eq!(out.exit_code, 0, "{}", out.value); assert_eq!(out.value["ok"], true); }
fn failed(out: &Outcome, exit: u8, code: &str) {
    assert_eq!(out.exit_code, exit, "{}", out.value);
    assert_eq!(out.value["error"]["code"], code);
    for secret in ["synthetic-token", BASIC, "provider-private-body"] { assert!(!out.value.to_string().contains(secret)); }
}

#[test]
fn discovery_reads_preserve_provider_pages_and_use_modern_metadata_routes() {
    let cases = [
        (vec!["project","search","--query","Example","--start-at","7","--max-results","2"], "/project/search", vec![("query","Example"),("startAt","7"),("maxResults","2")], json!({"values":[project()],"startAt":7,"maxResults":2,"total":12,"isLast":false,"nextPage":"https://untrusted.invalid/do-not-follow"})),
        (vec!["project","get","TEST"], "/project/TEST", vec![], project()),
        (vec!["project","issue-types","TEST","--start-at","3"], "/issue/createmeta/TEST/issuetypes", vec![("startAt","3"),("maxResults","50")], json!({"issueTypes":[{"id":"10001","name":"Task","subtask":false}],"startAt":3,"maxResults":50,"total":4})),
        (vec!["project","create-fields","TEST","10001"], "/issue/createmeta/TEST/issuetypes/10001", vec![("startAt","0"),("maxResults","50")], json!({"fields":[{"fieldId":"customfield_10000","required":true,"schema":{"type":"string"},"operations":["set"],"allowedValues":[]}],"startAt":0,"maxResults":50,"total":70})),
        (vec!["field","search","--query","Example"], "/field/search", vec![("query","Example"),("startAt","0"),("maxResults","50")], json!({"values":[{"id":"customfield_10000","name":"Example","schema":{"type":"string"}}],"startAt":0,"maxResults":50,"total":1})),
        (vec!["user","assignable","--project","TEST","--query","Example","--start-at","50"], "/user/assignable/search", vec![("project","TEST"),("query","Example"),("startAt","50"),("maxResults","50")], json!([{"accountId":"synthetic-account","displayName":"Example","active":true}])),
    ];
    for (args, path, query, value) in cases {
        let mut f = Fixture::new(); f.no_writes(); f.get(path, &query, value.clone());
        let out = f.run(&args); good(&out); assert_eq!(out.value["data"], value); f.assert();
    }
}

#[test]
fn enhanced_search_encodes_jql_fields_and_explicit_cursor_without_following_links() {
    let mut f = Fixture::new(); f.no_writes();
    let value = json!({"issues":[issue(json!({"description":rich()}))],"isLast":false,"nextPageToken":"next+/=", "warnings":["example"]});
    f.get("/search/jql", &[("jql","project = TEST AND summary ~ \"example\""),("fields","summary,description"),("nextPageToken","opaque+/="),("maxResults","2")], value.clone());
    let out = f.run(&["issue","search","--jql","project = TEST AND summary ~ \"example\"","--fields","summary,description","--next-page-token","opaque+/=","--max-results","2"]);
    good(&out); assert_eq!(out.value["data"], value); f.assert();
}

#[test]
fn issue_assignable_context_is_resolved_to_immutable_issue_id() {
    let mut f = Fixture::new(); f.no_writes(); f.before("summary", json!({"summary":"Example"}));
    let value = json!([{"accountId":"synthetic-account","active":true}]);
    f.get("/user/assignable/search", &[("issueId","10001"),("startAt","0"),("maxResults","50")], value.clone());
    let out = f.run(&["user","assignable","--issue","OLD-1"]); good(&out); assert_eq!(out.value["data"], value); f.assert();
}

#[test]
fn invalid_explicit_files_and_shapes_fail_before_credentials_or_network() {
    let missing = Input::json(json!({})); fs::remove_file(&missing.0).unwrap();
    let bad_json = Input::bytes(b"{provider-private-body");
    let fields = [json!([]), json!({}), json!({"status":{"id":"1"}}), json!({"update":{"summary":[]}}), json!({"summary":"x","description":"lossy text"}), json!({"assignee":{"accountId":"-1"}})];
    let mut inputs = vec![missing, bad_json]; inputs.extend(fields.into_iter().map(Input::json));
    for input in &inputs {
        let cli = Cli::try_parse_from(["atl","jira","issue","update","OLD-1","--fields-file",input.path()]).unwrap();
        let out = crate::run(cli, Environment::default()); failed(&out, 2, "invalid_arguments");
    }
    for value in [json!({"type":"doc","version":2,"content":[]}), json!({"body":plain()}), json!("Example")] {
        let input = Input::json(value);
        let cli = Cli::try_parse_from(["atl","jira","comment","add","OLD-1","--document-file",input.path()]).unwrap();
        failed(&crate::run(cli, Environment::default()), 2, "invalid_arguments");
    }
    for args in [vec!["issue","search","--jql"," ","--max-results","50"], vec!["project","search","--max-results","0"], vec!["issue","assign","OLD-1","--account-id=-1"], vec!["comment","get","OLD-1","not-numeric"]] {
        assert_eq!(prepare(parse(&args)).err().unwrap().code, "invalid_arguments");
    }
}

fn create_fields() -> Value {
    json!({"project":{"key":"TEST"},"issuetype":{"id":"10001"},"summary":"Example","description":rich(),"customfield_10000":{"id":"77"},"assignee":{"accountId":"synthetic-account"}})
}
fn bound_fields() -> Value { let mut fields = create_fields(); fields["project"] = json!({"id":"100"}); fields }
#[test]
fn create_preview_caches_input_once_and_preserves_custom_fields_and_adf() {
    let input = Input::json(create_fields());
    let prepared = prepare(parse(&["issue","create","--fields-file",input.path()])).unwrap_or_else(|_| panic!("prepared"));
    fs::write(&input.0, b"not valid JSON anymore").unwrap();
    let mut f = Fixture::new(); f.no_writes(); f.get("/project/TEST", &[], project());
    let out = f.run_prepared(prepared); good(&out);
    assert_eq!(out.value["data"]["body"], json!({"fields":bound_fields()}));
    assert_eq!(out.value["data"]["write_attempted"], false); assert_eq!(out.value["data"]["verified"], false); f.assert();
}

#[test]
fn create_executes_once_and_verifies_provider_added_fields_without_losing_adf() {
    let input = Input::json(create_fields());
    let mut f = Fixture::new(); f.get("/project/TEST", &[], project());
    f.reply("POST", "/issue", &[], 201, json!({"id":"10001","key":"MOVED-1","self":"https://untrusted.invalid/not-followed"}), Some(json!({"fields":bound_fields()})), 1);
    let mut fields = bound_fields(); fields["customfield_10000"]["value"] = json!("Provider label"); fields["labels"] = json!([]);
    f.get("/issue/10001", &[("fields","assignee,customfield_10000,description,issuetype,project,summary")], issue(fields.clone()));
    let out = f.run(&["issue","create","--fields-file",input.path(),"--execute"]); good(&out);
    assert_eq!(out.value["data"]["after"]["fields"], fields); assert_eq!(out.value["data"]["verified"], true); f.assert();
}

#[test]
fn create_unknown_identity_and_http_failure_never_search_or_retry() {
    for (code, body) in [(201,json!({"key":"TEST-1"})),(201,json!({"id":"../wrong","key":"TEST-1"})),(500,json!({"message":"provider-private-body"})),(429,json!({}))] {
        let input = Input::json(create_fields()); let mut f = Fixture::new(); f.get("/project/TEST", &[], project());
        f.reply("POST", "/issue", &[], code, body, Some(json!({"fields":bound_fields()})), 1);
        f.mocks.push(f.server.mock("GET", format!("{API}/issue/10001").as_str()).match_query(Matcher::Any).expect(0).create());
        f.mocks.push(f.server.mock("GET", format!("{API}/search/jql").as_str()).match_query(Matcher::Any).expect(0).create());
        let out = f.run(&["issue","create","--fields-file",input.path(),"--execute"]); failed(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["verification_error"], "unknown_identity"); assert_eq!(out.value["data"]["after"], Value::Null); f.assert();
    }
}

#[test]
fn create_adf_content_mismatch_remains_unverified() {
    let input = Input::json(create_fields()); let mut f = Fixture::new(); f.get("/project/TEST", &[], project());
    f.reply("POST","/issue",&[],201,json!({"id":"10001","key":"MOVED-1"}),Some(json!({"fields":bound_fields()})),1);
    let mut fields = bound_fields(); fields["description"] = plain();
    f.get("/issue/10001",&[("fields","assignee,customfield_10000,description,issuetype,project,summary")],issue(fields));
    let out = f.run(&["issue","create","--fields-file",input.path(),"--execute"]); failed(&out,4,"write_not_verified");
    assert_eq!(out.value["data"]["verification_error"],"content_mismatch"); f.assert();
}

fn update_setup(f: &mut Fixture) {
    f.before("customfield_10000,description,summary", json!({"summary":"Before","description":plain(),"customfield_10000":null}));
    f.get("/issue/10001/editmeta", &[], json!({"fields":{"summary":{"operations":["set"]},"description":{"operations":["set"]},"customfield_10000":{"operations":["set"]}}}));
}
fn update_fields() -> Value { json!({"summary":"After","description":rich(),"customfield_10000":{"id":"77"}}) }
#[test]
fn update_preview_uses_fresh_immutable_identity_and_editable_metadata_without_writing() {
    let input = Input::json(update_fields()); let mut f = Fixture::new(); f.no_writes(); update_setup(&mut f);
    let out = f.run(&["issue","update","OLD-1","--fields-file",input.path()]); good(&out);
    assert_eq!(out.value["data"]["issue"], json!({"id":"10001","key":"MOVED-1"}));
    assert_eq!(out.value["data"]["before"]["fields"]["summary"],"Before"); assert_eq!(out.value["data"]["body"], json!({"fields":update_fields()})); f.assert();
}

#[test]
fn update_one_put_always_reads_back_and_requires_both_observations() {
    for (status, matches, identity_matches, expected) in [(204,true,true,0),(204,false,true,4),(204,true,false,4),(500,true,true,4),(429,false,true,4)] {
        let input = Input::json(update_fields()); let mut f = Fixture::new(); update_setup(&mut f);
        f.reply("PUT","/issue/10001",&[],status,json!({"message":"provider-private-body"}),Some(json!({"fields":update_fields()})),1);
        let mut after = update_fields(); if !matches { after["summary"] = json!("Other"); }
        let mut after = issue(after); if !identity_matches { after["id"] = json!("99999"); }
        f.get("/issue/10001",&[("fields","customfield_10000,description,summary")], after);
        let out = f.run(&["issue","update","OLD-1","--fields-file",input.path(),"--execute"]);
        if expected == 0 { good(&out); } else { failed(&out,4,"write_not_verified"); }
        assert_eq!(out.value["data"]["write_attempted"],true); assert_eq!(out.value["data"]["verification_http_status"],200); f.assert();
    }
}

#[test]
fn update_denies_noneditable_and_unreadable_fields_before_writing() {
    for operations in [json!([]),json!(["add"]),Value::Null] {
        let input = Input::json(json!({"summary":"After"})); let mut f = Fixture::new(); f.no_writes();
        f.before("summary",json!({"summary":"Before"})); f.get("/issue/10001/editmeta",&[],json!({"fields":{"summary":{"operations":operations}}}));
        failed(&f.run(&["issue","update","OLD-1","--fields-file",input.path(),"--execute"]),2,"precondition_failed"); f.assert();
    }
}

#[test]
fn assignment_previews_null_and_default_explicitly_and_resolves_default_account() {
    for (args, body, expected) in [(vec!["--account-id","synthetic-account"],json!({"accountId":"synthetic-account"}),json!("synthetic-account")),(vec!["--unassign"],json!({"accountId":null}),Value::Null),(vec!["--default-assignee"],json!({"accountId":"-1"}),json!("default-account"))] {
        let mut f = Fixture::new(); f.no_writes(); f.before("assignee,project",json!({"assignee":null,"project":{"id":"100"}}));
        if args[0] == "--default-assignee" { f.get("/project/100",&[],project()); }
        let args: Vec<_> = ["issue","assign","OLD-1"].into_iter().chain(args).collect();
        let out = f.run(&args); good(&out); assert_eq!(out.value["data"]["body"],body); assert_eq!(out.value["data"]["expected_account_id"],expected); f.assert();
    }
}

#[test]
fn assignment_execution_verifies_null_default_and_account_without_retrying() {
    for (selector, target, status, matches) in [("--unassign",Value::Null,204,true),("--default-assignee",json!("default-account"),204,true),("--default-assignee",Value::Null,204,true),("--unassign",Value::Null,204,false),("--unassign",Value::Null,500,true)] {
        let mut f = Fixture::new(); f.before("assignee,project",json!({"assignee":{"accountId":"old-account"},"project":{"id":"100"}}));
        if selector == "--default-assignee" { let mut p = project(); if target.is_null() { p["assigneeType"] = json!("UNASSIGNED"); } f.get("/project/100",&[],p); }
        let body = if selector == "--unassign" { json!({"accountId":null}) } else { json!({"accountId":"-1"}) };
        f.reply("PUT","/issue/10001/assignee",&[],status,json!({"message":"provider-private-body"}),Some(body),1);
        let assignee = if !matches { json!({"accountId":"other"}) } else if target.is_null() { Value::Null } else { json!({"accountId":target}) };
        f.get("/issue/10001",&[("fields","assignee,project")],issue(json!({"assignee":assignee,"project":{"id":"100"}})));
        let out = f.run(&["issue","assign","OLD-1",selector,"--execute"]);
        if status == 204 && matches { good(&out); } else { failed(&out,4,"write_not_verified"); }
        assert_eq!(out.value["data"]["verification_http_status"],200); f.assert();
    }
}

#[test]
fn comment_reads_preserve_pagination_and_adf_and_bind_moved_issue() {
    for list in [true,false] {
        let mut f = Fixture::new(); f.no_writes(); f.before("summary",json!({"summary":"Example"}));
        let value = if list { json!({"comments":[comment(rich())],"startAt":10,"maxResults":2,"total":20}) } else { comment(rich()) };
        let args = if list {
            f.get("/issue/10001/comment",&[("startAt","10"),("maxResults","2")],value.clone());
            vec!["comment","list","OLD-1","--start-at","10","--max-results","2"]
        } else { f.get("/issue/10001/comment/20001",&[],value.clone()); vec!["comment","get","OLD-1","20001"] };
        let out = f.run(&args); good(&out); assert_eq!(out.value["data"],value); f.assert();
    }
}

#[test]
fn comment_add_and_edit_preview_never_write_and_keep_document_unchanged() {
    let input = Input::json(rich());
    for edit in [true,false] {
        let mut f = Fixture::new(); f.no_writes(); f.before("summary",json!({"summary":"Example"}));
        let args = if edit {
            f.get("/issue/10001/comment/20001",&[],comment(plain()));
            vec!["comment","edit","OLD-1","20001","--document-file",input.path()]
        } else { vec!["comment","add","OLD-1","--document-file",input.path()] };
        let mut expected = json!({"body":rich()});
        if edit { expected["visibility"] = comment(plain())["visibility"].clone(); }
        let out = f.run(&args); good(&out); assert_eq!(out.value["data"]["body"],expected); assert_eq!(out.value["data"]["write_attempted"],false); f.assert();
    }
}

#[test]
fn comment_add_executes_once_and_requires_exact_rich_document_and_identity() {
    let input = Input::json(rich());
    for (status, matches, valid_identity) in [(201,true,true),(201,false,true),(201,true,false),(500,true,true)] {
        let mut f = Fixture::new(); f.before("summary",json!({"summary":"Example"}));
        let mut response = comment(rich()); if !valid_identity { response["self"] = json!("https://example.atlassian.net/rest/api/3/issue/99999/comment/20001"); }
        f.reply("POST","/issue/10001/comment",&[],status,response,Some(json!({"body":rich()})),1);
        if status == 201 && valid_identity { f.get("/issue/10001/comment/20001",&[],comment(if matches {rich()} else {plain()})); }
        let out = f.run(&["comment","add","OLD-1","--document-file",input.path(),"--execute"]);
        if status == 201 && matches && valid_identity { good(&out); } else { failed(&out,4,"write_not_verified"); }
        f.assert();
    }
}

#[test]
fn comment_edit_readback_occurs_even_after_failure_and_checks_content() {
    let input = Input::json(rich());
    for (status, matches) in [(200,true),(200,false),(500,true)] {
        let mut f = Fixture::new(); f.before("summary",json!({"summary":"Example"}));
        // Stable snapshots isolate content verification and independent HTTP outcomes.
        let observed = comment(if matches {rich()} else {plain()});
        f.reply("GET","/issue/10001/comment/20001",&[],200,observed.clone(),None,2);
        f.reply("PUT","/issue/10001/comment/20001",&[],status,comment(rich()),Some(json!({"body":rich(),"visibility":comment(plain())["visibility"]})),1);
        let out = f.run(&["comment","edit","OLD-1","20001","--document-file",input.path(),"--execute"]);
        if status == 200 && matches { good(&out); } else { failed(&out,4,"write_not_verified"); }
        assert_eq!(out.value["data"]["after"],observed); f.assert();
    }
}

#[test]
fn comment_identity_and_ownership_mismatch_prevent_editing() {
    for malformed in [
        { let mut c=comment(plain()); c["id"]=json!("20002"); c },
        { let mut c=comment(plain()); c["self"]=json!("https://example.atlassian.net/rest/api/3/issue/99999/comment/20001"); c },
        { let mut c=comment(plain()); c["self"]=json!("https://untrusted.invalid/rest/api/3/issue/10001/comment/20001"); c },
        { let mut c=comment(plain()); c["parentId"]=json!("123"); c },
    ] {
        let mut f = Fixture::new(); f.no_writes(); f.before("summary",json!({"summary":"Example"})); f.get("/issue/10001/comment/20001",&[],malformed);
        failed(&f.run(&["comment","edit","OLD-1","20001","--text","Example","--execute"]),3,"invalid_response"); f.assert();
    }
}

#[test]
fn comment_plain_text_convenience_builds_adf_without_markdown_conversion() {
    let mut f = Fixture::new(); f.no_writes(); f.before("summary",json!({"summary":"Example"}));
    let out = f.run(&["comment","add","OLD-1","--text","**Literal**\n\nSecond\tline"]); good(&out);
    assert_eq!(out.value["data"]["body"]["body"],json!({"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"**Literal**"}]},{"type":"paragraph","content":[]},{"type":"paragraph","content":[{"type":"text","text":"Second\tline"}]}]})); f.assert();
}

#[test]
fn provider_failures_and_malformed_shapes_are_not_successful_empty_discovery() {
    for (status, value, code) in [(403,json!({"error":"provider-private-body"}),"http_error"),(429,json!({"error":"provider-private-body"}),"http_error"),(200,json!({"values":[]}),"invalid_response")] {
        let mut f=Fixture::new(); f.no_writes(); f.reply("GET","/field/search",&[("startAt","0"),("maxResults","50")],status,value,None,1);
        failed(&f.run(&["field","search"]),3,code); f.assert();
    }
}

#[test]
fn metadata_examples_have_valid_synthetic_argv_and_complete_write_observations() {
    for entry in super::discovery::catalog() {
        let name=entry["name"].as_str().unwrap(); let description=super::discovery::describe(name).unwrap();
        for example in description["examples"].as_array().unwrap() {
            let argv: Vec<_>=example["argv"].as_array().unwrap().iter().map(|v|v.as_str().unwrap()).collect();
            let cli=Cli::try_parse_from(argv).unwrap();
            let Command::Jira { command }=cli.command else { panic!("Jira example") };
            assert_eq!(command.operation(),name);
        }
        if entry["requires_execute"] == true { assert_eq!(description["semantics"]["atomic_compare_and_swap"],false); }
    }
}

#[test]
fn immutable_numeric_issue_and_project_mismatch_never_target_another_resource() {
    let mut f = Fixture::new(); f.no_writes();
    f.get("/issue/12345", &[("fields","assignee,project")], issue(json!({"assignee":null,"project":{"id":"100"}})));
    failed(&f.run(&["issue","assign","12345","--unassign","--execute"]),3,"invalid_response"); f.assert();
    let mut f = Fixture::new(); f.no_writes();
    f.get("/project/999", &[], project());
    failed(&f.run(&["project","get","999"]),3,"invalid_response"); f.assert();
}

#[test]
fn incomplete_search_cursor_is_not_misrepresented_as_a_complete_page() {
    let mut f = Fixture::new(); f.no_writes();
    f.get("/search/jql", &[("jql","project = TEST"),("fields","summary,status"),("maxResults","50")], json!({"issues":[],"isLast":false}));
    failed(&f.run(&["issue","search","--jql","project = TEST"]),3,"invalid_response"); f.assert();
}

#[test]
fn assignment_to_an_explicit_account_verifies_the_exact_account_id() {
    let mut f = Fixture::new();
    f.before("assignee,project",json!({"assignee":null,"project":{"id":"100"}}));
    f.reply("PUT","/issue/10001/assignee",&[],204,Value::Null,Some(json!({"accountId":"synthetic-account"})),1);
    f.get("/issue/10001",&[("fields","assignee,project")],issue(json!({"assignee":{"accountId":"synthetic-account","displayName":"Example"},"project":{"id":"100"}})));
    let out=f.run(&["issue","assign","OLD-1","--account-id","synthetic-account","--execute"]);
    good(&out); assert_eq!(out.value["data"]["verified"],true); f.assert();
}
