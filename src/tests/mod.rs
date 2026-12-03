use crate::{cli::Cli, jira::cli::IssueCommand, config::{Config, Environment}, http::Transport, jira, output::Outcome};
use clap::Parser;
use mockito::{Matcher, Mock, Server, ServerGuard};
use serde_json::{json, Value};
use std::{ffi::OsString, io::{Read, Write}, net::{TcpListener, TcpStream}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, thread, time::{Duration, Instant}};
use url::Url;

const API: &str = "/ex/jira/11111111-1111-4111-8111-111111111111/rest/api/3";
const BASIC: &str = "Basic cm9ib3RAZXhhbXBsZS5jb206c3ludGhldGljLXRva2Vu";

fn environment() -> Environment {
    Environment { site: Some("https://example.atlassian.net".into()), email: Some("robot@example.com".into()), token: Some("synthetic-token".into()), ..Environment::default() }
}
fn config() -> Config { Config::resolve(None, None, &environment()).unwrap_or_else(|_| panic!("synthetic configuration rejected")) }
fn status(id: &str, name: &str) -> Value { json!({"id":id,"name":name}) }
fn issue(id: &str, name: &str) -> Value {
    json!({"id":"10001","key":"CANON-1","fields":{"status":status(id,name)}})
}
fn candidate() -> Value {
    json!({"id":"20","name":"Complete","to":status("30","Done"),"isAvailable":true,"hasScreen":false,"fields":{}})
}
fn transition(execute: bool) -> IssueCommand {
    IssueCommand::Transition { issue:"TEST-1".into(), transition_id:"20".into(), expect_status_id:"10".into(), to_status_id:"30".into(), execute }
}
fn get() -> IssueCommand { IssueCommand::Get { issue:"TEST-1".into(), fields:"summary,status".into() } }
fn assert_error(out: &Outcome, exit: u8, code: &str) {
    assert_eq!(out.exit_code, exit, "{}", out.value);
    assert_eq!(out.value["ok"], false);
    assert_eq!(out.value["error"]["code"], code);
    let rendered = out.value.to_string();
    for secret in ["synthetic-token", BASIC, "provider-private-body"] { assert!(!rendered.contains(secret)); }
}

struct Fixture { server: ServerGuard, mocks: Vec<Mock> }
impl Fixture {
    fn new() -> Self { Self { server:Server::new(), mocks:vec![] } }
    fn discovery(&mut self) {
        self.mocks.push(self.server.mock("GET", "/_edge/tenant_info")
            .match_header("authorization", Matcher::Missing)
            .with_status(200).with_header("content-type","application/json")
            .with_body(json!({"cloudId":"11111111-1111-4111-8111-111111111111"}).to_string()).expect(1).create());
    }
    fn reply(&mut self, method: &str, path: &str, query: Option<(&str,&str)>, code: usize, body: Value) {
        let mut mock = self.server.mock(method, format!("{API}{path}").as_str())
            .match_header("authorization", BASIC).match_header("accept","application/json");
        if let Some((key,value)) = query { mock = mock.match_query(Matcher::UrlEncoded(key.into(),value.into())); }
        else { mock = mock.match_query(Matcher::Missing); }
        if method == "POST" {
            mock = mock.match_header("content-type", "application/json")
                .match_body(Matcher::Json(json!({"transition":{"id":"20"}})));
        }
        self.mocks.push(mock.with_status(code).with_header("content-type","application/json")
            .with_body(if code == 204 { String::new() } else { body.to_string() }).expect(1).create());
    }
    fn no_post(&mut self) {
        self.mocks.push(self.server.mock("POST", Matcher::Any).match_query(Matcher::Any).expect(0).create());
    }
    fn preflight(&mut self, transitions: Vec<Value>) {
        self.discovery();
        self.reply("GET","/issue/TEST-1",Some(("fields","status")),200,issue("10","Open"));
        self.reply("GET","/issue/10001/transitions",Some(("expand","transitions.fields")),200,json!({"transitions":transitions}));
    }
    fn run(&self, command: &IssueCommand) -> Outcome {
        let origin = Url::parse(&self.server.url()).unwrap();
        jira::run(command, config(), Transport::for_test(origin.clone(), origin, Duration::from_secs(2)))
    }
    fn assert(&self) { for mock in &self.mocks { mock.assert(); } }
}

