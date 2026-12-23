use std::time::Duration;

use kiban_server::http::HeaderName;
use kiban_server::http::{Method, StatusCode};
use kiban_server::testing::{Client, Response};
use kiban_server::{Api, Error, Event, File, Form, Json, Path, Query, Reply, Result, Scheme, Sse};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
struct NotePath {
    id: String,
}

#[derive(Deserialize, JsonSchema)]
struct Shout {
    #[serde(default)]
    upper: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Note {
    #[schemars(length(min = 1))]
    text: String,
}

#[derive(Deserialize, JsonSchema)]
struct Upload {
    file: File,
    title: String,
}

async fn save(
    Path(path): Path<NotePath>,
    Query(query): Query<Shout>,
    Json(note): Json<Note>,
) -> Result<Reply<Note>> {
    let text = if query.upper {
        note.text.to_uppercase()
    } else {
        note.text
    };
    let name = HeaderName::from_static("x-id");
    Ok(Reply::new(Note { text }).header(name, path.id))
}

async fn upload(Form(upload): Form<Upload>) -> Result<String> {
    Ok(format!("{} {}", upload.title, upload.file.data.len()))
}

async fn ticks() -> Result<Sse> {
    let events = (1..=2).map(|n| Event::default().data(n.to_string()));
    Ok(Sse::new(futures_util::stream::iter(events)))
}

async fn check_token(token: String, _scopes: Vec<String>) -> Result<()> {
    match token.as_str() {
        "t" => Ok(()),
        _ => Err(Error::unauthorized("bad token")),
    }
}

fn api() -> Api {
    let mut api = Api::new("Notes", "2");
    api.scheme("bearer", Scheme::bearer(check_token));
    api.put("/notes/{id}", save)
        .id("save")
        .summary("Save a note")
        .response_header::<String>("x-id")
        .mcp();
    api.post("/upload", upload).id("upload").mcp();
    api.get("/ticks", ticks).id("ticks").mcp();
    api.get("/secret", || async { Ok("s3cret") })
        .id("secret")
        .secured("bearer", &[])
        .mcp();
    api.get("/hidden", || async { Ok(()) });
    api
}

async fn rpc(client: &Client, message: Value, headers: &[(&str, &str)]) -> Response {
    client
        .send(Method::POST, "/mcp", headers, message.to_string())
        .await
}

async fn call(client: &Client, name: &str, arguments: Value, headers: &[(&str, &str)]) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": { "name": name, "arguments": arguments } });
    let response = rpc(client, message, headers).await.status(200);
    response.json::<Value>()["result"].clone()
}

#[tokio::test]
async fn lists_the_tools_that_opted_in() {
    let client = Client::new(api());
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                        "params": { "protocolVersion": "2025-06-18" } });
    let reply: Value = rpc(&client, hello, &[]).await.status(200).json();
    assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(reply["result"]["serverInfo"]["name"], "Notes");

    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
    let reply: Value = rpc(&client, list, &[]).await.json();
    let tools = reply["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["save", "secret", "ticks", "upload"]);
    let save = &tools[0];
    assert_eq!(save["inputSchema"]["required"], json!(["id", "body"]));
    assert_eq!(
        save["inputSchema"]["properties"]["body"]["$ref"],
        "#/$defs/Note"
    );
    assert!(save["inputSchema"]["$defs"]["Note"].is_object());
    assert_eq!(tools[1]["annotations"]["readOnlyHint"], true);

    let docs: Value = client.get("/docs.json").await.status(200).json();
    assert_eq!(docs["mcp"]["tools"][0]["route"], "PUT /notes/{id}");
}

