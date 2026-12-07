use std::{fs, path::Path, process::{Command, Output, Stdio}};

use serde_json::Value;

const SKILL: &str = include_str!("../skills/atl/SKILL.md");
const TARGETS: [(&str, &str, &str); 6] = [
    ("--claude-code", "claude-code", ".claude/skills/atl/SKILL.md"),
    ("--codex", "codex", ".agents/skills/atl/SKILL.md"),
    ("--antigravity", "antigravity", ".gemini/config/skills/atl/SKILL.md"),
    ("--omp", "omp", ".omp/agent/skills/atl/SKILL.md"),
    ("--pi", "pi", ".pi/agent/skills/atl/SKILL.md"),
    ("--opencode", "opencode", ".config/opencode/skills/atl/SKILL.md"),
];

fn command(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_atl"));
    command.args(args).env_clear().env("HOME", home).env("USERPROFILE", home)
        .env("ATL_CONFIG_DIR", home.join("invalid-credentials"))
        .env("ATLASSIAN_SITE", "invalid-private-site-marker")
        .env("ATLASSIAN_API_TOKEN", "synthetic-private-token")
        .stdin(Stdio::null());
    command
}

fn invoke(home: &Path, args: &[&str]) -> Output {
    command(home, args).output().unwrap()
}

fn json(output: &Output) -> Value {
    assert!(output.stderr.is_empty(), "unexpected stderr: {}", String::from_utf8_lossy(&output.stderr));
    let text = std::str::from_utf8(&output.stdout).unwrap();
    assert_eq!(text.lines().count(), 1, "expected one JSON object: {text}");
    assert!(text.ends_with('\n'));
    let value: Value = serde_json::from_str(text).unwrap();
    assert_eq!(value["command"], "skills.install");
    assert!(!text.contains("synthetic-private-token"));
    assert!(!text.contains("invalid-private-site-marker"));
    value
}

fn put(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[test]
fn all_six_agent_flags_install_the_bundled_skill_offline_and_repeat_without_changes() {
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join("invalid-credentials"), "not a credentials directory").unwrap();
    let mut args = vec!["skills", "install"];
    args.extend(TARGETS.iter().map(|target| target.0));
    let output = invoke(home.path(), &args);
    assert!(output.status.success());
    let value = json(&output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["scope"], "user");
    assert_eq!(value["data"]["cancelled"], false);
    let installations = value["data"]["installations"].as_array().unwrap();
    assert_eq!(installations.len(), TARGETS.len());
    for (_, agent, relative) in TARGETS {
        let path = home.path().join(relative);
        assert_eq!(fs::read_to_string(&path).unwrap(), SKILL);
        let observed = installations.iter().find(|item| item["agent"] == agent).unwrap();
        assert_eq!(observed["path"], path.to_str().unwrap());
        assert_eq!(observed["status"], "installed");
    }
    let output = invoke(home.path(), &args);
    assert!(output.status.success());
    for item in json(&output)["data"]["installations"].as_array().unwrap() {
        assert_eq!(item["status"], "unchanged");
    }
}

#[test]
fn selecting_two_agents_does_not_install_unselected_targets() {
    let home = tempfile::tempdir().unwrap();
    let output = invoke(home.path(), &["skills", "install", "--codex", "--claude-code"]);
    assert!(output.status.success());
    let value = json(&output);
    assert_eq!(value["data"]["installations"].as_array().unwrap().len(), 2);
    for (flag, _, relative) in TARGETS {
        assert_eq!(home.path().join(relative).exists(), matches!(flag, "--codex" | "--claude-code"));
    }
}

#[test]
fn all_and_agy_alias_work_noninteractively() {
    for args in [vec!["skills", "install", "--all"], vec!["skills", "install", "--agy"]] {
        let home = tempfile::tempdir().unwrap();
        let output = invoke(home.path(), &args);
        assert!(output.status.success());
        let value = json(&output);
        let installations = value["data"]["installations"].as_array().unwrap();
        assert_eq!(installations.len(), if args.contains(&"--all") { 6 } else { 1 });
        assert_eq!(fs::read_to_string(home.path().join(TARGETS[2].2)).unwrap(), SKILL);
    }
}

#[test]
fn conflicts_preflight_every_target_and_force_replaces_only_the_entry_file() {
    let home = tempfile::tempdir().unwrap();
    let codex = home.path().join(TARGETS[1].2);
    put(&codex, "user-authored skill");
    let reference = codex.parent().unwrap().join("notes.md");
    fs::write(&reference, "keep this supporting file").unwrap();
    let args = ["skills", "install", "--claude-code", "--codex"];
    let output = invoke(home.path(), &args);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(json(&output)["ok"], false);
    assert!(!home.path().join(".claude").exists(), "preflight must happen before any target is installed");
    assert_eq!(fs::read_to_string(&codex).unwrap(), "user-authored skill");

    let output = invoke(home.path(), &["skills", "install", "--claude-code", "--codex", "--force"]);
    assert!(output.status.success());
    let value = json(&output);
    let installations = value["data"]["installations"].as_array().unwrap();
    assert_eq!(installations.iter().find(|item| item["agent"] == "codex").unwrap()["status"], "updated");
    assert_eq!(fs::read_to_string(&codex).unwrap(), SKILL);
    assert_eq!(fs::read_to_string(reference).unwrap(), "keep this supporting file");
}

#[test]
fn no_flags_without_a_terminal_fails_without_creating_agent_directories() {
    for args in [vec!["skills", "install"], vec!["skills", "install", "--force"]] {
        let home = tempfile::tempdir().unwrap();
        let output = invoke(home.path(), &args);
        assert_eq!(output.status.code(), Some(2));
        let value = json(&output);
        assert_eq!(value["error"]["code"], "invalid_arguments");
        assert!(value["error"]["message"].as_str().unwrap().contains("--claude-code"));
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
    }
}

