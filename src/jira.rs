use crate::{cli::IssueCommand, config::{self, Config}, http::Transport, output::{Failure, Outcome}};
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;

fn invalid() -> Failure {
    Failure::new("invalid_response", "The server returned an invalid issue or transition response.", 3).status(200)
}

fn precondition() -> Failure {
    Failure::new("precondition_failed", "The current issue or transition does not meet the requested preconditions.", 2)
}

pub fn validate(command: &IssueCommand) -> Result<(), Failure> {
    match command {
        IssueCommand::Get { issue, fields } => {
            config::validate_issue(issue)?;
            config::validate_fields(fields)
        }
        IssueCommand::Transitions { issue } => config::validate_issue(issue),
        IssueCommand::Transition { issue, transition_id, expect_status_id, to_status_id, .. } => {
            config::validate_issue(issue)?;
            config::validate_status_ids(transition_id, expect_status_id, to_status_id)
        }
    }
}

fn endpoint(base: &Url, issue: &str, transitions: bool) -> Url {
    let mut url = base.clone();
    let mut path = url.path_segments_mut().expect("API base");
    path.pop_if_empty().push("issue").push(issue);
    if transitions { path.push("transitions"); }
    drop(path);
    url
}

fn issue_get(transport: &Transport, config: &Config, base: &Url, issue: &str, fields: &str) -> Result<Value, Failure> {
    let mut url = endpoint(base, issue, false);
    url.query_pairs_mut().append_pair("fields", fields);
    let value = transport.get(url, config)?;
    identity(&value)?;
    Ok(value)
}

fn identity(value: &Value) -> Result<(&str, &str), Failure> {
    if !value.is_object() { return Err(invalid()); }
    Ok((value.get("id").and_then(Value::as_str).ok_or_else(invalid)?,
        value.get("key").and_then(Value::as_str).ok_or_else(invalid)?))
}

fn transitions_get(transport: &Transport, config: &Config, base: &Url, issue: &str) -> Result<Value, Failure> {
    let mut url = endpoint(base, issue, true);
    url.query_pairs_mut().append_pair("expand", "transitions.fields");
    let value = transport.get(url, config)?;
    if !value.is_object() || !value.get("transitions").is_some_and(Value::is_array) { return Err(invalid()); }
    Ok(value)
}

#[derive(Clone, Serialize)]
struct Status {
    id: String,
    name: String,
}

fn status(value: &Value) -> Result<Status, Failure> {
    let value = value.get("fields").and_then(|f| f.get("status")).ok_or_else(invalid)?;
    Ok(Status {
        id: value.get("id").and_then(Value::as_str).ok_or_else(invalid)?.to_owned(),
        name: value.get("name").and_then(Value::as_str).ok_or_else(invalid)?.to_owned(),
    })
}

pub fn run(command: &IssueCommand, config: Config, transport: Transport) -> Outcome {
    let name = match command {
        IssueCommand::Get { .. } => "jira.issue.get",
        IssueCommand::Transitions { .. } => "jira.issue.transitions",
        IssueCommand::Transition { .. } => "jira.issue.transition",
    };
    let result = (|| {
        validate(command)?;
        let base = transport.discover(&config)?;
        match command {
            IssueCommand::Get { issue, fields } => issue_get(&transport, &config, &base, issue, fields).map(|v| Outcome::success(name, v)),
            IssueCommand::Transitions { issue } => transitions_get(&transport, &config, &base, issue).map(|v| Outcome::success(name, v)),
            IssueCommand::Transition { issue, transition_id, expect_status_id, to_status_id, execute } => {
                transition(&transport, &config, &base, issue, transition_id, expect_status_id, to_status_id, *execute)
            }
        }
    })();
    result.unwrap_or_else(|e| Outcome::failure(Some(name), e, None))
}

#[allow(clippy::too_many_arguments)]
fn transition(transport: &Transport, config: &Config, base: &Url, requested: &str, transition_id: &str, expected: &str, target: &str, execute: bool) -> Result<Outcome, Failure> {
    let command = "jira.issue.transition";
    let issue = issue_get(transport, config, base, requested, "status")?;
    let (id, key) = identity(&issue)?;
    let before = status(&issue)?;
    let mut browse = config.site.clone();
    browse.path_segments_mut().expect("validated site").pop_if_empty().push("browse").push(key);
    let mut data = json!({
        "mode": if execute {"execute"} else {"preview"},
        "site": config.site.as_str(), "requested_issue": requested,
        "issue":{"id":id,"key":key,"url":browse.as_str()}, "before":before,
        "transition":null,"body":null,"post_attempted":false,"post_http_status":null,
        "post_error":null,"after":null,"verification_http_status":null,"verification_error":null,"verified":false
    });
    if before.id == target {
        data["mode"] = json!("noop");
        data["after"] = json!(before);
        data["verified"] = json!(true);
        return Ok(Outcome::success(command, data));
    }
    if before.id != expected { return Err(precondition()); }
    let metadata = transitions_get(transport, config, base, id)?;
    let mut candidates = metadata["transitions"].as_array().expect("validated array").iter()
        .filter(|entry| entry.get("id").and_then(Value::as_str) == Some(transition_id));
    let selected = candidates.next().ok_or_else(precondition)?;
    if candidates.next().is_some() { return Err(precondition()); }
    let to = selected.get("to").ok_or_else(precondition)?;
    if to.get("id").and_then(Value::as_str) != Some(target)
        || to.get("name").and_then(Value::as_str).is_none()
        || selected.get("name").and_then(Value::as_str).is_none()
        || selected.get("isAvailable").and_then(Value::as_bool) != Some(true)
        || selected.get("hasScreen").and_then(Value::as_bool) != Some(false)
        || !selected.get("fields").and_then(Value::as_object).is_some_and(|fields| fields.is_empty()) {
        return Err(precondition());
    }
    data["transition"] = json!({"id":transition_id,"name":selected["name"],"to":{"id":target,"name":to["name"]}});
    data["body"] = json!({"transition":{"id":transition_id}});
    if !execute { return Ok(Outcome::success(command, data)); }
    data["post_attempted"] = json!(true);
    let post = transport.post(endpoint(base, id, true), config, &data["body"]);
    data["post_http_status"] = json!(post.status);
    data["post_error"] = json!(post.error);
    let verification = issue_get(transport, config, base, id, "status").and_then(|v| status(&v));
    let verified_target = match verification {
        Ok(after) => {
            data["verification_http_status"] = json!(200);
            let matches = after.id == target;
            data["after"] = json!(after);
            if !matches { data["verification_error"] = json!("status_mismatch"); }
            matches
        }
        Err(error) => {
            data["verification_http_status"] = json!(error.http_status);
            data["verification_error"] = json!(match error.code {
                "http_error" => "http_error",
                "transport_error" => "transport_error",
                _ => "invalid_response",
            });
            false
        }
    };
    let verified = post.error.is_none() && verified_target;
    data["verified"] = json!(verified);
    if verified { Ok(Outcome::success(command, data)) }
    else {
        let mut failure = Failure::new("write_not_verified", "The attempted write was not verified; inspect the independent POST and readback observations. Do not retry automatically.", 4);
        failure.http_status = post.status;
        Ok(Outcome::failure(Some(command), failure, Some(data)))
    }
}
