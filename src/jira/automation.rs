use super::{cli::*, identity, issue_get, precondition};
use crate::{config::{self, Config}, http::{Transport, WriteMethod}, input, output::{Failure, Outcome}};
use serde_json::{Value, json};
use url::Url;

pub struct Prepared {
    command: JiraCommand,
    body: Option<Value>,
}

fn arguments() -> Failure {
    Failure::new("invalid_arguments", "Invalid Jira arguments or JSON field/document shape. Consult tools describe for supported set-field and ADF inputs.", 2)
}
fn invalid() -> Failure {
    Failure::new("invalid_response", "The server returned an invalid Jira response or mismatched resource identity.", 3).status(200)
}
fn text(value: &str) -> Result<(), Failure> {
    if value.trim().is_empty() || value.chars().any(char::is_control) { Err(arguments()) } else { Ok(()) }
}
fn decimal(value: &str) -> Result<(), Failure> {
    if value.is_empty() || !value.bytes().all(|c| c.is_ascii_digit()) { Err(arguments()) } else { Ok(()) }
}
fn page(page: &Page) -> Result<(), Failure> { limit(page.max_results) }
fn limit(max: u32) -> Result<(), Failure> {
    if (1..=100).contains(&max) { Ok(()) } else { Err(arguments()) }
}
fn optional_text(value: &Option<String>) -> Result<(), Failure> {
    value.as_deref().map(text).unwrap_or(Ok(()))
}
fn field_key(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
fn adf(value: &Value) -> Result<(), Failure> {
    if value.get("type").and_then(Value::as_str) != Some("doc")
        || value.get("version").and_then(Value::as_u64) != Some(1)
        || !value.get("content").is_some_and(Value::is_array) { return Err(arguments()); }
    // Retain all provider-defined nodes, marks, attributes and media without conversion.
    Ok(())
}
fn fields(value: &Value, create: bool) -> Result<(), Failure> {
    let fields = value.as_object().filter(|v| !v.is_empty()).ok_or_else(arguments)?;
    for (key, value) in fields {
        // These use separate APIs or write-only/non-field operations, not JSON set semantics.
        if !field_key(key) || matches!(key.as_str(), "status" | "transition" | "transitions" | "update" | "fields" | "worklog" | "comment" | "issuelinks" | "timetracking" | "attachment") {
            return Err(arguments());
        }
        if key == "description" && !value.is_null() { adf(value)?; }
        if key == "summary" && !value.as_str().is_some_and(|s| !s.trim().is_empty()) { return Err(arguments()); }
        if value.get("type").and_then(Value::as_str) == Some("doc") { adf(value)?; }
        if key == "assignee" && !value.is_null() {
            let assignee = value.as_object().ok_or_else(arguments)?;
            let account_id = assignee.get("accountId").and_then(Value::as_str).ok_or_else(arguments)?;
            if assignee.len() != 1 || account_id == "-1" { return Err(arguments()); }
            text(account_id)?;
        }
    }
    if create {
        let project = value.get("project").and_then(Value::as_object).ok_or_else(arguments)?;
        if project.len() != 1 { return Err(arguments()); }
        if let Some(id) = project.get("id").and_then(Value::as_str) { decimal(id)?; }
        else if let Some(key) = project.get("key").and_then(Value::as_str) { config::validate_issue(key)?; }
        else { return Err(arguments()); }
        let issue_type = value.get("issuetype").and_then(Value::as_object).ok_or_else(arguments)?;
        if issue_type.len() != 1 { return Err(arguments()); }
        decimal(issue_type.get("id").and_then(Value::as_str).ok_or_else(arguments)?)?;
        if !value.get("summary").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()) { return Err(arguments()); }
    }
    Ok(())
}
fn comment_body(body: &CommentBody) -> Result<Value, Failure> {
    if let Some(path) = &body.document_file {
        if body.text.is_some() || body.text_file.is_some() { return Err(arguments()); }
        let document = input::load_json(path)?;
        adf(&document)?;
        Ok(json!({"body":document}))
    } else {
        let content = input::load_text(body.text.as_deref(), body.text_file.as_deref(), true)?.ok_or_else(arguments)?;
        // One paragraph per line; tabs and all Unicode remain literal text.
        let paragraphs: Vec<Value> = content.split('\n').map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.is_empty() { json!({"type":"paragraph","content":[]}) }
            else { json!({"type":"paragraph","content":[{"type":"text","text":line}]}) }
        }).collect();
        Ok(json!({"body":{"type":"doc","version":1,"content":paragraphs}}))
    }
}

