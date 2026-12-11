use super::*;
use crate::bitbucket::{prepare as prepare_command, dispatch_with};
use clap::Parser;
use mockito::{Matcher, Mock, Server, ServerGuard};
use std::{io::{Read, Write}, net::TcpListener, sync::{Arc, Mutex}, thread};

const ROOT: &str = "/2.0/repositories/team/repo";
const UUID: &str = "11111111-1111-4111-8111-111111111111";
const STEP: &str = "22222222-2222-4222-8222-222222222222";
const BASIC: &str = "Basic cm9ib3RAZXhhbXBsZS5jb206c3ludGhldGljLXRva2Vu";
fn account() -> Account { Account { email:"robot@example.com".into(), token:"synthetic-token".into() } }
fn pr() -> Value { json!({"id":7,"state":"OPEN","title":"Before","description":"Old","draft":false,"reviewers":[],"source":{"commit":{"hash":"abc123"}},"destination":{"commit":{"hash":"def456"}}}) }
fn comment() -> Value { json!({"id":11,"pullrequest":{"id":7},"deleted":false,"content":{"raw":"Before"},"parent":{"id":9},"inline":{"path":"file.rs","from":3,"to":null},"pending":false,"resolution":{"type":"comment_resolution","created_on":"date"}}) }
fn updated() -> Value { let mut v=pr(); v["title"]=json!("After"); v["description"]=json!(""); v["draft"]=json!(true); v["reviewers"]=json!([{"uuid":UUID}]); v }
fn pipeline() -> Value { json!({"uuid":format!("{{{UUID}}}"),"state":{"name":"COMPLETED","result":{"name":"SUCCESSFUL"}}}) }
fn repository() -> Value { json!({"uuid":format!("{{{UUID}}}"),"full_name":"team/repo","is_private":true,"mainbranch":{"name":"main"}}) }
fn branch_value(name: &str) -> Value { json!({"name":name,"target":{"hash":"abc123"}}) }
fn wrap(pr: PrCommand) -> BitbucketCommand { BitbucketCommand::Pr { command:pr } }
fn update(execute: bool) -> BitbucketCommand {
    wrap(PrCommand::Update { workspace:"team".into(), repo:"repo".into(), pr_id:7,
        title:Some("After".into()), description:Some("".into()), description_file:None,
        reviewer:vec![UUID.into()], clear_reviewers:false, draft:Some(true), execute })
}
fn update_body() -> Value { json!({"title":"After","description":"","draft":true,"reviewers":[{"uuid":format!("{{{UUID}}}")}]}) }
fn add(execute: bool) -> BitbucketCommand {
    wrap(PrCommand::Comment { command:CommentCommand::Add { workspace:"team".into(), repo:"repo".into(), pr_id:7,
        content:Some("After\n\ttext".into()), content_file:None, path:None, to:None, from:None, execute } })
}
fn inline_add(path: &str, to: Option<u64>, from: Option<u64>, execute: bool) -> BitbucketCommand {
    let mut command=add(execute);
    if let BitbucketCommand::Pr { command:PrCommand::Comment { command:CommentCommand::Add { path:p,to:t,from:f,.. } } }=&mut command { *p=Some(path.into()); *t=to; *f=from; }
    command
}
fn edit(execute: bool) -> BitbucketCommand {
    wrap(PrCommand::Comment { command:CommentCommand::Edit { workspace:"team".into(), repo:"repo".into(), pr_id:7, comment_id:11,
        content:Some("After\n\ttext".into()), content_file:None, execute } })
}
fn comment_body() -> Value { json!({"content":{"raw":"After\n\ttext"}}) }
fn edited() -> Value { let mut v=comment(); v["content"]=comment_body()["content"].clone(); v }
fn added() -> Value { json!({"id":19,"pullrequest":{"id":7},"deleted":false,"content":{"raw":"After\n\ttext"}}) }
fn pagination() -> Page { Page { page:2, pagelen:3 } }
fn list_query() -> Matcher { Matcher::AllOf(vec![Matcher::UrlEncoded("page".into(),"2".into()),Matcher::UrlEncoded("pagelen".into(),"3".into())]) }
fn log() -> BitbucketCommand { BitbucketCommand::Pipeline { command:PipelineCommand::Log { workspace:"team".into(), repo:"repo".into(), pipeline_uuid:UUID.into(), step_uuid:STEP.into(), range:None } } }
fn log_path() -> String { format!("{ROOT}/pipelines/%7B{UUID}%7D/steps/%7B{STEP}%7D/log") }
fn assert_error(out: &Outcome, exit: u8, code: &str) {
    assert_eq!(out.exit_code,exit,"{}",out.value);
    assert_eq!(out.value["error"]["code"],code);
    let rendered=out.value.to_string();
    for secret in ["synthetic-token",BASIC,"provider-private-body","private-path","signed-secret"] { assert!(!rendered.contains(secret),"{rendered}"); }
}
struct Fixture { server: ServerGuard, mocks: Vec<Mock> }
impl Fixture {
    fn new() -> Self { Self { server:Server::new(), mocks:vec![] } }
    fn response(&mut self, method: &str, path: &str, query: Matcher, value: Value) {
        self.raw(method,path,query,"application/json",200,&value.to_string(),None);
    }
    fn raw(&mut self, method: &str, path: &str, query: Matcher, accept: &str, status: usize, body: &str, expected: Option<Value>) {
        let mut mock=self.server.mock(method,path).match_query(query).match_header("authorization",BASIC).match_header("accept",accept);
        if let Some(body)=expected { mock=mock.match_header("content-type","application/json").match_body(Matcher::Json(body)); }
        self.mocks.push(mock.with_status(status).with_body(body).expect(1).create());
    }
    fn sequence(&mut self, path: &str, values: Vec<Value>) {
        let count=values.len(); let values=Arc::new(Mutex::new(values.into_iter()));
        self.mocks.push(self.server.mock("GET",path).match_query(Matcher::Missing).match_header("authorization",BASIC)
            .with_status(200).with_body_from_request(move |_| values.lock().unwrap().next().expect("unexpected GET retry").to_string().into_bytes()).expect(count).create());
    }
    fn forbid_writes(&mut self) {
        for method in ["POST","PUT","DELETE"] { self.mocks.push(self.server.mock(method,Matcher::Any).match_query(Matcher::Any).expect(0).create()); }
    }
    fn run(&self, command: BitbucketCommand) -> Outcome {
        let operation=command.operation();
        match prepare_command(command) {
            Ok(prepared)=>dispatch_with(&prepared,&account(),&Transport::for_test(Url::parse(&self.server.url()).unwrap(),Duration::from_secs(1))),
            Err(error)=>Outcome::failure(Some(operation),error,None),
        }
    }
    fn assert(&self) { for mock in &self.mocks { mock.assert(); } }
}

