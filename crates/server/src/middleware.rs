//! Middleware. CORS and gzip come from `tower-http`, wrapped with [`from_layer`].

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::IntoResponse;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kiban_logging::{Channel, Severity};
use tokio::sync::Semaphore;
use tokio::time::Instant;
use tower::util::BoxCloneSyncService;
use tower::{Layer, ServiceExt};
pub use tower_http::compression::CompressionLayer;
pub use tower_http::cors::{AllowOrigin, Any, CorsLayer};

use crate::{Error, bearer_token};

pub type Request = axum::extract::Request;
pub type Response = axum::response::Response;
pub type Service = BoxCloneSyncService<Request, Response, Infallible>;
pub type Middleware = Arc<dyn Fn(Service) -> Service + Send + Sync>;

/// The address of the client's connection, in the request extensions.
#[derive(Debug, Clone, Copy)]
pub struct Peer(pub SocketAddr);

/// Marks a request that came over TLS.
#[derive(Clone, Copy)]
pub(crate) struct Tls;

/// The route that answered, such as `GET /users/{id}`, in the response extensions.
#[derive(Debug, Clone)]
pub struct RouteLabel(pub Arc<str>);

/// The id set by [`request_id`], in the request extensions.
#[derive(Debug, Clone)]
pub struct RequestId(pub String);

/// The rest of the request pipeline.
pub struct Next(Service);

impl Next {
    pub async fn run(self, request: Request) -> Response {
        call(self.0, request).await
    }
}

pub(crate) async fn call(service: Service, request: Request) -> Response {
    match service.oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    }
}

/// A service from an async function, for [`Api::handle`](crate::Api::handle).
pub fn service_fn<F, Fut>(f: F) -> Service
where
    F: Fn(Request) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    Service::new(tower::service_fn(move |request| {
        let response = f(request);
        async move { Ok::<_, Infallible>(response.await) }
    }))
}

/// Middleware from an async function.
pub fn from_fn<F, Fut>(f: F) -> Middleware
where
    F: Fn(Request, Next) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    Arc::new(move |inner: Service| {
        let f = f.clone();
        service_fn(move |request| f(request, Next(inner.clone())))
    })
}

/// Middleware from any `tower` layer.
pub fn from_layer<L>(layer: L) -> Middleware
where
    L: Layer<Service> + Send + Sync + 'static,
    L::Service: tower::Service<Request, Error = Infallible> + Clone + Send + Sync + 'static,
    <L::Service as tower::Service<Request>>::Response: IntoResponse,
    <L::Service as tower::Service<Request>>::Future: Send + 'static,
{
    Arc::new(move |inner| {
        Service::new(layer.layer(inner).map_response(IntoResponse::into_response))
    })
}

pub(crate) fn random_hex() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("the operating system has a random generator");
    format!("{:032x}", u128::from_ne_bytes(bytes))
}

/// Gives every request an id in `X-Request-ID`. A printable incoming one of up to 128 characters
/// is kept unless `trust_incoming` is false.
pub fn request_id(trust_incoming: bool) -> Middleware {
    let name = HeaderName::from_static("x-request-id");
    from_fn(move |mut request: Request, next: Next| {
        let name = name.clone();
        async move {
            let incoming = request
                .headers()
                .get(&name)
                .and_then(|value| value.to_str().ok())
                .filter(|id| trust_incoming && valid_id(id))
                .map(str::to_owned);
            let id = incoming.unwrap_or_else(random_hex);
            let value = HeaderValue::from_str(&id).expect("the id is printable ASCII");
            request.headers_mut().insert(&name, value.clone());
            request.extensions_mut().insert(RequestId(id));
            let mut response = next.run(request).await;
            response.headers_mut().insert(name, value);
            response
        }
    })
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic())
}

/// Logs one line per request.
pub fn request_log(channel: Arc<Channel>) -> Middleware {
    from_fn(move |request: Request, next: Next| {
        let channel = channel.clone();
        async move {
            let start = Instant::now();
            let method = request.method().clone();
            let path = request.uri().path().to_owned();
            let id = request.extensions().get::<RequestId>().cloned();
            let remote = request.extensions().get::<Peer>().copied();
            let response = next.run(request).await;
            let status = response.status().as_u16();
            let severity = if status >= 500 {
                Severity::Error
            } else {
                Severity::Info
            };
            channel.log_fmt(
                severity,
                format_args!(
                    "{method} {path:?} {status} {:?}{}{}",
                    start.elapsed(),
                    remote.map_or(String::new(), |peer| format!(" remote={}", peer.0)),
                    id.map_or(String::new(), |id| format!(" request_id={}", id.0)),
                ),
            );
            response
        }
    })
}

