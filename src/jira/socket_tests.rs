use super::*;
use std::{io::{Read, Write}, net::{TcpListener, TcpStream}, thread::{self, JoinHandle}, time::Instant};

struct Step {
    method: &'static str,
    path: String,
    fields: Option<&'static str>,
    request: Option<Value>,
    response: Option<(u16, Value)>,
}
fn step(method: &'static str, path: &str, fields: Option<&'static str>, request: Option<Value>, status: u16, response: Value) -> Step {
    Step { method, path:format!("{API}{path}"), fields, request, response:Some((status,response)) }
}
fn discovery() -> Step {
    Step { method:"GET", path:"/_edge/tenant_info".into(), fields:None, request:None, response:Some((200,json!({"cloudId":"11111111-1111-4111-8111-111111111111"}))) }
}
struct Sequence { origin: Url, thread: Option<JoinHandle<()>> }
impl Sequence {
    fn new(steps: Vec<Step>) -> Self {
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin=Url::parse(&format!("http://{}/",listener.local_addr().unwrap())).unwrap();
        let worker=thread::spawn(move || {
            let deadline=Instant::now()+Duration::from_secs(4);
            for step in steps {
                let mut stream=loop {
                    match listener.accept() {
                        Ok((stream,_)) => break stream,
                        Err(e) if e.kind()==std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now()<deadline,"missing expected {} {}",step.method,step.path);
                            thread::sleep(Duration::from_millis(1));
                        }
                        Err(e) => panic!("fixture accept: {e}"),
                    }
                };
                // macOS can inherit O_NONBLOCK from the listener.
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
                stream.set_write_timeout(Some(Duration::from_secs(1))).unwrap();
                let (headers,body)=request(&mut stream);
                let mut lines=headers.lines();
                let first=lines.next().unwrap();
                let parts:Vec<_>=first.split_whitespace().collect();
                assert_eq!(parts[0],step.method);
                let target=Url::parse(&format!("http://fixture.invalid{}",parts[1])).unwrap();
                assert_eq!(target.path(),step.path);
                let pairs:Vec<_>=target.query_pairs().collect();
                match step.fields {
                    Some(fields) => assert_eq!(pairs,vec![("fields".into(),fields.into())]),
                    None => assert!(pairs.is_empty()),
                }
                let authorization=lines.find_map(|line|line.split_once(':').filter(|(name,_)|name.eq_ignore_ascii_case("authorization")).map(|(_,value)|value.trim()));
                if step.path=="/_edge/tenant_info" { assert!(authorization.is_none()); }
                else { assert_eq!(authorization,Some(BASIC)); }
                if let Some(expected)=step.request { assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(),expected); }
                else { assert!(body.is_empty()); }
                if let Some((status,value))=step.response {
                    let body=if status==204 { Vec::new() } else { serde_json::to_vec(&value).unwrap() };
                    write!(stream,"HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).unwrap();
                    stream.write_all(&body).unwrap();
                }
                // None intentionally drops the connection after consuming exactly one write.
            }
        });
        Self { origin, thread:Some(worker) }
    }
    fn run(&self,args:&[&str])->Outcome {
        let prepared=prepare(parse(args)).unwrap_or_else(|_|panic!("prepared synthetic operation"));
        dispatch(prepared,config(),Transport::for_test(self.origin.clone(),self.origin.clone(),Duration::from_secs(2)))
    }
    fn assert(mut self) { self.thread.take().unwrap().join().expect("fixture assertions"); }
}
impl Drop for Sequence {
    fn drop(&mut self) { if let Some(worker)=self.thread.take() { let _=worker.join(); } }
}
fn request(stream:&mut TcpStream)->(String,Vec<u8>) {
    let mut bytes=Vec::new(); let mut buffer=[0;4096];
    let header_end=loop {
        let count=stream.read(&mut buffer).unwrap(); assert_ne!(count,0);
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(pos)=bytes.windows(4).position(|part|part==b"\r\n\r\n") { break pos+4; }
    };
    let headers=String::from_utf8(bytes[..header_end].to_vec()).unwrap();
    let length=headers.lines().find_map(|line|line.split_once(':').filter(|(name,_)|name.eq_ignore_ascii_case("content-length")).map(|(_,value)|value.trim().parse::<usize>().unwrap())).unwrap_or(0);
    while bytes.len()<header_end+length {
        let count=stream.read(&mut buffer).unwrap(); assert_ne!(count,0); bytes.extend_from_slice(&buffer[..count]);
    }
    (headers,bytes[header_end..header_end+length].to_vec())
}

