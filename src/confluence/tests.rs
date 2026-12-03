use super::*;
use clap::Parser;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const CLOUD: &str = "11111111-1111-4111-8111-111111111111";
const PAGE: &str = "/ex/confluence/11111111-1111-4111-8111-111111111111/wiki/api/v2/pages/100";
const SPACE: &str = "/ex/confluence/11111111-1111-4111-8111-111111111111/wiki/api/v2/spaces/10";

#[derive(Parser)]
struct TestCli {
    #[command(subcommand)] command: ConfluenceCommand,
}
fn parse(args: &[&str]) -> ConfluenceCommand {
    TestCli::try_parse_from(std::iter::once("confluence").chain(args.iter().copied())).unwrap().command
}
fn prepared(args: &[&str]) -> Prepared {
    match prepare(parse(args)) { Ok(value) => value, Err(error) => panic!("{}", error.code) }
}
fn api(path: &str) -> String {
    format!("/ex/confluence/{CLOUD}/wiki/api/v2/{path}")
}
fn page(version: u32, body: &str) -> Value {
    json!({"id":"100","status":"current","spaceId":"10","parentId":"90","title":"Example","version":{"number":version},"body":{"storage":{"representation":"storage","value":body}},"_links":{"webui":"/spaces/DOCS/pages/100"}})
}
fn comment(id: &str, parent: Option<&str>, body: &str) -> Value {
    let mut value = json!({"id":id,"pageId":"100","status":"current","body":{"storage":{"representation":"storage","value":body}},"version":{"number":1}});
    if let Some(parent) = parent { value["parentCommentId"] = json!(parent); }
    value
}
fn page_get(value: Value) -> Step {
    Step::get(PAGE, &[ ("body-format", "storage") ], value)
}
fn comment_get(kind: &str, id: &str, value: Value) -> Step {
    Step::get(&api(&format!("{kind}-comments/{id}")), &[("body-format","storage"),("include-properties","true")], value)
}

struct Step {
    method: &'static str,
    path: String,
    query: Vec<(String, String)>,
    request_body: Option<Value>,
    status: u16,
    response: String,
    extra_headers: &'static str,
    disconnect: bool,
}
impl Step {
    fn get(path: &str, query: &[(&str, &str)], response: Value) -> Self {
        Self { method: "GET", path: path.into(), query: query.iter().map(|(key,value)| (key.to_string(),value.to_string())).collect(), request_body:None, status:200, response:response.to_string(), extra_headers:"", disconnect:false }
    }
    fn write(method: &'static str, path: &str, body: Value, status: u16, response: Value) -> Self {
        Self { method, path:path.into(), query:vec![], request_body:Some(body), status, response:response.to_string(), extra_headers:"", disconnect:false }
    }
}
struct Server {
    origin: Url,
    handle: JoinHandle<()>,
}
impl Server {
    fn new(mut steps: Vec<Step>) -> Self {
        steps.insert(0, Step::get("/_edge/tenant_info", &[], json!({"cloudId":CLOUD})));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let handle = thread::spawn(move || {
            for step in steps {
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "Missing {} {}", step.method, step.path);
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) => panic!("Fixture accept: {error}"),
                    }
                };
                // macOS accepted sockets can inherit the listener's nonblocking mode.
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let (header, body) = request(&mut stream);
                let first = header.lines().next().unwrap();
                let mut parts = first.split_whitespace();
                assert_eq!(parts.next(), Some(step.method));
                let target = Url::parse(&format!("http://fixture{}", parts.next().unwrap())).unwrap();
                assert_eq!(target.path(), step.path);
                let mut actual_query: Vec<_> = target.query_pairs().map(|(k,v)| (k.into_owned(),v.into_owned())).collect();
                actual_query.sort();
                let mut expected_query = step.query;
                expected_query.sort();
                assert_eq!(actual_query, expected_query);
                let headers = header.to_ascii_lowercase();
                if step.path == "/_edge/tenant_info" { assert!(!headers.contains("authorization:")); }
                else {
                    assert!(headers.contains("authorization: basic "));
                    assert!(headers.contains("accept: application/json"));
                }
                if let Some(expected) = step.request_body {
                    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
                    assert!(headers.contains("content-type: application/json"));
                } else { assert!(body.is_empty()); }
                if !step.disconnect {
                    write!(stream, "HTTP/1.1 {} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{}\r\n{}", step.status, step.response.len(), step.extra_headers, step.response).unwrap();
                }
            }
        });
        Self { origin, handle }
    }
    fn run(self, prepared: Prepared) -> Outcome {
        let config = Config::from_values("https://example.atlassian.net".into(), "test@example.invalid".into(), "synthetic-token".into()).unwrap_or_else(|_| panic!("fixture config"));
        let transport = Transport::for_test(self.origin.clone(), self.origin.clone(), Duration::from_millis(700));
        let outcome = dispatch(prepared, config, transport);
        self.handle.join().unwrap();
        outcome
    }
}
fn request(stream: &mut TcpStream) -> (String, Vec<u8>) {
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    let end = loop {
        let count = stream.read(&mut buffer).unwrap();
        assert_ne!(count, 0);
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") { break end + 4; }
    };
    let header = String::from_utf8(bytes[..end].to_vec()).unwrap();
    let length = header.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().unwrap())
    }).unwrap_or(0);
    while bytes.len() < end + length {
        let count = stream.read(&mut buffer).unwrap();
        assert_ne!(count, 0);
        bytes.extend_from_slice(&buffer[..count]);
    }
    (header, bytes[end..end+length].to_vec())
}
fn run(args: &[&str], steps: Vec<Step>) -> Outcome {
    let command = prepared(args);
    Server::new(steps).run(command)
}
fn assert_ok(outcome: &Outcome, operation: &str) {
    assert_eq!(outcome.exit_code, 0, "{}", outcome.value);
    assert_eq!(outcome.value["command"], operation);
    assert_eq!(outcome.value["ok"], true);
}
fn update_body(version: u32, value: &str) -> Value {
    json!({"id":"100","status":"current","title":"Example","body":{"representation":"storage","value":value},"version":{"number":version}})
}
const UPDATE: &[&str] = &["page","update","100","--expect-version","3","--representation","storage","--body","<p>Updated</p>"];