pub(super) fn prepare_issue(command: &IssueCommand) -> Result<Option<Value>, Failure> {
    match command {
        IssueCommand::Get { issue, fields } => { config::validate_issue(issue)?; config::validate_fields(fields)?; }
        IssueCommand::Transitions { issue } => config::validate_issue(issue)?,
        IssueCommand::Transition { issue, transition_id, expect_status_id, to_status_id, .. } => {
            config::validate_issue(issue)?;
            config::validate_status_ids(transition_id, expect_status_id, to_status_id)?;
        }
        IssueCommand::Search { jql, fields, next_page_token, max_results } => {
            text(jql)?; config::validate_fields(fields)?; optional_text(next_page_token)?; limit(*max_results)?;
        }
        IssueCommand::Create { fields_file, .. } | IssueCommand::Update { fields_file, .. } => {
            if let IssueCommand::Update { issue, .. } = command { config::validate_issue(issue)?; }
            let value = input::load_json(fields_file)?;
            fields(&value, matches!(command, IssueCommand::Create { .. }))?;
            return Ok(Some(json!({"fields":value})));
        }
        IssueCommand::Assign { issue, account_id, unassign, default_assignee, .. } => {
            config::validate_issue(issue)?;
            if usize::from(account_id.is_some()) + usize::from(*unassign) + usize::from(*default_assignee) != 1 { return Err(arguments()); }
            if let Some(id) = account_id { text(id)?; if id == "-1" { return Err(arguments()); } }
            return Ok(Some(json!({"accountId": if *default_assignee { json!("-1") } else { json!(account_id) }})));
        }
    }
    Ok(None)
}

pub fn prepare(command: JiraCommand) -> Result<Prepared, Failure> {
    let body = match &command {
        JiraCommand::Issue { command } => prepare_issue(command)?,
        JiraCommand::Project { command } => {
            match command {
                ProjectCommand::Search { query, page: p } => { optional_text(query)?; page(p)?; }
                ProjectCommand::Get { project } => config::validate_issue(project)?,
                ProjectCommand::IssueTypes { project, page: p } => { config::validate_issue(project)?; page(p)?; }
                ProjectCommand::CreateFields { project, issue_type, page: p } => { config::validate_issue(project)?; decimal(issue_type)?; page(p)?; }
            }
            None
        }
        JiraCommand::Field { command: FieldCommand::Search { query, page: p } } => { optional_text(query)?; page(p)?; None }
        JiraCommand::User { command: UserCommand::Assignable { project, issue, query, page: p } } => {
            if project.is_some() == issue.is_some() { return Err(arguments()); }
            if let Some(value) = project.as_ref().or(issue.as_ref()) { config::validate_issue(value)?; }
            optional_text(query)?; page(p)?; None
        }
        JiraCommand::Comment { command } => {
            let issue = match command {
                CommentCommand::List { issue, page: p } => { page(p)?; issue }
                CommentCommand::Get { issue, comment } | CommentCommand::Edit { issue, comment, .. } => { decimal(comment)?; issue }
                CommentCommand::Add { issue, .. } => issue,
            };
            config::validate_issue(issue)?;
            match command {
                CommentCommand::Add { body, .. } | CommentCommand::Edit { body, .. } => Some(comment_body(body)?),
                _ => None,
            }
        }
    };
    Ok(Prepared { command, body })
}

