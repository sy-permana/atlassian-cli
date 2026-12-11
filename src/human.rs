use std::io::{self, Write};
use serde_json::Value;
use crate::output::Outcome;

pub(crate) fn render(outcome: &Outcome, output: &mut impl Write) -> io::Result<()> {
    let value = &outcome.value;
    if value["ok"] == false {
        let error = &value["error"];
        write!(output, "Error [")?;
        text(output, string(&error["code"]))?;
        write!(output, "]: ")?;
        text(output, string(&error["message"]))?;
        if let Some(status) = error["http_status"].as_u64() { write!(output, " (HTTP {status})")?; }
        writeln!(output)?;
        if value["data"].is_null() { return Ok(()); }
        writeln!(output)?;
    }
    let data = &value["data"];
    match value["command"].as_str() {
        Some("auth.login" | "auth.status") => authentication(output, data, value["command"] == "auth.login"),
        Some("jira.issue.get") => issue(output, data),
        Some("jira.issue.transitions") => transitions(output, data),
        Some("jira.issue.transition") => transition(output, data),
        Some("bitbucket.pr.get") => pull_request(output, data),
        Some("bitbucket.pr.comments") => comments(output, data),
        Some("bitbucket.pr.create" | "bitbucket.pr.reply") => bitbucket_write(output, data),
        _ if data["write_attempted"].is_boolean() => write_observation(output, data),
        _ if data["text"].is_string() => raw_text(output, data),
        Some("tools.list") => {
            writeln!(output, "Available product operations")?;
            if let Some(tools) = data["tools"].as_array() {
                for tool in tools {
                    writeln!(output)?;
                    text(output, string(&tool["name"]))?;
                    writeln!(output)?;
                    row(output, "Description", &tool["description"])?;
                    row(output, "Usage", &tool["usage"])?;
                }
            }
            writeln!(output, "\nDetails: atl --human tools describe <OPERATION>")
        }
        _ => tree(output, data, 0),
    }
}

fn string(value: &Value) -> &str { value.as_str().unwrap_or("(not set)") }

// Preserve printable UTF-8 without allocating; escape controls instead of letting
// provider content issue terminal commands or forge output lines.
fn text(output: &mut impl Write, value: &str) -> io::Result<()> {
    let mut start = 0;
    for (index, character) in value.char_indices() {
        if character.is_control() || matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            output.write_all(value[start..index].as_bytes())?;
            write!(output, "{}", character.escape_default())?;
            start = index + character.len_utf8();
        }
    }
    output.write_all(value[start..].as_bytes())
}

fn scalar(output: &mut impl Write, value: &Value) -> io::Result<()> {
    match value {
        Value::String(value) => text(output, value),
        Value::Null => write!(output, "(not set)"),
        Value::Array(_) | Value::Object(_) => tree(output, value, 2),
        _ => serde_json::to_writer(output, value).map_err(io::Error::other),
    }
}

fn row(output: &mut impl Write, label: &str, value: &Value) -> io::Result<()> {
    text(output, label)?;
    write!(output, ": ")?;
    scalar(output, value)?;
    writeln!(output)
}

fn authentication(output: &mut impl Write, data: &Value, login: bool) -> io::Result<()> {
    writeln!(output, "{}", if login { "Credentials saved locally." } else { "Authentication configuration" })?;
    match data["product"].as_str() {
        Some("jira") => writeln!(output, "Product: Jira")?,
        Some("confluence") => writeln!(output, "Product: Confluence")?,
        Some("bitbucket") => writeln!(output, "Product: Bitbucket")?,
        Some(other) => { row(output, "Product", &Value::String(other.to_owned()))?; }
        None => {}
    }
    if data["site"].is_string() {
        row(output, "Site", &data["site"])?;
    }
    row(output, "Email", &data["email"])?;
    row(output, "Credentials file", &data["credentials_file"])?;
    if login {
        match data["token_storage"].as_str() {
            Some("keychain") => writeln!(output, "Token: saved in the macOS Keychain.")?,
            _ => writeln!(output, "Token: saved as plaintext in the private credentials file.")?,
        }
    } else {
        let source = match data["token_source"].as_str() {
            Some("environment") => "environment (overrides the saved token)",
            Some("fallback_environment") => "shared ATLASSIAN_API_TOKEN environment (fallback)",
            Some("fallback_saved") => "shared credentials.env (fallback)",
            _ => "saved credentials",
        };
        writeln!(output, "Token source: {source}")?;
        match data["token_storage"].as_str() {
            Some("keychain") => writeln!(output, "Token storage: macOS Keychain")?,
            Some("file") => writeln!(output, "Token storage: plaintext credentials file")?,
            _ => {}
        }
    }
    writeln!(output, "Remote access: not checked.")
}