#[test]
fn page_get_preserves_native_storage_and_provider_metadata() {
    let native = "<p><ac:structured-macro ac:name=\"note\"><ac:rich-text-body>é &amp; native</ac:rich-text-body></ac:structured-macro></p>";
    let expected = page(3, native);
    let outcome = run(&["page","get","100"], vec![page_get(expected.clone())]);
    assert_ok(&outcome, "confluence.page.get");
    assert_eq!(outcome.value["data"], expected);
}

#[test]
fn page_get_preserves_adf_json_string_without_converting() {
    let adf = "{\n\"type\":\"doc\",\"version\":1,\"content\":[{\"type\":\"paragraph\",\"content\":[{\"type\":\"text\",\"text\":\"é\"}]}]}";
    let mut expected = page(3, "unused");
    expected["body"] = json!({"atlas_doc_format":{"representation":"atlas_doc_format","value":adf}});
    let outcome = run(&["page","get","100","--body-format","atlas_doc_format"], vec![Step::get(PAGE, &[("body-format","atlas_doc_format")], expected.clone())]);
    assert_ok(&outcome, "confluence.page.get");
    assert_eq!(outcome.value["data"], expected);
}

#[test]
fn cql_search_uses_gateway_search_and_explicit_encoded_pagination() {
    let expected = json!({"results":[{"content":{"id":"100","type":"page","title":"Example"}}],"size":1,"limit":2,"_links":{"next":"https://foreign.invalid/never-follow?cursor=next"}});
    let outcome = run(&["page","search","--cql","type=page AND title=\"A & B\"","--cursor","opaque+/= &","--limit","2"], vec![Step::get(&format!("/ex/confluence/{CLOUD}/wiki/rest/api/search"), &[("cql","type=page AND title=\"A & B\""),("cursor","opaque+/= &"),("limit","2")], expected.clone())]);
    assert_ok(&outcome, "confluence.page.search");
    assert_eq!(outcome.value["data"], expected);
}

#[test]
fn spaces_list_and_get_keep_native_homepage_context() {
    let listing = json!({"results":[{"id":"10","key":"DOCS","homepageId":"90"}],"_links":{"next":"/spaces?cursor=opaque"}});
    let outcome = run(&["space","list","--key","DOCS & X","--cursor","opaque","--limit","1"], vec![Step::get(&api("spaces"), &[("keys","DOCS & X"),("cursor","opaque"),("limit","1")], listing.clone())]);
    assert_ok(&outcome, "confluence.space.list");
    assert_eq!(outcome.value["data"], listing);
    let space = json!({"id":"10","key":"DOCS","homepageId":"90"});
    let outcome = run(&["space","get","10"], vec![Step::get(SPACE, &[], space.clone())]);
    assert_ok(&outcome, "confluence.space.get");
    assert_eq!(outcome.value["data"], space);
}

#[test]
fn comment_root_lists_preserve_inline_and_pagination_metadata() {
    for kind in ["footer", "inline"] {
        let listing = json!({"results":[{"id":"200","properties":{"inlineOriginalSelection":"selected","inlineMarkerRef":"marker"},"resolutionStatus":"open"}],"_links":{"next":"https://foreign.invalid/do-not-follow"}});
        let outcome = run(&["comment","list","100","--kind",kind,"--cursor","opaque+&","--limit","1"], vec![page_get(page(3,"<p>selected</p>")), Step::get(&api(&format!("pages/100/{kind}-comments")), &[("body-format","storage"),("cursor","opaque+&"),("limit","1")], listing.clone())]);
        assert_ok(&outcome, "confluence.comment.list");
        assert_eq!(outcome.value["data"], listing);
    }
}