/// Answers 503 when the rest of the pipeline takes longer than `limit`.
pub fn timeout(limit: Duration) -> Middleware {
    from_fn(move |request, next: Next| async move {
        tokio::time::timeout(limit, next.run(request))
            .await
            .unwrap_or_else(|_| {
                Error::new(StatusCode::SERVICE_UNAVAILABLE, "Request timed out.").into_response()
            })
    })
}

#[derive(Debug, Clone, Default)]
pub struct SecureHeaders {
    pub content_security_policy: Option<String>,
    pub hsts_max_age: Option<Duration>,
    pub hsts_include_subdomains: bool,
}

/// `nosniff`, `X-Frame-Options: DENY` and `Referrer-Policy: no-referrer`, plus what `config` adds.
/// A header that the handler set is left alone.
pub fn secure_headers(config: SecureHeaders) -> Middleware {
    let mut headers = vec![
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        (header::X_FRAME_OPTIONS, "DENY".to_owned()),
        (header::REFERRER_POLICY, "no-referrer".to_owned()),
    ];
    if let Some(policy) = config.content_security_policy {
        headers.push((header::CONTENT_SECURITY_POLICY, policy));
    }
    if let Some(age) = config.hsts_max_age {
        let mut value = format!("max-age={}", age.as_secs());
        if config.hsts_include_subdomains {
            value.push_str("; includeSubDomains");
        }
        headers.push((header::STRICT_TRANSPORT_SECURITY, value));
    }
    let headers: Arc<[_]> = headers
        .into_iter()
        .map(|(name, value)| {
            let value = HeaderValue::from_str(&value).expect("security header values are ASCII");
            (name, value)
        })
        .collect();
    from_fn(move |request, next: Next| {
        let headers = headers.clone();
        async move {
            let mut response = next.run(request).await;
            for (name, value) in headers.iter() {
                response
                    .headers_mut()
                    .entry(name)
                    .or_insert_with(|| value.clone());
            }
            response
        }
    })
}

/// Requires a bearer token that `verify` accepts. What it returns is an
/// [`Extension`](crate::Extension) of the handler.
pub fn bearer<F, Fut, T>(verify: F) -> Middleware
where
    F: Fn(String) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Result<T, Error>> + Send + 'static,
    T: Clone + Send + Sync + 'static,
{
    from_fn(move |request: Request, next: Next| {
        let verify = verify.clone();
        async move {
            let (mut parts, body) = request.into_parts();
            let Some(token) = bearer_token(&parts.headers).map(str::to_owned) else {
                let error = Error::unauthorized("Missing bearer token.");
                return challenge(error, HeaderValue::from_static("Bearer"));
            };
            match verify(token).await {
                Ok(identity) => {
                    parts.extensions.insert(identity);
                    next.run(Request::from_parts(parts, body)).await
                }
                Err(error) => challenge(
                    opaque(error, "Invalid bearer token."),
                    HeaderValue::from_static("Bearer error=\"invalid_token\""),
                ),
            }
        }
    })
}

/// Requires a user and password that `verify` accepts, as [`bearer`] does for a token. Compare
/// secrets in constant time, and only use it over HTTPS.
pub fn basic_auth<F, Fut, T>(realm: &str, verify: F) -> Middleware
where
    F: Fn(String, String) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Result<T, Error>> + Send + 'static,
    T: Clone + Send + Sync + 'static,
{
    assert!(!realm.contains(['"', '\\']), "the realm is put in quotes");
    let value = HeaderValue::from_str(&format!("Basic realm=\"{realm}\", charset=\"UTF-8\""))
        .expect("the realm is printable ASCII");
    from_fn(move |request: Request, next: Next| {
        let verify = verify.clone();
        let value = value.clone();
        async move {
            let (mut parts, body) = request.into_parts();
            let Some((user, password)) = basic_credentials(&parts.headers) else {
                return challenge(Error::unauthorized("Missing credentials."), value);
            };
            match verify(user, password).await {
                Ok(identity) => {
                    parts.extensions.insert(identity);
                    next.run(Request::from_parts(parts, body)).await
                }
                Err(error) => challenge(opaque(error, "Invalid credentials."), value),
            }
        }
    })
}

fn basic_credentials(headers: &HeaderMap) -> Option<(String, String)> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, encoded) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok()?;
    let (user, password) = decoded.split_once(':')?;
    Some((user.to_owned(), password.to_owned()))
}

// The text of an internal error, such as a database one, must not reach the client.
fn opaque(error: Error, detail: &str) -> Error {
    if error.source_error().is_some() {
        Error::unauthorized(detail)
    } else {
        error
    }
}