#[test]
fn missing_token_fails_in_public_runner_without_network() {
    for token in [None, Some(OsString::from("   "))] {
        let mut env = environment(); env.token = token;
        let cli = Cli::try_parse_from(["atl","jira","issue","get","TEST-1"]).unwrap();
        let out = crate::run(cli, env);
        assert_error(&out,2,"configuration");
        assert!(out.value["data"].is_null());
    }
}

#[test]
fn flags_override_environment_without_echoing_invalid_configuration() {
    let cfg = Config::resolve(Some("https://override.atlassian.net/".into()),Some("override@example.com".into()),&environment()).unwrap_or_else(|_| panic!("synthetic override rejected"));
    assert_eq!(cfg.site.as_str(),"https://override.atlassian.net/");
    assert_eq!(cfg.email,"override@example.com");
    for site in ["http://example.atlassian.net","https://elsewhere.example","https://user:secret@example.atlassian.net","https://atlassian.net","https://example.atlassian.net:444","https://example.atlassian.net/path","https://example.atlassian.net/?secret=x","https://example.atlassian.net/#secret"] {
        let err = Config::resolve(Some(site.into()),None,&environment()).err().unwrap();
        assert_eq!(err.code,"configuration");
        assert!(!err.message.contains(site));
    }
}

#[cfg(unix)]
#[test]
fn non_unicode_configuration_is_safe() {
    use std::os::unix::ffi::OsStringExt;
    for field in 0..3 {
        let mut env = environment();
        let invalid = Some(OsString::from_vec(vec![0xff,0xfe]));
        match field { 0 => env.site = invalid, 1 => env.email = invalid, _ => env.token = invalid }
        assert_eq!(Config::resolve(None,None,&env).err().unwrap().code,"configuration");
    }
}

#[test]
fn invalid_local_arguments_never_discover_or_post() {
    let mut f = Fixture::new();
    f.mocks.push(f.server.mock("GET",Matcher::Any).match_query(Matcher::Any).expect(0).create());
    f.no_post();
    for identifier in ["",".","..","TEST/1","TEST\\1","TEST\n1"] {
        assert_error(&f.run(&IssueCommand::Get{issue:identifier.into(),fields:"summary,status".into()}),2,"invalid_arguments");
    }
    for fields in ["","summary,",",status","summary,,status"] {
        assert_error(&f.run(&IssueCommand::Get{issue:"TEST-1".into(),fields:fields.into()}),2,"invalid_arguments");
    }
    for (id,expected,target) in [("","10","30"),("x","10","30"),("20","-1","30"),("20","10","٣٠"),("20","10","10")] {
        let cmd = IssueCommand::Transition { issue:"TEST-1".into(), transition_id:id.into(),expect_status_id:expected.into(),to_status_id:target.into(),execute:true };
        assert_error(&f.run(&cmd),2,"invalid_arguments");
    }
    f.assert();
}

#[test]
fn discovery_requires_200_json_and_uuid() {
    for (code,body,expected) in [(401,"provider-private-body","http_error"),(302,"{}","http_error"),(200,"not json","invalid_response"),(200,"{}","invalid_response"),(200,"{\"cloudId\":\"not-a-uuid\"}","invalid_response")] {
        let mut f = Fixture::new();
        let m = f.server.mock("GET","/_edge/tenant_info").match_header("authorization",Matcher::Missing).with_status(code).with_body(body).expect(1).create();
        assert_error(&f.run(&get()),3,expected); m.assert();
    }
}

#[test]
fn get_preserves_provider_object_canonical_key_and_null_fields() {
    for fields in ["summary,status","customfield_10000,summary & details"] {
        let mut f = Fixture::new(); f.discovery();
        let body = json!({"id":"10001","key":"MOVED-2","fields":{"summary":null,"status":status("10","Open"),"customfield_10000":null}});
        f.reply("GET","/issue/TEST-1",Some(("fields",fields)),200,body.clone());
        let out = f.run(&IssueCommand::Get {issue:"TEST-1".into(),fields:fields.into()});
        assert_eq!(out.exit_code,0,"{}",out.value);
        assert_eq!(out.value,json!({"ok":true,"command":"jira.issue.get","data":body,"error":null})); f.assert();
    }
}