#[test]
fn comment_get_and_immediate_children_keep_parent_metadata() {
    for kind in ["footer", "inline"] {
        let mut value = comment("200", None, "<p>Parent</p>");
        value["properties"] = json!({"inlineOriginalSelection":"selected","inlineMarkerRef":"marker"});
        let outcome = run(&["comment","get","200","--kind",kind], vec![comment_get(kind,"200",value.clone())]);
        assert_ok(&outcome,"confluence.comment.get");
        assert_eq!(outcome.value["data"], value);
        let listing = json!({"results":[comment("201",Some("200"),"<p>Child</p>")],"_links":{"next":"/children?cursor=next"}});
        let outcome = run(&["comment","list","100","--kind",kind,"--parent-id","200","--limit","1"], vec![page_get(page(3,"<p>selected</p>")),comment_get(kind,"200",value),Step::get(&api(&format!("{kind}-comments/200/children")), &[("body-format","storage"),("limit","1")], listing.clone())]);
        assert_ok(&outcome,"confluence.comment.list");
        assert_eq!(outcome.value["data"], listing);
    }
}

#[test]
fn page_create_previews_and_executes_with_documented_200_readback() {
    let args = ["page","create","--space-id","10","--title","Example","--representation","storage","--body","<p>Created</p>"];
    let request = json!({"spaceId":"10","parentId":"90","status":"current","title":"Example","body":{"representation":"storage","value":"<p>Created</p>"}});
    let space = json!({"id":"10","homepageId":"90"});
    let outcome = run(&args, vec![Step::get(SPACE,&[],space.clone())]);
    assert_ok(&outcome,"confluence.page.create");
    assert_eq!(outcome.value["data"]["mode"],"preview");
    assert_eq!(outcome.value["data"]["write_attempted"],false);
    assert_eq!(outcome.value["data"]["body"],request);
    let mut execute = args.to_vec(); execute.push("--execute");
    let after = page(1,"<p>Created</p>");
    let outcome = run(&execute,vec![Step::get(SPACE,&[],space),Step::write("POST",&api("pages"),request,200,json!({"id":"100"})),page_get(after.clone())]);
    assert_ok(&outcome,"confluence.page.create");
    assert_eq!(outcome.value["data"]["verified"],true);
    assert_eq!(outcome.value["data"]["after"],after);
}

#[test]
fn page_create_explicit_parent_requires_same_space_and_current_status() {
    let args = ["page","create","--space-id","10","--parent-id","90","--title","Example","--representation","storage","--body","<p>Created</p>"];
    for wrong in ["space", "status", "identity"] {
        let mut parent = page(3,"<p>Parent</p>"); parent["id"] = json!("90");
        match wrong { "space" => parent["spaceId"] = json!("11"), "status" => parent["status"] = json!("draft"), _ => parent["id"] = json!("91") }
        let outcome = run(&args,vec![Step::get(SPACE,&[],json!({"id":"10"})),Step::get(&api("pages/90"),&[("body-format","storage")],parent)]);
        assert!(outcome.exit_code == 2 || outcome.exit_code == 3);
        assert_eq!(outcome.value["data"],Value::Null);
    }
    let mut parent = page(3,"<p>Parent</p>"); parent["id"] = json!("90");
    let outcome = run(&args,vec![Step::get(SPACE,&[],json!({"id":"10"})),Step::get(&api("pages/90"),&[("body-format","storage")],parent)]);
    assert_ok(&outcome,"confluence.page.create");
    assert_eq!(outcome.value["data"]["body"]["parentId"],"90");
}

#[test]
fn page_create_unknown_identity_or_wrong_success_status_never_searches_or_retries() {
    for (status,response) in [(200,json!({})),(200,json!({"id":"https://foreign.invalid/"})),(201,json!({"id":"100"})),(429,json!({"message":"provider-secret"}))] {
        let request = json!({"spaceId":"10","status":"current","title":"Example","body":{"representation":"storage","value":"<p>Created</p>"}});
        let outcome = run(&["page","create","--space-id","10","--title","Example","--representation","storage","--body","<p>Created</p>","--execute"],vec![Step::get(SPACE,&[],json!({"id":"10","homepageId":null})),Step::write("POST",&api("pages"),request,status,response)]);
        assert_eq!(outcome.exit_code,4);
        assert_eq!(outcome.value["data"]["write_http_status"],status);
        assert_eq!(outcome.value["data"]["after"],Value::Null);
        assert_eq!(outcome.value["data"]["verification_error"],"unknown_created_identity");
        assert!(!outcome.value.to_string().contains("provider-secret"));
    }
}

#[test]
fn page_create_content_and_container_readback_mismatches_remain_exit_four() {
    for wrong in ["body", "space", "parent", "title", "identity"] {
        let mut after = page(1,"<p>Created</p>");
        match wrong {
            "body" => after["body"]["storage"]["value"] = json!("<p>Different</p>"),
            "space" => after["spaceId"] = json!("11"),
            "parent" => after["parentId"] = json!("91"),
            "title" => after["title"] = json!("Different"),
            _ => after["id"] = json!("101"),
        }
        let request = json!({"spaceId":"10","parentId":"90","status":"current","title":"Example","body":{"representation":"storage","value":"<p>Created</p>"}});
        let outcome = run(&["page","create","--space-id","10","--title","Example","--representation","storage","--body","<p>Created</p>","--execute"],vec![Step::get(SPACE,&[],json!({"id":"10","homepageId":"90"})),Step::write("POST",&api("pages"),request,200,json!({"id":"100"})),page_get(after.clone())]);
        assert_eq!(outcome.exit_code,4);
        assert_eq!(outcome.value["data"]["write_http_status"],200);
        assert_eq!(outcome.value["data"]["after"],if wrong == "identity" {Value::Null} else {after});
        assert_eq!(outcome.value["data"]["verified"],false);
    }
}