fn status(output: &mut impl Write, value: &Value) -> io::Result<()> {
    text(output, string(&value["name"]))?;
    if let Some(id) = value["id"].as_str() {
        write!(output, " (")?; text(output, id)?; write!(output, ")")?;
    }
    Ok(())
}

fn issue(output: &mut impl Write, data: &Value) -> io::Result<()> {
    text(output, string(&data["key"]))?;
    if let Some(summary) = data["fields"]["summary"].as_str() {
        write!(output, "  ")?; text(output, summary)?;
    }
    writeln!(output)?;
    if let Some(fields) = data["fields"].as_object() {
        for (name, value) in fields {
            if name == "summary" && value.is_string() { continue; }
            let label = match name.as_str() {
                "status" => "Status", "summary" => "Summary", "assignee" => "Assignee",
                "reporter" => "Reporter", "priority" => "Priority", "issuetype" => "Type",
                "description" => "Description", "created" => "Created", "updated" => "Updated",
                _ => name,
            };
            text(output, label)?;
            write!(output, ": ")?;
            if name == "assignee" && value.is_null() {
                writeln!(output, "Unassigned")?;
            } else if name == "status" && value["name"].is_string() {
                status(output, value)?; writeln!(output)?;
            } else if let Some(display) = value.get("displayName").or_else(|| value.get("name")).and_then(Value::as_str) {
                text(output, display)?; writeln!(output)?;
            } else if name == "description" && value["type"] == "doc" {
                writeln!(output)?; document(output, value)?;
            } else if value.is_object() || value.is_array() {
                writeln!(output)?; tree(output, value, 2)?;
            } else {
                scalar(output, value)?; writeln!(output)?;
            }
        }
    }
    Ok(())
}

fn document(output: &mut impl Write, node: &Value) -> io::Result<()> {
    if let Some(value) = node["text"].as_str() { text(output, value)?; }
    if node["type"] == "mention" { text(output, string(&node["attrs"]["text"]))?; }
    if node["type"] == "listItem" { write!(output, "- ")?; }
    if let Some(content) = node["content"].as_array() {
        for child in content { document(output, child)?; }
    }
    if matches!(node["type"].as_str(), Some("paragraph" | "heading" | "codeBlock" | "hardBreak")) {
        writeln!(output)?;
    }
    Ok(())
}

fn transitions(output: &mut impl Write, data: &Value) -> io::Result<()> {
    let Some(entries) = data["transitions"].as_array() else { return tree(output, data, 0) };
    if entries.is_empty() { return writeln!(output, "No transitions returned."); }
    writeln!(output, "Transitions (availability is not authorization)")?;
    for entry in entries {
        write!(output, "\nID ")?; text(output, string(&entry["id"]))?;
        write!(output, "  ")?; text(output, string(&entry["name"]))?;
        write!(output, " -> ")?; status(output, &entry["to"])?; writeln!(output)?;
        row(output, "  Available", &entry["isAvailable"])?;
        row(output, "  Has screen", &entry["hasScreen"])?;
        writeln!(output, "  Fields:")?;
        tree(output, &entry["fields"], 4)?;
    }
    Ok(())
}

