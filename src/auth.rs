use std::io::{self, IsTerminal, Write};

use serde_json::{Value, json};
use crate::{cli::AuthCommand, config::{Account, Config, Environment}, credentials, output::{Failure, Outcome}};

pub(crate) fn run(command: AuthCommand, site: Option<String>, email: Option<String>, env: &Environment) -> Outcome {
    let (name, result) = match command {
        AuthCommand::Login { bitbucket } => ("auth.login", login(site, email, env, bitbucket)),
        AuthCommand::Status { bitbucket } => ("auth.status", status(site, email, env, bitbucket)),
    };
    match result {
        Ok(data) => Outcome::success(name, data),
        Err(error) => Outcome::failure(Some(name), error, None),
    }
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

fn login(site: Option<String>, email: Option<String>, env: &Environment, bitbucket: bool) -> Result<Value, Failure> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(terminal_error());
    }
    let path = (if bitbucket { env.bitbucket_credentials_path()? } else { env.credentials_path()? }).ok_or_else(|| Failure::new(
        "configuration", "Cannot determine the user configuration directory; set ATL_CONFIG_DIR to an absolute directory path.", 2,
    ))?;
    if bitbucket {
        let email = match email { Some(value) => value, None => prompt("Bitbucket account email")? };
        let token = rpassword::prompt_password("Bitbucket API token (hidden, stored locally as plaintext): ").map_err(|_| terminal_error())?;
        let account = Account::from_values(email, token)?;
        credentials::save_bitbucket(&path, &account)?;
        return Ok(json!({
            "product":"bitbucket","saved":true,"credentials_file":path,"email":account.email,
            "remote_verified":false
        }));
    }
    let site = match site { Some(value) => value, None => prompt("Atlassian site (https://example.atlassian.net)")? };
    let email = match email { Some(value) => value, None => prompt("Account email")? };
    let token = rpassword::prompt_password("API token (hidden, stored locally as plaintext): ").map_err(|_| terminal_error())?;
    let config = Config::from_values(site, email, token)?;
    credentials::save(&path, &config)?;
    Ok(json!({
        "saved":true,"credentials_file":path,"site":config.site.as_str(),"email":config.email,
        "remote_verified":false
    }))
}

fn status(site: Option<String>, email: Option<String>, env: &Environment, bitbucket: bool) -> Result<Value, Failure> {
    if bitbucket {
        let account = Account::resolve(email, env)?;
        return Ok(json!({
            "product":"bitbucket","email":account.email,"credentials_file":env.bitbucket_credentials_path()?,
            "token_source":if env.bitbucket_token.is_some() { "environment" } else { "saved" },
            "remote_verified":false
        }));
    }
    let config = Config::resolve(site, email, env)?;
    Ok(json!({
        "site":config.site.as_str(),"email":config.email,"credentials_file":env.credentials_path()?,
        "token_source":if env.token.is_some() { "environment" } else { "saved" },
        "remote_verified":false
    }))
}
