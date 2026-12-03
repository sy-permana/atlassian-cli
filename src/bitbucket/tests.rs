use super::*;
use mockito::{Matcher, Mock, Server, ServerGuard};
use std::{io::{Read, Write}, net::{TcpListener, TcpStream}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, thread, time::Instant};

const ROOT: &str = "/2.0/repositories/team/repo";
const BASIC: &str = "Basic cm9ib3RAZXhhbXBsZS5jb206c3ludGhldGljLXRva2Vu";
const REVIEWER: &str = "11111111-1111-4111-8111-111111111111";
fn account() -> Account { Account { email:"robot@example.com".into(), token:"synthetic-token".into() } }
fn get() -> PrCommand { PrCommand::Get { workspace:"team".into(), repo:"repo".into(), pr_id:7 } }
fn comments(page: u32, pagelen: u16) -> PrCommand {
    PrCommand::Comments { workspace:"team".into(), repo:"repo".into(), pr_id:7, page, pagelen }
}
fn create(execute: bool) -> PrCommand {
    PrCommand::Create { workspace:"team".into(), repo:"repo".into(), source:"feature/topic".into(),
        destination:"main".into(), title:"A title".into(), description:Some("Description\n\ttext".into()),
        description_file:None, reviewer:vec![REVIEWER.into()], draft:true, close_source_branch:false, execute }
}
fn reply(execute: bool) -> PrCommand {
    PrCommand::Reply { workspace:"team".into(), repo:"repo".into(), pr_id:7, parent_id:11,
        content:Some("Reply\n\ttext".into()), content_file:None, execute }
}
fn pr() -> Value {
    json!({"id":7,"title":"A title","state":"MERGED","description":"Description\n\ttext",
        "source":{"branch":{"name":"feature/topic"}},"destination":{"branch":{"name":"main"}},
        "draft":true,"close_source_branch":false,"reviewers":[{"uuid":format!("{{{REVIEWER}}}")}]})
}
fn parent() -> Value { json!({"id":11,"deleted":false,"pullrequest":{"id":7},"content":{"raw":"Parent"},"inline":{"path":"file.rs","to":8}}) }
fn posted_reply() -> Value { json!({"id":19,"deleted":false,"pullrequest":{"id":7},"parent":{"id":11},"content":{"raw":"Reply\n\ttext"}}) }
fn branch_value(name: &str, hash: &str) -> Value { json!({"name":name,"target":{"hash":hash}}) }
fn create_body() -> Value {
    json!({"title":"A title","description":"Description\n\ttext","source":{"branch":{"name":"feature/topic"}},
        "destination":{"branch":{"name":"main"}},"reviewers":[{"uuid":format!("{{{REVIEWER}}}")}],"draft":true,"close_source_branch":false})
}
fn reply_body() -> Value { json!({"content":{"raw":"Reply\n\ttext"},"parent":{"id":11}}) }
fn assert_error(out: &Outcome, exit: u8, code: &str) {
    assert_eq!(out.exit_code, exit, "{}", out.value);
    assert_eq!(out.value["ok"], false);
    assert_eq!(out.value["error"]["code"], code);
    let rendered = out.value.to_string();
    for secret in ["synthetic-token", BASIC, "provider-private-body", "private-path"] {
        assert!(!rendered.contains(secret), "unexpected private diagnostic: {rendered}");
    }
}
struct Fixture { server: ServerGuard, mocks: Vec<Mock> }
impl Fixture {
    fn new() -> Self { Self { server:Server::new(), mocks:vec![] } }
    fn response(&mut self, method: &str, path: &str, status: usize, value: Value) {
        self.raw(method, path, status, &value.to_string(), None);
    }
    fn raw(&mut self, method: &str, path: &str, status: usize, body: &str, expected_body: Option<Value>) {
        let mut mock = self.server.mock(method, format!("{ROOT}{path}").as_str())
            .match_header("authorization", BASIC).match_header("accept", "application/json")
            .match_query(Matcher::Missing);
        if let Some(body) = expected_body {
            mock = mock.match_header("content-type", "application/json").match_body(Matcher::Json(body));
        }
        self.mocks.push(mock.with_status(status).with_header("content-type", "application/json").with_body(body).expect(1).create());
    }
    fn create_preflight(&mut self) {
        self.response("GET", "/refs/branches/feature%2Ftopic", 200, branch_value("feature/topic", "source-hash"));
        self.response("GET", "/refs/branches/main", 200, branch_value("main", "destination-hash"));
    }
    fn reply_preflight(&mut self) {
        self.response("GET", "/pullrequests/7", 200, pr());
        self.response("GET", "/pullrequests/7/comments/11", 200, parent());
    }
    fn post(&mut self, is_create: bool, status: usize, value: Value) {
        self.raw("POST", if is_create { "/pullrequests" } else { "/pullrequests/7/comments" }, status,
            &value.to_string(), Some(if is_create { create_body() } else { reply_body() }));
    }
    fn forbid(&mut self, method: &str, path: Matcher) {
        self.mocks.push(self.server.mock(method, path).match_query(Matcher::Any).expect(0).create());
    }
    fn no_post(&mut self) { self.forbid("POST", Matcher::Any); }
    fn run(&self, command: &PrCommand) -> Outcome {
        run_with(command, &account(), &Transport::for_test(Url::parse(&self.server.url()).unwrap(), Duration::from_secs(1)))
    }
    fn assert(&self) { for mock in &self.mocks { mock.assert(); } }
}