fn transition(output: &mut impl Write, data: &Value) -> io::Result<()> {
    writeln!(output, "{}", match data["mode"].as_str() {
        Some("preview") => "Preview only; no write attempted.",
        Some("noop") => "Already at target; no write attempted. This is not proof of a successful write.",
        _ if data["verified"] == true => "Transition verified.",
        _ => "Write not verified. Do not retry automatically.",
    })?;
    row(output, "Issue", &data["issue"]["key"])?;
    row(output, "URL", &data["issue"]["url"])?;
    write!(output, "Before: ")?; status(output, &data["before"])?; writeln!(output)?;
    if !data["transition"].is_null() {
        write!(output, "Transition: ")?; status(output, &data["transition"])?; writeln!(output)?;
        write!(output, "Target: ")?; status(output, &data["transition"]["to"])?; writeln!(output)?;
    }
    row(output, "POST attempted", &data["post_attempted"])?;
    if data["post_attempted"] == true {
        row(output, "POST HTTP status", &data["post_http_status"])?;
        row(output, "POST error", &data["post_error"])?;
        row(output, "Readback HTTP status", &data["verification_http_status"])?;
        row(output, "Readback error", &data["verification_error"])?;
    }
    if !data["after"].is_null() {
        write!(output, "Observed after: ")?; status(output, &data["after"])?; writeln!(output)?;
    }
    row(output, "Verified", &data["verified"])
}

fn prose(output: &mut impl Write, value: &Value) -> io::Result<()> {
    if let Some(value) = value.as_str() {
        if value.is_empty() { return writeln!(output, "  (empty)"); }
        for line in value.split('\n') {
            write!(output, "  ")?;
            text(output, line)?;
            writeln!(output)?;
        }
        Ok(())
    } else {
        write!(output, "  ")?;
        scalar(output, value)?;
        writeln!(output)
    }
}

fn raw_text(output: &mut impl Write, data: &Value) -> io::Result<()> {
    if let Some(range) = data.get("range").filter(|range| !range.is_null()) {
        row(output, "Requested range", range)?;
    }
    if data["http_status"] == 206 {
        writeln!(output, "Partial response (HTTP 206).")?;
        row(output, "Content range", &data["content_range"])?;
    } else if data["http_status"] == 200 && !data["range"].is_null() {
        writeln!(output, "Full response (HTTP 200); the server did not apply the requested range.")?;
    }
    prose(output, &data["text"])
}

fn pull_request(output: &mut impl Write, data: &Value) -> io::Result<()> {
    write!(output, "PR #")?; scalar(output, &data["id"])?;
    write!(output, "  ")?; text(output, string(&data["title"]))?; writeln!(output)?;
    row(output, "State", &data["state"])?;
    row(output, "Author", &data["author"]["display_name"])?;
    row(output, "URL", &data["links"]["html"]["href"])?;
    row(output, "Source", &data["source"]["branch"]["name"])?;
    row(output, "Destination", &data["destination"]["branch"]["name"])?;
    if let Some(reviewers) = data["reviewers"].as_array() {
        writeln!(output, "Reviewers:")?;
        if reviewers.is_empty() { writeln!(output, "  (none)")?; }
        for reviewer in reviewers {
            write!(output, "  ")?; text(output, string(&reviewer["display_name"]))?;
            write!(output, "  ")?; scalar(output, &reviewer["uuid"])?; writeln!(output)?;
        }
    }
    if data.get("draft").is_some() { row(output, "Draft", &data["draft"])?; }
    writeln!(output, "Description:")?;
    prose(output, &data["description"])
}

fn comment(output: &mut impl Write, data: &Value) -> io::Result<()> {
    write!(output, "Comment #")?; scalar(output, &data["id"])?; writeln!(output)?;
    row(output, "  Author", &data["user"]["display_name"])?;
    if data["parent"]["id"].is_number() { row(output, "  Reply to", &data["parent"]["id"])?; }
    if data["inline"].is_object() {
        writeln!(output, "  Inline:")?;
        tree(output, &data["inline"], 4)?;
    }
    if data["deleted"] == true {
        writeln!(output, "  (deleted)")
    } else {
        prose(output, &data["content"]["raw"])
    }
}

