use crate::{config::Account, input::{load_text, text_arguments}, output::{Failure, Outcome}};
use self::cli::{BitbucketCommand, PrCommand};
pub mod cli;
pub mod discovery;
mod operations;
use reqwest::{blocking::{Client, RequestBuilder}, header::ACCEPT};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};
use url::Url;
use uuid::Uuid;

fn arguments() -> Failure {
    Failure::new("invalid_arguments", "The Bitbucket arguments or text input are invalid.", 2)
}
fn invalid() -> Failure {
    Failure::new("invalid_response", "The server returned an invalid Bitbucket response.", 3).status(200)
}
fn precondition() -> Failure {
    Failure::new("precondition_failed", "The pull request or parent comment does not meet the requested preconditions.", 2)
}
fn transport_error(error: reqwest::Error) -> Failure {
    Failure::new("transport_error", if error.is_timeout() { "The request timed out." }
        else if error.is_connect() { "The connection failed." } else { "The request failed." }, 3)
}
fn segment(value: &str) -> bool {
    !value.trim().is_empty() && value != "." && value != ".."
        && !value.chars().any(|c| c == '/' || c == '\\' || c.is_control())
}
fn branch(value: &str) -> bool {
    !value.trim().is_empty() && value != "." && value != ".."
        && !value.chars().any(|c| c == '\\' || c.is_control())
}
fn reviewer_id(value: &str) -> Result<Uuid, Failure> {
    Uuid::parse_str(value).map_err(|_| arguments())
}

pub fn validate(command: &PrCommand) -> Result<(), Failure> {
    let (workspace, repo) = match command {
        PrCommand::Get { workspace, repo, pr_id } => {
            if *pr_id == 0 { return Err(arguments()); }
            (workspace, repo)
        }
        PrCommand::Comments { workspace, repo, pr_id, page, pagelen } => {
            if *pr_id == 0 || *page == 0 || !(1..=100).contains(pagelen) { return Err(arguments()); }
            (workspace, repo)
        }
        PrCommand::Create { workspace, repo, source, destination, title, description, description_file, reviewer, .. } => {
            if !branch(source) || !branch(destination) || source == destination
                || title.trim().is_empty() || title.chars().any(char::is_control) {
                return Err(arguments());
            }
            text_arguments(description.as_deref(), description_file.as_deref(), false)?;
            let mut seen = HashSet::with_capacity(reviewer.len());
            for value in reviewer {
                if !seen.insert(reviewer_id(value)?) { return Err(arguments()); }
            }
            (workspace, repo)
        }
        PrCommand::Reply { workspace, repo, pr_id, parent_id, content, content_file, .. } => {
            if *pr_id == 0 || *parent_id == 0 { return Err(arguments()); }
            text_arguments(content.as_deref(), content_file.as_deref(), true)?;
            (workspace, repo)
        }
        _ => return operations::validate_pr(command),
    };
    if !segment(workspace) || !segment(repo) { return Err(arguments()); }
    Ok(())
}

