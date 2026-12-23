use std::fmt::Write;

use axum::http::StatusCode;
use schemars::SchemaGenerator;
use serde_json::{Map, Value, json};

use crate::Route;
use crate::bind::Plan;
use crate::error::ErrorModel;
use crate::output::Shape;
use crate::schema;

fn reason(status: StatusCode) -> &'static str {
    status.canonical_reason().unwrap_or("Response")
}

fn content(shape: &Shape, formats: &[String]) -> Option<Value> {
    Some(match shape {
        Shape::Empty => return None,
        Shape::Bytes | Shape::Stream => {
            json!({ "application/octet-stream": { "schema": { "type": "string", "format": "binary" } } })
        }
        Shape::Events => json!({ "text/event-stream": { "schema": { "type": "string" } } }),
        Shape::Json(schema) => formats
            .iter()
            .map(|mime| (mime.clone(), json!({ "schema": schema })))
            .collect::<Map<_, _>>()
            .into(),
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn operation(
    generator: &mut SchemaGenerator,
    operation: &Route,
    input: &Value,
    plan: &Plan,
    shape: &Shape,
    status: StatusCode,
    formats: &[String],
    decoders: &[String],
) -> Value {
    let mut document = json!({ "operationId": operation.id });
    if !operation.summary.is_empty() {
        document["summary"] = operation.summary.clone().into();
    }
    if !operation.description.is_empty() {
        document["description"] = operation.description.clone().into();
    }
    if !operation.tags.is_empty() {
        document["tags"] = json!(operation.tags);
    }
    if operation.deprecated {
        document["deprecated"] = true.into();
    }
    let security = operation.security.as_deref().unwrap_or_default();
    if operation.security.is_some() && !security.is_empty() {
        document["security"] = json!(security);
    }

    let section = |name: &str| schema::resolve(&input["properties"][name], &plan.defs);
    let requires = |schema: &Value, name: &str| {
        schema["required"]
            .as_array()
            .is_some_and(|list| list.iter().any(|item| item == name))
    };
    let parameters: Vec<Value> = plan
        .params
        .iter()
        .map(|param| {
            let mut entry = json!({ "name": param.name, "in": param.section });
            if param.section == "path" || requires(section(param.section), &param.name) {
                entry["required"] = true.into();
            }
            if let Some(text) = param.schema["description"].as_str() {
                entry["description"] = text.into();
            }
            entry["schema"] = param.schema.clone();
            entry
        })
        .collect();
    if !parameters.is_empty() {
        document["parameters"] = parameters.into();
    }

    if let Some(body) = &plan.body {
        let schema = &input["properties"]["body"];
        let types = if body.binary {
            json!({ "application/octet-stream": { "schema": schema } })
        } else {
            decoders
                .iter()
                .map(|mime| (mime.clone(), json!({ "schema": schema })))
                .collect::<Map<_, _>>()
                .into()
        };
        document["requestBody"] = json!({ "required": requires(input, "body"), "content": types });
    }
    if let Some(properties) = &plan.form {
        let schema = &input["properties"]["form"];
        let form = json!({ "schema": schema });
        let mut types = json!({ "multipart/form-data": form });
        let takes_files = properties.values().any(|property| {
            let items = &schema::resolve(property, &plan.defs)["items"];
            property[crate::types::BINARY] == true || items[crate::types::BINARY] == true
        });
        if !takes_files {
            types["application/x-www-form-urlencoded"] = form;
        }
        let required = section("form")["required"]
            .as_array()
            .is_some_and(|list| !list.is_empty());
        document["requestBody"] = json!({ "required": required, "content": types });
    }

    let problem = json!({
        "application/json": { "schema": generator.subschema_for::<ErrorModel>().to_value() }
    });
    let error = |status| json!({ "description": reason(status), "content": problem });
    let mut responses = Map::new();
    let mut success = json!({ "description": reason(status) });
    for (name, schema) in &operation.headers {
        success["headers"][name] = json!({ "schema": schema(generator) });
    }
    if let Some(content) = content(shape, formats) {
        success["content"] = content;
    }
    responses.insert(status.as_u16().to_string(), success);
    responses.insert(
        "default".to_owned(),
        json!({ "description": "Error", "content": problem }),
    );
    if plan.validator.is_some() && !input["properties"].as_object().is_none_or(Map::is_empty) {
        responses
            .entry("422")
            .or_insert_with(|| error(StatusCode::UNPROCESSABLE_ENTITY));
    }
    if !security.is_empty() {
        responses
            .entry("401")
            .or_insert_with(|| error(StatusCode::UNAUTHORIZED));
    }
    for status in &operation.errors {
        responses.insert(status.as_u16().to_string(), error(*status));
    }
    for (status, description, schema) in &operation.responses {
        let description = if description.is_empty() {
            reason(*status)
        } else {
            description
        };
        let entry = responses
            .entry(status.as_u16().to_string())
            .or_insert_with(|| json!({}));
        entry["description"] = description.into();
        if let Some(schema) = schema
            && let Some(content) = content(&Shape::Json(schema(generator)), formats)
        {
            entry["content"] = content;
        }
    }
    document["responses"] = responses.into();
    document
}

// Strings and ambiguous keys (`on`, `200`, `null`) are quoted as JSON, which YAML reads.
fn key(name: &str) -> String {
    const RESERVED: [&str; 9] = ["true", "false", "null", "yes", "no", "on", "off", "y", "n"];
    let plain = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !RESERVED.contains(&name.to_ascii_lowercase().as_str());
    if plain {
        name.to_owned()
    } else {
        Value::from(name).to_string()
    }
}

fn node(value: &Value, indent: usize, inline: bool, out: &mut String) {
    let pad = " ".repeat(indent);
    let entries: Vec<(String, &Value)> = match value {
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| (format!("{}:", key(k)), v))
            .collect(),
        Value::Array(items) => items.iter().map(|v| ("-".to_owned(), v)).collect(),
        scalar => {
            let _ = writeln!(out, "{}{scalar}", if inline { "" } else { " " });
            return;
        }
    };
    if entries.is_empty() {
        let empty = if value.is_array() { "[]" } else { "{}" };
        let _ = writeln!(out, "{}{empty}", if inline { "" } else { " " });
        return;
    }
    if !inline {
        out.push('\n');
    }
    for (i, (label, child)) in entries.iter().enumerate() {
        if i > 0 || !inline {
            out.push_str(&pad);
        }
        out.push_str(label);
        if label == "-" {
            out.push(' ');
            node(child, indent + 2, true, out);
        } else {
            node(child, indent + 2, false, out);
        }
    }
}

pub(crate) fn yaml(value: &Value) -> String {
    let mut out = String::new();
    node(value, 0, true, &mut out);
    out
}