fn comments(output: &mut impl Write, data: &Value) -> io::Result<()> {
    writeln!(output, "Pull request comments (one page)")?;
    for (key, label) in [("page", "Page"), ("pagelen", "Page size"), ("size", "Total")] {
        if data.get(key).is_some() { row(output, label, &data[key])?; }
    }
    if let Some(entries) = data["values"].as_array() {
        if entries.is_empty() { writeln!(output, "No comments on this page.")?; }
        for entry in entries {
            writeln!(output)?;
            comment(output, entry)?;
        }
    }
    if data["next"].is_string() {
        writeln!(output, "\nMore comments available; request the next page with --page.")?;
        row(output, "Next", &data["next"])?;
    }
    Ok(())
}

fn bitbucket_write(output: &mut impl Write, data: &Value) -> io::Result<()> {
    writeln!(output, "{}", if data["mode"] == "preview" {
        "Preview only; no write attempted."
    } else if data["verified"] == true {
        "Creation verified."
    } else {
        "Write not verified. Do not retry automatically."
    })?;
    row(output, "Workspace", &data["workspace"])?;
    row(output, "Repository", &data["repo"])?;
    if !data["pr_id"].is_null() { row(output, "PR", &data["pr_id"])?; }
    if !data["parent_id"].is_null() {
        writeln!(output, "Parent context:")?;
        comment(output, &data["preflight"]["parent"])?;
    } else {
        row(output, "Observed source commit", &data["preflight"]["source"]["target"]["hash"])?;
        row(output, "Observed destination commit", &data["preflight"]["destination"]["target"]["hash"])?;
    }
    writeln!(output, "Request body:")?;
    tree(output, &data["body"], 2)?;
    row(output, "POST attempted", &data["post_attempted"])?;
    if data["post_attempted"] == true {
        row(output, "POST HTTP status", &data["post_http_status"])?;
        row(output, "POST error", &data["post_error"])?;
        row(output, "Readback HTTP status", &data["verification_http_status"])?;
        row(output, "Readback error", &data["verification_error"])?;
        row(output, "Observed resource ID", &data["after"]["id"])?;
    }
    row(output, "Verified", &data["verified"])
}

fn write_observation(output: &mut impl Write, data: &Value) -> io::Result<()> {
    writeln!(output, "{}", if data["mode"] == "preview" {
        "Preview only; no write attempted."
    } else if data["write_attempted"] == false {
        "No write attempted; the observed state already matches."
    } else if data["verified"] == true {
        "Write verified."
    } else {
        "Write not verified. Do not retry automatically."
    })?;
    row(output, "Method", &data["method"])?;
    for (key, label) in [("issue", "Issue"), ("page_id", "Page"), ("workspace", "Workspace"),
        ("repo", "Repository"), ("pr_id", "PR"), ("comment_id", "Comment"), ("parent_id", "Parent")] {
        if let Some(value) = data.get(key) { row(output, label, value)?; }
    }
    writeln!(output, "Request body:")?;
    tree(output, &data["body"], 2)?;
    row(output, "Write attempted", &data["write_attempted"])?;
    if data["write_attempted"] == true {
        row(output, "Write HTTP status", &data["write_http_status"])?;
        row(output, "Write error", &data["write_error"])?;
        row(output, "Readback HTTP status", &data["verification_http_status"])?;
        row(output, "Readback error", &data["verification_error"])?;
        row(output, "Observed resource ID", &data["after"]["id"])?;
    }
    row(output, "Verified", &data["verified"])
}

fn indent(output: &mut impl Write, depth: usize) -> io::Result<()> {
    for _ in 0..depth { write!(output, " ")?; }
    Ok(())
}