fn endpoint(base: &Url, segments: &[&str]) -> Url {
    let mut url = base.clone();
    url.path_segments_mut().expect("validated API base").pop_if_empty().extend(segments);
    url
}
fn paging(url: &mut Url, page: &Page) {
    url.query_pairs_mut().append_pair("startAt", &page.start_at.to_string()).append_pair("maxResults", &page.max_results.to_string());
}
fn query(url: &mut Url, key: &str, value: Option<&str>) {
    if let Some(value) = value { url.query_pairs_mut().append_pair(key, value); }
}
fn paginated(value: Value, member: &str) -> Result<Value, Failure> {
    if !value.get(member).is_some_and(Value::is_array)
        || value.get("startAt").and_then(Value::as_u64).is_none()
        || value.get("maxResults").and_then(Value::as_u64).is_none()
        || value.get("total").and_then(Value::as_u64).is_none() { return Err(invalid()); }
    Ok(value)
}
fn project_get(transport: &Transport, config: &Config, base: &Url, project: &str) -> Result<Value, Failure> {
    let value = transport.get(endpoint(base, &["project", project]), config)?;
    let (id, _) = identity(&value)?;
    if decimal(id).is_err() || (decimal(project).is_ok() && id != project) { return Err(invalid()); }
    Ok(value)
}
fn fresh_issue(transport: &Transport, config: &Config, base: &Url, issue: &str, fields: &str) -> Result<Value, Failure> {
    let value = issue_get(transport, config, base, issue, fields)?;
    let (id, _) = identity(&value)?;
    if decimal(id).is_err() || (decimal(issue).is_ok() && id != issue)
        || !value.get("fields").is_some_and(Value::is_object) { return Err(invalid()); }
    Ok(value)
}

pub fn dispatch(prepared: Prepared, config: Config, transport: Transport) -> Outcome {
    let name = prepared.command.operation();
    let result = (|| {
        let base = transport.discover(&config)?;
        match &prepared.command {
            JiraCommand::Issue { command } => run_issue(command, prepared.body, &config, &transport, &base),
            JiraCommand::Comment { command } => run_comment(command, prepared.body, name, &config, &transport, &base),
            command => read(command, &config, &transport, &base).map(|value| Outcome::success(name, value)),
        }
    })();
    result.unwrap_or_else(|failure| Outcome::failure(Some(name), failure, None))
}

pub(super) fn run_legacy(command: &IssueCommand, config: Config, transport: Transport) -> Outcome {
    let name = command.operation();
    let result = (|| {
        let body = prepare_issue(command)?;
        let base = transport.discover(&config)?;
        run_issue(command, body, &config, &transport, &base)
    })();
    result.unwrap_or_else(|failure| Outcome::failure(Some(name), failure, None))
}

fn read(command: &JiraCommand, config: &Config, transport: &Transport, base: &Url) -> Result<Value, Failure> {
    let (mut url, p, member, search) = match command {
        JiraCommand::Project { command } => match command {
            ProjectCommand::Get { project } => return project_get(transport, config, base, project),
            ProjectCommand::Search { query, page } => (endpoint(base, &["project", "search"]), page, "values", query.as_deref()),
            ProjectCommand::IssueTypes { project, page } => (endpoint(base, &["issue", "createmeta", project, "issuetypes"]), page, "issueTypes", None),
            ProjectCommand::CreateFields { project, issue_type, page } => (endpoint(base, &["issue", "createmeta", project, "issuetypes", issue_type]), page, "fields", None),
        },
        JiraCommand::Field { command: FieldCommand::Search { query, page } } => (endpoint(base, &["field", "search"]), page, "values", query.as_deref()),
        JiraCommand::User { command: UserCommand::Assignable { project, issue, query: search, page } } => {
            let mut url = endpoint(base, &["user", "assignable", "search"]);
            if let Some(issue) = issue {
                let issue = fresh_issue(transport, config, base, issue, "summary")?;
                query(&mut url, "issueId", issue["id"].as_str());
            } else { query(&mut url, "project", project.as_deref()); }
            query(&mut url, "query", search.as_deref());
            paging(&mut url, page);
            let users = transport.get(url, config)?;
            if !users.as_array().is_some_and(|users| users.iter().all(|u| u.get("accountId").and_then(Value::as_str).is_some())) { return Err(invalid()); }
            return Ok(users);
        }
        _ => unreachable!("issue/comment dispatch separately"),
    };
    paging(&mut url, p); query(&mut url, "query", search);
    paginated(transport.get(url, config)?, member)
}