#[test]
fn page_update_preview_sends_exact_version_plus_one_and_preserves_location() {
    let before = page(3,"<p>Before</p>");
    let outcome = run(UPDATE,vec![page_get(before.clone())]);
    assert_ok(&outcome,"confluence.page.update");
    assert_eq!(outcome.value["data"]["body"],update_body(4,"<p>Updated</p>"));
    assert_eq!(outcome.value["data"]["before"],before);
    assert_eq!(outcome.value["data"]["write_attempted"],false);
}

#[test]
fn fresh_version_conflict_or_noncurrent_page_sends_no_put() {
    for before in [page(4,"<p>Changed</p>"),{let mut p=page(3,"<p>Before</p>");p["status"]=json!("draft");p}] {
        let mut execute = UPDATE.to_vec(); execute.push("--execute");
        let outcome = run(&execute,vec![page_get(before)]);
        assert_eq!(outcome.exit_code,2);
        assert_eq!(outcome.value["error"]["code"],"precondition_failed");
        assert_eq!(outcome.value["data"],Value::Null);
    }
}

#[test]
fn page_update_requires_write_identity_and_exact_readback_version_content_location() {
    let mut execute = UPDATE.to_vec(); execute.push("--execute");
    let after = page(4,"<p>Updated</p>");
    let outcome = run(&execute,vec![page_get(page(3,"<p>Before</p>")),Step::write("PUT",PAGE,update_body(4,"<p>Updated</p>"),200,json!({"id":"100"})),page_get(after.clone())]);
    assert_ok(&outcome,"confluence.page.update");
    assert_eq!(outcome.value["data"]["after"],after);
    assert_eq!(outcome.value["data"]["verified"],true);
    for wrong in ["version","parent","write-identity"] {
        let mut observed = after.clone();
        if wrong == "version" { observed["version"]["number"] = json!(5); }
        if wrong == "parent" { observed["parentId"] = json!("91"); }
        let response = if wrong == "write-identity" {json!({"id":"101"})} else {json!({"id":"100"})};
        let outcome = run(&execute,vec![page_get(page(3,"<p>Before</p>")),Step::write("PUT",PAGE,update_body(4,"<p>Updated</p>"),200,response),page_get(observed.clone())]);
        assert_eq!(outcome.exit_code,4);
        assert_eq!(outcome.value["data"]["after"],observed);
        assert_eq!(outcome.value["data"]["verified"],false);
    }
}

#[test]
fn failed_or_disconnected_put_is_read_once_and_observations_are_independent() {
    for status in [400,409,429,500,0] {
        for observed_target in [false,true] {
            let mut execute = UPDATE.to_vec(); execute.push("--execute");
            let mut write = Step::write("PUT",PAGE,update_body(4,"<p>Updated</p>"),status,json!({"error":"provider-private-body"}));
            write.disconnect = status == 0;
            let after = if observed_target {page(4,"<p>Updated</p>")} else {page(3,"<p>Before</p>")};
            let outcome = run(&execute,vec![page_get(page(3,"<p>Before</p>")),write,page_get(after.clone())]);
            assert_eq!(outcome.exit_code,4);
            assert_eq!(outcome.value["data"]["after"],after);
            assert_eq!(outcome.value["data"]["verified"],false);
            assert_eq!(outcome.value["data"]["verification_http_status"],200);
            if status != 0 { assert_eq!(outcome.value["data"]["write_http_status"],status); }
            else { assert_eq!(outcome.value["data"]["write_http_status"],Value::Null); }
            assert_eq!(outcome.value["data"]["verification_error"].is_null(),observed_target);
            assert!(!outcome.value.to_string().contains("provider-private-body"));
        }
    }
}

#[test]
fn successful_put_with_failed_or_malformed_readback_is_not_verified() {
    for malformed in [false,true] {
        let mut execute = UPDATE.to_vec(); execute.push("--execute");
        let mut read = page_get(if malformed {json!({"id":"100"})} else {json!({"error":"private-provider-error"})});
        if !malformed { read.status = 403; }
        let outcome = run(&execute,vec![page_get(page(3,"<p>Before</p>")),Step::write("PUT",PAGE,update_body(4,"<p>Updated</p>"),200,json!({"id":"100"})),read]);
        assert_eq!(outcome.exit_code,4);
        assert_eq!(outcome.value["data"]["write_error"],Value::Null);
        assert_eq!(outcome.value["data"]["verification_error"],if malformed {"invalid_response"} else {"http_error"});
        assert_eq!(outcome.value["data"]["after"],Value::Null);
        assert!(!outcome.value.to_string().contains("private-provider-error"));
    }
}

