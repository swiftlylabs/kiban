use std::collections::BTreeSet;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use jsonschema::error::{TypeKind, ValidationErrorKind};
use jsonschema::types::JsonType;
use jsonschema::{Draft, ValidationError, Validator};
use schemars::SchemaGenerator;
use schemars::generate::SchemaSettings;
use serde_json::{Map, Value, json};

use crate::Detail;

pub type Encoder = Arc<dyn Fn(&Value) -> Result<Vec<u8>, String> + Send + Sync>;
pub type Decoder = Arc<dyn Fn(&[u8]) -> Result<Value, String> + Send + Sync>;

pub(crate) const REF: &str = "#/components/schemas/";
const MAX_ERRORS: usize = 100;

pub(crate) fn generator() -> SchemaGenerator {
    SchemaSettings::draft2020_12()
        .with(|settings| settings.definitions_path = "/components/schemas".into())
        .into_generator()
}

/// Follows `$ref`s and the non-null side of an optional schema.
pub(crate) fn resolve<'a>(mut schema: &'a Value, defs: &'a Map<String, Value>) -> &'a Value {
    for _ in 0..32 {
        let reference = schema.get("$ref").and_then(Value::as_str);
        if let Some(next) = reference
            .and_then(|r| r.strip_prefix(REF))
            .and_then(|name| defs.get(name))
        {
            schema = next;
            continue;
        }
        let option = schema
            .get("anyOf")
            .and_then(Value::as_array)
            .and_then(|options| options.iter().find(|o| o["type"] != "null"));
        match option {
            Some(next) => schema = next,
            None => break,
        }
    }
    schema
}

/// The JSON type a schema expects, ignoring `null`.
pub(crate) fn type_of<'a>(schema: &'a Value, defs: &'a Map<String, Value>) -> &'a str {
    let schema = resolve(schema, defs);
    match &schema["type"] {
        Value::String(name) => name,
        Value::Array(names) => names
            .iter()
            .filter_map(Value::as_str)
            .find(|name| *name != "null")
            .unwrap_or("null"),
        _ if schema.get("enum").is_some() || schema.get("oneOf").is_some() => "string",
        _ => "",
    }
}

/// Turns the strings of a parameter into what its schema expects. A value that does not fit stays
/// a string, so that validation reports it.
pub(crate) fn coerce(schema: &Value, defs: &Map<String, Value>, raw: &[String]) -> Value {
    let scalar = |schema: &Value, text: &str| match type_of(schema, defs) {
        "integer" | "number" if text.trim() == text => {
            serde_json::from_str::<serde_json::Number>(text)
                .map_or_else(|_| text.into(), Value::Number)
        }
        "boolean" => match text {
            "true" | "1" => true.into(),
            "false" | "0" => false.into(),
            _ => text.into(),
        },
        _ => text.into(),
    };
    if type_of(schema, defs) == "array" {
        let items = &resolve(schema, defs)["items"];
        return raw
            .iter()
            .flat_map(|value| value.split(','))
            .map(|value| scalar(items, value))
            .collect();
    }
    scalar(schema, &raw[0])
}

pub(crate) fn validator(
    root: &Value,
    defs: &Map<String, Value>,
) -> Result<Validator, ValidationError<'static>> {
    let mut document = root.clone();
    document["components"] = json!({ "schemas": defs });
    jsonschema::options()
        .with_draft(Draft::Draft202012)
        .should_validate_formats(true)
        .with_format("byte", |text: &str| STANDARD.decode(text).is_ok())
        .build(&document)
}

pub(crate) fn validate(validator: &Validator, document: &Value) -> Vec<Detail> {
    let mut details = Vec::new();
    for error in validator.iter_errors(document) {
        collect(&error, &mut details);
        if details.len() >= MAX_ERRORS {
            details.truncate(MAX_ERRORS);
            break;
        }
    }
    details
}

// `/body/items/1/qty` is `items.1.qty`: the section it came from is left out.
fn location(pointer: &str) -> String {
    pointer
        .split('/')
        .skip(2)
        .map(|part| part.replace("~1", "/").replace("~0", "~"))
        .collect::<Vec<_>>()
        .join(".")
}

fn expected(kind: &TypeKind) -> String {
    let name = |kind: JsonType| match kind {
        JsonType::Array => "a list",
        JsonType::Boolean => "a boolean",
        JsonType::Integer => "an integer",
        JsonType::Null => "null",
        JsonType::Number => "a number",
        JsonType::Object => "an object",
        JsonType::String => "a string",
    };
    match kind {
        TypeKind::Single(kind) => name(*kind).to_owned(),
        TypeKind::Multiple(kinds) => kinds
            .iter()
            .filter(|kind| *kind != JsonType::Null)
            .map(name)
            .collect::<Vec<_>>()
            .join(" or "),
    }
}

// `('desktop', 'android')` or `(0, 1)`.
fn choices<'a>(options: impl Iterator<Item = &'a Value>) -> String {
    let list: Vec<_> = options
        .filter(|option| !option.is_null())
        .map(|option| match option {
            Value::String(text) => format!("'{text}'"),
            other => other.to_string(),
        })
        .collect();
    format!("Value must be one of ({}).", list.join(", "))
}

