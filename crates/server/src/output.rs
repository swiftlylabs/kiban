use std::convert::Infallible;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::IntoResponse;
use futures_util::{Stream as AsyncStream, StreamExt};
use schemars::{JsonSchema, SchemaGenerator};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::schema::Encoder;
use crate::{Error, Event, File, Response};

/// What a route answers with, known when it is registered.
#[doc(hidden)]
pub enum Shape {
    Empty,
    Json(Value),
    Bytes,
    Stream,
    Events,
}

#[doc(hidden)]
pub enum Payload {
    Json(Result<Value, serde_json::Error>),
    Bytes(File),
    Stream(Body),
    Events(Body),
}

#[doc(hidden)]
pub struct Parts {
    status: Option<StatusCode>,
    headers: HeaderMap,
    payload: Payload,
}

impl Parts {
    fn new(payload: Payload) -> Self {
        Self {
            status: None,
            headers: HeaderMap::new(),
            payload,
        }
    }
}

/// What a handler returns. Any `Serialize + JsonSchema` type is a JSON body and `()` is no body.
/// Also [`File`], [`Stream`], [`Sse`] and [`Reply`].
pub trait Output: Send + 'static {
    #[doc(hidden)]
    fn shape(generator: &mut SchemaGenerator) -> Shape;
    #[doc(hidden)]
    fn into_parts(self) -> Parts;
    #[doc(hidden)]
    fn status() -> Option<StatusCode> {
        None
    }
    #[doc(hidden)]
    fn headers() -> &'static [&'static str] {
        &[]
    }
}

impl<T: Serialize + JsonSchema + Send + 'static> Output for T {
    fn shape(generator: &mut SchemaGenerator) -> Shape {
        let schema = generator.subschema_for::<T>().to_value();
        if schema["type"] == "null" {
            Shape::Empty
        } else {
            Shape::Json(schema)
        }
    }

    fn into_parts(self) -> Parts {
        Parts::new(Payload::Json(serde_json::to_value(self)))
    }
}

impl Output for File {
    fn shape(_: &mut SchemaGenerator) -> Shape {
        Shape::Bytes
    }

    fn into_parts(self) -> Parts {
        Parts::new(Payload::Bytes(self))
    }
}

/// A body sent as it is produced, for example with `Body::from_stream`.
pub struct Stream(pub Body);

impl Output for Stream {
    fn shape(_: &mut SchemaGenerator) -> Shape {
        Shape::Stream
    }

    fn into_parts(self) -> Parts {
        Parts::new(Payload::Stream(self.0))
    }
}

/// Server-sent events.
pub struct Sse(Body);

impl Sse {
    pub fn new(events: impl AsyncStream<Item = Event> + Send + 'static) -> Self {
        let events = events.map(Ok::<_, Infallible>);
        Self(
            axum::response::sse::Sse::new(events)
                .into_response()
                .into_body(),
        )
    }
}

impl Output for Sse {
    fn shape(_: &mut SchemaGenerator) -> Shape {
        Shape::Events
    }

    fn into_parts(self) -> Parts {
        Parts::new(Payload::Events(self.0))
    }
}

/// An output with its own status or headers.
pub struct Reply<O> {
    body: O,
    status: Option<StatusCode>,
    headers: HeaderMap,
}

impl<O: Output> Reply<O> {
    pub fn new(body: O) -> Self {
        Self {
            body,
            status: None,
            headers: HeaderMap::new(),
        }
    }

    pub fn status(mut self, status: StatusCode) -> Self {
        self.status = Some(status);
        self
    }

    /// Adds a header. A value that cannot be one, such as one with a newline, is left out.
    pub fn header(mut self, name: HeaderName, value: impl AsRef<str>) -> Self {
        if let Ok(value) = HeaderValue::from_str(value.as_ref()) {
            self.headers.append(name, value);
        }
        self
    }
}

impl<O: Output> Output for Reply<O> {
    fn shape(generator: &mut SchemaGenerator) -> Shape {
        O::shape(generator)
    }

    fn status() -> Option<StatusCode> {
        O::status()
    }

    fn headers() -> &'static [&'static str] {
        O::headers()
    }

    fn into_parts(self) -> Parts {
        let mut parts = self.body.into_parts();
        parts.status = self.status.or(parts.status);
        parts.headers.extend(self.headers);
        parts
    }
}

/// 201 with what was created, and where it is in `Location`.
pub struct Created<O>(Reply<O>);

impl<O: Output> Created<O> {
    pub fn new(body: O) -> Self {
        Self(Reply::new(body).status(StatusCode::CREATED))
    }

    pub fn at(self, url: impl AsRef<str>) -> Self {
        Self(self.0.header(header::LOCATION, url))
    }
}