#[test]
fn page_update_explicit_title_and_adf_are_preserved_and_structurally_verified() {
    let native = r#"{ "version": 1, "type": "doc", "content": [{"type":"paragraph","content":[{"type":"text","text":"Native ADF"}]}] }"#;
    let doc: Value = serde_json::from_str(native).unwrap();
    let mut before = page(3,"unused");before["body"] = json!({"atlas_doc_format":{"value":"{\"type\":\"doc\",\"version\":1,\"content\":[]}"}});
    let mut after = page(4,"unused");after["title"] = json!("New title");after["body"] = json!({"atlas_doc_format":{"value":doc.to_string()}});
    let request = json!({"id":"100","status":"current","title":"New title","body":{"representation":"atlas_doc_format","value":native},"version":{"number":4}});
    let outcome = run(&["page","update","100","--expect-version","3","--title","New title","--representation","atlas_doc_format","--body",native,"--execute"],vec![Step::get(PAGE,&[("body-format","atlas_doc_format")],before),Step::write("PUT",PAGE,request,200,json!({"id":"100"})),Step::get(PAGE,&[("body-format","atlas_doc_format")],after)]);
    assert_ok(&outcome,"confluence.page.update");
    assert_eq!(outcome.value["data"]["body"]["body"]["value"],native);
    assert_eq!(outcome.value["data"]["verified"],true);
}

#[test]
fn footer_add_previews_and_verifies_exact_page_and_no_parent() {
    let args = ["comment","add","100","--representation","storage","--body","<p>Comment</p>"];
    let request = json!({"pageId":"100","body":{"representation":"storage","value":"<p>Comment</p>"}});
    let outcome = run(&args,vec![page_get(page(3,"<p>Page</p>"))]);
    assert_ok(&outcome,"confluence.comment.add");
    assert_eq!(outcome.value["data"]["body"],request);
    assert_eq!(outcome.value["data"]["write_attempted"],false);
    let mut execute=args.to_vec();execute.push("--execute");
    let after=comment("201",None,"<p>Comment</p>");
    let outcome=run(&execute,vec![page_get(page(3,"<p>Page</p>")),Step::write("POST",&api("footer-comments"),request,201,json!({"id":"201"})),comment_get("footer","201",after.clone())]);
    assert_ok(&outcome,"confluence.comment.add");
    assert_eq!(outcome.value["data"]["after"],after);
    assert_eq!(outcome.value["data"]["verified"],true);
}

#[test]
fn both_reply_types_send_parent_only_and_verify_page_parent_and_body() {
    for kind in ["footer","inline"] {
        let args=["comment","reply","100","--parent-id","200","--kind",kind,"--representation","storage","--body","<p>Reply</p>"];
        let request=json!({"parentCommentId":"200","body":{"representation":"storage","value":"<p>Reply</p>"}});
        let outcome=run(&args,vec![page_get(page(3,"<p>Page</p>")),comment_get(kind,"200",comment("200",None,"<p>Parent</p>"))]);
        assert_ok(&outcome,"confluence.comment.reply");
        assert_eq!(outcome.value["data"]["body"],request);
        let mut execute=args.to_vec();execute.push("--execute");
        let outcome=run(&execute,vec![page_get(page(3,"<p>Page</p>")),comment_get(kind,"200",comment("200",None,"<p>Parent</p>")),Step::write("POST",&api(&format!("{kind}-comments")),request,201,json!({"id":"201"})),comment_get(kind,"201",comment("201",Some("200"),"<p>Reply</p>"))]);
        assert_ok(&outcome,"confluence.comment.reply");
        assert_eq!(outcome.value["data"]["verified"],true);
    }
}

#[test]
fn reply_and_children_preflights_reject_wrong_identity_foreign_container_and_deleted_parent() {
    for kind in ["footer","inline"] {
        for wrong in ["id","page","blog","attachment","custom","status"] {
            let mut parent=comment("200",None,"<p>Parent</p>");
            match wrong {
                "id"=>parent["id"]=json!("202"),"page"=>parent["pageId"]=json!("101"),
                "blog"=>parent["blogPostId"]=json!("300"),"attachment"=>parent["attachmentId"]=json!("300"),
                "custom"=>parent["customContentId"]=json!("300"),_=>parent["status"]=json!("deleted"),
            }
            for action in ["reply","list"] {
                let mut args=vec!["comment",action,"100","--parent-id","200","--kind",kind];
                if action=="reply" {args.extend(["--representation","storage","--body","<p>Reply</p>","--execute"]);}
                let outcome=run(&args,vec![page_get(page(3,"<p>Page</p>")),comment_get(kind,"200",parent.clone())]);
                assert!(outcome.exit_code==2 || outcome.exit_code==3);
                assert_eq!(outcome.value["data"],Value::Null);
            }
        }
    }
}

