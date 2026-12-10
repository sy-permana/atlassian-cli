use serde_json::Value;
use std::{fs, path::Path, process::{Command, Output, Stdio}};

struct Fixture {
    root: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self { Self { root: tempfile::tempdir().unwrap() } }
    fn directory(&self) -> std::path::PathBuf { self.root.path().join("atl") }
    fn file(&self) -> std::path::PathBuf { self.directory().join("credentials.env") }
    fn jira_file(&self) -> std::path::PathBuf { self.directory().join("jira-credentials.env") }
    fn confluence_file(&self) -> std::path::PathBuf { self.directory().join("confluence-credentials.env") }
    fn bitbucket_file(&self) -> std::path::PathBuf { self.directory().join("bitbucket-credentials.env") }
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_atl"));
        command.args(args).env_clear().env("ATL_CONFIG_DIR", self.directory())
            .current_dir(self.root.path()).stdin(Stdio::null());
        command
    }
    fn save(&self) {
        fs::create_dir_all(self.directory()).unwrap();
        fs::write(self.file(), "ATLASSIAN_SITE=https://example.atlassian.net\nATLASSIAN_EMAIL=robot@example.com\nATLASSIAN_API_TOKEN=synthetic-private-token\n").unwrap();
        private(&self.directory(), true);
        private(&self.file(), false);
    }
    fn save_jira(&self) {
        fs::create_dir_all(self.directory()).unwrap();
        fs::write(self.jira_file(), "JIRA_SITE=https://jira.atlassian.net\nJIRA_EMAIL=jira@example.com\nJIRA_API_TOKEN=jira-private-token\n").unwrap();
        private(&self.directory(), true);
        private(&self.jira_file(), false);
    }
    fn save_confluence(&self) {
        fs::create_dir_all(self.directory()).unwrap();
        fs::write(self.confluence_file(), "CONFLUENCE_SITE=https://confluence.atlassian.net\nCONFLUENCE_EMAIL=confluence@example.com\nCONFLUENCE_API_TOKEN=confluence-private-token\n").unwrap();
        private(&self.directory(), true);
        private(&self.confluence_file(), false);
    }
    fn save_bitbucket(&self) {
        fs::create_dir_all(self.directory()).unwrap();
        fs::write(self.bitbucket_file(), "BITBUCKET_EMAIL=bitbucket@example.com\nBITBUCKET_API_TOKEN=bitbucket-private-token\n").unwrap();
        private(&self.directory(), true);
        private(&self.bitbucket_file(), false);
    }
}
fn private(path: &Path, directory: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 })).unwrap();
    }
    #[cfg(not(unix))]
    let _ = (path, directory);
}
fn json(output: Output, exit: i32) -> Value {
    assert_eq!(output.status.code(), Some(exit));
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.ends_with('\n'));
    assert_eq!(text.lines().count(), 1);
    for secret in [
        "synthetic-private-token", "environment-private-token", "cwd-private-token",
        "jira-private-token", "confluence-private-token",
        "bitbucket-private-token", "bitbucket-environment-token",
    ] {
        assert!(!text.contains(secret));
    }
    serde_json::from_str(&text).unwrap()
}

#[test]
fn saved_configuration_is_available_outside_repo_and_status_never_exposes_token() {
    let fixture = Fixture::new();
    fixture.save();
    fs::write(fixture.root.path().join(".env"), "ATLASSIAN_SITE=https://cwd.atlassian.net\nATLASSIAN_API_TOKEN=cwd-private-token\n").unwrap();
    let value = json(fixture.command(&["auth", "status"]).output().unwrap(), 0);
    assert_eq!(value["command"], "auth.status");
    assert_eq!(value["data"]["site"], "https://example.atlassian.net/");
    assert_eq!(value["data"]["email"], "robot@example.com");
    assert_eq!(value["data"]["token_source"], "saved");
    assert_eq!(value["data"]["credentials_file"], fixture.file().to_str().unwrap());
    assert_eq!(value["data"]["remote_verified"], false);
    assert!(value["data"].get("token").is_none());
}