// The allowed values, when every branch of a union failed only for not being one of them.
fn union_of_choices(branches: &[Vec<ValidationError<'_>>]) -> Option<String> {
    let mut options = Vec::new();
    for error in branches.iter().flatten() {
        match error.kind() {
            ValidationErrorKind::Constant { expected_value } => {
                options.push(expected_value.as_ref());
            }
            ValidationErrorKind::Enum { options: list } => options.extend(list.as_array()?),
            ValidationErrorKind::Type { .. } => {}
            _ => return None,
        }
    }
    (!options.is_empty()).then(|| choices(options.into_iter()))
}

fn collect(error: &ValidationError<'_>, details: &mut Vec<Detail>) {
    let pointer = error.instance_path().as_str();
    let mut at = location(pointer);
    let append = |at: &mut String, name: &str| {
        if !at.is_empty() {
            at.push('.');
        }
        at.push_str(name);
    };
    let (code, message) = match error.kind() {
        // Only the body can be missing from the root.
        ValidationErrorKind::Required { .. } if pointer.is_empty() => (
            "BASE_TYPE_REQUIRED",
            "A request body is required.".to_owned(),
        ),
        ValidationErrorKind::Required { property } => {
            append(&mut at, property.as_str().unwrap_or_default());
            ("BASE_TYPE_REQUIRED", "This field is required.".to_owned())
        }
        ValidationErrorKind::Type { kind } => (
            "BASE_TYPE_BAD_TYPE",
            format!("Value must be {}.", expected(kind)),
        ),
        ValidationErrorKind::Enum { options } => (
            "BASE_TYPE_CHOICES",
            choices(options.as_array().into_iter().flatten()),
        ),
        ValidationErrorKind::Constant { expected_value } => (
            "BASE_TYPE_CHOICES",
            choices(std::iter::once(expected_value.as_ref())),
        ),
        ValidationErrorKind::MinLength { limit } | ValidationErrorKind::MinItems { limit } => (
            "BASE_TYPE_MIN_LENGTH",
            format!("Must be {limit} or more in length."),
        ),
        ValidationErrorKind::MaxLength { limit } | ValidationErrorKind::MaxItems { limit } => (
            "BASE_TYPE_MAX_LENGTH",
            format!("Must be {limit} or fewer in length."),
        ),
        ValidationErrorKind::Minimum { limit } => (
            "NUMBER_TYPE_MIN",
            format!("Value should be greater than or equal to {limit}."),
        ),
        ValidationErrorKind::ExclusiveMinimum { limit } => (
            "NUMBER_TYPE_MIN",
            format!("Value should be greater than {limit}."),
        ),
        ValidationErrorKind::Maximum { limit } => (
            "NUMBER_TYPE_MAX",
            format!("Value should be less than or equal to {limit}."),
        ),
        ValidationErrorKind::ExclusiveMaximum { limit } => (
            "NUMBER_TYPE_MAX",
            format!("Value should be less than {limit}."),
        ),
        ValidationErrorKind::MultipleOf { multiple_of } => (
            "NUMBER_TYPE_MULTIPLE",
            format!("Value should be a multiple of {multiple_of}."),
        ),
        ValidationErrorKind::Pattern { .. } => (
            "STRING_TYPE_REGEX",
            "String value did not match validation regex.".to_owned(),
        ),
        ValidationErrorKind::Format { format } => match format.as_str() {
            "email" => (
                "EMAIL_TYPE_INVALID_EMAIL",
                "Not a well formed email address.".to_owned(),
            ),
            "uri" => ("URL_TYPE_INVALID_URL", "Not a well formed URL.".to_owned()),
            format => (
                "STRING_TYPE_FORMAT",
                format!("Value is not a valid {format}."),
            ),
        },
        ValidationErrorKind::UniqueItems => {
            ("BASE_TYPE_UNIQUE", "Items must be unique.".to_owned())
        }
        ValidationErrorKind::AdditionalProperties { unexpected } => {
            for name in unexpected {
                let mut field = at.clone();
                append(&mut field, name);
                details.push(Detail::new(
                    field,
                    "MODEL_TYPE_UNKNOWN_FIELD",
                    "Unknown field.",
                ));
            }
            return;
        }
        ValidationErrorKind::AnyOf { context } | ValidationErrorKind::OneOfNotValid { context } => {
            // For an optional value, the reasons of the non-null side say what is wrong.
            let null_only = |errors: &Vec<ValidationError<'_>>| {
                errors.iter().all(|e| {
                    matches!(
                        e.kind(),
                        ValidationErrorKind::Type {
                            kind: TypeKind::Single(JsonType::Null)
                        }
                    )
                })
            };
            let mut reasons = context.iter().filter(|errors| !null_only(errors));
            if let (Some(errors), None) = (reasons.next(), reasons.next()) {
                errors.iter().for_each(|e| collect(e, details));
                return;
            }
            match union_of_choices(context) {
                Some(message) => ("BASE_TYPE_CHOICES", message),
                None => ("BASE_TYPE_INVALID", "Value is not valid.".to_owned()),
            }
        }
        _ => ("BASE_TYPE_INVALID", "Value is not valid.".to_owned()),
    };
    details.push(Detail::new(at, code, message));
}

fn references(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(name) = map
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|r| r.strip_prefix(REF))
            {
                found.push(name.to_owned());
            }
            map.values().for_each(|v| references(v, found));
        }
        Value::Array(items) => items.iter().for_each(|v| references(v, found)),
        _ => {}
    }
}

/// The definitions that `root` uses, directly or through each other.
pub(crate) fn reachable(root: &Value, defs: &Map<String, Value>) -> Map<String, Value> {
    let mut pending = Vec::new();
    references(root, &mut pending);
    let mut names = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if let Some(definition) = defs.get(&name)
            && names.insert(name)
        {
            references(definition, &mut pending);
        }
    }
    names
        .into_iter()
        .map(|name| {
            let definition = defs[&name].clone();
            (name, definition)
        })
        .collect()
}