fn run_issue(command: &IssueCommand, body: Option<Value>, config: &Config, transport: &Transport, base: &Url) -> Result<Outcome, Failure> {
    let name = command.operation();
    match command {
        IssueCommand::Get { issue, fields } => issue_get(transport, config, base, issue, fields).map(|v| Outcome::success(name, v)),
        IssueCommand::Transitions { issue } => super::transitions_get(transport, config, base, issue).map(|v| Outcome::success(name, v)),
        IssueCommand::Transition { issue, transition_id, expect_status_id, to_status_id, execute } => super::transition(transport, config, base, issue, transition_id, expect_status_id, to_status_id, *execute),
        IssueCommand::Search { jql, fields, next_page_token, max_results } => {
            let mut url = endpoint(base, &["search", "jql"]);
            url.query_pairs_mut().append_pair("jql", jql).append_pair("fields", fields).append_pair("maxResults", &max_results.to_string());
            query(&mut url, "nextPageToken", next_page_token.as_deref());
            let value = transport.get(url, config)?;
            if !value.get("issues").and_then(Value::as_array).is_some_and(|v| v.iter().all(|i| identity(i).is_ok()))
                || value.get("isLast").and_then(Value::as_bool).is_none()
                || value.get("nextPageToken").is_some_and(|v| !v.is_string() && !v.is_null())
                || (value["isLast"] == false && !value.get("nextPageToken").and_then(Value::as_str).is_some_and(|s| !s.is_empty())) { return Err(invalid()); }
            Ok(Outcome::success(name, value))
        }
        IssueCommand::Create { execute, .. } => create_issue(name, body.expect("prepared fields"), *execute, config, transport, base),
        IssueCommand::Update { issue, execute, .. } => update_issue(name, issue, body.expect("prepared fields"), *execute, config, transport, base),
        IssueCommand::Assign { issue, default_assignee, execute, .. } => assign_issue(name, issue, body.expect("prepared assignee"), *default_assignee, *execute, config, transport, base),
    }
}

