use super::*;
use super::cli::{BranchCommand, CommentCommand, Page, PipelineCommand, RepoCommand};
use std::path::PathBuf;

fn context(workspace: &str, repo: &str) -> Result<(), Failure> {
    if segment(workspace) && segment(repo) { Ok(()) } else { Err(arguments()) }
}
fn page(value: &Page) -> Result<(), Failure> {
    if value.page > 0 && (1..=100).contains(&value.pagelen) { Ok(()) } else { Err(arguments()) }
}
fn id(value: u64) -> Result<(), Failure> { if value > 0 { Ok(()) } else { Err(arguments()) } }
fn title(value: &str) -> Result<(), Failure> {
    if value.trim().is_empty() || value.chars().any(char::is_control) { Err(arguments()) } else { Ok(()) }
}
fn reviewers(values: &[String]) -> Result<(), Failure> {
    let mut seen = HashSet::with_capacity(values.len());
    for value in values { if !seen.insert(reviewer_id(value)?) { return Err(arguments()); } }
    Ok(())
}
fn inline_anchor(path: Option<&str>, to: Option<u64>, from: Option<u64>) -> Result<(), Failure> {
    let Some(path) = path else { return if to.is_none() && from.is_none() { Ok(()) } else { Err(arguments()) }; };
    // Exactly one line: Bitbucket's docs show `to` nulled when `from` is also sent, which readback would report as unverified.
    if path.trim().is_empty() || path != path.trim() || path.starts_with('/') || path.starts_with("./") || path.contains('\\')
        || path.chars().any(char::is_control) || to.is_some() == from.is_some() || to == Some(0) || from == Some(0) { return Err(arguments()); }
    Ok(())
}
fn prepared_text(raw: &mut Option<String>, file: &mut Option<PathBuf>, required: bool) -> Result<(), Failure> {
    text_arguments(raw.as_deref(), file.as_deref(), required)?;
    if let Some(path) = file.take() { *raw = load_text(None, Some(&path), required)?; }
    Ok(())
}
fn valid_range(value: &str) -> bool {
    let Some((start, end)) = value.strip_prefix("bytes=").and_then(|v| v.split_once('-')) else { return false; };
    let number = |v: &str| {
        if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) { None } else { v.parse::<u64>().ok() }
    };
    if start.is_empty() { number(end).is_some_and(|n| n > 0) }
    else { number(start).is_some_and(|start| end.is_empty() || number(end).is_some_and(|end| end >= start)) }
}
pub(super) fn validate_pr(command: &PrCommand) -> Result<(), Failure> {
    let (workspace, repo) = match command {
        PrCommand::List { workspace, repo, pagination, state } => {
            page(pagination)?;
            if state.iter().any(|s| !matches!(s.as_str(), "OPEN" | "MERGED" | "DECLINED" | "SUPERSEDED")) { return Err(arguments()); }
            (workspace, repo)
        }
        PrCommand::Diff { workspace, repo, pr_id } => { id(*pr_id)?; (workspace, repo) }
        PrCommand::Update { workspace, repo, pr_id, title: requested_title, description, description_file, reviewer, clear_reviewers, draft, .. } => {
            id(*pr_id)?;
            if let Some(value) = requested_title { title(value)?; }
            text_arguments(description.as_deref(), description_file.as_deref(), false)?;
            reviewers(reviewer)?;
            if (*clear_reviewers && !reviewer.is_empty()) || (requested_title.is_none() && description.is_none()
                && description_file.is_none() && reviewer.is_empty() && !clear_reviewers && draft.is_none()) { return Err(arguments()); }
            (workspace, repo)
        }
        PrCommand::Comment { command } => match command {
            CommentCommand::Get { workspace, repo, pr_id, comment_id } => {
                id(*pr_id)?; id(*comment_id)?; (workspace, repo)
            }
            CommentCommand::Add { workspace, repo, pr_id, content, content_file, path, to, from, .. } => {
                id(*pr_id)?; text_arguments(content.as_deref(), content_file.as_deref(), true)?;
                inline_anchor(path.as_deref(), *to, *from)?; (workspace, repo)
            }
            CommentCommand::Edit { workspace, repo, pr_id, comment_id, content, content_file, .. } => {
                id(*pr_id)?; id(*comment_id)?;
                text_arguments(content.as_deref(), content_file.as_deref(), true)?; (workspace, repo)
            }
        },
        _ => unreachable!("legacy validation"),
    };
    context(workspace, repo)
}
pub(super) fn prepare(command: &mut BitbucketCommand) -> Result<(), Failure> {
    match command {
        BitbucketCommand::Pr { command } => {
            validate(command)?;
            match command {
                PrCommand::Create { description, description_file, .. } | PrCommand::Update { description, description_file, .. } =>
                    prepared_text(description, description_file, false)?,
                PrCommand::Reply { content, content_file, .. } => prepared_text(content, content_file, true)?,
                PrCommand::Comment { command: CommentCommand::Add { content, content_file, .. }
                    | CommentCommand::Edit { content, content_file, .. } } => prepared_text(content, content_file, true)?,
                _ => {},
            }
        }
        BitbucketCommand::Repo { command } => match command {
            RepoCommand::List { workspace, pagination } => {
                if !segment(workspace) { return Err(arguments()); } page(pagination)?;
            }
            RepoCommand::Get { workspace, repo } => context(workspace, repo)?,
        },
        BitbucketCommand::Branch { command } => match command {
            BranchCommand::List { workspace, repo, pagination } => { context(workspace, repo)?; page(pagination)?; }
            BranchCommand::Get { workspace, repo, branch: name } => {
                context(workspace, repo)?; if !branch(name) { return Err(arguments()); }
            }
        },
        BitbucketCommand::Pipeline { command } => match command {
            PipelineCommand::List { workspace, repo, pagination } => { context(workspace, repo)?; page(pagination)?; }
            PipelineCommand::Get { workspace, repo, pipeline_uuid } => {
                context(workspace, repo)?; reviewer_id(pipeline_uuid)?;
            }
            PipelineCommand::Steps { workspace, repo, pipeline_uuid, pagination } => {
                context(workspace, repo)?; reviewer_id(pipeline_uuid)?; page(pagination)?;
            }
            PipelineCommand::Log { workspace, repo, pipeline_uuid, step_uuid, range } => {
                context(workspace, repo)?; reviewer_id(pipeline_uuid)?; reviewer_id(step_uuid)?;
                if range.as_deref().is_some_and(|value| !valid_range(value)) { return Err(arguments()); }
            }
        },
    }
    Ok(())
}
fn paginate(mut url: Url, pagination: &Page) -> Url {
    url.query_pairs_mut().append_pair("page", &pagination.page.to_string()).append_pair("pagelen", &pagination.pagelen.to_string());
    url
}
fn valid_repo(value: &Value) -> Result<(), Failure> {
    if value.get("uuid").and_then(Value::as_str).and_then(|v| Uuid::parse_str(v).ok()).is_none()
        || !value.get("full_name").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) { return Err(invalid()); }
    Ok(())
}
fn valid_branch(value: &Value) -> Result<(), Failure> {
    if !value.get("name").and_then(Value::as_str).is_some_and(branch)
        || !value.pointer("/target/hash").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) { return Err(invalid()); }
    Ok(())
}
fn valid_uuid(value: &Value, expected: Option<&str>) -> Result<(), Failure> {
    let uuid = value.get("uuid").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()).ok_or_else(invalid)?;
    if expected.is_some_and(|s| Uuid::parse_str(s).ok() != Some(uuid)) { return Err(invalid()); }
    Ok(())
}
fn list(transport: &Transport, account: &Account, url: Url, validate: impl Fn(&Value) -> Result<(), Failure>) -> Result<Value, Failure> {
    let value = transport.get(url, account)?;
    for entry in value.get("values").and_then(Value::as_array).ok_or_else(invalid)? { validate(entry)?; }
    Ok(value)
}
fn uuid_path(value: &str) -> String { format!("{{{}}}", Uuid::parse_str(value).expect("prepared UUID")) }
fn comment_url(transport: &Transport, workspace: &str, repo: &str, pr_id: u64, comment_id: u64) -> Url {
    transport.endpoint(workspace, repo, &["pullrequests", &pr_id.to_string(), "comments", &comment_id.to_string()])
}
fn read_comment(transport: &Transport, account: &Account, workspace: &str, repo: &str, pr_id: u64, comment_id: u64) -> Result<Value, Failure> {
    let value = transport.get(comment_url(transport, workspace, repo, pr_id, comment_id), account)?;
    valid_comment(&value, comment_id, pr_id)?;
    Ok(value)
}
pub(super) fn run(command: &BitbucketCommand, account: &Account, transport: &Transport) -> Result<Outcome, Failure> {
    let value = match command {
        BitbucketCommand::Repo { command: RepoCommand::List { workspace, pagination } } => {
            let mut url = transport.base.clone();
            url.path_segments_mut().expect("API base").pop_if_empty().extend(["repositories", workspace]);
            list(transport, account, paginate(url, pagination), valid_repo)?
        }
        BitbucketCommand::Repo { command: RepoCommand::Get { workspace, repo } } => {
            let value = transport.get(transport.endpoint(workspace, repo, &[]), account)?;
            valid_repo(&value)?; value
        }
        BitbucketCommand::Branch { command: BranchCommand::List { workspace, repo, pagination } } =>
            list(transport, account, paginate(transport.endpoint(workspace, repo, &["refs", "branches"]), pagination), valid_branch)?,
        BitbucketCommand::Branch { command: BranchCommand::Get { workspace, repo, branch } } => {
            let value = transport.get(transport.endpoint(workspace, repo, &["refs", "branches", branch]), account)?;
            valid_branch(&value)?;
            if value["name"].as_str() != Some(branch) { return Err(invalid()); } value
        }
        BitbucketCommand::Pipeline { command } => match command {
            PipelineCommand::List { workspace, repo, pagination } =>
                list(transport, account, paginate(transport.endpoint(workspace, repo, &["pipelines"]), pagination), |v| valid_uuid(v, None))?,
            PipelineCommand::Get { workspace, repo, pipeline_uuid } => {
                let value = transport.get(transport.endpoint(workspace, repo, &["pipelines", &uuid_path(pipeline_uuid)]), account)?;
                valid_uuid(&value, Some(pipeline_uuid))?; value
            }
            PipelineCommand::Steps { workspace, repo, pipeline_uuid, pagination } =>
                list(transport, account, paginate(transport.endpoint(workspace, repo, &["pipelines", &uuid_path(pipeline_uuid), "steps"]), pagination), |v| valid_uuid(v, None))?,
            PipelineCommand::Log { workspace, repo, pipeline_uuid, step_uuid, range } => {
                let (text, http_status, content_range) = transport.get_text_response(transport.endpoint(workspace, repo,
                    &["pipelines", &uuid_path(pipeline_uuid), "steps", &uuid_path(step_uuid), "log"]), account, range.as_deref())?;
                json!({"workspace":workspace,"repo":repo,"pipeline_uuid":pipeline_uuid,"step_uuid":step_uuid,
                    "range":range,"http_status":http_status,"content_range":content_range,"text":text})
            }
        },
        BitbucketCommand::Pr { command: pr } => match pr {
            PrCommand::List { workspace, repo, pagination, state } => {
                let mut url = paginate(transport.endpoint(workspace, repo, &["pullrequests"]), pagination);
                for value in state { url.query_pairs_mut().append_pair("state", value); }
                list(transport, account, url, |v| valid_pr(v, positive_id(v).ok_or_else(invalid)?))?
            }
            PrCommand::Diff { workspace, repo, pr_id } => {
                let before = get_pr(transport, account, workspace, repo, *pr_id)?;
                let hash = |side| -> Result<&str, Failure> {
                    before.pointer(side).and_then(Value::as_str)
                        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(invalid)
                };
                // Bitbucket's spec is source..destination, opposite to git diff.
                let source = hash("/source/commit/hash")?;
                let destination = hash("/destination/commit/hash")?;
                let spec = format!("{source}..{destination}");
                let mut url = transport.endpoint(workspace, repo, &["diff", &spec]);
                url.query_pairs_mut().append_pair("topic", "true");
                let text = transport.get_text(url, account)?;
                json!({"workspace":workspace,"repo":repo,"pr_id":pr_id,"source_commit":source,"destination_commit":destination,"topic":true,"text":text})
            }
            PrCommand::Update { workspace, repo, pr_id, title, description, reviewer, clear_reviewers, draft, execute, .. } => {
                let before = get_pr(transport, account, workspace, repo, *pr_id)?;
                if before["state"] != "OPEN" { return Err(precondition()); }
                let mut body = json!({});
                if let Some(value) = title { body["title"] = json!(value); }
                if let Some(value) = description { body["description"] = json!(value); }
                if !reviewer.is_empty() || *clear_reviewers {
                    body["reviewers"] = Value::Array(reviewer.iter().map(|v| json!({"uuid":uuid_path(v)})).collect());
                }
                if let Some(value) = draft { body["draft"] = json!(value); }
                return write(pr.operation(), account, transport, workspace, repo, *pr_id, Target::Pr, *execute, body, before);
            }
            PrCommand::Comment { command: CommentCommand::Get { workspace, repo, pr_id, comment_id } } =>
                read_comment(transport, account, workspace, repo, *pr_id, *comment_id)?,
            PrCommand::Comment { command: CommentCommand::Add { workspace, repo, pr_id, content, path, to, from, execute, .. } } => {
                let before = get_pr(transport, account, workspace, repo, *pr_id)?;
                let mut body = json!({"content":{"raw":content.as_ref().expect("prepared content")}});
                if let Some(path) = path {
                    body["inline"] = json!({"path":path});
                    if let Some(line) = to { body["inline"]["to"] = json!(line); }
                    if let Some(line) = from { body["inline"]["from"] = json!(line); }
                }
                return write(pr.operation(), account, transport, workspace, repo, *pr_id, Target::NewComment, *execute, body, before);
            }
            PrCommand::Comment { command: CommentCommand::Edit { workspace, repo, pr_id, comment_id, content, execute, .. } } => {
                let pull_request = get_pr(transport, account, workspace, repo, *pr_id)?;
                let comment = read_comment(transport, account, workspace, repo, *pr_id, *comment_id)?;
                match comment.get("deleted").and_then(Value::as_bool) {
                    Some(false) => {}, Some(true) => return Err(precondition()), None => return Err(invalid()),
                }
                return write(pr.operation(), account, transport, workspace, repo, *pr_id, Target::Comment(*comment_id), *execute,
                    json!({"content":{"raw":content.as_ref().expect("prepared content")}}), json!({"pull_request":pull_request,"comment":comment}));
            }
            _ => unreachable!("legacy dispatched separately"),
        },
    };
    Ok(Outcome::success(command.operation(), value))
}
#[derive(Clone, Copy)]
enum Target { Pr, NewComment, Comment(u64) }
fn reviewer_set(value: &Value) -> Option<HashSet<Uuid>> {
    value.as_array()?.iter().map(|v| v.get("uuid")?.as_str().and_then(|s| Uuid::parse_str(s).ok())).collect()
}
fn matches_pr(after: &Value, body: &Value) -> bool {
    body.as_object().expect("write body").iter().all(|(key, requested)| {
        if key == "reviewers" {
            let expected = reviewer_set(requested);
            expected.is_some() && after.get(key).and_then(reviewer_set) == expected
        } else { after.get(key) == Some(requested) }
    })
}
fn metadata<'a>(value: &'a Value, key: &str) -> Option<&'a Value> { value.get(key).filter(|v| !v.is_null()) }
fn matches_comment(after: &Value, body: &Value, before: Option<&Value>) -> bool {
    after.get("deleted").and_then(Value::as_bool) == Some(false)
        && after.pointer("/content/raw") == body.pointer("/content/raw")
        && match before {
            Some(before) => ["parent", "inline", "resolution", "pending"].iter().all(|key| metadata(after, key) == metadata(before, key)),
            None => metadata(after, "parent").is_none() && match body.get("inline").and_then(Value::as_object) {
                // Compare only the anchor keys that were sent; the provider adds its own inline fields.
                Some(sent) => sent.iter().all(|(key, value)| after.pointer(&format!("/inline/{key}")) == Some(value)),
                None => metadata(after, "inline").is_none(),
            },
        }
}
#[allow(clippy::too_many_arguments)]
fn write(operation: &'static str, account: &Account, transport: &Transport, workspace: &str, repo: &str,
    pr_id: u64, target: Target, execute: bool, body: Value, before: Value) -> Result<Outcome, Failure> {
    let is_create = matches!(target, Target::NewComment);
    let mut data = json!({"mode":if execute {"execute"} else {"preview"},"method":if is_create {"POST"} else {"PUT"},
        "workspace":workspace,"repo":repo,"pr_id":pr_id,"comment_id":match target { Target::Comment(id) => Some(id), _ => None },
        "body":body,"before":before,"write_attempted":false,"write_http_status":null,"write_error":null,
        "resource":null,"after":null,"verification_http_status":null,"verification_error":null,"verified":false});
    if !execute { return Ok(Outcome::success(operation, data)); }
    let url = match target {
        Target::Pr => transport.endpoint(workspace, repo, &["pullrequests", &pr_id.to_string()]),
        Target::NewComment => transport.endpoint(workspace, repo, &["pullrequests", &pr_id.to_string(), "comments"]),
        Target::Comment(id) => comment_url(transport, workspace, repo, pr_id, id),
    };
    data["write_attempted"] = json!(true);
    let result = if is_create { transport.post(url, account, &data["body"]) } else { transport.put(url, account, &data["body"]) };
    data["write_http_status"] = json!(result.status);
    data["write_error"] = json!(result.error);
    let known_id = match target {
        Target::Pr => Some(pr_id), Target::Comment(id) => Some(id), Target::NewComment => result.resource.as_ref().and_then(positive_id),
    };
    if let Some(resource) = result.resource {
        if positive_id(&resource) != known_id { data["write_error"] = json!("invalid_response"); }
        else { data["resource"] = resource; }
    }
    if let Some(known_id) = known_id {
        let url = match target {
            Target::Pr => transport.endpoint(workspace, repo, &["pullrequests", &pr_id.to_string()]),
            _ => { data["comment_id"] = json!(known_id); comment_url(transport, workspace, repo, pr_id, known_id) },
        };
        match transport.get(url, account) {
            Ok(after) => {
                data["verification_http_status"] = json!(200);
                let valid = match target {
                    Target::Pr => valid_pr(&after, known_id), _ => valid_comment(&after, known_id, pr_id),
                };
                let matches = valid.is_ok() && match target {
                    Target::Pr => matches_pr(&after, &data["body"]),
                    Target::NewComment => matches_comment(&after, &data["body"], None),
                    Target::Comment(_) => matches_comment(&after, &data["body"], Some(&data["before"]["comment"])),
                };
                data["verification_error"] = if valid.is_err() { json!("invalid_response") }
                    else if !matches { json!("content_mismatch") } else { Value::Null };
                if valid.is_ok() { data["after"] = after; }
                data["verified"] = json!(matches && data["write_error"].is_null());
            }
            Err(error) => {
                data["verification_http_status"] = json!(error.http_status);
                data["verification_error"] = json!(match error.code {
                    "http_error" => "http_error", "transport_error" => "transport_error", _ => "invalid_response",
                });
            }
        }
    }
    if data["verified"] == true { Ok(Outcome::success(operation, data)) }
    else {
        let mut failure = Failure::new("write_not_verified", "The attempted write was not verified; inspect the independent write and readback observations. Do not retry automatically.", 4);
        failure.http_status = result.status;
        Ok(Outcome::failure(Some(operation), failure, Some(data)))
    }
}

#[cfg(test)]
mod tests;
