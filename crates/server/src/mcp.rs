//! The Streamable HTTP transport of the Model Context Protocol. A tool call is turned into an
//! ordinary request, so middleware, security, validation and the handler run unchanged.

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header, request};
use axum::response::IntoResponse;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http_body_util::BodyExt;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::bind::Plan;
use crate::middleware::{self, Peer, call, random_hex};
use crate::output::Shape;
use crate::schema::{self, REF};
use crate::{Error, File, Request, Response, Route, Service};

const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const SESSION: &str = "mcp-session-id";
const MAX_BATCH: usize = 100;
const MAX_SESSIONS: usize = 10_000;
const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');
const UNRESERVED_PATH: &AsciiSet = &UNRESERVED.remove(b'/');

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Empty,
    Json,
    Bytes,
    Stream,
    Events,
}

pub(crate) struct Tool {
    name: String,
    title: String,
    description: String,
    method: Method,
    path: String,
    security: Value,
    params: Vec<(&'static str, String)>,
    binary_body: Option<bool>,
    form: Vec<(String, bool)>,
    input: Value,
    output: Option<Value>,
    headers: Vec<String>,
    answer: Answer,
}

// A schema that carries its own definitions.
fn standalone(mut schema: Value, defs: &Map<String, Value>) -> Value {
    let used = schema::reachable(&schema, defs);
    if !used.is_empty() {
        schema["$defs"] = used.into();
    }
    let text = schema
        .to_string()
        .replace(&format!("\"{REF}"), "\"#/$defs/");
    serde_json::from_str(&text).expect("renaming references keeps the JSON valid")
}

fn events_schema() -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "object",
            "properties": {
                "id": { "type": "string" },
                "event": { "type": "string" },
                "data": { "type": "string" }
            },
            "required": ["data"]
        }
    })
}

impl Tool {
    pub(crate) fn new(
        operation: &Route,
        input: &Value,
        plan: &Plan,
        shape: &Shape,
        defs: &Map<String, Value>,
    ) -> Self {
        let at = format!("{} {}", operation.method, operation.path);
        let section = |name: &str| schema::resolve(&input["properties"][name], defs);
        let requires = |schema: &Value, name: &str| {
            schema["required"]
                .as_array()
                .is_some_and(|list| list.iter().any(|item| item == name))
        };
        let mut properties = Map::new();
        let mut required: Vec<String> = Vec::new();
        let mut add = |name: &str, schema: &Value, needed: bool| {
            assert!(
                properties.insert(name.to_owned(), schema.clone()).is_none(),
                "{at}: the tool would have two arguments named {name:?}"
            );
            if needed {
                required.push(name.to_owned());
            }
        };
        for param in &plan.params {
            let needed = param.section == "path" || requires(section(param.section), &param.name);
            add(&param.name, &param.schema, needed);
        }
        let mut form = Vec::new();
        for (name, schema) in plan.form.iter().flatten() {
            add(name, schema, requires(section("form"), name));
            let items = &schema::resolve(schema, defs)["items"];
            let file = schema[crate::types::BINARY] == true || items[crate::types::BINARY] == true;
            form.push((name.clone(), file));
        }
        if plan.body.is_some() {
            add(
                "body",
                &input["properties"]["body"],
                requires(input, "body"),
            );
        }

        let mut arguments = json!({ "type": "object", "properties": properties });
        if !required.is_empty() {
            arguments["required"] = required.into();
        }

        let (answer, body) = match shape {
            Shape::Empty => (Answer::Empty, None),
            Shape::Json(schema) => (Answer::Json, Some(schema.clone())),
            Shape::Bytes | Shape::Stream => (
                if matches!(shape, Shape::Bytes) {
                    Answer::Bytes
                } else {
                    Answer::Stream
                },
                Some(json!({ "type": "string", "contentEncoding": "base64" })),
            ),
            Shape::Events => (Answer::Events, Some(events_schema())),
        };
        let mut results = Map::new();
        results.extend(body.map(|schema| ("body".to_owned(), schema)));
        for (name, _) in &operation.headers {
            results.insert(name.clone(), json!({ "type": "string" }));
        }
        let output = (!results.is_empty())
            .then(|| standalone(json!({ "type": "object", "properties": results }), defs));

        let description = if operation.description.is_empty() {
            &operation.summary
        } else {
            &operation.description
        };
        Self {
            name: operation.id.clone().unwrap_or_default(),
            title: operation.summary.clone(),
            description: description.clone(),
            method: operation.method.clone(),
            path: operation.path.clone(),
            security: json!(operation.security.as_deref().unwrap_or_default()),
            params: plan
                .params
                .iter()
                .map(|p| (p.section, p.name.clone()))
                .collect(),
            binary_body: plan.body.as_ref().map(|body| body.binary),
            form,
            input: standalone(arguments, defs),
            output,
            headers: operation.headers.iter().map(|(n, _)| n.clone()).collect(),
            answer,
        }
    }

