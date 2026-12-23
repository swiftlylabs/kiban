//! `Idempotency-Key` support: a repeated `POST` or `PATCH` gets the first response again.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody, to_bytes};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::IntoResponse;
use kiban_logging::{Channel, Severity};
use sha2::{Digest, Sha256};
use tokio::time::Instant;

use crate::middleware::{Next, RequestId, from_fn, random_hex};
use crate::{Error, Middleware, Request, Response};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub fingerprint: String,
    pub done: bool,
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Bytes,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Begin {
    Claimed(String),
    Existing(Entry),
}

/// Where keys and responses live. Check an implementation with [`check_store`].
pub trait Store: Send + Sync + 'static {
    /// Atomically claims a free key for `ttl`, or returns what it holds.
    fn begin(
        &self,
        key: &str,
        fingerprint: &str,
        ttl: Duration,
    ) -> impl Future<Output = Result<Begin, Error>> + Send;

    /// Stores the response for `ttl`, only while `claim` still owns the key.
    fn finish(
        &self,
        key: &str,
        claim: &str,
        entry: Entry,
        ttl: Duration,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// Frees the key, only while `claim` still owns it.
    fn release(&self, key: &str, claim: &str) -> impl Future<Output = Result<(), Error>> + Send;
}

struct Held {
    entry: Entry,
    claim: Option<String>,
    expires: Instant,
    size: usize,
}

#[derive(Default)]
struct Memory {
    entries: HashMap<String, Held>,
    order: VecDeque<String>,
    bytes: usize,
}

impl Memory {
    fn remove(&mut self, key: &str) {
        if let Some(held) = self.entries.remove(key) {
            self.bytes -= held.size;
            self.order.retain(|k| k != key);
        }
    }

    fn insert(&mut self, key: String, held: Held) {
        self.bytes += held.size;
        self.order.push_back(key.clone());
        self.entries.insert(key, held);
    }

    // Never an unfinished claim: that would let its request run twice.
    fn evict_oldest(&mut self) -> bool {
        let oldest = self
            .order
            .iter()
            .find(|key| self.entries[*key].claim.is_none())
            .cloned();
        oldest.inspect(|key| self.remove(key)).is_some()
    }

    fn expire(&mut self) {
        let now = Instant::now();
        let gone: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, held)| held.expires <= now)
            .map(|(key, _)| key.clone())
            .collect();
        gone.iter().for_each(|key| self.remove(key));
    }
}

/// A store in the memory of one process.
pub struct MemoryStore {
    pub max_entries: usize,
    pub max_bytes: usize,
    state: Mutex<Memory>,
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self {
            max_entries: 10_000,
            max_bytes: 32 << 20,
            state: Mutex::default(),
        }
    }
}

fn full() -> Error {
    Error::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "The idempotency store is full.",
    )
}

impl Store for MemoryStore {
    async fn begin(&self, key: &str, fingerprint: &str, ttl: Duration) -> Result<Begin, Error> {
        let mut state = self.state.lock().unwrap();
        if let Some(held) = state.entries.get(key)
            && held.expires > Instant::now()
        {
            return Ok(Begin::Existing(held.entry.clone()));
        }
        state.remove(key);
        if state.entries.len() >= self.max_entries {
            state.expire();
        }
        while state.entries.len() >= self.max_entries {
            if !state.evict_oldest() {
                return Err(full());
            }
        }
        let claim = random_hex();
        let entry = Entry {
            fingerprint: fingerprint.to_owned(),
            ..Entry::default()
        };
        state.insert(
            key.to_owned(),
            Held {
                entry,
                claim: Some(claim.clone()),
                expires: Instant::now() + ttl,
                size: 0,
            },
        );
        Ok(Begin::Claimed(claim))
    }

    async fn finish(
        &self,
        key: &str,
        claim: &str,
        mut entry: Entry,
        ttl: Duration,
    ) -> Result<(), Error> {
        let mut state = self.state.lock().unwrap();
        if state.entries.get(key).and_then(|h| h.claim.as_deref()) != Some(claim) {
            return Ok(());
        }
        state.remove(key);
        entry.done = true;
        let headers: usize = entry
            .headers
            .iter()
            .map(|(name, value)| name.as_str().len() + value.len())
            .sum();
        let size = entry.fingerprint.len() + entry.body.len() + headers;
        if size > self.max_bytes {
            return Err(full());
        }
        while state.bytes + size > self.max_bytes {
            if !state.evict_oldest() {
                return Err(full());
            }
        }
        state.insert(
            key.to_owned(),
            Held {
                entry,
                claim: None,
                expires: Instant::now() + ttl,
                size,
            },
        );
        Ok(())
    }