#[test]
fn environment_and_flags_override_saved_settings_without_shell_setup() {
    let fixture = Fixture::new();
    fixture.save();
    let mut command = fixture.command(&["auth", "status", "--site", "https://flag.atlassian.net", "--email", "flag@example.com"]);
    command.env("ATLASSIAN_SITE", "https://env.atlassian.net")
        .env("ATLASSIAN_EMAIL", "env@example.com").env("ATLASSIAN_API_TOKEN", "environment-private-token");
    let value = json(command.output().unwrap(), 0);
    assert_eq!(value["data"]["site"], "https://flag.atlassian.net/");
    assert_eq!(value["data"]["email"], "flag@example.com");
    assert_eq!(value["data"]["token_source"], "environment");
    assert!(value["data"]["token_storage"].is_null());
    let value = json(fixture.command(&["auth", "status"]).env("ATLASSIAN_EMAIL", "temporary@example.com").output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "temporary@example.com");
    assert_eq!(value["data"]["token_source"], "saved");
    for variable in ["ATLASSIAN_SITE", "ATLASSIAN_EMAIL", "ATLASSIAN_API_TOKEN"] {
        let value = json(fixture.command(&["auth", "status"]).env(variable, "").output().unwrap(), 2);
        assert_eq!(value["error"]["code"], "configuration");
    }
}

#[test]
fn cwd_dotenv_is_never_loaded_and_missing_configuration_points_to_login() {
    let fixture = Fixture::new();
    fs::write(fixture.root.path().join(".env"), "ATLASSIAN_SITE=https://cwd.atlassian.net\nATLASSIAN_EMAIL=robot@example.com\nATLASSIAN_API_TOKEN=cwd-private-token\n").unwrap();
    for args in [vec!["auth", "status"], vec!["jira", "issue", "get", "TEST-1"]] {
        let value = json(fixture.command(&args).output().unwrap(), 2);
        assert_eq!(value["error"]["code"], "configuration");
        assert!(value["error"]["message"].as_str().unwrap().contains("atl auth login"));
        assert!(!fixture.directory().exists());
    }
}

#[test]
fn login_requires_a_terminal_and_does_not_overwrite_on_failure() {
    let fixture = Fixture::new();
    fixture.save();
    let before = fs::read(fixture.file()).unwrap();
    let value = json(fixture.command(&["auth", "login", "--site", "https://example.atlassian.net", "--email", "robot@example.com"]).output().unwrap(), 2);
    assert_eq!(value["command"], "auth.login");
    assert_eq!(value["error"]["code"], "configuration");
    assert!(value["error"]["message"].as_str().unwrap().contains("terminal"));
    assert_eq!(fs::read(fixture.file()).unwrap(), before);
    let value = json(fixture.command(&["auth", "login", "--token", "synthetic-private-token"]).output().unwrap(), 2);
    assert_eq!(value["error"]["code"], "invalid_arguments");
}

#[test]
fn offline_discovery_ignores_broken_saved_configuration() {
    let fixture = Fixture::new();
    fixture.save();
    fs::write(fixture.file(), "invalid-private-token").unwrap();
    let value = json(fixture.command(&["auth", "status"]).output().unwrap(), 2);
    assert_eq!(value["error"]["code"], "configuration");
    for args in [vec!["tools", "list"], vec!["tools", "describe", "jira.issue.get"]] {
        let value = json(fixture.command(&args).output().unwrap(), 0);
        assert_eq!(value["ok"], true);
    }
}

#[cfg(unix)]
#[test]
fn default_user_configuration_directory_works_without_any_atl_environment() {
    let root = tempfile::tempdir().unwrap();
    #[cfg(target_os = "macos")]
    let directory = root.path().join("Library/Application Support/atl");
    #[cfg(not(target_os = "macos"))]
    let directory = root.path().join(".config/atl");
    fs::create_dir_all(&directory).unwrap();
    private(&directory, true);
    let path = directory.join("credentials.env");
    fs::write(&path, "ATLASSIAN_SITE=https://example.atlassian.net\nATLASSIAN_EMAIL=robot@example.com\nATLASSIAN_API_TOKEN=synthetic-private-token\n").unwrap();
    private(&path, false);
    let output = Command::new(env!("CARGO_BIN_EXE_atl")).args(["auth", "status"])
        .env_clear().env("HOME", root.path()).stdin(Stdio::null()).output().unwrap();
    let value = json(output, 0);
    assert_eq!(value["data"]["credentials_file"], path.to_str().unwrap());
    assert_eq!(value["data"]["token_source"], "saved");
}

