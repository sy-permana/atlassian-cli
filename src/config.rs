use std::{ffi::OsString, path::PathBuf};
use url::Url;

use crate::output::Failure;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Product {
    Jira,
    Confluence,
    Bitbucket,
}

impl Product {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Jira => "jira",
            Self::Confluence => "confluence",
            Self::Bitbucket => "bitbucket",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenSource {
    Environment,
    Saved,
    FallbackEnvironment,
    FallbackSaved,
}

impl TokenSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::Saved => "saved",
            Self::FallbackEnvironment => "fallback_environment",
            Self::FallbackSaved => "fallback_saved",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenStorage {
    File,
    Keychain,
}

impl TokenStorage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Keychain => "keychain",
        }
    }
}

/// Storage of the saved slot that supplied the token; None for environment tokens.
fn token_storage(source: TokenSource, product: &crate::credentials::Saved, shared: &crate::credentials::Saved) -> Option<TokenStorage> {
    match source {
        TokenSource::Saved => product.token_storage,
        TokenSource::FallbackSaved => shared.token_storage,
        TokenSource::Environment | TokenSource::FallbackEnvironment => None,
    }
}

#[derive(Default)]
pub struct Environment {
    pub site: Option<OsString>,
    pub email: Option<OsString>,
    pub token: Option<OsString>,
    pub jira_site: Option<OsString>,
    pub jira_email: Option<OsString>,
    pub jira_token: Option<OsString>,
    pub confluence_site: Option<OsString>,
    pub confluence_email: Option<OsString>,
    pub confluence_token: Option<OsString>,
    pub bitbucket_email: Option<OsString>,
    pub bitbucket_token: Option<OsString>,
    pub config_dir: Option<PathBuf>,
}

impl Environment {
    pub fn capture() -> Self {
        Self {
            site: std::env::var_os("ATLASSIAN_SITE"),
            email: std::env::var_os("ATLASSIAN_EMAIL"),
            token: std::env::var_os("ATLASSIAN_API_TOKEN"),
            jira_site: std::env::var_os("JIRA_SITE"),
            jira_email: std::env::var_os("JIRA_EMAIL"),
            jira_token: std::env::var_os("JIRA_API_TOKEN"),
            confluence_site: std::env::var_os("CONFLUENCE_SITE"),
            confluence_email: std::env::var_os("CONFLUENCE_EMAIL"),
            confluence_token: std::env::var_os("CONFLUENCE_API_TOKEN"),
            bitbucket_email: std::env::var_os("BITBUCKET_EMAIL"),
            bitbucket_token: std::env::var_os("BITBUCKET_API_TOKEN"),
            config_dir: std::env::var_os("ATL_CONFIG_DIR").map(PathBuf::from)
                .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.config_dir().join("atl"))),
        }
    }

    pub(crate) fn credentials_path(&self) -> Result<Option<PathBuf>, Failure> {
        self.credentials_file("credentials.env")
    }

    pub(crate) fn jira_credentials_path(&self) -> Result<Option<PathBuf>, Failure> {
        self.credentials_file("jira-credentials.env")
    }

    pub(crate) fn confluence_credentials_path(&self) -> Result<Option<PathBuf>, Failure> {
        self.credentials_file("confluence-credentials.env")
    }

    pub(crate) fn bitbucket_credentials_path(&self) -> Result<Option<PathBuf>, Failure> {
        self.credentials_file("bitbucket-credentials.env")
    }

    pub(crate) fn product_credentials_path(&self, product: Product) -> Result<Option<PathBuf>, Failure> {
        match product {
            Product::Jira => self.jira_credentials_path(),
            Product::Confluence => self.confluence_credentials_path(),
            Product::Bitbucket => self.bitbucket_credentials_path(),
        }
    }

    fn credentials_file(&self, name: &str) -> Result<Option<PathBuf>, Failure> {
        self.config_dir.as_ref().map(|directory| {
            if !directory.is_absolute() || directory.to_str().is_none() {
                return Err(Failure::new("configuration", "The configuration directory must be an absolute UTF-8 path. Check ATL_CONFIG_DIR.", 2));
            }
            Ok(directory.join(name))
        }).transpose()
    }
}