#[test]
fn local_validation_prevents_all_requests() {
    let mut commands = vec![comments(0,100),comments(1,0),comments(1,101)];
    for value in ["", " ", ".", "..", "a/b", "a\\b", "x\n"] {
        commands.push(PrCommand::Get { workspace:value.into(), repo:"repo".into(), pr_id:7 });
        commands.push(PrCommand::Get { workspace:"team".into(), repo:value.into(), pr_id:7 });
    }
    commands.push(PrCommand::Get { workspace:"team".into(), repo:"repo".into(), pr_id:0 });
    for (pr_id,parent_id) in [(0,11),(7,0)] {
        let mut command = reply(true);
        if let PrCommand::Reply { pr_id:pr, parent_id:parent, .. } = &mut command { *pr=pr_id; *parent=parent_id; }
        commands.push(command);
    }
    for title_value in ["", " \t", "bad\nline", "bad\rline", "bad\tline", "bad\u{7f}"] {
        let mut command=create(true);
        if let PrCommand::Create { title, .. }=&mut command { *title=title_value.into(); }
        commands.push(command);
    }
    for source_value in ["", ".", "..", "main", "bad\u{0}", "bad\\branch"] {
        let mut command=create(true);
        if let PrCommand::Create { source, .. }=&mut command { *source=source_value.into(); }
        commands.push(command);
    }
    for reviewers in [vec!["bad".into()], vec![REVIEWER.into(),format!("{{{REVIEWER}}}")]] {
        let mut command=create(true);
        if let PrCommand::Create { reviewer, .. }=&mut command { *reviewer=reviewers; }
        commands.push(command);
    }
    for content_value in [None,Some(""),Some(" \n\t"),Some("bad\u{1b}")] {
        let mut command=reply(true);
        if let PrCommand::Reply { content, .. }=&mut command { *content=content_value.map(str::to_owned); }
        commands.push(command);
    }
    let mut both=create(true);
    if let PrCommand::Create { description_file, .. }=&mut both { *description_file=Some("private-path".into()); }
    commands.push(both);
    let mut both=reply(true);
    if let PrCommand::Reply { content_file, .. }=&mut both { *content_file=Some("private-path".into()); }
    commands.push(both);
    let mut bad_description=create(true);
    if let PrCommand::Create { description, .. }=&mut bad_description { *description=Some("bad\u{0}".into()); }
    commands.push(bad_description);
    let mut fixture=Fixture::new(); fixture.forbid("GET",Matcher::Any); fixture.no_post();
    for command in commands { assert_error(&fixture.run(&command),2,"invalid_arguments"); }
    fixture.assert();
}

#[test]
fn text_files_are_raw_utf8_and_invalid_files_fail_before_network() {
    let dir=tempfile::tempdir().unwrap();
    for bytes in [vec![0xff],b"\n\t ".to_vec(),b"bad\0text".to_vec()] {
        let path=dir.path().join("private-path"); std::fs::write(&path,bytes).unwrap();
        let mut command=reply(true);
        if let PrCommand::Reply { content, content_file, .. }=&mut command { *content=None; *content_file=Some(path); }
        let mut fixture=Fixture::new(); fixture.forbid("GET",Matcher::Any); fixture.no_post();
        assert_error(&fixture.run(&command),2,"invalid_arguments"); fixture.assert();
    }
    let mut command=create(true);
    if let PrCommand::Create { description, description_file, .. }=&mut command {
        *description=None; *description_file=Some(dir.path().join("missing-private-path"));
    }
    let mut fixture=Fixture::new(); fixture.forbid("GET",Matcher::Any); fixture.no_post();
    assert_error(&fixture.run(&command),2,"invalid_arguments"); fixture.assert();
    let path=dir.path().join("body"); std::fs::write(&path,"Reply\n\ttext").unwrap();
    let mut command=reply(false);
    if let PrCommand::Reply { content, content_file, .. }=&mut command { *content=None; *content_file=Some(path); }
    let mut fixture=Fixture::new(); fixture.reply_preflight(); fixture.no_post();
    let out=fixture.run(&command); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"]["body"],reply_body()); fixture.assert();
    let path=dir.path().join("empty-description"); std::fs::write(&path,"").unwrap();
    let mut command=create(false);
    if let PrCommand::Create { description, description_file, .. }=&mut command { *description=None; *description_file=Some(path); }
    let mut fixture=Fixture::new(); fixture.create_preflight(); fixture.no_post();
    let out=fixture.run(&command); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"]["body"]["description"],""); fixture.assert();
}