struct Transport {
    client: Client,
    base: Url,
}
struct PostResult {
    status: Option<u16>,
    error: Option<&'static str>,
    resource: Option<Value>,
}
impl Transport {
    fn new() -> Result<Self, Failure> {
        let client = Client::builder().https_only(true).timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none()).retry(reqwest::retry::never())
            .build().map_err(transport_error)?;
        Ok(Self { client, base: Url::parse("https://api.bitbucket.org/2.0/").expect("constant URL") })
    }
    #[cfg(test)]
    fn for_test(origin: Url, timeout: Duration) -> Self {
        assert!(origin.host_str().is_some_and(|h| h == "127.0.0.1" || h == "localhost"));
        assert!(origin.username().is_empty() && origin.password().is_none());
        let client = Client::builder().timeout(timeout).no_proxy()
            .redirect(reqwest::redirect::Policy::none()).retry(reqwest::retry::never()).build().unwrap();
        Self { client, base: origin.join("/2.0/").unwrap() }
    }
    fn authorize(&self, request: RequestBuilder, url: &Url, account: &Account) -> Result<RequestBuilder, Failure> {
        if url.origin() != self.base.origin() {
            return Err(Failure::new("configuration", "API origin is not allowed.", 2));
        }
        Ok(request.basic_auth(&account.email, Some(&account.token)))
    }
    fn get(&self, url: Url, account: &Account) -> Result<Value, Failure> {
        let response = self.authorize(self.client.get(url.clone()), &url, account)?
            .header(ACCEPT, "application/json").send().map_err(transport_error)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(Failure::new("http_error", "The server rejected the request.", 3).status(status));
        }
        let bytes = response.bytes().map_err(|e| transport_error(e).status(status))?;
        serde_json::from_slice(&bytes).map_err(|_| invalid())
    }
    fn get_text(&self, url: Url, account: &Account) -> Result<String, Failure> {
        self.get_text_response(url, account, None).map(|(text, _, _)| text)
    }
    fn get_text_response(&self, url: Url, account: &Account, range: Option<&str>) -> Result<(String, u16, Option<String>), Failure> {
        let mut request = self.authorize(self.client.get(url.clone()), &url, account)?.header(ACCEPT, "text/plain");
        if let Some(range) = range { request = request.header(reqwest::header::RANGE, range); }
        let mut response = request.send().map_err(transport_error)?;
        let status = response.status().as_u16();
        if status != 200 && !(range.is_some() && status == 206) {
            return Err(Failure::new("http_error", "The server rejected the request.", 3).status(status));
        }
        let content_range = response.headers().get(reqwest::header::CONTENT_RANGE)
            .map(|value| value.to_str().map(str::to_owned).map_err(|_| invalid().status(status))).transpose()?;
        if status == 206 && content_range.is_none() { return Err(invalid().status(status)); }
        let mut text = String::new();
        std::io::Read::read_to_string(&mut response, &mut text).map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData { invalid().status(status) }
            else { Failure::new("transport_error", "The response body could not be read.", 3).status(status) }
        })?;
        Ok((text, status, content_range))
    }
    fn put(&self, url: Url, account: &Account, body: &Value) -> PostResult {
        let request = match self.authorize(self.client.put(url.clone()), &url, account) {
            Ok(request) => request,
            Err(_) => return PostResult { status: None, error: Some("request"), resource: None },
        };
        let response = match request.header(ACCEPT, "application/json").json(body).send() {
            Ok(response) => response,
            Err(error) => return PostResult { status: None, error: Some(post_transport_code(&error)), resource: None },
        };
        let status = Some(response.status().as_u16());
        if status != Some(200) { return PostResult { status, error: Some("http_error"), resource: None }; }
        let bytes = match response.bytes() {
            Ok(bytes) => bytes,
            Err(error) => return PostResult { status, error: Some(post_transport_code(&error)), resource: None },
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if positive_id(&value).is_some() => PostResult { status, error: None, resource: Some(value) },
            _ => PostResult { status, error: Some("invalid_response"), resource: None },
        }
    }
    fn post(&self, url: Url, account: &Account, body: &Value) -> PostResult {
        let request = match self.authorize(self.client.post(url.clone()), &url, account) {
            Ok(request) => request,
            Err(_) => return PostResult { status: None, error: Some("request"), resource: None },
        };
        let response = match request.header(ACCEPT, "application/json").json(body).send() {
            Ok(response) => response,
            Err(error) => return PostResult { status: None, error: Some(post_transport_code(&error)), resource: None },
        };
        let status = Some(response.status().as_u16());
        if status != Some(201) { return PostResult { status, error: Some("http_error"), resource: None }; }
        let bytes = match response.bytes() {
            Ok(bytes) => bytes,
            Err(error) => return PostResult { status, error: Some(post_transport_code(&error)), resource: None },
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if positive_id(&value).is_some() => PostResult { status, error: None, resource: Some(value) },
            _ => PostResult { status, error: Some("invalid_response"), resource: None },
        }
    }
    fn endpoint(&self, workspace: &str, repo: &str, suffix: &[&str]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut().expect("API base").pop_if_empty()
            .extend(["repositories", workspace, repo]).extend(suffix.iter().copied());
        url
    }
}
fn post_transport_code(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() { "timeout" } else if error.is_connect() { "connection" } else { "request" }
}
fn positive_id(value: &Value) -> Option<u64> {
    value.get("id").and_then(Value::as_u64).filter(|id| *id > 0)
}
fn valid_pr(value: &Value, id: u64) -> Result<(), Failure> {
    if positive_id(value) != Some(id) || value.get("title").and_then(Value::as_str).is_none()
        || value.get("state").and_then(Value::as_str).is_none()
        || value.get("description").is_some_and(|v| !v.is_null() && !v.is_string()) {
        return Err(invalid());
    }
    Ok(())
}
fn valid_comment(value: &Value, id: u64, pr_id: u64) -> Result<(), Failure> {
    if positive_id(value) != Some(id)
        || value.get("pullrequest").is_some_and(|pr| positive_id(pr) != Some(pr_id)) {
        return Err(invalid());
    }
    Ok(())
}
fn get_pr(transport: &Transport, account: &Account, workspace: &str, repo: &str, id: u64) -> Result<Value, Failure> {
    let value = transport.get(transport.endpoint(workspace, repo, &["pullrequests", &id.to_string()]), account)?;
    valid_pr(&value, id)?;
    Ok(value)
}
fn name(command: &PrCommand) -> &'static str { command.operation() }