fn challenge(error: Error, value: HeaderValue) -> Response {
    let unauthorized = error.status() == StatusCode::UNAUTHORIZED;
    let mut response = error.into_response();
    if unauthorized {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

/// Behind a proxy, makes [`Peer`] the client's address, taken from `X-Forwarded-For`. Only what a
/// `trusted` address says is believed. Add it before `rate_limit` and `request_log`. It does nothing
/// on a Unix socket, which has no `Peer`.
pub fn real_ip(trusted: impl Fn(IpAddr) -> bool + Send + Sync + 'static) -> Middleware {
    let trusted = Arc::new(trusted);
    from_fn(move |mut request: Request, next: Next| {
        if let Some(Peer(peer)) = request.extensions().get::<Peer>().copied() {
            let from = peer.ip().to_canonical();
            let client = forwarded_client(from, request.headers(), trusted.as_ref());
            if client != from {
                request
                    .extensions_mut()
                    .insert(Peer(SocketAddr::new(client, 0)));
            }
        }
        next.run(request)
    })
}

// Each proxy appends the address it saw, so the list is read from the right.
fn forwarded_client(peer: IpAddr, headers: &HeaderMap, trusted: &dyn Fn(IpAddr) -> bool) -> IpAddr {
    let mut client = peer;
    for value in headers.get_all("x-forwarded-for").iter().rev() {
        let Ok(value) = value.to_str() else {
            break;
        };
        for hop in value.rsplit(',').map(str::trim) {
            if !trusted(client) {
                return client;
            }
            let parsed = hop
                .parse::<IpAddr>()
                .or_else(|_| hop.parse::<SocketAddr>().map(|address| address.ip()));
            let Ok(address) = parsed else {
                return client;
            };
            client = address.to_canonical();
        }
    }
    client
}

/// Answers 421 unless `Host`, without its port, is one of `hosts`, which stops DNS rebinding. Write
/// an IPv6 address in brackets.
pub fn allowed_hosts(hosts: impl IntoIterator<Item = impl Into<String>>) -> Middleware {
    let hosts: Arc<[String]> = hosts.into_iter().map(Into::into).collect();
    from_fn(move |request: Request, next: Next| {
        let hosts = hosts.clone();
        async move {
            let mut values = request.headers().get_all(header::HOST).iter();
            let allowed = match (values.next(), values.next()) {
                (Some(value), None) => value
                    .to_str()
                    .ok()
                    .filter(|host| !host.contains('@'))
                    .and_then(|host| host.parse::<Authority>().ok())
                    .is_some_and(|authority| {
                        hosts
                            .iter()
                            .any(|host| host.eq_ignore_ascii_case(authority.host()))
                    }),
                _ => false,
            };
            if !allowed {
                return Error::new(StatusCode::MISDIRECTED_REQUEST, "Unknown host.")
                    .into_response();
            }
            next.run(request).await
        }
    })
}

/// Answers 403 to a browser's writing request from another origin, which stops CSRF against cookie
/// logins. `trusted` lists origins to let through, such as `https://app.example.com`. Clients other
/// than browsers send neither `Sec-Fetch-Site` nor `Origin`, and pass.
pub fn cross_origin_protection(trusted: impl IntoIterator<Item = impl Into<String>>) -> Middleware {
    let trusted: Arc<[String]> = trusted.into_iter().map(Into::into).collect();
    from_fn(move |request: Request, next: Next| {
        let trusted = trusted.clone();
        async move {
            if !same_origin(&request, &trusted) {
                return Error::forbidden("Cross-origin request refused.").into_response();
            }
            next.run(request).await
        }
    })
}

fn same_origin(request: &Request, trusted: &[String]) -> bool {
    if [Method::GET, Method::HEAD, Method::OPTIONS].contains(request.method()) {
        return true;
    }
    let text = |name| {
        request
            .headers()
            .get(name)
            .map(|value: &HeaderValue| value.to_str().unwrap_or_default())
    };
    let origin = text(header::ORIGIN);
    if origin.is_some_and(|origin| trusted.iter().any(|known| known == origin)) {
        return true;
    }
    match text(HeaderName::from_static("sec-fetch-site")) {
        Some(site) => site == "same-origin" || site == "none",
        // Older browsers only send `Origin`.
        None => origin.is_none_or(|origin| {
            origin
                .split_once("://")
                .is_some_and(|(_, authority)| Some(authority) == text(header::HOST))
        }),
    }
}

/// Answers 503 at once when `max` requests are already being handled. The routes it covers share
/// the count.
// shortcut: a streamed body no longer counts once its response has started. Tie the permit to the
// body if long downloads must count.
pub fn concurrency_limit(max: usize) -> Middleware {
    assert!(max > 0, "max must be above 0");
    let permits = Arc::new(Semaphore::new(max));
    from_fn(move |request, next: Next| {
        let permit = permits.clone().try_acquire_owned();
        async move {
            let Ok(_permit) = permit else {
                let mut response = Error::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Too many requests at once.",
                )
                .into_response();
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
                return response;
            };
            next.run(request).await
        }
    })
}

/// Traces requests, on top of whatever tracing library is in use.
pub trait Tracer: Send + Sync + 'static {
    /// Runs before routing. Return `None` to not trace a request.
    fn start(&self, request: &mut Request) -> Option<Box<dyn Span>>;
}