#[test]
fn get_preserves_full_provider_object_and_optional_description() {
    for description in [Value::Null,json!(""),json!("Long\nDescription")] {
        let mut value=pr(); value["description"]=description; value["custom"]=json!({"kept":true});
        let mut fixture=Fixture::new(); fixture.response("GET","/pullrequests/7",200,value.clone());
        let out=fixture.run(&get()); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"],value); fixture.assert();
    }
}

#[test]
fn read_http_errors_do_not_retry_or_leak_provider_errors() {
    for status in [201,204,301,400,401,403,404,429,500] {
        let mut fixture=Fixture::new(); fixture.response("GET","/pullrequests/7",status,json!({"message":"provider-private-body synthetic-token"}));
        let out=fixture.run(&get()); assert_error(&out,3,"http_error"); assert_eq!(out.value["error"]["http_status"],status); fixture.assert();
    }
}

#[test]
fn malformed_reads_are_not_successful_empty_objects() {
    for body in ["provider-private-body", "[]", "null", "{}", "{\"id\":0,\"title\":\"title\",\"state\":\"OPEN\"}",
        "{\"id\":8,\"title\":\"title\",\"state\":\"OPEN\"}","{\"id\":7,\"title\":null,\"state\":\"OPEN\"}",
        "{\"id\":7,\"title\":\"title\"}","{\"id\":7,\"title\":\"title\",\"state\":\"OPEN\",\"description\":5}"] {
        let mut fixture=Fixture::new(); fixture.raw("GET","/pullrequests/7",200,body,None);
        assert_error(&fixture.run(&get()),3,"invalid_response"); fixture.assert();
    }
}

#[test]
fn comments_preserve_threads_deleted_entries_and_pagination_without_following_urls() {
    for values in [json!([]),json!([parent(),posted_reply(),{"id":20,"deleted":true,"parent":{"id":11},"inline":{"path":"file.rs","to":3}}])] {
        let mut fixture=Fixture::new();
        let value=json!({"values":values,"page":3,"pagelen":2,"size":8,"next":format!("{}/must-not-follow",fixture.server.url()),"previous":"https://foreign.invalid/private"});
        fixture.mocks.push(fixture.server.mock("GET",format!("{ROOT}/pullrequests/7/comments").as_str())
            .match_header("authorization",BASIC).match_query(Matcher::AllOf(vec![Matcher::UrlEncoded("page".into(),"3".into()),Matcher::UrlEncoded("pagelen".into(),"2".into())]))
            .with_status(200).with_body(value.to_string()).expect(1).create());
        fixture.forbid("GET",Matcher::Exact("/must-not-follow".into()));
        let out=fixture.run(&comments(3,2)); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"],value); fixture.assert();
    }
}

#[test]
fn comments_require_positive_identities_but_allow_empty_deleted_bodies() {
    for value in [json!({}),json!({"values":null}),json!({"values":[{}]}),json!({"values":[{"id":0}]}),json!({"values":[{"id":"1"}]}),json!({"values":[{"id":1,"pullrequest":{"id":8}}]})] {
        let mut fixture=Fixture::new();
        fixture.mocks.push(fixture.server.mock("GET",format!("{ROOT}/pullrequests/7/comments").as_str()).match_query(Matcher::Any)
            .with_status(200).with_body(value.to_string()).expect(1).create());
        assert_error(&fixture.run(&comments(1,100)),3,"invalid_response"); fixture.assert();
    }
}

#[test]
fn segments_and_slash_containing_branches_are_encoded_once() {
    let mut fixture=Fixture::new();
    let command=PrCommand::Get {workspace:"te am%?#".into(),repo:"répo".into(),pr_id:7};
    fixture.mocks.push(fixture.server.mock("GET","/2.0/repositories/te%20am%25%3F%23/r%C3%A9po/pullrequests/7")
        .match_header("authorization",BASIC).with_status(200).with_body(pr().to_string()).expect(1).create());
    assert_eq!(fixture.run(&command).exit_code,0); fixture.assert();
    let mut fixture=Fixture::new();
    let branch="feature/a b%?#";
    let mut command=create(false);
    if let PrCommand::Create { source, .. }=&mut command { *source=branch.into(); }
    fixture.response("GET","/refs/branches/feature%2Fa%20b%25%3F%23",200,branch_value(branch,"hash"));
    fixture.response("GET","/refs/branches/main",200,branch_value("main","hash2")); fixture.no_post();
    let out=fixture.run(&command); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"]["body"]["source"]["branch"]["name"],branch); fixture.assert();
}