pub struct Config {
    pub site: Url,
    pub email: String,
    pub token: String,
}

pub struct Account {
    pub email: String,
    pub token: String,
}

pub struct ResolvedAccount {
    pub account: Account,
    pub token_source: TokenSource,
    pub token_storage: Option<TokenStorage>,
    pub credentials_file: Option<PathBuf>,
}

impl Account {
    /// Resolve Bitbucket credentials with fallback to shared ATLASSIAN_* / credentials.env.
    pub fn resolve(email: Option<String>, env: &Environment) -> Result<Self, Failure> {
        Self::resolve_with_source(email, env).map(|resolved| resolved.account)
    }

    pub(crate) fn resolve_with_source(email: Option<String>, env: &Environment) -> Result<ResolvedAccount, Failure> {
        let needs_product = (email.is_none() && env.bitbucket_email.is_none()) || env.bitbucket_token.is_none();
        let product_path = if needs_product { env.bitbucket_credentials_path()? } else { None };
        let product_saved = if needs_product {
            crate::credentials::load_kind(product_path.as_deref(), crate::credentials::CredentialKind::Bitbucket, env.bitbucket_token.is_none())?
        } else {
            crate::credentials::Saved::default()
        };

        let needs_shared_token = env.bitbucket_token.is_none() && product_saved.token.is_none() && env.token.is_none();
        let needs_shared = (email.is_none() && env.bitbucket_email.is_none() && product_saved.email.is_none() && env.email.is_none())
            || needs_shared_token;
        let shared_path = if needs_shared { env.credentials_path()? } else { None };
        let shared_saved = if needs_shared {
            crate::credentials::load_kind(shared_path.as_deref(), crate::credentials::CredentialKind::Shared, needs_shared_token)?
        } else {
            crate::credentials::Saved::default()
        };

        let (resolved_email, _) = setting_with_fallback(
            email,
            &env.bitbucket_email,
            product_saved.email.as_deref(),
            &env.email,
            shared_saved.email.as_deref(),
        ).map_err(|_| bitbucket_configuration())?;
        let (resolved_token, token_source) = setting_with_fallback(
            None,
            &env.bitbucket_token,
            product_saved.token.as_deref(),
            &env.token,
            shared_saved.token.as_deref(),
        ).map_err(|_| bitbucket_configuration())?;

        let account = Self::from_values(resolved_email, resolved_token)?;
        let token_storage = token_storage(token_source, &product_saved, &shared_saved);
        let credentials_file = if token_source == TokenSource::FallbackSaved {
            shared_path
        } else {
            product_path
        };
        Ok(ResolvedAccount { account, token_source, token_storage, credentials_file })
    }

    pub(crate) fn from_values(email: String, token: String) -> Result<Self, Failure> {
        validate_account(&email, &token).map_err(|_| bitbucket_configuration())?;
        Ok(Self { email, token })
    }
}

pub struct ResolvedConfig {
    pub config: Config,
    pub token_source: TokenSource,
    pub token_storage: Option<TokenStorage>,
    pub credentials_file: Option<PathBuf>,
}

fn load_if_needed(needed: bool, path: Option<&PathBuf>, kind: crate::credentials::CredentialKind, read_token: bool) -> Result<crate::credentials::Saved, Failure> {
    if needed {
        crate::credentials::load_kind(path.map(PathBuf::as_path), kind, read_token)
    } else {
        Ok(crate::credentials::Saved::default())
    }
}

fn validate_account(email: &str, token: &str) -> Result<(), Failure> {
    if [email, token].into_iter().any(|value| value.trim().is_empty() || value.chars().any(char::is_control)) {
        return Err(configuration());
    }
    Ok(())
}

