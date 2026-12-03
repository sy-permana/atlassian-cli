pub mod cli;
pub mod discovery;

use crate::{
    config::Config,
    http::{Transport, WriteMethod},
    input,
    output::{Failure, Outcome},
};
use cli::{BodyArgs, CommentCommand, CommentKind, ConfluenceCommand, PageCommand, Pagination, Representation, SpaceCommand};
use serde_json::{Value, json};
use url::Url;

pub struct Prepared {
    operation: &'static str,
    action: Action,
}

enum Action {
    Search { cql: String, pagination: Pagination },
    PageGet { id: String, format: Representation },
    SpaceList { key: Option<String>, pagination: Pagination },
    SpaceGet { id: String },
    CommentList { page: String, kind: CommentKind, parent: Option<String>, format: Representation, pagination: Pagination },
    CommentGet { id: String, kind: CommentKind, format: Representation },
    PageCreate { space: String, title: String, parent: Option<String>, body: Value, execute: bool },
    PageUpdate { id: String, version: u32, title: Option<String>, body: Value, execute: bool },
    CommentCreate { page: String, kind: CommentKind, parent: Option<String>, selection: Option<Value>, body: Value, execute: bool },
}

fn arguments() -> Failure {
    Failure::new("invalid_arguments", "Invalid Confluence arguments or native body.", 2)
}
fn invalid_response() -> Failure {
    Failure::new("invalid_response", "The server returned an invalid Confluence response.", 3)
}
fn precondition() -> Failure {
    Failure::new("precondition_failed", "The Confluence resource identity, version, status or container did not match the requested operation.", 2)
}
fn valid_id(id: &str) -> bool {
    !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit())
        && id.parse::<i64>().is_ok_and(|id| id > 0)
}
fn id_argument(id: &str) -> Result<(), Failure> {
    if valid_id(id) { Ok(()) } else { Err(arguments()) }
}
fn plain(value: &str) -> Result<(), Failure> {
    if value.trim().is_empty() || value.chars().any(char::is_control) { Err(arguments()) } else { Ok(()) }
}
fn pagination_arguments(pagination: &Pagination) -> Result<(), Failure> {
    if !(1..=250).contains(&pagination.limit) { return Err(arguments()); }
    if let Some(cursor) = &pagination.cursor { plain(cursor)?; }
    Ok(())
}
fn native_body(args: BodyArgs) -> Result<Value, Failure> {
    input::text_arguments(args.body.as_deref(), args.body_file.as_deref(), true)?;
    let value = match args.body {
        Some(value) => value,
        None => input::load_text(None, args.body_file.as_deref(), true)?.ok_or_else(arguments)?,
    };
    if matches!(args.representation, Representation::AtlasDocFormat) {
        let doc: Value = serde_json::from_str(&value).map_err(|_| arguments())?;
        if doc.get("type").and_then(Value::as_str) != Some("doc")
            || doc.get("version").and_then(Value::as_u64) != Some(1)
            || !doc.get("content").is_some_and(Value::is_array)
        { return Err(arguments()); }
    }
    Ok(json!({"representation": args.representation.as_str(), "value": value}))
}