#[test]
fn origin_scoped_auth_and_redirects_never_contact_other_targets() {
    let mut foreign=Fixture::new(); foreign.forbid("GET",Matcher::Any); foreign.no_post();
    let local=Fixture::new(); let transport=Transport::for_test(Url::parse(&local.server.url()).unwrap(),Duration::from_secs(1));
    let url=Url::parse(&foreign.server.url()).unwrap();
    let failure=transport.get(url.clone(),&account()).err().unwrap(); assert_eq!(failure.code,"configuration");
    assert_eq!(transport.post(url,&account(),&json!({})).error,Some("request")); foreign.assert();
    let mut fixture=Fixture::new();
    fixture.mocks.push(fixture.server.mock("GET",format!("{ROOT}/pullrequests/7").as_str()).with_status(302)
        .with_header("location",&format!("{}/redirected",foreign.server.url())).expect(1).create());
    assert_error(&fixture.run(&get()),3,"http_error"); fixture.assert(); foreign.assert();
    let mut fixture=Fixture::new(); fixture.create_preflight();
    fixture.mocks.push(fixture.server.mock("POST",format!("{ROOT}/pullrequests").as_str()).match_body(Matcher::Json(create_body()))
        .with_status(307).with_header("location",&format!("{}/redirected",foreign.server.url())).expect(1).create());
    let out=fixture.run(&create(true)); assert_error(&out,4,"write_not_verified"); assert_eq!(out.value["data"]["post_http_status"],307);
    fixture.assert(); foreign.assert();
}

#[test]
fn previews_observe_branches_and_parent_but_never_post() {
    let mut fixture=Fixture::new(); fixture.create_preflight(); fixture.no_post();
    let out=fixture.run(&create(false)); assert_eq!(out.exit_code,0);
    let data=&out.value["data"]; assert_eq!(data["body"],create_body()); assert_eq!(data["mode"],"preview");
    assert_eq!(data["preflight"]["source"]["target"]["hash"],"source-hash");
    assert_eq!(data["preflight"]["destination"]["target"]["hash"],"destination-hash");
    for key in ["post_http_status","post_error","resource","after","verification_http_status","verification_error","pr_id","parent_id"] { assert!(data[key].is_null(),"{key}"); }
    assert_eq!(data["post_attempted"],false); assert_eq!(data["verified"],false); fixture.assert();
    let mut fixture=Fixture::new(); fixture.reply_preflight(); fixture.no_post();
    let out=fixture.run(&reply(false)); assert_eq!(out.exit_code,0); assert_eq!(out.value["data"]["body"],reply_body());
    assert_eq!(out.value["data"]["preflight"]["pull_request"]["state"],"MERGED");
    assert_eq!(out.value["data"]["preflight"]["parent"],parent()); assert_eq!(out.value["data"]["pr_id"],7);
    assert_eq!(out.value["data"]["parent_id"],11); assert_eq!(out.value["data"]["post_attempted"],false); fixture.assert();
}

#[test]
fn omitted_description_and_reviewers_do_not_invent_description_or_close_branch() {
    let mut command=create(false);
    if let PrCommand::Create { description,reviewer,draft,.. }=&mut command { *description=None; reviewer.clear(); *draft=false; }
    let mut fixture=Fixture::new(); fixture.create_preflight(); fixture.no_post();
    let out=fixture.run(&command); assert_eq!(out.exit_code,0);
    let body=&out.value["data"]["body"]; assert!(body.get("description").is_none()); assert_eq!(body["close_source_branch"],false);
    assert_eq!(body["draft"],false); assert!(body.get("reviewers").is_none()); fixture.assert();
}

#[test]
fn missing_or_malformed_branches_stop_before_post() {
    for (status,value) in [(404,json!({"message":"provider-private-body"})),(200,json!({"name":"wrong","target":{"hash":"hash"}})),
        (200,json!({"name":"feature/topic"})),(200,branch_value("feature/topic",""))] {
        let mut fixture=Fixture::new(); fixture.response("GET","/refs/branches/feature%2Ftopic",status,value); fixture.no_post();
        fixture.forbid("GET",Matcher::Exact(format!("{ROOT}/refs/branches/main")));
        assert_error(&fixture.run(&create(true)),3,if status==200 {"invalid_response"} else {"http_error"}); fixture.assert();
    }
    let mut fixture=Fixture::new(); fixture.response("GET","/refs/branches/feature%2Ftopic",200,branch_value("feature/topic","hash"));
    fixture.response("GET","/refs/branches/main",404,json!({"message":"provider-private-body"})); fixture.no_post();
    assert_error(&fixture.run(&create(true)),3,"http_error"); fixture.assert();
}

