//! A handler is an `async fn` whose arguments say what it reads from the request. Their schemas are
//! put together into one, which `bind` validates before any argument is made.

use std::any::type_name;
use std::future::Future;
use std::io;
use std::sync::Arc;

use axum::http::{Extensions, StatusCode, request};
use futures_util::future::BoxFuture;
use schemars::{JsonSchema, SchemaGenerator};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::api::Shared;
use crate::output::{Parts, Shape};
use crate::route::path_params;
use crate::{Detail, Error, File, Output, schema};

/// The path parameters: a single value such as `Path<u32>`, or a struct with a field for each.
pub struct Path<T>(pub T);

/// The query string, as a struct.
pub struct Query<T>(pub T);

/// Request headers, as a struct. Rename fields to the header names.
pub struct Headers<T>(pub T);

/// Cookies, as a struct.
pub struct Cookies<T>(pub T);

/// The request body. `Option<Json<T>>` if it may be left out.
pub struct Json<T>(pub T);

/// An urlencoded or multipart form, as a struct. Its `File` fields take uploads.
pub struct Form<T>(pub T);

/// A value given to [`Api::state`](crate::Api::state).
pub struct State<T>(pub T);

/// A value that middleware or a security scheme added to the request.
pub struct Extension<T>(pub T);

#[doc(hidden)]
pub struct Signature<'a> {
    pub(crate) generator: &'a mut SchemaGenerator,
    states: &'a Extensions,
    at: &'a str,
    path: &'a str,
    sections: Map<String, Value>,
    required: Vec<&'static str>,
    pub(crate) single_path: Option<String>,
    pub(crate) shape: Shape,
    pub(crate) status: Option<StatusCode>,
    pub(crate) headers: &'static [&'static str],
}

impl<'a> Signature<'a> {
    pub(crate) fn new(
        generator: &'a mut SchemaGenerator,
        states: &'a Extensions,
        at: &'a str,
        path: &'a str,
    ) -> Self {
        Self {
            generator,
            states,
            at,
            path,
            sections: Map::new(),
            required: Vec::new(),
            single_path: None,
            shape: Shape::Empty,
            status: None,
            headers: &[],
        }
    }

    fn section(&mut self, name: &'static str, schema: Value, required: bool) {
        let at = self.at;
        assert!(
            self.sections.insert(name.to_owned(), schema).is_none(),
            "{at}: two arguments read the {name}"
        );
        if required {
            self.required.push(name);
        }
    }

    fn read<T: JsonSchema>(&mut self, name: &'static str, required: bool) {
        let schema = self.generator.subschema_for::<T>().to_value();
        self.section(name, schema, required);
    }

    pub(crate) fn input(&mut self) -> Value {
        json!({
            "type": "object",
            "properties": std::mem::take(&mut self.sections),
            "required": self.required,
        })
    }
}

#[doc(hidden)]
pub struct Bound {
    pub(crate) parts: request::Parts,
    pub(crate) document: Value,
    pub(crate) shared: Arc<Shared>,
    pub(crate) single_path: Option<String>,
}

// What the schema cannot express, such as a number too large for the type, fails here.
fn decode<T: DeserializeOwned>(value: Value, field: &str) -> Result<T, Error> {
    serde_path_to_error::deserialize(value).map_err(|error| {
        let at = match (field, error.path().to_string().as_str()) {
            (field, ".") => field.to_owned(),
            ("", path) => path.to_owned(),
            (field, path) => format!("{field}.{path}"),
        };
        let detail = Detail::new(at, "BASE_TYPE_INVALID", "Value is not valid.");
        Error::invalid(vec![detail])
    })
}

impl Bound {
    fn take(&mut self, section: &str) -> Option<Value> {
        self.document.as_object_mut()?.remove(section)
    }

    fn section<T: DeserializeOwned>(&mut self, name: &str) -> Result<T, Error> {
        let value = self.take(name).unwrap_or_default();
        decode(value, "")
    }
}

/// An argument of a handler.
pub trait Input: Sized + Send + 'static {
    #[doc(hidden)]
    fn describe(signature: &mut Signature<'_>);
    #[doc(hidden)]
    fn take(bound: &mut Bound) -> Result<Self, Error>;
}

impl<T: DeserializeOwned + JsonSchema + Send + 'static> Input for Path<T> {
    fn describe(signature: &mut Signature<'_>) {
        let schema = signature.generator.subschema_for::<T>().to_value();
        let defs = signature.generator.definitions();
        if schema::type_of(&schema, defs) == "object" {
            return signature.section("path", schema, true);
        }
        let at = signature.at;
        let names: Vec<_> = path_params(signature.path).collect();
        let [name] = names[..] else {
            panic!("{at}: a single value needs one {{name}} in the path, use a struct for several");
        };
        signature.single_path = Some(name.to_owned());
        let section = json!({
            "type": "object",
            "properties": { name: schema },
            "required": [name],
        });
        signature.section("path", section, true);
    }

    fn take(bound: &mut Bound) -> Result<Self, Error> {
        let Some(name) = bound.single_path.clone() else {
            return bound.section("path").map(Self);
        };
        let value = bound
            .take("path")
            .and_then(|mut path| path.as_object_mut().and_then(|values| values.remove(&name)));
        decode(value.unwrap_or_default(), &name).map(Self)
    }
}