    async fn release(&self, key: &str, claim: &str) -> Result<(), Error> {
        let mut state = self.state.lock().unwrap();
        if state.entries.get(key).and_then(|h| h.claim.as_deref()) == Some(claim) {
            state.remove(key);
        }
        Ok(())
    }
}

type ScopeFn = Arc<dyn Fn(&Request) -> String + Send + Sync>;

pub struct Config<S> {
    pub store: S,
    pub ttl: Duration,
    /// How long an unfinished request holds its key. Keep it above the longest request.
    pub lock_ttl: Duration,
    pub max_body: usize,
    /// Who a key belongs to. By default a hash of `Authorization`, `Cookie` and `Host`.
    pub scope: Option<ScopeFn>,
    pub log: Option<Arc<Channel>>,
}

impl<S: Store> Config<S> {
    pub fn new(store: S) -> Self {
        Self {
            store,
            ttl: Duration::from_secs(24 * 60 * 60),
            lock_ttl: Duration::from_secs(5 * 60),
            max_body: 1 << 20,
            scope: None,
            log: None,
        }
    }
}

// Lengths keep `["ab", "c"]` and `["a", "bc"]` apart.
fn digest(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn default_scope(request: &Request) -> String {
    let value = |name| {
        request
            .headers()
            .get(name)
            .map_or(&[][..], HeaderValue::as_bytes)
    };
    digest(&[
        value(header::AUTHORIZATION),
        value(header::COOKIE),
        value(header::HOST),
    ])
}

// These belong to the request at hand, not to the one that is replayed.
fn replayed(name: &HeaderName) -> bool {
    let name = name.as_str();
    !name.starts_with("access-control-")
        && ![
            "set-cookie",
            "vary",
            "x-request-id",
            "connection",
            "keep-alive",
            "proxy-authenticate",
            "proxy-authorization",
            "te",
            "trailer",
            "transfer-encoding",
            "upgrade",
        ]
        .contains(&name)
}

// A failed attempt stays retryable.
fn cacheable(status: StatusCode) -> bool {
    !status.is_server_error() && ![401, 403, 408, 425, 429].contains(&status.as_u16())
}

pub fn idempotency<S: Store>(config: Config<S>) -> Middleware {
    let config = Arc::new(config);
    from_fn(move |request: Request, next: Next| {
        let config = config.clone();
        async move {
            let key = request.headers().get("idempotency-key").cloned();
            let writes = [Method::POST, Method::PATCH].contains(request.method());
            let Some(key) = key.filter(|key| writes && !key.is_empty()) else {
                return next.run(request).await;
            };
            guard(config, key, request, next)
                .await
                .unwrap_or_else(IntoResponse::into_response)
        }
    })
}

async fn guard<S: Store>(
    config: Arc<Config<S>>,
    key: HeaderValue,
    request: Request,
    next: Next,
) -> Result<Response, Error> {
    if key.len() > 255 {
        return Err(Error::bad_request(
            "Idempotency key is longer than 255 characters.",
        ));
    }
    let scope = config
        .scope
        .as_ref()
        .map_or_else(|| default_scope(&request), |scope| scope(&request));
    let store_key = format!(
        "{}:{}",
        digest(&[scope.as_bytes()]),
        String::from_utf8_lossy(key.as_bytes())
    );
    let (parts, body) = request.into_parts();
    let body = to_bytes(body, config.max_body)
        .await
        .map_err(|_| Error::new(StatusCode::PAYLOAD_TOO_LARGE, "Request body too large."))?;
    let encoding = parts
        .headers
        .get(header::ACCEPT_ENCODING)
        .map_or(&[][..], HeaderValue::as_bytes);
    let target = parts.uri.path_and_query().map_or("", |p| p.as_str());
    let fingerprint = digest(&[
        parts.method.as_str().as_bytes(),
        target.as_bytes(),
        encoding,
        &body,
    ]);

    let begun = config
        .store
        .begin(&store_key, &fingerprint, config.lock_ttl)
        .await
        .map_err(|error| {
            log(&config, "begin", &error);
            Error::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "Idempotency store unavailable.",
            )
        })?;
    let claim = match begun {
        Begin::Claimed(claim) => claim,
        Begin::Existing(entry) if entry.fingerprint != fingerprint => {
            return Err(Error::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Idempotency key was already used for a different request.",
            ));
        }
        Begin::Existing(entry) if !entry.done => {
            return Err(Error::conflict(
                "A request with this idempotency key is still in progress.",
            ));
        }
        Begin::Existing(entry) => {
            let mut response = Response::new(Body::from(entry.body));
            *response.status_mut() = StatusCode::from_u16(entry.status).unwrap_or(StatusCode::OK);
            *response.headers_mut() = entry.headers;
            response
                .headers_mut()
                .insert("idempotent-replayed", HeaderValue::from_static("true"));
            if let Some(id) = parts.extensions.get::<RequestId>()
                && let Ok(id) = HeaderValue::from_str(&id.0)
            {
                response.headers_mut().insert("x-request-id", id);
            }
            return Ok(response);
        }
    };

    let request = Request::from_parts(parts, Body::from(body));
    // Its own task, so that a client that goes away cannot stop the work halfway and leave the
    // key free to run it again.
    let task = tokio::spawn(async move {
        let response = next.run(request).await;
        let (parts, body) = response.into_parts();
        // shortcut: only bodies of a known size are stored, so a streamed response can be
        // repeated. Tee the stream into the store if that matters.
        let small = body
            .size_hint()
            .exact()
            .is_some_and(|size| size <= config.max_body as u64);
        if !cacheable(parts.status) || !small {
            if let Err(error) = config.store.release(&store_key, &claim).await {
                log(&config, "release", &error);
            }
            return Response::from_parts(parts, body);
        }
        let body = match to_bytes(body, config.max_body).await {
            Ok(body) => body,
            Err(error) => {
                let _ = config.store.release(&store_key, &claim).await;
                return Error::from(error).into_response();
            }
        };
        let mut headers = HeaderMap::new();
        for (name, value) in &parts.headers {
            if replayed(name) {
                headers.append(name.clone(), value.clone());
            }
        }
        let entry = Entry {
            fingerprint,
            done: true,
            status: parts.status.as_u16(),
            headers,
            body: body.clone(),
        };
        if let Err(error) = config
            .store
            .finish(&store_key, &claim, entry, config.ttl)
            .await
        {
            log(&config, "finish", &error);
        }
        Response::from_parts(parts, Body::from(body))
    });
    // A panic leaves the claim to expire on its own, and continues into the recovery layer.
    match task.await {
        Ok(response) => Ok(response),
        Err(failed) => std::panic::resume_unwind(failed.into_panic()),
    }
}