#[cfg(unix)]
#[test]
fn invalid_directory_paths_fail_safely_without_echoing_values() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let fixture = Fixture::new();
    for directory in [
        OsString::from("relative-private-marker"),
        OsString::from_vec(b"/private-marker/\xff".to_vec()),
        OsString::from(""),
    ] {
        let value = json(fixture.command(&["auth", "status"]).env("ATL_CONFIG_DIR", directory).output().unwrap(), 2);
        assert_eq!(value["error"]["code"], "configuration");
        assert!(!value.to_string().contains("private-marker"));
    }
}

#[test]
fn human_status_shows_credential_source_without_token_or_remote_success_claim() {
    let fixture = Fixture::new();
    fixture.save();
    for args in [vec!["--human", "auth", "status"], vec!["auth", "status", "--human"]] {
        let output = fixture.command(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        for expected in ["https://example.atlassian.net/", "robot@example.com", "saved credentials", "Remote access: not checked"] {
            assert!(text.contains(expected), "missing {expected}");
        }
        assert!(!text.contains("synthetic-private-token"));
    }
    let output = fixture.command(&["--human", "auth", "status"])
        .env("ATLASSIAN_API_TOKEN", "environment-private-token").output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("environment (overrides the saved token)"));
    assert!(!text.contains("environment-private-token"));
}

#[test]
fn product_credentials_coexist_with_distinct_status_contracts() {
    let fixture = Fixture::new();
    fixture.save();
    fixture.save_bitbucket();
    let jira = json(fixture.command(&["auth", "status"]).output().unwrap(), 0);
    assert_eq!(jira["command"], "auth.status");
    assert_eq!(jira["data"], serde_json::json!({
        "site": "https://example.atlassian.net/",
        "email": "robot@example.com",
        "token_source": "saved",
        "token_storage": "file",
        "credentials_file": fixture.file().to_str().unwrap(),
        "remote_verified": false,
    }));
    let bitbucket = json(fixture.command(&["auth", "status", "--bitbucket"]).output().unwrap(), 0);
    assert_eq!(bitbucket["command"], "auth.status");
    assert_eq!(bitbucket["data"], serde_json::json!({
        "product": "bitbucket",
        "email": "bitbucket@example.com",
        "token_source": "saved",
        "token_storage": "file",
        "credentials_file": fixture.bitbucket_file().to_str().unwrap(),
        "remote_verified": false,
    }));
}

#[test]
fn bitbucket_status_needs_no_site_and_ignores_atlassian_overrides() {
    let fixture = Fixture::new();
    fixture.save_bitbucket();
    let value = json(fixture.command(&["auth", "status", "--bitbucket", "--site", "not-a-site"])
        .env("ATLASSIAN_SITE", "")
        .env("ATLASSIAN_EMAIL", "")
        .env("ATLASSIAN_API_TOKEN", "")
        .output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "bitbucket@example.com");
    assert_eq!(value["data"]["token_source"], "saved");
    assert!(value["data"].get("site").is_none());
    assert!(!fixture.file().exists());
}

#[test]
fn bitbucket_email_and_token_precedence_are_independent() {
    let fixture = Fixture::new();
    fixture.save();
    fixture.save_bitbucket();
    let value = json(fixture.command(&["auth", "status", "--bitbucket", "--email", "flag@example.com"])
        .env("BITBUCKET_EMAIL", "environment@example.com")
        .env("BITBUCKET_API_TOKEN", "bitbucket-environment-token")
        .env("ATLASSIAN_EMAIL", "other@example.com")
        .env("ATLASSIAN_API_TOKEN", "environment-private-token")
        .output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "flag@example.com");
    assert_eq!(value["data"]["token_source"], "environment");
    let value = json(fixture.command(&["auth", "status", "--bitbucket"])
        .env("BITBUCKET_EMAIL", "environment@example.com")
        .output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "environment@example.com");
    assert_eq!(value["data"]["token_source"], "saved");
    let value = json(fixture.command(&["auth", "status", "--bitbucket"])
        .env("BITBUCKET_API_TOKEN", "bitbucket-environment-token")
        .output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "bitbucket@example.com");
    assert_eq!(value["data"]["token_source"], "environment");
    let value = json(fixture.command(&["auth", "status"])
        .env("BITBUCKET_EMAIL", "")
        .env("BITBUCKET_API_TOKEN", "")
        .output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "robot@example.com");
    assert_eq!(value["data"]["token_source"], "saved");
}