fn tree(output: &mut impl Write, value: &Value, depth: usize) -> io::Result<()> {
    match value {
        Value::Object(entries) if !entries.is_empty() => {
            for (key, value) in entries {
                indent(output, depth)?; text(output, key)?; write!(output, ":")?;
                if value.is_object() || value.is_array() {
                    writeln!(output)?; tree(output, value, depth + 2)?;
                } else {
                    write!(output, " ")?; scalar(output, value)?; writeln!(output)?;
                }
            }
        }
        Value::Array(entries) if !entries.is_empty() => {
            for entry in entries {
                indent(output, depth)?; write!(output, "-")?;
                if entry.is_object() || entry.is_array() {
                    writeln!(output)?; tree(output, entry, depth + 2)?;
                } else {
                    write!(output, " ")?; scalar(output, entry)?; writeln!(output)?;
                }
            }
        }
        Value::Array(_) | Value::Object(_) => { indent(output, depth)?; writeln!(output, "(none)")?; }
        _ => { indent(output, depth)?; scalar(output, value)?; writeln!(output)?; }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn display(outcome: &Outcome) -> String {
        let mut output = Vec::new();
        outcome.write_to(&mut output, true).unwrap();
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn selected_issue_fields_are_readable_without_provider_metadata_or_terminal_controls() {
        let outcome = Outcome::success("jira.issue.get", json!({
            "key":"TEST-1","self":"private-api-metadata","expand":"expand-metadata",
            "fields":{"summary":"Café \u{1b}[2J\nspoof", "status":{"id":"10","name":"Open","self":"private-api-metadata"},
                "assignee":null,"priority":{"name":"High"},"customfield_1":["one", "two"],
                "description":{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"Readable description"}]}]}}
        }));
        let output = display(&outcome);
        for expected in ["TEST-1", "Café", "Open (10)", "Unassigned", "High", "one", "two", "Readable description"] {
            assert!(output.contains(expected), "missing {expected}: {output}");
        }
        assert!(!output.contains("private-api-metadata"));
        assert!(!output.contains("expand-metadata"));
        assert!(!output.contains('\u{1b}'));
        assert!(!output.contains("\nspoof"));
        assert!(output.contains("\\nspoof"));
        let mut json_output = Vec::new();
        outcome.write_to(&mut json_output, false).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&json_output).unwrap(), outcome.value);
    }

    #[test]
    fn null_selected_fields_and_missing_summary_do_not_break_human_reads() {
        let output = display(&Outcome::success("jira.issue.get", json!({"key":"TEST-1","fields":{"summary":null,"status":null,"description":null}})));
        assert!(output.contains("TEST-1"));
        for field in ["Summary: (not set)", "Status: (not set)", "Description: (not set)"] { assert!(output.contains(field)); }
    }

    #[test]
    fn empty_and_restricted_transitions_remain_visible() {
        let output = display(&Outcome::success("jira.issue.transitions", json!({"transitions":[]})));
        assert!(output.contains("No transitions"));
        let output = display(&Outcome::success("jira.issue.transitions", json!({"transitions":[{
            "id":"20","name":"Complete","to":{"id":"30","name":"Done"},"isAvailable":false,"hasScreen":true,
            "fields":{"resolution":{"required":true,"allowedValues":[{"id":"1","name":"Fixed"}]}}
        }]})));
        for expected in ["ID 20", "Done (30)", "Available: false", "Has screen: true", "resolution", "required: true", "Fixed"] {
            assert!(output.contains(expected), "missing {expected}: {output}");
        }
    }

    #[test]
    fn failed_post_with_observed_target_is_never_rendered_as_verified_write() {
        let description = crate::discovery::describe("jira.issue.transition").unwrap();
        let value = description["examples"][1]["output"].clone();
        let outcome = Outcome { exit_code: 4, value };
        let output = display(&outcome);
        for expected in ["Error [write_not_verified]", "Do not retry automatically", "POST error: timeout", "Readback HTTP status: 200", "Observed after: Done (30)", "Verified: false"] {
            assert!(output.contains(expected), "missing {expected}: {output}");
        }
        assert!(!output.contains("Transition verified."));
        assert_eq!(outcome.exit_code, 4);
    }

    #[test]
    fn preview_noop_and_confirmed_execution_have_distinct_write_meanings() {
        let description = crate::discovery::describe("jira.issue.transition").unwrap();
        let mut value = description["examples"][0]["output"].clone();
        let preview = display(&Outcome { exit_code: 0, value: value.clone() });
        assert!(preview.contains("Preview only; no write attempted"));
        assert!(preview.contains("Transition: Complete (20)"));
        assert!(preview.contains("Target: Done (30)"));
        value["data"]["mode"] = json!("noop");
        value["data"]["transition"] = Value::Null;
        value["data"]["verified"] = json!(true);
        let noop = display(&Outcome { exit_code: 0, value: value.clone() });
        assert!(noop.contains("Already at target; no write attempted"));
        assert!(noop.contains("not proof of a successful write"));
        value["data"]["mode"] = json!("execute");
        value["data"]["post_attempted"] = json!(true);
        value["data"]["post_http_status"] = json!(204);
        value["data"]["verification_http_status"] = json!(200);
        value["data"]["after"] = json!({"id":"30","name":"Done"});
        let executed = display(&Outcome { exit_code: 0, value });
        assert!(executed.contains("Transition verified."));
        assert!(executed.contains("POST HTTP status: 204"));
        assert!(executed.contains("Observed after: Done (30)"));
    }

    #[test]
    fn human_http_errors_preserve_status_and_auth_rendering_never_dumps_secrets() {
        let failure = crate::output::Failure::new("http_error", "The server rejected the request.", 3).status(403);
        let output = display(&Outcome::failure(Some("jira.issue.get"), failure, None));
        assert!(output.contains("Error [http_error]"));
        assert!(output.contains("HTTP 403"));
        for command in ["auth.login", "auth.status"] {
            let output = display(&Outcome::success(command, json!({
                "site":"https://example.atlassian.net", "email":"robot@example.com",
                "credentials_file":"/example/credentials.env", "token_source":"environment", "token":"private-secret-marker"
            })));
            assert!(output.contains("Remote access: not checked"));
            assert!(!output.contains("private-secret-marker"));
        }
    }

    #[test]
    fn bitbucket_pr_renders_description_branches_and_reviewers_safely() {
        let output = display(&Outcome::success("bitbucket.pr.get", json!({
            "id":42,"title":"Example PR","state":"OPEN","description":"First line\nState: forged\u{1b}[2J",
            "author":{"display_name":"Example author"},"reviewers":[{"display_name":"Reviewer","uuid":"{example-uuid}"}],
            "source":{"branch":{"name":"feature/example"}},"destination":{"branch":{"name":"main"}},
            "links":{"html":{"href":"https://bitbucket.org/example/repo/pull-requests/42"},"self":{"href":"private-api-metadata"}}
        })));
        for expected in ["PR #42", "Example author", "feature/example", "main", "Reviewer", "{example-uuid}", "  First line\n  State: forged\\u{1b}[2J"] {
            assert!(output.contains(expected), "missing {expected}: {output}");
        }
        assert!(!output.contains('\u{1b}'));
        assert!(!output.contains("private-api-metadata"));
    }

    #[test]
    fn bitbucket_comments_show_thread_context_deletions_empty_pages_and_pagination() {
        let output = display(&Outcome::success("bitbucket.pr.comments", json!({
            "page":1,"pagelen":100,"next":"https://api.bitbucket.org/example?page=2","values":[
                {"id":7,"deleted":false,"user":{"display_name":"Reviewer"},"content":{"raw":"Please adjust\nthis."},"inline":{"path":"src/example.rs","to":12}},
                {"id":8,"deleted":false,"parent":{"id":7},"content":{"raw":"Done."}},
                {"id":9,"deleted":true,"content":{"raw":"stale-deleted-content"}}
            ]
        })));
        for expected in ["Comment #7", "Reviewer", "src/example.rs", "to: 12", "Reply to: 7", "  Please adjust\n  this.", "(deleted)", "More comments available", "--page"] {
            assert!(output.contains(expected), "missing {expected}: {output}");
        }
        assert!(!output.contains("stale-deleted-content"));
        let empty = display(&Outcome::success("bitbucket.pr.comments", json!({"values":[]})));
        assert!(empty.contains("No comments on this page."));
        assert!(!empty.contains("More comments available"));
    }

    #[test]
    fn bitbucket_write_views_keep_preview_and_uncertain_post_distinct() {
        for operation in ["bitbucket.pr.create", "bitbucket.pr.reply"] {
            let description = crate::discovery::describe(operation).unwrap();
            let mut value = description["examples"][0]["output"].clone();
            let preview = display(&Outcome { exit_code: 0, value: value.clone() });
            assert!(preview.contains("Preview only; no write attempted."));
            assert!(preview.contains("Verified: false"));
            value["ok"] = json!(false);
            value["error"] = json!({"code":"write_not_verified","message":"The attempted write was not verified.","http_status":null});
            value["data"]["mode"] = json!("execute");
            value["data"]["post_attempted"] = json!(true);
            value["data"]["post_error"] = json!("timeout");
            let output = display(&Outcome { exit_code: 4, value });
            for expected in ["Error [write_not_verified]", "Do not retry automatically", "POST error: timeout", "Observed resource ID: (not set)", "Verified: false"] {
                assert!(output.contains(expected), "missing {expected}: {output}");
            }
            assert!(!output.contains("Creation verified."));
        }
    }

    #[test]
    fn bitbucket_inline_comment_preview_shows_the_requested_anchor() {
        let preview = display(&Outcome::success("bitbucket.pr.comment.add", json!({
            "mode":"preview","method":"POST","workspace":"example-workspace","repo":"example-repo","pr_id":7,"comment_id":null,
            "body":{"content":{"raw":"Example comment"},"inline":{"path":"src/example.rs","to":12}},
            "write_attempted":false,"write_http_status":null,"write_error":null,"after":null,
            "verification_http_status":null,"verification_error":null,"verified":false
        })));
        for expected in ["Preview only; no write attempted.", "Method: POST", "inline:", "path: src/example.rs", "to: 12", "Verified: false"] {
            assert!(preview.contains(expected), "missing {expected}: {preview}");
        }
    }

    #[test]
    fn generic_updates_do_not_confuse_observed_state_with_verified_writes() {
        let mut data = json!({
            "mode":"preview","method":"PUT","page_id":"100",
            "body":{"title":"Updated title"},"write_attempted":false,
            "write_http_status":null,"write_error":null,"after":null,
            "verification_http_status":null,"verification_error":null,"verified":false
        });
        let preview = display(&Outcome::success("confluence.page.update", data.clone()));
        assert!(preview.contains("Preview only; no write attempted."));
        assert!(preview.contains("title: Updated title"));
        assert!(!preview.contains("Write verified."));
        data["mode"] = json!("execute");
        data["write_attempted"] = json!(true);
        data["write_error"] = json!("timeout");
        data["after"] = json!({"id":"100","title":"Updated title"});
        data["verification_http_status"] = json!(200);
        let failure = crate::output::Failure::new("write_not_verified", "The attempted write was not verified.", 4);
        let output = display(&Outcome::failure(Some("confluence.page.update"), failure, Some(data)));
        for expected in ["Error [write_not_verified]", "Do not retry automatically", "Write error: timeout",
            "Readback HTTP status: 200", "Observed resource ID: 100", "Verified: false"] {
            assert!(output.contains(expected), "missing {expected}: {output}");
        }
        assert!(!output.contains("Write verified."));
    }

    #[test]
    fn diff_and_log_text_keep_lines_but_escape_terminal_controls() {
        for operation in ["bitbucket.pr.diff", "bitbucket.pipeline.log"] {
            let output = display(&Outcome::success(operation, json!({"text":"+first\n-second\u{1b}[2J\n\u{202e}spoof"})));
            assert!(output.contains("  +first\n  -second\\u{1b}[2J"));
            assert!(!output.contains('\u{1b}'));
            assert!(!output.contains('\u{202e}'));
        }
    }

    #[test]
    fn partial_logs_are_explicit_and_an_ignored_range_is_not_called_partial() {
        let mut data = json!({"range":"bytes=-10","http_status":206,"content_range":"bytes 90-99/100","text":"last lines"});
        let partial = display(&Outcome::success("bitbucket.pipeline.log", data.clone()));
        for expected in ["Requested range: bytes=-10", "Partial response (HTTP 206)", "Content range: bytes 90-99/100", "  last lines"] {
            assert!(partial.contains(expected), "missing {expected}: {partial}");
        }
        data["http_status"] = json!(200);
        data["content_range"] = Value::Null;
        let full = display(&Outcome::success("bitbucket.pipeline.log", data));
        assert!(full.contains("Full response (HTTP 200); the server did not apply the requested range."));
        assert!(!full.contains("Partial response"));
    }
}