    fn describe(&self) -> Value {
        let mut tool = json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input,
        });
        if let Some(output) = &self.output {
            tool["outputSchema"] = output.clone();
        }
        if !self.title.is_empty() {
            tool["title"] = self.title.clone().into();
        }
        if self.method == Method::GET || self.method == Method::HEAD {
            tool["annotations"] = json!({ "readOnlyHint": true });
        }
        tool
    }
}

pub(crate) struct State {
    tools: BTreeMap<String, Tool>,
    title: String,
    version: String,
    path: String,
    ttl: Option<Duration>,
    max_body: usize,
    sessions: Mutex<HashMap<String, Instant>>,
}

impl State {
    pub(crate) fn new(
        tools: BTreeMap<String, Tool>,
        title: String,
        version: String,
        path: String,
        ttl: Option<Duration>,
        max_body: usize,
    ) -> Arc<Self> {
        Arc::new(Self {
            tools,
            title,
            version,
            path,
            ttl,
            max_body,
            sessions: Mutex::default(),
        })
    }

    pub(crate) fn describe(&self) -> Value {
        let tools: Vec<_> = self
            .tools
            .values()
            .map(|tool| {
                let mut entry = tool.describe();
                entry["route"] = format!("{} {}", tool.method, tool.path).into();
                if tool.security != json!([]) {
                    entry["security"] = tool.security.clone();
                }
                entry
            })
            .collect();
        json!({ "path": self.path, "sessions": self.ttl.is_some(), "tools": tools })
    }

    fn create_session(&self, ttl: Duration) -> Option<String> {
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.len() >= MAX_SESSIONS {
            sessions.retain(|_, seen| seen.elapsed() <= ttl);
            if sessions.len() >= MAX_SESSIONS {
                return None;
            }
        }
        let id = random_hex();
        sessions.insert(id.clone(), Instant::now());
        Some(id)
    }

    fn check_session(&self, parts: &request::Parts, ttl: Duration) -> Result<String, Error> {
        let id = parts
            .headers
            .get(SESSION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| Error::bad_request("Missing Mcp-Session-Id header."))?;
        let mut sessions = self.sessions.lock().unwrap();
        match sessions.get_mut(id) {
            Some(seen) if seen.elapsed() <= ttl => {
                *seen = Instant::now();
                Ok(id.to_owned())
            }
            _ => {
                sessions.remove(id);
                Err(Error::not_found(
                    "Unknown or expired MCP session, send a new initialize request.",
                ))
            }
        }
    }
}

pub(crate) fn mount(state: Arc<State>, inner: Service) -> Service {
    middleware::service_fn(move |request: Request| {
        let state = state.clone();
        let inner = inner.clone();
        async move {
            if request.uri().path() == state.path {
                serve(state, inner, request).await
            } else {
                call(inner, request).await
            }
        }
    })
}