/// Load explicit files and validate every local argument before credentials or discovery.
pub fn prepare(command: ConfluenceCommand) -> Result<Prepared, Failure> {
    let operation = command.operation();
    let action = match command {
        ConfluenceCommand::Page { command } => match command {
            PageCommand::Search { cql, pagination } => {
                plain(&cql)?;
                pagination_arguments(&pagination)?;
                Action::Search { cql, pagination }
            }
            PageCommand::Get { page_id, body_format } => {
                id_argument(&page_id)?;
                Action::PageGet { id: page_id, format: body_format }
            }
            PageCommand::Create { space_id, title, parent_id, body, execute } => {
                id_argument(&space_id)?;
                plain(&title)?;
                if let Some(parent) = &parent_id { id_argument(parent)?; }
                Action::PageCreate { space: space_id, title, parent: parent_id, body: native_body(body)?, execute }
            }
            PageCommand::Update { page_id, expect_version, title, body, execute } => {
                id_argument(&page_id)?;
                if !(1..i32::MAX as u32).contains(&expect_version) { return Err(arguments()); }
                if let Some(title) = &title { plain(title)?; }
                Action::PageUpdate { id: page_id, version: expect_version, title, body: native_body(body)?, execute }
            }
        },
        ConfluenceCommand::Space { command } => match command {
            SpaceCommand::List { key, pagination } => {
                if let Some(key) = &key { plain(key)?; }
                pagination_arguments(&pagination)?;
                Action::SpaceList { key, pagination }
            }
            SpaceCommand::Get { space_id } => {
                id_argument(&space_id)?;
                Action::SpaceGet { id: space_id }
            }
        },
        ConfluenceCommand::Comment { command } => match command {
            CommentCommand::List { page_id, kind, parent_id, body_format, pagination } => {
                id_argument(&page_id)?;
                if let Some(parent) = &parent_id { id_argument(parent)?; }
                pagination_arguments(&pagination)?;
                Action::CommentList { page: page_id, kind, parent: parent_id, format: body_format, pagination }
            }
            CommentCommand::Get { comment_id, kind, body_format } => {
                id_argument(&comment_id)?;
                Action::CommentGet { id: comment_id, kind, format: body_format }
            }
            CommentCommand::Add { page_id, body, execute } => {
                id_argument(&page_id)?;
                Action::CommentCreate { page: page_id, kind: CommentKind::Footer, parent: None, selection: None, body: native_body(body)?, execute }
            }
            CommentCommand::Reply { page_id, parent_id, kind, body, execute } => {
                id_argument(&page_id)?;
                id_argument(&parent_id)?;
                Action::CommentCreate { page: page_id, kind, parent: Some(parent_id), selection: None, body: native_body(body)?, execute }
            }
            CommentCommand::InlineCreate { page_id, text_selection, match_count, match_index, body, execute } => {
                id_argument(&page_id)?;
                input::text_arguments(Some(&text_selection), None, true)?;
                if match_count == 0 || match_count > i32::MAX as u32 || match_index >= match_count {
                    return Err(arguments());
                }
                let selection = json!({"textSelection": text_selection, "textSelectionMatchCount": match_count, "textSelectionMatchIndex": match_index});
                Action::CommentCreate { page: page_id, kind: CommentKind::Inline, parent: None, selection: Some(selection), body: native_body(body)?, execute }
            }
        },
    };
    Ok(Prepared { operation, action })
}

pub fn dispatch(prepared: Prepared, config: Config, transport: Transport) -> Outcome {
    let operation = prepared.operation;
    let result = (|| {
        let (v2, v1) = transport.discover_confluence(&config)?;
        Session { config: &config, transport: &transport, v2, v1 }.run(operation, prepared.action)
    })();
    match result {
        Ok(outcome) => outcome,
        Err(failure) => Outcome::failure(Some(operation), failure, None),
    }
}

struct Session<'a> {
    config: &'a Config,
    transport: &'a Transport,
    v2: Url,
    v1: Url,
}

fn endpoint(base: &Url, segments: &[&str]) -> Url {
    let mut url = base.clone();
    url.path_segments_mut().expect("validated hierarchical API base").pop_if_empty().extend(segments);
    url
}
fn paginate(url: &mut Url, pagination: &Pagination) {
    url.query_pairs_mut().append_pair("limit", &pagination.limit.to_string());
    if let Some(cursor) = &pagination.cursor { url.query_pairs_mut().append_pair("cursor", cursor); }
}
fn resource_id(value: &Value) -> Result<&str, Failure> {
    value.get("id").and_then(Value::as_str).filter(|id| valid_id(id)).ok_or_else(invalid_response)
}
fn exact_identity(value: &Value, id: &str) -> Result<(), Failure> {
    if resource_id(value)? == id { Ok(()) } else { Err(invalid_response()) }
}
fn optional_id<'a>(value: &'a Value, field: &str) -> Result<Option<&'a str>, Failure> {
    match value.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if valid_id(id) => Ok(Some(id)),
        _ => Err(invalid_response()),
    }
}
fn page_identity(value: &Value, id: &str) -> Result<(), Failure> {
    exact_identity(value, id)?;
    if value.get("title").and_then(Value::as_str).is_none()
        || !value.get("spaceId").and_then(Value::as_str).is_some_and(valid_id)
        || value.pointer("/version/number").and_then(Value::as_u64).is_none()
        || value.get("status").and_then(Value::as_str).is_none()
    { return Err(invalid_response()); }
    optional_id(value, "parentId")?;
    Ok(())
}
fn current_page(value: &Value) -> Result<(), Failure> {
    if value.get("status").and_then(Value::as_str) != Some("current") { Err(precondition()) } else { Ok(()) }
}
fn collection(value: Value) -> Result<Value, Failure> {
    if value.get("results").is_some_and(Value::is_array) { Ok(value) } else { Err(invalid_response()) }
}
fn comment_container(value: &Value, page: &str) -> Result<(), Failure> {
    if value.get("pageId").and_then(Value::as_str) != Some(page)
        || ["blogPostId", "attachmentId", "customContentId"].iter().any(|field| value.get(field).is_some_and(|v| !v.is_null()))
        || value.get("status").and_then(Value::as_str) != Some("current")
    { return Err(precondition()); }
    Ok(())
}

