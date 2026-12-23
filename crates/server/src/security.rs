use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::Arc;

use axum::http::{HeaderMap, HeaderValue, StatusCode, header, request};
use axum::response::IntoResponse;
use futures_util::future::BoxFuture;
use kiban_logging::{Channel, Severity};
use serde_json::{Value, json};

use crate::middleware::Next;
use crate::{Error, Middleware, Request, middleware};

/// Schemes that must all pass, each with the scopes it has to grant.
pub type Requirement = BTreeMap<String, Vec<String>>;

type Verify = Arc<
    dyn Fn(request::Parts, Vec<String>) -> BoxFuture<'static, Result<request::Parts, Error>>
        + Send
        + Sync,
>;

#[derive(Clone)]
pub struct Scheme {
    pub(crate) spec: Value,
    pub(crate) challenge: Option<String>,
    verify: Verify,
}

impl Scheme {
    /// `spec` is the OpenAPI security scheme object. `verify` returns the request, with whatever it
    /// added to the extensions, or an error.
    pub fn new<F, Fut>(spec: Value, verify: F) -> Self
    where
        F: Fn(request::Parts, Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<request::Parts, Error>> + Send + 'static,
    {
        Self {
            spec,
            challenge: None,
            verify: Arc::new(move |parts, scopes| Box::pin(verify(parts, scopes))),
        }
    }

    /// A bearer token. What `verify` returns for it is an [`Extension`](crate::Extension) of the
    /// handler. It gets the scopes of the route, which it has to check.
    pub fn bearer<F, Fut, T>(verify: F) -> Self
    where
        F: Fn(String, Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<T, Error>> + Send + 'static,
        T: Clone + Send + Sync + 'static,
    {
        let verify = Arc::new(verify);
        let spec = json!({ "type": "http", "scheme": "bearer" });
        Self::new(spec, move |mut parts, scopes| {
            let token = bearer_token(&parts.headers).map(str::to_owned);
            let verify = verify.clone();
            async move {
                let token = token.ok_or_else(|| Error::unauthorized("Missing bearer token."))?;
                let identity = verify(token, scopes).await?;
                parts.extensions.insert(identity);
                Ok(parts)
            }
        })
        .challenge("Bearer")
    }

    pub fn challenge(mut self, challenge: impl Into<String>) -> Self {
        self.challenge = Some(challenge.into());
        self
    }
}

/// The token of an `Authorization: Bearer` header.
pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    Some(token.trim()).filter(|t| scheme.eq_ignore_ascii_case("bearer") && !t.is_empty())
}

/// Panics on a name nobody registered, and on an alternative that would let everyone past an
/// enforced one.
pub(crate) fn check(
    at: &str,
    requirements: &[Requirement],
    schemes: &HashMap<String, Scheme>,
    documented: &serde_json::Map<String, Value>,
) {
    let (mut enforced, mut open) = (false, false);
    for requirement in requirements {
        let mut any = false;
        for name in requirement.keys() {
            assert!(
                schemes.contains_key(name) || documented.contains_key(name),
                "{at}: security scheme {name:?} is not registered (call scheme or bearer_auth first)"
            );
            any |= schemes.contains_key(name);
        }
        enforced |= any;
        open |= !any;
    }
    assert!(
        !(enforced && open),
        "{at}: an alternative made only of documentation-only schemes (or empty) would let every \
         request through next to an enforced one"
    );
}

pub(crate) fn enforce(
    requirements: &[Requirement],
    schemes: &HashMap<String, Scheme>,
    log: Arc<Channel>,
) -> Option<Middleware> {
    let alternatives: Vec<Vec<(Scheme, Vec<String>)>> = requirements
        .iter()
        .map(|requirement| {
            requirement
                .iter()
                .filter_map(|(name, scopes)| Some((schemes.get(name)?.clone(), scopes.clone())))
                .collect()
        })
        .filter(|alternative: &Vec<_>| !alternative.is_empty())
        .collect();
    if alternatives.is_empty() {
        return None;
    }
    let alternatives = Arc::new(alternatives);
    Some(middleware::from_fn(move |request: Request, next: Next| {
        let alternatives = alternatives.clone();
        let log = log.clone();
        async move {
            let (parts, body) = request.into_parts();
            let mut failure: Option<Error> = None;
            let mut challenge = None;
            'alternatives: for alternative in alternatives.iter() {
                let mut verified = parts.clone();
                for (scheme, scopes) in alternative {
                    match (scheme.verify)(verified, scopes.clone()).await {
                        Ok(next_parts) => verified = next_parts,
                        Err(error) => {
                            challenge = challenge.or_else(|| scheme.challenge.clone());
                            if failure.is_none() || error.status() == StatusCode::FORBIDDEN {
                                failure = Some(error);
                            }
                            continue 'alternatives;
                        }
                    }
                }
                return next.run(Request::from_parts(verified, body)).await;
            }
            let mut error = failure.unwrap_or_else(|| Error::unauthorized(""));
            if let Some(source) = error.source_error() {
                log.log_fmt(
                    Severity::Warning,
                    format_args!("credential check failed: {source}"),
                );
                error = Error::unauthorized("Missing or invalid credentials.");
            }
            let mut response = error.into_response();
            if let Some(value) = challenge.and_then(|c| HeaderValue::from_str(&c).ok()) {
                response
                    .headers_mut()
                    .insert(header::WWW_AUTHENTICATE, value);
            }
            response
        }
    }))
}