#[test]
fn explicit_configuration_roots_are_respected_without_reading_agent_settings() {
    let home = tempfile::tempdir().unwrap();
    let claude = home.path().join("custom-claude");
    let pi = home.path().join("custom-pi");
    let xdg = home.path().join("custom-config");
    let output = command(home.path(), &["skills", "install", "--claude-code", "--pi", "--opencode"])
        .env("CLAUDE_CONFIG_DIR", &claude).env("PI_CODING_AGENT_DIR", &pi)
        .env("XDG_CONFIG_HOME", &xdg).output().unwrap();
    assert!(output.status.success());
    assert_eq!(json(&output)["ok"], true);
    for path in [claude.join("skills/atl/SKILL.md"), pi.join("skills/atl/SKILL.md"), xdg.join("opencode/skills/atl/SKILL.md")] {
        assert_eq!(fs::read_to_string(path).unwrap(), SKILL);
    }
    for relative in [TARGETS[0].2, TARGETS[4].2, TARGETS[5].2] {
        assert!(!home.path().join(relative).exists());
    }
}

#[test]
fn invalid_selected_roots_fail_before_writes_and_unselected_overrides_are_ignored() {
    for (flag, variable) in [("--claude-code", "CLAUDE_CONFIG_DIR"), ("--pi", "PI_CODING_AGENT_DIR"), ("--opencode", "XDG_CONFIG_HOME")] {
        for invalid in ["", "relative-private-path-marker", "/tmp/private-path-marker\n"] {
            let home = tempfile::tempdir().unwrap();
            let output = command(home.path(), &["skills", "install", "--codex", flag])
                .env(variable, invalid).output().unwrap();
            assert_eq!(output.status.code(), Some(2));
            let value = json(&output);
            assert_eq!(value["ok"], false);
            assert!(!String::from_utf8_lossy(&output.stdout).contains("private-path-marker"));
            assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
        }
    }
    let home = tempfile::tempdir().unwrap();
    let output = command(home.path(), &["skills", "install", "--codex"])
        .env("CLAUDE_CONFIG_DIR", "relative").env("PI_CODING_AGENT_DIR", "relative")
        .env("XDG_CONFIG_HOME", "relative").output().unwrap();
    assert!(output.status.success());
    assert_eq!(json(&output)["ok"], true);
}

#[test]
fn nonregular_targets_are_never_replaced_even_with_force() {
    for relative in [".claude", ".claude/skills", ".claude/skills/atl"] {
        let home = tempfile::tempdir().unwrap();
        put(&home.path().join(relative), "keep this file");
        let output = invoke(home.path(), &["skills", "install", "--claude-code", "--force"]);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(json(&output)["ok"], false);
        assert_eq!(fs::read_to_string(home.path().join(relative)).unwrap(), "keep this file");
    }
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(TARGETS[0].2);
    fs::create_dir_all(&path).unwrap();
    let output = invoke(home.path(), &["skills", "install", "--claude-code", "--force"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(json(&output)["ok"], false);
    assert!(path.is_dir());
}

#[cfg(unix)]
#[test]
fn symlinked_targets_and_dangling_links_fail_closed_even_with_force() {
    use std::os::unix::fs::symlink;
    for relative in [".claude/skills", ".claude/skills/atl", ".claude/skills/atl/SKILL.md"] {
        for dangling in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            let destination = if relative.ends_with("SKILL.md") { outside.path().join("user-skill.md") } else { outside.path().join("user-skills") };
            if !dangling {
                if relative.ends_with("SKILL.md") { fs::write(&destination, "do not overwrite").unwrap(); }
                else { fs::create_dir(&destination).unwrap(); }
            }
            let link = home.path().join(relative);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(&destination, &link).unwrap();
            let output = invoke(home.path(), &["skills", "install", "--claude-code", "--codex", "--force"]);
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(json(&output)["ok"], false);
            assert!(fs::symlink_metadata(link).unwrap().file_type().is_symlink());
            assert!(!home.path().join(".agents").exists());
            if !dangling && relative.ends_with("SKILL.md") {
                assert_eq!(fs::read_to_string(destination).unwrap(), "do not overwrite");
            } else if !dangling {
                assert_eq!(fs::read_dir(destination).unwrap().count(), 0);
            } else {
                assert!(!destination.exists());
            }
        }
    }
}

#[test]
fn human_output_is_explicit_and_global_for_skill_installation() {
    for args in [vec!["--human", "skills", "install", "--codex"], vec!["skills", "install", "--codex", "--human"]] {
        let home = tempfile::tempdir().unwrap();
        let output = invoke(home.path(), &args);
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(serde_json::from_str::<Value>(&text).is_err());
        assert!(text.contains("codex"));
        assert!(text.contains("installed"));
        assert_eq!(fs::read_to_string(home.path().join(TARGETS[1].2)).unwrap(), SKILL);
    }
}

#[test]
fn skill_help_is_offline_and_execution_flags_are_not_accepted() {
    let home = tempfile::tempdir().unwrap();
    let output = invoke(home.path(), &["skills", "install", "--help"]);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let help = String::from_utf8(output.stdout).unwrap();
    for flag in TARGETS.iter().map(|target| target.0).chain(["--agy", "--all", "--force"]) {
        assert!(help.contains(flag), "help missing {flag}: {help}");
    }
    let output = invoke(home.path(), &["skills", "install", "--codex", "--execute"]);
    assert_eq!(output.status.code(), Some(2));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["error"]["code"], "invalid_arguments");
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}