fn log<S>(config: &Config<S>, operation: &str, error: &Error) {
    if let Some(channel) = &config.log {
        channel.log_fmt(
            Severity::Error,
            format_args!("idempotency store failed to {operation}: {error}"),
        );
    }
}

/// Panics unless the store behaves. Each call of `empty_store` must return one without keys.
/// It sleeps a few hundred milliseconds for the expiry cases.
pub async fn check_store<S: Store>(empty_store: impl Fn() -> S) {
    let long = Duration::from_secs(60);
    let short = Duration::from_millis(100);
    let claim = |begun: Result<Begin, Error>| match begun.expect("begin") {
        Begin::Claimed(claim) => claim,
        other => panic!("expected a claim, got {other:?}"),
    };
    let existing = |begun: Result<Begin, Error>| match begun.expect("begin") {
        Begin::Existing(entry) => entry,
        other => panic!("expected an entry, got {other:?}"),
    };
    let done = Entry {
        fingerprint: "f".to_owned(),
        done: true,
        status: 201,
        headers: HeaderMap::from_iter([(header::LOCATION, HeaderValue::from_static("/1"))]),
        body: Bytes::from_static(b"{}"),
    };

    let store = Arc::new(empty_store());
    let first = claim(store.begin("k", "f", long).await);
    assert!(!existing(store.begin("k", "f", long).await).done);
    store
        .finish("k", "not the claim", done.clone(), long)
        .await
        .expect("finish");
    assert!(!existing(store.begin("k", "f", long).await).done);
    store.release("k", "not the claim").await.expect("release");
    existing(store.begin("k", "f", long).await);
    store
        .finish("k", &first, done.clone(), long)
        .await
        .expect("finish");
    assert_eq!(existing(store.begin("k", "f", long).await), done);
    store.release("missing", "claim").await.expect("release");

    let tasks: Vec<_> = (0..64)
        .map(|_| {
            let store = store.clone();
            tokio::spawn(async move { store.begin("race", "f", long).await })
        })
        .collect();
    let mut claims = 0;
    for task in tasks {
        if let Begin::Claimed(_) = task.await.expect("task").expect("begin") {
            claims += 1;
        }
    }
    assert_eq!(claims, 1, "concurrent callers must not both get a claim");

    let stale = claim(store.begin("lapsed", "f", short).await);
    tokio::time::sleep(short * 3).await;
    let fresh = claim(store.begin("lapsed", "f", long).await);
    store
        .finish("lapsed", &stale, done.clone(), long)
        .await
        .expect("finish");
    store.release("lapsed", &stale).await.expect("release");
    assert!(!existing(store.begin("lapsed", "f", long).await).done);
    store
        .finish("lapsed", &fresh, done.clone(), short)
        .await
        .expect("finish");
    tokio::time::sleep(short * 3).await;
    claim(store.begin("lapsed", "f", long).await);
}