#[test]
fn new_inline_comment_maps_selection_and_explicit_zero_based_occurrence() {
    let args=["comment","inline-create","100","--text-selection","same text","--match-count","3","--match-index","1","--representation","storage","--body","<p>Inline</p>"];
    let request=json!({"pageId":"100","body":{"representation":"storage","value":"<p>Inline</p>"},"inlineCommentProperties":{"textSelection":"same text","textSelectionMatchCount":3,"textSelectionMatchIndex":1}});
    let outcome=run(&args,vec![page_get(page(3,"<p>same text same text same text</p>"))]);
    assert_ok(&outcome,"confluence.comment.inline-create");
    assert_eq!(outcome.value["data"]["body"],request);
    assert_eq!(outcome.value["data"]["write_attempted"],false);
    let mut execute=args.to_vec();execute.push("--execute");
    let mut after=comment("201",None,"<p>Inline</p>");
    after["properties"]=json!({"inlineOriginalSelection":"same text","inlineMarkerRef":"explicit-marker","otherMetadata":"retained"});
    after["resolutionStatus"]=json!("open");
    let outcome=run(&execute,vec![page_get(page(3,"<p>same text same text same text</p>")),Step::write("POST",&api("inline-comments"),request,201,json!({"id":"201"})),comment_get("inline","201",after.clone())]);
    assert_ok(&outcome,"confluence.comment.inline-create");
    assert_eq!(outcome.value["data"]["after"],after);
    assert_eq!(outcome.value["data"]["verified"],true);
}

#[test]
fn comment_creation_readback_must_match_container_parent_body_and_inline_selection() {
    for kind in ["footer","inline"] {
        for wrong in ["body","page","parent","selection","marker"] {
            if kind=="footer" && (wrong=="selection" || wrong=="marker") {continue;}
            let mut args=vec!["comment",if kind=="inline" {"inline-create"} else {"add"},"100","--representation","storage","--body","<p>Comment</p>","--execute"];
            let mut request=json!({"pageId":"100","body":{"representation":"storage","value":"<p>Comment</p>"}});
            let mut after=comment("201",None,"<p>Comment</p>");
            if kind=="inline" {
                args.extend(["--text-selection","selected","--match-count","1","--match-index","0"]);
                request["inlineCommentProperties"]=json!({"textSelection":"selected","textSelectionMatchCount":1,"textSelectionMatchIndex":0});
                after["properties"]=json!({"inlineOriginalSelection":"selected","inlineMarkerRef":"marker"});
            }
            match wrong {
                "body"=>after["body"]["storage"]["value"]=json!("<p>Different</p>"),"page"=>after["pageId"]=json!("101"),
                "parent"=>after["parentCommentId"]=json!("200"),"selection"=>after["properties"]["inlineOriginalSelection"]=json!("other"),_=>after["properties"]["inlineMarkerRef"]=json!(""),
            }
            let outcome=run(&args,vec![page_get(page(3,"<p>selected</p>")),Step::write("POST",&api(&format!("{kind}-comments")),request,201,json!({"id":"201"})),comment_get(kind,"201",after.clone())]);
            assert_eq!(outcome.exit_code,4);
            assert_eq!(outcome.value["data"]["after"],after);
            assert_eq!(outcome.value["data"]["verification_error"],"content_mismatch");
        }
    }
}

#[test]
fn comment_reply_wrong_readback_parent_stays_unverified() {
    for kind in ["footer","inline"] {
        let request=json!({"parentCommentId":"200","body":{"representation":"storage","value":"<p>Reply</p>"}});
        let outcome=run(&["comment","reply","100","--parent-id","200","--kind",kind,"--representation","storage","--body","<p>Reply</p>","--execute"],vec![page_get(page(3,"<p>Page</p>")),comment_get(kind,"200",comment("200",None,"<p>Parent</p>")),Step::write("POST",&api(&format!("{kind}-comments")),request,201,json!({"id":"201"})),comment_get(kind,"201",comment("201",Some("202"),"<p>Reply</p>"))]);
        assert_eq!(outcome.exit_code,4);
        assert_eq!(outcome.value["data"]["verification_error"],"content_mismatch");
    }
}

#[test]
fn rejected_redirects_and_provider_errors_are_redacted_without_following() {
    for status in [302,401,403,404,429,500] {
        let mut step=page_get(json!({"error":"sensitive-provider-message"}));step.status=status;
        step.extra_headers="Location: https://foreign.invalid/never-follow\r\n";
        let outcome=run(&["page","get","100"],vec![step]);
        assert_eq!(outcome.exit_code,3);
        assert_eq!(outcome.value["error"]["code"],"http_error");
        assert_eq!(outcome.value["error"]["http_status"],status);
        assert!(!outcome.value.to_string().contains("sensitive-provider-message"));
    }
}

#[test]
fn malformed_read_responses_never_become_successful_empty_resources() {
    for value in [json!({}),json!({"id":"101"}),json!({"id":"100","title":"Example"})] {
        let outcome=run(&["page","get","100"],vec![page_get(value)]);
        assert_eq!(outcome.exit_code,3);
        assert_eq!(outcome.value["error"]["code"],"invalid_response");
    }
    let outcome=run(&["space","list"],vec![Step::get(&api("spaces"),&[("limit","25")],json!({"results":{}}))]);
    assert_eq!(outcome.exit_code,3);
    let mut step=page_get(Value::Null);step.response="not-json-private".into();
    let outcome=run(&["page","get","100"],vec![step]);
    assert_eq!(outcome.exit_code,3);
    assert!(!outcome.value.to_string().contains("not-json-private"));
}