impl Config {
    pub fn resolve(
        site: Option<String>,
        email: Option<String>,
        env: &Environment,
    ) -> Result<Self, Failure> {
        Self::resolve_shared(site, email, env).map(|resolved| resolved.config)
    }

    pub(crate) fn resolve_shared(
        site: Option<String>,
        email: Option<String>,
        env: &Environment,
    ) -> Result<ResolvedConfig, Failure> {
        let needs_saved = (site.is_none() && env.site.is_none())
            || (email.is_none() && env.email.is_none()) || env.token.is_none();
        let path = if needs_saved { env.credentials_path()? } else { None };
        let saved = load_if_needed(needs_saved, path.as_ref(), crate::credentials::CredentialKind::Shared, env.token.is_none())?;
        let (resolved_site, _) = setting_with_fallback(site, &env.site, saved.site.as_deref(), &None, None)?;
        let (resolved_email, _) = setting_with_fallback(email, &env.email, saved.email.as_deref(), &None, None)?;
        let (resolved_token, token_source) = setting_with_fallback(None, &env.token, saved.token.as_deref(), &None, None)?;
        let config = Self::from_values(resolved_site, resolved_email, resolved_token)?;
        let token_storage = token_storage(token_source, &saved, &crate::credentials::Saved::default());
        Ok(ResolvedConfig { config, token_source, token_storage, credentials_file: path })
    }

    pub fn resolve_product(
        product: Product,
        site: Option<String>,
        email: Option<String>,
        env: &Environment,
    ) -> Result<ResolvedConfig, Failure> {
        let (prod_site, prod_email, prod_token, kind) = match product {
            Product::Jira => (&env.jira_site, &env.jira_email, &env.jira_token, crate::credentials::CredentialKind::Jira),
            Product::Confluence => (&env.confluence_site, &env.confluence_email, &env.confluence_token, crate::credentials::CredentialKind::Confluence),
            Product::Bitbucket => return Err(bitbucket_configuration()),
        };
        let err = || product_configuration(product);
        let needs_product = (site.is_none() && prod_site.is_none())
            || (email.is_none() && prod_email.is_none())
            || prod_token.is_none();
        let product_path = if needs_product { env.product_credentials_path(product)? } else { None };
        let product_saved = load_if_needed(needs_product, product_path.as_ref(), kind, prod_token.is_none())?;

        let needs_shared_token = prod_token.is_none() && product_saved.token.is_none() && env.token.is_none();
        let needs_shared = (site.is_none() && prod_site.is_none() && product_saved.site.is_none() && env.site.is_none())
            || (email.is_none() && prod_email.is_none() && product_saved.email.is_none() && env.email.is_none())
            || needs_shared_token;
        let shared_path = if needs_shared { env.credentials_path()? } else { None };
        let shared_saved = load_if_needed(needs_shared, shared_path.as_ref(), crate::credentials::CredentialKind::Shared, needs_shared_token)?;

        let (resolved_site, _) = setting_with_fallback(
            site, prod_site, product_saved.site.as_deref(), &env.site, shared_saved.site.as_deref(),
        ).map_err(|_| err())?;
        let (resolved_email, _) = setting_with_fallback(
            email, prod_email, product_saved.email.as_deref(), &env.email, shared_saved.email.as_deref(),
        ).map_err(|_| err())?;
        let (resolved_token, token_source) = setting_with_fallback(
            None, prod_token, product_saved.token.as_deref(), &env.token, shared_saved.token.as_deref(),
        ).map_err(|_| err())?;

        let config = Self::from_values(resolved_site, resolved_email, resolved_token).map_err(|_| err())?;
        let token_storage = token_storage(token_source, &product_saved, &shared_saved);
        let credentials_file = if token_source == TokenSource::FallbackSaved {
            shared_path
        } else {
            product_path
        };
        Ok(ResolvedConfig { config, token_source, token_storage, credentials_file })
    }

    pub(crate) fn from_values(site: String, email: String, token: String) -> Result<Self, Failure> {
        validate_account(&email, &token)?;
        Ok(Self { site: validate_site(&site)?, email, token })
    }
}