macro_rules! sections {
    ($($kind:ident $section:literal,)*) => {$(
        impl<T: DeserializeOwned + JsonSchema + Send + 'static> Input for $kind<T> {
            fn describe(signature: &mut Signature<'_>) {
                signature.read::<T>($section, true);
            }

            fn take(bound: &mut Bound) -> Result<Self, Error> {
                bound.section($section).map(Self)
            }
        }
    )*};
}

sections!(Query "query", Headers "header", Cookies "cookie", Json "body", Form "form",);

impl<T: DeserializeOwned + JsonSchema + Send + 'static> Input for Option<Json<T>> {
    fn describe(signature: &mut Signature<'_>) {
        signature.read::<T>("body", false);
    }

    fn take(bound: &mut Bound) -> Result<Self, Error> {
        match bound.take("body") {
            Some(value) => decode(value, "").map(|body| Some(Json(body))),
            None => Ok(None),
        }
    }
}

impl Input for File {
    fn describe(signature: &mut Signature<'_>) {
        signature.read::<File>("body", true);
    }

    fn take(bound: &mut Bound) -> Result<Self, Error> {
        bound.section("body")
    }
}

impl Input for Option<File> {
    fn describe(signature: &mut Signature<'_>) {
        signature.read::<File>("body", false);
    }

    fn take(bound: &mut Bound) -> Result<Self, Error> {
        bound
            .take("body")
            .map(|value| decode(value, ""))
            .transpose()
    }
}

impl Input for request::Parts {
    fn describe(_: &mut Signature<'_>) {}

    fn take(bound: &mut Bound) -> Result<Self, Error> {
        Ok(bound.parts.clone())
    }
}

fn missing<T>(what: &str) -> Error {
    io::Error::other(format!("no {what} of type {}", type_name::<T>())).into()
}

impl<T: Clone + Send + Sync + 'static> Input for State<T> {
    fn describe(signature: &mut Signature<'_>) {
        let at = signature.at;
        assert!(
            signature.states.get::<T>().is_some(),
            "{at}: no state of type {} (call api.state first)",
            type_name::<T>()
        );
    }

    fn take(bound: &mut Bound) -> Result<Self, Error> {
        let value = bound.shared.states.get::<T>().cloned();
        value.map(Self).ok_or_else(|| missing::<T>("state"))
    }
}

impl<T: Clone + Send + Sync + 'static> Input for Extension<T> {
    fn describe(_: &mut Signature<'_>) {}

    fn take(bound: &mut Bound) -> Result<Self, Error> {
        let value = bound.parts.extensions.get::<T>().cloned();
        value
            .map(Self)
            .ok_or_else(|| missing::<T>("request extension"))
    }
}

/// An `async fn` of up to 8 [`Input`]s that returns a `Result` of an [`Output`].
#[diagnostic::on_unimplemented(
    message = "this cannot be a handler",
    label = "not a handler",
    note = "a handler is an `async fn` of up to 8 arguments, each a `Path`, `Query`, `Headers`, `Cookies`, `Json`, `Form`, `File`, `State`, `Extension` or `Parts`",
    note = "it returns `Result<T>`, where `T` is a `Serialize + JsonSchema` value, `()`, `File`, `Stream`, `Sse`, `Reply` or `Created`"
)]
pub trait Handler<Args>: Clone + Send + Sync + 'static {
    #[doc(hidden)]
    fn describe(signature: &mut Signature<'_>);
    #[doc(hidden)]
    fn call(self, bound: Bound) -> BoxFuture<'static, Result<Parts, Error>>;
}

macro_rules! handler {
    ($($arg:ident)*) => {
        impl<F, Fut, O, $($arg),*> Handler<($($arg,)*)> for F
        where
            F: Fn($($arg),*) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = Result<O, Error>> + Send + 'static,
            O: Output,
            $($arg: Input),*
        {
            fn describe(signature: &mut Signature<'_>) {
                $($arg::describe(signature);)*
                signature.shape = O::shape(signature.generator);
                signature.status = O::status();
                signature.headers = O::headers();
            }

            #[allow(non_snake_case, unused_mut, unused_variables)]
            fn call(self, mut bound: Bound) -> BoxFuture<'static, Result<Parts, Error>> {
                Box::pin(async move {
                    $(let $arg = $arg::take(&mut bound)?;)*
                    let result = self($($arg),*).await?;
                    Ok(result.into_parts())
                })
            }
        }
    };
}

handler!();
handler!(A);
handler!(A B);
handler!(A B C);
handler!(A B C D);
handler!(A B C D E);
handler!(A B C D E G);
handler!(A B C D E G H);
handler!(A B C D E G H I);