#[test]
fn reply_requires_matching_pr_and_live_matching_parent() {
    for value in [json!({"id":8,"title":"title","state":"OPEN"}),json!({"id":7,"title":"title"})] {
        let mut fixture=Fixture::new(); fixture.response("GET","/pullrequests/7",200,value); fixture.no_post();
        assert_error(&fixture.run(&reply(true)),3,"invalid_response"); fixture.assert();
    }
    for (status,value,exit,code) in [(404,json!({"error":"provider-private-body"}),3,"http_error"),
        (200,json!({"id":12,"deleted":false}),3,"invalid_response"),
        (200,json!({"id":11,"deleted":false,"pullrequest":{"id":8}}),3,"invalid_response"),
        (200,json!({"id":11}),3,"invalid_response"),(200,json!({"id":11,"deleted":true}),2,"precondition_failed")] {
        let mut fixture=Fixture::new(); fixture.response("GET","/pullrequests/7",200,pr());
        fixture.response("GET","/pullrequests/7/comments/11",status,value); fixture.no_post();
        assert_error(&fixture.run(&reply(true)),exit,code); fixture.assert();
    }
}

#[test]
fn create_and_reply_execute_once_and_get_only_constructed_resource_path() {
    for is_create in [true,false] {
        let mut fixture=Fixture::new(); let mut foreign=Fixture::new(); foreign.forbid("GET",Matcher::Any);
        if is_create { fixture.create_preflight(); } else { fixture.reply_preflight(); }
        let mut resource=if is_create {json!({"id":7})} else {json!({"id":19})};
        resource["links"]=json!({"self":{"href":format!("{}/private",foreign.server.url())}});
        fixture.post(is_create,201,resource.clone());
        let mut after=if is_create {pr()} else {posted_reply()};
        if is_create { after["reviewers"].as_array_mut().unwrap().push(json!({"uuid":"22222222-2222-4222-8222-222222222222"})); }
        fixture.response("GET",if is_create {"/pullrequests/7"} else {"/pullrequests/7/comments/19"},200,after.clone());
        let out=fixture.run(&if is_create {create(true)} else {reply(true)});
        assert_eq!(out.exit_code,0,"{}",out.value); let data=&out.value["data"];
        assert_eq!(data["mode"],"execute"); assert_eq!(data["post_attempted"],true); assert_eq!(data["post_http_status"],201);
        assert!(data["post_error"].is_null()); assert_eq!(data["resource"],resource); assert_eq!(data["after"],after);
        assert_eq!(data["verification_http_status"],200); assert!(data["verification_error"].is_null()); assert_eq!(data["verified"],true);
        fixture.assert(); foreign.assert();
    }
}

#[test]
fn execution_refreshes_preflight_instead_of_using_preview_observations() {
    let mut preview=Fixture::new(); preview.create_preflight(); preview.no_post();
    assert_eq!(preview.run(&create(false)).exit_code,0); preview.assert();
    let mut execute=Fixture::new(); execute.response("GET","/refs/branches/feature%2Ftopic",404,json!({})); execute.no_post();
    assert_error(&execute.run(&create(true)),3,"http_error"); execute.assert();
    let mut preview=Fixture::new(); preview.reply_preflight(); preview.no_post();
    assert_eq!(preview.run(&reply(false)).exit_code,0); preview.assert();
    let mut execute=Fixture::new(); execute.response("GET","/pullrequests/7",200,pr());
    let mut deleted=parent(); deleted["deleted"]=json!(true);
    execute.response("GET","/pullrequests/7/comments/11",200,deleted); execute.no_post();
    assert_error(&execute.run(&reply(true)),2,"precondition_failed"); execute.assert();
}

#[test]
fn non201_posts_are_uncertain_without_readback_search_or_retry() {
    for is_create in [true,false] {
        for status in [200,202,204,400,429,500] {
            let mut fixture=Fixture::new();
            if is_create { fixture.create_preflight(); } else { fixture.reply_preflight(); }
            fixture.post(is_create,status,json!({"id":99,"error":"provider-private-body synthetic-token"}));
            fixture.forbid("GET",Matcher::Regex(".*/(99|19)$".into()));
            let out=fixture.run(&if is_create {create(true)} else {reply(true)}); assert_error(&out,4,"write_not_verified");
            let data=&out.value["data"]; assert_eq!(data["post_attempted"],true); assert_eq!(data["post_http_status"],status);
            assert_eq!(data["post_error"],"http_error"); assert!(data["resource"].is_null()); assert!(data["after"].is_null());
            assert!(data["verification_http_status"].is_null()); assert!(data["verification_error"].is_null()); assert_eq!(data["verified"],false); fixture.assert();
        }
    }
}