impl Session<'_> {
    fn get_page(&self, id: &str, format: &str) -> Result<Value, Failure> {
        let mut url = endpoint(&self.v2, &["pages", id]);
        url.query_pairs_mut().append_pair("body-format", format);
        let value = self.transport.get(url, self.config)?;
        page_identity(&value, id)?;
        Ok(value)
    }
    fn get_space(&self, id: &str) -> Result<Value, Failure> {
        let value = self.transport.get(endpoint(&self.v2, &["spaces", id]), self.config)?;
        exact_identity(&value, id)?;
        Ok(value)
    }
    fn get_comment(&self, id: &str, kind: CommentKind, format: &str) -> Result<Value, Failure> {
        let mut url = endpoint(&self.v2, &[kind.endpoint(), id]);
        url.query_pairs_mut().append_pair("body-format", format).append_pair("include-properties", "true");
        let value = self.transport.get(url, self.config)?;
        exact_identity(&value, id)?;
        Ok(value)
    }
    fn run(&self, operation: &str, action: Action) -> Result<Outcome, Failure> {
        let data = match action {
            Action::Search { cql, pagination } => {
                let mut url = endpoint(&self.v1, &["search"]);
                url.query_pairs_mut().append_pair("cql", &cql);
                paginate(&mut url, &pagination);
                collection(self.transport.get(url, self.config)?)?
            }
            Action::PageGet { id, format } => self.get_page(&id, format.as_str())?,
            Action::SpaceGet { id } => self.get_space(&id)?,
            Action::SpaceList { key, pagination } => {
                let mut url = endpoint(&self.v2, &["spaces"]);
                if let Some(key) = key { url.query_pairs_mut().append_pair("keys", &key); }
                paginate(&mut url, &pagination);
                collection(self.transport.get(url, self.config)?)?
            }
            Action::CommentGet { id, kind, format } => self.get_comment(&id, kind, format.as_str())?,
            Action::CommentList { page, kind, parent, format, pagination } => {
                self.get_page(&page, "storage")?;
                let mut url = if let Some(parent) = parent {
                    let parent_value = self.get_comment(&parent, kind, format.as_str())?;
                    comment_container(&parent_value, &page)?;
                    endpoint(&self.v2, &[kind.endpoint(), &parent, "children"])
                } else { endpoint(&self.v2, &["pages", &page, kind.endpoint()]) };
                url.query_pairs_mut().append_pair("body-format", format.as_str());
                paginate(&mut url, &pagination);
                collection(self.transport.get(url, self.config)?)?
            }
            Action::PageCreate { space, title, parent, body, execute } => {
                let space_value = self.get_space(&space)?;
                let parent = match parent {
                    Some(parent) => {
                        let parent_value = self.get_page(&parent, "storage")?;
                        current_page(&parent_value)?;
                        if parent_value.get("spaceId").and_then(Value::as_str) != Some(&space) { return Err(precondition()); }
                        Some(parent)
                    }
                    None => optional_id(&space_value, "homepageId")?.map(str::to_owned),
                };
                let mut request = json!({"spaceId": space, "status": "current", "title": title, "body": body});
                // Bind the default homepage explicitly after reading it; no root-level/move API is exposed.
                if let Some(parent) = &parent { request["parentId"] = json!(parent); }
                let expected = Expected::Page { id: None, space, parent, version: None };
                return Ok(self.write(operation, WritePlan { method: WriteMethod::Post, path: vec!["pages".into()], body: request, before: space_value, expected, success: 200, execute }));
            }
            Action::PageUpdate { id, version, title, body, execute } => {
                let before = self.get_page(&id, body["representation"].as_str().expect("prepared representation"))?;
                current_page(&before)?;
                if before.pointer("/version/number").and_then(Value::as_u64) != Some(version as u64) { return Err(precondition()); }
                let title = title.map(Value::String).unwrap_or_else(|| before["title"].clone());
                let space = before["spaceId"].as_str().expect("validated page space").to_owned();
                let parent = optional_id(&before, "parentId")?.map(str::to_owned);
                let request = json!({"id": id, "status": "current", "title": title, "body": body, "version": {"number": version + 1}});
                let expected = Expected::Page { id: Some(id.clone()), space, parent, version: Some(version + 1) };
                return Ok(self.write(operation, WritePlan { method: WriteMethod::Put, path: vec!["pages".into(), id], body: request, before, expected, success: 200, execute }));
            }
            Action::CommentCreate { page, kind, parent, selection, body, execute } => {
                let page_value = self.get_page(&page, "storage")?;
                current_page(&page_value)?;
                let mut before = json!({"page": page_value});
                let mut request = json!({"body": body});
                if let Some(parent) = &parent {
                    let parent_value = self.get_comment(parent, kind, "storage")?;
                    comment_container(&parent_value, &page)?;
                    before["parent"] = parent_value;
                    // Both v2 comment models prohibit pageId on replies; only parentCommentId is sent.
                    request["parentCommentId"] = json!(parent);
                } else { request["pageId"] = json!(page); }
                if let Some(selection) = selection { request["inlineCommentProperties"] = selection; }
                let expected = Expected::Comment { kind, page, parent };
                return Ok(self.write(operation, WritePlan { method: WriteMethod::Post, path: vec![kind.endpoint().into()], body: request, before, expected, success: 201, execute }));
            }
        };
        Ok(Outcome::success(operation, data))
    }

    fn write(&self, operation: &str, plan: WritePlan) -> Outcome {
        let method = match plan.method { WriteMethod::Post => "POST", WriteMethod::Put => "PUT" };
        let mut data = json!({
            "mode": if plan.execute { "execute" } else { "preview" }, "method": method,
            "body": plan.body, "before": plan.before, "write_attempted": false,
            "write_http_status": null, "write_error": null, "after": null,
            "verification_http_status": null, "verification_error": null, "verified": false
        });
        if !plan.execute { return Outcome::success(operation, data); }
        let path: Vec<&str> = plan.path.iter().map(String::as_str).collect();
        let result = self.transport.write(plan.method, endpoint(&self.v2, &path), self.config, &data["body"]);
        data["write_attempted"] = json!(true);
        data["write_http_status"] = json!(result.status);
        data["write_error"] = json!(result.error);
        let response_id = result.body.as_ref().and_then(|body| resource_id(body).ok());
        let write_confirmed = result.status == Some(plan.success) && result.error.is_none()
            && response_id.is_some() && plan.expected.known_id().is_none_or(|id| response_id == Some(id));
        if result.error.is_none() && !write_confirmed { data["write_error"] = json!("invalid_response"); }
        // A known-ID PUT is always independently read, including failed/uncertain writes.
        // For POST, only the documented status and a usable ID permit a readback.
        let id = plan.expected.known_id().or_else(|| if write_confirmed { response_id } else { None });
        if let Some(id) = id {
            let mut url = endpoint(&self.v2, &[plan.expected.endpoint(), id]);
            url.query_pairs_mut().append_pair("body-format", data["body"]["body"]["representation"].as_str().expect("prepared body"));
            if matches!(plan.expected, Expected::Comment { .. }) { url.query_pairs_mut().append_pair("include-properties", "true"); }
            match self.transport.get(url, self.config) {
                Ok(after) => {
                    data["verification_http_status"] = json!(200);
                    let valid = plan.expected.validate(&after, id, &data["body"]);
                    let error = if valid.is_err() { Some("invalid_response") }
                        else if !plan.expected.matches(&after, &data["body"]) { Some("content_mismatch") }
                        else { None };
                    if valid.is_ok() { data["after"] = after; }
                    data["verification_error"] = json!(error);
                    data["verified"] = json!(write_confirmed && error.is_none());
                }
                Err(error) => {
                    data["verification_http_status"] = json!(error.http_status);
                    data["verification_error"] = json!(error.code);
                }
            }
        } else { data["verification_error"] = json!("unknown_created_identity"); }
        if data["verified"] == true { Outcome::success(operation, data) }
        else { Outcome::failure(Some(operation), Failure::new("write_not_verified", "The write and independent Confluence readback were not both verified. Do not retry automatically.", 4), Some(data)) }
    }
}

