//! Turns a request into one JSON document `{path, query, header, cookie, body | form}`, which is
//! validated against the schema of the handler's input and then deserialized into it.

use std::collections::HashMap;

use axum::body::{Body, to_bytes};
use axum::extract::{FromRequest, FromRequestParts, Multipart, RawPathParams};
use axum::http::{HeaderMap, StatusCode, header, request};
use http_body_util::LengthLimitError;
use jsonschema::Validator;
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value, json};

use crate::api::Shared;
use crate::schema::{self, coerce};
use crate::{Detail, Error, File};

pub(crate) const SECTIONS: [&str; 4] = ["path", "query", "header", "cookie"];

pub(crate) struct Param {
    pub section: &'static str,
    pub name: String,
    pub schema: Value,
}

pub(crate) struct BodyPlan {
    pub binary: bool,
}

pub(crate) struct Plan {
    pub validator: Option<Validator>,
    pub defs: Map<String, Value>,
    pub sections: Vec<&'static str>,
    pub params: Vec<Param>,
    pub body: Option<BodyPlan>,
    pub form: Option<Map<String, Value>>,
    pub max_body: usize,
}

fn not_utf8(name: &str) -> Detail {
    Detail::new(name, "STRING_TYPE_UTF8", "Value must be valid UTF-8.")
}

fn too_large() -> Error {
    Error::new(StatusCode::PAYLOAD_TOO_LARGE, "Request body too large.")
}

async fn read_body(body: Body, plan: &Plan, shared: &Shared) -> Result<Vec<u8>, Error> {
    match tokio::time::timeout(shared.read_timeout, to_bytes(body, plan.max_body)).await {
        Err(_) => Err(Error::new(
            StatusCode::REQUEST_TIMEOUT,
            "Reading the request body took too long.",
        )),
        Ok(Err(error)) => {
            if error.into_inner().is::<LengthLimitError>() {
                Err(too_large())
            } else {
                Err(Error::bad_request("Could not read the request body."))
            }
        }
        Ok(Ok(bytes)) => Ok(bytes.into()),
    }
}

fn decode_component(text: &str) -> Option<String> {
    let spaced = text.replace('+', " ");
    percent_decode_str(&spaced)
        .decode_utf8()
        .ok()
        .map(|text| text.into_owned())
}

/// The values of a query string or an urlencoded form. Those that are not UTF-8 are `None`.
fn pairs(text: &str) -> HashMap<String, Option<Vec<String>>> {
    let mut all: HashMap<String, Option<Vec<String>>> = HashMap::new();
    for pair in text.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let Some(name) = decode_component(name) else {
            continue;
        };
        let entry = all.entry(name).or_insert_with(|| Some(Vec::new()));
        match (decode_component(value), entry.as_mut()) {
            (Some(value), Some(values)) => values.push(value),
            _ => *entry = None,
        }
    }
    all
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.trim_matches('"').to_owned())
}