#[test]
fn invalid_native_bodies_and_arguments_are_rejected_during_prepare_without_network() {
    for args in [
        vec!["page","create","--space-id","10","--title","Example","--representation","storage","--body","   "],
        vec!["page","create","--space-id","10","--title","Example","--representation","atlas_doc_format","--body","not-json"],
        vec!["page","create","--space-id","10","--title","Example","--representation","atlas_doc_format","--body","{}"],
        vec!["page","create","--space-id","10","--title","Example","--representation","atlas_doc_format","--body","{\"type\":\"doc\",\"version\":2,\"content\":[]}"],
        vec!["comment","add","100","--representation","storage","--body","bad\u{1b}body"],
        vec!["page","get","../100"],vec!["page","get","0"],vec!["page","get","0100"],
        vec!["page","get","9223372036854775808"],vec!["page","search","--cql"," "],
        vec!["comment","inline-create","100","--text-selection","selected","--match-count","2","--match-index","2","--representation","storage","--body","<p>Body</p>"],
    ] {
        let error=match prepare(parse(&args)) {Ok(_)=>panic!("invalid input accepted"),Err(error)=>error};
        assert_eq!(error.exit_code,2);
        assert_eq!(error.code,"invalid_arguments");
    }
    for args in [
        vec!["comment","inline-create","100","--text-selection","selected","--representation","storage","--body","<p>Body</p>"],
        vec!["page","create","--space-id","10","--title","Example","--representation","markdown","--body","# Markdown"],
        vec!["page","update","100","--representation","storage","--body","<p>Body</p>"],
        vec!["comment","inline-create","100","--text-selection","selected","--match-count","0","--match-index","0","--representation","storage","--body","<p>Body</p>"],
    ] {
        assert!(TestCli::try_parse_from(std::iter::once("confluence").chain(args)).is_err());
    }
}

struct TempBody(PathBuf);
impl TempBody {
    fn new(bytes: &[u8]) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path=std::env::temp_dir().join(format!("atl-confluence-{}-{sequence}.body",std::process::id()));
        std::fs::write(&path,bytes).unwrap();Self(path)
    }
    fn path(&self)->&str {self.0.to_str().unwrap()}
}
impl Drop for TempBody {fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}