struct WritePlan {
    method: WriteMethod,
    path: Vec<String>,
    body: Value,
    before: Value,
    expected: Expected,
    success: u16,
    execute: bool,
}
enum Expected {
    Page { id: Option<String>, space: String, parent: Option<String>, version: Option<u32> },
    Comment { kind: CommentKind, page: String, parent: Option<String> },
}
impl Expected {
    fn known_id(&self) -> Option<&str> {
        match self { Self::Page { id, .. } => id.as_deref(), Self::Comment { .. } => None }
    }
    fn endpoint(&self) -> &'static str {
        match self { Self::Page { .. } => "pages", Self::Comment { kind, .. } => kind.endpoint() }
    }
    fn validate(&self, after: &Value, id: &str, request: &Value) -> Result<(), Failure> {
        match self {
            Self::Page { .. } => page_identity(after, id)?,
            Self::Comment { .. } => {
                exact_identity(after, id)?;
                if !after.get("pageId").and_then(Value::as_str).is_some_and(valid_id)
                    || after.get("status").and_then(Value::as_str).is_none()
                    || !after.pointer("/version/number").and_then(Value::as_u64).is_some_and(|version| version > 0)
                { return Err(invalid_response()); }
                optional_id(after, "parentCommentId")?;
            }
        }
        let representation = request["body"]["representation"].as_str().expect("prepared representation");
        after.get("body").and_then(|body| body.get(representation))
            .and_then(|body| body.get("value")).and_then(Value::as_str).ok_or_else(invalid_response)?;
        Ok(())
    }
    fn matches(&self, after: &Value, request: &Value) -> bool {
        if !body_matches(after, &request["body"]) { return false; }
        match self {
            Self::Page { space, parent, version, .. } => {
                after.get("status").and_then(Value::as_str) == Some("current")
                    && after.get("spaceId").and_then(Value::as_str) == Some(space)
                    && after.get("title") == request.get("title")
                    && optional_id(after, "parentId").ok() == Some(parent.as_deref())
                    && version.is_none_or(|version| after.pointer("/version/number").and_then(Value::as_u64) == Some(version as u64))
            }
            Self::Comment { page, parent, .. } => {
                comment_container(after, page).is_ok()
                    && optional_id(after, "parentCommentId").ok() == Some(parent.as_deref())
                    && request.get("inlineCommentProperties").is_none_or(|selection| {
                        after.pointer("/properties/inlineOriginalSelection") == selection.get("textSelection")
                            && after.pointer("/properties/inlineMarkerRef").and_then(Value::as_str).is_some_and(|marker| !marker.is_empty())
                    })
            }
        }
    }
}
fn body_matches(after: &Value, requested: &Value) -> bool {
    let Some(representation) = requested.get("representation").and_then(Value::as_str) else { return false; };
    let Some(value) = after.get("body").and_then(|body| body.get(representation)).and_then(|body| body.get("value")).and_then(Value::as_str) else { return false; };
    if representation == "atlas_doc_format" {
        let observed: Result<Value, _> = serde_json::from_str(value);
        let expected: Result<Value, _> = serde_json::from_str(requested["value"].as_str().expect("prepared body"));
        observed.ok().zip(expected.ok()).is_some_and(|(observed, expected)| observed == expected)
    } else { requested.get("value").and_then(Value::as_str) == Some(value) }
}

#[cfg(test)]
mod tests;