impl<O: Output> Output for Created<O> {
    fn shape(generator: &mut SchemaGenerator) -> Shape {
        O::shape(generator)
    }

    fn into_parts(self) -> Parts {
        self.0.into_parts()
    }

    fn status() -> Option<StatusCode> {
        Some(StatusCode::CREATED)
    }

    fn headers() -> &'static [&'static str] {
        &["location"]
    }
}

/// A response format picked by `Accept`. No encoder means the built-in JSON.
pub(crate) struct Format {
    pub mime: String,
    pub encoder: Option<Encoder>,
    pub vary: bool,
}

pub(crate) const JSON: &str = "application/json";

fn quality(accept: &str, mime: &str) -> f64 {
    let family = mime.split('/').next().unwrap_or_default();
    let (mut quality, mut specificity) = (0.0, -1);
    for part in accept.split(',') {
        let mut params = part.split(';');
        let range = params
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let matched = if range == mime {
            2
        } else if range.strip_suffix("/*") == Some(family) {
            1
        } else if range == "*/*" {
            0
        } else {
            -1
        };
        if matched <= specificity {
            continue;
        }
        specificity = matched;
        quality = params
            .filter_map(|p| p.trim().split_once('='))
            .filter(|(name, _)| name.eq_ignore_ascii_case("q"))
            .filter_map(|(_, value)| value.trim().parse().ok())
            .next_back()
            .unwrap_or(1.0);
    }
    quality
}

/// The best of the offered types. Ties go to JSON, then to the first by name.
pub(crate) fn negotiate<'a>(
    accept: &str,
    offered: impl Iterator<Item = &'a str>,
) -> Option<&'a str> {
    let accept = if accept.trim().is_empty() {
        "*/*"
    } else {
        accept
    };
    let mut best: Option<(&str, f64)> = None;
    for mime in offered {
        let q = quality(accept, mime);
        if q > 0.0 && best.is_none_or(|(_, top)| q > top || (q == top && mime == JSON)) {
            best = Some((mime, q));
        }
    }
    best.map(|(mime, _)| mime)
}

fn etag_of(body: &[u8]) -> String {
    let hash = Sha256::digest(body);
    let hex: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("W/\"{hex}\"")
}

fn etag_matches(header: &str, tag: &str) -> bool {
    let tag = tag.trim_start_matches("W/");
    header
        .split(',')
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.trim_start_matches("W/") == tag)
}

pub(crate) struct Conditional {
    pub method: Method,
    pub if_none_match: Option<String>,
    pub etag: bool,
}

pub(crate) fn write(
    parts: Parts,
    empty: bool,
    default_status: StatusCode,
    format: Option<Format>,
    conditional: Conditional,
) -> Result<Response, Error> {
    let status = parts.status.unwrap_or(default_status);
    let mut headers = parts.headers;
    let content_type = |headers: &mut HeaderMap, value: &str| {
        if let Ok(value) = HeaderValue::from_str(value) {
            headers.entry(header::CONTENT_TYPE).or_insert(value);
        }
    };
    let body = match parts.payload {
        Payload::Json(value) => {
            let value = value?;
            match format {
                Some(format) if !empty => {
                    let bytes = match &format.encoder {
                        Some(encode) => {
                            encode(&value).map_err(|e| Error::from(std::io::Error::other(e)))?
                        }
                        None => serde_json::to_vec(&value)?,
                    };
                    if format.vary {
                        headers.append(header::VARY, HeaderValue::from_static("Accept"));
                    }
                    let safe =
                        conditional.method == Method::GET || conditional.method == Method::HEAD;
                    let tagged = conditional.etag || headers.contains_key(header::ETAG);
                    if safe && tagged && status == StatusCode::OK {
                        if !headers.contains_key(header::ETAG) {
                            let tag = HeaderValue::from_str(&etag_of(&bytes))?;
                            headers.insert(header::ETAG, tag);
                        }
                        let tag = headers[header::ETAG].to_str().unwrap_or_default();
                        if conditional
                            .if_none_match
                            .is_some_and(|header| etag_matches(&header, tag))
                        {
                            return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
                        }
                    }
                    content_type(&mut headers, &format.mime);
                    Body::from(bytes)
                }
                _ => Body::empty(),
            }
        }
        Payload::Bytes(file) => {
            content_type(
                &mut headers,
                file.content_type
                    .as_deref()
                    .unwrap_or("application/octet-stream"),
            );
            Body::from(file.data)
        }
        Payload::Stream(body) => {
            content_type(&mut headers, "application/octet-stream");
            body
        }
        Payload::Events(body) => {
            content_type(&mut headers, "text/event-stream");
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
            body
        }
    };
    Ok((status, headers, body).into_response())
}