fn rpc_error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn json_response(value: &Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        value.to_string(),
    )
        .into_response()
}

async fn serve(state: Arc<State>, inner: Service, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    // Stops other sites. DNS rebinding also matches `Host`, which `allowed_hosts` checks.
    if let Some(origin) = parts.headers.get(header::ORIGIN) {
        let host = parts
            .headers
            .get(header::HOST)
            .and_then(|h| h.to_str().ok());
        let same = origin
            .to_str()
            .ok()
            .and_then(|o| o.split_once("://"))
            .is_some_and(|(_, authority)| Some(authority) == host);
        if !same {
            return Error::forbidden("Cross-origin MCP requests are not allowed.").into_response();
        }
    }
    if parts.method == Method::DELETE
        && let Some(ttl) = state.ttl
    {
        return match state.check_session(&parts, ttl) {
            Ok(id) => {
                state.sessions.lock().unwrap().remove(&id);
                StatusCode::NO_CONTENT.into_response()
            }
            Err(error) => error.into_response(),
        };
    }
    if parts.method != Method::POST {
        let allow = if state.ttl.is_some() {
            "POST, DELETE"
        } else {
            "POST"
        };
        let error = Error::new(StatusCode::METHOD_NOT_ALLOWED, "");
        return ([(header::ALLOW, allow)], error).into_response();
    }
    let read = tokio::time::timeout(Duration::from_secs(60), to_bytes(body, state.max_body));
    let parsed: Result<Value, String> = match read.await {
        Ok(Ok(bytes)) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("reading the request took too long".to_owned()),
    };
    let message = match parsed {
        Ok(message) => message,
        Err(e) => {
            return json_response(&rpc_error(Value::Null, -32700, format!("parse error: {e}")));
        }
    };
    let (batch, messages) = match message {
        Value::Array(messages) => (true, messages),
        message => (false, vec![message]),
    };
    if messages.is_empty() || messages.len() > MAX_BATCH {
        let text = format!("a batch holds 1 to {MAX_BATCH} messages");
        return json_response(&rpc_error(Value::Null, -32600, text));
    }
    if let Some(ttl) = state.ttl
        && (batch || messages[0]["method"] != "initialize")
        && let Err(error) = state.check_session(&parts, ttl)
    {
        return error.into_response();
    }

    let mut replies = Vec::new();
    let mut session = None;
    for message in messages {
        let Some(id) = message.get("id").cloned() else {
            continue;
        };
        let params = &message["params"];
        let answer = match message["method"].as_str().unwrap_or_default() {
            "initialize" if batch => rpc_error(id, -32600, "initialize cannot be part of a batch"),
            "initialize" => {
                if let Some(ttl) = state.ttl {
                    session = state.create_session(ttl);
                }
                if state.ttl.is_some() && session.is_none() {
                    rpc_error(id, -32000, "too many MCP sessions")
                } else {
                    let asked = params["protocolVersion"].as_str().unwrap_or_default();
                    let version = if VERSIONS.contains(&asked) {
                        asked
                    } else {
                        VERSIONS[0]
                    };
                    reply(
                        &id,
                        json!({
                            "protocolVersion": version,
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": state.title, "version": state.version },
                        }),
                    )
                }
            }
            "ping" => reply(&id, json!({})),
            "tools/list" => {
                let tools: Vec<_> = state.tools.values().map(Tool::describe).collect();
                reply(&id, json!({ "tools": tools }))
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                if let Some(tool) = state.tools.get(name) {
                    let token = &params["_meta"]["progressToken"];
                    let streams = parts
                        .headers
                        .get(header::ACCEPT)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|accept| accept.contains("text/event-stream"));
                    if tool.answer == Answer::Events && !batch && !token.is_null() && streams {
                        return with_progress(
                            state.clone(),
                            inner,
                            parts,
                            name.to_owned(),
                            params["arguments"].clone(),
                            id,
                            token.clone(),
                        );
                    }
                    let arguments = &params["arguments"];
                    let result =
                        call_tool(&state, inner.clone(), &parts, tool, arguments, None).await;
                    reply(&id, result)
                } else {
                    rpc_error(id, -32602, format!("unknown tool {name}"))
                }
            }
            method => rpc_error(id, -32601, format!("method not found: {method}")),
        };
        replies.push(answer);
    }
    let mut response = match replies.len() {
        0 => StatusCode::ACCEPTED.into_response(),
        _ if batch => json_response(&replies.into()),
        _ => json_response(&replies[0]),
    };
    if let Some(value) = session.and_then(|id| HeaderValue::from_str(&id).ok()) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(SESSION), value);
    }
    response
}

