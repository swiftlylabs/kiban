mod api;
mod bind;
mod docs;
mod error;
mod handler;
pub mod idempotency;
mod mcp;
pub mod metrics;
pub mod middleware;
mod openapi;
mod output;
mod route;
mod run;
mod schema;
mod security;
pub mod testing;
mod types;
pub mod web;

pub use api::{Api, App, Docs, Group};
pub use axum::body::Body;
pub use axum::http;
pub use axum::http::request::Parts;
pub use axum::response::sse::Event;
pub use error::{Detail, Error};
pub use handler::{Cookies, Extension, Form, Handler, Headers, Input, Json, Path, Query, State};
pub use middleware::{Middleware, Next, Peer, Request, Response, Service};
pub use output::{Created, Output, Reply, Sse, Stream};
pub use route::Route;
pub use run::shutdown_signal;
pub use schema::{Decoder, Encoder};
pub use schemars;
pub use security::{Requirement, Scheme, bearer_token};
pub use serde;
pub use tokio_rustls::rustls;
pub use types::{File, Nullable, Optional, Page, PageBody, decode_cursor, encode_cursor, paginate};

/// `Result<Note>` is what most handlers return.
pub type Result<T, E = Error> = std::result::Result<T, E>;