#[test]
fn invalid_explicit_bitbucket_overrides_do_not_fall_back_to_saved_credentials() {
    let fixture = Fixture::new();
    fixture.save();
    fixture.save_bitbucket();
    for variable in ["BITBUCKET_EMAIL", "BITBUCKET_API_TOKEN"] {
        for invalid in ["", "   "] {
            let value = json(fixture.command(&["auth", "status", "--bitbucket"])
                .env(variable, invalid).output().unwrap(), 2);
            assert_eq!(value["command"], "auth.status");
            assert_eq!(value["error"]["code"], "configuration");
        }
    }
    let value = json(fixture.command(&["auth", "status", "--bitbucket", "--email", ""])
        .env("BITBUCKET_EMAIL", "valid@example.com").output().unwrap(), 2);
    assert_eq!(value["error"]["code"], "configuration");
}

#[test]
fn each_product_ignores_the_other_products_missing_or_malformed_file() {
    let fixture = Fixture::new();
    fixture.save();
    let value = json(fixture.command(&["auth", "status"]).output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "robot@example.com");
    fs::write(fixture.bitbucket_file(), "bitbucket-private-token").unwrap();
    private(&fixture.bitbucket_file(), false);
    let value = json(fixture.command(&["auth", "status"]).output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "robot@example.com");

    let fixture = Fixture::new();
    fixture.save_bitbucket();
    let value = json(fixture.command(&["auth", "status", "--bitbucket"]).output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "bitbucket@example.com");
    fs::write(fixture.file(), "synthetic-private-token").unwrap();
    private(&fixture.file(), false);
    let value = json(fixture.command(&["auth", "status", "--bitbucket"]).output().unwrap(), 0);
    assert_eq!(value["data"]["email"], "bitbucket@example.com");
}

#[test]
fn bitbucket_pr_get_rejects_missing_product_credentials_before_network_access() {
    let fixture = Fixture::new();
    for supplied in [None, Some(("BITBUCKET_EMAIL", "bitbucket@example.com")), Some(("BITBUCKET_API_TOKEN", "bitbucket-private-token"))] {
        let mut command = fixture.command(&["bitbucket", "pr", "get", "workspace", "repository", "42"]);
        // Prevent external traffic even if credential validation regresses.
        for proxy in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            command.env(proxy, "http://127.0.0.1:1");
        }
        if let Some((name, value)) = supplied {
            command.env(name, value);
        }
        let value = json(command.output().unwrap(), 2);
        assert_eq!(value["command"], "bitbucket.pr.get");
        assert_eq!(value["error"]["code"], "configuration");
        assert!(value["error"]["message"].as_str().unwrap().contains("atl auth login --bitbucket"));
        assert!(!fixture.bitbucket_file().exists());
    }
}

#[test]
fn bitbucket_login_with_closed_stdin_preserves_both_products_credentials() {
    let fixture = Fixture::new();
    fixture.save();
    fixture.save_bitbucket();
    let jira_before = fs::read(fixture.file()).unwrap();
    let bitbucket_before = fs::read(fixture.bitbucket_file()).unwrap();
    let value = json(fixture.command(&["auth", "login", "--bitbucket", "--email", "replacement@example.com"])
        .output().unwrap(), 2);
    assert_eq!(value["command"], "auth.login");
    assert_eq!(value["error"]["code"], "configuration");
    assert!(value["error"]["message"].as_str().unwrap().contains("terminal"));
    assert_eq!(fs::read(fixture.file()).unwrap(), jira_before);
    assert_eq!(fs::read(fixture.bitbucket_file()).unwrap(), bitbucket_before);
}