#[test]
fn issue_segment_is_encoded_not_interpolated_into_url() {
    let mut f = Fixture::new(); f.discovery();
    f.reply("GET","/issue/TEST%3F1%23tail",Some(("fields","summary,status")),200,issue("10","Open"));
    let out = f.run(&IssueCommand::Get{issue:"TEST?1#tail".into(),fields:"summary,status".into()});
    assert_eq!(out.exit_code,0,"{}",out.value); f.assert();
}

#[test]
fn read_http_errors_are_structured_without_retries_or_provider_bodies() {
    for code in [401,403,404,429] {
        let mut f = Fixture::new(); f.discovery();
        f.reply("GET","/issue/TEST-1",Some(("fields","summary,status")),code,json!({"message":"provider-private-body synthetic-token"}));
        let out = f.run(&get()); assert_error(&out,3,"http_error");
        assert_eq!(out.value["error"]["http_status"],code); assert!(out.value["data"].is_null()); f.assert();
    }
}

#[test]
fn redirect_never_contacts_location_or_leaks_authorization() {
    let mut destination = Server::new();
    let untouched = destination.mock("GET",Matcher::Any).match_query(Matcher::Any).expect(0).create();
    let mut f = Fixture::new(); f.discovery();
    let redirect = f.server.mock("GET",format!("{API}/issue/TEST-1").as_str())
        .match_query(Matcher::UrlEncoded("fields".into(),"summary,status".into()))
        .with_status(302).with_header("location",&format!("{}/secret",destination.url())).expect(1).create();
    let out = f.run(&get()); assert_error(&out,3,"http_error");
    assert_eq!(out.value["error"]["http_status"],302); f.assert(); redirect.assert(); untouched.assert();
}

#[test]
fn reads_reject_malformed_json_and_missing_required_structure() {
    for body in ["not json","[]","{}","{\"id\":\"10001\"}","{\"id\":10001,\"key\":\"TEST-1\"}"] {
        let mut f = Fixture::new(); f.discovery();
        let mock = f.server.mock("GET",format!("{API}/issue/TEST-1").as_str()).match_query(Matcher::Any).with_status(200).with_body(body).expect(1).create();
        assert_error(&f.run(&get()),3,"invalid_response"); f.assert(); mock.assert();
    }
    for body in [json!({}),json!({"transitions":null}),json!({"transitions":{}})] {
        let mut f = Fixture::new(); f.discovery();
        f.reply("GET","/issue/TEST-1/transitions",Some(("expand","transitions.fields")),200,body);
        assert_error(&f.run(&IssueCommand::Transitions{issue:"TEST-1".into()}),3,"invalid_response"); f.assert();
    }
}

#[test]
fn transitions_preserve_all_metadata_including_unsupported_and_empty_lists() {
    let restricted = json!({"id":"21","name":"Needs details","to":status("40","Review"),"isAvailable":false,"hasScreen":true,"fields":{"resolution":{"required":true,"schema":{"type":"resolution"},"allowedValues":[{"id":"1"}]}}});
    for entries in [vec![candidate(),restricted],vec![]] {
        let mut f = Fixture::new(); f.discovery();
        let body = json!({"transitions":entries});
        f.reply("GET","/issue/TEST-1/transitions",Some(("expand","transitions.fields")),200,body.clone());
        let out = f.run(&IssueCommand::Transitions{issue:"TEST-1".into()});
        assert_eq!(out.exit_code,0,"{}",out.value); assert_eq!(out.value["data"],body); f.assert();
    }
}

#[test]
fn preview_contains_exact_plan_and_never_posts() {
    let mut f = Fixture::new(); f.preflight(vec![candidate()]); f.no_post();
    let out = f.run(&transition(false)); assert_eq!(out.exit_code,0,"{}",out.value);
    assert_eq!(out.value["command"],"jira.issue.transition");
    assert_eq!(out.value["data"],json!({
        "mode":"preview","site":"https://example.atlassian.net/","requested_issue":"TEST-1",
        "issue":{"id":"10001","key":"CANON-1","url":"https://example.atlassian.net/browse/CANON-1"},
        "before":status("10","Open"),"transition":{"id":"20","name":"Complete","to":status("30","Done")},
        "body":{"transition":{"id":"20"}},"post_attempted":false,"post_http_status":null,"post_error":null,
        "after":null,"verification_http_status":null,"verification_error":null,"verified":false
    })); f.assert();
}