struct Progress {
    token: Value,
    events: mpsc::Sender<String>,
}

fn sse_message(value: &Value) -> String {
    format!("data: {value}\n\n")
}

fn with_progress(
    state: Arc<State>,
    inner: Service,
    parts: request::Parts,
    name: String,
    arguments: Value,
    id: Value,
    token: Value,
) -> Response {
    let (events, receiver) = mpsc::channel::<String>(16);
    let progress = Progress {
        token,
        events: events.clone(),
    };
    tokio::spawn(async move {
        let tool = &state.tools[&name];
        let run = call_tool(&state, inner, &parts, tool, &arguments, Some(&progress));
        tokio::select! {
            result = run => {
                let _ = events.send(sse_message(&reply(&id, result))).await;
            }
            // The client went away, so the route is cancelled with it.
            () = events.closed() => {}
        }
    });
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async {
        let message = receiver.recv().await?;
        Some((Ok::<_, Infallible>(message), receiver))
    });
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn each(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

fn build_request(
    tool: &Tool,
    original: &request::Parts,
    arguments: &Value,
) -> Result<Request, String> {
    let empty = Map::new();
    let arguments = match arguments {
        Value::Object(map) => map,
        Value::Null => &empty,
        _ => return Err("arguments must be a JSON object".to_owned()),
    };
    let mut path = tool.path.clone();
    let mut query = Vec::new();
    let mut cookies = Vec::new();
    let mut headers = original.headers.clone();
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::ACCEPT,
        header::ACCEPT_ENCODING,
        header::TRANSFER_ENCODING,
        header::CONNECTION,
        header::EXPECT,
        header::UPGRADE,
        header::TE,
        header::IF_NONE_MATCH,
        HeaderName::from_static(SESSION),
    ] {
        headers.remove(name);
    }

    for (section, name) in &tool.params {
        let value = arguments.get(name).filter(|v| !v.is_null());
        if *section == "path" {
            let text = value.map(plain).filter(|t| !t.is_empty());
            let text = text.ok_or_else(|| format!("path parameter {name:?} is required"))?;
            let rest = format!("{{*{name}}}");
            if path.contains(&rest) {
                let encoded = utf8_percent_encode(&text, UNRESERVED_PATH).to_string();
                path = path.replace(&rest, &encoded);
            } else {
                let encoded = utf8_percent_encode(&text, UNRESERVED).to_string();
                path = path.replace(&format!("{{{name}}}"), &encoded);
            }
            continue;
        }
        let Some(value) = value else { continue };
        for item in each(value) {
            let text = plain(item);
            match *section {
                "query" => query.push(format!(
                    "{}={}",
                    utf8_percent_encode(name, UNRESERVED),
                    utf8_percent_encode(&text, UNRESERVED)
                )),
                "header" => {
                    let name: HeaderName = name
                        .parse()
                        .map_err(|_| format!("bad header name {name:?}"))?;
                    let value = HeaderValue::from_bytes(text.as_bytes())
                        .map_err(|_| format!("bad value for header {name}"))?;
                    headers.insert(name, value);
                }
                _ => {
                    if text.contains(';') {
                        return Err(format!("cookie {name} must not contain ';'"));
                    }
                    cookies.push(format!("{name}={text}"));
                }
            }
        }
    }
    if !cookies.is_empty() {
        // Read first match wins, so the arguments go before the cookies of the MCP request.
        if let Some(previous) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
            cookies.push(previous.to_owned());
        }
        let value = HeaderValue::from_str(&cookies.join("; "))
            .map_err(|_| "bad cookie value".to_owned())?;
        headers.insert(header::COOKIE, value);
    }
    if !query.is_empty() {
        path.push('?');
        path.push_str(&query.join("&"));
    }

    let mut body = Vec::new();
    let mut content_type = None;
    let decode = |value: &Value| {
        value
            .as_str()
            .and_then(|text| File::from_text(text).ok())
            .ok_or_else(|| "a file must be a base64 string".to_owned())
    };
    if tool.form.iter().any(|(_, file)| *file) {
        let boundary = random_hex();
        for (name, file) in &tool.form {
            let Some(value) = arguments.get(name) else {
                continue;
            };
            for item in each(value) {
                let quoted = name.replace('"', "%22");
                body.extend_from_slice(
                    format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{quoted}\"")
                        .as_bytes(),
                );
                let data = if *file {
                    body.extend_from_slice(format!("; filename=\"{quoted}\"").as_bytes());
                    decode(item)?.data
                } else {
                    plain(item).into_bytes()
                };
                body.extend_from_slice(b"\r\n\r\n");
                body.extend_from_slice(&data);
                body.extend_from_slice(b"\r\n");
            }
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        content_type = Some(format!("multipart/form-data; boundary={boundary}"));
    } else if !tool.form.is_empty() {
        let pairs: Vec<_> = tool
            .form
            .iter()
            .filter_map(|(name, _)| Some((name, arguments.get(name)?)))
            .flat_map(|(name, value)| each(value).into_iter().map(move |item| (name, item)))
            .map(|(name, item)| {
                format!(
                    "{}={}",
                    utf8_percent_encode(name, UNRESERVED),
                    utf8_percent_encode(&plain(item), UNRESERVED)
                )
            })
            .collect();
        body = pairs.join("&").into_bytes();
        content_type = Some("application/x-www-form-urlencoded".to_owned());
    } else if let (Some(binary), Some(value)) = (tool.binary_body, arguments.get("body")) {
        if binary {
            body = decode(value)?.data;
            content_type = Some("application/octet-stream".to_owned());
        } else {
            body = value.to_string().into_bytes();
            content_type = Some("application/json".to_owned());
        }
    }

    let mut request = Request::new(Body::from(body));
    *request.method_mut() = tool.method.clone();
    *request.uri_mut() = path.parse().map_err(|_| "bad path".to_owned())?;
    *request.headers_mut() = headers;
    if let Some(value) = content_type.and_then(|t| HeaderValue::from_str(&t).ok()) {
        request.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    if let Some(peer) = original.extensions.get::<Peer>() {
        request.extensions_mut().insert(*peer);
    }
    Ok(request)
}