fn observation(method: &str, body: Value, before: Value, execute: bool, config: &Config) -> Value {
    json!({"mode":if execute {"execute"} else {"preview"},"site":config.site.as_str(),"method":method,"body":body,"before":before,
        "write_attempted":false,"write_http_status":null,"write_error":null,"after":null,"verification_http_status":null,"verification_error":null,"verified":false})
}
fn context(data: &mut Value, requested: &str, issue: &Value) {
    data["requested_issue"] = json!(requested);
    data["issue"] = json!({"id":issue["id"],"key":issue["key"]});
}
fn finish(name: &str, mut data: Value, verified: bool) -> Outcome {
    data["verified"] = json!(verified);
    if verified { Outcome::success(name, data) }
    else {
        let mut failure = Failure::new("write_not_verified", "The attempted write was not verified. Inspect independent write/readback observations; do not retry automatically.", 4);
        failure.http_status = data["write_http_status"].as_u64().map(|s| s as u16);
        Outcome::failure(Some(name), failure, Some(data))
    }
}
fn attempted(data: &mut Value, result: &crate::http::WriteResult, expected: u16) -> bool {
    data["write_attempted"] = json!(true);
    data["write_http_status"] = json!(result.status);
    data["write_error"] = json!(result.error);
    if result.status != Some(expected) && result.error.is_none() { data["write_error"] = json!("unexpected_status"); }
    result.status == Some(expected) && result.error.is_none()
}
fn readback(data: &mut Value, result: Result<Value, Failure>, matches: impl FnOnce(&Value) -> bool) -> bool {
    match result {
        Ok(value) => {
            data["verification_http_status"] = json!(200);
            let verified = matches(&value);
            data["after"] = value;
            if !verified { data["verification_error"] = json!("content_mismatch"); }
            verified
        }
        Err(error) => {
            data["verification_http_status"] = json!(error.http_status);
            data["verification_error"] = json!(error.code);
            false
        }
    }
}
// JSON set semantics: object selectors compare requested keys; arrays preserve order.
// ADF is a document, not a selector: require the entire requested document unchanged.
fn contains(actual: &Value, requested: &Value) -> bool {
    match requested {
        Value::Object(values) if requested.get("type").and_then(Value::as_str) != Some("doc") => {
            actual.is_object() && if values.is_empty() { actual == requested } else {
                values.iter().all(|(key, value)| actual.get(key).is_some_and(|a| contains(a, value)))
            }
        }
        Value::Array(values) => actual.as_array().is_some_and(|a| a.len() == values.len() && a.iter().zip(values).all(|(a, b)| contains(a, b))),
        _ => actual == requested,
    }
}
fn selection(body: &Value) -> String {
    body["fields"].as_object().expect("prepared fields").keys().map(String::as_str).collect::<Vec<_>>().join(",")
}
fn same_issue(value: &Value, id: &str) -> bool { value.get("id").and_then(Value::as_str) == Some(id) }

fn create_issue(name: &str, mut body: Value, execute: bool, config: &Config, transport: &Transport, base: &Url) -> Result<Outcome, Failure> {
    let project = body["fields"]["project"].get("id").or_else(|| body["fields"]["project"].get("key")).and_then(Value::as_str).expect("validated project");
    let project = project_get(transport, config, base, project)?;
    body["fields"]["project"] = json!({"id":project["id"]});
    let selected = selection(&body);
    let mut data = observation("POST", body, json!({"project":project}), execute, config);
    if !execute { return Ok(Outcome::success(name, data)); }
    let write = transport.write(WriteMethod::Post, endpoint(base, &["issue"]), config, &data["body"]);
    let confirmed = attempted(&mut data, &write, 201);
    let created = write.body.as_ref().and_then(|v| identity(v).ok()).filter(|(id, _)| decimal(id).is_ok());
    let Some((id, key)) = created.filter(|_| write.status == Some(201)) else {
        if confirmed { data["write_error"] = json!("invalid_response"); }
        data["verification_error"] = json!("unknown_identity");
        return Ok(finish(name, data, false));
    };
    data["issue"] = json!({"id":id,"key":key});
    let requested = &data["body"]["fields"];
    let desired = fresh_issue(transport, config, base, id, &selected).map(|v| {
        let matched = same_issue(&v, id) && contains(&v["fields"], requested);
        (v, matched)
    });
    let (read, matches) = match desired { Ok((value, matches)) => (Ok(value), matches), Err(error) => (Err(error), false) };
    let observed = readback(&mut data, read, |_| matches);
    Ok(finish(name, data, confirmed && observed))
}