fn configuration() -> Failure {
    Failure::new("configuration", "Missing or invalid credentials. Run atl auth login, or supply ATLASSIAN_EMAIL and ATLASSIAN_API_TOKEN. Jira also requires ATLASSIAN_SITE.", 2)
}

fn product_configuration(product: Product) -> Failure {
    match product {
        Product::Jira => Failure::new("configuration", "Missing or invalid Jira credentials. Run atl auth login --jira (or atl auth login for shared fallback), or supply JIRA_SITE/JIRA_EMAIL/JIRA_API_TOKEN or ATLASSIAN_*.", 2),
        Product::Confluence => Failure::new("configuration", "Missing or invalid Confluence credentials. Run atl auth login --confluence (or atl auth login for shared fallback), or supply CONFLUENCE_SITE/CONFLUENCE_EMAIL/CONFLUENCE_API_TOKEN or ATLASSIAN_*.", 2),
        Product::Bitbucket => bitbucket_configuration(),
    }
}

fn bitbucket_configuration() -> Failure {
    Failure::new("configuration", "Missing or invalid Bitbucket credentials. Run atl auth login --bitbucket (or atl auth login for shared fallback), or supply BITBUCKET_EMAIL/BITBUCKET_API_TOKEN or ATLASSIAN_EMAIL/ATLASSIAN_API_TOKEN.", 2)
}

fn setting_with_fallback(
    explicit: Option<String>,
    product_env: &Option<OsString>,
    product_saved: Option<&str>,
    shared_env: &Option<OsString>,
    shared_saved: Option<&str>,
) -> Result<(String, TokenSource), Failure> {
    if let Some(value) = explicit {
        if value.trim().is_empty() { return Err(configuration()); }
        return Ok((value, TokenSource::Environment));
    }
    if let Some(value) = product_env {
        let value = value.to_str().ok_or_else(configuration)?.to_owned();
        if value.trim().is_empty() { return Err(configuration()); }
        return Ok((value, TokenSource::Environment));
    }
    if let Some(value) = product_saved {
        if value.trim().is_empty() { return Err(configuration()); }
        return Ok((value.to_owned(), TokenSource::Saved));
    }
    if let Some(value) = shared_env {
        let value = value.to_str().ok_or_else(configuration)?.to_owned();
        if value.trim().is_empty() { return Err(configuration()); }
        return Ok((value, TokenSource::FallbackEnvironment));
    }
    if let Some(value) = shared_saved {
        if value.trim().is_empty() { return Err(configuration()); }
        return Ok((value.to_owned(), TokenSource::FallbackSaved));
    }
    Err(configuration())
}

fn validate_site(value: &str) -> Result<Url, Failure> {
    // URL parsing normalizes dot paths, backslashes and whitespace; reject those
    // spellings before parsing so a path cannot masquerade as an origin.
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) || value.contains('\\') {
        return Err(configuration());
    }
    let (_, remainder) = value.split_once("://").ok_or_else(configuration)?;
    let authority_end = remainder.find(['/', '?', '#']).unwrap_or(remainder.len());
    if remainder[..authority_end].contains('@')
        || !matches!(&remainder[authority_end..], "" | "/")
    {
        return Err(configuration());
    }
    let mut site = Url::parse(value).map_err(|_| configuration())?;
    let host = site.host_str().ok_or_else(configuration)?;
    let subdomain = host.strip_suffix(".atlassian.net").ok_or_else(configuration)?;
    if site.scheme() != "https"
        || !site.username().is_empty()
        || site.password().is_some()
        || site.port().is_some()
        || site.query().is_some()
        || site.fragment().is_some()
        || site.path() != "/"
        || subdomain.is_empty()
        || subdomain.split('.').any(|label| label.is_empty())
    {
        return Err(configuration());
    }
    site.set_path("/");
    Ok(site)
}