#[tokio::test]
async fn calls_run_the_whole_pipeline() {
    let client = Client::new(api());
    let arguments = json!({ "id": "a/b c", "upper": true, "body": { "text": "hi" } });
    let result = call(&client, "save", arguments, &[]).await;
    assert_eq!(
        result["structuredContent"],
        json!({ "body": { "text": "HI" }, "x-id": "a/b c" }),
        "{result}"
    );
    let result = call(
        &client,
        "save",
        json!({ "id": "1", "body": { "text": "" } }),
        &[],
    )
    .await;
    assert_eq!(result["isError"], true);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("Invalid Form Body; text: Must be 1 or more"),
        "{text}"
    );

    let result = call(
        &client,
        "upload",
        json!({ "title": "t", "file": "aGVsbG8=" }),
        &[],
    )
    .await;
    assert_eq!(result["structuredContent"]["body"], "t 5", "{result}");

    let result = call(&client, "ticks", json!({}), &[]).await;
    assert_eq!(
        result["structuredContent"]["body"],
        json!([{ "data": "1" }, { "data": "2" }])
    );

    let result = call(&client, "secret", json!({}), &[]).await;
    assert_eq!(result["isError"], true);
    let auth = [("authorization", "Bearer t")];
    let result = call(&client, "secret", json!({}), &auth).await;
    assert_eq!(result["structuredContent"]["body"], "s3cret");
}

#[tokio::test]
async fn reports_progress_and_batches() {
    let client = Client::new(api());
    let message = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                          "params": { "name": "ticks", "_meta": { "progressToken": "p" } } });
    let accept = [("accept", "application/json, text/event-stream")];
    let response = rpc(&client, message, &accept).await.status(200);
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    let text = response.text();
    assert_eq!(text.matches("notifications/progress").count(), 2, "{text}");
    assert!(
        text.ends_with("\n\n") && text.contains("\"id\":7"),
        "{text}"
    );

    let batch = json!([
        { "jsonrpc": "2.0", "id": 1, "method": "ping" },
        { "jsonrpc": "2.0", "method": "notifications/initialized" },
        { "jsonrpc": "2.0", "id": 2, "method": "nope" },
    ]);
    let replies: Value = rpc(&client, batch, &[]).await.status(200).json();
    assert_eq!(replies.as_array().unwrap().len(), 2);
    assert_eq!(replies[1]["error"]["code"], -32601);
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    rpc(&client, note, &[]).await.status(202);
}

#[tokio::test]
async fn refuses_other_origins_and_methods() {
    let client = Client::new(api());
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    let foreign = [("origin", "http://evil.example"), ("host", "localhost")];
    rpc(&client, ping.clone(), &foreign).await.status(403);
    let own = [("origin", "http://localhost"), ("host", "localhost")];
    rpc(&client, ping, &own).await.status(200);
    let response = client.get("/mcp").await;
    assert_eq!(response.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.header("allow"), Some("POST"));
}

#[tokio::test(start_paused = true)]
async fn keeps_sessions() {
    let mut api = api();
    api.mcp_session_ttl = Some(Duration::from_secs(60));
    let client = Client::new(api);
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    rpc(&client, ping.clone(), &[]).await.status(400);
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} });
    let response = rpc(&client, hello, &[]).await.status(200);
    let id = response.header("mcp-session-id").unwrap().to_owned();
    let session = [("mcp-session-id", id.as_str())];
    rpc(&client, ping.clone(), &session).await.status(200);
    tokio::time::advance(Duration::from_secs(61)).await;
    rpc(&client, ping.clone(), &session).await.status(404);

    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} });
    let response = rpc(&client, hello, &[]).await;
    let id = response.header("mcp-session-id").unwrap().to_owned();
    let session = [("mcp-session-id", id.as_str())];
    client
        .send(Method::DELETE, "/mcp", &session, "")
        .await
        .status(204);
    rpc(&client, ping, &session).await.status(404);
}

#[tokio::test]
async fn allowed_hosts_stops_a_rebound_tool_call() {
    let mut api = api();
    api.layer(kiban_server::middleware::allowed_hosts(["localhost"]));
    let client = Client::new(api);
    let arguments = json!({ "id": "1", "body": { "text": "hi" } });
    // A rebound name has matching `Origin` and `Host`, so the origin check lets it through.
    let rebound = [("origin", "http://evil.example"), ("host", "evil.example")];
    let result = call(&client, "save", arguments.clone(), &rebound).await;
    assert_eq!(result["isError"], true, "{result}");
    let own = [("host", "localhost")];
    let result = call(&client, "save", arguments, &own).await;
    assert_eq!(
        result["structuredContent"]["body"]["text"], "hi",
        "{result}"
    );
}
