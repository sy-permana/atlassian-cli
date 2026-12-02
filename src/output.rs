use serde_json::{Value, json};

pub struct Failure {
    pub code: &'static str,
    pub message: &'static str,
    pub http_status: Option<u16>,
    pub exit_code: u8,
}

impl Failure {
    pub fn new(code: &'static str, message: &'static str, exit_code: u8) -> Self {
        Self { code, message, http_status: None, exit_code }
    }

    pub fn status(mut self, status: u16) -> Self {
        self.http_status = Some(status);
        self
    }
}

pub struct Outcome {
    pub exit_code: u8,
    pub value: Value,
}

impl Outcome {
    pub fn success(command: &str, data: Value) -> Self {
        Self { exit_code: 0, value: json!({"ok":true,"command":command,"data":data,"error":null}) }
    }

    pub fn failure(command: Option<&str>, failure: Failure, data: Option<Value>) -> Self {
        Self {
            exit_code: failure.exit_code,
            value: json!({"ok":false,"command":command,"data":data,"error":{
                "code":failure.code,"message":failure.message,"http_status":failure.http_status
            }}),
        }
    }
}
