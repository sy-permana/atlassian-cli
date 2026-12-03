use serde_json::Value;
use std::process::{Command, Output, Stdio};

fn invoke(args: &[&str]) -> Output {
    let directory = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_atl"))
        .args(args).env_clear().env("ATL_CONFIG_DIR", directory.path().join("atl"))
        .stdin(Stdio::null()).output().unwrap()
}
fn json_output(output: &Output) -> Value {
    assert!(output.stderr.is_empty(),"unexpected stderr: {}",String::from_utf8_lossy(&output.stderr));
    let text = std::str::from_utf8(&output.stdout).unwrap();
    assert!(text.ends_with('\n'),"missing final newline");
    assert_eq!(text.lines().count(),1,"expected one JSON object: {text}");
    let value: Value = serde_json::from_str(text).unwrap();
    assert!(value.is_object());
    assert_eq!(value.as_object().unwrap().len(),4,"{value}");
    for key in ["ok","command","data","error"] { assert!(value.get(key).is_some(),"missing {key}"); }
    value
}

#[test]
fn catalog_is_offline_with_closed_stdin_and_no_credentials() {
    let output = invoke(&["tools","list"]);
    assert!(output.status.success());
    let value = json_output(&output);
    assert_eq!(value["ok"],true); assert_eq!(value["command"],"tools.list"); assert!(value["error"].is_null());
    let tools = value["data"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(),3);
    for operation in ["jira.issue.get","jira.issue.transitions","jira.issue.transition"] { assert!(names.contains(&operation)); }
    for tool in tools {
        assert!(!tool["description"].as_str().unwrap().is_empty());
        assert!(!tool["usage"].as_str().unwrap().is_empty());
        if tool["name"] == "jira.issue.transition" {
            assert_eq!(tool["effect"],"write"); assert_eq!(tool["requires_execute"],true);
            let description = tool["description"].as_str().unwrap().to_ascii_lowercase();
            assert!(description.contains("fieldless")); assert!(description.contains("screenless"));
        } else { assert_eq!(tool["effect"],"read"); assert_eq!(tool["requires_execute"],false); }
    }
}

#[test]
fn malformed_commands_return_json_without_echoing_submitted_values() {
    for args in [
        vec!["private-command-marker"],
        vec!["confluence","page","get","private-command-marker"],
        vec!["bitbucket","pull-request","get","private-command-marker"],
        vec!["jira","issue","get","TEST-1","--private-command-marker"],
        vec!["jira","issue","transition","TEST-1","--transition-id","private-command-marker"],
        vec!["jira","issue","get"],
        vec![],
    ] {
        let output = invoke(&args); assert_eq!(output.status.code(),Some(2),"{args:?}");
        let value = json_output(&output);
        assert_eq!(value["ok"],false); assert!(value["data"].is_null());
        assert_eq!(value["error"]["code"],"invalid_arguments");
        assert!(value["error"]["http_status"].is_null());
        assert!(!String::from_utf8_lossy(&output.stdout).contains("private-command-marker"));
    }
}

#[test]
fn unknown_top_level_command_has_null_operation() {
    let output = invoke(&["confluence"]);
    let value = json_output(&output); assert_eq!(output.status.code(),Some(2));
    assert!(value["command"].is_null());
}

#[test]
fn missing_configuration_is_json_and_does_not_attempt_network() {
    let output = invoke(&["jira","issue","get","TEST-1"]);
    let value = json_output(&output); assert_eq!(output.status.code(),Some(2));
    assert_eq!(value["command"],"jira.issue.get"); assert_eq!(value["error"]["code"],"configuration");
    assert!(value["data"].is_null());
}

#[test]
fn invalid_arguments_are_redacted_even_with_synthetic_configuration() {
    for args in [
        vec!["jira","issue","get","TEST/private-marker"],
        vec!["jira","issue","get","TEST-1","--fields","summary,,private-marker"],
        vec!["jira","issue","transition","TEST-1","--transition-id","private-marker","--expect-status-id","10","--to-status-id","30"],
        vec!["jira","issue","transition","TEST-1","--transition-id","20","--expect-status-id","10","--to-status-id","10","--execute"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_atl"))
            .args(&args).env_clear().env("ATLASSIAN_SITE","https://example.atlassian.net")
            .env("ATLASSIAN_EMAIL","robot@example.com").env("ATLASSIAN_API_TOKEN","synthetic-token")
            .stdin(Stdio::null()).output().unwrap();
        let value = json_output(&output); assert_eq!(output.status.code(),Some(2));
        assert_eq!(value["error"]["code"],"invalid_arguments");
        let rendered = String::from_utf8_lossy(&output.stdout);
        assert!(!rendered.contains("private-marker")); assert!(!rendered.contains("synthetic-token"));
    }
}

#[test]
fn token_arguments_and_endpoint_overrides_are_not_exposed() {
    for flag in ["--token","--api-token","--api-origin","--discovery-origin","--insecure","--cloud-id"] {
        let output = invoke(&[flag,"private-command-marker","tools","list"]);
        let value = json_output(&output); assert_eq!(output.status.code(),Some(2));
        assert_eq!(value["error"]["code"],"invalid_arguments");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("private-command-marker"));
    }
}

