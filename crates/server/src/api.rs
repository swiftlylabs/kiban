use std::any::Any;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{Extensions, Method, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{MethodFilter, on_service};
use kiban_logging::{Channel, Logger, Severity};
use serde_json::{Map, Value, json};
use tokio_rustls::rustls;
use tower::{ServiceExt, service_fn};
use tower_http::catch_panic::CatchPanicLayer;

use crate::handler::Signature;
use crate::mcp::{self, Tool};
use crate::middleware::{self, RouteLabel, call};
use crate::output::{JSON, Shape};
use crate::route::{Compiled, default_id, operate, plan, schema_of, secured};
use crate::schema::{self, Decoder, Encoder};
use crate::security::{self, Requirement, Scheme};
use crate::{Error, Handler, Middleware, Request, Response, Route, Service, docs, openapi};

/// Which docs page `/docs` serves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Docs {
    #[default]
    Interactive,
    Offline,
    /// No `/docs`, so that another route can have it.
    Off,
}

/// What requests need of the API.
pub(crate) struct Shared {
    pub decoders: BTreeMap<String, Decoder>,
    pub formats: BTreeMap<String, Option<Encoder>>,
    pub states: Extensions,
    pub read_timeout: Duration,
    pub etag: bool,
    pub log: Arc<Channel>,
}

/// The shared state, in the request extensions.
#[derive(Clone)]
pub(crate) struct Context(pub Arc<Shared>);

struct Endpoint {
    route: Route,
    layers: Vec<Middleware>,
    describe: fn(&mut Signature<'_>),
    serve: Box<dyn FnOnce(Arc<Compiled>) -> Service + Send>,
}

struct Mount {
    method: Option<Method>,
    path: String,
    nest: bool,
    layers: Vec<Middleware>,
    security: Option<Vec<Requirement>>,
    service: Service,
}

#[derive(Default)]
struct Documented {
    paths: Map<String, Value>,
    definitions: Map<String, Value>,
    tools: BTreeMap<String, Tool>,
    routes: Vec<(Compiled, Vec<Requirement>)>,
}

macro_rules! verbs {
    ($($name:ident $method:ident,)*) => {$(
        pub fn $name<Args: 'static>(
            &mut self,
            path: &str,
            handler: impl Handler<Args>,
        ) -> &mut Route {
            self.route(Method::$method, path, handler)
        }
    )*};
}

pub struct Api {
    pub description: String,
    pub servers: Vec<(String, String)>,
    pub max_body_bytes: usize,
    /// Tags `GET` responses and answers 304 when the client has them.
    pub etag: bool,
    pub read_timeout: Duration,
    pub header_timeout: Duration,
    pub shutdown_timeout: Duration,
    /// How long to keep serving after shutdown starts, while a load balancer notices.
    pub shutdown_delay: Duration,
    pub tls: Option<Arc<rustls::ServerConfig>>,
    /// Where MCP is served once an operation is a tool. Empty turns it off.
    pub mcp_path: String,
    pub mcp_session_ttl: Option<Duration>,
    pub docs: Docs,
    pub security: Vec<Requirement>,
    title: String,
    version: String,
    formats: BTreeMap<String, Option<Encoder>>,
    decoders: BTreeMap<String, Decoder>,
    schemes: HashMap<String, Scheme>,
    documented: Map<String, Value>,
    states: Extensions,
    endpoints: Vec<Endpoint>,
    mounts: Vec<Mount>,
    layers: Vec<Middleware>,
    logger: Arc<Logger>,
    log: Arc<Channel>,
    draining: Arc<AtomicBool>,
}

impl Api {
    pub fn new(title: impl Into<String>, version: impl Into<String>) -> Self {
        let logger = Arc::new(Logger::default());
        let log = logger.channel("server");
        Self {
            description: String::new(),
            servers: Vec::new(),
            max_body_bytes: 1 << 20,
            etag: false,
            read_timeout: Duration::from_secs(60),
            header_timeout: Duration::from_secs(10),
            shutdown_timeout: Duration::from_secs(10),
            shutdown_delay: Duration::ZERO,
            tls: None,
            mcp_path: "/mcp".to_owned(),
            mcp_session_ttl: None,
            docs: Docs::Interactive,
            security: Vec::new(),
            title: title.into(),
            version: version.into(),
            formats: BTreeMap::from([(JSON.to_owned(), None)]),
            decoders: BTreeMap::new(),
            schemes: HashMap::new(),
            documented: Map::new(),
            states: Extensions::new(),
            endpoints: Vec::new(),
            mounts: Vec::new(),
            layers: Vec::new(),
            logger,
            log,
            draining: Arc::default(),
        }
    }