#[test]
fn already_at_target_is_verified_noop_even_with_stale_expected_status() {
    for execute in [false,true] {
        let mut f = Fixture::new(); f.discovery(); f.no_post();
        f.reply("GET","/issue/TEST-1",Some(("fields","status")),200,issue("30","Done"));
        let no_transitions = f.server.mock("GET",format!("{API}/issue/10001/transitions").as_str()).match_query(Matcher::Any).expect(0).create();
        let out = f.run(&transition(execute)); assert_eq!(out.exit_code,0,"{}",out.value);
        let data = &out.value["data"];
        assert_eq!(data["mode"],"noop"); assert_eq!(data["verified"],true); assert_eq!(data["post_attempted"],false);
        assert_eq!(data["before"],status("30","Done")); assert_eq!(data["after"],data["before"]);
        for key in ["transition","body","post_http_status","post_error","verification_error","verification_http_status"] { assert!(data[key].is_null(),"{key}: {data}"); }
        f.assert(); no_transitions.assert();
    }
}

#[test]
fn expected_status_mismatch_never_fetches_transitions_or_posts() {
    let mut f = Fixture::new(); f.discovery(); f.no_post();
    f.reply("GET","/issue/TEST-1",Some(("fields","status")),200,issue("11","Other"));
    let no_transitions = f.server.mock("GET",format!("{API}/issue/10001/transitions").as_str()).match_query(Matcher::Any).expect(0).create();
    assert_error(&f.run(&transition(true)),2,"precondition_failed"); f.assert(); no_transitions.assert();
}

#[test]
fn unsafe_or_ambiguous_transitions_never_post() {
    let mut cases = vec![vec![],vec![candidate(),candidate()]];
    for (field,value) in [("id",json!("21")),("to",json!({"id":"31","name":"Other"})),("to",json!({"id":"30"})),("isAvailable",json!(false)),("isAvailable",Value::Null),("hasScreen",json!(true)),("hasScreen",Value::Null),("fields",json!({"resolution":{"required":false}})),("fields",Value::Null)] {
        let mut entry = candidate(); entry[field] = value; cases.push(vec![entry]);
    }
    for field in ["isAvailable","hasScreen","fields","to"] {
        let mut entry = candidate(); entry.as_object_mut().unwrap().remove(field); cases.push(vec![entry]);
    }
    for entries in cases {
        for execute in [false,true] {
            let mut f = Fixture::new(); f.preflight(entries.clone()); f.no_post();
            assert_error(&f.run(&transition(execute)),2,"precondition_failed"); f.assert();
        }
    }
}

#[test]
fn preflight_requires_valid_issue_identity_and_status() {
    for body in [json!({"key":"CANON-1","fields":{"status":status("10","Open")}}),json!({"id":"10001","key":"CANON-1","fields":{"status":{"id":"10"}}}),json!({"id":"10001","key":"CANON-1","fields":{"status":null}})] {
        let mut f = Fixture::new(); f.discovery(); f.no_post();
        f.reply("GET","/issue/TEST-1",Some(("fields","status")),200,body);
        assert_error(&f.run(&transition(true)),3,"invalid_response"); f.assert();
    }
}

#[test]
fn execution_posts_only_transition_once_and_verifies_immutable_issue() {
    for post_status in [200,204] {
        let mut f = Fixture::new(); f.preflight(vec![candidate()]);
        f.reply("POST","/issue/10001/transitions",None,post_status,json!({}));
        f.reply("GET","/issue/10001",Some(("fields","status")),200,issue("30","Actually done"));
        let out = f.run(&transition(true)); assert_eq!(out.exit_code,0,"{}",out.value);
        let data = &out.value["data"];
        assert_eq!(data["mode"],"execute"); assert_eq!(data["post_attempted"],true); assert_eq!(data["verified"],true);
        assert_eq!(data["post_http_status"],post_status); assert_eq!(data["verification_http_status"],200);
        assert_eq!(data["after"],status("30","Actually done")); assert_eq!(data["before"],status("10","Open"));
        assert_eq!(data["issue"]["url"],"https://example.atlassian.net/browse/CANON-1");
        assert!(data["post_error"].is_null()); assert!(data["verification_error"].is_null()); f.assert();
    }
}