#[test]
fn malformed_201_or_unusable_identity_does_not_trigger_guessing() {
    for body in ["provider-private-body", "null", "[]", "{}", "{\"id\":0}", "{\"id\":-1}", "{\"id\":\"7\"}", "{\"id\":1.5}"] {
        let mut fixture=Fixture::new(); fixture.create_preflight();
        fixture.raw("POST","/pullrequests",201,body,Some(create_body()));
        fixture.forbid("GET",Matcher::Regex(".*/pullrequests.*".into()));
        let out=fixture.run(&create(true)); assert_error(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["post_http_status"],201); assert_eq!(out.value["data"]["post_error"],"invalid_response");
        assert!(out.value["data"]["resource"].is_null()); assert!(out.value["data"]["verification_http_status"].is_null()); fixture.assert();
    }
}

#[test]
fn valid_created_id_is_read_back_even_when_post_fields_are_incomplete() {
    let mut fixture=Fixture::new(); fixture.create_preflight(); fixture.post(true,201,json!({"id":7}));
    fixture.response("GET","/pullrequests/7",200,pr()); assert_eq!(fixture.run(&create(true)).exit_code,0); fixture.assert();
}

#[test]
fn successful_post_requires_valid_matching_readback() {
    for is_create in [true,false] {
        for status in [403,404,429,500] {
            let mut fixture=Fixture::new(); if is_create {fixture.create_preflight();} else {fixture.reply_preflight();}
            fixture.post(is_create,201,json!({"id":if is_create {7} else {19}}));
            fixture.response("GET",if is_create {"/pullrequests/7"} else {"/pullrequests/7/comments/19"},status,json!({"error":"provider-private-body"}));
            let out=fixture.run(&if is_create {create(true)} else {reply(true)}); assert_error(&out,4,"write_not_verified");
            let data=&out.value["data"]; assert!(data["post_error"].is_null()); assert_eq!(data["post_http_status"],201);
            assert_eq!(data["verification_http_status"],status); assert_eq!(data["verification_error"],"http_error"); assert!(data["after"].is_null()); fixture.assert();
        }
    }
    for body in ["provider-private-body","{}","{\"error\":\"provider-private-body synthetic-token\"}","{\"id\":8,\"title\":\"A title\",\"state\":\"OPEN\"}"] {
        let mut fixture=Fixture::new(); fixture.create_preflight(); fixture.post(true,201,json!({"id":7}));
        fixture.raw("GET","/pullrequests/7",200,body,None);
        let out=fixture.run(&create(true)); assert_error(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["verification_error"],"invalid_response"); assert_eq!(out.value["data"]["verification_http_status"],200);
        assert!(out.value["data"]["after"].is_null()); fixture.assert();
    }
}

#[test]
fn every_requested_create_content_field_is_verified() {
    let mut cases=vec![];
    for (path,value) in [("/title",json!("different")),("/description",json!("different")),("/draft",json!(false)),
        ("/close_source_branch",json!(true)),("/source/branch/name",json!("wrong")),("/destination/branch/name",json!("wrong")),
        ("/reviewers",json!([])),("/reviewers",json!([{"uuid":"not-a-uuid"}]))] {
        let mut after=pr(); *after.pointer_mut(path).unwrap()=value; cases.push(after);
    }
    let mut missing=pr(); missing.as_object_mut().unwrap().remove("draft"); cases.push(missing);
    for after in cases {
        let mut fixture=Fixture::new(); fixture.create_preflight(); fixture.post(true,201,json!({"id":7}));
        fixture.response("GET","/pullrequests/7",200,after.clone());
        let out=fixture.run(&create(true)); assert_error(&out,4,"write_not_verified"); assert_eq!(out.value["data"]["after"],after);
        assert_eq!(out.value["data"]["verification_error"],"content_mismatch"); fixture.assert();
    }
}

