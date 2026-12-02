use crate::{config::Config, output::Failure};
use reqwest::{blocking::{Client, RequestBuilder}, header::ACCEPT};
use serde_json::Value;
use std::time::Duration;
use url::Url;
use uuid::Uuid;

pub struct Transport {
    client: Client,
    api_origin: Url,
    #[cfg(test)]
    discovery_origin: Option<Url>,
}

pub struct PostResult {
    pub status: Option<u16>,
    pub error: Option<&'static str>,
}

fn invalid_response() -> Failure {
    Failure::new("invalid_response", "The server returned an invalid response.", 3)
}

fn transport_error(error: reqwest::Error) -> Failure {
    let message = if error.is_timeout() {
        "The request timed out."
    } else if error.is_connect() {
        "The connection failed."
    } else {
        "The request failed."
    };
    Failure::new("transport_error", message, 3)
}

impl Transport {
    pub fn new(_config: &Config) -> Result<Self, Failure> {
        let client = Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(transport_error)?;
        Ok(Self {
            client,
            api_origin: Url::parse("https://api.atlassian.com/").expect("constant URL"),
            #[cfg(test)]
            discovery_origin: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn for_test(discovery_origin: Url, api_origin: Url, timeout: Duration) -> Self {
        assert!(discovery_origin.host_str().is_some_and(|h| h == "127.0.0.1" || h == "localhost"));
        assert!(api_origin.host_str().is_some_and(|h| h == "127.0.0.1" || h == "localhost"));
        Self {
            client: Client::builder().timeout(timeout)
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never()).no_proxy().build().unwrap(),
            api_origin,
            discovery_origin: Some(discovery_origin),
        }
    }

    pub fn discover(&self, config: &Config) -> Result<Url, Failure> {
        let mut discovery = config.site.clone();
        #[cfg(test)]
        if let Some(origin) = &self.discovery_origin {
            discovery = origin.clone();
        }
        discovery.path_segments_mut().expect("validated origin")
            .pop_if_empty().push("_edge").push("tenant_info");
        let value = Self::json(self.client.get(discovery).header(ACCEPT, "application/json"))?;
        let id = value.get("cloudId").and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok()).ok_or_else(invalid_response)?;
        let mut base = self.api_origin.clone();
        base.path_segments_mut().expect("constant origin").pop_if_empty()
            .extend(["ex", "jira", &id.to_string(), "rest", "api", "3", ""]);
        Ok(base)
    }

    fn authorize(&self, request: RequestBuilder, url: &Url, config: &Config) -> Result<RequestBuilder, Failure> {
        if url.origin() != self.api_origin.origin() {
            return Err(Failure::new("configuration", "API origin is not allowed.", 2));
        }
        Ok(request.header(ACCEPT, "application/json").basic_auth(&config.email, Some(&config.token)))
    }

    fn json(request: RequestBuilder) -> Result<Value, Failure> {
        let response = request.send().map_err(transport_error)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(Failure::new("http_error", "The server rejected the request.", 3).status(status));
        }
        response.json().map_err(|error| {
            if error.is_decode() {
                invalid_response().status(status)
            } else {
                transport_error(error).status(status)
            }
        })
    }

    pub fn get(&self, url: Url, config: &Config) -> Result<Value, Failure> {
        Self::json(self.authorize(self.client.get(url.clone()), &url, config)?)
    }

    pub fn post(&self, url: Url, config: &Config, body: &Value) -> PostResult {
        let request = self.authorize(self.client.post(url.clone()), &url, config);
        let response = match request {
            Ok(request) => request.json(body).send(),
            Err(_) => return PostResult { status: None, error: Some("request") },
        };
        match response {
            Ok(response) => PostResult {
                status: Some(response.status().as_u16()),
                error: if response.status().is_success() { None } else { Some("http_error") },
            },
            Err(error) => PostResult {
                status: None,
                error: Some(if error.is_timeout() { "timeout" } else if error.is_connect() { "connection" } else { "request" }),
            },
        }
    }
}