#[test]
fn execute_rereads_state_instead_of_trusting_previous_preview() {
    let mut preview = Fixture::new(); preview.preflight(vec![candidate()]); preview.no_post();
    assert_eq!(preview.run(&transition(false)).exit_code,0); preview.assert();
    let mut execute = Fixture::new(); execute.discovery(); execute.no_post();
    execute.reply("GET","/issue/TEST-1",Some(("fields","status")),200,issue("11","Changed since preview"));
    assert_error(&execute.run(&transition(true)),2,"precondition_failed"); execute.assert();
}

#[test]
fn failed_posts_keep_independent_readback_observations_without_retrying() {
    for code in [400,429,500] {
        for (after_id,after_name) in [("30","Done"),("10","Still open")] {
            let mut f = Fixture::new(); f.preflight(vec![candidate()]);
            f.reply("POST","/issue/10001/transitions",None,code,json!({"error":"provider-private-body"}));
            f.reply("GET","/issue/10001",Some(("fields","status")),200,issue(after_id,after_name));
            let out = f.run(&transition(true)); assert_error(&out,4,"write_not_verified");
            let data = &out.value["data"];
            assert_eq!(data["post_attempted"],true); assert_eq!(data["verified"],false);
            assert_eq!(data["post_http_status"],code); assert_eq!(data["post_error"],"http_error");
            assert_eq!(data["verification_http_status"],200); assert_eq!(data["after"],status(after_id,after_name));
            assert_eq!(data["verification_error"],if after_id == "30" { Value::Null } else { json!("status_mismatch") }); f.assert();
        }
    }
}

#[test]
fn successful_post_is_not_success_without_valid_target_readback() {
    for (code,body,error,after) in [
        (403,json!({"error":"provider-private-body"}),"http_error",Value::Null),
        (200,json!({"id":"10001","key":"CANON-1","fields":{"status":{"id":"30"}}}),"invalid_response",Value::Null),
        (200,issue("40","Other"),"status_mismatch",status("40","Other")),
    ] {
        let mut f = Fixture::new(); f.preflight(vec![candidate()]);
        f.reply("POST","/issue/10001/transitions",None,204,Value::Null);
        f.reply("GET","/issue/10001",Some(("fields","status")),code,body);
        let out = f.run(&transition(true)); assert_error(&out,4,"write_not_verified");
        let data = &out.value["data"];
        assert_eq!(data["post_http_status"],204); assert!(data["post_error"].is_null());
        assert_eq!(data["verification_http_status"],code); assert_eq!(data["verification_error"],error);
        assert_eq!(data["after"],after); assert_eq!(data["verified"],false); f.assert();
    }
    let mut f = Fixture::new(); f.preflight(vec![candidate()]);
    f.reply("POST","/issue/10001/transitions",None,204,Value::Null);
    let invalid = f.server.mock("GET",format!("{API}/issue/10001").as_str()).match_query(Matcher::Any).with_status(200).with_body("not json").expect(1).create();
    let out = f.run(&transition(true)); assert_error(&out,4,"write_not_verified");
    assert_eq!(out.value["data"]["verification_error"],"invalid_response"); f.assert(); invalid.assert();
}

