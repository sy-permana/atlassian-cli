use std::{fs::{self, DirBuilder, Metadata}, io::{self, Write}, path::Path};

use crate::{config::{Account, Config}, output::Failure};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CredentialKind {
    Shared,
    Jira,
    Confluence,
    Bitbucket,
}

impl CredentialKind {
    fn format_error(self) -> Failure {
        let message = match self {
            Self::Shared => "Invalid credentials.env. Use unique literal KEY=value lines for ATLASSIAN_SITE, ATLASSIAN_EMAIL and ATLASSIAN_API_TOKEN, or rerun atl auth login.",
            Self::Jira => "Invalid jira-credentials.env. Use unique literal KEY=value lines for JIRA_SITE, JIRA_EMAIL and JIRA_API_TOKEN, or rerun atl auth login --jira.",
            Self::Confluence => "Invalid confluence-credentials.env. Use unique literal KEY=value lines for CONFLUENCE_SITE, CONFLUENCE_EMAIL and CONFLUENCE_API_TOKEN, or rerun atl auth login --confluence.",
            Self::Bitbucket => "Invalid bitbucket-credentials.env. Use unique literal KEY=value lines for BITBUCKET_EMAIL and BITBUCKET_API_TOKEN, or rerun atl auth login --bitbucket.",
        };
        Failure::new("configuration", message, 2)
    }

    fn keys(self) -> (Option<&'static str>, &'static str, &'static str) {
        match self {
            Self::Shared => (Some("ATLASSIAN_SITE"), "ATLASSIAN_EMAIL", "ATLASSIAN_API_TOKEN"),
            Self::Jira => (Some("JIRA_SITE"), "JIRA_EMAIL", "JIRA_API_TOKEN"),
            Self::Confluence => (Some("CONFLUENCE_SITE"), "CONFLUENCE_EMAIL", "CONFLUENCE_API_TOKEN"),
            Self::Bitbucket => (None, "BITBUCKET_EMAIL", "BITBUCKET_API_TOKEN"),
        }
    }
}

#[derive(Default)]
pub(crate) struct Saved {
    pub site: Option<String>,
    pub email: Option<String>,
    pub token: Option<String>,
}

fn storage_error() -> Failure {
    Failure::new("configuration", "Cannot access private credentials. Use a regular credential file in a private directory; on Unix require directory 0700 and file 0600, with no symlinks. Check ATL_CONFIG_DIR or rerun the appropriate atl auth login command.", 2)
}

fn metadata(path: &Path) -> Result<Option<Metadata>, Failure> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(storage_error()),
    }
}

fn check_private(metadata: &Metadata, directory: bool) -> Result<(), Failure> {
    if metadata.file_type().is_symlink()
        || (directory && !metadata.is_dir()) || (!directory && !metadata.is_file())
    {
        return Err(storage_error());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o7777 != if directory { 0o700 } else { 0o600 } {
            return Err(storage_error());
        }
    }
    Ok(())
}

pub(crate) fn load(path: Option<&Path>) -> Result<Saved, Failure> {
    load_kind(path, CredentialKind::Shared)
}

#[cfg(test)]
pub(crate) fn load_bitbucket(path: Option<&Path>) -> Result<Saved, Failure> {
    load_kind(path, CredentialKind::Bitbucket)
}

pub(crate) fn load_kind(path: Option<&Path>, kind: CredentialKind) -> Result<Saved, Failure> {
    let invalid = || kind.format_error();
    let Some(path) = path else { return Ok(Saved::default()) };
    let directory = path.parent().ok_or_else(storage_error)?;
    let Some(directory_metadata) = metadata(directory)? else { return Ok(Saved::default()) };
    check_private(&directory_metadata, true)?;
    let Some(file_metadata) = metadata(path)? else { return Ok(Saved::default()) };
    check_private(&file_metadata, false)?;
    let contents = fs::read_to_string(path).map_err(|_| storage_error())?;
    let (site_key, email_key, token_key) = kind.keys();
    let mut saved = Saved::default();
    for line in contents.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') { continue; }
        let (key, value) = line.split_once('=').ok_or_else(invalid)?;
        if value.trim().is_empty() || value.chars().any(char::is_control) {
            return Err(invalid());
        }
        let setting = if site_key == Some(key) {
            &mut saved.site
        } else if key == email_key {
            &mut saved.email
        } else if key == token_key {
            &mut saved.token
        } else {
            return Err(invalid());
        };
        if setting.is_some() { return Err(invalid()); }
        *setting = Some(value.to_owned());
    }
    Ok(saved)
}

