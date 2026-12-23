use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::IntoResponse;
use kiban_logging::Severity;
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::{Map, Value};

use crate::api::Context;
use crate::bind::{BodyPlan, Param, Plan, SECTIONS, bind};
use crate::handler::Bound;
use crate::output::{self, Conditional, Format};
use crate::schema;
use crate::security::Requirement;
use crate::{Error, Handler, Request, Response};

type SchemaFn = fn(&mut SchemaGenerator) -> Value;

pub(crate) fn schema_of<T: JsonSchema>(generator: &mut SchemaGenerator) -> Value {
    generator.subschema_for::<T>().to_value()
}

fn status_code(status: u16) -> StatusCode {
    StatusCode::from_u16(status).unwrap_or_else(|_| panic!("{status} is not an HTTP status"))
}

pub(crate) fn secured(scheme: &str, scopes: &[&str]) -> Vec<Requirement> {
    let scopes = scopes.iter().map(|s| (*s).to_owned()).collect();
    vec![Requirement::from([(scheme.to_owned(), scopes)])]
}

/// How a route is documented and limited, returned by [`Api::get`](crate::Api::get) and friends.
#[derive(Clone)]
pub struct Route {
    pub(crate) method: Method,
    pub(crate) path: String,
    pub(crate) id: Option<String>,
    pub(crate) summary: String,
    pub(crate) description: String,
    pub(crate) tags: Vec<String>,
    pub(crate) deprecated: bool,
    pub(crate) status: Option<StatusCode>,
    pub(crate) max_body: Option<usize>,
    pub(crate) errors: Vec<StatusCode>,
    pub(crate) responses: Vec<(StatusCode, String, Option<SchemaFn>)>,
    pub(crate) headers: Vec<(String, SchemaFn)>,
    pub(crate) security: Option<Vec<Requirement>>,
    pub(crate) mcp: bool,
}

impl Route {
    pub(crate) fn new(method: Method, path: String) -> Self {
        Self {
            method,
            path,
            id: None,
            summary: String::new(),
            description: String::new(),
            tags: Vec::new(),
            deprecated: false,
            status: None,
            max_body: None,
            errors: Vec::new(),
            responses: Vec::new(),
            headers: Vec::new(),
            security: None,
            mcp: false,
        }
    }

    /// The operation ID. The default is like `get-users-by-id`.
    pub fn id(&mut self, id: impl Into<String>) -> &mut Self {
        self.id = Some(id.into());
        self
    }

    pub fn summary(&mut self, summary: impl Into<String>) -> &mut Self {
        self.summary = summary.into();
        self
    }

    pub fn description(&mut self, description: impl Into<String>) -> &mut Self {
        self.description = description.into();
        self
    }

    pub fn tag(&mut self, tag: impl Into<String>) -> &mut Self {
        self.tags.push(tag.into());
        self
    }

    pub fn deprecated(&mut self) -> &mut Self {
        self.deprecated = true;
        self
    }

    pub fn status(&mut self, status: u16) -> &mut Self {
        self.status = Some(status_code(status));
        self
    }

    pub fn max_body(&mut self, bytes: usize) -> &mut Self {
        self.max_body = Some(bytes);
        self
    }

    pub fn error(&mut self, status: u16) -> &mut Self {
        assert!((400..600).contains(&status), "{status} is not 4xx or 5xx");
        self.errors.push(status_code(status));
        self
    }

    /// Lists another response body in the spec. It is documentation only.
    pub fn response<T: JsonSchema>(&mut self, status: u16, description: &str) -> &mut Self {
        self.responses.push((
            status_code(status),
            description.to_owned(),
            Some(schema_of::<T>),
        ));
        self
    }

    pub fn response_header<T: JsonSchema>(&mut self, name: &str) -> &mut Self {
        self.headers.push((name.to_owned(), schema_of::<T>));
        self
    }

    pub fn secured(&mut self, scheme: &str, scopes: &[&str]) -> &mut Self {
        self.security = Some(secured(scheme, scopes));
        self
    }

    /// Replaces the security of the group and the API. Alternatives are OR-ed.
    pub fn security(&mut self, requirements: Vec<Requirement>) -> &mut Self {
        self.security = Some(requirements);
        self
    }

    pub fn mcp(&mut self) -> &mut Self {
        self.mcp = true;
        self
    }
}

// The names of `{name}` and `{*name}` segments.
pub(crate) fn path_params(path: &str) -> impl Iterator<Item = &str> {
    path.split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .map(|(name, _)| name.trim_start_matches('*'))
}