    /// A value that handlers take as [`State<T>`](crate::State). One of each type.
    pub fn state<T: Clone + Send + Sync + 'static>(&mut self, value: T) {
        self.states.insert(value);
    }

    /// The server logs to its `server` channel. Nothing is printed without a listener.
    pub fn logger(&self) -> &Arc<Logger> {
        &self.logger
    }

    pub fn draining(&self) -> Arc<AtomicBool> {
        self.draining.clone()
    }

    /// Adds middleware around every request but MCP's own endpoint. The first added runs first.
    pub fn layer(&mut self, middleware: Middleware) {
        self.layers.push(middleware);
    }

    /// Adds a response format, picked by `Accept`.
    pub fn format(
        &mut self,
        mime: &str,
        encoder: impl Fn(&Value) -> Result<Vec<u8>, String> + Send + Sync + 'static,
    ) {
        self.formats
            .insert(mime.to_owned(), Some(Arc::new(encoder)));
    }

    /// Adds a request format, picked by `Content-Type`.
    pub fn decoder(
        &mut self,
        mime: &str,
        decoder: impl Fn(&[u8]) -> Result<Value, String> + Send + Sync + 'static,
    ) {
        self.decoders.insert(mime.to_owned(), Arc::new(decoder));
    }

    /// An enforced security scheme.
    pub fn scheme(&mut self, name: &str, scheme: Scheme) {
        self.schemes.insert(name.to_owned(), scheme);
    }

    /// A bearer scheme that is only documented: the check happens in your own middleware.
    pub fn bearer_auth(&mut self, name: &str) {
        self.documented.insert(
            name.to_owned(),
            json!({ "type": "http", "scheme": "bearer" }),
        );
    }

    pub fn group(&mut self, prefix: &str) -> Group<'_> {
        Group {
            prefix: prefix.to_owned(),
            layers: Vec::new(),
            tags: Vec::new(),
            security: None,
            api: self,
        }
    }

    verbs!(get GET, post POST, put PUT, patch PATCH, delete DELETE,);

    pub fn route<Args: 'static>(
        &mut self,
        method: Method,
        path: &str,
        handler: impl Handler<Args>,
    ) -> &mut Route {
        self.add(Route::new(method, path.to_owned()), Vec::new(), handler)
    }

    fn add<Args: 'static, H: Handler<Args>>(
        &mut self,
        route: Route,
        layers: Vec<Middleware>,
        handler: H,
    ) -> &mut Route {
        let index = self.endpoints.len();
        self.endpoints.push(Endpoint {
            route,
            layers,
            describe: H::describe,
            serve: Box::new(move |compiled: Arc<Compiled>| {
                middleware::service_fn(move |request| {
                    operate(request, compiled.clone(), handler.clone())
                })
            }),
        });
        &mut self.endpoints[index].route
    }

    /// Mounts a service at `"/path"` or `"GET /path"`, outside the spec. `"/"` catches whatever no
    /// route claims.
    pub fn handle(&mut self, pattern: &str, service: Service) {
        self.group("").handle(pattern, service);
    }

    /// Mounts a service under a prefix, which it does not see.
    pub fn nest(&mut self, prefix: &str, service: Service) {
        self.group("").nest(prefix, service);
    }

    // Panics on whatever is wrong with a route, so that it shows at startup.
    fn document(&self) -> Documented {
        let mut documented = Documented::default();
        let mut generator = schema::generator();
        let mut ids = HashSet::new();
        let formats: Vec<_> = self.formats.keys().cloned().collect();
        let decoders: Vec<_> = std::iter::once(JSON.to_owned())
            .chain(self.decoders.keys().cloned())
            .collect();
        for endpoint in &self.endpoints {
            let mut route = endpoint.route.clone();
            let at = format!("{} {}", route.method, route.path);
            let security = route
                .security
                .take()
                .unwrap_or_else(|| self.security.clone());
            security::check(&at, &security, &self.schemes, &self.documented);
            route.security = Some(security.clone());
            let id = route
                .id
                .get_or_insert_with(|| default_id(&route.method, &route.path))
                .clone();
            assert!(ids.insert(id.clone()), "{at}: operation id {id} is taken");

            let mut signature = Signature::new(&mut generator, &self.states, &at, &route.path);
            (endpoint.describe)(&mut signature);
            let input = signature.input();
            let Signature {
                shape,
                status,
                headers,
                single_path,
                ..
            } = signature;
            for name in headers {
                if !route.headers.iter().any(|(known, _)| known == name) {
                    route
                        .headers
                        .push(((*name).to_owned(), schema_of::<String>));
                }
            }
            let max_body = route.max_body.unwrap_or(self.max_body_bytes);
            let plan = plan(&input, generator.definitions(), &at, &route.path, max_body);
            let status = route.status.or(status).unwrap_or(match shape {
                Shape::Empty => StatusCode::NO_CONTENT,
                _ => StatusCode::OK,
            });
            let operation = openapi::operation(
                &mut generator,
                &route,
                &input,
                &plan,
                &shape,
                status,
                &formats,
                &decoders,
            );
            let template = route.path.replace("{*", "{");
            let item = documented
                .paths
                .entry(template)
                .or_insert_with(|| json!({}));
            item[route.method.as_str().to_ascii_lowercase()] = operation;
            if route.mcp {
                let tool = Tool::new(&route, &input, &plan, &shape, generator.definitions());
                documented.tools.insert(id, tool);
            }
            let compiled = Compiled {
                empty: matches!(shape, Shape::Empty),
                negotiated: matches!(shape, Shape::Json(_)),
                status,
                single_path,
                plan,
            };
            documented.routes.push((compiled, security));
        }
        documented.definitions = generator.definitions().clone();
        documented
    }

    pub fn spec(&self) -> Value {
        self.spec_of(&self.document())
    }

    fn spec_of(&self, documented: &Documented) -> Value {
        let mut info = json!({ "title": self.title, "version": self.version });
        if !self.description.is_empty() {
            info["description"] = self.description.clone().into();
        }
        let mut spec = json!({ "openapi": "3.1.0", "info": info, "paths": documented.paths });
        if !self.servers.is_empty() {
            spec["servers"] = self
                .servers
                .iter()
                .map(|(url, description)| json!({ "url": url, "description": description }))
                .collect();
        }
        if !self.security.is_empty() {
            spec["security"] = json!(self.security);
        }
        let mut components = Map::new();
        let schemas = schema::reachable(&spec["paths"], &documented.definitions);
        if !schemas.is_empty() {
            components.insert("schemas".to_owned(), schemas.into());
        }
        let mut schemes = self.documented.clone();
        for (name, scheme) in &self.schemes {
            schemes.insert(name.clone(), scheme.spec.clone());
        }
        if !schemes.is_empty() {
            components.insert("securitySchemes".to_owned(), schemes.into());
        }
        spec["components"] = components.into();
        spec
    }

    pub fn spec_json(&self) -> String {
        format!("{:#}\n", self.spec())
    }

    pub fn spec_yaml(&self) -> String {
        openapi::yaml(&self.spec())
    }

    pub fn write_spec(&self, path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        let path = path.as_ref();
        let yaml = path.extension().is_some_and(|e| e == "yaml" || e == "yml");
        std::fs::write(
            path,
            if yaml {
                self.spec_yaml()
            } else {
                self.spec_json()
            },
        )
    }

    fn get_fixed(&mut self, path: &str, mime: &'static str, body: String) {
        let body = axum::body::Bytes::from(body);
        let service = middleware::service_fn(move |_| {
            let body = body.clone();
            async move { ([(header::CONTENT_TYPE, mime)], body).into_response() }
        });
        self.mounts.push(Mount {
            method: Some(Method::GET),
            path: path.to_owned(),
            nest: false,
            layers: Vec::new(),
            security: Some(Vec::new()),
            service,
        });
    }

    /// Finishes the API. Panics on routes that overlap.
    pub fn build(mut self) -> App {
        let mut documented = self.document();
        let spec = self.spec_of(&documented);
        let tools = std::mem::take(&mut documented.tools);
        let mcp = (!self.mcp_path.is_empty() && !tools.is_empty()).then(|| {
            mcp::State::new(
                tools,
                self.title.clone(),
                self.version.clone(),
                self.mcp_path.clone(),
                self.mcp_session_ttl,
                self.max_body_bytes,
            )
        });
        let docs_data = json!(
            mcp.as_ref()
                .map_or_else(|| json!({}), |mcp| json!({ "mcp": mcp.describe() }))
        );
        self.get_fixed("/openapi.json", "application/json", format!("{spec:#}\n"));
        self.get_fixed("/openapi.yaml", "application/yaml", openapi::yaml(&spec));
        self.get_fixed("/docs.json", "application/json", docs_data.to_string());
        match self.docs {
            Docs::Interactive => {
                let page = docs::interactive(&spec, &docs_data);
                self.get_fixed("/docs", "text/html; charset=utf-8", page);
            }
            Docs::Offline => {
                let page = docs::offline(&spec);
                self.get_fixed("/docs", "text/html; charset=utf-8", page);
            }
            Docs::Off => {}
        }

        let shared = Arc::new(Shared {
            decoders: self.decoders,
            formats: self.formats,
            states: self.states,
            read_timeout: self.read_timeout,
            etag: self.etag,
            log: self.log.clone(),
        });

        let not_found = middleware::service_fn(|_| async { Error::not_found("").into_response() });
        let mut router = Router::new();
        let mut fallback = not_found;
        let endpoints = self.endpoints.into_iter().zip(documented.routes);
        for (endpoint, (compiled, security)) in endpoints {
            let limit = DefaultBodyLimit::max(compiled.plan.max_body);
            let service = (endpoint.serve)(Arc::new(compiled));
            self.mounts.push(Mount {
                method: Some(endpoint.route.method),
                path: endpoint.route.path,
                nest: false,
                layers: endpoint.layers,
                security: Some(security),
                service: middleware::from_layer(limit)(service),
            });
        }
        for mount in self.mounts {
            let label = match &mount.method {
                Some(method) => format!("{method} {}", mount.path),
                None => mount.path.clone(),
            };
            let label: Arc<str> = label.into();
            let security = mount.security.unwrap_or_else(|| self.security.clone());
            security::check(&label, &security, &self.schemes, &self.documented);
            let mut service = mount.service;
            if let Some(enforce) = security::enforce(&security, &self.schemes, self.log.clone()) {
                service = enforce(service);
            }
            for layer in mount.layers.iter().rev() {
                service = layer(service);
            }
            let service = Service::new(service.map_response(move |mut response: Response| {
                response.extensions_mut().insert(RouteLabel(label.clone()));
                response
            }));
            router = match mount.method {
                _ if mount.nest && mount.path == "/" => {
                    fallback = service;
                    router
                }
                _ if mount.nest => router.nest_service(&mount.path, service),
                None => router.route_service(&mount.path, service),
                Some(method) => {
                    let filter = MethodFilter::try_from(method)
                        .expect("a route needs one of the standard methods");
                    router.route(&mount.path, on_service(filter, service))
                }
            };
        }
        let router: Router = router
            .fallback_service(fallback)
            .method_not_allowed_fallback(|| async {
                Error::new(StatusCode::METHOD_NOT_ALLOWED, "")
            });

        let log = self.log.clone();
        let recover = move |service: Service| {
            let log = log.clone();
            middleware::from_layer(CatchPanicLayer::custom(
                move |panic: Box<dyn Any + Send>| {
                    let text = panic
                        .downcast_ref::<String>()
                        .map(String::as_str)
                        .or_else(|| panic.downcast_ref::<&str>().copied())
                        .unwrap_or("unknown panic");
                    log.log_fmt(Severity::Error, format_args!("panic: {text}"));
                    Error::new(StatusCode::INTERNAL_SERVER_ERROR, "").into_response()
                },
            ))(service)
        };
        let mut service = recover(Service::new(router));
        for layer in self.layers.iter().rev() {
            service = layer(service);
        }
        service = recover(service);

        let context = Context(shared);
        let inner = service.clone();
        service = Service::new(service_fn(move |mut request: Request| {
            request.extensions_mut().insert(context.clone());
            let inner = inner.clone();
            async move { Ok::<_, Infallible>(call(inner, request).await) }
        }));
        if let Some(mcp) = mcp {
            service = recover(mcp::mount(mcp, service));
        }

        App {
            service,
            tls: self.tls,
            header_timeout: self.header_timeout,
            shutdown_timeout: self.shutdown_timeout,
            shutdown_delay: self.shutdown_delay,
            draining: self.draining,
            logger: self.logger,
        }
    }

    /// Serves on `host:port`, or on a Unix socket as `unix:/path`, until Ctrl+C or SIGTERM.
    pub async fn run(self, address: &str) -> std::io::Result<()> {
        self.build().run(address).await
    }

    pub async fn run_until(
        self,
        address: &str,
        shutdown: impl Future<Output = ()>,
    ) -> std::io::Result<()> {
        self.build().run_until(address, shutdown).await
    }
}

