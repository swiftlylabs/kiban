//! Static files, a reverse proxy and health checks, mounted with [`Api::handle`](crate::Api::handle).

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::IntoResponse;
use futures_util::future::BoxFuture;
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::rt::{TokioExecutor, TokioIo};
use percent_encoding::percent_decode_str;
use serde_json::json;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::middleware::{Peer, Tls, service_fn};
use crate::{Error, Request, Response, Service};

#[derive(Debug, Clone, Default)]
pub struct StaticConfig {
    pub spa: bool,
    /// A prefix of content-hashed files, cached for a year. Such as `/assets/`.
    pub immutable: Option<String>,
}

#[derive(Clone)]
enum Source {
    Directory(Arc<PathBuf>),
    Embedded(&'static [(&'static str, &'static [u8])]),
}

enum Found {
    File(String),
    Directory,
    Nothing,
}

// Dotfiles, except `.well-known`.
fn hidden(path: &str) -> bool {
    path.split('/')
        .any(|segment| segment.starts_with('.') && segment != ".well-known")
}

impl Source {
    // `path` has no leading slash, and no `.` or `..` segments.
    async fn find(&self, path: &str) -> Found {
        match self {
            Self::Embedded(files) => {
                if files.iter().any(|(name, _)| *name == path) {
                    Found::File(path.to_owned())
                } else if path.is_empty()
                    || files.iter().any(|(name, _)| {
                        name.strip_prefix(path)
                            .is_some_and(|rest| rest.starts_with('/'))
                    })
                {
                    Found::Directory
                } else {
                    Found::Nothing
                }
            }
            Self::Directory(root) => {
                let Ok(real) = tokio::fs::canonicalize(root.join(path)).await else {
                    return Found::Nothing;
                };
                // Checking the real path refuses links that leave the folder or lead to a
                // dotfile, and Windows short names such as `ENV~1`.
                let Ok(inside) = real.strip_prefix(root.as_ref()) else {
                    return Found::Nothing;
                };
                let inside = inside.to_string_lossy().replace('\\', "/");
                if hidden(&inside) {
                    return Found::Nothing;
                }
                match tokio::fs::metadata(&real).await {
                    Ok(data) if data.is_dir() => Found::Directory,
                    Ok(data) if data.is_file() => Found::File(inside),
                    _ => Found::Nothing,
                }
            }
        }
    }

    async fn serve(&self, path: &str, request: Request) -> Response {
        match self {
            Self::Embedded(files) => {
                let data = files
                    .iter()
                    .find(|(name, _)| *name == path)
                    .map_or(&[][..], |(_, data)| data);
                let mime = mime_guess::from_path(path).first_or_octet_stream();
                ([(header::CONTENT_TYPE, mime.as_ref())], data).into_response()
            }
            Self::Directory(root) => match ServeFile::new(root.join(path)).oneshot(request).await {
                Ok(response) => response.into_response(),
                Err(never) => match never {},
            },
        }
    }
}

/// Files from a folder, or from the program itself.
pub struct Files(Source);

impl Files {
    pub fn directory(path: impl AsRef<Path>) -> io::Result<Self> {
        let root = std::fs::canonicalize(path)?;
        Ok(Self(Source::Directory(Arc::new(root))))
    }