pub(crate) fn default_id(method: &Method, path: &str) -> String {
    let mut id = method.as_str().to_ascii_lowercase();
    for segment in path.split('/').filter(|s| !s.is_empty()) {
        id.push('-');
        match segment.strip_prefix('{') {
            Some(name) => {
                id.push_str("by-");
                id.push_str(name.trim_start_matches('*').trim_end_matches('}'));
            }
            None => id.push_str(segment),
        }
    }
    id
}

pub(crate) fn plan(
    root: &Value,
    defs: &Map<String, Value>,
    at: &str,
    path: &str,
    max_body: usize,
) -> Plan {
    let mut plan = Plan {
        validator: None,
        defs: Map::new(),
        sections: Vec::new(),
        params: Vec::new(),
        body: None,
        form: None,
        max_body,
    };
    let sections = root["properties"].as_object().filter(|s| !s.is_empty());
    let Some(sections) = sections else {
        return plan;
    };
    let scalar = |property: &Value| {
        let kind = match schema::type_of(property, defs) {
            "array" => schema::type_of(&schema::resolve(property, defs)["items"], defs),
            kind => kind,
        };
        matches!(kind, "string" | "integer" | "number" | "boolean")
    };
    for (section, schema) in sections {
        if section == "body" {
            let binary = schema::resolve(schema, defs)[crate::types::BINARY] == true;
            plan.body = Some(BodyPlan { binary });
            continue;
        }
        let properties = schema::resolve(schema, defs)["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{at}: the {section} must be a struct"));
        for (name, property) in properties {
            assert!(
                scalar(property),
                "{at}: {section} field {name} must be a scalar or a list of scalars"
            );
        }
        if section == "form" {
            plan.sections.push("form");
            plan.form = Some(properties.clone());
            continue;
        }
        let section = SECTIONS
            .into_iter()
            .find(|known| *known == section)
            .expect("arguments only read known sections");
        plan.sections.push(section);
        for (name, property) in properties {
            assert!(
                section != "path" || path_params(path).any(|p| p == name),
                "{at}: path parameter {name:?} is not in the path"
            );
            plan.params.push(Param {
                section,
                name: name.clone(),
                schema: property.clone(),
            });
        }
    }
    assert!(
        plan.body.is_none() || plan.form.is_none(),
        "{at}: the handler reads both a body and a form"
    );
    plan.validator =
        Some(schema::validator(root, defs).unwrap_or_else(|error| panic!("{at}: {error}")));
    plan.defs = defs.clone();
    plan
}

pub(crate) struct Compiled {
    pub plan: Plan,
    pub empty: bool,
    pub negotiated: bool,
    pub status: StatusCode,
    pub single_path: Option<String>,
}

pub(crate) async fn operate<Args, H: Handler<Args>>(
    request: Request,
    route: Arc<Compiled>,
    handler: H,
) -> Response {
    let shared = request
        .extensions()
        .get::<Context>()
        .expect("the app adds its context to every request")
        .0
        .clone();
    let (mut parts, body): (_, Body) = request.into_parts();
    let text = |name| {
        parts
            .headers
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
            .map(str::to_owned)
    };
    let mut format = None;
    if route.negotiated {
        let accept = text(header::ACCEPT).unwrap_or_default();
        let offered = shared.formats.keys().map(String::as_str);
        let Some(mime) = output::negotiate(&accept, offered) else {
            let available: Vec<_> = shared.formats.keys().cloned().collect();
            return Error::new(
                StatusCode::NOT_ACCEPTABLE,
                format!("Available: {}", available.join(", ")),
            )
            .into_response();
        };
        format = Some(Format {
            encoder: shared.formats[mime].clone(),
            mime: mime.to_owned(),
            vary: shared.formats.len() > 1,
        });
    }
    let conditional = Conditional {
        method: parts.method.clone(),
        if_none_match: text(header::IF_NONE_MATCH),
        etag: shared.etag,
    };
    let result = async {
        let document = bind(&mut parts, body, &route.plan, &shared).await?;
        let bound = Bound {
            parts,
            document,
            shared: shared.clone(),
            single_path: route.single_path.clone(),
        };
        let output = handler.call(bound).await?;
        output::write(output, route.empty, route.status, format, conditional)
    }
    .await;
    result.unwrap_or_else(|error| {
        if let Some(source) = error.source_error() {
            shared
                .log
                .log_fmt(Severity::Error, format_args!("unhandled error: {source}"));
        }
        error.into_response()
    })
}