pub trait Span: Send {
    /// `route` is the matched pattern, or `unrouted`.
    fn end(self: Box<Self>, route: &str, status: StatusCode);
}

pub fn trace(tracer: impl Tracer) -> Middleware {
    let tracer = Arc::new(tracer);
    from_fn(move |mut request: Request, next: Next| {
        let tracer = tracer.clone();
        async move {
            let span = tracer.start(&mut request);
            let response = next.run(request).await;
            if let Some(span) = span {
                let route = response
                    .extensions()
                    .get::<RouteLabel>()
                    .map_or("unrouted", |label| &label.0);
                span.end(route, response.status());
            }
            response
        }
    })
}

type KeyFn = Arc<dyn Fn(&Request) -> Option<String> + Send + Sync>;

#[derive(Clone)]
pub struct RateLimit {
    pub rate: f64,
    /// Requests at once. 0 means `rate` rounded up.
    pub burst: u32,
    pub max_keys: usize,
    key: KeyFn,
}

impl RateLimit {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            burst: 0,
            max_keys: 10_000,
            key: Arc::new(|request| Some(client_key(request))),
        }
    }

    /// Replaces the client address, for example behind a proxy. `None` is not limited.
    pub fn key(mut self, key: impl Fn(&Request) -> Option<String> + Send + Sync + 'static) -> Self {
        self.key = Arc::new(key);
        self
    }
}

fn client_key(request: &Request) -> String {
    let Some(peer) = request.extensions().get::<Peer>() else {
        return "unknown".to_owned();
    };
    match peer.0.ip().to_canonical() {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => Ipv6Addr::from(u128::from(ip) & !u128::from(u64::MAX)).to_string(),
    }
}

struct Bucket {
    tokens: f64,
    last: Instant,
}

struct Limiter {
    buckets: HashMap<String, Bucket>,
    swept: Option<Instant>,
}

pub fn rate_limit(config: RateLimit) -> Middleware {
    assert!(
        config.rate.is_finite() && config.rate > 0.0,
        "rate must be a finite number above 0"
    );
    let burst = f64::from(match config.burst {
        0 => config.rate.ceil() as u32,
        burst => burst,
    })
    .max(1.0);
    let limiter = Arc::new(Mutex::new(Limiter {
        buckets: HashMap::new(),
        swept: None,
    }));
    from_fn(move |request: Request, next: Next| {
        let wait = (config.key)(&request).and_then(|key| {
            limiter
                .lock()
                .unwrap()
                .take(key, config.rate, burst, config.max_keys)
        });
        async move {
            let Some(wait) = wait else {
                return next.run(request).await;
            };
            let mut response =
                Error::new(StatusCode::TOO_MANY_REQUESTS, "You are being rate limited.")
                    .into_response();
            let seconds = wait.ceil() as u64;
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
            response
        }
    })
}

impl Limiter {
    fn take(&mut self, mut key: String, rate: f64, burst: f64, max_keys: usize) -> Option<f64> {
        let now = Instant::now();
        let refilled = |bucket: &Bucket| {
            (bucket.tokens + now.duration_since(bucket.last).as_secs_f64() * rate).min(burst)
        };
        if !self.buckets.contains_key(&key) && self.buckets.len() >= max_keys {
            if self
                .swept
                .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1))
            {
                self.swept = Some(now);
                self.buckets.retain(|_, bucket| refilled(bucket) < burst);
            }
            if self.buckets.len() >= max_keys {
                // New clients share one bucket, so churning addresses can't reset a limited one.
                key = "\0overflow".to_owned();
            }
        }
        let bucket = self.buckets.entry(key).or_insert(Bucket {
            tokens: burst,
            last: now,
        });
        bucket.tokens = refilled(bucket);
        bucket.last = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            return None;
        }
        Some((1.0 - bucket.tokens) / rate)
    }
}