/// Routes that share a prefix, middleware, tags and security.
pub struct Group<'a> {
    api: &'a mut Api,
    prefix: String,
    layers: Vec<Middleware>,
    tags: Vec<String>,
    security: Option<Vec<Requirement>>,
}

impl Group<'_> {
    pub fn group(&mut self, prefix: &str) -> Group<'_> {
        Group {
            prefix: format!("{}{prefix}", self.prefix),
            layers: self.layers.clone(),
            tags: self.tags.clone(),
            security: self.security.clone(),
            api: self.api,
        }
    }

    pub fn layer(&mut self, middleware: Middleware) -> &mut Self {
        self.layers.push(middleware);
        self
    }

    pub fn tag(&mut self, tag: &str) -> &mut Self {
        self.tags.push(tag.to_owned());
        self
    }

    pub fn secured(&mut self, scheme: &str, scopes: &[&str]) -> &mut Self {
        self.security = Some(secured(scheme, scopes));
        self
    }

    verbs!(get GET, post POST, put PUT, patch PATCH, delete DELETE,);

    pub fn route<Args: 'static>(
        &mut self,
        method: Method,
        path: &str,
        handler: impl Handler<Args>,
    ) -> &mut Route {
        let mut route = Route::new(method, format!("{}{path}", self.prefix));
        route.tags = self.tags.clone();
        route.security = self.security.clone();
        self.api.add(route, self.layers.clone(), handler)
    }

    fn mount(&mut self, method: Option<Method>, path: &str, nest: bool, service: Service) {
        self.api.mounts.push(Mount {
            method,
            path: format!("{}{path}", self.prefix),
            nest,
            layers: self.layers.clone(),
            security: self.security.clone(),
            service,
        });
    }

    pub fn handle(&mut self, pattern: &str, service: Service) {
        match pattern.split_once(' ') {
            Some((method, path)) => {
                let method = method.parse().expect("the pattern starts with a method");
                self.mount(Some(method), path, false, service);
            }
            None if pattern == "/" && self.prefix.is_empty() => {
                self.mount(None, pattern, true, service);
            }
            None => self.mount(None, pattern, false, service),
        }
    }

    pub fn nest(&mut self, prefix: &str, service: Service) {
        self.mount(None, prefix, true, service);
    }
}

/// A finished API. Clone it freely.
#[derive(Clone)]
pub struct App {
    service: Service,
    pub(crate) tls: Option<Arc<rustls::ServerConfig>>,
    pub(crate) header_timeout: Duration,
    pub(crate) shutdown_timeout: Duration,
    pub(crate) shutdown_delay: Duration,
    pub(crate) draining: Arc<AtomicBool>,
    logger: Arc<Logger>,
}

impl App {
    pub async fn handle(&self, request: Request) -> Response {
        call(self.service.clone(), request).await
    }

    pub fn service(&self) -> Service {
        self.service.clone()
    }

    pub fn logger(&self) -> &Arc<Logger> {
        &self.logger
    }

    pub fn draining(&self) -> bool {
        self.draining.load(Ordering::Relaxed)
    }
}