    pub fn embedded(files: &'static [(&'static str, &'static [u8])]) -> Self {
        Self(Source::Embedded(files))
    }
}

fn not_found() -> Response {
    Error::not_found("").into_response()
}

// The decoded path without its leading slash, when it stays inside the folder.
fn clean(path: &str) -> Option<String> {
    let decoded = percent_decode_str(path).decode_utf8().ok()?;
    // `\` separates and `:` names a drive or a stream on Windows.
    if decoded.contains(['\0', '\\']) || (cfg!(windows) && decoded.contains(':')) {
        return None;
    }
    let mut segments = Vec::new();
    for segment in decoded.split('/') {
        match segment {
            "" | "." => {}
            ".." => return None,
            segment => segments.push(segment),
        }
    }
    Some(segments.join("/"))
}

async fn serve_static(source: Source, config: StaticConfig, request: Request) -> Response {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        let mut response = Error::new(StatusCode::METHOD_NOT_ALLOWED, "").into_response();
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        return response;
    }
    let url_path = request.uri().path().to_owned();
    let Some(path) = clean(&url_path) else {
        return not_found();
    };
    if hidden(&path) {
        return not_found();
    }
    let index = |folder: &str| {
        if folder.is_empty() {
            "index.html".to_owned()
        } else {
            format!("{folder}/index.html")
        }
    };
    let found = match source.find(&path).await {
        Found::Directory => {
            if !path.is_empty() && !url_path.ends_with('/') {
                let last = url_path.rsplit('/').next().unwrap_or_default();
                // `./` keeps a name with a colon from reading as a scheme.
                let mut location = format!("./{last}/");
                if let Some(query) = request.uri().query() {
                    location = format!("{location}?{query}");
                }
                return (
                    StatusCode::MOVED_PERMANENTLY,
                    [(header::LOCATION, location)],
                )
                    .into_response();
            }
            source.find(&index(&path)).await
        }
        found => found,
    };
    let navigation = request
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|accept| accept.contains("text/html"));
    let last = path.rsplit('/').next().unwrap_or_default();
    let file = match found {
        Found::File(file) => file,
        _ if config.spa && navigation && !last.contains('.') => {
            match source.find("index.html").await {
                Found::File(file) => file,
                _ => return not_found(),
            }
        }
        _ => return not_found(),
    };
    let immutable = config.immutable.as_deref().is_some_and(|prefix| {
        let prefix = format!("{}/", prefix.trim_matches('/'));
        file.starts_with(&prefix)
    });
    let index_page = file
        .rsplit('/')
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("index.html"));
    let mut response = source.serve(&file, request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if index_page {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    } else if immutable {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    }
    response
}

/// Serves files. It never lists folders and hides dotfiles.
pub fn static_files(files: Files, config: StaticConfig) -> Service {
    service_fn(move |request| serve_static(files.0.clone(), config.clone(), request))
}

fn bad_gateway() -> Response {
    Error::new(StatusCode::BAD_GATEWAY, "Upstream unavailable.").into_response()
}

const HOP_BY_HOP: [&str; 8] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

fn strip_hop_by_hop(headers: &mut axum::http::HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|name| name.trim().parse().ok())
        .collect();
    named.iter().for_each(|name| {
        headers.remove(name);
    });
    HOP_BY_HOP.iter().for_each(|name| {
        headers.remove(*name);
    });
}

