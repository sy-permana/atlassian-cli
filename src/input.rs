use crate::output::Failure;
use serde_json::Value;
use std::path::Path;

fn invalid() -> Failure {
    Failure::new("invalid_arguments", "The input arguments or explicit file contents are invalid.", 2)
}

pub(crate) fn load_json(path: &Path) -> Result<Value, Failure> {
    let file = std::fs::File::open(path).map_err(|_| invalid())?;
    serde_json::from_reader(std::io::BufReader::new(file)).map_err(|_| invalid())
}

pub(crate) fn text_arguments(raw: Option<&str>, file: Option<&Path>, required: bool) -> Result<(), Failure> {
    if (raw.is_some() && file.is_some()) || (required && raw.is_none() && file.is_none())
        || raw.is_some_and(|value| {
            (required && value.trim().is_empty())
                || value.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        }) {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn load_text(raw: Option<&str>, file: Option<&Path>, required: bool) -> Result<Option<String>, Failure> {
    text_arguments(raw, file, required)?;
    let value = match (raw, file) {
        (Some(value), None) => Some(value.to_owned()),
        (None, Some(path)) => Some(std::fs::read_to_string(path).map_err(|_| invalid())?),
        (None, None) => None,
        _ => return Err(invalid()),
    };
    text_arguments(value.as_deref(), None, required)?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn native_json_and_multiline_utf8_are_preserved() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(br#"{"fields":{"labels":["a"],"assignee":null,"description":{"type":"doc","version":1,"content":[]}}}"#).unwrap();
        let document = load_json(file.path()).unwrap_or_else(|_| panic!("valid JSON rejected"));
        assert!(document["fields"]["assignee"].is_null());
        assert_eq!(document["fields"]["description"]["version"], 1);
        file.as_file_mut().set_len(0).unwrap();
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all("Résumé\n\t第二行\r\n".as_bytes()).unwrap();
        let text = load_text(None, Some(file.path()), true).unwrap_or_else(|_| panic!("valid UTF-8 rejected"));
        assert_eq!(text.as_deref(), Some("Résumé\n\t第二行\r\n"));
    }

    #[test]
    fn invalid_explicit_files_and_conflicting_sources_are_redacted() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"private-invalid-json-marker\xff").unwrap();
        for result in [load_json(file.path()).map(|_| ()), load_text(None, Some(file.path()), true).map(|_| ())] {
            let error = result.err().expect("invalid input accepted");
            let outcome = crate::output::Outcome::failure(Some("test.input"), error, None);
            assert_eq!(outcome.exit_code, 2);
            assert!(!outcome.value.to_string().contains("private-invalid-json-marker"));
        }
        assert!(load_text(Some("text"), Some(file.path()), false).is_err());
        assert!(load_text(None, None, true).is_err());
        assert!(load_text(Some(" \n\t"), None, true).is_err());
        assert!(load_text(Some("visible\u{1b}[31m"), None, false).is_err());
        assert!(load_text(Some(""), None, false).is_ok());
    }
}