#[cfg(test)]
pub(crate) fn save(path: &Path, config: &Config) -> Result<(), Failure> {
    save_kind(path, CredentialKind::Shared, config)
}

pub(crate) fn save_kind(path: &Path, kind: CredentialKind, config: &Config) -> Result<(), Failure> {
    let (site_key, email_key, token_key) = kind.keys();
    let site_key = site_key.expect("site key required for Config");
    save_with(path, |file| writeln!(file, "{site_key}={}\n{email_key}={}\n{token_key}={}",
        config.site, config.email, config.token))
}

pub(crate) fn save_bitbucket(path: &Path, account: &Account) -> Result<(), Failure> {
    save_with(path, |file| writeln!(file, "BITBUCKET_EMAIL={}\nBITBUCKET_API_TOKEN={}", account.email, account.token))
}

fn save_with(path: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> Result<(), Failure> {
    let directory = path.parent().ok_or_else(storage_error)?;
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory).map_err(|_| storage_error())?;
    check_private(&fs::symlink_metadata(directory).map_err(|_| storage_error())?, true)?;
    if let Some(existing) = metadata(path)? { check_private(&existing, false)?; }
    // The temporary file starts private, in the same private directory. Persist
    // atomically replaces the old file, so interrupted writes cannot truncate it.
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(|_| storage_error())?;
    write(temporary.as_file_mut()).map_err(|_| storage_error())?;
    temporary.as_file().sync_all().map_err(|_| storage_error())?;
    temporary.persist(path).map_err(|_| storage_error())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Environment;
    fn private_directory() -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        }
        directory
    }


    fn config(token: &str) -> Config {
        Config::from_values("https://example.atlassian.net".into(), "robot@example.com".into(), token.into())
            .unwrap_or_else(|_| panic!("synthetic configuration rejected"))
    }
    fn resolve(env: &Environment) -> Config {
        Config::resolve(None, None, env).unwrap_or_else(|_| panic!("saved configuration rejected"))
    }
    fn failed(result: Result<Config, Failure>) {
        let failure = result.err().expect("invalid credentials accepted");
        assert_eq!(failure.code, "configuration");
        assert_eq!(failure.exit_code, 2);
        assert!(!failure.message.contains("private-marker"));
    }

    #[test]
    fn saved_credentials_round_trip_literal_special_characters_and_rotate() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("atl");
        let path = directory.join("credentials.env");
        let env = Environment { config_dir: Some(directory.clone()), ..Environment::default() };
        for token in ["synthetic-$HOME-${EXPAND}#='\"\\=token", "rotated-synthetic-token"] {
            save(&path, &config(token)).unwrap_or_else(|_| panic!("save failed"));
            let loaded = resolve(&env);
            assert_eq!(loaded.site.as_str(), "https://example.atlassian.net/");
            assert_eq!(loaded.email, "robot@example.com");
            assert_eq!(loaded.token, token);
            assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&directory).unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn precedence_is_per_setting_and_present_invalid_overrides_never_fall_back() {
        let root = private_directory();
        let path = root.path().join("credentials.env");
        save(&path, &config("saved-synthetic-token")).unwrap_or_else(|_| panic!("save failed"));
        let mut env = Environment { config_dir: Some(root.path().into()), ..Environment::default() };
        env.email = Some("override@example.com".into());
        let loaded = resolve(&env);
        assert_eq!(loaded.email, "override@example.com");
        assert_eq!(loaded.token, "saved-synthetic-token");
        env.site = Some("https://env.atlassian.net".into());
        env.token = Some("environment-synthetic-token".into());
        let flags = Config::resolve(Some("https://flag.atlassian.net".into()), Some("flag@example.com".into()), &env)
            .unwrap_or_else(|_| panic!("flags rejected"));
        assert_eq!(flags.site.as_str(), "https://flag.atlassian.net/");
        assert_eq!(flags.email, "flag@example.com");
        assert_eq!(flags.token, "environment-synthetic-token");
        for bad in ["", "   ", "private-marker\nnew-line"] {
            env.token = Some(bad.into());
            failed(Config::resolve(None, None, &env));
        }
        env.token = None;
        env.site = Some("http://private-marker".into());
        failed(Config::resolve(None, None, &env));
        failed(Config::resolve(Some("".into()), None, &env));
    }

    #[test]
    fn malformed_files_fail_closed_but_complete_environment_does_not_read_them() {
        let root = private_directory();
        let path = root.path().join("credentials.env");
        save(&path, &config("synthetic-token")).unwrap_or_else(|_| panic!("save failed"));
        let env = Environment { config_dir: Some(root.path().into()), ..Environment::default() };
        for contents in [
            "private-marker", "UNKNOWN=private-marker", "ATLASSIAN_API_TOKEN=",
            "ATLASSIAN_API_TOKEN=one\nATLASSIAN_API_TOKEN=private-marker",
            "ATLASSIAN_API_TOKEN=private-marker\0", "ATLASSIAN_API_TOKEN=private-marker\rinside",
        ] {
            fs::write(&path, contents).unwrap();
            failed(Config::resolve(None, None, &env));
        }
        fs::write(&path, [0xff, 0xfe]).unwrap();
        failed(Config::resolve(None, None, &env));
        let complete = Environment {
            site: Some("https://override.atlassian.net".into()), email: Some("env@example.com".into()),
            token: Some("env-token".into()), config_dir: env.config_dir, ..Environment::default()
        };
        assert_eq!(resolve(&complete).token, "env-token");
    }

    #[test]
    fn comments_crlf_and_partial_saved_settings_can_combine_with_environment() {
        let root = private_directory();
        let path = root.path().join("credentials.env");
        save(&path, &config("synthetic-token")).unwrap_or_else(|_| panic!("save failed"));
        fs::write(&path, "# local credentials\r\n\r\nATLASSIAN_API_TOKEN=literal$HOME#='value'\r\n").unwrap();
        let env = Environment {
            site: Some("https://example.atlassian.net".into()), email: Some("robot@example.com".into()),
            config_dir: Some(root.path().into()), ..Environment::default()
        };
        assert_eq!(resolve(&env).token, "literal$HOME#='value'");
    }

    #[cfg(unix)]
    #[test]
    fn insecure_or_symlink_storage_is_rejected_without_modifying_the_target() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("atl");
        let path = directory.join("credentials.env");
        let cfg = config("synthetic-token");
        save(&path, &cfg).unwrap_or_else(|_| panic!("save failed"));
        let original = fs::read(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load(Some(&path)).is_err());
        assert!(save(&path, &cfg).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(load(Some(&path)).is_err());
        assert!(save(&path, &cfg).is_err());
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
        let outside = root.path().join("outside.env");
        fs::rename(&path, &outside).unwrap();
        symlink(&outside, &path).unwrap();
        assert!(load(Some(&path)).is_err());
        assert!(save(&path, &cfg).is_err());
        assert_eq!(fs::read(&outside).unwrap(), original);
        let linked = root.path().join("linked");
        symlink(&directory, &linked).unwrap();
        assert!(load(Some(&linked.join("credentials.env"))).is_err());
        assert!(save(&linked.join("credentials.env"), &cfg).is_err());
        assert_eq!(fs::read(&outside).unwrap(), original);
    }

    #[test]
    fn missing_files_and_relative_directory_fail_without_creating_storage() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("missing");
        let env = Environment { config_dir: Some(directory.clone()), ..Environment::default() };
        failed(Config::resolve(None, None, &env));
        assert!(!directory.exists());
        let relative = Environment { config_dir: Some("relative-private-marker".into()), ..Environment::default() };
        failed(Config::resolve(None, None, &relative));
    }

    #[test]
    fn bitbucket_rotation_preserves_atlassian_credentials_and_literal_tokens() {
        let root = private_directory();
        let jira_path = root.path().join("credentials.env");
        let bitbucket_path = root.path().join("bitbucket-credentials.env");
        save(&jira_path, &config("jira-private-marker")).unwrap_or_else(|_| panic!("Jira save failed"));
        let before = fs::read(&jira_path).unwrap();
        let env = Environment { config_dir: Some(root.path().into()), ..Environment::default() };
        for token in ["literal$HOME#='\"\\=private-marker", "rotated-private-marker"] {
            let account = Account::from_values("bb@example.com".into(), token.into()).unwrap_or_else(|_| panic!("invalid account"));
            save_bitbucket(&bitbucket_path, &account).unwrap_or_else(|_| panic!("Bitbucket save failed"));
            let loaded = Account::resolve(None, &env).unwrap_or_else(|_| panic!("Bitbucket load failed"));
            assert_eq!(loaded.email, "bb@example.com");
            assert_eq!(loaded.token, token);
            assert_eq!(fs::read(&jira_path).unwrap(), before);
        }
        save(&jira_path, &config("rotated-jira-marker")).unwrap_or_else(|_| panic!("Jira rotation failed"));
        assert_eq!(Account::resolve(None, &env).unwrap_or_else(|_| panic!("Bitbucket load failed")).token, "rotated-private-marker");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&bitbucket_path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn bitbucket_files_reject_wrong_keys_duplicates_and_malformed_values() {
        let root = private_directory();
        let path = root.path().join("bitbucket-credentials.env");
        let account = Account::from_values("bb@example.com".into(), "private-marker".into()).unwrap_or_else(|_| panic!("invalid account"));
        save_bitbucket(&path, &account).unwrap_or_else(|_| panic!("save failed"));
        for contents in [
            "private-marker", "ATLASSIAN_API_TOKEN=private-marker", "BITBUCKET_API_TOKEN=",
            "BITBUCKET_API_TOKEN=one\nBITBUCKET_API_TOKEN=private-marker",
            "BITBUCKET_API_TOKEN=private-marker\0", "BITBUCKET_API_TOKEN=private-marker\rinside",
        ] {
            fs::write(&path, contents).unwrap();
            let error = load_bitbucket(Some(&path)).err().expect("invalid file accepted");
            assert_eq!(error.code, "configuration");
            assert!(!error.message.contains("private-marker"));
            assert!(error.message.contains("atl auth login --bitbucket"));
        }
        fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(load_bitbucket(Some(&path)).is_err());
        fs::write(&path, "# Bitbucket\r\n\r\nBITBUCKET_EMAIL=bb@example.com\r\nBITBUCKET_API_TOKEN=literal$HOME#='value'\r\n").unwrap();
        let loaded = load_bitbucket(Some(&path)).unwrap_or_else(|_| panic!("literal file rejected"));
        assert_eq!(loaded.email.as_deref(), Some("bb@example.com"));
        assert_eq!(loaded.token.as_deref(), Some("literal$HOME#='value'"));
    }

    #[cfg(unix)]
    #[test]
    fn bitbucket_storage_rejects_insecure_permissions_and_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = private_directory();
        let directory = root.path().join("atl");
        let path = directory.join("bitbucket-credentials.env");
        let account = Account::from_values("bb@example.com".into(), "private-marker".into()).unwrap_or_else(|_| panic!("invalid account"));
        save_bitbucket(&path, &account).unwrap_or_else(|_| panic!("save failed"));
        let original = fs::read(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_bitbucket(Some(&path)).is_err());
        assert!(save_bitbucket(&path, &account).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(load_bitbucket(Some(&path)).is_err());
        assert!(save_bitbucket(&path, &account).is_err());
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
        let outside = root.path().join("outside.env");
        fs::rename(&path, &outside).unwrap();
        symlink(&outside, &path).unwrap();
        assert!(load_bitbucket(Some(&path)).is_err());
        assert!(save_bitbucket(&path, &account).is_err());
        let linked = root.path().join("linked");
        symlink(&directory, &linked).unwrap();
        assert!(load_bitbucket(Some(&linked.join("bitbucket-credentials.env"))).is_err());
        assert!(save_bitbucket(&linked.join("bitbucket-credentials.env"), &account).is_err());
        assert_eq!(fs::read(&outside).unwrap(), original);
    }
}