// A tiny real HTTP fixture deliberately retains a POST socket without replying,
// or closes it immediately. It continues accepting so readback must still occur.
#[derive(Clone, Copy)]
enum BreakAt { PostTimeout, PostDisconnect, VerificationDisconnect }
struct SocketFixture {
    origin: Url,
    requests: Arc<Mutex<Vec<(String,String)>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl SocketFixture {
    fn new(failure: BreakAt, target: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = Url::parse(&format!("http://{}/",listener.local_addr().unwrap())).unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(vec![])); let recorded = requests.clone();
        let stop = Arc::new(AtomicBool::new(false)); let finished = stop.clone();
        let worker = thread::spawn(move || {
            let deadline = Instant::now()+Duration::from_secs(3);
            let mut retained = Vec::new();
            while !finished.load(Ordering::SeqCst) && Instant::now()<deadline {
                let (mut stream,_) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind()==std::io::ErrorKind::WouldBlock => { thread::sleep(Duration::from_millis(1)); continue; },
                    Err(e) => panic!("fixture accept: {e}"),
                };
                stream.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
                let (method,path,headers,body) = read_request(&mut stream);
                recorded.lock().unwrap().push((method.clone(),path.clone()));
                let (code,response) = if path == "/_edge/tenant_info" {
                    assert!(!headers.to_ascii_lowercase().contains("authorization:"));
                    (200,json!({"cloudId":"11111111-1111-4111-8111-111111111111"}))
                } else {
                    assert!(headers.to_ascii_lowercase().contains(&format!("authorization: {}",BASIC).to_ascii_lowercase()));
                    if method == "POST" {
                        assert_eq!(path,format!("{API}/issue/10001/transitions"));
                        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(),json!({"transition":{"id":"20"}}));
                        match failure {
                            BreakAt::PostTimeout => { retained.push(stream); continue; },
                            BreakAt::PostDisconnect => continue,
                            BreakAt::VerificationDisconnect => (204,Value::Null),
                        }
                    } else if path.starts_with(&format!("{API}/issue/10001?")) {
                        if matches!(failure,BreakAt::VerificationDisconnect) { continue; }
                        (200,if target { issue("30","Done") } else { issue("10","Open") })
                    } else if path.starts_with(&format!("{API}/issue/10001/transitions?")) {
                        (200,json!({"transitions":[candidate()]}))
                    } else {
                        assert!(path.starts_with(&format!("{API}/issue/TEST-1?")),"{path}");
                        (200,issue("10","Open"))
                    }
                };
                let body = if code == 204 { String::new() } else { response.to_string() };
                let response = format!("HTTP/1.1 {code} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        Self { origin, requests, stop, worker:Some(worker) }
    }
    fn run(&self) -> Outcome {
        jira::run(&transition(true),config(),Transport::for_test(self.origin.clone(),self.origin.clone(),Duration::from_millis(100)))
    }
    fn finish(mut self) {
        self.stop.store(true,Ordering::SeqCst); self.worker.take().unwrap().join().unwrap();
        let requests = self.requests.lock().unwrap();
        assert_eq!(requests.as_slice(), &[
            ("GET".into(),"/_edge/tenant_info".into()),
            ("GET".into(),format!("{API}/issue/TEST-1?fields=status")),
            ("GET".into(),format!("{API}/issue/10001/transitions?expand=transitions.fields")),
            ("POST".into(),format!("{API}/issue/10001/transitions")),
            ("GET".into(),format!("{API}/issue/10001?fields=status")),
        ]);
    }
}
impl Drop for SocketFixture {
    fn drop(&mut self) {
        self.stop.store(true,Ordering::SeqCst);
        if let Some(worker) = self.worker.take() { let _ = worker.join(); }
    }
}
fn read_request(stream: &mut TcpStream) -> (String,String,String,Vec<u8>) {
    let mut bytes = Vec::new(); let mut chunk = [0_u8;1024];
    let header_end = loop {
        let count = stream.read(&mut chunk).unwrap(); assert_ne!(count,0);
        bytes.extend_from_slice(&chunk[..count]);
        if let Some(index) = bytes.windows(4).position(|x| x == b"\r\n\r\n") { break index+4; }
        assert!(bytes.len()<65536);
    };
    let headers = String::from_utf8(bytes[..header_end].to_vec()).unwrap();
    let length = headers.lines().find_map(|line| {
        let (name,value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().unwrap())
    }).unwrap_or(0);
    while bytes.len()<header_end+length {
        let count = stream.read(&mut chunk).unwrap(); assert_ne!(count,0); bytes.extend_from_slice(&chunk[..count]);
    }
    let mut parts = headers.lines().next().unwrap().split_whitespace();
    (parts.next().unwrap().into(),parts.next().unwrap().into(),headers,bytes[header_end..header_end+length].to_vec())
}

#[test]
fn timeout_and_disconnect_posts_are_never_retried_and_always_read_back() {
    for failure in [BreakAt::PostTimeout,BreakAt::PostDisconnect] {
        for target in [false,true] {
            let fixture = SocketFixture::new(failure,target);
            let out = fixture.run(); fixture.finish();
            assert_error(&out,4,"write_not_verified");
            let data = &out.value["data"];
            assert_eq!(data["post_attempted"],true); assert!(data["post_http_status"].is_null());
            if matches!(failure,BreakAt::PostTimeout) { assert_eq!(data["post_error"],"timeout"); }
            else { assert!(["connection","request"].contains(&data["post_error"].as_str().unwrap())); }
            assert_eq!(data["verification_http_status"],200);
            assert_eq!(data["after"],if target { status("30","Done") } else { status("10","Open") });
            assert_eq!(data["verification_error"],if target { Value::Null } else { json!("status_mismatch") });
            assert_eq!(data["verified"],false);
        }
    }
}

#[test]
fn verification_disconnect_preserves_successful_post_but_not_verified_success() {
    let fixture = SocketFixture::new(BreakAt::VerificationDisconnect,true);
    let out = fixture.run(); fixture.finish(); assert_error(&out,4,"write_not_verified");
    let data = &out.value["data"];
    assert_eq!(data["post_http_status"],204); assert!(data["post_error"].is_null());
    assert!(data["verification_http_status"].is_null()); assert_eq!(data["verification_error"],"transport_error");
    assert!(data["after"].is_null()); assert_eq!(data["verified"],false);
}

#[test]
fn described_transition_fields_match_real_preview_noop_and_execute_outcomes() {
    let description = crate::discovery::describe("jira.issue.transition").unwrap();
    let described: Vec<_> = description["output"]["data_shape"]["fields"]
        .as_object().unwrap().keys().collect();
    for mode in ["preview", "noop", "execute"] {
        let mut fixture = Fixture::new();
        if mode == "noop" {
            fixture.discovery();
            fixture.reply("GET", "/issue/TEST-1", Some(("fields", "status")), 200, issue("30", "Done"));
            fixture.no_post();
        } else {
            fixture.preflight(vec![candidate()]);
            if mode == "execute" {
                fixture.reply("POST", "/issue/10001/transitions", None, 204, Value::Null);
                fixture.reply("GET", "/issue/10001", Some(("fields", "status")), 200, issue("30", "Done"));
            } else {
                fixture.no_post();
            }
        }
        let outcome = fixture.run(&transition(mode == "execute"));
        assert_eq!(outcome.exit_code, 0, "{}", outcome.value);
        assert_eq!(outcome.value["data"]["mode"], mode);
        let actual: Vec<_> = outcome.value["data"].as_object().unwrap().keys().collect();
        assert_eq!(actual, described, "description must cover the real {mode} result");
        fixture.assert();
    }
}

#[test]
fn described_arguments_match_the_parser_contract() {
    use clap::CommandFactory;
    let mut parser = Cli::command();
    parser.build();
    let issue_commands = parser.find_subcommand("jira").unwrap()
        .find_subcommand("issue").unwrap();
    for command in issue_commands.get_subcommands().filter(|command| command.get_name() != "help") {
        let name = format!("jira.issue.{}", command.get_name());
        let description = crate::discovery::describe(&name).unwrap();
        let described = description["parameters"].as_array().unwrap();
        let args: Vec<_> = command.get_arguments()
            .filter(|arg| !["site", "email", "human", "help", "version"].contains(&arg.get_id().as_str()))
            .collect();
        assert_eq!(args.len(), described.len(), "{name}");
        for arg in args {
            let name = arg.get_long().map(|name| format!("--{name}"))
                .unwrap_or_else(|| arg.get_value_names().unwrap()[0].to_string());
            let parameter = described.iter().find(|parameter| parameter["name"] == name)
                .unwrap_or_else(|| panic!("missing parameter {name}"));
            assert_eq!(parameter["required"], arg.is_required_set(), "{name}");
            let kind = if arg.get_long().is_none() { "positional" }
                else if matches!(arg.get_action(), clap::ArgAction::SetTrue) { "flag" }
                else { "option" };
            assert_eq!(parameter["kind"], kind, "{name}");
            if let Some(default) = parameter.get("default") {
                assert_eq!(default.to_string().trim_matches('"'), arg.get_default_values()[0].to_str().unwrap(), "{name}");
            }
        }
    }
}