fn invalid_arguments(message: &'static str) -> Failure {
    Failure::new("invalid_arguments", message, 2)
}

pub fn validate_issue(issue: &str) -> Result<(), Failure> {
    if issue.is_empty() || matches!(issue, "." | "..")
        || issue.chars().any(|c| c == '/' || c == '\\' || c.is_control())
    {
        return Err(invalid_arguments("Issue must be a nonempty single path segment."));
    }
    Ok(())
}

pub fn validate_fields(fields: &str) -> Result<(), Failure> {
    if fields.split(',').any(|field| field.trim().is_empty()) {
        return Err(invalid_arguments("Fields must be a comma-separated list without empty entries."));
    }
    Ok(())
}

pub fn validate_status_ids(transition: &str, expected: &str, target: &str) -> Result<(), Failure> {
    if [transition, expected, target].into_iter()
        .any(|id| id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return Err(invalid_arguments("Transition and status IDs must be nonempty ASCII decimal strings."));
    }
    if expected == target {
        return Err(invalid_arguments("Expected and destination status IDs must differ."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment() -> Environment {
        Environment {
            site: Some("https://example.atlassian.net".into()),
            email: Some("robot@example.com".into()),
            token: Some("synthetic-token".into()),
            ..Environment::default()
        }
    }

    fn assert_configuration(result: Result<Config, Failure>) {
        match result {
            Err(error) => {
                assert_eq!(error.code, "configuration");
                assert_eq!(error.exit_code, 2);
                assert_eq!(error.http_status, None);
            }
            Ok(_) => panic!("invalid configuration accepted"),
        }
    }

    #[test]
    fn flags_override_environment_and_normalize_origin() {
        let result = Config::resolve(
            Some("https://other.atlassian.net:443/".into()),
            Some("override@example.com".into()), &environment(),
        ).unwrap_or_else(|_| panic!("valid configuration rejected"));
        assert_eq!(result.site.as_str(), "https://other.atlassian.net/");
        assert_eq!(result.email, "override@example.com");
        assert_eq!(result.token, "synthetic-token");
        let fallback = Config::resolve(None, None, &environment())
            .unwrap_or_else(|_| panic!("valid environment rejected"));
        assert_eq!(fallback.site.as_str(), "https://example.atlassian.net/");
        assert_eq!(fallback.email, "robot@example.com");
    }

    #[test]
    fn missing_blank_and_explicit_blank_settings_fail() {
        for index in 0..3 {
            for value in [None, Some(OsString::from("")), Some(OsString::from(" \t\n"))] {
                let mut env = environment();
                match index {
                    0 => env.site = value,
                    1 => env.email = value,
                    _ => env.token = value,
                }
                assert_configuration(Config::resolve(None, None, &env));
            }
        }
        assert_configuration(Config::resolve(Some("".into()), None, &environment()));
        assert_configuration(Config::resolve(None, Some(" ".into()), &environment()));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_settings_fail_without_echoing_values() {
        use std::os::unix::ffi::OsStringExt;
        for index in 0..3 {
            let mut env = environment();
            let invalid = Some(OsString::from_vec(vec![0xff, 0xfe]));
            match index {
                0 => env.site = invalid,
                1 => env.email = invalid,
                _ => env.token = invalid,
            }
            assert_configuration(Config::resolve(None, None, &env));
        }
        let mut env = environment();
        env.site = Some(OsString::from_vec(vec![0xff]));
        env.email = Some(OsString::from_vec(vec![0xff]));
        assert!(Config::resolve(Some("https://override.atlassian.net".into()), Some("robot@example.com".into()), &env).is_ok());
    }

    #[test]
    fn rejects_non_origin_and_foreign_sites() {
        for site in [
            "http://example.atlassian.net", "https://atlassian.net",
            "https://atlassian.net.evil.test", "https://example.org",
            "https://.atlassian.net", "https://a..atlassian.net",
            "https://user@example.atlassian.net", "https://user:password@example.atlassian.net",
            "https://@example.atlassian.net", "https://example.atlassian.net:8443",
            "https://example.atlassian.net/path", "https://example.atlassian.net/path/..",
            "https://example.atlassian.net/?q=1", "https://example.atlassian.net/#fragment",
            "https://example.atlassian.net?", "https://example.atlassian.net#",
            " https://example.atlassian.net", "https://example.atlassian.net\n",
            "https://example.atlassian.net\\", "not a URL",
        ] {
            assert_configuration(Config::resolve(Some(site.into()), None, &environment()));
        }
    }

    #[test]
    fn validates_issue_segments_without_restricting_encoded_inputs() {
        for issue in ["", ".", "..", "a/b", "a\\b", "a\n", "a\0", "a\u{7f}"] {
            assert!(validate_issue(issue).is_err());
        }
        for issue in ["TEST-1", "10001", "moved key", "a?b#c", "%2F", "é"] {
            assert!(validate_issue(issue).is_ok());
        }
    }

    #[test]
    fn rejects_empty_field_entries() {
        for fields in ["", " ", ",", "summary,", ",status", "summary,,status", "summary, \t,status"] {
            assert!(validate_fields(fields).is_err());
        }
        for fields in ["summary,status", "customfield_123", "a&b,c+d", "*all"] {
            assert!(validate_fields(fields).is_ok());
        }
    }

    #[test]
    fn requires_decimal_ids_and_a_status_change() {
        assert!(validate_status_ids("20", "10", "30").is_ok());
        assert!(validate_status_ids("00020", "00010", "00030").is_ok());
        assert!(validate_status_ids("20", "10", "10").is_err());
        for invalid in ["", "-1", "+1", "1.0", " 1", "1 ", "１", "a", "1\n"] {
            assert!(validate_status_ids(invalid, "10", "30").is_err());
            assert!(validate_status_ids("20", invalid, "30").is_err());
            assert!(validate_status_ids("20", "10", invalid).is_err());
        }
    }
    #[test]
    fn bitbucket_account_does_not_require_or_validate_a_jira_site() {
        let mut env = environment();
        env.bitbucket_email = Some("robot@example.com".into());
        env.bitbucket_token = Some("synthetic-bitbucket-token".into());
        env.site = None;
        let account = Account::resolve(None, &env).unwrap_or_else(|_| panic!("valid account rejected"));
        assert_eq!(account.email, "robot@example.com");
        env.site = Some("not-a-jira-site".into());
        env.config_dir = Some(PathBuf::from("invalid-relative-directory"));
        env.bitbucket_email = Some("".into());
        let account = Account::resolve(Some("override@example.com".into()), &env)
            .unwrap_or_else(|_| panic!("complete overrides should not read saved storage"));
        assert_eq!(account.email, "override@example.com");
        assert_eq!(account.token, "synthetic-bitbucket-token");
    }

    #[test]
    fn bitbucket_account_uses_saved_settings_and_rejects_invalid_overrides() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("private").join("bitbucket-credentials.env");
        let config = Account::from_values("bitbucket@example.com".into(), "synthetic-bitbucket-token".into())
            .unwrap_or_else(|_| panic!("valid account rejected"));
        crate::credentials::save_bitbucket(&path, &config).unwrap_or_else(|_| panic!("save failed"));
        let mut env = Environment { config_dir: Some(path.parent().unwrap().into()), ..Environment::default() };
        let account = Account::resolve(None, &env).unwrap_or_else(|_| panic!("saved account rejected"));
        assert_eq!(account.email, config.email);
        assert_eq!(account.token, config.token);
        for invalid in ["", " ", "secret\nmarker"] {
            env.bitbucket_token = Some(invalid.into());
            let error = Account::resolve(None, &env).err().expect("invalid override accepted");
            assert_eq!(error.code, "configuration");
            assert!(!error.message.contains("marker"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            env.bitbucket_token = Some(OsString::from_vec(vec![0xff]));
            assert!(Account::resolve(None, &env).is_err());
        }
    }
}