fn failure(message: impl Into<String>) -> Value {
    json!({ "isError": true, "content": [{ "type": "text", "text": message.into() }] })
}

fn field_problems(node: &Value, at: &str, out: &mut Vec<String>) {
    for (key, child) in node.as_object().into_iter().flatten() {
        if key == "_errors" {
            for error in child.as_array().into_iter().flatten() {
                let message = error["message"].as_str().unwrap_or_default();
                out.push(if at.is_empty() {
                    message.to_owned()
                } else {
                    format!("{at}: {message}")
                });
            }
        } else if at.is_empty() {
            field_problems(child, key, out);
        } else {
            field_problems(child, &format!("{at}.{key}"), out);
        }
    }
}

fn summary(status: StatusCode, body: &[u8]) -> String {
    let error: Value = serde_json::from_slice(body).unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    parts.extend(error["message"].as_str().map(str::to_owned));
    field_problems(&error["errors"], "", &mut parts);
    if parts.is_empty() {
        status.to_string()
    } else {
        parts.join("; ")
    }
}

// The complete events at the start of `buffer`, which is left with the unfinished one.
fn take_events(buffer: &mut Vec<u8>) -> Vec<Value> {
    let mut events = Vec::new();
    while let Some(end) = buffer.windows(2).position(|w| w == b"\n\n") {
        let block: Vec<u8> = buffer.drain(..end + 2).collect();
        let mut event = Map::new();
        let mut data: Option<String> = None;
        for line in String::from_utf8_lossy(&block).lines() {
            let (name, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match name {
                "id" | "event" => {
                    event.insert(name.to_owned(), value.into());
                }
                "data" => match &mut data {
                    Some(text) => {
                        text.push('\n');
                        text.push_str(value);
                    }
                    None => data = Some(value.to_owned()),
                },
                _ => {}
            }
        }
        if let Some(data) = data {
            event.insert("data".to_owned(), data.into());
            events.push(event.into());
        }
    }
    events
}

async fn call_tool(
    state: &State,
    inner: Service,
    original: &request::Parts,
    tool: &Tool,
    arguments: &Value,
    progress: Option<&Progress>,
) -> Value {
    let request = match build_request(tool, original, arguments) {
        Ok(request) => request,
        Err(message) => return failure(message),
    };
    let response = call(inner, request).await;
    let status = response.status();
    let (parts, mut body) = response.into_parts();

    // Streams may never end, so only as much as a request may hold is read.
    let limit = if !status.is_success() || matches!(tool.answer, Answer::Stream | Answer::Events) {
        state.max_body
    } else {
        usize::MAX
    };
    let mut data = Vec::new();
    let mut unparsed = Vec::new();
    let mut events = Vec::new();
    let mut size = 0;
    let mut truncated = false;
    while let Some(frame) = body.frame().await {
        let chunk = match frame {
            Ok(frame) => match frame.into_data() {
                Ok(chunk) => chunk,
                Err(_) => continue,
            },
            Err(e) => return failure(format!("could not read the response: {e}")),
        };
        if chunk.len() > limit - size {
            truncated = true;
            break;
        }
        size += chunk.len();
        if tool.answer != Answer::Events || !status.is_success() {
            data.extend_from_slice(&chunk);
            continue;
        }
        unparsed.extend_from_slice(&chunk);
        for event in take_events(&mut unparsed) {
            events.push(event);
            if let Some(progress) = progress {
                let notification = json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/progress",
                    "params": {
                        "progressToken": progress.token,
                        "progress": events.len(),
                        "message": events[events.len() - 1].to_string(),
                    },
                });
                if progress
                    .events
                    .send(sse_message(&notification))
                    .await
                    .is_err()
                {
                    return failure("cancelled");
                }
            }
        }
    }
    if !status.is_success() {
        return failure(summary(status, &data));
    }

    let mut result = Map::new();
    match tool.answer {
        Answer::Empty => {}
        Answer::Json => match serde_json::from_slice(&data) {
            Ok(value) => {
                result.insert("body".to_owned(), value);
            }
            Err(e) if tool.method != Method::HEAD => {
                return failure(format!("could not read the response: {e}"));
            }
            Err(_) => {}
        },
        Answer::Bytes | Answer::Stream => {
            result.insert("body".to_owned(), STANDARD.encode(&data).into());
        }
        Answer::Events => {
            result.insert("body".to_owned(), events.into());
        }
    }
    for name in &tool.headers {
        if let Some(value) = parts.headers.get(name).and_then(|v| v.to_str().ok()) {
            result.insert(name.clone(), value.into());
        }
    }
    let mut content =
        vec![json!({ "type": "text", "text": Value::from(result.clone()).to_string() })];
    if truncated {
        content
            .push(json!({ "type": "text", "text": format!("output cut off after {limit} bytes") }));
    }
    json!({ "content": content, "structuredContent": result })
}