pub struct Prepared { command: BitbucketCommand }

pub fn prepare(mut command: BitbucketCommand) -> Result<Prepared, Failure> {
    operations::prepare(&mut command)?;
    Ok(Prepared { command })
}

pub fn dispatch(prepared: Prepared, account: Account) -> Outcome {
    match Transport::new() {
        Ok(transport) => dispatch_with(&prepared, &account, &transport),
        Err(error) => Outcome::failure(Some(prepared.command.operation()), error, None),
    }
}

fn dispatch_with(prepared: &Prepared, account: &Account, transport: &Transport) -> Outcome {
    match &prepared.command {
        BitbucketCommand::Pr { command: command @ (PrCommand::Get { .. } | PrCommand::Comments { .. }
            | PrCommand::Create { .. } | PrCommand::Reply { .. }) } => run_legacy(command, account, transport),
        command => operations::run(command, account, transport)
            .unwrap_or_else(|error| Outcome::failure(Some(command.operation()), error, None)),
    }
}

#[cfg(test)]
fn run_with(command: &PrCommand, account: &Account, transport: &Transport) -> Outcome {
    match prepare(BitbucketCommand::Pr { command: command.clone() }) {
        Ok(prepared) => dispatch_with(&prepared, account, transport),
        Err(error) => Outcome::failure(Some(command.operation()), error, None),
    }
}
fn run_legacy(command: &PrCommand, account: &Account, transport: &Transport) -> Outcome {
    let result = (|| {
        validate(command)?;
        match command {
            PrCommand::Get { workspace, repo, pr_id } => {
                get_pr(transport, account, workspace, repo, *pr_id).map(|value| Outcome::success(name(command), value))
            }
            PrCommand::Comments { workspace, repo, pr_id, page, pagelen } => {
                let mut url = transport.endpoint(workspace, repo, &["pullrequests", &pr_id.to_string(), "comments"]);
                url.query_pairs_mut().append_pair("page", &page.to_string()).append_pair("pagelen", &pagelen.to_string());
                let value = transport.get(url, account)?;
                let comments = value.get("values").and_then(Value::as_array).ok_or_else(invalid)?;
                for comment in comments {
                    let id = positive_id(comment).ok_or_else(invalid)?;
                    valid_comment(comment, id, *pr_id)?;
                }
                Ok(Outcome::success(name(command), value))
            }
            PrCommand::Create { workspace, repo, source, destination, title, description, reviewer, draft, close_source_branch, execute, .. } => {
                let mut body = json!({"title":title,"source":{"branch":{"name":source}},
                    "destination":{"branch":{"name":destination}},
                    "draft":draft,"close_source_branch":close_source_branch});
                if let Some(description) = description { body["description"] = json!(description); }
                if !reviewer.is_empty() {
                    let reviewers: Vec<Value> = reviewer.iter().map(|value| {
                        reviewer_id(value).map(|id| json!({"uuid":format!("{{{id}}}")}))
                    }).collect::<Result<_, _>>()?;
                    body["reviewers"] = json!(reviewers);
                }
                let mut preflight = json!({});
                for (side, branch_name) in [("source", source), ("destination", destination)] {
                    let value = transport.get(transport.endpoint(workspace, repo, &["refs", "branches", branch_name]), account)?;
                    if value.get("name").and_then(Value::as_str) != Some(branch_name.as_str())
                        || !value.pointer("/target/hash").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
                        return Err(invalid());
                    }
                    preflight[side] = value;
                }
                let data = write_data(*execute, workspace, repo, None, None, body, preflight);
                finish_write(command, account, transport, data, transport.endpoint(workspace, repo, &["pullrequests"]))
            }
            PrCommand::Reply { workspace, repo, pr_id, parent_id, content, execute, .. } => {
                let content = content.as_ref().expect("prepared required text");
                let pr = get_pr(transport, account, workspace, repo, *pr_id)?;
                let parent = transport.get(transport.endpoint(workspace, repo,
                    &["pullrequests", &pr_id.to_string(), "comments", &parent_id.to_string()]), account)?;
                valid_comment(&parent, *parent_id, *pr_id)?;
                match parent.get("deleted").and_then(Value::as_bool) {
                    Some(false) => {}, Some(true) => return Err(precondition()), None => return Err(invalid()),
                }
                let data = write_data(*execute, workspace, repo, Some(*pr_id), Some(*parent_id),
                    json!({"content":{"raw":content},"parent":{"id":parent_id}}),
                    json!({"pull_request":pr,"parent":parent}));
                finish_write(command, account, transport, data,
                    transport.endpoint(workspace, repo, &["pullrequests", &pr_id.to_string(), "comments"]))
            }
            _ => unreachable!("legacy command"),
        }
    })();
    result.unwrap_or_else(|error| Outcome::failure(Some(name(command)), error, None))
}
fn write_data(execute: bool, workspace: &str, repo: &str, pr_id: Option<u64>, parent_id: Option<u64>, body: Value, preflight: Value) -> Value {
    json!({"mode":if execute {"execute"} else {"preview"},"workspace":workspace,"repo":repo,
        "pr_id":pr_id,"parent_id":parent_id,"body":body,"preflight":preflight,
        "post_attempted":false,"post_http_status":null,"post_error":null,"resource":null,"after":null,
        "verification_http_status":null,"verification_error":null,"verified":false})
}
fn create_matches(after: &Value, body: &Value) -> bool {
    if ["title", "draft", "close_source_branch"].iter().any(|key| after.get(*key) != body.get(*key))
        || ["/source/branch/name", "/destination/branch/name"].iter().any(|path| after.pointer(path) != body.pointer(path))
        || body.get("description").is_some_and(|description| after.get("description") != Some(description)) {
        return false;
    }
    let Some(requested) = body.get("reviewers").and_then(Value::as_array) else { return true; };
    let Some(observed) = after.get("reviewers").and_then(Value::as_array) else { return false; };
    requested.iter().all(|reviewer| {
        let id = reviewer["uuid"].as_str().and_then(|s| Uuid::parse_str(s).ok());
        observed.iter().any(|value| value.get("uuid").and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok()).is_some_and(|other| Some(other) == id))
    })
}
fn finish_write(command: &PrCommand, account: &Account, transport: &Transport, mut data: Value, post_url: Url) -> Result<Outcome, Failure> {
    if data["mode"] == "preview" { return Ok(Outcome::success(name(command), data)); }
    data["post_attempted"] = json!(true);
    let post = transport.post(post_url, account, &data["body"]);
    data["post_http_status"] = json!(post.status);
    data["post_error"] = json!(post.error);
    if let Some(resource) = post.resource {
        let id = positive_id(&resource).expect("POST identity");
        data["resource"] = resource;
        let url = match command {
            PrCommand::Create { workspace, repo, .. } => {
                data["pr_id"] = json!(id);
                transport.endpoint(workspace, repo, &["pullrequests", &id.to_string()])
            }
            PrCommand::Reply { workspace, repo, pr_id, .. } =>
                transport.endpoint(workspace, repo, &["pullrequests", &pr_id.to_string(), "comments", &id.to_string()]),
            _ => unreachable!("write command"),
        };
        match transport.get(url, account) {
            Ok(after) => {
                data["verification_http_status"] = json!(200);
                let valid = match command {
                    PrCommand::Create { .. } => valid_pr(&after, id),
                    PrCommand::Reply { pr_id, .. } => valid_comment(&after, id, *pr_id),
                    _ => unreachable!("write command"),
                };
                let matches = valid.is_ok() && match command {
                    PrCommand::Create { .. } => create_matches(&after, &data["body"]),
                    PrCommand::Reply { .. } => after.pointer("/parent/id") == data["body"].pointer("/parent/id")
                        && after.pointer("/content/raw") == data["body"].pointer("/content/raw")
                        && after.get("deleted").and_then(Value::as_bool) == Some(false),
                    _ => unreachable!("write command"),
                };
                data["verification_error"] = if valid.is_err() { json!("invalid_response") }
                    else if !matches { json!("content_mismatch") } else { Value::Null };
                if valid.is_ok() { data["after"] = after; }
                data["verified"] = json!(matches && post.error.is_none());
            }
            Err(error) => {
                data["verification_http_status"] = json!(error.http_status);
                data["verification_error"] = json!(match error.code {
                    "http_error" => "http_error", "transport_error" => "transport_error", _ => "invalid_response",
                });
            }
        }
    }
    if data["verified"] == true { Ok(Outcome::success(name(command), data)) }
    else {
        let mut failure = Failure::new("write_not_verified", "The attempted write was not verified; inspect the independent POST and readback observations. Do not retry automatically.", 4);
        failure.http_status = post.status;
        Ok(Outcome::failure(Some(name(command)), failure, Some(data)))
    }
}

#[cfg(test)]
mod tests;