#[test]
fn comment_edit_detects_actual_visibility_race_and_exact_body_readback() {
    let input=Input::json(rich());
    for visibility_matches in [true,false] {
        let mut after=comment(rich());
        if !visibility_matches { after["visibility"]=json!({"type":"role","value":"Other"}); }
        let f=Sequence::new(vec![
            discovery(),
            step("GET","/issue/OLD-1",Some("summary"),None,200,issue(json!({"summary":"Example"}))),
            step("GET","/issue/10001/comment/20001",None,None,200,comment(plain())),
            step("PUT","/issue/10001/comment/20001",None,Some(json!({"body":rich(),"visibility":comment(plain())["visibility"]})),200,comment(rich())),
            step("GET","/issue/10001/comment/20001",None,None,200,after.clone()),
        ]);
        let out=f.run(&["comment","edit","OLD-1","20001","--document-file",input.path(),"--execute"]);
        if visibility_matches { good(&out); } else { failed(&out,4,"write_not_verified"); assert_eq!(out.value["data"]["verification_error"],"content_mismatch"); }
        assert_eq!(out.value["data"]["before"]["body"],plain()); assert_eq!(out.value["data"]["after"],after); f.assert();
    }
}

#[test]
fn disconnected_known_updates_read_back_once_but_never_claim_verified() {
    let input=Input::json(json!({"summary":"After"}));
    for kind in ["update","assign","edit"] {
        let before=if kind=="assign" { issue(json!({"assignee":{"accountId":"old"},"project":{"id":"100"}})) } else { issue(json!({"summary":"Before"})) };
        let fields=if kind=="assign" { "assignee,project" } else { "summary" };
        let mut steps=vec![discovery(),step("GET","/issue/OLD-1",Some(fields),None,200,before)];
        let (path,body,after,read_fields)=match kind {
            "update" => {
                steps.push(step("GET","/issue/10001/editmeta",None,None,200,json!({"fields":{"summary":{"operations":["set"]}}})));
                ("/issue/10001",json!({"fields":{"summary":"After"}}),issue(json!({"summary":"After"})),Some("summary"))
            }
            "assign" => ("/issue/10001/assignee",json!({"accountId":null}),issue(json!({"assignee":null,"project":{"id":"100"}})),Some("assignee,project")),
            _ => {
                steps.push(step("GET","/issue/10001/comment/20001",None,None,200,comment(rich())));
                ("/issue/10001/comment/20001",json!({"body":plain(),"visibility":comment(rich())["visibility"]}),comment(plain()),None)
            }
        };
        let mut write=step("PUT",path,None,Some(body),204,Value::Null); write.response=None; steps.push(write);
        let read_path=if kind=="assign" { "/issue/10001" } else { path };
        steps.push(step("GET",read_path,read_fields,None,200,after.clone()));
        let f=Sequence::new(steps);
        let args=match kind {
            "update" => vec!["issue","update","OLD-1","--fields-file",input.path(),"--execute"],
            "assign" => vec!["issue","assign","OLD-1","--unassign","--execute"],
            _ => vec!["comment","edit","OLD-1","20001","--text","Example","--execute"],
        };
        let out=f.run(&args); failed(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["write_http_status"],Value::Null); assert_ne!(out.value["data"]["write_error"],Value::Null);
        assert_eq!(out.value["data"]["after"],after); assert_eq!(out.value["data"]["verification_error"],Value::Null); assert_eq!(out.value["data"]["verified"],false); f.assert();
    }
}

#[test]
fn disconnected_creations_never_search_for_an_unknown_resource_or_retry() {
    let input=Input::json(create_fields());
    for comment in [false,true] {
        let mut steps=vec![discovery()];
        let (path,body,args)=if comment {
            steps.push(step("GET","/issue/OLD-1",Some("summary"),None,200,issue(json!({"summary":"Example"}))));
            ("/issue/10001/comment",json!({"body":plain()}),vec!["comment","add","OLD-1","--text","Example","--execute"])
        } else {
            steps.push(step("GET","/project/TEST",None,None,200,project()));
            ("/issue",json!({"fields":bound_fields()}),vec!["issue","create","--fields-file",input.path(),"--execute"])
        };
        let mut write=step("POST",path,None,Some(body),201,Value::Null); write.response=None; steps.push(write);
        let f=Sequence::new(steps); let out=f.run(&args); failed(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["verification_error"],"unknown_identity"); assert_eq!(out.value["data"]["verification_http_status"],Value::Null); f.assert();
    }
}

#[test]
fn failed_readback_keeps_confirmed_write_and_http_observations_separate() {
    let input=Input::json(json!({"summary":"After"}));
    for (status,body,error) in [(403,json!({"message":"provider-private-body"}),"http_error"),(200,json!({"id":"10001","key":"MOVED-1"}),"invalid_response")] {
        let f=Sequence::new(vec![
            discovery(),
            step("GET","/issue/OLD-1",Some("summary"),None,200,issue(json!({"summary":"Before"}))),
            step("GET","/issue/10001/editmeta",None,None,200,json!({"fields":{"summary":{"operations":["set"]}}})),
            step("PUT","/issue/10001",None,Some(json!({"fields":{"summary":"After"}})),204,Value::Null),
            step("GET","/issue/10001",Some("summary"),None,status,body),
        ]);
        let out=f.run(&["issue","update","OLD-1","--fields-file",input.path(),"--execute"]); failed(&out,4,"write_not_verified");
        assert_eq!(out.value["data"]["write_http_status"],204); assert_eq!(out.value["data"]["write_error"],Value::Null);
        assert_eq!(out.value["data"]["verification_http_status"],status); assert_eq!(out.value["data"]["verification_error"],error); f.assert();
    }
}