#[test]
fn human_bitbucket_status_identifies_product_without_site_or_secrets() {
    let fixture = Fixture::new();
    fixture.save();
    fixture.save_bitbucket();
    for args in [vec!["--human", "auth", "status", "--bitbucket"], vec!["auth", "status", "--bitbucket", "--human"]] {
        let output = fixture.command(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        for expected in ["Bitbucket", "bitbucket@example.com", "bitbucket-credentials.env", "saved credentials", "Remote access: not checked"] {
            assert!(text.contains(expected), "missing {expected}");
        }
        for unexpected in ["Site:", "example.atlassian.net", "robot@example.com", "synthetic-private-token", "bitbucket-private-token"] {
            assert!(!text.contains(unexpected), "unexpected {unexpected}");
        }
    }
    let output = fixture.command(&["auth", "status", "--bitbucket", "--human"])
        .env("BITBUCKET_API_TOKEN", "bitbucket-environment-token").output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("environment (overrides the saved token)"));
    assert!(!text.contains("bitbucket-environment-token"));
    assert!(!text.contains("Site:"));
}

#[test]
fn all_products_coexist_and_isolate_credentials() {
    let fixture = Fixture::new();
    fixture.save();
    fixture.save_jira();
    fixture.save_confluence();
    fixture.save_bitbucket();

    let jira = json(fixture.command(&["auth", "status", "--jira"]).output().unwrap(), 0);
    assert_eq!(jira["data"], serde_json::json!({
        "product": "jira",
        "site": "https://jira.atlassian.net/",
        "email": "jira@example.com",
        "token_source": "saved",
        "token_storage": "file",
        "credentials_file": fixture.jira_file().to_str().unwrap(),
        "remote_verified": false,
    }));

    let confluence = json(fixture.command(&["auth", "status", "--confluence"]).output().unwrap(), 0);
    assert_eq!(confluence["data"], serde_json::json!({
        "product": "confluence",
        "site": "https://confluence.atlassian.net/",
        "email": "confluence@example.com",
        "token_source": "saved",
        "token_storage": "file",
        "credentials_file": fixture.confluence_file().to_str().unwrap(),
        "remote_verified": false,
    }));

    let bitbucket = json(fixture.command(&["auth", "status", "--bitbucket"]).output().unwrap(), 0);
    assert_eq!(bitbucket["data"], serde_json::json!({
        "product": "bitbucket",
        "email": "bitbucket@example.com",
        "token_source": "saved",
        "token_storage": "file",
        "credentials_file": fixture.bitbucket_file().to_str().unwrap(),
        "remote_verified": false,
    }));

    let shared = json(fixture.command(&["auth", "status"]).output().unwrap(), 0);
    assert_eq!(shared["data"], serde_json::json!({
        "site": "https://example.atlassian.net/",
        "email": "robot@example.com",
        "token_source": "saved",
        "token_storage": "file",
        "credentials_file": fixture.file().to_str().unwrap(),
        "remote_verified": false,
    }));
}

#[test]
fn all_products_fall_back_to_shared_atlassian_credentials_when_unset() {
    let fixture = Fixture::new();
    fixture.save();

    for (flag, product) in [("--jira", "jira"), ("--confluence", "confluence")] {
        let value = json(fixture.command(&["auth", "status", flag]).output().unwrap(), 0);
        assert_eq!(value["data"]["product"], product);
        assert_eq!(value["data"]["site"], "https://example.atlassian.net/");
        assert_eq!(value["data"]["email"], "robot@example.com");
        assert_eq!(value["data"]["token_source"], "fallback_saved");
        assert_eq!(value["data"]["credentials_file"], fixture.file().to_str().unwrap());

        let env_fallback = json(fixture.command(&["auth", "status", flag])
            .env("ATLASSIAN_API_TOKEN", "environment-private-token").output().unwrap(), 0);
        assert_eq!(env_fallback["data"]["token_source"], "fallback_environment");
    }

    let bb_saved = json(fixture.command(&["auth", "status", "--bitbucket"]).output().unwrap(), 0);
    assert_eq!(bb_saved["data"]["product"], "bitbucket");
    assert_eq!(bb_saved["data"]["email"], "robot@example.com");
    assert_eq!(bb_saved["data"]["token_source"], "fallback_saved");
    assert_eq!(bb_saved["data"]["credentials_file"], fixture.file().to_str().unwrap());
    assert!(bb_saved["data"].get("site").is_none());

    let bb_env = json(fixture.command(&["auth", "status", "--bitbucket"])
        .env("ATLASSIAN_SITE", "not-a-jira-site")
        .env("ATLASSIAN_API_TOKEN", "environment-private-token").output().unwrap(), 0);
    assert_eq!(bb_env["data"]["token_source"], "fallback_environment");
}