fn update_issue(name: &str, requested: &str, body: Value, execute: bool, config: &Config, transport: &Transport, base: &Url) -> Result<Outcome, Failure> {
    let selected = selection(&body);
    let before = fresh_issue(transport, config, base, requested, &selected)?;
    let id = before["id"].as_str().expect("validated issue").to_owned();
    let metadata = transport.get(endpoint(base, &["issue", &id, "editmeta"]), config)?;
    let editable = metadata.get("fields").and_then(Value::as_object).ok_or_else(invalid)?;
    for key in body["fields"].as_object().expect("prepared fields").keys() {
        if !editable.get(key).and_then(|f| f.get("operations")).and_then(Value::as_array).is_some_and(|ops| ops.iter().any(|op| op.as_str() == Some("set"))) { return Err(precondition()); }
        if before["fields"].get(key).is_none() { return Err(precondition()); }
    }
    let resolved = json!({"id":id,"key":before["key"]});
    let mut data = observation("PUT", body, before, execute, config);
    context(&mut data, requested, &resolved);
    if !execute { return Ok(Outcome::success(name, data)); }
    let write = transport.write(WriteMethod::Put, endpoint(base, &["issue", &id]), config, &data["body"]);
    let confirmed = attempted(&mut data, &write, 204);
    let result = fresh_issue(transport, config, base, &id, &selected);
    let matches = result.as_ref().is_ok_and(|value| same_issue(value, &id) && contains(&value["fields"], &data["body"]["fields"]));
    let observed = readback(&mut data, result, |_| matches);
    Ok(finish(name, data, confirmed && observed))
}

#[allow(clippy::too_many_arguments)]
fn assign_issue(name: &str, requested: &str, body: Value, default: bool, execute: bool, config: &Config, transport: &Transport, base: &Url) -> Result<Outcome, Failure> {
    let before = fresh_issue(transport, config, base, requested, "assignee,project")?;
    let id = before["id"].as_str().expect("validated issue").to_owned();
    if before["fields"].get("assignee").is_none() { return Err(invalid()); }
    let mut expected = body["accountId"].clone();
    let mut project = Value::Null;
    if default {
        let project_id = before["fields"]["project"]["id"].as_str().ok_or_else(invalid)?;
        decimal(project_id).map_err(|_| invalid())?;
        project = project_get(transport, config, base, project_id)?;
        expected = match project["assigneeType"].as_str() {
            Some("UNASSIGNED") => Value::Null,
            Some("PROJECT_LEAD") => json!(project["lead"]["accountId"].as_str().ok_or_else(invalid)?),
            _ => return Err(precondition()),
        };
    }
    let resolved = json!({"id":id,"key":before["key"]});
    let mut data = observation("PUT", body, before, execute, config);
    context(&mut data, requested, &resolved);
    data["expected_account_id"] = expected.clone();
    data["default_project"] = project;
    if !execute { return Ok(Outcome::success(name, data)); }
    let write = transport.write(WriteMethod::Put, endpoint(base, &["issue", &id, "assignee"]), config, &data["body"]);
    let confirmed = attempted(&mut data, &write, 204);
    let result = fresh_issue(transport, config, base, &id, "assignee,project");
    let matches = result.as_ref().is_ok_and(|value| {
        same_issue(value, &id) && value["fields"].get("assignee").is_some_and(|assignee| {
            if expected.is_null() { assignee.is_null() }
            else { assignee.get("accountId") == Some(&expected) }
        })
    });
    let observed = readback(&mut data, result, |_| matches);
    Ok(finish(name, data, confirmed && observed))
}

