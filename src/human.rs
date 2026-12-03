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
        Some("tools.list") => {
            writeln!(output, "Available Jira operations")?;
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
    row(output, "Site", &data["site"])?;
    row(output, "Email", &data["email"])?;
    row(output, "Credentials file", &data["credentials_file"])?;
    if login {
        writeln!(output, "Token: saved as plaintext in the private credentials file.")?;
    } else {
        writeln!(output, "Token source: {}", if data["token_source"] == "environment" {
            "environment (overrides the saved token)"
        } else { "saved credentials" })?;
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
}