/// Forwards requests to an `http://` or `https://` server, WebSockets included.
pub fn proxy(target: &str) -> Result<Service, String> {
    let target: Uri = target
        .parse()
        .map_err(|e| format!("proxy target {target:?}: {e}"))?;
    let (Some(scheme @ ("http" | "https")), Some(authority)) =
        (target.scheme_str(), target.authority().cloned())
    else {
        return Err(format!(
            "proxy target {target:?} must be an http:// or https:// URL"
        ));
    };
    let scheme = scheme.to_owned();
    let prefix = target.path().trim_end_matches('/').to_owned();
    let connector = HttpsConnectorBuilder::new()
        .with_provider_and_webpki_roots(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider())
        .map_err(|e| format!("TLS setup: {e}"))?
        .https_or_http()
        .enable_http1()
        .build();
    let client: Client<_, Body> = Client::builder(TokioExecutor::new()).build(connector);

    Ok(service_fn(move |mut request: Request| {
        let client = client.clone();
        let (scheme, authority, prefix) = (scheme.clone(), authority.clone(), prefix.clone());
        async move {
            let path = request.uri().path_and_query().map_or("", |p| p.as_str());
            if !path.starts_with('/') {
                return Error::bad_request("Request target must be a path.").into_response();
            }
            let Ok(uri) = Uri::builder()
                .scheme(scheme.as_str())
                .authority(authority.clone())
                .path_and_query(format!("{prefix}{path}"))
                .build()
            else {
                return Error::bad_request("Invalid request target.").into_response();
            };
            *request.uri_mut() = uri;
            *request.version_mut() = axum::http::Version::HTTP_11;

            let upgrade = request.headers().get(header::UPGRADE).cloned();
            let client_side = upgrade.is_some().then(|| hyper::upgrade::on(&mut request));
            let peer = request.extensions().get::<Peer>().copied();
            let proto = if request.extensions().get::<Tls>().is_some() {
                "https"
            } else {
                "http"
            };
            let headers = request.headers_mut();
            strip_hop_by_hop(headers);
            let host = headers.remove(header::HOST);
            // What the client says about itself is replaced, not extended.
            headers.remove(header::FORWARDED);
            for name in ["x-forwarded-for", "x-forwarded-host", "x-forwarded-proto"] {
                headers.remove(name);
            }
            if let Some(peer) = peer
                && let Ok(value) = HeaderValue::from_str(&peer.0.ip().to_canonical().to_string())
            {
                headers.insert("x-forwarded-for", value);
            }
            if let Some(host) = host {
                headers.insert("x-forwarded-host", host);
            }
            headers.insert("x-forwarded-proto", HeaderValue::from_static(proto));
            if let Some(upgrade) = upgrade {
                headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
                headers.insert(header::UPGRADE, upgrade);
            }

            let sent = tokio::time::timeout(Duration::from_secs(30), client.request(request)).await;
            let Ok(Ok(mut response)) = sent else {
                return bad_gateway();
            };
            if response.status() == StatusCode::SWITCHING_PROTOCOLS {
                let Some(client_side) = client_side else {
                    return bad_gateway();
                };
                let server_side = hyper::upgrade::on(&mut response);
                tokio::spawn(async move {
                    if let (Ok(client), Ok(server)) = tokio::join!(client_side, server_side) {
                        let _ = tokio::io::copy_bidirectional(
                            &mut TokioIo::new(client),
                            &mut TokioIo::new(server),
                        )
                        .await;
                    }
                });
                return response.map(Body::new);
            }
            strip_hop_by_hop(response.headers_mut());
            response.map(Body::new)
        }
    }))
}

pub type Check = Arc<dyn Fn() -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

/// A readiness check. The error is logged by the check, never sent.
pub fn check<F, Fut>(f: F) -> Check
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<(), String>> + Send + 'static,
{
    Arc::new(move || Box::pin(f()))
}

fn health(status: StatusCode, body: serde_json::Value) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body.to_string(),
    )
        .into_response()
}

/// Always 200.
pub fn live() -> Service {
    service_fn(|_| async { health(StatusCode::OK, json!({ "status": "ok" })) })
}

/// Runs the checks together and answers 503 when one fails, panics or takes longer than `limit`.
/// With [`Api::draining`](crate::Api::draining), it answers 503 as soon as a shutdown starts.
pub fn ready(
    limit: Duration,
    checks: impl IntoIterator<Item = (&'static str, Check)>,
    draining: Option<Arc<AtomicBool>>,
) -> Service {
    let checks: Arc<BTreeMap<&'static str, Check>> = Arc::new(checks.into_iter().collect());
    service_fn(move |_| {
        let checks = checks.clone();
        let draining = draining.clone();
        async move {
            if draining.is_some_and(|d| d.load(Ordering::Relaxed)) {
                return health(
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({ "status": "draining" }),
                );
            }
            let running = checks.iter().map(|(name, check)| {
                // A task of its own turns a panic into a failure of this check only.
                let check = check.clone();
                let task = tokio::spawn(async move { check().await });
                let abort = task.abort_handle();
                async move {
                    let state = match tokio::time::timeout(limit, task).await {
                        Ok(Ok(Ok(()))) => "ok",
                        Ok(_) => "failed",
                        Err(_) => {
                            abort.abort();
                            "timeout"
                        }
                    };
                    (*name, state)
                }
            });
            let states: BTreeMap<_, _> = futures_util::future::join_all(running)
                .await
                .into_iter()
                .collect();
            let ok = states.values().all(|state| *state == "ok");
            let mut body = json!({ "status": if ok { "ok" } else { "unavailable" } });
            if !states.is_empty() {
                body["checks"] = json!(states);
            }
            let status = if ok {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            };
            health(status, body)
        }
    })
}