fn check_comment(value: &Value, issue: &str, comment: Option<&str>, config: &Config, base: &Url) -> Result<(), Failure> {
    let id = value.get("id").and_then(Value::as_str).ok_or_else(invalid)?;
    if decimal(id).is_err() || comment.is_some_and(|expected| expected != id) { return Err(invalid()); }
    adf(value.get("body").ok_or_else(invalid)?).map_err(|_| invalid())?;
    if value.get("parent").is_some_and(|v| !v.is_null()) || value.get("parentId").is_some_and(|v| !v.is_null()) { return Err(invalid()); }
    let self_url = value.get("self").and_then(Value::as_str).and_then(|s| Url::parse(s).ok()).ok_or_else(invalid)?;
    if (self_url.origin() != config.site.origin() && self_url.origin() != base.origin()) || !self_url.username().is_empty() || self_url.password().is_some() || self_url.query().is_some() || self_url.fragment().is_some() { return Err(invalid()); }
    let parts: Vec<_> = self_url.path_segments().ok_or_else(invalid)?.collect();
    if !parts.ends_with(&["issue", issue, "comment", id]) { return Err(invalid()); }
    Ok(())
}
fn get_comment(transport: &Transport, config: &Config, base: &Url, issue: &str, comment: &str) -> Result<Value, Failure> {
    let value = transport.get(endpoint(base, &["issue", issue, "comment", comment]), config)?;
    check_comment(&value, issue, Some(comment), config, base)?;
    Ok(value)
}
fn run_comment(command: &CommentCommand, body: Option<Value>, name: &str, config: &Config, transport: &Transport, base: &Url) -> Result<Outcome, Failure> {
    let requested = match command {
        CommentCommand::List { issue, .. } | CommentCommand::Get { issue, .. } | CommentCommand::Add { issue, .. } | CommentCommand::Edit { issue, .. } => issue,
    };
    let issue = fresh_issue(transport, config, base, requested, "summary")?;
    let id = issue["id"].as_str().expect("validated issue");
    match command {
        CommentCommand::List { page, .. } => {
            let mut url = endpoint(base, &["issue", id, "comment"]);
            paging(&mut url, page);
            let value = paginated(transport.get(url, config)?, "comments")?;
            for comment in value["comments"].as_array().expect("validated array") { check_comment(comment, id, None, config, base)?; }
            Ok(Outcome::success(name, value))
        }
        CommentCommand::Get { comment, .. } => get_comment(transport, config, base, id, comment).map(|value| Outcome::success(name, value)),
        CommentCommand::Add { execute, .. } | CommentCommand::Edit { execute, .. } => {
            let (method, label, expected_status, before, known_id) = if let CommentCommand::Edit { comment, .. } = command {
                (WriteMethod::Put, "PUT", 200, get_comment(transport, config, base, id, comment)?, Some(comment.as_str()))
            } else { (WriteMethod::Post, "POST", 201, Value::Null, None) };
            let mut body = body.expect("prepared comment");
            if let Some(visibility) = before.get("visibility").filter(|value| !value.is_null()) {
                body["visibility"] = visibility.clone();
            }
            let mut data = observation(label, body, before, *execute, config);
            context(&mut data, requested, &issue);
            if let Some(comment) = known_id { data["comment_id"] = json!(comment); }
            if !execute { return Ok(Outcome::success(name, data)); }
            let url = if let Some(comment) = known_id { endpoint(base, &["issue", id, "comment", comment]) } else { endpoint(base, &["issue", id, "comment"]) };
            let write = transport.write(method, url, config, &data["body"]);
            let confirmed = attempted(&mut data, &write, expected_status);
            let response_valid = write.body.as_ref().is_some_and(|value| check_comment(value, id, known_id, config, base).is_ok());
            if confirmed && !response_valid { data["write_error"] = json!("invalid_response"); }
            let created_id = write.body.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str);
            let comment = known_id.or_else(|| if confirmed && response_valid { created_id } else { None });
            let Some(comment) = comment else {
                data["verification_error"] = json!("unknown_identity");
                return Ok(finish(name, data, false));
            };
            data["comment_id"] = json!(comment);
            let result = get_comment(transport, config, base, id, comment);
            let matches = result.as_ref().is_ok_and(|value| value.get("body") == data["body"].get("body")
                && (known_id.is_none() || value.get("visibility") == data["before"].get("visibility")));
            let observed = readback(&mut data, result, |_| matches);
            Ok(finish(name, data, confirmed && response_valid && observed))
        }
    }
}