#[test]
fn explicit_utf8_body_files_are_loaded_once_before_credentials_and_network() {
    let file=TempBody::new("<p>Native é\ncontent</p>".as_bytes());
    let command=prepared(&["comment","add","100","--representation","storage","--body-file",file.path()]);
    std::fs::write(&file.0,"<p>Changed after preparation</p>").unwrap();
    let outcome=Server::new(vec![page_get(page(3,"<p>Page</p>"))]).run(command);
    assert_ok(&outcome,"confluence.comment.add");
    assert_eq!(outcome.value["data"]["body"]["body"]["value"],"<p>Native é\ncontent</p>");
    let adf=TempBody::new(br#"{"type":"doc","version":1,"content":[]}"#);
    let command=prepared(&["page","create","--space-id","10","--title","Example","--representation","atlas_doc_format","--body-file",adf.path()]);
    let outcome=Server::new(vec![Step::get(SPACE,&[],json!({"id":"10","homepageId":null}))]).run(command);
    assert_eq!(outcome.value["data"]["body"]["body"]["value"],std::fs::read_to_string(&adf.0).unwrap());
}

#[test]
fn invalid_file_utf8_json_empty_or_missing_is_rejected_before_network() {
    for (bytes,representation) in [(vec![0xff,0xfe],"storage"),(b"  \n".to_vec(),"storage"),(b"not-json".to_vec(),"atlas_doc_format")] {
        let file=TempBody::new(&bytes);
        let result=prepare(parse(&["comment","add","100","--representation",representation,"--body-file",file.path()]));
        assert!(matches!(result,Err(Failure {exit_code:2,..})));
    }
    let file=TempBody::new(b"will be removed");std::fs::remove_file(&file.0).unwrap();
    let result=prepare(parse(&["comment","add","100","--representation","storage","--body-file",file.path()]));
    assert!(matches!(result,Err(Failure {exit_code:2,..})));
}

#[test]
fn every_discovered_operation_has_a_valid_synthetic_example() {
    for entry in discovery::catalog() {
        let name=entry["name"].as_str().unwrap();
        let description=discovery::describe(name).unwrap();
        let argv:Vec<_>=description["examples"][0]["argv"].as_array().unwrap().iter().map(|v|v.as_str().unwrap()).collect();
        let command=TestCli::try_parse_from(std::iter::once("confluence").chain(argv.iter().skip(2).copied())).unwrap().command;
        assert_eq!(command.operation(),name);
        assert!(prepare(command).is_ok());
    }
}

#[test]
fn failed_comment_posts_never_retry_search_or_claim_an_identity() {
    for operation in ["add", "reply", "inline-create"] {
        for status in [201, 302, 429, 0] {
            let kind = if operation == "inline-create" { "inline" } else { "footer" };
            let mut args = vec!["comment", operation, "100", "--representation", "storage", "--body", "<p>Comment</p>", "--execute"];
            let mut request = json!({"pageId":"100","body":{"representation":"storage","value":"<p>Comment</p>"}});
            let mut steps = vec![page_get(page(3, "<p>selected</p>"))];
            if operation == "reply" {
                args.extend(["--parent-id", "200", "--kind", "footer"]);
                request = json!({"parentCommentId":"200","body":{"representation":"storage","value":"<p>Comment</p>"}});
                steps.push(comment_get("footer", "200", comment("200", None, "<p>Parent</p>")));
            } else if operation == "inline-create" {
                args.extend(["--text-selection", "selected", "--match-count", "1", "--match-index", "0"]);
                request["inlineCommentProperties"] = json!({"textSelection":"selected","textSelectionMatchCount":1,"textSelectionMatchIndex":0});
            }
            let mut post = Step::write("POST", &api(&format!("{kind}-comments")), request, status, json!({"message":"private-provider-error"}));
            post.extra_headers = "Location: https://foreign.invalid/never-follow\r\n";
            post.disconnect = status == 0;
            steps.push(post);
            let outcome = run(&args, steps);
            assert_eq!(outcome.exit_code, 4);
            assert_eq!(outcome.value["data"]["write_attempted"], true);
            assert_eq!(outcome.value["data"]["verified"], false);
            assert_eq!(outcome.value["data"]["after"], Value::Null);
            assert_eq!(outcome.value["data"]["verification_error"], "unknown_created_identity");
            assert!(!outcome.value.to_string().contains("private-provider-error"));
        }
    }
}

#[test]
fn post_with_malformed_success_json_remains_unreconciled_without_search() {
    let request = json!({"pageId":"100","body":{"representation":"storage","value":"<p>Comment</p>"}});
    let mut post = Step::write("POST", &api("footer-comments"), request, 201, Value::Null);
    post.response = "malformed-private-success".into();
    let outcome = run(&["comment", "add", "100", "--representation", "storage", "--body", "<p>Comment</p>", "--execute"], vec![page_get(page(3, "<p>Page</p>")), post]);
    assert_eq!(outcome.exit_code, 4);
    assert_eq!(outcome.value["data"]["write_http_status"], 201);
    assert_eq!(outcome.value["data"]["write_error"], "invalid_response");
    assert_eq!(outcome.value["data"]["verification_http_status"], Value::Null);
    assert!(!outcome.value.to_string().contains("malformed-private-success"));
}

#[test]
fn created_comment_with_failed_readback_preserves_separate_write_success() {
    let request = json!({"pageId":"100","body":{"representation":"storage","value":"<p>Comment</p>"}});
    let mut read = comment_get("footer", "201", json!({"error":"private-readback-error"}));
    read.status = 404;
    let outcome = run(&["comment", "add", "100", "--representation", "storage", "--body", "<p>Comment</p>", "--execute"], vec![page_get(page(3, "<p>Page</p>")), Step::write("POST", &api("footer-comments"), request, 201, json!({"id":"201"})), read]);
    assert_eq!(outcome.exit_code, 4);
    assert_eq!(outcome.value["data"]["write_http_status"], 201);
    assert_eq!(outcome.value["data"]["write_error"], Value::Null);
    assert_eq!(outcome.value["data"]["verification_http_status"], 404);
    assert_eq!(outcome.value["data"]["verification_error"], "http_error");
    assert!(!outcome.value.to_string().contains("private-readback-error"));
}

#[test]
fn malformed_write_readbacks_redact_private_provider_bodies() {
    for malformed in [
        json!({"id":"101","message":"private-invalid-identity"}),
        json!({"id":"100","message":"private-invalid-schema"}),
    ] {
        let mut execute = UPDATE.to_vec(); execute.push("--execute");
        let outcome = run(&execute, vec![page_get(page(3,"<p>Before</p>")), Step::write("PUT",PAGE,update_body(4,"<p>Updated</p>"),200,json!({"id":"100"})), page_get(malformed)]);
        assert_eq!(outcome.exit_code,4);
        assert_eq!(outcome.value["data"]["verification_http_status"],200);
        assert_eq!(outcome.value["data"]["verification_error"],"invalid_response");
        assert_eq!(outcome.value["data"]["after"],Value::Null);
        assert!(!outcome.value.to_string().contains("private-invalid-"));
    }
    for malformed in [
        json!({"id":"202","message":"private-invalid-identity"}),
        json!({"id":"201","message":"private-invalid-schema"}),
    ] {
        let request = json!({"pageId":"100","body":{"representation":"storage","value":"<p>Comment</p>"}});
        let outcome = run(&["comment","add","100","--representation","storage","--body","<p>Comment</p>","--execute"], vec![page_get(page(3,"<p>Page</p>")), Step::write("POST",&api("footer-comments"),request,201,json!({"id":"201"})), comment_get("footer","201",malformed)]);
        assert_eq!(outcome.exit_code,4);
        assert_eq!(outcome.value["data"]["verification_http_status"],200);
        assert_eq!(outcome.value["data"]["verification_error"],"invalid_response");
        assert_eq!(outcome.value["data"]["after"],Value::Null);
        assert!(!outcome.value.to_string().contains("private-invalid-"));
    }
}
