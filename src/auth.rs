use std::io::{self, IsTerminal, Write};

use serde_json::{Value, json};
use crate::{cli::AuthCommand, config::{Account, Config, Environment, Product}, credentials::{self, CredentialKind}, output::{Failure, Outcome}};

fn selected_product(jira: bool, confluence: bool, bitbucket: bool) -> Option<Product> {
    if jira { Some(Product::Jira) }
    else if confluence { Some(Product::Confluence) }
    else if bitbucket { Some(Product::Bitbucket) }
    else { None }
}

pub(crate) fn run(command: AuthCommand, site: Option<String>, email: Option<String>, env: &Environment) -> Outcome {
    let (name, result) = match command {
        AuthCommand::Login { jira, confluence, bitbucket } => ("auth.login", login(site, email, env, selected_product(jira, confluence, bitbucket))),
        AuthCommand::Status { jira, confluence, bitbucket } => ("auth.status", status(site, email, env, selected_product(jira, confluence, bitbucket))),
    };
    match result {
        Ok(data) => Outcome::success(name, data),
        Err(error) => Outcome::failure(Some(name), error, None),
    }
}

fn token_prompt(label: &str) -> Result<String, Failure> {
    let hint = if credentials::keychain_enabled() { "hidden, stored in the macOS Keychain" } else { "hidden, stored locally as plaintext" };
    rpassword::prompt_password(format!("{label} ({hint}): ")).map_err(|_| terminal_error())
}

fn terminal_error() -> Failure {
    Failure::new("configuration", "Could not read interactive credentials; nothing was saved. Run atl auth login in a terminal.", 2)
}

fn prompt(label: &str) -> Result<String, Failure> {
    let mut stderr = io::stderr().lock();
    write!(stderr, "{label}: ").and_then(|_| stderr.flush()).map_err(|_| terminal_error())?;
    let mut value = String::new();
    if io::stdin().read_line(&mut value).map_err(|_| terminal_error())? == 0 {
        return Err(terminal_error());
    }
    // Remove only the terminal line ending, never whitespace from a secret.
    if value.ends_with('\n') { value.pop(); }
    if value.ends_with('\r') { value.pop(); }
    Ok(value)
}

fn login(site: Option<String>, email: Option<String>, env: &Environment, product: Option<Product>) -> Result<Value, Failure> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(terminal_error());
    }
    let path = match product {
        Some(p) => env.product_credentials_path(p)?,
        None => env.credentials_path()?,
    }.ok_or_else(|| Failure::new(
        "configuration", "Cannot determine the user configuration directory; set ATL_CONFIG_DIR to an absolute directory path.", 2,
    ))?;
    if product == Some(Product::Bitbucket) {
        let email = match email { Some(value) => value, None => prompt("Bitbucket account email")? };
        let token = token_prompt("Bitbucket API token")?;
        let account = Account::from_values(email, token)?;
        let storage = credentials::save_bitbucket(&path, &account)?;
        return Ok(json!({
            "product":"bitbucket","saved":true,"credentials_file":path,"email":account.email,
            "token_storage":storage.as_str(),"remote_verified":false
        }));
    }
    let (site_prompt, email_prompt, token_label, kind) = match product {
        Some(Product::Jira) => ("Jira site (https://example.atlassian.net)", "Jira account email", "Jira API token", CredentialKind::Jira),
        Some(Product::Confluence) => ("Confluence site (https://example.atlassian.net)", "Confluence account email", "Confluence API token", CredentialKind::Confluence),
        _ => ("Atlassian site (https://example.atlassian.net)", "Account email", "API token", CredentialKind::Shared),
    };
    let site = match site { Some(value) => value, None => prompt(site_prompt)? };
    let email = match email { Some(value) => value, None => prompt(email_prompt)? };
    let token = token_prompt(token_label)?;
    let config = Config::from_values(site, email, token)?;
    let storage = credentials::save_kind(&path, kind, &config)?;
    let mut result = json!({
        "saved":true,"credentials_file":path,"site":config.site.as_str(),"email":config.email,
        "token_storage":storage.as_str(),"remote_verified":false
    });
    if let Some(p) = product {
        result["product"] = json!(p.as_str());
    }
    Ok(result)
}

fn status(site: Option<String>, email: Option<String>, env: &Environment, product: Option<Product>) -> Result<Value, Failure> {
    match product {
        Some(Product::Bitbucket) => {
            let resolved = Account::resolve_with_source(email, env)?;
            let credentials_file = match resolved.credentials_file {
                Some(path) => Some(path),
                None => env.bitbucket_credentials_path()?,
            };
            Ok(json!({
                "product":"bitbucket","email":resolved.account.email,"credentials_file":credentials_file,
                "token_source":resolved.token_source.as_str(),
                "token_storage":resolved.token_storage.map(|storage| storage.as_str()),
                "remote_verified":false
            }))
        }
        Some(p) => {
            let resolved = Config::resolve_product(p, site, email, env)?;
            let credentials_file = match resolved.credentials_file {
                Some(path) => Some(path),
                None => env.product_credentials_path(p)?,
            };
            Ok(json!({
                "product":p.as_str(),"site":resolved.config.site.as_str(),"email":resolved.config.email,
                "credentials_file":credentials_file,
                "token_source":resolved.token_source.as_str(),
                "token_storage":resolved.token_storage.map(|storage| storage.as_str()),
                "remote_verified":false
            }))
        }
        None => {
            let resolved = Config::resolve_shared(site, email, env)?;
            let credentials_file = match resolved.credentials_file {
                Some(path) => Some(path),
                None => env.credentials_path()?,
            };
            Ok(json!({
                "site":resolved.config.site.as_str(),"email":resolved.config.email,
                "credentials_file":credentials_file,
                "token_source":resolved.token_source.as_str(),
                "token_storage":resolved.token_storage.map(|storage| storage.as_str()),
                "remote_verified":false
            }))
        }
    }
}