#[test]
fn invalid_product_overrides_and_malformed_files_fail_closed_without_fallback() {
    let fixture = Fixture::new();
    fixture.save();

    for (flag, var) in [
        ("--jira", "JIRA_SITE"), ("--jira", "JIRA_EMAIL"), ("--jira", "JIRA_API_TOKEN"),
        ("--confluence", "CONFLUENCE_SITE"), ("--confluence", "CONFLUENCE_EMAIL"), ("--confluence", "CONFLUENCE_API_TOKEN"),
        ("--bitbucket", "BITBUCKET_EMAIL"), ("--bitbucket", "BITBUCKET_API_TOKEN"),
    ] {
        let value = json(fixture.command(&["auth", "status", flag]).env(var, "").output().unwrap(), 2);
        assert_eq!(value["error"]["code"], "configuration");
    }

    fs::write(fixture.confluence_file(), "CONFLUENCE_API_TOKEN=").unwrap();
    private(&fixture.confluence_file(), false);
    let value = json(fixture.command(&["auth", "status", "--confluence"]).output().unwrap(), 2);
    assert_eq!(value["error"]["code"], "configuration");
    assert!(value["error"]["message"].as_str().unwrap().contains("confluence-credentials.env"));
}

#[test]
fn auth_product_flags_are_mutually_exclusive() {
    let fixture = Fixture::new();
    for cmd in ["login", "status"] {
        for pair in [["--jira", "--confluence"], ["--jira", "--bitbucket"], ["--confluence", "--bitbucket"]] {
            let value = json(fixture.command(&["auth", cmd, pair[0], pair[1]]).output().unwrap(), 2);
            assert_eq!(value["error"]["code"], "invalid_arguments");
        }
    }
}

#[test]
fn human_status_renders_confluence_and_fallback_sources() {
    let fixture = Fixture::new();
    fixture.save();
    let output = fixture.command(&["--human", "auth", "status", "--confluence"]).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8(output.stdout).unwrap();
    for expected in ["Product: Confluence", "https://example.atlassian.net/", "robot@example.com", "shared credentials.env (fallback)"] {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
    fixture.save_confluence();
    let output = fixture.command(&["--human", "auth", "status", "--confluence"]).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8(output.stdout).unwrap();
    for expected in ["Product: Confluence", "https://confluence.atlassian.net/", "confluence@example.com", "confluence-credentials.env", "saved credentials"] {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
}

// Real binaries must not touch the user's keychain in tests: with the token
// supplied by the environment, a keychain marker is never read.
#[cfg(target_os = "macos")]
#[test]
fn keychain_marker_is_not_read_when_the_environment_supplies_the_token() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.directory()).unwrap();
    fs::write(fixture.jira_file(), "JIRA_SITE=https://jira.atlassian.net\nJIRA_EMAIL=jira@example.com\nJIRA_API_TOKEN_STORE=keychain\n").unwrap();
    private(&fixture.directory(), true);
    private(&fixture.jira_file(), false);
    let value = json(fixture.command(&["auth", "status", "--jira"]).env("JIRA_API_TOKEN", "jira-private-token").output().unwrap(), 0);
    assert_eq!(value["data"]["site"], "https://jira.atlassian.net/");
    assert_eq!(value["data"]["token_source"], "environment");
    assert!(value["data"]["token_storage"].is_null());
}
