use serde_json::Value;
use std::{fs, path::Path, process::{Command, Output, Stdio}};

struct Fixture {
    root: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self { Self { root: tempfile::tempdir().unwrap() } }
    fn directory(&self) -> std::path::PathBuf { self.root.path().join("atl") }
    fn file(&self) -> std::path::PathBuf { self.directory().join("credentials.env") }
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_atl"));
        command.args(args).env_clear().env("ATL_CONFIG_DIR", self.directory())
            .current_dir(self.root.path()).stdin(Stdio::null());
        command
    }
    fn save(&self) {
        fs::create_dir(self.directory()).unwrap();
        fs::write(self.file(), "ATLASSIAN_SITE=https://example.atlassian.net\nATLASSIAN_EMAIL=robot@example.com\nATLASSIAN_API_TOKEN=synthetic-private-token\n").unwrap();
        private(&self.directory(), true);
        private(&self.file(), false);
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
    for secret in ["synthetic-private-token", "environment-private-token", "cwd-private-token"] {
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