fn content_type(headers: &HeaderMap) -> String {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn decode_body(bytes: &[u8], mime: &str, shared: &Shared) -> Result<Value, Error> {
    if let Some(decode) = shared.decoders.get(mime) {
        return decode(bytes).map_err(|e| Error::bad_request(format!("Invalid request body: {e}")));
    }
    // Refusing other types stops a cross-site `text/plain` form from posting JSON.
    if mime.is_empty() || mime == crate::output::JSON || mime.ends_with("+json") {
        return serde_json::from_slice(bytes).map_err(|_| {
            Error::bad_request("The request body contains invalid JSON.").code(50109)
        });
    }
    Err(Error::new(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "Unsupported request Content-Type.",
    ))
}

async fn form(
    parts: &request::Parts,
    body: Body,
    properties: &Map<String, Value>,
    plan: &Plan,
    shared: &Shared,
) -> Result<Value, Error> {
    let mime = content_type(&parts.headers);
    let is_file = |name: &str| {
        let property = &properties[name];
        let items = &schema::resolve(property, &plan.defs)["items"];
        property[crate::types::BINARY] == true || items[crate::types::BINARY] == true
    };
    let takes_files = properties.keys().any(|name| is_file(name));
    let mut texts: HashMap<String, Option<Vec<String>>> = HashMap::new();
    let mut files: HashMap<String, Vec<String>> = HashMap::new();

    if mime == "multipart/form-data" {
        let mut request = crate::Request::new(body);
        *request.headers_mut() = parts.headers.clone();
        request.extensions_mut().clone_from(&parts.extensions);
        let failed = |status: StatusCode| {
            if status == StatusCode::PAYLOAD_TOO_LARGE {
                too_large()
            } else {
                Error::bad_request("Could not read the form data.")
            }
        };
        let read = async {
            let mut multipart = Multipart::from_request(request, &())
                .await
                .map_err(|e| failed(e.status()))?;
            while let Some(field) = multipart
                .next_field()
                .await
                .map_err(|e| failed(e.status()))?
            {
                let name = field.name().unwrap_or_default().to_owned();
                if !properties.contains_key(&name) {
                    continue;
                }
                let file_name = field.file_name().map(str::to_owned);
                let kind = field.content_type().map(str::to_owned);
                let data = field.bytes().await.map_err(|e| failed(e.status()))?;
                if is_file(&name) {
                    let file = File {
                        name: file_name,
                        content_type: kind,
                        data: data.into(),
                    };
                    files.entry(name).or_default().push(file.to_data_url());
                } else {
                    let entry = texts.entry(name).or_insert_with(|| Some(Vec::new()));
                    match (String::from_utf8(data.into()), entry.as_mut()) {
                        (Ok(value), Some(values)) => values.push(value),
                        _ => *entry = None,
                    }
                }
            }
            Ok::<_, Error>(())
        };
        tokio::time::timeout(shared.read_timeout, read)
            .await
            .map_err(|_| {
                Error::new(
                    StatusCode::REQUEST_TIMEOUT,
                    "Reading the request body took too long.",
                )
            })??;
    } else {
        let bytes = read_body(body, plan, shared).await?;
        if !bytes.is_empty() {
            if mime != "application/x-www-form-urlencoded" || takes_files {
                return Err(Error::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    if takes_files {
                        "Expected multipart/form-data."
                    } else {
                        "Expected application/x-www-form-urlencoded or multipart/form-data."
                    },
                ));
            }
            texts = pairs(&String::from_utf8_lossy(&bytes));
        }
    }

    let mut form = Map::new();
    for (name, property) in properties {
        if let Some(values) = files.remove(name) {
            let many = schema::type_of(property, &plan.defs) == "array";
            form.insert(
                name.clone(),
                if many {
                    values.into()
                } else {
                    values[0].clone().into()
                },
            );
            continue;
        }
        match texts.remove(name) {
            Some(Some(values)) if !values.is_empty() => {
                form.insert(name.clone(), coerce(property, &plan.defs, &values));
            }
            Some(None) => {
                return Err(Error::invalid(vec![not_utf8(name)]));
            }
            _ => {}
        }
    }
    Ok(form.into())
}

pub(crate) async fn bind(
    parts: &mut request::Parts,
    body: Body,
    plan: &Plan,
    shared: &Shared,
) -> Result<Value, Error> {
    let Some(validator) = &plan.validator else {
        return Ok(Value::Null);
    };
    let mut document: Map<String, Value> = plan
        .sections
        .iter()
        .map(|section| ((*section).to_owned(), json!({})))
        .collect();

    let path: HashMap<String, String> = if plan.sections.contains(&"path") {
        RawPathParams::from_request_parts(parts, &())
            .await
            .map_err(|_| Error::bad_request("Invalid path."))?
            .iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    } else {
        HashMap::new()
    };
    let query = pairs(parts.uri.query().unwrap_or_default());
    let mut errors = Vec::new();
    for param in &plan.params {
        let raw = match param.section {
            "path" => path.get(&param.name).map(|v| Some(vec![v.clone()])),
            "query" => query.get(&param.name).cloned(),
            "header" => {
                let values: Vec<_> = parts.headers.get_all(&param.name).iter().collect();
                (!values.is_empty()).then(|| {
                    values
                        .iter()
                        .map(|v| std::str::from_utf8(v.as_bytes()).ok().map(str::to_owned))
                        .collect()
                })
            }
            _ => cookie(&parts.headers, &param.name).map(|v| Some(vec![v])),
        };
        match raw {
            Some(Some(values)) if !values.is_empty() => {
                document[param.section][&param.name] = coerce(&param.schema, &plan.defs, &values);
            }
            Some(None) => errors.push(not_utf8(&param.name)),
            _ => {}
        }
    }

    if let Some(properties) = &plan.form {
        let value = form(parts, body, properties, plan, shared).await?;
        document.insert("form".to_owned(), value);
    } else if let Some(expected) = &plan.body {
        let bytes = read_body(body, plan, shared).await?;
        if !bytes.is_empty() {
            let value = if expected.binary {
                let content_type = parts
                    .headers
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                // shortcut: a raw body is base64 encoded and decoded once on its way to the
                // handler. Take it straight from the request when large bodies matter.
                File {
                    name: None,
                    content_type,
                    data: bytes,
                }
                .to_data_url()
                .into()
            } else {
                decode_body(&bytes, &content_type(&parts.headers), shared)?
            };
            document.insert("body".to_owned(), value);
        }
    }

    let document = Value::Object(document);
    errors.extend(schema::validate(validator, &document));
    if errors.is_empty() {
        Ok(document)
    } else {
        Err(Error::invalid(errors))
    }
}