#[test]
fn explicit_help_explains_preview_execution_and_credential_environment() {
    let output = invoke(&["jira","issue","transition","--help"]);
    assert!(output.status.success()); assert!(output.stderr.is_empty());
    let help = String::from_utf8(output.stdout).unwrap();
    for text in ["--execute","--transition-id","--expect-status-id","--to-status-id","ATLASSIAN_SITE","ATLASSIAN_EMAIL","ATLASSIAN_API_TOKEN"] {
        assert!(help.contains(text),"help missing {text}: {help}");
    }
    assert!(help.to_ascii_lowercase().contains("preview"));
    let output = invoke(&["--help"]); assert!(output.status.success()); assert!(output.stderr.is_empty());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("jira")); assert!(help.contains("tools"));
    assert!(!help.contains("confluence")); assert!(!help.contains("bitbucket"));
}

#[test]
fn explicit_version_is_plain_text_success() {
    let output = invoke(&["--version"]); assert!(output.status.success()); assert!(output.stderr.is_empty());
    let version = String::from_utf8(output.stdout).unwrap();
    assert!(version.contains("0.1.0")); assert!(version.ends_with('\n'));
}

#[test]
fn each_catalog_operation_has_a_complete_offline_description() {
    let catalog_output = invoke(&["tools", "list"]);
    let catalog = json_output(&catalog_output);
    assert_eq!(catalog["data"]["describe_usage"], "atl tools describe <OPERATION>");
    for tool in catalog["data"]["tools"].as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let output = invoke(&["tools", "describe", name]);
        assert_eq!(output.status.code(), Some(0));
        let value = json_output(&output);
        assert_eq!(value["command"], "tools.describe");
        assert_eq!(value["ok"], true);
        let data = &value["data"];
        for key in ["name", "description", "usage", "effect", "requires_execute"] {
            assert_eq!(data[key], tool[key], "{name}: {key}");
        }
        assert_eq!(data["configuration"]["token"]["environment"], "ATLASSIAN_API_TOKEN");
        assert_eq!(data["configuration"]["token"]["environment_only"], false);
        assert_eq!(data["configuration"]["saved_credentials"]["setup_command"], "atl auth login");
        assert_eq!(data["configuration"]["saved_credentials"]["inspect_command"], "atl auth status");
        assert_eq!(data["transport"]["automatic_retries"], false);
        assert_eq!(data["exit_codes"]["4"]["code"], "write_not_verified");
        assert_eq!(data["exit_codes"]["4"]["automatic_retry"], false);
        assert_eq!(data["output"]["envelope"]["error"]["http_status"], "integer | null");
        let example = data["examples"][0]["argv"].as_array().unwrap();
        let args: Vec<&str> = example.iter().map(|value| value.as_str().unwrap()).collect();
        use clap::Parser;
        let cli = atlassian_cli::cli::Cli::try_parse_from(args).unwrap();
        assert_eq!(cli.operation(), name);
    }
}

#[test]
fn descriptions_reject_unknown_and_missing_names_without_echoing_input() {
    for args in [
        vec!["tools", "describe", "private-operation-marker"],
        vec!["tools", "describe", "confluence.page.get"],
        vec!["tools", "describe", "bitbucket.pull-request.get"],
        vec!["tools", "describe"],
    ] {
        let output = invoke(&args);
        assert_eq!(output.status.code(), Some(2));
        let value = json_output(&output);
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], "invalid_arguments");
        assert!(value["data"].is_null());
        assert!(!String::from_utf8_lossy(&output.stdout).contains("private-operation-marker"));
        if args.len() == 3 {
            assert_eq!(value["command"], "tools.describe");
        }
    }
}