#[test]
fn every_new_context_read_preserves_provider_data_and_explicit_pages() {
    let cases = vec![
        (BitbucketCommand::Repo { command:RepoCommand::List { workspace:"team".into(),pagination:pagination() } }, "/2.0/repositories/team".to_owned(),true,json!({"page":2,"pagelen":3,"next":"https://untrusted.invalid/never-follow","values":[repository()]})),
        (BitbucketCommand::Repo { command:RepoCommand::Get { workspace:"team".into(),repo:"repo".into() } },ROOT.to_owned(),false,repository()),
        (BitbucketCommand::Branch { command:BranchCommand::List { workspace:"team".into(),repo:"repo".into(),pagination:pagination() } },format!("{ROOT}/refs/branches"),true,json!({"page":2,"values":[branch_value("feature/topic")]})),
        (BitbucketCommand::Branch { command:BranchCommand::Get { workspace:"team".into(),repo:"repo".into(),branch:"feature/a b%?#".into() } },format!("{ROOT}/refs/branches/feature%2Fa%20b%25%3F%23"),false,branch_value("feature/a b%?#")),
        (wrap(PrCommand::List { workspace:"team".into(),repo:"repo".into(),pagination:pagination(),state:vec![] }),format!("{ROOT}/pullrequests"),true,json!({"page":2,"values":[pr()]})),
        (BitbucketCommand::Pipeline { command:PipelineCommand::List { workspace:"team".into(),repo:"repo".into(),pagination:pagination() } },format!("{ROOT}/pipelines"),true,json!({"page":2,"values":[pipeline()]})),
        (BitbucketCommand::Pipeline { command:PipelineCommand::Get { workspace:"team".into(),repo:"repo".into(),pipeline_uuid:format!("{{{UUID}}}") } },format!("{ROOT}/pipelines/%7B{UUID}%7D"),false,pipeline()),
        (BitbucketCommand::Pipeline { command:PipelineCommand::Steps { workspace:"team".into(),repo:"repo".into(),pipeline_uuid:UUID.into(),pagination:pagination() } },format!("{ROOT}/pipelines/%7B{UUID}%7D/steps"),true,json!({"page":2,"values":[{"uuid":format!("{{{STEP}}}"),"state":{"name":"COMPLETED"},"logs":[{"name":"Build setup"}]}]})),
        (wrap(PrCommand::Comment { command:CommentCommand::Get { workspace:"team".into(),repo:"repo".into(),pr_id:7,comment_id:11 } }),format!("{ROOT}/pullrequests/7/comments/11"),false,comment()),
    ];
    for (command,path,paged,value) in cases {
        let mut fixture=Fixture::new(); fixture.forbid_writes();
        fixture.response("GET",&path,if paged {list_query()} else {Matcher::Missing},value.clone());
        let out=fixture.run(command); assert_eq!(out.exit_code,0,"{}",out.value); assert_eq!(out.value["data"],value); fixture.assert();
    }
}
#[test]
fn pr_list_encodes_each_state_without_implicit_pagination() {
    let command=wrap(PrCommand::List { workspace:"team".into(),repo:"repo".into(),pagination:pagination(),state:vec!["OPEN".into(),"MERGED".into()] });
    let mut fixture=Fixture::new(); fixture.forbid_writes();
    fixture.response("GET",&format!("{ROOT}/pullrequests"),Matcher::Exact("page=2&pagelen=3&state=OPEN&state=MERGED".into()),json!({"values":[],"next":"https://untrusted.invalid/never-follow"}));
    let out=fixture.run(command); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"]["values"],json!([])); fixture.assert();
}
#[test]
fn diff_uses_fresh_source_then_destination_hashes_and_topic_not_redirect_endpoint() {
    let mut fixture=Fixture::new(); fixture.forbid_writes();
    fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
    let text="diff --git a/file b/file\n--- a/file\n+++ b/file\n+hello\n";
    fixture.raw("GET",&format!("{ROOT}/diff/abc123..def456"),Matcher::Exact("topic=true".into()),"text/plain",200,text,None);
    let out=fixture.run(wrap(PrCommand::Diff { workspace:"team".into(),repo:"repo".into(),pr_id:7 }));
    assert_eq!(out.exit_code,0,"{}",out.value); assert_eq!(out.value["data"]["text"],text);
    assert_eq!(out.value["data"]["source_commit"],"abc123"); assert_eq!(out.value["data"]["destination_commit"],"def456"); fixture.assert();
}
#[test]
fn pipeline_log_returns_raw_text_not_provider_json() {
    let mut fixture=Fixture::new(); fixture.forbid_writes(); let text="\u{1b}[32mbuild\n\tpassed\r\n{not JSON}\n";
    fixture.raw("GET",&log_path(),Matcher::Missing,"text/plain",200,text,None);
    let out=fixture.run(log()); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"]["text"],text); fixture.assert();
}
#[test]
fn logs_never_follow_storage_redirect_or_expose_signed_location_or_error_body() {
    let mut storage=Server::new(); let forbidden=storage.mock("GET",Matcher::Any).expect(0).create();
    for status in [301,302,307,401,403,404,429,500] {
        let mut fixture=Fixture::new();
        fixture.mocks.push(fixture.server.mock("GET",log_path().as_str()).match_header("authorization",BASIC)
            .with_status(status).with_header("location",&format!("{}/signed-secret",storage.url())).with_body("provider-private-body").expect(1).create());
        let out=fixture.run(log()); assert_error(&out,3,"http_error"); assert_eq!(out.value["error"]["http_status"],status); fixture.assert();
    }
    forbidden.assert();
}
#[test]
fn previews_refresh_preconditions_and_send_exact_selected_fields_without_writes() {
    for command in [update(false),add(false),edit(false)] {
        let operation=command.operation(); let mut fixture=Fixture::new(); fixture.forbid_writes();
        fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
        if operation.ends_with(".edit") { fixture.response("GET",&format!("{ROOT}/pullrequests/7/comments/11"),Matcher::Missing,comment()); }
        let out=fixture.run(command); assert_eq!(out.exit_code,0,"{}",out.value);
        assert_eq!(out.value["data"]["mode"],"preview"); assert_eq!(out.value["data"]["write_attempted"],false);
        assert_eq!(out.value["data"]["body"],if operation.ends_with(".update") {update_body()} else {comment_body()});
        if operation.ends_with(".edit") { assert_eq!(out.value["data"]["before"]["comment"],comment()); }
        fixture.assert();
    }
}
#[test]
fn update_puts_selected_fields_once_and_checks_independent_readback() {
    let mut fixture=Fixture::new(); fixture.sequence(&format!("{ROOT}/pullrequests/7"),vec![pr(),updated()]);
    fixture.raw("PUT",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,"application/json",200,&json!({"id":7}).to_string(),Some(update_body()));
    let out=fixture.run(update(true)); assert_eq!(out.exit_code,0,"{}",out.value);
    assert_eq!(out.value["data"]["write_http_status"],200); assert_eq!(out.value["data"]["after"],updated()); assert_eq!(out.value["data"]["verified"],true); fixture.assert();
}
#[test]
fn unselected_update_fields_are_not_sent_and_clear_reviewers_is_an_explicit_empty_set() {
    for clear in [false,true] {
        let mut command=update(true); let mut body=json!({"draft":false});
        if let BitbucketCommand::Pr { command:PrCommand::Update { title,description,reviewer,clear_reviewers,draft,.. } }=&mut command {
            *title=None; *description=None; reviewer.clear(); *clear_reviewers=clear; *draft=Some(false);
        }
        if clear { body["reviewers"]=json!([]); }
        let mut fixture=Fixture::new(); fixture.sequence(&format!("{ROOT}/pullrequests/7"),vec![pr(),pr()]);
        fixture.raw("PUT",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,"application/json",200,"{\"id\":7}",Some(body));
        let out=fixture.run(command); assert_eq!(out.exit_code,0,"{}",out.value); fixture.assert();
    }
}
#[test]
fn comment_add_posts_top_level_only_and_reads_the_created_id_not_location() {
    let mut fixture=Fixture::new(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
    fixture.raw("POST",&format!("{ROOT}/pullrequests/7/comments"),Matcher::Missing,"application/json",201,"{\"id\":19}",Some(comment_body()));
    fixture.response("GET",&format!("{ROOT}/pullrequests/7/comments/19"),Matcher::Missing,added());
    let out=fixture.run(add(true)); assert_eq!(out.exit_code,0,"{}",out.value); assert_eq!(out.value["data"]["comment_id"],19); assert_eq!(out.value["data"]["verified"],true); fixture.assert();
}
#[test]
fn comment_add_without_inline_flags_sends_no_inline_field() {
    let mut fixture=Fixture::new(); fixture.forbid_writes(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
    let out=fixture.run(add(false)); assert_eq!(out.exit_code,0,"{}",out.value);
    assert_eq!(out.value["data"]["body"],comment_body()); assert!(out.value["data"]["body"].get("inline").is_none()); fixture.assert();
}
#[test]
fn inline_comment_preview_shows_only_the_requested_anchor_without_writes() {
    for (to,from,inline) in [(Some(12),None,json!({"path":"src/example.rs","to":12})),(None,Some(3),json!({"path":"src/example.rs","from":3}))] {
        let mut fixture=Fixture::new(); fixture.forbid_writes(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
        let out=fixture.run(inline_add("src/example.rs",to,from,false)); assert_eq!(out.exit_code,0,"{}",out.value);
        let mut body=comment_body(); body["inline"]=inline;
        assert_eq!(out.value["data"]["mode"],"preview"); assert_eq!(out.value["data"]["write_attempted"],false);
        assert_eq!(out.value["data"]["body"],body); fixture.assert();
    }
}
#[test]
fn inline_comment_posts_anchor_once_and_verifies_sent_anchor_fields_on_readback() {
    let mut body=comment_body(); body["inline"]=json!({"path":"src/example.rs","to":12});
    let mut after=added(); after["inline"]=json!({"path":"src/example.rs","to":12,"from":null,"outdated":false,"context_lines":""});
    let mut fixture=Fixture::new(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
    fixture.raw("POST",&format!("{ROOT}/pullrequests/7/comments"),Matcher::Missing,"application/json",201,"{\"id\":19}",Some(body));
    fixture.response("GET",&format!("{ROOT}/pullrequests/7/comments/19"),Matcher::Missing,after.clone());
    let out=fixture.run(inline_add("src/example.rs",Some(12),None,true)); assert_eq!(out.exit_code,0,"{}",out.value);
    assert_eq!(out.value["data"]["verified"],true); assert_eq!(out.value["data"]["after"],after); fixture.assert();
}
#[test]
fn inline_comment_readback_with_wrong_or_missing_anchor_is_not_verified() {
    let mut body=comment_body(); body["inline"]=json!({"path":"src/example.rs","from":3});
    for inline in [Value::Null,json!({"path":"src/other.rs","to":null,"from":3}),json!({"path":"src/example.rs","to":null,"from":4}),json!({"path":"src/example.rs","to":3,"from":null}),json!({"path":"src/example.rs"})] {
        let mut after=added(); after["inline"]=inline;
        let mut fixture=Fixture::new(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
        fixture.raw("POST",&format!("{ROOT}/pullrequests/7/comments"),Matcher::Missing,"application/json",201,"{\"id\":19}",Some(body.clone()));
        fixture.response("GET",&format!("{ROOT}/pullrequests/7/comments/19"),Matcher::Missing,after);
        let out=fixture.run(inline_add("src/example.rs",None,Some(3),true)); assert_error(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["verification_error"],"content_mismatch"); fixture.assert();
    }
}
#[test]
fn invalid_inline_anchors_fail_before_any_network() {
    let mut invalids=vec![];
    for (to,from) in [(Some(12),None),(None,Some(3)),(Some(12),Some(3))] {
        let mut command=add(true); if let BitbucketCommand::Pr { command:PrCommand::Comment { command:CommentCommand::Add { to:t,from:f,.. } } }=&mut command { *t=to; *f=from; } invalids.push(command);
    }
    invalids.push(inline_add("src/example.rs",None,None,true));
    for path in [""," \t","/src/example.rs","./src/example.rs"," src/example.rs","src/example.rs ","src\\example.rs","src/private-path\0.rs","src/private-path\n.rs"] { invalids.push(inline_add(path,Some(12),None,true)); }
    invalids.push(inline_add("src/example.rs",Some(12),Some(3),true));
    invalids.push(inline_add("src/example.rs",Some(0),None,true));
    invalids.push(inline_add("src/example.rs",None,Some(0),true));
    invalids.push(inline_add("src/example.rs",Some(12),Some(0),true));
    let mut fixture=Fixture::new(); fixture.forbid_writes(); fixture.mocks.push(fixture.server.mock("GET",Matcher::Any).expect(0).create());
    for command in invalids { assert_error(&fixture.run(command),2,"invalid_arguments"); } fixture.assert();
}
#[test]
fn comment_edit_changes_content_only_and_retains_parent_inline_and_thread_metadata() {
    let mut fixture=Fixture::new(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
    fixture.sequence(&format!("{ROOT}/pullrequests/7/comments/11"),vec![comment(),edited()]);
    fixture.raw("PUT",&format!("{ROOT}/pullrequests/7/comments/11"),Matcher::Missing,"application/json",200,"{\"id\":11}",Some(comment_body()));
    let out=fixture.run(edit(true)); assert_eq!(out.exit_code,0,"{}",out.value); assert_eq!(out.value["data"]["after"],edited()); fixture.assert();
}
#[test]
fn content_and_metadata_mismatches_are_independent_unverified_observations() {
    let mut afters=vec![];
    for field in ["title","description","draft","reviewers"] { let mut v=updated(); v[field]=pr()[field].clone(); afters.push(v); }
    let mut extra=updated(); extra["reviewers"].as_array_mut().unwrap().push(json!({"uuid":STEP})); afters.push(extra);
    for after in afters {
        let mut fixture=Fixture::new(); fixture.sequence(&format!("{ROOT}/pullrequests/7"),vec![pr(),after.clone()]);
        fixture.raw("PUT",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,"application/json",200,"{\"id\":7}",Some(update_body()));
        let out=fixture.run(update(true)); assert_error(&out,4,"write_not_verified"); assert_eq!(out.value["data"]["verification_error"],"content_mismatch"); assert_eq!(out.value["data"]["after"],after); fixture.assert();
    }
    for field in ["parent","inline","pending","resolution","content","deleted"] {
        let mut after=edited(); after[field]=Value::Null;
        let mut fixture=Fixture::new(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
        fixture.sequence(&format!("{ROOT}/pullrequests/7/comments/11"),vec![comment(),after]);
        fixture.raw("PUT",&format!("{ROOT}/pullrequests/7/comments/11"),Matcher::Missing,"application/json",200,"{\"id\":11}",Some(comment_body()));
        let out=fixture.run(edit(true)); assert_error(&out,4,"write_not_verified"); assert_eq!(out.value["data"]["verification_error"],"content_mismatch"); fixture.assert();
    }
}
#[test]
fn known_id_updates_read_back_once_even_after_http_or_invalid_write_responses() {
    for (status,body,code) in [(400,"provider-private-body","http_error"),(429,"provider-private-body","http_error"),(500,"provider-private-body","http_error"),(201,"{\"id\":7}","http_error"),(200,"bad JSON","invalid_response"),(200,"{\"id\":99,\"error\":\"provider-private-body\"}","invalid_response")] {
        let mut fixture=Fixture::new(); fixture.sequence(&format!("{ROOT}/pullrequests/7"),vec![pr(),updated()]);
        fixture.raw("PUT",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,"application/json",status,body,Some(update_body()));
        let out=fixture.run(update(true)); assert_error(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["write_error"],code); assert_eq!(out.value["data"]["after"],updated());
        assert_eq!(out.value["data"]["verification_error"],Value::Null); assert_eq!(out.value["data"]["verified"],false); fixture.assert();
        assert_eq!(out.value["data"]["resource"], Value::Null);
        assert!(!out.value.to_string().contains("provider-private-body"));
    }
}
#[test]
fn comment_add_unknown_id_never_searches_retries_or_reads_guessed_comment() {
    for (status,body) in [(400,"provider-private-body"),(429,"provider-private-body"),(200,"{\"id\":19}"),(201,"{}"),(201,"bad JSON")] {
        let mut fixture=Fixture::new(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
        fixture.raw("POST",&format!("{ROOT}/pullrequests/7/comments"),Matcher::Missing,"application/json",status,body,Some(comment_body()));
        let out=fixture.run(add(true)); assert_error(&out,4,"write_not_verified"); assert_eq!(out.value["data"]["verification_http_status"],Value::Null); fixture.assert();
    }
}
#[test]
fn comment_add_rejects_readback_reply_or_inline_anchor_or_wrong_content() {
    for (field,value) in [("parent",json!({"id":11})),("inline",json!({"path":"file.rs","to":3})),("content",json!({"raw":"Other"})),("deleted",json!(true)),("pullrequest",json!({"id":99}))] {
        let mut after=added(); after[field]=value;
        let mut fixture=Fixture::new(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
        fixture.raw("POST",&format!("{ROOT}/pullrequests/7/comments"),Matcher::Missing,"application/json",201,"{\"id\":19}",Some(comment_body()));
        fixture.response("GET",&format!("{ROOT}/pullrequests/7/comments/19"),Matcher::Missing,after);
        assert_error(&fixture.run(add(true)),4,"write_not_verified"); fixture.assert();
    }
}
#[test]
fn fresh_preconditions_reject_closed_pr_deleted_comment_and_wrong_identity_before_writes() {
    let mut before=pr(); before["state"]=json!("MERGED");
    let mut fixture=Fixture::new(); fixture.forbid_writes(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,before);
    assert_error(&fixture.run(update(true)),2,"precondition_failed"); fixture.assert();
    for (field,value,code) in [("deleted",json!(true),"precondition_failed"),("id",json!(99),"invalid_response"),("pullrequest",json!({"id":99}),"invalid_response")] {
        let mut before=comment(); before[field]=value;
        let mut fixture=Fixture::new(); fixture.forbid_writes(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr());
        fixture.response("GET",&format!("{ROOT}/pullrequests/7/comments/11"),Matcher::Missing,before);
        assert_error(&fixture.run(edit(true)),if code=="precondition_failed" {2} else {3},code); fixture.assert();
    }
}
#[test]
fn invalid_arguments_and_text_files_fail_before_any_network() {
    let mut invalids=vec![];
    for bad in ["", "private-path/not-uuid", "../private-path"] {
        invalids.push(BitbucketCommand::Pipeline { command:PipelineCommand::Get { workspace:"team".into(),repo:"repo".into(),pipeline_uuid:bad.into() } });
        invalids.push(BitbucketCommand::Pipeline { command:PipelineCommand::Log { workspace:"team".into(),repo:"repo".into(),pipeline_uuid:UUID.into(),step_uuid:bad.into(),range:None } });
    }
    invalids.push(BitbucketCommand::Repo { command:RepoCommand::List { workspace:"../private-path".into(),pagination:pagination() } });
    invalids.push(BitbucketCommand::Branch { command:BranchCommand::Get { workspace:"team".into(),repo:"repo".into(),branch:"bad\0branch".into() } });
    invalids.push(BitbucketCommand::Pipeline { command:PipelineCommand::List { workspace:"team".into(),repo:"repo".into(),pagination:Page {page:0,pagelen:100} } });
    invalids.push(BitbucketCommand::Branch { command:BranchCommand::List { workspace:"team".into(),repo:"repo".into(),pagination:Page {page:1,pagelen:101} } });
    for bad in ["", " \n", "bad\0text"] {
        let mut command=edit(true); if let BitbucketCommand::Pr { command:PrCommand::Comment { command:CommentCommand::Edit {content,..} } }=&mut command { *content=Some(bad.into()); } invalids.push(command);
    }
    for values in [vec!["bad-uuid".into()],vec![UUID.into(),format!("{{{UUID}}}")]] {
        let mut command=update(true); if let BitbucketCommand::Pr { command:PrCommand::Update {reviewer,..} }=&mut command { *reviewer=values; } invalids.push(command);
    }
    let mut empty=update(true); if let BitbucketCommand::Pr { command:PrCommand::Update { title,description,reviewer,draft,.. } }=&mut empty { *title=None; *description=None; reviewer.clear(); *draft=None; } invalids.push(empty);
    let directory=tempfile::tempdir().unwrap();
    for bytes in [vec![0xff],b"bad\0text".to_vec(),b" \n\t".to_vec()] {
        let path=directory.path().join("private-path"); std::fs::write(&path,bytes).unwrap();
        let mut command=add(true); if let BitbucketCommand::Pr { command:PrCommand::Comment { command:CommentCommand::Add {content,content_file,..} } }=&mut command { *content=None; *content_file=Some(path); }
        assert_error(&Fixture::new().run(command),2,"invalid_arguments");
    }
    let mut command=update(true); if let BitbucketCommand::Pr { command:PrCommand::Update {description,description_file,..} }=&mut command { *description=None; *description_file=Some(directory.path().join("missing-private-path")); } invalids.push(command);
    let mut fixture=Fixture::new(); fixture.forbid_writes(); fixture.mocks.push(fixture.server.mock("GET",Matcher::Any).expect(0).create());
    for command in invalids { assert_error(&fixture.run(command),2,"invalid_arguments"); } fixture.assert();
}
#[test]
fn preparation_caches_explicit_files_once_before_resolution_or_network() {
    let directory=tempfile::tempdir().unwrap(); let path=directory.path().join("body"); std::fs::write(&path,"After\n\ttext").unwrap();
    let mut command=edit(false);
    if let BitbucketCommand::Pr { command:PrCommand::Comment { command:CommentCommand::Edit {content,content_file,..} } }=&mut command { *content=None; *content_file=Some(path.clone()); }
    let prepared=prepare_command(command).unwrap_or_else(|error| panic!("{}", error.code)); std::fs::remove_file(path).unwrap();
    let mut fixture=Fixture::new(); fixture.forbid_writes(); fixture.response("GET",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,pr()); fixture.response("GET",&format!("{ROOT}/pullrequests/7/comments/11"),Matcher::Missing,comment());
    let out=dispatch_with(&prepared,&account(),&Transport::for_test(Url::parse(&fixture.server.url()).unwrap(),Duration::from_secs(1)));
    assert_eq!(out.exit_code,0); assert_eq!(out.value["data"]["body"],comment_body()); fixture.assert();
}
#[test]
fn malformed_new_reads_do_not_turn_into_empty_success() {
    for (command,path,value) in [
        (BitbucketCommand::Repo { command:RepoCommand::Get {workspace:"team".into(),repo:"repo".into()} },ROOT.to_owned(),json!({"full_name":"team/repo"})),
        (BitbucketCommand::Branch { command:BranchCommand::Get {workspace:"team".into(),repo:"repo".into(),branch:"main".into()} },format!("{ROOT}/refs/branches/main"),branch_value("other")),
        (BitbucketCommand::Pipeline { command:PipelineCommand::Get {workspace:"team".into(),repo:"repo".into(),pipeline_uuid:UUID.into()} },format!("{ROOT}/pipelines/%7B{UUID}%7D"),json!({"uuid":STEP})),
    ] {
        let mut fixture=Fixture::new(); fixture.response("GET",&path,Matcher::Missing,value); assert_error(&fixture.run(command),3,"invalid_response"); fixture.assert();
    }
    let mut fixture=Fixture::new();
    fixture.mocks.push(fixture.server.mock("GET",log_path().as_str()).with_status(200).with_body(vec![0xff,0xfe]).expect(1).create());
    assert_error(&fixture.run(log()),3,"invalid_response"); fixture.assert();
}
#[test]
fn every_new_catalog_example_parses_and_prepares_offline() {
    for entry in crate::bitbucket::discovery::catalog() {
        let name=entry["name"].as_str().unwrap(); let description=crate::bitbucket::discovery::describe(name).unwrap();
        for example in description["examples"].as_array().unwrap() {
            let argv:Vec<_>=example["argv"].as_array().unwrap().iter().map(|v|v.as_str().unwrap()).collect();
            let cli=crate::cli::Cli::try_parse_from(argv).unwrap(); assert_eq!(cli.operation(),name);
            let crate::cli::Command::Bitbucket { command }=cli.command else { panic!("wrong product") };
            assert!(prepare_command(command).is_ok());
        }
    }
}

#[test]
fn put_timeout_or_disconnect_still_gets_exactly_one_independent_readback() {
    for timeout in [false,true] {
        let listener=TcpListener::bind("127.0.0.1:0").unwrap(); let origin=Url::parse(&format!("http://{}/",listener.local_addr().unwrap())).unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests=Arc::new(Mutex::new(vec![])); let recorded=requests.clone();
        let worker=thread::spawn(move || {
            let deadline=std::time::Instant::now()+Duration::from_secs(3); let mut retained=vec![];
            while recorded.lock().unwrap().len()<3 && std::time::Instant::now()<deadline {
                let (mut stream,_)=match listener.accept() { Ok(v)=>v,Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{thread::sleep(Duration::from_millis(1));continue;},Err(e)=>panic!("accept: {e}") };
                stream.set_nonblocking(false).unwrap(); stream.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
                let mut bytes=vec![]; let mut chunk=[0;1024];
                let header_end=loop { let n=stream.read(&mut chunk).unwrap(); assert_ne!(n,0); bytes.extend_from_slice(&chunk[..n]); if let Some(i)=bytes.windows(4).position(|x|x==b"\r\n\r\n") {break i+4;} };
                let headers=String::from_utf8(bytes[..header_end].to_vec()).unwrap();
                let length=headers.lines().find_map(|line| {let (name,value)=line.split_once(':')?; name.eq_ignore_ascii_case("content-length").then(||value.trim().parse::<usize>().unwrap())}).unwrap_or(0);
                while bytes.len()<header_end+length {let n=stream.read(&mut chunk).unwrap(); assert_ne!(n,0);bytes.extend_from_slice(&chunk[..n]);}
                assert!(headers.to_ascii_lowercase().contains(&format!("authorization: {BASIC}").to_ascii_lowercase()));
                let method=headers.split_whitespace().next().unwrap().to_owned(); let path=headers.split_whitespace().nth(1).unwrap().to_owned();
                recorded.lock().unwrap().push((method.clone(),path));
                if method=="PUT" {
                    assert_eq!(serde_json::from_slice::<Value>(&bytes[header_end..]).unwrap(),update_body());
                    if timeout { retained.push(stream); } continue;
                }
                let count=recorded.lock().unwrap().len(); let body=if count==1 {pr()} else {updated()}.to_string();
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
        });
        let prepared=prepare_command(update(true)).unwrap_or_else(|error| panic!("{}", error.code));
        let out=dispatch_with(&prepared,&account(),&Transport::for_test(origin,Duration::from_millis(100)));
        worker.join().unwrap(); assert_error(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["write_error"],if timeout {"timeout"} else {"request"});
        assert_eq!(out.value["data"]["after"],updated()); assert_eq!(out.value["data"]["verified"],false);
        assert_eq!(*requests.lock().unwrap(),vec![("GET".to_owned(),format!("{ROOT}/pullrequests/7")),("PUT".to_owned(),format!("{ROOT}/pullrequests/7")),("GET".to_owned(),format!("{ROOT}/pullrequests/7"))]);
    }
}

#[test]
fn explicit_log_ranges_preserve_partial_status_and_content_range_without_truncation() {
    for range in ["bytes=0-4","bytes=0-","bytes=-5"] {
        let mut fixture=Fixture::new(); let mut command=log();
        if let BitbucketCommand::Pipeline { command:PipelineCommand::Log {range:requested,..} }=&mut command { *requested=Some(range.into()); }
        fixture.mocks.push(fixture.server.mock("GET",log_path().as_str()).match_header("authorization",BASIC)
            .match_header("range",range).match_header("accept","text/plain").match_query(Matcher::Missing)
            .with_status(206).with_header("content-range","bytes 0-4/10").with_body("hello").expect(1).create());
        let out=fixture.run(command); assert_eq!(out.exit_code,0,"{}",out.value);
        assert_eq!(out.value["data"]["text"],"hello"); assert_eq!(out.value["data"]["http_status"],206);
        assert_eq!(out.value["data"]["content_range"],"bytes 0-4/10"); assert_eq!(out.value["data"]["range"],range); fixture.assert();
    }
    let mut fixture=Fixture::new(); let mut command=log();
    if let BitbucketCommand::Pipeline { command:PipelineCommand::Log {range,..} }=&mut command { *range=Some("bytes=0-4".into()); }
    fixture.mocks.push(fixture.server.mock("GET",log_path().as_str()).match_header("range","bytes=0-4")
        .with_status(200).with_body("full log retained").expect(1).create());
    let out=fixture.run(command); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"]["http_status"],200);
    assert_eq!(out.value["data"]["text"],"full log retained"); assert_eq!(out.value["data"]["content_range"],Value::Null); fixture.assert();
}
#[test]
fn malformed_log_ranges_fail_before_network_and_unsolicited_partial_results_fail() {
    let mut fixture=Fixture::new(); fixture.forbid_writes();
    fixture.mocks.push(fixture.server.mock("GET",Matcher::Any).expect(0).create());
    for bad in ["","bytes=","bytes=-","bytes=-0","bytes=5-1","bytes=a-4","bytes=0-4,8-9","bytes= 0-4","bytes=0-4\r\nx:y","bytes=18446744073709551616-","items=0-4"] {
        let mut command=log(); if let BitbucketCommand::Pipeline { command:PipelineCommand::Log {range,..} }=&mut command { *range=Some(bad.into()); }
        assert_error(&fixture.run(command),2,"invalid_arguments");
    }
    fixture.assert();
    let mut fixture=Fixture::new();
    fixture.raw("GET",&log_path(),Matcher::Missing,"text/plain",206,"not silently accepted",None);
    assert_error(&fixture.run(log()),3,"http_error"); fixture.assert();
    let mut fixture=Fixture::new(); let mut command=log();
    if let BitbucketCommand::Pipeline { command:PipelineCommand::Log {range,..} }=&mut command { *range=Some("bytes=0-4".into()); }
    fixture.raw("GET",&log_path(),Matcher::Missing,"text/plain",206,"hello",None);
    assert_error(&fixture.run(command),3,"invalid_response"); fixture.assert();
}

#[test]
fn known_id_write_keeps_post_observation_when_readback_fails_or_has_wrong_identity() {
    for (status,after) in [(500,json!({"error":"provider-private-body"})),(200,json!({"id":99,"state":"OPEN","title":"After"}))] {
        let mut fixture=Fixture::new();
        let statuses=Arc::new(std::sync::atomic::AtomicUsize::new(0)); let codes=statuses.clone();
        let bodies=Arc::new(Mutex::new(vec![pr(),after].into_iter()));
        fixture.mocks.push(fixture.server.mock("GET",format!("{ROOT}/pullrequests/7").as_str())
            .match_header("authorization",BASIC)
            .with_status_code_from_request(move |_| if codes.fetch_add(1,std::sync::atomic::Ordering::SeqCst)==0 {200} else {status})
            .with_body_from_request(move |_| bodies.lock().unwrap().next().expect("unexpected read retry").to_string().into_bytes())
            .expect(2).create());
        fixture.raw("PUT",&format!("{ROOT}/pullrequests/7"),Matcher::Missing,"application/json",200,"{\"id\":7}",Some(update_body()));
        let out=fixture.run(update(true)); assert_error(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["write_http_status"],200); assert_eq!(out.value["data"]["write_error"],Value::Null);
        assert_eq!(out.value["data"]["verification_http_status"],status);
        assert_eq!(out.value["data"]["verification_error"],if status==500 {"http_error"} else {"invalid_response"});
        assert_eq!(out.value["data"]["verified"],false); fixture.assert();
    }
}

#[test]
fn log_transport_timeout_or_disconnect_is_redacted_and_not_retried() {
    for timeout in [false,true] {
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        let origin=Url::parse(&format!("http://{}/",listener.local_addr().unwrap())).unwrap();
        let worker=thread::spawn(move || {
            let (mut stream,_)=listener.accept().unwrap(); stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let mut bytes=vec![]; let mut chunk=[0;1024];
            while !bytes.windows(4).any(|x|x==b"\r\n\r\n") {
                let n=stream.read(&mut chunk).unwrap(); assert_ne!(n,0); bytes.extend_from_slice(&chunk[..n]);
            }
            let headers=String::from_utf8(bytes).unwrap();
            assert!(headers.starts_with(&format!("GET {} ",log_path())));
            assert!(headers.to_ascii_lowercase().contains(&format!("authorization: {BASIC}").to_ascii_lowercase()));
            if !timeout { drop(stream); }
            thread::sleep(Duration::from_millis(150));
            listener.set_nonblocking(true).unwrap();
            assert!(matches!(listener.accept(),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
        });
        let prepared=prepare_command(log()).unwrap_or_else(|error| panic!("{}", error.code));
        let out=dispatch_with(&prepared,&account(),&Transport::for_test(origin,Duration::from_millis(50)));
        assert_error(&out,3,"transport_error"); worker.join().unwrap();
    }
}