#[test]
fn reply_readback_requires_exact_parent_raw_content_and_nondeleted_identity() {
    for (path,value,error) in [("/parent/id",json!(12),"content_mismatch"),("/content/raw",json!("different"),"content_mismatch"),
        ("/deleted",json!(true),"content_mismatch"),("/id",json!(20),"invalid_response"),("/pullrequest/id",json!(8),"invalid_response")] {
        let mut after=posted_reply(); *after.pointer_mut(path).unwrap()=value;
        let mut fixture=Fixture::new(); fixture.reply_preflight(); fixture.post(false,201,json!({"id":19}));
        fixture.response("GET","/pullrequests/7/comments/19",200,after.clone());
        let out=fixture.run(&reply(true)); assert_error(&out,4,"write_not_verified");
        if error == "invalid_response" { assert!(out.value["data"]["after"].is_null()); }
        else { assert_eq!(out.value["data"]["after"],after); }
        assert_eq!(out.value["data"]["verification_error"],error); fixture.assert();
    }
}

#[derive(Clone, Copy)]
enum BreakAt { ReadTimeout, ReadDisconnect, PostTimeout, PostDisconnect, PostBodyTimeout, VerificationDisconnect }
struct SocketFixture {
    origin: Url,
    requests: Arc<Mutex<Vec<(String,String)>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl SocketFixture {
    fn new(failure: BreakAt, is_create: bool) -> Self {
        let listener=TcpListener::bind("127.0.0.1:0").unwrap(); listener.set_nonblocking(true).unwrap();
        let origin=Url::parse(&format!("http://{}/",listener.local_addr().unwrap())).unwrap();
        let requests=Arc::new(Mutex::new(vec![])); let recorded=requests.clone();
        let stop=Arc::new(AtomicBool::new(false)); let finished=stop.clone();
        let worker=thread::spawn(move || {
            let deadline=Instant::now()+Duration::from_secs(3); let mut retained=vec![];
            while !finished.load(Ordering::SeqCst) && Instant::now()<deadline {
                let (mut stream,_)=match listener.accept() {
                    Ok(pair)=>pair,
                    Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{thread::sleep(Duration::from_millis(1));continue;},
                    Err(e)=>panic!("fixture accept: {e}"),
                };
                // Accepted sockets can inherit the listener's nonblocking mode on macOS.
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
                let (method,path,headers,body)=read_request(&mut stream);
                recorded.lock().unwrap().push((method.clone(),path.clone()));
                assert!(headers.to_ascii_lowercase().contains(&format!("authorization: {BASIC}").to_ascii_lowercase()));
                if matches!(failure,BreakAt::ReadTimeout) {retained.push(stream);continue;}
                if matches!(failure,BreakAt::ReadDisconnect) {continue;}
                let (status,value)=if method=="POST" {
                    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(),if is_create {create_body()} else {reply_body()});
                    match failure {
                        BreakAt::PostTimeout=>{retained.push(stream);continue;},
                        BreakAt::PostDisconnect=>continue,
                        BreakAt::PostBodyTimeout=>{
                            stream.write_all(b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{").unwrap();
                            retained.push(stream);continue;
                        },
                        _=>(201,json!({"id":if is_create {7} else {19}})),
                    }
                } else if path.ends_with("/refs/branches/feature%2Ftopic") {(200,branch_value("feature/topic","hash"))}
                else if path.ends_with("/refs/branches/main") {(200,branch_value("main","hash2"))}
                else if path.ends_with("/comments/11") {(200,parent())}
                else if matches!(failure,BreakAt::VerificationDisconnect) && (is_create || path.ends_with("/comments/19")) {continue;}
                else if path.ends_with("/comments/19") {(200,posted_reply())}
                else {(200,pr())};
                let body=value.to_string();
                write!(stream,"HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
        });
        Self {origin,requests,stop,worker:Some(worker)}
    }
    fn run(&self, command: &PrCommand) -> Outcome {
        run_with(command,&account(),&Transport::for_test(self.origin.clone(),Duration::from_millis(100)))
    }
    fn finish(mut self, expected: &[(&str,&str)]) {
        self.stop.store(true,Ordering::SeqCst); self.worker.take().unwrap().join().unwrap();
        let actual=self.requests.lock().unwrap();
        let expected:Vec<_>=expected.iter().map(|(method,path)|(method.to_string(),format!("{ROOT}{path}"))).collect();
        assert_eq!(*actual,expected);
    }
}
impl Drop for SocketFixture {
    fn drop(&mut self) {
        self.stop.store(true,Ordering::SeqCst);
        if let Some(worker)=self.worker.take() {let _=worker.join();}
    }
}
fn read_request(stream: &mut TcpStream) -> (String,String,String,Vec<u8>) {
    let mut bytes=vec![]; let mut chunk=[0u8;1024];
    let header_end=loop {
        let count=stream.read(&mut chunk).unwrap(); assert_ne!(count,0); bytes.extend_from_slice(&chunk[..count]);
        if let Some(index)=bytes.windows(4).position(|x|x==b"\r\n\r\n") {break index+4;}
        assert!(bytes.len()<65536);
    };
    let headers=String::from_utf8(bytes[..header_end].to_vec()).unwrap();
    let length=headers.lines().find_map(|line| {
        let (name,value)=line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length").then(||value.trim().parse::<usize>().unwrap())
    }).unwrap_or(0);
    while bytes.len()<header_end+length {
        let count=stream.read(&mut chunk).unwrap(); assert_ne!(count,0); bytes.extend_from_slice(&chunk[..count]);
    }
    let mut parts=headers.lines().next().unwrap().split_whitespace();
    (parts.next().unwrap().into(),parts.next().unwrap().into(),headers,bytes[header_end..header_end+length].to_vec())
}

#[test]
fn read_timeout_and_disconnect_are_safe_and_never_retried() {
    for failure in [BreakAt::ReadTimeout,BreakAt::ReadDisconnect] {
        let fixture=SocketFixture::new(failure,true);
        assert_error(&fixture.run(&get()),3,"transport_error"); fixture.finish(&[("GET","/pullrequests/7")]);
    }
    let listener=TcpListener::bind("127.0.0.1:0").unwrap();
    let url=Url::parse(&format!("http://{}/",listener.local_addr().unwrap())).unwrap(); drop(listener);
    let out=run_with(&get(),&account(),&Transport::for_test(url,Duration::from_millis(100)));
    assert_error(&out,3,"transport_error");
}

#[test]
fn ambiguous_posts_never_retry_or_search_when_no_confirmed_id_exists() {
    for is_create in [true,false] {
        for failure in [BreakAt::PostTimeout,BreakAt::PostDisconnect,BreakAt::PostBodyTimeout] {
            let fixture=SocketFixture::new(failure,is_create);
            let out=fixture.run(&if is_create {create(true)} else {reply(true)}); assert_error(&out,4,"write_not_verified");
            let data=&out.value["data"]; assert_eq!(data["post_attempted"],true); assert_eq!(data["verified"],false);
            assert_eq!(data["post_error"],if matches!(failure,BreakAt::PostDisconnect) {"request"} else {"timeout"});
            assert_eq!(data["post_http_status"],if matches!(failure,BreakAt::PostBodyTimeout) {json!(201)} else {Value::Null});
            assert!(data["resource"].is_null()); assert!(data["verification_http_status"].is_null()); assert!(data["after"].is_null());
            fixture.finish(&if is_create {vec![("GET","/refs/branches/feature%2Ftopic"),("GET","/refs/branches/main"),("POST","/pullrequests")]}
                else {vec![("GET","/pullrequests/7"),("GET","/pullrequests/7/comments/11"),("POST","/pullrequests/7/comments")]});
        }
    }
}

#[test]
fn verification_disconnect_preserves_confirmed_post_without_claiming_success() {
    for is_create in [true,false] {
        let fixture=SocketFixture::new(BreakAt::VerificationDisconnect,is_create);
        let out=fixture.run(&if is_create {create(true)} else {reply(true)}); assert_error(&out,4,"write_not_verified");
        let data=&out.value["data"]; assert_eq!(data["post_http_status"],201); assert!(data["post_error"].is_null());
        assert_eq!(data["verification_error"],"transport_error"); assert!(data["verification_http_status"].is_null()); assert_eq!(data["verified"],false);
        fixture.finish(&if is_create {vec![("GET","/refs/branches/feature%2Ftopic"),("GET","/refs/branches/main"),("POST","/pullrequests"),("GET","/pullrequests/7")]}
            else {vec![("GET","/pullrequests/7"),("GET","/pullrequests/7/comments/11"),("POST","/pullrequests/7/comments"),("GET","/pullrequests/7/comments/19")]});
    }
}

#[test]
fn unspecified_description_and_reviewers_preserve_provider_defaults_on_execution() {
    let mut command=create(true);
    if let PrCommand::Create { description, reviewer, .. }=&mut command { *description=None; reviewer.clear(); }
    let mut body=create_body();
    body.as_object_mut().unwrap().remove("description");
    body.as_object_mut().unwrap().remove("reviewers");
    let mut fixture=Fixture::new(); fixture.create_preflight();
    fixture.raw("POST","/pullrequests",201,"{\"id\":7}",Some(body));
    let mut after=pr();
    after["description"]=json!("Provider default description");
    after["reviewers"]=json!([{"uuid":"22222222-2222-4222-8222-222222222222"}]);
    fixture.response("GET","/pullrequests/7",200,after);
    let out=fixture.run(&command); assert_eq!(out.exit_code,0,"{}",out.value);
    assert_eq!(out.value["data"]["verified"],true); fixture.assert();
}