#[test]
fn transition_description_explains_noop_and_uncertain_write_recovery() {
    let output = invoke(&["tools", "describe", "jira.issue.transition"]);
    let value = json_output(&output);
    let data = &value["data"];
    assert_eq!(data["semantics"]["default_mode"], "preview");
    assert_eq!(data["semantics"]["atomic_compare_and_swap"], false);
    assert_eq!(data["semantics"]["noop"]["post_attempted"], false);
    assert_eq!(data["semantics"]["noop"]["verified"], true);
    assert_eq!(data["semantics"]["noop"]["requires_expected_status_match"], false);
    assert_eq!(data["semantics"]["execute"]["maximum_posts"], 1);
    assert_eq!(data["semantics"]["execute"]["verification_gets_after_post"], 1);
    assert_eq!(data["semantics"]["execute"]["automatic_retry"], false);
    let example = &data["examples"][1];
    assert_eq!(example["exit_code"], 4);
    assert_eq!(example["output"]["data"]["verified"], false);
    assert_eq!(example["output"]["data"]["post_error"], "timeout");
    assert_eq!(example["output"]["data"]["after"]["id"], "30");
}

#[test]
fn renamed_help_and_version_identify_atl_as_unofficial() {
    let output = invoke(&["--help"]);
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("Unofficial"));
    assert!(help.contains("Usage: atl "));
    let output = invoke(&["--version"]);
    assert!(String::from_utf8(output.stdout).unwrap().starts_with("atl "));
    let output = invoke(&["tools", "describe", "--help"]);
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("OPERATION"));
}

#[test]
fn offline_descriptions_ignore_invalid_credentials_and_site() {
    let output = Command::new(env!("CARGO_BIN_EXE_atl"))
        .args(["tools", "describe", "jira.issue.get"])
        .env_clear().env("ATLASSIAN_SITE", "http://invalid-private-marker")
        .env("ATLASSIAN_EMAIL", "").env("ATLASSIAN_API_TOKEN", "synthetic-private-token")
        .stdin(Stdio::null()).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let value = json_output(&output);
    assert_eq!(value["data"]["name"], "jira.issue.get");
    let rendered = String::from_utf8_lossy(&output.stdout);
    assert!(!rendered.contains("invalid-private-marker"));
    assert!(!rendered.contains("synthetic-private-token"));
}

#[test]
fn human_is_global_and_explicit_even_when_stdout_is_piped() {
    for args in [
        vec!["--human", "tools", "list"],
        vec!["tools", "--human", "list"],
        vec!["tools", "list", "--human"],
    ] {
        let output = invoke(&args);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(serde_json::from_str::<Value>(&text).is_err());
        for name in ["jira.issue.get", "jira.issue.transitions", "jira.issue.transition"] {
            assert!(text.contains(name));
        }
        assert!(text.contains("atl --human tools describe"));
    }
    let value = json_output(&invoke(&["tools", "list"]));
    assert_eq!(value["command"], "tools.list");
}

#[test]
fn human_errors_preserve_exit_codes_without_echoing_arguments() {
    for args in [
        vec!["--human", "private-command-marker"],
        vec!["private-command-marker", "--human"],
        vec!["jira", "issue", "get", "--human"],
        vec!["--human", "tools", "describe", "private-command-marker"],
        vec!["--human", "jira", "issue", "get", "TEST-1"],
        vec!["--human", "auth", "login"],
    ] {
        let json_args: Vec<_> = args.iter().copied().filter(|arg| *arg != "--human").collect();
        let expected = invoke(&json_args);
        let expected = json_output(&expected);
        let output = invoke(&args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains(expected["error"]["code"].as_str().unwrap()));
        assert!(text.contains(expected["error"]["message"].as_str().unwrap()));
        assert!(!text.contains("private-command-marker"));
        assert!(text.starts_with("Error ["));
    }
}

#[test]
fn literal_human_values_do_not_enable_human_output() {
    for args in [
        vec!["tools", "describe", "--", "--human"],
        vec!["tools", "describe", "--", "--human", "extra"],
        vec!["--site=--human", "private-command-marker"],
    ] {
        let output = invoke(&args);
        assert_eq!(output.status.code(), Some(2));
        let value = json_output(&output);
        assert_eq!(value["error"]["code"], "invalid_arguments");
    }
}

#[test]
fn human_discovery_and_help_explain_the_default_machine_contract() {
    let output = invoke(&["tools", "describe", "jira.issue.transition", "--human"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    for expected in ["jira.issue.transition", "--execute", "write_not_verified", "maximum_posts: 1", "--human"] {
        assert!(text.contains(expected), "missing {expected}");
    }
    for args in [vec!["--help"], vec!["jira", "issue", "get", "--help"], vec!["auth", "login", "--help"]] {
        let output = invoke(&args);
        assert!(output.status.success());
        assert!(String::from_utf8(output.stdout).unwrap().contains("--human"));
    }
    let output = invoke(&["--human", "--version"]);
    assert!(output.status.success());
    assert!(String::from_utf8(output.stdout).unwrap().starts_with("atl "));
}
