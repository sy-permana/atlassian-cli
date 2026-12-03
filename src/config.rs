use std::{ffi::OsString, path::PathBuf};
use url::Url;

use crate::output::Failure;

#[derive(Default)]
pub struct Environment {
    pub site: Option<OsString>,
    pub email: Option<OsString>,
    pub token: Option<OsString>,
    pub config_dir: Option<PathBuf>,
}

impl Environment {
    pub fn capture() -> Self {
        Self {
            site: std::env::var_os("ATLASSIAN_SITE"),
            email: std::env::var_os("ATLASSIAN_EMAIL"),
            token: std::env::var_os("ATLASSIAN_API_TOKEN"),
            config_dir: std::env::var_os("ATL_CONFIG_DIR").map(PathBuf::from)
                .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.config_dir().join("atl"))),
        }
    }

    pub(crate) fn credentials_path(&self) -> Result<Option<PathBuf>, Failure> {
        self.config_dir.as_ref().map(|directory| {
            if !directory.is_absolute() || directory.to_str().is_none() {
                return Err(Failure::new("configuration", "The configuration directory must be an absolute UTF-8 path. Check ATL_CONFIG_DIR.", 2));
            }
            Ok(directory.join("credentials.env"))
        }).transpose()
    }
}

pub struct Config {
    pub site: Url,
    pub email: String,
    pub token: String,
}

impl Config {
    pub fn resolve(
        site: Option<String>,
        email: Option<String>,
        env: &Environment,
    ) -> Result<Self, Failure> {
        let needs_saved = (site.is_none() && env.site.is_none())
            || (email.is_none() && env.email.is_none()) || env.token.is_none();
        let saved = if needs_saved {
            crate::credentials::load(env.credentials_path()?.as_deref())?
        } else {
            crate::credentials::Saved::default()
        };
        Self::from_values(
            setting(site, &env.site, saved.site.as_deref())?,
            setting(email, &env.email, saved.email.as_deref())?,
            setting(None, &env.token, saved.token.as_deref())?,
        )
    }

    pub(crate) fn from_values(site: String, email: String, token: String) -> Result<Self, Failure> {
        if [&email, &token].iter().any(|value| value.trim().is_empty() || value.chars().any(char::is_control)) {
            return Err(configuration());
        }
        Ok(Self { site: validate_site(&site)?, email, token })
    }
}

fn configuration() -> Failure {
    Failure::new("configuration", "Missing or invalid credentials. Run atl auth login, or supply valid ATLASSIAN_SITE, ATLASSIAN_EMAIL and ATLASSIAN_API_TOKEN overrides.", 2)
}

fn setting(explicit: Option<String>, fallback: &Option<OsString>, saved: Option<&str>) -> Result<String, Failure> {
    let value = match (explicit, fallback) {
        (Some(value), _) => value,
        (None, Some(value)) => value.to_str().ok_or_else(configuration)?.to_owned(),
        (None, None) => saved.ok_or_else(configuration)?.to_owned(),
    };
    if value.trim().is_empty() {
        return Err(configuration());
    }
    Ok(value)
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
}
