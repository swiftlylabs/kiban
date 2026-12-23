use std::error::Error as StdError;
use std::fmt;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};

/// A problem with one field, such as `items.1.qty`. An empty location is the whole body.
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    pub location: String,
    pub code: String,
    pub message: String,
}

impl Detail {
    pub fn new(
        location: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            location: location.into(),
            code: code.into(),
            message: message.into(),
        }
    }
}

/// The body of every error response.
#[derive(Serialize, JsonSchema)]
pub(crate) struct ErrorModel {
    /// A number for the kind of error, or 0
    code: u32,
    /// The problems of each field under `_errors`, nested like the input
    #[serde(skip_serializing_if = "Map::is_empty")]
    errors: Map<String, Value>,
    message: String,
}

const INVALID_FORM_BODY: u32 = 50035;

#[derive(Debug)]
pub struct Error {
    status: StatusCode,
    code: u32,
    message: String,
    errors: Vec<Detail>,
    source: Option<Box<dyn StdError + Send + Sync>>,
}

impl Error {
    /// An empty message becomes one like `404: Not Found`.
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            code: 0,
            message: message.into(),
            errors: Vec::new(),
            source: None,
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    pub fn invalid(errors: Vec<Detail>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "Invalid Form Body")
            .code(INVALID_FORM_BODY)
            .with_errors(errors)
    }

    /// Your own number for this kind of error, so that clients need not read the message.
    pub fn code(mut self, code: u32) -> Self {
        self.code = code;
        self
    }

    pub fn with_errors(mut self, errors: Vec<Detail>) -> Self {
        self.errors = errors;
        self
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub(crate) fn source_error(&self) -> Option<&(dyn StdError + Send + Sync)> {
        self.source.as_deref()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.source {
            Some(source) => source.fmt(f),
            None if self.message.is_empty() => write!(f, "{}", self.status),
            None => f.write_str(&self.message),
        }
    }
}

/// Any other error is an opaque 500, and its text is only logged.
impl<E: StdError + Send + Sync + 'static> From<E> for Error {
    fn from(error: E) -> Self {
        let mut this = Self::new(StatusCode::INTERNAL_SERVER_ERROR, "");
        this.source = Some(Box::new(error));
        this
    }
}

fn split_location(location: &str) -> impl Iterator<Item = &str> {
    location
        .split(['.', '['])
        .map(|part| part.trim_end_matches(']'))
        .filter(|part| !part.is_empty())
}

fn nest(errors: &[Detail]) -> Map<String, Value> {
    let mut root = Map::new();
    for error in errors {
        let mut node = &mut root;
        for part in split_location(&error.location) {
            // A field called `_errors` must not collide with the list of messages.
            let key = if part.starts_with('_') && part.trim_start_matches('_') == "errors" {
                format!("_{part}")
            } else {
                part.to_owned()
            };
            let next = node.entry(key).or_insert_with(|| json!({}));
            node = match next {
                Value::Object(map) => map,
                _ => unreachable!("only objects and `_errors` lists are inserted"),
            };
        }
        let list = node.entry("_errors").or_insert_with(|| json!([]));
        if let Value::Array(list) = list {
            list.push(json!({ "code": error.code, "message": error.message }));
        }
    }
    root
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let message = if self.message.is_empty() {
            let reason = self.status.canonical_reason().unwrap_or("Error");
            format!("{}: {reason}", self.status.as_u16())
        } else {
            self.message
        };
        let model = ErrorModel {
            code: self.code,
            errors: nest(&self.errors),
            message,
        };
        let body = serde_json::to_vec(&model).unwrap_or_default();
        let mut response = (self.status, body).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        response
    }
}
